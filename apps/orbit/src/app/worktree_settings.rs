//! Preparo das worktrees novas ([`orbit_core::worktree_setup`]): o cartão em Configurações >
//! Agentes, o resumo no iniciador de agentes e o terminal que roda o comando escolhido.

use super::*;
use iced::widget::{column, row};
use orbit_core::worktree_setup::{self, WorktreeSetup, DEFAULT_COPY};

#[derive(Debug, Clone)]
pub(crate) enum WorktreeMsg {
    Copy(String),
    Command(String),
    /// Volta à lista padrão de arquivos.
    DefaultCopy,
    /// Abre Configurações > Agentes a partir do iniciador.
    OpenSettings,
    /// A worktree criada no painel Git recebeu os arquivos.
    Copied {
        worktree: PathBuf,
        command: Option<String>,
        files: Vec<String>,
    },
}

/// Repositório do projeto ativo, lido ao abrir as Configurações ou o iniciador.
#[derive(Debug, Clone, Default)]
pub(crate) struct WorktreeProject {
    /// Pasta principal do repositório; `None` fora de um repositório.
    root: Option<PathBuf>,
    suggestion: Option<&'static str>,
}

fn key(root: &Path) -> String {
    root.to_string_lossy().into_owned()
}

impl OrbitApp {
    pub(super) fn refresh_worktree_project(&mut self) {
        let root = self
            .active_workspace()
            .and_then(|w| worktree_setup::main_repo_root(&w.cwd));
        self.worktree_project = WorktreeProject {
            suggestion: root.as_deref().and_then(worktree_setup::suggest_command),
            root,
        };
    }

    /// Preparo escolhido para o repositório que contém `dir`, ou o padrão.
    pub(super) fn worktree_setup_for(&self, dir: &Path) -> WorktreeSetup {
        worktree_setup::main_repo_root(dir)
            .and_then(|root| self.config.worktree_setup.get(&key(&root)).cloned())
            .unwrap_or_default()
    }

    pub(super) fn handle_worktree_settings(&mut self, msg: WorktreeMsg) -> Task<Message> {
        let edit = |setup: &mut WorktreeSetup| match &msg {
            WorktreeMsg::Copy(v) => setup.copy = Some(v.clone()),
            WorktreeMsg::Command(v) => setup.command = v.clone(),
            WorktreeMsg::DefaultCopy => setup.copy = None,
            _ => {}
        };
        match &msg {
            WorktreeMsg::OpenSettings => {
                let task = self.open_settings();
                self.settings_section = SettingsSection::Agents;
                // O cartão é um dos últimos da seção.
                return Task::batch([
                    task,
                    scrollable::snap_to(
                        scrollable::Id::new(SETTINGS_BODY_SCROLL),
                        scrollable::RelativeOffset::END,
                    ),
                ]);
            }
            WorktreeMsg::Copied {
                worktree,
                command,
                files,
            } => {
                if let Some(command) = command {
                    self.open_worktree_setup(worktree.clone(), command);
                }
                if let Some(done) = setup_notice(files, command.as_deref()) {
                    self.block_notice = Some(done);
                }
            }
            _ => {
                let Some(root) = self.worktree_project.root.clone() else {
                    return Task::none();
                };
                let map = &mut self.config.worktree_setup;
                let setup = map.entry(key(&root)).or_default();
                edit(setup);
                if setup.is_default() {
                    map.remove(&key(&root));
                }
                self.persist_config();
            }
        }
        Task::none()
    }

    /// Worktree criada no painel Git: leva os arquivos e roda o comando do repositório.
    pub(super) fn finish_new_worktree(&self, root: PathBuf, worktree: PathBuf) -> Task<Message> {
        let setup = self.worktree_setup_for(&root);
        let command = setup.command().map(str::to_string);
        let to = worktree.clone();
        Task::perform(
            git_panel::run_blocking(move || {
                worktree_setup::copy_files(&root, &to, setup.copy_text())
            }),
            move |files| {
                Message::WorktreeSettings(WorktreeMsg::Copied {
                    worktree: worktree.clone(),
                    command: command.clone(),
                    files: files.unwrap_or_default(),
                })
            },
        )
    }

    /// Roda o comando de preparo num terminal próprio, à vista, na raiz da worktree.
    pub(super) fn open_worktree_setup(&mut self, worktree: PathBuf, command: &str) {
        let Some((sid, fallback_title)) =
            self.create_session_in_active_workspace_with_cwd(SessionKind::Shell, Some(worktree))
        else {
            return;
        };
        self.workspace_tabs
            .entry(self.active_workspace)
            .or_default()
            .open_tab(sid, fallback_title);
        self.session_titles
            .insert(sid, trf("preparo: {command}", &[("command", &command)]));
        // Digitado quando o shell já desenhou o prompt (ver flush_pending_agent_input).
        self.pending_agent_input
            .insert(sid, (format!("{command}\r").into_bytes(), Instant::now()));
        self.sync_terminal_focus();
        self.persist_state();
    }

    /// Resumo do preparo no iniciador, com o atalho para ajustar.
    pub(super) fn view_worktree_summary(&self) -> Option<Element<'_, Message>> {
        let root = self.worktree_project.root.as_deref()?;
        let tokens = self.active_tokens;
        let default = WorktreeSetup::default();
        let setup = self
            .config
            .worktree_setup
            .get(&key(root))
            .unwrap_or(&default);
        Some(
            row![
                ui_text(summary(setup), tokens)
                    .size(11)
                    .color(tokens.text_muted)
                    .width(Length::Fill),
                button(ui_text(tr("Mudar"), tokens).size(11))
                    .padding([3, 8])
                    .style(theme::secondary_button)
                    .on_press(Message::WorktreeSettings(WorktreeMsg::OpenSettings)),
            ]
            .spacing(10)
            .padding(Padding {
                left: 28.0,
                right: 4.0,
                ..Padding::ZERO
            })
            .align_y(Alignment::Center)
            .into(),
        )
    }

    pub(super) fn view_worktree_settings(&self) -> Element<'_, Message> {
        let tokens = self.active_tokens;
        let help = |label: String| ui_text(label, tokens).size(11).color(tokens.text_muted);
        let mut card = column![
            ui_text(tr("WORKTREES NOVAS"), tokens)
                .size(11)
                .font(tokens.font_medium())
                .color(tokens.text_muted),
            help(
                tr("Quando você isola um agente ou cria uma worktree no painel Git, o Orbit leva junto os arquivos locais, como o .env, e roda o comando que você escolher.")
                    .into()
            ),
        ]
        .spacing(10);
        let Some(root) = &self.worktree_project.root else {
            card = card.push(help(
                tr("O projeto aberto não é um repositório git.").to_string(),
            ));
            return section(card.into());
        };
        let stored = self.config.worktree_setup.get(&key(root));
        let copy = stored.map_or(DEFAULT_COPY, WorktreeSetup::copy_text);
        let command = stored.map_or("", |s| s.command.as_str());
        let mono = self.appearance.font_for_style(false, false);
        let input = |placeholder: &str, value: &str, on: fn(String) -> WorktreeMsg| {
            text_input(placeholder, value)
                .on_input(move |v| Message::WorktreeSettings(on(v)))
                .font(mono)
                .size(12)
                .padding([6, 8])
                .style(theme::command_input_style)
        };
        let small = |label: String, msg: WorktreeMsg| {
            button(ui_text(label, tokens).size(12))
                .padding([6, 10])
                .style(theme::secondary_button)
                .on_press(Message::WorktreeSettings(msg))
        };
        let label = |t: &'static str| {
            ui_text(t, tokens)
                .size(12)
                .color(tokens.text_secondary)
                .width(Length::Fixed(110.0))
        };
        let suggestion = self
            .worktree_project
            .suggestion
            .filter(|_| command.trim().is_empty());
        card = card
            .push(help(trf(
                "Vale para {root}",
                &[("root", &root.display())],
            )))
            .push(
                row![
                    label(tr("Copiar")),
                    input(tr("nenhum arquivo"), copy, WorktreeMsg::Copy)
                ]
                .push_maybe(
                    stored
                        .is_some_and(|s| s.copy.is_some())
                        .then(|| small(tr("Padrão").into(), WorktreeMsg::DefaultCopy)),
                )
                .spacing(10)
                .align_y(Alignment::Center),
            )
            .push(help(
                tr("Separe por vírgulas; * vale por qualquer texto. Só entram arquivos que o git ignora, e nada que já exista na worktree é trocado.")
                    .into(),
            ))
            .push(
                row![
                    label(tr("Rodar")),
                    input(tr("nenhum comando"), command, WorktreeMsg::Command)
                ]
                .push_maybe(suggestion.map(|cmd| {
                    small(
                        trf("Usar {command}", &[("command", &cmd)]),
                        WorktreeMsg::Command(cmd.to_string()),
                    )
                }))
                .spacing(10)
                .align_y(Alignment::Center),
            )
            .push(help(
                tr("Roda num terminal próprio na worktree, ao lado do agente. Fica só no seu computador.")
                    .into(),
            ));
        section(card.into())
    }
}

fn section(content: Element<'_, Message>) -> Element<'_, Message> {
    container(content)
        .width(Length::Fill)
        .padding(12)
        .style(theme::settings_section_card)
        .into()
}

/// `Copia .env, .envrc e roda npm ci na worktree nova.`
fn summary(setup: &WorktreeSetup) -> String {
    let copy = setup.copy_text().trim();
    match (copy.is_empty(), setup.command()) {
        (true, None) => tr("Nada é copiado nem roda na worktree nova.").to_string(),
        (true, Some(command)) => trf("Roda {command} na worktree nova.", &[("command", &command)]),
        (false, None) => trf("Copia {files}, se existirem.", &[("files", &copy)]),
        (false, Some(command)) => trf(
            "Copia {files}, se existirem, e roda {command}.",
            &[("files", &copy), ("command", &command)],
        ),
    }
}

/// O que foi feito, para o aviso; `None` se não havia nada a fazer.
pub(super) fn setup_notice(files: &[String], command: Option<&str>) -> Option<String> {
    let names = match files {
        [] => None,
        [a] => Some(a.clone()),
        [a, b] => Some(trf("{a} e {b}", &[("a", a), ("b", b)])),
        [a, rest @ ..] => Some(trf(
            "{a} e mais {n} arquivos",
            &[("a", a), ("n", &rest.len())],
        )),
    };
    match (names, command) {
        (None, None) => None,
        (Some(files), None) => Some(trf("Copiei {files}", &[("files", &files)])),
        (None, Some(command)) => Some(trf("Rodando {command}", &[("command", &command)])),
        (Some(files), Some(command)) => Some(trf(
            "Copiei {files}; rodando {command}",
            &[("files", &files), ("command", &command)],
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notice_names_what_was_copied_and_run() {
        let f = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        assert_eq!(setup_notice(&[], None), None);
        assert_eq!(
            setup_notice(&f(&[".env"]), None).as_deref(),
            Some("Copiei .env")
        );
        assert_eq!(
            setup_notice(&f(&[".env", "web/.env"]), Some("npm ci")).as_deref(),
            Some("Copiei .env e web/.env; rodando npm ci")
        );
        assert_eq!(
            setup_notice(&f(&["a", "b", "c"]), None).as_deref(),
            Some("Copiei a e mais 2 arquivos")
        );
    }

    #[test]
    fn summary_tells_when_nothing_happens() {
        let mut setup = WorktreeSetup::default();
        assert_eq!(
            summary(&setup),
            format!("Copia {DEFAULT_COPY}, se existirem.")
        );
        setup.copy = Some(" ".into());
        assert_eq!(summary(&setup), "Nada é copiado nem roda na worktree nova.");
        setup.command = "npm ci".into();
        assert_eq!(summary(&setup), "Roda npm ci na worktree nova.");
    }
}
