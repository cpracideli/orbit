//! CLI do `orbit-server` (argumentos lidos com `std::env::args`, sem `clap`).
//!
//! Subcomandos:
//! - `orbit-server run [--config PATH] [--state-dir PATH] [--socket PATH]`
//! - `orbit-server pair [--socket PATH]`
//! - `orbit-server devices [--socket PATH]`
//! - `orbit-server revoke <device_id> [--socket PATH]`
//! - `orbit-server status [--json] [--socket PATH]`
//! - `orbit-server check-config [--config PATH]`
//! - `orbit-server log [--lines N] [--socket PATH]`

use std::path::PathBuf;

use orbit_server::config::{
    check_config, default_config_path, default_socket_path, default_state_dir,
    parse_check_config_args, ServerConfig,
};
use orbit_server::control::{
    parse_status_args, render_unicode_qr, sanitize_relay_url, send_control, status_error_json,
    ControlRequest, ControlResponse, StatusReport,
};
use orbit_server::server::{run_server, wait_for_shutdown_signal, RunOptions};
use tokio::sync::oneshot;
use tracing_subscriber::EnvFilter;

fn print_help() {
    println!(
        "orbit-server {} — servidor Linux sem janela do Orbit

USO:
  orbit-server run [--config PATH] [--state-dir PATH] [--socket PATH]
  orbit-server pair [--socket PATH]
  orbit-server devices [--socket PATH]
  orbit-server revoke <device_id> [--socket PATH]
  orbit-server status [--json] [--socket PATH]
  orbit-server check-config [--config PATH]
  orbit-server log [--lines N] [--socket PATH]
  orbit-server --version | --help

VARIAVEIS:
  ORBIT_SERVER_CONFIG     Caminho do config.toml (padrao: ~/.config/orbit-server/config.toml)
  STATE_DIRECTORY         Diretorio de estado (padrao: ~/.local/state/orbit-server)
  RUNTIME_DIRECTORY       Diretorio do socket local orbit-server.sock (0600)",
        env!("CARGO_PKG_VERSION")
    );
}

fn flag_value(args: &[String], flag: &str) -> Option<String> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

/// Caminho do socket: `--socket PATH` quando presente com valor; sem a
/// flag (ou sem valor depois dela) cai no padrao. O padrao entra como
/// closure para so ser calculado quando necessario, como antes.
fn resolve_socket_path(args: &[String], default: impl FnOnce() -> PathBuf) -> PathBuf {
    flag_value(args, "--socket")
        .map(PathBuf::from)
        .unwrap_or_else(default)
}

/// Linhas do `log`: `--lines N` valido; ausente ou invalido cai em 50.
fn log_lines(args: &[String]) -> usize {
    flag_value(args, "--lines")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(50)
}

fn unknown_command_error(cmd: &str) -> String {
    format!("Comando desconhecido: {cmd}. Use `orbit-server --help`.")
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first().map(String::as_str) else {
        print_help();
        std::process::exit(1);
    };

    if matches!(cmd, "-h" | "--help" | "help") {
        print_help();
        return;
    }
    if matches!(cmd, "-V" | "--version" | "version") {
        println!("orbit-server {}", env!("CARGO_PKG_VERSION"));
        return;
    }

    let socket_path = resolve_socket_path(&args, default_socket_path);

    let result: Result<(), String> = match cmd {
        "run" => {
            let env_filter = EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("orbit_server=info"));
            tracing_subscriber::fmt().with_env_filter(env_filter).init();

            let config_path = flag_value(&args, "--config")
                .map(PathBuf::from)
                .unwrap_or_else(default_config_path);
            let state_dir = flag_value(&args, "--state-dir")
                .map(PathBuf::from)
                .unwrap_or_else(default_state_dir);

            match ServerConfig::load(&config_path) {
                Ok(config) => {
                    let (tx, rx) = oneshot::channel();
                    tokio::spawn(async move {
                        wait_for_shutdown_signal().await;
                        let _ = tx.send(());
                    });
                    run_server(
                        RunOptions {
                            config,
                            state_dir,
                            socket_path,
                            skip_root_check: false,
                        },
                        rx,
                    )
                    .await
                }
                Err(e) => Err(e),
            }
        }
        "pair" => match send_control(&socket_path, ControlRequest::Pair).await {
            Ok(ControlResponse::Pair {
                code,
                pairing_url,
                expires_at,
            }) => {
                if let Ok(qr) = render_unicode_qr(&pairing_url) {
                    println!("{qr}");
                }
                println!("Codigo: {code}");
                println!("Link:   {pairing_url}");
                println!("Expira: {}", expires_at.to_rfc3339());
                Ok(())
            }
            Ok(ControlResponse::Error { message }) => Err(message),
            Ok(other) => Err(format!("Resposta inesperada: {other:?}")),
            Err(e) => Err(e),
        },
        "devices" => match send_control(&socket_path, ControlRequest::Devices).await {
            Ok(ControlResponse::Devices { devices, connected }) => {
                if devices.is_empty() {
                    println!("Nenhum dispositivo pareado.");
                } else {
                    for d in devices {
                        let online = if connected.contains(&d.device_id) {
                            "online"
                        } else {
                            "offline"
                        };
                        println!(
                            "{}  [{}]  {}  (pareado em {})",
                            d.device_id,
                            online,
                            d.name,
                            d.paired_at.to_rfc3339()
                        );
                    }
                }
                Ok(())
            }
            Ok(ControlResponse::Error { message }) => Err(message),
            Ok(other) => Err(format!("Resposta inesperada: {other:?}")),
            Err(e) => Err(e),
        },
        "revoke" => {
            let Some(device_id) = args.get(1).filter(|s| !s.starts_with('-')).cloned() else {
                eprintln!("Uso: orbit-server revoke <device_id>");
                std::process::exit(2);
            };
            match send_control(&socket_path, ControlRequest::Revoke { device_id }).await {
                Ok(ControlResponse::Ok { message }) => {
                    println!("{message}");
                    Ok(())
                }
                Ok(ControlResponse::Error { message }) => Err(message),
                Ok(other) => Err(format!("Resposta inesperada: {other:?}")),
                Err(e) => Err(e),
            }
        }
        "status" => match parse_status_args(&args[1..]) {
            Err(e) => Err(e),
            Ok(status_args) => {
                let socket = status_args.socket_path.as_deref().unwrap_or(&socket_path);
                match send_control(socket, ControlRequest::Status).await {
                    Ok(resp @ ControlResponse::Status { .. }) if status_args.json => {
                        match StatusReport::from_response(&resp) {
                            Some(report) => match report.to_json() {
                                Ok(json) => {
                                    println!("{json}");
                                    Ok(())
                                }
                                Err(e) => Err(e),
                            },
                            None => Err("Resposta inesperada do servidor.".to_string()),
                        }
                    }
                    Ok(ControlResponse::Status {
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
                    }) => {
                        println!("Servidor:     {server_name}");
                        println!(
                            "Relay:        {relay_url} ({})",
                            if connected_to_relay {
                                "conectado"
                            } else {
                                "reconectando"
                            }
                        );
                        println!("ID:           {desktop_id}");
                        println!("Workspaces:   {workspaces}");
                        println!("Sessoes:      {sessions}");
                        println!("Conectados:   {connected_devices}");
                        let paused = match queue_pause.as_deref() {
                            None => "",
                            Some("restored") => ", pausada desde o reinicio",
                            Some("interrupted") => {
                                ", pausada: um agente parou no meio de um pedido"
                            }
                            Some(_) => ", pausada",
                        };
                        println!("Fila:         {queue_waiting} esperando{paused}");
                        println!("Uptime:       {uptime_secs}s");
                        Ok(())
                    }
                    Ok(ControlResponse::Error { message }) => {
                        if status_args.json {
                            println!("{}", status_error_json(&message));
                        }
                        Err(message)
                    }
                    Ok(other) => {
                        // No modo JSON nao despejar a resposta: uma resposta
                        // inesperada poderia carregar codigo de pareamento.
                        let message = if status_args.json {
                            "Resposta inesperada do servidor.".to_string()
                        } else {
                            format!("Resposta inesperada: {other:?}")
                        };
                        if status_args.json {
                            println!("{}", status_error_json(&message));
                        }
                        Err(message)
                    }
                    Err(e) => {
                        if status_args.json {
                            println!("{}", status_error_json(&e));
                        }
                        Err(e)
                    }
                }
            }
        },
        "check-config" => {
            // Valida o config.toml sem iniciar o servidor: nao abre socket,
            // nao conecta no relay e nao cria diretorio nenhum. Exit codes:
            // 0 valido (avisos nao reprovam), 1 invalido, 2 erro de uso.
            let check_args = match parse_check_config_args(&args[1..]) {
                Ok(parsed) => parsed,
                Err(e) => {
                    eprintln!("orbit-server: {e}");
                    std::process::exit(2);
                }
            };
            let config_path = check_args.config_path.unwrap_or_else(default_config_path);
            match check_config(&config_path) {
                Ok(report) => {
                    println!("Configuracao valida: {}", report.config_path.display());
                    println!("Servidor:     {}", report.server_name);
                    // Sanitizada: um token embutido por engano na relay_url
                    // nao pode aparecer na saida.
                    println!("Relay:        {}", sanitize_relay_url(&report.relay_url));
                    println!("allowed_roots ({}):", report.allowed_roots.len());
                    for root in &report.allowed_roots {
                        println!("  ok {}", root.display());
                    }
                    println!(
                        "Workspaces:   {}    Vaults: {}",
                        report.workspaces, report.vaults
                    );
                    for warning in &report.warnings {
                        eprintln!("aviso: {warning}");
                    }
                    Ok(())
                }
                Err(problems) => {
                    eprintln!(
                        "Configuracao invalida: {} ({} problema(s))",
                        config_path.display(),
                        problems.len()
                    );
                    for problem in &problems {
                        eprintln!("erro: {problem}");
                    }
                    std::process::exit(1);
                }
            }
        }
        "log" => {
            let lines = log_lines(&args);
            match send_control(&socket_path, ControlRequest::Log { lines }).await {
                Ok(ControlResponse::Log { lines }) => {
                    for line in lines {
                        println!("{line}");
                    }
                    Ok(())
                }
                Ok(ControlResponse::Error { message }) => Err(message),
                Ok(other) => Err(format!("Resposta inesperada: {other:?}")),
                Err(e) => Err(e),
            }
        }
        other => Err(unknown_command_error(other)),
    };

    if let Err(err) = result {
        eprintln!("orbit-server: {err}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|s| s.to_string()).collect()
    }

    fn default_socket() -> PathBuf {
        PathBuf::from("/padrao/orbit-server.sock")
    }

    #[test]
    fn socket_flag_with_value_wins_over_default() {
        let args = args(&["status", "--socket", "/tmp/custom.sock"]);
        assert_eq!(
            resolve_socket_path(&args, default_socket),
            PathBuf::from("/tmp/custom.sock")
        );
    }

    #[test]
    fn socket_absent_falls_back_to_default() {
        let args = args(&["status"]);
        assert_eq!(
            resolve_socket_path(&args, default_socket),
            PathBuf::from("/padrao/orbit-server.sock")
        );
    }

    #[test]
    fn socket_without_value_falls_back_to_default() {
        // `--socket` como ultimo argumento: nao ha valor depois dele.
        let args = args(&["status", "--socket"]);
        assert_eq!(
            resolve_socket_path(&args, default_socket),
            PathBuf::from("/padrao/orbit-server.sock")
        );
    }

    #[test]
    fn socket_equals_form_is_not_recognized() {
        // Comportamento atual (sem correcao): `--socket=PATH` nao casa com
        // a flag `--socket`, entao cai no padrao.
        let args = args(&["status", "--socket=/tmp/custom.sock"]);
        assert_eq!(
            resolve_socket_path(&args, default_socket),
            PathBuf::from("/padrao/orbit-server.sock")
        );
    }

    #[test]
    fn socket_value_can_be_another_flag() {
        // Comportamento atual (sem correcao): o token seguinte e o valor,
        // mesmo sendo outra flag.
        let args = args(&["log", "--socket", "--lines", "10"]);
        assert_eq!(
            resolve_socket_path(&args, default_socket),
            PathBuf::from("--lines")
        );
    }

    #[test]
    fn duplicated_socket_flag_first_occurrence_wins() {
        let args = args(&[
            "status",
            "--socket",
            "/tmp/primeiro.sock",
            "--socket",
            "/tmp/segundo.sock",
        ]);
        assert_eq!(
            resolve_socket_path(&args, default_socket),
            PathBuf::from("/tmp/primeiro.sock")
        );
    }

    #[test]
    fn lines_valid_value_is_used() {
        let args = args(&["log", "--lines", "10"]);
        assert_eq!(log_lines(&args), 10);
    }

    #[test]
    fn lines_absent_defaults_to_50() {
        let args = args(&["log"]);
        assert_eq!(log_lines(&args), 50);
    }

    #[test]
    fn lines_without_value_defaults_to_50() {
        let args = args(&["log", "--lines"]);
        assert_eq!(log_lines(&args), 50);
    }

    #[test]
    fn lines_invalid_value_defaults_to_50() {
        // Comportamento atual (sem correcao): valor nao numerico (ou
        // negativo) nao avisa erro, so cai em 50.
        assert_eq!(log_lines(&args(&["log", "--lines", "abc"])), 50);
        assert_eq!(log_lines(&args(&["log", "--lines", "-5"])), 50);
    }

    #[test]
    fn unknown_command_error_names_the_command() {
        assert_eq!(
            unknown_command_error("restart"),
            "Comando desconhecido: restart. Use `orbit-server --help`."
        );
    }

    #[test]
    fn flag_before_command_is_treated_as_unknown_command() {
        // O comando e sempre o primeiro argumento: flag antes dele vira o
        // "comando" e cai no erro de desconhecido.
        let args = args(&["--socket", "/tmp/custom.sock", "status"]);
        let cmd = args.first().map(String::as_str).unwrap();
        assert_eq!(
            unknown_command_error(cmd),
            "Comando desconhecido: --socket. Use `orbit-server --help`."
        );
    }
}
