//! Janela que desfaz um pedido a um agente.
//!
//! À esquerda, os pedidos que mudaram arquivos, do mais novo ao mais antigo. À direita, o que
//! desfazer o escolhido faz com cada arquivo, com a diferença do arquivo em foco. Nada muda
//! até o botão ser apertado, e o próprio desfazer pode ser desfeito. As regras ficam em
//! [`orbit_core::request_undo`].

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

use chrono::Utc;
use iced::keyboard::key::Named;
use iced::keyboard::{self, Key};
use iced::widget::{
    button, checkbox, column, container, horizontal_rule, horizontal_space, row, scrollable, text,
    vertical_rule, Column,
};
use iced::{event, Alignment, Background, Color, Element, Event, Font, Length, Task};
use orbit_core::git::{DiffLineKind, FileDiff, GitError};
use orbit_core::request_undo::{
    action_label, Entry, Plan, PlanFile, Report, Shared, UndoError, UndoRepo,
};
use uuid::Uuid;

use crate::git_panel::run_blocking;
use crate::history_search::ago;
use crate::i18n::{tr, trf};
use crate::icons::{self, Icon};
use crate::theme::{self, ThemeTokens};

/// Linhas de diferença desenhadas.
const MAX_DIFF_ROWS: usize = 400;
/// Arquivos desenhados; os outros contam no total.
const MAX_FILE_ROWS: usize = 300;

/// Abas de agente abertas, e se cada uma está trabalhando.
pub type Live = HashMap<Uuid, bool>;

#[derive(Debug, Clone)]
pub enum Msg {
    Loaded(Uuid, Result<(UndoRepo, Vec<Entry>), UndoError>),
    Pick(Uuid),
    Move(isize),
    Planned(Uuid, Box<Result<Plan, UndoError>>),
    Toggle(String),
    All(bool),
    Focus(String),
    Previewed(Uuid, String, Result<FileDiff, UndoError>),
    Undo,
    Undone(Uuid, Result<Report, UndoError>),
    Close,
    Noop,
}

/// O que o app faz depois de uma mensagem.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    None,
    Closed,
    FilesChanged,
}

#[derive(Default)]
pub struct UndoPanel {
    open: bool,
    /// Muda a cada abertura e a cada recarga: respostas antigas são ignoradas.
    ticket: Uuid,
    enabled: bool,
    loading: bool,
    undoing: bool,
    base: PathBuf,
    cwd: PathBuf,
    repo: Option<UndoRepo>,
    entries: Vec<Entry>,
    selected: Option<Uuid>,
    plan: Option<Plan>,
    picked: BTreeSet<String>,
    focused: Option<String>,
    diff: Option<FileDiff>,
    live: Live,
    done: Option<Report>,
    error: Option<String>,
}

impl UndoPanel {
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Abre com os pedidos do repositório que contém `cwd`.
    pub fn open(&mut self, base: PathBuf, cwd: PathBuf, live: Live, enabled: bool) -> Task<Msg> {
        *self = Self {
            open: true,
            enabled,
            base,
            cwd,
            live,
            ..Self::default()
        };
        self.load()
    }

    pub fn close(&mut self) {
        *self = Self::default();
    }

    fn load(&mut self) -> Task<Msg> {
        self.loading = true;
        self.ticket = Uuid::new_v4();
        let (ticket, base, cwd) = (self.ticket, self.base.clone(), self.cwd.clone());
        Task::perform(
            run_blocking(move || {
                let repo = UndoRepo::open(&base, &cwd)?;
                let entries = repo.list()?;
                Ok((repo, entries))
            }),
            move |result| Msg::Loaded(ticket, result.unwrap_or(Err(UndoError::NotFound))),
        )
    }

    fn select(&mut self, id: Uuid) -> Task<Msg> {
        self.selected = Some(id);
        self.plan = None;
        self.picked.clear();
        self.focused = None;
        self.diff = None;
        let Some(repo) = self.repo.clone() else {
            return Task::none();
        };
        Task::perform(run_blocking(move || repo.plan(id)), move |plan| {
            Msg::Planned(id, Box::new(plan.unwrap_or(Err(UndoError::NotFound))))
        })
    }

    fn focus(&mut self, path: &str) -> Task<Msg> {
        self.focused = Some(path.to_string());
        self.diff = None;
        let file = self
            .plan
            .as_ref()
            .and_then(|p| p.files.iter().find(|f| f.path == path));
        let (Some(repo), Some(file), Some(id)) = (self.repo.clone(), file.cloned(), self.selected)
        else {
            return Task::none();
        };
        let path = path.to_string();
        Task::perform(run_blocking(move || repo.preview(&file)), move |diff| {
            Msg::Previewed(id, path.clone(), diff.unwrap_or(Err(UndoError::NotFound)))
        })
    }

    /// Quantos desfazeres separam o registro do pedido: um desfazer de um desfazer refaz.
    fn depth(&self, id: Uuid) -> usize {
        let of = |id| {
            self.entries
                .iter()
                .find(|e| e.record.id == id)?
                .record
                .undo_of
        };
        std::iter::successors(of(id), |id| of(*id)).count()
    }

    /// O agente do pedido escolhido ainda está nele.
    fn working(&self) -> bool {
        self.plan
            .as_ref()
            .is_some_and(|p| self.is_working(&p.record.session, p.record.after.is_none()))
    }

    fn is_working(&self, session: &Uuid, open: bool) -> bool {
        open && self.live.get(session).copied().unwrap_or(false)
    }

    /// O Orbit não viu o fim do pedido: o que veio depois pode ser da pessoa.
    fn unfinished(&self) -> bool {
        self.plan.as_ref().is_some_and(|p| {
            let record = &p.record;
            let gone = || !self.live.contains_key(&record.session);
            record.interrupted || (record.after.is_none() && gone())
        })
    }

    pub fn update(&mut self, msg: Msg, live: Live) -> (Outcome, Task<Msg>) {
        if !self.open {
            return (Outcome::None, Task::none());
        }
        self.live = live;
        let task = match msg {
            Msg::Loaded(ticket, result) if ticket == self.ticket => {
                self.loading = false;
                match result {
                    Ok((repo, entries)) => {
                        self.repo = Some(repo);
                        self.entries = entries;
                        let keep = self
                            .selected
                            .filter(|id| self.entries.iter().any(|e| e.record.id == *id));
                        match keep.or_else(|| self.entries.first().map(|e| e.record.id)) {
                            Some(id) => self.select(id),
                            None => Task::none(),
                        }
                    }
                    Err(UndoError::Git(GitError::NotARepository)) => {
                        self.error = Some(
                            tr("Esta pasta não é um repositório git, e o Orbit só guarda os pedidos feitos em um.")
                                .to_string(),
                        );
                        Task::none()
                    }
                    Err(err) => {
                        self.error = Some(err.to_string());
                        Task::none()
                    }
                }
            }
            Msg::Pick(id) if !self.undoing => {
                self.done = None;
                self.error = None;
                self.select(id)
            }
            Msg::Move(delta) if !self.undoing => {
                let at = self
                    .entries
                    .iter()
                    .position(|e| Some(e.record.id) == self.selected);
                let next = at.map(|at| at.saturating_add_signed(delta));
                match next.and_then(|i| self.entries.get(i)) {
                    Some(entry) if next != at => {
                        let id = entry.record.id;
                        self.done = None;
                        self.error = None;
                        self.select(id)
                    }
                    _ => Task::none(),
                }
            }
            Msg::Planned(id, result) if self.selected == Some(id) => match *result {
                Ok(plan) => {
                    self.plan = Some(plan);
                    let suspect = self.unfinished();
                    let plan = self.plan.as_ref().expect("acabou de entrar");
                    self.picked = plan
                        .files
                        .iter()
                        .filter(|f| f.default_on() && !suspect)
                        .map(|f| f.path.clone())
                        .collect();
                    match plan.files.first().map(|f| f.path.clone()) {
                        Some(path) => self.focus(&path),
                        None => Task::none(),
                    }
                }
                Err(err) => {
                    self.error = Some(err.to_string());
                    Task::none()
                }
            },
            Msg::Toggle(path) => {
                if !self.picked.remove(&path) {
                    self.picked.insert(path);
                }
                Task::none()
            }
            Msg::All(on) => {
                self.picked.clear();
                if on {
                    let files = self.plan.iter().flat_map(|p| &p.files);
                    self.picked
                        .extend(files.filter(|f| f.can_undo()).map(|f| f.path.clone()));
                }
                Task::none()
            }
            Msg::Focus(path) => self.focus(&path),
            Msg::Previewed(id, path, diff) => {
                if self.selected == Some(id) && self.focused.as_deref() == Some(&path) {
                    self.diff = Some(diff.unwrap_or_default());
                }
                Task::none()
            }
            Msg::Undo => self.undo(),
            Msg::Undone(ticket, result) if ticket == self.ticket => {
                self.undoing = false;
                match result {
                    Ok(report) => {
                        // O registro novo fica escolhido: apertar de novo volta atrás.
                        self.selected = report.record.or(self.selected);
                        self.done = Some(report);
                    }
                    Err(err) => self.error = Some(err.to_string()),
                }
                return (Outcome::FilesChanged, self.load());
            }
            Msg::Close => {
                self.close();
                return (Outcome::Closed, Task::none());
            }
            _ => Task::none(),
        };
        (Outcome::None, task)
    }

    fn undo(&mut self) -> Task<Msg> {
        if self.undoing || self.loading || self.picked.is_empty() || self.working() {
            return Task::none();
        }
        let (Some(repo), Some(plan)) = (self.repo.clone(), self.plan.clone()) else {
            return Task::none();
        };
        self.undoing = true;
        self.error = None;
        self.done = None;
        let (ticket, paths) = (self.ticket, self.picked.clone());
        Task::perform(
            run_blocking(move || repo.undo(&plan, &paths)),
            move |report| Msg::Undone(ticket, report.unwrap_or(Err(UndoError::NotFound))),
        )
    }

    pub fn view(&self, tokens: ThemeTokens, mono: Font) -> Element<'_, Msg> {
        let small = move |value: String, color: Color| {
            text(value)
                .size(11)
                .font(tokens.font_regular())
                .color(color)
        };
        let title = row![
            icons::icon(Icon::History, 15.0, tokens.accent),
            text(tr("Desfazer um pedido"))
                .size(15)
                .font(tokens.font_semibold())
                .color(tokens.text_primary),
            horizontal_space(),
            small(
                self.repo
                    .as_ref()
                    .map(|r| r.root().display().to_string())
                    .unwrap_or_default(),
                tokens.text_muted
            )
            .wrapping(text::Wrapping::None),
            button(icons::icon(Icon::Close, 13.0, tokens.text_muted))
                .padding([6, 6])
                .style(theme::icon_ghost_button)
                .on_press(Msg::Close),
        ]
        .spacing(10)
        .align_y(Alignment::Center);

        let body: Element<'_, Msg> = if self.entries.is_empty() {
            self.view_empty(tokens)
        } else {
            row![
                container(self.view_requests(tokens)).width(Length::Fixed(300.0)),
                vertical_rule(1).style(theme::subtle_rule),
                self.view_plan(tokens, mono),
            ]
            .spacing(12)
            .height(Length::Fixed(470.0))
            .into()
        };
        container(column![title, horizontal_rule(1).style(theme::subtle_rule), body].spacing(10))
            .padding(14)
            .width(Length::Fixed(1000.0))
            .style(theme::palette_card)
            .into()
    }

    fn view_empty(&self, tokens: ThemeTokens) -> Element<'_, Msg> {
        let line = |value: &str, size: u16, color: Color| {
            text(value.to_string())
                .size(size)
                .font(tokens.font_regular())
                .color(color)
        };
        let (title, hint) = match (&self.error, self.loading, self.enabled) {
            (Some(error), ..) => (error.as_str(), ""),
            (None, true, _) => (tr("Lendo os pedidos..."), ""),
            (None, false, false) => (
                tr("O Orbit não está guardando os pedidos"),
                tr("Ligue em Configurações > Agentes. Vale para as abas de agente abertas depois."),
            ),
            (None, false, true) => (
                tr("Nenhum pedido mudou arquivos nesta pasta"),
                tr("O Orbit guarda os pedidos feitos em abas de agente, por 7 dias. Os de antes desta versão não aparecem."),
            ),
        };
        container(
            column![
                line(title, 13, tokens.text_secondary),
                line(hint, 11, tokens.text_muted),
            ]
            .spacing(5)
            .align_x(Alignment::Center),
        )
        .padding([40, 16])
        .center_x(Length::Fill)
        .into()
    }

    fn view_requests(&self, tokens: ThemeTokens) -> Element<'_, Msg> {
        let now = Utc::now();
        let mut list = Column::new().spacing(2).padding([0, 8]);
        for entry in &self.entries {
            let record = &entry.record;
            let title = record.title.clone().unwrap_or_else(|| {
                let at = record.before.at.with_timezone(&chrono::Local);
                trf("Pedido das {time}", &[("time", &at.format("%H:%M"))])
            });
            let title = match self.depth(record.id) {
                0 => title,
                n if n % 2 == 1 => trf("Desfeito: {title}", &[("title", &title)]),
                _ => trf("Refeito: {title}", &[("title", &title)]),
            };
            let mut facts = vec![record.agent.clone(), count_files(entry.files)];
            if entry.undone {
                facts.push(tr("desfeito").to_string());
            } else if self.is_working(&record.session, record.after.is_none()) {
                facts.push(tr("trabalhando").to_string());
            } else {
                facts.push(ago(record.before.at, now));
            }
            let color = if entry.undone {
                tokens.text_muted
            } else {
                tokens.text_primary
            };
            list = list.push(
                button(
                    column![
                        text(title)
                            .size(13)
                            .font(tokens.font_medium())
                            .color(color)
                            .wrapping(text::Wrapping::None),
                        text(facts.join(" · "))
                            .size(11)
                            .font(tokens.font_regular())
                            .color(tokens.text_muted)
                            .wrapping(text::Wrapping::None),
                    ]
                    .spacing(2)
                    .clip(true),
                )
                .width(Length::Fill)
                .padding([7, 10])
                .style(theme::palette_item_button(self.selected == Some(record.id)))
                .on_press(Msg::Pick(record.id)),
            );
        }
        scrollable(list)
            .height(Length::Fill)
            .direction(theme::thin_scroll())
            .style(theme::subtle_scrollbar)
            .into()
    }

    /// Avisos acima da lista de arquivos.
    fn notices(&self, plan: &Plan) -> Vec<String> {
        let mut notices = Vec::new();
        if self.working() {
            notices.push(
                tr("O agente ainda está neste pedido. Espere ele terminar para desfazer.")
                    .to_string(),
            );
        }
        let session = plan.record.session;
        if self.entries.iter().any(|e| {
            e.record.session != session
                && self.is_working(&e.record.session, e.record.after.is_none())
        }) {
            notices.push(tr("Outro agente está trabalhando nesta pasta agora.").to_string());
        }
        if self.unfinished() {
            notices.push(tr("O Orbit fechou antes de este pedido terminar, então a lista pode ter mudanças suas. Marque só o que é do agente.").to_string());
        }
        if let Some((from, to)) = &plan.other_branch {
            notices.push(trf(
                "O pedido terminou na branch {from}, e a pasta está em {to}.",
                &[("from", from), ("to", to)],
            ));
        }
        if plan.committed {
            notices.push(tr("Houve commits neste pedido. Eles ficam: só os arquivos voltam, como mudanças novas.").to_string());
        }
        if !self.unfinished() && plan.files.iter().any(|f| f.shared.is_some()) {
            notices.push(tr("Os arquivos desmarcados podem não ser só deste pedido. Confira antes de marcar.").to_string());
        }
        if plan.already > 0 {
            notices.push(match plan.already {
                1 => tr("1 arquivo já está como antes do pedido.").to_string(),
                n => trf("{n} arquivos já estão como antes do pedido.", &[("n", &n)]),
            });
        }
        notices
    }

    fn view_plan(&self, tokens: ThemeTokens, mono: Font) -> Element<'_, Msg> {
        let small = move |value: String, color: Color| {
            text(value)
                .size(11)
                .font(tokens.font_regular())
                .color(color)
        };
        let Some(plan) = &self.plan else {
            let label = match &self.error {
                Some(error) => error.clone(),
                None => tr("Comparando com os arquivos de agora...").to_string(),
            };
            return container(small(label, tokens.text_muted))
                .padding([20, 4])
                .width(Length::Fill)
                .into();
        };
        let mut col = Column::new().spacing(8).width(Length::Fill);
        if let Some(report) = &self.done {
            col = col.push(small(
                match report.done {
                    0 => tr("Nenhum arquivo mudou.").to_string(),
                    1 => tr("Pronto: 1 arquivo mudou. Para voltar atrás, desfaça de novo.")
                        .to_string(),
                    n => trf(
                        "Pronto: {n} arquivos mudaram. Para voltar atrás, desfaça de novo.",
                        &[("n", &n)],
                    ),
                },
                tokens.success,
            ));
            for (path, why) in report.skipped.iter().take(4) {
                col = col.push(small(
                    trf(
                        "{path} ficou como estava: {why}",
                        &[("path", path), ("why", why)],
                    ),
                    tokens.warning,
                ));
            }
        }
        if let Some(error) = &self.error {
            col = col.push(small(error.clone(), tokens.danger));
        }
        for notice in self.notices(plan) {
            col = col.push(small(notice, tokens.warning));
        }

        let can: usize = plan.files.iter().filter(|f| f.can_undo()).count();
        if can > 1 {
            let all = self.picked.len() == can;
            col = col.push(
                checkbox(tr("Todos os arquivos"), all)
                    .style(theme::tick)
                    .on_toggle(Msg::All)
                    .size(14)
                    .text_size(12)
                    .font(tokens.font_regular()),
            );
        }
        let mut files = Column::new().spacing(1).padding([0, 8]);
        for file in plan.files.iter().take(MAX_FILE_ROWS) {
            files = files.push(self.view_file(file, tokens));
        }
        if plan.files.len() > MAX_FILE_ROWS {
            files = files.push(small(
                trf(
                    "e mais {n} arquivos",
                    &[("n", &(plan.files.len() - MAX_FILE_ROWS))],
                ),
                tokens.text_muted,
            ));
        }
        let ready = !self.undoing && !self.loading && !self.picked.is_empty() && !self.working();
        let label = if self.undoing {
            tr("Desfazendo...").to_string()
        } else if plan.record.undo_of.is_some() {
            trf(
                "Voltar atrás em {files}",
                &[("files", &count_files(self.picked.len()))],
            )
        } else {
            trf(
                "Desfazer em {files}",
                &[("files", &count_files(self.picked.len()))],
            )
        };
        col.push(
            scrollable(files)
                .height(Length::FillPortion(2))
                .direction(theme::thin_scroll())
                .style(theme::subtle_scrollbar),
        )
        .push(horizontal_rule(1).style(theme::subtle_rule))
        .push(
            container(self.view_diff(tokens, mono))
                .height(Length::FillPortion(3))
                .width(Length::Fill),
        )
        .push(
            row![
                small(
                    tr("O histórico, a branch e o que está preparado no git não mudam.")
                        .to_string(),
                    tokens.text_muted
                )
                .width(Length::Fill),
                button(text(label).size(12).font(tokens.font_medium()))
                    .padding([7, 14])
                    .style(theme::primary_button)
                    .on_press_maybe(ready.then_some(Msg::Undo)),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        )
        .into()
    }

    fn view_file<'a>(&'a self, file: &'a PlanFile, tokens: ThemeTokens) -> Element<'a, Msg> {
        let mark = checkbox("", self.picked.contains(&file.path))
            .style(theme::tick)
            .size(14)
            .spacing(0)
            .on_toggle_maybe(
                file.can_undo()
                    .then_some(move |_| Msg::Toggle(file.path.clone())),
            );
        let (note, color) = match (file.can_undo(), file.shared) {
            (true, Some(Shared::OtherAgent)) => (
                tr("outro agente mexia na pasta ao mesmo tempo").to_string(),
                tokens.warning,
            ),
            (true, Some(Shared::You)) => (
                tr("você salvou este arquivo durante o pedido").to_string(),
                tokens.warning,
            ),
            (true, Some(Shared::Interrupted)) => (
                tr("o Orbit fechou durante o pedido").to_string(),
                tokens.warning,
            ),
            (true, Some(Shared::BranchSwitch)) => (
                tr("a branch mudou durante o pedido").to_string(),
                tokens.warning,
            ),
            _ => (action_label(&file.action), tokens.text_muted),
        };
        let name = if file.can_undo() {
            tokens.text_primary
        } else {
            tokens.text_muted
        };
        let focused = self.focused.as_deref() == Some(file.path.as_str());
        row![
            mark,
            button(
                row![
                    container(
                        text(file.path.clone())
                            .size(12)
                            .font(tokens.font_regular())
                            .color(name)
                            .wrapping(text::Wrapping::None)
                    )
                    .width(Length::Fill)
                    .clip(true),
                    text(note)
                        .size(11)
                        .font(tokens.font_regular())
                        .color(color)
                        .wrapping(text::Wrapping::None),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([4, 8])
            .style(theme::palette_item_button(focused))
            .on_press(Msg::Focus(file.path.clone())),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .into()
    }

    /// A diferença entre o arquivo de agora e como ele fica.
    fn view_diff(&self, tokens: ThemeTokens, mono: Font) -> Element<'_, Msg> {
        let Some(diff) = &self.diff else {
            return horizontal_space().into();
        };
        let blocked = self
            .plan
            .iter()
            .flat_map(|p| &p.files)
            .any(|f| Some(&f.path) == self.focused.as_ref() && !f.can_undo());
        if blocked {
            return diff_note(tr("Este arquivo não muda."), tokens);
        }
        view_file_diff(diff, tokens, mono)
    }
}

fn diff_note<'a, M: 'a>(value: &'a str, tokens: ThemeTokens) -> Element<'a, M> {
    container(
        text(value)
            .size(11)
            .font(tokens.font_regular())
            .color(tokens.text_muted),
    )
    .padding([8, 4])
    .into()
}

/// As linhas que mudaram num arquivo, com rolagem.
pub(crate) fn view_file_diff<'a, M: 'a>(
    diff: &'a FileDiff,
    tokens: ThemeTokens,
    mono: Font,
) -> Element<'a, M> {
    let lines: Vec<_> = diff
        .lines
        .iter()
        .filter(|l| !matches!(l.kind, DiffLineKind::Meta | DiffLineKind::NoNewline))
        .collect();
    if lines.is_empty() {
        return diff_note(
            tr("Sem texto para comparar: o arquivo é binário, vazio ou só muda a permissão."),
            tokens,
        );
    }
    let mut col = Column::new();
    for line in lines.iter().take(MAX_DIFF_ROWS) {
        let (marker, color, tint) = match line.kind {
            DiffLineKind::Added => ("+", tokens.text_primary, Some(tokens.success)),
            DiffLineKind::Removed => ("-", tokens.text_primary, Some(tokens.danger)),
            DiffLineKind::Hunk => ("", tokens.accent, None),
            _ => (" ", tokens.text_secondary, None),
        };
        col = col.push(
            container(
                row![
                    text(marker)
                        .font(mono)
                        .size(12)
                        .color(color)
                        .width(Length::Fixed(12.0)),
                    text(line.text.replace('\t', "    "))
                        .font(mono)
                        .size(12)
                        .color(color)
                        .wrapping(text::Wrapping::WordOrGlyph),
                ]
                .spacing(6),
            )
            .width(Length::Fill)
            .padding([1, 8])
            .style(move |_| container::Style {
                background: tint.map(|c| Background::Color(Color { a: 0.12, ..c })),
                ..container::Style::default()
            }),
        );
    }
    if lines.len() > MAX_DIFF_ROWS || diff.truncated {
        col = col.push(diff_note(tr("Só o começo aparece aqui."), tokens));
    }
    scrollable(col)
        .height(Length::Fill)
        .width(Length::Fill)
        .direction(theme::thin_scroll())
        .style(theme::subtle_scrollbar)
        .into()
}

pub(crate) fn count_files(n: usize) -> String {
    match n {
        1 => tr("1 arquivo").to_string(),
        n => trf("{n} arquivos", &[("n", &n)]),
    }
}

/// Teclas com a janela aberta. Enter não desfaz: a ação fica só no botão.
pub fn key_msg(event: &Event, status: event::Status) -> Option<Msg> {
    let Event::Keyboard(keyboard::Event::KeyPressed { key, .. }) = event else {
        return None;
    };
    match key {
        Key::Named(Named::Escape) => Some(Msg::Close),
        Key::Named(Named::ArrowUp) if status == event::Status::Ignored => Some(Msg::Move(-1)),
        Key::Named(Named::ArrowDown) if status == event::Status::Ignored => Some(Msg::Move(1)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbit_core::request_undo::Asked;

    struct Project(PathBuf);

    impl Drop for Project {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn project() -> (Project, UndoRepo) {
        let dir = std::env::temp_dir().join(format!("orbit-undo-tela-{}", Uuid::new_v4()));
        let root = dir.join("projeto");
        std::fs::create_dir_all(&root).unwrap();
        let made = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&root)
            .status();
        assert!(made.unwrap().success());
        let repo = UndoRepo::open(&dir.join("fotos"), &root).unwrap();
        (Project(dir), repo)
    }

    /// Abre a janela e responde na hora o que ela pediria ao disco.
    fn shown(repo: &UndoRepo, live: Live) -> UndoPanel {
        let mut panel = UndoPanel::default();
        let _ = panel.open(PathBuf::new(), PathBuf::new(), live.clone(), true);
        let loaded = Ok((repo.clone(), repo.list().unwrap()));
        let _ = panel.update(Msg::Loaded(panel.ticket, loaded), live.clone());
        if let Some(id) = panel.selected {
            let _ = panel.update(Msg::Planned(id, Box::new(repo.plan(id))), live);
        }
        panel
    }

    #[test]
    fn an_open_request_waits_for_the_agent_and_a_lost_one_picks_nothing() {
        let (dir, repo) = project();
        let tab = Uuid::new_v4();
        repo.begin(tab, "claude", Some("oi")).unwrap();
        std::fs::write(repo.root().join("a.txt"), "a").unwrap();
        // O agente ainda trabalha: não dá para desfazer.
        let mut panel = shown(&repo, Live::from([(tab, true)]));
        assert!(panel.working() && !panel.unfinished());
        let _ = panel.update(Msg::Undo, Live::from([(tab, true)]));
        assert!(!panel.undoing);
        // O Orbit fechou no meio: a pessoa escolhe os arquivos.
        let mut panel = shown(&repo, Live::new());
        assert!(panel.unfinished() && panel.picked.is_empty());
        let _ = panel.update(Msg::All(true), Live::new());
        assert_eq!(panel.picked.len(), 1);
        // Terminou: já vem marcado.
        repo.finish(tab, Asked::Unknown, false).unwrap();
        let mut panel = shown(&repo, Live::from([(tab, false)]));
        assert_eq!(panel.picked.len(), 1);
        let _ = panel.update(Msg::Toggle("a.txt".into()), Live::new());
        assert!(panel.picked.is_empty());
        let _ = panel.update(Msg::Undo, Live::new());
        assert!(!panel.undoing);
        drop(dir);
    }

    #[test]
    fn undoing_twice_reads_as_redone() {
        let (_dir, repo) = project();
        let tab = Uuid::new_v4();
        let id = repo.begin(tab, "claude", Some("oi")).unwrap();
        std::fs::write(repo.root().join("a.txt"), "a").unwrap();
        repo.finish(tab, Asked::Unknown, false).unwrap();
        let undo = |id| {
            let plan = repo.plan(id).unwrap();
            let paths = BTreeSet::from(["a.txt".to_string()]);
            repo.undo(&plan, &paths).unwrap().record.unwrap()
        };
        let undone = undo(id);
        let redone = undo(undone);
        let panel = shown(&repo, Live::new());
        let depths = [id, undone, redone].map(|id| panel.depth(id));
        assert_eq!(depths, [0, 1, 2]);
        assert!(repo.root().join("a.txt").exists());
    }

    #[test]
    fn enter_never_undoes() {
        let press = |key| {
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: Key::Named(key),
                modified_key: Key::Named(key),
                physical_key: keyboard::key::Physical::Unidentified(
                    keyboard::key::NativeCode::Unidentified,
                ),
                location: keyboard::Location::Standard,
                modifiers: keyboard::Modifiers::empty(),
                text: None,
            })
        };
        let msg = |key| key_msg(&press(key), event::Status::Ignored);
        assert!(msg(Named::Enter).is_none());
        assert!(matches!(msg(Named::Escape), Some(Msg::Close)));
        assert!(matches!(msg(Named::ArrowDown), Some(Msg::Move(1))));
    }
}
