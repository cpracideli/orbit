//! What a message is about: the files it names and the identifiers it quotes.

use std::collections::HashSet;
use std::ops::Range;
use std::path::Path;

use crate::lsp::LspLanguage;

use super::outline::is_word_byte;

/// Longer messages are read up to here: targets come first, pasted logs come later.
const MAX_TEXT: usize = 24_000;
const MAX_FILES: usize = 8;
const MAX_NAMES: usize = 6;

/// A file named in a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileMention {
    pub path: String,
    /// Every `@` of `@src/app.rs`, for the CLIs that attach the whole file. Empty for a path
    /// written as text.
    pub ats: Vec<usize>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Targets {
    pub files: Vec<FileMention>,
    /// Functions, types and constants, as written.
    pub names: Vec<String>,
}

impl Targets {
    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.names.is_empty()
    }

    pub fn of(message: &str) -> Self {
        let mut end = message.len().min(MAX_TEXT);
        while !message.is_char_boundary(end) {
            end -= 1;
        }
        let message = &message[..end];
        // What a CLI handles itself takes the whole text as its argument: commands
        // (`/review @a.rs`, but not `/home/ana/a.rs`), shell lines and notes to memory.
        let first = message.split_whitespace().next().unwrap_or_default();
        if first.starts_with(['!', '#']) || (first.starts_with('/') && !first[1..].contains('/')) {
            return Self::default();
        }
        let mut targets = Self::default();
        let mut paths: Vec<Range<usize>> = Vec::new();
        for token in tokens(message) {
            let Some(mention) = file_mention(message, token.clone()) else {
                continue;
            };
            paths.push(token);
            let known = targets.files.iter().position(|f| f.path == mention.path);
            if let Some(known) = known {
                targets.files[known].ats.extend(mention.ats);
            } else if targets.files.len() < MAX_FILES {
                targets.files.push(mention);
            }
        }
        let mut seen = HashSet::new();
        for (range, quoted) in words(message) {
            if targets.names.len() == MAX_NAMES {
                break;
            }
            let name = &message[range.clone()];
            let in_path = paths.iter().any(|p| p.contains(&range.start));
            let called = message[range.end..].starts_with('(');
            if !in_path && is_identifier(name, quoted || called) && seen.insert(name) {
                targets.names.push(name.to_string());
            }
        }
        targets
    }
}

/// Pieces between spaces; `@"with spaces.rs"` is one piece.
fn tokens(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut start = None;
    let mut quoted = false;
    for (at, c) in text.char_indices() {
        if c == '"' && (quoted || start.is_some_and(|s| &text[s..at] == "@")) {
            quoted = !quoted;
        }
        if c.is_whitespace() && !(quoted && c != '\n') {
            quoted = false;
            if let Some(start) = start.take() {
                found.push(start..at);
            }
        } else if start.is_none() {
            start = Some(at);
        }
    }
    found.extend(start.map(|start| start..text.len()));
    found
}

fn file_mention(text: &str, token: Range<usize>) -> Option<FileMention> {
    const OPENING: &[char] = &['(', '[', '{', '<', '"', '\'', '`', '*'];
    const CLOSING: &[char] = &[
        ')', ']', '}', '>', '"', '\'', '`', '*', ',', ';', ':', '.', '!', '?',
    ];
    let raw = &text[token.clone()];
    let trimmed = raw.trim_start_matches(OPENING);
    let start = token.start + raw.len() - trimmed.len();
    let (ats, path) = match trimmed.strip_prefix('@') {
        Some(path) => (vec![start], path.trim_start_matches('"')),
        None => (Vec::new(), trimmed),
    };
    let path = path.trim_end_matches(CLOSING);
    // `file.rs#L10-20` attaches only those lines: it is already lean.
    if path.is_empty() || path.contains(['#', '\0', '|', '*', '<', '>']) || path.contains("://") {
        return None;
    }
    let path = without_line(path);
    LspLanguage::from_path(Path::new(path))?;
    Some(FileMention {
        path: path.to_string(),
        ats,
    })
}

/// `src/app.rs` in `src/app.rs:10:4`.
fn without_line(path: &str) -> &str {
    let mut path = path;
    for _ in 0..2 {
        match path.rsplit_once(':') {
            Some((head, line)) if !line.is_empty() && line.bytes().all(|c| c.is_ascii_digit()) => {
                path = head;
            }
            _ => break,
        }
    }
    path
}

/// Words of code letters, and whether each one is between backticks.
fn words(text: &str) -> Vec<(Range<usize>, bool)> {
    let mut found = Vec::new();
    let mut quoted = false;
    let mut start = None;
    for (at, byte) in text.bytes().enumerate() {
        if is_word_byte(byte) {
            start.get_or_insert(at);
            continue;
        }
        if let Some(start) = start.take() {
            found.push((start..at, quoted));
        }
        match byte {
            b'`' => quoted = !quoted,
            b'\n' => quoted = false,
            _ => {}
        }
    }
    found.extend(start.map(|start| (start..text.len(), quoted)));
    found
}

/// Prose has plain words; code has `snake_case`, `CamelCase`, or is marked as code.
fn is_identifier(word: &str, marked: bool) -> bool {
    if word.len() < 3
        || !word.is_ascii()
        || word.starts_with(|c: char| c.is_ascii_digit())
        || word.bytes().all(|c| c == b'_')
    {
        return false;
    }
    let snake = word.trim_matches('_').contains('_');
    let upper = word.bytes().filter(u8::is_ascii_uppercase).count();
    let inner_upper = word.bytes().skip(1).any(|c| c.is_ascii_uppercase());
    let camel = inner_upper && upper < word.len() && word.bytes().any(|c| c.is_ascii_lowercase());
    // `IDs`, `PRs` and `APIs` are prose.
    let plural = word.ends_with('s') && upper == word.len() - 1;
    marked || snake || (camel && !plural)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(text: &str) -> Vec<(String, bool)> {
        Targets::of(text)
            .files
            .into_iter()
            .map(|f| (f.path, !f.ats.is_empty()))
            .collect()
    }

    #[test]
    fn files_by_mention_and_by_path() {
        assert_eq!(
            files("Corrija @src/app.rs, veja `crates/core/src/lib.rs:10:4` e (main.go)."),
            [
                ("src/app.rs".to_string(), true),
                ("crates/core/src/lib.rs".to_string(), false),
                ("main.go".to_string(), false),
            ]
        );
        assert_eq!(
            files("@\"my folder/a b.ts\" ok"),
            [("my folder/a b.ts".to_string(), true)]
        );
        assert_eq!(files("a.rs e depois @a.rs"), [("a.rs".to_string(), true)]);
        // Only some lines, a page, an address, a document: nothing to shorten.
        assert!(files("@a.rs#L1-9 https://x.io/a.js README.md eu@site.com *.rs").is_empty());
    }

    #[test]
    fn a_mention_points_to_its_at_sign() {
        let text = "é (@src/a.rs) e @b.py, @src/a.rs";
        let files = Targets::of(text).files;
        let ats: Vec<usize> = files.iter().flat_map(|f| f.ats.clone()).collect();
        assert!(ats.iter().all(|at| text[*at..].starts_with('@')));
        assert_eq!((files.len(), ats.len()), (2, 3));
    }

    #[test]
    fn names_are_code_and_not_prose() {
        let text = "Por que `render` e load_config() falham no ContextGuard? As APIs e os IDs \
                    do GitHub vão bem em src/my_file.rs. TODO: run()";
        assert_eq!(
            Targets::of(text).names,
            ["render", "load_config", "ContextGuard", "GitHub", "run"]
        );
        assert!(Targets::of("ok, pode continuar").is_empty());
        assert!(Targets::of("/model some_name").is_empty());
        assert!(Targets::of("/review @src/a.rs").is_empty());
        assert!(Targets::of("# always read src/a.rs").is_empty());
        assert!(!Targets::of("/home/ana/a.rs is slow").is_empty());
        assert!(!Targets::of("/srv/app/main.rs tem load_config").is_empty());
    }
}
