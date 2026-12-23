//! O que o aviso no celular diz. O texto e montado la, no idioma do celular: daqui vao o motivo,
//! os nomes e um trecho do pedido ou da resposta.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use orbit_core::remote::RemoteAgentStatus;
use orbit_core::{SessionId, WaitReason};
use serde::Serialize;

/// Uma tela que para e volta a toda hora nao repete o mesmo aviso antes disto.
const MIN_INTERVAL: Duration = Duration::from_secs(5);
/// Trecho que aparece na notificacao.
const MAX_DETAIL_CHARS: usize = 180;
const MAX_NAME_CHARS: usize = 60;

/// Por que o celular foi avisado.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeKind {
    /// Pede permissao para usar uma ferramenta.
    Permission,
    /// Fez uma pergunta.
    Question,
    /// Quer aprovacao do plano.
    Plan,
    /// Terminou de responder.
    Finished,
    /// Parou; o Orbit nao sabe se terminou ou se pergunta algo.
    Waiting,
    /// O processo do agente saiu.
    Ended,
}

impl NoticeKind {
    /// Motivo do aviso para o estado em que o agente entrou, ou `None` se ele nao precisa de
    /// ninguem.
    pub fn of(status: RemoteAgentStatus, reason: WaitReason) -> Option<Self> {
        match (status, reason) {
            (RemoteAgentStatus::Idle | RemoteAgentStatus::Running, _) => None,
            (RemoteAgentStatus::Done | RemoteAgentStatus::Error, _) => Some(Self::Ended),
            (_, WaitReason::Permission) => Some(Self::Permission),
            (_, WaitReason::Question) => Some(Self::Question),
            (_, WaitReason::Plan) => Some(Self::Plan),
            (_, WaitReason::Finished) => Some(Self::Finished),
            (_, WaitReason::Quiet) => Some(Self::Waiting),
        }
    }

    /// O agente esta parado por causa da pessoa.
    pub fn is_urgent(self) -> bool {
        matches!(self, Self::Permission | Self::Question | Self::Plan)
    }
}

/// Um aviso, como o service worker do celular o le.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Notice {
    pub kind: NoticeKind,
    /// Computador que avisou, para o toque abrir o certo.
    pub host: String,
    pub session: String,
    pub tab: String,
    pub project: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub detail: String,
}

impl Notice {
    pub fn new(
        kind: NoticeKind,
        host: &str,
        session: SessionId,
        tab: &str,
        project: &str,
        detail: Option<&str>,
    ) -> Self {
        Self {
            kind,
            host: host.to_string(),
            session: session.to_string(),
            tab: one_line(tab, MAX_NAME_CHARS),
            project: one_line(project, MAX_NAME_CHARS),
            detail: one_line(detail.unwrap_or_default(), MAX_DETAIL_CHARS),
        }
    }

    pub fn payload(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }
}

fn one_line(text: &str, max: usize) -> String {
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
        if line.chars().count() > max {
            line = line.chars().take(max - 1).collect();
            line.push('…');
            break;
        }
    }
    line
}

/// O ultimo aviso de cada sessao.
#[derive(Debug, Default)]
pub struct NoticeLimiter {
    last: HashMap<String, (NoticeKind, Instant)>,
}

impl NoticeLimiter {
    /// Um pedido que trava o agente sempre passa.
    pub fn allow(&mut self, notice: &Notice, now: Instant) -> bool {
        let recent = self.last.get(&notice.session).is_some_and(|(kind, at)| {
            *kind == notice.kind && now.saturating_duration_since(*at) < MIN_INTERVAL
        });
        if recent && !notice.kind.is_urgent() {
            return false;
        }
        self.last
            .retain(|_, (_, at)| now.saturating_duration_since(*at) < MIN_INTERVAL);
        self.last.insert(notice.session.clone(), (notice.kind, now));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reason_comes_from_what_the_agent_said() {
        use RemoteAgentStatus as S;
        for (status, reason, kind) in [
            (S::Running, WaitReason::Quiet, None),
            (S::Idle, WaitReason::Finished, None),
            (
                S::AwaitingApproval,
                WaitReason::Permission,
                Some(NoticeKind::Permission),
            ),
            (
                S::AwaitingApproval,
                WaitReason::Plan,
                Some(NoticeKind::Plan),
            ),
            (
                S::AwaitingInput,
                WaitReason::Question,
                Some(NoticeKind::Question),
            ),
            (
                S::AwaitingInput,
                WaitReason::Finished,
                Some(NoticeKind::Finished),
            ),
            (
                S::AwaitingInput,
                WaitReason::Quiet,
                Some(NoticeKind::Waiting),
            ),
            (S::Done, WaitReason::Quiet, Some(NoticeKind::Ended)),
        ] {
            assert_eq!(NoticeKind::of(status, reason), kind);
        }
    }

    #[test]
    fn the_payload_is_short_and_in_one_line() {
        let session = SessionId::new_v4();
        let notice = Notice::new(
            NoticeKind::Permission,
            "host",
            session,
            "Claude",
            "loja",
            Some(&format!("npm test\n{}", "ação ".repeat(2000))),
        );
        assert!(notice.detail.starts_with("npm test ação"));
        assert!(notice.detail.ends_with('…'));
        assert_eq!(notice.detail.chars().count(), MAX_DETAIL_CHARS);
        let payload = notice.payload();
        assert!(payload.len() < 1500);
        let json: serde_json::Value = serde_json::from_slice(&payload).unwrap();
        assert_eq!(json["kind"], "permission");
        assert_eq!(json["session"], session.to_string());
        let bare = Notice::new(NoticeKind::Ended, "h", session, "t", "p", None);
        assert!(!String::from_utf8(bare.payload())
            .unwrap()
            .contains("detail"));
    }

    #[test]
    fn a_flapping_screen_is_held_but_a_request_is_not() {
        let session = SessionId::new_v4();
        let notice = |kind| Notice::new(kind, "h", session, "t", "p", None);
        let mut limiter = NoticeLimiter::default();
        let t0 = Instant::now();
        assert!(limiter.allow(&notice(NoticeKind::Waiting), t0));
        let soon = t0 + Duration::from_secs(3);
        assert!(!limiter.allow(&notice(NoticeKind::Waiting), soon));
        assert!(limiter.allow(&notice(NoticeKind::Permission), soon));
        assert!(limiter.allow(&notice(NoticeKind::Permission), soon));
        // Terminou logo depois de receber a permissao: e outra noticia.
        assert!(limiter.allow(&notice(NoticeKind::Finished), soon));
        assert!(!limiter.allow(&notice(NoticeKind::Finished), soon));
        let later = soon + Duration::from_secs(5);
        assert!(limiter.allow(&notice(NoticeKind::Finished), later));
    }
}
