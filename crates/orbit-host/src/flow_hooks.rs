//! What plugins may do to a Flow run, without knowing about plugins.
//!
//! The owner of a run can put a [`FlowHooks`] in its
//! [`RunnerConfig`](crate::flow_runner::RunnerConfig). The worker threads of the runner call it
//! before an agent starts and after a step ends. The replies are applied here, so what a hook can
//! change does not depend on who implements it: the prompt, the summary of a step, and whether the
//! run goes on. Commits, files and exit codes are never passed to it.

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};

use orbit_core::NodeOutcome;

use crate::flow_text::{tr, trf};

/// Largest prompt after the hooks: what one command-line argument can hold.
#[cfg(windows)]
pub const MAX_PROMPT: usize = 32_767;
#[cfg(not(windows))]
pub const MAX_PROMPT: usize = 128 * 1024 - 1;

/// Longest reason shown to the person, in characters.
const MAX_REASON_CHARS: usize = 300;

/// Who stopped something, and why.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FlowHookReason {
    pub plugin: String,
    pub reason: String,
}

/// The merged answer of the hooks. The default changes nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FlowHookReply {
    /// The new prompt or summary. `None` keeps the current one.
    pub text: Option<String>,
    /// Context to add after a prompt, as `(plugin id, text)`. Ignored for a summary.
    pub context: Vec<(String, String)>,
    /// The step must not go on. Wins over `ask`.
    pub block: Option<FlowHookReason>,
    /// A hook that must not be skipped gave no usable answer, so a person has to decide.
    pub ask: Option<FlowHookReason>,
}

/// Hooks around the agents of a run. The calls come from worker threads and may wait, but must
/// return soon after `cancel` is set. `None` means that there was nothing to run.
pub trait FlowHooks: Send + Sync {
    /// `prompt` is everything the agent of a step, the planner or the advisor would read.
    fn before(&self, prompt: &str, cancel: &AtomicBool) -> Option<FlowHookReply>;
    /// `summary` is what the steps that depend on a finished one would receive.
    fn after(&self, summary: &str, cancel: &AtomicBool) -> Option<FlowHookReply>;
}

impl fmt::Debug for dyn FlowHooks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FlowHooks")
    }
}

/// Why the hooks did not let the run go on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HookStop {
    Cancelled,
    /// Blocked, or left something that cannot be used.
    Blocked(String),
    /// A person has to look at it.
    Ask(String),
}

impl HookStop {
    /// The text for whoever has no way to ask.
    pub(crate) fn message(self) -> String {
        match self {
            Self::Cancelled => tr("interrupted").to_string(),
            Self::Blocked(message) | Self::Ask(message) => message,
        }
    }
}

/// `text` without control characters other than line breaks and tabs.
fn printable(text: &str) -> String {
    text.replace("\r\n", "\n")
        .chars()
        .filter(|c| matches!(c, '\n' | '\t') || !c.is_control())
        .collect()
}

/// One bounded line for the output of a step.
fn short_reason(text: &str) -> String {
    let text = printable(text);
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(MAX_REASON_CHARS) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line,
    }
}

fn prompt_size(text: &str) -> usize {
    if cfg!(windows) {
        text.encode_utf16().count()
    } else {
        text.len()
    }
}

/// The prompt to send, after the hooks saw it.
pub(crate) fn before(
    hooks: Option<&dyn FlowHooks>,
    prompt: String,
    cancel: &AtomicBool,
) -> Result<String, HookStop> {
    let Some(hooks) = hooks else {
        return Ok(prompt);
    };
    let reply = hooks.before(&prompt, cancel);
    if cancel.load(Ordering::SeqCst) {
        return Err(HookStop::Cancelled);
    }
    let Some(reply) = reply else {
        return Ok(prompt);
    };
    if let Some(block) = &reply.block {
        return Err(HookStop::Blocked(trf(
            "{plugin} blocked the prompt: {reason}",
            &[
                ("plugin", &block.plugin),
                ("reason", &short_reason(&block.reason)),
            ],
        )));
    }
    if let Some(ask) = &reply.ask {
        return Err(HookStop::Ask(trf(
            "{plugin} could not check the prompt, so the agent did not start. Run it again to retry.",
            &[("plugin", &ask.plugin)],
        )));
    }
    let mut changed = reply.text.as_deref().map(printable);
    for (plugin, text) in &reply.context {
        let text = printable(text);
        if !text.trim().is_empty() {
            changed
                .get_or_insert_with(|| prompt.clone())
                .push_str(&format!("\n\n[Context from plugin {plugin}]\n{text}"));
        }
    }
    let Some(changed) = changed else {
        return Ok(prompt);
    };
    if changed.trim().is_empty() {
        return Err(HookStop::Blocked(
            tr("A plugin left the prompt empty.").to_string(),
        ));
    }
    if prompt_size(&changed) > MAX_PROMPT {
        return Err(HookStop::Blocked(
            tr("Plugins made the prompt too long for the agent.").to_string(),
        ));
    }
    Ok(changed)
}

/// Lets the hooks see the summary of a step that ended well. Nothing else of it can change.
pub(crate) fn after(
    hooks: Option<&dyn FlowHooks>,
    outcome: &mut NodeOutcome,
    cancel: &AtomicBool,
) -> Result<(), HookStop> {
    let Some(hooks) = hooks else {
        return Ok(());
    };
    let reply = hooks.after(&outcome.summary, cancel);
    if cancel.load(Ordering::SeqCst) {
        return Err(HookStop::Cancelled);
    }
    let Some(reply) = reply else {
        return Ok(());
    };
    if let Some(block) = &reply.block {
        return Err(HookStop::Blocked(trf(
            "{plugin} rejected the result of this step: {reason}",
            &[
                ("plugin", &block.plugin),
                ("reason", &short_reason(&block.reason)),
            ],
        )));
    }
    if let Some(ask) = &reply.ask {
        return Err(HookStop::Ask(trf(
            "{plugin} could not check the result of this step. Run it again to retry.",
            &[("plugin", &ask.plugin)],
        )));
    }
    if let Some(text) = &reply.text {
        outcome.set_summary(text);
    }
    Ok(())
}
