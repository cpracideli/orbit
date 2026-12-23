//! Fila de pedidos ([`orbit_core::agent_queue`]) ligada aos agentes abertos: manda o próximo
//! quando um agente fica livre e acompanha até ele terminar.

use orbit_core::agent_queue::{AgentQueue, Pause, TaskState};
use orbit_core::usage_stop::{self, Held, UsageStops};

use crate::queue_panel::{self, AgentRow, Hold, QueueForm, Scene};

use super::*;

/// Um agente que não avisa quando termina precisa de ao menos este tempo num pedido para a tela
/// parada valer como fim.
const MIN_TASK_TIME: chrono::Duration = chrono::Duration::seconds(5);

/// Uso, em porcento, a partir do qual uma janela é a que parou o agente.
const FULL_WINDOW: f64 = 99.5;

/// Depois deste tempo sem tecla, a tela já mostra o que ficou no campo do agente.
const DRAFT_CHECK: chrono::Duration = chrono::Duration::seconds(2);

/// Linhas do fim da tela em que fica o campo do agente.
const PROMPT_LINES: usize = 6;

/// O campo do agente aparece na tela e não tem nada escrito.
fn prompt_is_empty(screen: &str) -> bool {
    screen
        .lines()
        .rev()
        .map(|line| line.trim_matches([' ', '\u{a0}', '│', '┃', '|']))
        .filter(|line| !line.is_empty())
        .take(PROMPT_LINES)
        .find(|line| line.starts_with(['❯', '›']))
        .is_some_and(|line| line.chars().count() == 1)
}

#[derive(Default)]
pub(crate) struct QueueState {
    pub list: AgentQueue,
    pub form: QueueForm,
    /// Agentes parados no limite de uso.
    pub stops: UsageStops,
}

impl OrbitApp {
    pub(super) fn open_queue(&mut self) -> Task<Message> {
        self.palette.close();
        self.agent_picker_open = false;
        self.agent_inbox_open = false;
        self.queue.form.open = true;
        // Quem abre a fila olhando para um agente costuma querer mandar para ele.
        if self.queue.form.editing.is_none() && self.queue.form.text().is_empty() {
            self.queue.form.target = self
                .active_session_id()
                .filter(|sid| self.agent_trackers.contains_key(sid));
        }
        self.sync_terminal_focus();
        focus_last_editor()
    }

    fn close_queue(&mut self) {
        self.queue.form.open = false;
        self.sync_terminal_focus();
    }

    pub(super) fn save_queue(&mut self) {
        if let Err(err) = self.queue.list.save(self.storage.config_dir()) {
            self.block_notice = Some(trf(
                "Não foi possível guardar a fila: {err}",
                &[("err", &err)],
            ));
        }
    }

    pub(super) fn handle_queue(&mut self, msg: queue_panel::Msg) -> Task<Message> {
        use queue_panel::Msg;
        match msg {
            Msg::Noop => {}
            Msg::Close => self.close_queue(),
            Msg::Input(action) => self.queue.form.content.perform(action),
            Msg::Pick(target) => self.queue.form.target = target.session,
            Msg::Add => {
                let (text, target) = (self.queue.form.text(), self.queue.form.target);
                let done = match self.queue.form.editing {
                    Some(id) => self.queue.list.edit(id, &text, target),
                    None => self
                        .queue
                        .list
                        .add(self.active_workspace, &text, target)
                        .is_some(),
                };
                if done {
                    self.queue.form.clear();
                    self.save_queue();
                    return Task::batch([self.run_queue(), focus_last_editor()]);
                }
                if self.queue.form.editing.is_some() && !text.is_empty() {
                    // Saiu para um agente enquanto era corrigido: não perde o texto.
                    self.queue.form.editing = None;
                }
            }
            Msg::Edit(id) => {
                if let Some(task) = self.queue.list.task(id) {
                    self.queue.form.edit(task);
                    return focus_last_editor();
                }
            }
            Msg::CancelEdit => self.queue.form.clear(),
            Msg::Remove(id) => self.remove_queued(id),
            Msg::Shift(id, up) => {
                self.queue.list.shift(id, up);
                self.save_queue();
            }
            Msg::ClearDone => self.queue.list.clear_done(),
            Msg::TogglePause => {
                let pause = match self.queue.list.pause() {
                    Some(_) => None,
                    None => Some(Pause::Asked),
                };
                self.queue.list.set_pause(pause);
                return self.run_queue();
            }
            Msg::Jump(session) => {
                self.close_queue();
                self.focus_session_anywhere(session);
            }
            Msg::OpenAgent => {
                self.close_queue();
                self.open_agent_picker();
            }
        }
        Task::none()
    }

    pub(super) fn remove_queued(&mut self, id: orbit_core::agent_queue::TaskId) {
        self.queue.list.remove(id);
        if self.queue.form.editing == Some(id) {
            self.queue.form.clear();
        }
        self.save_queue();
    }

    /// Põe um pedido na fila de um agente e devolve o aviso para a pessoa.
    pub(super) fn queue_request(
        &mut self,
        workspace: WorkspaceId,
        session: SessionId,
        text: &str,
    ) -> String {
        self.queue.list.add(workspace, text, Some(session));
        self.save_queue();
        let name = self.session_tab_title(session);
        if self.queue.list.pause().is_some() {
            trf(
                "Pedido na fila de {name}. A fila está pausada.",
                &[("name", &name)],
            )
        } else {
            trf(
                "Pedido na fila de {name}. Sai quando o agente estiver livre.",
                &[("name", &name)],
            )
        }
    }

    /// O agente avisou que terminou.
    pub(super) fn queue_finished(&mut self, session: SessionId) {
        self.queue.list.finish(session, Utc::now());
        if self.is_claude(session) {
            self.queue.stops.worked(session);
        }
    }

    /// O agente parou por um erro. No limite de uso ele volta sozinho, então o pedido continua
    /// com ele; nos outros casos a fila pausa em seguida, como numa interrupção.
    pub(super) fn queue_failed(&mut self, session: SessionId, message: Option<&str>) {
        let Some(scope) = message.and_then(usage_stop::limit_scope) else {
            return;
        };
        self.queue.stops.stopped(session, scope, Utc::now());
        let waits =
            self.queue.list.waiting_count() > 0 || self.queue.list.running_on(session).is_some();
        if waits && self.queue.list.pause().is_none() {
            self.block_notice = Some(trf(
                "{name} chegou ao limite de uso. A fila continua quando ele voltar.",
                &[("name", &self.session_tab_title(session))],
            ));
        }
    }

    fn is_claude(&self, session: SessionId) -> bool {
        self.session_active_agent(session) == Some(AgentKind::Claude)
    }

    /// Completa as paradas com o horário que a conta informou: a janela cheia que volta por
    /// último.
    fn find_limit_reset(&mut self) {
        if !self.queue.stops.wants_reset() {
            return;
        }
        let (five_hour, week) =
            crate::costs_panel::live_windows(&self.usage_history, AgentKind::Claude, Utc::now());
        let reset = [five_hour, week]
            .into_iter()
            .flatten()
            .filter(|w| w.used_percent >= FULL_WINDOW)
            .filter_map(|w| w.resets_at)
            .max();
        if let Some(reset) = reset {
            self.queue.stops.set_reset(reset);
        }
    }

    /// O limite de uso que segura esta aba.
    pub(super) fn usage_hold(&self, session: SessionId) -> Option<Held> {
        self.is_claude(session)
            .then(|| self.queue.stops.holding(session, Utc::now()))
            .flatten()
    }

    /// Há pedido rodando ou algum agente aberto que pode receber o próximo.
    pub(super) fn queue_is_active(&self) -> bool {
        let list = &self.queue.list;
        let running =
            |t: &orbit_core::agent_queue::QueueTask| matches!(t.state, TaskState::Running { .. });
        list.tasks().iter().any(running)
            || (list.waiting_count() > 0
                && list.pause().is_none()
                && self
                    .agent_trackers
                    .values()
                    .any(|t| !t.status().is_exited()))
    }

    /// Fecha o que terminou e manda o próximo para quem está livre.
    pub(super) fn run_queue(&mut self) -> Task<Message> {
        self.find_limit_reset();
        self.settle_queue();
        if self.queue.list.pause().is_some() || self.queue.list.waiting_count() == 0 {
            return Task::none();
        }
        let agents: Vec<(WorkspaceId, SessionId)> = self
            .workspaces
            .iter()
            .flat_map(|w| w.sessions.iter().map(move |s| (w.id, s.id)))
            .collect();
        let mut tasks = Vec::new();
        for (workspace, session) in agents {
            if self.next_queued(workspace, session).is_none() {
                continue;
            }
            self.check_draft(session);
            let Some(next) = self.next_queued(workspace, session) else {
                continue;
            };
            // O que está sendo corrigido na tela espera a pessoa salvar.
            if self.queue.form.editing == Some(next.id) {
                continue;
            }
            if !self.agent_trackers.contains_key(&session) || self.agent_hold(session).is_some() {
                continue;
            }
            let (id, text) = (next.id, next.text.clone());
            self.queue.list.start(id, session, Utc::now());
            tasks.push(self.submit_to_agent(session, &text));
        }
        if !tasks.is_empty() {
            self.save_queue();
        }
        Task::batch(tasks)
    }

    /// Um agente de uma comparação trabalha numa cópia do projeto: só recebe o que é para ele.
    fn next_queued(
        &self,
        workspace: WorkspaceId,
        session: SessionId,
    ) -> Option<&orbit_core::agent_queue::QueueTask> {
        if self.race_sessions.contains(&session) {
            self.queue.list.next_only_for(session)
        } else {
            self.queue.list.next_for(workspace, session)
        }
    }

    /// Pedidos cujo agente parou sem avisar ou sumiu.
    fn settle_queue(&mut self) {
        let now = Utc::now();
        let running: Vec<(SessionId, DateTime<Utc>, bool)> = self
            .queue
            .list
            .tasks()
            .iter()
            .filter_map(|t| match t.state {
                TaskState::Running { session, since } => {
                    Some((session, since, t.text.starts_with('/')))
                }
                _ => None,
            })
            .collect();
        for (session, since, command) in running {
            let tracker = self
                .agent_trackers
                .get(&session)
                .filter(|t| !t.status().is_exited() && self.host.contains(session));
            let Some(tracker) = tracker else {
                self.interrupt_queue(session);
                continue;
            };
            if now.signed_duration_since(since) < MIN_TASK_TIME || !tracker.is_free(now) {
                continue;
            }
            // Parado no limite de uso: ele mesmo continua quando voltar.
            if self.usage_hold(session).is_some() {
                continue;
            }
            // `/clear` e `/compact` terminam sem aviso.
            if tracker.is_guided() && !command {
                // Parou sem dizer que terminou: Esc, limite de uso ou erro.
                self.interrupt_queue(session);
            } else if self.agent_hold(session).is_none() {
                self.queue.list.finish(session, now);
            }
        }
    }

    /// Confere na tela um texto que a contagem de teclas ainda dá como digitado.
    fn check_draft(&mut self, session: SessionId) {
        let quiet = |at: DateTime<Utc>| Utc::now().signed_duration_since(at) >= DRAFT_CHECK;
        let doubt = self
            .agent_trackers
            .get(&session)
            .is_some_and(|t| t.has_draft() && t.last_input_at().is_some_and(quiet));
        let empty = doubt
            && self
                .terminals
                .get(&session)
                .is_some_and(|t| prompt_is_empty(&t.emulator().screen_snapshot(0)));
        if let Some(tracker) = self.agent_trackers.get_mut(&session).filter(|_| empty) {
            tracker.forget_draft();
        }
    }

    fn interrupt_queue(&mut self, session: SessionId) {
        let name = self.session_tab_title(session);
        let after_limit = self.queue.stops.is_stopped(session);
        if self.queue.list.interrupt(session).is_some() {
            self.block_notice = Some(if after_limit {
                trf(
                    "O limite de uso voltou, mas {name} não continuou o pedido.",
                    &[("name", &name)],
                )
            } else if self.queue.list.pause() == Some(Pause::Interrupted) {
                trf(
                    "{name} parou no meio de um pedido. A fila está pausada.",
                    &[("name", &name)],
                )
            } else {
                trf(
                    "{name} parou no meio de um pedido da fila.",
                    &[("name", &name)],
                )
            });
        }
    }

    /// O que impede o agente de receber um pedido agora.
    pub(super) fn agent_hold(&self, session: SessionId) -> Option<Hold> {
        let tracker = self.agent_trackers.get(&session)?;
        if self.approvals.pending.first_of(session).is_some()
            || self.session_credential_prompt(session).is_some()
        {
            return Some(Hold::Asking);
        }
        if tracker.has_draft() {
            return Some(Hold::Draft);
        }
        // Um texto novo cancelaria a espera do próprio agente.
        if let Some(held) = self.usage_hold(session) {
            return Some(Hold::UsageLimit(held.reset));
        }
        if !tracker.is_free(Utc::now())
            || !self.host.contains(session)
            || self.pending_agent_input.contains_key(&session)
        {
            return Some(Hold::Working);
        }
        self.agent_asks_choice(session).then_some(Hold::Asking)
    }

    /// A fila como o celular a mostra.
    pub(super) fn remote_queue_state(&self) -> RemoteMessage {
        use orbit_core::remote::{RemoteQueueAgent, RemoteQueueTask, MAX_REMOTE_QUEUE};

        let secs = |at: DateTime<Utc>| at.timestamp();
        let tasks = self.queue.list.tasks().iter().take(MAX_REMOTE_QUEUE);
        let tasks = tasks.map(|t| {
            let (state, session, started_at, finished_at) = match t.state {
                TaskState::Waiting => ("waiting", None, None, None),
                TaskState::Running { session, since } => {
                    ("running", Some(session), Some(secs(since)), None)
                }
                TaskState::Done { session, since, at } => {
                    ("done", Some(session), Some(secs(since)), Some(secs(at)))
                }
            };
            RemoteQueueTask {
                id: t.id,
                workspace_id: t.workspace.to_string(),
                text: t.text.clone(),
                truncated: false,
                target: t.target.map(|s| s.to_string()),
                state: state.to_string(),
                session_id: session.map(|s| s.to_string()),
                started_at,
                finished_at,
            }
        });
        let pause = self.queue.list.pause().map(|pause| match pause {
            Pause::Asked => "asked",
            Pause::Restored => "restored",
            Pause::Interrupted => "interrupted",
        });
        let agents = self.workspaces.iter().flat_map(|w| {
            let agents = self.queue_agents(Some(w)).into_iter();
            agents.map(|agent| RemoteQueueAgent {
                session_id: agent.session.to_string(),
                workspace_id: w.id.to_string(),
                title: agent.title,
                hold: agent.hold.map(|hold| hold.code().to_string()),
                hold_until: agent.hold.and_then(Hold::until).map(secs),
            })
        });
        RemoteMessage::QueueState {
            tasks: tasks.collect(),
            pause: pause.map(str::to_string),
            agents: agents.collect(),
        }
    }

    /// Pedido vindo do celular. O erro é um de [`queue_errors`].
    pub(super) fn queue_from_phone(
        &mut self,
        workspace: WorkspaceId,
        text: &str,
        target: Option<SessionId>,
    ) -> Result<Task<Message>, &'static str> {
        use orbit_core::remote::queue_errors;

        let Some(project) = self.workspaces.iter().find(|w| w.id == workspace) else {
            return Err(queue_errors::WORKSPACE);
        };
        let agents = self.queue_agents(Some(project));
        if target.is_some_and(|sid| !agents.iter().any(|a| a.session == sid)) {
            return Err(queue_errors::TARGET);
        }
        self.queue
            .list
            .add(workspace, text, target)
            .ok_or(queue_errors::EMPTY)?;
        self.save_queue();
        Ok(self.run_queue())
    }

    /// Manda a fila a quem a acompanha pelo celular, se mudou.
    pub(super) fn publish_queue(&mut self) -> Task<Message> {
        if !self.remote.proto.queue_is_watched() {
            return Task::none();
        }
        let state = self.remote_queue_state();
        let updates = self.remote.proto.queue_notifications(&state);
        Task::batch(
            updates
                .into_iter()
                .map(|(device, message)| self.send_remote_message(device, message)),
        )
    }

    /// Agentes abertos de um projeto e o que falta para cada um receber um pedido.
    fn queue_agents(&self, ws: Option<&Workspace>) -> Vec<AgentRow> {
        let mut agents: Vec<AgentRow> = ws
            .into_iter()
            .flat_map(|w| &w.sessions)
            .filter(|s| {
                self.agent_trackers
                    .get(&s.id)
                    .is_some_and(|t| !t.status().is_exited())
            })
            .map(|s| AgentRow {
                session: s.id,
                title: self.session_tab_title(s.id),
                hold: self
                    .queue
                    .list
                    .running_on(s.id)
                    .map(|_| match self.usage_hold(s.id) {
                        Some(held) => Hold::UsageLimit(held.reset),
                        None => Hold::Working,
                    })
                    .or_else(|| self.agent_hold(s.id)),
            })
            .collect();
        queue_panel::number_repeated(&mut agents);
        agents
    }

    pub(super) fn view_queue(&self) -> Element<'_, Message> {
        let ws = self.active_workspace();
        let agents = self.queue_agents(ws);
        queue_panel::view(Scene {
            form: &self.queue.form,
            queue: &self.queue.list,
            workspace: self.active_workspace,
            project: ws.map_or("", |w| w.name.as_str()),
            agents,
            now: Utc::now(),
            tokens: self.active_tokens,
        })
        .map(Message::Queue)
    }

    /// O limite de uso, quando ele segura todos os agentes abertos: o que volta primeiro.
    fn queue_held(&self) -> Option<Held> {
        let held = self
            .agent_trackers
            .iter()
            .filter(|(_, t)| !t.status().is_exited())
            .map(|(sid, _)| self.usage_hold(*sid))
            .collect::<Option<Vec<_>>>()?;
        held.into_iter()
            .min_by_key(|h| (h.reset.is_none(), h.reset))
    }

    /// `2 na fila`, para a barra de status; `None` com a fila vazia.
    pub(super) fn queue_label(&self) -> Option<String> {
        let n = self.queue.list.waiting_count();
        (n > 0).then(|| {
            if self.queue.list.pause().is_some() {
                trf("{n} na fila, pausada", &[("n", &n)])
            } else if let Some(held) = self.queue_held() {
                match held.reset {
                    Some(reset) => {
                        let time = crate::costs_panel::clock(reset, Utc::now());
                        trf("{n} na fila até {time}", &[("n", &n), ("time", &time)])
                    }
                    None => trf("{n} na fila, no limite de uso", &[("n", &n)]),
                }
            } else {
                trf("{n} na fila", &[("n", &n)])
            }
        })
    }
}

/// Põe o cursor no último editor de texto da tela: o da janela por cima de tudo.
fn focus_last_editor() -> Task<Message> {
    use iced::advanced::widget::operation::{Focusable, Outcome};
    use iced::advanced::widget::{operate, Id, Operation};

    /// Primeira passada: conta os editores sem id.
    struct Count(usize);
    /// Segunda: foca só o de número `at`.
    struct Focus {
        seen: usize,
        at: usize,
    }

    impl<T: Send + 'static> Operation<T> for Count {
        fn container(
            &mut self,
            _id: Option<&Id>,
            _bounds: iced::Rectangle,
            operate_on_children: &mut dyn FnMut(&mut dyn Operation<T>),
        ) {
            operate_on_children(self);
        }

        fn focusable(&mut self, _state: &mut dyn Focusable, id: Option<&Id>) {
            self.0 += usize::from(id.is_none());
        }

        fn finish(&self) -> Outcome<T> {
            Outcome::Chain(Box::new(Focus {
                seen: 0,
                at: self.0,
            }))
        }
    }

    impl<T> Operation<T> for Focus {
        fn container(
            &mut self,
            _id: Option<&Id>,
            _bounds: iced::Rectangle,
            operate_on_children: &mut dyn FnMut(&mut dyn Operation<T>),
        ) {
            operate_on_children(self);
        }

        fn focusable(&mut self, state: &mut dyn Focusable, id: Option<&Id>) {
            self.seen += usize::from(id.is_none());
            if id.is_none() && self.seen == self.at {
                state.focus();
            } else {
                state.unfocus();
            }
        }
    }

    operate(Count(0))
}

#[cfg(test)]
mod tests {
    use super::prompt_is_empty;

    #[test]
    fn the_screen_tells_whether_the_agent_field_is_empty() {
        let screen = |field: &str| {
            format!("❯ pedido um\n\n● Pronto.\n\n────\n{field}\n────\n\n  ⏸ manual mode on\n\n")
        };
        assert!(prompt_is_empty(&screen("❯ ")));
        assert!(prompt_is_empty(&screen("❯\u{a0}")));
        assert!(!prompt_is_empty(&screen("❯ estou escrevendo")));
        assert!(!prompt_is_empty(&screen("❯ duas\n  linhas")));
        assert!(!prompt_is_empty("$ npm test\n"));
    }
}
