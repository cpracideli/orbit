use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub type WorkspaceId = Uuid;
pub type SessionId = Uuid;
pub type BlockId = Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SessionKind {
    Shell,
    Agent,
}

impl SessionKind {
    pub fn badge(self) -> &'static str {
        match self {
            Self::Shell => "SH",
            Self::Agent => "AG",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BlockStatus {
    Pending,
    Running,
    Succeeded,
    Failed(i32),
}

impl BlockStatus {
    pub fn label(self) -> String {
        match self {
            Self::Pending => "PENDING".to_string(),
            Self::Running => "RUNNING".to_string(),
            Self::Succeeded => "OK".to_string(),
            Self::Failed(code) => format!("EXIT {code}"),
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed(_))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandBlock {
    pub id: BlockId,
    pub command: String,
    pub output: String,
    pub status: BlockStatus,
    pub exit_code: Option<i32>,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

impl CommandBlock {
    pub fn new(command: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            command: command.into(),
            output: String::new(),
            status: BlockStatus::Running,
            exit_code: None,
            started_at: Utc::now(),
            finished_at: None,
        }
    }

    pub fn pending(command: impl Into<String>) -> Self {
        let mut block = Self::new(command);
        block.status = BlockStatus::Pending;
        block
    }

    pub fn append_output(&mut self, chunk: &str) {
        self.output.push_str(chunk);
    }

    pub fn mark_running(&mut self) {
        self.status = BlockStatus::Running;
    }

    pub fn finish(&mut self, exit_code: Option<i32>) {
        self.exit_code = exit_code;
        self.status = match exit_code {
            Some(0) | None => BlockStatus::Succeeded,
            Some(code) => BlockStatus::Failed(code),
        };
        self.finished_at = Some(Utc::now());
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub id: SessionId,
    pub workspace_id: WorkspaceId,
    pub title: String,
    pub kind: SessionKind,
    pub cwd: PathBuf,
    pub blocks: Vec<CommandBlock>,
    pub active_block_id: Option<BlockId>,
    pub created_at: DateTime<Utc>,
}

impl Session {
    pub fn new(
        workspace_id: WorkspaceId,
        title: impl Into<String>,
        kind: SessionKind,
        cwd: impl Into<PathBuf>,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            workspace_id,
            title: title.into(),
            kind,
            cwd: cwd.into(),
            blocks: Vec::new(),
            active_block_id: None,
            created_at: Utc::now(),
        }
    }

    pub fn start_block(&mut self, command: impl Into<String>) -> BlockId {
        let block = CommandBlock::new(command);
        let id = block.id;
        self.blocks.push(block);
        self.active_block_id = Some(id);
        id
    }

    pub fn active_block_mut(&mut self) -> Option<&mut CommandBlock> {
        let active_id = self.active_block_id?;
        self.blocks.iter_mut().find(|b| b.id == active_id)
    }

    pub fn append_output(&mut self, chunk: &str) {
        if chunk.is_empty() {
            return;
        }

        if let Some(block) = self.active_block_mut() {
            block.append_output(chunk);
            return;
        }

        let id = self.start_block("Session output");
        if let Some(block) = self.blocks.iter_mut().find(|b| b.id == id) {
            block.append_output(chunk);
        }
    }

    pub fn finish_active_block(&mut self, exit_code: Option<i32>) {
        if let Some(block) = self.active_block_mut() {
            block.finish(exit_code);
        }
        self.active_block_id = None;
    }

    pub fn clear_blocks(&mut self) {
        self.blocks.clear();
        self.active_block_id = None;
    }

    pub fn apply_event(&mut self, event: &OrbitEvent) {
        match event {
            OrbitEvent::PromptStarted { session_id } if *session_id == self.id => {
                if let Some(block) = self.active_block_mut() {
                    if !block.status.is_terminal() && !block.output.is_empty() {
                        block.finish(None);
                    }
                }
            }
            OrbitEvent::CommandStarted {
                session_id,
                block_id,
                command,
            } if *session_id == self.id => {
                let mut block = CommandBlock::new(command.clone());
                block.id = *block_id;
                self.blocks.push(block);
                self.active_block_id = Some(*block_id);
            }
            OrbitEvent::CommandOutput {
                session_id,
                block_id,
                text,
            } if *session_id == self.id => {
                if let Some(target_id) = block_id {
                    if let Some(block) = self.blocks.iter_mut().find(|b| b.id == *target_id) {
                        block.append_output(text);
                        return;
                    }
                }
                self.append_output(text);
            }
            OrbitEvent::CommandFinished {
                session_id,
                block_id,
                exit_code,
            } if *session_id == self.id => {
                if let Some(target_id) = block_id {
                    if let Some(block) = self.blocks.iter_mut().find(|b| b.id == *target_id) {
                        block.finish(*exit_code);
                    }
                    if self.active_block_id == Some(*target_id) {
                        self.active_block_id = None;
                    }
                } else {
                    self.finish_active_block(*exit_code);
                }
            }
            OrbitEvent::SessionExited {
                session_id,
                exit_code,
            } if *session_id == self.id => {
                self.finish_active_block(*exit_code);
            }
            OrbitEvent::SessionError {
                session_id,
                message,
            } if *session_id == self.id => {
                self.append_output(&format!("\n[error] {message}\n"));
                self.finish_active_block(Some(1));
            }
            _ => {}
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    pub id: WorkspaceId,
    pub name: String,
    pub cwd: PathBuf,
    pub sessions: Vec<Session>,
    pub created_at: DateTime<Utc>,
}

impl Workspace {
    pub fn new(name: impl Into<String>, cwd: impl Into<PathBuf>) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            cwd: cwd.into(),
            sessions: Vec::new(),
            created_at: Utc::now(),
        }
    }

    pub fn add_session(&mut self, title: impl Into<String>, kind: SessionKind) -> SessionId {
        let session = Session::new(self.id, title, kind, self.cwd.clone());
        let id = session.id;
        self.sessions.push(session);
        id
    }

    pub fn session(&self, id: SessionId) -> Option<&Session> {
        self.sessions.iter().find(|s| s.id == id)
    }

    pub fn session_mut(&mut self, id: SessionId) -> Option<&mut Session> {
        self.sessions.iter_mut().find(|s| s.id == id)
    }

    pub fn remove_session(&mut self, id: SessionId) -> Option<Session> {
        let pos = self.sessions.iter().position(|s| s.id == id)?;
        Some(self.sessions.remove(pos))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrbitEvent {
    PromptStarted {
        session_id: SessionId,
    },
    CommandStarted {
        session_id: SessionId,
        block_id: BlockId,
        command: String,
    },
    CommandOutput {
        session_id: SessionId,
        block_id: Option<BlockId>,
        text: String,
    },
    CommandFinished {
        session_id: SessionId,
        block_id: Option<BlockId>,
        exit_code: Option<i32>,
    },
    SessionExited {
        session_id: SessionId,
        exit_code: Option<i32>,
    },
    SessionError {
        session_id: SessionId,
        message: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_creates_and_tracks_sessions() {
        let mut ws = Workspace::new("orbit", "/tmp/orbit");
        let shell_id = ws.add_session("Main Shell", SessionKind::Shell);
        let agent_id = ws.add_session("Code Agent", SessionKind::Agent);

        assert_eq!(ws.sessions.len(), 2);
        assert_eq!(ws.session(shell_id).unwrap().kind, SessionKind::Shell);
        assert_eq!(ws.session(agent_id).unwrap().kind, SessionKind::Agent);
        assert_eq!(
            ws.session(shell_id).unwrap().cwd,
            PathBuf::from("/tmp/orbit")
        );

        let removed = ws.remove_session(shell_id);
        assert!(removed.is_some());
        assert_eq!(ws.sessions.len(), 1);
        assert!(ws.session(shell_id).is_none());
        assert!(ws.remove_session(shell_id).is_none());
    }

    #[test]
    fn command_block_status_transitions() {
        let mut block = CommandBlock::pending("cargo test");
        assert_eq!(block.status, BlockStatus::Pending);
        assert!(!block.status.is_terminal());

        block.mark_running();
        assert_eq!(block.status, BlockStatus::Running);
        block.append_output("running 3 tests\n");
        assert_eq!(block.output, "running 3 tests\n");

        block.finish(Some(0));
        assert_eq!(block.status, BlockStatus::Succeeded);
        assert_eq!(block.exit_code, Some(0));
        assert!(block.finished_at.is_some());

        let mut failed = CommandBlock::new("false");
        failed.finish(Some(1));
        assert_eq!(failed.status, BlockStatus::Failed(1));
        assert_eq!(failed.status.label(), "EXIT 1");
    }

    #[test]
    fn session_applies_orbit_events_in_order() {
        let ws_id = Uuid::new_v4();
        let mut session = Session::new(ws_id, "Shell 1", SessionKind::Shell, "/tmp");
        let block_id = Uuid::new_v4();

        session.apply_event(&OrbitEvent::CommandStarted {
            session_id: session.id,
            block_id,
            command: "echo hello".to_string(),
        });
        session.apply_event(&OrbitEvent::CommandOutput {
            session_id: session.id,
            block_id: Some(block_id),
            text: "hello\n".to_string(),
        });
        session.apply_event(&OrbitEvent::CommandFinished {
            session_id: session.id,
            block_id: Some(block_id),
            exit_code: Some(0),
        });

        assert_eq!(session.blocks.len(), 1);
        assert_eq!(session.blocks[0].command, "echo hello");
        assert_eq!(session.blocks[0].output, "hello\n");
        assert_eq!(session.blocks[0].status, BlockStatus::Succeeded);
        assert_eq!(session.active_block_id, None);
    }

    #[test]
    fn session_ignores_events_for_other_sessions() {
        let mut session = Session::new(Uuid::new_v4(), "Shell 1", SessionKind::Shell, "/tmp");
        let other_session_id = Uuid::new_v4();

        session.apply_event(&OrbitEvent::CommandOutput {
            session_id: other_session_id,
            block_id: None,
            text: "should not appear".to_string(),
        });

        assert!(session.blocks.is_empty());
    }

    #[test]
    fn session_creates_implicit_block_for_unscoped_output() {
        let mut session = Session::new(Uuid::new_v4(), "Shell 1", SessionKind::Shell, "/tmp");
        session.append_output("Welcome to shell\n");

        assert_eq!(session.blocks.len(), 1);
        assert_eq!(session.blocks[0].command, "Session output");
        assert_eq!(session.blocks[0].output, "Welcome to shell\n");
    }
}
