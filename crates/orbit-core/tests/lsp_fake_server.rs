//! Testes do cliente LSP contra o servidor falso `examples/fake_lsp.rs`.
//! O exemplo e compilado pelo proprio `cargo test` (nao depende de rust-analyzer real).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use orbit_core::lsp::{
    LspDiagnostic, LspLanguage, LspManager, LspServerCommand, LspServerRegistry, LspSeverity,
};

/// Compila (se preciso) e localiza `examples/fake_lsp.rs` pela saida JSON do cargo, que
/// funciona com qualquer layout de diretorio de build.
fn fake_server_bin() -> PathBuf {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let exe = std::env::current_exe().unwrap();
        let release = exe
            .components()
            .any(|c| c.as_os_str().to_str() == Some("release"));
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let mut cmd = Command::new(cargo);
        cmd.args([
            "build",
            "--quiet",
            "-p",
            "orbit-core",
            "--example",
            "fake_lsp",
            "--message-format=json",
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .stderr(Stdio::inherit());
        if release {
            cmd.arg("--release");
        }
        let output = cmd
            .output()
            .expect("falha ao rodar cargo build do servidor falso");
        assert!(
            output.status.success(),
            "cargo build --example fake_lsp falhou"
        );
        let bin = String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .filter(|msg| msg["target"]["name"] == "fake_lsp")
            .find_map(|msg| msg["executable"].as_str().map(PathBuf::from))
            .expect("cargo nao informou o executavel do fake_lsp");
        assert!(bin.is_file(), "servidor falso ausente em {}", bin.display());
        bin
    })
    .clone()
}

struct Fixture {
    dir: PathBuf,
    log: PathBuf,
}

impl Fixture {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("orbit-lsp-{tag}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = dunce::canonicalize(&dir).unwrap();
        let log = dir.join("server.log");
        Self { dir, log }
    }

    fn manager(&self, extra: &[&str]) -> LspManager {
        let mut args = vec!["--log".to_string(), self.log.to_string_lossy().into_owned()];
        args.extend(extra.iter().map(|s| s.to_string()));
        let registry = LspServerRegistry::empty().with_override(
            LspLanguage::Rust,
            LspServerCommand {
                program: fake_server_bin(),
                args,
            },
        );
        LspManager::with_registry(&self.dir, registry)
    }

    fn file(&self, name: &str, text: &str) -> PathBuf {
        let path = self.dir.join(name);
        std::fs::write(&path, text).unwrap();
        path
    }

    fn log_lines(&self) -> Vec<String> {
        std::fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn count(&self, method: &str) -> usize {
        self.log_lines().iter().filter(|l| *l == method).count()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn wait_for<F: FnMut() -> bool>(timeout: Duration, mut cond: F) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if cond() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    cond()
}

fn wait_diags<F: Fn(&[LspDiagnostic]) -> bool>(
    manager: &LspManager,
    path: &Path,
    cond: F,
) -> Vec<LspDiagnostic> {
    let mut last = Vec::new();
    wait_for(Duration::from_secs(10), || {
        last = manager.diagnostics(path);
        cond(&last)
    });
    last
}

#[cfg(target_os = "linux")]
fn process_alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

#[test]
fn handshake_then_did_open_stores_diagnostics() {
    let fx = Fixture::new("open");
    let mut manager = fx.manager(&[]);
    let file = fx.file("main.rs", "fn main() {\n    erro aqui\n}\n// aviso\n");

    assert!(manager.open_document(&file, &std::fs::read_to_string(&file).unwrap()));
    assert_eq!(manager.running_servers(), vec![LspLanguage::Rust]);

    let diags = wait_diags(&manager, &file, |d| d.len() == 2);
    assert_eq!(diags.len(), 2, "diagnosticos: {diags:?}");
    assert_eq!(diags[0].severity, LspSeverity::Error);
    assert_eq!((diags[0].line, diags[0].column), (1, 4));
    assert_eq!(diags[0].message, "erro v1 changes=0");
    assert_eq!(diags[0].source.as_deref(), Some("fake"));
    assert_eq!(diags[1].severity, LspSeverity::Warning);
    assert_eq!((diags[1].line, diags[1].column), (3, 3));

    // Handshake na ordem certa e pedido do servidor respondido.
    assert!(wait_for(Duration::from_secs(5), || fx
        .count("config-reply")
        == 1));
    let log = fx.log_lines();
    let pos = |m: &str| log.iter().position(|l| l == m).unwrap();
    assert!(pos("initialize") < pos("initialized"));
    assert!(pos("initialized") < pos("textDocument/didOpen"));
    let root = log.iter().find(|l| l.starts_with("root ")).unwrap();
    assert!(root.starts_with("root file://"), "{root}");
    assert!(!diags
        .iter()
        .any(|d| d.message.contains("antes de initialized")));
}

#[test]
fn rapid_changes_are_debounced_into_one_did_change() {
    let fx = Fixture::new("debounce");
    let mut manager = fx.manager(&[]);
    manager.set_debounce(Duration::from_millis(200));
    let file = fx.file("lib.rs", "// ok\n");
    assert!(manager.open_document(&file, "// ok\n"));
    assert!(wait_for(Duration::from_secs(10), || fx
        .count("textDocument/didOpen")
        == 1));
    assert!(manager.diagnostics(&file).is_empty());

    let start = Instant::now();
    for i in 0..5 {
        manager.change_document(&file, &format!("// edit {i}\n\n  erro final\n"));
        std::thread::sleep(Duration::from_millis(20));
    }
    // Ainda dentro da janela de debounce: nada enviado.
    if start.elapsed() < Duration::from_millis(180) {
        assert_eq!(fx.count("textDocument/didChange"), 0);
    }

    let diags = wait_diags(&manager, &file, |d| !d.is_empty());
    assert_eq!(diags.len(), 1, "{diags:?}");
    assert_eq!(diags[0].message, "erro v2 changes=1");
    assert_eq!((diags[0].line, diags[0].column), (2, 2));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(fx.count("textDocument/didChange"), 1);

    // Nova rodada gera exatamente mais um didChange e versao 3; texto limpo zera diagnosticos.
    manager.change_document(&file, "// limpo\n");
    assert!(wait_for(Duration::from_secs(10), || manager
        .diagnostics(&file)
        .is_empty()));
    assert_eq!(fx.count("textDocument/didChange"), 2);
}

#[test]
fn one_process_is_reused_across_files_and_close_clears() {
    let fx = Fixture::new("reuse");
    let mut manager = fx.manager(&[]);
    let a = fx.file("a.rs", "erro a\n");
    let b = fx.file("b.rs", "aviso b\n");
    assert!(manager.open_document(&a, "erro a\n"));
    let pid = manager.server_pid(LspLanguage::Rust).unwrap();
    assert!(manager.open_document(&b, "aviso b\n"));
    assert_eq!(manager.server_pid(LspLanguage::Rust), Some(pid));

    let da = wait_diags(&manager, &a, |d| d.len() == 1);
    let db = wait_diags(&manager, &b, |d| d.len() == 1);
    assert_eq!(fx.count("initialize"), 1);
    assert_eq!(fx.count("textDocument/didOpen"), 2);
    assert_eq!(da[0].severity, LspSeverity::Error);
    assert_eq!(db[0].severity, LspSeverity::Warning);

    manager.close_document(&a);
    assert!(!manager.is_open(&a));
    assert!(manager.diagnostics(&a).is_empty());
    assert!(wait_for(Duration::from_secs(5), || fx
        .count("textDocument/didClose")
        == 1));
    assert_eq!(manager.diagnostics(&b).len(), 1);

    // Reabrir um arquivo ja aberto vira didChange, nao didOpen duplicado.
    assert!(manager.open_document(&b, "aviso b2\n"));
    let db = wait_diags(&manager, &b, |d| {
        d.first().is_some_and(|x| x.message.contains("v2"))
    });
    assert_eq!(db[0].message, "aviso v2 changes=1");
    assert_eq!(fx.count("textDocument/didOpen"), 2);
    assert_eq!(fx.count("initialize"), 1);
}

#[test]
fn shutdown_sends_shutdown_and_exit_and_reaps_process() {
    let fx = Fixture::new("shutdown");
    let mut manager = fx.manager(&[]);
    let file = fx.file("main.rs", "erro\n");
    assert!(manager.open_document(&file, "erro\n"));
    wait_diags(&manager, &file, |d| !d.is_empty());
    let pid = manager.server_pid(LspLanguage::Rust).unwrap();

    manager.shutdown();
    assert!(manager.running_servers().is_empty());
    assert!(manager.diagnostics(&file).is_empty());
    let log = fx.log_lines();
    assert!(log.contains(&"shutdown".to_string()), "{log:?}");
    assert!(log.contains(&"exit".to_string()), "{log:?}");
    #[cfg(target_os = "linux")]
    assert!(!process_alive(pid), "processo {pid} ainda vivo");
    let _ = pid;
}

#[test]
fn stubborn_server_is_killed_on_drop() {
    let fx = Fixture::new("stubborn");
    let mut manager = fx.manager(&["--stubborn"]);
    let file = fx.file("main.rs", "erro\n");
    assert!(manager.open_document(&file, "erro\n"));
    wait_diags(&manager, &file, |d| !d.is_empty());
    let pid = manager.server_pid(LspLanguage::Rust).unwrap();

    let start = Instant::now();
    drop(manager);
    assert!(start.elapsed() < Duration::from_secs(5));
    #[cfg(target_os = "linux")]
    assert!(!process_alive(pid), "processo {pid} ainda vivo");
    let _ = pid;
}

#[test]
fn missing_binary_override_is_a_noop() {
    let fx = Fixture::new("missing");
    let registry = LspServerRegistry::empty().with_override(
        LspLanguage::Rust,
        LspServerCommand {
            program: fx.dir.join("nao-existe-lsp"),
            args: Vec::new(),
        },
    );
    let mut manager = LspManager::with_registry(&fx.dir, registry);
    let file = fx.file("main.rs", "erro\n");
    assert!(!manager.open_document(&file, "erro\n"));
    assert!(!manager.open_document(&file, "erro\n"), "nao tenta de novo");
    assert!(manager.running_servers().is_empty());
    assert!(manager.diagnostics(&file).is_empty());
}
