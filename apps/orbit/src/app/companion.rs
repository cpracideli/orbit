//! Ties the native companion to the app: when to load it, what it hears and where it is drawn.

use iced::{Element, Rectangle, Task};
use orbit_api::hooks::HookEvent;
use orbit_core::SessionId;
use orbit_host::approvals::AskId;
use orbit_plugins::companion::{CompanionEvent, WaitReason};

use super::{Message, OrbitApp, STATUS_BAR_HEIGHT};
use crate::companion_panel::{Action, Msg};
use crate::theme::dim::TOPBAR_HEIGHT;

impl OrbitApp {
    /// Runs after every message. Loads companions once the startup restore ends, and tells them
    /// which looks and focus changed. With no plugins folder nothing is ever started.
    pub(super) fn companion_sync(&mut self) -> Task<Message> {
        if self.plugins_off() {
            self.companion.clear();
            self.companion_watched = false;
            self.palette.set_companions(0);
            return Task::none();
        }
        let mut task = Task::none();
        if !self.startup_restore.is_done() {
            return task;
        }
        if !self.companion_started {
            self.companion_started = true;
            self.start_plugin_host();
        }
        match &self.plugin_host {
            Some(host) if !self.companion_watched => {
                host.watch_companions();
                self.companion_watched = true;
                task = self.listen_to_plugins();
            }
            Some(_) => {}
            None => {
                self.companion_watched = false;
                self.companion.clear();
                self.palette.set_companions(0);
                return Task::none();
            }
        }
        let focused = self
            .active_session_id()
            .filter(|_| self.window_focused && !self.window_hidden);
        let looks = self
            .agent_trackers
            .iter()
            .map(|(&session, tracker)| (session, tracker.into(), tracker.wait_reason()));
        self.companion.observe(looks, focused);
        task
    }

    /// Feeds an agent hook to the companion. A tool request comes through
    /// [`Self::companion_asked`] instead, because the autonomy level may answer it.
    pub(super) fn companion_hook(&mut self, event: &HookEvent) {
        use CompanionEvent as E;
        let (session, event) = match event {
            HookEvent::Prompt { session, .. } => (*session, E::UserPromptSubmit),
            HookEvent::Finished { session, .. } => (*session, E::Stop),
            HookEvent::Failed { session, .. } => (*session, E::StopFailure),
            HookEvent::Waiting {
                session, reason, ..
            } => return self.companion_asked(*session, *reason),
            // The answer lets the tool run.
            HookEvent::Answered { session } => (*session, E::PreToolUse),
            _ => return,
        };
        self.companion_event(session, event);
    }

    /// The agent waits for the user, and no rule answered for them.
    pub(super) fn companion_asked(&mut self, session: SessionId, reason: orbit_core::WaitReason) {
        use orbit_core::WaitReason as Wait;
        let event = match reason {
            Wait::Permission => CompanionEvent::PermissionRequest,
            Wait::Question => CompanionEvent::ScreenWaiting(WaitReason::Question),
            Wait::Plan => CompanionEvent::ScreenWaiting(WaitReason::PlanApproval),
            Wait::Quiet | Wait::Finished => return,
        };
        self.companion_event(session, event);
    }

    /// The user denied `id`. The session still needs them while it has another open request.
    pub(super) fn companion_denied(&mut self, id: AskId) {
        let pending = &self.approvals.pending;
        let Some(session) = pending.iter().find(|p| p.id == id).map(|p| p.session) else {
            return;
        };
        if !pending.iter().any(|p| p.session == session && p.id != id) {
            self.companion_event(session, CompanionEvent::ToolDenied);
        }
    }

    /// Nothing is followed while no companion can be shown.
    fn companion_event(&mut self, session: SessionId, event: CompanionEvent) {
        if self.companion_watched && self.agent_trackers.contains_key(&session) {
            self.companion.hook(session, event);
        }
    }

    /// Where the card may be: never over the window controls or the status bar.
    fn companion_area(&self) -> Rectangle {
        Rectangle {
            x: 0.0,
            y: TOPBAR_HEIGHT,
            width: self.window_size.width.max(0.0),
            height: (self.window_size.height - TOPBAR_HEIGHT - STATUS_BAR_HEIGHT).max(0.0),
        }
    }

    pub(super) fn companion_message(&mut self, message: Msg) -> Task<Message> {
        let area = self.companion_area();
        match self.companion.update(message, area) {
            Some(Action::Focus(session)) => {
                self.focus_session_anywhere(session);
                Task::none()
            }
            None => Task::none(),
        }
    }

    pub(super) fn view_companion(&self) -> Option<Element<'_, Message>> {
        // Some platforms keep drawing a window that the global shortcut hid.
        if self.window_hidden {
            return None;
        }
        self.companion
            .view(
                self.active_tokens,
                self.companion_area(),
                crate::motion::reduced(),
            )
            .map(|layer| layer.map(Message::Companion))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use chrono::Utc;
    use iced::futures::channel::mpsc::UnboundedReceiver;
    use iced::futures::{FutureExt, StreamExt};
    use orbit_core::agent_hooks::{parse, Decision, Signal};
    use orbit_core::{AgentKind, AgentStateMachine, AutonomyLevel, OrbitStorage};
    use orbit_plugins::CompanionState;
    use serde_json::json;

    use super::*;

    const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><circle cx="4" cy="4" r="3"/></svg>"#;

    /// An app with one approved companion, past the startup restore, and one agent.
    fn app() -> (OrbitApp, SessionId, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let source = tempfile::tempdir().unwrap();
        let manifest = json!({
            "schemaVersion": 1, "id": "acme.buddy", "name": "Buddy", "version": "1.0.0",
            "engines": { "orbit": "*", "pluginApi": "1" },
            "capabilities": ["ui:companion"],
            "contributes": { "companions": [
                { "id": "buddy", "renderer": "svg", "entry": "buddy.svg" }
            ]},
        });
        std::fs::write(source.path().join("plugin.json"), manifest.to_string()).unwrap();
        std::fs::write(source.path().join("buddy.svg"), SVG).unwrap();
        let orbit = semver::Version::parse(env!("CARGO_PKG_VERSION")).unwrap();
        let inspected = orbit_plugins::inspect(source.path(), &orbit).unwrap();
        orbit_plugins::store::install(dir.path(), source.path(), &inspected, &orbit).unwrap();
        let (mut app, _startup) =
            OrbitApp::with_storage(OrbitStorage::new(dir.path().to_path_buf()));
        let session = SessionId::new_v4();
        let agent = AgentStateMachine::new(AgentKind::Claude, Utc::now());
        app.agent_trackers.insert(session, agent);
        (app, session, dir)
    }

    fn finish_startup(app: &mut OrbitApp) {
        app.startup_restore = crate::startup::StartupRestore::new();
        app.startup_restore.mark_window_ready();
        app.startup_restore.mark_agents_ready();
    }

    type Updates = UnboundedReceiver<crate::plugin_host::Update>;

    /// Starts the worker and waits for the companion.
    fn load(app: &mut OrbitApp) -> Updates {
        finish_startup(app);
        app.start_plugin_host();
        let mut updates = app.plugin_updates.take().unwrap();
        let _ = app.companion_sync();
        drain(app, &mut updates, 1);
        updates
    }

    /// Passes on what the worker says until `count` companions are left.
    fn drain(app: &mut OrbitApp, updates: &mut Updates, count: usize) {
        let limit = Instant::now() + Duration::from_secs(15);
        while app.companion.len() != count {
            assert!(Instant::now() < limit);
            match updates.next().now_or_never().flatten() {
                Some(update) => drop(app.plugin_update(update)),
                None => std::thread::sleep(Duration::from_millis(5)),
            }
        }
    }

    fn state(app: &mut OrbitApp) -> CompanionState {
        let _ = app.companion_sync();
        app.companion.snapshot().state
    }

    fn asked(session: SessionId, only_user: bool) -> (AskId, HookEvent) {
        let body = json!({"hook_event_name": "PermissionRequest", "tool_name": "Bash",
                          "tool_input": {"command": "ls"}});
        let Some(Signal::Ask(ask)) = parse(&body) else {
            panic!("not a request");
        };
        let id = AskId::new_v4();
        let ask = Arc::new(*ask);
        let event = HookEvent::Asked {
            id,
            session,
            ask,
            only_user,
        };
        (id, event)
    }

    #[test]
    fn companions_wait_for_the_startup_and_leave_with_safe_mode() {
        use crate::plugins_settings::Msg as Plugins;
        let (mut app, session, _dir) = app();
        app.startup_restore = crate::startup::StartupRestore::new();
        let _ = app.companion_sync();
        assert!(app.plugin_host.is_none() && !app.companion_watched);

        load(&mut app);
        assert!(app.view_companion().is_some());
        app.window_hidden = true;
        assert!(
            app.view_companion().is_none(),
            "a hidden window draws nothing"
        );
        app.window_hidden = false;

        app.companion_asked(session, orbit_core::WaitReason::Permission);
        assert_eq!(
            app.companion.snapshot().state,
            CompanionState::NeedsApproval
        );
        let _ = app.handle_plugins(Plugins::SafeMode(true));
        assert!(app.view_companion().is_none());
        assert_eq!(app.companion.snapshot().session, None);

        // A session that comes and goes meanwhile must not come back with the companions.
        app.companion_asked(session, orbit_core::WaitReason::Permission);
        app.agent_trackers.clear();
        let _ = app.handle_plugins(Plugins::SafeMode(false));
        assert_eq!(state(&mut app), CompanionState::Idle);
        assert_eq!(app.companion.snapshot().session, None);
    }

    #[test]
    fn a_revoked_companion_leaves() {
        let (mut app, _, dir) = app();
        let mut updates = load(&mut app);
        assert!(app.view_companion().is_some());
        orbit_plugins::store::disable(dir.path(), "acme.buddy").unwrap();
        app.plugin_host.as_ref().unwrap().refresh();
        drain(&mut app, &mut updates, 0);
        assert!(app.view_companion().is_none());
    }

    #[test]
    fn a_request_the_autonomy_level_answers_does_not_need_the_user() {
        let (mut app, session, _dir) = app();
        load(&mut app);
        let prompt = HookEvent::Prompt {
            session,
            text: "go".into(),
            received: Instant::now(),
        };
        let _ = app.apply_hook_event(prompt);
        assert_eq!(state(&mut app), CompanionState::Thinking);
        app.config.autonomy.level = AutonomyLevel::FullAuto;
        // A real listener, so that the automatic answer is delivered.
        let (port, token) = app.hook_address().unwrap();
        let agent = std::thread::spawn(move || {
            use std::io::{Read, Write};
            let body = json!({"hook_event_name": "PermissionRequest", "tool_name": "Bash",
                              "tool_input": {"command": "ls"}})
            .to_string();
            let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            write!(
                stream,
                "POST /hook/{session} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            let mut answer = String::new();
            stream.read_to_string(&mut answer).unwrap();
            answer
        });
        let limit = Instant::now() + Duration::from_secs(15);
        while !agent.is_finished() {
            assert!(Instant::now() < limit);
            let _ = app.drain_agent_hooks();
            assert_eq!(state(&mut app), CompanionState::Thinking);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(agent.join().unwrap().contains("allow"));

        // What the user must answer does show.
        let (_, event) = asked(session, true);
        let _ = app.apply_hook_event(event);
        assert_eq!(state(&mut app), CompanionState::NeedsApproval);
    }

    #[test]
    fn denying_one_of_two_requests_still_needs_the_user() {
        let (mut app, session, _dir) = app();
        load(&mut app);
        let (first, event) = asked(session, true);
        let _ = app.apply_hook_event(event);
        let (second, event) = asked(session, true);
        let _ = app.apply_hook_event(event);
        app.companion_denied(first);
        assert_eq!(state(&mut app), CompanionState::NeedsApproval);
        let _ = app.apply_hook_event(HookEvent::Settled { id: first });
        app.companion_denied(second);
        assert_eq!(state(&mut app), CompanionState::Thinking);
        assert!(!app.decide_ask(second, &Decision::Allow), "nobody listens");
    }

    #[test]
    fn hidden_window_does_not_acknowledge_and_tiny_area_is_non_negative() {
        let (mut app, session, _dir) = app();
        load(&mut app);
        app.window_size = iced::Size::new(0.0, 20.0);
        let area = app.companion_area();
        assert_eq!(area.width, 0.0);
        assert_eq!(area.height, 0.0);

        // Even while OS focus has not dropped yet, a hidden window must not acknowledge results.
        app.window_focused = true;
        app.window_hidden = true;
        app.companion.hook(session, CompanionEvent::Stop);
        assert_eq!(state(&mut app), CompanionState::Finished);
        app.window_hidden = false;
        // Focusing the tab once visible acknowledges it.
        app.companion.observe(
            [(
                session,
                crate::agent_look::AgentLook::Finished { seen: false },
                orbit_core::WaitReason::Finished,
            )]
            .into_iter(),
            Some(session),
        );
        assert_eq!(app.companion.snapshot().state, CompanionState::Idle);
    }
}
