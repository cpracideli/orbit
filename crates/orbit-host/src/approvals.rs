//! Pedidos dos agentes à espera de resposta. O app desktop e o `orbit-server` guardam a mesma
//! lista e mandam as mesmas mensagens aos aparelhos.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use orbit_core::agent_hooks::{self, Ask, AskKind, Decision};
use orbit_core::remote::{RemoteAsk, RemoteMessage};
use orbit_core::{SessionId, WaitReason};

use crate::notices::NoticeKind;

/// Id de um pedido, sorteado pelo ouvinte dos hooks.
pub type AskId = SessionId;

#[derive(Debug, Clone)]
pub struct PendingAsk {
    pub id: AskId,
    pub session: SessionId,
    pub ask: Arc<Ask>,
    pub since: DateTime<Utc>,
}

/// Registro discreto de um pedido respondido automaticamente pela política de autonomia.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoApprovedEntry {
    pub session: SessionId,
    pub tab: String,
    pub tool: String,
    pub summary: String,
    pub at: DateTime<Utc>,
}

/// Máximo de entradas mantidas no log de auto-aprovações em memória.
pub const MAX_AUTO_LOG: usize = 30;

/// Pedidos em aberto, do mais antigo para o mais novo.
/// Quanto a lista fica parada antes de aceitar um clique: um pedido novo, ou o seguinte quando
/// um sai, pode tomar o lugar do botão no meio de um clique duplo.
const SETTLE: Duration = Duration::from_millis(600);

#[derive(Debug, Default)]
pub struct Approvals {
    list: Vec<PendingAsk>,
    /// Última vez que os pedidos mudaram de lugar na tela: um entrou, saiu ou abriu.
    changed: Option<Instant>,
    /// Ultima resposta de cada agente, para o aviso de que ele terminou.
    last_words: HashMap<SessionId, String>,
    /// Histórico recente de pedidos auto-aprovados (do mais novo para o mais antigo).
    auto_log: Vec<AutoApprovedEntry>,
}

impl Approvals {
    pub fn add(&mut self, pending: PendingAsk) {
        self.list.retain(|p| p.id != pending.id);
        self.list.push(pending);
        self.changed = Some(Instant::now());
    }

    /// The cards moved on the screen without a request coming or going.
    pub fn moved(&mut self) {
        self.changed = Some(Instant::now());
    }

    pub fn remove(&mut self, id: AskId) -> Option<PendingAsk> {
        let at = self.list.iter().position(|p| p.id == id)?;
        self.changed = Some(Instant::now());
        Some(self.list.remove(at))
    }

    /// Os pedidos estão na tela há tempo bastante para a pessoa ter visto em qual clicou.
    pub fn settled(&self, now: Instant) -> bool {
        self.changed
            .is_none_or(|at| now.saturating_duration_since(at) >= SETTLE)
    }

    pub fn get(&self, id: AskId) -> Option<&PendingAsk> {
        self.list.iter().find(|p| p.id == id)
    }

    /// O pedido mais antigo da sessão (um agente com subagentes pode ter vários).
    pub fn first_of(&self, session: SessionId) -> Option<&PendingAsk> {
        self.list.iter().find(|p| p.session == session)
    }

    /// O agente terminou de responder.
    pub fn finished(&mut self, session: SessionId, message: Option<String>) {
        match message {
            Some(message) => self.last_words.insert(session, message),
            None => self.last_words.remove(&session),
        };
    }

    /// Trecho que explica um aviso: o que o agente pede ou a resposta dele.
    pub fn detail_of(&self, session: SessionId, kind: NoticeKind) -> Option<&str> {
        match kind {
            NoticeKind::Finished => self.last_words.get(&session).map(String::as_str),
            kind if kind.is_urgent() => self.first_of(session).map(|p| p.ask.summary.as_str()),
            _ => None,
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &PendingAsk> {
        self.list.iter()
    }

    /// Registra uma auto-aprovação no histórico recente (limitado a [`MAX_AUTO_LOG`]).
    pub fn record_auto_approved(&mut self, entry: AutoApprovedEntry) {
        self.auto_log.insert(0, entry);
        if self.auto_log.len() > MAX_AUTO_LOG {
            self.auto_log.truncate(MAX_AUTO_LOG);
        }
    }

    /// Entradas recentes de auto-aprovação, da mais nova para a mais antiga.
    pub fn auto_log(&self) -> &[AutoApprovedEntry] {
        &self.auto_log
    }

    /// Limpa o histórico de auto-aprovações.
    pub fn clear_auto_log(&mut self) {
        self.auto_log.clear();
    }

    /// Remove entradas de auto-aprovação ligadas a uma sessão que foi fechada.
    pub fn remove_session_auto_log(&mut self, session: SessionId) {
        self.auto_log.retain(|entry| entry.session != session);
    }
}

/// Motivo da espera que o estado do agente mostra.
pub fn wait_reason(ask: &Ask) -> WaitReason {
    match ask.kind {
        AskKind::Tool => WaitReason::Permission,
        AskKind::Question => WaitReason::Question,
        AskKind::Plan => WaitReason::Plan,
    }
}

/// Mensagem que mostra o pedido num aparelho. `tab` é o nome da aba.
pub fn request_message(pending: &PendingAsk, tab: &str) -> RemoteMessage {
    let ask = &pending.ask;
    let wants = agent_hooks::wants(ask);
    RemoteMessage::ApprovalRequest {
        id: pending.id.to_string(),
        session_id: pending.session.to_string(),
        summary: format!("{tab} {wants}: {}", ask.summary),
        ask: Some(RemoteAsk {
            kind: ask.kind,
            tab: tab.to_string(),
            wants,
            subject: ask.summary.clone(),
            detail: ask.detail.clone(),
            cut: ask.cut,
            questions: ask.questions.clone(),
        }),
    }
}

/// Decisão que veio de um aparelho.
pub fn decision(approve: bool, reason: Option<String>, answers: Vec<String>) -> Decision {
    match (approve, answers.is_empty()) {
        (false, _) => Decision::Deny(reason),
        (true, true) => Decision::Allow,
        (true, false) => Decision::Answer(answers),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbit_core::agent_hooks::Signal;

    fn pending(session: SessionId, tool: &str, input: &str) -> PendingAsk {
        let body = format!(
            r#"{{"hook_event_name":"PermissionRequest","tool_name":"{tool}","tool_input":{input}}}"#
        );
        let Some(Signal::Ask(ask)) = agent_hooks::parse(&serde_json::from_str(&body).unwrap())
        else {
            panic!("pedido");
        };
        PendingAsk {
            id: AskId::new_v4(),
            session,
            ask: Arc::new(*ask),
            since: Utc::now(),
        }
    }

    #[test]
    fn the_oldest_request_of_a_session_comes_first() {
        let session = SessionId::new_v4();
        let mut approvals = Approvals::default();
        let first = pending(session, "Bash", r#"{"command":"ls"}"#);
        let second = pending(session, "Write", r#"{"file_path":"/a","content":"x"}"#);
        approvals.add(first.clone());
        approvals.add(second.clone());
        approvals.add(pending(SessionId::new_v4(), "Bash", "{}"));
        assert_eq!(approvals.first_of(session).map(|p| p.id), Some(first.id));
        assert!(approvals.remove(first.id).is_some());
        assert!(approvals.remove(first.id).is_none());
        assert_eq!(approvals.first_of(session).map(|p| p.id), Some(second.id));
        assert_eq!(approvals.iter().count(), 2);

        // O aviso leva o pedido mais antigo, ou a resposta de quem terminou.
        assert_eq!(
            approvals.detail_of(session, NoticeKind::Permission),
            Some("/a")
        );
        assert_eq!(approvals.detail_of(session, NoticeKind::Finished), None);
        approvals.finished(session, Some("Pronto.".into()));
        assert_eq!(
            approvals.detail_of(session, NoticeKind::Finished),
            Some("Pronto.")
        );
        assert_eq!(approvals.detail_of(session, NoticeKind::Waiting), None);
    }

    #[test]
    fn the_phone_gets_the_request_in_words_and_in_parts() {
        let p = pending(SessionId::new_v4(), "Bash", r#"{"command":"npm test"}"#);
        let RemoteMessage::ApprovalRequest { summary, ask, .. } = request_message(&p, "loja")
        else {
            panic!("expected an approval request");
        };
        assert_eq!(summary, "loja wants to run a command: npm test");
        let ask = ask.unwrap();
        assert_eq!(
            (ask.tab.as_str(), ask.subject.as_str()),
            ("loja", "npm test")
        );
        assert_eq!(ask.kind, AskKind::Tool);
        assert_eq!(wait_reason(&p.ask), WaitReason::Permission);
    }

    #[test]
    fn device_decisions_map_to_the_three_answers() {
        assert_eq!(decision(true, None, Vec::new()), Decision::Allow);
        assert_eq!(
            decision(true, None, vec!["A".into()]),
            Decision::Answer(vec!["A".into()])
        );
        assert_eq!(
            decision(false, Some("não".into()), vec!["A".into()]),
            Decision::Deny(Some("não".into()))
        );
    }

    #[test]
    fn auto_approved_log_is_newest_first_and_bounded() {
        let mut approvals = Approvals::default();
        let session = SessionId::new_v4();
        let t0 = Utc::now();
        for i in 0..(MAX_AUTO_LOG + 5) {
            approvals.record_auto_approved(AutoApprovedEntry {
                session,
                tab: "Claude".into(),
                tool: "Bash".into(),
                summary: format!("cmd-{i}"),
                at: t0,
            });
        }
        assert_eq!(approvals.auto_log().len(), MAX_AUTO_LOG);
        assert_eq!(
            approvals.auto_log()[0].summary,
            format!("cmd-{}", MAX_AUTO_LOG + 4)
        );
        let other = SessionId::new_v4();
        approvals.record_auto_approved(AutoApprovedEntry {
            session: other,
            tab: "Codex".into(),
            tool: "Read".into(),
            summary: "lib.rs".into(),
            at: t0,
        });
        approvals.remove_session_auto_log(session);
        assert_eq!(approvals.auto_log().len(), 1);
        assert_eq!(approvals.auto_log()[0].session, other);
        approvals.clear_auto_log();
        assert!(approvals.auto_log().is_empty());
    }
}
