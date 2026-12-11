//! Servidor LSP falso usado pelos testes de `orbit_core::lsp` (nao faz parte do app).
//!
//! - responde `initialize` e `shutdown`; sai com `exit`;
//! - apos `initialized`, pede `workspace/configuration` ao cliente e registra a resposta;
//! - publica diagnosticos a cada `didOpen`/`didChange`: cada linha com `erro` vira um erro e
//!   cada linha com `aviso` vira um aviso; a mensagem inclui versao e total de didChange;
//! - `--log <arquivo>` registra os metodos recebidos, um por linha;
//! - `--stubborn` ignora `shutdown`/`exit` (para testar o kill).

use std::fs::OpenOptions;
use std::io::{self, BufReader, Write};

use orbit_core::lsp::{read_message, write_message};
use serde_json::{json, Value};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let log_path = args
        .iter()
        .position(|a| a == "--log")
        .and_then(|i| args.get(i + 1).cloned());
    let stubborn = args.iter().any(|a| a == "--stubborn");

    let log = |line: &str| {
        if let Some(path) = &log_path {
            if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
                let _ = writeln!(f, "{line}");
            }
        }
    };

    let stdin = io::stdin();
    let mut reader = BufReader::new(stdin.lock());
    let mut out = io::stdout();
    let mut initialized = false;
    let mut changes = 0u32;

    while let Ok(Some(msg)) = read_message(&mut reader) {
        let method = msg
            .get("method")
            .and_then(Value::as_str)
            .map(str::to_string);
        let id = msg.get("id").cloned();
        match method.as_deref() {
            Some(m) => log(m),
            None => {
                if id.as_ref().and_then(Value::as_str) == Some("cfg-1") {
                    log("config-reply");
                }
                continue;
            }
        }
        match method.as_deref() {
            Some("initialize") => {
                let root = msg
                    .pointer("/params/rootUri")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                log(&format!("root {root}"));
                let _ = write_message(
                    &mut out,
                    &json!({"jsonrpc": "2.0", "id": id, "result": {
                        "capabilities": {"textDocumentSync": 1},
                        "serverInfo": {"name": "fake-lsp"}
                    }}),
                );
            }
            Some("initialized") => {
                initialized = true;
                let _ = write_message(
                    &mut out,
                    &json!({"jsonrpc": "2.0", "id": "cfg-1", "method": "workspace/configuration",
                        "params": {"items": [{"section": "fake"}]}}),
                );
            }
            Some("textDocument/didOpen") => {
                let doc = &msg["params"]["textDocument"];
                publish(&mut out, doc, initialized, changes);
            }
            Some("textDocument/didChange") => {
                changes += 1;
                let mut doc = msg["params"]["textDocument"].clone();
                doc["text"] = msg["params"]["contentChanges"][0]["text"].clone();
                publish(&mut out, &doc, initialized, changes);
            }
            Some("textDocument/didClose") => {
                let uri = msg["params"]["textDocument"]["uri"].clone();
                let _ = write_message(
                    &mut out,
                    &json!({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics",
                        "params": {"uri": uri, "diagnostics": []}}),
                );
            }
            Some("shutdown") if !stubborn => {
                let _ = write_message(
                    &mut out,
                    &json!({"jsonrpc": "2.0", "id": id, "result": null}),
                );
            }
            Some("exit") if !stubborn => std::process::exit(0),
            _ => {}
        }
    }
    if stubborn {
        // Mesmo com stdin fechado, continua vivo ate ser morto.
        loop {
            std::thread::sleep(std::time::Duration::from_secs(60));
        }
    }
}

fn publish(out: &mut impl Write, doc: &Value, initialized: bool, changes: u32) {
    let version = doc.get("version").and_then(Value::as_i64).unwrap_or(0);
    let text = doc.get("text").and_then(Value::as_str).unwrap_or("");
    let mut diags = Vec::new();
    if !initialized {
        diags.push(diag(0, 0, 1, "didOpen antes de initialized".to_string()));
    }
    for (line, content) in text.lines().enumerate() {
        for (word, severity) in [("erro", 1), ("aviso", 2)] {
            if let Some(col) = content.find(word) {
                diags.push(diag(
                    line,
                    col,
                    severity,
                    format!("{word} v{version} changes={changes}"),
                ));
            }
        }
    }
    let _ = write_message(
        out,
        &json!({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics",
            "params": {"uri": doc["uri"], "version": version, "diagnostics": diags}}),
    );
}

fn diag(line: usize, col: usize, severity: i64, message: String) -> Value {
    json!({
        "range": {"start": {"line": line, "character": col},
                  "end": {"line": line, "character": col + 4}},
        "severity": severity,
        "source": "fake",
        "message": message,
    })
}
