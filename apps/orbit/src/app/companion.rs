//! Ties the native companion to the app: when to load it, what it hears and where it is drawn.

use iced::{Element, Task};
use orbit_api::hooks::HookEvent;
use orbit_plugins::companion::{CompanionEvent, WaitReason};

use super::{Message, OrbitApp, STATUS_BAR_HEIGHT};
use crate::companion_panel::{Action, Msg};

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
        let focused = self.active_session_id().filter(|_| self.window_focused);
        let looks = self
            .agent_trackers
            .iter()
            .map(|(&session, tracker)| (session, tracker.into(), tracker.wait_reason()));
        self.companion.observe(looks, focused);
        task
    }

    /// Feeds an agent hook to the companion.
    pub(super) fn companion_hook(&mut self, event: &HookEvent) {
        use CompanionEvent as E;
        let (session, event) = match event {
            HookEvent::Prompt { session, .. } => (*session, E::UserPromptSubmit),
            HookEvent::Finished { session, .. } => (*session, E::Stop),
            HookEvent::Failed { session, .. } => (*session, E::StopFailure),
            HookEvent::Waiting {
                session,
                reason: orbit_core::WaitReason::Permission,
                ..
            }
            | HookEvent::Asked { session, .. } => (*session, E::PermissionRequest),
            HookEvent::Waiting {
                session,
                reason: orbit_core::WaitReason::Question,
                ..
            } => (*session, E::ScreenWaiting(WaitReason::Question)),
            HookEvent::Waiting {
                session,
                reason: orbit_core::WaitReason::Plan,
                ..
            } => (*session, E::ScreenWaiting(WaitReason::PlanApproval)),
            // The answer lets the tool run.
            HookEvent::Answered { session } => (*session, E::PreToolUse),
            _ => return,
        };
        if self.agent_trackers.contains_key(&session) {
            self.companion.hook(session, event);
        }
    }

    pub(super) fn companion_message(&mut self, message: Msg) -> Task<Message> {
        let window = self.window_size;
        match self.companion.update(message, window, STATUS_BAR_HEIGHT) {
            Some(Action::Focus(session)) => {
                self.focus_session_anywhere(session);
                Task::none()
            }
            None => Task::none(),
        }
    }

    pub(super) fn view_companion(&self) -> Option<Element<'_, Message>> {
        self.companion
            .view(
                self.active_tokens,
                self.window_size,
                STATUS_BAR_HEIGHT,
                crate::motion::reduced(),
            )
            .map(|layer| layer.map(Message::Companion))
    }
}
