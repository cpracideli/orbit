//! Reads the output of a finished command and, when it is certain of what it is looking at,
//! describes it as a card: a test run or a JSON answer.
//!
//! Anything in doubt returns `None` and the block stays as plain text: counts that do not add
//! up, an exit code that says something else, output cut by a pipe, two test tools in one block.
//! The original text is never changed; the card only sits next to it.

mod command;
mod json;
mod tests_report;

pub use command::{rerun_failed, runs_tests};
pub use json::{pretty as pretty_json, Cell, CellKind, JsonTable};
pub use tests_report::{Failure, Location, Reason, TestReport, TestTool};

/// Larger outputs stay as text. Reading happens once, outside the drawing code.
pub const MAX_OUTPUT_BYTES: usize = 512 * 1024;

/// What a block's output turned out to be.
#[derive(Debug, Clone, PartialEq)]
pub enum OutputCard {
    Tests(TestReport),
    Json(JsonTable),
}

/// Cheap test, before copying the output anywhere, for [`read_output`] having a chance.
pub fn worth_reading(command: &str, output: &str) -> bool {
    output.len() <= MAX_OUTPUT_BYTES
        && (output.trim_start().starts_with(['[', '{']) || runs_tests(command))
}

/// Reads the whole output of a finished command. Pure and bounded: safe to run on any thread.
pub fn read_output(command: &str, output: &str, exit_code: Option<i32>) -> Option<OutputCard> {
    if output.len() > MAX_OUTPUT_BYTES {
        return None;
    }
    if let Some(table) = json::read(output) {
        return Some(OutputCard::Json(table));
    }
    if !runs_tests(command) {
        return None;
    }
    let report = tests_report::read(output)?;
    if report.ran() + report.files_not_run == 0 {
        return None;
    }
    // A failure with exit 0 (or the opposite) means that this is not the whole story.
    let failed = report.failed > 0 || report.files_not_run > 0;
    (failed == (exit_code? != 0)).then_some(OutputCard::Tests(report))
}

/// `text` cut to `max` characters, with an ellipsis when something was left out.
fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_needs_the_command_the_text_and_the_exit_code_to_agree() {
        let failed = include_str!("testdata/cargo_fail.txt");
        let passed = include_str!("testdata/cargo_ok.txt");
        let tests = |command, output, exit| {
            assert!(worth_reading("cargo test", output));
            matches!(
                read_output(command, output, exit),
                Some(OutputCard::Tests(_))
            )
        };
        assert!(tests("cargo test", failed, Some(101)));
        assert!(tests("cargo test", passed, Some(0)));
        assert!(!tests("cargo test", failed, Some(0)));
        assert!(!tests("cargo test", passed, Some(1)));
        assert!(!tests("cargo test", passed, None));
        assert!(!tests("cat log.txt", passed, Some(0)));
        let nothing = "running 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored\n";
        assert!(!tests("cargo test", nothing, Some(0)));
    }

    #[test]
    fn json_does_not_depend_on_the_command() {
        let card = read_output("curl -s localhost", "[{\"id\":1}]\n", Some(0));
        assert!(matches!(card, Some(OutputCard::Json(_))));
        assert!(worth_reading("curl", " [{}]"));
        assert!(!worth_reading("ls", "Cargo.toml"));
        let huge = format!("[{}{{\"a\":1}}]", "{\"a\":1},".repeat(MAX_OUTPUT_BYTES / 8));
        assert!(!worth_reading("curl", &huge));
        assert_eq!(read_output("curl", &huge, Some(0)), None);
    }
}
