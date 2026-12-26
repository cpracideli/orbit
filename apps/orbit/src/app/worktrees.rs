//! Tela "Worktrees" ([`crate::worktrees_panel`]) ligada às abas e aos agentes abertos.

use crate::worktrees_panel::{self, Outcome, TabHere};

use super::*;
use orbit_core::remote::{RemoteWorktree, RemoteWorktreeAgent, MAX_REMOTE_WORKTREES};
use orbit_core::{git, github_cli::PrState, worktree_close};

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
                let subtasks = self.orchestrator.running_worktrees();
                if subtasks.iter().any(|dir| path.ends_with(dir)) {
                    let busy = tr("Uma subtarefa do orquestrador está rodando nesta worktree. Espere ela terminar.");
                    let refused = worktrees_panel::Msg::Finished(Err(busy.to_string()));
                    let (_, task) = self.worktrees.update(refused);
                    return task.map(Message::Worktrees);
                }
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

    /// Os agentes abertos e a pasta de cada um, para [`for_phone`].
    pub(super) fn agents_by_folder(&self) -> Vec<(PathBuf, RemoteWorktreeAgent)> {
        self.workspaces
            .iter()
            .flat_map(|w| w.sessions.iter().map(move |s| (w.id, s)))
            .filter(|(_, s)| {
                self.agent_trackers
                    .get(&s.id)
                    .is_some_and(|t| !t.status().is_exited())
            })
            .map(|(workspace, s)| {
                let agent = RemoteWorktreeAgent {
                    session_id: s.id.to_string(),
                    workspace_id: workspace.to_string(),
                    title: self.session_tab_title(s.id),
                };
                (s.cwd.clone(), agent)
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

/// As worktrees do projeto em `dir` como o celular as mostra. Chama o git e a rede.
pub(super) fn for_phone(
    dir: &Path,
    workspace_id: String,
    agents: &[(PathBuf, RemoteWorktreeAgent)],
) -> RemoteMessage {
    let overview = match worktree_close::read(dir) {
        Ok(overview) => overview,
        Err(err) => {
            return RemoteMessage::WorktreesResult {
                workspace_id,
                base: None,
                worktrees: Vec::new(),
                no_prs: None,
                error: Some(err.to_string()),
            }
        }
    };
    let root = &overview.root;
    let mut works: Vec<RemoteWorktree> = overview
        .works
        .iter()
        .take(MAX_REMOTE_WORKTREES)
        .map(|work| RemoteWorktree {
            path: work.path.display().to_string(),
            branch: work.branch.clone(),
            ahead: work.ahead,
            dirty: work.dirty,
            unreadable: work.missing || work.unreadable,
            ..RemoteWorktree::default()
        })
        .collect();
    let main = git::read_status(root).ok().map(|status| RemoteWorktree {
        path: root.display().to_string(),
        branch: status.branch.head.clone(),
        main: true,
        dirty: status.entries.len(),
        ..RemoteWorktree::default()
    });
    if let Some(main) = main.filter(|m| m.branch.is_some() && m.branch != overview.base) {
        works.insert(0, main);
    }
    let mut no_prs = None;
    if overview.remote.as_ref().is_some_and(|r| r.is_github()) {
        let branches: Vec<String> = works.iter().filter_map(|w| w.branch.clone()).collect();
        match worktrees_panel::load_prs(root, &branches) {
            Ok(prs) => {
                for work in &mut works {
                    let pr = work.branch.as_ref().and_then(|b| prs.get(b));
                    // Um PR antigo já encerrado não diz nada da pasta principal.
                    work.pr = pr
                        .filter(|pr| !work.main || pr.state == PrState::Open)
                        .map(Into::into);
                }
            }
            Err(_) => no_prs = Some("cli".to_string()),
        }
    } else {
        no_prs = Some("remote".to_string());
    }
    works.retain(|work| !work.main || work.pr.is_some());
    let homes: Vec<(PathBuf, &RemoteWorktreeAgent)> = agents
        .iter()
        .filter_map(|(cwd, agent)| Some((git_home(&real_path(cwd))?, agent)))
        .collect();
    for work in &mut works {
        let path = real_path(Path::new(&work.path));
        let agent = homes.iter().find(|(home, _)| *home == path);
        work.agent = agent.map(|(_, agent)| (*agent).clone());
    }
    RemoteMessage::WorktreesResult {
        workspace_id,
        base: overview.base,
        worktrees: works,
        no_prs,
        error: None,
    }
}

/// Raiz da worktree em que `dir` está. Um agente numa worktree dentro da pasta principal é da
/// worktree, não da pasta principal.
fn git_home(dir: &Path) -> Option<PathBuf> {
    dir.ancestors()
        .find(|d| d.join(".git").exists())
        .map(Path::to_path_buf)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) {
        let out = std::process::Command::new("git")
            .current_dir(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
    }

    #[test]
    fn the_phone_gets_each_worktree_with_the_agent_that_is_in_it() {
        let base = std::env::temp_dir().join(format!("orbit-wt-phone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("loja");
        std::fs::create_dir_all(root.join("src")).unwrap();
        git(&root, &["init", "-q", "-b", "main"]);
        std::fs::write(root.join("a"), "1").unwrap();
        git(&root, &["add", "."]);
        git(&root, &["commit", "-q", "-m", "um"]);
        let tree = root.join(".worktrees/cupom");
        let tree_arg = tree.display().to_string();
        git(&root, &["worktree", "add", "-q", "-b", "cupom", &tree_arg]);
        std::fs::write(tree.join("b"), "2").unwrap();

        let agent = |id: &str| RemoteWorktreeAgent {
            session_id: id.into(),
            workspace_id: "w1".into(),
            title: id.into(),
        };
        let agents = [
            (root.join("src"), agent("na-raiz")),
            (tree.clone(), agent("na-worktree")),
        ];
        let RemoteMessage::WorktreesResult {
            base: main,
            worktrees,
            no_prs,
            error,
            ..
        } = for_phone(&root, "w1".into(), &agents)
        else {
            panic!("expected WorktreesResult");
        };
        assert_eq!((main.as_deref(), error), (Some("main"), None));
        assert_eq!(no_prs.as_deref(), Some("remote"));
        // A pasta principal só entra quando a branch dela tem um PR.
        let [work] = worktrees.as_slice() else {
            panic!("one worktree: {worktrees:?}");
        };
        assert_eq!(work.branch.as_deref(), Some("cupom"));
        assert_eq!((work.ahead, work.dirty, work.unreadable), (0, 1, false));
        assert_eq!(work.agent.as_ref().unwrap().session_id, "na-worktree");

        let RemoteMessage::WorktreesResult { error, .. } = for_phone(&base, "w1".into(), &agents)
        else {
            panic!("expected WorktreesResult");
        };
        assert!(error.is_some());
        let _ = std::fs::remove_dir_all(&base);
    }
}
