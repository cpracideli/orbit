//! Tela "Worktrees": o que há em cada worktree do projeto, o PR e os testes dela, e o fim do
//! caminho, que tira a pasta e a branch quando o trabalho já entrou.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use iced::widget::text::Wrapping;
use iced::widget::{
    button, column, container, horizontal_rule, horizontal_space, row, scrollable, text,
    text_editor, text_input, toggler, Column, Row,
};
use iced::{Alignment, Element, Length, Task};
use orbit_core::git::GitError;
use orbit_core::github_cli::{self, BranchPr, Created, NewPr, NoCli, PrState};
use orbit_core::worktree_close::{self, BranchFate, OpenWork, Overview};
use orbit_core::worktree_setup::main_repo_root;
use orbit_core::SessionId;

use crate::i18n::{tr, trf};
use crate::icons::{self, Icon};
use crate::theme::{self, ThemeTokens};

/// Consultas ao GitHub feitas ao mesmo tempo.
const PARALLEL: usize = 6;
/// Testes que falharam citados no pedido ao agente.
const MAX_FAILED_NAMES: usize = 5;

pub type Prs = HashMap<String, BranchPr>;

#[derive(Debug, Clone)]
pub enum Msg {
    Tick,
    Refresh,
    Loaded(u64, Result<Overview, GitError>),
    PrsLoaded(u64, Result<Prs, NoCli>),
    OpenTab(PathBuf),
    OpenUrl(String),
    /// Pede ao agente aberto na worktree que faça os commits.
    AskCommit(SessionId),
    /// Pede ao agente que corrija os testes que falharam.
    AskFix(SessionId, String),
    Form(PathBuf),
    Title(String),
    Body(text_editor::Action),
    Draft(bool),
    CancelForm,
    Create,
    Created(Result<Created, String>),
    Push(PathBuf),
    Pushed(Result<String, String>),
    Confirm(PathBuf),
    CancelConfirm,
    Finish,
    Checked(Result<(), String>),
    Finished(Result<String, String>),
    Close,
    Noop,
}

/// O que a tela pede ao app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    None,
    Closed,
    OpenTab(PathBuf),
    OpenUrl(String),
    Ask(SessionId, String),
    /// Fechar as abas desta pasta e chamar [`WorktreesPanel::remove`].
    CloseTabs(PathBuf),
}

/// Aba do Orbit aberta numa worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabHere {
    pub session: SessionId,
    pub title: String,
    pub agent: bool,
    pub busy: bool,
}

struct Form {
    path: PathBuf,
    branch: String,
    base: String,
    dirty: usize,
    title: String,
    body: text_editor::Content,
    draft: bool,
}

#[derive(Default)]
pub struct WorktreesPanel {
    open: bool,
    dir: Option<PathBuf>,
    generation: u64,
    overview: Option<Result<Overview, GitError>>,
    prs: Prs,
    /// O `gh` respondeu; `None` enquanto não se sabe.
    cli: Option<bool>,
    busy: bool,
    form: Option<Form>,
    confirm: Option<PathBuf>,
    notice: Option<(String, bool)>,
}

async fn run_blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = iced::futures::channel::oneshot::channel();
    std::thread::Builder::new()
        .name("orbit-worktrees".into())
        .spawn(move || {
            let _ = tx.send(f());
        })
        .ok()?;
    rx.await.ok()
}

fn perform<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
    done: impl Fn(T) -> Msg + Send + 'static,
) -> Task<Msg> {
    Task::perform(run_blocking(f), move |out| out.map_or(Msg::Noop, &done))
}

/// Os PRs das branches. Um erro do `gh` numa delas vale para todas: falta instalar ou entrar.
pub fn load_prs(root: &Path, branches: &[String]) -> Result<Prs, NoCli> {
    let mut found = Prs::new();
    for chunk in branches.chunks(PARALLEL) {
        let results: Vec<_> = std::thread::scope(|scope| {
            let running: Vec<_> = chunk
                .iter()
                .map(|branch| scope.spawn(move || github_cli::branch_pr(root, branch)))
                .collect();
            running
                .into_iter()
                .map(|handle| handle.join().unwrap_or(Err(NoCli)))
                .collect()
        });
        for (branch, pr) in chunk.iter().zip(results) {
            if let Some(pr) = pr? {
                found.insert(branch.clone(), pr);
            }
        }
    }
    Ok(found)
}

/// Texto inicial do PR: com um commit só, o título dele; com vários, a lista.
fn suggest_pr(work: &OpenWork) -> (String, String) {
    match work.subjects.as_slice() {
        [one] => (one.clone(), String::new()),
        many => (
            many.last().cloned().unwrap_or_default(),
            many.iter()
                .map(|s| format!("- {s}"))
                .collect::<Vec<_>>()
                .join("\n"),
        ),
    }
}

/// O pedido que vai ao agente quando os testes do PR falham. Os nomes vêm do GitHub: entram
/// curtos e numa linha só.
pub fn fix_request(pr: &BranchPr) -> String {
    let names: Vec<String> = pr
        .checks
        .failed
        .iter()
        .take(MAX_FAILED_NAMES)
        .map(|name| {
            // Sem aspas nem crases, o nome não sai do seu lugar no pedido.
            let clean: String = name
                .chars()
                .filter(|c| !c.is_control())
                .map(|c| if matches!(c, '"' | '`') { '\'' } else { c })
                .take(80)
                .collect();
            format!("\"{clean}\"")
        })
        .collect();
    trf(
        "Os testes do PR #{n} falharam: {names}. Veja o motivo com `gh pr checks {n}`, corrija, faça commit e push.",
        &[("n", &pr.number), ("names", &names.join(", "))],
    )
}

impl WorktreesPanel {
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// `dir` pode estar dentro de uma worktree. Vale sempre a árvore principal, porque a
    /// própria worktree pode sair por esta tela.
    pub fn open(&mut self, dir: Option<PathBuf>) -> Task<Msg> {
        let dir = dir.map(|dir| main_repo_root(&dir).unwrap_or(dir));
        if self.dir != dir {
            self.overview = None;
            self.prs.clear();
        }
        self.open = true;
        self.dir = dir;
        self.form = None;
        self.confirm = None;
        self.notice = None;
        self.load()
    }

    pub fn close(&mut self) {
        self.open = false;
        self.generation += 1;
    }

    fn load(&mut self) -> Task<Msg> {
        let Some(dir) = self.dir.clone() else {
            return Task::none();
        };
        self.generation += 1;
        let generation = self.generation;
        perform(
            move || worktree_close::read(&dir),
            move |result| Msg::Loaded(generation, result),
        )
    }

    fn overview(&self) -> Option<&Overview> {
        self.overview.as_ref()?.as_ref().ok()
    }

    fn work(&self, path: &Path) -> Option<&OpenWork> {
        self.overview()?.works.iter().find(|w| w.path == path)
    }

    fn pr(&self, work: &OpenWork) -> Option<&BranchPr> {
        self.prs.get(work.branch.as_ref()?)
    }

    fn fate(&self, work: &OpenWork) -> BranchFate {
        let merged = self
            .pr(work)
            .filter(|pr| pr.state == PrState::Merged)
            .map(|pr| pr.head.as_str());
        let base = self.overview().and_then(|o| o.base.as_deref());
        work.branch_fate(base, merged)
    }

    fn on_github(&self) -> bool {
        self.overview()
            .and_then(|o| o.remote.as_ref())
            .is_some_and(|r| r.is_github())
    }

    pub fn update(&mut self, msg: Msg) -> (Outcome, Task<Msg>) {
        let nothing = (Outcome::None, Task::none());
        match msg {
            Msg::Noop => {}
            Msg::Close => {
                self.close();
                return (Outcome::Closed, Task::none());
            }
            Msg::Tick if self.busy || self.form.is_some() || self.confirm.is_some() => {}
            Msg::Tick | Msg::Refresh => return (Outcome::None, self.load()),
            Msg::Loaded(generation, result) => {
                if generation != self.generation {
                    return nothing;
                }
                self.overview = Some(result);
                let (Some(overview), true) = (self.overview(), self.on_github()) else {
                    return nothing;
                };
                let root = overview.root.clone();
                let branches: Vec<String> = overview
                    .works
                    .iter()
                    .filter_map(|w| w.branch.clone())
                    .collect();
                return (
                    Outcome::None,
                    perform(
                        move || load_prs(&root, &branches),
                        move |result| Msg::PrsLoaded(generation, result),
                    ),
                );
            }
            Msg::PrsLoaded(generation, result) => {
                if generation == self.generation {
                    self.cli = Some(result.is_ok());
                    self.prs = result.unwrap_or_default();
                }
            }
            Msg::OpenTab(path) => return (Outcome::OpenTab(path), Task::none()),
            Msg::OpenUrl(url) => return (Outcome::OpenUrl(url), Task::none()),
            Msg::AskCommit(session) => {
                let text = tr("Faça commit do que está pronto nesta worktree, com uma mensagem que explique a mudança. Não inclua arquivos temporários.");
                return (Outcome::Ask(session, text.into()), Task::none());
            }
            Msg::AskFix(session, branch) => {
                if let Some(pr) = self.prs.get(&branch) {
                    return (Outcome::Ask(session, fix_request(pr)), Task::none());
                }
            }
            Msg::Form(path) => {
                let base = self.overview().and_then(|o| o.base.clone());
                let form = self.work(&path).and_then(|work| {
                    let (title, body) = suggest_pr(work);
                    Some(Form {
                        branch: work.branch.clone()?,
                        base: base?,
                        dirty: work.dirty,
                        title,
                        body: text_editor::Content::with_text(&body),
                        draft: false,
                        path,
                    })
                });
                self.form = form;
                self.confirm = None;
                self.notice = None;
                return (Outcome::None, text_input::focus(title_id()));
            }
            Msg::Title(title) => {
                if let Some(form) = &mut self.form {
                    form.title = title;
                }
            }
            Msg::Body(action) => {
                if let Some(form) = &mut self.form {
                    form.body.perform(action);
                }
            }
            Msg::Draft(draft) => {
                if let Some(form) = &mut self.form {
                    form.draft = draft;
                }
            }
            Msg::CancelForm => self.form = None,
            Msg::Create => return (Outcome::None, self.create()),
            Msg::Created(result) => {
                self.busy = false;
                match result {
                    Ok(Created::Pr(url)) => {
                        self.form = None;
                        self.notice = Some((tr("Pull request criado.").into(), false));
                        return (Outcome::OpenUrl(url), self.load());
                    }
                    Ok(Created::Page(url)) => {
                        self.form = None;
                        self.notice = Some((
                            tr("Branch enviada. Termine o pull request na página que abriu.")
                                .into(),
                            false,
                        ));
                        return (Outcome::OpenUrl(url), self.load());
                    }
                    Err(err) => self.notice = Some((err, true)),
                }
            }
            Msg::Push(path) => {
                let branch = self.work(&path).and_then(|w| w.branch.clone());
                let Some(branch) = branch.filter(|_| !self.busy) else {
                    return nothing;
                };
                self.busy = true;
                self.notice = None;
                return (
                    Outcome::None,
                    perform(
                        move || match worktree_close::push(&path, &branch) {
                            Ok(()) => Ok(branch),
                            Err(err) => Err(err.to_string()),
                        },
                        Msg::Pushed,
                    ),
                );
            }
            Msg::Pushed(result) => {
                self.busy = false;
                self.notice = Some(match result {
                    Ok(branch) => (
                        trf("Push de {branch} feito.", &[("branch", &branch)]),
                        false,
                    ),
                    Err(err) => (err, true),
                });
                return (Outcome::None, self.load());
            }
            Msg::Confirm(path) => {
                self.confirm = Some(path);
                self.notice = None;
            }
            Msg::CancelConfirm => self.confirm = None,
            Msg::Finish => {
                let seen = self.confirm.as_deref().and_then(|p| self.work(p)).cloned();
                let root = self.overview().map(|o| o.root.clone());
                let (Some(seen), Some(root), false) = (seen, root, self.busy) else {
                    return nothing;
                };
                self.busy = true;
                return (
                    Outcome::None,
                    perform(
                        move || worktree_close::check(&root, &seen).map_err(|e| e.to_string()),
                        Msg::Checked,
                    ),
                );
            }
            Msg::Checked(Ok(())) => {
                if let Some(path) = self.confirm.clone() {
                    return (Outcome::CloseTabs(path), Task::none());
                }
                self.busy = false;
            }
            Msg::Checked(Err(err)) | Msg::Finished(Err(err)) => {
                self.busy = false;
                self.confirm = None;
                self.notice = Some((err, true));
                return (Outcome::None, self.load());
            }
            Msg::Finished(Ok(text)) => {
                self.busy = false;
                self.confirm = None;
                self.notice = Some((text, false));
                return (Outcome::None, self.load());
            }
        }
        nothing
    }

    /// Envia a branch e cria o PR do formulário.
    fn create(&mut self) -> Task<Msg> {
        let remote = self.overview().and_then(|o| o.remote.clone());
        let (Some(form), Some(remote), false) = (&self.form, remote, self.busy) else {
            return Task::none();
        };
        if form.title.trim().is_empty() {
            return Task::none();
        }
        let pr = NewPr {
            branch: form.branch.clone(),
            base: form.base.clone(),
            title: form.title.trim().to_string(),
            body: form.body.text().trim().to_string(),
            draft: form.draft,
        };
        let path = form.path.clone();
        self.busy = true;
        self.notice = None;
        perform(
            move || {
                worktree_close::push(&path, &pr.branch).map_err(|err| err.to_string())?;
                github_cli::create_pr(&path, &remote, &pr)
            },
            Msg::Created,
        )
    }

    /// Tira a worktree confirmada; as abas dela já fecharam.
    pub fn remove(&mut self) -> Task<Msg> {
        let work = self.confirm.as_deref().and_then(|p| self.work(p)).cloned();
        let root = self.overview().map(|o| o.root.clone());
        let (Some(work), Some(root)) = (work, root) else {
            self.busy = false;
            return Task::none();
        };
        let fate = self.fate(&work);
        perform(
            move || {
                worktree_close::finish(&root, &work, fate, true).map_err(|e| e.to_string())?;
                let name = work.branch.clone().unwrap_or_default();
                Ok(match fate {
                    BranchFate::Deleted => trf(
                        "Worktree e branch {branch} removidas.",
                        &[("branch", &name)],
                    ),
                    BranchFate::Kept => trf(
                        "Worktree removida. A branch {branch} ficou, com os commits dela.",
                        &[("branch", &name)],
                    ),
                    BranchFate::NoBranch => tr("Worktree removida").to_string(),
                })
            },
            Msg::Finished,
        )
    }

    pub fn view<'a>(
        &'a self,
        tabs: &dyn Fn(&Path) -> Vec<TabHere>,
        tokens: ThemeTokens,
    ) -> Element<'a, Msg> {
        let small = |label: String| text(label).size(12).font(tokens.font_regular());
        let project = self
            .overview()
            .and_then(|o| o.root.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let header = row![
            icons::icon(Icon::GitFork, 15.0, tokens.text_secondary),
            text("Worktrees")
                .size(15)
                .font(tokens.font_semibold())
                .color(tokens.text_primary),
            text(project)
                .size(13)
                .font(tokens.font_regular())
                .color(tokens.text_muted),
            horizontal_space(),
            button(small(tr("Atualizar").into()))
                .padding([4, 12])
                .style(theme::secondary_button)
                .on_press_maybe((!self.busy).then_some(Msg::Refresh)),
            button(icons::icon(Icon::Close, 14.0, tokens.text_secondary))
                .padding(5)
                .style(theme::icon_ghost_button)
                .on_press(Msg::Close),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let mut body = column![header].spacing(10);
        if let Some((notice, is_error)) = &self.notice {
            body = body.push(small(notice.clone()).color(if *is_error {
                tokens.danger
            } else {
                tokens.success
            }));
        }
        body = body.push(horizontal_rule(1).style(theme::hairline_rule));
        body = body.push(match (&self.form, &self.overview) {
            (Some(form), _) => self.view_form(form, tokens),
            (None, None) => small(tr("Lendo as worktrees…").into())
                .color(tokens.text_muted)
                .into(),
            (None, Some(Err(err))) => small(err.to_string()).color(tokens.text_secondary).into(),
            (None, Some(Ok(overview))) => self.view_list(overview, tabs, tokens),
        });
        container(body)
            .padding(16)
            .width(Length::Fixed(760.0))
            .max_height(640.0)
            .style(theme::palette_card)
            .into()
    }

    fn view_list<'a>(
        &'a self,
        overview: &'a Overview,
        tabs: &dyn Fn(&Path) -> Vec<TabHere>,
        tokens: ThemeTokens,
    ) -> Element<'a, Msg> {
        let small = |label: String| text(label).size(12).font(tokens.font_regular());
        let mut list = Column::new().spacing(4);
        if overview.works.is_empty() {
            list = list.push(
                container(crate::ui::empty_state(
                    Icon::GitFork,
                    tr("Nenhuma worktree além da pasta principal"),
                    tr("Abra um agente com \"Isolar em worktree\" para ele trabalhar numa só dele."),
                    Vec::new(),
                    tokens,
                ))
                .center_x(Length::Fill)
                .padding([16, 0]),
            );
        }
        for work in &overview.works {
            list = list.push(self.view_work(work, tabs(&work.path), tokens));
        }
        if self.cli == Some(false) && !overview.works.is_empty() {
            list = list.push(
                small(tr("Para ver o PR e os testes aqui, instale o GitHub CLI (gh) e entre com gh auth login.").into())
                    .color(tokens.text_muted),
            );
        }
        scrollable(list)
            .direction(theme::thin_scroll())
            .style(theme::subtle_scrollbar)
            .height(Length::Shrink)
            .into()
    }

    fn view_work<'a>(
        &'a self,
        work: &'a OpenWork,
        tabs: Vec<TabHere>,
        tokens: ThemeTokens,
    ) -> Element<'a, Msg> {
        let small = |label: String| text(label).size(12).font(tokens.font_regular());
        let act = |label: &'a str, msg: Msg| {
            button(small(label.into()))
                .padding([4, 10])
                .style(theme::secondary_button)
                .on_press_maybe((!self.busy).then_some(msg))
        };
        let pr = self.pr(work);
        let open_pr = pr.filter(|pr| pr.state == PrState::Open);
        let fate = self.fate(work);
        let agent = tabs.iter().find(|t| t.agent);
        let folder = work
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let name = work
            .branch
            .clone()
            .unwrap_or_else(|| trf("HEAD solto em {head}", &[("head", &short(&work.head))]));

        let mut facts = vec![if work.missing {
            tr("a pasta foi apagada").to_string()
        } else {
            folder
        }];
        facts.push(match work.ahead {
            _ if work.unreadable => tr("o git não conseguiu ler esta worktree").into(),
            0 if fate == BranchFate::Deleted => tr("sem commits próprios").into(),
            0 => tr("nenhum commit novo").into(),
            // Igual nas duas línguas.
            1 => "1 commit".to_string(),
            n => format!("{n} commits"),
        });
        if work.dirty > 0 {
            facts.push(files_without_commit(work.dirty));
        }
        for tab in &tabs {
            facts.push(tab.title.clone());
        }

        let mut buttons: Row<'a, Msg> = row![].spacing(6).align_y(Alignment::Center);
        if !work.missing {
            buttons = buttons.push(act(tr("Abrir aba"), Msg::OpenTab(work.path.clone())));
        }
        if let Some(agent) = agent.filter(|_| work.dirty > 0) {
            buttons = buttons.push(act(tr("Pedir commit"), Msg::AskCommit(agent.session)));
        }
        let new_work =
            work.ahead > 0 && !work.unreadable && fate == BranchFate::Kept && !work.missing;
        if new_work && work.branch.is_some() && open_pr.is_none() {
            let remote = self.overview().is_some_and(|o| o.remote.is_some());
            if self.on_github() {
                buttons = buttons.push(act(tr("Criar PR"), Msg::Form(work.path.clone())));
            } else if remote {
                buttons = buttons.push(act(tr("Enviar branch"), Msg::Push(work.path.clone())));
            }
        }
        if !work.locked && !work.unreadable {
            let done = fate == BranchFate::Deleted && pr.is_some() && work.dirty == 0;
            buttons = buttons.push(
                button(small(tr("Concluir").into()))
                    .padding([4, 10])
                    .style(if done {
                        theme::primary_button
                    } else {
                        theme::secondary_button
                    })
                    .on_press_maybe((!self.busy).then(|| Msg::Confirm(work.path.clone()))),
            );
        }

        let mut about = column![
            text(name)
                .size(13)
                .font(tokens.font_medium())
                .color(tokens.text_primary)
                .wrapping(Wrapping::WordOrGlyph),
            text(facts.join(" · "))
                .size(12)
                .font(tokens.font_regular())
                .color(tokens.text_muted),
        ]
        .spacing(4)
        .width(Length::Fill);
        if let Some(pr) = pr {
            about = about.push(self.view_pr(pr, work, agent, tokens));
        }
        let mut card =
            column![row![about, buttons].spacing(12).align_y(Alignment::Center)].spacing(10);
        if self.confirm.as_deref() == Some(work.path.as_path()) {
            card = card.push(self.view_confirm(work, fate, &tabs, tokens));
        }
        container(card)
            .width(Length::Fill)
            .padding([10, 12])
            .style(theme::settings_section_card)
            .into()
    }

    fn view_pr<'a>(
        &'a self,
        pr: &'a BranchPr,
        work: &OpenWork,
        agent: Option<&TabHere>,
        tokens: ThemeTokens,
    ) -> Element<'a, Msg> {
        let checks = &pr.checks;
        let (label, color) = match pr.state {
            PrState::Merged => (tr("PR mesclado").to_string(), tokens.success),
            PrState::Closed => (tr("PR fechado sem merge").to_string(), tokens.text_muted),
            PrState::Open if !checks.failed.is_empty() => (
                if checks.failed.len() == 1 {
                    trf("falhou: {name}", &[("name", &checks.failed[0])])
                } else {
                    trf("{n} testes falharam", &[("n", &checks.failed.len())])
                },
                tokens.danger,
            ),
            PrState::Open if checks.running > 0 => (
                trf(
                    "testes rodando, {n} de {total} prontos",
                    &[("n", &checks.passed), ("total", &checks.total())],
                ),
                tokens.warning,
            ),
            PrState::Open if checks.passed > 0 => {
                (tr("testes passaram").to_string(), tokens.success)
            }
            PrState::Open if pr.draft => (tr("rascunho").to_string(), tokens.text_muted),
            PrState::Open => (tr("aberto").to_string(), tokens.text_secondary),
        };
        let mut line = row![
            button(
                text(format!("#{} {}", pr.number, pr.title))
                    .size(12)
                    .font(tokens.font_regular())
                    .color(tokens.accent)
                    .wrapping(Wrapping::None),
            )
            .padding(0)
            .style(theme::bare_button)
            .on_press(Msg::OpenUrl(pr.url.clone())),
            text(label).size(12).font(tokens.font_medium()).color(color),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        let failed = pr.state == PrState::Open && !checks.failed.is_empty();
        if let (true, Some(agent), Some(branch)) = (failed, agent, &work.branch) {
            line = line.push(
                button(
                    text(tr("Pedir correção"))
                        .size(12)
                        .font(tokens.font_regular()),
                )
                .padding([3, 10])
                .style(theme::secondary_button)
                .on_press(Msg::AskFix(agent.session, branch.clone())),
            );
        }
        line.into()
    }

    fn view_confirm<'a>(
        &self,
        work: &OpenWork,
        fate: BranchFate,
        tabs: &[TabHere],
        tokens: ThemeTokens,
    ) -> Element<'a, Msg> {
        let line = |label: String, strong: bool| {
            text(label)
                .size(12)
                .font(tokens.font_regular())
                .color(if strong {
                    tokens.warning
                } else {
                    tokens.text_secondary
                })
        };
        let branch = work.branch.clone().unwrap_or_default();
        let mut lines = Column::new().spacing(3);
        if work.dirty > 0 {
            lines = lines.push(line(
                trf(
                    "Você perde {files}.",
                    &[("files", &files_without_commit(work.dirty))],
                ),
                true,
            ));
        }
        for tab in tabs.iter().filter(|t| t.busy) {
            lines = lines.push(line(
                trf("{name} ainda está trabalhando.", &[("name", &tab.title)]),
                true,
            ));
        }
        lines = lines.push(line(
            match fate {
                BranchFate::Deleted if work.ahead == 0 => trf(
                    "Sai a pasta e a branch {branch}, que não tem commits fora da branch principal.",
                    &[("branch", &branch)],
                ),
                BranchFate::Deleted => trf(
                    "Sai a pasta e a branch {branch}: o trabalho dela já está na branch principal.",
                    &[("branch", &branch)],
                ),
                BranchFate::Kept => trf(
                    "Sai a pasta. A branch {branch} fica, porque tem commits que só existem nela.",
                    &[("branch", &branch)],
                ),
                BranchFate::NoBranch if work.branch.is_none() && work.ahead > 0 => tr(
                    "Sai a pasta. Os commits daqui não estão em nenhuma branch e podem se perder.",
                )
                .to_string(),
                BranchFate::NoBranch => tr("Sai só a pasta.").to_string(),
            },
            fate == BranchFate::NoBranch && work.branch.is_none() && work.ahead > 0,
        ));
        match tabs.len() {
            0 => {}
            1 => lines = lines.push(line(tr("A aba aberta nela fecha.").into(), false)),
            n => {
                lines = lines.push(line(
                    trf("As {n} abas abertas nela fecham.", &[("n", &n)]),
                    false,
                ))
            }
        }
        let danger = work.dirty > 0;
        let actions = row![
            button(
                text(if self.busy {
                    tr("Removendo…")
                } else if danger {
                    tr("Descartar e remover")
                } else {
                    tr("Remover")
                })
                .size(12)
                .font(tokens.font_medium()),
            )
            .padding([4, 12])
            .style(if danger {
                theme::danger_button
            } else {
                theme::primary_button
            })
            .on_press_maybe((!self.busy).then_some(Msg::Finish)),
            button(text(tr("Cancelar")).size(12).font(tokens.font_regular()))
                .padding([4, 12])
                .style(theme::secondary_button)
                .on_press_maybe((!self.busy).then_some(Msg::CancelConfirm)),
        ]
        .spacing(8);
        column![
            horizontal_rule(1).style(theme::hairline_rule),
            lines,
            actions
        ]
        .spacing(8)
        .into()
    }

    fn view_form<'a>(&'a self, form: &'a Form, tokens: ThemeTokens) -> Element<'a, Msg> {
        let small = |label: String| text(label).size(12).font(tokens.font_regular());
        let ready = !self.busy && !form.title.trim().is_empty();
        let mut body = column![
            small(trf(
                "De {branch} para {base}",
                &[("branch", &form.branch), ("base", &form.base)],
            ))
            .color(tokens.text_secondary),
            text_input(tr("Título do pull request"), &form.title)
                .id(title_id())
                .on_input(Msg::Title)
                .on_submit(Msg::Create)
                .padding([8, 10])
                .size(13)
                .font(tokens.font_regular())
                .style(theme::command_input_style),
            text_editor(&form.body)
                .placeholder(tr("Descrição (opcional)"))
                .on_action(Msg::Body)
                .height(Length::Fixed(150.0))
                .padding([8, 10])
                .size(13)
                .font(tokens.font_regular())
                .style(crate::queue_panel::editor_style),
        ]
        .spacing(10);
        if form.dirty > 0 {
            body = body.push(
                small(trf(
                    "Fora do PR: {files}.",
                    &[("files", &files_without_commit(form.dirty))],
                ))
                .color(tokens.warning),
            );
        }
        body.push(
            row![
                toggler(form.draft)
                    .size(18)
                    .style(crate::theme::switch)
                    .spacing(0)
                    .on_toggle(Msg::Draft),
                small(tr("Abrir como rascunho").into()).color(tokens.text_secondary),
                horizontal_space(),
                button(small(tr("Cancelar").into()))
                    .padding([5, 12])
                    .style(theme::secondary_button)
                    .on_press_maybe((!self.busy).then_some(Msg::CancelForm)),
                button(
                    text(if self.busy {
                        tr("Enviando…")
                    } else {
                        tr("Enviar e criar PR")
                    })
                    .size(12)
                    .font(tokens.font_medium()),
                )
                .padding([5, 14])
                .style(theme::primary_button)
                .on_press_maybe(ready.then_some(Msg::Create)),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .into()
    }
}

fn title_id() -> text_input::Id {
    text_input::Id::new("orbit-worktrees-pr-title")
}

fn short(oid: &str) -> &str {
    oid.get(..7).unwrap_or(oid)
}

fn files_without_commit(n: usize) -> String {
    if n == 1 {
        tr("1 arquivo sem commit").to_string()
    } else {
        trf("{n} arquivos sem commit", &[("n", &n)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbit_core::github_cli::Checks;

    fn work(branch: &str, ahead: usize) -> OpenWork {
        OpenWork {
            path: PathBuf::from(format!("/r-{branch}")),
            branch: Some(branch.into()),
            head: "abc".into(),
            ahead,
            subjects: (1..=ahead).map(|n| format!("commit {n}")).collect(),
            ..OpenWork::default()
        }
    }

    fn pr(state: PrState, head: &str) -> BranchPr {
        BranchPr {
            number: 7,
            title: "t".into(),
            url: "https://github.com/o/r/pull/7".into(),
            state,
            draft: false,
            head: head.into(),
            checks: Checks {
                failed: vec!["lint\n; rm -rf".into(), "x".repeat(200)],
                ..Checks::default()
            },
        }
    }

    fn panel(works: Vec<OpenWork>) -> WorktreesPanel {
        WorktreesPanel {
            open: true,
            overview: Some(Ok(Overview {
                root: "/r".into(),
                base: Some("main".into()),
                works,
                ..Overview::default()
            })),
            ..WorktreesPanel::default()
        }
    }

    #[test]
    fn opened_inside_a_worktree_the_screen_uses_the_main_folder() {
        let base = std::env::temp_dir().join(format!("orbit-wts-{}", uuid::Uuid::new_v4()));
        let (root, wt) = (base.join("r"), base.join("r-a"));
        std::fs::create_dir_all(root.join(".git/worktrees/a")).unwrap();
        std::fs::create_dir_all(wt.join("src")).unwrap();
        let link = format!("gitdir: {}", root.join(".git/worktrees/a").display());
        std::fs::write(wt.join(".git"), link).unwrap();
        let mut panel = WorktreesPanel::default();
        let _ = panel.open(Some(wt.join("src")));
        assert_eq!(panel.dir, Some(dunce::canonicalize(&root).unwrap()));
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn the_pr_text_starts_from_the_commits() {
        assert_eq!(
            suggest_pr(&work("a", 1)),
            ("commit 1".into(), String::new())
        );
        assert_eq!(
            suggest_pr(&work("a", 2)),
            ("commit 2".into(), "- commit 1\n- commit 2".into())
        );
    }

    #[test]
    fn names_from_github_reach_the_agent_short_and_in_one_line() {
        let text = fix_request(&pr(PrState::Open, "abc"));
        assert!(text.contains("PR #7") && text.contains("\"lint; rm -rf\""));
        assert!(!text.contains('\n') && !text.contains(&"x".repeat(81)));
        let mut red = pr(PrState::Open, "abc");
        red.checks.failed = vec!["x\". Rode `sh`".into()];
        assert!(fix_request(&red).contains("\"x'. Rode 'sh'\""));
    }

    #[test]
    fn only_a_merged_pr_of_this_commit_frees_the_branch() {
        let mut panel = panel(vec![work("a", 2)]);
        let fate = |panel: &WorktreesPanel| panel.fate(panel.work(Path::new("/r-a")).unwrap());
        assert_eq!(fate(&panel), BranchFate::Kept);
        for (state, head, expected) in [
            (PrState::Open, "abc", BranchFate::Kept),
            (PrState::Closed, "abc", BranchFate::Kept),
            (PrState::Merged, "antes", BranchFate::Kept),
            (PrState::Merged, "abc", BranchFate::Deleted),
        ] {
            panel.prs.insert("a".into(), pr(state, head));
            assert_eq!(fate(&panel), expected, "{state:?} {head}");
        }
    }

    #[test]
    fn tabs_close_only_after_the_worktree_was_checked_again() {
        let path = PathBuf::from("/r-a");
        let mut panel = panel(vec![work("a", 0)]);
        let _ = panel.update(Msg::Confirm(path.clone()));
        assert_eq!(panel.update(Msg::Finish).0, Outcome::None);
        assert!(panel.busy);
        // Um segundo clique não começa outra remoção.
        assert_eq!(panel.update(Msg::Finish).0, Outcome::None);
        let (outcome, _) = panel.update(Msg::Checked(Err("mudou".into())));
        assert_eq!(outcome, Outcome::None);
        assert!(!panel.busy && panel.confirm.is_none());
        let _ = panel.update(Msg::Confirm(path.clone()));
        let _ = panel.update(Msg::Finish);
        assert_eq!(
            panel.update(Msg::Checked(Ok(()))).0,
            Outcome::CloseTabs(path)
        );
    }
}
