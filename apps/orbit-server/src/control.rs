//! Controle local via socket Unix (`$RUNTIME_DIRECTORY/orbit-server.sock`, permissao 0600).
//!
//! Os subcomandos `pair`, `devices`, `revoke`, `status` e `log` falam com o servidor em
//! execucao por este socket local (somente o mesmo usuario). Nenhuma porta TCP e aberta.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use orbit_remote_client::PairedDevice;
use qrcode::{Color as QrColor, EcLevel, QrCode};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

/// Requisicao enviada pelo CLI local para o daemon `orbit-server run`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum ControlRequest {
    Pair,
    Devices,
    Revoke { device_id: String },
    Status,
    Log { lines: usize },
}

/// Resposta devolvida pelo daemon `orbit-server run` ao CLI local.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ControlResponse {
    Pair {
        code: String,
        pairing_url: String,
        expires_at: DateTime<Utc>,
    },
    Devices {
        devices: Vec<PairedDevice>,
        connected: Vec<String>,
    },
    Ok {
        message: String,
    },
    Status {
        server_name: String,
        relay_url: String,
        desktop_id: String,
        connected_to_relay: bool,
        workspaces: usize,
        sessions: usize,
        connected_devices: usize,
        uptime_secs: u64,
        #[serde(default)]
        queue_waiting: usize,
        /// Por que a fila de pedidos parou (`asked`, `restored`, `interrupted`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        queue_pause: Option<String>,
    },
    Log {
        lines: Vec<String>,
    },
    Error {
        message: String,
    },
}

/// Versao do schema JSON emitido por `orbit-server status --json`.
///
/// O schema e estavel dentro da versao: campos novos so entram junto de um
/// bump aqui, e nenhum campo carrega segredo (sem chave, token, codigo de
/// pareamento ou credencial). Scripts devem conferir este numero antes de
/// confiar nos demais campos.
pub const STATUS_JSON_SCHEMA_VERSION: u32 = 1;

/// Saida de `orbit-server status --json`: os mesmos dados do status em texto,
/// com os mesmos nomes de campo da resposta de controle.
///
/// `relay_url` vai sanitizada (sem userinfo, query ou fragmento, onde um
/// token poderia estar embutido por engano na configuracao) e `queue_pause`
/// esta sempre presente (`null` quando a fila nao esta pausada), para o
/// conjunto de campos nao variar entre execucoes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusReport {
    pub schema_version: u32,
    pub server_name: String,
    pub relay_url: String,
    pub desktop_id: String,
    pub connected_to_relay: bool,
    pub workspaces: usize,
    pub sessions: usize,
    pub connected_devices: usize,
    pub queue_waiting: usize,
    pub queue_pause: Option<String>,
    pub uptime_secs: u64,
}

impl StatusReport {
    /// Converte a resposta de controle de status; `None` para qualquer outra
    /// resposta (o chamador trata como inesperada, sem despejar o conteudo).
    pub fn from_response(resp: &ControlResponse) -> Option<Self> {
        match resp {
            ControlResponse::Status {
                server_name,
                relay_url,
                desktop_id,
                connected_to_relay,
                workspaces,
                sessions,
                connected_devices,
                uptime_secs,
                queue_waiting,
                queue_pause,
            } => Some(Self {
                schema_version: STATUS_JSON_SCHEMA_VERSION,
                server_name: server_name.clone(),
                relay_url: sanitize_relay_url(relay_url),
                desktop_id: desktop_id.clone(),
                connected_to_relay: *connected_to_relay,
                workspaces: *workspaces,
                sessions: *sessions,
                connected_devices: *connected_devices,
                queue_waiting: *queue_waiting,
                queue_pause: queue_pause.clone(),
                uptime_secs: *uptime_secs,
            }),
            _ => None,
        }
    }

    /// Serializa o relatorio como um unico objeto JSON (pretty-printed).
    pub fn to_json(&self) -> Result<String, String> {
        serde_json::to_string_pretty(self).map_err(|e| format!("Falha ao gerar JSON: {e}"))
    }
}

/// Saida de erro de `orbit-server status --json`: stdout continua sendo um
/// objeto JSON parseavel mesmo quando o servidor nao responde; o processo
/// ainda sai com codigo diferente de zero e a mensagem tambem vai ao stderr.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusErrorReport {
    pub schema_version: u32,
    pub error: String,
}

/// Serializa `message` no formato de erro do `status --json`.
pub fn status_error_json(message: &str) -> String {
    let report = StatusErrorReport {
        schema_version: STATUS_JSON_SCHEMA_VERSION,
        error: message.to_string(),
    };
    // Serializar duas strings nao falha; o fallback mantem o stdout parseavel.
    serde_json::to_string_pretty(&report)
        .unwrap_or_else(|_| "{\"schema_version\":1,\"error\":\"erro desconhecido\"}".to_string())
}

/// Remove da URL do relay as partes que podem carregar credencial: userinfo
/// (`https://usuario:senha@host`), query (`?token=...`) e fragmento. Esquema,
/// host, porta e caminho ficam, como no status em texto.
pub fn sanitize_relay_url(url: &str) -> String {
    let trimmed = url.trim();
    let end = trimmed.find(['?', '#']).unwrap_or(trimmed.len());
    let base = &trimmed[..end];
    let Some(scheme_end) = base.find("://") else {
        return base.to_string();
    };
    let (scheme, rest) = base.split_at(scheme_end + 3);
    let authority_end = rest.find('/').unwrap_or(rest.len());
    let (authority, path) = rest.split_at(authority_end);
    let host = match authority.rfind('@') {
        Some(at) => &authority[at + 1..],
        None => authority,
    };
    format!("{scheme}{host}{path}")
}

/// Argumentos aceitos depois de `orbit-server status`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusArgs {
    pub json: bool,
    pub socket_path: Option<PathBuf>,
}

/// Le os argumentos depois de `status`: `--json` e `--socket PATH`, em
/// qualquer ordem. Argumento desconhecido ou `--socket` sem valor e erro,
/// para um typo nao virar silenciosamente um status em texto.
pub fn parse_status_args(args: &[String]) -> Result<StatusArgs, String> {
    let mut parsed = StatusArgs {
        json: false,
        socket_path: None,
    };
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--json" => parsed.json = true,
            "--socket" => {
                let value = iter
                    .next()
                    .filter(|v| !v.starts_with("--"))
                    .ok_or_else(|| {
                        "Uso: orbit-server status [--json] [--socket PATH]".to_string()
                    })?;
                parsed.socket_path = Some(PathBuf::from(value));
            }
            other => {
                return Err(format!(
                    "Argumento desconhecido para status: {other}. \
                     Uso: orbit-server status [--json] [--socket PATH]"
                ));
            }
        }
    }
    Ok(parsed)
}

/// Renderiza uma URL em QR code compacto de blocos Unicode (`▀`, `▄`, `█`, ` `) usando a crate
/// `qrcode` ja presente no `Cargo.lock`.
pub fn render_unicode_qr(text: &str) -> Result<String, String> {
    let code = QrCode::with_error_correction_level(text.as_bytes(), EcLevel::M)
        .map_err(|e| format!("Falha ao gerar QR: {e}"))?;
    let width = code.width();
    let quiet = 2usize;
    let total = width + quiet * 2;
    let is_dark = |x: usize, y: usize| -> bool {
        if x < quiet || y < quiet || x >= width + quiet || y >= width + quiet {
            return false;
        }
        code[(x - quiet, y - quiet)] == QrColor::Dark
    };
    let mut out = String::new();
    let mut y = 0;
    while y < total {
        for x in 0..total {
            let top = is_dark(x, y);
            let bottom = if y + 1 < total {
                is_dark(x, y + 1)
            } else {
                false
            };
            let ch = match (top, bottom) {
                (true, true) => '█',
                (true, false) => '▀',
                (false, true) => '▄',
                (false, false) => ' ',
            };
            out.push(ch);
        }
        out.push('\n');
        y += 2;
    }
    Ok(out)
}

/// Envia um comando pelo socket Unix local e devolve a resposta.
#[cfg(unix)]
pub async fn send_control(
    socket_path: &Path,
    req: ControlRequest,
) -> Result<ControlResponse, String> {
    use tokio::net::UnixStream;

    let stream = UnixStream::connect(socket_path).await.map_err(|e| {
        format!(
            "Nao foi possivel conectar em {} ({e}). O `orbit-server run` esta rodando?",
            socket_path.display()
        )
    })?;
    let (reader, mut writer) = stream.into_split();
    let mut line = serde_json::to_string(&req).map_err(|e| e.to_string())?;
    line.push('\n');
    writer
        .write_all(line.as_bytes())
        .await
        .map_err(|e| format!("Falha ao enviar comando: {e}"))?;
    writer.shutdown().await.ok();

    let mut buf = String::new();
    let mut br = BufReader::new(reader);
    br.read_line(&mut buf)
        .await
        .map_err(|e| format!("Falha ao ler resposta do servidor: {e}"))?;
    if buf.trim().is_empty() {
        return Err("Servidor encerrou a conexao sem responder.".to_string());
    }
    serde_json::from_str(&buf).map_err(|e| format!("Resposta invalida do servidor: {e}"))
}

#[cfg(not(unix))]
pub async fn send_control(
    _socket_path: &Path,
    _req: ControlRequest,
) -> Result<ControlResponse, String> {
    Err("orbit-server e suportado apenas em Linux/Unix.".to_string())
}

/// Abre o socket Unix de controle em `socket_path` com permissao `0600` (apenas o mesmo usuario).
#[cfg(unix)]
pub fn bind_control_socket(socket_path: &Path) -> Result<tokio::net::UnixListener, String> {
    use std::os::unix::fs::PermissionsExt;

    if let Some(parent) = socket_path.parent() {
        crate::config::ensure_private_dir(parent)
            .map_err(|e| format!("Falha ao criar pasta do socket {}: {e}", parent.display()))?;
    }
    if socket_path.exists() {
        let _ = std::fs::remove_file(socket_path);
    }
    let listener = tokio::net::UnixListener::bind(socket_path)
        .map_err(|e| format!("Falha ao abrir socket {}: {e}", socket_path.display()))?;
    std::fs::set_permissions(socket_path, std::fs::Permissions::from_mode(0o600)).map_err(|e| {
        format!(
            "Falha ao ajustar 0600 no socket {}: {e}",
            socket_path.display()
        )
    })?;
    Ok(listener)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|s| s.to_string()).collect()
    }

    fn status_response(relay_url: &str, queue_pause: Option<&str>) -> ControlResponse {
        ControlResponse::Status {
            server_name: "servidor-teste".to_string(),
            relay_url: relay_url.to_string(),
            desktop_id: "desktop-123".to_string(),
            connected_to_relay: true,
            workspaces: 2,
            sessions: 3,
            connected_devices: 1,
            uptime_secs: 42,
            queue_waiting: 5,
            queue_pause: queue_pause.map(str::to_string),
        }
    }

    #[test]
    fn parses_status_args() {
        assert_eq!(
            parse_status_args(&args(&[])).unwrap(),
            StatusArgs {
                json: false,
                socket_path: None
            }
        );
        assert_eq!(
            parse_status_args(&args(&["--json"])).unwrap(),
            StatusArgs {
                json: true,
                socket_path: None
            }
        );
        // --socket e --json em qualquer ordem; o valor do socket nao e
        // confundido com a flag.
        for parts in [
            vec!["--socket", "/tmp/orbit.sock", "--json"],
            vec!["--json", "--socket", "/tmp/orbit.sock"],
        ] {
            assert_eq!(
                parse_status_args(&args(&parts)).unwrap(),
                StatusArgs {
                    json: true,
                    socket_path: Some(PathBuf::from("/tmp/orbit.sock"))
                }
            );
        }
        assert!(parse_status_args(&args(&["--jsn"])).is_err());
        assert!(parse_status_args(&args(&["--socket"])).is_err());
        assert!(parse_status_args(&args(&["--socket", "--json"])).is_err());
    }

    #[test]
    fn status_json_has_stable_field_set_without_secrets() {
        // Mesmo com credencial embutida por engano na relay_url, nada dela
        // pode aparecer na saida.
        let resp = status_response(
            "https://usuario:senha-secreta@relay.example.com:8443/relay?token=tok-secreto#frag",
            Some("restored"),
        );
        let report = StatusReport::from_response(&resp).unwrap();
        let json = report.to_json().unwrap();
        for secret in ["senha-secreta", "tok-secreto", "usuario"] {
            assert!(!json.contains(secret), "segredo vazou no JSON: {json}");
        }

        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let object = value.as_object().unwrap();
        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "connected_devices",
                "connected_to_relay",
                "desktop_id",
                "queue_pause",
                "queue_waiting",
                "relay_url",
                "schema_version",
                "server_name",
                "sessions",
                "uptime_secs",
                "workspaces",
            ]
        );
        // Nenhum nome de campo sugere segredo: se um campo assim entrar um
        // dia, este teste obriga a revisar o schema antes.
        for key in object.keys() {
            for forbidden in [
                "token",
                "secret",
                "password",
                "credential",
                "pairing",
                "code",
                "key",
                "auth",
            ] {
                assert!(!key.contains(forbidden), "campo suspeito no schema: {key}");
            }
        }
        assert_eq!(value["schema_version"], STATUS_JSON_SCHEMA_VERSION);
        assert_eq!(value["relay_url"], "https://relay.example.com:8443/relay");
        assert_eq!(value["queue_pause"], "restored");
        assert_eq!(value["connected_to_relay"], true);
        assert_eq!(value["uptime_secs"], 42);

        // Round-trip: o JSON emitido volta a ser o mesmo relatorio.
        let parsed: StatusReport = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, report);
    }

    #[test]
    fn status_json_queue_pause_is_always_present() {
        let report =
            StatusReport::from_response(&status_response("https://relay.example.com", None))
                .unwrap();
        let value: serde_json::Value = serde_json::from_str(&report.to_json().unwrap()).unwrap();
        assert!(value.as_object().unwrap().contains_key("queue_pause"));
        assert!(value["queue_pause"].is_null());
    }

    #[test]
    fn status_report_rejects_other_responses() {
        assert!(StatusReport::from_response(&ControlResponse::Error {
            message: "falhou".to_string()
        })
        .is_none());
        assert!(StatusReport::from_response(&ControlResponse::Log { lines: vec![] }).is_none());
    }

    #[test]
    fn sanitizes_relay_url() {
        assert_eq!(
            sanitize_relay_url("https://relay.example.com"),
            "https://relay.example.com"
        );
        assert_eq!(
            sanitize_relay_url("wss://relay.example.com:8443/relay"),
            "wss://relay.example.com:8443/relay"
        );
        assert_eq!(
            sanitize_relay_url("https://u:p@relay.example.com/?token=x"),
            "https://relay.example.com/"
        );
        assert_eq!(
            sanitize_relay_url("https://relay.example.com#token=x"),
            "https://relay.example.com"
        );
        assert_eq!(
            sanitize_relay_url("relay.example.com?token=x"),
            "relay.example.com"
        );
    }

    #[test]
    fn status_error_json_is_parseable() {
        let value: serde_json::Value =
            serde_json::from_str(&status_error_json("sem servidor")).unwrap();
        let mut keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(keys, ["error", "schema_version"]);
        assert_eq!(value["schema_version"], STATUS_JSON_SCHEMA_VERSION);
        assert_eq!(value["error"], "sem servidor");
    }

    #[test]
    fn renders_unicode_qr_non_empty() {
        let qr = render_unicode_qr("https://relay.example.com/pair#v=1&code=AB12-CD34").unwrap();
        assert!(qr.contains('█') || qr.contains('▀') || qr.contains('▄'));
        assert!(qr.lines().count() > 10);
    }
}
