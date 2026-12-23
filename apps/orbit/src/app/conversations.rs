//! Retomar conversas dos agentes: a busca das antigas e a conversa de cada aba aberta.
//!
//! Enquanto a aba roda, o Orbit descobre qual conversa da CLI está nela e guarda o id na sessão
//! ([`orbit_core::Session::conversation`]), para reabrir o app ou a aba e continuar de onde
//! parou. No Claude Code o id da conversa é o da aba, até um `/clear` ou `/resume` trocar.

use super::*;
use crate::conversation_search::{self, Outcome};
use orbit_core::agent_conversations::{self, Conversation, SeenConversation, Sources};

impl OrbitApp {
    /// Abre (ou fecha) a busca de conversas antigas.
    pub(super) fn open_conversations(&mut self) -> Task<Message> {
        if self.conversations.is_open() {
            self.conversations.close();
            self.sync_terminal_focus();
            return Task::none();
        }
        let project = self
            .active_workspace()
            .map(|w| (w.name.clone(), w.cwd.clone()));
        let folders = self.workspaces.iter().map(|w| w.cwd.clone()).collect();
        let sources = Sources::detect(self.storage.config_dir(), folders);
        if self.palette.is_open() {
            self.palette.close();
        }
        self.agent_picker_open = false;
        let task = self.conversations.open(sources, project);
        self.sync_terminal_focus();
        task.map(Message::Conversations)
    }

    pub(super) fn handle_conversations(&mut self, msg: conversation_search::Msg) -> Task<Message> {
        let (outcome, task) = self.conversations.update(msg);
        match outcome {
            Outcome::None => {}
            Outcome::Closed => self.sync_terminal_focus(),
            Outcome::Resume(conversation) => match self.resume_conversation(&conversation) {
                Ok(()) => {
                    self.conversations.close();
                    self.sync_terminal_focus();
                }
                Err(error) => self.conversations.fail(error),
            },
        }
        task.map(Message::Conversations)
    }

    /// Id da conversa da CLI na aba, se o Orbit sabe.
    fn session_conversation(&self, session: &Session) -> Option<String> {
        session.conversation.clone().or_else(|| {
            (session.agent_kind == Some(AgentKind::Claude)).then(|| session.id.to_string())
        })
    }

    /// Conversa do Claude Code na aba: a do transcript que os painéis leem.
    pub(super) fn claude_conversation_id(&self, sid: SessionId) -> SessionId {
        self.session_ref(sid)
            .and_then(|s| s.conversation.as_deref())
            .and_then(|id| id.parse().ok())
            .unwrap_or(sid)
    }

    /// Continua `conversation` numa aba nova, ou vai para a aba em que ela já está aberta.
    fn resume_conversation(&mut self, conversation: &Conversation) -> Result<(), String> {
        let kind = conversation.agent;
        let open = self
            .workspaces
            .iter()
            .flat_map(|w| &w.sessions)
            .find(|s| {
                s.agent_kind == Some(kind)
                    && self.session_conversation(s).as_deref() == Some(conversation.id.as_str())
            })
            .map(|s| s.id);
        if let Some(sid) = open {
            self.focus_session_anywhere(sid);
            return Ok(());
        }
        let Some(binary_path) = self.agent_binary(kind) else {
            return Err(trf(
                "Agente '{name}' não encontrado no PATH",
                &[("name", &kind.binary())],
            ));
        };
        // O workspace da pasta da conversa; sem um, a aba abre no atual, na pasta dela.
        let home = self
            .workspaces
            .iter()
            .filter(|w| agent_conversations::is_within(&conversation.cwd, &w.cwd))
            .max_by_key(|w| w.cwd.as_os_str().len())
            .map(|w| w.id);
        if let Some(id) = home {
            self.active_workspace = id;
        }
        // No Claude Code a aba usa o id da conversa, se ele está livre: assim o fluxo, o custo e
        // os pedidos dela seguem como numa aba que nasceu no Orbit.
        let tab_id = (kind == AgentKind::Claude)
            .then(|| conversation.id.parse::<SessionId>().ok())
            .flatten()
            .filter(|id| self.session_ref(*id).is_none());
        let Some(ws) = self.active_workspace_mut() else {
            return Err(tr("Abra um projeto para retomar a conversa").to_string());
        };
        let created = ws.add_agent_session(kind);
        let Some(session) = ws.session_mut(created) else {
            return Err(tr("Abra um projeto para retomar a conversa").to_string());
        };
        session.cwd = conversation.cwd.clone();
        match tab_id {
            Some(id) => session.id = id,
            None => session.conversation = Some(conversation.id.clone()),
        }
        let session_id = session.id;
        // "Reabrir aba fechada" não pode trazer uma segunda aba com o mesmo id.
        self.closed_tabs.forget_session(session_id);
        // Dados de status de uma aba antiga com este id apontariam para outra conversa.
        let _ = std::fs::remove_file(agent_costs::status_file(
            self.storage.config_dir(),
            session_id,
        ));
        self.session_display_modes
            .insert(session_id, DisplayMode::Raw);
        self.init_agent_runtime(
            session_id,
            kind,
            binary_path,
            conversation.cwd.clone(),
            LaunchMode::Restore,
        );
        let ws_id = self.active_workspace;
        self.workspace_tabs
            .entry(ws_id)
            .or_default()
            .open_tab(session_id, kind.tab_title());
        self.persist_state();
        Ok(())
    }

    /// Programa do agente, procurando de novo se ele foi instalado com o Orbit aberto.
    fn agent_binary(&mut self, kind: AgentKind) -> Option<PathBuf> {
        let find = |app: &Self| {
            app.detected_agents
                .iter()
                .find(|a| a.kind == kind)
                .and_then(|a| a.resolved_path.clone())
        };
        find(self).or_else(|| {
            self.rescan_agents();
            find(self)
        })
    }

    /// Guarda a conversa que a aba está usando. `status` é a linha de status, que no Antigravity
    /// traz também o título e a pasta.
    pub(super) fn note_conversation(
        &mut self,
        sid: SessionId,
        found: Option<String>,
        status: Option<&StatusSnapshot>,
    ) {
        let Some(id) = found.filter(|id| agent_conversations::valid_id(id)) else {
            return;
        };
        let Some(session) = self.session_mut(sid) else {
            return;
        };
        let Some(kind) = session.agent_kind else {
            return;
        };
        let cwd = session.cwd.clone();
        let stored = (kind != AgentKind::Claude || id != sid.to_string()).then(|| id.clone());
        if session.conversation != stored {
            session.conversation = stored;
            if kind == AgentKind::Claude {
                // Os leitores estão presos ao transcript da conversa anterior.
                self.usage_readers.remove(&sid);
                if self.agent_flow.as_ref().is_some_and(|p| p.sid == sid) {
                    self.agent_flow = None;
                }
            }
            self.persist_state();
        }
        if kind != AgentKind::Agy {
            return;
        }
        let Some((status, title)) = status.and_then(|s| Some((s, s.conversation_title.clone()?)))
        else {
            return;
        };
        let version = (
            id.clone(),
            title.clone(),
            status.tokens.map_or(0, |t| t.total()),
        );
        if self.seen_conversations.get(&sid) == Some(&version) {
            return;
        }
        let _ = agent_conversations::remember_seen(
            self.storage.config_dir(),
            SeenConversation {
                id,
                cwd: status.cwd.as_ref().map_or(cwd, PathBuf::from),
                title,
                updated: Utc::now(),
            },
        );
        self.seen_conversations.insert(sid, version);
    }
}
