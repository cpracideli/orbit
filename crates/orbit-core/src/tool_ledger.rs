//! What the plugins said about the tools an agent is running.
//!
//! Claude Code reports a tool in `PreToolUse` and, if it needs permission, again in
//! `PermissionRequest`. Each entry carries the first answer to the second report. Without an entry
//! the tool was not checked, so losing one only makes the check run again. Only hashes are kept.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use crate::agent_hooks::ToolUse;
use crate::SessionId;

/// How long an entry waits. Most tools never ask for permission, so most entries end here.
pub const TTL: Duration = Duration::from_secs(10 * 60);
/// Most entries of one session. The oldest leave first.
pub const CAPACITY: usize = 128;

/// What was decided before the tool asked for permission.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Checked {
    /// Nothing against it: the usual rules apply.
    Pass,
    /// Only the user may allow it.
    Ask,
}

struct Entry {
    at: Instant,
    id: Option<String>,
    hash: [u8; 32],
    checked: Checked,
}

/// One-shot entries by session and tool call.
#[derive(Default)]
pub struct ToolLedger {
    sessions: HashMap<SessionId, VecDeque<Entry>>,
}

impl ToolLedger {
    pub fn record(&mut self, session: SessionId, tool: &ToolUse, checked: Checked, now: Instant) {
        let entries = self.sessions.entry(session).or_default();
        expire(entries, now);
        if entries.len() >= CAPACITY {
            entries.pop_front();
        }
        entries.push_back(Entry {
            at: now,
            id: tool.id.clone(),
            hash: tool.hash,
            checked,
        });
    }

    /// What was recorded for `tool`, using up one entry. `None` if it was not checked.
    ///
    /// Without an id, equal calls cannot be told apart: while one of them has to ask, all do.
    pub fn take(&mut self, session: SessionId, tool: &ToolUse, now: Instant) -> Option<Checked> {
        let entries = self.sessions.get_mut(&session)?;
        expire(entries, now);
        let same = |e: &Entry| {
            e.hash == tool.hash
                && match (&e.id, &tool.id) {
                    (Some(recorded), Some(asked)) => recorded == asked,
                    _ => true,
                }
        };
        let checked = entries.iter().filter(|e| same(e)).map(|e| e.checked).max();
        // The ones that ask stay for last.
        let used = entries
            .iter()
            .enumerate()
            .filter(|(_, e)| same(e))
            .min_by_key(|(_, e)| e.checked)
            .map(|(at, _)| at);
        if let Some(at) = used {
            entries.remove(at);
        }
        if entries.is_empty() {
            self.sessions.remove(&session);
        }
        checked
    }

    pub fn forget(&mut self, session: SessionId) {
        self.sessions.remove(&session);
    }

    pub fn len(&self) -> usize {
        self.sessions.values().map(VecDeque::len).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.sessions.is_empty()
    }
}

fn expire(entries: &mut VecDeque<Entry>, now: Instant) {
    while entries
        .front()
        .is_some_and(|e| now.saturating_duration_since(e.at) >= TTL)
    {
        entries.pop_front();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(id: Option<&str>, hash: u8) -> ToolUse {
        ToolUse {
            tool: "Bash".into(),
            input: "{}".into(),
            cut: false,
            id: id.map(str::to_string),
            hash: [hash; 32],
        }
    }

    #[test]
    fn an_entry_is_used_once_by_its_own_call() {
        let (a, b, now) = (SessionId::new_v4(), SessionId::new_v4(), Instant::now());
        let mut ledger = ToolLedger::default();
        ledger.record(a, &tool(Some("1"), 1), Checked::Pass, now);
        ledger.record(a, &tool(Some("2"), 1), Checked::Ask, now);
        assert_eq!(ledger.take(b, &tool(Some("1"), 1), now), None);
        assert_eq!(ledger.take(a, &tool(Some("3"), 1), now), None);
        // The same id with other arguments was not checked.
        assert_eq!(ledger.take(a, &tool(Some("1"), 2), now), None);
        assert_eq!(
            ledger.take(a, &tool(Some("1"), 1), now),
            Some(Checked::Pass)
        );
        assert_eq!(ledger.take(a, &tool(Some("1"), 1), now), None);
        assert_eq!(ledger.take(a, &tool(Some("2"), 1), now), Some(Checked::Ask));
        assert!(ledger.is_empty());
    }

    #[test]
    fn equal_calls_without_an_id_all_ask_if_one_does() {
        let (sid, now) = (SessionId::new_v4(), Instant::now());
        let mut ledger = ToolLedger::default();
        ledger.record(sid, &tool(Some("1"), 1), Checked::Ask, now);
        ledger.record(sid, &tool(Some("2"), 1), Checked::Pass, now);
        assert_eq!(ledger.take(sid, &tool(None, 1), now), Some(Checked::Ask));
        assert_eq!(ledger.take(sid, &tool(None, 1), now), Some(Checked::Ask));
        assert_eq!(ledger.take(sid, &tool(None, 1), now), None);
    }

    #[test]
    fn entries_expire_are_bounded_and_leave_with_the_session() {
        let (a, b, now) = (SessionId::new_v4(), SessionId::new_v4(), Instant::now());
        let mut ledger = ToolLedger::default();
        ledger.record(a, &tool(None, 1), Checked::Ask, now);
        assert_eq!(ledger.take(a, &tool(None, 1), now + TTL), None);
        assert!(ledger.is_empty());
        ledger.record(b, &tool(None, 9), Checked::Ask, now);
        for i in 0..=CAPACITY {
            ledger.record(a, &tool(Some(&i.to_string()), 1), Checked::Pass, now);
        }
        assert_eq!(ledger.len(), CAPACITY + 1, "each session has its own room");
        assert_eq!(ledger.take(a, &tool(Some("0"), 1), now), None);
        ledger.forget(a);
        assert_eq!(ledger.len(), 1);
    }
}
