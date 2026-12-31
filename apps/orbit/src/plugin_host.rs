//! Runs the commands that approved plugins add to the Command Palette.
//!
//! A worker thread owns the [`Supervisor`], so reading plugin folders, starting processes and
//! waiting for answers never touch the UI thread. The worker is only created when a plugins folder
//! exists and Safe Mode is off.
//!
//! A command is delivered as the JSON-RPC 2.0 request `command.run` with the params
//! `{"command": "<id>"}`. The plugin answers within [`ANSWER_TIMEOUT`] with any result, or with an
//! error that is shown to the user. A running plugin may send `storage.*` requests, which the
//! supervisor checks and answers, and `events.subscribe` / `events.unsubscribe`. The events it
//! subscribed to wait in an [`EventHub`] queue until the worker sends them.
//!
//! The worker also runs the `prompt.transform` and `prompt.context` hooks of a prompt that is about
//! to be written to an agent, and answers with [`Update::Prompt`]. For a prompt typed in Claude Code
//! only `prompt.context` runs, asked by the thread of its hook through [`TypedPrompts`].
//!
//! The `tool.guard` hooks of a tool that Claude Code is about to run are asked the same way, through
//! [`ToolGuards`]. When they cannot answer, the user decides.
//!
//! The `flow.node.before` and `flow.node.after` hooks of a Flow are asked by its worker threads,
//! through [`FlowPlugins`].
//!
//! When an agent finishes, [`PluginHost::observe_response`] gives its response, with the secrets
//! masked, to every `response.observe` hook at once. What they ask for arrives as
//! [`Update::Response`].

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use iced::futures::channel::mpsc::{unbounded, UnboundedReceiver};
use orbit_core::agent_hooks::{ToolUse, MAX_RESPONSE};
use orbit_core::secrets::mask_secrets;
use orbit_core::SessionId;
use orbit_host::flow_runner::{FlowHookReason, FlowHookReply, FlowHooks};
use orbit_plugins::assets::{AssetRoot, WebViewSupport};
use orbit_plugins::hooks::{HookInput, HookOutcome, HookRun, Origin, Reason, MAX_HOOK_TEXT};
use orbit_plugins::manifest::{Capability, HookPoint, OnFailure, Tab, MAX_STATUS_TEXT};
use orbit_plugins::rpc::{Id, Message, RpcError};
use orbit_plugins::sidebar::{
    self, is_hidden, Item, Node, Sidebar, MAX_SIDEBAR_LABEL, MAX_SIDEBAR_UPDATE_BYTES,
};
use orbit_plugins::{
    scan, store, EventHub, EventKind, EventName, GrantStatus, GrantStore, Plugin, PluginEvent,
    StartError, Supervisor,
};
use semver::Version;
use serde_json::json;

use crate::cli_plugin::clean;
use crate::i18n::trf;
use crate::plugin_view::TabView;

/// How long a plugin may take to answer a command before it is stopped.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(10);
/// How often the running plugins are checked.
const TICK: Duration = Duration::from_millis(100);
/// The same while a command waits, so that the storage calls it makes are answered quickly.
const BUSY_TICK: Duration = Duration::from_millis(10);
/// How often approvals and files are checked again while status items are shown.
const RECHECK: Duration = Duration::from_secs(5);
/// How long closing Orbit waits for the plugins to be killed.
const SHUTDOWN_WAIT: Duration = Duration::from_secs(2);
/// What a typed prompt leaves for the worker to report plugins that ran out of time.
const REPLY_MARGIN: Duration = Duration::from_millis(100);
/// How long a step of a Flow waits for the hooks of one point: the largest budget a manifest can
/// ask for (10 s) and some room for a busy worker.
const FLOW_WAIT: Duration = Duration::from_secs(15);
/// How often a waiting step of a Flow checks whether it was stopped.
const CANCEL_POLL: Duration = Duration::from_millis(20);
/// Maximum queued storage requests kept per plugin before rejecting bursts.
const MAX_STORAGE_QUEUE: usize = 32;
/// Maximum time spent serving queued storage calls in a single worker tick so
/// a storage flood cannot starve other plugins, palette refreshes or shutdown.
const STORAGE_SLICE: Duration = Duration::from_millis(25);

// A whole response fits in a hook request.
const _: () = assert!(MAX_RESPONSE <= MAX_HOOK_TEXT);

/// Events sent to one plugin per tick, leaving room in its pipe for answers and commands.
const EVENTS_PER_TICK: usize = 16;

/// One palette entry. The names are already safe to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginCommand {
    pub plugin: String,
    pub plugin_name: String,
    pub command: String,
    pub title: String,
}

/// One status strip item. The texts are already safe to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusItem {
    pub plugin: String,
    pub plugin_name: String,
    pub item: String,
    pub text: String,
    /// The command a click runs.
    pub command: Option<String>,
}

/// The sidebar of one plugin. The texts are already safe to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarView {
    pub plugin: String,
    pub plugin_name: String,
    pub title: String,
    pub nodes: Vec<Node>,
    /// Buttons and items only work for a plugin with a process.
    pub runnable: bool,
    pub notice: Option<SidebarNotice>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidebarNotice {
    /// The process ended with an error; the declared content is back.
    Crashed,
    /// Crashed too often: nothing of it is shown until Orbit restarts.
    Disabled,
}

/// Least time between two sidebar updates sent to the UI.
const SIDEBAR_INTERVAL: Duration = Duration::from_millis(200);

/// Drops the language of fenced code blocks. Highlighting runs while the UI parses the markdown,
/// and a few KiB of hostile code can keep it busy for seconds.
fn without_code_languages(markdown: &str) -> String {
    let line = |line: &str| {
        let body = line.trim_start_matches(|c: char| c.is_ascii_digit() || " -*+>.)".contains(c));
        let fence = ['`', '~'].into_iter().find_map(|mark| {
            let info = body.trim_start_matches(mark);
            let long = body.len() - info.len() >= 3;
            // With a backtick after it, a run of backticks is inline code.
            (long && !(mark == '`' && info.contains('`'))).then_some(info.len())
        });
        line[..line.len() - fence.unwrap_or(0)].to_string()
    };
    markdown
        .split('\n')
        .map(line)
        .collect::<Vec<_>>()
        .join("\n")
}

/// A tab title as it may be drawn.
pub(crate) fn tab_title(tab: &Tab) -> String {
    clean(&tab.title)
}

/// The sidebar texts as they may be drawn. Markdown keeps its lines and indentation.
pub(crate) fn safe_nodes(nodes: &[Node]) -> Vec<Node> {
    fn label(text: &str) -> String {
        one_line(text, MAX_SIDEBAR_LABEL)
    }
    fn items(list: &[Item]) -> Vec<Item> {
        list.iter()
            .map(|item| Item {
                label: label(&item.label),
                badge: item.badge.as_deref().map(label),
                command: item.command.clone(),
                children: items(&item.children),
            })
            .collect()
    }
    nodes
        .iter()
        .map(|node| match node {
            Node::List { items: list } => Node::List { items: items(list) },
            Node::Tree { items: list } => Node::Tree { items: items(list) },
            Node::Markdown { text } => {
                let visible: String = text
                    .chars()
                    .map(|c| if c == '\t' { ' ' } else { c })
                    .filter(|c| !is_hidden(*c))
                    .collect();
                Node::Markdown {
                    text: without_code_languages(&visible),
                }
            }
            Node::Badge { text, tone } => Node::Badge {
                text: label(text),
                tone: *tone,
            },
            Node::Button {
                label: text,
                command,
            } => Node::Button {
                label: label(text),
                command: command.clone(),
            },
        })
        .collect()
}

/// Makes untrusted text safe for one line: control, bidi and invisible characters are dropped,
/// whitespace is collapsed and the length is capped at `max` characters.
pub(crate) fn one_line(text: &str, max: usize) -> String {
    let visible: String = text
        .chars()
        .take(512)
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !is_hidden(*c))
        .collect();
    let line = visible.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= max {
        return line;
    }
    let head: String = line.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", head.trim_end())
}

fn status_text(text: &str) -> String {
    one_line(text, MAX_STATUS_TEXT)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// Removed, disabled, changed or no longer approved since it was listed.
    Unavailable,
    TimedOut,
    Crashed,
    /// It could not be started or reached, or it answered with an error.
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Update {
    Commands(Vec<PluginCommand>),
    Status(Vec<StatusItem>),
    /// The sidebars of the approved plugins. Sent only when they change.
    Sidebars(Vec<SidebarView>),
    Tabs(Vec<TabView>),
    Failed {
        name: String,
        failure: Failure,
    },
    /// Whether an approved plugin has a prompt hook. Sent only when it changes.
    PromptHooks(bool),
    /// The native companions of the approved plugins, decoded and ready to draw. Sent after
    /// [`PluginHost::watch_companions`], whenever the set changes.
    Companions(Vec<Arc<crate::companion_panel::Loaded>>),
    /// The prompt hooks of a [`PluginHost::prepare_prompt`] ended.
    Prompt {
        id: u64,
        outcome: HookOutcome,
    },
    /// The `response.observe` hooks of a [`PluginHost::observe_response`] ended.
    Response {
        session: SessionId,
        outcome: HookOutcome,
    },
}

enum Request {
    WatchCompanions,
    Refresh,
    Run {
        plugin: String,
        command: String,
    },
    Prompt {
        id: u64,
        text: String,
        origin: Option<Origin>,
    },
    /// A response as the agent wrote it. The worker masks it.
    Response {
        session: SessionId,
        text: String,
        origin: Option<Origin>,
    },
    ForgetPrompt(u64),
    /// A prompt typed in the agent: only `prompt.context`, over by `deadline`.
    Typed {
        text: String,
        deadline: Instant,
        reply: Sender<HookOutcome>,
    },
    /// A tool an agent is about to run: every `tool.guard`, over by `deadline`.
    Tool {
        tool: String,
        input: String,
        deadline: Instant,
        reply: Sender<HookOutcome>,
    },
    /// A prompt or summary of a Flow: every hook at `point`, over by `deadline`.
    Flow {
        point: HookPoint,
        text: String,
        deadline: Instant,
        reply: Sender<HookOutcome>,
        unwanted: Arc<AtomicBool>,
    },
    Shutdown,
}

/// What the approved `prompt.context` hooks are, kept by the worker.
#[derive(Default)]
struct ContextHooks {
    /// There is at least one.
    any: AtomicBool,
    /// One of them has `onFailure: "ask"`.
    asks: AtomicBool,
}

/// Runs the `prompt.context` hooks of prompts typed in an agent, from any thread but the UI one.
#[derive(Clone)]
pub struct TypedPrompts {
    requests: Sender<Request>,
    hooks: Arc<ContextHooks>,
}

impl TypedPrompts {
    /// Waits for the hooks over `text` until `deadline`. `None` if there is nothing to run.
    pub fn run(&self, text: &str, deadline: Instant) -> Option<HookOutcome> {
        if !self.hooks.any.load(Ordering::SeqCst) {
            return None;
        }
        let (reply, answer) = std::sync::mpsc::channel();
        self.requests
            .send(Request::Typed {
                text: text.to_string(),
                deadline: deadline.checked_sub(REPLY_MARGIN).unwrap_or(deadline),
                reply,
            })
            .ok()?;
        match answer.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(outcome) => Some(outcome),
            Err(RecvTimeoutError::Disconnected) => None,
            // The worker is busy with something else.
            Err(RecvTimeoutError::Timeout) => Some(HookOutcome {
                text: text.to_string(),
                ask: self.hooks.asks.load(Ordering::SeqCst).then(|| Reason {
                    plugin: "A plugin".into(),
                    reason: String::new(),
                }),
                ..HookOutcome::default()
            }),
        }
    }
}

/// Whether an approved plugin has a hook of one kind, kept by the worker.
#[derive(Default)]
struct GuardState {
    /// Incremented whenever the plugins on disk must be read again before skipping hooks.
    wanted: AtomicU64,
    /// One past the highest `wanted` value already covered by a completed read (`0` before the
    /// first read).
    read: AtomicU64,
    any: AtomicBool,
}

impl GuardState {
    fn begin(&self) -> u64 {
        self.wanted.load(Ordering::SeqCst)
    }

    fn finish(&self, version: u64, any: bool) {
        self.any.store(any, Ordering::SeqCst);
        self.read
            .fetch_max(version.saturating_add(1), Ordering::SeqCst);
    }

    fn invalidate(&self) {
        self.wanted.fetch_add(1, Ordering::SeqCst);
    }

    fn never_read(&self) -> bool {
        self.read.load(Ordering::SeqCst) == 0
    }

    fn known_empty(&self) -> bool {
        let read = self.read.load(Ordering::SeqCst);
        let wanted = self.wanted.load(Ordering::SeqCst);
        read > wanted && !self.any.load(Ordering::SeqCst)
    }
}

/// Runs the `tool.guard` hooks from any thread but the UI one.
#[derive(Clone)]
pub struct ToolGuards {
    requests: Sender<Request>,
    state: Arc<GuardState>,
}

impl ToolGuards {
    /// Waits for the guards over `tool` until `deadline`. `None` if there is nothing to run. Any
    /// failure comes back as an outcome that asks.
    pub fn run(&self, tool: &ToolUse, deadline: Instant) -> Option<HookOutcome> {
        if self.state.known_empty() {
            return None;
        }
        let (reply, answer) = std::sync::mpsc::channel();
        let request = Request::Tool {
            tool: tool.tool.clone(),
            input: tool.input.clone(),
            deadline: deadline.checked_sub(REPLY_MARGIN).unwrap_or(deadline),
            reply,
        };
        let outcome = self.requests.send(request).ok().and_then(|()| {
            answer
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .ok()
        });
        Some(outcome.unwrap_or_else(|| HookOutcome {
            ask: Some(Reason {
                plugin: "A plugin".into(),
                reason: "the plugin hooks did not answer".into(),
            }),
            ..HookOutcome::default()
        }))
    }
}

/// What the approved `flow.node.*` hooks are, kept by the worker.
#[derive(Default)]
struct FlowState {
    hooks: GuardState,
    /// A `flow.node.before` hook has `onFailure: "ask"`.
    before_asks: AtomicBool,
    /// The same for `flow.node.after`.
    after_asks: AtomicBool,
}

impl FlowState {
    fn finish(&self, version: u64, hooked: &[Plugin]) {
        let asks = |point| {
            hooked
                .iter()
                .flat_map(|p| &p.manifest.hooks)
                .any(|h| h.point == point && h.on_failure == Some(OnFailure::Ask))
        };
        self.before_asks
            .store(asks(HookPoint::FlowNodeBefore), Ordering::SeqCst);
        self.after_asks
            .store(asks(HookPoint::FlowNodeAfter), Ordering::SeqCst);
        self.hooks.finish(version, !hooked.is_empty());
    }

    /// Whether silence at `point` needs a person. Unknown hooks count as if they did.
    fn asks(&self, point: HookPoint) -> bool {
        let asks = if point == HookPoint::FlowNodeBefore {
            &self.before_asks
        } else {
            &self.after_asks
        };
        self.hooks.never_read() || asks.load(Ordering::SeqCst)
    }
}

/// Runs the `flow.node.*` hooks from the worker threads of a Flow.
#[derive(Clone)]
pub struct FlowPlugins {
    requests: Sender<Request>,
    state: Arc<FlowState>,
}

impl FlowPlugins {
    /// Waits for the hooks at `point` over `text`. `None` if there is nothing to run, if `cancel`
    /// was set, or if they are late and none of them has to be heard.
    fn run(&self, point: HookPoint, text: &str, cancel: &AtomicBool) -> Option<FlowHookReply> {
        if self.state.hooks.known_empty() || cancel.load(Ordering::SeqCst) {
            return None;
        }
        let (reply, answer) = std::sync::mpsc::channel();
        let unwanted = Arc::new(AtomicBool::new(false));
        let deadline = Instant::now() + FLOW_WAIT;
        let request = Request::Flow {
            point,
            text: text.to_string(),
            deadline: deadline.checked_sub(REPLY_MARGIN).unwrap_or(deadline),
            reply,
            unwanted: Arc::clone(&unwanted),
        };
        let mut waiting = self.requests.send(request).is_ok();
        while waiting {
            match answer.recv_timeout(CANCEL_POLL) {
                Ok(outcome) => return Some(flow_reply(text, outcome)),
                Err(RecvTimeoutError::Disconnected) => waiting = false,
                Err(RecvTimeoutError::Timeout) => {
                    let cancelled = cancel.load(Ordering::SeqCst);
                    waiting = !cancelled && Instant::now() < deadline;
                    if !waiting {
                        unwanted.store(true, Ordering::SeqCst);
                    }
                    if cancelled {
                        return None;
                    }
                }
            }
        }
        self.state.asks(point).then(|| FlowHookReply {
            ask: Some(FlowHookReason {
                plugin: "A plugin".into(),
                reason: "the plugin hooks did not answer".into(),
            }),
            ..FlowHookReply::default()
        })
    }
}

impl FlowHooks for FlowPlugins {
    fn before(&self, prompt: &str, cancel: &AtomicBool) -> Option<FlowHookReply> {
        self.run(HookPoint::FlowNodeBefore, prompt, cancel)
    }

    fn after(&self, summary: &str, cancel: &AtomicBool) -> Option<FlowHookReply> {
        self.run(HookPoint::FlowNodeAfter, summary, cancel)
    }
}

/// What the hooks over `text` mean for a Flow.
fn flow_reply(text: &str, outcome: HookOutcome) -> FlowHookReply {
    let reason = |r: Reason| FlowHookReason {
        plugin: r.plugin,
        reason: r.reason,
    };
    FlowHookReply {
        text: (outcome.text != text).then_some(outcome.text),
        context: outcome.context,
        block: outcome.block.map(reason),
        ask: outcome.ask.map(reason),
    }
}

/// The UI side of the worker. Dropping it kills the plugin processes.
pub struct PluginHost {
    requests: Sender<Request>,
    shutdown: Arc<AtomicBool>,
    done: Receiver<()>,
    events: Arc<EventHub>,
    context_hooks: Arc<ContextHooks>,
    response_hooks: Arc<AtomicBool>,
    guards: Arc<GuardState>,
    flow: Arc<FlowState>,
}

impl PluginHost {
    pub fn start(config_dir: PathBuf, orbit: Version) -> (Self, UnboundedReceiver<Update>) {
        Self::start_with_recheck(config_dir, orbit, RECHECK)
    }

    fn start_with_recheck(
        config_dir: PathBuf,
        orbit: Version,
        recheck: Duration,
    ) -> (Self, UnboundedReceiver<Update>) {
        let (requests, incoming) = std::sync::mpsc::channel();
        let (updates, results) = unbounded();
        let (finished, done) = std::sync::mpsc::channel();
        let shutdown = Arc::new(AtomicBool::new(false));
        let worker_shutdown = Arc::clone(&shutdown);
        let events = Arc::new(EventHub::default());
        let worker_events = Arc::clone(&events);
        let context_hooks = Arc::new(ContextHooks::default());
        let worker_hooks = Arc::clone(&context_hooks);
        let response_hooks = Arc::new(AtomicBool::new(false));
        let worker_response = Arc::clone(&response_hooks);
        let guards = Arc::new(GuardState::default());
        let worker_guards = Arc::clone(&guards);
        let flow = Arc::new(FlowState::default());
        let worker_flow = Arc::clone(&flow);
        // If the thread cannot start, the channels close and no plugin command is listed.
        let _ = std::thread::Builder::new()
            .name("orbit-plugins".into())
            .spawn(move || {
                let mut worker = Worker::new(config_dir, orbit);
                worker.events = worker_events;
                worker.context_hooks = worker_hooks;
                worker.response_hooks = worker_response;
                worker.guards = worker_guards;
                worker.flow = worker_flow;
                let mut checked = Instant::now();
                while !worker_shutdown.load(Ordering::SeqCst) {
                    let request = if worker.has_queued_storage() {
                        match incoming.try_recv() {
                            Ok(req) => Ok(req),
                            Err(std::sync::mpsc::TryRecvError::Empty) => {
                                Err(RecvTimeoutError::Timeout)
                            }
                            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                                Err(RecvTimeoutError::Disconnected)
                            }
                        }
                    } else if !worker.pending.is_empty() || !worker.prompts.is_empty() {
                        incoming.recv_timeout(BUSY_TICK)
                    } else if !worker.is_idle() {
                        incoming.recv_timeout(TICK)
                    } else if worker.needs_recheck() {
                        incoming.recv_timeout(recheck)
                    } else {
                        incoming.recv().map_err(|_| RecvTimeoutError::Disconnected)
                    };
                    if worker_shutdown.load(Ordering::SeqCst) {
                        break;
                    }
                    match request {
                        Ok(Request::Refresh) => {
                            worker.refresh();
                            checked = Instant::now();
                        }
                        Ok(Request::WatchCompanions) => {
                            worker.companions = Some(Vec::new());
                            worker.refresh();
                            checked = Instant::now();
                        }
                        Ok(Request::Run { plugin, command }) => worker.run(&plugin, &command),
                        Ok(Request::Prompt { id, text, origin }) => {
                            worker.prepare_prompt(id, text, origin);
                        }
                        Ok(Request::Response {
                            session,
                            text,
                            origin,
                        }) => worker.observe_response(session, &text, origin),
                        Ok(Request::ForgetPrompt(id)) => worker
                            .prompts
                            .retain(|p| !matches!(p.reply, ReplyTo::Ui(own) if own == id)),
                        Ok(Request::Typed {
                            text,
                            deadline,
                            reply,
                        }) => worker.prepare_typed(text, deadline, reply),
                        Ok(Request::Tool {
                            tool,
                            input,
                            deadline,
                            reply,
                        }) => worker.guard_tool(tool, input, deadline, reply),
                        Ok(Request::Flow {
                            point,
                            text,
                            deadline,
                            reply,
                            unwanted,
                        }) => {
                            let reply = ReplyTo::Flow { reply, unwanted };
                            worker.run_flow_hooks(point, text, deadline, reply);
                        }
                        Ok(Request::Shutdown) | Err(RecvTimeoutError::Disconnected) => break,
                        Err(RecvTimeoutError::Timeout) => {}
                    }
                    if (worker.needs_recheck() || !worker.is_idle()) && checked.elapsed() >= recheck
                    {
                        worker.recheck();
                        checked = Instant::now();
                    }
                    worker.tick_with_shutdown(Instant::now(), &worker_shutdown);
                    for update in worker.updates.drain(..) {
                        let _ = updates.unbounded_send(update);
                    }
                }
                drop(worker);
                let _ = finished.send(());
            });
        (
            Self {
                requests,
                shutdown,
                done,
                events,
                context_hooks,
                response_hooks,
                guards,
                flow,
            },
            results,
        )
    }

    /// Reads the installed plugins again; the list arrives as [`Update::Commands`].
    pub fn refresh(&self) {
        self.guards.invalidate();
        self.flow.hooks.invalidate();
        let _ = self.requests.send(Request::Refresh);
    }

    /// Queues an event for the subscribed plugins. Never waits for them.
    pub fn publish(&self, event: PluginEvent) {
        self.events.publish(event);
    }

    /// Starts loading companions, which arrive as [`Update::Companions`].
    pub fn watch_companions(&self) {
        let _ = self.requests.send(Request::WatchCompanions);
    }

    pub fn run(&self, plugin: String, command: String) {
        let _ = self.requests.send(Request::Run { plugin, command });
    }

    /// Runs the prompt hooks over `text`; the answer arrives as [`Update::Prompt`] with `id`.
    /// Returns `false` if the worker is gone and no answer will come.
    pub fn prepare_prompt(&self, id: u64, text: String, origin: Option<Origin>) -> bool {
        self.requests
            .send(Request::Prompt { id, text, origin })
            .is_ok()
    }

    /// Gives a response to the `response.observe` hooks, without waiting for them. `origin` is
    /// that of the prompt it answers. Does nothing if no approved plugin has such a hook.
    pub fn observe_response(&self, session: SessionId, text: String, origin: Option<Origin>) {
        if self.response_hooks.load(Ordering::SeqCst) {
            let _ = self.requests.send(Request::Response {
                session,
                text,
                origin,
            });
        }
    }

    /// A handle for the thread of the agent hooks. It is of no use once this host is dropped.
    pub fn typed_prompts(&self) -> TypedPrompts {
        TypedPrompts {
            requests: self.requests.clone(),
            hooks: Arc::clone(&self.context_hooks),
        }
    }

    /// The same for the tools of an agent.
    pub fn tool_guards(&self) -> ToolGuards {
        ToolGuards {
            requests: self.requests.clone(),
            state: Arc::clone(&self.guards),
        }
    }

    /// The same for the steps of a Flow.
    pub fn flow_hooks(&self) -> FlowPlugins {
        FlowPlugins {
            requests: self.requests.clone(),
            state: Arc::clone(&self.flow),
        }
    }

    /// Whether an approved plugin had a `flow.node.*` hook when the plugins were last read.
    pub fn has_flow_hooks(&self) -> bool {
        self.flow.hooks.any.load(Ordering::SeqCst)
    }

    /// Whether an approved plugin had a `tool.guard` hook when the plugins were last read.
    pub fn has_tool_guards(&self) -> bool {
        self.guards.any.load(Ordering::SeqCst)
    }

    /// The answer to `id` is no longer wanted.
    pub fn forget_prompt(&self, id: u64) {
        let _ = self.requests.send(Request::ForgetPrompt(id));
    }
}

impl Drop for PluginHost {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        let _ = self.requests.send(Request::Shutdown);
        let _ = self.done.recv_timeout(SHUTDOWN_WAIT);
    }
}

struct Pending {
    id: i64,
    plugin: String,
    name: String,
    deadline: Instant,
}

/// Who waits for the end of a [`PromptRun`].
enum ReplyTo {
    /// The interface, with the id it gave.
    Ui(u64),
    /// The thread of an agent hook.
    Agent(Sender<HookOutcome>),
    /// The interface, about a response of this tab.
    Response(SessionId),
    /// A worker thread of a Flow, until it sets `unwanted`.
    Flow {
        reply: Sender<HookOutcome>,
        unwanted: Arc<AtomicBool>,
    },
}

impl ReplyTo {
    fn is_unwanted(&self) -> bool {
        matches!(self, Self::Flow { unwanted, .. } if unwanted.load(Ordering::SeqCst))
    }
}

/// The prompt hooks of one prompt: every transform, then every context hook. A typed prompt has
/// only the latter, a response only its observers, a tool only its guards and a step of a Flow only
/// the hooks of one point.
struct PromptRun {
    reply: ReplyTo,
    run: HookRun,
    /// The plugins of the context hooks, until those start.
    context: Option<Vec<Plugin>>,
    /// Ids of all of its plugins.
    plugins: Vec<String>,
    /// What the transforms left.
    before: HookOutcome,
    /// Who created the prompt, for the context hooks.
    origin: Option<Origin>,
}

struct StorageCall {
    id: Id,
    method: String,
    params: Option<serde_json::Value>,
}

struct Worker {
    config_dir: PathBuf,
    orbit: Version,
    supervisor: Supervisor,
    /// Content hash of each process that was started and has not ended.
    running: HashMap<String, String>,
    stopping: HashSet<String>,
    /// Commands waiting for the previous process of their plugin to end.
    queued: Vec<(String, String)>,
    pending: Vec<Pending>,
    prompts: Vec<PromptRun>,
    /// Whether an approved plugin has a prompt hook, as the UI was told.
    prompt_hooks: bool,
    /// The same for `prompt.context` alone, shared with [`TypedPrompts`].
    context_hooks: Arc<ContextHooks>,
    /// Whether an approved plugin has a `response.observe` hook, shared with the UI side.
    response_hooks: Arc<AtomicBool>,
    /// Keys of the companions the UI has; `None` until it asks for them.
    companions: Option<Vec<(String, String, String)>>,
    /// The same for `tool.guard`, shared with [`ToolGuards`].
    guards: Arc<GuardState>,
    /// The same for `flow.node.*`, shared with [`FlowPlugins`].
    flow: Arc<FlowState>,
    /// Bounded per-plugin storage queue drained round-robin under [`STORAGE_SLICE`].
    storage_queue: BTreeMap<String, VecDeque<StorageCall>>,
    next_id: i64,
    answer_timeout: Duration,
    updates: Vec<Update>,
    /// Status items of the approved plugins, with their declared texts.
    items: Vec<StatusItem>,
    /// Texts sent by running processes, by plugin and item id.
    texts: HashMap<(String, String), String>,
    /// What the UI has, to send only changes.
    shown: Vec<StatusItem>,
    listed: Vec<PluginCommand>,
    /// Approved sidebars by plugin id, with what the manifest declares.
    panels: BTreeMap<String, Panel>,
    /// The latest `sidebar.set` of each process, not yet read: a burst costs one parse.
    panel_sets: HashMap<String, serde_json::Value>,
    panel_nodes: HashMap<String, Vec<Node>>,
    panel_crashed: HashSet<String>,
    panels_shown: Vec<SidebarView>,
    panels_sent: Option<Instant>,
    /// Plugin id and checksum of each declared tab already sent.
    tab_keys: Vec<(String, String, String)>,
    /// Event subscriptions and queues, shared with the UI side.
    events: Arc<EventHub>,
}

struct Panel {
    name: String,
    declared: Sidebar,
    commands: Vec<String>,
    runnable: bool,
}

/// The approved plugins, one version per id (the highest).
fn approved(plugins: Vec<Plugin>, grants: &GrantStore) -> BTreeMap<String, Plugin> {
    let mut found: BTreeMap<String, Plugin> = BTreeMap::new();
    for plugin in plugins {
        if grants.status(&plugin) != GrantStatus::Approved {
            continue;
        }
        let newer = found.get(&plugin.manifest.id).is_none_or(|other| {
            Version::parse(&plugin.manifest.version).ok()
                > Version::parse(&other.manifest.version).ok()
        });
        if newer {
            found.insert(plugin.manifest.id.clone(), plugin);
        }
    }
    found
}

/// The plugins with a prompt hook the user approved. They run in the order of their ids.
fn with_prompt_hooks(plugins: &BTreeMap<String, Plugin>, grants: &GrantStore) -> Vec<Plugin> {
    plugins
        .values()
        .filter(|p| {
            p.manifest.hooks.iter().any(|h| {
                matches!(
                    h.point,
                    HookPoint::PromptTransform | HookPoint::PromptContext
                )
            }) && grants.allows(p, Capability::AiPrePrompt)
        })
        .cloned()
        .collect()
}

/// The plugins with an approved `response.observe` hook.
fn with_response_hooks(plugins: &BTreeMap<String, Plugin>, grants: &GrantStore) -> Vec<Plugin> {
    plugins
        .values()
        .filter(|p| {
            let mut hooks = p.manifest.hooks.iter();
            hooks.any(|h| h.point == HookPoint::ResponseObserve)
                && grants.allows(p, Capability::AiPostResponse)
        })
        .cloned()
        .collect()
}

/// The plugins with an approved `tool.guard` hook, also those stopped for crashing too often.
fn with_tool_guards(plugins: &BTreeMap<String, Plugin>, grants: &GrantStore) -> Vec<Plugin> {
    plugins
        .values()
        .filter(|p| {
            let mut hooks = p.manifest.hooks.iter();
            hooks.any(|h| h.point == HookPoint::ToolGuard)
                && grants.allows(p, Capability::AiToolGuard)
        })
        .cloned()
        .collect()
}

/// The plugins with an approved `flow.node.*` hook. They run in the order of their ids.
fn with_flow_hooks(plugins: &BTreeMap<String, Plugin>, grants: &GrantStore) -> Vec<Plugin> {
    plugins
        .values()
        .filter(|p| {
            let mut hooks = p.manifest.hooks.iter();
            hooks.any(|h| {
                matches!(
                    h.point,
                    HookPoint::FlowNodeBefore | HookPoint::FlowNodeAfter
                )
            }) && grants.allows(p, Capability::FlowHooks)
        })
        .cloned()
        .collect()
}

impl Worker {
    fn new(config_dir: PathBuf, orbit: Version) -> Self {
        Self {
            // Safe Mode never creates a worker.
            supervisor: Supervisor::new(orbit.clone(), None),
            config_dir,
            orbit,
            running: HashMap::new(),
            stopping: HashSet::new(),
            queued: Vec::new(),
            pending: Vec::new(),
            prompts: Vec::new(),
            prompt_hooks: false,
            context_hooks: Arc::default(),
            response_hooks: Arc::default(),
            companions: None,
            guards: Arc::default(),
            flow: Arc::default(),
            storage_queue: BTreeMap::new(),
            next_id: 0,
            answer_timeout: ANSWER_TIMEOUT,
            updates: Vec::new(),
            items: Vec::new(),
            texts: HashMap::new(),
            shown: Vec::new(),
            listed: Vec::new(),
            panels: BTreeMap::new(),
            panel_sets: HashMap::new(),
            panel_nodes: HashMap::new(),
            panel_crashed: HashSet::new(),
            panels_shown: Vec::new(),
            panels_sent: None,
            tab_keys: Vec::new(),
            events: Arc::default(),
        }
    }

    fn is_idle(&self) -> bool {
        self.running.is_empty()
    }

    /// Something the UI shows or skips depends on what is approved.
    fn needs_recheck(&self) -> bool {
        !self.items.is_empty()
            || !self.panels.is_empty()
            || !self.tab_keys.is_empty()
            || self.companions.as_ref().is_some_and(|c| !c.is_empty())
            || self.prompt_hooks
            || self.response_hooks.load(Ordering::SeqCst)
            || self.guards.any.load(Ordering::SeqCst)
            || self.flow.hooks.any.load(Ordering::SeqCst)
    }

    fn has_queued_storage(&self) -> bool {
        self.storage_queue.values().any(|q| !q.is_empty())
    }

    /// The approved plugins as they are on disk now. Damaged approvals approve nothing.
    fn load(&self) -> (BTreeMap<String, Plugin>, GrantStore) {
        // Scan before reading grants so a revocation made during the scan is seen.
        let report = scan(&self.config_dir, &self.orbit, None);
        let grants = store::load_grants(&self.config_dir).unwrap_or_default();
        (approved(report.plugins, &grants), grants)
    }

    /// Reads the plugins again and always sends the command list.
    fn refresh(&mut self) {
        let commands = self.reread();
        self.listed = commands.clone();
        self.updates.push(Update::Commands(commands));
    }

    /// Like [`Worker::refresh`], but only sends what changed.
    fn recheck(&mut self) {
        let commands = self.reread();
        if commands != self.listed {
            self.listed = commands.clone();
            self.updates.push(Update::Commands(commands));
        }
    }

    fn reread(&mut self) -> Vec<PluginCommand> {
        let version = self.guards.begin();
        let flow_version = self.flow.hooks.begin();
        let (plugins, grants) = self.load();
        self.stop_revoked(&plugins);
        self.flow
            .finish(flow_version, &with_flow_hooks(&plugins, &grants));
        self.tell_prompt_hooks(&with_prompt_hooks(&plugins, &grants));
        let observed = !with_response_hooks(&plugins, &grants).is_empty();
        self.response_hooks.store(observed, Ordering::SeqCst);
        self.guards
            .finish(version, !with_tool_guards(&plugins, &grants).is_empty());
        self.collect_items(&plugins);
        self.collect_panels(&plugins, &grants);
        self.collect_companions(&plugins, &grants);
        self.collect_tabs(&plugins, &grants);
        self.commands(&plugins)
    }

    /// Decodes the companions again only when the approved set changed.
    fn collect_companions(&mut self, plugins: &BTreeMap<String, Plugin>, grants: &GrantStore) {
        let Some(known) = &self.companions else {
            return;
        };
        let sources = crate::companion_panel::sources(plugins, grants);
        let keys: Vec<_> = sources.iter().map(|s| s.key.clone()).collect();
        if *known == keys {
            return;
        }
        self.companions = Some(keys);
        let loaded = crate::companion_panel::load(sources);
        self.updates.push(Update::Companions(loaded));
    }

    /// Opens the assets of the declared tabs again only when the approved set changed.
    fn collect_tabs(&mut self, plugins: &BTreeMap<String, Plugin>, grants: &GrantStore) {
        let allowed: Vec<&Plugin> = plugins
            .values()
            .filter(|p| !p.manifest.contributes.tabs.is_empty())
            .filter(|p| grants.allows(p, Capability::UiTab))
            .collect();
        let keys: Vec<_> = allowed
            .iter()
            .flat_map(|p| {
                p.manifest
                    .contributes
                    .tabs
                    .iter()
                    .map(|t| (p.manifest.id.clone(), p.sha256.clone(), t.id.clone()))
            })
            .collect();
        if self.tab_keys == keys {
            return;
        }
        self.tab_keys = keys;
        let grants = Arc::new(grants.clone());
        let embedded = crate::plugin_view::support() != WebViewSupport::Unavailable;
        let tabs = allowed
            .iter()
            .flat_map(|p| {
                let assets = embedded
                    .then(|| AssetRoot::open(p, &grants, &self.orbit).ok().map(Arc::new))
                    .flatten();
                let grants = &grants;
                p.manifest.contributes.tabs.iter().map(move |tab| TabView {
                    plugin: (*p).clone(),
                    plugin_name: clean(&p.manifest.name),
                    tab: tab.clone(),
                    assets: assets.clone(),
                    grants: Arc::clone(grants),
                })
            })
            .collect();
        self.updates.push(Update::Tabs(tabs));
    }

    /// Stops the processes whose plugin was removed, disabled or changed.
    fn stop_revoked(&mut self, plugins: &BTreeMap<String, Plugin>) {
        let revoked: Vec<String> = self
            .running
            .iter()
            .filter(|(id, sha)| plugins.get(*id).is_none_or(|p| p.sha256 != **sha))
            .map(|(id, _)| id.clone())
            .collect();
        for id in revoked {
            self.stop(&id);
        }
    }

    fn tell_prompt_hooks(&mut self, hooked: &[Plugin]) {
        let context = || {
            hooked
                .iter()
                .flat_map(|p| &p.manifest.hooks)
                .filter(|h| h.point == HookPoint::PromptContext)
        };
        let asks = context().any(|h| h.on_failure == Some(OnFailure::Ask));
        self.context_hooks.asks.store(asks, Ordering::SeqCst);
        let any_context = context().next().is_some();
        self.context_hooks.any.store(any_context, Ordering::SeqCst);
        let any = !hooked.is_empty();
        if self.prompt_hooks != any {
            self.prompt_hooks = any;
            self.updates.push(Update::PromptHooks(any));
        }
    }

    /// Reads the plugins again and starts the prompt hooks over `text`.
    fn prepare_prompt(&mut self, id: u64, text: String, origin: Option<Origin>) {
        let (plugins, grants) = self.load();
        self.stop_revoked(&plugins);
        let hooked = with_prompt_hooks(&plugins, &grants);
        self.tell_prompt_hooks(&hooked);
        let input = HookInput {
            text,
            origin: origin.clone(),
            ..HookInput::default()
        };
        self.prompts.push(PromptRun {
            reply: ReplyTo::Ui(id),
            run: HookRun::new(HookPoint::PromptTransform, input, &hooked),
            plugins: hooked.iter().map(|p| p.manifest.id.clone()).collect(),
            context: Some(hooked),
            before: HookOutcome::default(),
            origin,
        });
    }

    /// Reads the plugins again and gives them a response, with its secrets masked.
    fn observe_response(&mut self, session: SessionId, text: &str, origin: Option<Origin>) {
        let (plugins, grants) = self.load();
        self.stop_revoked(&plugins);
        let hooked = with_response_hooks(&plugins, &grants);
        self.response_hooks
            .store(!hooked.is_empty(), Ordering::SeqCst);
        if hooked.is_empty() {
            return;
        }
        let mut text = mask_secrets(text).0;
        // A mask can be longer than what it hides.
        let mut end = text.len().min(MAX_HOOK_TEXT);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        let input = HookInput {
            text,
            origin,
            ..HookInput::default()
        };
        self.prompts.push(PromptRun {
            reply: ReplyTo::Response(session),
            run: HookRun::new(HookPoint::ResponseObserve, input, &hooked),
            plugins: hooked.iter().map(|p| p.manifest.id.clone()).collect(),
            context: None,
            before: HookOutcome::default(),
            origin: None,
        });
    }

    /// Reads the plugins again and starts the context hooks over a prompt typed in an agent.
    fn prepare_typed(&mut self, text: String, deadline: Instant, reply: Sender<HookOutcome>) {
        let (plugins, grants) = self.load();
        self.stop_revoked(&plugins);
        let hooked = with_prompt_hooks(&plugins, &grants);
        self.tell_prompt_hooks(&hooked);
        let input = HookInput {
            text,
            ..HookInput::default()
        };
        self.prompts.push(PromptRun {
            reply: ReplyTo::Agent(reply),
            run: HookRun::new(HookPoint::PromptContext, input, &hooked).until(deadline),
            plugins: hooked.iter().map(|p| p.manifest.id.clone()).collect(),
            context: None,
            before: HookOutcome::default(),
            origin: None,
        });
    }

    /// Reads the plugins again and gives the guards a tool, all at once.
    fn guard_tool(
        &mut self,
        tool: String,
        input: String,
        deadline: Instant,
        reply: Sender<HookOutcome>,
    ) {
        let version = self.guards.begin();
        let (plugins, grants) = self.load();
        self.stop_revoked(&plugins);
        let hooked = with_tool_guards(&plugins, &grants);
        self.guards.finish(version, !hooked.is_empty());
        let input = HookInput {
            text: input,
            tool: Some(tool),
            origin: None,
        };
        self.prompts.push(PromptRun {
            reply: ReplyTo::Agent(reply),
            run: HookRun::new(HookPoint::ToolGuard, input, &hooked).until(deadline),
            plugins: hooked.iter().map(|p| p.manifest.id.clone()).collect(),
            context: None,
            before: HookOutcome::default(),
            origin: None,
        });
    }

    /// Reads the plugins again and starts the hooks at `point` over a text of a Flow.
    fn run_flow_hooks(
        &mut self,
        point: HookPoint,
        text: String,
        deadline: Instant,
        reply: ReplyTo,
    ) {
        if reply.is_unwanted() {
            return;
        }
        let version = self.flow.hooks.begin();
        let (plugins, grants) = self.load();
        self.stop_revoked(&plugins);
        let hooked = with_flow_hooks(&plugins, &grants);
        self.flow.finish(version, &hooked);
        let input = HookInput {
            text,
            ..HookInput::default()
        };
        self.prompts.push(PromptRun {
            reply,
            run: HookRun::new(point, input, &hooked).until(deadline),
            plugins: hooked.iter().map(|p| p.manifest.id.clone()).collect(),
            context: None,
            before: HookOutcome::default(),
            origin: None,
        });
    }

    /// Sends what the prompt hooks are due and reports the ones that ended.
    fn advance_prompts(&mut self, now: Instant) {
        let mut waiting = Vec::new();
        let mut called = HashSet::new();
        for mut prompt in std::mem::take(&mut self.prompts) {
            called.extend(prompt.plugins.iter().cloned());
            // The Flow was stopped: the plugins that did not start yet never do.
            if prompt.reply.is_unwanted() {
                continue;
            }
            loop {
                let ended = prompt
                    .run
                    .advance(&mut self.supervisor, &self.config_dir, now);
                let Some(mut outcome) = ended else {
                    waiting.push(prompt);
                    break;
                };
                let mut context = std::mem::take(&mut prompt.before.context);
                context.append(&mut outcome.context);
                outcome.context = context;
                outcome.ask = prompt.before.ask.take().or(outcome.ask);
                let mut failures = std::mem::take(&mut prompt.before.failures);
                failures.append(&mut outcome.failures);
                outcome.failures = failures;
                match prompt.context.take().filter(|_| outcome.block.is_none()) {
                    Some(plugins) => {
                        let input = HookInput {
                            text: outcome.text.clone(),
                            origin: prompt.origin.clone(),
                            ..HookInput::default()
                        };
                        prompt.run = HookRun::new(HookPoint::PromptContext, input, &plugins);
                        prompt.before = outcome;
                    }
                    None => {
                        match prompt.reply {
                            ReplyTo::Ui(id) => self.updates.push(Update::Prompt { id, outcome }),
                            // It stopped waiting if this fails.
                            ReplyTo::Agent(reply) | ReplyTo::Flow { reply, .. } => {
                                drop(reply.send(outcome));
                            }
                            ReplyTo::Response(session) => {
                                self.updates.push(Update::Response { session, outcome });
                            }
                        }
                        break;
                    }
                }
            }
        }
        self.prompts = waiting;
        // The runs start processes, which are watched like the others.
        for id in called {
            if let Some(sha) = self.supervisor.started_hash(&id) {
                if !self.stopping.contains(&id) {
                    self.running.insert(id, sha.to_string());
                }
            }
        }
    }

    fn list(&mut self, plugins: &BTreeMap<String, Plugin>) {
        self.collect_items(plugins);
        let commands = self.commands(plugins);
        self.listed = commands.clone();
        self.updates.push(Update::Commands(commands));
    }

    fn collect_items(&mut self, plugins: &BTreeMap<String, Plugin>) {
        self.items = plugins
            .values()
            .filter(|p| !self.supervisor.is_disabled(&p.manifest.id))
            .flat_map(|p| {
                p.manifest
                    .contributes
                    .status_bar
                    .iter()
                    .map(|item| StatusItem {
                        plugin: p.manifest.id.clone(),
                        plugin_name: status_text(&p.manifest.name),
                        item: item.id.clone(),
                        text: status_text(&item.text),
                        command: item
                            .command
                            .clone()
                            .filter(|_| p.manifest.process.is_some()),
                    })
            })
            .collect();
        let items = &self.items;
        self.texts.retain(|(plugin, item), _| {
            items.iter().any(|i| i.plugin == *plugin && i.item == *item)
        });
    }

    fn collect_panels(&mut self, plugins: &BTreeMap<String, Plugin>, grants: &GrantStore) {
        self.panels = plugins
            .iter()
            .filter(|(_, p)| grants.allows(p, Capability::UiSidebar))
            .filter_map(|(id, p)| {
                let contributes = &p.manifest.contributes;
                let panel = Panel {
                    name: clean(&p.manifest.name),
                    declared: contributes.sidebar.clone()?,
                    commands: contributes.commands.iter().map(|c| c.id.clone()).collect(),
                    runnable: p.manifest.process.is_some(),
                };
                Some((id.clone(), panel))
            })
            .collect();
        let panels = &self.panels;
        self.panel_nodes.retain(|id, _| panels.contains_key(id));
        self.panel_sets.retain(|id, _| panels.contains_key(id));
        self.panel_crashed.retain(|id| panels.contains_key(id));
    }

    /// `sidebar.set`: only for an approved sidebar, and never past the size cap.
    fn set_sidebar(&mut self, plugin: &str, params: Option<serde_json::Value>) {
        let Some(params) = params else { return };
        if !self.panels.contains_key(plugin) || self.stopping.contains(plugin) {
            return;
        }
        if serde_json::to_vec(&params).is_ok_and(|json| json.len() <= MAX_SIDEBAR_UPDATE_BYTES) {
            self.panel_sets.insert(plugin.to_string(), params);
        }
    }

    /// Sends the sidebars when they differ from what the UI has, at most once per interval.
    fn publish_sidebars(&mut self, now: Instant) {
        // Only what processes send is throttled: a revocation or a crash shows at once.
        let due = self
            .panels_sent
            .is_none_or(|sent| now.duration_since(sent) >= SIDEBAR_INTERVAL);
        let sets = if due {
            std::mem::take(&mut self.panel_sets)
        } else {
            HashMap::new()
        };
        if !sets.is_empty() {
            self.panels_sent = Some(now);
        }
        for (id, params) in sets {
            let Some(panel) = self.panels.get(&id) else {
                continue;
            };
            let known = |command: &str| panel.commands.iter().any(|c| c == command);
            // An invalid update is dropped whole and the last good one stays.
            if let Ok(nodes) = sidebar::parse_update(params, known) {
                self.panel_nodes.insert(id, nodes);
            }
        }
        // However it was started again, by a command or by a hook, it is no longer crashed.
        let running = &self.running;
        self.panel_crashed.retain(|id| !running.contains_key(id));
        let views: Vec<SidebarView> = self
            .panels
            .iter()
            .map(|(id, panel)| {
                let disabled = self.supervisor.is_disabled(id);
                let nodes = self.panel_nodes.get(id).unwrap_or(&panel.declared.nodes);
                SidebarView {
                    plugin: id.clone(),
                    plugin_name: panel.name.clone(),
                    title: one_line(&panel.declared.title, MAX_SIDEBAR_LABEL),
                    nodes: if disabled {
                        Vec::new()
                    } else {
                        safe_nodes(nodes)
                    },
                    runnable: panel.runnable,
                    notice: if disabled {
                        Some(SidebarNotice::Disabled)
                    } else {
                        self.panel_crashed
                            .contains(id)
                            .then_some(SidebarNotice::Crashed)
                    },
                }
            })
            .collect();
        if views != self.panels_shown {
            self.panels_shown = views.clone();
            self.updates.push(Update::Sidebars(views));
        }
    }

    /// Sends the status items when they differ from what the UI has.
    fn publish_status(&mut self) {
        let items: Vec<StatusItem> = self
            .items
            .iter()
            .filter_map(|item| {
                let key = (item.plugin.clone(), item.item.clone());
                let text = self.texts.get(&key).unwrap_or(&item.text).clone();
                // An empty text hides the item.
                (!text.is_empty()).then(|| StatusItem {
                    text,
                    ..item.clone()
                })
            })
            .collect();
        if items != self.shown {
            self.shown = items.clone();
            self.updates.push(Update::Status(items));
        }
    }

    /// `statusBar.set`: only for an item the plugin declared and was approved for.
    fn set_status(&mut self, plugin: &str, params: Option<serde_json::Value>) {
        let Some(params) = params else { return };
        let (Some(id), Some(text)) = (
            params.get("id").and_then(|v| v.as_str()),
            params.get("text").and_then(|v| v.as_str()),
        ) else {
            return;
        };
        let declared = self
            .items
            .iter()
            .any(|i| i.plugin == plugin && i.item == id);
        if declared && !self.stopping.contains(plugin) {
            self.texts
                .insert((plugin.to_string(), id.to_string()), status_text(text));
        }
    }

    fn commands(&self, plugins: &BTreeMap<String, Plugin>) -> Vec<PluginCommand> {
        let entry = |p: &Plugin, command: String, title: String| PluginCommand {
            plugin: p.manifest.id.clone(),
            plugin_name: clean(&p.manifest.name),
            command,
            title,
        };
        let commands = plugins
            .values()
            .filter(|p| p.manifest.process.is_some())
            .filter(|p| !self.supervisor.is_disabled(&p.manifest.id))
            .flat_map(|p| {
                p.manifest
                    .contributes
                    .commands
                    .iter()
                    .map(move |c| entry(p, c.id.clone(), clean(&c.title)))
            });
        // Tabs need no process. Approval of the plugin covers `ui:tab`.
        let tabs = plugins.values().flat_map(|p| {
            p.manifest.contributes.tabs.iter().map(move |t| {
                let title = trf("Abrir aba: {title}", &[("title", &tab_title(t))]);
                entry(p, format!("tab:{}", t.id), title)
            })
        });
        commands.chain(tabs).collect()
    }

    fn forget_texts(&mut self, id: &str) {
        self.panel_sets.remove(id);
        self.panel_nodes.remove(id);
        self.texts.retain(|(plugin, _), _| plugin != id);
    }

    fn stop(&mut self, id: &str) {
        let (aborted, pending): (Vec<_>, Vec<_>) = std::mem::take(&mut self.pending)
            .into_iter()
            .partition(|p| p.plugin == id);
        self.pending = pending;
        if let Some(first) = aborted.into_iter().next() {
            self.fail(first.name, Failure::Unavailable);
        }
        self.forget_texts(id);
        self.storage_queue.remove(id);
        self.events.remove(id);
        if self.stopping.insert(id.to_string()) {
            self.supervisor.stop(id);
        }
    }

    fn fail(&mut self, name: String, failure: Failure) {
        self.updates.push(Update::Failed { name, failure });
    }

    /// Checks the plugin again, starts it if needed and delivers the command.
    fn run(&mut self, id: &str, command: &str) {
        let (plugins, _) = self.load();
        let plugin = plugins.get(id).filter(|p| {
            p.manifest.process.is_some()
                && p.manifest
                    .contributes
                    .commands
                    .iter()
                    .any(|c| c.id == command)
        });
        let Some(plugin) = plugin else {
            if self.running.contains_key(id) {
                self.stop(id);
            }
            self.fail(id.to_string(), Failure::Unavailable);
            self.list(&plugins);
            return;
        };
        let name = clean(&plugin.manifest.name);
        // A process of older files is replaced before it gets anything.
        if self
            .running
            .get(id)
            .is_some_and(|sha| *sha != plugin.sha256)
        {
            self.stop(id);
        }
        if self.stopping.contains(id) {
            self.queued.push((id.to_string(), command.to_string()));
            return;
        }
        let grants = store::load_grants(&self.config_dir).unwrap_or_default();
        if grants.status(plugin) != GrantStatus::Approved {
            if self.running.contains_key(id) {
                self.stop(id);
            }
            self.fail(name, Failure::Unavailable);
            self.list(&approved(plugins.into_values().collect(), &grants));
            return;
        }
        match self.supervisor.start(plugin, &grants) {
            Ok(()) => {
                self.running.insert(id.to_string(), plugin.sha256.clone());
            }
            Err(StartError::AlreadyRunning) => {}
            Err(StartError::NeedsApproval(_) | StartError::Invalid(_)) => {
                self.fail(name, Failure::Unavailable);
                return;
            }
            Err(error) => {
                self.fail(name, Failure::Error(clean(&error.to_string())));
                return;
            }
        }
        self.next_id += 1;
        let request = Message::Request {
            id: Id::Number(self.next_id),
            method: "command.run".into(),
            params: Some(json!({ "command": command })),
        };
        match self.supervisor.send(id, &request) {
            Ok(()) => self.pending.push(Pending {
                id: self.next_id,
                plugin: id.to_string(),
                name,
                deadline: Instant::now() + self.answer_timeout,
            }),
            Err(error) => self.fail(name, Failure::Error(error.to_string())),
        }
    }

    /// Reads answers and ends of processes, and stops the plugins that took too long.
    #[cfg(test)]
    fn tick(&mut self, now: Instant) {
        let shutdown = AtomicBool::new(false);
        self.tick_with_shutdown(now, &shutdown);
    }

    fn tick_with_shutdown(&mut self, now: Instant, shutdown: &AtomicBool) {
        let mut retry = Vec::new();
        for event in self.supervisor.poll() {
            let mut answered = false;
            for prompt in &mut self.prompts {
                answered |= prompt
                    .run
                    .handle(&self.supervisor, &self.config_dir, &event, now);
            }
            if answered {
                continue;
            }
            let id = event.plugin;
            match event.kind {
                EventKind::Message(Message::Response { id: answer, result }) => {
                    let found = self
                        .pending
                        .iter()
                        .position(|p| p.plugin == id && Id::Number(p.id) == answer);
                    if let Some(at) = found {
                        let pending = self.pending.remove(at);
                        if let Err(error) = result {
                            let text = clean(&error.message).chars().take(200).collect();
                            self.fail(pending.name, Failure::Error(text));
                        }
                    }
                }
                EventKind::Message(Message::Request {
                    id: asked,
                    method,
                    params,
                }) if method.starts_with("storage.") => {
                    let queue = self.storage_queue.entry(id.clone()).or_default();
                    if queue.len() >= MAX_STORAGE_QUEUE {
                        let busy = Message::Response {
                            id: asked,
                            result: Err(RpcError {
                                code: -32603,
                                message: "storage is busy".into(),
                                data: None,
                            }),
                        };
                        let _ = self.supervisor.send(&id, &busy);
                    } else {
                        queue.push_back(StorageCall {
                            id: asked,
                            method,
                            params,
                        });
                    }
                }
                EventKind::Message(Message::Request {
                    id: asked,
                    method,
                    params,
                }) if method == "events.subscribe" || method == "events.unsubscribe" => {
                    self.subscription(&id, asked, &method, params);
                }
                // Storage and events are all a plugin can ask Orbit for.
                EventKind::Message(Message::Request { id: asked, .. }) => {
                    let refusal = Message::Response {
                        id: asked,
                        result: Err(RpcError {
                            code: -32601,
                            message: "method not found".into(),
                            data: None,
                        }),
                    };
                    let _ = self.supervisor.send(&id, &refusal);
                }
                EventKind::Message(Message::Notification { method, params }) => {
                    if method == "statusBar.set" {
                        self.set_status(&id, params);
                    } else if method == "sidebar.set" {
                        self.set_sidebar(&id, params);
                    }
                }
                EventKind::Stopped => {
                    self.forget_texts(&id);
                    self.storage_queue.remove(&id);
                    self.events.remove(&id);
                    self.running.remove(&id);
                    self.stopping.remove(&id);
                    let (ready, waiting) = std::mem::take(&mut self.queued)
                        .into_iter()
                        .partition(|(plugin, _)| *plugin == id);
                    self.queued = waiting;
                    retry.extend::<Vec<_>>(ready);
                }
                EventKind::Crashed { disabled, .. } => {
                    self.forget_texts(&id);
                    if self.panels.contains_key(&id) {
                        self.panel_crashed.insert(id.clone());
                    }
                    self.storage_queue.remove(&id);
                    self.events.remove(&id);
                    self.running.remove(&id);
                    self.stopping.remove(&id);
                    self.queued.retain(|(plugin, _)| *plugin != id);
                    let (failed, pending): (Vec<_>, Vec<_>) = std::mem::take(&mut self.pending)
                        .into_iter()
                        .partition(|p| p.plugin == id);
                    self.pending = pending;
                    if let Some(first) = failed.into_iter().next() {
                        self.fail(first.name, Failure::Crashed);
                    }
                    if disabled {
                        let (plugins, _) = self.load();
                        self.list(&plugins);
                    }
                }
            }
        }
        self.advance_prompts(now);
        self.drain_storage(shutdown);
        self.deliver_events();
        while let Some(at) = self.pending.iter().position(|p| now >= p.deadline) {
            let late = self.pending.remove(at);
            self.pending.retain(|p| p.plugin != late.plugin);
            self.stop(&late.plugin);
            self.fail(late.name, Failure::TimedOut);
        }
        for (id, command) in retry {
            self.run(&id, &command);
        }
        self.publish_status();
        self.publish_sidebars(now);
    }

    /// Answers `events.subscribe` and `events.unsubscribe`.
    fn subscription(
        &mut self,
        plugin: &str,
        request: Id,
        method: &str,
        params: Option<serde_json::Value>,
    ) {
        let subscribe = method == "events.subscribe";
        let names: Option<Vec<EventName>> = match params.as_ref() {
            Some(serde_json::Value::Object(map)) if map.len() == 1 => map
                .get("events")
                .and_then(|list| serde_json::from_value(list.clone()).ok()),
            // Unsubscribing without a list removes everything.
            None | Some(serde_json::Value::Null) if !subscribe => {
                Some(vec![EventName::AgentStatus, EventName::TerminalClosed])
            }
            Some(serde_json::Value::Object(map)) if !subscribe && map.is_empty() => {
                Some(vec![EventName::AgentStatus, EventName::TerminalClosed])
            }
            _ => None,
        };
        let refuse = |code, message: &str| {
            Err(RpcError {
                code,
                message: message.into(),
                data: None,
            })
        };
        let result = if !self
            .supervisor
            .allows(&self.config_dir, plugin, Capability::EventsRead)
        {
            self.events.remove(plugin);
            refuse(-32001, "not allowed")
        } else if let Some(names) = names.filter(|n| !subscribe || !n.is_empty()) {
            let left = if subscribe {
                self.events.subscribe(plugin, &names)
            } else {
                self.events.unsubscribe(plugin, &names)
            };
            Ok(json!({ "events": left }))
        } else {
            refuse(-32602, "invalid params")
        };
        let response = Message::Response {
            id: request,
            result,
        };
        let _ = self.supervisor.send(plugin, &response);
    }

    /// Sends the queued events. A plugin that lost the right to them is unsubscribed.
    fn deliver_events(&mut self) {
        for id in self.events.waiting() {
            if !self
                .supervisor
                .allows(&self.config_dir, &id, Capability::EventsRead)
            {
                self.events.remove(&id);
                continue;
            }
            for _ in 0..EVENTS_PER_TICK {
                let Some(delivery) = self.events.take(&id) else {
                    break;
                };
                if self.supervisor.send(&id, &delivery.message()).is_err() {
                    self.events.put_back(&id, delivery);
                    break;
                }
            }
        }
    }

    /// Serves queued `storage.*` calls round-robin across plugins within [`STORAGE_SLICE`].
    fn drain_storage(&mut self, shutdown: &AtomicBool) {
        let deadline = Instant::now() + STORAGE_SLICE;
        loop {
            if shutdown.load(Ordering::SeqCst) {
                break;
            }
            let plugins: Vec<String> = self
                .storage_queue
                .iter()
                .filter(|(_, q)| !q.is_empty())
                .map(|(id, _)| id.clone())
                .collect();
            if plugins.is_empty() {
                break;
            }
            for id in plugins {
                if shutdown.load(Ordering::SeqCst) {
                    return;
                }
                let Some(call) = self
                    .storage_queue
                    .get_mut(&id)
                    .and_then(VecDeque::pop_front)
                else {
                    continue;
                };
                let _ = self.supervisor.answer_storage(
                    &self.config_dir,
                    &id,
                    call.id,
                    &call.method,
                    call.params,
                );
                if Instant::now() >= deadline {
                    return;
                }
            }
        }
        self.storage_queue.retain(|_, q| !q.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use serde_json::Value;
    use tempfile::TempDir;

    use super::*;

    const ID: &str = "dev.example.a";
    const ORBIT: Version = Version::new(0, 116, 0);
    /// Writes each command to `ran.txt` next to the plugins folder, then answers.
    const RECORD: &str = "
import json, os, sys
for line in sys.stdin:
    m = json.loads(line)
    with open(os.path.join(os.path.dirname(__file__), '..', '..', '..', 'ran.txt'), 'a') as f:
        f.write(m['params']['command'] + '\\n')
    print(json.dumps({'jsonrpc': '2.0', 'id': m['id'], 'result': None}), flush=True)
";

    fn plugin_dir(config: &Path) -> PathBuf {
        config.join("plugins").join(ID).join("1.0.0")
    }

    /// An installed and approved Python plugin with one command, `a.go`.
    fn install(code: &str) -> (TempDir, Worker) {
        install_with(code, &["process:unsandboxed", "commands"])
    }

    fn install_with(code: &str, capabilities: &[&str]) -> (TempDir, Worker) {
        let source = tempfile::tempdir().unwrap();
        let manifest: Value = json!({
            "schemaVersion": 1, "id": ID, "name": "A", "version": "1.0.0",
            "engines": { "orbit": "*", "pluginApi": "1" },
            "process": { "runtime": "python", "entry": "main.py" },
            "capabilities": capabilities,
            "contributes": { "commands": [{ "id": "a.go", "title": "Go" }] },
        });
        fs::write(source.path().join("plugin.json"), manifest.to_string()).unwrap();
        fs::write(source.path().join("main.py"), code).unwrap();
        let config = tempfile::tempdir().unwrap();
        let inspected = orbit_plugins::inspect(source.path(), &ORBIT).unwrap();
        store::install(config.path(), source.path(), &inspected, &ORBIT).unwrap();
        let worker = Worker::new(config.path().to_path_buf(), ORBIT);
        (config, worker)
    }

    fn listed(worker: &mut Worker) -> Vec<PluginCommand> {
        worker.updates.clear();
        worker.refresh();
        match worker.updates.pop() {
            Some(Update::Commands(commands)) => commands,
            other => panic!("{other:?}"),
        }
    }

    /// Ticks until `done`, failing after a generous limit.
    fn wait(worker: &mut Worker, done: impl Fn(&Worker) -> bool) {
        let limit = Instant::now() + Duration::from_secs(20);
        while !done(worker) {
            assert!(Instant::now() < limit, "{:?}", worker.updates);
            std::thread::sleep(Duration::from_millis(5));
            worker.tick(Instant::now());
        }
    }

    fn failure(worker: &Worker) -> Option<Failure> {
        worker.updates.iter().find_map(|u| match u {
            Update::Failed { failure, .. } => Some(failure.clone()),
            _ => None,
        })
    }

    #[test]
    fn an_approved_command_is_listed_and_delivered() {
        let (config, mut worker) = install(RECORD);
        let commands = listed(&mut worker);
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0].plugin_name, "A");
        assert_eq!(commands[0].title, "Go");
        worker.run(ID, "a.go");
        wait(&mut worker, |w| w.pending.is_empty());
        worker.run(ID, "a.go");
        wait(&mut worker, |w| w.pending.is_empty());
        assert_eq!(failure(&worker), None);
        let ran = fs::read_to_string(config.path().join("ran.txt")).unwrap();
        assert_eq!(ran, "a.go\na.go\n");
    }

    #[test]
    fn disabled_and_changed_plugins_are_neither_listed_nor_run() {
        for change in [true, false] {
            let (config, mut worker) = install(RECORD);
            if change {
                fs::write(plugin_dir(config.path()).join("main.py"), "print()").unwrap();
            } else {
                store::disable(config.path(), ID).unwrap();
            }
            worker.run(ID, "a.go");
            assert_eq!(failure(&worker), Some(Failure::Unavailable));
            assert!(worker.is_idle());
            assert!(listed(&mut worker).is_empty());
            assert!(!config.path().join("ran.txt").exists());
        }
    }

    /// Subscribes on `command.run` and writes what it receives to `events.txt`.
    const SUBSCRIBE: &str = "
import json, os, sys
out = os.path.join(os.path.dirname(__file__), '..', '..', '..', 'events.txt')
def send(m):
    print(json.dumps(dict(m, jsonrpc='2.0')), flush=True)
for line in sys.stdin:
    m = json.loads(line)
    if m.get('method') == 'command.run':
        send({'id': 's', 'method': 'events.subscribe', 'params': {'events': ['terminal.closed']}})
        send({'id': m['id'], 'result': None})
    else:
        with open(out, 'a') as f:
            f.write(line)
";

    fn received(config: &Path, worker: &mut Worker, text: &str) -> String {
        let path = config.join("events.txt");
        wait(worker, |_| {
            fs::read_to_string(&path).is_ok_and(|got| got.contains(text))
        });
        fs::read_to_string(path).unwrap()
    }

    fn closed() -> PluginEvent {
        PluginEvent::TerminalClosed {
            terminal: "t1".into(),
        }
    }

    #[test]
    fn a_subscribed_plugin_receives_events_until_it_is_revoked() {
        let (config, mut worker) = install_with(
            SUBSCRIBE,
            &["process:unsandboxed", "commands", "events:read"],
        );
        worker.run(ID, "a.go");
        received(config.path(), &mut worker, "\"result\"");
        worker.events.publish(closed());
        let got = received(config.path(), &mut worker, "events.event");
        assert!(got.contains("\"terminal\":\"t1\""), "{got}");

        store::disable(config.path(), ID).unwrap();
        worker.events.publish(closed());
        worker.tick(Instant::now());
        assert!(!worker.events.has_subscribers());
    }

    #[test]
    fn events_need_the_capability() {
        let (config, mut worker) = install(SUBSCRIBE);
        worker.run(ID, "a.go");
        let got = received(config.path(), &mut worker, "-32001");
        assert!(!got.contains("\"result\""), "{got}");
        assert!(!worker.events.has_subscribers());
    }

    #[test]
    fn unsubscribing_rejects_malformed_params_and_clears_subscriptions() {
        const UNSUB: &str = "
import json, os, sys
out = os.path.join(os.path.dirname(__file__), '..', '..', '..', 'events.txt')
def send(m):
    print(json.dumps(dict(m, jsonrpc='2.0')), flush=True)
for line in sys.stdin:
    m = json.loads(line)
    if m.get('method') == 'command.run':
        send({'id': 's1', 'method': 'events.subscribe', 'params': {'events': ['terminal.closed', 'agent.status']}})
        send({'id': 'b1', 'method': 'events.unsubscribe', 'params': ['bad']})
        send({'id': 'b2', 'method': 'events.unsubscribe', 'params': {'unknown': 1}})
        send({'id': 'u1', 'method': 'events.unsubscribe', 'params': {'events': ['terminal.closed']}})
        send({'id': 'u2', 'method': 'events.unsubscribe', 'params': {}})
        send({'id': m['id'], 'result': None})
    else:
        with open(out, 'a') as f:
            f.write(line)
";
        let (config, mut worker) =
            install_with(UNSUB, &["process:unsandboxed", "commands", "events:read"]);
        worker.run(ID, "a.go");
        let got = received(config.path(), &mut worker, "\"id\":\"u2\"");
        let lines: HashMap<String, Value> = got
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .map(|v| (v["id"].as_str().unwrap().to_string(), v))
            .collect();
        assert_eq!(lines["b1"]["error"]["code"], -32602);
        assert_eq!(lines["b2"]["error"]["code"], -32602);
        assert_eq!(lines["u1"]["result"]["events"], json!(["agent.status"]));
        assert_eq!(lines["u2"]["result"]["events"], json!([]));
        assert!(!worker.events.has_subscribers());
    }

    #[test]
    fn subscriptions_end_when_the_plugin_crashes() {
        const CRASH_AFTER_SUB: &str = "
import json, sys
def send(m):
    print(json.dumps(dict(m, jsonrpc='2.0')), flush=True)
cmd = json.loads(sys.stdin.readline())
send({'id': 's', 'method': 'events.subscribe', 'params': {'events': ['terminal.closed']}})
sys.stdin.readline()
send({'id': cmd['id'], 'result': None})
sys.exit(2)
";
        let (_config, mut worker) = install_with(
            CRASH_AFTER_SUB,
            &["process:unsandboxed", "commands", "events:read"],
        );
        worker.run(ID, "a.go");
        wait(&mut worker, Worker::is_idle);
        assert!(!worker.events.has_subscribers());
    }

    #[test]
    fn a_plugin_not_reading_stdin_never_blocks_publish_or_shutdown() {
        let config = tempfile::tempdir().unwrap();
        let install_plugin = |id: &str, cmd: &str, code: &str, caps: &[&str]| {
            let source = tempfile::tempdir().unwrap();
            let manifest: Value = json!({
                "schemaVersion": 1, "id": id, "name": id, "version": "1.0.0",
                "engines": { "orbit": "*", "pluginApi": "1" },
                "process": { "runtime": "python", "entry": "main.py" },
                "capabilities": caps,
                "contributes": { "commands": [{ "id": cmd, "title": cmd }] },
            });
            fs::write(source.path().join("plugin.json"), manifest.to_string()).unwrap();
            fs::write(source.path().join("main.py"), code).unwrap();
            let inspected = orbit_plugins::inspect(source.path(), &ORBIT).unwrap();
            store::install(config.path(), source.path(), &inspected, &ORBIT).unwrap();
        };

        // Subscribes, signals readiness via subscribed.txt, then stops reading stdin forever.
        let deaf = r#"
import json, os, sys, time
cmd = json.loads(sys.stdin.readline())
print(json.dumps({"jsonrpc": "2.0", "id": "s", "method": "events.subscribe", "params": {"events": ["terminal.closed"]}}), flush=True)
sys.stdin.readline()
print(json.dumps({"jsonrpc": "2.0", "id": cmd["id"], "result": None}), flush=True)
with open(os.path.join(os.path.dirname(__file__), "..", "..", "..", "subscribed.txt"), "w") as f:
    f.write("ok")
while True:
    time.sleep(60)
"#;
        let peer = r#"
import json, os, sys
for line in sys.stdin:
    m = json.loads(line)
    with open(os.path.join(os.path.dirname(__file__), "..", "..", "..", "peer_ok.txt"), "w") as f:
        f.write("ok")
    print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": None}), flush=True)
"#;
        install_plugin(
            "dev.example.deaf",
            "deaf.go",
            deaf,
            &["process:unsandboxed", "commands", "events:read"],
        );
        install_plugin(
            "dev.example.peer",
            "peer.go",
            peer,
            &["process:unsandboxed", "commands"],
        );

        let (host, _updates) = PluginHost::start(config.path().to_path_buf(), ORBIT);
        host.run("dev.example.deaf".into(), "deaf.go".into());
        let sub_file = config.path().join("subscribed.txt");
        let limit = Instant::now() + Duration::from_secs(10);
        while !sub_file.exists() {
            assert!(Instant::now() < limit, "deaf plugin never subscribed");
            std::thread::sleep(Duration::from_millis(10));
        }

        // Flood 2000 events with a long terminal id so stdin pipe + sync_channel + EventHub fill up.
        let started_pub = Instant::now();
        let big_id = "t".repeat(128);
        for i in 0..2000 {
            host.publish(PluginEvent::TerminalClosed {
                terminal: format!("{big_id}-{i}"),
            });
        }
        assert!(
            started_pub.elapsed() < Duration::from_secs(1),
            "publish blocked: {:?}",
            started_pub.elapsed()
        );

        // Peer plugin must still be responsive while deaf plugin is stalled.
        host.run("dev.example.peer".into(), "peer.go".into());
        let peer_file = config.path().join("peer_ok.txt");
        let limit = Instant::now() + Duration::from_secs(5);
        while !peer_file.exists() {
            assert!(
                Instant::now() < limit,
                "peer plugin was blocked by deaf subscriber"
            );
            std::thread::sleep(Duration::from_millis(10));
        }

        let started_drop = Instant::now();
        drop(host);
        assert!(
            started_drop.elapsed() < Duration::from_secs(2),
            "PluginHost::drop took too long with deaf subscriber: {:?}",
            started_drop.elapsed()
        );
    }

    #[test]
    fn disabling_stops_a_running_plugin() {
        let (config, mut worker) = install(RECORD);
        worker.run(ID, "a.go");
        wait(&mut worker, |w| w.pending.is_empty());
        store::disable(config.path(), ID).unwrap();
        assert!(listed(&mut worker).is_empty());
        wait(&mut worker, Worker::is_idle);
    }

    #[test]
    fn a_command_can_use_storage() {
        let (config, mut worker) = install_with(
            "
import json, sys
def out(m): print(json.dumps(m), flush=True)
command = json.loads(sys.stdin.readline())
out({'jsonrpc': '2.0', 'id': 's', 'method': 'storage.set', 'params': {'key': 'k', 'value': 7}})
assert 'error' not in json.loads(sys.stdin.readline())
out({'jsonrpc': '2.0', 'id': command['id'], 'result': None})
sys.stdin.read()
",
            &["process:unsandboxed", "commands", "storage"],
        );
        worker.run(ID, "a.go");
        wait(&mut worker, |w| w.pending.is_empty());
        assert_eq!(failure(&worker), None);
        let stored = orbit_plugins::storage::data_dir(config.path(), ID).join("storage.json");
        assert_eq!(fs::read_to_string(stored).unwrap(), r#"{"k":7}"#);
    }

    #[test]
    fn a_hanging_plugin_times_out() {
        let (_config, mut worker) = install("import time\nwhile True: time.sleep(60)");
        worker.answer_timeout = Duration::from_millis(50);
        worker.run(ID, "a.go");
        wait(&mut worker, |w| failure(w).is_some());
        assert_eq!(failure(&worker), Some(Failure::TimedOut));
        wait(&mut worker, Worker::is_idle);
    }

    #[test]
    fn a_crashing_plugin_is_reported_and_then_hidden() {
        let (_config, mut worker) = install("import sys\nsys.stdin.readline()\nsys.exit(3)");
        for _ in 0..orbit_plugins::supervisor::MAX_CRASHES {
            worker.updates.clear();
            worker.run(ID, "a.go");
            wait(&mut worker, Worker::is_idle);
            assert_eq!(failure(&worker), Some(Failure::Crashed));
        }
        assert!(listed(&mut worker).is_empty());
    }

    #[test]
    fn stopping_a_revoked_plugin_with_a_pending_command_reports_unavailable_not_timeout() {
        let (config, mut worker) = install("import time\nwhile True: time.sleep(60)");
        worker.answer_timeout = Duration::from_millis(50);
        worker.run(ID, "a.go");
        assert_eq!(worker.pending.len(), 1);
        store::disable(config.path(), ID).unwrap();
        assert!(listed(&mut worker).is_empty());
        wait(&mut worker, Worker::is_idle);
        assert!(worker.pending.is_empty());
        assert_eq!(failure(&worker), Some(Failure::Unavailable));
    }

    #[test]
    fn plugin_error_response_is_sanitized_and_bounded() {
        let code = r#"
import json, sys
for line in sys.stdin:
    m = json.loads(line)
    msg = "\u202e\u061c\x1b" + ("x" * 400)
    print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "error": {"code": -1, "message": msg}}), flush=True)
"#;
        let (_config, mut worker) = install(code);
        worker.run(ID, "a.go");
        wait(&mut worker, |w| w.pending.is_empty());
        match failure(&worker) {
            Some(Failure::Error(msg)) => {
                assert_eq!(msg.chars().count(), 200);
                assert!(msg.starts_with("???xxx"), "{msg:?}");
                assert!(!msg.contains('\u{202e}'));
                assert!(!msg.contains('\u{061c}'));
                assert!(!msg.contains('\x1b'));
            }
            other => panic!("{other:?}"),
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn dropping_plugin_host_kills_running_plugin_and_descendants() {
        let code = r#"
import json, os, subprocess, sys
for line in sys.stdin:
    m = json.loads(line)
    child = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(300)"])
    path = os.path.join(os.path.dirname(__file__), "..", "..", "..", "pids.txt")
    with open(path + ".tmp", "w") as f:
        f.write(f"{os.getpid()} {child.pid}\n")
    os.replace(path + ".tmp", path)
    print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": None}), flush=True)
"#;
        let source = tempfile::tempdir().unwrap();
        let manifest: Value = json!({
            "schemaVersion": 1, "id": ID, "name": "A", "version": "1.0.0",
            "engines": { "orbit": "*", "pluginApi": "1" },
            "process": { "runtime": "python", "entry": "main.py" },
            "capabilities": ["process:unsandboxed", "commands"],
            "contributes": { "commands": [{ "id": "a.go", "title": "Go" }] },
        });
        fs::write(source.path().join("plugin.json"), manifest.to_string()).unwrap();
        fs::write(source.path().join("main.py"), code).unwrap();
        let config = tempfile::tempdir().unwrap();
        let inspected = orbit_plugins::inspect(source.path(), &ORBIT).unwrap();
        store::install(config.path(), source.path(), &inspected, &ORBIT).unwrap();

        let (host, _updates) = PluginHost::start(config.path().to_path_buf(), ORBIT);
        host.run(ID.into(), "a.go".into());
        let pids_file = config.path().join("pids.txt");
        let limit = Instant::now() + Duration::from_secs(10);
        while !pids_file.exists() {
            assert!(Instant::now() < limit, "plugin did not write pids.txt");
            std::thread::sleep(Duration::from_millis(10));
        }
        let pids: Vec<u32> = fs::read_to_string(&pids_file)
            .unwrap()
            .split_whitespace()
            .map(|s| s.parse().unwrap())
            .collect();
        assert_eq!(pids.len(), 2);

        drop(host);

        let is_dead = |pid: u32| match fs::read_to_string(format!("/proc/{pid}/stat")) {
            Ok(stat) => stat.rsplit(") ").next().unwrap().starts_with(['Z', 'X']),
            Err(_) => true,
        };
        let limit = Instant::now() + Duration::from_secs(5);
        for pid in pids {
            while !is_dead(pid) {
                assert!(
                    Instant::now() < limit,
                    "pid {pid} survived PluginHost::drop"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }

    #[test]
    fn status_text_is_sanitized_and_capped() {
        let dirty = " a\u{202e}\u{200b}\n\tb\x1b\u{3164}\u{fe0f} ";
        assert_eq!(status_text(dirty), "a b");
        let long = status_text(&"x".repeat(5000));
        assert_eq!(long.chars().count(), MAX_STATUS_TEXT);
        assert!(long.ends_with('…'));
    }

    #[test]
    fn status_items_follow_the_process_and_the_approval() {
        /// Sets a declared and an undeclared item, then answers.
        const STATUS: &str = "
import json, sys
for line in sys.stdin:
    m = json.loads(line)
    for i, t in (('s', 'live'), ('other', 'no')):
        print(json.dumps({'jsonrpc': '2.0', 'method': 'statusBar.set', 'params': {'id': i, 'text': t}}))
    print(json.dumps({'jsonrpc': '2.0', 'id': m['id'], 'result': None}), flush=True)
";
        let source = tempfile::tempdir().unwrap();
        let manifest: Value = json!({
            "schemaVersion": 1, "id": ID, "name": "A", "version": "1.0.0",
            "engines": { "orbit": "*", "pluginApi": "1" },
            "process": { "runtime": "python", "entry": "main.py" },
            "capabilities": ["process:unsandboxed", "commands", "ui:statusbar"],
            "contributes": {
                "commands": [{ "id": "a.go", "title": "Go" }],
                "statusBar": [{ "id": "s", "text": "idle", "command": "a.go" }],
            },
        });
        fs::write(source.path().join("plugin.json"), manifest.to_string()).unwrap();
        fs::write(source.path().join("main.py"), STATUS).unwrap();
        let config = tempfile::tempdir().unwrap();
        let inspected = orbit_plugins::inspect(source.path(), &ORBIT).unwrap();
        store::install(config.path(), source.path(), &inspected, &ORBIT).unwrap();
        let mut worker = Worker::new(config.path().to_path_buf(), ORBIT);
        worker.refresh();
        worker.tick(Instant::now());
        let texts = |w: &Worker| w.shown.iter().map(|i| i.text.clone()).collect::<Vec<_>>();
        assert_eq!(texts(&worker), ["idle"]);
        worker.run(ID, "a.go");
        wait(&mut worker, |w| w.pending.is_empty());
        assert_eq!(texts(&worker), ["live"]);
        store::disable(config.path(), ID).unwrap();
        worker.recheck();
        worker.tick(Instant::now());
        assert!(worker.shown.is_empty());
        wait(&mut worker, Worker::is_idle);
    }

    /// The SDK types come from this schema, so real traffic has to fit it in both directions.
    #[test]
    fn process_messages_match_the_sdk_schema() {
        use crate::sdk_schema::{assert_fits, methods, sample};

        // Everything a plugin may send, built from the schema alone.
        let mut lines = Vec::new();
        for kind in ["HostRequest", "PluginNotification"] {
            for (method, schema) in methods(kind) {
                let params = sample(&schema, |name| {
                    if name == "text" { "live" } else { "s" }.into()
                });
                let mut message = json!({ "jsonrpc": "2.0", "method": method, "params": params });
                if kind == "HostRequest" {
                    message["id"] = json!(method);
                }
                assert_fits(kind, &message);
                lines.push(message.to_string());
            }
        }
        // Subscribed again, as the samples end with `events.unsubscribe`.
        let events = json!({ "events": ["terminal.closed"] });
        let again = json!({ "jsonrpc": "2.0", "id": "again", "method": "events.subscribe", "params": events });
        lines.push(again.to_string());

        let source = tempfile::tempdir().unwrap();
        let manifest = json!({
            "schemaVersion": 1, "id": ID, "name": "A", "version": "1.0.0",
            "engines": { "orbit": "*", "pluginApi": "1" },
            "process": { "runtime": "python", "entry": "main.py" },
            "capabilities": ["process:unsandboxed", "commands", "events:read", "storage",
                             "ui:statusbar", "ui:sidebar"],
            "contributes": {
                "commands": [{ "id": "a.go", "title": "Go" }],
                "statusBar": [{ "id": "s", "text": "idle" }],
                "sidebar": { "title": "T", "nodes": [{ "type": "badge", "text": "idle" }] },
            },
        });
        fs::write(source.path().join("plugin.json"), manifest.to_string()).unwrap();
        fs::write(source.path().join("lines.txt"), lines.join("\n")).unwrap();
        let code = "
import json, os, sys
here = os.path.dirname(__file__)
out = os.path.join(here, '..', '..', '..', 'events.txt')
for line in sys.stdin:
    with open(out, 'a') as f:
        f.write(line)
    m = json.loads(line)
    if m.get('method') == 'command.run':
        print(open(os.path.join(here, 'lines.txt')).read(), flush=True)
        print(json.dumps({'jsonrpc': '2.0', 'id': m['id'], 'result': None}), flush=True)
";
        fs::write(source.path().join("main.py"), code).unwrap();
        let config = tempfile::tempdir().unwrap();
        let inspected = orbit_plugins::inspect(source.path(), &ORBIT).unwrap();
        store::install(config.path(), source.path(), &inspected, &ORBIT).unwrap();
        let mut worker = Worker::new(config.path().to_path_buf(), ORBIT);
        worker.refresh();
        worker.tick(Instant::now());
        worker.run(ID, "a.go");
        received(config.path(), &mut worker, "\"again\"");
        received(config.path(), &mut worker, "\"storage.keys\"");
        wait(&mut worker, |w| {
            w.panel_nodes.get(ID).is_some_and(Vec::is_empty)
        });
        assert_eq!(worker.shown[0].text, "live");
        worker.events.publish(closed());
        let got = received(config.path(), &mut worker, "events.event");

        let mut answers = 0;
        for line in got.lines() {
            let message: Value = serde_json::from_str(line).unwrap();
            let kind = match (message.get("method"), message.get("id")) {
                (Some(_), Some(_)) => "OrbitRequest",
                (Some(_), None) => "OrbitNotification",
                _ => "RpcResponse",
            };
            assert_fits(kind, &message);
            if kind == "RpcResponse" {
                answers += 1;
                assert!(message.get("result").is_some(), "{message}");
                if message["id"].as_str().unwrap().starts_with("events.") {
                    assert_fits("SubscriptionResult", &message["result"]);
                }
            }
        }
        assert_eq!(answers, methods("HostRequest").len() + 1);
    }

    #[test]
    fn a_sidebar_keeps_the_last_valid_update_and_leaves_with_its_approval() {
        let source = tempfile::tempdir().unwrap();
        let manifest = json!({
            "schemaVersion": 1,
            "id": ID,
            "name": "A",
            "version": "1.0.0",
            "engines": { "orbit": ">=0.1.0", "pluginApi": "1" },
            "capabilities": ["ui:sidebar"],
            "contributes": { "sidebar": { "title": "T\u{202e}", "nodes": [
                { "type": "badge", "text": "idle" }
            ] } }
        });
        fs::write(source.path().join("plugin.json"), manifest.to_string()).unwrap();
        let config = tempfile::tempdir().unwrap();
        let inspected = orbit_plugins::inspect(source.path(), &ORBIT).unwrap();
        store::install(config.path(), source.path(), &inspected, &ORBIT).unwrap();
        let mut worker = Worker::new(config.path().to_path_buf(), ORBIT);
        worker.refresh();
        let now = Instant::now();
        worker.publish_sidebars(now);
        assert_eq!(worker.panels_shown[0].title, "T");

        let badge = |text: &str| json!({ "nodes": [{ "type": "badge", "text": text }] });
        let shown = |worker: &Worker| worker.panels_shown[0].nodes.clone();
        let is = |text: &str| {
            vec![Node::Badge {
                text: text.into(),
                tone: Default::default(),
            }]
        };
        worker.set_sidebar(ID, Some(badge("one")));
        worker.set_sidebar(ID, Some(badge("two")));
        worker.publish_sidebars(now);
        assert_eq!(shown(&worker), is("two"));
        // Throttled, then delivered.
        worker.set_sidebar(ID, Some(badge("three")));
        worker.publish_sidebars(now);
        assert_eq!(shown(&worker), is("two"));
        worker.publish_sidebars(now + SIDEBAR_INTERVAL);
        assert_eq!(shown(&worker), is("three"));
        // Invalid and oversized updates are dropped.
        worker.set_sidebar(ID, Some(json!({ "nodes": [{ "type": "image" }] })));
        worker.set_sidebar(ID, Some(badge(&"x".repeat(MAX_SIDEBAR_UPDATE_BYTES))));
        worker.publish_sidebars(now + SIDEBAR_INTERVAL * 2);
        assert_eq!(shown(&worker), is("three"));

        store::disable(config.path(), ID).unwrap();
        worker.recheck();
        worker.publish_sidebars(now + SIDEBAR_INTERVAL * 3);
        assert!(worker.panels_shown.is_empty());
    }

    /// Installs a plugin whose process updates its sidebar on `a.go` and crashes on `a.die`.
    fn install_sidebar() -> (TempDir, Worker) {
        const CODE: &str = "
import json, sys
for line in sys.stdin:
    m = json.loads(line)
    if m['params']['command'] == 'a.die':
        sys.exit(3)
    def show(nodes):
        print(json.dumps({'jsonrpc': '2.0', 'method': 'sidebar.set', 'params': {'nodes': nodes}}))
    show([{'type': 'badge', 'text': 'live'}])
    print(json.dumps({'jsonrpc': '2.0', 'id': m['id'], 'result': None}), flush=True)
";
        let source = tempfile::tempdir().unwrap();
        let manifest = json!({
            "schemaVersion": 1, "id": ID, "name": "A", "version": "1.0.0",
            "engines": { "orbit": "*", "pluginApi": "1" },
            "process": { "runtime": "python", "entry": "main.py" },
            "capabilities": ["process:unsandboxed", "commands", "ui:sidebar"],
            "contributes": {
                "commands": [{ "id": "a.go", "title": "Go" }, { "id": "a.die", "title": "Die" }],
                "sidebar": { "title": "T", "nodes": [{ "type": "badge", "text": "idle" }] },
            },
        });
        fs::write(source.path().join("plugin.json"), manifest.to_string()).unwrap();
        fs::write(source.path().join("main.py"), CODE).unwrap();
        let config = tempfile::tempdir().unwrap();
        let inspected = orbit_plugins::inspect(source.path(), &ORBIT).unwrap();
        store::install(config.path(), source.path(), &inspected, &ORBIT).unwrap();
        let mut worker = Worker::new(config.path().to_path_buf(), ORBIT);
        worker.refresh();
        worker.tick(Instant::now());
        (config, worker)
    }

    fn badges(worker: &Worker) -> Vec<&str> {
        let nodes = worker.panels_shown.iter().flat_map(|panel| &panel.nodes);
        nodes
            .map(|node| match node {
                Node::Badge { text, .. } => text.as_str(),
                other => panic!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn a_crashed_sidebar_goes_back_to_its_content_and_recovers() {
        let (_config, mut worker) = install_sidebar();
        assert_eq!(badges(&worker), ["idle"]);
        assert!(worker.is_idle(), "showing a sidebar starts no process");
        worker.run(ID, "a.go");
        wait(&mut worker, |w| badges(w) == ["live"]);

        worker.run(ID, "a.die");
        wait(&mut worker, Worker::is_idle);
        assert_eq!(badges(&worker), ["idle"]);
        let notice = |w: &Worker| w.panels_shown[0].notice;
        assert_eq!(notice(&worker), Some(SidebarNotice::Crashed));
        assert!(worker.panels_shown[0].runnable);

        worker.run(ID, "a.go");
        wait(&mut worker, |w| badges(w) == ["live"]);
        assert_eq!(notice(&worker), None);
    }

    #[test]
    fn a_restart_that_sends_no_sidebar_still_clears_the_crash_notice() {
        let (_config, mut worker) = install_sidebar();
        worker.run(ID, "a.die");
        wait(&mut worker, Worker::is_idle);
        assert_eq!(worker.panels_shown[0].notice, Some(SidebarNotice::Crashed));
        // Hooks start processes without going through `run`.
        worker.running.insert(ID.into(), String::new());
        worker.publish_sidebars(Instant::now());
        assert_eq!(worker.panels_shown[0].notice, None);
    }

    #[test]
    fn a_sidebar_that_crashes_repeatedly_only_shows_the_notice() {
        let (_config, mut worker) = install_sidebar();
        for crash in 1..=orbit_plugins::supervisor::MAX_CRASHES {
            assert_ne!(worker.panels_shown[0].notice, Some(SidebarNotice::Disabled));
            worker.run(ID, "a.die");
            wait(&mut worker, Worker::is_idle);
            assert_eq!(failure(&worker), Some(Failure::Crashed), "crash {crash}");
            worker.updates.clear();
        }
        let disabled = |w: &Worker| {
            badges(w).is_empty() && w.panels_shown[0].notice == Some(SidebarNotice::Disabled)
        };
        assert!(disabled(&worker));
        // Nothing brings it back: not a command, a late update or another read of the plugins.
        worker.run(ID, "a.go");
        assert!(worker.is_idle());
        let late = json!({ "nodes": [{ "type": "badge", "text": "late" }] });
        worker.set_sidebar(ID, Some(late));
        worker.recheck();
        worker.tick(Instant::now() + SIDEBAR_INTERVAL * 2);
        assert!(disabled(&worker));
    }

    #[test]
    fn a_running_sidebar_leaves_when_revoked_or_tampered_with() {
        for tamper in [false, true] {
            let (config, mut worker) = install_sidebar();
            worker.run(ID, "a.go");
            wait(&mut worker, |w| badges(w) == ["live"]);
            if tamper {
                fs::write(plugin_dir(config.path()).join("main.py"), "print()").unwrap();
            } else {
                store::disable(config.path(), ID).unwrap();
            }
            worker.recheck();
            // Even what it sent before it was killed is ignored.
            let late = json!({ "nodes": [{ "type": "badge", "text": "late" }] });
            worker.set_sidebar(ID, Some(late));
            worker.tick(Instant::now() + SIDEBAR_INTERVAL * 2);
            assert!(worker.panels_shown.is_empty());
            wait(&mut worker, Worker::is_idle);
            assert!(worker.panels_shown.is_empty() && worker.panel_sets.is_empty());
        }
    }

    #[test]
    fn an_update_cannot_run_the_command_of_another_plugin() {
        let (_config, mut worker) = install_sidebar();
        let button = |command: &str| {
            json!({ "nodes": [
                { "type": "tree", "items": [{ "label": "a", "children": [
                    { "label": "b", "command": command }
                ] }] }
            ] })
        };
        let now = Instant::now() + SIDEBAR_INTERVAL;
        worker.set_sidebar(ID, Some(button("other.run")));
        worker.publish_sidebars(now);
        assert_eq!(badges(&worker), ["idle"]);
        worker.set_sidebar(ID, Some(button("a.go")));
        worker.publish_sidebars(now + SIDEBAR_INTERVAL);
        assert!(matches!(
            worker.panels_shown[0].nodes[..],
            [Node::Tree { .. }]
        ));
        // Without an approved sidebar there is nothing to update.
        worker.set_sidebar("dev.other", Some(button("a.go")));
        assert!(worker.panel_sets.is_empty());
    }

    #[test]
    fn sidebar_markdown_is_never_highlighted() {
        for (text, safe) in [
            ("```rust\nlet a;\n```", "```\nlet a;\n```"),
            ("- a\n  > ~~~~ md x\nb", "- a\n  > ~~~~\nb"),
            ("\u{200b}`\u{202e}``js", "```"),
            ("```code``` text", "```code``` text"),
            ("`a` and ``b``\n~~gone~~", "`a` and ``b``\n~~gone~~"),
            ("1.\tx\u{2066}\n\n\u{1b}[31mred", "1. x\n\n[31mred"),
        ] {
            let nodes = safe_nodes(&[Node::Markdown { text: text.into() }]);
            assert_eq!(nodes, [Node::Markdown { text: safe.into() }]);
        }
    }

    #[test]
    fn revoking_or_changing_an_idle_status_plugin_clears_it_on_recheck() {
        for change in [false, true] {
            let source = tempfile::tempdir().unwrap();
            let manifest: Value = json!({
                "schemaVersion": 1, "id": ID, "name": "A", "version": "1.0.0",
                "engines": { "orbit": "*", "pluginApi": "1" },
                "capabilities": ["ui:statusbar"],
                "contributes": {
                    "statusBar": [{ "id": "s", "text": "idle" }],
                },
            });
            fs::write(source.path().join("plugin.json"), manifest.to_string()).unwrap();
            let config = tempfile::tempdir().unwrap();
            let inspected = orbit_plugins::inspect(source.path(), &ORBIT).unwrap();
            store::install(config.path(), source.path(), &inspected, &ORBIT).unwrap();

            let (host, mut updates) = PluginHost::start_with_recheck(
                config.path().to_path_buf(),
                ORBIT,
                Duration::from_millis(50),
            );
            host.refresh();

            let next_status = |updates: &mut UnboundedReceiver<Update>| {
                let limit = Instant::now() + Duration::from_secs(5);
                while Instant::now() < limit {
                    if let Ok(Update::Status(items)) = updates.try_recv() {
                        return Some(items);
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                None
            };

            let shown = next_status(&mut updates).expect("initial status item");
            assert_eq!(shown.len(), 1);
            assert_eq!(shown[0].text, "idle");

            if change {
                fs::write(plugin_dir(config.path()).join("extra.txt"), "tampered").unwrap();
            } else {
                store::disable(config.path(), ID).unwrap();
            }

            let cleared = next_status(&mut updates).expect("status item cleared on recheck");
            assert!(cleared.is_empty());
            drop(host);
        }
    }

    #[test]
    fn storage_flood_does_not_starve_other_plugins_or_shutdown() {
        let config = tempfile::tempdir().unwrap();
        let install_plugin = |id: &str, cmd: &str, code: &str, caps: &[&str]| {
            let source = tempfile::tempdir().unwrap();
            let manifest: Value = json!({
                "schemaVersion": 1, "id": id, "name": id, "version": "1.0.0",
                "engines": { "orbit": "*", "pluginApi": "1" },
                "process": { "runtime": "python", "entry": "main.py" },
                "capabilities": caps,
                "contributes": { "commands": [{ "id": cmd, "title": cmd }] },
            });
            fs::write(source.path().join("plugin.json"), manifest.to_string()).unwrap();
            fs::write(source.path().join("main.py"), code).unwrap();
            let inspected = orbit_plugins::inspect(source.path(), &ORBIT).unwrap();
            store::install(config.path(), source.path(), &inspected, &ORBIT).unwrap();
        };

        // Flooder writes storage.set requests continuously without reading responses.
        let flooder = r#"
import json, sys
m = json.loads(sys.stdin.readline())
print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": None}), flush=True)
payload = "x" * 16384
i = 0
while True:
    i += 1
    print(json.dumps({"jsonrpc": "2.0", "id": i, "method": "storage.set", "params": {"key": f"k{i % 20}", "value": payload}}), flush=True)
"#;
        let responder = r#"
import json, os, sys
for line in sys.stdin:
    m = json.loads(line)
    with open(os.path.join(os.path.dirname(__file__), "..", "..", "..", "ok.txt"), "w") as f:
        f.write("ok")
    print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": None}), flush=True)
"#;
        install_plugin(
            "dev.example.flood",
            "flood.go",
            flooder,
            &["process:unsandboxed", "commands", "storage"],
        );
        install_plugin(
            "dev.example.peer",
            "peer.go",
            responder,
            &["process:unsandboxed", "commands"],
        );

        let (host, _updates) = PluginHost::start(config.path().to_path_buf(), ORBIT);
        host.run("dev.example.flood".into(), "flood.go".into());
        std::thread::sleep(Duration::from_millis(100));
        host.run("dev.example.peer".into(), "peer.go".into());

        let ok_file = config.path().join("ok.txt");
        let limit = Instant::now() + Duration::from_secs(5);
        while !ok_file.exists() {
            assert!(
                Instant::now() < limit,
                "peer plugin was starved by storage flood"
            );
            std::thread::sleep(Duration::from_millis(10));
        }

        let started_drop = Instant::now();
        drop(host);
        assert!(
            started_drop.elapsed() < Duration::from_secs(2),
            "PluginHost::drop took too long under storage flood: {:?}",
            started_drop.elapsed()
        );
    }

    /// Appends " [t]" to a prompt and adds "note" as context; `boom` blocks, `slow` never answers.
    const HOOKS: &str = "
import json, sys
for line in sys.stdin:
    m = json.loads(line)
    p = m['params']
    if 'slow' in p['text']:
        continue
    if 'boom' in p['text']:
        r = {'type': 'block', 'reason': 'no boom'}
    elif p['point'] == 'prompt.transform':
        r = {'type': 'replace_prompt', 'text': p['text'] + ' [t]'}
    else:
        r = {'type': 'add_context', 'text': 'note on ' + p['text']}
    print(json.dumps({'jsonrpc': '2.0', 'id': m['id'], 'result': r}), flush=True)
";

    fn install_hooks(on_failure: &str) -> (TempDir, Worker) {
        let source = tempfile::tempdir().unwrap();
        let manifest: Value = json!({
            "schemaVersion": 1, "id": ID, "name": "A", "version": "1.0.0",
            "engines": { "orbit": "*", "pluginApi": "1" },
            "process": { "runtime": "python", "entry": "main.py" },
            "capabilities": ["process:unsandboxed", "ai:pre_prompt"],
            "hooks": [
                { "point": "prompt.transform", "timeoutMs": 5000, "onFailure": on_failure },
                { "point": "prompt.context", "timeoutMs": 5000 },
            ],
        });
        fs::write(source.path().join("plugin.json"), manifest.to_string()).unwrap();
        fs::write(source.path().join("main.py"), HOOKS).unwrap();
        let config = tempfile::tempdir().unwrap();
        let inspected = orbit_plugins::inspect(source.path(), &ORBIT).unwrap();
        store::install(config.path(), source.path(), &inspected, &ORBIT).unwrap();
        let worker = Worker::new(config.path().to_path_buf(), ORBIT);
        (config, worker)
    }

    fn prepared(worker: &mut Worker, id: u64, text: &str) -> HookOutcome {
        worker.prepare_prompt(id, text.into(), None);
        wait(worker, |w| w.prompts.is_empty());
        let found = worker.updates.iter().find_map(|u| match u {
            Update::Prompt { id: i, outcome } if *i == id => Some(outcome.clone()),
            _ => None,
        });
        found.expect("an outcome")
    }

    #[test]
    fn a_prompt_goes_through_transform_then_context() {
        let (_config, mut worker) = install_hooks("continue");
        worker.refresh();
        assert!(worker.updates.contains(&Update::PromptHooks(true)));
        let out = prepared(&mut worker, 1, "go");
        assert_eq!(out.text, "go [t]");
        assert_eq!(
            out.context,
            [(ID.to_string(), "note on go [t]".to_string())]
        );
        assert!(!worker.is_idle(), "the process is watched");

        let out = prepared(&mut worker, 2, "boom");
        assert_eq!(out.block.unwrap().reason, "no boom");
    }

    #[test]
    fn a_hook_that_does_not_answer_follows_on_failure() {
        for (on_failure, asks) in [("continue", false), ("ask", true)] {
            let (_config, mut worker) = install_hooks(on_failure);
            let out = prepared(&mut worker, 1, "slow");
            assert_eq!(out.text, "slow");
            assert_eq!(out.ask.is_some(), asks);
            assert_eq!(out.failures.len(), 2);
        }
    }

    #[test]
    fn disabled_plugins_have_no_prompt_hooks() {
        let (config, mut worker) = install_hooks("ask");
        worker.refresh();
        store::disable(config.path(), ID).unwrap();
        let out = prepared(&mut worker, 1, "go");
        assert_eq!((out.text.as_str(), out.ask), ("go", None));
        assert!(worker.updates.contains(&Update::PromptHooks(false)));
        assert!(worker.is_idle());
    }

    fn typed(worker: &mut Worker, text: &str, limit: Duration) -> HookOutcome {
        let (reply, answer) = std::sync::mpsc::channel();
        worker.prepare_typed(text.into(), Instant::now() + limit, reply);
        wait(worker, |w| w.prompts.is_empty());
        answer.try_recv().expect("an outcome")
    }

    #[test]
    fn a_typed_prompt_only_gets_context_or_a_block() {
        let (_config, mut worker) = install_hooks("continue");
        let limit = Duration::from_secs(10);
        let out = typed(&mut worker, "go", limit);
        assert_eq!(out.text, "go", "no transform runs");
        assert_eq!(out.context, [(ID.to_string(), "note on go".to_string())]);
        assert_eq!(
            typed(&mut worker, "boom", limit).block.unwrap().reason,
            "no boom"
        );
        assert!(!worker
            .updates
            .iter()
            .any(|u| matches!(u, Update::Prompt { .. })));
    }

    #[test]
    fn a_typed_prompt_does_not_wait_for_the_time_a_manifest_asks_for() {
        let (_config, mut worker) = install_hooks("continue");
        // The manifest asks for 5 s.
        let started = Instant::now();
        let out = typed(&mut worker, "slow", Duration::from_millis(500));
        assert!(started.elapsed() < Duration::from_secs(4));
        assert_eq!(out.failures.len(), 1);
    }

    #[test]
    fn typed_prompts_cost_nothing_without_context_hooks() {
        let (config, _worker) = install(RECORD);
        let (host, _updates) = PluginHost::start(config.path().to_path_buf(), ORBIT);
        host.refresh();
        let deadline = Instant::now() + Duration::from_secs(10);
        assert_eq!(host.typed_prompts().run("go", deadline), None);

        let (config, _worker) = install_hooks("continue");
        let (host, _updates) = PluginHost::start(config.path().to_path_buf(), ORBIT);
        host.refresh();
        let prompts = host.typed_prompts();
        let limit = Instant::now() + Duration::from_secs(10);
        while !prompts.hooks.any.load(Ordering::SeqCst) {
            assert!(Instant::now() < limit);
            std::thread::sleep(Duration::from_millis(5));
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        let out = prompts.run("go", deadline).unwrap();
        assert_eq!(out.context.len(), 1);
        drop(host);
        assert_eq!(prompts.run("go", deadline), None, "the worker is gone");
    }

    /// Notes the text and origin it gets, then asks for a follow-up. `wait` answers after 0.4 s.
    const OBSERVE: &str = "
import json, os, sys, time
for line in sys.stdin:
    m = json.loads(line)
    p = m['params']
    with open(os.path.join(os.path.dirname(__file__), '..', '..', '..', 'seen.txt'), 'a') as f:
        f.write(json.dumps([p['point'], p['text'], p['origin']]) + '\\n')
    if 'wait' in p['text']:
        time.sleep(0.4)
    r = {'type': 'actions', 'items': [{'type': 'queue_prompt', 'text': 'run the tests'}]}
    print(json.dumps({'jsonrpc': '2.0', 'id': m['id'], 'result': r}), flush=True)
";

    fn add_observer(config: &Path, id: &str, capabilities: &[&str]) {
        let source = tempfile::tempdir().unwrap();
        let manifest: Value = json!({
            "schemaVersion": 1, "id": id, "name": "A", "version": "1.0.0",
            "engines": { "orbit": "*", "pluginApi": "1" },
            "process": { "runtime": "python", "entry": "main.py" },
            "capabilities": capabilities,
            "hooks": [{ "point": "response.observe", "timeoutMs": 10_000 }],
        });
        fs::write(source.path().join("plugin.json"), manifest.to_string()).unwrap();
        fs::write(source.path().join("main.py"), OBSERVE).unwrap();
        let inspected = orbit_plugins::inspect(source.path(), &ORBIT).unwrap();
        store::install(config, source.path(), &inspected, &ORBIT).unwrap();
    }

    const OBSERVER: [&str; 3] = ["process:unsandboxed", "ai:post_response", "agents:prompt"];

    fn observed(worker: &mut Worker, text: &str, origin: Option<Origin>) -> HookOutcome {
        let session = SessionId::new_v4();
        worker.observe_response(session, text, origin);
        wait(worker, |w| w.prompts.is_empty());
        match worker.updates.pop() {
            Some(Update::Response {
                session: from,
                outcome,
            }) if from == session => outcome,
            other => panic!("{other:?}"),
        }
    }

    fn seen(config: &Path) -> Vec<Value> {
        let raw = fs::read_to_string(config.join("seen.txt")).unwrap_or_default();
        raw.lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    #[test]
    fn a_response_is_masked_and_a_follow_up_cannot_ask_for_another() {
        let config = tempfile::tempdir().unwrap();
        add_observer(config.path(), ID, &OBSERVER);
        let mut worker = Worker::new(config.path().to_path_buf(), ORBIT);
        let secret = format!("ghp_{}", "a1".repeat(18));
        let out = observed(&mut worker, &format!("Done.\nToken {secret}"), None);
        assert_eq!(out.prompts.len(), 1);
        let origin = out.prompts[0].origin.clone();
        assert_eq!((origin.plugin.as_str(), origin.depth), (ID, 1));

        // The turn that follow-up started.
        let out = observed(&mut worker, "Tests pass", Some(origin));
        assert_eq!((out.prompts, out.failures), (Vec::new(), Vec::new()));
        assert_eq!(
            seen(config.path()),
            [
                json!(["response.observe", "Done.\nToken ••••", null]),
                json!(["response.observe", "Tests pass", {"plugin": ID, "depth": 1}]),
            ]
        );
    }

    #[test]
    fn a_follow_up_needs_agents_prompt() {
        let config = tempfile::tempdir().unwrap();
        add_observer(config.path(), ID, &OBSERVER[..2]);
        let mut worker = Worker::new(config.path().to_path_buf(), ORBIT);
        let out = observed(&mut worker, "Done", None);
        assert!(out.prompts.is_empty());
        assert_eq!(seen(config.path()).len(), 1);
    }

    #[test]
    fn observers_run_at_once() {
        let config = tempfile::tempdir().unwrap();
        for id in ["dev.example.a", "dev.example.b"] {
            add_observer(config.path(), id, &OBSERVER);
        }
        let mut worker = Worker::new(config.path().to_path_buf(), ORBIT);
        worker.observe_response(SessionId::new_v4(), "wait", None);
        // Both have the response before either one answers.
        wait(&mut worker, |_| seen(config.path()).len() == 2);
        assert!(worker.updates.is_empty());
        wait(&mut worker, |w| w.prompts.is_empty());
        let Some(Update::Response { outcome, .. }) = worker.updates.pop() else {
            panic!("no outcome");
        };
        assert_eq!(outcome.prompts.len(), 2);
    }

    #[test]
    fn a_response_goes_nowhere_without_an_approved_observer() {
        // A plugin without the hook, and one that was disabled.
        let (config, _worker) = install(RECORD);
        let mut worker = Worker::new(config.path().to_path_buf(), ORBIT);
        worker.refresh();
        assert!(!worker.response_hooks.load(Ordering::SeqCst));

        let config = tempfile::tempdir().unwrap();
        add_observer(config.path(), ID, &OBSERVER);
        let mut worker = Worker::new(config.path().to_path_buf(), ORBIT);
        worker.refresh();
        assert!(worker.response_hooks.load(Ordering::SeqCst));
        store::disable(config.path(), ID).unwrap();
        worker.updates.clear();
        worker.observe_response(SessionId::new_v4(), "Done", None);
        assert!(worker.prompts.is_empty() && worker.updates.is_empty() && worker.is_idle());
        assert!(!worker.response_hooks.load(Ordering::SeqCst));
    }

    #[test]
    fn observing_a_response_does_not_wait_for_the_plugin() {
        let config = tempfile::tempdir().unwrap();
        add_observer(config.path(), ID, &OBSERVER);
        let (host, mut updates) = PluginHost::start(config.path().to_path_buf(), ORBIT);
        let session = SessionId::new_v4();
        // Not listed yet: nothing is sent to the worker.
        host.observe_response(session, "early".into(), None);
        host.refresh();
        let limit = Instant::now() + Duration::from_secs(20);
        while !host.response_hooks.load(Ordering::SeqCst) {
            assert!(Instant::now() < limit);
            std::thread::sleep(Duration::from_millis(5));
        }
        let started = Instant::now();
        host.observe_response(session, "wait".into(), None);
        assert!(started.elapsed() < Duration::from_millis(200));
        loop {
            assert!(Instant::now() < limit);
            match updates.try_recv() {
                Ok(Update::Response { outcome, .. }) => {
                    assert_eq!(outcome.prompts.len(), 1);
                    break;
                }
                _ => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        assert_eq!(seen(config.path()).len(), 1);
    }

    #[test]
    fn prompt_hooks_are_told_which_plugin_wrote_the_prompt() {
        let (config, _worker) = install_hooks("continue");
        let main = plugin_dir(config.path()).join("main.py");
        assert!(main.exists());
        let source = tempfile::tempdir().unwrap();
        let code = HOOKS
            .replace("p['text'] + ' [t]'", "json.dumps(p['origin'])")
            .replace("'note on ' + p['text']", "json.dumps(p['origin'])");
        let manifest = fs::read_to_string(main.with_file_name("plugin.json")).unwrap();
        let manifest = manifest.replace("1.0.0", "1.0.1");
        fs::write(source.path().join("plugin.json"), manifest).unwrap();
        fs::write(source.path().join("main.py"), code).unwrap();
        let inspected = orbit_plugins::inspect(source.path(), &ORBIT).unwrap();
        store::install(config.path(), source.path(), &inspected, &ORBIT).unwrap();
        let mut worker = Worker::new(config.path().to_path_buf(), ORBIT);
        let origin = Origin {
            plugin: "dev.b".into(),
            depth: 1,
        };
        worker.prepare_prompt(1, "go".into(), Some(origin));
        wait(&mut worker, |w| w.prompts.is_empty());
        let Some(Update::Prompt { outcome, .. }) = worker.updates.pop() else {
            panic!("no outcome");
        };
        let expected = json!({ "plugin": "dev.b", "depth": 1 });
        for text in [&outcome.text, &outcome.context[0].1] {
            assert_eq!(serde_json::from_str::<Value>(text).unwrap(), expected);
        }
    }

    #[test]
    fn masking_a_max_sized_multibyte_response_stays_within_the_utf8_limit() {
        let config = tempfile::tempdir().unwrap();
        add_observer(config.path(), ID, &OBSERVER);
        let mut worker = Worker::new(config.path().to_path_buf(), ORBIT);
        // `password=x` grows from 10 bytes to 21 bytes when masked (`••••` is 12 UTF-8 bytes),
        // pushing a MAX_RESPONSE-sized multibyte string past MAX_HOOK_TEXT.
        let prefix = "password=x ";
        let filler = "é".repeat((MAX_RESPONSE - prefix.len()) / 2);
        let text = format!("{prefix}{filler}");
        assert!(text.len() <= MAX_RESPONSE);
        let _ = observed(&mut worker, &text, None);
        let received = seen(config.path());
        let observed_text = received[0][1].as_str().unwrap();
        assert!(observed_text.starts_with("password=•••• "));
        assert!(observed_text.len() <= MAX_HOOK_TEXT);
        assert!(!observed_text.contains("password=x"));
    }

    #[test]
    fn crashing_observer_with_ask_failure_policy_emits_no_failure_alert() {
        let config = tempfile::tempdir().unwrap();
        let source = tempfile::tempdir().unwrap();
        let manifest: Value = json!({
            "schemaVersion": 1, "id": ID, "name": "A", "version": "1.0.0",
            "engines": { "orbit": "*", "pluginApi": "1" },
            "process": { "runtime": "python", "entry": "main.py" },
            "capabilities": OBSERVER,
            "hooks": [{ "point": "response.observe", "timeoutMs": 10_000, "onFailure": "ask" }],
        });
        fs::write(source.path().join("plugin.json"), manifest.to_string()).unwrap();
        fs::write(source.path().join("main.py"), "raise SystemExit(1)\n").unwrap();
        let inspected = orbit_plugins::inspect(source.path(), &ORBIT).unwrap();
        store::install(config.path(), source.path(), &inspected, &ORBIT).unwrap();

        let mut worker = Worker::new(config.path().to_path_buf(), ORBIT);
        worker.observe_response(SessionId::new_v4(), "Done", None);
        wait(&mut worker, |w| w.prompts.is_empty());
        assert!(
            worker
                .updates
                .iter()
                .all(|u| !matches!(u, Update::Failed { .. })),
            "{:?}",
            worker.updates
        );
        assert!(worker
            .updates
            .iter()
            .any(|u| matches!(u, Update::Response { outcome, .. } if outcome.prompts.is_empty() && !outcome.failures.is_empty())));
    }

    /// Notes each tool it gets. "rm" is blocked, "push" asks, "slow" gets no answer and "crash"
    /// ends the plugin.
    const GUARD: &str = "
import json, os, sys
seen = os.path.join(os.path.dirname(__file__), '..', '..', '..', 'seen.txt')
for line in sys.stdin:
    m = json.loads(line)
    p = m['params']
    with open(seen, 'a') as f:
        f.write(p['point'] + ' ' + p['tool'] + ' ' + p['text'] + '\\n')
    command = json.loads(p['text']).get('command')
    if command == 'slow':
        continue
    if command == 'crash':
        sys.exit(1)
    r = {'type': 'continue'}
    if command == 'rm':
        r = {'type': 'block', 'reason': 'no rm'}
    if command == 'push':
        r = {'type': 'ask_user', 'reason': 'sure?'}
    if command == 'allow':
        r = {'type': 'allow'}
    print(json.dumps({'jsonrpc': '2.0', 'id': m['id'], 'result': r}), flush=True)
";

    fn add_guard(config: &Path, id: &str, code: &str) {
        let source = tempfile::tempdir().unwrap();
        let manifest: Value = json!({
            "schemaVersion": 1, "id": id, "name": "G", "version": "1.0.0",
            "engines": { "orbit": "*", "pluginApi": "1" },
            "process": { "runtime": "python", "entry": "main.py" },
            "capabilities": ["process:unsandboxed", "ai:tool_guard"],
            "hooks": [{ "point": "tool.guard", "timeoutMs": 10_000 }],
        });
        fs::write(source.path().join("plugin.json"), manifest.to_string()).unwrap();
        fs::write(source.path().join("main.py"), code).unwrap();
        let inspected = orbit_plugins::inspect(source.path(), &ORBIT).unwrap();
        store::install(config, source.path(), &inspected, &ORBIT).unwrap();
    }

    fn bash(command: &str) -> ToolUse {
        let body = json!({"hook_event_name": "PreToolUse", "tool_name": "Bash",
                          "tool_input": {"command": command}});
        match orbit_core::agent_hooks::parse(&body) {
            Some(orbit_core::agent_hooks::Signal::ToolUse(tool)) => *tool,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn guards_see_the_tool_and_a_block_beats_a_question() {
        let config = tempfile::tempdir().unwrap();
        add_guard(config.path(), "dev.example.a", GUARD);
        let asks = GUARD.replace("command == 'push'", "command in ('push', 'rm')");
        add_guard(
            config.path(),
            "dev.example.b",
            &asks.replace("command == 'rm'", "False"),
        );
        let (host, _updates) = PluginHost::start(config.path().to_path_buf(), ORBIT);
        let guards = host.tool_guards();
        let run = |command| {
            guards
                .run(&bash(command), Instant::now() + Duration::from_secs(10))
                .unwrap()
        };
        // Nobody asked for the plugins to be read before.
        let out = run("ls");
        assert_eq!((out.block, out.ask), (None, None));
        assert!(host.has_tool_guards());
        let out = run("rm");
        assert_eq!(out.block.unwrap().reason, "no rm");
        assert_eq!(run("push").ask.unwrap().reason, "sure?");
        // There is no such result.
        assert!(run("allow").ask.is_some());
        let seen = fs::read_to_string(config.path().join("seen.txt")).unwrap();
        assert!(
            seen.contains(r#"tool.guard Bash {"command":"ls"}"#),
            "{seen}"
        );
    }

    #[test]
    fn a_guard_that_cannot_answer_makes_the_user_decide() {
        let config = tempfile::tempdir().unwrap();
        add_guard(config.path(), ID, GUARD);
        let (host, _updates) = PluginHost::start(config.path().to_path_buf(), ORBIT);
        let guards = host.tool_guards();
        let run = |command, limit| {
            guards
                .run(&bash(command), Instant::now() + limit)
                .unwrap()
                .ask
                .is_some()
        };
        let long = Duration::from_secs(10);
        assert!(!run("ls", long));
        let started = Instant::now();
        assert!(run("slow", Duration::from_millis(600)));
        assert!(started.elapsed() < Duration::from_secs(5));
        for _ in 0..orbit_plugins::supervisor::MAX_CRASHES {
            assert!(run("crash", long));
        }
        assert!(run("ls", long), "disabled for crashing, not forgotten");
        drop(host);
        assert!(run("ls", long), "the worker is gone");
    }

    #[test]
    fn tools_cost_nothing_without_an_approved_guard() {
        let config = tempfile::tempdir().unwrap();
        add_guard(config.path(), ID, GUARD);
        let (host, _updates) = PluginHost::start(config.path().to_path_buf(), ORBIT);
        let guards = host.tool_guards();
        let deadline = Instant::now() + Duration::from_secs(20);
        assert!(guards.run(&bash("push"), deadline).unwrap().ask.is_some());
        store::disable(config.path(), ID).unwrap();
        let out = guards.run(&bash("push"), deadline).unwrap();
        assert_eq!((out.block, out.ask), (None, None));
        assert_eq!(guards.run(&bash("push"), deadline), None, "not even asked");
        drop(host);
        assert_eq!(guards.run(&bash("push"), deadline), None);
    }

    /// Notes the texts of a Flow in `seen.txt`. The text says what to answer.
    const FLOW: &str = "
import json, os, sys
out = os.path.join(os.path.dirname(__file__), '..', '..', '..', 'seen.txt')
for line in sys.stdin:
    m = json.loads(line)
    p = m['params']
    with open(out, 'a') as f:
        f.write(NAME + ' ' + p['point'] + ' ' + p['text'] + '\\n')
    if 'slow' in p['text']:
        continue
    if 'crash' in p['text']:
        sys.exit(1)
    r = {'type': 'replace_prompt', 'text': p['text'] + ' [' + NAME + ']'}
    if 'boom' in p['text']:
        r = {'type': 'block', 'reason': 'no boom'}
    if 'note' in p['text']:
        r = {'type': 'add_context', 'text': 'from ' + NAME}
    print(json.dumps({'jsonrpc': '2.0', 'id': m['id'], 'result': r}), flush=True)
";

    fn add_flow_plugin(config: &Path, name: &str, on_failure: &str, timeout_ms: u32) {
        let source = tempfile::tempdir().unwrap();
        let hook =
            |point| json!({ "point": point, "timeoutMs": timeout_ms, "onFailure": on_failure });
        let manifest: Value = json!({
            "schemaVersion": 1, "id": format!("dev.example.{name}"), "name": name,
            "version": "1.0.0",
            "engines": { "orbit": "*", "pluginApi": "1" },
            "process": { "runtime": "python", "entry": "main.py" },
            "capabilities": ["process:unsandboxed", "flow:hooks"],
            "hooks": [hook("flow.node.before"), hook("flow.node.after")],
        });
        fs::write(source.path().join("plugin.json"), manifest.to_string()).unwrap();
        let code = format!("NAME = '{name}'\n{FLOW}");
        fs::write(source.path().join("main.py"), code).unwrap();
        let inspected = orbit_plugins::inspect(source.path(), &ORBIT).unwrap();
        store::install(config, source.path(), &inspected, &ORBIT).unwrap();
    }

    fn flow_texts(config: &Path) -> String {
        fs::read_to_string(config.join("seen.txt")).unwrap_or_default()
    }

    #[test]
    fn flow_hooks_run_in_order_and_the_first_block_ends_them() {
        let config = tempfile::tempdir().unwrap();
        add_flow_plugin(config.path(), "b", "continue", 10_000);
        add_flow_plugin(config.path(), "a", "continue", 10_000);
        let (host, _updates) = PluginHost::start(config.path().to_path_buf(), ORBIT);
        let (hooks, go) = (host.flow_hooks(), AtomicBool::new(false));

        // Nobody asked for the plugins to be read before.
        let out = hooks.before("go", &go).unwrap();
        assert_eq!(out.text.as_deref(), Some("go [a] [b]"));
        assert!(host.has_flow_hooks());
        let out = hooks.before("note", &go).unwrap();
        assert_eq!(out.text, None);
        let from = |name: &str| (format!("dev.example.{name}"), format!("from {name}"));
        assert_eq!(out.context, [from("a"), from("b")]);
        let out = hooks.after("sum", &go).unwrap();
        assert_eq!(out.text.as_deref(), Some("sum [a] [b]"));
        // Context means nothing after a step.
        let out = hooks.after("note", &go).unwrap();
        assert_eq!(out, FlowHookReply::default());

        let block = hooks.after("boom", &go).unwrap().block.unwrap();
        assert_eq!(block.plugin, "dev.example.a");
        assert_eq!(block.reason, "no boom");
        assert!(flow_texts(config.path()).ends_with("a flow.node.after boom\n"));
    }

    #[test]
    fn a_flow_hook_that_fails_follows_on_failure() {
        for (on_failure, asks) in [("continue", false), ("ask", true)] {
            let config = tempfile::tempdir().unwrap();
            add_flow_plugin(config.path(), "a", on_failure, 1_500);
            let (host, _updates) = PluginHost::start(config.path().to_path_buf(), ORBIT);
            let (hooks, go) = (host.flow_hooks(), AtomicBool::new(false));
            for text in ["slow", "crash"] {
                for out in [hooks.before(text, &go), hooks.after(text, &go)] {
                    let out = out.unwrap();
                    assert_eq!((out.text, out.block), (None, None));
                    assert_eq!(out.ask.is_some(), asks, "{on_failure} {text}");
                }
            }
            drop(host);
            // The worker is gone.
            let out = hooks.before("go", &go);
            assert_eq!(out.is_some_and(|o| o.ask.is_some()), asks);
        }
    }

    #[test]
    fn stopping_a_flow_does_not_wait_for_a_slow_plugin() {
        let config = tempfile::tempdir().unwrap();
        add_flow_plugin(config.path(), "a", "ask", 10_000);
        add_flow_plugin(config.path(), "b", "ask", 10_000);
        let (host, _updates) = PluginHost::start(config.path().to_path_buf(), ORBIT);
        let (hooks, cancel) = (host.flow_hooks(), AtomicBool::new(false));
        let stopped = std::thread::scope(|scope| {
            let waiting = scope.spawn(|| hooks.before("slow", &cancel));
            let limit = Instant::now() + Duration::from_secs(9);
            while flow_texts(config.path()).is_empty() {
                assert!(Instant::now() < limit, "the plugin was never asked");
                std::thread::sleep(Duration::from_millis(5));
            }
            cancel.store(true, Ordering::SeqCst);
            let stopped = Instant::now();
            assert_eq!(waiting.join().unwrap(), None);
            stopped.elapsed()
        });
        assert!(stopped < Duration::from_secs(1), "{stopped:?}");
        // The worker is free for the next run, and the second plugin never got the old one.
        let out = hooks.after("go", &AtomicBool::new(false)).unwrap();
        assert_eq!(out.text.as_deref(), Some("go [a] [b]"));
        assert!(!flow_texts(config.path()).contains("b flow.node.before"));
    }

    #[test]
    fn flows_cost_nothing_without_an_approved_hook() {
        let config = tempfile::tempdir().unwrap();
        add_flow_plugin(config.path(), "a", "ask", 10_000);
        let (host, _updates) = PluginHost::start(config.path().to_path_buf(), ORBIT);
        let (hooks, go) = (host.flow_hooks(), AtomicBool::new(false));
        assert!(hooks.before("go", &go).unwrap().text.is_some());
        store::disable(config.path(), "dev.example.a").unwrap();
        assert_eq!(hooks.before("go", &go), Some(FlowHookReply::default()));
        assert_eq!(hooks.before("go", &go), None, "not even asked");
        drop(host);
        assert_eq!(hooks.before("go", &go), None);
    }
}
