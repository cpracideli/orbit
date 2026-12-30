//! What the desktop app tells the activity recorder. Only facts leave the UI thread: git, diffs
//! and the file on disk belong to the recorder.

use orbit_core::agent_costs::{self, estimate, price_for};
use orbit_core::agent_usage::SessionUsage;
use orbit_host::activity::{ActivityFact, BackfillSources, DayUsage};

use super::*;

impl OrbitApp {
    /// Imports, once per installation, what happened before the record existed. Waits for the
    /// startup restore, and only hands paths to a background thread.
    pub(super) fn start_activity_backfill(&mut self) {
        if self.activity_backfill_started
            || !self.activity.enabled()
            || !self.startup_restore.is_done()
        {
            return;
        }
        self.activity_backfill_started = true;
        let mut claude_dirs: Vec<PathBuf> = self.claude_dirs.values().cloned().collect();
        claude_dirs.extend(agent_resume::claude_config_dir());
        claude_dirs.sort();
        claude_dirs.dedup();
        self.activity.backfill(BackfillSources {
            usage_history: agent_costs::history_path(self.storage.config_dir()),
            runs: self.orchestrator.history_dir.clone(),
            claude_dirs,
            tabs: self
                .workspaces
                .iter()
                .flat_map(|w| &w.sessions)
                .map(|s| (s.id, s.cwd.clone()))
                .collect(),
            folders: self
                .workspaces
                .iter()
                .map(|w| (w.name.clone(), w.cwd.clone()))
                .collect(),
        });
    }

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

    /// Records the daily tokens of an agent tab when its usage changed.
    pub(super) fn record_usage(
        &mut self,
        sid: SessionId,
        reader: &UsageReader,
        usage: &SessionUsage,
        conversation: Option<&str>,
    ) {
        if !self.activity.enabled() || self.agent_usage.get(&sid) == Some(usage) {
            return;
        }
        let Some(session) = self.session_ref(sid) else {
            return;
        };
        let cwd = session.cwd.clone();
        let transcript = match reader {
            UsageReader::Claude(reader) => reader.path().and_then(|p| p.file_stem()),
            _ => None,
        };
        if let Some(transcript) = transcript {
            // Days before the tab opened are the past of a resumed conversation.
            let opened = session
                .created_at
                .with_timezone(&chrono::Local)
                .date_naive();
            let days = usage
                .by_day
                .range(opened..)
                .map(|(day, models)| (*day, DayUsage::of_models(models)))
                .collect();
            self.activity.record(ActivityFact::Conversation {
                id: transcript.to_string_lossy().into_owned(),
                cwd,
                days,
            });
        } else {
            // Codex and Antigravity report running totals.
            let cost = self.usage_history.tab_cost(sid).map(|(usd, _)| usd);
            let cost = cost.or_else(|| {
                let price = price_for(usage.model.as_deref()?)?;
                Some(estimate(&usage.totals, price))
            });
            self.activity.record(ActivityFact::Cumulative {
                id: conversation.map_or_else(|| sid.to_string(), str::to_string),
                cwd,
                tokens: usage.totals.total(),
                cost_micros: (cost.unwrap_or(0.0) * 1e6) as u64,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_backfill_waits_for_the_restore_and_for_recording_to_be_on() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut app = OrbitApp::with_storage(OrbitStorage::new(dir.path().to_path_buf())).0;
        app.startup_restore = StartupRestore::new();
        app.activity.set_enabled(true);
        app.start_activity_backfill();
        assert!(!app.activity_backfill_started);

        app.startup_restore.mark_window_ready();
        app.startup_restore.mark_agents_ready();
        app.activity.set_enabled(false);
        app.start_activity_backfill();
        assert!(!app.activity_backfill_started);

        app.activity.set_enabled(true);
        app.start_activity_backfill();
        assert!(app.activity_backfill_started);
    }
}
