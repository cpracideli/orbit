//! What approved plugins do with a response: they read it, and may ask for a follow-up prompt.
//!
//! [`crate::plugin_host`] masks the response and runs the hooks off the interface thread. A
//! follow-up goes to the request queue of the same tab, so it leaves when the agent is free, stays
//! in sight and never reaches a closed tab. [`TurnOrigins`] remembers which turns a plugin started:
//! the response to one of those cannot ask for more prompts.

use orbit_core::agent_queue::PluginOrigin;
use orbit_plugins::hooks::{HookOutcome, Origin};

use super::prompt_hooks::printable;
use super::submit::PromptSource;
use super::*;

#[derive(Debug, Default)]
struct Turn {
    /// Of a prompt that Orbit wrote and the agent did not report yet.
    written: Option<Origin>,
    /// Of the last prompt that the agent reported.
    current: Option<Origin>,
}

/// The plugin that started the turn of each tab, if it was one.
///
/// It lasts until the agent reports another prompt, and not only until the turn ends: an agent can
/// go on by itself (after a background command, for example) and finish a second time.
#[derive(Debug, Default)]
pub(super) struct TurnOrigins(HashMap<SessionId, Turn>);

impl TurnOrigins {
    /// Orbit is writing a prompt. Only the queue sends what plugins ask for; the agent is free
    /// then, so its next report is about that prompt.
    pub(super) fn written(
        &mut self,
        session: SessionId,
        source: PromptSource,
        origin: Option<Origin>,
    ) {
        if source != PromptSource::Queue {
            return;
        }
        if origin.is_some() {
            self.0.entry(session).or_default().written = origin;
        } else if let Some(turn) = self.0.get_mut(&session) {
            turn.written = None;
        }
    }

    /// The agent started on a prompt: the one just written, or one of the user.
    pub(super) fn prompt_reported(&mut self, session: SessionId) {
        if let Some(turn) = self.0.get_mut(&session) {
            turn.current = turn.written.take();
            if turn.current.is_none() {
                self.0.remove(&session);
            }
        }
    }

    pub(super) fn of(&self, session: SessionId) -> Option<Origin> {
        let turn = self.0.get(&session)?;
        turn.current.clone().or_else(|| turn.written.clone())
    }

    pub(super) fn forget(&mut self, session: SessionId) {
        self.0.remove(&session);
    }
}

impl OrbitApp {
    /// The plugin that asked for the queued request `session` is on.
    pub(super) fn queued_origin(&self, session: SessionId, source: PromptSource) -> Option<Origin> {
        if source != PromptSource::Queue {
            return None;
        }
        let origin = self.queue.list.running_on(session)?.origin.clone()?;
        Some(Origin {
            plugin: origin.plugin,
            depth: origin.depth,
        })
    }

    /// The agent finished with this response.
    pub(super) fn observe_response(&mut self, session: SessionId, response: Option<String>) {
        if let (Some(host), Some(text)) = (&self.plugin_host, response) {
            host.observe_response(session, text, self.prompt_hooks.origins.of(session));
        }
    }

    /// The plugins are done with a response of `session`.
    pub(super) fn response_hooks_done(
        &mut self,
        session: SessionId,
        outcome: HookOutcome,
    ) -> Task<Message> {
        let open = self
            .agent_trackers
            .get(&session)
            .is_some_and(|t| !t.status().is_exited());
        let workspace = self
            .workspaces
            .iter()
            .find(|w| w.session(session).is_some())
            .map(|w| w.id);
        let Some(workspace) = workspace.filter(|_| open) else {
            return Task::none();
        };
        let mut from = None;
        for prompt in outcome.prompts {
            let origin = PluginOrigin {
                plugin: prompt.origin.plugin.clone(),
                depth: prompt.origin.depth,
            };
            let text = printable(&prompt.text);
            let added = self
                .queue
                .list
                .add_from_plugin(workspace, &text, session, origin);
            if added.is_some() {
                from = Some(prompt.origin.plugin);
            }
        }
        let Some(plugin) = from else {
            return Task::none();
        };
        self.save_queue();
        let name = self.session_tab_title(session);
        self.block_notice = Some(format!("{plugin} queued a follow-up prompt for {name}."));
        self.run_queue()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbit_api::hooks::HookEvent;
    use orbit_core::agent_queue::TaskState;
    use orbit_plugins::hooks::QueuedPrompt;

    fn origin() -> Origin {
        Origin {
            plugin: "dev.a".into(),
            depth: 1,
        }
    }

    fn asks(text: &str) -> HookOutcome {
        HookOutcome {
            prompts: vec![QueuedPrompt {
                origin: origin(),
                text: text.into(),
            }],
            ..HookOutcome::default()
        }
    }

    /// An app with one open tab that has a busy agent.
    fn app() -> (OrbitApp, SessionId, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, _startup) =
            OrbitApp::with_storage(OrbitStorage::new(dir.path().to_path_buf()));
        let sid = SessionId::new_v4();
        let mut session = Session::new(
            app.workspaces[0].id,
            "Agent",
            orbit_core::SessionKind::Shell,
            dir.path(),
        );
        session.id = sid;
        app.workspaces[0].sessions.push(session);
        let mut tracker = orbit_core::AgentStateMachine::new(AgentKind::Claude, Utc::now());
        tracker.on_prompt(Utc::now());
        app.agent_trackers.insert(sid, tracker);
        (app, sid, dir)
    }

    fn prompted(app: &mut OrbitApp, session: SessionId) {
        let received = Instant::now();
        let text = "go".to_string();
        let _ = app.apply_hook_event(HookEvent::Prompt {
            session,
            text,
            received,
        });
    }

    #[test]
    fn a_follow_up_waits_in_the_queue_of_its_tab_without_controls() {
        let (mut app, sid, _dir) = app();
        let _ = app.response_hooks_done(sid, asks("run\x1b[201~\r\nthe tests"));
        let [task] = app.queue.list.tasks() else {
            panic!("{:?}", app.queue.list.tasks());
        };
        assert_eq!(task.text, "run[201~\nthe tests");
        assert_eq!((task.target, task.state), (Some(sid), TaskState::Waiting));
        assert_eq!(task.origin.as_ref().unwrap().depth, 1);
        assert!(app.block_notice.as_deref().unwrap().contains("dev.a"));

        app.forget_prompt_hooks(sid);
        assert!(app.queue.list.tasks().is_empty(), "the tab closed");
    }

    #[test]
    fn nothing_is_queued_for_a_closed_tab_or_an_ended_agent() {
        let (mut app, sid, _dir) = app();
        let _ = app.response_hooks_done(SessionId::new_v4(), asks("go"));
        let _ = app.response_hooks_done(sid, asks(" \x1b\n"));
        app.agent_trackers.remove(&sid);
        let _ = app.response_hooks_done(sid, asks("go"));
        assert!(app.queue.list.tasks().is_empty());
    }

    #[test]
    fn the_turn_of_a_follow_up_has_its_origin_until_the_next_prompt() {
        let (mut app, sid, _dir) = app();
        let _ = app.response_hooks_done(sid, asks("go"));
        let id = app.queue.list.tasks()[0].id;
        app.queue.list.start(id, sid, Utc::now());
        let _ = app.submit_agent_prompt(sid, "go", PromptSource::Queue);
        prompted(&mut app, sid);
        for _ in 0..2 {
            assert_eq!(app.prompt_hooks.origins.of(sid), Some(origin()));
            let _ = app.apply_hook_event(HookEvent::Finished {
                session: sid,
                message: Some("Done".into()),
                response: Some("Done".into()),
            });
        }
        // The user types the next one.
        prompted(&mut app, sid);
        assert_eq!(app.prompt_hooks.origins.of(sid), None);
        assert!(app.prompt_hooks.origins.0.is_empty());
    }

    #[test]
    fn a_request_of_the_user_has_no_origin_and_closing_forgets_it() {
        let mut origins = TurnOrigins::default();
        let sid = SessionId::new_v4();
        origins.written(sid, PromptSource::Queue, Some(origin()));
        // A composer message before the agent reports does not lift the guard.
        origins.written(sid, PromptSource::Composer, None);
        assert_eq!(origins.of(sid), Some(origin()));
        origins.written(sid, PromptSource::Queue, None);
        origins.prompt_reported(sid);
        assert_eq!(origins.of(sid), None);

        origins.written(sid, PromptSource::Queue, Some(origin()));
        origins.forget(sid);
        assert_eq!(origins.of(sid), None);
    }

    #[test]
    fn error_turns_observer_failures_and_paused_queue_behave_safely() {
        let (mut app, sid, _dir) = app();
        // Safe Mode / no plugins dir: plugin_host is None, Finished and Failed are silent no-ops.
        assert!(app.plugin_host.is_none());
        let _ = app.apply_hook_event(HookEvent::Failed {
            session: sid,
            message: Some("usage limit".into()),
        });
        assert!(app.queue.list.tasks().is_empty());

        // Observer failures (even with onFailure: "ask") never set a notice or block.
        let failed = HookOutcome {
            ask: Some(orbit_plugins::hooks::Reason {
                plugin: "dev.a".into(),
                reason: "timed out".into(),
            }),
            failures: vec![orbit_plugins::hooks::HookFailure {
                plugin: "dev.a".into(),
                failure: orbit_plugins::hooks::Failure::Timeout,
            }],
            ..HookOutcome::default()
        };
        let _ = app.response_hooks_done(sid, failed);
        assert!(app.block_notice.is_none());
        assert!(app.queue.list.tasks().is_empty());

        // A paused queue keeps the follow-up waiting instead of dispatching it.
        app.queue
            .list
            .set_pause(Some(orbit_core::agent_queue::Pause::Asked));
        let _ = app.response_hooks_done(sid, asks("follow up"));
        assert_eq!(app.queue.list.tasks().len(), 1);
        assert_eq!(app.queue.list.tasks()[0].state, TaskState::Waiting);
    }
}
