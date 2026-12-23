//! O que um celular escolhe ao abrir um agente neste computador: o modelo e uma worktree só dele.

use super::*;
use orbit_core::agent_options::{is_model_name, offered_models};
use orbit_core::remote::error_codes;

/// Um agente pedido por um celular, com a worktree que o git acabou de criar (ou não).
#[derive(Debug, Clone)]
pub struct PhoneAgent {
    device_id: String,
    workspace: WorkspaceId,
    kind: AgentKind,
    prompt: String,
    model: Option<String>,
    /// Comando de preparo escolhido para as worktrees do projeto.
    setup: Option<String>,
    made: Result<IsolatedStart, String>,
}

fn failed(code: &str, message: String) -> Vec<RemoteMessage> {
    vec![RemoteMessage::Error {
        code: code.to_string(),
        message,
    }]
}

impl OrbitApp {
    /// Modelo de Configurações > Agentes, que vale para o Claude quando ninguém escolhe outro.
    pub(super) fn default_model_for_phone(&self, kind: AgentKind) -> Option<String> {
        (kind == AgentKind::Claude)
            .then(|| self.config.claude_defaults.model.as_deref().map(str::trim))
            .flatten()
            .filter(|model| is_model_name(model))
            .map(str::to_string)
    }

    /// Os modelos da lista de "Modelo e esforço": o catálogo e os que outras abas já usam.
    pub(super) fn models_for_phone(&self, kind: AgentKind) -> Vec<String> {
        let default = self.default_model_for_phone(kind);
        let tabs = self
            .workspaces
            .iter()
            .flat_map(|w| &w.sessions)
            .filter(|s| s.agent_kind == Some(kind))
            .filter_map(|s| s.agent_options.model.as_deref());
        offered_models(kind, default.as_deref().into_iter().chain(tabs))
    }

    /// Cria a branch e a worktree, como "Isolar em worktree" faz no iniciador.
    /// [`Self::finish_isolated_for_phone`] abre o agente nela.
    pub(super) fn isolate_for_phone(
        &self,
        device_id: &str,
        workspace: WorkspaceId,
        kind: AgentKind,
        prompt: &str,
        model: Option<String>,
    ) -> Task<Message> {
        let device_id = device_id.to_string();
        let Some(cwd) = self
            .workspaces
            .iter()
            .find(|w| w.id == workspace)
            .map(|w| w.cwd.clone())
        else {
            return self.send_workspace_not_found(device_id);
        };
        let setup = self.worktree_setup_for(&cwd);
        let start = PhoneAgent {
            device_id,
            workspace,
            kind,
            prompt: prompt.to_string(),
            model,
            setup: setup.command().map(str::to_string),
            made: Err(tr("o git não respondeu").to_string()),
        };
        Task::perform(
            git_panel::run_blocking(move || {
                let made = agent_worktree::prepare(&cwd, kind, &agent_worktree::random_suffix())
                    .map_err(|e| e.to_string())?;
                orbit_core::worktree_setup::copy_files(
                    &made.isolation.repo_root,
                    &made.isolation.worktree,
                    setup.copy_text(),
                );
                Ok(made)
            }),
            move |made| {
                let mut start = start.clone();
                if let Some(made) = made {
                    start.made = made;
                }
                Message::IsolatedForPhone(Box::new(start))
            },
        )
    }

    /// Abre o agente na worktree pronta, sem tirar a pessoa do projeto em que ela está no
    /// computador. Um celular que caiu no meio ainda tem o agente que pediu; um revogado, não.
    pub(super) fn finish_isolated_for_phone(&mut self, start: PhoneAgent) -> Task<Message> {
        let device_id = start.device_id.clone();
        let paired = self.remote.devices();
        if !paired.iter().any(|d| d.device_id == device_id) {
            return Task::none();
        }
        let replies = match start.made {
            Err(message) => failed(error_codes::WORKTREE_FAILED, message),
            Ok(made) => {
                // Antes do agente, para a aba dele ficar na frente.
                if let Some(command) = &start.setup {
                    let worktree = made.isolation.worktree.clone();
                    if let Ok(shell) = self.start_remote_shell(start.workspace, Some(worktree)) {
                        self.type_worktree_setup(shell, command);
                    }
                }
                let opened = self.start_remote_agent(
                    start.workspace,
                    start.kind,
                    &start.prompt,
                    Some(made.start_dir),
                    start.model,
                );
                match opened {
                    Ok(session) => {
                        let names = self.agent_names();
                        let workspaces =
                            crate::remote::workspace_summaries(&self.workspaces, |id| {
                                let tracker = self.agent_trackers.get(&id)?;
                                Some(agent_report(tracker, names.get(&id)))
                            });
                        orbit_host::remote::agent_started(workspaces, session)
                    }
                    Err(message) => failed(error_codes::INTERNAL_ERROR, message),
                }
            }
        };
        // Numa tarefa só: a lista chega antes do aviso de que a aba abriu.
        self.run_remote_background(device_id, move || replies)
    }
}
