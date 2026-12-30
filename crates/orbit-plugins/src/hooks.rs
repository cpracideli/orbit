//! AI hooks: the contract and the pipeline that runs one hook point.
//!
//! A [`HookRun`] never waits and owns no thread. Its caller drives it with the
//! supervisor it already polls:
//!
//! 1. [`HookRun::advance`] sends what is due and expires what ran out of time;
//! 2. every [`Event`] from [`Supervisor::poll`] is offered to [`HookRun::handle`];
//! 3. repeat until `advance` returns the [`HookOutcome`].
//!
//! There is no "allow" result: a plugin can only tighten what Orbit does.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::manifest::{Capability, HookPoint, OnFailure, MAX_HOOK_TIMEOUT_MS};
use crate::rpc::{Id, Message};
use crate::scan::Plugin;
use crate::store;
use crate::supervisor::{Event, EventKind, StartError, Supervisor};

/// The JSON-RPC method of a hook request.
pub const HOOK_METHOD: &str = "hook.run";
/// Time one plugin has to answer unless its manifest asks for another.
pub const DEFAULT_PLUGIN_BUDGET: Duration = Duration::from_secs(1);
/// Time a whole run has unless a manifest in it asks for more.
pub const DEFAULT_TOTAL_BUDGET: Duration = Duration::from_secs(2);
/// Largest prompt or text sent or accepted, and largest total added context.
pub const MAX_HOOK_TEXT: usize = 256 * 1024;
/// Largest reason of a block or a question, in bytes.
pub const MAX_REASON: usize = 1024;
/// Most actions one result may carry.
pub const MAX_ACTIONS: usize = 4;
/// Prompts created by plugins stop creating more at this depth.
pub const MAX_PROMPT_DEPTH: u8 = 1;

/// Something a plugin asks Orbit to do after a response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum PluginAction {
    /// Queue a follow-up prompt. Needs `agents:prompt`.
    QueuePrompt { text: String },
}

/// What a plugin answers to a hook.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum HookResult {
    Continue,
    ReplacePrompt { text: String },
    AddContext { text: String },
    Block { reason: String },
    AskUser { reason: String },
    Actions { items: Vec<PluginAction> },
}

impl HookResult {
    /// Whether this variant may answer a hook at `point`.
    pub fn is_valid_at(&self, point: HookPoint) -> bool {
        use HookPoint::*;
        match self {
            Self::Continue => true,
            Self::ReplacePrompt { .. } => {
                matches!(point, PromptTransform | FlowNodeBefore | FlowNodeAfter)
            }
            Self::AddContext { .. } => {
                matches!(point, PromptTransform | PromptContext | FlowNodeBefore)
            }
            Self::Block { .. } => point != ResponseObserve,
            Self::AskUser { .. } => point == ToolGuard,
            Self::Actions { .. } => point == ResponseObserve,
        }
    }

    fn is_within_limits(&self) -> bool {
        match self {
            Self::Continue => true,
            Self::ReplacePrompt { text } | Self::AddContext { text } => text.len() <= MAX_HOOK_TEXT,
            Self::Block { reason } | Self::AskUser { reason } => reason.len() <= MAX_REASON,
            Self::Actions { items } => {
                items.len() <= MAX_ACTIONS
                    && items
                        .iter()
                        .all(|PluginAction::QueuePrompt { text }| text.len() <= MAX_HOOK_TEXT)
            }
        }
    }
}

/// Which plugin created a prompt, and how many plugin prompts led to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin {
    pub plugin: String,
    pub depth: u8,
}

/// What the hooks are asked about.
///
/// Observers are meant to receive masked text; masking is up to the caller.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HookInput {
    /// The prompt, the response, the node summary or the tool arguments.
    pub text: String,
    /// The tool name, for [`HookPoint::ToolGuard`].
    pub tool: Option<String>,
    /// Set when a plugin created this prompt, or the turn it started.
    pub origin: Option<Origin>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reason {
    pub plugin: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    Timeout,
    /// The process could not be started, reached, or it ended.
    Unavailable,
    /// An error, an unknown result, one not valid here or one too large.
    Invalid,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookFailure {
    pub plugin: String,
    pub failure: Failure,
}

/// A prompt a plugin asked to queue. Submit it with this `origin`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedPrompt {
    pub origin: Origin,
    pub text: String,
}

/// The merged result of a run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HookOutcome {
    /// The input text, after any replacements.
    pub text: String,
    /// Added context, as `(plugin id, text)` in the order it was added.
    pub context: Vec<(String, String)>,
    /// The text or tool call must not go on. Wins over `ask`.
    pub block: Option<Reason>,
    /// The user has to decide.
    pub ask: Option<Reason>,
    pub prompts: Vec<QueuedPrompt>,
    pub failures: Vec<HookFailure>,
}

struct Participant {
    plugin: Plugin,
    budget: Duration,
    on_failure: OnFailure,
}

struct Pending {
    who: Participant,
    request: Id,
    deadline: Instant,
}

static NEXT_REQUEST: AtomicU64 = AtomicU64::new(1);

/// One hook point being run over the installed plugins.
pub struct HookRun {
    point: HookPoint,
    input: HookInput,
    queued: VecDeque<Participant>,
    pending: Vec<Pending>,
    total: Duration,
    /// The caller cannot wait longer than this, whatever the manifests ask for.
    limit: Option<Instant>,
    deadline: Option<Instant>,
    outcome: HookOutcome,
    finished: bool,
}

impl HookRun {
    /// Prepares a run. `plugins` is the current scan, in the order the user
    /// chose; those without a hook at `point` are left out. Does no I/O.
    pub fn new(point: HookPoint, input: HookInput, plugins: &[Plugin]) -> Self {
        let mut total = DEFAULT_TOTAL_BUDGET;
        let queued = plugins
            .iter()
            .filter_map(|plugin| {
                let hook = plugin.manifest.hooks.iter().find(|h| h.point == point)?;
                let budget = hook.timeout_ms.map_or(DEFAULT_PLUGIN_BUDGET, |ms| {
                    Duration::from_millis(ms.min(MAX_HOOK_TIMEOUT_MS))
                });
                total = total.max(budget);
                let on_failure = if point == HookPoint::ToolGuard {
                    OnFailure::Ask
                } else {
                    hook.on_failure.unwrap_or(OnFailure::Continue)
                };
                Some(Participant {
                    plugin: plugin.clone(),
                    budget,
                    on_failure,
                })
            })
            .collect();
        Self {
            outcome: HookOutcome {
                text: input.text.clone(),
                ..HookOutcome::default()
            },
            point,
            input,
            queued,
            pending: Vec::new(),
            total,
            limit: None,
            deadline: None,
            finished: false,
        }
    }

    /// Ends the run at `limit` even if a manifest asked for more time.
    pub fn until(mut self, limit: Instant) -> Self {
        self.limit = Some(limit);
        self
    }

    /// Observers and guards run at once; everything else runs one by one.
    fn is_parallel(&self) -> bool {
        matches!(
            self.point,
            HookPoint::ResponseObserve | HookPoint::ToolGuard
        )
    }

    /// Sends what is due and expires what ran out of time, without waiting.
    /// Returns the outcome once, when the run is over.
    ///
    /// Reads files and may start processes, so keep it off the UI thread.
    pub fn advance(
        &mut self,
        supervisor: &mut Supervisor,
        config_dir: &Path,
        now: Instant,
    ) -> Option<HookOutcome> {
        if self.finished {
            return None;
        }
        let total = *self.deadline.get_or_insert_with(|| {
            let end = now + self.total;
            self.limit.map_or(end, |limit| end.min(limit))
        });
        let mut index = 0;
        while index < self.pending.len() {
            if now >= self.pending[index].deadline.min(total) {
                let late = self.pending.remove(index);
                self.fail(&late.who, Failure::Timeout);
            } else {
                index += 1;
            }
        }
        if now >= total {
            self.expire_queued(config_dir);
        }
        while self.outcome.block.is_none() && (self.is_parallel() || self.pending.is_empty()) {
            let Some(who) = self.queued.pop_front() else {
                break;
            };
            self.send(supervisor, config_dir, who, now);
        }
        if self.outcome.block.is_none() && (!self.pending.is_empty() || !self.queued.is_empty()) {
            return None;
        }
        self.finished = true;
        self.pending.clear();
        self.queued.clear();
        Some(std::mem::take(&mut self.outcome))
    }

    /// Takes the answer to one of this run's requests. Returns whether the
    /// event was that answer; other events stay the caller's to handle.
    pub fn handle(
        &mut self,
        supervisor: &Supervisor,
        config_dir: &Path,
        event: &Event,
        now: Instant,
    ) -> bool {
        let Some(index) = self
            .pending
            .iter()
            .position(|p| p.who.plugin.manifest.id == event.plugin)
        else {
            return false;
        };
        let response = match &event.kind {
            EventKind::Message(Message::Response { id, result })
                if *id == self.pending[index].request =>
            {
                Some(result)
            }
            EventKind::Crashed { .. } | EventKind::Stopped => None,
            EventKind::Message(_) => return false,
        };
        let pending = self.pending.remove(index);
        let limit = self
            .deadline
            .map_or(pending.deadline, |total| pending.deadline.min(total));
        match response {
            None => self.fail(&pending.who, Failure::Unavailable),
            Some(_) if now >= limit => self.fail(&pending.who, Failure::Timeout),
            Some(result) => {
                let id = &pending.who.plugin.manifest.id;
                // Revoked while it was answering: the answer is dropped.
                if supervisor.allows(config_dir, id, self.point.capability()) {
                    let parsed = result
                        .as_ref()
                        .ok()
                        .and_then(|value| HookResult::deserialize(value).ok())
                        .filter(|r| r.is_valid_at(self.point) && r.is_within_limits());
                    let applied = parsed.is_some_and(|r| self.apply(supervisor, config_dir, id, r));
                    if !applied {
                        self.fail(&pending.who, Failure::Invalid);
                    }
                } else if self.guard_applies(config_dir, &pending.who) {
                    self.fail(&pending.who, Failure::Unavailable);
                }
            }
        }
        response.is_some()
    }

    /// Returns `false` if the result may not be used.
    fn apply(
        &mut self,
        supervisor: &Supervisor,
        config_dir: &Path,
        id: &str,
        result: HookResult,
    ) -> bool {
        let reason = |reason| {
            Some(Reason {
                plugin: id.to_string(),
                reason,
            })
        };
        match result {
            HookResult::Continue => {}
            HookResult::ReplacePrompt { text } => self.outcome.text = text,
            HookResult::AddContext { text } => {
                let used: usize = self.outcome.context.iter().map(|(_, t)| t.len()).sum();
                if used + text.len() > MAX_HOOK_TEXT {
                    return false;
                }
                self.outcome.context.push((id.to_string(), text));
            }
            HookResult::Block { reason: why } => {
                if self.outcome.block.is_none() {
                    self.outcome.block = reason(why);
                }
            }
            HookResult::AskUser { reason: why } => {
                if self.outcome.ask.is_none() {
                    self.outcome.ask = reason(why);
                }
            }
            HookResult::Actions { items } => {
                if !supervisor.allows(config_dir, id, Capability::AgentsPrompt) {
                    return items.is_empty();
                }
                let depth = self.input.origin.as_ref().map_or(0, |o| o.depth);
                // Loop protection: dropped, not an error of the plugin.
                if depth >= MAX_PROMPT_DEPTH {
                    return true;
                }
                for PluginAction::QueuePrompt { text } in items {
                    self.outcome.prompts.push(QueuedPrompt {
                        origin: Origin {
                            plugin: id.to_string(),
                            depth: depth + 1,
                        },
                        text,
                    });
                }
            }
        }
        true
    }

    /// Whether `who` is a guard the user still approves. One whose process cannot be used, because
    /// it is being stopped or replaced, must not go silent.
    fn guard_applies(&self, config_dir: &Path, who: &Participant) -> bool {
        self.point == HookPoint::ToolGuard
            && store::load_grants(config_dir)
                .is_ok_and(|grants| grants.allows(&who.plugin, self.point.capability()))
    }

    fn fail(&mut self, who: &Participant, failure: Failure) {
        let plugin = who.plugin.manifest.id.clone();
        if who.on_failure == OnFailure::Ask && self.outcome.ask.is_none() {
            self.outcome.ask = Some(Reason {
                plugin: plugin.clone(),
                reason: "the plugin hook did not give a usable answer".into(),
            });
        }
        self.outcome.failures.push(HookFailure { plugin, failure });
    }

    /// Out of total time: approved plugins never reached count as timed out.
    fn expire_queued(&mut self, config_dir: &Path) {
        if self.queued.is_empty() {
            return;
        }
        let grants = store::load_grants(config_dir).unwrap_or_default();
        let capability = self.point.capability();
        for who in std::mem::take(&mut self.queued) {
            if grants.allows(&who.plugin, capability) {
                self.fail(&who, Failure::Timeout);
            }
        }
    }

    /// Starts the plugin if needed and sends it the request. A plugin that is
    /// not approved, changed or in Safe Mode is skipped without a trace.
    fn send(
        &mut self,
        supervisor: &mut Supervisor,
        config_dir: &Path,
        who: Participant,
        now: Instant,
    ) {
        let id = who.plugin.manifest.id.clone();
        let capability = self.point.capability();
        if !supervisor.is_running(&id) {
            let Ok(grants) = store::load_grants(config_dir) else {
                return;
            };
            if !grants.allows(&who.plugin, capability) {
                return;
            }
            // `start` reads the folder again and checks the hash.
            match supervisor.start(&who.plugin, &grants) {
                Ok(()) => {}
                // A guard that keeps crashing must not go silent.
                Err(StartError::Disabled | StartError::Spawn(_)) => {
                    return self.fail(&who, Failure::Unavailable);
                }
                Err(_) => return,
            }
        }
        if supervisor.started_hash(&id) != Some(who.plugin.sha256.as_str())
            || !supervisor.allows(config_dir, &id, capability)
        {
            if self.guard_applies(config_dir, &who) {
                self.fail(&who, Failure::Unavailable);
            }
            return;
        }
        if self.input.text.len() > MAX_HOOK_TEXT || self.outcome.text.len() > MAX_HOOK_TEXT {
            return self.fail(&who, Failure::Invalid);
        }
        let request = Id::Text(format!(
            "hook-{}",
            NEXT_REQUEST.fetch_add(1, Ordering::Relaxed)
        ));
        let message = Message::Request {
            id: request.clone(),
            method: HOOK_METHOD.into(),
            params: Some(json!({
                "point": self.point,
                "text": self.outcome.text,
                "tool": self.input.tool,
                "origin": self.input.origin,
            })),
        };
        match supervisor.send(&id, &message) {
            Ok(()) => self.pending.push(Pending {
                deadline: now + who.budget,
                who,
                request,
            }),
            Err(_) => self.fail(&who, Failure::Unavailable),
        }
    }
}

#[cfg(test)]
mod tests;
