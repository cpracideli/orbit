//! Detection of build/dev tasks declared at the root of a workspace
//! (`package.json`, `Makefile`, `justfile`, `Cargo.toml`).
//!
//! Only files directly in the workspace root are read: subdirectories and hidden
//! folders are never visited, and unreadable or malformed files are ignored.

use std::collections::HashSet;
use std::path::Path;

/// Maximum number of tasks offered for a workspace.
pub const MAX_PROJECT_TASKS: usize = 60;

/// Tool a task comes from. Declaration order is the stable display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TaskSource {
    Cargo,
    Npm,
    Just,
    Make,
}

impl TaskSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Cargo => "cargo",
            Self::Npm => "npm",
            Self::Just => "just",
            Self::Make => "make",
        }
    }

    /// Parse a whole-word source label (case-insensitive); anything else is `None`.
    pub fn from_label(s: &str) -> Option<Self> {
        [Self::Cargo, Self::Npm, Self::Just, Self::Make]
            .into_iter()
            .find(|src| s.eq_ignore_ascii_case(src.label()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectTask {
    pub name: String,
    pub command: String,
    pub source: TaskSource,
}

fn read_root_file(root: &Path, names: &[&str]) -> Option<String> {
    names.iter().find_map(|n| {
        let p = root.join(n);
        if p.is_file() {
            std::fs::read_to_string(p).ok()
        } else {
            None
        }
    })
}

fn npm_runner(root: &Path) -> &'static str {
    let has = |n: &str| root.join(n).is_file();
    if has("bun.lock") || has("bun.lockb") {
        "bun"
    } else if has("pnpm-lock.yaml") {
        "pnpm"
    } else if has("yarn.lock") {
        "yarn"
    } else {
        "npm"
    }
}

fn npm_tasks(root: &Path, out: &mut Vec<ProjectTask>) {
    let Some(raw) = read_root_file(root, &["package.json"]) else {
        return;
    };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return;
    };
    let Some(scripts) = json.get("scripts").and_then(|s| s.as_object()) else {
        return;
    };
    let runner = npm_runner(root);
    for name in scripts.keys().filter(|n| is_npm_script(n)) {
        let command = match runner {
            "yarn" => format!("yarn {name}"),
            r => format!("{r} run {name}"),
        };
        out.push(ProjectTask {
            name: name.clone(),
            command,
            source: TaskSource::Npm,
        });
    }
}

/// npm script names reach the PTY unquoted, so only shell-inert characters are
/// allowed. `:` and `@`/`/` (scopes) are common in real projects; a leading `-`
/// is rejected so the name can never be parsed as an option.
fn is_npm_script(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':' | '@' | '/'))
}

fn is_ident(s: &str, extra_dot: bool) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || (extra_dot && c == '.'))
}

fn make_tasks(root: &Path, out: &mut Vec<ProjectTask>) {
    let Some(raw) = read_root_file(root, &["Makefile", "makefile"]) else {
        return;
    };
    for line in raw.lines() {
        // Recipe lines start with a tab; skip them along with indented lines.
        if line.starts_with(['\t', ' ', '#']) {
            continue;
        }
        let Some((head, rest)) = line.split_once(':') else {
            continue;
        };
        if rest.starts_with('=') || rest.starts_with(":=") || rest.starts_with("::=") {
            continue;
        }
        if rest.starts_with(':') && rest[1..].starts_with('=') {
            continue;
        }
        if head.starts_with('.') || !is_ident(head, true) {
            continue;
        }
        out.push(ProjectTask {
            name: head.to_string(),
            command: format!("make {head}"),
            source: TaskSource::Make,
        });
    }
}

fn just_tasks(root: &Path, out: &mut Vec<ProjectTask>) {
    let Some(raw) = read_root_file(root, &["justfile", "Justfile"]) else {
        return;
    };
    for line in raw.lines() {
        if line.starts_with(['\t', ' ', '#']) || line.starts_with("set ") {
            continue;
        }
        let Some((head, rest)) = line.split_once(':') else {
            continue;
        };
        if rest.starts_with('=') || head.contains(":=") {
            continue;
        }
        // `name args...:` -> receita é a primeira palavra; `name := v` já foi descartado.
        let mut words = head.split_whitespace();
        let Some(name) = words.next() else { continue };
        let name = name.trim_start_matches('@');
        if !is_ident(name, false) || name == "export" || name == "alias" || name == "import" {
            continue;
        }
        out.push(ProjectTask {
            name: name.to_string(),
            command: format!("just {name}"),
            source: TaskSource::Just,
        });
    }
}

fn cargo_tasks(root: &Path, out: &mut Vec<ProjectTask>) {
    if !root.join("Cargo.toml").is_file() {
        return;
    }
    for sub in ["build", "test", "run", "clippy"] {
        out.push(ProjectTask {
            name: format!("cargo {sub}"),
            command: format!("cargo {sub}"),
            source: TaskSource::Cargo,
        });
    }
}

/// Detect the tasks available in `root` (workspace root only, no recursion).
pub fn detect_tasks(root: &Path) -> Vec<ProjectTask> {
    let mut tasks = Vec::new();
    cargo_tasks(root, &mut tasks);
    npm_tasks(root, &mut tasks);
    just_tasks(root, &mut tasks);
    make_tasks(root, &mut tasks);
    tasks.sort_by(|a, b| (a.source, &a.name).cmp(&(b.source, &b.name)));
    let mut seen = HashSet::new();
    tasks.retain(|t| seen.insert((t.source, t.name.clone())));
    tasks.truncate(MAX_PROJECT_TASKS);
    tasks
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn fixture(tag: &str, files: &[(&str, &str)]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "orbit-project-tasks-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (n, c) in files {
            std::fs::write(dir.join(n), c).unwrap();
        }
        dir
    }

    fn cmds(tasks: &[ProjectTask]) -> Vec<String> {
        tasks.iter().map(|t| t.command.clone()).collect()
    }

    const PKG: &str = r#"{"scripts":{"dev":"vite","build":"vite build"}}"#;

    const PKG_COLON: &str = r#"{"scripts":{"build":"x","test:unit":"x","db:migrate":"x","@app/build":"x","a b":"x","x;rm":"x","$(id)":"x","-rf":"x"}}"#;

    #[test]
    fn npm_scripts_accept_colon_and_scope_reject_unsafe() {
        let dir = fixture("colon", &[("package.json", PKG_COLON)]);
        let c = cmds(&detect_tasks(&dir));
        for ok in [
            "npm run build",
            "npm run test:unit",
            "npm run db:migrate",
            "npm run @app/build",
        ] {
            assert!(c.contains(&ok.to_string()), "faltou {ok}: {c:?}");
        }
        assert_eq!(c.len(), 4, "{c:?}");
    }

    #[test]
    fn npm_colon_script_uses_yarn_when_lockfile() {
        let dir = fixture(
            "colon-yarn",
            &[("package.json", PKG_COLON), ("yarn.lock", "")],
        );
        let c = cmds(&detect_tasks(&dir));
        assert!(c.contains(&"yarn test:unit".to_string()), "{c:?}");
    }

    #[test]
    fn npm_runner_follows_lockfile() {
        for (lock, expected) in [
            ("bun.lock", ["bun run build", "bun run dev"]),
            ("bun.lockb", ["bun run build", "bun run dev"]),
            ("pnpm-lock.yaml", ["pnpm run build", "pnpm run dev"]),
            ("yarn.lock", ["yarn build", "yarn dev"]),
            ("package-lock.json", ["npm run build", "npm run dev"]),
        ] {
            let dir = fixture(lock, &[("package.json", PKG), (lock, "")]);
            let tasks = detect_tasks(&dir);
            assert_eq!(cmds(&tasks), expected, "{lock}");
            assert!(tasks.iter().all(|t| t.source == TaskSource::Npm));
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn npm_scripts_with_unsafe_names_are_dropped() {
        let pkg = r#"{"scripts":{"dev":"vite","a; rm -rf x":"evil","b$(id)":"x"}}"#;
        let dir = fixture("unsafe", &[("package.json", pkg)]);
        assert_eq!(cmds(&detect_tasks(&dir)), ["npm run dev"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn makefile_targets_ignore_phony_and_variables() {
        let mk = ".PHONY: all test\nCC := gcc\nFLAGS ::= -O2\nVER = 1\nall: build\n\techo hi\nbuild:\n\tcc\ntest-unit: build\n.hidden:\n  indented:\n";
        let dir = fixture("make", &[("Makefile", mk)]);
        assert_eq!(
            cmds(&detect_tasks(&dir)),
            ["make all", "make build", "make test-unit"]
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn justfile_recipes_ignore_set_and_vars() {
        let jf = "set shell := [\"bash\", \"-c\"]\nversion := \"1\"\nexport FOO := \"x\"\n# c\ndefault:\n    just --list\ntest filter='':\n    cargo test\n@quiet:\n    true\n";
        let dir = fixture("just", &[("justfile", jf)]);
        assert_eq!(
            cmds(&detect_tasks(&dir)),
            ["just default", "just quiet", "just test"]
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn cargo_toml_gives_fixed_tasks_and_order_is_stable() {
        let dir = fixture(
            "cargo",
            &[
                ("Cargo.toml", "[package]\nname=\"x\"\n"),
                ("package.json", PKG),
                ("Makefile", "all:\n"),
                ("justfile", "go:\n"),
            ],
        );
        let tasks = detect_tasks(&dir);
        assert_eq!(
            cmds(&tasks),
            [
                "cargo build",
                "cargo clippy",
                "cargo run",
                "cargo test",
                "npm run build",
                "npm run dev",
                "just go",
                "make all"
            ]
        );
        assert_eq!(TaskSource::Cargo.label(), "cargo");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn invalid_json_and_empty_workspace_yield_nothing() {
        let dir = fixture("bad", &[("package.json", "{ nope")]);
        assert!(detect_tasks(&dir).is_empty());
        let _ = std::fs::remove_dir_all(dir);
        let dir = fixture("empty", &[]);
        assert!(detect_tasks(&dir).is_empty());
        let _ = std::fs::remove_dir_all(dir);
        assert!(detect_tasks(Path::new("/nonexistent-orbit-dir")).is_empty());
    }

    #[test]
    fn does_not_recurse_and_caps_at_limit() {
        let dir = fixture("cap", &[]);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub/Makefile"), "deep:\n").unwrap();
        let many: String = (0..100).map(|i| format!("t{i:03}:\n")).collect();
        std::fs::write(dir.join("Makefile"), many).unwrap();
        let tasks = detect_tasks(&dir);
        assert_eq!(tasks.len(), MAX_PROJECT_TASKS);
        assert!(!tasks.iter().any(|t| t.name == "deep"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn from_label_is_exact_and_case_insensitive() {
        assert_eq!(TaskSource::from_label("NPM"), Some(TaskSource::Npm));
        assert_eq!(TaskSource::from_label("make"), Some(TaskSource::Make));
        assert_eq!(TaskSource::from_label("Just"), Some(TaskSource::Just));
        assert_eq!(TaskSource::from_label("npmx"), None);
        assert_eq!(TaskSource::from_label(""), None);
        assert_eq!(TaskSource::from_label("cargo run"), None);
    }
}
