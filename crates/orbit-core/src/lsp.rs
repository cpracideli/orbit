//! Cliente LSP leve para o editor nativo.
//!
//! Um processo por linguagem, iniciado sob demanda quando o primeiro arquivo daquela linguagem
//! e aberto e reaproveitado entre arquivos. A comunicacao e JSON-RPC por stdio com o framing
//! `Content-Length`, sem runtime assincrono: cada servidor tem uma thread de leitura (respostas,
//! pedidos do servidor e `publishDiagnostics`) e uma thread de trabalho (handshake, `didOpen`,
//! `didChange` com debounce, `didClose` e encerramento `shutdown` + `exit`).
//!
//! Sem servidor no PATH tudo vira no-op: nenhum processo e criado e `diagnostics` devolve vazio.

use crate::i18n::tr;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::agent::{parse_windows_pathext, resolve_binary_in_dirs, split_path_entries};

/// Debounce padrao entre a ultima edicao e o envio de `didChange`.
pub const DEFAULT_LSP_DEBOUNCE: Duration = Duration::from_millis(300);
/// Tempo maximo para o servidor responder `initialize`.
pub const LSP_INIT_TIMEOUT: Duration = Duration::from_secs(15);
/// Tempo maximo de cada etapa do encerramento (resposta a `shutdown`, saida apos `exit`).
pub const LSP_SHUTDOWN_STEP_TIMEOUT: Duration = Duration::from_millis(1_000);

const INITIALIZE_ID: i64 = 1;
const SHUTDOWN_ID: i64 = 2;
/// Ids of the requests made by [`LspQuery`] start here.
const FIRST_QUERY_ID: i64 = 100;

/// Linguagens com servidor LSP conhecido.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LspLanguage {
    Rust,
    TypeScript,
    Python,
    Go,
}

impl LspLanguage {
    pub const ALL: [LspLanguage; 4] = [Self::Rust, Self::TypeScript, Self::Python, Self::Go];

    /// Linguagem pelo sufixo do arquivo. TypeScript cobre tambem JavaScript (o mesmo servidor).
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "rs" => Some(Self::Rust),
            "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" => Some(Self::TypeScript),
            "py" | "pyi" => Some(Self::Python),
            "go" => Some(Self::Go),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Rust => "Rust",
            Self::TypeScript => "TypeScript",
            Self::Python => "Python",
            Self::Go => "Go",
        }
    }

    /// Servidores candidatos em ordem de preferencia: (binario, argumentos).
    pub fn server_candidates(self) -> &'static [(&'static str, &'static [&'static str])] {
        match self {
            Self::Rust => &[("rust-analyzer", &[])],
            Self::TypeScript => &[("typescript-language-server", &["--stdio"])],
            Self::Python => &[("pyright-langserver", &["--stdio"]), ("pylsp", &[])],
            Self::Go => &[("gopls", &[])],
        }
    }
}

/// `languageId` do LSP para o arquivo (distingue tsx/jsx/js dentro de TypeScript).
pub fn language_id_for(path: &Path, language: LspLanguage) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    match language {
        LspLanguage::Rust => "rust",
        LspLanguage::Python => "python",
        LspLanguage::Go => "go",
        LspLanguage::TypeScript => match ext.as_str() {
            "tsx" => "typescriptreact",
            "jsx" => "javascriptreact",
            "js" | "mjs" | "cjs" => "javascript",
            _ => "typescript",
        },
    }
}

/// Comando resolvido para iniciar um servidor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LspServerCommand {
    pub program: PathBuf,
    pub args: Vec<String>,
}

/// Onde procurar servidores: diretorios do PATH, mais comandos fixos (usados em testes).
#[derive(Debug, Clone, Default)]
pub struct LspServerRegistry {
    dirs: Vec<PathBuf>,
    windows_exts: Vec<String>,
    is_windows: bool,
    overrides: HashMap<LspLanguage, LspServerCommand>,
}

impl LspServerRegistry {
    /// Usa o `PATH` (e `PATHEXT` no Windows) do processo atual.
    pub fn from_env() -> Self {
        let path = std::env::var_os("PATH");
        let pathext = std::env::var("PATHEXT").ok();
        Self::from_path_var(path.as_deref(), pathext.as_deref(), cfg!(windows))
    }

    pub fn from_path_var(path: Option<&OsStr>, pathext: Option<&str>, is_windows: bool) -> Self {
        let dirs = path
            .map(|p| split_path_entries(&p.to_string_lossy(), is_windows))
            .unwrap_or_default();
        Self {
            dirs,
            windows_exts: parse_windows_pathext(pathext),
            is_windows,
            overrides: HashMap::new(),
        }
    }

    /// Registro vazio: nenhuma linguagem tem servidor.
    pub fn empty() -> Self {
        Self::default()
    }

    /// Fixa o comando de uma linguagem, ignorando o PATH.
    pub fn with_override(mut self, language: LspLanguage, command: LspServerCommand) -> Self {
        self.overrides.insert(language, command);
        self
    }

    pub fn resolve(&self, language: LspLanguage) -> Option<LspServerCommand> {
        if let Some(cmd) = self.overrides.get(&language) {
            return Some(cmd.clone());
        }
        language
            .server_candidates()
            .iter()
            .find_map(|(binary, args)| {
                resolve_binary_in_dirs(binary, &self.dirs, &self.windows_exts, self.is_windows).map(
                    |program| LspServerCommand {
                        program,
                        args: args.iter().map(|a| a.to_string()).collect(),
                    },
                )
            })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LspSeverity {
    Error,
    Warning,
    Information,
    Hint,
}

impl LspSeverity {
    /// Severidade do protocolo (1..=4). Ausente ou invalida vira erro.
    pub fn from_lsp(value: Option<i64>) -> Self {
        match value {
            Some(2) => Self::Warning,
            Some(3) => Self::Information,
            Some(4) => Self::Hint,
            _ => Self::Error,
        }
    }
}

/// Diagnostico de um arquivo. Linha e coluna sao 0-based, como no LSP; a coluna esta em
/// unidades UTF-16 (codificacao padrao do protocolo).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LspDiagnostic {
    pub severity: LspSeverity,
    pub line: u32,
    pub column: u32,
    pub end_line: u32,
    pub end_column: u32,
    pub message: String,
    pub source: Option<String>,
}

/// Estado do processo de um servidor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LspServerState {
    Starting,
    Running,
    Failed(String),
    Exited,
}

// ---------------------------------------------------------------------------------------------
// Framing JSON-RPC
// ---------------------------------------------------------------------------------------------

/// Escreve uma mensagem com o cabecalho `Content-Length`.
pub fn write_message<W: Write>(writer: &mut W, message: &Value) -> io::Result<()> {
    let body = serde_json::to_vec(message).map_err(io::Error::other)?;
    write!(writer, "Content-Length: {}\r\n\r\n", body.len())?;
    writer.write_all(&body)?;
    writer.flush()
}

/// Le a proxima mensagem. `Ok(None)` no fim do fluxo. Cabecalhos desconhecidos sao ignorados.
pub fn read_message<R: BufRead>(reader: &mut R) -> io::Result<Option<Value>> {
    loop {
        let mut content_length: Option<usize> = None;
        let mut saw_header = false;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line)? == 0 {
                return Ok(None);
            }
            let trimmed = line.trim_end_matches(['\r', '\n']);
            if trimmed.is_empty() {
                if saw_header {
                    break;
                }
                continue;
            }
            saw_header = true;
            if let Some((name, value)) = trimmed.split_once(':') {
                if name.trim().eq_ignore_ascii_case("content-length") {
                    content_length = value.trim().parse().ok();
                }
            }
        }
        let Some(len) = content_length else {
            continue;
        };
        let mut body = vec![0u8; len];
        reader.read_exact(&mut body)?;
        match serde_json::from_slice(&body) {
            Ok(value) => return Ok(Some(value)),
            Err(_) => continue,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// URIs
// ---------------------------------------------------------------------------------------------

/// `file://` URI de um caminho absoluto, com percent-encoding dos bytes fora do conjunto seguro.
pub fn path_to_uri(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let mut out = String::from("file://");
    if !raw.starts_with('/') {
        out.push('/');
    }
    for byte in raw.bytes() {
        let safe = byte.is_ascii_alphanumeric() || b"-._~/:".contains(&byte);
        if safe {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Caminho de uma `file://` URI (aceita `%3A` no drive do Windows).
pub fn uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let bytes = rest.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(v) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                decoded.push(v);
                i += 3;
                continue;
            }
        }
        decoded.push(bytes[i]);
        i += 1;
    }
    let mut text = String::from_utf8(decoded).ok()?;
    // `/C:/x` -> `C:/x`
    let b = text.as_bytes();
    if b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' {
        text.remove(0);
    }
    if cfg!(windows) {
        text = text.replace('/', "\\");
    }
    Some(PathBuf::from(text))
}

fn normalize_path(path: &Path) -> PathBuf {
    dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

// ---------------------------------------------------------------------------------------------
// Parsing de mensagens do servidor
// ---------------------------------------------------------------------------------------------

/// Converte os parametros de `textDocument/publishDiagnostics` em (caminho, diagnosticos
/// ordenados por posicao).
pub fn parse_publish_diagnostics(params: &Value) -> Option<(PathBuf, Vec<LspDiagnostic>)> {
    let path = uri_to_path(params.get("uri")?.as_str()?)?;
    let mut list: Vec<LspDiagnostic> = params
        .get("diagnostics")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(parse_diagnostic).collect())
        .unwrap_or_default();
    list.sort_by_key(|d| (d.line, d.column, d.severity));
    Some((path, list))
}

fn parse_diagnostic(value: &Value) -> Option<LspDiagnostic> {
    let range = value.get("range")?;
    let pos = |key: &str, field: &str| -> u32 {
        range
            .get(key)
            .and_then(|p| p.get(field))
            .and_then(Value::as_u64)
            .map(|v| v.min(u32::MAX as u64) as u32)
            .unwrap_or(0)
    };
    Some(LspDiagnostic {
        severity: LspSeverity::from_lsp(value.get("severity").and_then(Value::as_i64)),
        line: pos("start", "line"),
        column: pos("start", "character"),
        end_line: pos("end", "line"),
        end_column: pos("end", "character"),
        message: value.get("message")?.as_str()?.to_string(),
        source: value
            .get("source")
            .and_then(Value::as_str)
            .map(str::to_string),
    })
}

// ---------------------------------------------------------------------------------------------
// Servidor (um processo)
// ---------------------------------------------------------------------------------------------

type DiagnosticsMap = HashMap<PathBuf, Vec<LspDiagnostic>>;

struct Shared {
    diagnostics: Mutex<DiagnosticsMap>,
    state: Mutex<LspServerState>,
    /// Fila de saida para a thread de escrita (unica dona do stdin do servidor). Assim a
    /// thread de leitura nunca bloqueia escrevendo e nao ha deadlock com pipes cheios.
    outbox: Mutex<Option<Sender<Value>>>,
    child: Mutex<Option<Child>>,
    stop: AtomicBool,
    /// Requests of [`LspQuery`] waiting for an answer.
    waiting: Mutex<HashMap<i64, Sender<Value>>>,
    next_id: AtomicI64,
    /// Latest text of each document open in the editor, as a hash.
    editor_texts: Mutex<HashMap<PathBuf, u64>>,
}

impl Shared {
    fn send(&self, message: &Value) -> bool {
        let guard = self.outbox.lock().unwrap_or_else(|e| e.into_inner());
        match guard.as_ref() {
            Some(tx) => tx.send(message.clone()).is_ok(),
            None => false,
        }
    }

    /// Fecha a fila de saida: a thread de escrita termina e o servidor ve EOF no stdin.
    fn close_outbox(&self) {
        self.outbox.lock().unwrap_or_else(|e| e.into_inner()).take();
    }

    fn notify(&self, method: &str, params: Value) -> bool {
        self.send(&json!({"jsonrpc": "2.0", "method": method, "params": params}))
    }

    fn set_state(&self, state: LspServerState) {
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = state;
    }

    fn state(&self) -> LspServerState {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

enum Op {
    Open {
        path: PathBuf,
        language_id: &'static str,
        text: String,
    },
    Change {
        path: PathBuf,
        text: String,
    },
    Close {
        path: PathBuf,
    },
    /// Open for a query a document that the editor may not have open.
    Borrow {
        path: PathBuf,
        language_id: &'static str,
        text: String,
    },
    Return {
        path: PathBuf,
    },
    Request {
        id: i64,
        method: &'static str,
        params: Value,
    },
    Shutdown,
}

/// Um processo de servidor LSP e suas threads.
pub struct LspServer {
    language: LspLanguage,
    pid: u32,
    shared: Arc<Shared>,
    ops: Sender<Op>,
    worker: Option<JoinHandle<()>>,
    reader: Option<JoinHandle<()>>,
    writer: Option<JoinHandle<()>>,
}

impl LspServer {
    /// Inicia o processo e dispara o handshake em segundo plano (nao bloqueia).
    pub fn spawn(
        language: LspLanguage,
        command: &LspServerCommand,
        root: &Path,
        debounce: Duration,
    ) -> io::Result<Self> {
        let mut cmd = Command::new(&command.program);
        cmd.args(&command.args)
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = cmd.spawn()?;
        let pid = child.id();
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other(tr("stdin do servidor indisponível")))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other(tr("stdout do servidor indisponível")))?;

        let (out_tx, out_rx) = mpsc::channel::<Value>();
        let writer = thread::Builder::new()
            .name(format!("orbit-lsp-write-{}", language.label()))
            .spawn(move || writer_loop(stdin, out_rx))?;

        let shared = Arc::new(Shared {
            diagnostics: Mutex::new(HashMap::new()),
            state: Mutex::new(LspServerState::Starting),
            outbox: Mutex::new(Some(out_tx)),
            child: Mutex::new(Some(child)),
            stop: AtomicBool::new(false),
            waiting: Mutex::new(HashMap::new()),
            next_id: AtomicI64::new(FIRST_QUERY_ID),
            editor_texts: Mutex::new(HashMap::new()),
        });

        let (resp_tx, resp_rx) = mpsc::channel::<Value>();
        let reader_shared = Arc::clone(&shared);
        let reader = thread::Builder::new()
            .name(format!("orbit-lsp-read-{}", language.label()))
            .spawn(move || reader_loop(stdout, reader_shared, resp_tx))?;

        let (ops_tx, ops_rx) = mpsc::channel::<Op>();
        let worker_shared = Arc::clone(&shared);
        let root_uri = path_to_uri(&normalize_path(root));
        let root_name = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "workspace".to_string());
        let worker = thread::Builder::new()
            .name(format!("orbit-lsp-work-{}", language.label()))
            .spawn(move || {
                worker_loop(
                    worker_shared,
                    ops_rx,
                    resp_rx,
                    root_uri,
                    root_name,
                    debounce,
                )
            })?;

        Ok(Self {
            language,
            pid,
            shared,
            ops: ops_tx,
            worker: Some(worker),
            reader: Some(reader),
            writer: Some(writer),
        })
    }

    pub fn language(&self) -> LspLanguage {
        self.language
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn state(&self) -> LspServerState {
        self.shared.state()
    }

    pub fn is_alive(&self) -> bool {
        matches!(
            self.state(),
            LspServerState::Starting | LspServerState::Running
        )
    }

    /// Asks this server questions from another thread.
    pub fn query(&self) -> LspQuery {
        LspQuery {
            language: self.language,
            shared: Arc::clone(&self.shared),
            ops: self.ops.clone(),
        }
    }

    pub fn open(&self, path: PathBuf, language_id: &'static str, text: String) {
        lock(&self.shared.editor_texts).insert(path.clone(), text_hash(&text));
        let _ = self.ops.send(Op::Open {
            path,
            language_id,
            text,
        });
    }

    pub fn change(&self, path: PathBuf, text: String) {
        lock(&self.shared.editor_texts).insert(path.clone(), text_hash(&text));
        let _ = self.ops.send(Op::Change { path, text });
    }

    pub fn close(&self, path: PathBuf) {
        lock(&self.shared.editor_texts).remove(&path);
        let _ = self.ops.send(Op::Close { path });
    }

    pub fn diagnostics(&self, path: &Path) -> Vec<LspDiagnostic> {
        self.shared
            .diagnostics
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(path)
            .cloned()
            .unwrap_or_default()
    }

    /// `shutdown` + `exit`, matando o processo se ele nao sair a tempo. Bloqueia ate o fim
    /// (limitado por [`LSP_SHUTDOWN_STEP_TIMEOUT`] por etapa).
    pub fn shutdown(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        let _ = self.ops.send(Op::Shutdown);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        // Garantia final caso o worker tenha saido antes de matar o processo.
        kill_child(&self.shared);
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
        self.shared.set_state(LspServerState::Exited);
    }
}

impl Drop for LspServer {
    fn drop(&mut self) {
        if self.worker.is_some() || self.reader.is_some() {
            self.shutdown();
        }
    }
}

fn kill_child(shared: &Shared) {
    // Fecha o stdin para o servidor ver EOF.
    shared.close_outbox();
    if let Some(mut child) = shared
        .child
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
    {
        if matches!(child.try_wait(), Ok(None)) {
            let _ = child.kill();
        }
        let _ = child.wait();
    }
}

fn writer_loop(mut stdin: ChildStdin, outbox: Receiver<Value>) {
    for message in outbox {
        if write_message(&mut stdin, &message).is_err() {
            break;
        }
    }
}

fn reader_loop<R: Read>(stdout: R, shared: Arc<Shared>, responses: Sender<Value>) {
    let mut reader = BufReader::new(stdout);
    while let Ok(Some(message)) = read_message(&mut reader) {
        let method = message.get("method").and_then(Value::as_str);
        let id = message.get("id").cloned();
        match (method, id) {
            (Some(method), Some(id)) => {
                // Pedido do servidor: responder para ele nao ficar esperando.
                let result = if method == "workspace/configuration" {
                    let count = message
                        .pointer("/params/items")
                        .and_then(Value::as_array)
                        .map(Vec::len)
                        .unwrap_or(0);
                    Value::Array(vec![Value::Null; count])
                } else {
                    Value::Null
                };
                shared.send(&json!({"jsonrpc": "2.0", "id": id, "result": result}));
            }
            (Some("textDocument/publishDiagnostics"), None) => {
                if let Some((path, list)) =
                    message.get("params").and_then(parse_publish_diagnostics)
                {
                    // An empty list stays: it says that the server looked and found nothing.
                    lock(&shared.diagnostics).insert(path, list);
                }
            }
            (Some(_), None) => {}
            (None, Some(id)) => {
                let asked = id.as_i64().and_then(|id| lock(&shared.waiting).remove(&id));
                // A query that gave up is not waiting any more, and its answer is dropped.
                match asked {
                    Some(query) => drop(query.send(message)),
                    None => drop(responses.send(message)),
                }
            }
            (None, None) => {}
        }
    }
    // Nobody will answer the queries left.
    lock(&shared.waiting).clear();
    if !shared.stop.load(Ordering::SeqCst) {
        if let LspServerState::Starting | LspServerState::Running = shared.state() {
            shared.set_state(LspServerState::Exited);
        }
    }
}

fn wait_response(
    shared: &Shared,
    responses: &Receiver<Value>,
    id: i64,
    timeout: Duration,
    honor_stop: bool,
) -> Option<Value> {
    let deadline = Instant::now() + timeout;
    loop {
        if honor_stop && shared.stop.load(Ordering::SeqCst) {
            return None;
        }
        let now = Instant::now();
        if now >= deadline {
            return None;
        }
        let slice = (deadline - now).min(Duration::from_millis(50));
        match responses.recv_timeout(slice) {
            Ok(msg) if msg.get("id").and_then(Value::as_i64) == Some(id) => return Some(msg),
            Ok(_) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return None,
        }
    }
}

fn initialize_params(root_uri: &str, root_name: &str) -> Value {
    json!({
        "processId": std::process::id(),
        "clientInfo": {"name": "Orbit", "version": env!("CARGO_PKG_VERSION")},
        "rootUri": root_uri,
        "workspaceFolders": [{"uri": root_uri, "name": root_name}],
        "capabilities": {
            "general": {"positionEncodings": ["utf-16"]},
            "textDocument": {
                "synchronization": {"dynamicRegistration": false, "didSave": false},
                "publishDiagnostics": {"relatedInformation": false, "versionSupport": true},
                "documentSymbol": {"hierarchicalDocumentSymbolSupport": true},
                "definition": {"linkSupport": false},
                "references": {}
            },
            "workspace": {"workspaceFolders": true, "configuration": true, "symbol": {}}
        }
    })
}

fn worker_loop(
    shared: Arc<Shared>,
    ops: Receiver<Op>,
    responses: Receiver<Value>,
    root_uri: String,
    root_name: String,
    debounce: Duration,
) {
    shared.send(&json!({
        "jsonrpc": "2.0",
        "id": INITIALIZE_ID,
        "method": "initialize",
        "params": initialize_params(&root_uri, &root_name),
    }));
    match wait_response(&shared, &responses, INITIALIZE_ID, LSP_INIT_TIMEOUT, true) {
        Some(resp) if resp.get("error").is_none() => {
            shared.notify("initialized", json!({}));
            shared.set_state(LspServerState::Running);
        }
        Some(resp) => {
            let msg = resp
                .pointer("/error/message")
                .and_then(Value::as_str)
                .unwrap_or("initialize recusado")
                .to_string();
            shared.set_state(LspServerState::Failed(msg));
            kill_child(&shared);
            return;
        }
        None => {
            if !shared.stop.load(Ordering::SeqCst) {
                shared.set_state(LspServerState::Failed(
                    tr("sem resposta ao initialize").to_string(),
                ));
            }
            kill_child(&shared);
            return;
        }
    }

    let mut versions: HashMap<PathBuf, i64> = HashMap::new();
    let mut pending: HashMap<PathBuf, (String, Instant)> = HashMap::new();
    // Documents open in the editor, and how many queries hold each document.
    let mut in_editor: HashSet<PathBuf> = HashSet::new();
    let mut borrowed: HashMap<PathBuf, usize> = HashMap::new();
    let did_open = |path: &Path, language_id: &str, text: &str| {
        shared.notify(
            "textDocument/didOpen",
            json!({"textDocument": {
                "uri": path_to_uri(path),
                "languageId": language_id,
                "version": 1,
                "text": text,
            }}),
        );
    };
    let did_close = |path: &Path| {
        shared.notify(
            "textDocument/didClose",
            json!({"textDocument": {"uri": path_to_uri(path)}}),
        );
    };

    loop {
        let mut flush_now = false;
        let mut request = None;
        let timeout = pending
            .values()
            .map(|(_, due)| due.saturating_duration_since(Instant::now()))
            .min()
            .unwrap_or(Duration::from_secs(3600));
        match ops.recv_timeout(timeout) {
            Ok(Op::Open {
                path,
                language_id,
                text,
            }) => {
                in_editor.insert(path.clone());
                if borrowed.contains_key(&path) {
                    // Already open on the server for a query: the editor's text replaces it.
                    pending.insert(path, (text, Instant::now()));
                } else {
                    pending.remove(&path);
                    did_open(&path, language_id, &text);
                    versions.insert(path, 1);
                }
            }
            Ok(Op::Change { path, text }) => {
                if versions.contains_key(&path) {
                    pending.insert(path, (text, Instant::now() + debounce));
                }
            }
            Ok(Op::Close { path }) => {
                in_editor.remove(&path);
                if !borrowed.contains_key(&path) {
                    pending.remove(&path);
                    if versions.remove(&path).is_some() {
                        did_close(&path);
                    }
                    lock(&shared.diagnostics).remove(&path);
                }
            }
            Ok(Op::Borrow {
                path,
                language_id,
                text,
            }) => {
                if !versions.contains_key(&path) {
                    did_open(&path, language_id, &text);
                    versions.insert(path.clone(), 1);
                }
                *borrowed.entry(path).or_default() += 1;
            }
            Ok(Op::Return { path }) => {
                let left = borrowed.get(&path).map_or(0, |count| count - 1);
                if left > 0 {
                    borrowed.insert(path, left);
                } else {
                    borrowed.remove(&path);
                    if !in_editor.contains(&path) && versions.remove(&path).is_some() {
                        pending.remove(&path);
                        did_close(&path);
                        lock(&shared.diagnostics).remove(&path);
                    }
                }
            }
            Ok(Op::Request { id, method, params }) => {
                // The answer has to be about the text as it is now.
                flush_now = true;
                request = Some((id, method, params));
            }
            Ok(Op::Shutdown) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }

        let now = Instant::now();
        let due: Vec<PathBuf> = pending
            .iter()
            .filter(|(_, (_, at))| flush_now || *at <= now)
            .map(|(p, _)| p.clone())
            .collect();
        for path in due {
            let Some((text, _)) = pending.remove(&path) else {
                continue;
            };
            let version = versions.entry(path.clone()).or_insert(1);
            *version += 1;
            shared.notify(
                "textDocument/didChange",
                json!({
                    "textDocument": {"uri": path_to_uri(&path), "version": *version},
                    "contentChanges": [{"text": text}],
                }),
            );
        }
        if let Some((id, method, params)) = request {
            shared.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        }
    }

    // Encerramento educado: shutdown -> exit -> espera -> kill.
    if shared.send(&json!({"jsonrpc": "2.0", "id": SHUTDOWN_ID, "method": "shutdown"})) {
        let _ = wait_response(
            &shared,
            &responses,
            SHUTDOWN_ID,
            LSP_SHUTDOWN_STEP_TIMEOUT,
            false,
        );
        shared.notify("exit", Value::Null);
    }
    shared.close_outbox();
    let deadline = Instant::now() + LSP_SHUTDOWN_STEP_TIMEOUT;
    loop {
        let mut guard = shared.child.lock().unwrap_or_else(|e| e.into_inner());
        let Some(child) = guard.as_mut() else {
            break;
        };
        match child.try_wait() {
            Ok(Some(_)) => {
                guard.take();
                break;
            }
            Ok(None) if Instant::now() < deadline => {
                drop(guard);
                thread::sleep(Duration::from_millis(20));
            }
            _ => {
                drop(guard);
                kill_child(&shared);
                break;
            }
        }
    }
    shared.set_state(LspServerState::Exited);
}

// ---------------------------------------------------------------------------------------------
// Queries (symbols, definitions, references)
// ---------------------------------------------------------------------------------------------

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn text_hash(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// A declaration listed by the server. Lines and columns are 0-based, as in the protocol.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LspSymbol {
    pub name: String,
    /// `SymbolKind` of the protocol (12 is a function).
    pub kind: u8,
    /// Where the name is.
    pub line: u32,
    pub column: u32,
    pub end_line: u32,
    /// Symbols around it.
    pub depth: u8,
}

/// A place in a file, 0-based.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LspLocation {
    pub path: PathBuf,
    pub line: u32,
    pub column: u32,
}

/// Asks a running server questions without blocking whoever owns the [`LspManager`]. Every call
/// has a deadline and answers `None` when the server is starting, busy, gone or does not know.
#[derive(Clone)]
pub struct LspQuery {
    language: LspLanguage,
    shared: Arc<Shared>,
    ops: Sender<Op>,
}

impl LspQuery {
    pub fn language(&self) -> LspLanguage {
        self.language
    }

    /// The server finished starting and is still there.
    pub fn is_ready(&self) -> bool {
        self.shared.state() == LspServerState::Running
    }

    /// Makes `path` available to the server with this text, until the result is dropped. `None`
    /// when the server is not ready or the editor holds another version of the file.
    pub fn open(&self, path: &Path, text: &str) -> Option<LspDocument> {
        if !self.is_ready() {
            return None;
        }
        let path = normalize_path(path);
        match lock(&self.shared.editor_texts).get(&path) {
            Some(edited) if *edited != text_hash(text) => return None,
            Some(_) => {}
            // What was said about an earlier opening does not count.
            None => drop(lock(&self.shared.diagnostics).remove(&path)),
        }
        self.ops
            .send(Op::Borrow {
                path: path.clone(),
                language_id: language_id_for(&path, self.language),
                text: text.to_string(),
            })
            .ok()?;
        Some(LspDocument {
            query: self.clone(),
            path,
        })
    }

    /// Declarations of the project whose name is exactly `name`.
    pub fn workspace_symbols(&self, name: &str, timeout: Duration) -> Option<Vec<LspLocation>> {
        let found = self.request("workspace/symbol", json!({"query": name}), timeout)?;
        Some(
            found
                .as_array()?
                .iter()
                .filter(|s| s.get("name").and_then(Value::as_str) == Some(name))
                .filter_map(|s| parse_location(s.get("location")?))
                .collect(),
        )
    }

    fn request(&self, method: &'static str, params: Value, timeout: Duration) -> Option<Value> {
        if !self.is_ready() || timeout.is_zero() {
            return None;
        }
        let id = self.shared.next_id.fetch_add(1, Ordering::Relaxed);
        let (answer, answered) = mpsc::channel();
        lock(&self.shared.waiting).insert(id, answer);
        let sent = self.ops.send(Op::Request { id, method, params }).is_ok();
        let answer = sent.then(|| answered.recv_timeout(timeout));
        if lock(&self.shared.waiting).remove(&id).is_some() && sent {
            self.shared.notify("$/cancelRequest", json!({"id": id}));
        }
        let mut answer = answer?.ok()?;
        answer
            .get_mut("result")
            .map(Value::take)
            .filter(|result| !result.is_null())
    }
}

/// A file the server has open for a query.
pub struct LspDocument {
    query: LspQuery,
    path: PathBuf,
}

impl LspDocument {
    pub fn symbols(&self, timeout: Duration) -> Option<Vec<LspSymbol>> {
        let params = json!({"textDocument": {"uri": path_to_uri(&self.path)}});
        let found = self
            .query
            .request("textDocument/documentSymbol", params, timeout)?;
        let mut symbols = Vec::new();
        for symbol in found.as_array()? {
            parse_symbol(symbol, 0, &mut symbols);
        }
        Some(symbols)
    }

    /// Where the symbol at this 0-based position is used, without its declaration.
    pub fn references(
        &self,
        line: u32,
        column: u32,
        timeout: Duration,
    ) -> Option<Vec<LspLocation>> {
        let mut params = self.position(line, column);
        params["context"] = json!({"includeDeclaration": false});
        let found = self
            .query
            .request("textDocument/references", params, timeout)?;
        Some(
            found
                .as_array()?
                .iter()
                .filter_map(parse_location)
                .collect(),
        )
    }

    /// Where the symbol at this 0-based position is declared.
    pub fn definition(&self, line: u32, column: u32, timeout: Duration) -> Option<LspLocation> {
        let params = self.position(line, column);
        let found = self
            .query
            .request("textDocument/definition", params, timeout)?;
        parse_location(found.as_array().map_or(Some(&found), |list| list.first())?)
    }

    /// Problems in the file, waiting up to `timeout` for the first list.
    pub fn diagnostics(&self, timeout: Duration) -> Option<Vec<LspDiagnostic>> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(list) = lock(&self.query.shared.diagnostics).get(&self.path) {
                return Some(list.clone());
            }
            if Instant::now() >= deadline || !self.query.is_ready() {
                return None;
            }
            thread::sleep(Duration::from_millis(15));
        }
    }

    fn position(&self, line: u32, column: u32) -> Value {
        json!({
            "textDocument": {"uri": path_to_uri(&self.path)},
            "position": {"line": line, "character": column},
        })
    }
}

impl Drop for LspDocument {
    fn drop(&mut self) {
        let _ = self.query.ops.send(Op::Return {
            path: self.path.clone(),
        });
    }
}

fn number_at(value: &Value, pointer: &str) -> Option<u32> {
    value
        .pointer(pointer)
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
}

/// `Location` or `LocationLink`.
fn parse_location(value: &Value) -> Option<LspLocation> {
    let (uri, range) = match value.get("targetUri") {
        Some(uri) => (uri, value.get("targetSelectionRange")?),
        None => (value.get("uri")?, value.get("range")?),
    };
    Some(LspLocation {
        path: uri_to_path(uri.as_str()?)?,
        line: number_at(range, "/start/line")?,
        column: number_at(range, "/start/character")?,
    })
}

/// `DocumentSymbol` with its children, or the older flat `SymbolInformation`.
fn parse_symbol(value: &Value, depth: u8, out: &mut Vec<LspSymbol>) {
    let flat = value.pointer("/location/range");
    let Some(range) = value.get("range").or(flat) else {
        return;
    };
    let name = value.get("selectionRange").unwrap_or(range);
    let symbol = (|| {
        Some(LspSymbol {
            name: value.get("name")?.as_str()?.to_string(),
            kind: number_at(value, "/kind")?.try_into().ok()?,
            line: number_at(name, "/start/line")?,
            column: number_at(name, "/start/character")?,
            end_line: number_at(range, "/end/line")?,
            depth,
        })
    })();
    out.extend(symbol);
    for child in value
        .get("children")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        parse_symbol(child, depth.saturating_add(1), out);
    }
}

// ---------------------------------------------------------------------------------------------
// Gerenciador (um por workspace)
// ---------------------------------------------------------------------------------------------

/// Gerencia os servidores de um workspace. Encerrar o workspace = `shutdown()` ou `drop`.
pub struct LspManager {
    root: PathBuf,
    registry: LspServerRegistry,
    debounce: Duration,
    servers: HashMap<LspLanguage, LspServer>,
    /// Linguagens sem servidor (nao encontrado ou que falhou): nao tenta de novo.
    unavailable: HashSet<LspLanguage>,
    open_docs: HashMap<PathBuf, LspLanguage>,
}

impl LspManager {
    /// Procura servidores no `PATH` do processo.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self::with_registry(root, LspServerRegistry::from_env())
    }

    pub fn with_registry(root: impl Into<PathBuf>, registry: LspServerRegistry) -> Self {
        Self {
            root: root.into(),
            registry,
            debounce: DEFAULT_LSP_DEBOUNCE,
            servers: HashMap::new(),
            unavailable: HashSet::new(),
            open_docs: HashMap::new(),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Debounce de `didChange` para servidores iniciados depois desta chamada.
    pub fn set_debounce(&mut self, debounce: Duration) {
        self.debounce = debounce;
    }

    /// Garante um servidor vivo para a linguagem. `false` se nao ha servidor disponivel.
    pub fn start_server(&mut self, language: LspLanguage) -> bool {
        if let Some(server) = self.servers.get(&language) {
            if server.is_alive() {
                return true;
            }
            if let Some(mut dead) = self.servers.remove(&language) {
                dead.shutdown();
            }
            self.unavailable.insert(language);
            self.open_docs.retain(|_, lang| *lang != language);
            return false;
        }
        if self.unavailable.contains(&language) {
            return false;
        }
        let Some(command) = self.registry.resolve(language) else {
            self.unavailable.insert(language);
            return false;
        };
        match LspServer::spawn(language, &command, &self.root, self.debounce) {
            Ok(server) => {
                self.servers.insert(language, server);
                true
            }
            Err(_) => {
                self.unavailable.insert(language);
                false
            }
        }
    }

    /// Encerra o servidor da linguagem (permite reiniciar depois com `start_server`).
    pub fn stop_server(&mut self, language: LspLanguage) {
        if let Some(mut server) = self.servers.remove(&language) {
            server.shutdown();
        }
        self.open_docs.retain(|_, lang| *lang != language);
        self.unavailable.remove(&language);
    }

    /// Abre um documento detectando a linguagem pela extensao. `false` = sem LSP (no-op).
    pub fn open_document(&mut self, path: &Path, text: &str) -> bool {
        match LspLanguage::from_path(path) {
            Some(language) => self.open_document_as(path, language, text),
            None => false,
        }
    }

    pub fn open_document_as(&mut self, path: &Path, language: LspLanguage, text: &str) -> bool {
        let key = normalize_path(path);
        if let Some(open_lang) = self.open_docs.get(&key).copied() {
            if open_lang == language && self.servers.contains_key(&language) {
                self.change_document(path, text);
                return true;
            }
            self.close_document(path);
        }
        if !self.start_server(language) {
            return false;
        }
        let Some(server) = self.servers.get(&language) else {
            return false;
        };
        let language_id = language_id_for(&key, language);
        server.open(key.clone(), language_id, text.to_string());
        self.open_docs.insert(key, language);
        true
    }

    /// Texto completo atual; enviado como `didChange` apos o debounce.
    pub fn change_document(&mut self, path: &Path, text: &str) {
        let key = normalize_path(path);
        if let Some(language) = self.open_docs.get(&key) {
            if let Some(server) = self.servers.get(language) {
                server.change(key, text.to_string());
            }
        }
    }

    pub fn close_document(&mut self, path: &Path) {
        let key = normalize_path(path);
        if let Some(language) = self.open_docs.remove(&key) {
            if let Some(server) = self.servers.get(&language) {
                server.close(key);
            }
        }
    }

    pub fn is_open(&self, path: &Path) -> bool {
        self.open_docs.contains_key(&normalize_path(path))
    }

    /// Diagnosticos mais recentes do arquivo (vazio sem servidor ou sem problemas).
    pub fn diagnostics(&self, path: &Path) -> Vec<LspDiagnostic> {
        let key = normalize_path(path);
        let Some(language) = self.open_docs.get(&key) else {
            return Vec::new();
        };
        self.servers
            .get(language)
            .map(|server| server.diagnostics(&key))
            .unwrap_or_default()
    }

    /// Linguagens com processo vivo.
    pub fn running_servers(&self) -> Vec<LspLanguage> {
        let mut langs: Vec<LspLanguage> = self
            .servers
            .iter()
            .filter(|(_, s)| s.is_alive())
            .map(|(l, _)| *l)
            .collect();
        langs.sort_by_key(|l| LspLanguage::ALL.iter().position(|x| x == l));
        langs
    }

    /// Handles to ask the live servers from another thread.
    pub fn queries(&self) -> Vec<LspQuery> {
        self.servers
            .values()
            .filter(|server| server.is_alive())
            .map(LspServer::query)
            .collect()
    }

    pub fn server_pid(&self, language: LspLanguage) -> Option<u32> {
        self.servers.get(&language).map(LspServer::pid)
    }

    pub fn server_state(&self, language: LspLanguage) -> Option<LspServerState> {
        self.servers.get(&language).map(LspServer::state)
    }

    /// Encerra todos os servidores (fechar workspace ou app).
    pub fn shutdown(&mut self) {
        for (_, mut server) in self.servers.drain() {
            server.shutdown();
        }
        self.open_docs.clear();
    }
}

impl Drop for LspManager {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn framing_roundtrip_and_skips_unknown_headers() {
        let mut buf = Vec::new();
        write_message(&mut buf, &json!({"a": 1})).unwrap();
        write_message(&mut buf, &json!({"b": "ç"})).unwrap();
        let mut raw = b"X-Other: 1\r\n\r\n".to_vec();
        raw.extend_from_slice(&buf);
        let mut reader = Cursor::new(raw);
        // Bloco so com cabecalho desconhecido e sem corpo e ignorado.
        assert_eq!(read_message(&mut reader).unwrap(), Some(json!({"a": 1})));
        assert_eq!(read_message(&mut reader).unwrap(), Some(json!({"b": "ç"})));
        assert_eq!(read_message(&mut reader).unwrap(), None);
    }

    #[test]
    fn uri_roundtrip_with_spaces_and_unicode() {
        let path = Path::new("/tmp/meu projeto/ação.rs");
        let uri = path_to_uri(path);
        assert_eq!(uri, "file:///tmp/meu%20projeto/a%C3%A7%C3%A3o.rs");
        assert_eq!(uri_to_path(&uri).unwrap(), path);
        assert!(uri_to_path("https://x").is_none());
        let win = uri_to_path("file:///c%3A/src/main.rs").unwrap();
        assert!(win.to_string_lossy().starts_with("c:"));
    }

    #[test]
    fn language_detection_and_ids() {
        let cases = [
            ("a.rs", Some(LspLanguage::Rust), "rust"),
            ("a.tsx", Some(LspLanguage::TypeScript), "typescriptreact"),
            ("a.mjs", Some(LspLanguage::TypeScript), "javascript"),
            ("a.PY", Some(LspLanguage::Python), "python"),
            ("a.go", Some(LspLanguage::Go), "go"),
        ];
        for (name, lang, id) in cases {
            let p = Path::new(name);
            assert_eq!(LspLanguage::from_path(p), lang, "{name}");
            assert_eq!(language_id_for(p, lang.unwrap()), id);
        }
        assert_eq!(LspLanguage::from_path(Path::new("README.md")), None);
        assert_eq!(LspLanguage::from_path(Path::new("Makefile")), None);
    }

    #[test]
    fn parses_publish_diagnostics_sorted_with_default_severity() {
        let params = json!({
            "uri": "file:///w/src/main.rs",
            "diagnostics": [
                {"range": {"start": {"line": 4, "character": 2}, "end": {"line": 4, "character": 6}},
                 "severity": 2, "message": "unused", "source": "rustc"},
                {"range": {"start": {"line": 1, "character": 0}, "end": {"line": 1, "character": 3}},
                 "message": "mismatched types"},
                {"range": {"start": {"line": 9, "character": 0}}}
            ]
        });
        let (path, list) = parse_publish_diagnostics(&params).unwrap();
        assert_eq!(path, uri_to_path("file:///w/src/main.rs").unwrap());
        assert_eq!(list.len(), 2, "sem mensagem e descartado");
        assert_eq!(list[0].severity, LspSeverity::Error);
        assert_eq!((list[0].line, list[0].column), (1, 0));
        assert_eq!(list[1].severity, LspSeverity::Warning);
        assert_eq!(list[1].source.as_deref(), Some("rustc"));
        assert_eq!((list[1].end_line, list[1].end_column), (4, 6));
    }

    #[test]
    fn registry_resolves_first_candidate_in_path() {
        let dir = std::env::temp_dir().join(format!("orbit-lsp-reg-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("pylsp");
        std::fs::write(&bin, "#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let reg = LspServerRegistry::from_path_var(Some(dir.as_os_str()), None, false);
        if cfg!(unix) {
            let cmd = reg.resolve(LspLanguage::Python).unwrap();
            assert_eq!(cmd.program, bin);
            assert!(cmd.args.is_empty());
        }
        assert!(reg.resolve(LspLanguage::Rust).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_server_in_path_is_a_silent_noop() {
        let empty = std::env::temp_dir().join(format!("orbit-lsp-empty-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&empty).unwrap();
        let registry =
            LspServerRegistry::from_path_var(Some(empty.as_os_str()), None, cfg!(windows));
        let mut manager = LspManager::with_registry(&empty, registry);
        let file = empty.join("main.rs");
        assert!(!manager.open_document(&file, "fn main() {}"));
        manager.change_document(&file, "fn main() { x }");
        assert!(manager.diagnostics(&file).is_empty());
        assert!(!manager.is_open(&file));
        assert!(manager.running_servers().is_empty());
        assert_eq!(manager.server_pid(LspLanguage::Rust), None);
        // Arquivo sem linguagem conhecida tambem e no-op.
        assert!(!manager.open_document(&empty.join("notes.md"), "# x"));
        manager.close_document(&file);
        manager.shutdown();
        let _ = std::fs::remove_dir_all(&empty);
    }
}
