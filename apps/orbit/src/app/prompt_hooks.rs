//! The step of the submission funnel where approved plugins see a prompt.
//!
//! A held prompt waits here while [`crate::plugin_host`] runs its hooks off the interface thread.
//! Prompts of one session leave in the order they came. Until a prompt is written its text is
//! kept, and it goes to the prompt composer when it is cancelled, blocked or has no terminal.
//! With no approved prompt hook nothing is held and the funnel writes at once.

use std::collections::{HashSet, VecDeque};

use iced::widget::column;
use orbit_api::hooks::{OnPrompt, PromptReply};
use orbit_core::agent_hooks::PROMPT_PLUGIN_BUDGET;
use orbit_core::prompt_ledger::PromptLedger;
use orbit_core::semantic_context::Prepared;
use orbit_plugins::hooks::{HookOutcome, Origin};

use super::response_hooks::TurnOrigins;
use super::submit::{AgentPrompt, PromptSource};
use super::tool_guards::ToolChecks;
use super::*;
use crate::plugin_host::{PluginHost, TypedPrompts};

/// Largest first prompt of a new agent, after plugins: what one command-line argument can hold.
#[cfg(windows)]
const MAX_LAUNCH_PROMPT: usize = 32_767;
#[cfg(not(windows))]
const MAX_LAUNCH_PROMPT: usize = 128 * 1024 - 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Msg {
    /// Send what is held now: the text as written, or what the question offers.
    Send(SessionId, u64),
    Cancel(SessionId, u64),
}

/// A prompt that outlives the call that submitted it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum HeldPrompt {
    Plain(String),
    Prepared(Prepared),
}

impl HeldPrompt {
    /// Everything the agent would read.
    fn message(&self) -> &str {
        match self {
            Self::Plain(text) => text,
            Self::Prepared(prepared) => &prepared.message,
        }
    }

    /// What the user wrote, without the semantic context.
    fn written(&self) -> &str {
        match self {
            Self::Plain(text) => text,
            Self::Prepared(prepared) => prepared.parts().0.trim_end(),
        }
    }

    fn as_prompt(&self) -> AgentPrompt<'_> {
        match self {
            Self::Plain(text) => AgentPrompt::Plain(text),
            Self::Prepared(prepared) => AgentPrompt::Prepared(prepared),
        }
    }

    /// The prompt with what the plugins changed. The semantic context stays a separate paste
    /// unless a plugin rewrote it or added a tag that would move the split.
    fn with(&self, outcome: &HookOutcome) -> Self {
        let mut message = if outcome.text == self.message() {
            outcome.text.clone()
        } else {
            printable(&outcome.text)
        };
        let block_start = match self {
            Self::Plain(_) => None,
            Self::Prepared(prepared) => {
                let block = prepared.parts().1;
                (!block.is_empty() && message.ends_with(block)).then(|| message.len() - block.len())
            }
        };
        message.push_str(&plugin_context(outcome));
        match (self, block_start) {
            (Self::Prepared(prepared), Some(start)) => {
                let next = Prepared {
                    message,
                    report: prepared.report.clone(),
                };
                if next.parts().0.len() == start {
                    Self::Prepared(next)
                } else {
                    Self::Plain(next.message)
                }
            }
            _ => Self::Plain(message),
        }
    }
}

/// Text of a plugin without the controls that could end a paste or act as keys.
pub(super) fn printable(text: &str) -> String {
    text.replace("\r\n", "\n")
        .chars()
        .filter(|c| matches!(c, '\n' | '\t') || !c.is_control())
        .collect()
}

fn launch_size(text: &str) -> usize {
    if cfg!(windows) {
        text.encode_utf16().count()
    } else {
        text.len()
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Stage {
    /// Behind another prompt of the session.
    Waiting,
    /// The plugins have it.
    Running,
    /// Only the user can let it go on.
    Asking {
        why: String,
        action: &'static str,
        prompt: HeldPrompt,
    },
    /// Written, except for the semantic context that follows a moment later.
    Context,
}

#[derive(Debug)]
struct Held {
    id: u64,
    source: PromptSource,
    prompt: HeldPrompt,
    /// The terminal already had a draft when the prompt was submitted.
    had_draft: bool,
    /// The plugins got it, even if the user did not wait for them.
    offered: bool,
    /// The plugin that asked for this prompt.
    origin: Option<Origin>,
    stage: Stage,
}

/// What the thread of the agent hooks needs for a prompt that Claude Code reports.
#[derive(Default)]
struct Typed {
    /// Tabs of Claude Code with hooks. The other agents only notify.
    claude: HashSet<SessionId>,
    /// Written by Orbit after the plugins got them.
    ledger: PromptLedger,
    /// `None` in Safe Mode and without a plugins folder.
    plugins: Option<TypedPrompts>,
}

type SharedTyped = Arc<Mutex<Typed>>;

fn lock(typed: &SharedTyped) -> std::sync::MutexGuard<'_, Typed> {
    typed.lock().unwrap_or_else(|e| e.into_inner())
}

/// Runs the plugins over a prompt typed in Claude Code, unless they already saw it.
fn typed_prompt(
    typed: &SharedTyped,
    session: SessionId,
    text: &str,
    received: Instant,
) -> PromptReply {
    let plugins = {
        let mut typed = lock(typed);
        if !typed.claude.contains(&session)
            || text.trim().is_empty()
            || typed.ledger.take(session, text, Instant::now())
        {
            return PromptReply::Pass;
        }
        typed.plugins.clone()
    };
    let outcome = plugins.and_then(|p| p.run(text, received + PROMPT_PLUGIN_BUDGET));
    let Some(outcome) = outcome else {
        return PromptReply::Pass;
    };
    if let Some(block) = &outcome.block {
        let reason = truncate_single_line(&printable(&block.reason), 160);
        return PromptReply::Block(format!("{} blocked the prompt: {reason}", block.plugin));
    }
    if let Some(ask) = &outcome.ask {
        // There is nobody to ask here: sending it again is the answer.
        let mut typed = lock(typed);
        if typed.claude.contains(&session) {
            typed.ledger.record(session, text, Instant::now());
        }
        return PromptReply::Block(format!(
            "{} could not check this prompt. Send it again to send it anyway.",
            ask.plugin
        ));
    }
    let context = plugin_context(&outcome);
    if context.is_empty() {
        PromptReply::Pass
    } else {
        PromptReply::Context(context.trim_start().to_string())
    }
}

/// What the plugins added, with the name of each one, ready to go after a prompt.
fn plugin_context(outcome: &HookOutcome) -> String {
    outcome
        .context
        .iter()
        .map(|(plugin, text)| (plugin, printable(text)))
        .filter(|(_, text)| !text.trim().is_empty())
        .map(|(plugin, text)| format!("\n\n[Context from plugin {plugin}]\n{text}"))
        .collect()
}

#[derive(Default)]
pub(super) struct PromptHooks {
    /// An approved plugin has a prompt hook.
    active: bool,
    next_id: u64,
    held: HashMap<SessionId, VecDeque<Held>>,
    typed: SharedTyped,
    /// Which plugin started the turn of each tab.
    pub(super) origins: TurnOrigins,
    pub(super) tools: ToolChecks,
}

impl PromptHooks {
    pub(super) fn set_active(&mut self, active: bool) {
        self.active = active;
    }

    /// The step of the agent hooks that runs the plugins over typed prompts.
    pub(super) fn on_prompt(&self) -> OnPrompt {
        let typed = Arc::clone(&self.typed);
        Arc::new(move |session, text, received| typed_prompt(&typed, session, text, received))
    }

    /// Claude Code opens in `session` and reports its prompts and tools.
    pub(super) fn follow_claude(&self, session: SessionId) {
        self.tools.follow_claude(session);
        lock(&self.typed).claude.insert(session);
    }

    pub(super) fn use_plugins(&self, host: &PluginHost) {
        self.tools.use_plugins(host);
        lock(&self.typed).plugins = Some(host.typed_prompts());
    }

    /// The plugin worker is gone: nothing runs any hook until [`Self::use_plugins`].
    pub(super) fn drop_plugins(&mut self) {
        self.active = false;
        self.tools.drop_plugins();
        lock(&self.typed).plugins = None;
    }

    /// Prompts of `session` have to go through here.
    pub(super) fn takes(&self, session: SessionId) -> bool {
        self.active || self.holds(session)
    }

    /// A prompt of `session` is still on its way.
    pub(super) fn holds(&self, session: SessionId) -> bool {
        self.held.contains_key(&session)
    }

    pub(super) fn forget(&mut self, session: SessionId) -> Option<u64> {
        let mut typed = lock(&self.typed);
        typed.claude.remove(&session);
        typed.ledger.forget(session);
        drop(typed);
        self.origins.forget(session);
        self.tools.forget(session);
        let queue = self.held.remove(&session)?;
        queue
            .front()
            .filter(|held| held.stage == Stage::Running)
            .map(|held| held.id)
    }

    fn front(&self, session: SessionId) -> Option<&Held> {
        self.held.get(&session)?.front()
    }

    fn pop(&mut self, session: SessionId) -> Option<Held> {
        let queue = self.held.get_mut(&session)?;
        let held = queue.pop_front();
        if queue.is_empty() {
            self.held.remove(&session);
        }
        held
    }
}

impl OrbitApp {
    /// Keeps a prompt until its hooks end and the ones before it are written.
    pub(super) fn hold_prompt(
        &mut self,
        session: SessionId,
        prompt: AgentPrompt<'_>,
        source: PromptSource,
    ) -> Task<Message> {
        let prompt = match prompt {
            AgentPrompt::Plain(text) => HeldPrompt::Plain(text.to_string()),
            AgentPrompt::Prepared(prepared) => HeldPrompt::Prepared(prepared.clone()),
        };
        self.composer.hold(session, prompt.written());
        let had_draft = self.terminal_has_draft(session);
        let origin = self.queued_origin(session, source);
        self.prompt_hooks.next_id += 1;
        let id = self.prompt_hooks.next_id;
        let queue = self.prompt_hooks.held.entry(session).or_default();
        queue.push_back(Held {
            id,
            source: if queue.is_empty() {
                source
            } else {
                source.after_waiting()
            },
            prompt,
            had_draft,
            offered: false,
            origin,
            stage: Stage::Waiting,
        });
        self.start_held(session)
    }

    /// Gives the first held prompt to the plugins, unless it is already on its way.
    fn start_held(&mut self, session: SessionId) -> Task<Message> {
        let hooks = &mut self.prompt_hooks;
        let Some(held) = hooks.held.get_mut(&session).and_then(VecDeque::front_mut) else {
            return Task::none();
        };
        if held.stage != Stage::Waiting {
            return Task::none();
        }
        let host = self.plugin_host.as_ref().filter(|_| hooks.active);
        let text = || held.prompt.message().to_string();
        if host.is_some_and(|h| h.prepare_prompt(held.id, text(), held.origin.clone())) {
            held.stage = Stage::Running;
            held.offered = true;
            return Task::none();
        }
        let prompt = held.prompt.clone();
        self.write_held(session, prompt)
    }

    /// Asks about the prompts the plugins had when their worker was dropped: one of them may
    /// have been about to mask something, so none goes out on its own.
    pub(super) fn ask_about_running_prompts(&mut self) -> Task<Message> {
        let running: Vec<_> = self
            .prompt_hooks
            .held
            .iter()
            .filter_map(|(sid, queue)| Some((*sid, queue.front()?)))
            .filter(|(_, held)| held.stage == Stage::Running)
            .map(|(sid, held)| (sid, held.prompt.clone()))
            .collect();
        Task::batch(running.into_iter().map(|(sid, prompt)| {
            let why = "Plugins were stopped before they checked this prompt.".to_string();
            self.ask_held(sid, why, "Send original", prompt)
        }))
    }

    /// The plugins are done with a prompt.
    pub(super) fn prompt_hooks_done(&mut self, id: u64, outcome: HookOutcome) -> Task<Message> {
        // Skipped, cancelled or closed meanwhile.
        let Some((session, held)) = self
            .prompt_hooks
            .held
            .iter()
            .filter_map(|(sid, queue)| Some((*sid, queue.front()?)))
            .find(|(_, held)| held.id == id && held.stage == Stage::Running)
        else {
            return Task::none();
        };
        if let Some(block) = &outcome.block {
            let reason = truncate_single_line(&printable(&block.reason), 160);
            let why = format!("{} blocked the prompt: {reason}", block.plugin);
            return self.drop_held(session, &why);
        }
        let prompt = held.prompt.with(&outcome);
        let changed = prompt != held.prompt;
        if changed && prompt.message().trim().is_empty() {
            return self.drop_held(session, "A plugin left the prompt empty.");
        }
        if changed && held.source.is_launch() && launch_size(prompt.message()) > MAX_LAUNCH_PROMPT {
            let original = held.prompt.clone();
            let why = "Plugins made the prompt too long for a new agent.".to_string();
            return self.ask_held(session, why, "Send original", original);
        }
        if let Some(ask) = &outcome.ask {
            let why = format!("{} could not check this prompt.", ask.plugin);
            return self.ask_held(session, why, "Send anyway", prompt);
        }
        if let Some(failed) = outcome.failures.first() {
            self.block_notice = Some(format!(
                "{} did not answer in time or failed. The prompt went on without it.",
                failed.plugin
            ));
        }
        self.write_held(session, prompt)
    }

    pub(super) fn handle_prompt_hooks(&mut self, msg: Msg) -> Task<Message> {
        let (Msg::Send(session, id) | Msg::Cancel(session, id)) = msg;
        let Some(held) = self.prompt_hooks.front(session).filter(|h| h.id == id) else {
            return Task::none();
        };
        let prompt = match &held.stage {
            Stage::Running => held.prompt.clone(),
            Stage::Asking { prompt, .. } => prompt.clone(),
            Stage::Waiting | Stage::Context => return Task::none(),
        };
        if let Some(host) = &self.plugin_host {
            host.forget_prompt(id);
        }
        match msg {
            Msg::Send(..) => self.write_held(session, prompt),
            Msg::Cancel(..) => self.drop_held(session, "Prompt not sent."),
        }
    }

    fn ask_held(
        &mut self,
        session: SessionId,
        why: String,
        action: &'static str,
        prompt: HeldPrompt,
    ) -> Task<Message> {
        let hooks = &mut self.prompt_hooks;
        if let Some(held) = hooks.held.get_mut(&session).and_then(VecDeque::front_mut) {
            held.stage = Stage::Asking {
                why: why.clone(),
                action,
                prompt,
            };
            // The strip says it in the tab on screen.
            if self.active_session_id() != Some(session) {
                let name = self.session_tab_title(session);
                self.block_notice = Some(format!("{name}: {why}"));
            }
        }
        Task::none()
    }

    /// Writes the first held prompt if its agent can still take it.
    fn write_held(&mut self, session: SessionId, prompt: HeldPrompt) -> Task<Message> {
        let Some(held) = self.prompt_hooks.front(session) else {
            return Task::none();
        };
        let (source, had_draft, offered) = (held.source, held.had_draft, held.offered);
        let origin = held.origin.clone();
        let gone = !self.terminals.contains_key(&session)
            || self
                .agent_trackers
                .get(&session)
                .is_some_and(|t| t.status().is_exited());
        if gone {
            return self.drop_held(session, "The agent is no longer running.");
        }
        // The first prompt of a new agent waits for its screen and its questions by itself.
        if !source.is_launch() {
            self.check_draft(session);
            let why = if self.agent_has_question(session) {
                Some("The agent has an open question. Answer it, then send the prompt.")
            } else if !had_draft && self.terminal_has_draft(session) {
                Some("The agent has text typed and not sent. Send or delete it first.")
            } else {
                None
            };
            if let Some(why) = why {
                return self.ask_held(session, why.to_string(), "Send", prompt);
            }
        }
        if offered {
            // Before the write, so that the report of Claude Code cannot come first.
            let mut typed = lock(&self.prompt_hooks.typed);
            if typed.claude.contains(&session) {
                let now = Instant::now();
                typed.ledger.record(session, prompt.message(), now);
            }
        }
        self.prompt_hooks.origins.written(session, source, origin);
        let two_pastes =
            matches!(prompt, HeldPrompt::Prepared(_)) && self.takes_two_pastes(session);
        let sent = self.write_agent_prompt(session, prompt.as_prompt(), source);
        if two_pastes {
            // The next prompt must not get between the two pastes.
            let hooks = &mut self.prompt_hooks;
            if let Some(held) = hooks.held.get_mut(&session).and_then(VecDeque::front_mut) {
                held.stage = Stage::Context;
            }
            self.composer.release(session);
            if let Some(next) = self
                .prompt_hooks
                .held
                .get(&session)
                .and_then(|queue| queue.get(1))
            {
                self.composer.hold(session, next.prompt.written());
            }
            return sent;
        }
        Task::batch([sent, self.leave_held(session)])
    }

    /// Takes the first held prompt out, unwritten. Its text goes to the prompt composer.
    fn drop_held(&mut self, session: SessionId, why: &str) -> Task<Message> {
        let Some(held) = self.prompt_hooks.front(session) else {
            return Task::none();
        };
        let queued = held.source == PromptSource::Queue;
        let text = held.prompt.written().to_string();
        if queued {
            self.queue.list.interrupt(session);
            self.save_queue();
        }
        let kept = self.terminals.contains_key(&session);
        if kept {
            self.composer.restore(session, &text);
        }
        let name = self.session_tab_title(session);
        self.block_notice = Some(if kept {
            format!("{name}: {why} The text is in the prompt composer.")
        } else {
            why.to_string()
        });
        self.leave_held(session)
    }

    /// The first held prompt is done with: what waited behind it goes on.
    fn leave_held(&mut self, session: SessionId) -> Task<Message> {
        let left = self.prompt_hooks.pop(session);
        self.composer.release(session);
        if let Some(next) = self.prompt_hooks.front(session) {
            self.composer.hold(session, next.prompt.written());
        }
        let waiting = match left.map(|held| held.prompt) {
            // Messages also wait for the one with semantic context.
            Some(HeldPrompt::Prepared(_)) => self.send_waiting(session),
            _ => Task::none(),
        };
        Task::batch([waiting, self.start_held(session)])
    }

    /// Drops any held prompts of a closed session and cancels an in-flight worker run.
    pub(super) fn forget_prompt_hooks(&mut self, session: SessionId) {
        if self.queue.list.forget_plugin_tasks(session) {
            self.save_queue();
        }
        if let Some(id) = self.prompt_hooks.forget(session) {
            if let Some(host) = &self.plugin_host {
                host.forget_prompt(id);
            }
        }
    }

    /// A plugin blocked a prompt typed in the agent. No turn started.
    pub(super) fn typed_prompt_blocked(&mut self, session: SessionId, reason: &str) {
        if let Some(tracker) = self.agent_trackers.get_mut(&session) {
            tracker.on_user_input();
        }
        self.agent_status_changed(session);
        // The terminal of the agent says it in the tab on screen.
        if self.active_session_id() != Some(session) {
            let name = self.session_tab_title(session);
            self.block_notice = Some(format!("{name}: {reason}"));
        }
    }

    /// The semantic context of a held prompt was written.
    pub(super) fn held_context_sent(&mut self, session: SessionId) -> Task<Message> {
        let written = self
            .prompt_hooks
            .front(session)
            .is_some_and(|held| held.stage == Stage::Context);
        if written {
            self.leave_held(session)
        } else {
            Task::none()
        }
    }

    fn agent_has_question(&self, session: SessionId) -> bool {
        self.approvals.pending.first_of(session).is_some()
            || self.session_credential_prompt(session).is_some()
            || self
                .agent_trackers
                .get(&session)
                .is_some_and(|t| t.wait_reason().is_ask())
            || self.agent_asks_choice(session)
    }

    fn terminal_has_draft(&self, session: SessionId) -> bool {
        self.agent_trackers
            .get(&session)
            .is_some_and(|t| t.has_draft())
    }

    /// Puts the strip of a held prompt over the panes of `tab`.
    pub(super) fn with_prompt_strip<'a>(
        &'a self,
        tab: &'a TerminalTab,
        panes: Element<'a, Message>,
    ) -> Element<'a, Message> {
        let Some(strip) = self.view_prompt_strip(tab) else {
            return panes;
        };
        // The composer is at the bottom.
        let side = if self.composer_active() {
            alignment::Vertical::Top
        } else {
            alignment::Vertical::Bottom
        };
        let strip = container(strip)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(alignment::Horizontal::Center)
            .align_y(side)
            .padding([16, 20]);
        stack![panes, strip]
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn view_prompt_strip<'a>(&'a self, tab: &'a TerminalTab) -> Option<Element<'a, Message>> {
        let (panes, focused, _) = tab.terminal_parts()?;
        let tokens = self.active_tokens;
        let (sid, held, title, action, dot) = panes
            .get(focused)
            .into_iter()
            .chain(panes.iter().map(|(_, sid)| sid))
            .find_map(|sid| {
                let held = self.prompt_hooks.front(*sid)?;
                let (title, action, dot) = match &held.stage {
                    Stage::Running => ("Preparing prompt…", "Skip", tokens.accent),
                    Stage::Asking { why, action, .. } => (why.as_str(), *action, tokens.warning),
                    Stage::Waiting | Stage::Context => return None,
                };
                Some((*sid, held, title, action, dot))
            })?;
        let label = |value: String, color| {
            text(value)
                .size(theme::type_scale::META)
                .font(tokens.font_regular())
                .color(color)
        };
        let choice =
            |name: &'static str, style: fn(&Theme, button::Status) -> button::Style, msg| {
                button(
                    text(name)
                        .size(theme::type_scale::META)
                        .font(tokens.font_medium())
                        .wrapping(Wrapping::None),
                )
                .padding([4, 10])
                .style(style)
                .on_press(Message::PromptHooks(msg))
            };
        let written = truncate_single_line(held.prompt.written(), 60);
        let card = row![
            status_dot(dot, 6.0),
            column![
                label(title.to_string(), tokens.text_primary),
                label(written, tokens.text_muted),
            ]
            .spacing(2)
            .width(Length::Fill),
            choice(action, theme::secondary_button, Msg::Send(sid, held.id)),
            choice(
                "Cancel",
                theme::icon_ghost_button,
                Msg::Cancel(sid, held.id)
            ),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        Some(
            container(card)
                .max_width(560.0)
                .padding([10, 14])
                .style(theme::composer_card)
                .into(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbit_plugins::hooks::Reason;

    /// An app with prompt hooks on and one terminal. No worker answers: the tests do.
    fn app() -> (OrbitApp, SessionId, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, _startup) =
            OrbitApp::with_storage(OrbitStorage::new(dir.path().to_path_buf()));
        let (host, _updates) = crate::plugin_host::PluginHost::start(
            dir.path().into(),
            semver::Version::new(0, 118, 0),
        );
        app.plugin_host = Some(host);
        app.prompt_hooks.set_active(true);
        let sid = SessionId::new_v4();
        let term = TerminalSession::new(sid, 80, 24, &app.appearance);
        app.terminals.insert(sid, term);
        (app, sid, dir)
    }

    fn outcome(text: &str) -> HookOutcome {
        HookOutcome {
            text: text.into(),
            ..HookOutcome::default()
        }
    }

    fn front_id(app: &OrbitApp, sid: SessionId) -> u64 {
        app.prompt_hooks.front(sid).unwrap().id
    }

    fn launched(app: &OrbitApp, sid: SessionId) -> Option<String> {
        let (bytes, _) = app.pending_agent_input.get(&sid)?;
        Some(String::from_utf8(bytes.clone()).unwrap())
    }

    #[test]
    fn without_hooks_nothing_is_held() {
        let (mut app, sid, _dir) = app();
        app.prompt_hooks.set_active(false);
        let _ = app.submit_agent_prompt(sid, "go", PromptSource::ApiLaunch);
        assert!(!app.prompt_hooks.holds(sid));
        assert_eq!(launched(&app, sid).unwrap(), "\x1b[200~go\x1b[201~\r");
    }

    #[test]
    fn a_prompt_is_written_as_the_plugins_left_it() {
        let (mut app, sid, _dir) = app();
        let _ = app.submit_agent_prompt(sid, "go", PromptSource::ApiLaunch);
        assert_eq!(launched(&app, sid), None);
        let mut out = outcome("go\x1b[201~ now");
        out.context.push(("dev.a".into(), "note".into()));
        let id = front_id(&app, sid);
        let _ = app.prompt_hooks_done(id, out);
        assert_eq!(
            launched(&app, sid).unwrap(),
            "\x1b[200~go[201~ now\n\n[Context from plugin dev.a]\nnote\x1b[201~\r"
        );
        assert!(!app.prompt_hooks.holds(sid));
    }

    #[test]
    fn skip_sends_the_original_and_ignores_the_late_answer() {
        let (mut app, sid, _dir) = app();
        let _ = app.submit_agent_prompt(sid, "go", PromptSource::ApiLaunch);
        let id = front_id(&app, sid);
        let _ = app.update(Message::PromptHooks(Msg::Send(sid, id)));
        let _ = app.prompt_hooks_done(id, outcome("late"));
        assert_eq!(launched(&app, sid).unwrap(), "\x1b[200~go\x1b[201~\r");
    }

    #[test]
    fn cancel_and_block_keep_the_text_as_a_draft() {
        for block in [false, true] {
            let (mut app, sid, _dir) = app();
            let _ = app.submit_agent_prompt(sid, "go", PromptSource::ApiLaunch);
            let id = front_id(&app, sid);
            if block {
                let mut out = outcome("go");
                out.block = Some(Reason {
                    plugin: "dev.a".into(),
                    reason: "secret".into(),
                });
                let _ = app.prompt_hooks_done(id, out);
                assert!(app.block_notice.as_deref().unwrap().contains("secret"));
            } else {
                let _ = app.update(Message::PromptHooks(Msg::Cancel(sid, id)));
            }
            assert_eq!(launched(&app, sid), None);
            assert_eq!(app.composer.draft(sid), "go");
            assert!(!app.prompt_hooks.holds(sid));
        }
    }

    #[test]
    fn prompts_of_a_session_keep_their_order() {
        let (mut app, sid, _dir) = app();
        for text in ["one", "two"] {
            let _ = app.submit_agent_prompt(sid, text, PromptSource::Composer);
        }
        let first = front_id(&app, sid);
        // The answer to a prompt that is not first cannot come: it was not given to the plugins.
        let _ = app.prompt_hooks_done(first + 1, outcome("two"));
        assert_eq!(front_id(&app, sid), first);
        let _ = app.prompt_hooks_done(first, outcome("one"));
        let next = app.prompt_hooks.front(sid).unwrap();
        assert_eq!((next.id, &next.stage), (first + 1, &Stage::Running));
        assert_eq!(next.source, PromptSource::ComposerPasted);
    }

    #[test]
    fn an_unwritten_prompt_is_on_disk_but_not_shown_as_a_draft() {
        let (mut app, sid, dir) = app();
        app.composer = crate::composer::ComposerState::new().with_drafts_dir(dir.path().into());
        let file = dir.path().join(format!("{sid}.txt"));
        for text in ["one", "two"] {
            let _ = app.submit_agent_prompt(sid, text, PromptSource::ApiLaunch);
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "one");
        app.composer.open(sid);
        assert_eq!(app.composer.draft(sid), "");
        app.composer.close();

        let first = front_id(&app, sid);
        let _ = app.prompt_hooks_done(first, outcome("one"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "two");
        let _ = app.prompt_hooks_done(first + 1, outcome("two"));
        assert!(!file.exists());
    }

    #[test]
    fn a_failed_check_asks_when_the_manifest_says_so() {
        let (mut app, sid, _dir) = app();
        let _ = app.submit_agent_prompt(sid, "go", PromptSource::ApiLaunch);
        let id = front_id(&app, sid);
        let mut out = outcome("masked");
        out.ask = Some(Reason {
            plugin: "dev.a".into(),
            reason: String::new(),
        });
        let _ = app.prompt_hooks_done(id, out);
        assert_eq!(launched(&app, sid), None);
        let _ = app.update(Message::PromptHooks(Msg::Send(sid, id)));
        assert_eq!(launched(&app, sid).unwrap(), "\x1b[200~masked\x1b[201~\r");
    }

    #[test]
    fn plugins_cannot_grow_a_launch_prompt_past_the_limit() {
        let (mut app, sid, _dir) = app();
        let _ = app.submit_agent_prompt(sid, "go", PromptSource::ApiLaunch);
        let id = front_id(&app, sid);
        let _ = app.prompt_hooks_done(id, outcome(&"x".repeat(MAX_LAUNCH_PROMPT + 1)));
        assert_eq!(launched(&app, sid), None);
        let _ = app.update(Message::PromptHooks(Msg::Send(sid, id)));
        assert_eq!(launched(&app, sid).unwrap(), "\x1b[200~go\x1b[201~\r");
    }

    #[test]
    fn a_closed_terminal_or_an_open_question_stops_the_write() {
        let (mut app, sid, _dir) = app();
        let _ = app.submit_agent_prompt(sid, "go", PromptSource::Composer);
        let question = b"Proceed?\r\n\xe2\x9d\xaf 1. Yes\r\n  2. No\r\n";
        let _ = app.terminals.get_mut(&sid).unwrap().feed(question);
        assert!(app.agent_asks_choice(sid));
        let id = front_id(&app, sid);
        let _ = app.prompt_hooks_done(id, outcome("go"));
        let stage = &app.prompt_hooks.front(sid).unwrap().stage;
        assert!(matches!(stage, Stage::Asking { .. }), "{stage:?}");

        app.terminals.remove(&sid);
        let _ = app.update(Message::PromptHooks(Msg::Send(sid, id)));
        assert!(!app.prompt_hooks.holds(sid));
    }

    #[test]
    fn semantic_context_stays_a_separate_paste_unless_rewritten() {
        let block = "<semantic_context>\nfn a();\n</semantic_context>";
        let prepared = Prepared {
            message: format!("fix a\n\n{block}"),
            report: Default::default(),
        };
        let (written, split) = prepared.parts();
        assert_eq!((written, split), ("fix a\n\n", block));
        let held = HeldPrompt::Prepared(prepared.clone());
        assert_eq!(held.with(&outcome(&prepared.message)), held);

        let changed = held.with(&outcome(&format!("fix b\n\n{block}")));
        let HeldPrompt::Prepared(changed) = changed else {
            panic!("{changed:?}");
        };
        assert_eq!(changed.parts(), ("fix b\n\n", block));
        assert_eq!(
            held.with(&outcome("only this")),
            HeldPrompt::Plain("only this".into())
        );

        let mut with_note = outcome(&prepared.message);
        with_note
            .context
            .push(("dev.a".into(), "extra note".into()));
        let HeldPrompt::Prepared(with_note) = held.with(&with_note) else {
            panic!("plugin context should keep the two-paste split");
        };
        assert_eq!(with_note.parts().0, "fix a\n\n");
        assert!(with_note.parts().1.starts_with(block));
        assert!(with_note.parts().1.contains("extra note"));

        let mut with_tag = outcome(&prepared.message);
        with_tag
            .context
            .push(("dev.a".into(), "mentions <semantic_context> tag".into()));
        assert!(matches!(held.with(&with_tag), HeldPrompt::Plain(_)));
    }

    #[test]
    fn two_pastes_keeps_the_next_prompt_on_disk_and_in_order() {
        let (mut app, sid, dir) = app();
        app.composer = crate::composer::ComposerState::new().with_drafts_dir(dir.path().into());
        let file = dir.path().join(format!("{sid}.txt"));
        // Enable bracketed paste mode so Prepared prompts use two pastes.
        let _ = app.terminals.get_mut(&sid).unwrap().feed(b"\x1b[?2004h");
        let block = "<semantic_context>\nfn a();\n</semantic_context>";
        let prepared = Prepared {
            message: format!("first\n\n{block}"),
            report: Default::default(),
        };
        let _ = app.submit_agent_prompt(
            sid,
            AgentPrompt::Prepared(&prepared),
            PromptSource::Composer,
        );
        let _ = app.submit_agent_prompt(sid, "second", PromptSource::Composer);
        let first = front_id(&app, sid);
        let _ = app.prompt_hooks_done(first, outcome(&prepared.message));

        // First prompt waits for its context paste; second prompt stays persisted and held behind it.
        assert_eq!(app.prompt_hooks.front(sid).unwrap().stage, Stage::Context);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "second");

        let _ = app.held_context_sent(sid);
        let next = app.prompt_hooks.front(sid).unwrap();
        assert_eq!((next.id, &next.stage), (first + 1, &Stage::Running));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "second");
    }

    #[test]
    fn skip_with_an_open_question_asks_and_ignores_late_answer() {
        let (mut app, sid, _dir) = app();
        let _ = app.submit_agent_prompt(sid, "go", PromptSource::Composer);
        let question = b"Proceed?\r\n\xe2\x9d\xaf 1. Yes\r\n  2. No\r\n";
        let _ = app.terminals.get_mut(&sid).unwrap().feed(question);
        let id = front_id(&app, sid);
        let _ = app.update(Message::PromptHooks(Msg::Send(sid, id)));
        assert!(matches!(
            app.prompt_hooks.front(sid).unwrap().stage,
            Stage::Asking {
                action: "Send",
                prompt: HeldPrompt::Plain(ref text),
                ..
            } if text == "go"
        ));
        // Late hook outcome must not overwrite the skipped prompt.
        let _ = app.prompt_hooks_done(id, outcome("late rewrite"));
        assert!(matches!(
            app.prompt_hooks.front(sid).unwrap().stage,
            Stage::Asking {
                prompt: HeldPrompt::Plain(ref text),
                ..
            } if text == "go"
        ));
    }

    #[test]
    fn cancelling_a_queued_prompt_interrupts_the_queue_and_restores_draft() {
        let (mut app, sid, _dir) = app();
        let ws = app.active_workspace;
        let task_id = app.queue.list.add(ws, "queued prompt", Some(sid)).unwrap();
        app.queue.list.start(task_id, sid, Utc::now());
        let _ = app.submit_agent_prompt(sid, "queued prompt", PromptSource::Queue);
        let id = front_id(&app, sid);
        let _ = app.update(Message::PromptHooks(Msg::Cancel(sid, id)));
        assert!(app.queue.list.running_on(sid).is_none());
        assert_eq!(app.composer.draft(sid), "queued prompt");
        assert!(!app.prompt_hooks.holds(sid));
    }

    #[test]
    fn continue_failure_sends_with_notice_and_new_terminal_draft_asks() {
        let (mut app, sid, _dir) = app();
        let _ = app.submit_agent_prompt(sid, "go", PromptSource::ApiLaunch);
        let id = front_id(&app, sid);
        let mut out = outcome("go");
        out.failures.push(orbit_plugins::hooks::HookFailure {
            plugin: "dev.a".into(),
            failure: orbit_plugins::hooks::Failure::Timeout,
        });
        let _ = app.prompt_hooks_done(id, out);
        assert_eq!(launched(&app, sid).unwrap(), "\x1b[200~go\x1b[201~\r");
        assert!(app.block_notice.as_deref().unwrap().contains("dev.a"));

        // Newly typed text in the terminal while hooks run pauses before writing.
        app.agent_trackers.insert(
            sid,
            orbit_core::AgentStateMachine::new(AgentKind::Claude, Utc::now()),
        );
        let _ = app.submit_agent_prompt(sid, "next", PromptSource::Composer);
        app.agent_trackers
            .get_mut(&sid)
            .unwrap()
            .on_pty_write(b"typed", Utc::now());
        assert!(app.terminal_has_draft(sid));
        let id = front_id(&app, sid);
        let _ = app.prompt_hooks_done(id, outcome("next"));
        assert!(matches!(
            app.prompt_hooks.front(sid).unwrap().stage,
            Stage::Asking { action: "Send", .. }
        ));
    }

    fn report(app: &OrbitApp, sid: SessionId, text: &str) -> PromptReply {
        (app.prompt_hooks.on_prompt())(sid, text, Instant::now())
    }

    fn recorded(app: &OrbitApp) -> usize {
        lock(&app.prompt_hooks.typed).ledger.len()
    }

    /// Replaces the plugins of `app` with one approved `prompt.context` hook. It notes what it
    /// sees in `seen.txt`, blocks "boom" and does not answer "slow".
    fn install_context_hook(app: &mut OrbitApp, config: &Path, on_failure: &str) {
        let orbit = semver::Version::new(0, 118, 0);
        let source = tempfile::tempdir().unwrap();
        let manifest = serde_json::json!({
            "schemaVersion": 1, "id": "dev.a", "name": "A", "version": "1.0.0",
            "engines": { "orbit": "*", "pluginApi": "1" },
            "process": { "runtime": "python", "entry": "main.py" },
            "capabilities": ["process:unsandboxed", "ai:pre_prompt"],
            "hooks": [{ "point": "prompt.context", "timeoutMs": 10_000, "onFailure": on_failure }],
        });
        let code = r#"
import json, os, sys
seen = os.path.join(os.path.dirname(__file__), '..', '..', '..', 'seen.txt')
for line in sys.stdin:
    m = json.loads(line)
    text = m['params']['text']
    with open(seen, 'a') as f:
        f.write(text + '\n')
    if text == 'slow':
        continue
    r = {'type': 'add_context', 'text': 'note\x1b[201~'}
    if text == 'boom':
        r = {'type': 'block', 'reason': 'no\x1b boom'}
    print(json.dumps({'jsonrpc': '2.0', 'id': m['id'], 'result': r}), flush=True)
"#;
        std::fs::write(source.path().join("plugin.json"), manifest.to_string()).unwrap();
        std::fs::write(source.path().join("main.py"), code).unwrap();
        let inspected = orbit_plugins::inspect(source.path(), &orbit).unwrap();
        orbit_plugins::store::install(config, source.path(), &inspected, &orbit).unwrap();
        let (host, mut updates) = PluginHost::start(config.into(), orbit);
        app.prompt_hooks.use_plugins(&host);
        host.refresh();
        let limit = Instant::now() + StdDuration::from_secs(10);
        while !matches!(
            updates.try_recv(),
            Ok(crate::plugin_host::Update::PromptHooks(true))
        ) {
            assert!(Instant::now() < limit);
            std::thread::sleep(StdDuration::from_millis(5));
        }
        app.plugin_host = Some(host);
    }

    #[test]
    fn a_typed_prompt_gets_context_and_one_from_orbit_is_not_seen_twice() {
        let (mut app, sid, dir) = app();
        install_context_hook(&mut app, dir.path(), "continue");
        let seen = || std::fs::read_to_string(dir.path().join("seen.txt")).unwrap_or_default();
        // Another agent only notifies.
        assert_eq!(report(&app, sid, "go"), PromptReply::Pass);
        assert_eq!(seen(), "");

        app.prompt_hooks.follow_claude(sid);
        let _ = app.submit_agent_prompt(sid, "go", PromptSource::ApiLaunch);
        let id = front_id(&app, sid);
        let _ = app.update(Message::PromptHooks(Msg::Send(sid, id)));
        assert_eq!(recorded(&app), 1);
        assert_eq!(report(&app, sid, "go\n"), PromptReply::Pass);
        assert_eq!(recorded(&app), 0);

        // The same text typed afterwards is a new prompt.
        assert_eq!(
            report(&app, sid, "go"),
            PromptReply::Context("[Context from plugin dev.a]\nnote[201~".into())
        );
        assert_eq!(
            report(&app, sid, "boom"),
            PromptReply::Block("dev.a blocked the prompt: no boom".into())
        );
        assert!(seen().ends_with("go\nboom\n"));
    }

    #[test]
    fn a_typed_prompt_that_could_not_be_checked_passes_when_sent_again() {
        for (on_failure, asks) in [("continue", false), ("ask", true)] {
            let (mut app, sid, dir) = app();
            install_context_hook(&mut app, dir.path(), on_failure);
            app.prompt_hooks.follow_claude(sid);
            let started = Instant::now();
            let reply = report(&app, sid, "slow");
            // The manifest asks for 10 s and Claude Code gives 5.
            assert!(started.elapsed() < StdDuration::from_secs(3));
            assert_eq!(matches!(reply, PromptReply::Block(_)), asks, "{reply:?}");
            if asks {
                assert_eq!(report(&app, sid, "slow"), PromptReply::Pass);
            }
        }
    }

    #[test]
    fn only_prompts_the_plugins_got_are_recorded() {
        let (mut app, sid, _dir) = app();
        app.prompt_hooks.follow_claude(sid);
        // Without a plugin (or in Safe Mode) typed prompts go straight through.
        assert_eq!(report(&app, sid, "go"), PromptReply::Pass);

        let _ = app.submit_agent_prompt(sid, "go", PromptSource::ApiLaunch);
        let id = front_id(&app, sid);
        let _ = app.update(Message::PromptHooks(Msg::Cancel(sid, id)));
        assert_eq!(recorded(&app), 0);

        let _ = app.submit_agent_prompt(sid, "go", PromptSource::ApiLaunch);
        let id = front_id(&app, sid);
        let _ = app.prompt_hooks_done(id, outcome("go now"));
        assert!(lock(&app.prompt_hooks.typed)
            .ledger
            .take(sid, "go now", Instant::now()));

        app.prompt_hooks.set_active(false);
        let _ = app.submit_agent_prompt(sid, "go", PromptSource::ApiLaunch);
        assert_eq!(recorded(&app), 0);

        app.prompt_hooks.set_active(true);
        let _ = app.submit_agent_prompt(sid, "go", PromptSource::ApiLaunch);
        let id = front_id(&app, sid);
        let _ = app.prompt_hooks_done(id, outcome("go"));
        app.forget_prompt_hooks(sid);
        assert_eq!(recorded(&app), 0);
    }

    #[test]
    fn a_blocked_typed_prompt_starts_no_turn() {
        let (mut app, sid, _dir) = app();
        app.agent_trackers.insert(
            sid,
            orbit_core::AgentStateMachine::new(AgentKind::Claude, Utc::now()),
        );
        app.typed_prompt_blocked(sid, "dev.a blocked the prompt: no");
        let status = app.agent_trackers[&sid].status();
        assert_ne!(status, orbit_core::AgentStatus::Running);
        assert!(app.block_notice.as_deref().unwrap().ends_with("no"));
    }

    #[test]
    fn closing_a_tab_during_an_ask_hook_does_not_leak_a_ledger_entry() {
        let (mut app, sid, dir) = app();
        install_context_hook(&mut app, dir.path(), "ask");
        app.prompt_hooks.follow_claude(sid);
        let on_prompt = app.prompt_hooks.on_prompt();
        let handle = std::thread::spawn(move || on_prompt(sid, "slow", Instant::now()));
        // Let the hook start waiting on the slow plugin, then close the tab.
        std::thread::sleep(StdDuration::from_millis(100));
        app.forget_prompt_hooks(sid);
        let reply = handle.join().unwrap();
        assert!(matches!(reply, PromptReply::Block(_)), "{reply:?}");
        assert_eq!(recorded(&app), 0);
    }

    #[test]
    fn safe_mode_asks_before_sending_a_running_prompt_and_ignores_late_updates() {
        use crate::plugin_host::Update;
        use crate::plugins_settings::Msg as PluginsMsg;

        let (mut app, sid, _dir) = app();
        let mut tracker = orbit_core::AgentStateMachine::new(AgentKind::Claude, Utc::now());
        tracker.on_prompt(Utc::now());
        app.agent_trackers.insert(sid, tracker);
        let _ = app.submit_agent_prompt(sid, "secret prompt", PromptSource::Composer);
        let id = front_id(&app, sid);
        assert_eq!(app.prompt_hooks.front(sid).unwrap().stage, Stage::Running);

        // Turning Safe Mode on stops the host and moves the in-flight prompt to Asking
        // instead of writing it automatically.
        let _ = app.handle_plugins(PluginsMsg::SafeMode(true));
        assert!(app.plugins_off() && app.plugin_host.is_none());
        assert!(matches!(
            app.prompt_hooks.front(sid).unwrap().stage,
            Stage::Asking {
                action: "Send original",
                ..
            }
        ));

        // Late prompt or response updates from the stopped worker are ignored.
        let _ = app.plugin_update(Update::Prompt {
            id,
            outcome: outcome("rewritten"),
        });
        assert!(matches!(
            app.prompt_hooks.front(sid).unwrap().stage,
            Stage::Asking { .. }
        ));
        let mut resp = HookOutcome::default();
        resp.prompts.push(orbit_plugins::hooks::QueuedPrompt {
            origin: Origin {
                plugin: "dev.a".into(),
                depth: 1,
            },
            text: "follow up".into(),
        });
        let _ = app.plugin_update(Update::Response {
            session: sid,
            outcome: resp,
        });
        assert!(app.queue.list.tasks().is_empty());

        // User can explicitly cancel so nothing is sent.
        let _ = app.update(Message::PromptHooks(Msg::Cancel(sid, id)));
        assert!(!app.prompt_hooks.holds(sid));
    }
}
