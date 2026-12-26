//! Configurações > Terminal > Conexões SSH: cadastrar, editar e remover as conexões
//! salvas em `config.toml` (`[[ssh_hosts]]`). Senha nunca é pedida nem guardada.

use super::*;
use iced::widget::{column, row, toggler};
use orbit_core::ssh::SavedSshHost;

/// Tempo mínimo após enviar `ssh ...` antes de injetar os blocos (evita disparar só no eco local).
const SSH_MIN_AFTER_LAUNCH: StdDuration = StdDuration::from_millis(1_500);
/// Silêncio na saída remota que indica que o prompt do servidor terminou de desenhar.
const SSH_SETTLE_QUIET: StdDuration = StdDuration::from_millis(1_200);
/// Prazo máximo (excluindo tempo em prompt de credencial/2FA) esperando o prompt remoto.
const SSH_WAIT_TIMEOUT: StdDuration = StdDuration::from_secs(90);

/// Estado observado no terminal ao decidir se é seguro injetar blocos na sessão SSH.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SshBlocksPollInput {
    pub credential_prompt_active: bool,
    pub is_alt_screen: bool,
    pub cursor_line_is_prompt: bool,
}

/// Estado da ativação automática de blocos OSC 133 numa aba SSH recém-aberta.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PendingSshBlocks {
    /// Aguardando `pending_agent_input` digitar o comando `ssh ...` no shell local.
    WaitingForLaunch,
    /// `ssh ...` já foi enviado; aguardando o prompt remoto sem interromper senha/2FA/menus.
    WaitingForRemote {
        launched_at: Instant,
        last_poll_at: Instant,
        non_cred_elapsed: StdDuration,
        last_output_at: Option<Instant>,
        after_command_exec: bool,
        saw_output: bool,
        paused_for_credential: bool,
    },
}

/// Decisão periódica sobre uma sessão SSH aguardando ativação automática de blocos.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SshBlocksAction {
    Wait,
    Inject,
    Cancel,
}

/// Sinal positivo de que a linha do cursor é um prompt de shell remoto ocioso (nada digitado
/// depois, terminando em `$`, `#`, `%` ou `>` e não sendo prompt de credencial/2FA nem banner).
pub(crate) fn looks_like_remote_shell_prompt(line: &str, has_text_after_cursor: bool) -> bool {
    if has_text_after_cursor {
        return false;
    }
    let trimmed = line.trim_end();
    if trimmed.is_empty() || trimmed.chars().count() > 200 {
        return false;
    }
    if orbit_core::detect_credential_prompt(trimmed).is_some() {
        return false;
    }
    let mut chars = trimmed.chars().rev();
    let Some(last) = chars.next() else {
        return false;
    };
    if !matches!(last, '$' | '#' | '%' | '>') {
        return false;
    }
    let prev = chars.next();
    // Rejeita banners/separadores (`####`, `$$$$`, `%%%%`) e setas/tags (`->`, `=>`, `>>`, `>>>`, `</div>`).
    if prev == Some(last) {
        return false;
    }
    if last == '>' && (matches!(prev, Some('-' | '=' | '>' | '.')) || trimmed.contains('<')) {
        return false;
    }
    true
}

impl PendingSshBlocks {
    pub(crate) fn on_ssh_launched(&mut self, now: Instant) {
        if matches!(self, Self::WaitingForLaunch) {
            *self = Self::WaitingForRemote {
                launched_at: now,
                last_poll_at: now,
                non_cred_elapsed: StdDuration::ZERO,
                last_output_at: None,
                after_command_exec: false,
                saw_output: false,
                paused_for_credential: false,
            };
        }
    }

    /// Shell local emitiu OSC 133;C: confirma que `ssh` iniciou e descarta eco anterior.
    pub(crate) fn on_command_executed(&mut self) {
        if let Self::WaitingForRemote {
            after_command_exec,
            saw_output,
            last_output_at,
            ..
        } = self
        {
            if !*after_command_exec {
                *after_command_exec = true;
                *saw_output = false;
                *last_output_at = None;
            }
        }
    }

    /// `true` quando o shell local sinalizou fim de comando (`ssh` saiu/falhou): cancelar injeção.
    pub(crate) fn should_cancel_on_command_finished(&self) -> bool {
        matches!(self, Self::WaitingForRemote { .. })
    }

    /// Reage a entrada do usuário (teclado, colar, composer, API).
    /// Retorna `true` para cancelar a injeção automática (qualquer entrada fora de credencial/2FA
    /// ou Ctrl+C).
    pub(crate) fn on_user_input(&mut self, bytes: &[u8], credential_prompt_active: bool) -> bool {
        if bytes.is_empty() {
            return false;
        }
        if bytes.contains(&0x03) {
            return true;
        }
        match self {
            Self::WaitingForLaunch => true,
            Self::WaitingForRemote {
                paused_for_credential,
                ..
            } => {
                if credential_prompt_active {
                    *paused_for_credential = true;
                    return false;
                }
                !*paused_for_credential
            }
        }
    }

    pub(crate) fn on_pty_output(
        &mut self,
        now: Instant,
        credential_prompt_active: bool,
        has_visible_output: bool,
    ) {
        if let Self::WaitingForRemote {
            last_output_at,
            after_command_exec,
            saw_output,
            paused_for_credential,
            ..
        } = self
        {
            if !*after_command_exec {
                return;
            }
            if credential_prompt_active {
                *last_output_at = Some(now);
                *paused_for_credential = true;
                *saw_output = false;
                return;
            }
            if !has_visible_output {
                return;
            }
            *last_output_at = Some(now);
            *paused_for_credential = false;
            *saw_output = true;
        }
    }

    pub(crate) fn poll(&mut self, now: Instant, input: SshBlocksPollInput) -> SshBlocksAction {
        let Self::WaitingForRemote {
            launched_at,
            last_poll_at,
            non_cred_elapsed,
            last_output_at,
            after_command_exec,
            saw_output,
            paused_for_credential,
        } = self
        else {
            return SshBlocksAction::Wait;
        };
        let dt = now.saturating_duration_since(*last_poll_at);
        *last_poll_at = now;

        if input.credential_prompt_active || *paused_for_credential {
            return SshBlocksAction::Wait;
        }
        *non_cred_elapsed = non_cred_elapsed.saturating_add(dt);
        if *non_cred_elapsed >= SSH_WAIT_TIMEOUT {
            return SshBlocksAction::Cancel;
        }
        if !*after_command_exec {
            return SshBlocksAction::Wait;
        }
        if input.is_alt_screen {
            *saw_output = false;
            return SshBlocksAction::Wait;
        }
        if !input.cursor_line_is_prompt {
            return SshBlocksAction::Wait;
        }
        if *saw_output
            && now.saturating_duration_since(*launched_at) >= SSH_MIN_AFTER_LAUNCH
            && last_output_at
                .is_some_and(|at| now.saturating_duration_since(at) >= SSH_SETTLE_QUIET)
        {
            SshBlocksAction::Inject
        } else {
            SshBlocksAction::Wait
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum SshSettingsMsg {
    Name(String),
    Host(String),
    User(String),
    Port(String),
    Identity(String),
    AutoBlocks(bool),
    GlobalAutoBlocks(bool),
    PickIdentity,
    IdentityPicked(Option<PathBuf>),
    Save,
    Edit(usize),
    Connect(usize),
    Remove(usize),
    Cancel,
}

/// Campos do formulário, como texto digitado.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SshForm {
    /// Índice da conexão em edição; `None` cadastra uma nova.
    pub editing: Option<usize>,
    pub name: String,
    pub host: String,
    pub user: String,
    pub port: String,
    pub identity: String,
    pub auto_enable_blocks: bool,
    pub error: Option<String>,
}

impl SshForm {
    fn from_host(index: usize, host: &SavedSshHost) -> Self {
        Self {
            editing: Some(index),
            name: host.name.clone(),
            host: host.host.clone(),
            user: host.user.clone().unwrap_or_default(),
            port: host.port.map(|p| p.to_string()).unwrap_or_default(),
            identity: host.identity_file.clone().unwrap_or_default(),
            auto_enable_blocks: host.auto_enable_blocks,
            error: None,
        }
    }

    fn is_blank(&self) -> bool {
        self.editing.is_none()
            && !self.auto_enable_blocks
            && [
                &self.name,
                &self.host,
                &self.user,
                &self.port,
                &self.identity,
            ]
            .iter()
            .all(|v| v.trim().is_empty())
    }
}

/// Valida o formulário e devolve a conexão pronta para salvar.
pub(crate) fn form_to_host(
    form: &SshForm,
    existing: &[SavedSshHost],
) -> Result<SavedSshHost, String> {
    if form.host.trim().is_empty() {
        return Err(tr("Informe o endereço do servidor").to_string());
    }
    let port = match form.port.trim() {
        "" => None,
        raw => match raw.parse::<u16>() {
            Ok(p) if p > 0 => Some(p),
            _ => return Err(tr("A porta precisa ser um número de 1 a 65535").to_string()),
        },
    };
    let host = SavedSshHost {
        name: form.name.clone(),
        host: form.host.clone(),
        user: Some(form.user.clone()),
        port,
        identity_file: Some(form.identity.clone()),
        auto_enable_blocks: form.auto_enable_blocks,
    }
    .sanitized()
    .ok_or_else(|| tr("Endereço ou usuário com espaços ou caracteres inválidos").to_string())?;

    let duplicate = existing.iter().enumerate().any(|(i, h)| {
        Some(i) != form.editing && h.name.trim().eq_ignore_ascii_case(host.name.trim())
    });
    if duplicate {
        return Err(trf(
            "Já existe uma conexão chamada \"{name}\"",
            &[("name", &host.name)],
        ));
    }
    Ok(host)
}

/// Insere a conexão nova ou substitui a que está em edição.
pub(crate) fn upsert_host(
    hosts: &mut Vec<SavedSshHost>,
    editing: Option<usize>,
    host: SavedSshHost,
) {
    match editing {
        Some(i) if i < hosts.len() => hosts[i] = host,
        _ => hosts.push(host),
    }
}

/// Texto da linha de detalhe: `usuario@host:porta`.
pub(crate) fn host_detail(host: &SavedSshHost) -> String {
    let mut out = String::new();
    if let Some(user) = &host.user {
        out.push_str(user);
        out.push('@');
    }
    out.push_str(&host.host);
    if let Some(port) = host.port {
        out.push_str(&format!(":{port}"));
    }
    out
}

impl OrbitApp {
    pub(super) fn handle_ssh_settings(&mut self, msg: SshSettingsMsg) -> Task<Message> {
        let form = &mut self.ssh_form;
        match msg {
            SshSettingsMsg::Name(v) => form.name = v,
            SshSettingsMsg::Host(v) => form.host = v,
            SshSettingsMsg::User(v) => form.user = v,
            SshSettingsMsg::Port(v) => form.port = v,
            SshSettingsMsg::Identity(v) => form.identity = v,
            SshSettingsMsg::AutoBlocks(on) => form.auto_enable_blocks = on,
            SshSettingsMsg::GlobalAutoBlocks(on) => {
                if self.config.ssh_auto_blocks != on {
                    self.config.ssh_auto_blocks = on;
                    self.persist_config();
                    self.refresh_ssh_targets();
                }
                return Task::none();
            }
            SshSettingsMsg::PickIdentity => {
                return Task::perform(pick_identity_file(), |path| {
                    Message::SshSettings(SshSettingsMsg::IdentityPicked(path))
                });
            }
            SshSettingsMsg::IdentityPicked(Some(path)) => {
                form.identity = path.display().to_string();
            }
            SshSettingsMsg::IdentityPicked(None) => {}
            SshSettingsMsg::Save => {
                match form_to_host(form, &self.config.ssh_hosts) {
                    Ok(host) => {
                        upsert_host(&mut self.config.ssh_hosts, form.editing, host);
                        *form = SshForm::default();
                        self.persist_config();
                        self.refresh_ssh_targets();
                    }
                    Err(err) => form.error = Some(err),
                }
                return Task::none();
            }
            SshSettingsMsg::Edit(i) => {
                if let Some(host) = self.config.ssh_hosts.get(i) {
                    *form = SshForm::from_host(i, host);
                }
                return Task::none();
            }
            SshSettingsMsg::Connect(i) => {
                if let Some(name) = self.config.ssh_hosts.get(i).map(|h| h.name.clone()) {
                    self.refresh_ssh_targets();
                    self.close_settings();
                    self.connect_ssh(&name);
                }
                return Task::none();
            }
            SshSettingsMsg::Remove(i) => {
                if i < self.config.ssh_hosts.len() {
                    self.config.ssh_hosts.remove(i);
                    // A edição em andamento aponta para índices antigos.
                    *form = SshForm::default();
                    self.persist_config();
                    self.refresh_ssh_targets();
                }
                return Task::none();
            }
            SshSettingsMsg::Cancel => {
                *form = SshForm::default();
                return Task::none();
            }
        }
        form.error = None;
        Task::none()
    }

    pub(super) fn view_ssh_settings(&self) -> Element<'_, Message> {
        let tokens = self.active_tokens;
        let form = &self.ssh_form;
        let msg = Message::SshSettings;

        let mut list = column![].spacing(4);
        if self.config.ssh_hosts.is_empty() {
            list = list.push(
                ui_text(tr("Nenhuma conexão salva."), tokens)
                    .size(11)
                    .color(tokens.text_muted),
            );
        }
        for (i, host) in self.config.ssh_hosts.iter().enumerate() {
            let editing = form.editing == Some(i);
            let mut entry = row![
                icons::icon(Icon::Terminal, 13.0, tokens.accent),
                ui_text(host.name.clone(), tokens)
                    .size(12)
                    .font(tokens.font_medium())
                    .color(tokens.text_primary),
                text(host_detail(host))
                    .size(11)
                    .font(iced::Font::with_name("JetBrains Mono"))
                    .color(tokens.text_muted)
                    .width(Length::Fill),
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            if host.auto_enable_blocks {
                entry = entry.push(
                    ui_text(tr("blocos"), tokens)
                        .size(10)
                        .color(tokens.text_muted),
                );
            }
            entry = entry
                .push(
                    button(ui_text(tr("Conectar"), tokens).size(11))
                        .padding([3, 8])
                        .style(theme::secondary_button)
                        .on_press(msg(SshSettingsMsg::Connect(i))),
                )
                .push(
                    button(icons::icon(
                        Icon::Edit,
                        12.0,
                        if editing {
                            tokens.accent
                        } else {
                            tokens.text_muted
                        },
                    ))
                    .padding([4, 6])
                    .style(theme::icon_ghost_button)
                    .on_press(msg(SshSettingsMsg::Edit(i))),
                )
                .push(
                    button(icons::icon(Icon::Trash, 12.0, tokens.text_muted))
                        .padding([4, 6])
                        .style(theme::icon_ghost_button)
                        .on_press(msg(SshSettingsMsg::Remove(i))),
                );
            list = list.push(
                container(entry)
                    .padding([6, 8])
                    .width(Length::Fill)
                    .style(theme::shortcut_badge),
            );
        }

        let field = |placeholder: &str, value: &str, on: fn(String) -> SshSettingsMsg| {
            text_input(placeholder, value)
                .on_input(move |v| Message::SshSettings(on(v)))
                .on_submit(Message::SshSettings(SshSettingsMsg::Save))
                .font(tokens.font_regular())
                .padding([7, 10])
                .size(13)
                .style(theme::command_input_style)
        };

        let first_line = row![
            field(tr("Nome"), &form.name, SshSettingsMsg::Name).width(Length::FillPortion(3)),
            field(tr("Endereço"), &form.host, SshSettingsMsg::Host).width(Length::FillPortion(4)),
            field(tr("Usuário"), &form.user, SshSettingsMsg::User).width(Length::FillPortion(3)),
            field(tr("Porta"), &form.port, SshSettingsMsg::Port).width(Length::Fixed(72.0)),
        ]
        .spacing(6);

        let save_label = if form.editing.is_some() {
            tr("Salvar")
        } else {
            tr("Adicionar")
        };
        let mut second_line = row![
            field(
                tr("Chave privada (opcional)"),
                &form.identity,
                SshSettingsMsg::Identity
            )
            .width(Length::Fill),
            button(
                row![
                    icons::icon(Icon::FolderOpen, 12.0, tokens.text_secondary),
                    ui_text(tr("Arquivo..."), tokens).size(11),
                ]
                .spacing(5)
                .align_y(Alignment::Center),
            )
            .padding([6, 10])
            .style(theme::secondary_button)
            .on_press(msg(SshSettingsMsg::PickIdentity)),
            button(ui_text(save_label, tokens).size(11))
                .padding([6, 10])
                .style(theme::secondary_button)
                .on_press(msg(SshSettingsMsg::Save)),
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        if !form.is_blank() {
            second_line = second_line.push(
                button(ui_text(tr("Cancelar"), tokens).size(11))
                    .padding([6, 10])
                    .style(theme::icon_ghost_button)
                    .on_press(msg(SshSettingsMsg::Cancel)),
            );
        }

        let global_auto_blocks = row![
            ui_text(tr("Ativar blocos automaticamente em sessões SSH"), tokens)
                .size(12)
                .color(tokens.text_primary)
                .width(Length::Fill),
            toggler(self.config.ssh_auto_blocks)
                .size(18)
                .on_toggle(|on| Message::SshSettings(SshSettingsMsg::GlobalAutoBlocks(on))),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        let host_auto_blocks = row![
            ui_text(tr("Ativar blocos automaticamente neste host"), tokens)
                .size(11)
                .color(tokens.text_secondary)
                .width(Length::Fill),
            toggler(form.auto_enable_blocks)
                .size(16)
                .on_toggle(|on| Message::SshSettings(SshSettingsMsg::AutoBlocks(on))),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        let mut col = column![
            settings_ui::section_title(tr("Conexões SSH"), tokens),
            global_auto_blocks,
            list,
            first_line,
            second_line,
            host_auto_blocks,
            ui_text(
                tr("Senhas não são guardadas: a autenticação fica com o ssh (chave, agente ou senha digitada na hora). Hosts do ~/.ssh/config aparecem na paleta sem cadastro."),
                tokens,
            )
            .size(11)
            .color(tokens.text_muted),
        ]
        .spacing(8);
        if let Some(err) = &form.error {
            col = col.push(ui_text(err.clone(), tokens).size(11).color(tokens.warning));
        }

        container(col)
            .padding(12)
            .width(Length::Fill)
            .style(theme::settings_section_card)
            .into()
    }
}

async fn pick_identity_file() -> Option<PathBuf> {
    let mut dialog = rfd::AsyncFileDialog::new().set_title(tr("Selecionar chave privada SSH"));
    if let Some(dir) =
        orbit_core::ssh::user_ssh_config_path().and_then(|p| p.parent().map(Path::to_path_buf))
    {
        if dir.is_dir() {
            dialog = dialog.set_directory(dir);
        }
    }
    dialog
        .pick_file()
        .await
        .map(|handle| handle.path().to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(name: &str, host: &str, user: &str, port: &str) -> SshForm {
        SshForm {
            name: name.into(),
            host: host.into(),
            user: user.into(),
            port: port.into(),
            ..SshForm::default()
        }
    }

    #[test]
    fn validates_required_host_and_port_range() {
        assert!(form_to_host(&form("x", " ", "", ""), &[]).is_err());
        assert!(form_to_host(&form("x", "srv", "", "0"), &[]).is_err());
        assert!(form_to_host(&form("x", "srv", "", "70000"), &[]).is_err());
        assert!(form_to_host(&form("x", "srv", "", "abc"), &[]).is_err());
        let ok = form_to_host(&form("", " srv.local ", " ana ", "2222"), &[]).unwrap();
        assert_eq!(ok.name, "srv.local");
        assert_eq!(ok.host, "srv.local");
        assert_eq!(ok.user.as_deref(), Some("ana"));
        assert_eq!(ok.port, Some(2222));
        assert_eq!(ok.identity_file, None);
    }

    #[test]
    fn rejects_option_injection_and_duplicate_names() {
        assert!(form_to_host(&form("x", "-oProxyCommand=x", "", ""), &[]).is_err());
        assert!(form_to_host(&form("x", "srv", "a b", ""), &[]).is_err());
        let existing = vec![form_to_host(&form("Prod", "srv", "", ""), &[]).unwrap()];
        assert!(form_to_host(&form("prod", "other", "", ""), &existing).is_err());
        let mut editing = form("prod", "other", "", "");
        editing.editing = Some(0);
        assert!(form_to_host(&editing, &existing).is_ok());
    }

    #[test]
    fn upsert_replaces_edited_entry_and_appends_new_one() {
        let a = form_to_host(&form("a", "a.host", "", ""), &[]).unwrap();
        let b = form_to_host(&form("b", "b.host", "", ""), &[]).unwrap();
        let mut hosts = vec![a];
        upsert_host(&mut hosts, None, b.clone());
        assert_eq!(hosts.len(), 2);
        let c = form_to_host(&form("c", "c.host", "root", "22"), &[]).unwrap();
        upsert_host(&mut hosts, Some(0), c.clone());
        assert_eq!(hosts, vec![c.clone(), b]);
        assert_eq!(host_detail(&c), "root@c.host:22");
    }

    #[test]
    fn edit_form_round_trips_a_saved_host() {
        let mut f_in = form("dev", "dev.box", "me", "2200");
        f_in.auto_enable_blocks = true;
        let host = form_to_host(&f_in, &[]).unwrap();
        assert!(host.auto_enable_blocks);
        let f = SshForm::from_host(3, &host);
        assert_eq!(f.editing, Some(3));
        assert_eq!(f.port, "2200");
        assert!(f.auto_enable_blocks);
        assert!(!f.is_blank());
        assert!(SshForm::default().is_blank());
    }

    #[test]
    fn looks_like_remote_shell_prompt_matches_idle_prompts_and_rejects_menus_2fa_and_typed_text() {
        for ok in [
            "caio@srv:~$ ",
            "root@srv:/etc# ",
            "caio@mac ~ % ",
            "[caio@srv ~]$ ",
            "bash-5.1$ ",
            "user@host> ",
            "$ ",
            "# ",
        ] {
            assert!(
                looks_like_remote_shell_prompt(ok, false),
                "expected valid prompt: {ok:?}"
            );
        }
        // Algo digitado depois do cursor nunca é prompt ocioso.
        assert!(!looks_like_remote_shell_prompt("caio@srv:~$ ", true));
        for bad in [
            "",
            "   ",
            "caio@srv:~$ ls",
            "Verification code: ",
            "Passcode: ",
            "One-time code: ",
            "Select option (1-3): ",
            "Press Enter to continue",
            "caio@srv's password: ",
            "Are you sure you want to continue connecting (yes/no)?",
            "#####",
            "$$$$",
            "<div>",
            "-->",
            "fn foo() ->",
            "match x =>",
            ">>> ",
        ] {
            assert!(
                !looks_like_remote_shell_prompt(bad, false),
                "should not look like idle shell prompt: {bad:?}"
            );
        }
    }

    #[test]
    fn pending_ssh_blocks_waits_for_remote_prompt_and_pauses_timeout_during_credentials() {
        let t0 = Instant::now();
        let prompt_ready = SshBlocksPollInput {
            credential_prompt_active: false,
            is_alt_screen: false,
            cursor_line_is_prompt: true,
        };
        let mut state = PendingSshBlocks::WaitingForLaunch;
        assert_eq!(state.poll(t0, prompt_ready), SshBlocksAction::Wait);

        state.on_ssh_launched(t0);
        assert!(state.should_cancel_on_command_finished());
        // Sem OSC 133;C local (`after_command_exec == false`), nunca injeta (ex.: cmd.exe / ssh falhou).
        state.on_pty_output(t0 + StdDuration::from_secs(2), false, true);
        assert_eq!(
            state.poll(t0 + StdDuration::from_secs(5), prompt_ready),
            SshBlocksAction::Wait
        );

        // OSC 133;C confirma início do `ssh`.
        state.on_command_executed();
        assert_eq!(
            state.poll(t0 + StdDuration::from_secs(6), prompt_ready),
            SshBlocksAction::Wait
        );

        // Prompt de senha/2FA pausa a injeção e pausa o timeout de 90 s.
        state.on_pty_output(t0 + StdDuration::from_secs(7), true, true);
        // Digitar a senha/código 2FA enquanto pausado NÃO cancela.
        assert!(!state.on_user_input(b"123456\r", true));
        assert!(!state.on_user_input(b"789\r", false));
        // Mesmo após 120 s digitando 2FA, o timeout não dispara.
        assert_eq!(
            state.poll(
                t0 + StdDuration::from_secs(127),
                SshBlocksPollInput {
                    credential_prompt_active: true,
                    is_alt_screen: false,
                    cursor_line_is_prompt: false,
                },
            ),
            SshBlocksAction::Wait
        );
        // Quebra de linha logo após Enter na senha não conta como prompt remoto.
        state.on_pty_output(t0 + StdDuration::from_secs(128), false, false);
        assert_eq!(
            state.poll(t0 + StdDuration::from_secs(130), prompt_ready),
            SshBlocksAction::Wait
        );

        // Após autenticar, chega o prompt remoto e estabiliza.
        let prompt_at = t0 + StdDuration::from_secs(131);
        state.on_pty_output(prompt_at, false, true);
        assert_eq!(
            state.poll(prompt_at + StdDuration::from_millis(500), prompt_ready),
            SshBlocksAction::Wait
        );
        assert_eq!(
            state.poll(prompt_at + SSH_SETTLE_QUIET, prompt_ready),
            SshBlocksAction::Inject
        );

        // Timeout conta apenas o tempo fora de credencial e cancela ao atingir 90 s.
        assert_eq!(
            state.poll(prompt_at + SSH_WAIT_TIMEOUT, prompt_ready),
            SshBlocksAction::Cancel
        );
    }

    #[test]
    fn pending_ssh_blocks_blocks_alt_screen_menus_and_cancels_on_user_typing() {
        let t0 = Instant::now();
        let mut state = PendingSshBlocks::WaitingForLaunch;
        // Digitar antes mesmo de lançar `ssh` cancela.
        assert!(state.on_user_input(b"l", false));

        state.on_ssh_launched(t0);
        state.on_command_executed();
        let out_at = t0 + StdDuration::from_secs(2);
        state.on_pty_output(out_at, false, true);

        // Em tela alternativa (vim/tmux/menu TUI), nunca injeta e zera `saw_output`.
        assert_eq!(
            state.poll(
                out_at + SSH_SETTLE_QUIET,
                SshBlocksPollInput {
                    credential_prompt_active: false,
                    is_alt_screen: true,
                    cursor_line_is_prompt: true,
                },
            ),
            SshBlocksAction::Wait
        );
        // Mesmo saindo da tela alternativa, exige nova saída + prompt antes de injetar.
        assert_eq!(
            state.poll(
                out_at + SSH_SETTLE_QUIET + StdDuration::from_secs(2),
                SshBlocksPollInput {
                    credential_prompt_active: false,
                    is_alt_screen: false,
                    cursor_line_is_prompt: true,
                },
            ),
            SshBlocksAction::Wait
        );

        // Em menu ou 2FA (cursor_line_is_prompt == false), nunca injeta.
        let menu_at = out_at + StdDuration::from_secs(5);
        state.on_pty_output(menu_at, false, true);
        assert_eq!(
            state.poll(
                menu_at + SSH_SETTLE_QUIET,
                SshBlocksPollInput {
                    credential_prompt_active: false,
                    is_alt_screen: false,
                    cursor_line_is_prompt: false,
                },
            ),
            SshBlocksAction::Wait
        );

        // Qualquer digitação do usuário fora de credencial cancela imediatamente.
        assert!(state.on_user_input(b"ls", false));
        // Ctrl+C cancela mesmo durante prompt de credencial.
        state.on_pty_output(menu_at + StdDuration::from_secs(1), true, true);
        assert!(state.on_user_input(&[0x03], true));
    }
}
