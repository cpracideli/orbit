//! Regras da fila de pedidos ([`orbit_core::agent_queue`]) sobre um agente aberto: quando ele pode
//! receber o próximo e quando o que estava com ele acabou. O app e o `orbit-server` olham os
//! agentes cada um do seu jeito e decidem por aqui.

use chrono::{DateTime, Duration, Utc};
use orbit_core::agent_queue::{AgentQueue, TaskState};
use orbit_core::remote::{RemoteMessage, RemoteQueueAgent, RemoteQueueTask, MAX_REMOTE_QUEUE};
use orbit_core::usage_stop::Held;
use orbit_core::AgentStateMachine;

/// Um agente que não avisa quando termina precisa de ao menos este tempo num pedido para a tela
/// parada valer como fim.
const MIN_TASK_TIME: Duration = Duration::seconds(5);

/// Depois deste tempo sem tecla, a tela já mostra o que ficou no campo do agente.
const DRAFT_CHECK: Duration = Duration::seconds(2);

/// Linhas do fim da tela em que fica o campo do agente.
const PROMPT_LINES: usize = 6;

/// Por que um agente não recebe o próximo agora.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hold {
    Working,
    /// Espera uma resposta da pessoa.
    Asking,
    /// Há texto digitado no campo dele.
    Draft,
    /// Parado no limite de uso da conta, até este horário se ela o informou.
    UsageLimit(Option<DateTime<Utc>>),
}

impl Hold {
    /// Como o motivo vai para o celular.
    pub fn code(self) -> &'static str {
        match self {
            Self::Asking => "asking",
            Self::Draft => "draft",
            Self::UsageLimit(_) => "limit",
            Self::Working => "working",
        }
    }

    /// Quando o motivo passa sozinho, se dá para saber.
    pub fn until(self) -> Option<DateTime<Utc>> {
        match self {
            Self::UsageLimit(reset) => reset,
            _ => None,
        }
    }
}

/// O que o host sabe de um agente aberto.
pub struct Agent<'a> {
    pub tracker: &'a AgentStateMachine,
    /// Há um pedido de permissão, uma pergunta ou um pedido de senha sem resposta.
    pub asking: bool,
    /// Limite de uso que o segura.
    pub usage: Option<Held>,
    /// Ainda não está pronto para um texto: abrindo, ou com outro a caminho.
    pub busy: bool,
    /// O que está na tela dele. Só é lido quando o resto não decide.
    pub screen: &'a dyn Fn() -> String,
}

impl Agent<'_> {
    /// O que impede o agente de receber um pedido agora.
    pub fn hold(&self, now: DateTime<Utc>) -> Option<Hold> {
        if self.asking || self.tracker.wait_reason().is_ask() {
            return Some(Hold::Asking);
        }
        if self.tracker.has_draft() {
            return Some(Hold::Draft);
        }
        // Um texto novo cancelaria a espera do próprio agente.
        if let Some(held) = self.usage {
            return Some(Hold::UsageLimit(held.reset));
        }
        if self.busy || !self.tracker.is_free(now) {
            return Some(Hold::Working);
        }
        screen_asks_choice(&(self.screen)()).then_some(Hold::Asking)
    }

    /// Como está o pedido que saiu para ele em `since`.
    pub fn outcome(&self, text: &str, since: DateTime<Utc>, now: DateTime<Utc>) -> Outcome {
        if now.signed_duration_since(since) < MIN_TASK_TIME || !self.tracker.is_free(now) {
            return Outcome::Going;
        }
        // Parado no limite de uso: ele mesmo continua quando voltar.
        if self.usage.is_some() {
            return Outcome::Going;
        }
        // `/clear` e `/compact` terminam sem aviso.
        if self.tracker.is_guided() && !text.starts_with('/') {
            // Parou sem dizer que terminou: Esc, limite de uso ou erro.
            return Outcome::Stopped;
        }
        if self.hold(now).is_none() {
            Outcome::Done
        } else {
            Outcome::Going
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Going,
    Done,
    /// Parou no meio.
    Stopped,
}

/// A contagem de teclas diz que ficou texto no campo, mas já dá para conferir na tela.
pub fn draft_in_doubt(tracker: &AgentStateMachine, now: DateTime<Utc>) -> bool {
    let quiet = |at: DateTime<Utc>| now.signed_duration_since(at) >= DRAFT_CHECK;
    tracker.has_draft() && tracker.last_input_at().is_some_and(quiet)
}

/// O campo do agente aparece na tela e não tem nada escrito.
pub fn prompt_is_empty(screen: &str) -> bool {
    screen
        .lines()
        .rev()
        .map(|line| line.trim_matches([' ', '\u{a0}', '│', '┃', '|']))
        .filter(|line| !line.is_empty())
        .take(PROMPT_LINES)
        .find(|line| line.starts_with(['❯', '›']))
        .is_some_and(|line| line.chars().count() == 1)
}

/// Linhas do fim da tela em que uma pergunta aberta aparece.
const CHOICE_LINES: usize = 14;

/// O fim da tela do agente mostra uma escolha: uma opção numerada marcada (`❯ 1. Sim`) ou o
/// rodapé de confirmação do Claude Code. Colar um texto e apertar Enter ali responderia a ela.
pub fn screen_asks_choice(screen: &str) -> bool {
    screen
        .lines()
        .rev()
        .filter(|line| !line.trim().is_empty())
        .take(CHOICE_LINES)
        .any(|line| picked_option(line) || confirm_footer(line))
}

fn picked_option(line: &str) -> bool {
    let line = line.trim_start_matches([' ', '│', '┃', '|']);
    let Some(rest) = line.strip_prefix('❯').or_else(|| line.strip_prefix('›')) else {
        return false;
    };
    let rest = rest.trim_start();
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    digits > 0 && rest[digits..].starts_with(". ")
}

/// `enter to confirm · esc to cancel` e variações.
fn confirm_footer(line: &str) -> bool {
    let line = line.to_lowercase();
    ["enter to confirm", "enter to select"]
        .iter()
        .any(|hint| line.contains(hint))
}

/// Abas com o mesmo nome ganham um número, para a pessoa saber qual é qual.
pub fn number_repeated(titles: &mut [String]) {
    let all = titles.to_vec();
    for (i, title) in titles.iter_mut().enumerate() {
        if all.iter().filter(|t| **t == all[i]).count() > 1 {
            let n = all[..=i].iter().filter(|t| **t == all[i]).count();
            *title = format!("{} {n}", all[i]);
        }
    }
}

/// A fila como o celular a mostra.
pub fn remote_state(list: &AgentQueue, agents: Vec<RemoteQueueAgent>) -> RemoteMessage {
    let secs = |at: DateTime<Utc>| at.timestamp();
    let tasks = list.tasks().iter().take(MAX_REMOTE_QUEUE).map(|t| {
        let (state, session, started_at, finished_at) = match t.state {
            TaskState::Waiting => ("waiting", None, None, None),
            TaskState::Running { session, since } => {
                ("running", Some(session), Some(secs(since)), None)
            }
            TaskState::Done { session, since, at } => {
                ("done", Some(session), Some(secs(since)), Some(secs(at)))
            }
            TaskState::Stopped { session, since } => {
                ("stopped", Some(session), Some(secs(since)), None)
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
    RemoteMessage::QueueState {
        tasks: tasks.collect(),
        pause: list.pause().map(|pause| pause.code().to_string()),
        agents,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbit_core::AgentKind;

    fn at(ms: i64) -> DateTime<Utc> {
        DateTime::from_timestamp_millis(1_700_000_000_000 + ms).unwrap()
    }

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

    #[test]
    fn open_choice_on_the_agent_screen_is_noticed() {
        assert!(screen_asks_choice(
            "Do you want to proceed?\r\n ❯ 1. Yes\r\n   2. No"
        ));
        assert!(screen_asks_choice("│ ❯ 2. No, exit"));
        assert!(screen_asks_choice("› 1. Approve and run now"));
        assert!(screen_asks_choice(
            "❯ No, exit\n  Yes, I trust this folder\n\n enter to confirm · esc to cancel"
        ));
        // Uma pergunta já respondida que ficou para trás na tela não conta.
        let answered = format!("❯ 1. Yes\n{}❯ ", "● feito\n".repeat(20));
        assert!(!screen_asks_choice(&answered));
        assert!(!screen_asks_choice("❯ \n  ? for shortcuts"));
        assert!(!screen_asks_choice("❯ corrija 1. o nome"));
        assert!(!screen_asks_choice("1. primeiro passo"));
    }

    #[test]
    fn a_request_waits_for_whatever_the_enter_could_answer_or_mix_with() {
        let mut tracker = AgentStateMachine::new(AgentKind::Claude, at(0));
        tracker.on_prompt(at(0));
        let hold = |tracker: &AgentStateMachine, change: &dyn Fn(&mut Agent), screen: &str| {
            let screen = || screen.to_string();
            let mut agent = Agent {
                tracker,
                asking: false,
                usage: None,
                busy: false,
                screen: &screen,
            };
            change(&mut agent);
            agent.hold(at(60_000))
        };
        let same = |_: &mut Agent| {};
        assert_eq!(hold(&tracker, &same, ""), Some(Hold::Working));
        tracker.on_finished(at(1_000));
        assert_eq!(hold(&tracker, &same, "❯ "), None);
        assert_eq!(hold(&tracker, &same, "❯ 1. Sim"), Some(Hold::Asking));
        assert_eq!(hold(&tracker, &|a| a.asking = true, ""), Some(Hold::Asking));
        assert_eq!(hold(&tracker, &|a| a.busy = true, ""), Some(Hold::Working));
        let limit = |a: &mut Agent| a.usage = Some(Held { reset: Some(at(9)) });
        assert_eq!(
            hold(&tracker, &limit, ""),
            Some(Hold::UsageLimit(Some(at(9))))
        );
        tracker.on_pty_write(b"meu texto", at(2_000));
        assert_eq!(hold(&tracker, &same, ""), Some(Hold::Draft));
        assert!(!draft_in_doubt(&tracker, at(3_000)) && draft_in_doubt(&tracker, at(5_000)));
    }

    #[test]
    fn a_request_ends_only_when_the_agent_says_so_or_goes_quiet() {
        let outcome = |tracker: &AgentStateMachine, usage, text: &str, ms| {
            let agent = Agent {
                tracker,
                asking: false,
                usage,
                busy: false,
                screen: &|| "❯ ".to_string(),
            };
            agent.outcome(text, at(0), at(ms))
        };
        // Sem avisos, a tela parada vale como fim.
        let mut quiet = AgentStateMachine::new(AgentKind::Codex, at(0));
        quiet.on_output(b"trabalhando", at(100));
        quiet.tick(at(30_000));
        assert_eq!(outcome(&quiet, None, "x", 4_000), Outcome::Going);
        assert_eq!(outcome(&quiet, None, "x", 31_000), Outcome::Done);
        // Quem avisa e parou sem avisar foi interrompido, menos num comando.
        let mut guided = AgentStateMachine::new(AgentKind::Claude, at(0));
        guided.on_prompt(at(0));
        assert_eq!(outcome(&guided, None, "x", 31_000), Outcome::Going);
        guided.on_failed(at(1_000));
        assert_eq!(outcome(&guided, None, "x", 31_000), Outcome::Stopped);
        assert_eq!(outcome(&guided, None, "/clear", 31_000), Outcome::Done);
        let held = Some(Held { reset: None });
        assert_eq!(outcome(&guided, held, "x", 31_000), Outcome::Going);
    }
}
