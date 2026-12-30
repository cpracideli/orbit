//! Semantic context in the app: what goes through the engine on its way to an agent, the tokens
//! that stayed out of each tab and the switches in Settings > Agents.
//!
//! The rules are in [`orbit_core::semantic_context`]. Files, Git and language servers are read
//! off the interface thread; if that takes too long the message goes as it was written.

use super::submit::{AgentPrompt, PromptSource};
use super::*;
use std::collections::VecDeque;

use orbit_core::semantic_context::{
    attaches_mentioned_files, Prepared, Request, SemanticEngine, PREPARE_DEADLINE,
};
use orbit_host::flow_runner::SemanticSetup;

/// Pastes closer than this may be read as one.
pub(super) const PASTE_GAP: std::time::Duration = std::time::Duration::from_millis(250);

#[derive(Debug, Clone)]
pub enum Msg {
    Enable(bool),
    Diagnostics(bool),
    /// A message can go to its agent.
    Ready(Box<Outgoing>),
    /// The block that follows what the user wrote.
    Block(SessionId, String),
}

#[derive(Debug, Clone)]
pub struct Outgoing {
    session: SessionId,
    source: PromptSource,
    text: String,
    prepared: Option<Prepared>,
}

#[derive(Default)]
pub(super) struct Semantic {
    engine: SemanticEngine,
    /// Tokens that were not sent in each tab.
    saved: HashMap<SessionId, u64>,
    /// Tabs with a message being prepared, and what was sent to them meanwhile.
    preparing: HashMap<SessionId, VecDeque<(String, PromptSource)>>,
}

impl Semantic {
    pub(super) fn is_preparing(&self, session: SessionId) -> bool {
        self.preparing.contains_key(&session)
    }
}

impl OrbitApp {
    pub(super) fn handle_semantic(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Enable(on) => {
                self.config.semantic_context.enabled = on;
                self.persist_config();
            }
            Msg::Diagnostics(on) => {
                self.config.semantic_context.lsp_diagnostics = on;
                self.persist_config();
            }
            Msg::Ready(ready) => return self.message_ready(*ready),
            Msg::Block(session, block) => {
                let sent = self.submit_prompt_context(session, &block);
                let waiting = self.send_waiting(session);
                return Task::batch([sent, waiting, self.held_context_sent(session)]);
            }
        }
        Task::none()
    }

    /// The engine with the language servers running now, when the user turned it on.
    fn semantic_engine(&self) -> Option<SemanticEngine> {
        if !self.config.semantic_context.enabled {
            return None;
        }
        let servers = self
            .lsp
            .iter()
            .flat_map(|(root, manager)| manager.queries().into_iter().map(|q| (root.clone(), q)))
            .collect();
        self.semantic.engine.set_servers(servers);
        Some(self.semantic.engine.clone())
    }

    /// Semantic context for a Flow run or a clean session.
    pub(super) fn semantic_setup(&self) -> Option<SemanticSetup> {
        Some(SemanticSetup {
            engine: self.semantic_engine()?,
            diagnostics: self.config.semantic_context.lsp_diagnostics,
        })
    }

    /// Sends a message the user wrote, with the semantic context when it is about code.
    pub(super) fn send_message_to_agent(
        &mut self,
        session: SessionId,
        text: String,
        source: PromptSource,
    ) -> Task<Message> {
        // Messages keep their order.
        if let Some(waiting) = self.semantic.preparing.get_mut(&session) {
            waiting.push_back((text, source));
            return Task::none();
        }
        let Some((engine, request)) = self.semantic_request(session, &text) else {
            return self.submit_agent_prompt(session, &text, source);
        };
        self.semantic.preparing.insert(session, VecDeque::new());
        let outgoing = Outgoing {
            session,
            source,
            text,
            prepared: None,
        };
        Task::perform(
            async move {
                let prepare = move || engine.prepare_within(request, PREPARE_DEADLINE);
                let prepared = tokio::task::spawn_blocking(prepare).await.ok().flatten();
                Outgoing {
                    prepared,
                    ..outgoing
                }
            },
            |ready| Message::Semantic(Msg::Ready(Box::new(ready))),
        )
    }

    /// What to ask the engine about a message, or `None` to send it as it is.
    fn semantic_request(
        &self,
        session: SessionId,
        text: &str,
    ) -> Option<(SemanticEngine, Request)> {
        // The files of a tab of an Orbit Server are on the other computer.
        if !self.host.contains(session) || !SemanticEngine::concerns(text) {
            return None;
        }
        let kind = self.session_active_agent(session)?;
        let engine = self.semantic_engine()?;
        let folder = self
            .terminals
            .get(&session)
            .and_then(|t| t.blocks().current_cwd().map(PathBuf::from))
            .or_else(|| self.session_ref(session).map(|s| s.cwd.clone()))?;
        // An agent in a worktree: the language servers follow the main folder of the project.
        let main = self
            .workspaces
            .iter()
            .find(|w| w.session(session).is_some())
            .map(|w| w.cwd.clone())
            .filter(|main| !folder.starts_with(main) || folder.join(".git").is_file());
        let health = self
            .agent_usage
            .get(&session)
            .and_then(SessionUsage::context)
            .map_or(ContextHealth::Healthy, |c| self.context_health(c));
        let request = Request {
            message: text.to_string(),
            session: Some(session.to_string()),
            folder,
            project: main,
            attaches_files: attaches_mentioned_files(kind),
            health,
            diagnostics: self.config.semantic_context.lsp_diagnostics,
            map_when_empty: false,
        };
        Some((engine, request))
    }

    fn message_ready(&mut self, ready: Outgoing) -> Task<Message> {
        let session = ready.session;
        let Some(prepared) = ready.prepared else {
            let sent = self.submit_agent_prompt(session, &ready.text, ready.source);
            return Task::batch([sent, self.send_waiting(session)]);
        };
        let report = &prepared.report;
        if report.saved_tokens > 0 {
            let open: HashSet<SessionId> = self
                .workspaces
                .iter()
                .flat_map(|w| w.sessions.iter().map(|s| s.id))
                .collect();
            self.semantic
                .saved
                .retain(|sid, _| *sid == session || open.contains(sid));
            *self.semantic.saved.entry(session).or_default() += report.saved_tokens;
            self.block_notice = Some(trf(
                "Enviado só com as assinaturas de {files}: cerca de {n} tokens a menos",
                &[
                    ("files", &report.replaced.join(", ")),
                    ("n", &agent_usage::compact_count(report.saved_tokens)),
                ],
            ));
        }
        let two_pastes = self.takes_two_pastes(session);
        let prompt = AgentPrompt::Prepared(&prepared);
        let sent = self.submit_agent_prompt(session, prompt, ready.source);
        // With two pastes, the waiting messages go after the block. Those behind a prompt the
        // plugins have go after it.
        if two_pastes || self.prompt_hooks.holds(session) {
            return sent;
        }
        Task::batch([sent, self.send_waiting(session)])
    }

    /// The messages that waited for the one just sent.
    pub(super) fn send_waiting(&mut self, session: SessionId) -> Task<Message> {
        let waiting = self.semantic.preparing.remove(&session).unwrap_or_default();
        let tasks: Vec<_> = waiting
            .into_iter()
            .map(|(text, source)| self.send_message_to_agent(session, text, source.after_waiting()))
            .collect();
        Task::batch(tasks)
    }

    /// Row of the AI popover with what stayed out of the tab on screen.
    pub(super) fn semantic_saving_label(&self) -> Option<String> {
        let saved = *self.semantic.saved.get(&self.active_session_id()?)?;
        Some(trf(
            "Contexto: ~{n} tokens a menos",
            &[("n", &agent_usage::compact_count(saved))],
        ))
    }

    pub(super) fn view_semantic_settings(
        &self,
        stacked: bool,
        density: crate::density::DensityMetrics,
    ) -> Element<'_, Message> {
        let tokens = self.active_tokens;
        let settings = self.config.semantic_context;
        let toggle = |on: bool, enabled: bool, msg: fn(bool) -> Msg| {
            iced::widget::toggler(on)
                .size(18)
                .style(crate::theme::switch)
                .spacing(0)
                .on_toggle_maybe(enabled.then_some(move |on| Message::Semantic(msg(on))))
        };
        settings_ui::group(
            tr("Contexto semântico"),
            vec![
                settings_ui::settings_row(
                    "Semantic Context Engine (LSP + Codebase Map)",
                    tr("Mensagens do compositor, da fila e do Flow levam as assinaturas, as definições e os usos do código que citam. Um arquivo citado com @ e sem mudanças no Git vai só com as assinaturas, em vez de inteiro. Sem servidor de linguagem, o Orbit lê o próprio texto."),
                    toggle(settings.enabled, true, Msg::Enable).into(),
                    stacked,
                    density,
                    tokens,
                ),
                settings_ui::settings_row(
                    tr("Injetar diagnósticos do LSP automaticamente"),
                    tr("Inclui os erros e avisos do compilador nos arquivos citados. Vale nos projetos com um arquivo aberto no editor e o servidor de linguagem ligado."),
                    toggle(settings.lsp_diagnostics, settings.enabled, Msg::Diagnostics).into(),
                    stacked,
                    density,
                    tokens,
                ),
            ],
            tokens,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_app() -> OrbitApp {
        let dir = std::env::temp_dir().join(format!("orbit-semantic-app-{}", uuid::Uuid::new_v4()));
        let (app, _startup) = OrbitApp::with_storage(OrbitStorage::new(dir.join("config")));
        app
    }

    #[test]
    fn off_by_default_and_the_switches_are_saved() {
        let mut app = test_app();
        assert!(app.semantic_setup().is_none());
        let _ = app.update(Message::Semantic(Msg::Enable(true)));
        assert!(app.semantic_setup().unwrap().diagnostics);
        let _ = app.update(Message::Semantic(Msg::Diagnostics(false)));
        assert!(!app.semantic_setup().unwrap().diagnostics);
        app.saver.flush();
        let saved = app.storage.load_config().semantic_context;
        assert_eq!((saved.enabled, saved.lsp_diagnostics), (true, false));
    }

    #[test]
    fn messages_sent_while_one_is_prepared_keep_their_order() {
        let mut app = test_app();
        let sid = SessionId::new_v4();
        app.semantic.preparing.insert(sid, VecDeque::new());
        assert!(app.semantic.is_preparing(sid));
        let _ = app.send_message_to_agent(sid, "second".into(), PromptSource::Composer);
        let _ = app.send_message_to_agent(sid, "third".into(), PromptSource::Queue);
        let waiting: Vec<_> = app.semantic.preparing[&sid].iter().cloned().collect();
        assert_eq!(
            waiting,
            [
                ("second".to_string(), PromptSource::Composer),
                ("third".to_string(), PromptSource::Queue),
            ]
        );

        let _ = app.update(Message::Semantic(Msg::Ready(Box::new(Outgoing {
            session: sid,
            source: PromptSource::Composer,
            text: "first".into(),
            prepared: Some(Prepared {
                message: "first, shorter".into(),
                report: orbit_core::semantic_context::Report {
                    replaced: vec!["a.rs".into()],
                    saved_tokens: 1_200,
                    ..Default::default()
                },
            }),
        }))));
        assert!(!app.semantic.is_preparing(sid));
        assert_eq!(app.semantic.saved[&sid], 1_200);
        assert!(app.block_notice.as_deref().unwrap().contains("a.rs"));
    }
}
