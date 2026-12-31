//! The Flow conversation: every run from the oldest to the newest, each with its request, how it
//! ended, its steps, its summary and its files. The live run comes last and the conversation is
//! anchored on it.
//!
//! Past runs are drawn from their stored records. Only a run with its graph open, or with a step
//! in the inspector, is rebuilt as an [`OrchestratorState`] of its own, so looking at one never
//! touches the run that is going on.

use std::collections::BTreeMap;

use chrono::{Local, NaiveDate};
use iced::advanced::widget::operation::scrollable::{scroll_to, AbsoluteOffset};
use iced::advanced::widget::operation::{Outcome, Scrollable};
use iced::advanced::widget::{operate, Id, Operation};
use iced::widget::{column, markdown};
use iced::{Rectangle, Vector};
use orbit_core::flow::FlowView;
use orbit_core::i18n::fill;
use orbit_core::orchestrator_history::{
    ConvergenceStatus, OrchestratorRunRecord, RunOutcome, MAX_LOADED_RUNS,
};
use orbit_core::{AgentKind, SubtaskState};
use orbit_host::flow_node::{node_diff, NodeDiff};

use crate::git_panel::run_blocking;
use crate::i18n::from_english;
use crate::orchestrator_ui::{
    format_cost_micros, short_model, state_color, truncate_chars, FlowInspectorTab, GraphCanvas,
    GraphView, StateMark,
};
use crate::theme::{type_scale, ThemeTokens};

use super::*;

/// Runs shown at first, and added each time the person asks for earlier ones.
const PAGE: usize = 20;
/// Widest the conversation gets.
pub(super) const COLUMN_WIDTH: f32 = 780.0;
const BUBBLE_WIDTH: f32 = 580.0;
const SUMMARY_WIDTH: f32 = 640.0;
/// Characters of a request shown before "Show full request".
const PROMPT_CHARS: usize = 1200;
/// File chips of a run; the rest is counted.
const MAX_FILES: usize = 12;
/// Part of the latest run that has to be in view for it to count as seen.
const PEEK: f32 = 24.0;

const LIST: &str = "flow-stream";
const LATEST: &str = "flow-latest-turn";
const SEARCH: &str = "flow-search";

fn list_id() -> scrollable::Id {
    scrollable::Id::new(LIST)
}

fn turn_id(run: &str) -> container::Id {
    container::Id::new(format!("flow-turn-{run}"))
}

#[derive(Debug, Clone)]
pub(crate) enum Msg {
    Search(String),
    FailedOnly(bool),
    /// Open or close the graph of a run.
    Toggle(String),
    /// [`Msg::Toggle`], with the scroll of the conversation from its top.
    ToggleAt(String, f32),
    /// Open every graph, or close them all.
    ExpandAll(bool),
    Earlier,
    /// Show all of a long request.
    FullPrompt(String),
    /// Scroll from the top and distance to the end.
    Scrolled(f32, f32),
    /// The latest run went below the view, or came back.
    LatestHidden(bool),
    ToEnd,
    /// Run and step.
    Select(String, String),
    GraphView(String, GraphView),
    ToggleInspector,
    ToggleProfile,
    CopySummary(String),
    Link(String),
    Diff(DiffKey, Result<NodeDiff, &'static str>),
    RunAgain(String),
}

/// Run and step.
pub(crate) type StepKey = (String, String);

/// Step and the commit its patch was read from: a step that runs again gets a new one.
pub(crate) type DiffKey = (StepKey, String);

/// Summary of a run, parsed once.
struct Summary {
    source: String,
    items: Vec<markdown::Item>,
}

/// What changes the height of the end of the conversation.
#[derive(Default, PartialEq)]
struct LiveShape {
    steps: usize,
    ended: bool,
    summary: bool,
    queued: usize,
    converging: bool,
    convergence: Option<std::mem::Discriminant<ConvergenceStatus>>,
}

#[derive(Default)]
pub(super) struct FlowStream {
    query: String,
    failed_only: bool,
    /// Pages of earlier runs added to the first one.
    extra_pages: usize,
    /// Past runs with the graph open.
    open: HashSet<String>,
    /// The live run whose graph the person closed.
    live_closed: Option<String>,
    full_prompts: HashSet<String>,
    /// Past runs rebuilt to draw their graph or to read one of their steps.
    past: HashMap<String, OrchestratorState>,
    /// Step of a past run in the inspector. `None` leaves it to the live run.
    step: Option<StepKey>,
    summaries: HashMap<String, Summary>,
    /// Scroll from the top and distance to the end.
    scroll: (f32, f32),
    latest_hidden: bool,
    /// What the live run looks like, to notice when its card changes height.
    live_shape: LiveShape,
    pub(super) profile_open: bool,
    /// Closed by the person where it would fit beside the conversation.
    pub(super) inspector_closed: bool,
    /// Open over the conversation in a narrow window.
    pub(super) drawer_open: bool,
    diff: Option<(DiffKey, Option<Result<NodeDiff, &'static str>>)>,
}

impl FlowStream {
    /// Goes to the end. The list only reports a scroll with the next event, so what it would say
    /// is noted here.
    fn follow(&mut self) -> Task<Message> {
        self.scroll.1 = 0.0;
        self.latest_hidden = false;
        to_end()
    }

    /// The past run and the step in the inspector.
    pub(super) fn past_step(&self) -> Option<(&str, &OrchestratorState)> {
        let (run, _) = self.step.as_ref()?;
        Some((run, self.past.get(run)?))
    }

    /// Patch of the step in the inspector: `None` when there is none to look for, and
    /// `Some(None)` while it is read.
    pub(super) fn diff_of(
        &self,
        run: &str,
        node: &str,
        commit: Option<&str>,
    ) -> Option<Option<&StepDiff>> {
        let (((of_run, of_node), of_commit), diff) = self.diff.as_ref()?;
        (of_run == run && of_node == node && Some(of_commit.as_str()) == commit)
            .then_some(diff.as_ref())
    }

    fn filtering(&self) -> bool {
        self.failed_only || !self.query.trim().is_empty()
    }

    fn matches(&self, rec: &OrchestratorRunRecord) -> bool {
        if self.failed_only && rec.outcome() != RunOutcome::Failed {
            return false;
        }
        let query = self.query.trim().to_lowercase();
        query.is_empty() || mentions(rec, &query)
    }
}

pub(crate) type StepDiff = Result<NodeDiff, &'static str>;

/// Whether the request, the summary, a step or a file of the run has `query`, in lowercase.
fn mentions(rec: &OrchestratorRunRecord, query: &str) -> bool {
    let has = |text: &str| text.to_lowercase().contains(query);
    has(&rec.task)
        || rec.summary.as_deref().is_some_and(has)
        || rec.subtasks.iter().any(|step| {
            has(&step.title)
                || step.outcome.as_ref().is_some_and(|outcome| {
                    has(&outcome.summary) || outcome.files.iter().any(|f| has(&f.path))
                })
        })
}

/// A file of a run, with what every step did to it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ChangedFile {
    path: String,
    additions: u32,
    deletions: u32,
    /// Last step that changed it.
    step: String,
}

fn changed_files(rec: &OrchestratorRunRecord) -> Vec<ChangedFile> {
    let mut files: BTreeMap<&str, ChangedFile> = BTreeMap::new();
    for step in &rec.subtasks {
        // A step that needs attention lists the files in conflict, not the ones it changed.
        if step.state != SubtaskState::Done {
            continue;
        }
        for stat in step.outcome.iter().flat_map(|o| &o.files) {
            let file = files.entry(&stat.path).or_insert_with(|| ChangedFile {
                path: stat.path.clone(),
                additions: 0,
                deletions: 0,
                step: String::new(),
            });
            file.additions = file.additions.saturating_add(stat.additions);
            file.deletions = file.deletions.saturating_add(stat.deletions);
            file.step.clone_from(&step.id);
        }
    }
    files.into_values().collect()
}

/// Models of the steps, without repeating.
fn models(rec: &OrchestratorRunRecord) -> String {
    let mut names: Vec<String> = Vec::new();
    for step in &rec.subtasks {
        let name = short_model(&step.model);
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    names.join(" / ")
}

/// Steps, models, time and cost of a run. What the run did not record is left out.
fn facts(rec: &OrchestratorRunRecord, elapsed: Option<String>) -> String {
    let (done, total) = rec.progress();
    let mut parts = vec![format!("{done}/{total} {}", from_english("steps"))];
    parts.extend(Some(models(rec)).filter(|m| !m.is_empty()));
    parts.extend(elapsed);
    let cost = rec.cost_micros();
    if cost > 0 {
        parts.push(format_cost_micros(cost));
    }
    parts.join(" · ")
}

fn stored_duration(rec: &OrchestratorRunRecord) -> Option<String> {
    let ms = rec.total_duration_ms().filter(|ms| *ms > 0)?;
    Some(orbit_core::format_duration(StdDuration::from_millis(ms)))
}

/// "Today", "Yesterday" or the date.
fn day_label(day: NaiveDate, today: NaiveDate) -> String {
    match (today - day).num_days() {
        0 => from_english("Today").to_string(),
        1 => from_english("Yesterday").to_string(),
        _ => day.format("%Y-%m-%d").to_string(),
    }
}

/// Day and time a run started, in the time zone of this computer.
fn started(rec: &OrchestratorRunRecord) -> Option<(NaiveDate, String)> {
    let at = rec.started()?.with_timezone(&Local);
    Some((at.date_naive(), at.format("%H:%M").to_string()))
}

/// "Yesterday 18:47", for the inspector.
pub(super) fn started_label(rec: &OrchestratorRunRecord) -> Option<String> {
    let (day, time) = started(rec)?;
    Some(format!(
        "{} {time}",
        day_label(day, Local::now().date_naive())
    ))
}

/// How a run ended: mark, color and words.
fn ending(rec: &OrchestratorRunRecord, t: &ThemeTokens) -> (SubtaskState, Color, String) {
    let on_branch = |text: &'static str, branch: &str| {
        fill(
            from_english(text),
            &[("branch", &truncate_chars(branch, 40))],
        )
    };
    match rec.outcome() {
        RunOutcome::Failed => {
            let label = from_english("Failed").to_string();
            (SubtaskState::Failed, t.danger, label)
        }
        RunOutcome::Stopped => {
            let label = from_english("Stopped").to_string();
            (SubtaskState::Skipped, t.text_muted, label)
        }
        RunOutcome::Ok => match &rec.convergence {
            Some(ConvergenceStatus::Converged { branch, files, .. }) if *files > 0 => {
                let label = on_branch("Merged into {branch}", branch);
                (SubtaskState::Done, t.success, label)
            }
            Some(ConvergenceStatus::NeedsAttention { branch, .. }) => {
                let label = match branch {
                    Some(branch) => on_branch("Not merged into {branch}", branch),
                    None => from_english("Not merged").to_string(),
                };
                (SubtaskState::Attention, t.warning, label)
            }
            _ => {
                let label = from_english("Done").to_string();
                (SubtaskState::Done, t.success, label)
            }
        },
    }
}

/// Why a stored run did not reach its branch, and where its work is.
fn kept_note(status: &ConvergenceStatus) -> Option<String> {
    let ConvergenceStatus::NeedsAttention {
        kept_branch,
        reason,
        ..
    } = status
    else {
        return None;
    };
    let mut text = fill(from_english("Not merged: {reason}."), &[("reason", reason)]);
    if let Some(kept) = kept_branch {
        text.push(' ');
        text.push_str(&fill(
            from_english(
                "The result is in the branch {kept}. To merge it yourself, run git merge {kept}.",
            ),
            &[("kept", kept)],
        ));
    }
    Some(text)
}

// ---- Scroll ----

/// What stays where it is while the conversation changes around it.
enum Hold {
    /// Pixels between the top of the content and the top of the view.
    Top(f32),
    /// This turn goes near the top of the view.
    Turn(Id),
}

/// Scrolls the conversation to [`Hold`]. The list is anchored at its end, so its offset counts
/// from there.
struct KeepScroll {
    hold: Hold,
    view: Option<(Rectangle, Rectangle)>,
    found: Option<Rectangle>,
}

/// Offset from the end that puts `top` at the top of the view.
fn offset_from_end(content: f32, view: f32, top: f32) -> f32 {
    let max = (content - view).max(0.0);
    max - top.clamp(0.0, max)
}

impl<T: Send + 'static> Operation<T> for KeepScroll {
    fn container(
        &mut self,
        id: Option<&Id>,
        bounds: Rectangle,
        operate_on_children: &mut dyn FnMut(&mut dyn Operation<T>),
    ) {
        match &self.hold {
            Hold::Turn(turn) if id == Some(turn) => self.found = Some(bounds),
            _ => operate_on_children(self),
        }
    }

    fn scrollable(
        &mut self,
        _state: &mut dyn Scrollable,
        id: Option<&Id>,
        bounds: Rectangle,
        content_bounds: Rectangle,
        _translation: Vector,
    ) {
        if id == Some(&list_id().into()) {
            self.view = Some((bounds, content_bounds));
        }
    }

    fn finish(&self) -> Outcome<T> {
        let Some((view, content)) = self.view else {
            return Outcome::None;
        };
        let top = match (&self.hold, self.found) {
            (Hold::Top(top), _) => *top,
            (Hold::Turn(_), Some(turn)) => turn.y - content.y - 12.0,
            (Hold::Turn(_), None) => return Outcome::None,
        };
        let y = offset_from_end(content.height, view.height, top);
        Outcome::Chain(Box::new(scroll_to(
            list_id().into(),
            AbsoluteOffset { x: 0.0, y },
        )))
    }
}

fn keep(hold: Hold) -> Task<Message> {
    operate(KeepScroll {
        hold,
        view: None,
        found: None,
    })
    .chain(look_for_latest())
}

/// Reads how far the conversation is from its top.
#[derive(Default)]
struct ReadTop(Option<f32>);

impl Operation<f32> for ReadTop {
    fn container(
        &mut self,
        _id: Option<&Id>,
        _bounds: Rectangle,
        operate_on_children: &mut dyn FnMut(&mut dyn Operation<f32>),
    ) {
        if self.0.is_none() {
            operate_on_children(self);
        }
    }

    fn scrollable(
        &mut self,
        _state: &mut dyn Scrollable,
        id: Option<&Id>,
        _bounds: Rectangle,
        _content_bounds: Rectangle,
        translation: Vector,
    ) {
        if id == Some(&list_id().into()) {
            self.0 = Some(translation.y);
        }
    }

    fn finish(&self) -> Outcome<f32> {
        self.0.map_or(Outcome::None, Outcome::Some)
    }
}

/// Finds out whether the latest run is below what the person sees.
#[derive(Default)]
struct LatestInView {
    /// Bottom of the view, in the coordinates of the content.
    bottom: Option<f32>,
    turn: Option<f32>,
}

impl Operation<bool> for LatestInView {
    fn container(
        &mut self,
        id: Option<&Id>,
        bounds: Rectangle,
        operate_on_children: &mut dyn FnMut(&mut dyn Operation<bool>),
    ) {
        if id == Some(&container::Id::new(LATEST).into()) {
            self.turn = Some(bounds.y);
        } else {
            operate_on_children(self);
        }
    }

    fn scrollable(
        &mut self,
        _state: &mut dyn Scrollable,
        id: Option<&Id>,
        bounds: Rectangle,
        _content_bounds: Rectangle,
        translation: Vector,
    ) {
        if id == Some(&list_id().into()) {
            self.bottom = Some(bounds.y + bounds.height + translation.y);
        }
    }

    fn finish(&self) -> Outcome<bool> {
        let hidden = self.turn.zip(self.bottom);
        Outcome::Some(hidden.is_some_and(|(turn, bottom)| below_view(turn, bottom)))
    }
}

fn below_view(turn_top: f32, view_bottom: f32) -> bool {
    turn_top + PEEK > view_bottom
}

fn look_for_latest() -> Task<Message> {
    operate(LatestInView::default()).map(|hidden| Message::Flow(Msg::LatestHidden(hidden)))
}

fn to_end() -> Task<Message> {
    scrollable::scroll_to(list_id(), scrollable::AbsoluteOffset { x: 0.0, y: 0.0 })
}

// ---- State ----

impl OrbitApp {
    /// Id of the run in the live card, from the first plan until another one starts.
    fn live_run(&self) -> Option<&str> {
        let orch = &self.orchestrator;
        let on = orch.phase != Phase::Idle && !orch.is_viewing();
        on.then(|| orch.run_id())
    }

    /// Stored runs that match the search, newest first. The live run is not one of them.
    fn flow_matches(&self) -> impl Iterator<Item = &OrchestratorRunRecord> {
        let live = self.live_run();
        self.orchestrator
            .history
            .iter()
            .filter(move |rec| Some(rec.id.as_str()) != live)
            .filter(|rec| self.flow_stream.matches(rec))
    }

    fn flow_page(&self) -> usize {
        PAGE * (1 + self.flow_stream.extra_pages)
    }

    /// Runs on record, the live one included.
    fn flow_run_count(&self) -> usize {
        let live = self.live_run();
        let stored = self.orchestrator.history.iter();
        stored.filter(|r| Some(r.id.as_str()) != live).count() + usize::from(live.is_some())
    }

    /// The live card is left out by a search or filter it does not match.
    fn live_shown(&self) -> bool {
        if self.live_run().is_none() {
            return false;
        }
        let (stream, orch) = (&self.flow_stream, &self.orchestrator);
        if !stream.filtering() {
            return true;
        }
        match orch.to_record() {
            // An unfinished run did not fail yet.
            Some(rec) => stream.matches(&rec) && !(stream.failed_only && orch.is_active()),
            None => {
                let query = stream.query.trim().to_lowercase();
                orch.task.to_lowercase().contains(&query)
                    && (!stream.failed_only || matches!(orch.phase, Phase::Error(_)))
            }
        }
    }

    /// Builds what the runs on screen need and drops what is no longer used.
    pub(super) fn sync_flow_stream(&mut self) {
        let live = self.live_run().map(str::to_string);
        let mut wanted: Vec<(String, String)> = self
            .flow_matches()
            .take(self.flow_page())
            .filter_map(|rec| Some((rec.id.clone(), rec.summary.clone()?)))
            .collect();
        if let (Some(id), Some(summary)) = (&live, &self.orchestrator.summary) {
            wanted.push((id.clone(), summary.clone()));
        }
        let stream = &mut self.flow_stream;
        for (id, source) in wanted {
            if stream.summaries.get(&id).map(|s| &s.source) != Some(&source) {
                let items = markdown::parse(&source).collect();
                stream.summaries.insert(id, Summary { source, items });
            }
        }

        // A run that is live again is drawn from the runner.
        if let Some(live) = &live {
            stream.open.remove(live);
            stream.past.remove(live);
            if stream.step.as_ref().is_some_and(|(run, _)| run == live) {
                stream.step = None;
            }
        }
        let (history, now) = (&self.orchestrator.history, Instant::now());
        let step = stream.step.clone();
        let used = |id: &String| {
            stream.open.contains(id) || step.as_ref().is_some_and(|(run, _)| run == id)
        };
        stream.past.retain(|id, _| used(id));
        for rec in history.iter().filter(|rec| used(&rec.id)) {
            stream
                .past
                .entry(rec.id.clone())
                .or_insert_with(|| OrchestratorState::of_record(rec, now));
        }
        for (id, state) in &mut stream.past {
            let chosen = step.as_ref().filter(|(run, _)| run == id);
            state.selected = chosen.map(|(_, node)| node.clone());
        }
    }

    pub(super) fn handle_flow_stream(&mut self, msg: Msg) -> Task<Message> {
        let task = self.flow_stream_msg(msg);
        self.sync_flow_stream();
        task
    }

    fn flow_stream_msg(&mut self, msg: Msg) -> Task<Message> {
        let live = self.live_run().map(str::to_string);
        let stream = &mut self.flow_stream;
        match msg {
            Msg::Search(query) => {
                stream.query = query;
                stream.extra_pages = 0;
                return stream.follow();
            }
            Msg::FailedOnly(on) => {
                stream.failed_only = on;
                stream.extra_pages = 0;
                return stream.follow();
            }
            Msg::Toggle(run) => {
                return operate(ReadTop::default())
                    .map(move |top| Message::Flow(Msg::ToggleAt(run.clone(), top)));
            }
            Msg::ToggleAt(run, top) => {
                if live.as_ref() == Some(&run) {
                    let closed = stream.live_closed.as_ref() == Some(&run);
                    stream.live_closed = (!closed).then_some(run);
                } else if !stream.open.remove(&run) {
                    stream.open.insert(run);
                }
                return keep(Hold::Top(top));
            }
            Msg::ExpandAll(open) => {
                stream.live_closed = None;
                stream.open.clear();
                if open {
                    let page = self.flow_page();
                    let ids = self.flow_matches().take(page).map(|r| r.id.clone());
                    self.flow_stream.open = ids.collect();
                }
                return self.flow_stream.follow();
            }
            // The list is anchored at its end: what comes in above does not move the view.
            Msg::Earlier => stream.extra_pages += 1,
            Msg::FullPrompt(run) => {
                stream.full_prompts.insert(run);
                return operate(ReadTop::default()).then(|top| keep(Hold::Top(top)));
            }
            Msg::Scrolled(top, end) => {
                stream.scroll = (top, end);
                return look_for_latest();
            }
            Msg::LatestHidden(hidden) => stream.latest_hidden = hidden,
            Msg::ToEnd => return self.flow_stream.follow(),
            Msg::Select(run, node) => {
                if live.as_ref() == Some(&run) {
                    stream.step = None;
                    self.orchestrator.selected = Some(node);
                } else {
                    stream.step = Some((run, node));
                }
                self.show_flow_step();
                self.sync_flow_stream();
                return self.load_step_diff();
            }
            Msg::GraphView(run, view) => {
                if live.as_ref() == Some(&run) {
                    self.orchestrator.graph_view = view;
                } else if let Some(state) = stream.past.get_mut(&run) {
                    state.graph_view = view;
                }
            }
            Msg::ToggleInspector => {
                if self.flow_inspector_fits() {
                    let stream = &mut self.flow_stream;
                    stream.inspector_closed = !stream.inspector_closed;
                } else {
                    let stream = &mut self.flow_stream;
                    stream.drawer_open = !stream.drawer_open;
                }
            }
            Msg::ToggleProfile => {
                stream.profile_open = !stream.profile_open;
                self.orchestrator_menu_open = false;
            }
            Msg::CopySummary(run) => {
                if let Some(summary) = stream.summaries.get(&run) {
                    return iced::clipboard::write(summary.source.clone());
                }
            }
            Msg::Link(url) => self.open_web_url(&url, true),
            Msg::Diff(key, diff) => {
                if let Some((wanted, slot)) = &mut stream.diff {
                    if *wanted == key {
                        *slot = Some(diff);
                    }
                }
            }
            Msg::RunAgain(run) => {
                // Nothing starts while a plan waits, and the draft has to survive.
                if self.orchestrator.phase == Phase::Review {
                    return Task::none();
                }
                let rec = self.orchestrator.history.iter().find(|r| r.id == run);
                if let Some(task) = rec.map(|r| r.task.clone()) {
                    let draft = std::mem::replace(&mut self.orchestrator.task_input, task);
                    let started = self.update(Message::OrchestratorStart);
                    if self.orchestrator.task_input.is_empty() {
                        self.orchestrator.task_input = draft;
                    }
                    return Task::batch([started, self.flow_stream.follow()]);
                }
            }
        }
        Task::none()
    }

    /// Brings the step inspector in, wherever it goes at this width.
    pub(super) fn show_flow_step(&mut self) {
        self.orchestrator.inspector_tab = FlowInspectorTab::Step;
        self.flow_stream.inspector_closed = false;
        self.flow_stream.drawer_open = true;
    }

    /// Shows a stored run in the conversation, with its graph open.
    pub(super) fn open_flow_run(&mut self, run: &str) -> Task<Message> {
        let stream = &mut self.flow_stream;
        stream.query.clear();
        stream.failed_only = false;
        stream.drawer_open = false;
        if self.live_run() == Some(run) {
            return self.flow_stream.follow();
        }
        let Some(at) = self.flow_matches().position(|rec| rec.id == run) else {
            return Task::none();
        };
        self.flow_stream.extra_pages = self.flow_stream.extra_pages.max(at / PAGE);
        self.flow_stream.open.insert(run.to_string());
        self.sync_flow_stream();
        keep(Hold::Turn(turn_id(run).into()))
    }

    /// A run was started from here: its card is the one to look at.
    pub(super) fn follow_new_flow_run(&mut self) -> Task<Message> {
        let stream = &mut self.flow_stream;
        stream.query.clear();
        stream.failed_only = false;
        stream.step = None;
        stream.profile_open = false;
        self.sync_flow_stream();
        self.flow_stream.follow()
    }

    /// After the live run moved on: its summary, its patch, and the same place on screen for who
    /// is reading an older run.
    pub(super) fn flow_run_moved(&mut self) -> Task<Message> {
        let changed = self.note_live_shape();
        if changed {
            self.sync_flow_stream();
        }
        let diff = self.load_step_diff();
        let (top, end) = self.flow_stream.scroll;
        if changed && end > 1.0 {
            return Task::batch([keep(Hold::Top(top)), diff]);
        }
        diff
    }

    /// Whether the end of the conversation may have changed height since the last call.
    fn note_live_shape(&mut self) -> bool {
        let orch = &self.orchestrator;
        let shape = LiveShape {
            steps: orch.runs.len() + orch.advisor_calls.len(),
            ended: !orch.is_active(),
            summary: orch.summary.is_some(),
            queued: orch.queued.len(),
            converging: orch.is_converging(),
            convergence: orch.convergence.as_ref().map(std::mem::discriminant),
        };
        let changed = self.flow_stream.live_shape != shape;
        self.flow_stream.live_shape = shape;
        changed
    }

    /// Reads the patch of the step in the inspector, once its commit exists.
    fn load_step_diff(&mut self) -> Task<Message> {
        let stream = &self.flow_stream;
        let key = match (&stream.step, self.live_run(), &self.orchestrator.selected) {
            (Some(key), _, _) => key.clone(),
            (None, Some(run), Some(node)) => (run.to_string(), node.clone()),
            _ => return Task::none(),
        };
        let orch = stream.past.get(&key.0).unwrap_or(&self.orchestrator);
        let run = orch.runs.iter().find(|r| r.id == key.1);
        let Some(commit) = run.and_then(|r| r.outcome.as_ref()?.commit.clone()) else {
            return Task::none();
        };
        let wanted: DiffKey = (key.clone(), commit);
        if stream.diff.as_ref().is_some_and(|(of, _)| *of == wanted) {
            return Task::none();
        }
        let Some(record) = self.orchestrator.run_record(&key.0) else {
            return Task::none();
        };
        // The folder of the live run first, then the projects open here.
        let live = self.orchestrator.cfg.as_ref().map(|cfg| cfg.cwd.clone());
        let projects = self.workspaces.iter().map(|w| w.cwd.clone());
        let repos: Vec<PathBuf> = live.into_iter().chain(projects).collect();
        self.flow_stream.diff = Some((wanted.clone(), None));
        let node = key.1.clone();
        Task::perform(
            run_blocking(move || node_diff(&record, &node, &repos)),
            move |diff| {
                let diff = diff.unwrap_or(Err(orbit_core::remote::flow_errors::DIFF_FAILED));
                Message::Flow(Msg::Diff(wanted.clone(), diff))
            },
        )
    }
}

// ---- View ----

/// Room of the conversation at this window size.
#[derive(Debug, Clone, Copy)]
pub(super) struct StreamFit {
    /// Side padding of the column.
    pub(super) side: f32,
    /// Width of a card.
    pub(super) card: f32,
    pub(super) narrow: bool,
}

pub(super) fn stream_fit(width: f32) -> StreamFit {
    let narrow = width < 800.0;
    let side = if narrow { 14.0 } else { 20.0 };
    StreamFit {
        side,
        card: (width - 2.0 * side).min(COLUMN_WIDTH),
        narrow,
    }
}

fn label<'a>(content: impl text::IntoFragment<'a>, size: f32, ink: Color) -> text::Text<'a> {
    text(content).size(size).color(ink).wrapping(Wrapping::None)
}

fn mark<'a>(state: SubtaskState, color: Color) -> Element<'a, Message> {
    iced::widget::Canvas::new(StateMark { state, color })
        .width(Length::Fixed(StateMark::SIDE))
        .height(Length::Fixed(StateMark::SIDE))
        .into()
}

fn mode_icon(mode: OrchestratorMode) -> Icon {
    match mode {
        OrchestratorMode::Auto => Icon::Zap,
        OrchestratorMode::Squad => Icon::Users,
        OrchestratorMode::Advisor => Icon::Star,
        OrchestratorMode::Manual => Icon::Settings,
    }
}

/// A small outlined label with an icon.
pub(super) fn tag<'a>(icon: Icon, content: String, tokens: ThemeTokens) -> Element<'a, Message> {
    container(
        row![
            icons::icon(icon, 11.0, tokens.text_muted),
            label(content, type_scale::LABEL, tokens.text_muted).font(tokens.font_regular()),
        ]
        .spacing(4)
        .align_y(Alignment::Center),
    )
    .padding([1, 6])
    .style(theme::flow_tag)
    .into()
}

/// Name of the agent of a run: the custom one when there is one.
fn agent_of(rec: &OrchestratorRunRecord) -> (Icon, String) {
    let kind = AgentKind::from_id(&rec.provider);
    let name = match (&rec.provider_name, kind) {
        (Some(name), _) => name.clone(),
        (None, Some(kind)) => kind.display_name().to_string(),
        (None, None) => rec.provider.clone(),
    };
    let icon = kind.map_or(Icon::Agent, icons::agent_icon);
    (icon, truncate_chars(&name, 28))
}

impl OrbitApp {
    /// Search, filter and the controls of the whole conversation.
    pub(super) fn view_flow_bar(&self, flow: &FlowView, fit: StreamFit) -> Element<'_, Message> {
        let tokens = self.active_tokens;
        let stream = &self.flow_stream;
        let total = self.flow_run_count();
        let count = if stream.filtering() {
            let shown = self.flow_matches().count() + usize::from(self.live_shown());
            fill(
                from_english("{shown} of {total} runs"),
                &[("shown", &shown), ("total", &total)],
            )
        } else if total == 1 {
            from_english("1 run").to_string()
        } else {
            fill(from_english("{total} runs"), &[("total", &total)])
        };

        let mut bar = row![
            label("Flow", type_scale::INPUT, tokens.text_primary).font(tokens.font_semibold())
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        if !fit.narrow {
            bar = bar.push(
                label(count, type_scale::META, tokens.text_muted).font(tokens.font_regular()),
            );
            bar = bar.push(horizontal_space());
        }

        let waiting = flow.attention.len();
        if waiting > 0 {
            bar = bar.push(
                button(
                    row![
                        icons::icon(Icon::Bell, 12.0, tokens.warning),
                        label(
                            fill(from_english("{n} waiting for you"), &[("n", &waiting)]),
                            type_scale::META,
                            tokens.warning,
                        )
                        .font(tokens.font_medium()),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                )
                .padding([6, 8])
                .style(theme::chrome_ghost_button)
                .on_press(Message::FlowInspectorTab(FlowInspectorTab::Economy)),
            );
        }

        let search = container(
            row![
                icons::icon(Icon::Search, 13.0, tokens.text_muted),
                text_input(from_english("Search history"), &stream.query)
                    .id(text_input::Id::new(SEARCH))
                    .on_input(|query| Message::Flow(Msg::Search(query)))
                    .size(type_scale::META)
                    .padding([6, 0])
                    .font(tokens.font_regular())
                    .style(theme::flow_command_input),
            ]
            .spacing(7)
            .align_y(Alignment::Center),
        )
        .padding([0, 9])
        .width(if fit.narrow {
            Length::Fill
        } else {
            Length::Fixed(200.0)
        })
        .style(theme::settings_segment_track);

        let segment = |name: &'static str, failed: bool| {
            let on = stream.failed_only == failed;
            button(text(name).size(type_scale::META).font(tokens.font_medium()))
                .padding([4, 9])
                .style(theme::settings_segment_button(on))
                .on_press(Message::Flow(Msg::FailedOnly(failed)))
        };
        let filter = container(
            row![
                segment(from_english("All"), false),
                segment(from_english("Failed"), true),
            ]
            .spacing(2),
        )
        .padding(2)
        .style(theme::settings_segment_track);

        let mut shown = self.flow_matches().take(self.flow_page()).peekable();
        let all_open = shown.peek().is_some() && shown.all(|rec| stream.open.contains(&rec.id));
        let (icon, name) = if all_open {
            (Icon::Fold, from_english("Collapse all"))
        } else {
            (Icon::Unfold, from_english("Expand all"))
        };
        let mut expand = row![icons::icon(icon, 14.0, tokens.text_secondary)]
            .spacing(6)
            .align_y(Alignment::Center);
        if !fit.narrow {
            expand = expand.push(
                label(name, type_scale::META, tokens.text_secondary).font(tokens.font_medium()),
            );
        }
        let expand = button(expand)
            .padding([7, 8])
            .style(theme::chrome_ghost_button)
            .on_press_maybe((total > 0).then_some(Message::Flow(Msg::ExpandAll(!all_open))));

        let open = if self.flow_inspector_fits() {
            !stream.inspector_closed
        } else {
            stream.drawer_open
        };
        let ink = if open {
            tokens.accent
        } else {
            tokens.text_secondary
        };
        let inspector = button(icons::icon(Icon::PanelRight, 14.0, ink))
            .padding([7, 8])
            .style(theme::flow_preset_button(open))
            .on_press(Message::Flow(Msg::ToggleInspector));

        bar = bar
            .push(search)
            .push(filter)
            .push(hinted(expand, name, tokens))
            .push(hinted(inspector, from_english("Inspector"), tokens));
        container(bar)
            .padding([7.0, fit.side.min(16.0)])
            .width(Length::Fill)
            .into()
    }

    /// The conversation itself.
    pub(super) fn view_flow_stream(&self, fit: StreamFit, now: Instant) -> Element<'_, Message> {
        let tokens = self.active_tokens;
        let stream = &self.flow_stream;
        let today = Local::now().date_naive();
        let page = self.flow_page();
        let mut shown: Vec<&OrchestratorRunRecord> = self.flow_matches().take(page + 1).collect();
        let more = shown.len() > page;
        shown.truncate(page);
        let live = self.live_shown();

        let centered = |content: Element<'static, Message>| {
            container(content)
                .width(Length::Fill)
                .center_x(Length::Fill)
        };
        let mut col = column![].width(Length::Fill);
        if shown.is_empty() && !live {
            col = col.push(
                centered(
                    column![
                        label(
                            from_english("No runs match"),
                            type_scale::BODY,
                            tokens.text_primary
                        )
                        .font(tokens.font_semibold()),
                        text(from_english("Try another word or go back to All."))
                            .size(type_scale::BODY)
                            .font(tokens.font_regular())
                            .color(tokens.text_muted),
                    ]
                    .spacing(4)
                    .align_x(Alignment::Center)
                    .into(),
                )
                .padding([48, 16]),
            );
        } else if more {
            col = col.push(
                centered(
                    button(
                        text(from_english("Show earlier runs"))
                            .size(type_scale::META)
                            .font(tokens.font_medium()),
                    )
                    .padding([6, 12])
                    .style(theme::secondary_button)
                    .on_press(Message::Flow(Msg::Earlier))
                    .into(),
                )
                .padding([4, 0]),
            );
        } else if !stream.filtering() {
            // Older ones may have been deleted once the history is full.
            let start = if self.orchestrator.history.len() >= MAX_LOADED_RUNS {
                fill(
                    from_english("Orbit keeps the last {n} runs"),
                    &[("n", &MAX_LOADED_RUNS)],
                )
            } else {
                from_english("Start of the Flow history").to_string()
            };
            col = col.push(centered(
                label(start, type_scale::LABEL, tokens.text_muted)
                    .font(tokens.font_regular())
                    .into(),
            ));
        }

        let mut last_day = None;
        let mut day_line = |day: Option<NaiveDate>| {
            let new = day.filter(|day| last_day != Some(*day))?;
            last_day = Some(new);
            Some(day_divider(day_label(new, today), tokens))
        };
        let latest = shown.first().filter(|_| !live).map(|rec| rec.id.clone());
        for rec in shown.into_iter().rev() {
            let at = started(rec);
            if let Some(line) = day_line(at.as_ref().map(|(day, _)| *day)) {
                col = col.push(line);
            }
            let turn = self.view_past_turn(rec, at.map(|(_, time)| time), fit, now);
            let turn = container(turn).id(turn_id(&rec.id)).width(Length::Fill);
            col = if latest.as_ref() == Some(&rec.id) {
                col.push(container(turn).id(container::Id::new(LATEST)))
            } else {
                col.push(turn)
            };
        }
        if live {
            // A run without a plan has no record yet; it started a moment ago.
            let rec = self.orchestrator.to_record();
            let at = rec.as_ref().and_then(started);
            if let Some(line) = day_line(Some(at.as_ref().map_or(today, |(day, _)| *day))) {
                col = col.push(line);
            }
            let turn = self.view_live_turn(rec, at.map(|(_, time)| time), fit, now);
            col = col.push(container(turn).id(container::Id::new(LATEST)));
        }
        for (index, queued) in self.orchestrator.queued.iter().enumerate() {
            col = col.push(self.view_queued_turn(index, &queued.text));
        }

        let column = container(col)
            .max_width(COLUMN_WIDTH + 2.0 * fit.side)
            .padding([16.0, fit.side]);
        scrollable(container(column).width(Length::Fill).center_x(Length::Fill))
            .id(list_id())
            .anchor_bottom()
            .on_scroll(|view| {
                // The list is anchored at the end, so the plain offset counts from there.
                let (end, top) = (view.absolute_offset().y, view.absolute_offset_reversed().y);
                Message::Flow(Msg::Scrolled(top, end))
            })
            .width(Length::Fill)
            .height(Length::Fill)
            .style(theme::subtle_scrollbar)
            .into()
    }

    /// Where [`Msg::ToEnd`] goes. A search or filter can leave the live run out.
    fn flow_jump_name(&self) -> &'static str {
        if self.orchestrator.is_active() && self.live_shown() {
            from_english("Jump to active run")
        } else if self.flow_stream.filtering() {
            from_english("Jump to last match")
        } else {
            from_english("Jump to latest run")
        }
    }

    /// The way back to the live run, when it is out of sight.
    pub(super) fn view_flow_jump(&self) -> Option<Element<'_, Message>> {
        let tokens = self.active_tokens;
        self.flow_stream.latest_hidden.then(|| {
            let name = self.flow_jump_name();
            button(
                row![
                    icons::icon(Icon::ArrowDown, 13.0, tokens.text_secondary),
                    label(name, type_scale::META, tokens.text_primary).font(tokens.font_medium()),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([7, 10])
            .style(theme::flow_jump_button)
            .on_press(Message::Flow(Msg::ToEnd))
            .into()
        })
    }

    fn view_past_turn<'a>(
        &'a self,
        rec: &OrchestratorRunRecord,
        time: Option<String>,
        fit: StreamFit,
        now: Instant,
    ) -> Element<'a, Message> {
        let tokens = self.active_tokens;
        let stream = &self.flow_stream;
        let (state, color, status) = ending(rec, &tokens);
        let open = stream.open.contains(&rec.id);
        let graph = stream.past.get(&rec.id).filter(|_| open);
        let chosen = stream
            .step
            .as_ref()
            .filter(|(run, _)| *run == rec.id)
            .map(|(_, node)| node.as_str());

        let mut card = column![self.view_turn_header(
            &rec.id,
            mark(state, color),
            (status, color),
            facts(rec, stored_duration(rec)),
            Some(open),
            fit,
        )];
        card = match graph {
            Some(state) => {
                let last =
                    rec.convergence.as_ref().and_then(kept_note).is_none() && !self.has_result(rec);
                card.push(self.view_turn_graph(state, now, fit, last))
            }
            None => card.push(self.view_turn_steps(rec, chosen)),
        };
        if let Some(note) = rec.convergence.as_ref().and_then(kept_note) {
            card = card.push(section(
                text(note)
                    .size(type_scale::META)
                    .font(tokens.font_regular())
                    .color(tokens.text_secondary)
                    .into(),
            ));
        }
        if let Some(body) = self.view_turn_result(rec) {
            card = card.push(section(body));
        }
        let mode = rec.known_mode();
        self.view_turn(
            self.view_turn_meta(time, mode, Some(agent_of(rec))),
            self.view_prompt(&rec.id, &rec.task),
            Some((card.into(), false)),
        )
    }

    fn view_live_turn(
        &self,
        rec: Option<OrchestratorRunRecord>,
        time: Option<String>,
        fit: StreamFit,
        now: Instant,
    ) -> Element<'_, Message> {
        let tokens = self.active_tokens;
        let orch = &self.orchestrator;
        let id = orch.run_id();
        let agent = orch.cfg.as_ref().map(|cfg| {
            (
                icons::agent_icon(cfg.kind),
                truncate_chars(&cfg.provider_name, 28),
            )
        });
        let mode = orch.cfg.as_ref().map(RunnerConfig::mode);

        let running = |text: String| (SubtaskState::Running, tokens.accent, text);
        let (state, color, status) = match (&orch.phase, &rec) {
            (Phase::Planning, _) if orch.advisor_reviewing_plan() => {
                running(from_english("Advisor reviewing plan...").to_string())
            }
            (Phase::Planning, _) => running(from_english("Planning the steps...").to_string()),
            (Phase::Review, _) => (
                SubtaskState::Attention,
                tokens.warning,
                from_english("Plan awaiting review").to_string(),
            ),
            (Phase::Running, _) if orch.is_converging() => running(match orch.target_branch() {
                Some(branch) => fill(
                    from_english("Merging into {branch}..."),
                    &[("branch", &truncate_chars(branch, 40))],
                ),
                None => from_english("Merging the work...").to_string(),
            }),
            (Phase::Running, _) => running(from_english("Running").to_string()),
            (Phase::Error(_), _) => (
                SubtaskState::Failed,
                tokens.danger,
                from_english("Planning failed").to_string(),
            ),
            (_, Some(rec)) => ending(rec, &tokens),
            (_, None) => (
                SubtaskState::Skipped,
                tokens.text_muted,
                from_english("Stopped").to_string(),
            ),
        };
        let elapsed = orch.elapsed(now).map(orbit_core::format_duration);
        let line = match &rec {
            Some(rec) => facts(rec, elapsed),
            None => elapsed.unwrap_or_default(),
        };
        let open = self.flow_stream.live_closed.as_deref() != Some(id);
        let mut card = column![self.view_turn_header(
            id,
            mark(state, color),
            (status, color),
            line,
            rec.is_some().then_some(open),
            fit,
        )];
        if let Phase::Error(error) = &orch.phase {
            card = card.push(section(
                text(error.as_str())
                    .size(type_scale::META)
                    .font(tokens.font_regular())
                    .color(tokens.text_secondary)
                    .into(),
            ));
        }
        if let Some(rec) = &rec {
            // A step of another run is in the inspector.
            let chosen = orch
                .selected
                .as_deref()
                .filter(|_| self.flow_stream.step.is_none());
            card = if open {
                let last = self.view_flow_convergence().is_none() && !self.has_result(rec);
                card.push(self.view_turn_graph(orch, now, fit, last))
            } else {
                card.push(self.view_turn_steps(rec, chosen))
            };
            if let Some(branch) = self.view_flow_convergence() {
                card = card.push(section(branch));
            }
            if let Some(body) = self.view_turn_result(rec) {
                card = card.push(section(body));
            }
        }
        self.view_turn(
            self.view_turn_meta(time, mode, agent),
            self.view_prompt(id, &orch.task),
            Some((card.into(), orch.is_active())),
        )
    }

    fn view_queued_turn(&self, index: usize, task: &str) -> Element<'_, Message> {
        let tokens = self.active_tokens;
        let position = fill(from_english("Queued {n}"), &[("n", &(index + 1))]);
        let meta = row![
            horizontal_space(),
            tag(Icon::History, position, tokens),
            hinted(
                button(icons::icon(Icon::Close, 11.0, tokens.text_muted))
                    .padding(3)
                    .style(theme::chrome_ghost_button)
                    .on_press(Message::OrchestratorUnqueue(index)),
                from_english("Remove from the queue"),
                tokens,
            ),
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        let bubble = container(
            text(truncate_chars(task, PROMPT_CHARS))
                .size(type_scale::BODY)
                .font(tokens.font_regular()),
        )
        .padding([9, 13])
        .max_width(BUBBLE_WIDTH)
        .style(theme::flow_queued_bubble);
        self.view_turn(meta.into(), bubble.into(), None)
    }

    /// Request on the right, reply below it.
    fn view_turn<'a>(
        &self,
        meta: Element<'a, Message>,
        prompt: Element<'a, Message>,
        reply: Option<(Element<'a, Message>, bool)>,
    ) -> Element<'a, Message> {
        let mut turn = column![
            meta,
            container(prompt)
                .width(Length::Fill)
                .align_x(Alignment::End),
        ]
        .spacing(5);
        if let Some((card, active)) = reply {
            turn = turn.push(
                container(
                    container(card)
                        .padding(1)
                        .width(Length::Fill)
                        .style(theme::flow_turn_card(active)),
                )
                .padding(Padding {
                    top: 5.0,
                    ..Padding::ZERO
                }),
            );
        }
        container(turn)
            .padding(Padding {
                bottom: 24.0,
                ..Padding::ZERO
            })
            .width(Length::Fill)
            .into()
    }

    /// Time, mode and agent. What an older run did not store is left out.
    fn view_turn_meta<'a>(
        &self,
        time: Option<String>,
        mode: Option<OrchestratorMode>,
        agent: Option<(Icon, String)>,
    ) -> Element<'a, Message> {
        let tokens = self.active_tokens;
        let mut meta = row![horizontal_space()]
            .spacing(8)
            .align_y(Alignment::Center);
        if let Some(time) = time {
            meta = meta.push(
                label(time, type_scale::LABEL, tokens.text_muted).font(tokens.font_regular()),
            );
        }
        if let Some(mode) = mode {
            let name = mode.display_name().to_string();
            meta = meta.push(tag(mode_icon(mode), name, tokens));
        }
        if let Some((icon, name)) = agent {
            meta = meta.push(tag(icon, name, tokens));
        }
        meta.into()
    }

    fn view_prompt<'a>(&self, run: &str, task: &str) -> Element<'a, Message> {
        let tokens = self.active_tokens;
        let long = task.chars().count() > PROMPT_CHARS;
        let cut = long && !self.flow_stream.full_prompts.contains(run);
        let shown = if cut {
            truncate_chars(task, PROMPT_CHARS)
        } else {
            task.to_string()
        };
        let mut content = column![text(shown)
            .size(type_scale::BODY)
            .font(tokens.font_regular())
            .color(tokens.text_primary)
            .wrapping(Wrapping::WordOrGlyph)]
        .spacing(4);
        if cut {
            content = content.push(
                button(
                    label(
                        from_english("Show full request"),
                        type_scale::META,
                        tokens.accent,
                    )
                    .font(tokens.font_medium()),
                )
                .padding([3, 0])
                .style(theme::bare_button)
                .on_press(Message::Flow(Msg::FullPrompt(run.to_string()))),
            );
        }
        container(content)
            .padding([9, 13])
            .max_width(BUBBLE_WIDTH)
            .style(theme::flow_prompt_bubble)
            .into()
    }

    /// How the run is and the button of its graph. `graph` is `None` while there is no plan.
    fn view_turn_header<'a>(
        &self,
        run: &str,
        mark: Element<'a, Message>,
        (status, color): (String, Color),
        facts: String,
        graph: Option<bool>,
        fit: StreamFit,
    ) -> Element<'a, Message> {
        let tokens = self.active_tokens;
        let status = row![
            mark,
            label(status, type_scale::BODY, color).font(tokens.font_semibold()),
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        let facts = text(facts)
            .size(type_scale::META)
            .font(tokens.font_regular())
            .color(tokens.text_muted);
        // Long branch names and many models do not fit in one line on a narrow window.
        let left: Element<'a, Message> = if fit.card < 560.0 {
            column![status, facts].spacing(3).width(Length::Fill).into()
        } else {
            row![status, facts.width(Length::Fill)]
                .spacing(10)
                .align_y(Alignment::Center)
                .width(Length::Fill)
                .into()
        };
        let mut header = row![left].spacing(10).align_y(Alignment::Center);
        if let Some(open) = graph {
            let name = if open {
                from_english("Hide graph")
            } else {
                from_english("Show graph")
            };
            header = header.push(
                button(
                    row![
                        icons::icon(Icon::Flow, 14.0, tokens.text_secondary),
                        label(name, type_scale::META, tokens.text_secondary)
                            .font(tokens.font_medium()),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                )
                .padding([5, 8])
                .style(theme::chrome_ghost_button)
                .on_press(Message::Flow(Msg::Toggle(run.to_string()))),
            );
        }
        container(header)
            .padding(Padding {
                top: 8.0,
                right: 8.0,
                bottom: 8.0,
                left: 12.0,
            })
            .width(Length::Fill)
            .into()
    }

    /// The steps of a run with its graph closed.
    fn view_turn_steps<'a>(
        &self,
        rec: &OrchestratorRunRecord,
        chosen: Option<&str>,
    ) -> Element<'a, Message> {
        let tokens = self.active_tokens;
        let steps = rec.subtasks.iter().map(|step| {
            let content = row![
                mark(step.state, state_color(step.state, &tokens)),
                label(
                    truncate_chars(&step.title, 44),
                    type_scale::META,
                    tokens.text_primary
                )
                .font(tokens.font_regular()),
                label(
                    short_model(&step.model),
                    type_scale::LABEL,
                    tokens.text_muted
                )
                .font(tokens.font_regular()),
            ]
            .spacing(6)
            .align_y(Alignment::Center);
            button(content)
                .padding([5, 9])
                .style(theme::flow_step_chip(chosen == Some(step.id.as_str())))
                .on_press(Message::Flow(Msg::Select(rec.id.clone(), step.id.clone())))
                .into()
        });
        container(row(steps).spacing(6).wrap())
            .padding(Padding {
                top: 0.0,
                right: 12.0,
                bottom: 10.0,
                left: 12.0,
            })
            .width(Length::Fill)
            .into()
    }

    /// Graph and timeline of a run.
    fn view_turn_graph<'a>(
        &self,
        state: &OrchestratorState,
        now: Instant,
        fit: StreamFit,
        last: bool,
    ) -> Element<'a, Message> {
        let tokens = self.active_tokens;
        let graph = GraphCanvas::from_state(
            state,
            tokens,
            tokens.font_medium(),
            now,
            |run, node| Message::Flow(Msg::Select(run, node)),
            |run, view| Message::Flow(Msg::GraphView(run, view)),
        );
        let Some(graph) = graph else {
            return Space::new(0, 0).into();
        };
        let small = |content: String| {
            label(content, type_scale::LABEL, tokens.text_muted).font(tokens.font_medium())
        };
        let (steps, lanes) = (graph.nodes.len(), graph.lanes());
        let steps = match steps {
            1 => from_english("1 step").to_string(),
            n => fill(from_english("{n} steps"), &[("n", &n)]),
        };
        let lanes = match lanes {
            0 | 1 => from_english("1 lane").to_string(),
            n => fill(from_english("{n} parallel lanes"), &[("n", &n)]),
        };
        let mut body = column![row![
            small(from_english("Graph").to_string()),
            horizontal_space(),
            small(format!("{steps} · {lanes}")),
        ]]
        .spacing(6)
        .width(Length::Fill);

        let waterfall = graph.waterfall();
        let need = graph.content_size();
        let room = fit.card - 26.0;
        body = if need.width > room {
            // Many steps in a row: the graph scrolls sideways instead of shrinking.
            body.push(
                scrollable(
                    iced::widget::Canvas::new(graph)
                        .width(Length::Fixed(need.width))
                        .height(Length::Fixed(need.height + 10.0)),
                )
                .direction(scrollable::Direction::Horizontal(
                    scrollable::Scrollbar::new().width(4).scroller_width(4),
                ))
                .width(Length::Fill)
                .style(theme::subtle_scrollbar),
            )
        } else {
            body.push(
                iced::widget::Canvas::new(graph)
                    .width(Length::Fill)
                    .height(Length::Fixed(need.height)),
            )
        };
        if let Some(waterfall) = waterfall {
            let height = waterfall.content_height();
            body = body
                .push(horizontal_rule(1).style(theme::hairline_rule))
                .push(
                    iced::widget::Canvas::new(waterfall)
                        .width(Length::Fill)
                        .height(Length::Fixed(height)),
                );
        }
        column![
            horizontal_rule(1).style(theme::hairline_rule),
            container(body)
                .padding([10, 12])
                .width(Length::Fill)
                .style(theme::flow_graph_well(last)),
        ]
        .into()
    }

    /// Whether [`Self::view_turn_result`] has something to show.
    fn has_result(&self, rec: &OrchestratorRunRecord) -> bool {
        self.view_turn_result(rec).is_some()
    }

    /// Summary and changed files, if the run left any.
    fn view_turn_result<'a>(&'a self, rec: &OrchestratorRunRecord) -> Option<Element<'a, Message>> {
        let tokens = self.active_tokens;
        let summary = self.flow_stream.summaries.get(&rec.id);
        // The live run may have been started again after its last summary.
        let summary = summary.filter(|s| rec.summary.as_ref() == Some(&s.source));
        let files = changed_files(rec);
        if summary.is_none() && files.is_empty() {
            return None;
        }
        let mut body = column![].spacing(8).width(Length::Fill);
        if let Some(summary) = summary {
            let copy = button(icons::icon(Icon::Copy, 12.0, tokens.text_muted))
                .padding(4)
                .style(theme::chrome_ghost_button)
                .on_press(Message::Flow(Msg::CopySummary(rec.id.clone())));
            let title = label(
                from_english("Summary"),
                type_scale::META,
                tokens.text_primary,
            )
            .font(tokens.font_semibold());
            body = body.push(
                column![
                    row![
                        title,
                        horizontal_space(),
                        hinted(copy, from_english("Copy summary"), tokens)
                    ]
                    .align_y(Alignment::Center),
                    container(view_markdown(&summary.items, tokens)).max_width(SUMMARY_WIDTH),
                ]
                .spacing(2),
            );
        }
        if !files.is_empty() {
            let more = files.len().saturating_sub(MAX_FILES);
            let mut chips: Vec<Element<'a, Message>> = files
                .into_iter()
                .take(MAX_FILES)
                .map(|file| file_chip(&rec.id, file, tokens))
                .collect();
            if more > 0 {
                chips.push(
                    container(
                        label(
                            fill(from_english("{n} more files"), &[("n", &more)]),
                            type_scale::LABEL,
                            tokens.text_muted,
                        )
                        .font(tokens.font_regular()),
                    )
                    .padding([6, 2])
                    .into(),
                );
            }
            body = body.push(row(chips).spacing(6).wrap());
        }
        Some(body.into())
    }
}

/// A part of a run card, under a hairline.
fn section<'a>(content: Element<'a, Message>) -> Element<'a, Message> {
    column![
        horizontal_rule(1).style(theme::hairline_rule),
        container(content).padding([10, 12]).width(Length::Fill),
    ]
    .into()
}

fn day_divider<'a>(day: String, tokens: ThemeTokens) -> Element<'a, Message> {
    let line = || container(horizontal_rule(1).style(theme::hairline_rule)).width(Length::Fill);
    container(
        row![
            line(),
            label(day, type_scale::LABEL, tokens.text_muted).font(tokens.font_medium()),
            line(),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    )
    .padding([12, 0])
    .into()
}

/// Added and removed lines. A binary file has none.
pub(super) fn line_counts<'a>(
    additions: u32,
    deletions: u32,
    tokens: ThemeTokens,
) -> iced::widget::Row<'a, Message> {
    let count =
        |text: String, ink| label(text, type_scale::LABEL, ink).font(crate::terminal::FONT_REGULAR);
    let mut counts = row![].spacing(6).align_y(Alignment::Center);
    if additions > 0 {
        counts = counts.push(count(format!("+{additions}"), tokens.success));
    }
    if deletions > 0 {
        counts = counts.push(count(format!("-{deletions}"), tokens.danger));
    }
    counts
}

fn file_chip<'a>(run: &str, file: ChangedFile, tokens: ThemeTokens) -> Element<'a, Message> {
    let name = file.path.rsplit(['/', '\\']).next().unwrap_or(&file.path);
    let content = row![
        label(
            truncate_chars(name, 40),
            type_scale::LABEL,
            tokens.text_secondary
        )
        .font(crate::terminal::FONT_REGULAR),
        line_counts(file.additions, file.deletions, tokens),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    let chip = button(content)
        .padding([5, 8])
        .style(theme::flow_step_chip(false))
        .on_press(Message::Flow(Msg::Select(run.to_string(), file.step)));
    hinted(chip, file.path, tokens)
}

/// A control with its name in a tooltip.
pub(super) fn hinted<'a>(
    control: impl Into<Element<'a, Message>>,
    name: impl text::IntoFragment<'a>,
    tokens: ThemeTokens,
) -> Element<'a, Message> {
    tooltip(
        control,
        container(
            text(name)
                .size(type_scale::LABEL)
                .font(tokens.font_medium())
                .color(tokens.text_primary),
        )
        .padding([4, 8])
        .style(theme::tooltip_box),
        tooltip::Position::Bottom,
    )
    .gap(4)
    .into()
}

fn view_markdown(items: &[markdown::Item], tokens: ThemeTokens) -> Element<'_, Message> {
    let title = Pixels(type_scale::INPUT);
    markdown::view(
        items,
        markdown::Settings {
            h1_size: title,
            h2_size: title,
            h3_size: Pixels(type_scale::BODY),
            h4_size: Pixels(type_scale::BODY),
            code_size: Pixels(type_scale::META),
            ..markdown::Settings::with_text_size(type_scale::BODY)
        },
        markdown::Style {
            inline_code_highlight: markdown::Highlight {
                background: tokens.bg_input.into(),
                border: iced::border::rounded(3),
            },
            inline_code_padding: Padding::from([0, 3]),
            inline_code_color: tokens.text_primary,
            link_color: tokens.accent,
        },
    )
    .map(|url| Message::Flow(Msg::Link(url.to_string())))
}

#[cfg(test)]
mod tests;
