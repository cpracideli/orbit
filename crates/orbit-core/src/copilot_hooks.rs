//! Avisos do GitHub Copilot CLI ao Orbit: começou um pedido, abriu um diálogo, terminou.
//!
//! O Copilot não recebe hooks pela linha de comando, então cada aba ganha uma pasta de plugin
//! (`--plugin-dir`) só com eles, do tipo `http`, apontados para o ouvinte local do Orbit. Nada
//! muda na configuração da pessoa. Com os nomes de evento do Claude Code, o corpo também vem no
//! formato dele, e [`crate::agent_hooks::parse`] lê os dois.
//!
//! O hook `PermissionRequest` fica de fora de propósito: ele roda antes das regras e das
//! aprovações da sessão, e o Orbit mostraria um cartão para o que o Copilot libera sozinho. O
//! `Notification` só vem quando o diálogo aparece mesmo na tela.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Map, Value};
use uuid::Uuid;

use crate::agent_hooks::{self, HookCli, Version, TOKEN_ENV};
use crate::atomic_write_private;

/// Sem isto o Copilot recusa hooks `http` para o próprio computador.
pub const ALLOW_LOCALHOST_ENV: &str = "COPILOT_HOOK_ALLOW_LOCALHOST";

/// Primeira versão com `--session-id`, que o Orbit usa para abrir a aba; os hooks `http`
/// (1.0.35) e o formato do Claude (1.0.21) são anteriores.
pub const MIN_VERSION: Version = (1, 0, 51);

const COPILOT: HookCli = HookCli {
    min_version: MIN_VERSION,
    packages: &["@github/copilot"],
    native: None,
    cache_file: "copilot-version.json",
};

/// `ErrorOccurred` não entra: vem a cada nova tentativa, e com `recoverable: true` até no erro que
/// encerra o pedido (visto na 1.0.121). O silêncio depois dele já põe a aba em espera.
const EVENTS: [&str; 3] = ["UserPromptSubmit", "Notification", "Stop"];
/// Os outros tipos de `Notification` (comando ou agente em segundo plano) não mudam o estado.
const DIALOGS: &str = "permission_prompt|elicitation_dialog";
const TIMEOUT_SECS: u32 = 5;
/// Depois disto a pasta de uma aba que não abriu mais é apagada.
const KEEP: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// `true` quando o Copilot em `binary` aceita os hooks do Orbit.
pub fn supported(config_dir: &Path, binary: &Path) -> bool {
    agent_hooks::supports_hooks(&COPILOT, config_dir, binary)
}

/// Grava o plugin da aba e devolve os argumentos que o carregam. O código do ouvinte não vai
/// para o arquivo: o Copilot o lê de [`TOKEN_ENV`].
pub fn launch_args(config_dir: &Path, port: u16, tab: Uuid) -> io::Result<Vec<String>> {
    // O Copilot resolveria um caminho relativo a partir da pasta do projeto.
    let all = std::path::absolute(config_dir)?.join("copilot-hooks");
    forget_old(&all);
    let dir = all.join(tab.to_string());
    let manifest = json!({
        "name": "orbit-status",
        "version": env!("CARGO_PKG_VERSION"),
        "description": "Tells Orbit what this tab is doing",
    });
    atomic_write_private(&dir.join("plugin.json"), manifest.to_string().as_bytes())?;
    let hooks = hooks_file(port, tab).to_string();
    atomic_write_private(&dir.join("hooks.json"), hooks.as_bytes())?;
    Ok(vec![
        "--plugin-dir".to_string(),
        dir.to_string_lossy().into_owned(),
    ])
}

/// O que a aba precisa no ambiente.
pub fn launch_env(token: &str) -> Vec<(String, String)> {
    vec![
        (TOKEN_ENV.to_string(), token.to_string()),
        (ALLOW_LOCALHOST_ENV.to_string(), "1".to_string()),
    ]
}

fn hooks_file(port: u16, tab: Uuid) -> Value {
    let mut hooks = Map::new();
    for event in EVENTS {
        let mut hook = json!({
            "type": "http",
            "url": agent_hooks::hook_url(port, tab),
            "headers": { "Authorization": format!("Bearer ${TOKEN_ENV}") },
            "allowedEnvVars": [TOKEN_ENV],
            "timeoutSec": TIMEOUT_SECS,
        });
        if event == "Notification" {
            hook["matcher"] = DIALOGS.into();
        }
        hooks.insert(event.to_string(), json!([hook]));
    }
    json!({ "version": 1, "hooks": hooks })
}

fn forget_old(all: &Path) {
    let Ok(entries) = std::fs::read_dir(all) else {
        return;
    };
    let old = |dir: &PathBuf| {
        std::fs::metadata(dir.join("hooks.json"))
            .and_then(|m| m.modified())
            .is_ok_and(|at| at.elapsed().is_ok_and(|age| age > KEEP))
    };
    for dir in entries.flatten().map(|e| e.path()).filter(old) {
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_hooks::{conversation, parse, Signal};
    use crate::WaitReason;

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("orbit-copilot-hooks-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn each_tab_gets_its_plugin_without_the_token() {
        let config = temp_dir();
        let tab = Uuid::new_v4();
        let args = launch_args(&config, 4321, tab).unwrap();
        assert_eq!(args[0], "--plugin-dir");
        let dir = PathBuf::from(&args[1]);
        assert!(dir.is_absolute() && dir.ends_with(tab.to_string()));
        let read = |name: &str| -> Value {
            serde_json::from_slice(&std::fs::read(dir.join(name)).unwrap()).unwrap()
        };
        assert_eq!(read("plugin.json")["name"], "orbit-status");
        let hooks = read("hooks.json");
        assert_eq!(hooks["version"], 1);
        let all = hooks["hooks"].as_object().unwrap();
        assert_eq!(all.len(), EVENTS.len());
        assert!(!all.contains_key("PermissionRequest"));
        let stop = &all["Stop"][0];
        assert_eq!(stop["url"], format!("http://127.0.0.1:4321/hook/{tab}"));
        assert_eq!(stop["headers"]["Authorization"], "Bearer $ORBIT_HOOK_TOKEN");
        assert_eq!(stop["allowedEnvVars"], json!(["ORBIT_HOOK_TOKEN"]));
        assert!(stop.get("matcher").is_none());
        assert_eq!(all["Notification"][0]["matcher"], DIALOGS);

        // Abrir de novo troca a porta; as outras abas ficam.
        launch_args(&config, 5, Uuid::new_v4()).unwrap();
        launch_args(&config, 99, tab).unwrap();
        assert!(read("hooks.json").to_string().contains("127.0.0.1:99/"));
        assert_eq!(std::fs::read_dir(dir.parent().unwrap()).unwrap().count(), 2);
        let _ = std::fs::remove_dir_all(&config);
    }

    /// Corpos reais do Copilot CLI 1.0.121, encurtados.
    #[test]
    fn copilot_bodies_become_the_same_signals() {
        let id = "049bd96e-9d22-47fe-98a6-e9ce0276e07c";
        let prompt =
            json!({"hook_event_name": "UserPromptSubmit", "session_id": id, "prompt": "crie x"});
        assert_eq!(parse(&prompt), Some(Signal::Prompt("crie x".into())));
        assert_eq!(conversation(&prompt), Some(id));
        let stop = json!({"hook_event_name": "Stop", "session_id": id, "stop_reason": "end_turn"});
        assert_eq!(
            parse(&stop),
            Some(Signal::Finished {
                message: None,
                response: None
            })
        );

        let notice = |kind: &str| {
            json!({"sessionId": id, "hook_event_name": "Notification", "title": "Permission needed",
                   "message": "Run command: touch x.txt", "notification_type": kind})
        };
        let text = Some("Run command: touch x.txt".to_string());
        assert_eq!(conversation(&notice("permission_prompt")), Some(id));
        assert_eq!(
            parse(&notice("permission_prompt")),
            Some(Signal::Waiting(WaitReason::Permission, text.clone()))
        );
        assert_eq!(
            parse(&notice("elicitation_dialog")),
            Some(Signal::Waiting(WaitReason::Question, text))
        );
        assert_eq!(parse(&notice("shell_completed")), None);
    }

    #[test]
    fn the_npm_package_tells_the_version() {
        let dir = temp_dir();
        let package = dir.join("node_modules").join("@github").join("copilot");
        std::fs::create_dir_all(&package).unwrap();
        let loader = package.join("npm-loader.js");
        std::fs::write(&loader, "x").unwrap();
        for (version, ok) in [("1.0.50", false), ("1.0.121", true)] {
            let json = json!({"name": "@github/copilot", "version": version});
            std::fs::write(package.join("package.json"), json.to_string()).unwrap();
            assert_eq!(supported(&dir, &loader), ok);
            // No Windows, o `.cmd` fica ao lado de `node_modules`.
            std::fs::write(dir.join("copilot.cmd"), "x").unwrap();
            assert_eq!(supported(&dir, &dir.join("copilot.cmd")), ok);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn another_installation_is_asked_for_the_version() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir();
        let binary = dir.join("copilot");
        let script =
            "#!/bin/sh\necho 'GitHub Copilot CLI 1.0.121.'\necho \"Run 'copilot update'\"\n";
        std::fs::write(&binary, script).unwrap();
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(supported(&dir, &binary));
        assert!(dir.join(COPILOT.cache_file).is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
