//! Fila de pedidos para os agentes: a pessoa escreve o que vem depois e o Orbit manda um
//! pedido por vez, quando um agente do projeto fica livre.
//!
//! Aqui ficam a ordem e as regras; quem sabe se um agente está livre e quem escreve no terminal
//! dele é o app. Só o que ainda espera é salvo em disco. Ao reabrir o Orbit a fila volta
//! pausada, para nada começar a rodar sozinho.

use std::path::Path;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{SessionId, WorkspaceId};

pub const FILE_NAME: &str = "agent_queue.json";
/// Pedidos terminados que continuam na lista.
const MAX_DONE: usize = 20;

pub type TaskId = u64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    #[default]
    Waiting,
    Running {
        session: SessionId,
        since: DateTime<Utc>,
    },
    Done {
        session: SessionId,
        since: DateTime<Utc>,
        at: DateTime<Utc>,
    },
    /// Parou no meio com ninguém por perto: fica à vista até a pessoa decidir, e não sai de novo
    /// sozinho. Só o `orbit-server` guarda; no app a pessoa vê a aba parar.
    Stopped {
        session: SessionId,
        since: DateTime<Utc>,
    },
}

/// The plugin that asked for a request, and how many plugin requests led to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginOrigin {
    pub plugin: String,
    pub depth: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueTask {
    pub id: TaskId,
    /// Projeto em que o pedido vale.
    pub workspace: WorkspaceId,
    pub text: String,
    /// Aba escolhida; `None` é o primeiro agente livre do projeto.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<SessionId>,
    /// Set when a plugin asked for it, and not the user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<PluginOrigin>,
    #[serde(skip)]
    pub state: TaskState,
}

/// Por que a fila parou.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pause {
    /// A pessoa pausou.
    Asked,
    /// O Orbit abriu com pedidos guardados.
    Restored,
    /// Um agente parou no meio de um pedido da fila.
    Interrupted,
}

impl Pause {
    /// Como o motivo vai para o celular.
    pub fn code(self) -> &'static str {
        match self {
            Self::Asked => "asked",
            Self::Restored => "restored",
            Self::Interrupted => "interrupted",
        }
    }
}

/// A fila inteira, como o `orbit-server` a guarda: ele pode reiniciar sem ninguém por perto, e
/// precisa saber depois se algo rodava e se a pessoa tinha pausado.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedQueue {
    #[serde(default)]
    tasks: Vec<(QueueTask, TaskState)>,
    #[serde(default)]
    next_id: TaskId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pause: Option<Pause>,
}

#[derive(Debug, Default)]
pub struct AgentQueue {
    tasks: Vec<QueueTask>,
    next_id: TaskId,
    pause: Option<Pause>,
}

impl AgentQueue {
    /// Lê os pedidos guardados, de projetos que ainda existem.
    pub fn load(dir: &Path, workspaces: &[WorkspaceId]) -> Self {
        let mut tasks: Vec<QueueTask> = std::fs::read(dir.join(FILE_NAME))
            .ok()
            .and_then(|raw| serde_json::from_slice(&raw).ok())
            .unwrap_or_default();
        tasks.retain(|t| workspaces.contains(&t.workspace) && !t.text.trim().is_empty());
        Self {
            next_id: tasks.iter().map(|t| t.id).max().unwrap_or(0),
            pause: (!tasks.is_empty()).then_some(Pause::Restored),
            tasks,
        }
    }

    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        let waiting: Vec<&QueueTask> = self
            .tasks
            .iter()
            .filter(|t| t.state == TaskState::Waiting)
            .collect();
        let path = dir.join(FILE_NAME);
        if waiting.is_empty() && !path.exists() {
            return Ok(());
        }
        let raw = serde_json::to_vec_pretty(&waiting)?;
        // Um pedido pode ter algo só da pessoa.
        crate::storage::atomic_write_private(&path, &raw)
    }

    pub fn saved(&self) -> SavedQueue {
        SavedQueue {
            tasks: self.tasks.iter().map(|t| (t.clone(), t.state)).collect(),
            next_id: self.next_id,
            pause: self.pause,
        }
    }

    /// A fila guardada, com os projetos que ainda existem. Volta pausada, a menos que
    /// `keep_going` peça para seguir. Nem assim ela segue se a pessoa tinha pausado ou se um
    /// pedido rodava: ele parou no meio, e mandá-lo de novo poderia repetir o que já foi feito.
    /// Esse pedido volta como parado, para a pessoa saber dele.
    pub fn restored(saved: SavedQueue, workspaces: &[WorkspaceId], keep_going: bool) -> Self {
        let mut queue = Self {
            next_id: saved.next_id,
            pause: saved.pause.filter(|pause| *pause != Pause::Restored),
            tasks: Vec::new(),
        };
        let mut cut = false;
        for (task, state) in saved.tasks {
            queue.next_id = queue.next_id.max(task.id);
            if !workspaces.contains(&task.workspace) || task.text.trim().is_empty() {
                continue;
            }
            if let TaskState::Running { session, since } = state {
                cut = true;
                queue.keep_stopped(QueueTask {
                    state: TaskState::Stopped { session, since },
                    ..task
                });
                continue;
            }
            queue.tasks.push(QueueTask { state, ..task });
        }
        if queue.pause.is_none() && queue.waiting_count() > 0 {
            queue.pause = if cut {
                Some(Pause::Interrupted)
            } else {
                (!keep_going).then_some(Pause::Restored)
            };
        }
        queue
    }

    pub fn tasks(&self) -> &[QueueTask] {
        &self.tasks
    }

    pub fn task(&self, id: TaskId) -> Option<&QueueTask> {
        self.tasks.iter().find(|t| t.id == id)
    }

    pub fn waiting_count(&self) -> usize {
        self.tasks
            .iter()
            .filter(|t| t.state == TaskState::Waiting)
            .count()
    }

    pub fn pause(&self) -> Option<Pause> {
        self.pause
    }

    pub fn set_pause(&mut self, pause: Option<Pause>) {
        self.pause = pause;
    }

    /// Acrescenta no fim; um texto vazio não entra.
    pub fn add(
        &mut self,
        workspace: WorkspaceId,
        text: &str,
        target: Option<SessionId>,
    ) -> Option<TaskId> {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        self.next_id += 1;
        self.tasks.push(QueueTask {
            id: self.next_id,
            workspace,
            text: text.to_string(),
            target,
            origin: None,
            state: TaskState::Waiting,
        });
        Some(self.next_id)
    }

    /// Adds a request of a plugin. Only the tab whose response it follows can get it.
    pub fn add_from_plugin(
        &mut self,
        workspace: WorkspaceId,
        text: &str,
        session: SessionId,
        origin: PluginOrigin,
    ) -> Option<TaskId> {
        let id = self.add(workspace, text, Some(session))?;
        let task = self.tasks.iter_mut().find(|t| t.id == id)?;
        task.origin = Some(origin);
        Some(id)
    }

    /// Drops what plugins asked for a tab that closed. Returns whether there was any.
    pub fn forget_plugin_tasks(&mut self, session: SessionId) -> bool {
        let before = self.tasks.len();
        self.tasks.retain(|t| {
            t.origin.is_none() || t.target != Some(session) || t.state != TaskState::Waiting
        });
        self.tasks.len() != before
    }

    /// Muda o texto e o destino de um pedido que ainda espera.
    pub fn edit(&mut self, id: TaskId, text: &str, target: Option<SessionId>) -> bool {
        let text = text.trim();
        match self.tasks.iter_mut().find(|t| t.id == id) {
            Some(task) if task.state == TaskState::Waiting && !text.is_empty() => {
                task.text = text.to_string();
                task.target = target;
                true
            }
            _ => false,
        }
    }

    pub fn remove(&mut self, id: TaskId) {
        self.tasks.retain(|t| t.id != id);
    }

    /// Troca de lugar com o pedido em espera do mesmo projeto logo acima ou abaixo.
    pub fn shift(&mut self, id: TaskId, up: bool) {
        let Some(at) = self.tasks.iter().position(|t| t.id == id) else {
            return;
        };
        let workspace = self.tasks[at].workspace;
        let same = |t: &QueueTask| t.workspace == workspace && t.state == TaskState::Waiting;
        let other = if up {
            self.tasks[..at].iter().rposition(same)
        } else {
            self.tasks[at + 1..]
                .iter()
                .position(same)
                .map(|i| at + 1 + i)
        };
        if let Some(other) = other {
            self.tasks.swap(at, other);
        }
    }

    /// Tira os terminados.
    pub fn clear_done(&mut self) {
        self.tasks
            .retain(|t| !matches!(t.state, TaskState::Done { .. }));
    }

    /// Próximo pedido para um agente livre do projeto. Um pedido com aba escolhida só vai para
    /// ela; os outros esperam a vez sem travar quem está atrás.
    pub fn next_for(&self, workspace: WorkspaceId, session: SessionId) -> Option<&QueueTask> {
        if self.pause.is_some() || self.running_on(session).is_some() {
            return None;
        }
        self.tasks.iter().find(|t| {
            t.state == TaskState::Waiting
                && t.workspace == workspace
                && t.target.is_none_or(|target| target == session)
        })
    }

    /// Como [`Self::next_for`], só com os pedidos que têm esta aba escolhida: para um agente que
    /// está numa tarefa à parte e não deve pegar os que são de qualquer um.
    pub fn next_only_for(&self, session: SessionId) -> Option<&QueueTask> {
        if self.pause.is_some() || self.running_on(session).is_some() {
            return None;
        }
        self.tasks
            .iter()
            .find(|t| t.state == TaskState::Waiting && t.target == Some(session))
    }

    pub fn start(&mut self, id: TaskId, session: SessionId, now: DateTime<Utc>) {
        if let Some(task) = self.tasks.iter_mut().find(|t| t.id == id) {
            task.state = TaskState::Running {
                session,
                since: now,
            };
        }
    }

    /// Desfaz [`Self::start`]: o pedido não chegou a sair.
    pub fn put_back(&mut self, id: TaskId) {
        if let Some(task) = self.tasks.iter_mut().find(|t| t.id == id) {
            if matches!(task.state, TaskState::Running { .. }) {
                task.state = TaskState::Waiting;
            }
        }
    }

    pub fn running_on(&self, session: SessionId) -> Option<&QueueTask> {
        self.tasks
            .iter()
            .find(|t| matches!(t.state, TaskState::Running { session: s, .. } if s == session))
    }

    /// O agente terminou o pedido que tinha.
    pub fn finish(&mut self, session: SessionId, now: DateTime<Utc>) {
        for task in &mut self.tasks {
            if let TaskState::Running { session: s, since } = task.state {
                if s == session {
                    task.state = TaskState::Done {
                        session,
                        since,
                        at: now,
                    };
                }
            }
        }
        let done = |t: &QueueTask| matches!(t.state, TaskState::Done { .. });
        while self.tasks.iter().filter(|t| done(t)).count() > MAX_DONE {
            if let Some(at) = self.tasks.iter().position(done) {
                self.tasks.remove(at);
            }
        }
    }

    /// O agente parou no meio (interrompido, limite de uso, aba fechada): o pedido sai da lista
    /// dos que rodam e a fila pausa, para o próximo não ir para um agente parado. Devolve o
    /// pedido.
    pub fn interrupt(&mut self, session: SessionId) -> Option<QueueTask> {
        let at = self.tasks.iter().position(
            |t| matches!(t.state, TaskState::Running { session: s, .. } if s == session),
        )?;
        let task = self.tasks.remove(at);
        if self.waiting_count() > 0 {
            self.pause = Some(Pause::Interrupted);
        }
        Some(task)
    }

    /// Como [`Self::interrupt`], mas o pedido fica na lista como parado.
    pub fn stop(&mut self, session: SessionId) {
        if let Some(mut task) = self.interrupt(session) {
            if let TaskState::Running { session, since } = task.state {
                task.state = TaskState::Stopped { session, since };
            }
            self.keep_stopped(task);
        }
    }

    fn keep_stopped(&mut self, task: QueueTask) {
        let stopped = |t: &QueueTask| matches!(t.state, TaskState::Stopped { .. });
        if self.tasks.iter().filter(|t| stopped(t)).count() >= MAX_DONE {
            if let Some(oldest) = self.tasks.iter().position(stopped) {
                self.tasks.remove(oldest);
            }
        }
        let after = self.tasks.iter().rposition(stopped).map_or(0, |at| at + 1);
        self.tasks.insert(after, task);
    }

    /// Esquece os pedidos de um projeto que fechou.
    pub fn forget_workspace(&mut self, workspace: WorkspaceId) {
        self.tasks.retain(|t| t.workspace != workspace);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    fn id(n: u128) -> SessionId {
        SessionId::from_u128(n)
    }

    fn t0() -> DateTime<Utc> {
        DateTime::from_timestamp(1_700_000_000, 0).unwrap()
    }

    #[test]
    fn tasks_go_in_order_to_a_free_agent_of_the_project() {
        let (ws, other) = (id(100), id(200));
        let mut q = AgentQueue::default();
        assert_eq!(q.add(ws, "  ", None), None);
        let a = q.add(ws, " um ", None).unwrap();
        let b = q.add(ws, "dois", Some(id(2))).unwrap();
        let c = q.add(ws, "três", None).unwrap();
        assert_eq!(q.next_for(other, id(9)), None);
        assert_eq!(q.next_for(ws, id(1)).unwrap().text, "um");
        q.start(a, id(1), t0());
        // Ocupado não recebe outro; o da aba 2 não trava o seguinte.
        assert_eq!(q.next_for(ws, id(1)), None);
        assert_eq!(q.next_for(ws, id(3)).unwrap().id, c);
        assert_eq!(q.next_for(ws, id(2)).unwrap().id, b);
        // Um agente numa tarefa à parte só recebe o que é para ele.
        assert_eq!(q.next_only_for(id(2)).unwrap().id, b);
        assert_eq!(q.next_only_for(id(3)), None);
        q.finish(id(1), t0() + Duration::seconds(5));
        assert!(matches!(q.task(a).unwrap().state, TaskState::Done { .. }));
        assert_eq!(q.next_for(ws, id(1)).unwrap().id, c);
        assert_eq!(q.waiting_count(), 2);
    }

    #[test]
    fn stopping_midway_pauses_what_is_left() {
        let ws = id(100);
        let mut q = AgentQueue::default();
        let a = q.add(ws, "um", None).unwrap();
        q.start(a, id(1), t0());
        // Sem nada na frente não há o que pausar.
        assert_eq!(q.interrupt(id(1)).unwrap().text, "um");
        assert_eq!(q.pause(), None);
        let b = q.add(ws, "dois", None).unwrap();
        q.add(ws, "três", None);
        q.start(b, id(1), t0());
        q.interrupt(id(1));
        assert_eq!(q.pause(), Some(Pause::Interrupted));
        assert_eq!(q.next_for(ws, id(1)), None);
        q.set_pause(None);
        assert_eq!(q.next_for(ws, id(1)).unwrap().text, "três");
        assert_eq!(q.interrupt(id(7)), None);
    }

    #[test]
    fn moving_skips_other_projects_and_running_tasks() {
        let (ws, other) = (id(100), id(200));
        let mut q = AgentQueue::default();
        let a = q.add(ws, "a", None).unwrap();
        let x = q.add(other, "x", None).unwrap();
        let b = q.add(ws, "b", None).unwrap();
        q.shift(b, true);
        let order = |q: &AgentQueue| q.tasks().iter().map(|t| t.id).collect::<Vec<_>>();
        assert_eq!(order(&q), [b, x, a]);
        q.shift(b, true);
        assert_eq!(order(&q), [b, x, a]);
        q.start(b, id(1), t0());
        q.shift(a, true);
        assert_eq!(order(&q), [b, x, a]);
        assert!(!q.edit(b, "mudou", None));
        assert!(q.edit(a, "mudou", Some(id(4))));
        assert_eq!(q.task(a).unwrap().target, Some(id(4)));
    }

    #[test]
    fn only_waiting_tasks_are_kept_and_come_back_paused() {
        let dir = std::env::temp_dir().join(format!("orbit-fila-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (ws, gone) = (id(100), id(200));
        let mut q = AgentQueue::default();
        q.save(&dir).unwrap();
        assert!(!dir.join(FILE_NAME).exists());
        let a = q.add(ws, "rodando", None).unwrap();
        q.add(ws, "espera\nem duas linhas", Some(id(5)));
        q.add(gone, "projeto que sumiu", None);
        q.start(a, id(1), t0());
        q.save(&dir).unwrap();

        let mut back = AgentQueue::load(&dir, &[ws]);
        assert_eq!(back.tasks().len(), 1);
        assert_eq!(back.tasks()[0].text, "espera\nem duas linhas");
        assert_eq!(back.pause(), Some(Pause::Restored));
        // Ids novos não repetem os guardados.
        let new = back.add(ws, "nova", None).unwrap();
        assert!(back.tasks()[0].id < new);
        assert!(AgentQueue::load(&dir.join("nada"), &[ws]).pause().is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_server_restart_never_resumes_by_surprise_nor_repeats_a_request() {
        let ws = id(100);
        let back = |q: &AgentQueue, keep_going| {
            let raw = serde_json::to_vec(&q.saved()).unwrap();
            AgentQueue::restored(serde_json::from_slice(&raw).unwrap(), &[ws], keep_going)
        };
        let mut q = AgentQueue::default();
        let a = q.add(ws, "feito", None).unwrap();
        q.start(a, id(1), t0());
        q.finish(id(1), t0());
        assert_eq!(back(&q, false).pause(), None);
        let b = q.add(ws, "espera", Some(id(5))).unwrap();
        q.add(id(200), "projeto que sumiu", None);

        // O que terminou continua na lista, e a escolha da pessoa decide se ela segue.
        let kept = back(&q, false);
        assert_eq!(kept.pause(), Some(Pause::Restored));
        assert!(matches!(
            kept.task(a).unwrap().state,
            TaskState::Done { .. }
        ));
        assert_eq!(kept.task(b).unwrap().target, Some(id(5)));
        assert_eq!(kept.tasks().len(), 2);
        assert_eq!(back(&q, true).pause(), None);
        // Uma volta pausada, outra vez reiniciada, segue a escolha de agora.
        assert_eq!(back(&kept, true).pause(), None);

        q.set_pause(Some(Pause::Asked));
        assert_eq!(back(&q, true).pause(), Some(Pause::Asked));
        q.set_pause(None);
        q.start(b, id(5), t0());
        let c = q.add(ws, "depois", None).unwrap();
        let mut cut = back(&q, true);
        assert_eq!(cut.pause(), Some(Pause::Interrupted));
        // O que rodava fica à vista, sem sair de novo, mesmo depois de outro reinício.
        let stopped = |q: &AgentQueue| matches!(q.task(b).unwrap().state, TaskState::Stopped { session, .. } if session == id(5));
        assert!(stopped(&cut) && stopped(&back(&cut, true)));
        assert_eq!(cut.waiting_count(), 1);
        cut.set_pause(None);
        assert_eq!(cut.next_for(ws, id(5)).unwrap().text, "depois");
        assert!(cut.add(ws, "novo", None).unwrap() > c);
    }

    #[test]
    fn a_request_that_stops_alone_stays_in_sight() {
        let ws = id(100);
        let mut q = AgentQueue::default();
        let only = q.add(ws, "sozinho", None).unwrap();
        q.start(only, id(1), t0());
        q.stop(id(1));
        assert!(matches!(q.tasks()[0].state, TaskState::Stopped { .. }));
        // Nada mais esperava: o próximo que a pessoa puser já sai.
        assert_eq!(q.pause(), None);
        for _ in 0..(MAX_DONE + 5) {
            let id_ = q.add(ws, "x", None).unwrap();
            q.start(id_, id(1), t0());
            q.stop(id(1));
        }
        assert_eq!(q.tasks().len(), MAX_DONE);
    }

    #[test]
    fn finished_list_does_not_grow_forever() {
        let ws = id(100);
        let mut q = AgentQueue::default();
        for i in 0..(MAX_DONE + 5) {
            let task = q.add(ws, &format!("t{i}"), None).unwrap();
            q.start(task, id(1), t0());
            q.finish(id(1), t0());
        }
        assert_eq!(q.tasks().len(), MAX_DONE);
        assert_eq!(q.tasks()[0].text, "t5");
        q.clear_done();
        assert!(q.tasks().is_empty());
    }

    #[test]
    fn plugin_requests_keep_their_origin_on_disk_and_leave_with_their_tab() {
        let dir = std::env::temp_dir().join(format!("orbit-queue-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (workspace, session) = (WorkspaceId::new_v4(), SessionId::new_v4());
        let origin = PluginOrigin {
            plugin: "dev.a".into(),
            depth: 1,
        };
        let mut queue = AgentQueue::default();
        queue.add(workspace, "mine", Some(session));
        queue.add_from_plugin(workspace, "theirs", session, origin.clone());
        queue.save(&dir).unwrap();
        let mut queue = AgentQueue::load(&dir, &[workspace]);
        assert_eq!(queue.tasks()[0].origin, None);
        assert_eq!(queue.tasks()[1].origin, Some(origin));

        let _ = std::fs::remove_dir_all(&dir);

        assert!(!queue.forget_plugin_tasks(SessionId::new_v4()));
        assert!(queue.forget_plugin_tasks(session));
        assert_eq!(queue.tasks().len(), 1);
        assert_eq!(queue.tasks()[0].text, "mine");
    }
}
