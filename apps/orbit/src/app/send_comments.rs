//! Manda os comentários do diff ([`crate::diff_comments`]) para um agente aberto na pasta do
//! repositório, ou para um novo.

use orbit_host::queue::screen_asks_choice;

use crate::diff_comments::{self, Target};

use super::*;

impl OrbitApp {
    /// Comentário feito no painel Git ou na área de Git do repositório em `root`.
    pub(super) fn diff_comment(
        &mut self,
        root: Option<PathBuf>,
        msg: diff_comments::Msg,
    ) -> Task<Message> {
        let Some(root) = root else {
            return Task::none();
        };
        if matches!(msg, diff_comments::Msg::Send) {
            return self.send_diff_comments(&root);
        }
        let focus = self.git_view.comments.update(&root, msg);
        self.refresh_comment_targets(Some(root));
        if focus {
            iced::widget::text_input::focus(diff_comments::input_id())
        } else {
            Task::none()
        }
    }

    /// Relê os agentes que podem receber os comentários; não faz nada sem comentários.
    pub(super) fn refresh_comment_targets(&mut self, root: Option<PathBuf>) {
        let Some(root) = root.filter(|r| self.git_view.comments.count(r) > 0) else {
            return;
        };
        let mut targets: Vec<Target> = self
            .workspaces
            .iter()
            .flat_map(|w| w.sessions.iter())
            .filter(|s| self.host.contains(s.id))
            .filter(|s| s.custom_agent.is_some() || self.session_active_agent(s.id).is_some())
            .filter(|s| repo_root_of(&s.cwd).is_some_and(|r| same_dir(&r, &root)))
            .map(|s| Target {
                session: Some(s.id),
                label: self.session_tab_title(s.id),
            })
            .collect();
        if let Some(kind) = self.first_available_agent() {
            targets.push(Target {
                session: None,
                label: trf("Novo agente ({name})", &[("name", &kind.tab_title())]),
            });
        }
        self.git_view.comments.set_targets(targets);
    }

    pub(super) fn first_available_agent(&self) -> Option<AgentKind> {
        self.detected_agents
            .iter()
            .find(|a| a.is_available())
            .map(|a| a.kind)
    }

    fn send_diff_comments(&mut self, root: &Path) -> Task<Message> {
        // Um agente pode ter fechado desde o último desenho.
        self.refresh_comment_targets(Some(root.to_path_buf()));
        let Some(target) = self.git_view.comments.target().cloned() else {
            return Task::none();
        };
        let dir = match target.session {
            Some(sid) => self.session_ref(sid).map(|s| s.cwd.clone()),
            None => Some(root.to_path_buf()),
        };
        if let Some(sid) = target.session {
            // Enter numa pergunta aberta responderia a ela no lugar da pessoa.
            if self.session_credential_prompt(sid).is_some() || self.agent_asks_choice(sid) {
                let text = trf(
                    "{name} está com uma pergunta aberta. Responda a ela e mande os comentários depois.",
                    &[("name", &target.label)],
                );
                self.comment_notice(text, true);
                return Task::none();
            }
        }
        let same = dir.as_deref().filter(|d| same_dir(d, root)).map(|_| root);
        let Some(text) = self
            .git_view
            .comments
            .message(root, same.or(dir.as_deref()))
        else {
            return Task::none();
        };
        let sent = self.git_view.comments.count(root);
        let task = match target.session {
            Some(sid) => self.submit_to_agent(sid, &text),
            None => {
                let Some(sid) = self
                    .first_available_agent()
                    .and_then(|kind| self.launch_agent_at(kind, Some(root.to_path_buf())))
                else {
                    // `launch_agent_at` já disse por quê; os comentários ficam.
                    return Task::none();
                };
                self.git.close();
                self.pending_agent_input
                    .insert(sid, (bracketed_paste_submit(&text), Instant::now()));
                self.sync_terminal_focus();
                Task::none()
            }
        };
        self.git_view.comments.clear(root);
        let text = if sent == 1 {
            trf("Comentário enviado: {name}", &[("name", &target.label)])
        } else {
            trf(
                "{n} comentários enviados: {name}",
                &[("n", &sent), ("name", &target.label)],
            )
        };
        self.comment_notice(text, false);
        task
    }

    /// Mostra o aviso onde a pessoa está olhando: no painel, na área de Git ou na janela.
    fn comment_notice(&mut self, text: String, is_error: bool) {
        if self.git.is_open() {
            self.git.show_notice(text, is_error);
        } else if self.git_tab_active() {
            self.git_view.set_notice(text, is_error);
        } else {
            self.block_notice = Some(text);
        }
    }

    /// Cola o texto no agente e aperta Enter um instante depois, no compasso do celular.
    pub(super) fn submit_to_agent(&mut self, sid: SessionId, text: &str) -> Task<Message> {
        let mode = self
            .terminals
            .get(&sid)
            .map(|t| t.emulator().mode())
            .unwrap_or_default();
        if let Some(term) = self.terminals.get_mut(&sid) {
            term.scroll_to_bottom();
            term.clear_selection();
        }
        if let Some(tracker) = self.agent_trackers.get_mut(&sid) {
            tracker.on_user_input();
        }
        let pasted = encode_paste(text, mode);
        let mut tasks = Vec::new();
        for data in [String::from_utf8_lossy(&pasted).as_ref(), "\r"] {
            let plan = self.remote_input.input(sid, data, Instant::now());
            tasks.push(self.run_remote_input_plan(sid, plan));
        }
        Task::batch(tasks)
    }

    /// O agente mostra uma pergunta com opções na tela.
    pub(super) fn agent_asks_choice(&self, sid: SessionId) -> bool {
        screen_asks_choice(&self.agent_screen(sid))
    }

    /// A tela do agente, sem o histórico; vazia se a aba não tem terminal.
    pub(super) fn agent_screen(&self, sid: SessionId) -> String {
        self.terminals
            .get(&sid)
            .map(|t| t.emulator().screen_snapshot(0))
            .unwrap_or_default()
    }
}

/// Pasta com `.git` (repositório ou worktree) que contém `dir`.
pub(super) fn repo_root_of(dir: &Path) -> Option<PathBuf> {
    dir.ancestors()
        .find(|d| d.join(".git").exists())
        .map(Path::to_path_buf)
}

pub(super) fn same_dir(a: &Path, b: &Path) -> bool {
    a == b
        || matches!(
            (std::fs::canonicalize(a), std::fs::canonicalize(b)),
            (Ok(a), Ok(b)) if a == b
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_belongs_to_the_closest_repository_or_worktree() {
        let tmp = std::env::temp_dir().join(format!("orbit-comentarios-{}", uuid::Uuid::new_v4()));
        let repo = tmp.join("repo");
        let worktree = repo.join(".worktrees/tarefa");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(repo.join("src")).unwrap();
        std::fs::create_dir_all(worktree.join("src")).unwrap();
        // Numa worktree, `.git` é um arquivo.
        std::fs::write(worktree.join(".git"), "gitdir: x").unwrap();
        assert_eq!(repo_root_of(&repo.join("src")), Some(repo.clone()));
        assert_eq!(repo_root_of(&worktree.join("src")), Some(worktree.clone()));
        assert!(same_dir(&repo, &repo.join("src/..")));
        assert!(!same_dir(&repo, &worktree));
        let _ = std::fs::remove_dir_all(tmp);
    }
}
