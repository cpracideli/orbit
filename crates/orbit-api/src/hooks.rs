//! Ouvinte local dos hooks do Claude Code ([`orbit_core::agent_hooks`]) e do GitHub Copilot CLI
//! ([`orbit_core::copilot_hooks`]), e do plugin do OpenCode ([`orbit_core::opencode_hooks`]). Os
//! dois últimos só avisam: nenhum pedido deles fica esperando aqui.
//!
//! Cada aba do Claude aberta pelo Orbit manda para cá quando começa um pedido, pede permissão
//! e termina. Um pedido de permissão fica com a conexão aberta até alguém responder: aqui, no
//! celular ou no próprio terminal (aí o Claude fecha a conexão e o pedido deixa de valer).
//!
//! Só escuta em `127.0.0.1`, com um código sorteado a cada execução que vai para o Claude pelo
//! ambiente. O código só serve para avisar: quem o tem não consegue responder pedido nenhum.

use std::collections::HashMap;
use std::io;
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use orbit_core::agent_conversations::valid_id;
use orbit_core::agent_hooks::{self, Ask, AskKind, Decision, Signal, ToolUse};
use orbit_core::{SessionId, WaitReason};
use serde_json::Value;
use uuid::Uuid;

use crate::http;
use crate::server::authorize;
use crate::{discovery, ApiError};

/// Pedidos ao mesmo tempo. Cada permissão parada ocupa um.
const MAX_CONNECTIONS: usize = 128;
/// De quanto em quanto tempo se confere se o Claude ainda espera a resposta.
const ALIVE_CHECK: Duration = Duration::from_millis(250);

/// O que o app precisa saber.
#[derive(Debug, Clone)]
pub enum HookEvent {
    /// Conversa do agente na aba. Vem antes de cada um dos outros avisos do agente, porque
    /// ela muda no meio da aba (`/clear`, `/resume`).
    Conversation { session: SessionId, id: String },
    Prompt {
        session: SessionId,
        text: String,
        /// When the notice arrived: the agent waits [`agent_hooks::PROMPT_BUDGET`] from here.
        received: Instant,
    },
    /// The [`OnPrompt`] step blocked this request, and the agent did not get it.
    Blocked { session: SessionId, reason: String },
    /// The [`Gate`] kept this request, and the agent did not get it.
    Taken { session: SessionId, text: String },
    Asked {
        id: Uuid,
        session: SessionId,
        ask: Arc<Ask>,
        /// The [`OnToolUse`] step wants the user to decide, whatever the autonomy level.
        only_user: bool,
    },
    /// O agente espera uma resposta que só o terminal pode dar.
    Waiting {
        session: SessionId,
        reason: WaitReason,
        message: Option<String>,
    },
    /// Esse diálogo foi respondido no terminal.
    Answered { session: SessionId },
    /// O pedido foi respondido por aqui ou no terminal, ou o agente fechou.
    Settled { id: Uuid },
    Finished {
        session: SessionId,
        /// Primeira linha da última mensagem do agente.
        message: Option<String>,
        /// The whole last message, capped and not masked (see [`Signal::Finished`]).
        response: Option<String>,
    },
    /// O agente parou por um erro, com a mensagem dele.
    Failed {
        session: SessionId,
        message: Option<String>,
    },
}

pub type OnEvent = Arc<dyn Fn(HookEvent) + Send + Sync>;

/// Sees each request before the agent. `Some` keeps it, and the text says why in the terminal.
pub type Gate = Arc<dyn Fn(SessionId, &str) -> Option<String> + Send + Sync>;

/// What happens to a request that the [`Gate`] let through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PromptReply {
    Pass,
    /// It goes on with this text next to it.
    Context(String),
    /// The agent does not get it. The text says why in the terminal.
    Block(String),
}

/// Runs after the [`Gate`], on the thread of the request, which arrived at the given time.
pub type OnPrompt = Arc<dyn Fn(SessionId, &str, Instant) -> PromptReply + Send + Sync>;

/// What the agent asked about a tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolStage {
    /// It is about to run it. Tools that never ask for permission also come here.
    Use,
    /// It needs permission for it. In most tabs the tool came through [`ToolStage::Use`] before.
    Permission,
}

/// What happens to a tool. Nothing here can allow one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolReply {
    /// The usual rules apply.
    Pass,
    /// The user decides, for this reason.
    Ask(String),
    /// It does not run, and the agent gets this reason.
    Deny(String),
}

/// Sees a tool before it runs, on the thread of the request, which arrived at the given time.
pub type OnToolUse =
    Arc<dyn Fn(SessionId, &ToolUse, ToolStage, Instant) -> ToolReply + Send + Sync>;

/// Resultado de uma resposta.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answered {
    Sent,
    /// Já respondido, ou o agente desistiu.
    NotFound,
    /// A resposta não serve para este pedido (falta responder uma pergunta).
    DoesNotFit,
}

struct Waiting {
    ask: Arc<Ask>,
    reply: Sender<Value>,
}

struct Shared {
    port: u16,
    token: String,
    on_event: OnEvent,
    gate: Option<Gate>,
    on_prompt: Option<OnPrompt>,
    on_tool_use: Option<OnToolUse>,
    waiting: Mutex<HashMap<Uuid, Waiting>>,
    stop: AtomicBool,
    active: AtomicUsize,
}

impl Shared {
    fn waiting(&self) -> MutexGuard<'_, HashMap<Uuid, Waiting>> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Ouvinte ligado. Soltar desliga e devolve os pedidos em aberto ao terminal.
pub struct HookServer {
    shared: Arc<Shared>,
}

impl HookServer {
    pub fn start(on_event: OnEvent) -> io::Result<Self> {
        Self::start_with(on_event, None, None, None)
    }

    /// Like [`HookServer::start`], with a gate that may keep a request from the agent, a step that
    /// may block it or add context to it, and one that may stop a tool or make the user decide.
    pub fn start_with(
        on_event: OnEvent,
        gate: Option<Gate>,
        on_prompt: Option<OnPrompt>,
        on_tool_use: Option<OnToolUse>,
    ) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let shared = Arc::new(Shared {
            port: listener.local_addr()?.port(),
            token: discovery::random_token(),
            on_event,
            gate,
            on_prompt,
            on_tool_use,
            waiting: Mutex::new(HashMap::new()),
            stop: AtomicBool::new(false),
            active: AtomicUsize::new(0),
        });
        let accept = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("orbit-hooks".to_string())
            .spawn(move || accept_loop(&listener, &accept))?;
        Ok(Self { shared })
    }

    pub fn port(&self) -> u16 {
        self.shared.port
    }

    /// Código que o Claude recebe pela variável [`agent_hooks::TOKEN_ENV`].
    pub fn token(&self) -> &str {
        &self.shared.token
    }

    /// Responde a um pedido em aberto. O evento [`HookEvent::Settled`] vem em seguida.
    pub fn answer(&self, id: Uuid, decision: &Decision) -> Answered {
        let mut waiting = self.shared.waiting();
        let Some(entry) = waiting.get(&id) else {
            return Answered::NotFound;
        };
        if !agent_hooks::decision_fits(&entry.ask, decision) {
            return Answered::DoesNotFit;
        }
        let reply = agent_hooks::decision_reply(&entry.ask, decision);
        match waiting.remove(&id).map(|entry| entry.reply.send(reply)) {
            Some(Ok(())) => Answered::Sent,
            _ => Answered::NotFound,
        }
    }

    /// Deixa o pedido só com o terminal (a aba não é do Orbit, por exemplo).
    pub fn skip(&self, id: Uuid) {
        if let Some(entry) = self.shared.waiting().remove(&id) {
            let _ = entry.reply.send(agent_hooks::no_decision());
        }
    }
}

impl Drop for HookServer {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        self.shared.waiting().clear();
        // Acorda o `accept` para a thread sair e a porta fechar já.
        let _ = TcpStream::connect_timeout(
            &(Ipv4Addr::LOCALHOST, self.shared.port).into(),
            Duration::from_millis(500),
        );
    }
}

fn accept_loop(listener: &TcpListener, shared: &Arc<Shared>) {
    for stream in listener.incoming() {
        if shared.stop.load(Ordering::SeqCst) {
            return;
        }
        let Ok(stream) = stream else { continue };
        if shared.active.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
            shared.active.fetch_sub(1, Ordering::SeqCst);
            let _ = write(&stream, 503, &agent_hooks::no_decision());
            continue;
        }
        let worker = Arc::clone(shared);
        std::thread::spawn(move || {
            let _ = handle(&stream, &worker);
            worker.active.fetch_sub(1, Ordering::SeqCst);
        });
    }
}

fn write(stream: &TcpStream, status: u16, body: &Value) -> io::Result<()> {
    http::write_json(stream, status, body.to_string().as_bytes())
}

fn refuse(stream: &TcpStream, status: u16, err: &ApiError) -> io::Result<()> {
    write(
        stream,
        status,
        &serde_json::json!({ "error": err.message.as_str() }),
    )
}

fn handle(stream: &TcpStream, shared: &Shared) -> io::Result<()> {
    let request = match http::read_request(stream) {
        Ok(request) => request,
        Err(err) => return refuse(stream, 400, &ApiError::invalid(err.to_string())),
    };
    let received = Instant::now();
    if let Err((status, err)) = authorize(&request, shared.port, &shared.token) {
        return refuse(stream, status, &err);
    }
    let session = request
        .path
        .strip_prefix("/hook/")
        .and_then(|id| id.parse::<SessionId>().ok());
    let Some(session) = session.filter(|_| request.method == "POST") else {
        return refuse(stream, 404, &ApiError::not_found("Unknown path."));
    };
    let body = serde_json::from_slice::<Value>(&request.body).ok();
    let signal = body.as_ref().and_then(agent_hooks::parse);
    if let Some(Signal::ToolUse(tool)) = &signal {
        let step = shared.on_tool_use.as_ref();
        let reply = step.map_or(ToolReply::Pass, |step| {
            step(session, tool, ToolStage::Use, received)
        });
        let answer = match reply {
            ToolReply::Pass => agent_hooks::no_decision(),
            ToolReply::Ask(reason) => agent_hooks::tool_asks(&reason),
            ToolReply::Deny(reason) => agent_hooks::tool_denied(&reason),
        };
        return write(stream, 200, &answer);
    }
    let conversation = body.as_ref().and_then(agent_hooks::conversation);
    if let (Some(_), Some(id)) = (&signal, conversation.filter(|id| valid_id(id))) {
        (shared.on_event)(HookEvent::Conversation {
            session,
            id: id.to_string(),
        });
    }
    let mut reply = agent_hooks::no_decision();
    let event = match signal {
        Some(Signal::Ask(ask)) => {
            let step = shared.on_tool_use.as_ref();
            let reply = match step.filter(|_| ask.kind == AskKind::Tool) {
                Some(step) => step(session, &ask.tool_use(), ToolStage::Permission, received),
                None => ToolReply::Pass,
            };
            let only_user = match reply {
                ToolReply::Pass => false,
                ToolReply::Ask(_) => true,
                ToolReply::Deny(reason) => {
                    let decision = Decision::Deny(Some(agent_hooks::tool_reason(&reason)));
                    let answer = agent_hooks::decision_reply(&ask, &decision);
                    return write(stream, 200, &answer);
                }
            };
            return wait_for_decision(stream, shared, session, *ask, only_user);
        }
        Some(Signal::Prompt(text)) => {
            let taken = shared.gate.as_ref().and_then(|gate| gate(session, &text));
            if let Some(reason) = taken {
                (shared.on_event)(HookEvent::Taken { session, text });
                return write(stream, 200, &agent_hooks::prompt_taken(&reason));
            }
            let step = shared.on_prompt.as_ref();
            match step.map_or(PromptReply::Pass, |step| step(session, &text, received)) {
                PromptReply::Pass => {}
                PromptReply::Context(context) => reply = agent_hooks::prompt_context(&context),
                PromptReply::Block(reason) => {
                    let answer = agent_hooks::prompt_taken(&reason);
                    (shared.on_event)(HookEvent::Blocked { session, reason });
                    return write(stream, 200, &answer);
                }
            }
            HookEvent::Prompt {
                session,
                text,
                received,
            }
        }
        Some(Signal::Finished { message, response }) => HookEvent::Finished {
            session,
            message,
            response,
        },
        Some(Signal::Failed(message)) => HookEvent::Failed { session, message },
        Some(Signal::Waiting(reason, message)) => HookEvent::Waiting {
            session,
            reason,
            message,
        },
        Some(Signal::Answered) => HookEvent::Answered { session },
        Some(Signal::ToolUse(_)) | None => {
            return write(stream, 200, &agent_hooks::no_decision());
        }
    };
    // Avisa antes de responder: o próximo evento desta aba só vem depois da resposta, então a
    // ordem se mantém.
    (shared.on_event)(event);
    write(stream, 200, &reply)
}

fn wait_for_decision(
    stream: &TcpStream,
    shared: &Shared,
    session: SessionId,
    ask: Ask,
    only_user: bool,
) -> io::Result<()> {
    let id = Uuid::new_v4();
    let ask = Arc::new(ask);
    let (reply, decided) = channel();
    shared.waiting().insert(
        id,
        Waiting {
            ask: Arc::clone(&ask),
            reply,
        },
    );
    (shared.on_event)(HookEvent::Asked {
        id,
        session,
        ask,
        only_user,
    });
    let answer = loop {
        match decided.recv_timeout(ALIVE_CHECK) {
            Ok(answer) => break Some(answer),
            Err(RecvTimeoutError::Timeout) if still_open(stream) => {}
            Err(_) => break None,
        }
    };
    shared.waiting().remove(&id);
    let sent = match &answer {
        Some(answer) => write(stream, 200, answer),
        None => Ok(()),
    };
    (shared.on_event)(HookEvent::Settled { id });
    sent
}

/// `false` quando o outro lado fechou a conexão.
fn still_open(stream: &TcpStream) -> bool {
    if stream.set_nonblocking(true).is_err() {
        return false;
    }
    let open = match stream.peek(&mut [0u8; 1]) {
        Ok(read) => read > 0,
        Err(err) => err.kind() == io::ErrorKind::WouldBlock,
    };
    stream.set_nonblocking(false).is_ok() && open
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;
    use std::sync::mpsc::Receiver;

    const WAIT: Duration = Duration::from_secs(10);

    fn start() -> (HookServer, Receiver<HookEvent>) {
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        let server = HookServer::start(Arc::new(move |event| {
            let _ = tx.lock().unwrap().send(event);
        }))
        .unwrap();
        (server, rx)
    }

    fn post(port: u16, token: &str, session: SessionId, body: Value) -> (u16, Value) {
        let auth = format!("Bearer {token}");
        let (status, body) = http::request(
            port,
            "POST",
            &format!("/hook/{session}"),
            &[("Authorization", &auth)],
            body.to_string().as_bytes(),
            WAIT,
        )
        .unwrap();
        (status, serde_json::from_slice(&body).unwrap())
    }

    fn bash() -> Value {
        json!({"hook_event_name": "PermissionRequest", "tool_name": "Bash",
               "tool_input": {"command": "npm test"}})
    }

    #[test]
    fn a_gate_keeps_a_prompt_from_the_agent() {
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        let gate: Gate = Arc::new(|_, text| text.contains("split").then(|| "Orbit has it".into()));
        let server = HookServer::start_with(
            Arc::new(move |event| {
                let _ = tx.lock().unwrap().send(event);
            }),
            Some(gate),
            None,
            None,
        )
        .unwrap();
        let session = SessionId::new_v4();
        let send = |prompt: &str| {
            let body = json!({"hook_event_name": "UserPromptSubmit", "prompt": prompt});
            post(server.port(), server.token(), session, body)
        };
        assert_eq!(
            send("split this"),
            (200, json!({"decision": "block", "reason": "Orbit has it"}))
        );
        assert!(
            matches!(rx.recv_timeout(WAIT), Ok(HookEvent::Taken { text, .. }) if text == "split this")
        );
        assert_eq!(send("hello"), (200, json!({})));
        assert!(
            matches!(rx.recv_timeout(WAIT), Ok(HookEvent::Prompt { text, .. }) if text == "hello")
        );
    }

    #[test]
    fn a_prompt_step_adds_context_or_blocks_after_the_gate() {
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let calls = Arc::clone(&seen);
        let gate: Gate = Arc::new(|_, text| text.contains("split").then(|| "Orbit has it".into()));
        let step: OnPrompt = Arc::new(move |_, text, _| {
            calls.lock().unwrap().push(text.to_string());
            match text {
                "add" => PromptReply::Context("x".repeat(20_000)),
                "bad" => PromptReply::Block("no".into()),
                _ => PromptReply::Pass,
            }
        });
        let server = HookServer::start_with(
            Arc::new(move |event| {
                let _ = tx.lock().unwrap().send(event);
            }),
            Some(gate),
            Some(step),
            None,
        )
        .unwrap();
        let session = SessionId::new_v4();
        let send = |prompt: &str| {
            let body = json!({"hook_event_name": "UserPromptSubmit", "prompt": prompt});
            let (status, body) = post(server.port(), server.token(), session, body);
            assert_eq!(status, 200);
            (body, rx.recv_timeout(WAIT).unwrap())
        };
        let (_, event) = send("split and add");
        assert!(matches!(event, HookEvent::Taken { .. }));
        assert!(seen.lock().unwrap().is_empty(), "the gate comes first");

        let (body, event) = send("add");
        assert!(matches!(event, HookEvent::Prompt { .. }));
        let output = &body["hookSpecificOutput"];
        assert_eq!(output["hookEventName"], "UserPromptSubmit");
        let context = output["additionalContext"].as_str().unwrap();
        assert!(context.chars().count() <= agent_hooks::MAX_PROMPT_CONTEXT_CHARS);

        let (body, event) = send("bad");
        assert_eq!(body, json!({"decision": "block", "reason": "no"}));
        assert!(matches!(event, HookEvent::Blocked { reason, .. } if reason == "no"));

        assert_eq!(send("hello").0, json!({}));
        assert!(rx.try_recv().is_err(), "one event for each prompt");
    }

    #[test]
    fn a_tool_step_can_only_deny_or_ask() {
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        let step: OnToolUse = Arc::new(|_, tool, _, _| match tool.input.as_str() {
            input if input.contains("rm") => ToolReply::Deny("no\nrm".into()),
            input if input.contains("push") => ToolReply::Ask("sure?".into()),
            _ => ToolReply::Pass,
        });
        let server = HookServer::start_with(
            Arc::new(move |event| {
                let _ = tx.lock().unwrap().send(event);
            }),
            None,
            None,
            Some(step),
        )
        .unwrap();
        let session = SessionId::new_v4();
        let (port, token) = (server.port(), server.token().to_string());
        let send = move |event: &str, tool: &str, command: &str| {
            let body = json!({"hook_event_name": event, "tool_name": tool,
                              "tool_input": {"command": command}});
            post(port, &token, session, body).1
        };
        assert_eq!(send("PreToolUse", "Bash", "ls"), json!({}));
        let output = |body: Value| body["hookSpecificOutput"].clone();
        let denied = output(send("PreToolUse", "Bash", "rm x"));
        assert_eq!(denied["permissionDecision"], "deny");
        assert_eq!(denied["permissionDecisionReason"], "no rm");
        let asked = output(send("PreToolUse", "Bash", "git push"));
        assert_eq!(asked["permissionDecision"], "ask");
        assert!(rx.try_recv().is_err(), "a tool is not news for the app");

        let denied = output(send("PermissionRequest", "Bash", "rm x"));
        assert_eq!(
            denied["decision"],
            json!({"behavior": "deny", "message": "no rm"})
        );
        assert!(rx.try_recv().is_err(), "nobody is asked");
        for (tool, command, expected) in [
            ("Bash", "git push", true),
            ("Bash", "ls", false),
            // A plan is always decided by the user.
            ("ExitPlanMode", "rm", false),
        ] {
            let send = send.clone();
            let agent = std::thread::spawn(move || send("PermissionRequest", tool, command));
            let HookEvent::Asked { id, only_user, .. } = rx.recv_timeout(WAIT).unwrap() else {
                panic!("expected a request");
            };
            assert_eq!(only_user, expected, "{command}");
            server.skip(id);
            assert_eq!(agent.join().unwrap(), json!({}));
            assert!(matches!(
                rx.recv_timeout(WAIT),
                Ok(HookEvent::Settled { .. })
            ));
        }
    }

    #[test]
    fn the_conversation_in_the_tab_comes_before_what_happened_in_it() {
        let (server, events) = start();
        let session = SessionId::new_v4();
        let conversation = Uuid::new_v4().to_string();
        let send = |id: &str| {
            let body =
                json!({"hook_event_name": "UserPromptSubmit", "prompt": "oi", "session_id": id});
            post(server.port(), server.token(), session, body);
        };
        send(&conversation);
        assert!(matches!(
            events.recv_timeout(WAIT).unwrap(),
            HookEvent::Conversation { session: from, id } if from == session && id == conversation
        ));
        assert!(matches!(
            events.recv_timeout(WAIT).unwrap(),
            HookEvent::Prompt { .. }
        ));
        send("../outra");
        assert!(matches!(
            events.recv_timeout(WAIT).unwrap(),
            HookEvent::Prompt { .. }
        ));
    }

    #[test]
    fn a_permission_waits_for_the_answer_and_then_settles() {
        let (server, events) = start();
        let session = SessionId::new_v4();
        let (port, token) = (server.port(), server.token().to_string());
        let agent = std::thread::spawn(move || post(port, &token, session, bash()));

        let HookEvent::Asked {
            id,
            session: from,
            ask,
            only_user: false,
        } = events.recv_timeout(WAIT).unwrap()
        else {
            panic!("esperava o pedido");
        };
        assert_eq!(from, session);
        assert_eq!(ask.summary, "npm test");
        assert_eq!(
            server.answer(id, &Decision::Answer(vec!["x".into()])),
            Answered::DoesNotFit
        );
        assert_eq!(server.answer(id, &Decision::Allow), Answered::Sent);
        assert_eq!(server.answer(id, &Decision::Allow), Answered::NotFound);

        let (status, body) = agent.join().unwrap();
        assert_eq!(status, 200);
        assert_eq!(
            body["hookSpecificOutput"]["decision"]["behavior"],
            json!("allow")
        );
        assert!(matches!(
            events.recv_timeout(WAIT).unwrap(),
            HookEvent::Settled { id: settled } if settled == id
        ));
    }

    #[test]
    fn answering_in_the_terminal_settles_the_request() {
        let (server, events) = start();
        let body = bash().to_string();
        let mut agent = TcpStream::connect((Ipv4Addr::LOCALHOST, server.port())).unwrap();
        write!(
            agent,
            "POST /hook/{} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\n\
             Content-Length: {}\r\n\r\n{body}",
            SessionId::new_v4(),
            server.port(),
            server.token(),
            body.len()
        )
        .unwrap();
        let HookEvent::Asked { id, .. } = events.recv_timeout(WAIT).unwrap() else {
            panic!("esperava o pedido");
        };
        drop(agent);
        assert!(matches!(
            events.recv_timeout(WAIT).unwrap(),
            HookEvent::Settled { id: settled } if settled == id
        ));
        assert_eq!(server.answer(id, &Decision::Allow), Answered::NotFound);
    }

    #[test]
    fn prompt_and_finish_are_reported_and_answered_at_once() {
        let (server, events) = start();
        let session = SessionId::new_v4();
        let send = |body| post(server.port(), server.token(), session, body);
        assert_eq!(
            send(json!({"hook_event_name": "UserPromptSubmit", "prompt": "oi"})),
            (200, json!({}))
        );
        assert!(matches!(
            events.recv_timeout(WAIT).unwrap(),
            HookEvent::Prompt { session: from, .. } if from == session
        ));
        send(json!({"hook_event_name": "Stop", "last_assistant_message": "Pronto.\n\nMais"}));
        let HookEvent::Finished {
            message, response, ..
        } = events.recv_timeout(WAIT).unwrap()
        else {
            panic!("esperava o fim");
        };
        assert_eq!(message.as_deref(), Some("Pronto."));
        assert_eq!(response.as_deref(), Some("Pronto.\n\nMais"));
        assert_eq!(
            send(json!({"hook_event_name": "PreToolUse"})),
            (200, json!({}))
        );
        assert!(events.try_recv().is_err());
    }

    #[test]
    fn a_copilot_dialog_is_reported_without_holding_the_connection() {
        let (server, events) = start();
        let session = SessionId::new_v4();
        let conversation = Uuid::new_v4().to_string();
        let body = json!({"hook_event_name": "Notification", "sessionId": conversation,
                          "notification_type": "permission_prompt", "message": "Run command: ls"});
        assert_eq!(
            post(server.port(), server.token(), session, body),
            (200, json!({}))
        );
        assert!(matches!(
            events.recv_timeout(WAIT).unwrap(),
            HookEvent::Conversation { id, .. } if id == conversation
        ));
        assert!(matches!(
            events.recv_timeout(WAIT).unwrap(),
            HookEvent::Waiting { session: from, reason: WaitReason::Permission, message }
                if from == session && message.as_deref() == Some("Run command: ls")
        ));
    }

    #[test]
    fn strangers_and_browsers_are_refused() {
        let (server, events) = start();
        let session = SessionId::new_v4();
        assert_eq!(post(server.port(), "errado", session, bash()).0, 401);
        let auth = format!("Bearer {}", server.token());
        let path = format!("/hook/{session}");
        let call = |method: &str, path: &str, extra: &[(&str, &str)]| {
            let mut headers = vec![("Authorization", auth.as_str())];
            headers.extend(extra);
            http::request(server.port(), method, path, &headers, b"{}", WAIT)
                .unwrap()
                .0
        };
        assert_eq!(call("POST", &path, &[("Origin", "https://x.dev")]), 403);
        assert_eq!(call("GET", &path, &[]), 404);
        assert_eq!(call("POST", "/hook/nada", &[]), 404);
        assert!(events.try_recv().is_err());
    }

    #[test]
    fn closing_orbit_leaves_the_request_to_the_terminal() {
        let (server, events) = start();
        let (port, token) = (server.port(), server.token().to_string());
        let agent = std::thread::spawn(move || {
            let auth = format!("Bearer {token}");
            http::request(
                port,
                "POST",
                &format!("/hook/{}", SessionId::new_v4()),
                &[("Authorization", &auth)],
                bash().to_string().as_bytes(),
                WAIT,
            )
        });
        assert!(matches!(
            events.recv_timeout(WAIT).unwrap(),
            HookEvent::Asked { .. }
        ));
        drop(server);
        assert!(agent.join().unwrap().is_err(), "sem resposta do Orbit");
    }
}
