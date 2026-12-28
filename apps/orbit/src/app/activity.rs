//! What the desktop app tells the activity recorder. Only facts leave the UI thread: git, diffs
//! and the file on disk belong to the recorder.

use orbit_host::activity::ActivityFact;

use super::*;

impl OrbitApp {
    /// An agent stopped: counts one turn when a request was open in its tab.
    pub(super) fn count_turn(&mut self, sid: SessionId) {
        if !self.turns.finished(sid) {
            return;
        }
        if let Some(session) = self.session_ref(sid) {
            self.activity.record(ActivityFact::TurnFinished {
                session: sid,
                cwd: session.cwd.clone(),
            });
        }
    }

    /// Every editor save goes through here; `before` is the previously saved text.
    pub(super) fn editor_saved(&mut self, id: FileId, before: String) {
        let Some(doc) = self.editors.get(&id) else {
            return;
        };
        let path = doc.path.clone();
        if self.activity.enabled() && before != doc.saved_text() {
            self.activity.record(ActivityFact::EditorSave {
                path: path.clone(),
                folder: self.active_workspace_root(),
                before,
                after: doc.saved_text().to_string(),
            });
        }
        self.note_editor_save(Some(path));
    }
}
