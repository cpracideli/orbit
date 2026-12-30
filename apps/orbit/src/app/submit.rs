//! The one way a prompt reaches an agent's terminal.
//!
//! Every place where Orbit writes a prompt for an agent goes through
//! [`OrbitApp::submit_agent_prompt`], with a [`PromptSource`] that says where it came from.
//! What the user types or pastes in the terminal is not a submission and does not pass here.

use super::*;
use orbit_core::semantic_context::Prepared;
use orbit_term::TermMode;

/// Where a prompt came from. It also decides how the prompt is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptSource {
    /// The prompt composer.
    Composer,
    /// A composer message that goes behind others, or that was not split into tasks.
    ComposerPasted,
    /// The prompt queue.
    Queue,
    /// A request handed back whole by the automatic task split.
    SplitRequest,
    /// The answer of a task split, told to the agent that asked.
    SplitReport,
    /// The reply field of the agent map.
    AgentMap,
    /// The failures of an output card, to an open agent.
    OutputCard,
    /// Review comments of a diff, to an open agent.
    DiffComments,
    /// A Git action (commit message, conflicts, review), to an open agent.
    GitAction,
    /// The failures of an output card, to an agent opened for them.
    OutputCardLaunch,
    /// Review comments of a diff, to an agent opened for them.
    DiffCommentsLaunch,
    /// A Git action, to an agent opened for it.
    GitActionLaunch,
    /// "Fix with agent" of a terminal block.
    FixBlockLaunch,
    /// The task of an agent race.
    RaceLaunch,
    /// The first prompt of an agent started through the local API.
    ApiLaunch,
    /// The first prompt of an agent started from a paired device.
    PhoneLaunch,
    /// The handover to a clean session.
    HandoverLaunch,
}

/// How the bytes of a prompt reach the terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Delivery {
    /// The paste and Enter in one write.
    AtOnce,
    /// The paste, then Enter a moment later and after what is still on its way.
    Pasted,
    /// Held until the new agent has drawn its screen (see `flush_pending_agent_input`).
    AtLaunch,
}

impl PromptSource {
    fn delivery(self) -> Delivery {
        match self {
            Self::Composer => Delivery::AtOnce,
            Self::ComposerPasted
            | Self::Queue
            | Self::SplitRequest
            | Self::SplitReport
            | Self::AgentMap
            | Self::OutputCard
            | Self::DiffComments
            | Self::GitAction => Delivery::Pasted,
            Self::OutputCardLaunch
            | Self::DiffCommentsLaunch
            | Self::GitActionLaunch
            | Self::FixBlockLaunch
            | Self::RaceLaunch
            | Self::ApiLaunch
            | Self::PhoneLaunch
            | Self::HandoverLaunch => Delivery::AtLaunch,
        }
    }

    /// The first prompt of an agent that was just opened.
    pub(super) fn is_launch(self) -> bool {
        self.delivery() == Delivery::AtLaunch
    }

    /// The source of a message that had to wait for the one before it.
    pub(super) fn after_waiting(self) -> Self {
        match self {
            Self::Composer => Self::ComposerPasted,
            other => other,
        }
    }
}

/// What is submitted.
#[derive(Debug)]
pub(super) enum AgentPrompt<'a> {
    /// The text as written.
    Plain(&'a str),
    /// The text with the semantic context block after it.
    Prepared(&'a Prepared),
}

impl<'a> From<&'a str> for AgentPrompt<'a> {
    fn from(text: &'a str) -> Self {
        Self::Plain(text)
    }
}

impl<'a> From<&'a String> for AgentPrompt<'a> {
    fn from(text: &'a String) -> Self {
        Self::Plain(text)
    }
}

/// The writes, in order, that put `text` in a terminal in `mode`.
fn prompt_writes(text: &str, delivery: Delivery, mode: TermMode) -> Vec<Vec<u8>> {
    match delivery {
        Delivery::AtOnce => vec![crate::composer::submission_bytes(text, mode)],
        Delivery::Pasted => vec![encode_paste(text, mode), b"\r".to_vec()],
        Delivery::AtLaunch => vec![bracketed_paste_submit(text)],
    }
}

impl OrbitApp {
    /// Submits a prompt to the agent of `session`.
    ///
    /// Callers check first that the agent can take it (open question, draft on screen). With an
    /// approved prompt hook the write happens later, from [`super::prompt_hooks`].
    pub(super) fn submit_agent_prompt<'a>(
        &mut self,
        session: SessionId,
        prompt: impl Into<AgentPrompt<'a>>,
        source: PromptSource,
    ) -> Task<Message> {
        let prompt = prompt.into();
        if self.prompt_hooks.takes(session) {
            return self.hold_prompt(session, prompt, source);
        }
        let origin = self.queued_origin(session, source);
        self.prompt_hooks.origins.written(session, source, origin);
        self.write_agent_prompt(session, prompt, source)
    }

    /// Writes a prompt that no plugin has to see, or that they already saw.
    pub(super) fn write_agent_prompt(
        &mut self,
        session: SessionId,
        prompt: AgentPrompt<'_>,
        source: PromptSource,
    ) -> Task<Message> {
        match prompt {
            AgentPrompt::Plain(text) => self.write_prompt(session, text, source.delivery()),
            // Two pastes: Claude Code marks a long one as text the user did not write, which is
            // right for the block and wrong for the request.
            AgentPrompt::Prepared(prepared) if self.takes_two_pastes(session) => {
                self.write_before_context(session, prepared)
            }
            AgentPrompt::Prepared(prepared) => {
                let delivery = match source.delivery() {
                    Delivery::AtOnce => Delivery::Pasted,
                    other => other,
                };
                self.write_prompt(session, &prepared.message, delivery)
            }
        }
    }

    /// The terminal of `session` keeps two pastes apart.
    pub(super) fn takes_two_pastes(&self, session: SessionId) -> bool {
        self.prompt_mode(session)
            .contains(TermMode::BRACKETED_PASTE)
    }

    fn prompt_mode(&self, session: SessionId) -> TermMode {
        self.terminals
            .get(&session)
            .map(|t| t.emulator().mode())
            .unwrap_or_default()
    }

    /// The context block that follows what the user wrote, with the Enter that sends both.
    pub(super) fn submit_prompt_context(
        &mut self,
        session: SessionId,
        block: &str,
    ) -> Task<Message> {
        self.write_prompt(session, block, Delivery::Pasted)
    }

    /// What the user wrote, without Enter; the block comes a moment later.
    fn write_before_context(&mut self, session: SessionId, prepared: &Prepared) -> Task<Message> {
        let (written, block) = prepared.parts();
        let written = encode_paste(written, self.prompt_mode(session));
        let block = block.to_string();
        if let Some(term) = self.terminals.get_mut(&session) {
            term.scroll_to_bottom();
            term.clear_selection();
        }
        // Behind the Enter of the message before it.
        let written = String::from_utf8_lossy(&written);
        let plan = self.remote_input.input(session, &written, Instant::now());
        let sent = self.run_remote_input_plan(session, plan);
        let rest = Task::perform(
            async { tokio::time::sleep(semantic::PASTE_GAP).await },
            move |()| Message::Semantic(semantic::Msg::Block(session, block.clone())),
        );
        Task::batch([sent, rest])
    }

    fn write_prompt(
        &mut self,
        session: SessionId,
        text: &str,
        delivery: Delivery,
    ) -> Task<Message> {
        let writes = prompt_writes(text, delivery, self.prompt_mode(session));
        match delivery {
            Delivery::AtOnce => {
                for bytes in writes {
                    self.type_submission(session, &bytes);
                }
                Task::none()
            }
            Delivery::Pasted => {
                if let Some(term) = self.terminals.get_mut(&session) {
                    term.scroll_to_bottom();
                    term.clear_selection();
                }
                if let Some(tracker) = self.agent_trackers.get_mut(&session) {
                    tracker.on_user_input();
                }
                let mut tasks = Vec::new();
                for bytes in writes {
                    let data = String::from_utf8_lossy(&bytes);
                    let plan = self.remote_input.input(session, &data, Instant::now());
                    tasks.push(self.run_remote_input_plan(session, plan));
                }
                Task::batch(tasks)
            }
            Delivery::AtLaunch => {
                // Written now, the text would arrive before the agent has drawn its screen and
                // stay in its input without being sent.
                for bytes in writes {
                    self.pending_agent_input
                        .insert(session, (bytes, Instant::now()));
                }
                Task::none()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASTED: [PromptSource; 8] = [
        PromptSource::ComposerPasted,
        PromptSource::Queue,
        PromptSource::SplitRequest,
        PromptSource::SplitReport,
        PromptSource::AgentMap,
        PromptSource::OutputCard,
        PromptSource::DiffComments,
        PromptSource::GitAction,
    ];

    const AT_LAUNCH: [PromptSource; 8] = [
        PromptSource::OutputCardLaunch,
        PromptSource::DiffCommentsLaunch,
        PromptSource::GitActionLaunch,
        PromptSource::FixBlockLaunch,
        PromptSource::RaceLaunch,
        PromptSource::ApiLaunch,
        PromptSource::PhoneLaunch,
        PromptSource::HandoverLaunch,
    ];

    fn writes(source: PromptSource, text: &str, mode: TermMode) -> Vec<Vec<u8>> {
        prompt_writes(text, source.delivery(), mode)
    }

    #[test]
    fn composer_is_one_write_without_trailing_blank_lines() {
        assert_eq!(
            writes(
                PromptSource::Composer,
                "a\nb\n \n",
                TermMode::BRACKETED_PASTE
            ),
            [b"\x1b[200~a\rb\x1b[201~\r".to_vec()]
        );
        assert_eq!(
            writes(PromptSource::Composer, "a", TermMode::empty()),
            [b"a\r".to_vec()]
        );
    }

    #[test]
    fn pasted_sources_send_enter_apart_and_follow_the_terminal_mode() {
        for source in PASTED {
            assert_eq!(
                writes(source, "a\nb\n", TermMode::BRACKETED_PASTE),
                [b"\x1b[200~a\rb\r\x1b[201~".to_vec(), b"\r".to_vec()],
                "{source:?}"
            );
            assert_eq!(
                writes(source, "a\nb", TermMode::empty()),
                [b"a\rb".to_vec(), b"\r".to_vec()],
                "{source:?}"
            );
        }
    }

    #[test]
    fn launch_sources_are_bracketed_in_any_mode() {
        for source in AT_LAUNCH {
            for mode in [TermMode::empty(), TermMode::BRACKETED_PASTE] {
                assert_eq!(
                    writes(source, "a\nb", mode),
                    [b"\x1b[200~a\nb\x1b[201~\r".to_vec()],
                    "{source:?}"
                );
            }
        }
    }

    #[test]
    fn launch_sources_wait_for_the_new_agent() {
        let dir = std::env::temp_dir().join(format!("orbit-submit-{}", uuid::Uuid::new_v4()));
        let (mut app, _startup) = OrbitApp::with_storage(OrbitStorage::new(dir.join("config")));
        for source in AT_LAUNCH {
            let session = SessionId::new_v4();
            let _ = app.submit_agent_prompt(session, "go", source);
            assert_eq!(
                app.pending_agent_input[&session].0,
                bracketed_paste_submit("go"),
                "{source:?}"
            );
        }
    }

    #[test]
    fn only_a_composer_message_changes_when_it_waits() {
        assert_eq!(
            PromptSource::Composer.after_waiting(),
            PromptSource::ComposerPasted
        );
        for source in PASTED {
            assert_eq!(source.after_waiting(), source);
        }
    }
}
