//! What the command line says about the output: whether it runs tests, and how to run only the
//! ones that failed.

use super::tests_report::{TestReport, TestTool};

/// Programs that run tests themselves or through a script.
const RUNNERS: &[&str] = &[
    "bun", "bunx", "cargo", "cross", "hatch", "jest", "just", "make", "nox", "npm", "npx", "nx",
    "pdm", "pipenv", "pnpm", "poetry", "py", "py.test", "pytest", "python", "python3", "rye",
    "tox", "turbo", "uv", "uvx", "vitest", "yarn",
];

/// Programs that print someone else's output: a saved log is not a test run.
const VIEWERS: &[&str] = &[
    "bat",
    "cat",
    "gc",
    "get-content",
    "gh",
    "glab",
    "grep",
    "head",
    "less",
    "more",
    "rg",
    "tail",
    "type",
];

const MAX_RERUN_NAMES: usize = 20;
const MAX_RERUN_CHARS: usize = 1_500;

/// The command runs tests and its whole output reached the terminal.
pub fn runs_tests(command: &str) -> bool {
    let mut runs = false;
    for (piped, segment) in segments(command) {
        let Some(program) = program_of(segment) else {
            continue;
        };
        if VIEWERS.contains(&program.as_str()) || (piped && program != "tee") {
            return false;
        }
        runs |= RUNNERS.contains(&program.as_str());
    }
    runs
}

/// Splits on `&&`, `||`, `;`, `|` and line breaks. The flag says that the piece reads a pipe.
fn segments(command: &str) -> Vec<(bool, &str)> {
    let mut out = Vec::new();
    let (mut start, mut piped) = (0, false);
    let bytes = command.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let pair = bytes.get(i + 1) == Some(&bytes[i]);
        let len = match bytes[i] {
            b'&' | b'|' if pair => 2,
            b'|' | b';' | b'\n' => 1,
            _ => {
                i += 1;
                continue;
            }
        };
        out.push((piped, &command[start..i]));
        piped = bytes[i] == b'|' && len == 1;
        i += len;
        start = i;
    }
    out.push((piped, &command[start..]));
    out
}

/// Name of the program that a simple command starts, lowercase, without folder or extension.
fn program_of(segment: &str) -> Option<String> {
    let word = segment.split_whitespace().find(|word| {
        let assignment = word
            .split_once('=')
            .is_some_and(|(name, _)| name.chars().all(|c| c.is_alphanumeric() || c == '_'));
        !assignment && !matches!(*word, "env" | "time" | "sudo" | "command" | "&" | "(")
    })?;
    let name = word.rsplit(['/', '\\']).next().unwrap_or(word);
    let name = name.trim_matches(['"', '\'', '(', ')']).to_lowercase();
    let name = [".exe", ".cmd", ".ps1"]
        .iter()
        .find_map(|ext| name.strip_suffix(ext))
        .unwrap_or(&name);
    Some(name.to_string())
}

/// The same command, limited to the tests that failed. `None` when it is not a plain
/// `cargo test` or `pytest`: guessing how a script passes arguments on would run the wrong thing.
pub fn rerun_failed(command: &str, report: &TestReport) -> Option<String> {
    let command = command.trim();
    if report.failed == 0 || command.contains(['\n', ';', '|', '&', '>', '<', '`', '$', '#']) {
        return None;
    }
    let mut words = command.split_whitespace();
    let program = words.next()?;
    match report.tool {
        TestTool::Cargo => {
            let plain = program == "cargo"
                && matches!(words.next(), Some("test" | "t"))
                && words.all(|w| w != "--" && w != "--doc");
            let names: Vec<&str> = report.failures.iter().map(|f| f.name.as_str()).collect();
            let simple = |name: &&str| {
                !name.is_empty()
                    && name
                        .chars()
                        .all(|c| c.is_alphanumeric() || "_:".contains(c))
            };
            if !plain
                || names.len() != report.failed as usize
                || names.len() > MAX_RERUN_NAMES
                || !names.iter().all(simple)
            {
                return None;
            }
            let line = format!("{command} -- --exact {}", names.join(" "));
            (line.len() <= MAX_RERUN_CHARS).then_some(line)
        }
        TestTool::Pytest => {
            let direct = matches!(program, "pytest" | "py.test");
            let module = matches!(program, "python" | "python3" | "py")
                && words.next() == Some("-m")
                && words.next() == Some("pytest");
            let again = command
                .split_whitespace()
                .any(|w| matches!(w, "--lf" | "--last-failed" | "-p" | "--"));
            ((direct || module) && !again).then(|| format!("{command} --lf"))
        }
        TestTool::Jest | TestTool::Vitest => None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests_report::Failure;
    use super::*;

    #[test]
    fn only_whole_test_runs_count() {
        for yes in [
            "cargo test",
            "cd api && RUST_LOG=debug cargo test --workspace",
            "npm test",
            "./node_modules/.bin/vitest run",
            ".venv\\Scripts\\pytest.exe -q",
            "cargo test 2>&1 | tee log.txt",
            "git pull; make test",
        ] {
            assert!(runs_tests(yes), "{yes}");
        }
        for no in [
            "cat log.txt",
            "cargo test 2>&1 | tail -20",
            "cargo test | grep FAILED",
            "gh run view --log",
            "cargo build && cat log.txt",
            "ls",
            "",
        ] {
            assert!(!runs_tests(no), "{no}");
        }
    }

    fn report(tool: TestTool, names: &[&str]) -> TestReport {
        TestReport {
            tool,
            passed: 1,
            failed: names.len() as u32,
            skipped: 0,
            files_not_run: 0,
            failures: names
                .iter()
                .map(|name| Failure {
                    name: (*name).into(),
                    ..Failure::default()
                })
                .collect(),
        }
    }

    #[test]
    fn rerun_keeps_the_command_and_names_the_failed_tests() {
        let cargo = report(TestTool::Cargo, &["tests::a", "tests::b"]);
        assert_eq!(
            rerun_failed("cargo test -p loja", &cargo).as_deref(),
            Some("cargo test -p loja -- --exact tests::a tests::b")
        );
        for other in [
            "cargo test -- --nocapture",
            "cargo test && ls",
            "make test",
            "cargo nextest run",
        ] {
            assert_eq!(rerun_failed(other, &cargo), None, "{other}");
        }
        let doc = report(TestTool::Cargo, &["src/lib.rs - soma (line 1)"]);
        assert_eq!(rerun_failed("cargo test", &doc), None);

        let py = report(TestTool::Pytest, &["test_a"]);
        assert_eq!(
            rerun_failed("python -m pytest -q", &py).as_deref(),
            Some("python -m pytest -q --lf")
        );
        assert_eq!(rerun_failed("pytest --lf", &py), None);
        assert_eq!(rerun_failed("tox", &py), None);
        let vitest = report(TestTool::Vitest, &["a"]);
        assert_eq!(rerun_failed("vitest run", &vitest), None);
    }
}
