//! CLI do `orbit-server` (argumentos lidos com `std::env::args`, sem `clap`).
//!
//! Subcomandos:
//! - `orbit-server run [--config PATH] [--state-dir PATH] [--socket PATH]`
//! - `orbit-server pair [--socket PATH]`
//! - `orbit-server devices [--socket PATH]`
//! - `orbit-server revoke <device_id> [--socket PATH]`
//! - `orbit-server status [--json] [--socket PATH]`
//! - `orbit-server check-config [--config PATH]`
//! - `orbit-server log [--lines N] [--follow] [--socket PATH]`

use std::path::PathBuf;

use orbit_server::config::{
    check_config, default_config_path, default_socket_path, default_state_dir,
    parse_check_config_args, ServerConfig,
};
use orbit_server::control::{
    follow_log, parse_log_args, parse_status_args, render_unicode_qr, sanitize_relay_url,
    send_control, status_error_json, ControlRequest, ControlResponse, StatusReport,
};
use orbit_server::server::{run_server, wait_for_shutdown_signal, RunOptions};
use tokio::sync::oneshot;
use tracing_subscriber::EnvFilter;

/// Comandos aceitos, na ordem do help geral.
const COMMANDS: &[&str] = &[
    "run",
    "pair",
    "devices",
    "revoke",
    "status",
    "check-config",
    "log",
];

fn general_help() -> String {
    format!(
        "orbit-server {} — servidor Linux sem janela do Orbit

USO:
  orbit-server run [--config PATH] [--state-dir PATH] [--socket PATH]
  orbit-server pair [--socket PATH]
  orbit-server devices [--socket PATH]
  orbit-server revoke <device_id> [--socket PATH]
  orbit-server status [--json] [--socket PATH]
  orbit-server check-config [--config PATH]
  orbit-server log [--lines N] [--follow] [--socket PATH]
  orbit-server --version | --help
  orbit-server help [comando]

  `orbit-server <comando> --help` (ou `-h`) mostra o uso e as opcoes de
  um comando sem executa-lo.

VARIAVEIS:
  ORBIT_SERVER_CONFIG     Caminho do config.toml (padrao: ~/.config/orbit-server/config.toml)
  STATE_DIRECTORY         Diretorio de estado (padrao: ~/.local/state/orbit-server)
  RUNTIME_DIRECTORY       Diretorio do socket local orbit-server.sock (0600)",
        env!("CARGO_PKG_VERSION")
    )
}

/// Help de um comando: uso, o que faz e as opcoes. `None` para comando
/// desconhecido (quem chama transforma em erro de uso).
fn command_help(cmd: &str) -> Option<&'static str> {
    Some(match cmd {
        "run" => {
            "orbit-server run — inicia o servidor (fica rodando ate Ctrl-C/SIGTERM)

USO:
  orbit-server run [--config PATH] [--state-dir PATH] [--socket PATH]

OPCOES:
  --config PATH     config.toml (padrao: $ORBIT_SERVER_CONFIG ou
                    ~/.config/orbit-server/config.toml)
  --state-dir PATH  Diretorio de estado (padrao: $STATE_DIRECTORY ou
                    ~/.local/state/orbit-server)
  --socket PATH     Socket local de controle (padrao: $RUNTIME_DIRECTORY/
                    orbit-server.sock, 0600)
  -h, --help        Mostra esta ajuda e sai (codigo 0)"
        }
        "pair" => {
            "orbit-server pair — gera codigo e link de pareamento de um aparelho

USO:
  orbit-server pair [--socket PATH]

OPCOES:
  --socket PATH  Socket local do servidor rodando (padrao:
                 $RUNTIME_DIRECTORY/orbit-server.sock)
  -h, --help     Mostra esta ajuda e sai (codigo 0)"
        }
        "devices" => {
            "orbit-server devices — lista os aparelhos pareados (online/offline)

USO:
  orbit-server devices [--socket PATH]

OPCOES:
  --socket PATH  Socket local do servidor rodando (padrao:
                 $RUNTIME_DIRECTORY/orbit-server.sock)
  -h, --help     Mostra esta ajuda e sai (codigo 0)"
        }
        "revoke" => {
            "orbit-server revoke — revoga um aparelho pareado na hora

USO:
  orbit-server revoke <device_id> [--socket PATH]

ARGUMENTOS:
  <device_id>    Id mostrado por `orbit-server devices`

OPCOES:
  --socket PATH  Socket local do servidor rodando (padrao:
                 $RUNTIME_DIRECTORY/orbit-server.sock)
  -h, --help     Mostra esta ajuda e sai (codigo 0)"
        }
        "status" => {
            "orbit-server status — estado do servidor rodando

USO:
  orbit-server status [--json] [--socket PATH]

OPCOES:
  --json         Um objeto JSON (schema_version 1) em vez de texto, sem
                 segredos; em erro, {\"schema_version\": 1, \"error\": ...}
                 no stdout e codigo de saida diferente de zero
  --socket PATH  Socket local do servidor rodando (padrao:
                 $RUNTIME_DIRECTORY/orbit-server.sock)
  -h, --help     Mostra esta ajuda e sai (codigo 0)"
        }
        "check-config" => {
            "orbit-server check-config — valida o config.toml sem iniciar o servidor

USO:
  orbit-server check-config [--config PATH]

OPCOES:
  --config PATH  config.toml a validar (padrao: $ORBIT_SERVER_CONFIG ou
                 ~/.config/orbit-server/config.toml)
  -h, --help     Mostra esta ajuda e sai (codigo 0)

SAIDA: 0 valido (avisos nao reprovam), 1 invalido, 2 erro de uso.
Nao abre socket, nao conecta no relay e nao cria diretorio nenhum."
        }
        "log" => {
            "orbit-server log — ultimas linhas do log de acessos (access.log)

USO:
  orbit-server log [--lines N] [--follow] [--socket PATH]

OPCOES:
  --lines N      Linhas iniciais (padrao: 50, maximo: 500; 0 = nenhuma)
  --follow, -f   Depois das linhas iniciais, segue imprimindo as novas
                 (Ctrl-C sai limpo, codigo 0)
  --socket PATH  Socket local do servidor rodando (padrao:
                 $RUNTIME_DIRECTORY/orbit-server.sock)
  -h, --help     Mostra esta ajuda e sai (codigo 0)"
        }
        _ => return None,
    })
}

fn unknown_command_error(cmd: &str) -> String {
    format!(
        "Comando desconhecido: {cmd}. Uso: orbit-server <comando> [--help] \
         (comandos: {}). Veja `orbit-server --help`.",
        COMMANDS.join(", ")
    )
}

/// Resolve um pedido de ajuda antes de executar qualquer comando:
/// `None` = nao e ajuda (segue o fluxo normal); `Some(Ok(texto))` =
/// imprimir no stdout e sair com codigo 0; `Some(Err(erro))` = erro de
/// uso (stderr, codigo 2). Formas aceitas: `--help`/`-h`/`help` sozinhos
/// (geral), `help <comando>` e `<comando> --help`/`-h` em qualquer
/// posicao depois do comando — assim `run --help` nao sobe o servidor e
/// `status --help` nao tenta conectar no socket.
fn resolve_help(args: &[String]) -> Option<Result<String, String>> {
    let first = args.first().map(String::as_str)?;
    match first {
        "-h" | "--help" | "help" => Some(match args.get(1).map(String::as_str) {
            None => Ok(general_help()),
            // `help --help`, `--help -h`: continua sendo a ajuda geral.
            Some("-h" | "--help" | "help") if args.len() == 2 => Ok(general_help()),
            Some(cmd) if args.len() == 2 => match command_help(cmd) {
                Some(help) => Ok(help.to_string()),
                None => Err(unknown_command_error(cmd)),
            },
            Some(_) => Err(format!(
                "Uso: orbit-server {first} [comando]. Veja `orbit-server --help`."
            )),
        }),
        cmd if COMMANDS.contains(&cmd) => args[1..]
            .iter()
            .any(|a| matches!(a.as_str(), "-h" | "--help"))
            .then(|| Ok(command_help(cmd).expect("comando conhecido").to_string())),
        _ => None,
    }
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

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first().map(String::as_str) else {
        println!("{}", general_help());
        std::process::exit(1);
    };

    // Ajuda antes de tudo: nao executa o comando nem toca no socket.
    // Pedido valido sai com codigo 0; `help <desconhecido>` e erro de
    // uso (codigo 2), como argumento desconhecido de check-config/log.
    if let Some(help) = resolve_help(&args) {
        match help {
            Ok(text) => {
                println!("{text}");
                return;
            }
            Err(e) => {
                eprintln!("orbit-server: {e}");
                std::process::exit(2);
            }
        }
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
            // Erro de uso sai com codigo 2, como no check-config/log.
            Err(e) => {
                eprintln!("orbit-server: {e}");
                std::process::exit(2);
            }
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
            // Erro de uso sai com codigo 2, como no check-config.
            let log_args = match parse_log_args(&args[1..]) {
                Ok(parsed) => parsed,
                Err(e) => {
                    eprintln!("orbit-server: {e}");
                    std::process::exit(2);
                }
            };
            let socket = log_args.socket_path.as_deref().unwrap_or(&socket_path);
            if log_args.follow {
                // Ctrl-C sai limpo (codigo 0) dentro do follow_log.
                follow_log(socket, log_args.lines).await
            } else {
                match send_control(
                    socket,
                    ControlRequest::Log {
                        lines: log_args.lines,
                        follow: false,
                    },
                )
                .await
                {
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
        }
        other => {
            eprintln!("orbit-server: {}", unknown_command_error(other));
            std::process::exit(2);
        }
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
        let args = args(&["status", "--socket", "--json"]);
        assert_eq!(
            resolve_socket_path(&args, default_socket),
            PathBuf::from("--json")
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
    fn unknown_command_error_names_the_command() {
        assert_eq!(
            unknown_command_error("restart"),
            "Comando desconhecido: restart. Uso: orbit-server <comando> [--help] \
             (comandos: run, pair, devices, revoke, status, check-config, log). \
             Veja `orbit-server --help`."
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
            "Comando desconhecido: --socket. Uso: orbit-server <comando> [--help] \
             (comandos: run, pair, devices, revoke, status, check-config, log). \
             Veja `orbit-server --help`."
        );
    }
    #[test]
    fn general_help_lists_every_command_and_per_command_help() {
        let help = general_help();
        for cmd in COMMANDS {
            assert!(
                help.contains(&format!("orbit-server {cmd}")),
                "{cmd}: {help}"
            );
        }
        assert!(help.contains("orbit-server help [comando]"));
        assert!(help.contains("<comando> --help"));
    }

    #[test]
    fn every_command_has_help_with_its_usage_and_options() {
        // (comando, trecho esperado alem da linha de uso)
        let expected = [
            ("run", "--state-dir PATH"),
            ("pair", "--socket PATH"),
            ("devices", "--socket PATH"),
            ("revoke", "<device_id>"),
            ("status", "--json"),
            ("check-config", "--config PATH"),
            ("log", "--follow"),
        ];
        assert_eq!(expected.len(), COMMANDS.len());
        for (cmd, needle) in expected {
            let help = command_help(cmd).unwrap_or_else(|| panic!("sem help: {cmd}"));
            assert!(
                help.contains(&format!("orbit-server {cmd}")),
                "{cmd}: {help}"
            );
            assert!(help.contains("USO:"), "{cmd}: {help}");
            assert!(help.contains(needle), "{cmd}: {help}");
            assert!(help.contains("-h, --help"), "{cmd}: {help}");
        }
        assert!(command_help("restart").is_none());
    }

    #[test]
    fn command_help_flag_resolves_for_every_command() {
        for cmd in COMMANDS {
            for flag in ["--help", "-h"] {
                let resolved = resolve_help(&args(&[cmd, flag]))
                    .unwrap_or_else(|| panic!("{cmd} {flag} nao resolveu"))
                    .unwrap_or_else(|e| panic!("{cmd} {flag}: {e}"));
                assert_eq!(resolved, command_help(cmd).unwrap(), "{cmd} {flag}");
            }
            // `help <comando>` e a mesma ajuda.
            let via_help = resolve_help(&args(&["help", cmd])).unwrap().unwrap();
            assert_eq!(via_help, command_help(cmd).unwrap(), "help {cmd}");
        }
    }

    #[test]
    fn help_flag_wins_over_other_arguments() {
        // Nao executa: `run --help` nao sobe servidor, `status --json
        // --help` nao conecta no socket, `revoke --help` nao pede id.
        for parts in [
            &["run", "--config", "/tmp/c.toml", "--help"][..],
            &["status", "--json", "--help"][..],
            &["check-config", "--help"][..],
            &["log", "--follow", "-h"][..],
            &["revoke", "--help"][..],
        ] {
            let resolved = resolve_help(&args(parts)).unwrap().unwrap();
            assert!(resolved.contains("USO:"), "{parts:?}: {resolved}");
        }
    }

    #[test]
    fn general_help_forms_resolve() {
        for parts in [
            &["--help"][..],
            &["-h"][..],
            &["help"][..],
            &["help", "--help"][..],
            &["help", "-h"][..],
            &["--help", "-h"][..],
        ] {
            assert_eq!(
                resolve_help(&args(parts)).unwrap().unwrap(),
                general_help(),
                "{parts:?}"
            );
        }
    }

    #[test]
    fn help_for_unknown_command_is_usage_error() {
        for parts in [&["help", "restart"][..], &["--help", "restart"][..]] {
            let err = resolve_help(&args(parts)).unwrap().unwrap_err();
            assert_eq!(err, unknown_command_error("restart"), "{parts:?}");
        }
        // Argumento a mais tambem e erro de uso, nao ajuda geral.
        assert!(resolve_help(&args(&["help", "status", "extra"]))
            .unwrap()
            .is_err());
    }

    #[test]
    fn non_help_invocations_are_not_resolved_as_help() {
        for parts in [
            &["run"][..],
            &["status", "--json"][..],
            &["log", "--lines", "10"][..],
            &["restart"][..],
            &["restart", "--help"][..],
            &["--version"][..],
        ] {
            assert!(resolve_help(&args(parts)).is_none(), "{parts:?}");
        }
    }
}
