//! Tela "Worktrees" ([`crate::worktrees_panel`]) ligada às abas e aos agentes abertos.

use crate::worktrees_panel::{self, Outcome, TabHere};

use super::*;

impl OrbitApp {
    pub(super) fn open_worktrees(&mut self) -> Task<Message> {
        self.palette.close();
        self.git.close();
        let dir = self
            .active_session_id()
            .and_then(|sid| self.session_ref(sid))
            .map(|s| s.cwd.clone())
            .filter(|cwd| orbit_core::worktree_setup::main_repo_root(cwd).is_some())
            .or_else(|| self.active_workspace().map(|w| w.cwd.clone()));
        let task = self.worktrees.open(dir).map(Message::Worktrees);
        self.sync_terminal_focus();
        task
    }

    pub(super) fn handle_worktrees(&mut self, msg: worktrees_panel::Msg) -> Task<Message> {
        let (outcome, task) = self.worktrees.update(msg);
        let task = task.map(Message::Worktrees);
        match outcome {
            Outcome::None => {}
            Outcome::Closed => self.sync_terminal_focus(),
            Outcome::OpenUrl(url) => self.open_web_url(&url, true),
            Outcome::OpenTab(path) => {
                self.worktrees.close();
                match self.tabs_in(&path).first() {
                    Some(tab) => self.focus_session_anywhere(tab.session),
                    None => self.open_new_tab_in_dir(SessionKind::Shell, path),
                }
                self.sync_terminal_focus();
            }
            // Pela fila o pedido espera o agente ficar livre e não atropela uma pergunta aberta.
            Outcome::Ask(session, text) => {
                let workspace = self
                    .workspaces
                    .iter()
                    .find(|w| w.sessions.iter().any(|s| s.id == session))
                    .map(|w| w.id);
                self.worktrees.close();
                self.sync_terminal_focus();
                if let Some(workspace) = workspace {
                    self.block_notice = Some(self.queue_request(workspace, session, &text));
                    return Task::batch([task, self.run_queue()]);
                }
            }
            Outcome::CloseTabs(path) => {
                for tab in self.tabs_in(&path) {
                    self.close_exited_session(tab.session);
                }
                return Task::batch([task, self.worktrees.remove().map(Message::Worktrees)]);
            }
        }
        task
    }

    /// Abas, de qualquer projeto, que estão dentro de `path`.
    pub(super) fn tabs_in(&self, path: &Path) -> Vec<TabHere> {
        tabs_under(&self.tab_folders(), path)
    }

    /// Todas as abas com a pasta de cada uma, já resolvida.
    pub(super) fn tab_folders(&self) -> Vec<(PathBuf, TabHere)> {
        self.workspaces
            .iter()
            .flat_map(|w| w.sessions.iter())
            .map(|s| {
                let tab = TabHere {
                    session: s.id,
                    title: self.session_tab_title(s.id),
                    agent: self
                        .agent_trackers
                        .get(&s.id)
                        .is_some_and(|t| !t.status().is_exited()),
                    busy: self.agent_trackers.contains_key(&s.id)
                        && self.agent_status(s.id) == AgentStatus::Running,
                };
                (real_path(&s.cwd), tab)
            })
            .collect()
    }

    pub(super) fn view_worktrees(&self) -> Element<'_, Message> {
        let folders = self.tab_folders();
        self.worktrees
            .view(&|path| tabs_under(&folders, path), self.active_tokens)
            .map(Message::Worktrees)
    }
}

fn real_path(path: &Path) -> PathBuf {
    dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

pub(super) fn tabs_under(folders: &[(PathBuf, TabHere)], path: &Path) -> Vec<TabHere> {
    let root = real_path(path);
    folders
        .iter()
        .filter(|(dir, _)| dir.starts_with(&root))
        .map(|(_, tab)| tab.clone())
        .collect()
}
