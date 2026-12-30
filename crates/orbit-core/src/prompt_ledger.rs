//! Prompts Orbit wrote to an agent after its plugins saw them.
//!
//! Claude Code reports every prompt through `UserPromptSubmit`, also the ones Orbit wrote. Each
//! entry lets one such report through without running the plugins again. Only hashes are kept.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::SessionId;

/// How long an entry waits for its report. A prompt sent while the agent works is only reported
/// when its turn comes.
pub const TTL: Duration = Duration::from_secs(30 * 60);
/// Most entries kept, over all sessions. The oldest leave first.
pub const CAPACITY: usize = 256;

struct Entry {
    at: Instant,
    session: SessionId,
    hash: [u8; 32],
}

/// One-shot entries by session and prompt.
#[derive(Default)]
pub struct PromptLedger {
    entries: VecDeque<Entry>,
}

impl PromptLedger {
    pub fn record(&mut self, session: SessionId, prompt: &str, now: Instant) {
        self.expire(now);
        if self.entries.len() >= CAPACITY {
            self.entries.pop_front();
        }
        self.entries.push_back(Entry {
            at: now,
            session,
            hash: hash(prompt),
        });
    }

    /// Whether `prompt` was recorded for `session`. Uses up one entry.
    pub fn take(&mut self, session: SessionId, prompt: &str, now: Instant) -> bool {
        self.expire(now);
        if !self.entries.iter().any(|e| e.session == session) {
            return false;
        }
        let hash = hash(prompt);
        self.entries
            .iter()
            .position(|e| e.session == session && e.hash == hash)
            .and_then(|at| self.entries.remove(at))
            .is_some()
    }

    pub fn forget(&mut self, session: SessionId) {
        self.entries.retain(|e| e.session != session);
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn expire(&mut self, now: Instant) {
        while self
            .entries
            .front()
            .is_some_and(|e| now.saturating_duration_since(e.at) >= TTL)
        {
            self.entries.pop_front();
        }
    }
}

/// `<pasted_content id="1a2b">` or its closing tag, alone on a line. Claude Code puts them around
/// a paste of more than one line.
fn is_paste_tag(line: &str) -> bool {
    let line = line.trim();
    line.strip_prefix("<pasted_content id=\"")
        .or_else(|| line.strip_prefix("</pasted_content id=\""))
        .and_then(|rest| rest.strip_suffix("\">"))
        .is_some_and(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric()))
}

/// SHA-256 of the prompt without what changes between the write and the report: line endings,
/// blank ends, runs of whitespace (including tabs that become spaces), control characters and the
/// tags around a paste. Word boundaries are preserved as a single space so distinct prompts like
/// `"fix a"` and `"fixa"` do not collide.
fn hash(prompt: &str) -> [u8; 32] {
    let mut hasher = Sha256::new();
    let mut utf8 = [0u8; 4];
    let mut started = false;
    let mut pending_space = false;
    for line in prompt
        .split(['\n', '\r'])
        .filter(|line| !is_paste_tag(line))
    {
        if started {
            pending_space = true;
        }
        for c in line.chars() {
            if c.is_whitespace() {
                if started {
                    pending_space = true;
                }
            } else if !c.is_control() {
                if pending_space {
                    hasher.update(b" ");
                    pending_space = false;
                }
                hasher.update(c.encode_utf8(&mut utf8).as_bytes());
                started = true;
            }
        }
    }
    hasher.finalize().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_is_used_once_and_only_by_its_session() {
        let (a, b, now) = (SessionId::new_v4(), SessionId::new_v4(), Instant::now());
        let mut ledger = PromptLedger::default();
        ledger.record(a, "go", now);
        assert!(!ledger.take(b, "go", now));
        assert!(!ledger.take(a, "stop", now));
        assert!(ledger.take(a, "go", now));
        assert!(!ledger.take(a, "go", now));
        // Two identical prompts are two entries.
        ledger.record(a, "go", now);
        ledger.record(a, "go", now);
        assert!(ledger.take(a, "go", now) && ledger.take(a, "go", now));
        assert!(ledger.is_empty());
    }

    #[test]
    fn a_prompt_matches_as_claude_code_reports_it() {
        // Captured from Claude Code 2.1.357.
        let cases = [
            ("a\tb", "a    b"),
            (
                "  two\r\nlines \n\n",
                "\n\n<pasted_content id=\"1167\">\n  two\nlines \n\n</pasted_content id=\"1167\">\n",
            ),
            (
                "fix a\n\n<semantic_context>\nfn a();\n</semantic_context>",
                "fix a\n\n\n\n<pasted_content id=\"1167\">\n<semantic_context>\nfn a();\n</semantic_context>\n</pasted_content id=\"1167\">\n",
            ),
        ];
        for (written, reported) in cases {
            assert_eq!(hash(written), hash(reported), "{written:?}");
        }
        assert_ne!(hash("fix a"), hash("fix b"));
        assert_ne!(hash("fix a"), hash("fixa"));
        assert_ne!(hash("fix a"), hash("fi xa"));
        assert_eq!(hash("a\x00b"), hash("ab"));
        assert_ne!(hash("x"), hash("x\n<pasted_content id=\"a b\">"));
    }

    #[test]
    fn entries_expire_and_are_bounded() {
        let (sid, now) = (SessionId::new_v4(), Instant::now());
        let mut ledger = PromptLedger::default();
        ledger.record(sid, "old", now);
        assert!(!ledger.take(sid, "old", now + TTL));
        assert!(ledger.is_empty());
        for i in 0..=CAPACITY {
            ledger.record(sid, &format!("p{i}"), now);
        }
        assert_eq!(ledger.len(), CAPACITY);
        assert!(!ledger.take(sid, "p0", now));
        assert!(ledger.take(sid, "p1", now));
        ledger.forget(sid);
        assert!(ledger.is_empty());
    }
}
