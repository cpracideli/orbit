//! Large requests to an agent, split into tasks.
//!
//! What the person sends to an agent tab goes first through [`orbit_core::auto_tasks::assess`].
//! A single step goes on to the agent. The rest becomes a Flow, on the same engine as the
//! Orchestrator, and a strip at the top of the tab shows the plan, the model of each step and the
//! result. When something prevents the split, the request goes back to the agent whole.

use std::sync::{Mutex, MutexGuard, PoisonError};

use iced::widget::{column, markdown};
use orbit_api::hooks::Gate;
use orbit_core::auto_tasks::{assess, default_route};
use orbit_core::orchestrator::OrchestratorProvider;
use orbit_core::orchestrator_plan::AUTO_MODEL;
use orbit_core::orchestrator_run::format_duration;
use orbit_core::{request_undo as store, SubtaskState, WaitReason};
use orbit_host::flow_auto::{AutoResult, Brought};

use crate::orchestrator_ui::{state_color, AutoStart};

use super::submit::PromptSource;
use super::*;

/// Between Enter in the terminal and the notice from the agent.
const TYPED_FOR: StdDuration = StdDuration::from_secs(3);
/// Claude puts a request it did not get back in its field: how long to wait for that.
const RETURNS_FOR: StdDuration = StdDuration::from_secs(5);
/// Size of the result that goes to the agent.
const TOLD_CHARS: usize = 6000;
/// Height of the steps and of the result; anything past it scrolls.
const ROWS_HEIGHT: f32 = 168.0;
const ANSWER_HEIGHT: f32 = 140.0;

type Typed = Arc<Mutex<HashMap<SessionId, Instant>>>;

fn lock(typed: &Typed) -> MutexGuard<'_, HashMap<SessionId, Instant>> {
    typed.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One request per tab.
#[derive(Default)]
pub(super) struct Splits {
    runs: HashMap<SessionId, Split>,
    /// Tabs where the person just pressed Enter, for the notice that comes next.
    typed: Typed,
    /// Requests still to come back to the field of the agent, which have to leave it.
    returning: HashMap<SessionId, (String, Instant)>,
}

/// The field of the agent, at the end of the screen, holds the start of `request`.
fn holds_request(screen: &str, request: &str) -> bool {
    let start: String = request
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .chars()
        .take(16)
        .collect();
    let written = screen
        .lines()
        .rev()
        .map(|line| line.trim_matches([' ', '\u{a0}', '│', '┃', '|']))
        .find_map(|line| line.strip_prefix('❯'))
        .unwrap_or_default()
        .trim_start_matches([' ', '\u{a0}']);
    !start.is_empty() && (written.starts_with(start.trim_end()) || written.starts_with("[Pasted"))
}

impl Splits {
    /// Keeps the request the person just typed, if it is worth splitting.
    pub(super) fn gate(&self) -> Gate {
        let typed = Arc::clone(&self.typed);
        Arc::new(move |session, text| {
            let at = lock(&typed).remove(&session)?;
            (at.elapsed() < TYPED_FOR && assess(text).splits()).then(|| {
                tr("O Orbit está dividindo este pedido em tasks. Acompanhe no topo da aba.")
                    .to_string()
            })
        })
    }
}

struct Split {
    text: String,
    /// Typed in the terminal of the agent, not in the composer.
    typed: bool,
    /// `None` until the Flow starts.
    run_id: Option<String>,
    folded: bool,
    /// Goes to the agent whole as soon as it is free.
    whole: bool,
    done: Option<Done>,
}

/// A step on the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Step {
    title: String,
    state: SubtaskState,
    kind: AgentKind,
    model: String,
    time: Option<StdDuration>,
}

struct Done {
    steps: Vec<Step>,
    stopped: bool,
    answer: Option<String>,
    /// `answer` ready to draw.
    page: Vec<markdown::Item>,
    /// Changes still outside the project.
    result: Option<AutoResult>,
    /// Whether they reached the branch by themselves, in words.
    branch: Option<String>,
    bring: Bring,
}

impl Done {
    fn failed(&self) -> bool {
        self.steps
            .iter()
            .any(|s| !matches!(s.state, SubtaskState::Done))
    }

    /// There are changes that are not in the project yet.
    fn waits(&self) -> bool {
        self.result.is_some() && !matches!(self.bring, Bring::Done(_))
    }
}

enum Bring {
    No,
    Going,
    Done(Brought),
    Failed(String),
}

#[derive(Debug, Clone)]
pub enum Msg {
    Fold(SessionId),
    Stop(SessionId),
    /// Send the whole request to the agent.
    Whole(SessionId),
    OpenFlow,
    Dismiss(SessionId),
    Bring(SessionId),
    /// `None`: the background task crashed.
    Brought(SessionId, String, Option<Result<Brought, String>>),
    /// Tell the agent the result.
    Tell(SessionId),
    /// A link in the result.
    Link(String),
}

/// The agent that got the request, if it can be used outside the tab.
pub(super) fn split_provider<'a>(
    providers: &'a [OrchestratorProvider],
    auto: &AutoStart,
) -> Option<&'a OrchestratorProvider> {
    providers
        .iter()
        .find(|p| p.kind == auto.default.0 && p.available && !p.custom)
}

/// What the agent is told about the work done without it.
fn told(request: &str, answer: &str, in_project: bool) -> String {
    let files = if in_project {
        tr("As mudanças já estão nos arquivos do projeto.")
    } else {
        tr("As mudanças ainda não estão nos arquivos do projeto.")
    };
    let answer = crate::orchestrator_ui::truncate_chars(answer, TOLD_CHARS);
    trf(
        "O Orbit dividiu este pedido em tasks e já as executou. Não refaça nada, use só como contexto.\n\nPedido:\n{request}\n\nResultado:\n{answer}\n\n{files}",
        &[("request", &request), ("answer", &answer), ("files", &files)],
    )
}

fn model_name(model: &str) -> String {
    if model == AUTO_MODEL {
        tr("modelo padrão").to_string()
    } else {
        model.to_string()
    }
}

impl OrbitApp {
    /// The Orchestrator is free and the tab belongs to an agent it can run.
    fn can_split(&self, sid: SessionId) -> bool {
        let Some(session) = self.session_ref(sid) else {
            return false;
        };
        let installed = |kind: AgentKind| {
            self.detected_agents
                .iter()
                .any(|a| a.kind == kind && a.is_available())
        };
        // The result waiting in the tab may be just what the new request builds on.
        let busy = self
            .splits
            .runs
            .get(&sid)
            .is_some_and(|s| s.done.as_ref().is_none_or(Done::waits));
        self.config.auto_tasks.enabled
            && !busy
            && session.kind == SessionKind::Agent
            && session.custom_agent.is_none()
            && session.agent_kind.is_some_and(installed)
            && !self.semantic.is_preparing(sid)
            && !self.prompt_hooks.holds(sid)
            && !self.orchestrator.is_active()
            && !self.flow_start_pending()
    }

    /// The agent waits for a new request, not for an answer nor for its own work to end.
    fn awaits_request(&self, sid: SessionId) -> bool {
        self.agent_trackers.get(&sid).is_some_and(|tracker| {
            matches!(
                tracker.status(),
                AgentStatus::Idle | AgentStatus::WaitingInput
            ) && !tracker.wait_reason().is_ask()
        }) && !self.agent_asks_choice(sid)
    }

    /// The request written in the composer, if it is to be split. `None`: it goes on to the agent.
    pub(super) fn split_from_composer(&mut self) -> Option<Task<Message>> {
        let sid = self.composer.open_session()?;
        if !self.can_split(sid) || !self.awaits_request(sid) {
            return None;
        }
        let (sid, text) = self
            .composer
            .take_message(|_, text| assess(text).splits())?;
        self.sync_terminal_focus();
        if self.start_split(sid, &text) {
            return Some(Task::none());
        }
        Some(self.send_message_to_agent(sid, text, PromptSource::ComposerPasted))
    }

    /// Enter in the terminal of Claude: the next request it reports comes from the person.
    pub(super) fn watch_typed_request(&self, sid: SessionId, bytes: &[u8]) {
        if !request_undo::is_enter(bytes)
            || self.session_ref(sid).and_then(|s| s.agent_kind) != Some(AgentKind::Claude)
            || !self.can_split(sid)
            || !self.awaits_request(sid)
        {
            return;
        }
        lock(&self.splits.typed).insert(sid, Instant::now());
    }

    /// The typed request that the agent did not get.
    pub(super) fn split_taken(&mut self, sid: SessionId, text: String) {
        if let Some(tracker) = self.agent_trackers.get_mut(&sid) {
            tracker.on_user_input();
        }
        self.splits
            .returning
            .insert(sid, (text.clone(), Instant::now()));
        if !(self.can_split(sid) && self.start_split(sid, &text)) {
            self.splits.runs.insert(sid, Split::whole(text));
        }
        if let Some(split) = self.splits.runs.get_mut(&sid) {
            split.typed = true;
        }
    }

    fn start_split(&mut self, sid: SessionId, text: &str) -> bool {
        let Some(session) = self.session_ref(sid) else {
            return false;
        };
        let Some(kind) = session.agent_kind else {
            return false;
        };
        let cwd = session.cwd.clone();
        let model = session
            .agent_options
            .model
            .clone()
            .or_else(|| self.default_model_for_phone(kind));
        let workspace = self.workspaces.iter().find(|w| w.session(sid).is_some());
        let target = RunTarget {
            cwd,
            workspace_name: workspace.map(|w| w.name.clone()).unwrap_or_default(),
            vaults: self.vault_scope(workspace),
            session_env: self.workspace_env(workspace),
            auto: Some(AutoStart {
                settings: self.config.auto_tasks.clone(),
                default: default_route(kind, model.as_deref()),
            }),
        };
        self.splits.runs.insert(sid, Split::new(text.to_string()));
        if !self.dispatch_orchestrator_run(text.to_string(), None, target) {
            self.splits.runs.remove(&sid);
            return false;
        }
        self.note_agent_topic(sid, text);
        true
    }

    /// A run started: if it belongs to a split request, the request follows it from now on.
    pub(super) fn split_started(&mut self) {
        if !self.orchestrator.is_auto() {
            return;
        }
        let run_id = self.orchestrator.run_id().to_string();
        let starting = |s: &&mut Split| s.run_id.is_none() && !s.whole && s.done.is_none();
        if let Some(split) = self.splits.runs.values_mut().find(starting) {
            split.run_id = Some(run_id);
        }
    }

    /// The Flow could not start after the notes were read.
    pub(super) fn give_split_back(&mut self) {
        for split in self.splits.runs.values_mut() {
            if split.run_id.is_none() && split.done.is_none() {
                split.whole = true;
            }
        }
    }

    /// Clears the request that came back to the field of the agent, or it would join the next one.
    fn clear_returned(&mut self) {
        let returned: Vec<SessionId> = self
            .splits
            .returning
            .iter()
            .filter(|(sid, (text, _))| holds_request(&self.agent_screen(**sid), text))
            .map(|(sid, _)| *sid)
            .collect();
        for sid in returned {
            self.splits.returning.remove(&sid);
            self.write_system_to_pty(sid, b"\x03");
        }
        self.splits
            .returning
            .retain(|_, (_, at)| at.elapsed() < RETURNS_FOR);
    }

    pub(super) fn forget_split(&mut self, sid: SessionId) {
        lock(&self.splits.typed).remove(&sid);
        let Some(split) = self.splits.runs.remove(&sid) else {
            return;
        };
        if split.done.is_none() && !split.whole {
            self.halt_split(split.run_id.as_deref());
        }
    }

    /// Stops the run `run_id`, or its start.
    fn halt_split(&mut self, run_id: Option<&str>) {
        match run_id {
            None => self.cancel_split_start(),
            Some(id) if self.orchestrator.is_active() && self.orchestrator.run_id() == id => {
                self.orchestrator.stop_split();
            }
            Some(_) => {}
        }
        self.run_next_queued();
    }

    /// What was asked of the Orchestrator while it took care of a split request.
    fn run_next_queued(&mut self) {
        if self.orchestrator.is_active()
            || self.flow_start_pending()
            || self.orchestrator.queued.is_empty()
        {
            return;
        }
        let next = self.orchestrator.queued.remove(0);
        self.dispatch_orchestrator_run(next.text, None, next.target);
    }

    /// Brings to each request what happened to its run.
    pub(super) fn follow_splits(&mut self) {
        let pending = self.flow_start_pending();
        let live = self
            .orchestrator
            .is_auto()
            .then(|| self.orchestrator.run_id().to_string());
        let Some(sid) = self.splits.runs.iter().find_map(|(sid, s)| {
            let ours = match &s.run_id {
                None => !pending,
                Some(id) => live.as_ref() != Some(id) || !self.orchestrator.is_active(),
            };
            (s.done.is_none() && !s.whole && ours).then_some(*sid)
        }) else {
            return;
        };
        let started = self.splits.runs[&sid].run_id.is_some();
        if started && live.is_some() && matches!(self.orchestrator.phase, Phase::Error(_)) {
            // A single step, an invalid plan or a failed planner: the agent does the request.
            self.orchestrator.drop_split();
            if let Some(split) = self.splits.runs.get_mut(&sid) {
                split.whole = true;
            }
            self.run_next_queued();
            return;
        }
        let done = if started && live == self.splits.runs[&sid].run_id {
            Done {
                steps: self.steps_now(),
                stopped: self.orchestrator.phase == Phase::Stopped,
                page: markdown::parse(self.orchestrator.auto_answer().unwrap_or_default())
                    .collect(),
                answer: self.orchestrator.auto_answer().map(str::to_string),
                result: self.orchestrator.auto_result(),
                branch: self.orchestrator.convergence_text(),
                bring: Bring::No,
            }
        } else {
            Done {
                steps: Vec::new(),
                stopped: true,
                answer: None,
                page: Vec::new(),
                result: None,
                branch: None,
                bring: Bring::No,
            }
        };
        if !done.stopped {
            self.notify_agent_wait(sid, WaitReason::Finished, done.answer.as_deref());
        }
        if let Some(split) = self.splits.runs.get_mut(&sid) {
            split.done = Some(done);
        }
    }

    /// After each message: follows the runs and delivers the requests that came back.
    pub(super) fn with_splits(&mut self, task: Task<Message>) -> Task<Message> {
        if !self.splits.returning.is_empty() {
            self.clear_returned();
        }
        if self.splits.runs.is_empty() {
            return task;
        }
        self.follow_splits();
        let now = Utc::now();
        let ready: Vec<SessionId> = self
            .splits
            .runs
            .iter()
            .filter(|(_, split)| split.whole)
            .map(|(sid, _)| *sid)
            .filter(|sid| {
                self.agent_trackers.get(sid).is_some_and(|t| t.is_free(now))
                    && !self.agent_asks_choice(*sid)
            })
            .collect();
        let mut tasks = vec![task];
        for sid in ready {
            tasks.push(self.send_whole(sid));
        }
        Task::batch(tasks)
    }

    fn send_whole(&mut self, sid: SessionId) -> Task<Message> {
        match self.splits.runs.remove(&sid) {
            // Semantic context does not reach what is typed in the agent itself.
            Some(split) if split.typed => {
                self.submit_agent_prompt(sid, &split.text, PromptSource::SplitRequest)
            }
            Some(split) => self.send_message_to_agent(sid, split.text, PromptSource::SplitRequest),
            None => Task::none(),
        }
    }

    /// The steps of the run on the Orchestrator screen.
    fn steps_now(&self) -> Vec<Step> {
        let now = Instant::now();
        self.orchestrator
            .runs
            .iter()
            .map(|run| Step {
                title: run.title.clone(),
                state: run.state,
                kind: self.orchestrator.subtask_agent_kind(&run.id, run.tier),
                model: model_name(&self.orchestrator.model_label(&run.id, run.tier)),
                time: run.elapsed(now),
            })
            .collect()
    }

    pub(super) fn handle_auto_tasks(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Fold(sid) => {
                if let Some(split) = self.splits.runs.get_mut(&sid) {
                    split.folded = !split.folded;
                }
            }
            Msg::Stop(sid) => {
                if let Some(split) = self.splits.runs.get(&sid).filter(|s| s.done.is_none()) {
                    let run_id = split.run_id.clone();
                    match run_id {
                        None => self.cancel_split_start(),
                        Some(id) if self.orchestrator.run_id() == id => {
                            self.orchestrator.stop_split();
                        }
                        Some(_) => {}
                    }
                    self.follow_splits();
                    self.run_next_queued();
                }
            }
            Msg::Whole(sid) => {
                if let Some(split) = self.splits.runs.get(&sid) {
                    if split.done.is_none() && !split.whole {
                        let run_id = split.run_id.clone();
                        self.halt_split(run_id.as_deref());
                    }
                }
                return self.send_whole(sid);
            }
            Msg::OpenFlow => return self.handle_activity_select(ActivityItem::Orchestrator),
            Msg::Dismiss(sid) => self.forget_split(sid),
            Msg::Bring(sid) => return self.bring_split(sid),
            Msg::Brought(sid, run_id, result) => {
                let done = self
                    .splits
                    .runs
                    .get_mut(&sid)
                    .filter(|s| s.run_id.as_ref() == Some(&run_id))
                    .and_then(|s| s.done.as_mut());
                if let Some(done) = done {
                    done.bring = match result {
                        Some(Ok(brought)) => Bring::Done(brought),
                        Some(Err(err)) => Bring::Failed(err),
                        None => Bring::Failed(tr("a operação foi interrompida").to_string()),
                    };
                }
                if self.explorer.is_open() {
                    self.explorer.refresh_git_status();
                }
            }
            Msg::Link(url) => self.open_web_url(&url, true),
            Msg::Tell(sid) => {
                let Some(split) = self.splits.runs.get(&sid) else {
                    return Task::none();
                };
                let Some((done, answer)) = split
                    .done
                    .as_ref()
                    .and_then(|d| Some((d, d.answer.as_deref()?)))
                else {
                    return Task::none();
                };
                let text = told(&split.text, answer, !done.waits());
                return self.submit_agent_prompt(sid, &text, PromptSource::SplitReport);
            }
        }
        Task::none()
    }

    fn bring_split(&mut self, sid: SessionId) -> Task<Message> {
        let undo_dir = store::undo_dir(self.storage.config_dir());
        let agent = self
            .session_ref(sid)
            .and_then(|s| s.agent_kind)
            .map(|kind| kind.id().to_string())
            .unwrap_or_default();
        let Some(split) = self.splits.runs.get_mut(&sid) else {
            return Task::none();
        };
        let title = truncate_single_line(&split.text, 120);
        let Some(done) = split
            .done
            .as_mut()
            .filter(|d| !matches!(d.bring, Bring::Going | Bring::Done(_)))
        else {
            return Task::none();
        };
        let Some(result) = done.result.clone() else {
            return Task::none();
        };
        done.bring = Bring::Going;
        let run_id = result.run_id.clone();
        Task::perform(
            git_panel::run_blocking(move || result.bring(&undo_dir, sid, &agent, &title)),
            move |brought| Message::AutoTasks(Msg::Brought(sid, run_id.clone(), brought)),
        )
    }

    /// The strip with the plan at the top of the tab.
    pub(super) fn view_split<'a>(&'a self, tab: &'a TerminalTab) -> Option<Element<'a, Message>> {
        let (panes, focused, _) = tab.terminal_parts()?;
        let sid = panes
            .get(focused)
            .into_iter()
            .chain(panes.iter().map(|(_, sid)| sid))
            .find(|sid| self.splits.runs.contains_key(sid))
            .copied()?;
        let split = &self.splits.runs[&sid];
        let tokens = self.active_tokens;
        let msg = |m: Msg| Message::AutoTasks(m);
        let live = split.done.is_none() && !split.whole && split.run_id.is_some();
        let steps = match &split.done {
            Some(done) => done.steps.clone(),
            None if live => self.steps_now(),
            None => Vec::new(),
        };

        let action =
            |label: &'static str, style: fn(&Theme, button::Status) -> button::Style, m| {
                button(
                    text(tr(label))
                        .size(theme::type_scale::META)
                        .font(tokens.font_medium())
                        .wrapping(Wrapping::None),
                )
                .padding([3, 10])
                .style(style)
                .on_press(msg(m))
            };
        let icon_button = |icon: Icon, m| {
            button(icons::icon(icon, 12.0, tokens.text_muted))
                .padding([5, 5])
                .style(theme::icon_ghost_button)
                .on_press(msg(m))
        };

        let (label, dot) = split.headline(&steps, &tokens);
        let mut header = row![
            icon_button(
                if split.folded {
                    Icon::ChevronRight
                } else {
                    Icon::ChevronDown
                },
                Msg::Fold(sid)
            ),
            status_dot(dot, 6.0),
            text(label)
                .size(theme::type_scale::META)
                .font(tokens.font_medium())
                .color(tokens.text_primary)
                .wrapping(Wrapping::None),
            container(
                text(truncate_single_line(&split.text, 160))
                    .size(theme::type_scale::META)
                    .font(tokens.font_regular())
                    .color(tokens.text_muted)
                    .wrapping(Wrapping::None),
            )
            .width(Length::Fill)
            .clip(true),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let ghost = theme::chrome_ghost_button;
        if split.done.as_ref().map_or(steps.is_empty(), |d| {
            d.failed() || d.stopped || d.steps.is_empty()
        }) {
            header = header.push(action("Mandar direto ao agente", ghost, Msg::Whole(sid)));
        }
        if !steps.is_empty() {
            header = header.push(action("Abrir no Flow", ghost, Msg::OpenFlow));
        }
        header = if split.done.is_none() && !split.whole {
            header.push(action("Parar", ghost, Msg::Stop(sid)))
        } else {
            header.push(icon_button(Icon::Close, Msg::Dismiss(sid)))
        };

        let mut body = column![container(header).padding([4, 8])].width(Length::Fill);
        if !split.folded {
            if !steps.is_empty() {
                let rows = steps.into_iter().fold(column![].spacing(6), |col, step| {
                    col.push(view_step(step, tokens))
                });
                body = body.push(
                    container(scrollable(rows).width(Length::Fill))
                        .max_height(ROWS_HEIGHT)
                        .padding(Padding {
                            top: 2.0,
                            right: 16.0,
                            bottom: 8.0,
                            left: 34.0,
                        }),
                );
            }
            if let Some(done) = &split.done {
                body = body.push(view_done(sid, done, tokens));
            }
        }
        Some(
            column![
                container(body)
                    .width(Length::Fill)
                    .style(theme::editor_find_bar),
                horizontal_rule(1).style(theme::subtle_rule),
            ]
            .width(Length::Fill)
            .into(),
        )
    }
}

impl Split {
    fn new(text: String) -> Self {
        Self {
            text,
            typed: false,
            run_id: None,
            folded: false,
            whole: false,
            done: None,
        }
    }

    fn whole(text: String) -> Self {
        Self {
            whole: true,
            ..Self::new(text)
        }
    }

    /// The state in a few words and the color of the dot.
    fn headline(&self, steps: &[Step], tokens: &ThemeTokens) -> (String, Color) {
        let ended = steps
            .iter()
            .filter(|s| !matches!(s.state, SubtaskState::Pending | SubtaskState::Running))
            .count();
        let n = steps.len();
        match &self.done {
            _ if self.whole => (
                tr("Vai inteiro para o agente quando ele ficar livre").to_string(),
                tokens.text_muted,
            ),
            None if n == 0 => (tr("Planejando as tasks").to_string(), tokens.accent),
            None => (
                trf("{done} de {n} tasks", &[("done", &ended), ("n", &n)]),
                tokens.accent,
            ),
            Some(done) if done.stopped => (tr("Tasks paradas").to_string(), tokens.text_muted),
            Some(done) if done.failed() => (
                tr("Terminou com tasks que falharam").to_string(),
                tokens.danger,
            ),
            Some(_) => (trf("{n} tasks concluídas", &[("n", &n)]), tokens.success),
        }
    }
}

fn view_step<'a>(step: Step, tokens: ThemeTokens) -> Element<'a, Message> {
    let color = state_color(step.state, &tokens);
    let (title, label) = match step.state {
        SubtaskState::Pending | SubtaskState::Skipped => (tokens.text_muted, tokens.text_muted),
        _ => (tokens.text_primary, color),
    };
    let small = |content: String, color: Color| {
        text(content)
            .size(theme::type_scale::META)
            .font(tokens.font_regular())
            .color(color)
            .wrapping(Wrapping::None)
    };
    row![
        status_dot(color, 6.0),
        container(small(step.title, title))
            .width(Length::Fill)
            .clip(true),
        icons::icon(icons::agent_icon(step.kind), 12.0, tokens.text_secondary),
        container(small(step.model, tokens.text_secondary))
            .width(Length::Fixed(130.0))
            .clip(true),
        container(small(state_label(step.state).to_string(), label))
            .width(Length::Fixed(90.0))
            .clip(true),
        container(small(
            step.time.map(format_duration).unwrap_or_default(),
            tokens.text_muted
        ))
        .align_right(Length::Fixed(48.0)),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .into()
}

fn state_label(state: SubtaskState) -> &'static str {
    match state {
        SubtaskState::Pending => tr("pendente"),
        SubtaskState::Running => tr("rodando"),
        SubtaskState::Done => tr("concluída"),
        SubtaskState::Failed => tr("erro"),
        SubtaskState::Skipped => tr("não rodou"),
        SubtaskState::Attention => tr("precisa de você"),
    }
}

/// The result and what to do with it.
fn view_done<'a>(sid: SessionId, done: &'a Done, tokens: ThemeTokens) -> Element<'a, Message> {
    let line = |content: String, color: Color| {
        text(content)
            .size(theme::type_scale::META)
            .font(tokens.font_regular())
            .color(color)
    };
    let act = |label: String, m: Option<Msg>, primary: bool| {
        button(
            text(label)
                .size(theme::type_scale::META)
                .font(tokens.font_medium()),
        )
        .padding([3, 10])
        .style(if primary {
            theme::primary_button
        } else {
            theme::secondary_button
        })
        .on_press_maybe(m.map(Message::AutoTasks))
    };
    let mut col = column![].spacing(8).width(Length::Fill);
    if done.answer.is_some() {
        col = col.push(
            container(scrollable(view_page(&done.page, tokens)).width(Length::Fill))
                .max_height(ANSWER_HEIGHT),
        );
    }
    // Once the person brought the files, where the branch stands does not matter.
    let branch = done.branch.as_ref();
    let branch = branch.filter(|_| !matches!(done.bring, Bring::Done(_)));
    if let Some(branch) = branch {
        col = col.push(line(branch.clone(), tokens.text_secondary));
    }
    let mut actions = row![].spacing(8).align_y(Alignment::Center);
    let mut any = false;
    if let Some(result) = &done.result {
        any = true;
        actions = match &done.bring {
            Bring::Done(brought) => {
                actions.push(line(brought_text(brought), tokens.text_secondary))
            }
            Bring::Going => actions.push(act(tr("Trazendo...").to_string(), None, true)),
            Bring::No | Bring::Failed(_) => actions.push(act(
                if result.files == 1 {
                    tr("Trazer 1 arquivo para o projeto").to_string()
                } else {
                    trf(
                        "Trazer {n} arquivos para o projeto",
                        &[("n", &result.files)],
                    )
                },
                Some(Msg::Bring(sid)),
                true,
            )),
        };
    }
    if done.answer.is_some() {
        any = true;
        actions = actions.push(act(
            tr("Contar ao agente").to_string(),
            Some(Msg::Tell(sid)),
            false,
        ));
    }
    if any {
        col = col.push(actions);
    }
    if let Bring::Failed(err) = &done.bring {
        col = col.push(line(
            trf("Não deu para trazer: {err}", &[("err", err)]),
            tokens.danger,
        ));
    }
    if !any && done.answer.is_none() && branch.is_none() {
        return Space::new(Length::Shrink, Length::Shrink).into();
    }
    container(col)
        .padding(Padding {
            top: 0.0,
            right: 16.0,
            bottom: 10.0,
            left: 34.0,
        })
        .into()
}

fn view_page(page: &[markdown::Item], tokens: ThemeTokens) -> Element<'_, Message> {
    let title = Pixels(theme::type_scale::BODY);
    markdown::view(
        page,
        markdown::Settings {
            h1_size: title,
            h2_size: title,
            h3_size: title,
            h4_size: title,
            code_size: Pixels(theme::type_scale::META),
            ..markdown::Settings::with_text_size(theme::type_scale::META)
        },
        markdown::Style {
            inline_code_highlight: markdown::Highlight {
                background: tokens.bg_surface_alt.into(),
                border: iced::border::rounded(3),
            },
            inline_code_padding: Padding::from([0, 3]),
            inline_code_color: tokens.text_primary,
            link_color: tokens.accent,
        },
    )
    .map(|url| Message::AutoTasks(Msg::Link(url.to_string())))
}

fn brought_text(brought: &Brought) -> String {
    let mut out = match brought.files {
        0 => tr("Nenhum arquivo mudou no projeto.").to_string(),
        1 => {
            tr("1 arquivo mudou no projeto. Para voltar atrás, use Desfazer um pedido.").to_string()
        }
        n => trf(
            "{n} arquivos mudaram no projeto. Para voltar atrás, use Desfazer um pedido.",
            &[("n", &n)],
        ),
    };
    if !brought.left.is_empty() {
        out.push(' ');
        out.push_str(&trf(
            "Ficaram como estavam, porque você também mexeu neles: {files}. A versão das tasks está nas branches do Flow.",
            &[("files", &brought.left.join(", "))],
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const LARGE: &str = "Crie uma tela de login, depois escreva os testes dela e atualize a documentação do projeto inteiro.";

    #[test]
    fn only_a_large_request_typed_just_now_is_taken_from_the_agent() {
        let splits = Splits::default();
        let gate = splits.gate();
        let sid = SessionId::new_v4();
        assert!(assess(LARGE).splits());
        assert_eq!(gate(sid, LARGE), None, "nobody typed it");

        lock(&splits.typed).insert(sid, Instant::now());
        assert_eq!(gate(sid, "Corrija o título"), None);
        assert_eq!(gate(sid, LARGE), None, "an Enter is worth one request");

        lock(&splits.typed).insert(sid, Instant::now());
        assert!(gate(sid, LARGE).is_some());
    }

    #[test]
    fn the_request_is_seen_back_in_the_field_of_the_agent() {
        let screen = |field: &str| {
            format!("❯ {LARGE}\n\n● Pronto.\n────\n❯\u{a0}{field}\n────\n  ? for shortcuts\n")
        };
        assert!(holds_request(&screen(LARGE), LARGE));
        assert!(holds_request(&screen("[Pasted text #1 +20 lines]"), LARGE));
        assert!(
            !holds_request(&screen(""), LARGE),
            "only the history has it"
        );
        assert!(!holds_request(&screen("outra coisa"), LARGE));
        assert!(!holds_request("", LARGE));
    }

    #[test]
    fn the_agent_is_told_whether_the_files_changed() {
        let text = told("the {answer} request", "all good", true);
        assert!(text.contains("the {answer} request") && text.contains("all good"));
        assert!(text.contains("já estão"));
        assert!(told("a", "b", false).contains("ainda não estão"));
    }

    #[test]
    fn the_result_says_what_stayed_out() {
        let brought = |files, left: &[&str]| {
            brought_text(&Brought {
                files,
                left: left.iter().map(|f| f.to_string()).collect(),
            })
        };
        assert!(brought(1, &[]).starts_with("1 arquivo mudou"));
        assert!(!brought(3, &[]).contains("Ficaram"));
        assert!(brought(2, &["a.rs", "b.rs"]).contains("a.rs, b.rs"));
    }

    #[cfg(unix)]
    struct Fixture {
        app: OrbitApp,
        sid: SessionId,
        dir: PathBuf,
    }

    #[cfg(unix)]
    impl Drop for Fixture {
        fn drop(&mut self) {
            self.app.cleanup_sessions(&[self.sid]);
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// An idle Codex tab whose CLI runs `script`.
    #[cfg(unix)]
    fn fixture(script: &str) -> Fixture {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("orbit-split-{}", uuid::Uuid::new_v4()));
        let project = dir.join("project");
        std::fs::create_dir_all(&project).unwrap();
        let bin = dir.join("codex");
        std::fs::write(&bin, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();

        let storage = orbit_core::OrbitStorage::new(dir.join("config"));
        let (mut app, _startup) = OrbitApp::with_storage(storage);
        app.detected_agents = vec![orbit_core::DetectedAgent::new(AgentKind::Codex, Some(bin))];
        let mut ws = Workspace::new("project", project.clone());
        let mut session = Session::new(ws.id, "Codex", SessionKind::Agent, project);
        session.agent_kind = Some(AgentKind::Codex);
        let sid = session.id;
        ws.sessions.push(session);
        let id = ws.id;
        app.workspaces.push(ws);
        // The project has no file of its own and no vault, so a run starts at once.
        app.queue_workspace_links_load(id);
        let links = WorkspaceLinks::detect(&dir.join("project"));
        app.workspace_links_ready(id, app.vault_jobs.links_seq(id), links);
        Fixture { app, sid, dir }
    }

    #[cfg(unix)]
    #[test]
    fn nothing_is_split_until_the_option_is_on() {
        let mut f = fixture("sleep 20");
        assert!(!f.app.can_split(f.sid));
        f.app.config.auto_tasks.enabled = true;
        assert!(f.app.can_split(f.sid));
        assert!(!f.app.can_split(SessionId::new_v4()));
        f.app.detected_agents.clear();
        assert!(!f.app.can_split(f.sid), "the agent is not installed");
    }

    #[cfg(unix)]
    #[test]
    fn a_stopped_split_keeps_the_request_and_what_the_orchestrator_had() {
        let mut f = fixture("sleep 20");
        f.app.config.auto_tasks.enabled = true;
        f.app.orchestrator.task_input = "a draft".into();
        assert!(f.app.start_split(f.sid, LARGE));
        assert!(f.app.orchestrator.is_auto() && f.app.orchestrator.is_active());
        let run_id = f.app.splits.runs[&f.sid].run_id.clone();
        assert_eq!(run_id.as_deref(), Some(f.app.orchestrator.run_id()));
        assert!(!f.app.can_split(f.sid), "one at a time");

        let _ = f.app.update(Message::AutoTasks(Msg::Stop(f.sid)));
        assert!(!f.app.orchestrator.is_active());
        let split = &f.app.splits.runs[&f.sid];
        assert!(split.done.as_ref().is_some_and(|d| d.stopped));
        assert_eq!(split.text, LARGE);
        assert_eq!(f.app.orchestrator.task_input, "a draft");

        let _ = f.app.update(Message::AutoTasks(Msg::Dismiss(f.sid)));
        assert!(f.app.splits.runs.is_empty() && f.app.can_split(f.sid));
    }

    #[cfg(unix)]
    #[test]
    fn stopping_before_the_notes_are_read_starts_nothing() {
        let mut f = fixture("sleep 20");
        f.app.config.auto_tasks.enabled = true;
        f.app.project_files.clear();
        assert!(f.app.start_split(f.sid, LARGE));
        assert!(f.app.flow_start_pending() && !f.app.orchestrator.is_active());
        let _ = f.app.update(Message::AutoTasks(Msg::Stop(f.sid)));
        assert!(!f.app.flow_start_pending());
        let split = &f.app.splits.runs[&f.sid];
        assert!(split.done.as_ref().is_some_and(|d| d.stopped));
        assert!(f.app.orchestrator.task_input.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_request_that_cannot_be_planned_goes_back_whole() {
        let mut f = fixture("exit 1");
        f.app.config.auto_tasks.enabled = true;
        f.app.orchestrator.task_input = "a draft".into();
        assert!(f.app.start_split(f.sid, LARGE));
        let limit = Instant::now() + StdDuration::from_secs(20);
        while !f.app.splits.runs[&f.sid].whole {
            assert!(Instant::now() < limit, "the planner never ended");
            std::thread::sleep(StdDuration::from_millis(20));
            let _ = f.app.update(Message::OrchestratorTick);
        }
        assert_eq!(f.app.orchestrator.phase, Phase::Idle);
        assert_eq!(f.app.orchestrator.task_input, "a draft");
        assert_eq!(f.app.splits.runs[&f.sid].text, LARGE);
    }
}
