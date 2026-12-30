//! Semantic context against the fake language server `examples/fake_lsp.rs`.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use orbit_core::context_guard::ContextHealth;
use orbit_core::lsp::{LspLanguage, LspManager, LspServerCommand, LspServerRegistry};
use orbit_core::semantic_context::{Request, SemanticEngine, PREPARE_DEADLINE};

fn fake_server_bin() -> PathBuf {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let output = Command::new(cargo)
            .args(["build", "--quiet", "-p", "orbit-core", "--example"])
            .args(["fake_lsp", "--message-format=json"])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .stderr(Stdio::inherit())
            .output()
            .expect("cargo build of the fake server");
        assert!(output.status.success());
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .filter(|msg| msg["target"]["name"] == "fake_lsp")
            .find_map(|msg| msg["executable"].as_str().map(PathBuf::from))
            .expect("path of fake_lsp")
    })
    .clone()
}

/// A repository with a running server and the engine that knows it.
struct Lab {
    dir: PathBuf,
    manager: LspManager,
    engine: SemanticEngine,
}

const MAIN: &str = "mod store;\nfn main() {}\n";

fn store() -> String {
    let filler = "    // a line of the body, long enough to matter\n".repeat(120);
    format!(
        "pub struct Store;\npub fn load_all(from: Store) -> u32 {{\n{filler}    1\n}}\n\
         fn erro_here() {{\n    load_all(Store); // aviso\n}}\n"
    )
}

impl Lab {
    fn new(server_args: &[&str]) -> Self {
        let base = std::env::temp_dir().join(format!("orbit-semlsp-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(base.join("repo/src")).unwrap();
        let dir = dunce::canonicalize(base.join("repo")).unwrap();
        std::fs::write(dir.join("src/main.rs"), MAIN).unwrap();
        std::fs::write(dir.join("src/store.rs"), store()).unwrap();
        for args in [
            &["init", "-q"][..],
            &["config", "user.name", "t"][..],
            &["config", "user.email", "t@t"][..],
            &["config", "commit.gpgsign", "false"][..],
            &["add", "."][..],
            &["commit", "-qm", "c"][..],
        ] {
            git(&dir, args);
        }
        let log = dir.parent().unwrap().join("server.log");
        let mut args = vec!["--log".to_string(), log.display().to_string()];
        args.extend(server_args.iter().map(|a| a.to_string()));
        let command = LspServerCommand {
            program: fake_server_bin(),
            args,
        };
        let registry = LspServerRegistry::empty().with_override(LspLanguage::Rust, command);
        let mut manager = LspManager::with_registry(&dir, registry);
        // The editor has one file open, which is what keeps a server running.
        assert!(manager.open_document(&dir.join("src/main.rs"), MAIN));
        let start = Instant::now();
        while !manager.queries().iter().all(|q| q.is_ready()) {
            assert!(start.elapsed() < Duration::from_secs(20), "server start");
            std::thread::sleep(Duration::from_millis(10));
        }
        let engine = SemanticEngine::new();
        engine.set_servers(
            manager
                .queries()
                .into_iter()
                .map(|query| (dir.clone(), query))
                .collect(),
        );
        Self {
            dir,
            manager,
            engine,
        }
    }

    fn request(&self, message: &str) -> Request {
        Request {
            message: message.into(),
            session: None,
            folder: self.dir.clone(),
            project: None,
            attaches_files: true,
            health: ContextHealth::Healthy,
            diagnostics: true,
            map_when_empty: false,
        }
    }

    fn count(&self, method: &str) -> usize {
        std::fs::read_to_string(self.dir.parent().unwrap().join("server.log"))
            .unwrap_or_default()
            .lines()
            .filter(|line| *line == method)
            .count()
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        self.manager.shutdown();
        let _ = std::fs::remove_dir_all(self.dir.parent().unwrap());
    }
}

fn git(dir: &Path, args: &[&str]) {
    let done = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(done.status.success(), "git {args:?}");
}

#[test]
fn symbols_references_and_problems_come_from_the_server() {
    let lab = Lab::new(&[]);
    let request = lab.request("Corrija load_all em @src/store.rs");
    let done = lab.engine.prepare(&request).unwrap();
    let text = &done.message;
    assert!(
        text.starts_with("Corrija load_all em src/store.rs\n"),
        "{text}"
    );
    assert!(done.report.used_lsp);
    assert!(
        text.contains("signatures only, from language server"),
        "{text}"
    );
    // The fake server lists functions only, so the struct shows where the list came from.
    assert!(!text.contains("\n1-1 pub struct Store"), "{text}");
    assert!(text.contains("pub fn load_all(from: Store) -> u32"));
    assert!(
        text.contains("Related: src/store.rs:1 pub struct Store"),
        "{text}"
    );
    assert!(text.contains("Used in: src/store.rs:126"), "{text}");
    assert!(text.contains("src/store.rs:125:4 error: erro v1"), "{text}");
    assert!(
        text.contains("src/store.rs:126:25 warning: aviso v1"),
        "{text}"
    );
    assert_eq!(done.report.problems, 2);

    // Same turn, same files: nothing is asked again.
    let asked = lab.count("textDocument/documentSymbol");
    assert_eq!(asked, 1);
    let references = lab.count("textDocument/references");
    assert_eq!(lab.engine.prepare(&request).unwrap(), done);
    assert_eq!(lab.count("textDocument/documentSymbol"), asked);
    assert_eq!(lab.count("textDocument/references"), references);

    // A new version is a new question.
    let changed = store().replace("load_all", "load_some");
    std::fs::write(lab.dir.join("src/store.rs"), changed).unwrap();
    git(&lab.dir, &["commit", "-qam", "rename"]);
    let after = lab.engine.prepare(&lab.request("@src/store.rs")).unwrap();
    assert!(after.message.contains("pub fn load_some"));
    assert_eq!(lab.count("textDocument/documentSymbol"), asked + 1);
}

#[test]
fn problems_can_be_left_out() {
    let lab = Lab::new(&[]);
    let done = lab
        .engine
        .prepare(&Request {
            diagnostics: false,
            ..lab.request("@src/store.rs")
        })
        .unwrap();
    assert_eq!(done.report.problems, 0);
    assert!(!done.message.contains("error:"));
}

#[test]
fn a_server_that_never_answers_only_costs_a_moment() {
    let lab = Lab::new(&["--mute"]);
    let request = Request {
        diagnostics: false,
        ..lab.request("Corrija load_all em @src/store.rs")
    };
    let start = Instant::now();
    let done = lab
        .engine
        .prepare_within(request.clone(), PREPARE_DEADLINE)
        .expect("falls back to the text");
    assert!(start.elapsed() < PREPARE_DEADLINE);
    assert!(!done.report.used_lsp);
    assert!(done.message.contains("signatures only, from text"));
    assert!(done.message.contains("pub struct Store"));
    // It is not asked for the symbols again right away.
    lab.engine.prepare(&request).unwrap();
    assert_eq!(lab.count("textDocument/documentSymbol"), 1);
    // A deadline that already passed leaves the message as it was.
    let late = lab.engine.prepare_within(request, Duration::ZERO);
    assert!(late.is_none());
}

#[test]
fn unsaved_text_in_the_editor_does_not_mix_with_the_disk() {
    let mut lab = Lab::new(&[]);
    let path = lab.dir.join("src/store.rs");
    let draft = format!("// one more line\n{}", store());
    assert!(lab.manager.open_document(&path, &draft));
    let done = lab.engine.prepare(&lab.request("@src/store.rs")).unwrap();
    assert!(!done.report.used_lsp, "{}", done.message);
    // Saved: the editor and the disk agree again.
    lab.manager.change_document(&path, &store());
    let engine = SemanticEngine::new();
    let queries = lab.manager.queries();
    engine.set_servers(queries.into_iter().map(|q| (lab.dir.clone(), q)).collect());
    let done = engine.prepare(&lab.request("@src/store.rs")).unwrap();
    assert!(done.report.used_lsp, "{}", done.message);
    // The query did not close the document of the editor.
    assert!(lab.manager.is_open(&path));
    assert_eq!(lab.count("textDocument/didClose"), 0);
}

#[test]
fn a_worktree_uses_the_server_of_the_project_while_files_are_equal() {
    let lab = Lab::new(&[]);
    let copy = lab.dir.parent().unwrap().join("copy");
    git(
        &lab.dir,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            &copy.display().to_string(),
        ],
    );
    let request = Request {
        folder: copy.clone(),
        project: Some(lab.dir.clone()),
        ..lab.request("Corrija load_all em @src/store.rs")
    };
    let done = lab.engine.prepare(&request).unwrap();
    assert!(done.report.used_lsp, "{}", done.message);
    assert!(
        done.message.contains("Used in: src/store.rs:126"),
        "{}",
        done.message
    );

    let changed = store().replace("load_all", "load_new");
    std::fs::write(copy.join("src/store.rs"), changed).unwrap();
    git(&copy, &["commit", "-qam", "rename"]);
    let request = Request {
        message: "@src/store.rs".into(),
        ..request
    };
    let done = lab.engine.prepare(&request).unwrap();
    assert!(!done.report.used_lsp);
    assert!(done.message.contains("load_new"));
}

#[test]
fn a_server_that_stopped_is_the_same_as_none() {
    let mut lab = Lab::new(&[]);
    lab.manager.shutdown();
    let done = lab.engine.prepare(&lab.request("@src/store.rs")).unwrap();
    assert!(!done.report.used_lsp);
    assert_eq!(done.report.replaced, ["src/store.rs"]);
}
