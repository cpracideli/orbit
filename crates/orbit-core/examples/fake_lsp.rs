//! Servidor LSP falso usado pelos testes de `orbit_core::lsp` (nao faz parte do app).
//!
//! - responde `initialize` e `shutdown`; sai com `exit`;
//! - apos `initialized`, pede `workspace/configuration` ao cliente e registra a resposta;
//! - publica diagnosticos a cada `didOpen`/`didChange`: cada linha com `erro` vira um erro e
//!   cada linha com `aviso` vira um aviso; a mensagem inclui versao e total de didChange;
//! - responde `textDocument/documentSymbol` (uma funcao por linha com `fn `),
//!   `textDocument/references` (as linhas do mesmo arquivo com o nome) e
//!   `textDocument/definition` (a linha com `struct Nome`);
//! - `--mute` le os pedidos de consulta e nunca responde (para testar o prazo);
//! - `--log <arquivo>` registra os metodos recebidos, um por linha;
//! - `--stubborn` ignora `shutdown`/`exit` (para testar o kill).

use std::collections::HashMap;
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
    let mute = args.iter().any(|a| a == "--mute");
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
    let mut texts: HashMap<String, String> = HashMap::new();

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
                remember(&mut texts, doc);
                publish(&mut out, doc, initialized, changes);
            }
            Some("textDocument/didChange") => {
                changes += 1;
                let mut doc = msg["params"]["textDocument"].clone();
                doc["text"] = msg["params"]["contentChanges"][0]["text"].clone();
                remember(&mut texts, &doc);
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
            Some(query) if query.starts_with("textDocument/") && id.is_some() => {
                let uri = msg
                    .pointer("/params/textDocument/uri")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let text = texts.get(uri).map(String::as_str).unwrap_or("");
                if !mute {
                    let result = answer(query, uri, text, &msg["params"]["position"]);
                    let _ = write_message(
                        &mut out,
                        &json!({"jsonrpc": "2.0", "id": id, "result": result}),
                    );
                }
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

fn remember(texts: &mut HashMap<String, String>, doc: &Value) {
    if let (Some(uri), Some(text)) = (doc["uri"].as_str(), doc["text"].as_str()) {
        texts.insert(uri.to_string(), text.to_string());
    }
}

/// Nome que comeca em `at`.
fn name_at(line: &str, at: usize) -> &str {
    let rest = line.get(at..).unwrap_or("");
    let end = rest
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(rest.len());
    &rest[..end]
}

fn answer(query: &str, uri: &str, text: &str, position: &Value) -> Value {
    let range = |line: usize, from: usize, to: usize| json!({"start": {"line": line, "character": from}, "end": {"line": line, "character": to}});
    let number = |field: &str| position[field].as_u64().unwrap_or(0) as usize;
    let asked = text
        .lines()
        .nth(number("line"))
        .map_or("", |line| name_at(line, number("character")));
    match query {
        "textDocument/documentSymbol" => text
            .lines()
            .enumerate()
            .filter_map(|(at, line)| {
                let start = line.find("fn ")? + 3;
                let name = name_at(line, start);
                Some(json!({
                    "name": name,
                    "kind": 12,
                    "range": range(at, 0, line.len()),
                    "selectionRange": range(at, start, start + name.len()),
                }))
            })
            .collect(),
        "textDocument/references" => text
            .lines()
            .enumerate()
            .filter(|(at, line)| *at != number("line") && line.contains(asked))
            .map(|(at, _)| json!({"uri": uri, "range": range(at, 0, 1)}))
            .collect(),
        "textDocument/definition" => text
            .lines()
            .position(|line| !asked.is_empty() && line.contains(&format!("struct {asked}")))
            .map_or(
                Value::Null,
                |at| json!([{"uri": uri, "range": range(at, 0, 1)}]),
            ),
        _ => Value::Null,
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
