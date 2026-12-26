//! Test runs: `cargo test`, pytest, Jest and Vitest.
//!
//! Every reader checks the failures it found against the totals that the tool printed. When they
//! differ, the output is not what it looks like and there is no report.

use super::clip;

const MAX_MESSAGE_CHARS: usize = 200;
/// Text kept per failure, to send to an agent.
const MAX_DETAIL_CHARS: usize = 4_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestTool {
    Cargo,
    Pytest,
    Jest,
    Vitest,
}

/// File and line as the tool printed them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    pub path: String,
    pub line: u32,
}

impl std::fmt::Display for Location {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.path, self.line)
    }
}

/// Why a test failed, in one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    Text(String),
    /// Only when the tool itself names the two sides (Jest).
    Expected {
        expected: String,
        received: String,
    },
}

impl Default for Reason {
    fn default() -> Self {
        Self::Text(String::new())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Failure {
    pub name: String,
    pub location: Option<Location>,
    pub reason: Reason,
    /// What the tool printed about it.
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestReport {
    pub tool: TestTool,
    pub passed: u32,
    /// Failed tests, setup errors included.
    pub failed: u32,
    pub skipped: u32,
    /// Test files that could not even start (Jest and Vitest); they are in `failures` too.
    pub files_not_run: u32,
    pub failures: Vec<Failure>,
}

impl TestReport {
    /// Tests that ran.
    pub fn ran(&self) -> u32 {
        self.passed + self.failed
    }

    /// What the tool said about the failures, for an agent to read. Every test is named; what
    /// was printed about each one goes in while the text stays under `max` characters.
    pub fn details(&self, max: usize) -> String {
        let mut out = String::new();
        let mut left = max;
        for f in &self.failures {
            out.push_str("## ");
            out.push_str(&f.name);
            if let Some(at) = &f.location {
                out.push_str(&format!(" ({at})"));
            }
            out.push('\n');
            let size = f.detail.chars().count();
            if size > 0 && size <= left {
                left -= size;
                out.push_str(&f.detail);
                out.push_str("\n\n");
            }
        }
        out
    }
}

type Reader = fn(&[&str]) -> Option<TestReport>;

pub fn read(output: &str) -> Option<TestReport> {
    let lines: Vec<&str> = output.lines().map(str::trim_end).collect();
    let has = |start: &str| lines.iter().any(|l| l.trim_start().starts_with(start));
    let mut readers: Vec<Reader> = Vec::new();
    if has("test result: ") {
        readers.push(cargo);
    }
    if has("Test Suites: ") {
        readers.push(jest);
    }
    if has("Test Files  ") {
        readers.push(vitest);
    }
    if lines.iter().any(|l| pytest_totals(l).is_some()) {
        readers.push(pytest);
    }
    match readers[..] {
        [reader] => reader(&lines),
        _ => None,
    }
}

/// `3 failed` → `(3, "failed")`.
fn count(part: &str) -> Option<(u32, &str)> {
    let (n, what) = part.trim().split_once(' ')?;
    Some((n.parse().ok()?, what.trim()))
}

fn failure(name: &str, location: Option<Location>, reason: Reason, section: &[&str]) -> Failure {
    let detail = section.join("\n");
    Failure {
        name: name.to_string(),
        location,
        reason: match reason {
            Reason::Text(text) => Reason::Text(clip(&text, MAX_MESSAGE_CHARS)),
            Reason::Expected { expected, received } => Reason::Expected {
                expected: clip(&expected, MAX_MESSAGE_CHARS / 2),
                received: clip(&received, MAX_MESSAGE_CHARS / 2),
            },
        },
        detail: clip(detail.trim_matches('\n').trim_end(), MAX_DETAIL_CHARS),
    }
}

/// `path:line:col` or `path:line`, whatever follows the numbers being ignored.
fn location(text: &str) -> Option<Location> {
    // The drive letter of a Windows path has a colon of its own.
    let from = if text.as_bytes().get(1) == Some(&b':') {
        2
    } else {
        0
    };
    let colon = from + text[from..].find(':')?;
    let line = text[colon + 1..].split(':').next()?.trim();
    let path = &text[..colon];
    (!path.is_empty() && !path.contains(char::is_whitespace)).then_some(())?;
    Some(Location {
        path: path.to_string(),
        line: line.parse().ok()?,
    })
}

// ---- cargo test ----

fn cargo(lines: &[&str]) -> Option<TestReport> {
    let mut report = empty(TestTool::Cargo);
    let mut started = 0;
    let mut finished = 0;
    // Of the test binary being read: names listed as failures and where each section starts.
    let mut names: Vec<&str> = Vec::new();
    let mut sections: Vec<(&str, usize, usize)> = Vec::new();
    let mut listing = false;
    for (i, line) in lines.iter().enumerate() {
        if let Some(rest) = line.strip_prefix("test result: ") {
            let (verdict, rest) = rest.split_once(". ")?;
            let mut failed = None;
            for part in rest.split(';') {
                match count(part) {
                    Some((n, "passed")) => report.passed += n,
                    Some((n, "failed")) => failed = Some(n),
                    Some((n, "ignored")) => report.skipped += n,
                    _ => {}
                }
            }
            let failed = failed?;
            if names.len() != failed as usize || (verdict == "ok") != (failed == 0) {
                return None;
            }
            report.failed += failed;
            for name in names.drain(..) {
                let section = sections
                    .iter()
                    .find(|(of, ..)| *of == name)
                    .map_or(&[][..], |(_, from, to)| &lines[*from..*to]);
                let (at, reason) = cargo_reason(section);
                report
                    .failures
                    .push(failure(name, at, Reason::Text(reason), section));
            }
            sections.clear();
            listing = false;
            finished += 1;
        } else if is_running_line(line) {
            started += 1;
        } else if *line == "failures:" {
            close_section(&mut sections, i);
            names.clear();
            listing = true;
        } else if let Some(name) = line
            .strip_prefix("---- ")
            .and_then(|l| l.strip_suffix(" stdout ----"))
        {
            close_section(&mut sections, i);
            sections.push((name, i + 1, lines.len()));
            listing = false;
        } else if let Some(name) = line.strip_prefix("    ").filter(|_| listing) {
            names.push(name);
        }
    }
    (finished > 0 && started == finished).then_some(report)
}

fn is_running_line(line: &str) -> bool {
    line.strip_prefix("running ")
        .and_then(count)
        .is_some_and(|(_, what)| matches!(what, "test" | "tests"))
}

fn close_section(sections: &mut [(&str, usize, usize)], end: usize) {
    if let Some(open) = sections.last_mut().filter(|s| s.2 > end) {
        open.2 = end;
    }
}

fn cargo_reason(section: &[&str]) -> (Option<Location>, String) {
    if let Some(i) = section.iter().position(|l| l.contains(" panicked at ")) {
        let at = section[i].split(" panicked at ").nth(1).unwrap_or_default();
        let body: Vec<&str> = section[i + 1..]
            .iter()
            .map(|l| l.trim())
            .take_while(|l| !l.is_empty() && !l.starts_with("note: ") && *l != "stack backtrace:")
            .collect();
        return (location(at), assertion(&body));
    }
    const NO_PANIC: &str = "test did not panic as expected";
    if let Some(line) = section.iter().find(|l| l.contains(NO_PANIC)) {
        let at = line.split(" at ").last().unwrap_or_default();
        return (location(at), NO_PANIC.into());
    }
    let last = section.iter().rev().find(|l| !l.trim().is_empty());
    (None, last.map_or(String::new(), |l| l.trim().to_string()))
}

/// ``assertion `left == right` failed: why`` plus the two values, in one line.
fn assertion(body: &[&str]) -> String {
    let sides: Vec<&str> = body
        .iter()
        .copied()
        .filter(|l| l.starts_with("left: ") || l.starts_with("right: "))
        .collect();
    let first = body.first().copied().unwrap_or_default();
    if sides.len() != 2 || !first.starts_with("assertion ") {
        return body.join(" ");
    }
    let mut parts = Vec::new();
    if let Some((_, why)) = first.split_once(" failed: ") {
        parts.push(why);
    }
    parts.extend(sides);
    parts.join(" · ")
}

// ---- pytest ----

/// Passed, failed (errors included) and skipped, from the last line of a run.
fn pytest_totals(line: &str) -> Option<(u32, u32, u32)> {
    let line = line.trim_matches('=').trim();
    let (counts, time) = line.rsplit_once(" in ")?;
    let seconds = time.split(' ').next()?.strip_suffix('s')?;
    seconds.parse::<f64>().ok()?;
    let (mut passed, mut failed, mut skipped) = (0, 0, 0);
    let mut ran = false;
    for part in counts.split(", ") {
        let (n, what) = count(part)?;
        match what {
            "passed" | "xpassed" => passed += n,
            "failed" | "error" | "errors" => failed += n,
            "skipped" | "xfailed" => skipped += n,
            "deselected" | "warning" | "warnings" | "rerun" => continue,
            _ => return None,
        }
        ran = true;
    }
    ran.then_some((passed, failed, skipped))
}

fn pytest(lines: &[&str]) -> Option<TestReport> {
    let mut totals = lines.iter().filter_map(|l| pytest_totals(l));
    let (passed, failed, skipped) = totals.next()?;
    if totals.next().is_some() {
        return None;
    }
    let mut report = TestReport {
        passed,
        failed,
        skipped,
        ..empty(TestTool::Pytest)
    };
    if failed == 0 {
        return Some(report);
    }

    let banner = |l: &str, title: &str| l.starts_with("==") && l.contains(title);
    let summary = lines
        .iter()
        .position(|l| banner(l, " short test summary info "))?;
    let mut sections: Vec<(&str, usize, usize)> = Vec::new();
    for (i, line) in lines[..summary].iter().enumerate() {
        let title = line.trim_matches('_').trim();
        let header = line.starts_with('_') && line.ends_with('_') && line.contains(' ');
        if header && !title.is_empty() {
            close_section(&mut sections, i);
            sections.push((title, i + 1, summary));
        } else if line.starts_with("==") && line.ends_with("==") {
            close_section(&mut sections, i);
        }
    }
    for line in &lines[summary + 1..] {
        let Some(entry) = line
            .strip_prefix("FAILED ")
            .or_else(|| line.strip_prefix("ERROR "))
        else {
            continue;
        };
        let (id, short) = entry.split_once(" - ").unwrap_or((entry, ""));
        let name = id.split_once("::").map_or(id, |(_, name)| name);
        let title = name.replace("::", ".");
        // Two files may have tests of the same name: each section is used once, in order.
        let found = sections
            .iter()
            .position(|(t, ..)| *t == title || t.ends_with(&format!(" of {title}")));
        let section = found.map_or(&[][..], |at| {
            let (_, from, to) = sections.remove(at);
            &lines[from..to]
        });
        let raised = section.iter().find_map(|l| l.strip_prefix("E  "));
        let reason = raised.map_or(short, str::trim);
        let at = section
            .iter()
            .filter_map(|l| location(l))
            .rfind(|at| at.path.ends_with(".py") && !at.path.contains("site-packages"));
        report
            .failures
            .push(failure(name, at, Reason::Text(reason.into()), section));
    }
    (report.failures.len() == failed as usize).then_some(report)
}

// ---- Jest ----

fn jest(lines: &[&str]) -> Option<TestReport> {
    let mut report = empty(TestTool::Jest);
    let mut totals = lines.iter().filter_map(|l| l.strip_prefix("Tests: "));
    let mut total = None;
    for part in totals.next()?.split(',') {
        match count(part)? {
            (n, "passed") => report.passed = n,
            (n, "failed") => report.failed = n,
            (n, "skipped" | "todo") => report.skipped += n,
            (n, "total") => total = Some(n),
            _ => return None,
        }
    }
    if totals.next().is_some() || total? != report.ran() + report.skipped {
        return None;
    }

    let mut file = "";
    let mut open: Option<(&str, &str, usize)> = None;
    let mut sections = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let status = line.trim_start();
        let new_file = status.starts_with("FAIL ") || status.starts_with("PASS ");
        let title = line.strip_prefix("  ● ");
        let end = line.starts_with("Test Suites: ") || *line == "Summary of all failing tests";
        if new_file || title.is_some() || end {
            sections.extend(open.take().map(|(file, name, from)| (file, name, from, i)));
        }
        if end {
            break;
        }
        if new_file {
            let words = status.split_whitespace().skip(1);
            file = words
                .filter(|w| w.contains('.'))
                .find(|w| !w.starts_with('('))
                .unwrap_or("");
        } else if let Some(name) = title.filter(|name| *name != "Console") {
            open = Some((file, name, i + 1));
        }
    }
    let mut seen: Vec<(&str, &str)> = Vec::new();
    for (file, name, from, to) in sections {
        if seen.contains(&(file, name)) {
            continue;
        }
        seen.push((file, name));
        let section = &lines[from..to];
        let broken = name == "Test suite failed to run";
        report.files_not_run += u32::from(broken);
        let at = section
            .iter()
            .filter_map(|l| l.trim_start().strip_prefix("at "))
            .map(|at| at.rsplit('(').next().unwrap_or(at).trim_end_matches(')'))
            .filter(|at| !at.contains("node_modules"))
            .find_map(location);
        let side = |label: &str| {
            section
                .iter()
                .find_map(|l| l.trim_start().strip_prefix(label))
                .map(|v| v.trim().to_string())
        };
        let reason = match (side("Expected: "), side("Received: ")) {
            (Some(expected), Some(received)) => Reason::Expected { expected, received },
            _ => Reason::Text(first_line(section)),
        };
        let name = if broken { file } else { name };
        report.failures.push(failure(name, at, reason, section));
    }
    check_files(report)
}

fn first_line(section: &[&str]) -> String {
    section
        .iter()
        .map(|l| l.trim())
        .find(|l| !l.is_empty())
        .unwrap_or_default()
        .to_string()
}

/// The failures found are exactly the ones that the totals announce.
fn check_files(report: TestReport) -> Option<TestReport> {
    (report.failures.len() as u32 == report.failed + report.files_not_run).then_some(report)
}

// ---- Vitest ----

fn vitest(lines: &[&str]) -> Option<TestReport> {
    let mut report = empty(TestTool::Vitest);
    let mut totals = lines
        .iter()
        .filter_map(|l| l.trim_start().strip_prefix("Tests  "));
    let (counts, total) = totals.next()?.rsplit_once(" (")?;
    if totals.next().is_some() {
        return None;
    }
    for part in counts.split('|') {
        match count(part)? {
            (n, "passed") => report.passed = n,
            (n, "failed") => report.failed = n,
            (n, "skipped" | "todo" | "expected fail") => report.skipped += n,
            _ => return None,
        }
    }
    if total.trim_end_matches(')').parse() != Ok(report.ran() + report.skipped) {
        return None;
    }

    let mut i = 0;
    while i < lines.len() {
        // Tests with the same error share one section under several FAIL lines.
        let mut heads = Vec::new();
        while let Some(head) = lines
            .get(i)
            .and_then(|l| l.trim_start().strip_prefix("FAIL  "))
        {
            heads.push(head);
            i += 1;
        }
        if heads.is_empty() {
            i += 1;
            continue;
        }
        let end = lines[i..]
            .iter()
            .position(|l| l.starts_with('⎯') || l.trim_start().starts_with("FAIL  "))
            .map_or(lines.len(), |n| i + n);
        let section = &lines[i..end];
        i = end;
        let at = section
            .iter()
            .filter_map(|l| l.trim_start().strip_prefix("❯ "))
            .filter_map(|l| l.split_whitespace().last())
            .filter(|at| !at.contains("node_modules"))
            .find_map(location);
        let first = first_line(section);
        let reason = first.strip_prefix("AssertionError: ").unwrap_or(&first);
        let reason = reason.split(" // ").next().unwrap_or(reason);
        for head in heads {
            // `|project| file > group > test`; without a test, the file did not run.
            let head = match head.strip_prefix('|').and_then(|h| h.split_once('|')) {
                Some((_, rest)) => rest.trim_start(),
                None => head,
            };
            let name = match head.split_once(" > ") {
                Some((_, name)) => name,
                None => {
                    report.files_not_run += 1;
                    head.split(" [ ").next().unwrap_or(head)
                }
            };
            report.failures.push(failure(
                name,
                at.clone(),
                Reason::Text(reason.into()),
                section,
            ));
        }
    }
    check_files(report)
}

fn empty(tool: TestTool) -> TestReport {
    TestReport {
        tool,
        passed: 0,
        failed: 0,
        skipped: 0,
        files_not_run: 0,
        failures: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(report: &TestReport) -> Vec<(String, String, String)> {
        report
            .failures
            .iter()
            .map(|f| {
                let at = f.location.as_ref().map_or(String::new(), |l| l.to_string());
                let why = match &f.reason {
                    Reason::Text(text) => text.clone(),
                    Reason::Expected { expected, received } => format!("{expected}/{received}"),
                };
                (f.name.clone(), at, why)
            })
            .collect()
    }

    fn check(report: &TestReport, expected: &[(&str, &str, &str)]) {
        let expected: Vec<(String, String, String)> = expected
            .iter()
            .map(|(a, b, c)| ((*a).into(), (*b).into(), (*c).into()))
            .collect();
        assert_eq!(lines(report), expected);
    }

    fn totals(report: &TestReport) -> (u32, u32, u32, u32) {
        (
            report.passed,
            report.failed,
            report.skipped,
            report.files_not_run,
        )
    }

    #[test]
    fn cargo_output() {
        let report = read(include_str!("testdata/cargo_fail.txt")).unwrap();
        assert_eq!(report.tool, TestTool::Cargo);
        assert_eq!(totals(&report), (1, 6, 1, 0));
        check(
            &report,
            &[
                (
                    "tests::com_assert",
                    "src/lib.rs:11",
                    "assertion failed: 1 > 2",
                ),
                (
                    "tests::com_unwrap",
                    "src/lib.rs:10",
                    "called `Result::unwrap()` on an `Err` value: \"sem conexão\"",
                ),
                (
                    "tests::desconto_nao_passa_do_total",
                    "src/lib.rs:9",
                    "desconto passou do total · left: 110.0 · right: 90.0",
                ),
                (
                    "tests::devia_falhar",
                    "src/lib.rs:13",
                    "test did not panic as expected",
                ),
                ("tests::retorna_erro", "", "Error: \"faltou o arquivo\""),
                (
                    "tests::soma_por_cliente_vazia",
                    "src/lib.rs:8",
                    "left: 2.0 · right: 0.0",
                ),
            ],
        );
        assert!(report.failures[5].detail.starts_with("log qualquer"));
        let details = report.details(10_000);
        assert!(details.contains("## tests::com_assert (src/lib.rs:11)\n"));
        assert!(details.contains("left: 2.0"));
        let names = report.details(0);
        assert_eq!(names.lines().count(), 6);

        let ok = read(include_str!("testdata/cargo_ok.txt")).unwrap();
        assert_eq!(totals(&ok), (1, 0, 0, 0));
    }

    #[test]
    fn cargo_output_that_does_not_add_up_is_left_alone() {
        let whole = include_str!("testdata/cargo_fail.txt");
        // The run was cut before its totals, or lost its beginning.
        assert_eq!(read(whole.split("test result").next().unwrap()), None);
        assert_eq!(read(whole.split_once("running 8 tests").unwrap().1), None);
        assert_eq!(read(&whole.replace("6 failed", "7 failed")), None);
        // Two tools in the same block.
        let both = format!("{whole}\n{}", include_str!("testdata/jest_ok.txt"));
        assert_eq!(read(&both), None);
    }

    #[test]
    fn pytest_output() {
        let expected = [
            ("test_vazia", "tests/test_a.py:4", "assert 2 == 0"),
            (
                "TestCupom::test_desconto",
                "tests/test_a.py:6",
                "AssertionError: passou do total",
            ),
            ("test_param[2]", "tests/test_a.py:8", "assert 2 == 1"),
            (
                "test_exc",
                "tests/test_a.py:9",
                "ValueError: sem conexão com o banco",
            ),
            ("test_erro", "tests/test_a.py:11", "RuntimeError: fixture"),
        ];
        for text in [
            include_str!("testdata/pytest_fail.txt"),
            include_str!("testdata/pytest_q.txt"),
        ] {
            let report = read(text).unwrap();
            assert_eq!(report.tool, TestTool::Pytest);
            assert_eq!(totals(&report), (2, 5, 1, 0));
            check(&report, &expected);
        }
        let ok = read(include_str!("testdata/pytest_ok_q.txt")).unwrap();
        assert_eq!(totals(&ok), (1, 0, 0, 0));
        // Without the short summary there is no list to trust.
        let cut = include_str!("testdata/pytest_fail.txt").replace("short test summary", "x");
        assert_eq!(read(&cut), None);
    }

    #[test]
    fn jest_output() {
        let report = read(include_str!("testdata/jest_fail.txt")).unwrap();
        assert_eq!(report.tool, TestTool::Jest);
        assert_eq!(totals(&report), (2, 3, 1, 2));
        let broken = "Must use import to load ES Module: /tmp/am/js/v/";
        check(
            &report,
            &[
                ("v/ok.test.js", "", &format!("{broken}ok.test.js")),
                ("v/soma.test.js", "", &format!("{broken}soma.test.js")),
                ("soma › vazia", "j/soma.test.js:2", "0/NaN"),
                (
                    "objeto",
                    "j/soma.test.js:4",
                    "expect(received).toEqual(expected) // deep equality",
                ),
                ("lança erro", "j/soma.test.js:5", "sem conexão"),
            ],
        );
        let ok = read(include_str!("testdata/jest_ok.txt")).unwrap();
        assert_eq!(totals(&ok), (1, 0, 0, 0));
    }

    #[test]
    fn vitest_output() {
        let report = read(include_str!("testdata/vitest_fail.txt")).unwrap();
        assert_eq!(report.tool, TestTool::Vitest);
        assert_eq!(totals(&report), (2, 3, 1, 0));
        check(
            &report,
            &[
                ("soma > vazia", "v/soma.test.js:2", "expected NaN to be +0"),
                (
                    "objeto",
                    "v/soma.test.js:4",
                    "expected { a: 1, b: 2 } to deeply equal { a: 1, b: 3 }",
                ),
                ("lança erro", "v/soma.test.js:5", "Error: sem conexão"),
            ],
        );
        let ok = read(include_str!("testdata/vitest_ok.txt")).unwrap();
        assert_eq!(totals(&ok), (1, 0, 0, 0));
    }

    #[test]
    fn locations_accept_windows_paths_and_refuse_sentences() {
        let at = |text| location(text).map(|l| (l.path, l.line));
        assert_eq!(at("src\\lib.rs:48:9:"), Some(("src\\lib.rs".into(), 48)));
        assert_eq!(at("C:\\a\\b.rs:3:1"), Some(("C:\\a\\b.rs".into(), 3)));
        assert_eq!(at("E   assert x: 3"), None);
        assert_eq!(at("https://a.b/c"), None);
        assert_eq!(at("é:1"), Some(("é".into(), 1)));
        assert_eq!(at(""), None);
    }
}
