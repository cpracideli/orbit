//! CLI: `orbit-server --help`, `orbit-server help [comando]` e
//! `orbit-server <comando> --help` imprimem ajuda no stdout e saem com
//! codigo 0 sem executar o comando (sem socket, sem subir servidor);
//! comando desconhecido e erro de uso (codigo 2, no stderr).

use std::process::{Command, Output};

fn run_cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_orbit-server"))
        .args(args)
        .output()
        .expect("executar orbit-server")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

const COMMANDS: &[&str] = &[
    "run",
    "pair",
    "devices",
    "revoke",
    "status",
    "check-config",
    "log",
];

#[test]
fn general_help_exits_zero_and_lists_every_command() {
    for args in [&["--help"][..], &["-h"][..], &["help"][..]] {
        let output = run_cli(args);
        assert!(output.status.success(), "{args:?}: {}", stderr(&output));
        let text = stdout(&output);
        for cmd in COMMANDS {
            assert!(
                text.contains(&format!("orbit-server {cmd}")),
                "{args:?}: {text}"
            );
        }
        assert!(
            text.contains("orbit-server help [comando]"),
            "{args:?}: {text}"
        );
    }
}

#[test]
fn every_command_help_exits_zero_without_executing() {
    // Sem servidor rodando: se `status`/`pair`/`log --help` tentassem o
    // socket (ou `run --help` subisse o servidor), nao sairia com 0.
    for cmd in COMMANDS {
        for args in [vec![*cmd, "--help"], vec![*cmd, "-h"], vec!["help", *cmd]] {
            let output = run_cli(&args);
            assert!(output.status.success(), "{args:?}: {}", stderr(&output));
            let text = stdout(&output);
            assert!(
                text.contains(&format!("orbit-server {cmd}")),
                "{args:?}: {text}"
            );
            assert!(text.contains("USO:"), "{args:?}: {text}");
        }
    }
}

#[test]
fn command_help_shows_the_command_options() {
    let expected = [
        ("run", "--state-dir PATH"),
        ("pair", "--socket PATH"),
        ("devices", "--socket PATH"),
        ("revoke", "<device_id>"),
        ("status", "--json"),
        ("check-config", "--config PATH"),
        ("log", "--follow"),
    ];
    for (cmd, needle) in expected {
        let text = stdout(&run_cli(&[cmd, "--help"]));
        assert!(text.contains(needle), "{cmd}: {text}");
    }
}

#[test]
fn unknown_command_is_usage_error() {
    for args in [
        &["restart"][..],
        &["restart", "--help"][..],
        &["help", "restart"][..],
    ] {
        let output = run_cli(args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        let err = stderr(&output);
        assert!(
            err.contains("Comando desconhecido: restart"),
            "{args:?}: {err}"
        );
        assert!(err.contains("orbit-server --help"), "{args:?}: {err}");
    }
}

#[test]
fn status_unknown_argument_is_usage_error() {
    // Consistente com check-config/log: argumento desconhecido sai 2.
    let output = run_cli(&["status", "--jsn"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("Uso: orbit-server status"));
}
