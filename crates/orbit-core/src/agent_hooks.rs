//! Avisos que o Claude Code manda ao Orbit pelos hooks dele: começou um pedido, quer
//! permissão, fez uma pergunta, terminou.
//!
//! O Orbit entra com os hooks no `--settings` da aba, do tipo `http`, apontados para o
//! ouvinte local dele. Com isso ele não precisa adivinhar o estado pelo silêncio da tela, e
//! um pedido de permissão pode ser respondido no cartão do Orbit ou no celular: o Claude
//! mostra o diálogo no terminal e espera a resposta do hook ao mesmo tempo, e vale a que
//! chegar primeiro.
//!
//! O GitHub Copilot CLI manda os mesmos avisos no mesmo formato ([`crate::copilot_hooks`]), mas
//! os pedidos dele só mudam o estado da aba: quem responde é o terminal. O plugin do OpenCode
//! ([`crate::opencode_hooks`]) também escreve neste formato.
//!
//! Aqui só há texto e regra, sem rede: montar as configurações, ler o que chega e escrever a
//! resposta.

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::i18n::{tr, trf};
use crate::WaitReason;

/// Variável com o código que o ouvinte local exige. Vai no ambiente, e não na linha de
/// comando, porque os argumentos de um processo aparecem para outras contas do computador.
pub const TOKEN_ENV: &str = "ORBIT_HOOK_TOKEN";

/// Eventos pedidos ao Claude Code. Todos existem em qualquer versão que tenha hooks `http`;
/// um nome que ele não conhece abre um aviso que trava a abertura.
pub const EVENTS: [&str; 4] = [
    "UserPromptSubmit",
    "PermissionRequest",
    "Stop",
    "StopFailure",
];

/// Primeira versão do Claude Code em que o Orbit usa os hooks. As anteriores continuam com o
/// estado lido pela tela.
pub const MIN_CLAUDE_VERSION: (u32, u32, u32) = (2, 1, 80);

/// Espera da resposta a um pedido de permissão, em segundos: o diálogo do terminal não tem
/// prazo, então o cartão também não some antes dele.
const ASK_TIMEOUT_SECS: u32 = 86_400;
const SIGNAL_TIMEOUT_SECS: u32 = 5;
/// Time Orbit has to answer a `UserPromptSubmit`, below [`SIGNAL_TIMEOUT_SECS`] so that the
/// answer still arrives. The plugins take their part first and the undo snapshot gets the rest.
pub const PROMPT_BUDGET: std::time::Duration = std::time::Duration::from_millis(4_500);
/// Most of [`PROMPT_BUDGET`] that the plugins may use.
pub const PROMPT_PLUGIN_BUDGET: std::time::Duration = std::time::Duration::from_secs(2);
/// Most characters of added context. Claude Code moves a longer one to a file.
pub const MAX_PROMPT_CONTEXT_CHARS: usize = 10_000;
/// Prazo de `claude --version`, quando não há outro jeito de saber a versão.
const VERSION_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

/// How long Claude Code waits for the answer about a tool. When it runs out the tool goes on, so it
/// is longer than [`TOOL_BUDGET`].
const TOOL_TIMEOUT_SECS: u32 = 15;
/// How long Orbit may take to answer about a tool: the 10 s a plugin may ask for, and some room.
pub const TOOL_BUDGET: std::time::Duration = std::time::Duration::from_secs(12);
/// Longest reason given to Claude Code for a denied or asked tool, in bytes.
pub const MAX_TOOL_REASON: usize = 1024;

/// Largest response kept, in bytes: what a plugin hook accepts.
pub const MAX_RESPONSE: usize = 256 * 1024;
/// How far back from [`MAX_RESPONSE`] a line or word end is looked for.
const CUT_WINDOW: usize = 4 * 1024;

/// Limites do que aparece no cartão e no celular.
const MAX_SUMMARY_CHARS: usize = 200;
const MAX_DETAIL_CHARS: usize = 6_000;
const MAX_QUESTIONS: usize = 8;
const MAX_OPTIONS: usize = 12;
const MAX_LABEL_CHARS: usize = 400;

/// Uma opção de uma pergunta do agente.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskOption {
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

/// Uma pergunta do agente (`AskUserQuestion`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskQuestion {
    pub question: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<AskOption>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub multi_select: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AskKind {
    /// Usar uma ferramenta: rodar um comando, mudar um arquivo.
    Tool,
    /// Responder perguntas com opções.
    Question,
    /// Aprovar o plano antes de o agente começar.
    Plan,
}

/// O que o agente está pedindo, já pronto para mostrar.
#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    pub kind: AskKind,
    /// Nome da ferramenta no Claude Code (`Bash`, `Edit`, `mcp__servidor__acao`).
    pub tool: String,
    /// Uma linha: o comando, o arquivo ou a pergunta.
    pub summary: String,
    /// O pedido por extenso (comando inteiro, trecho que muda, plano). Pode ser vazio.
    pub detail: String,
    /// Falta uma parte do pedido em `summary` e `detail`: quem responde precisa ver a aba.
    pub cut: bool,
    pub questions: Vec<AskQuestion>,
    /// Entrada original, devolvida junto com as respostas de uma pergunta ou a aprovação do
    /// plano: o Claude ignora um "permitir" sem ela nas ferramentas que falam com a pessoa.
    input: Value,
    /// Id of the tool call, when the agent sends it.
    use_id: Option<String>,
}

/// A tool the agent is about to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolUse {
    pub tool: String,
    /// The arguments as compact JSON, at most [`MAX_RESPONSE`] bytes. They are not masked.
    pub input: String,
    /// `input` is only the beginning.
    pub cut: bool,
    pub id: Option<String>,
    /// SHA-256 of the tool and of all of its arguments.
    pub hash: [u8; 32],
}

impl ToolUse {
    fn new(tool: &str, input: &Value, id: Option<String>) -> Self {
        let mut input = input.to_string();
        let mut hasher = Sha256::new();
        hasher.update(tool.as_bytes());
        hasher.update([0]);
        hasher.update(input.as_bytes());
        let cut = input.len() > MAX_RESPONSE;
        input.truncate(floor_boundary(&input, MAX_RESPONSE));
        Self {
            tool: tool.to_string(),
            input,
            cut,
            id,
            hash: hasher.finalize().into(),
        }
    }
}

/// The largest character boundary of `text` up to `at`.
fn floor_boundary(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

fn tool_use_id(body: &Value) -> Option<String> {
    let id = body.get("tool_use_id")?.as_str()?;
    (!id.is_empty() && id.len() <= 256).then(|| id.to_string())
}

/// Resposta da pessoa.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Deny(Option<String>),
    /// Uma resposta por pergunta, na ordem em que vieram.
    Answer(Vec<String>),
}

/// O que um hook contou.
#[derive(Debug, Clone, PartialEq)]
pub enum Signal {
    /// A pessoa mandou um pedido, com o texto dele; o agente começou a trabalhar.
    Prompt(String),
    Ask(Box<Ask>),
    /// The agent is about to run a tool, whether or not it needs permission.
    ToolUse(Box<ToolUse>),
    /// O agente terminou de responder.
    Finished {
        /// First line of its last message, for notices and cards.
        message: Option<String>,
        /// The whole last message, at most [`MAX_RESPONSE`] bytes. It is not masked.
        response: Option<String>,
    },
    /// O agente parou por um erro, como o limite de uso. Vem no lugar de `Finished`.
    Failed(Option<String>),
    /// O agente abriu no terminal um diálogo que só se responde lá, com o texto do aviso.
    Waiting(WaitReason, Option<String>),
    /// O diálogo de `Waiting` foi respondido no terminal. Só o OpenCode avisa.
    Answered,
}

/// Lê o corpo de um hook. `None` para um evento que o Orbit não usa.
pub fn parse(body: &Value) -> Option<Signal> {
    match body.get("hook_event_name")?.as_str()? {
        "UserPromptSubmit" => Some(Signal::Prompt(
            body.get("prompt")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        )),
        "PermissionRequest" => {
            let tool = body.get("tool_name")?.as_str()?;
            let input = body.get("tool_input").cloned().unwrap_or(Value::Null);
            let mut ask = ask(tool, input);
            ask.use_id = tool_use_id(body);
            Some(Signal::Ask(Box::new(ask)))
        }
        "PreToolUse" => {
            let tool = body.get("tool_name")?.as_str()?;
            let input = body.get("tool_input").unwrap_or(&Value::Null);
            Some(Signal::ToolUse(Box::new(ToolUse::new(
                tool,
                input,
                tool_use_id(body),
            ))))
        }
        "Stop" => Some(Signal::Finished {
            message: last_message(body),
            response: full_response(body),
        }),
        "StopFailure" => Some(Signal::Failed(last_message(body))),
        "Notification" => {
            let reason = match body.get("notification_type")?.as_str()? {
                "permission_prompt" => WaitReason::Permission,
                "elicitation_dialog" => WaitReason::Question,
                _ => return None,
            };
            let message = body.get("message").and_then(Value::as_str).map(first_line);
            Some(Signal::Waiting(
                reason,
                message
                    .filter(|line| !line.is_empty())
                    .map(|line| clip(&line, MAX_SUMMARY_CHARS)),
            ))
        }
        "DialogAnswered" => Some(Signal::Answered),
        _ => None,
    }
}

/// Conversa de onde veio o aviso. O Copilot escreve `sessionId` só no `Notification`.
pub fn conversation(body: &Value) -> Option<&str> {
    body.get("session_id")
        .or_else(|| body.get("sessionId"))?
        .as_str()
}

/// Primeira linha da última mensagem do agente; num erro, o texto dele.
fn last_message(body: &Value) -> Option<String> {
    body.get("last_assistant_message")
        .and_then(Value::as_str)
        .map(first_line)
        .filter(|line| !line.is_empty())
}

/// The whole last message of the agent, without control characters.
fn full_response(body: &Value) -> Option<String> {
    let text = body.get("last_assistant_message")?.as_str()?;
    let clean: String = text
        .replace("\r\n", "\n")
        .chars()
        .filter(|c| matches!(c, '\n' | '\t') || !c.is_control())
        .collect();
    let text = cut_response(clean.trim());
    (!text.is_empty()).then(|| text.to_string())
}

/// At most [`MAX_RESPONSE`] bytes of `text`. A longer one ends at a line or word, because half of
/// a secret would no longer be recognized and masked.
fn cut_response(text: &str) -> &str {
    if text.len() <= MAX_RESPONSE {
        return text;
    }
    let from = floor_boundary(text, MAX_RESPONSE - CUT_WINDOW);
    let to = floor_boundary(text, MAX_RESPONSE);
    let tail = &text[from..to];
    let end = tail
        .rfind('\n')
        .or_else(|| tail.rfind(char::is_whitespace))
        .unwrap_or(0);
    text[..from + end].trim_end()
}

fn ask(tool: &str, input: Value) -> Ask {
    let text = |key: &str| input.get(key).and_then(Value::as_str).unwrap_or_default();
    let (kind, summary, detail, questions) = match tool {
        "AskUserQuestion" => {
            let questions = questions(&input);
            let summary = questions
                .first()
                .map(|q| q.question.clone())
                .unwrap_or_else(|| tr("O agente fez uma pergunta").to_string());
            (AskKind::Question, summary, String::new(), questions)
        }
        "ExitPlanMode" => (
            AskKind::Plan,
            tr("Aprovar o plano e começar").to_string(),
            text("plan").to_string(),
            Vec::new(),
        ),
        _ => {
            let (summary, detail) = tool_text(tool, &input);
            (AskKind::Tool, summary, detail, Vec::new())
        }
    };
    let detail = detail.trim_end();
    let short = clip(&first_line(&summary), MAX_SUMMARY_CHARS);
    // O resumo pode ser só o começo, se o detalhe o repete por inteiro.
    let summary_lost = short != summary.trim() && !detail.contains(summary.trim());
    Ask {
        kind,
        tool: tool.to_string(),
        summary: short,
        cut: summary_lost || detail.chars().count() > MAX_DETAIL_CHARS,
        detail: clip(detail, MAX_DETAIL_CHARS),
        questions,
        input,
        use_id: None,
    }
}

/// Resumo e detalhe de uma ferramenta comum.
fn tool_text(tool: &str, input: &Value) -> (String, String) {
    let text = |key: &str| input.get(key).and_then(Value::as_str).unwrap_or_default();
    match tool {
        "Bash" | "PowerShell" => {
            let command = text("command").to_string();
            let unboxed = input.get("dangerouslyDisableSandbox") == Some(&Value::Bool(true));
            let detail = if unboxed {
                format!("[{}]\n{command}", tr("fora da área protegida do Claude"))
            } else {
                command.clone()
            };
            (command, detail)
        }
        "Write" => {
            let added = marked(text("content"), '+');
            (text("file_path").to_string(), added)
        }
        "Edit" | "MultiEdit" => {
            let one = |edit: &Value| {
                let part = |key: &str| edit.get(key).and_then(Value::as_str).unwrap_or_default();
                format!(
                    "{}{}",
                    marked(part("old_string"), '-'),
                    marked(part("new_string"), '+')
                )
            };
            let detail = match input.get("edits").and_then(Value::as_array) {
                Some(edits) => edits.iter().map(one).collect::<Vec<_>>().join("\n"),
                None => one(input),
            };
            (text("file_path").to_string(), detail)
        }
        "NotebookEdit" => (
            text("notebook_path").to_string(),
            marked(text("new_source"), '+'),
        ),
        "WebFetch" => (text("url").to_string(), text("prompt").to_string()),
        "WebSearch" => (text("query").to_string(), String::new()),
        _ => {
            if let Some(plain) = plain_text(tool, input) {
                return plain;
            }
            let shown = match input {
                Value::Null => String::new(),
                Value::Object(map) if map.is_empty() => String::new(),
                other => serde_json::to_string_pretty(other).unwrap_or_default(),
            };
            (tool_label(tool), shown)
        }
    }
}

/// `Read`, `Glob` e parecidas em texto comum: o que a ferramenta vai tocar na primeira linha e o
/// resto em `campo: valor`. `None`, e vale o JSON, para ferramentas de servidores MCP e para o que
/// o texto comum confundiria: campos dentro de campos e quebras de linha, que poderiam se passar
/// por outro campo.
fn plain_text(tool: &str, input: &Value) -> Option<(String, String)> {
    const TARGETS: [&str; 6] = [
        "file_path",
        "path",
        "url",
        "pattern",
        "query",
        "description",
    ];
    if tool.starts_with("mcp__") {
        return None;
    }
    let map = input.as_object()?;
    let target = *TARGETS
        .iter()
        .find(|key| map.get(**key).is_some_and(Value::is_string))?;
    let mut lines = Vec::with_capacity(map.len());
    for (key, value) in map {
        let shown = match value {
            Value::String(text) if !text.contains(['\n', '\r']) => text.clone(),
            Value::Number(_) | Value::Bool(_) => value.to_string(),
            _ => return None,
        };
        if key == target {
            lines.insert(0, shown);
        } else {
            lines.push(format!("{key}: {shown}"));
        }
    }
    let target = lines.first().filter(|text| !text.trim().is_empty())?;
    Some((target.clone(), lines.join("\n")))
}

impl Ask {
    /// The tool call this asks permission for, as `PreToolUse` reported it.
    pub fn tool_use(&self) -> ToolUse {
        ToolUse::new(&self.tool, &self.input, self.use_id.clone())
    }

    /// O resumo, sozinho, já é o pedido inteiro.
    pub fn summary_is_all(&self) -> bool {
        !self.cut && (self.detail.is_empty() || self.detail == self.summary)
    }

    /// Comando bruto enviado em ferramentas de shell (`Bash` / `PowerShell`), sem cortes.
    pub fn command_input(&self) -> Option<&str> {
        self.input.get("command").and_then(Value::as_str)
    }

    /// `true` quando o agente pediu para rodar fora do sandbox (`dangerouslyDisableSandbox`).
    pub fn disables_sandbox(&self) -> bool {
        self.input.get("dangerouslyDisableSandbox") == Some(&Value::Bool(true))
    }
}

/// `mcp__servidor__acao` vira `servidor: acao`.
pub fn tool_label(tool: &str) -> String {
    match tool
        .strip_prefix("mcp__")
        .and_then(|rest| rest.split_once("__"))
    {
        Some((server, action)) => format!("{server}: {action}"),
        None => tool.to_string(),
    }
}

/// O que o agente quer fazer, em poucas palavras: "quer rodar um comando".
pub fn wants(ask: &Ask) -> String {
    match (ask.kind, ask.tool.as_str()) {
        (AskKind::Question, _) => tr("fez uma pergunta").to_string(),
        (AskKind::Plan, _) => tr("quer aprovação do plano").to_string(),
        (_, "Bash" | "PowerShell") => tr("quer rodar um comando").to_string(),
        (_, "Write") => tr("quer criar ou trocar um arquivo").to_string(),
        (_, "Edit" | "MultiEdit" | "NotebookEdit") => tr("quer editar um arquivo").to_string(),
        (_, "WebFetch") => tr("quer abrir um endereço").to_string(),
        (_, "WebSearch") => tr("quer pesquisar na web").to_string(),
        (_, tool) => trf("quer usar {tool}", &[("tool", &tool_label(tool))]),
    }
}

fn questions(input: &Value) -> Vec<AskQuestion> {
    let list = |value: Option<&Value>| value.and_then(Value::as_array).cloned().unwrap_or_default();
    let text = |value: &Value, key: &str| {
        clip(
            value.get(key).and_then(Value::as_str).unwrap_or_default(),
            MAX_LABEL_CHARS,
        )
    };
    list(input.get("questions"))
        .iter()
        .take(MAX_QUESTIONS)
        .map(|q| AskQuestion {
            question: text(q, "question"),
            options: list(q.get("options"))
                .iter()
                .take(MAX_OPTIONS)
                .map(|o| AskOption {
                    label: text(o, "label"),
                    description: text(o, "description"),
                })
                .filter(|o| !o.label.is_empty())
                .collect(),
            multi_select: q
                .get("multiSelect")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        })
        .filter(|q| !q.question.is_empty())
        .collect()
}

/// Corpo da resposta de um hook que não decide nada.
pub fn no_decision() -> Value {
    json!({})
}

/// Answer that takes a request away from Claude: Orbit handles it. `reason` shows in the terminal
/// and stays out of the conversation.
pub fn prompt_taken(reason: &str) -> Value {
    json!({ "decision": "block", "reason": reason })
}

/// Answer that lets a request go on with `context` next to it. Claude Code has no way to replace
/// the request itself.
pub fn prompt_context(context: &str) -> Value {
    json!({
        "hookSpecificOutput": {
            "hookEventName": "UserPromptSubmit",
            "additionalContext": clip(context, MAX_PROMPT_CONTEXT_CHARS),
        }
    })
}

/// Answer that keeps a tool from running. The agent gets the reason.
pub fn tool_denied(reason: &str) -> Value {
    tool_reply("deny", reason)
}

/// Answer that makes the agent ask for permission, whatever its own rules say.
pub fn tool_asks(reason: &str) -> Value {
    tool_reply("ask", reason)
}

/// There is no "allow": a plugin only tightens what Claude Code does.
fn tool_reply(decision: &str, reason: &str) -> Value {
    json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": decision,
            "permissionDecisionReason": tool_reason(reason),
        }
    })
}

/// One line without control characters, at most [`MAX_TOOL_REASON`] bytes.
pub fn tool_reason(reason: &str) -> String {
    let mut line = String::new();
    for word in reason.split(|c: char| c.is_whitespace() || c.is_control()) {
        if !word.is_empty() {
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
        if line.len() > MAX_TOOL_REASON {
            break;
        }
    }
    line.truncate(floor_boundary(&line, MAX_TOOL_REASON));
    line
}

/// Resposta a um pedido de permissão. Uma resposta que não serve para o pedido (número
/// errado de respostas) não decide nada, e o diálogo do terminal continua valendo.
pub fn decision_reply(ask: &Ask, decision: &Decision) -> Value {
    let decision = match decision {
        // Uma pergunta só se resolve com resposta: "permitir" sem ela deixaria o agente
        // seguir como se ninguém tivesse respondido.
        Decision::Allow if ask.kind == AskKind::Question => return no_decision(),
        Decision::Allow if ask.kind == AskKind::Plan => {
            json!({ "behavior": "allow", "updatedInput": ask.input })
        }
        Decision::Allow => json!({ "behavior": "allow" }),
        Decision::Deny(reason) => {
            let message = reason
                .as_deref()
                .map(str::trim)
                .filter(|r| !r.is_empty())
                .unwrap_or(tr("A pessoa negou este pedido no Orbit."));
            json!({ "behavior": "deny", "message": message })
        }
        Decision::Answer(answers) => {
            let Some(input) = answered_input(ask, answers) else {
                return no_decision();
            };
            json!({ "behavior": "allow", "updatedInput": input })
        }
    };
    json!({
        "hookSpecificOutput": {
            "hookEventName": "PermissionRequest",
            "decision": decision,
        }
    })
}

/// `true` quando `decision` resolve este pedido (o resto o ouvinte recusa).
pub fn decision_fits(ask: &Ask, decision: &Decision) -> bool {
    match decision {
        Decision::Allow => ask.kind != AskKind::Question,
        Decision::Deny(_) => true,
        Decision::Answer(answers) => answered_input(ask, answers).is_some(),
    }
}

/// Entrada original com `answers`, no formato que a ferramenta de perguntas espera.
fn answered_input(ask: &Ask, answers: &[String]) -> Option<Value> {
    let originals = ask.input.get("questions")?.as_array()?;
    if ask.kind != AskKind::Question
        || answers.len() != originals.len()
        || answers.iter().any(|a| a.trim().is_empty())
    {
        return None;
    }
    let mut by_question = Map::new();
    for (question, answer) in originals.iter().zip(answers) {
        // A chave é o texto original, sem os cortes feitos para a tela.
        let key = question.get("question")?.as_str()?;
        by_question.insert(key.to_string(), Value::from(answer.trim()));
    }
    let mut input = ask.input.clone();
    input
        .as_object_mut()?
        .insert("answers".to_string(), Value::Object(by_question));
    Some(input)
}

/// Endereço do ouvinte para a aba `tab`.
pub fn hook_url(port: u16, tab: Uuid) -> String {
    format!("http://127.0.0.1:{port}/hook/{tab}")
}

/// Bloco `hooks` das configurações.
fn hooks_block(port: u16, tab: Uuid, tool_guard: bool) -> Value {
    let mut block = Map::new();
    let guard = tool_guard.then_some("PreToolUse");
    for event in EVENTS.into_iter().chain(guard) {
        let timeout = match event {
            "PermissionRequest" => ASK_TIMEOUT_SECS,
            "PreToolUse" => TOOL_TIMEOUT_SECS,
            _ => SIGNAL_TIMEOUT_SECS,
        };
        block.insert(
            event.to_string(),
            json!([{ "hooks": [{
                "type": "http",
                "url": hook_url(port, tab),
                "headers": { "Authorization": format!("Bearer ${TOKEN_ENV}") },
                "allowedEnvVars": [TOKEN_ENV],
                "timeout": timeout,
            }] }]),
        );
    }
    Value::Object(block)
}

/// Junta os hooks aos argumentos da linha de status: o Claude Code aceita um `--settings` só.
pub fn with_hooks(status_line_args: Vec<String>, port: u16, tab: Uuid) -> Vec<String> {
    with_tool_guard(status_line_args, port, tab, false)
}

/// Like [`with_hooks`]. With `tool_guard`, Claude Code also asks before each tool, which delays
/// all of them: only for when something checks them.
pub fn with_tool_guard(
    status_line_args: Vec<String>,
    port: u16,
    tab: Uuid,
    tool_guard: bool,
) -> Vec<String> {
    let current = match status_line_args.as_slice() {
        [flag, json] if flag == "--settings" => serde_json::from_str::<Value>(json).ok(),
        [] => Some(json!({})),
        _ => None,
    };
    let Some(Value::Object(mut settings)) = current else {
        return status_line_args;
    };
    settings.insert("hooks".to_string(), hooks_block(port, tab, tool_guard));
    vec![
        "--settings".to_string(),
        Value::Object(settings).to_string(),
    ]
}

/// Versão impressa por `claude --version` (`2.1.356 (Claude Code)`).
pub fn parse_version(output: &str) -> Option<(u32, u32, u32)> {
    let word = output.split_whitespace().next()?;
    let mut parts = word.split('.');
    let mut next = || {
        parts.next().and_then(|p| {
            p.chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
                .parse()
                .ok()
        })
    };
    Some((next()?, next()?, next().unwrap_or(0)))
}

/// Uma CLI cujos hooks o Orbit usa a partir de certa versão.
pub(crate) struct HookCli {
    pub min_version: Version,
    /// Pacotes do npm que instalam a CLI.
    pub packages: &'static [&'static str],
    /// Pasta em `.local/share` onde o instalador nativo guarda as versões, se é assim.
    pub native: Option<&'static str>,
    pub cache_file: &'static str,
}

pub(crate) type Version = (u32, u32, u32);

const CLAUDE: HookCli = HookCli {
    min_version: MIN_CLAUDE_VERSION,
    packages: &["@anthropic-ai/claude-code"],
    native: Some("claude"),
    cache_file: "claude-version.json",
};

/// `true` quando o Claude Code em `binary` aceita os hooks do Orbit. Quase sempre a versão sai
/// do nome ou da pasta do programa; se não sair, pergunta uma vez a ele e guarda a resposta.
pub fn claude_supports_hooks(config_dir: &Path, binary: &Path) -> bool {
    supports_hooks(&CLAUDE, config_dir, binary)
}

pub(crate) fn supports_hooks(cli: &HookCli, config_dir: &Path, binary: &Path) -> bool {
    if let Some(version) = installed_version(cli, binary) {
        return version >= cli.min_version;
    }
    if let Some(known) = cached_support(cli, config_dir, binary) {
        return known;
    }
    match ask_version(binary) {
        Some(version) => {
            remember_version(cli, config_dir, binary, version);
            version >= cli.min_version
        }
        None => false,
    }
}

/// Versão exata do programa, para uma CLI que muda de jeito conforme ela.
pub(crate) fn exact_version(cli: &HookCli, config_dir: &Path, binary: &Path) -> Option<Version> {
    installed_version(cli, binary)
        .or_else(|| {
            let raw = std::fs::read(config_dir.join(cli.cache_file)).ok()?;
            let cache: VersionCache = serde_json::from_slice(&raw).ok()?;
            (fingerprint(binary)? == (cache.path, cache.modified, cache.size))
                .then_some(cache.version)
        })
        .or_else(|| {
            let version = ask_version(binary)?;
            remember_version(cli, config_dir, binary, version);
            Some(version)
        })
}

/// Versão tirada da instalação, sem abrir o programa: o instalador nativo guarda cada versão
/// num arquivo com o número dela, e o npm deixa um `package.json`.
fn installed_version(cli: &HookCli, binary: &Path) -> Option<(u32, u32, u32)> {
    let real = dunce::canonicalize(binary).ok()?;
    if let Some(version) = real
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(parse_version)
    {
        return Some(version);
    }
    let package = |dir: &Path| {
        let raw = std::fs::read(dir.join("package.json")).ok()?;
        let json: Value = serde_json::from_slice(&raw).ok()?;
        cli.packages
            .contains(&json.get("name")?.as_str()?)
            .then(|| parse_version(json.get("version")?.as_str()?))
            .flatten()
    };
    if let Some(version) = real.ancestors().skip(1).take(4).find_map(package) {
        return Some(version);
    }
    let dir = real.parent()?;
    // npm no Windows: o `.cmd` fica ao lado de `node_modules`.
    let modules = dir.join("node_modules");
    let beside = cli.packages.iter().find_map(|p| package(&modules.join(p)));
    beside.or_else(|| {
        // Instalador nativo no Windows: `.local/bin/claude.exe` é cópia de uma das versões.
        let versions = dir
            .parent()?
            .join("share")
            .join(cli.native?)
            .join("versions");
        std::fs::read_dir(versions)
            .ok()?
            .flatten()
            .filter_map(|entry| parse_version(entry.file_name().to_str()?))
            .max()
    })
}

/// Resposta de `--version`, com prazo curto: isto acontece ao abrir a aba.
fn ask_version(binary: &Path) -> Option<(u32, u32, u32)> {
    let mut command = std::process::Command::new(binary);
    command
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn().ok()?;
    let deadline = std::time::Instant::now() + VERSION_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let output = child.wait_with_output().ok()?;
    // O Claude começa pelo número; o Copilot diz o nome antes ("GitHub Copilot CLI 1.0.121.").
    String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        // O OpenCode 2 escreve "opencode v2.6.7".
        .find_map(|word| parse_version(word.trim_start_matches('v')))
}

/// Última versão perguntada, em [`HookCli::cache_file`].
#[derive(Debug, Clone, Serialize, Deserialize)]
struct VersionCache {
    path: String,
    modified: u64,
    size: u64,
    version: (u32, u32, u32),
}

/// Identidade do executável: caminho real, data e tamanho.
fn fingerprint(binary: &Path) -> Option<(String, u64, u64)> {
    let real = dunce::canonicalize(binary).ok()?;
    let meta = std::fs::metadata(&real).ok()?;
    let modified = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs();
    Some((real.to_string_lossy().into_owned(), modified, meta.len()))
}

/// O que já se sabe deste programa. Uma versão que serve continua servindo depois de
/// atualizada; uma antiga é perguntada de novo quando o arquivo muda.
fn cached_support(cli: &HookCli, config_dir: &Path, binary: &Path) -> Option<bool> {
    let raw = std::fs::read(config_dir.join(cli.cache_file)).ok()?;
    let cache: VersionCache = serde_json::from_slice(&raw).ok()?;
    let (path, modified, size) = fingerprint(binary)?;
    if cache.path != path {
        return None;
    }
    if cache.version >= cli.min_version {
        return Some(true);
    }
    (cache.modified == modified && cache.size == size).then_some(false)
}

fn remember_version(cli: &HookCli, config_dir: &Path, binary: &Path, version: (u32, u32, u32)) {
    let Some((path, modified, size)) = fingerprint(binary) else {
        return;
    };
    let cache = VersionCache {
        path,
        modified,
        size,
        version,
    };
    if let Ok(bytes) = serde_json::to_vec(&cache) {
        let _ = crate::atomic_write_private(&config_dir.join(cli.cache_file), &bytes);
    }
}

/// Primeira linha com texto, sem espaços nas pontas.
fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .to_string()
}

fn marked(text: &str, mark: char) -> String {
    text.lines()
        .map(|line| format!("{mark} {line}\n"))
        .collect()
}

/// Corta em `max` caracteres, com reticências, sem quebrar um caractere no meio.
fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Corpos reais do Claude Code 2.1.356, com os campos comuns encurtados.
    fn permission(tool: &str, input: Value) -> Ask {
        let body = json!({
            "session_id": "f5ac2433-d0a5-476a-abba-d1740bb6320c",
            "cwd": "/tmp/loja",
            "permission_mode": "default",
            "hook_event_name": "PermissionRequest",
            "tool_name": tool,
            "tool_input": input,
            "permission_suggestions": [],
        });
        match parse(&body) {
            Some(Signal::Ask(ask)) => *ask,
            other => panic!("esperava um pedido, veio {other:?}"),
        }
    }

    #[test]
    fn reads_what_the_agent_wants_to_run() {
        let ask = permission(
            "Bash",
            json!({"command": "npm test\n&& npm run build", "description": "Testa"}),
        );
        assert_eq!(ask.kind, AskKind::Tool);
        assert_eq!(ask.summary, "npm test");
        assert_eq!(ask.detail, "npm test\n&& npm run build");
        assert_eq!(wants(&ask), "quer rodar um comando");

        let ask = permission(
            "Edit",
            json!({"file_path": "/tmp/a.rs", "old_string": "a\nb", "new_string": "c"}),
        );
        assert_eq!(ask.summary, "/tmp/a.rs");
        assert_eq!(ask.detail, "- a\n- b\n+ c");

        let ask = permission("mcp__github__create_issue", json!({"title": "Oi"}));
        assert_eq!(ask.summary, "github: create_issue");
        assert!(ask.detail.contains("\"title\": \"Oi\""));
        assert_eq!(wants(&ask), "quer usar github: create_issue");
    }

    #[test]
    fn plain_tools_say_what_they_touch_instead_of_showing_json() {
        let ask = permission("Read", json!({"file_path": "/casa/README.md"}));
        assert_eq!(ask.summary, "/casa/README.md");
        assert!(ask.summary_is_all());
        let ask = permission(
            "Grep",
            json!({"path": "src", "pattern": "total", "-n": true}),
        );
        assert_eq!(ask.summary, "src");
        assert_eq!(ask.detail, "src\n-n: true\npattern: total");
        // Uma quebra de linha não pode fingir ser outro campo.
        let ask = permission("Read", json!({"file_path": "/a\nlimit: 1"}));
        assert_eq!(ask.summary, "Read");
        assert!(ask.detail.contains("\\n"));
    }

    #[test]
    fn a_request_says_when_something_is_missing() {
        let bash = |command: &str| permission("Bash", json!({"command": command}));
        assert!(bash("npm test").summary_is_all());
        // Várias linhas: o resumo é só a primeira, mas o detalhe tem tudo.
        let script = bash("echo oi\nrm -rf /tmp/loja");
        assert!(!script.cut && !script.summary_is_all());
        assert!(script.detail.ends_with("rm -rf /tmp/loja"));
        let line = bash(&"x".repeat(MAX_SUMMARY_CHARS + 1));
        assert!(!line.cut && !line.summary_is_all());
        assert!(bash(&"x".repeat(MAX_DETAIL_CHARS + 1)).cut);
        // Um endereço cortado não aparece em mais nenhum lugar.
        let url = format!("https://exemplo.com/{}", "a".repeat(MAX_SUMMARY_CHARS));
        assert!(permission("WebFetch", json!({"url": url, "prompt": "leia"})).cut);

        let unboxed = permission(
            "Bash",
            json!({"command": "npm test", "dangerouslyDisableSandbox": true}),
        );
        assert_eq!(
            unboxed.detail,
            "[fora da área protegida do Claude]\nnpm test"
        );
        assert!(!unboxed.summary_is_all());
    }

    #[test]
    fn long_requests_are_cut_with_an_ellipsis() {
        let ask = permission("Bash", json!({"command": "é".repeat(20_000)}));
        assert_eq!(ask.summary.chars().count(), MAX_SUMMARY_CHARS);
        assert!(ask.summary.ends_with('…'));
        assert_eq!(ask.detail.chars().count(), MAX_DETAIL_CHARS);
    }

    #[test]
    fn a_response_is_kept_whole_and_a_huge_one_ends_at_a_word() {
        let full = |text: &str| full_response(&json!({ "last_assistant_message": text }));
        assert_eq!(
            full("\r\nDone.\r\n\r\n\tcode\x1b[2J é\n ").as_deref(),
            Some("Done.\n\n\tcode[2J é")
        );
        assert_eq!(full(" \n\x07"), None);

        let secret = format!("ghp_{}", "a1".repeat(18));
        let start = "é".repeat((MAX_RESPONSE - 20) / 2);
        let cut = full(&format!("{start} {secret} end")).unwrap();
        assert_eq!(cut, start);
        // Nothing to cut at: it still fits and stays valid text.
        let cut = full(&"é".repeat(MAX_RESPONSE)).unwrap();
        assert!(cut.len() <= MAX_RESPONSE && cut.len() >= MAX_RESPONSE - CUT_WINDOW - 1);
        assert_eq!(full(&"x".repeat(MAX_RESPONSE)).unwrap().len(), MAX_RESPONSE);
    }

    #[test]
    fn prompt_and_stop_become_signals_and_the_rest_is_ignored() {
        let event = |name: &str| json!({"hook_event_name": name, "last_assistant_message": "\n Pronto.\nMais"});
        assert_eq!(
            parse(&json!({"hook_event_name": "UserPromptSubmit", "prompt": "Oi"})),
            Some(Signal::Prompt("Oi".to_string()))
        );
        assert_eq!(
            parse(&event("Stop")),
            Some(Signal::Finished {
                message: Some("Pronto.".to_string()),
                response: Some("Pronto.\nMais".to_string()),
            })
        );
        assert_eq!(
            parse(&json!({"hook_event_name": "Stop"})),
            Some(Signal::Finished {
                message: None,
                response: None,
            })
        );
        assert_eq!(parse(&event("PreToolUse")), None);
        assert_eq!(parse(&json!({})), None);
        assert_eq!(parse(&json!([])), None);
    }

    fn question() -> Ask {
        permission(
            "AskUserQuestion",
            json!({"questions": [
                {"question": "Qual banco usar?", "header": "Banco", "multiSelect": false,
                 "options": [{"label": "SQLite", "description": "simples"}, {"label": "Postgres"}]},
                {"question": "Quais telas?", "multiSelect": true, "options": [{"label": "A"}, {"label": "B"}]}
            ]}),
        )
    }

    #[test]
    fn answers_go_back_in_the_tool_format() {
        let ask = question();
        assert_eq!(ask.kind, AskKind::Question);
        assert_eq!(ask.summary, "Qual banco usar?");
        assert_eq!(ask.questions[0].options[0].description, "simples");
        assert!(ask.questions[1].multi_select);

        let answers = Decision::Answer(vec!["Postgres".into(), "A, B".into()]);
        assert!(decision_fits(&ask, &answers));
        let reply = decision_reply(&ask, &answers);
        let decision = &reply["hookSpecificOutput"]["decision"];
        assert_eq!(decision["behavior"], "allow");
        assert_eq!(
            decision["updatedInput"]["answers"],
            json!({"Qual banco usar?": "Postgres", "Quais telas?": "A, B"})
        );
        assert_eq!(
            decision["updatedInput"]["questions"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
    }

    #[test]
    fn a_question_is_not_settled_by_a_bare_yes_or_by_missing_answers() {
        let ask = question();
        for bad in [
            Decision::Allow,
            Decision::Answer(vec!["Postgres".into()]),
            Decision::Answer(vec!["Postgres".into(), " ".into()]),
        ] {
            assert!(!decision_fits(&ask, &bad));
            assert_eq!(decision_reply(&ask, &bad), json!({}));
        }
        let bash = permission("Bash", json!({"command": "ls"}));
        assert!(!decision_fits(&bash, &Decision::Answer(vec!["x".into()])));
    }

    #[test]
    fn allow_and_deny_use_the_permission_request_format() {
        let ask = permission("Bash", json!({"command": "ls"}));
        assert_eq!(
            decision_reply(&ask, &Decision::Allow),
            json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest",
                   "decision": {"behavior": "allow"}}})
        );
        let deny = decision_reply(&ask, &Decision::Deny(Some(" use pnpm ".into())));
        assert_eq!(
            deny["hookSpecificOutput"]["decision"],
            json!({"behavior": "deny", "message": "use pnpm"})
        );
        let plain = decision_reply(&ask, &Decision::Deny(None));
        assert!(plain["hookSpecificOutput"]["decision"]["message"]
            .as_str()
            .is_some_and(|m| !m.is_empty()));
    }

    #[test]
    fn approving_a_plan_sends_the_plan_back() {
        let input = json!({"plan": "# Plano\n1. Testar", "planFilePath": "/tmp/plano.md"});
        let ask = permission("ExitPlanMode", input.clone());
        assert_eq!(ask.kind, AskKind::Plan);
        assert_eq!(ask.detail, "# Plano\n1. Testar");
        let reply = decision_reply(&ask, &Decision::Allow);
        assert_eq!(
            reply["hookSpecificOutput"]["decision"],
            json!({"behavior": "allow", "updatedInput": input})
        );
    }

    #[test]
    fn hooks_join_the_status_line_settings_without_the_token() {
        let tab = Uuid::nil();
        let args = with_hooks(
            vec![
                "--settings".into(),
                r#"{"statusLine":{"type":"command","command":"x"}}"#.into(),
            ],
            4321,
            tab,
        );
        assert_eq!(args.len(), 2);
        let settings: Value = serde_json::from_str(&args[1]).unwrap();
        assert_eq!(settings["statusLine"]["command"], "x");
        let hook = &settings["hooks"]["PermissionRequest"][0]["hooks"][0];
        assert_eq!(hook["type"], "http");
        assert_eq!(hook["url"], format!("http://127.0.0.1:4321/hook/{tab}"));
        assert_eq!(hook["headers"]["Authorization"], "Bearer $ORBIT_HOOK_TOKEN");
        assert_eq!(hook["allowedEnvVars"], json!(["ORBIT_HOOK_TOKEN"]));
        assert_eq!(settings["hooks"].as_object().unwrap().len(), EVENTS.len());

        // Sem linha de status, só os hooks; argumentos que o Orbit não reconhece ficam como estão.
        let only = with_hooks(Vec::new(), 1, tab);
        assert!(only[1].contains("\"hooks\""));
        let odd = vec!["--settings".to_string(), "arquivo.json".to_string()];
        assert_eq!(with_hooks(odd.clone(), 1, tab), odd);
    }

    #[test]
    fn tools_are_only_reported_when_something_checks_them() {
        let settings = |guard| -> Value {
            let args = with_tool_guard(Vec::new(), 1, Uuid::nil(), guard);
            serde_json::from_str(&args[1]).unwrap()
        };
        assert!(settings(false)["hooks"].get("PreToolUse").is_none());
        assert_eq!(
            with_hooks(Vec::new(), 1, Uuid::nil()),
            with_tool_guard(Vec::new(), 1, Uuid::nil(), false)
        );
        let hook = &settings(true)["hooks"]["PreToolUse"][0];
        assert!(hook.get("matcher").is_none(), "every tool");
        let timeout = hook["hooks"][0]["timeout"].as_u64().unwrap();
        assert!(timeout > TOOL_BUDGET.as_secs());
    }

    #[test]
    fn a_tool_use_is_the_same_as_its_permission_request() {
        let body = |event: &str, command: &str, id: Option<&str>| {
            let mut body = json!({"hook_event_name": event, "tool_name": "Bash",
                                  "tool_input": {"command": command}});
            if let Some(id) = id {
                body["tool_use_id"] = json!(id);
            }
            body
        };
        let used = |command: &str, id| match parse(&body("PreToolUse", command, id)) {
            Some(Signal::ToolUse(tool)) => *tool,
            other => panic!("{other:?}"),
        };
        let tool = used("ls", Some("toolu_1"));
        assert_eq!(tool.input, r#"{"command":"ls"}"#);
        assert_eq!(tool.id.as_deref(), Some("toolu_1"));
        assert!(!tool.cut);
        let Some(Signal::Ask(ask)) = parse(&body("PermissionRequest", "ls", Some("toolu_1")))
        else {
            panic!("expected a request");
        };
        assert_eq!(ask.tool_use(), tool);
        assert_ne!(used("ls ", None).hash, tool.hash);

        let long = used(&"é".repeat(MAX_RESPONSE), None);
        assert!(long.cut && long.input.len() <= MAX_RESPONSE);
        assert_ne!(long.hash, used(&"é".repeat(MAX_RESPONSE + 1), None).hash);
        assert_eq!(parse(&json!({"hook_event_name": "PreToolUse"})), None);
    }

    #[test]
    fn a_checked_tool_is_never_allowed() {
        let replies = [tool_denied("no\x1b[2J\n way"), tool_asks("sure?")];
        for (reply, decision, reason) in [
            (&replies[0], "deny", "no [2J way"),
            (&replies[1], "ask", "sure?"),
        ] {
            assert_eq!(
                *reply,
                json!({"hookSpecificOutput": {"hookEventName": "PreToolUse",
                       "permissionDecision": decision, "permissionDecisionReason": reason}})
            );
            assert!(!reply.to_string().contains("allow"));
        }
        let long = tool_reason(&"é".repeat(MAX_TOOL_REASON));
        assert_eq!(long.len(), MAX_TOOL_REASON);
        assert!(!no_decision().to_string().contains("allow"));
    }

    #[test]
    fn versions_are_read_and_compared() {
        assert_eq!(parse_version("2.1.356 (Claude Code)\n"), Some((2, 1, 356)));
        assert_eq!(parse_version("2.2.0-beta.1"), Some((2, 2, 0)));
        assert_eq!(parse_version("erro"), None);
        assert_eq!(parse_version(""), None);
        assert!((2, 1, 356) >= MIN_CLAUDE_VERSION);
        assert!((3, 0, 0) >= MIN_CLAUDE_VERSION);
        assert!((2, 1, 79) < MIN_CLAUDE_VERSION);
        assert!((1, 9, 999) < MIN_CLAUDE_VERSION);
    }

    fn temp_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("orbit-hooks-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_version_comes_from_the_installation_when_it_can() {
        let dir = temp_dir();
        // Instalador nativo: um arquivo por versão.
        let versions = dir.join("share").join("claude").join("versions");
        std::fs::create_dir_all(&versions).unwrap();
        std::fs::write(versions.join("2.1.356"), "x").unwrap();
        std::fs::write(versions.join("2.1.90"), "x").unwrap();
        assert_eq!(
            installed_version(&CLAUDE, &versions.join("2.1.90")),
            Some((2, 1, 90))
        );
        // Cópia em `bin`, como no Windows: vale a mais nova.
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("claude.exe"), "x").unwrap();
        assert_eq!(
            installed_version(&CLAUDE, &bin.join("claude.exe")),
            Some((2, 1, 356))
        );
        // npm: o `package.json` do pacote, ao lado do atalho ou acima do programa.
        let npm = dir.join("npm");
        let package = npm
            .join("node_modules")
            .join("@anthropic-ai")
            .join("claude-code");
        std::fs::create_dir_all(package.join("bin")).unwrap();
        std::fs::write(
            package.join("package.json"),
            r#"{"name":"@anthropic-ai/claude-code","version":"2.1.70"}"#,
        )
        .unwrap();
        std::fs::write(npm.join("claude.cmd"), "x").unwrap();
        std::fs::write(package.join("bin").join("claude"), "x").unwrap();
        assert_eq!(
            installed_version(&CLAUDE, &npm.join("claude.cmd")),
            Some((2, 1, 70))
        );
        assert_eq!(
            installed_version(&CLAUDE, &package.join("bin").join("claude")),
            Some((2, 1, 70))
        );
        assert_eq!(installed_version(&CLAUDE, &dir.join("nada")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_old_version_is_asked_again_only_when_the_file_changes() {
        let dir = temp_dir();
        let binary = dir.join("claude");
        std::fs::write(&binary, "um").unwrap();
        assert_eq!(cached_support(&CLAUDE, &dir, &binary), None);
        remember_version(&CLAUDE, &dir, &binary, (2, 1, 10));
        assert_eq!(cached_support(&CLAUDE, &dir, &binary), Some(false));
        std::fs::write(&binary, "outro tamanho").unwrap();
        assert_eq!(cached_support(&CLAUDE, &dir, &binary), None);
        remember_version(&CLAUDE, &dir, &binary, (2, 1, 356));
        std::fs::write(&binary, "mais uma atualização").unwrap();
        assert_eq!(cached_support(&CLAUDE, &dir, &binary), Some(true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn an_unknown_installation_is_asked_once() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir();
        let binary = dir.join("claude");
        std::fs::write(&binary, "#!/bin/sh\necho '2.1.200 (Claude Code)'\n").unwrap();
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(claude_supports_hooks(&dir, &binary));
        assert!(dir.join(CLAUDE.cache_file).is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
