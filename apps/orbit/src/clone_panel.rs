//! "Clone repository" dialog: which repository, where to put it, and the clone itself.
//!
//! The first step takes an address or lists the repositories of the account (GitHub, through the
//! `gh` the person already uses, and Azure DevOps, with the token of the sprint panel). The second
//! asks for the folder. The clone runs in a thread of its own ([`orbit_core::git_clone`]) and
//! goes on with the dialog closed; the app adds the project when it ends.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use iced::futures::channel::{mpsc, oneshot};
use iced::keyboard::key::Named;
use iced::keyboard::{self, Key};
use iced::widget::text::Wrapping;
use iced::widget::{
    button, column, container, horizontal_rule, horizontal_space, row, text, text_input, Column,
    Row,
};
use iced::{event, Alignment, Element, Event, Length, Padding, Task};
use orbit_core::git_clone::{
    self, CloneError, CloneRequest, CloneSource, Failure, Host, Place, Progress, SourceError,
};
use orbit_core::text_fold::fold;
use orbit_core::{github_cli, WorkspaceId};

use crate::azure_panel::{self, credential, FetchError};
use crate::i18n::{tr, trf};
use crate::icons::{self, Icon};
use crate::theme::{self, dim, space, type_scale, ThemeTokens};
use crate::ui;

const QUERY_ID: &str = "orbit-clone-query";
const ORG_ID: &str = "orbit-clone-org";
const TOKEN_ID: &str = "orbit-clone-token";
const PARENT_ID: &str = "orbit-clone-parent";
const NAME_ID: &str = "orbit-clone-name";
/// Rows drawn; typing narrows the list to the others.
const MAX_ROWS: usize = 60;
/// Rows kept above the selected one when the arrows go down the list.
const ROWS_ABOVE: usize = 5;
const FORM_WIDTH: f32 = 560.0;

/// Where the list of repositories comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    GitHub,
    Azure,
}

/// A repository of the account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repo {
    name: String,
    /// Owner on GitHub, project on Azure DevOps.
    place: String,
    description: String,
    private: bool,
    source: CloneSource,
    /// Text the search looks at, folded.
    search: String,
}

impl Repo {
    fn new(
        name: &str,
        place: &str,
        description: &str,
        private: bool,
        address: &str,
    ) -> Option<Self> {
        Some(Self {
            source: CloneSource::parse(address).ok()?,
            search: fold(&format!("{place}/{name} {description}")),
            name: name.into(),
            place: place.into(),
            description: description.into(),
            private,
        })
    }
}

/// Why the list did not come.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListError {
    /// No `gh`, no account in it, or no token for the organization.
    NeedsLogin,
    /// The token was refused.
    Refused(String),
    Other(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum Listing {
    #[default]
    Idle,
    Loading,
    Ready(Vec<Repo>),
    Failed(ListError),
}

/// A project already in Orbit, to say when the repository is one of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownProject {
    pub id: WorkspaceId,
    pub name: String,
    pub cwd: PathBuf,
    /// [`CloneSource::key`] of its `origin`.
    pub repo: Option<String>,
}

impl KnownProject {
    /// Reads the `origin` of each folder. Runs `git`.
    fn read(projects: Vec<(WorkspaceId, String, PathBuf)>) -> Vec<Self> {
        projects
            .into_iter()
            .map(|(id, name, cwd)| Self {
                repo: orbit_core::links::detect_git_remote_in_dir(&cwd)
                    .and_then(|remote| CloneSource::parse(&remote.web_url).ok())
                    .map(|source| source.key()),
                id,
                name,
                cwd,
            })
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobEvent {
    Progress(Progress),
    Done(Result<(), Stop>),
}

/// Why there is no new project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stop {
    /// The folder already has this repository.
    SameRepo,
    Failed(CloneError),
}

#[derive(Debug, Clone)]
pub enum Msg {
    Known(Vec<KnownProject>),
    Query(String),
    Provider(Provider),
    NextProvider,
    Org(String),
    LoadOrg,
    Token(String),
    SaveToken,
    Reload,
    Listed(u64, Provider, Result<Vec<Repo>, ListError>),
    Move(isize),
    Pick(usize),
    Accept,
    Back,
    Parent(String),
    Name(String),
    Browse,
    Browsed(Option<PathBuf>),
    Start,
    AddFolder,
    OpenProject(WorkspaceId),
    Job(u64, JobEvent),
    CancelJob,
    /// `Esc`: one step back, or out of the dialog.
    Close,
    /// A click outside the dialog.
    Leave,
    Noop,
}

/// What the app has to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    None,
    Closed,
    Browse(PathBuf),
    Open(WorkspaceId),
    /// The folder is ready to be a project. `in_front` is false when the person left the dialog
    /// and went on with something else.
    Add {
        name: String,
        path: PathBuf,
        in_front: bool,
    },
    Notice(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum Step {
    #[default]
    Repo,
    Place(Box<CloneSource>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Problem {
    Text(String),
    Stop(Stop),
    /// The folder is this project.
    InOrbit(WorkspaceId),
}

struct Job {
    source: CloneSource,
    dest: PathBuf,
    cancel: Arc<AtomicBool>,
    progress: Progress,
}

pub struct ClonePanel {
    open: bool,
    step: Step,
    query: String,
    selected: usize,
    provider: Provider,
    github: Listing,
    azure: Listing,
    org: String,
    token: String,
    token_error: Option<String>,
    known: Vec<KnownProject>,
    parent: String,
    name: String,
    problem: Option<Problem>,
    job: Option<Job>,
    /// Changes when a list or a clone stops mattering, so a late answer is ignored.
    list_seq: u64,
    job_seq: u64,
}

impl Default for ClonePanel {
    fn default() -> Self {
        Self {
            open: false,
            step: Step::Repo,
            query: String::new(),
            selected: 0,
            provider: Provider::GitHub,
            github: Listing::Idle,
            azure: Listing::Idle,
            org: String::new(),
            token: String::new(),
            token_error: None,
            known: Vec::new(),
            parent: String::new(),
            name: String::new(),
            problem: None,
            job: None,
            list_seq: 0,
            job_seq: 0,
        }
    }
}

impl Drop for ClonePanel {
    fn drop(&mut self) {
        if let Some(job) = &self.job {
            job.cancel.store(true, Ordering::SeqCst);
        }
    }
}

/// A row of the first step.
enum Item<'a> {
    /// What is typed in the field is an address.
    Typed(Box<CloneSource>),
    Listed(&'a Repo),
}

impl Item<'_> {
    fn source(&self) -> &CloneSource {
        match self {
            Self::Typed(source) => source,
            Self::Listed(repo) => &repo.source,
        }
    }
}

impl ClonePanel {
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Name and percentage of the clone under way, for who closed the dialog.
    pub fn running(&self) -> Option<(&str, u8)> {
        let job = self.job.as_ref()?;
        let percent = (job.progress.fraction() * 100.0).round() as u8;
        Some((folder_of(&job.dest), percent))
    }

    /// Opens on the clone under way, or on a new one. `parent` is where the projects of the
    /// person live and `org` the Azure DevOps organization of the project on screen.
    pub fn open(
        &mut self,
        parent: &Path,
        org: &str,
        projects: Vec<(WorkspaceId, String, PathBuf)>,
    ) -> Task<Msg> {
        self.open = true;
        if self.job.is_some() {
            return Task::none();
        }
        let failed = self.problem.is_some() && matches!(self.step, Step::Place(_));
        if !failed {
            self.step = Step::Repo;
            self.query.clear();
            self.selected = 0;
            self.problem = None;
            self.parent = parent.display().to_string();
        }
        if self.org.is_empty() {
            self.org = org.trim().to_string();
            if !self.org.is_empty() {
                self.provider = Provider::Azure;
            }
        }
        let known = Task::perform(in_thread(move || KnownProject::read(projects)), |known| {
            Msg::Known(known.unwrap_or_default())
        });
        Task::batch([known, self.load(false), self.focus_step()])
    }

    fn close(&mut self) {
        self.open = false;
        self.token.clear();
        self.token_error = None;
    }

    fn focus_step(&self) -> Task<Msg> {
        let id = match &self.step {
            Step::Place(_) => PARENT_ID,
            Step::Repo if self.provider == Provider::Azure && self.org.is_empty() => ORG_ID,
            Step::Repo => QUERY_ID,
        };
        Task::batch([
            text_input::focus(text_input::Id::new(id)),
            text_input::move_cursor_to_end(text_input::Id::new(id)),
        ])
    }

    fn listing(&self) -> &Listing {
        match self.provider {
            Provider::GitHub => &self.github,
            Provider::Azure => &self.azure,
        }
    }

    fn listing_mut(&mut self, provider: Provider) -> &mut Listing {
        match provider {
            Provider::GitHub => &mut self.github,
            Provider::Azure => &mut self.azure,
        }
    }

    /// Asks for the repositories of the provider on screen. A list already here stays on screen
    /// until the new one comes.
    fn load(&mut self, again: bool) -> Task<Msg> {
        let provider = self.provider;
        let org = self.org.trim().to_string();
        if provider == Provider::Azure && org.is_empty() {
            self.azure = Listing::Idle;
            return Task::none();
        }
        if !matches!(self.listing(), Listing::Ready(_)) || again {
            *self.listing_mut(provider) = Listing::Loading;
        }
        self.list_seq += 1;
        let seq = self.list_seq;
        Task::perform(
            in_thread(move || match provider {
                Provider::GitHub => github_repos(),
                Provider::Azure => azure_repos(&org),
            }),
            move |found| {
                let interrupted = || ListError::Other(tr("A busca foi interrompida.").into());
                Msg::Listed(seq, provider, found.unwrap_or_else(|| Err(interrupted())))
            },
        )
    }

    fn items(&self) -> Vec<Item<'_>> {
        let mut items = Vec::new();
        let typed = CloneSource::parse(&self.query).ok();
        let key = typed.as_ref().map(CloneSource::key);
        if let Some(source) = typed {
            items.push(Item::Typed(Box::new(source)));
        }
        if let Listing::Ready(repos) = self.listing() {
            let query = fold(self.query.trim());
            let words: Vec<&str> = query.split_whitespace().collect();
            items.extend(
                repos
                    .iter()
                    .filter(|r| words.iter().all(|w| r.search.contains(w)))
                    .filter(|r| key.as_ref() != Some(&r.source.key()))
                    .map(Item::Listed),
            );
        }
        items
    }

    /// The project of Orbit that already is this repository.
    fn known_repo(&self, source: &CloneSource) -> Option<&KnownProject> {
        let key = source.key();
        self.known.iter().find(|k| k.repo.as_ref() == Some(&key))
    }

    fn dest(&self) -> Option<PathBuf> {
        let parent = crate::app::expand_tilde_path(self.parent.trim());
        let name = self.name.trim();
        (parent.is_absolute() && !name.is_empty()).then(|| parent.join(name))
    }

    pub fn update(&mut self, msg: Msg) -> (Outcome, Task<Msg>) {
        let none = |task| (Outcome::None, task);
        match msg {
            Msg::Known(known) => self.known = known,
            Msg::Query(query) => {
                self.query = query;
                self.selected = 0;
                self.problem = None;
            }
            Msg::Provider(provider) => {
                self.provider = provider;
                self.selected = 0;
                self.token.clear();
                self.token_error = None;
                let load = self.load(false);
                return none(Task::batch([load, self.focus_step()]));
            }
            // A `Tab` pressed while the step was changing.
            Msg::NextProvider if self.step != Step::Repo => {
                return none(iced::widget::focus_next());
            }
            Msg::NextProvider => {
                let next = match self.provider {
                    Provider::GitHub => Provider::Azure,
                    Provider::Azure => Provider::GitHub,
                };
                return self.update(Msg::Provider(next));
            }
            Msg::Org(org) => {
                self.org = org;
                self.azure = Listing::Idle;
                self.list_seq += 1;
            }
            Msg::LoadOrg => {
                let load = self.load(true);
                return none(Task::batch([load, self.focus_step()]));
            }
            Msg::Reload => return none(self.load(true)),
            Msg::Token(token) => {
                self.token = token;
                self.token_error = None;
            }
            Msg::SaveToken => return self.save_token(),
            Msg::Listed(seq, provider, found) => {
                if seq == self.list_seq {
                    *self.listing_mut(provider) = match found {
                        Ok(repos) => Listing::Ready(repos),
                        Err(error) => Listing::Failed(error),
                    };
                    let len = self.items().len();
                    self.selected = self.selected.min(len.saturating_sub(1));
                }
            }
            Msg::Move(delta) => {
                let len = self.items().len() as isize;
                if self.step == Step::Repo && self.job.is_none() && len > 0 {
                    self.selected = (self.selected as isize + delta).rem_euclid(len) as usize;
                }
            }
            Msg::Pick(index) => {
                self.selected = index;
                return self.update(Msg::Accept);
            }
            Msg::Accept => match self.step {
                _ if self.job.is_some() => {}
                Step::Place(_) => return self.start(),
                Step::Repo => return none(self.choose()),
            },
            Msg::Back => {
                self.step = Step::Repo;
                self.problem = None;
                self.token.clear();
                return none(self.focus_step());
            }
            Msg::Parent(parent) => {
                self.parent = parent;
                self.problem = None;
            }
            Msg::Name(name) => {
                self.name = name;
                self.problem = None;
            }
            Msg::Browse => {
                let from = crate::app::expand_tilde_path(self.parent.trim());
                return (Outcome::Browse(from), Task::none());
            }
            Msg::Browsed(Some(path)) => {
                self.parent = path.display().to_string();
                self.problem = None;
            }
            Msg::Browsed(None) => {}
            Msg::Start => return self.start(),
            Msg::AddFolder => {
                if let Some(path) = self.dest() {
                    let name = folder_of(&path).to_string();
                    self.finish();
                    return (
                        Outcome::Add {
                            name,
                            path,
                            in_front: true,
                        },
                        Task::none(),
                    );
                }
            }
            Msg::OpenProject(id) => {
                self.finish();
                return (Outcome::Open(id), Task::none());
            }
            Msg::Job(seq, event) => {
                if seq == self.job_seq {
                    return (self.job_event(event), Task::none());
                }
            }
            Msg::CancelJob => {
                if let Some(job) = &self.job {
                    job.cancel.store(true, Ordering::SeqCst);
                }
            }
            Msg::Close => {
                // With the clone under way, or on the first step, Esc leaves the dialog.
                if self.job.is_none() && self.step != Step::Repo {
                    return self.update(Msg::Back);
                }
                return self.update(Msg::Leave);
            }
            Msg::Leave => {
                self.close();
                return (Outcome::Closed, Task::none());
            }
            Msg::Noop => {}
        }
        (Outcome::None, Task::none())
    }

    /// Everything is done: the next time starts from scratch.
    fn finish(&mut self) {
        self.close();
        self.step = Step::Repo;
        self.problem = None;
        self.query.clear();
    }

    /// Goes to the second step with the selected repository.
    fn choose(&mut self) -> Task<Msg> {
        let chosen = self
            .items()
            .get(self.selected)
            .map(|item| item.source().clone());
        let source = match chosen {
            Some(source) => source,
            None => {
                // Words that found nothing are not a wrong address: the list already says so.
                let looks_like_address = self.query.contains(['/', ':', '@']);
                let error = CloneSource::parse(&self.query).err();
                self.problem = error
                    .filter(|e| looks_like_address && *e != SourceError::Empty)
                    .map(|e| Problem::Text(e.to_string()));
                return Task::none();
            }
        };
        self.name = source.name.clone();
        self.step = Step::Place(Box::new(source));
        self.problem = None;
        self.focus_step()
    }

    fn save_token(&mut self) -> (Outcome, Task<Msg>) {
        let token = std::mem::take(&mut self.token);
        let org = match &self.step {
            Step::Place(source) => match &source.host {
                Host::AzureDevOps { org } => org.clone(),
                _ => return (Outcome::None, Task::none()),
            },
            Step::Repo => self.org.trim().to_string(),
        };
        if token.trim().is_empty() || org.is_empty() {
            return (Outcome::None, Task::none());
        }
        if let Err(error) = credential::save(&org, &token) {
            self.token_error = Some(error);
            return (Outcome::None, Task::none());
        }
        match self.step {
            Step::Place(_) => self.start(),
            Step::Repo => {
                let load = self.load(true);
                (Outcome::None, Task::batch([load, self.focus_step()]))
            }
        }
    }

    /// Checks the folder and starts the clone.
    fn start(&mut self) -> (Outcome, Task<Msg>) {
        let Step::Place(source) = &self.step else {
            return (Outcome::None, Task::none());
        };
        if self.job.is_some() {
            return (Outcome::None, Task::none());
        }
        let source = (**source).clone();
        self.problem = git_clone::folder_name_problem(&self.name)
            .map(|problem| Problem::Text(problem.to_string()));
        if self.problem.is_some() {
            return (Outcome::None, Task::none());
        }
        let Some(dest) = self.dest() else {
            let problem = tr("Informe o caminho completo da pasta onde clonar.");
            self.problem = Some(Problem::Text(problem.to_string()));
            return (Outcome::None, Task::none());
        };
        if let Some(known) = self.known.iter().find(|k| k.cwd == dest) {
            self.problem = Some(Problem::InOrbit(known.id));
            return (Outcome::None, Task::none());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.job = Some(Job {
            source: source.clone(),
            dest: dest.clone(),
            cancel: cancel.clone(),
            progress: Progress::default(),
        });
        self.job_seq += 1;
        let seq = self.job_seq;
        let events = clone_in_thread(source, dest, cancel);
        let task = Task::run(events, move |event| Msg::Job(seq, event));
        (Outcome::None, task)
    }

    fn job_event(&mut self, event: JobEvent) -> Outcome {
        let done = match event {
            JobEvent::Progress(progress) => {
                if let Some(job) = &mut self.job {
                    job.progress = progress;
                }
                return Outcome::None;
            }
            JobEvent::Done(done) => done,
        };
        let Some(job) = self.job.take() else {
            return Outcome::None;
        };
        let in_front = self.open;
        let name = folder_of(&job.dest).to_string();
        let stop = match done {
            Ok(()) => {
                self.finish();
                return Outcome::Add {
                    name,
                    path: job.dest.clone(),
                    in_front,
                };
            }
            Err(stop) => stop,
        };
        let cancelled =
            matches!(&stop, Stop::Failed(e) if e.kind == Failure::Cancelled && !e.left_behind);
        let notice = match &stop {
            Stop::Failed(error) => explain(error, &job.source, &job.dest),
            Stop::SameRepo => tr("Este repositório já está clonado nessa pasta.").to_string(),
        };
        self.problem = (!cancelled).then_some(Problem::Stop(stop));
        if in_front {
            Outcome::None
        } else if cancelled {
            Outcome::Notice(notice)
        } else {
            Outcome::Notice(trf(
                "{name} não foi clonado. {reason}",
                &[("name", &name), ("reason", &notice)],
            ))
        }
    }

    // ---- View ----

    pub fn view(&self, tokens: ThemeTokens, room: f32) -> Element<'_, Msg> {
        match (&self.job, &self.step) {
            (Some(job), _) => self.view_job(job, tokens),
            (None, Step::Place(source)) => self.view_place(source, tokens),
            (None, Step::Repo) => self.view_repos(tokens, room),
        }
    }

    fn view_repos(&self, tokens: ThemeTokens, room: f32) -> Element<'_, Msg> {
        let segment = |label: &'static str, provider: Provider| {
            button(
                text(label)
                    .size(type_scale::META)
                    .font(tokens.font_medium())
                    .wrapping(Wrapping::None),
            )
            .padding([4, 10])
            .style(theme::settings_segment_button(self.provider == provider))
            .on_press(Msg::Provider(provider))
        };
        let head = row![
            ui::command_field(
                Icon::GitBranch,
                tr("Cole o endereço ou busque nos seus repositórios"),
                &self.query,
                text_input::Id::new(QUERY_ID),
                Msg::Query,
                Msg::Accept,
                tokens,
            ),
            container(
                row![
                    segment("GitHub", Provider::GitHub),
                    segment("Azure DevOps", Provider::Azure),
                ]
                .spacing(space::XXS),
            )
            .padding(2)
            .style(theme::settings_segment_track),
        ]
        .spacing(space::MD)
        .align_y(Alignment::Center);

        let mut list = Column::new().spacing(space::XXS);
        if let Some(Problem::Text(problem)) = &self.problem {
            list = list.push(container(note(problem, tokens.danger, tokens)).padding([6, 10]));
        }
        if self.provider == Provider::Azure {
            list = list.push(self.view_org(tokens));
        }
        let items = self.items();
        // The arrows go past what fits: the rows above leave, so the selected one is in sight.
        let first = self.selected.saturating_sub(ROWS_ABOVE);
        for (index, item) in items.iter().enumerate().skip(first).take(MAX_ROWS) {
            list = list.push(self.view_item(index, item, tokens));
        }
        if items.len() > first + MAX_ROWS {
            list = list.push(
                container(note(
                    trf(
                        "Mais {n}. Digite para achar.",
                        &[("n", &(items.len() - first - MAX_ROWS))],
                    ),
                    tokens.text_muted,
                    tokens,
                ))
                .padding([6, 10]),
            );
        }
        if let Some(status) = self.view_listing(items.is_empty(), tokens) {
            list = list.push(status);
        }

        let mut foot = row![].spacing(14).align_y(Alignment::Center);
        if !items.is_empty() {
            foot = foot.push(ui::hints(tr("Enter: Escolher"), tokens));
        }
        foot = foot
            .push(ui::hints(tr("Tab: Trocar de conta"), tokens))
            .push(ui::hints(tr("Esc: Fechar"), tokens))
            .push(horizontal_space());
        if let Listing::Ready(repos) = self.listing() {
            foot = foot.push(note(
                match repos.len() {
                    1 => tr("1 repositório").to_string(),
                    n => trf("{n} repositórios", &[("n", &n)]),
                },
                tokens.text_muted,
                tokens,
            ));
        }
        ui::command_card(head, list, foot, (dim::PALETTE_WIDTH, room.min(560.0)))
    }

    fn view_org(&self, tokens: ThemeTokens) -> Element<'_, Msg> {
        let ready = !self.org.trim().is_empty();
        container(
            row![
                note(tr("Organização"), tokens.text_secondary, tokens),
                field(
                    tr("nome em dev.azure.com/nome"),
                    &self.org,
                    ORG_ID,
                    Msg::Org,
                    Msg::LoadOrg,
                    tokens,
                ),
                action(tr("Listar"), ready.then_some(Msg::LoadOrg), false, tokens,),
            ]
            .spacing(space::SM)
            .align_y(Alignment::Center),
        )
        .padding(Padding {
            top: space::XS,
            right: 10.0,
            bottom: space::SM,
            left: 10.0,
        })
        .into()
    }

    fn view_item<'a>(
        &'a self,
        index: usize,
        item: &Item<'a>,
        tokens: ThemeTokens,
    ) -> Element<'a, Msg> {
        let source = item.source();
        let (icon, title, below) = match item {
            Item::Typed(source) => (
                Icon::GitBranch,
                trf("Clonar {name}", &[("name", &source.name)]),
                source.label.clone(),
            ),
            Item::Listed(repo) => (
                Icon::Folder,
                repo.name.clone(),
                if repo.description.is_empty() {
                    repo.place.clone()
                } else {
                    format!("{} · {}", repo.place, repo.description)
                },
            ),
        };
        let mut line = row![
            icons::icon(icon, 16.0, tokens.text_secondary),
            column![
                text(title)
                    .size(type_scale::BODY)
                    .font(tokens.font_medium())
                    .color(tokens.text_primary)
                    .wrapping(Wrapping::None),
                note(below, tokens.text_muted, tokens).wrapping(Wrapping::None),
            ]
            .spacing(space::XXS)
            .width(Length::Fill)
            .clip(true),
        ]
        .spacing(space::MD)
        .align_y(Alignment::Center);
        if matches!(item, Item::Listed(repo) if repo.private) {
            line = line.push(note(tr("privado"), tokens.text_muted, tokens));
        }
        if self.known_repo(source).is_some() {
            line = line.push(note(tr("já no Orbit"), tokens.accent, tokens));
        }
        button(line)
            .width(Length::Fill)
            .padding([7, 10])
            .style(theme::palette_item_button(index == self.selected))
            .on_press(Msg::Pick(index))
            .into()
    }

    /// What to say below the list: loading, login, failure or nothing found.
    fn view_listing(&self, empty: bool, tokens: ThemeTokens) -> Option<Element<'_, Msg>> {
        let block = |title: &str, body: &str, button: Option<Element<'static, Msg>>| {
            let mut content = column![text(title.to_string())
                .size(type_scale::BODY)
                .font(tokens.font_medium())
                .color(tokens.text_secondary)]
            .spacing(6)
            .align_x(Alignment::Center);
            if !body.is_empty() {
                content = content.push(
                    note(body.to_string(), tokens.text_muted, tokens)
                        .align_x(iced::alignment::Horizontal::Center),
                );
            }
            container(content.push_maybe(button))
                .padding([18, 24])
                .center_x(Length::Fill)
                .into()
        };
        let again = || {
            Some(action(
                tr("Tentar de novo"),
                Some(Msg::Reload),
                false,
                tokens,
            ))
        };
        match self.listing() {
            Listing::Idle => (self.provider == Provider::Azure && empty).then(|| {
                block(
                    tr("De qual organização?"),
                    tr("Informe o nome dela para ver os repositórios, ou cole o endereço de um acima."),
                    None,
                )
            }),
            Listing::Loading => Some(block(tr("Buscando os seus repositórios..."), "", None)),
            Listing::Ready(repos) if repos.is_empty() && empty => Some(block(
                tr("Nenhum repositório nesta conta"),
                tr("Cole acima o endereço do que você quer clonar."),
                None,
            )),
            Listing::Ready(_) if empty => Some(block(
                tr("Nada encontrado"),
                tr("Tente outras palavras ou cole o endereço do repositório."),
                None,
            )),
            Listing::Ready(_) => None,
            Listing::Failed(ListError::NeedsLogin) if self.provider == Provider::GitHub => {
                Some(block(
                    tr("Entre no GitHub para ver os seus repositórios"),
                    tr("Instale o GitHub CLI (gh) e rode gh auth login num terminal. Colar o endereço funciona sem ele."),
                    again(),
                ))
            }
            Listing::Failed(ListError::NeedsLogin) => {
                Some(container(self.view_token(&self.org, tokens)).padding(10).into())
            }
            Listing::Failed(ListError::Refused(message)) => Some(
                container(
                    column![
                        note(message, tokens.danger, tokens),
                        self.view_token(&self.org, tokens),
                    ]
                    .spacing(space::MD),
                )
                .padding(10)
                .into(),
            ),
            Listing::Failed(ListError::Other(message)) => Some(block(
                tr("Não consegui listar os repositórios"),
                message,
                again(),
            )),
        }
    }

    /// Asks for the Azure DevOps token, where the system has a safe to keep it.
    fn view_token(&self, org: &str, tokens: ThemeTokens) -> Element<'_, Msg> {
        let mut form = Column::new().spacing(space::SM);
        if credential::store_available() {
            form = form
                .push(note(
                    trf(
                        "Gere um token (PAT) em dev.azure.com/{org} com leitura em Code. Ele fica só no Gerenciador de Credenciais do Windows, nunca em arquivo.",
                        &[("org", &org.trim())],
                    ),
                    tokens.text_secondary,
                    tokens,
                ))
                .push(
                    row![
                        text_input(tr("Cole o PAT aqui"), &self.token)
                            .id(text_input::Id::new(TOKEN_ID))
                            .secure(true)
                            .on_input(Msg::Token)
                            .on_submit(Msg::SaveToken)
                            .font(tokens.font_regular())
                            .padding([7, 10])
                            .size(type_scale::BODY)
                            .style(theme::command_input_style),
                        action(
                            tr("Salvar"),
                            (!self.token.trim().is_empty()).then_some(Msg::SaveToken),
                            true,
                            tokens,
                        ),
                    ]
                    .spacing(space::SM)
                    .align_y(Alignment::Center),
                );
        } else {
            form = form.push(note(
                trf(
                    "Neste sistema o Orbit não guarda o token. Defina {var} no ambiente antes de abrir o Orbit, com um PAT de leitura em Code.",
                    &[("var", &credential::ENV_VAR)],
                ),
                tokens.text_secondary,
                tokens,
            ));
        }
        if let Some(error) = &self.token_error {
            form = form.push(note(error, tokens.warning, tokens));
        }
        form.into()
    }

    fn view_place<'a>(&'a self, source: &'a CloneSource, tokens: ThemeTokens) -> Element<'a, Msg> {
        let label = |value: &'static str| {
            text(value)
                .size(type_scale::META)
                .font(tokens.font_medium())
                .color(tokens.text_secondary)
        };
        let mut form = Column::new().spacing(space::LG);
        if let Some(known) = self.known_repo(source) {
            form = form.push(
                row![
                    note(
                        trf(
                            "Você já tem este repositório no Orbit, em {path}.",
                            &[("path", &crate::app::display_workspace_path(&known.cwd))],
                        ),
                        tokens.text_secondary,
                        tokens,
                    )
                    .width(Length::Fill),
                    action(tr("Abrir"), Some(Msg::OpenProject(known.id)), false, tokens),
                ]
                .spacing(space::MD)
                .align_y(Alignment::Center),
            );
        }
        form = form
            .push(
                column![
                    label(tr("Clonar dentro de")),
                    row![
                        field(
                            tr("Pasta onde ficam os seus projetos"),
                            &self.parent,
                            PARENT_ID,
                            Msg::Parent,
                            Msg::Start,
                            tokens,
                        ),
                        action(tr("Escolher..."), Some(Msg::Browse), false, tokens),
                    ]
                    .spacing(space::SM)
                    .align_y(Alignment::Center),
                ]
                .spacing(6),
            )
            .push(
                column![
                    label(tr("Nome da pasta e do projeto")),
                    field(
                        &source.name,
                        &self.name,
                        NAME_ID,
                        Msg::Name,
                        Msg::Start,
                        tokens
                    ),
                ]
                .spacing(6),
            );
        if let Some(problem) = &self.problem {
            form = form.push(self.view_problem(problem, source, tokens));
        } else if let Some(dest) = self.dest() {
            form = form.push(note(
                trf(
                    "O projeto vai ficar em {path}",
                    &[("path", &crate::app::display_workspace_path(&dest))],
                ),
                tokens.text_muted,
                tokens,
            ));
        }
        dialog_card(
            tr("Onde clonar?").to_string(),
            &source.label,
            form.into(),
            row![
                ui::hints(tr("Enter: Clonar"), tokens),
                ui::hints(tr("Esc: Voltar"), tokens),
                horizontal_space(),
                action(tr("Voltar"), Some(Msg::Back), false, tokens),
                action(tr("Clonar"), Some(Msg::Start), true, tokens),
            ],
            tokens,
        )
    }

    fn view_problem<'a>(
        &'a self,
        problem: &'a Problem,
        source: &'a CloneSource,
        tokens: ThemeTokens,
    ) -> Element<'a, Msg> {
        let danger = |message: String| note(message, tokens.danger, tokens);
        match problem {
            Problem::Text(message) => danger(message.clone()).into(),
            Problem::InOrbit(id) => row![
                note(
                    tr("Esta pasta já é um projeto do Orbit."),
                    tokens.warning,
                    tokens
                )
                .width(Length::Fill),
                action(tr("Abrir"), Some(Msg::OpenProject(*id)), false, tokens),
            ]
            .align_y(Alignment::Center)
            .into(),
            Problem::Stop(Stop::SameRepo) => row![
                note(
                    tr("Este repositório já está clonado nessa pasta."),
                    tokens.warning,
                    tokens
                )
                .width(Length::Fill),
                action(
                    tr("Adicionar ao Orbit"),
                    Some(Msg::AddFolder),
                    false,
                    tokens
                ),
            ]
            .align_y(Alignment::Center)
            .into(),
            Problem::Stop(Stop::Failed(error)) => {
                let dest = self.dest().unwrap_or_default();
                let mut lines = column![danger(explain(error, source, &dest))].spacing(space::SM);
                if !error.detail.is_empty() {
                    lines = lines.push(
                        text(error.detail.as_str())
                            .size(type_scale::LABEL)
                            .font(tokens.font_regular())
                            .color(tokens.text_muted)
                            .wrapping(Wrapping::WordOrGlyph),
                    );
                }
                let wants_token = matches!(error.kind, Failure::Login | Failure::NotFound)
                    && source.url.starts_with("https://");
                if let (true, Host::AzureDevOps { org }) = (wants_token, &source.host) {
                    lines = lines.push(self.view_token(org, tokens));
                }
                lines.into()
            }
        }
    }

    fn view_job<'a>(&'a self, job: &'a Job, tokens: ThemeTokens) -> Element<'a, Msg> {
        let progress = &job.progress;
        let cancelling = job.cancel.load(Ordering::SeqCst);
        let fraction = progress.fraction();
        let stage = if cancelling {
            tr("Cancelando...")
        } else {
            progress.stage.label()
        };
        let body = column![
            row![
                note(stage, tokens.text_primary, tokens),
                horizontal_space(),
                note(progress.detail.as_str(), tokens.text_muted, tokens),
                note(
                    format!("{}%", (fraction * 100.0).round() as u8),
                    tokens.text_secondary,
                    tokens
                ),
            ]
            .spacing(space::MD),
            ui::progress(fraction, tokens.accent),
            note(
                crate::app::display_workspace_path(&job.dest),
                tokens.text_muted,
                tokens
            ),
        ]
        .spacing(space::MD);
        dialog_card(
            trf("Clonando {name}", &[("name", &folder_of(&job.dest))]),
            &job.source.label,
            body.into(),
            row![
                ui::hints(tr("Esc: Continuar em segundo plano"), tokens),
                horizontal_space(),
                action(
                    tr("Cancelar"),
                    (!cancelling).then_some(Msg::CancelJob),
                    false,
                    tokens
                ),
            ],
            tokens,
        )
    }
}

/// The message of a failure, with what was left on the disk.
fn explain(error: &CloneError, source: &CloneSource, dest: &Path) -> String {
    let message = error.message(source);
    if error.left_behind {
        let left = trf(
            "Parte dos arquivos ficou em {path}; apague essa pasta antes de tentar de novo.",
            &[("path", &dest.display())],
        );
        return format!("{message} {left}");
    }
    message
}

fn folder_of(path: &Path) -> &str {
    path.file_name().and_then(|n| n.to_str()).unwrap_or("repo")
}

fn github_repos() -> Result<Vec<Repo>, ListError> {
    let repos = github_cli::account_repos().map_err(|error| match error {
        Ok(github_cli::NoCli) => ListError::NeedsLogin,
        Err(said) => ListError::Other(said),
    })?;
    Ok(repos
        .iter()
        .filter_map(|r| {
            let (owner, name) = r.full_name.split_once('/')?;
            Repo::new(name, owner, &r.description, r.private, &r.clone_url)
        })
        .collect())
}

fn azure_repos(org: &str) -> Result<Vec<Repo>, ListError> {
    let repos = azure_panel::fetch_repositories(org).map_err(|error| match error {
        FetchError::NoToken => ListError::NeedsLogin,
        FetchError::Unauthorized(message) => ListError::Refused(message),
        FetchError::Other(message) => ListError::Other(message),
    })?;
    Ok(repos
        .iter()
        .filter_map(|r| Repo::new(&r.name, &r.project, "", false, &r.clone_url))
        .collect())
}

/// Clones in a thread of its own; the last event says how it ended.
fn clone_in_thread(
    source: CloneSource,
    dest: PathBuf,
    cancel: Arc<AtomicBool>,
) -> mpsc::UnboundedReceiver<JobEvent> {
    let (tx, rx) = mpsc::unbounded();
    let last = tx.clone();
    let work = move || {
        let mut shown = Progress::default();
        let done = match git_clone::look_at(&dest, &source) {
            Place::SameRepo => Err(Stop::SameRepo),
            // The clone itself refuses a folder with something in it.
            Place::Taken | Place::Free => {
                let azure_token = match &source.host {
                    Host::AzureDevOps { org } => credential::load(org),
                    _ => None,
                };
                let github_cli = source.host == Host::GitHub && github_cli::is_installed();
                let request = CloneRequest {
                    logins: source.logins(github_cli, azure_token),
                    source,
                    dest,
                };
                git_clone::clone_repository(&request, &cancel, &mut |progress| {
                    // Each event redraws the window, and git writes many lines a second.
                    if (progress.stage, progress.percent) != (shown.stage, shown.percent) {
                        shown = progress.clone();
                        let _ = tx.unbounded_send(JobEvent::Progress(progress));
                    }
                })
                .map_err(Stop::Failed)
            }
        };
        let _ = tx.unbounded_send(JobEvent::Done(done));
    };
    let spawned = std::thread::Builder::new()
        .name("orbit-clone".into())
        .spawn(work);
    if let Err(error) = spawned {
        let error = CloneError {
            kind: Failure::Other,
            detail: error.to_string(),
            left_behind: false,
        };
        let _ = last.unbounded_send(JobEvent::Done(Err(Stop::Failed(error))));
    }
    rx
}

async fn in_thread<T, F>(f: F) -> Option<T>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    let (tx, rx) = oneshot::channel();
    std::thread::Builder::new()
        .name("orbit-clone-list".into())
        .spawn(move || {
            let _ = tx.send(f());
        })
        .ok()?;
    rx.await.ok()
}

// ---- Pieces ----

fn note<'a>(
    value: impl text::IntoFragment<'a>,
    color: iced::Color,
    tokens: ThemeTokens,
) -> text::Text<'a, iced::Theme, iced::Renderer> {
    text(value)
        .size(type_scale::META)
        .font(tokens.font_regular())
        .color(color)
}

fn action<'a>(
    label: &'a str,
    on_press: Option<Msg>,
    primary: bool,
    tokens: ThemeTokens,
) -> Element<'a, Msg> {
    button(
        text(label)
            .size(type_scale::META)
            .font(tokens.font_medium())
            .wrapping(Wrapping::None),
    )
    .padding([7, 12])
    .style(if primary {
        theme::primary_button
    } else {
        theme::secondary_button
    })
    .on_press_maybe(on_press)
    .into()
}

fn field<'a>(
    placeholder: &str,
    value: &str,
    id: &'static str,
    on_input: impl Fn(String) -> Msg + 'a,
    on_submit: Msg,
    tokens: ThemeTokens,
) -> Element<'a, Msg> {
    text_input(placeholder, value)
        .id(text_input::Id::new(id))
        .on_input(on_input)
        .on_submit(on_submit)
        .font(tokens.font_regular())
        .padding([7, 10])
        .size(type_scale::BODY)
        .style(theme::command_input_style)
        .into()
}

/// Title, body and foot, split by lines that reach the edges.
fn dialog_card<'a>(
    title: String,
    subtitle: &'a str,
    body: Element<'a, Msg>,
    foot: Row<'a, Msg>,
    tokens: ThemeTokens,
) -> Element<'a, Msg> {
    let line = || horizontal_rule(1).style(theme::hairline_rule);
    container(column![
        container(
            column![
                text(title)
                    .size(type_scale::FIELD)
                    .font(tokens.font_semibold())
                    .color(tokens.text_primary)
                    .wrapping(Wrapping::None),
                note(subtitle, tokens.text_muted, tokens).wrapping(Wrapping::None),
            ]
            .spacing(space::XS)
            .clip(true),
        )
        .padding([space::MD, space::LG]),
        line(),
        container(body).padding(space::LG),
        line(),
        container(foot.spacing(space::SM).align_y(Alignment::Center))
            .padding([space::MD, space::LG]),
    ])
    .padding(1)
    .width(Length::Fixed(FORM_WIDTH))
    .style(theme::palette_card)
    .into()
}

pub fn key_msg(event: &Event, status: event::Status) -> Option<Msg> {
    let Event::Keyboard(keyboard::Event::KeyPressed { key, .. }) = event else {
        return None;
    };
    match key {
        Key::Named(Named::Escape) => Some(Msg::Close),
        Key::Named(Named::ArrowUp) => Some(Msg::Move(-1)),
        Key::Named(Named::ArrowDown) => Some(Msg::Move(1)),
        Key::Named(Named::Enter) if status == event::Status::Ignored => Some(Msg::Accept),
        _ => None,
    }
}

impl ClonePanel {
    /// `Tab` goes to the other account on the first step and to the next field on the second.
    pub fn tab_changes_provider(&self) -> bool {
        self.job.is_none() && self.step == Step::Repo
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repos() -> Vec<Repo> {
        [
            ("loja", "acme", "Loja de peças", true),
            ("site", "acme", "", false),
            ("loja-api", "caio", "", false),
        ]
        .into_iter()
        .map(|(name, owner, about, private)| {
            let address = format!("https://github.com/{owner}/{name}.git");
            Repo::new(name, owner, about, private, &address).unwrap()
        })
        .collect()
    }

    fn panel() -> ClonePanel {
        let parent = std::env::temp_dir();
        let mut p = ClonePanel::default();
        let _ = p.open(&parent, "", Vec::new());
        let seq = p.list_seq;
        let _ = p.update(Msg::Listed(seq, Provider::GitHub, Ok(repos())));
        p
    }

    fn names(p: &ClonePanel) -> Vec<String> {
        p.items().iter().map(|i| i.source().label.clone()).collect()
    }

    fn type_in(p: &mut ClonePanel, query: &str) {
        let _ = p.update(Msg::Query(query.into()));
    }

    #[test]
    fn the_field_filters_the_list_and_takes_an_address() {
        let mut p = panel();
        assert_eq!(names(&p).len(), 3);
        type_in(&mut p, "pecas");
        assert_eq!(names(&p), ["github.com/acme/loja"]);
        type_in(&mut p, "loja caio");
        assert_eq!(names(&p), ["github.com/caio/loja-api"]);
        type_in(&mut p, "https://dev.azure.com/acme/Vendas/_git/portal");
        assert_eq!(names(&p), ["dev.azure.com/acme/Vendas/portal"]);
        // One of the list, typed in full, does not show twice.
        type_in(&mut p, "acme/loja");
        assert_eq!(names(&p), ["github.com/acme/loja"]);
        type_in(&mut p, "nada disso");
        assert!(names(&p).is_empty());
        let _ = p.update(Msg::Accept);
        assert_eq!(p.problem, None);
        type_in(&mut p, "ftp://acme.com/loja");
        assert!(names(&p).is_empty());
        let _ = p.update(Msg::Accept);
        assert!(matches!(p.problem, Some(Problem::Text(_))));
        assert_eq!(p.step, Step::Repo);
    }

    #[test]
    fn choosing_asks_where_and_esc_goes_back_before_leaving() {
        let mut p = panel();
        let _ = p.update(Msg::Move(-1));
        let _ = p.update(Msg::Accept);
        assert!(matches!(&p.step, Step::Place(s) if s.name == "loja-api"));
        assert_eq!(p.name, "loja-api");
        assert_eq!(p.dest(), Some(std::env::temp_dir().join("loja-api")));
        assert!(!p.tab_changes_provider());
        assert_eq!(p.update(Msg::Close).0, Outcome::None);
        assert_eq!(p.step, Step::Repo);
        assert_eq!(p.update(Msg::Close).0, Outcome::Closed);
        assert!(!p.is_open());
    }

    #[test]
    fn a_bad_name_or_place_does_not_start_a_clone() {
        let mut p = panel();
        let _ = p.update(Msg::Pick(0));
        for (parent, name) in [("", "loja"), ("relativa/pasta", "loja"), ("/tmp", "a/b")] {
            let _ = p.update(Msg::Parent(parent.into()));
            let _ = p.update(Msg::Name(name.into()));
            let _ = p.update(Msg::Start);
            assert!(p.job.is_none(), "{parent} {name}");
            assert!(matches!(p.problem, Some(Problem::Text(_))));
        }
    }

    #[test]
    fn a_repository_already_in_orbit_is_pointed_out() {
        let mut p = panel();
        let id = WorkspaceId::new_v4();
        let cwd = std::env::temp_dir().join("loja");
        let _ = p.update(Msg::Known(vec![KnownProject {
            id,
            name: "loja".into(),
            cwd,
            repo: Some("github.com/acme/loja".into()),
        }]));
        let _ = p.update(Msg::Pick(0));
        let Step::Place(source) = &p.step else {
            panic!("still picking")
        };
        assert_eq!(p.known_repo(source).map(|k| k.id), Some(id));
        // The same folder is that project: nothing to clone.
        let _ = p.update(Msg::Start);
        assert!(p.job.is_none());
        assert_eq!(p.problem, Some(Problem::InOrbit(id)));
        assert_eq!(p.update(Msg::OpenProject(id)).0, Outcome::Open(id));
        assert!(!p.is_open());
    }

    #[test]
    fn late_lists_are_ignored_and_failures_say_what_to_do() {
        let mut p = panel();
        let old = p.list_seq;
        let _ = p.update(Msg::NextProvider);
        assert_eq!(p.provider, Provider::Azure);
        let _ = p.update(Msg::Org("acme".into()));
        let _ = p.update(Msg::LoadOrg);
        let _ = p.update(Msg::Listed(old, Provider::Azure, Ok(repos())));
        assert_eq!(p.azure, Listing::Loading);
        let seq = p.list_seq;
        let refused = ListError::Refused("x".into());
        let _ = p.update(Msg::Listed(seq, Provider::Azure, Err(refused.clone())));
        assert_eq!(p.azure, Listing::Failed(refused));
        // Another organization starts over.
        let _ = p.update(Msg::Org("outra".into()));
        assert_eq!(p.azure, Listing::Idle);
    }

    /// Puts the panel in the middle of a clone, without running git.
    fn cloning(p: &mut ClonePanel) -> u64 {
        let _ = p.update(Msg::Pick(0));
        let Step::Place(source) = &p.step else {
            panic!("still picking")
        };
        p.job = Some(Job {
            source: (**source).clone(),
            dest: std::env::temp_dir().join("loja"),
            cancel: Arc::default(),
            progress: Progress::default(),
        });
        p.job_seq += 1;
        p.job_seq
    }

    fn failed(kind: Failure) -> JobEvent {
        JobEvent::Done(Err(Stop::Failed(CloneError {
            kind,
            detail: "fatal: x".into(),
            left_behind: false,
        })))
    }

    #[test]
    fn the_clone_goes_on_with_the_dialog_closed() {
        let mut p = panel();
        let seq = cloning(&mut p);
        let half = Progress {
            stage: git_clone::Stage::Receiving,
            percent: 50,
            detail: String::new(),
        };
        let _ = p.update(Msg::Job(seq, JobEvent::Progress(half)));
        assert_eq!(p.update(Msg::Close).0, Outcome::Closed);
        assert_eq!(p.running(), Some(("loja", 43)));
        // Opening again shows the same clone.
        let _ = p.open(Path::new("/outra"), "", Vec::new());
        assert!(p.job.is_some());
        let _ = p.update(Msg::Leave);
        let (outcome, _) = p.update(Msg::Job(seq, JobEvent::Done(Ok(()))));
        assert_eq!(
            outcome,
            Outcome::Add {
                name: "loja".into(),
                path: std::env::temp_dir().join("loja"),
                in_front: false,
            }
        );
        assert!(p.running().is_none());
    }

    #[test]
    fn a_failure_stays_on_the_form_to_try_again() {
        let mut p = panel();
        let seq = cloning(&mut p);
        let (outcome, _) = p.update(Msg::Job(seq, failed(Failure::Network)));
        assert_eq!(outcome, Outcome::None);
        assert!(matches!(p.problem, Some(Problem::Stop(_))));
        assert!(matches!(p.step, Step::Place(_)));

        // Cancelling is not an error to read.
        let seq = cloning(panel_with(&mut p));
        let _ = p.update(Msg::CancelJob);
        assert!(p.job.as_ref().unwrap().cancel.load(Ordering::SeqCst));
        let _ = p.update(Msg::Job(seq, failed(Failure::Cancelled)));
        assert_eq!(p.problem, None);
        assert!(p.job.is_none());

        // With the dialog closed it becomes a notice, and opening again shows it.
        let seq = cloning(panel_with(&mut p));
        let _ = p.update(Msg::Leave);
        let (outcome, _) = p.update(Msg::Job(seq, failed(Failure::Login)));
        assert!(matches!(&outcome, Outcome::Notice(n) if n.starts_with("loja não foi clonado")));
        let _ = p.open(Path::new("/outra"), "", Vec::new());
        assert!(matches!(p.problem, Some(Problem::Stop(_))));
    }

    /// Back on the first step, with the same list.
    fn panel_with(p: &mut ClonePanel) -> &mut ClonePanel {
        let _ = p.update(Msg::Back);
        p
    }

    #[test]
    fn every_step_draws() {
        let tokens = theme::DARK;
        let mut p = panel();
        drop(p.view(tokens, 600.0));
        let _ = p.update(Msg::NextProvider);
        drop(p.view(tokens, 600.0));
        let _ = p.update(Msg::NextProvider);
        let seq = cloning(&mut p);
        drop(p.view(tokens, 600.0));
        for kind in [Failure::Login, Failure::PlaceTaken, Failure::Other] {
            p.job_seq = seq;
            let _ = p.update(Msg::Job(seq, failed(kind)));
            drop(p.view(tokens, 600.0));
            let _ = cloning(panel_with(&mut p));
            p.job_seq = seq;
        }
    }
}
