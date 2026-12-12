//! Notificacoes nativas do SO: comando longo terminou / agente mudou de estado.
//!
//! A decisao (limiar, config, cooldown) e o texto sao funcoes puras e testaveis; a entrega
//! roda numa thread propria e nunca bloqueia o event loop.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use orbit_core::{AgentStatus, SessionId};

/// Duracao minima (inclusive) para notificar o fim de um comando.
pub const LONG_COMMAND_THRESHOLD: Duration = Duration::from_secs(10);
/// Intervalo minimo entre notificacoes da mesma sessao.
pub const COOLDOWN: Duration = Duration::from_secs(3);
const COMMAND_MAX_CHARS: usize = 60;

/// Conteudo pronto para entrega.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    pub title: String,
    pub body: String,
}

/// Decide e deduplica notificacoes; guarda o ultimo estado de agente e o cooldown por sessao.
#[derive(Debug, Default)]
pub struct Notifier {
    last_sent: HashMap<SessionId, Instant>,
    agent_prev: HashMap<SessionId, AgentStatus>,
}

impl Notifier {
    fn cooldown_ok(&mut self, sid: SessionId, now: Instant) -> bool {
        if let Some(prev) = self.last_sent.get(&sid) {
            if now.saturating_duration_since(*prev) < COOLDOWN {
                return false;
            }
        }
        self.last_sent.insert(sid, now);
        true
    }

    /// Comando em bloco terminou. `None` quando nao deve notificar.
    pub fn command_finished(
        &mut self,
        enabled: bool,
        sid: SessionId,
        command: &str,
        duration: Duration,
        exit_code: Option<i32>,
        now: Instant,
    ) -> Option<Notification> {
        if !enabled || duration < LONG_COMMAND_THRESHOLD {
            return None;
        }
        if !self.cooldown_ok(sid, now) {
            return None;
        }
        Some(command_notification(command, duration, exit_code))
    }

    /// Observa o status atual de um agente. Notifica so nas transicoes para
    /// WaitingInput e Exited; a primeira observacao apenas registra o estado.
    pub fn agent_status(
        &mut self,
        enabled: bool,
        sid: SessionId,
        status: AgentStatus,
        tab_title: &str,
        now: Instant,
    ) -> Option<Notification> {
        let prev = self.agent_prev.insert(sid, status)?;
        if !enabled || prev == status {
            return None;
        }
        let title = match (prev, status) {
            (AgentStatus::Running | AgentStatus::Idle, AgentStatus::WaitingInput) => {
                "Agente aguarda você"
            }
            (AgentStatus::Running | AgentStatus::WaitingInput, AgentStatus::Exited) => {
                "Agente encerrado"
            }
            _ => return None,
        };
        if !self.cooldown_ok(sid, now) {
            return None;
        }
        Some(Notification {
            title: title.to_string(),
            body: tab_title.to_string(),
        })
    }

    /// Esquece uma sessao fechada.
    pub fn forget(&mut self, sid: SessionId) {
        self.last_sent.remove(&sid);
        self.agent_prev.remove(&sid);
    }
}

/// Texto da notificacao de comando longo (primeira linha, truncada).
pub fn command_notification(
    command: &str,
    duration: Duration,
    exit_code: Option<i32>,
) -> Notification {
    let first = command.lines().next().unwrap_or("").trim();
    let mut shown: String = first.chars().take(COMMAND_MAX_CHARS).collect();
    if first.chars().count() > COMMAND_MAX_CHARS {
        shown.push('…');
    }
    let title = match exit_code {
        Some(code) if code != 0 => format!("Comando falhou (código {code})"),
        _ => "Comando concluído".to_string(),
    };
    Notification {
        title,
        body: format!("{shown} · {}", format_duration(duration)),
    }
}

fn format_duration(d: Duration) -> String {
    let secs = d.as_secs();
    if secs >= 3600 {
        format!("{} h {} min", secs / 3600, (secs % 3600) / 60)
    } else if secs >= 60 {
        format!("{} min {} s", secs / 60, secs % 60)
    } else {
        format!("{secs} s")
    }
}

/// Notificacao de exemplo do botao "Testar notificacao".
pub fn sample() -> Notification {
    Notification {
        title: "Orbit".to_string(),
        body: "Notificações funcionando.".to_string(),
    }
}

/// Entrega fora da UI. Falhas sao silenciosas; nada de rede. No-op em testes.
pub fn deliver(n: Notification) {
    #[cfg(not(test))]
    {
        let _ = std::thread::Builder::new()
            .name("orbit-notify".into())
            .spawn(move || deliver_blocking(&n));
    }
    #[cfg(test)]
    drop(n);
}

#[cfg(all(unix, not(test)))]
fn deliver_blocking(n: &Notification) {
    // Sem notify-send no PATH o spawn falha e nada acontece.
    let _ = std::process::Command::new("notify-send")
        .args(["-a", "Orbit", "--", &n.title, &n.body])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

#[cfg(all(windows, not(test)))]
fn deliver_blocking(n: &Notification) {
    use std::os::windows::process::CommandExt;
    // Texto vai por variavel de ambiente: nada e interpolado no script.
    const SCRIPT: &str = r#"[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
$t = [Windows.UI.Notifications.ToastNotificationManager]::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02)
$x = $t.GetElementsByTagName('text')
$x.Item(0).AppendChild($t.CreateTextNode($env:ORBIT_NOTIFY_TITLE)) | Out-Null
$x.Item(1).AppendChild($t.CreateTextNode($env:ORBIT_NOTIFY_BODY)) | Out-Null
$toast = [Windows.UI.Notifications.ToastNotification]::new($t)
[Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe').Show($toast)"#;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let _ = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            SCRIPT,
        ])
        .env("ORBIT_NOTIFY_TITLE", &n.title)
        .env("ORBIT_NOTIFY_BODY", &n.body)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

#[cfg(all(not(unix), not(windows), not(test)))]
fn deliver_blocking(_n: &Notification) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn sid() -> SessionId {
        SessionId::new_v4()
    }

    #[test]
    fn threshold_is_inclusive_at_ten_seconds() {
        let mut n = Notifier::default();
        let s = sid();
        let t = Instant::now();
        assert!(n
            .command_finished(true, s, "make", Duration::from_millis(9_900), Some(0), t)
            .is_none());
        assert!(n
            .command_finished(true, s, "make", Duration::from_secs(10), Some(0), t)
            .is_some());
    }

    #[test]
    fn failure_changes_text() {
        let ok = command_notification("make", Duration::from_secs(12), Some(0));
        let bad = command_notification("make", Duration::from_secs(12), Some(2));
        assert_eq!(ok.title, "Comando concluído");
        assert_eq!(bad.title, "Comando falhou (código 2)");
        assert!(bad.body.contains("12 s"));
    }

    #[test]
    fn command_is_first_line_and_truncated() {
        let long = format!("{}\nsegunda", "a".repeat(80));
        let n = command_notification(&long, Duration::from_secs(75), None);
        assert!(!n.body.contains("segunda"));
        assert!(n.body.starts_with(&"a".repeat(60)));
        assert!(n.body.contains('…'));
        assert!(n.body.contains("1 min 15 s"));
    }

    #[test]
    fn disabled_config_never_notifies() {
        let mut n = Notifier::default();
        let s = sid();
        let t = Instant::now();
        assert!(n
            .command_finished(false, s, "x", Duration::from_secs(60), Some(0), t)
            .is_none());
        n.agent_status(false, s, AgentStatus::Running, "Claude", t);
        assert!(n
            .agent_status(false, s, AgentStatus::WaitingInput, "Claude", t)
            .is_none());
    }

    #[test]
    fn cooldown_blocks_repeats_per_session() {
        let mut n = Notifier::default();
        let s = sid();
        let t = Instant::now();
        let d = Duration::from_secs(20);
        assert!(n.command_finished(true, s, "a", d, Some(0), t).is_some());
        assert!(n
            .command_finished(true, s, "b", d, Some(0), t + Duration::from_secs(1))
            .is_none());
        assert!(n
            .command_finished(true, s, "c", d, Some(0), t + Duration::from_secs(4))
            .is_some());
        assert!(n
            .command_finished(true, sid(), "d", d, Some(0), t)
            .is_some());
    }

    #[test]
    fn running_to_waiting_notifies_once() {
        let mut n = Notifier::default();
        let s = sid();
        let t = Instant::now();
        assert!(n
            .agent_status(true, s, AgentStatus::Running, "Claude", t)
            .is_none());
        let got = n
            .agent_status(true, s, AgentStatus::WaitingInput, "Claude", t)
            .expect("transicao notifica");
        assert_eq!(got.title, "Agente aguarda você");
        assert_eq!(got.body, "Claude");
        assert!(n
            .agent_status(
                true,
                s,
                AgentStatus::WaitingInput,
                "Claude",
                t + Duration::from_secs(1)
            )
            .is_none());
    }

    #[test]
    fn waiting_to_exited_notifies_and_boot_does_not() {
        let mut n = Notifier::default();
        let s = sid();
        let t = Instant::now();
        assert!(n
            .agent_status(true, s, AgentStatus::WaitingInput, "Codex", t)
            .is_none());
        let got = n
            .agent_status(
                true,
                s,
                AgentStatus::Exited,
                "Codex",
                t + Duration::from_secs(5),
            )
            .expect("encerrou");
        assert_eq!(got.title, "Agente encerrado");
        assert!(n
            .agent_status(
                true,
                s,
                AgentStatus::Exited,
                "Codex",
                t + Duration::from_secs(9)
            )
            .is_none());
    }

    #[test]
    fn idle_to_exited_does_not_notify() {
        let mut n = Notifier::default();
        let s = sid();
        let t = Instant::now();
        n.agent_status(true, s, AgentStatus::Idle, "x", t);
        assert!(n
            .agent_status(true, s, AgentStatus::Exited, "x", t)
            .is_none());
    }
}
