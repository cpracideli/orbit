//! Signatures of a source file without a language server: a small scanner that knows where
//! comments, strings and blocks begin and end, for the languages Orbit has a server for.
//!
//! It is the fallback of [`super::SemanticEngine`] and also what cuts the signature text when the
//! symbols come from the language server.

use std::collections::HashMap;

use crate::lsp::LspLanguage;

/// Longest signature kept, in characters.
const MAX_SIGNATURE_CHARS: usize = 220;
/// A signature that did not end after this many bytes is cut.
const MAX_SIGNATURE_BYTES: usize = 2_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymbolKind {
    Function,
    /// Struct, class, enum, trait, interface, alias.
    Type,
    /// Holds other symbols: `impl`, `mod`, `namespace`.
    Group,
    Constant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    pub kind: SymbolKind,
    /// First and last line, 1-based.
    pub line: u32,
    pub end_line: u32,
    /// Blocks around it.
    pub depth: u8,
    /// Part of what the file offers to others, as far as the text says.
    pub public: bool,
    pub signature: String,
}

/// A source text next to a copy, of the same length, whose comments and strings are blank.
pub struct Source<'a> {
    text: &'a str,
    code: Vec<u8>,
    /// The text with only its comments blank.
    plain: String,
    language: LspLanguage,
    line_starts: Vec<usize>,
}

impl<'a> Source<'a> {
    pub fn new(text: &'a str, language: LspLanguage) -> Self {
        let mut line_starts = vec![0];
        line_starts.extend(text.match_indices('\n').map(|(at, _)| at + 1));
        let (code, plain) = blank_comments_and_strings(text.as_bytes(), language);
        Self {
            text,
            code,
            plain: String::from_utf8_lossy(&plain).into_owned(),
            language,
            line_starts,
        }
    }

    pub fn line_count(&self) -> usize {
        self.text.lines().count()
    }

    /// 1-based line of a byte offset.
    fn line_of(&self, at: usize) -> u32 {
        self.line_starts.partition_point(|start| *start <= at) as u32
    }

    /// Bytes of a 1-based line, without the line break.
    fn line_range(&self, line: u32) -> Option<(usize, usize)> {
        let index = (line as usize).checked_sub(1)?;
        let start = *self.line_starts.get(index)?;
        let end = self
            .line_starts
            .get(index + 1)
            .map_or(self.text.len(), |next| next - 1);
        Some((start, end))
    }

    /// Lines `from..=to` (1-based), at most `max` of them.
    pub fn excerpt(&self, from: u32, to: u32, max: usize) -> String {
        let skip = (from as usize).saturating_sub(1);
        let count = (to as usize).saturating_sub(skip).min(max);
        let lines: Vec<&str> = self
            .text
            .lines()
            .skip(skip)
            .take(count)
            .map(str::trim_end)
            .collect();
        lines.join("\n")
    }

    /// Column of `name` as a whole word in a 1-based line, in UTF-16 units as LSP counts.
    pub fn column_of(&self, line: u32, name: &str) -> Option<u32> {
        let (start, end) = self.line_range(line)?;
        let text = &self.text[start..end];
        let at = find_word(text, name)?;
        Some(text[..at].encode_utf16().count() as u32)
    }

    /// The declaration that starts at or after the first word of a 1-based line, on one line.
    pub fn signature_at(&self, line: u32) -> String {
        let Some((start, _)) = self.line_range(line) else {
            return String::new();
        };
        let start = self.skip_blanks(start);
        self.signature(start, self.signature_end(start))
    }

    fn skip_blanks(&self, mut at: usize) -> usize {
        while self.code.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        at
    }

    fn signature(&self, start: usize, end: usize) -> String {
        let raw = &self.plain[floor_char(&self.plain, start)..floor_char(&self.plain, end)];
        let line = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        let line = line
            .replace("( ", "(")
            .replace(", )", ")")
            .replace(",)", ")");
        let line = line.trim_end_matches(',');
        if line.chars().count() > MAX_SIGNATURE_CHARS {
            let cut: String = line.chars().take(MAX_SIGNATURE_CHARS).collect();
            format!("{}...", cut.trim_end())
        } else {
            line.to_string()
        }
    }

    /// Where the declaration that begins at `start` ends: before its body, its value or the end
    /// of the statement.
    fn signature_end(&self, start: usize) -> usize {
        let limit = self.code.len().min(start + MAX_SIGNATURE_BYTES);
        let python = self.language == LspLanguage::Python;
        let mut depth = 0i32;
        for at in start..limit {
            match self.code[at] {
                b'(' | b'[' => depth += 1,
                b')' | b']' => depth -= 1,
                b'{' if python => depth += 1,
                b'}' if python => depth -= 1,
                _ if depth > 0 => {}
                b':' if python => return at,
                b'{' | b'}' | b';' if !python => return at,
                b'=' if self.is_assignment(at) => {
                    return match self.arrow_after(at) {
                        Some(end) => end,
                        None => at,
                    };
                }
                // Go and TypeScript end a statement without a semicolon.
                b'\n' if matches!(self.language, LspLanguage::Go | LspLanguage::TypeScript) => {
                    let next = self.skip_blanks(at);
                    let goes_on = self
                        .code
                        .get(next)
                        .is_some_and(|c| matches!(c, b'{' | b'|' | b'&' | b'=' | b':' | b')'));
                    let extends = self.word_at(next).is_some_and(|w| {
                        matches!(w, "extends" | "implements") && self.code[next] != b'{'
                    });
                    if !goes_on && !extends {
                        return at;
                    }
                }
                b'\n' if python => return at,
                _ => {}
            }
        }
        limit
    }

    /// `=` that gives a value, not `==`, `=>`, `<=` or `!=`.
    fn is_assignment(&self, at: usize) -> bool {
        let before = at.checked_sub(1).map(|i| self.code[i]);
        let after = self.code.get(at + 1);
        !matches!(before, Some(b'=' | b'<' | b'>' | b'!' | b':'))
            && !matches!(after, Some(b'=' | b'>'))
    }

    /// End of `= (args) =>` in TypeScript, so an arrow function keeps its arguments.
    fn arrow_after(&self, equals: usize) -> Option<usize> {
        if self.language != LspLanguage::TypeScript {
            return None;
        }
        let start = self.skip_blanks(equals + 1);
        let starts = match self.code.get(start)? {
            b'(' | b'<' => true,
            _ => self.word_at(start) == Some("async"),
        };
        if !starts {
            return None;
        }
        let limit = self.code.len().min(start + MAX_SIGNATURE_BYTES);
        let mut depth = 0i32;
        for at in start..limit {
            match self.code[at] {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth -= 1,
                b';' if depth <= 0 => return None,
                b'=' if depth <= 0 && self.code.get(at + 1) == Some(&b'>') => return Some(at + 2),
                _ => {}
            }
        }
        None
    }

    fn word_at(&self, start: usize) -> Option<&str> {
        let end = start
            + self
                .code
                .get(start..)?
                .iter()
                .take_while(|c| is_word_byte(**c))
                .count();
        (end > start).then(|| &self.text[start..end])
    }

    /// Every declaration of the file, in order. Bodies of functions are not looked into.
    pub fn symbols(&self) -> Vec<Symbol> {
        if self.language == LspLanguage::Python {
            self.python_symbols()
        } else {
            self.block_symbols()
        }
    }

    /// Whether a 1-based line declares `name`.
    pub fn declares(&self, line: u32, name: &str) -> bool {
        let Some((start, end)) = self.line_range(line) else {
            return false;
        };
        let start = self.skip_blanks(start);
        start < end
            && self
                .declaration(start, end, true)
                .is_some_and(|d| d.name == name)
    }

    /// The masked line from `start`, up to `end`.
    fn code_text(&self, start: usize, end: usize) -> String {
        String::from_utf8_lossy(&self.code[start..end.max(start)]).into_owned()
    }

    fn declaration(&self, start: usize, end: usize, top: bool) -> Option<Declaration> {
        let line = self.code_text(start, end);
        match self.language {
            LspLanguage::Rust => rust_declaration(&line),
            LspLanguage::TypeScript => typescript_declaration(&line, top),
            LspLanguage::Go => go_declaration(&line),
            LspLanguage::Python => python_declaration(&line, top),
        }
    }

    /// Languages with `{}`.
    fn block_symbols(&self) -> Vec<Symbol> {
        let closes = matching_braces(&self.code);
        let mut symbols = Vec::new();
        // Blocks open at this point, and whether what is inside them is worth listing.
        let mut open: Vec<bool> = Vec::new();
        let mut groups: HashMap<usize, bool> = HashMap::new();
        for (index, start) in self.line_starts.iter().copied().enumerate() {
            let end = self
                .line_starts
                .get(index + 1)
                .map_or(self.code.len(), |next| next - 1);
            let first = self.skip_blanks(start);
            if first < end && open.iter().all(|listed| *listed) {
                if let Some(found) = self.declaration(first, end, open.is_empty()) {
                    let stop = self.signature_end(first);
                    let body = (self.code.get(stop) == Some(&b'{'))
                        .then_some(stop)
                        .or_else(|| self.body_after_arrow(stop));
                    let last = body
                        .and_then(|at| closes.get(&at).copied())
                        .unwrap_or_else(|| self.statement_end(stop));
                    if let (true, Some(at)) = (found.opens, body) {
                        groups.insert(at, found.name != "tests");
                    }
                    symbols.push(Symbol {
                        name: found.name,
                        kind: found.kind,
                        line: self.line_of(first),
                        end_line: self.line_of(last),
                        depth: open.len().min(u8::MAX as usize) as u8,
                        public: found.public,
                        signature: self.signature(first, stop),
                    });
                }
            }
            for (at, byte) in self.code.iter().enumerate().take(end).skip(start) {
                match byte {
                    b'{' => open.push(groups.get(&at).copied().unwrap_or(false)),
                    b'}' => {
                        open.pop();
                    }
                    _ => {}
                }
            }
        }
        symbols
    }

    fn body_after_arrow(&self, stop: usize) -> Option<usize> {
        if stop < 2 || &self.code[stop - 2..stop] != b"=>" {
            return None;
        }
        let next = self.skip_blanks(stop);
        (self.code.get(next) == Some(&b'{')).then_some(next)
    }

    /// End of a statement without a body: its `;`, or the end of the line.
    fn statement_end(&self, from: usize) -> usize {
        let mut depth = 0i32;
        for at in from..self.code.len() {
            match self.code[at] {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth -= 1,
                b';' if depth <= 0 => return at,
                b'\n' if depth <= 0 && self.language != LspLanguage::Rust => return at,
                _ => {}
            }
            if depth < 0 {
                return at;
            }
        }
        self.code.len().saturating_sub(1)
    }

    fn python_symbols(&self) -> Vec<Symbol> {
        let mut symbols: Vec<Symbol> = Vec::new();
        // Open definitions: indentation, whether it is a class and its place in `symbols`.
        let mut open: Vec<(usize, bool, usize)> = Vec::new();
        let mut last_code = 0u32;
        let mut brackets = 0i32;
        for (index, start) in self.line_starts.iter().copied().enumerate() {
            let line = index as u32 + 1;
            let end = self
                .line_starts
                .get(index + 1)
                .map_or(self.code.len(), |next| next - 1);
            let continued = brackets > 0;
            for byte in &self.code[start..end] {
                match byte {
                    b'(' | b'[' | b'{' => brackets += 1,
                    b')' | b']' | b'}' => brackets -= 1,
                    _ => {}
                }
            }
            let first = self.skip_blanks(start);
            if first >= end {
                // Blank, a comment, or the inside of a long string, which belongs to its block.
                if !self.text[start..end].trim().is_empty()
                    && !self.text[start..end].trim_start().starts_with('#')
                {
                    last_code = line;
                }
                continue;
            }
            if continued {
                last_code = line;
                continue;
            }
            let indent = first - start;
            while let Some((_, _, at)) = open.pop_if(|(open_indent, _, _)| *open_indent >= indent) {
                symbols[at].end_line = last_code.max(symbols[at].line);
            }
            last_code = line;
            if !open.iter().all(|(_, class, _)| *class) {
                continue;
            }
            let Some(found) = self.declaration(first, end, open.is_empty()) else {
                continue;
            };
            if found.kind != SymbolKind::Constant {
                open.push((indent, found.opens, symbols.len()));
            }
            symbols.push(Symbol {
                name: found.name,
                kind: found.kind,
                line,
                end_line: line,
                depth: (open.len() - usize::from(found.kind != SymbolKind::Constant)) as u8,
                public: found.public,
                signature: self.signature(first, self.signature_end(first)),
            });
        }
        for (_, _, at) in open {
            symbols[at].end_line = last_code.max(symbols[at].line);
        }
        symbols
    }
}

struct Declaration {
    name: String,
    kind: SymbolKind,
    public: bool,
    /// What is inside its block is listed too.
    opens: bool,
}

fn declaration(name: &str, kind: SymbolKind, public: bool, opens: bool) -> Option<Declaration> {
    let valid = name
        .bytes()
        .next()
        .is_some_and(|c| !c.is_ascii_digit() && is_word_byte(c));
    valid.then(|| Declaration {
        name: name.to_string(),
        kind,
        public,
        opens,
    })
}

/// The first word of `line` and the rest of it.
fn take_word(line: &str) -> (&str, &str) {
    let line = line.trim_start();
    let end = line
        .bytes()
        .position(|c| !is_word_byte(c))
        .unwrap_or(line.len());
    line.split_at(end)
}

fn rust_declaration(line: &str) -> Option<Declaration> {
    let mut rest = line;
    let mut public = false;
    loop {
        let (word, after) = take_word(rest);
        match word {
            "pub" => {
                public = true;
                let after = after.trim_start();
                rest = match after.strip_prefix('(') {
                    Some(scope) => scope.split_once(')')?.1,
                    None => after,
                };
            }
            "async" | "unsafe" | "default" => rest = after,
            // The name of the ABI is a string, so it is blank here.
            "extern" => rest = after,
            "const" if matches!(take_word(after).0, "fn" | "unsafe" | "async" | "extern") => {
                rest = after;
            }
            "fn" => {
                return declaration(take_word(after).0, SymbolKind::Function, public, false);
            }
            "struct" | "enum" | "union" | "type" => {
                return declaration(take_word(after).0, SymbolKind::Type, public, false);
            }
            "trait" => return declaration(take_word(after).0, SymbolKind::Type, public, true),
            "mod" => return declaration(take_word(after).0, SymbolKind::Group, public, true),
            "impl" => return declaration(impl_type(after)?, SymbolKind::Group, true, true),
            "const" | "static" => {
                let (name, after) = take_word(after);
                let name = if name == "mut" {
                    take_word(after).0
                } else {
                    name
                };
                return declaration(name, SymbolKind::Constant, public, false);
            }
            "macro_rules" => {
                let name = take_word(after.trim_start().strip_prefix('!')?).0;
                return declaration(name, SymbolKind::Function, public, false);
            }
            _ => return None,
        }
    }
}

/// `Type` in `<T: X> Trait for path::Type<T> {`.
fn impl_type(rest: &str) -> Option<&str> {
    let mut rest = rest.trim_start();
    if rest.starts_with('<') {
        let mut depth = 0i32;
        let end = rest.char_indices().find_map(|(at, c)| {
            match c {
                '<' => depth += 1,
                '>' if !rest[..at].ends_with('-') => depth -= 1,
                _ => {}
            }
            (depth == 0).then_some(at + 1)
        })?;
        rest = &rest[end..];
    }
    let target = rest.split_once(" for ").map_or(rest, |(_, target)| target);
    let path = target
        .trim_start_matches(|c: char| !c.is_alphanumeric() && c != '_')
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == ':'))
        .next()?;
    path.rsplit("::").next().filter(|name| !name.is_empty())
}

fn typescript_declaration(line: &str, top: bool) -> Option<Declaration> {
    let mut rest = line;
    let mut public = !top;
    loop {
        let (word, after) = take_word(rest);
        match word {
            "export" => {
                public = true;
                rest = after;
            }
            "default" | "declare" | "abstract" | "async" | "public" | "static" | "readonly"
            | "override" | "get" | "set"
                if after.starts_with(char::is_whitespace) =>
            {
                rest = after;
            }
            "private" | "protected" if after.starts_with(char::is_whitespace) => {
                public = false;
                rest = after;
            }
            "function" => {
                let after = after.trim_start().trim_start_matches('*');
                return declaration(take_word(after).0, SymbolKind::Function, public, false);
            }
            "class" => return declaration(take_word(after).0, SymbolKind::Type, public, true),
            "interface" | "enum" => {
                return declaration(take_word(after).0, SymbolKind::Type, public, false);
            }
            "namespace" | "module" => {
                return declaration(take_word(after).0, SymbolKind::Group, public, true);
            }
            "type" if after.starts_with(char::is_whitespace) => {
                return declaration(take_word(after).0, SymbolKind::Type, public, false);
            }
            "const" | "let" | "var" if top => {
                let (name, after) = take_word(after);
                if name == "enum" {
                    return declaration(take_word(after).0, SymbolKind::Type, public, false);
                }
                let value = after.split_once('=').map_or("", |(_, v)| v).trim_start();
                let function = value.starts_with('(')
                    || value.starts_with("async")
                    || value.starts_with("function")
                    || value.contains("=>");
                let kind = if function {
                    SymbolKind::Function
                } else {
                    SymbolKind::Constant
                };
                // Variables that stay in the file say little about it.
                return (function || public)
                    .then(|| declaration(name, kind, public, false))
                    .flatten();
            }
            "" => {
                // `#private()` and `*generator()` members.
                rest = rest.trim_start().strip_prefix(['#', '*'])?;
                public = false;
            }
            "if" | "for" | "while" | "switch" | "catch" | "return" | "super" | "do" | "else"
            | "try" | "throw" | "new" | "await" | "import" => return None,
            name if !top => {
                let after = after.trim_start();
                let method = after.starts_with('(') || after.starts_with('<');
                let arrow = after.contains("=>") && after.contains('=');
                return (method || arrow)
                    .then(|| declaration(name, SymbolKind::Function, public, false))
                    .flatten();
            }
            _ => return None,
        }
    }
}

fn go_declaration(line: &str) -> Option<Declaration> {
    let exported = |name: &str| name.starts_with(|c: char| c.is_uppercase());
    let (word, after) = take_word(line);
    let (kind, name) = match word {
        "func" => {
            let after = after.trim_start();
            let after = match after.strip_prefix('(') {
                Some(receiver) => receiver.split_once(')')?.1,
                None => after,
            };
            (SymbolKind::Function, take_word(after).0)
        }
        "type" => (SymbolKind::Type, take_word(after).0),
        "const" | "var" => (SymbolKind::Constant, take_word(after).0),
        _ => return None,
    };
    declaration(name, kind, exported(name), false)
}

fn python_declaration(line: &str, top: bool) -> Option<Declaration> {
    let (word, after) = take_word(line);
    let public = |name: &str| !name.starts_with('_') || name.starts_with("__");
    match word {
        "async" => python_declaration(after, top).filter(|d| d.kind == SymbolKind::Function),
        "def" => {
            let name = take_word(after).0;
            declaration(name, SymbolKind::Function, public(name), false)
        }
        "class" => {
            let name = take_word(after).0;
            declaration(name, SymbolKind::Type, public(name), true)
        }
        name if top && name.len() > 1 && name.bytes().all(|c| !c.is_ascii_lowercase()) => {
            let after = after.trim_start();
            let assigned =
                after.starts_with(':') || (after.starts_with('=') && !after.starts_with("=="));
            assigned
                .then(|| declaration(name, SymbolKind::Constant, public(name), false))
                .flatten()
        }
        _ => None,
    }
}

pub(super) fn is_word_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80
}

/// Byte offset of `word` in `text`, not as part of a longer name.
pub(super) fn find_word(text: &str, word: &str) -> Option<usize> {
    if word.is_empty() {
        return None;
    }
    let bytes = text.as_bytes();
    text.match_indices(word).map(|(at, _)| at).find(|at| {
        let before = at.checked_sub(1).map(|i| bytes[i]);
        let after = bytes.get(at + word.len());
        !before.is_some_and(is_word_byte) && !after.is_some_and(|c| is_word_byte(*c))
    })
}

fn floor_char(text: &str, mut at: usize) -> usize {
    at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// Where each `{` closes.
fn matching_braces(code: &[u8]) -> HashMap<usize, usize> {
    let mut open = Vec::new();
    let mut closes = HashMap::new();
    for (at, c) in code.iter().enumerate() {
        match c {
            b'{' => open.push(at),
            b'}' => {
                if let Some(start) = open.pop() {
                    closes.insert(start, at);
                }
            }
            _ => {}
        }
    }
    closes
}

/// The text with comments and strings turned into spaces, and with only the comments. Line breaks stay, so
/// every offset still points to the same line and column.
fn blank_comments_and_strings(text: &[u8], language: LspLanguage) -> (Vec<u8>, Vec<u8>) {
    let mut code = text.to_vec();
    let mut plain = text.to_vec();
    let mut at = 0;
    while at < text.len() {
        let end = skip_token(text, at, language);
        if end > at {
            let blank = |bytes: &mut [u8]| {
                for byte in bytes.iter_mut().filter(|byte| **byte != b'\n') {
                    *byte = b' ';
                }
            };
            blank(&mut code[at..end]);
            if text[at] == b'#' || text[at..].starts_with(b"//") || text[at..].starts_with(b"/*") {
                blank(&mut plain[at..end]);
            }
            at = end;
        } else {
            at += 1;
        }
    }
    (code, plain)
}

/// End of the comment or string that starts at `at`, or `at` when none does.
fn skip_token(text: &[u8], at: usize, language: LspLanguage) -> usize {
    let rest = &text[at..];
    let to_line_end = || at + rest.iter().position(|c| *c == b'\n').unwrap_or(rest.len());
    if language == LspLanguage::Python {
        return match rest[0] {
            b'#' => to_line_end(),
            quote @ (b'"' | b'\'') => {
                let triple = [quote; 3];
                if rest.starts_with(&triple) {
                    closing(text, at + 3, &triple, true)
                } else {
                    quoted(text, at, quote)
                }
            }
            _ => at,
        };
    }
    if rest.starts_with(b"//") {
        return to_line_end();
    }
    if rest.starts_with(b"/*") {
        return block_comment(text, at, language == LspLanguage::Rust);
    }
    match (language, rest[0]) {
        (LspLanguage::Rust, b'r') if !at.checked_sub(1).is_some_and(|i| is_name_byte(text[i])) => {
            let hashes = rest[1..].iter().take_while(|c| **c == b'#').count();
            if rest.get(1 + hashes) != Some(&b'"') {
                return at;
            }
            let mut end = vec![b'"'];
            end.extend(std::iter::repeat_n(b'#', hashes));
            closing(text, at + 2 + hashes, &end, false)
        }
        // A lifetime (`'a`) is not a character.
        (LspLanguage::Rust, b'\'') => match rest.get(1) {
            Some(b'\\') => quoted(text, at, b'\''),
            Some(first) => {
                let len = utf8_len(*first);
                if rest.get(1 + len) == Some(&b'\'') {
                    at + len + 2
                } else {
                    at
                }
            }
            None => at,
        },
        (LspLanguage::Go, b'`') => closing(text, at + 1, b"`", false),
        (LspLanguage::TypeScript, b'`') => template(text, at),
        (LspLanguage::TypeScript, b'/') if regex_starts(text, at) => regex_end(text, at),
        (LspLanguage::Go | LspLanguage::TypeScript, b'\'') => quoted(text, at, b'\''),
        // Strings of Rust may span lines.
        (LspLanguage::Rust, b'"') => closing(text, at + 1, b"\"", true),
        (_, b'"') => quoted(text, at, b'"'),
        _ => at,
    }
}

fn is_name_byte(c: u8) -> bool {
    // `br"..."` is a raw string too.
    is_word_byte(c) && c != b'b'
}

fn utf8_len(first: u8) -> usize {
    match first {
        0..=0x7f => 1,
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        _ => 4,
    }
}

/// After the first `end` from `from`, skipping `\x` when `escapes`.
fn closing(text: &[u8], from: usize, end: &[u8], escapes: bool) -> usize {
    let mut at = from;
    while at < text.len() {
        if escapes && text[at] == b'\\' {
            at += 2;
        } else if text[at..].starts_with(end) {
            return at + end.len();
        } else {
            at += 1;
        }
    }
    text.len()
}

/// A string that ends at its quote or, if somebody forgot it, at the end of the line.
fn quoted(text: &[u8], start: usize, quote: u8) -> usize {
    let mut at = start + 1;
    while at < text.len() {
        match text[at] {
            b'\\' => at += 2,
            b'\n' => return at,
            c if c == quote => return at + 1,
            _ => at += 1,
        }
    }
    text.len()
}

fn block_comment(text: &[u8], start: usize, nested: bool) -> usize {
    let mut depth = 1;
    let mut at = start + 2;
    while at < text.len() {
        if text[at..].starts_with(b"*/") {
            depth -= 1;
            at += 2;
            if depth == 0 {
                return at;
            }
        } else if nested && text[at..].starts_with(b"/*") {
            depth += 1;
            at += 2;
        } else {
            at += 1;
        }
    }
    text.len()
}

/// A template string of TypeScript, with what is inside its `${}`.
fn template(text: &[u8], start: usize) -> usize {
    let mut at = start + 1;
    while at < text.len() {
        match text[at] {
            b'\\' => at += 2,
            b'`' => return at + 1,
            b'$' if text.get(at + 1) == Some(&b'{') => {
                let mut depth = 1;
                at += 2;
                while at < text.len() && depth > 0 {
                    let end = skip_token(text, at, LspLanguage::TypeScript);
                    if end > at {
                        at = end;
                        continue;
                    }
                    match text[at] {
                        b'{' => depth += 1,
                        b'}' => depth -= 1,
                        _ => {}
                    }
                    at += 1;
                }
            }
            _ => at += 1,
        }
    }
    text.len()
}

/// `/` opens a regular expression where a value can start, and divides everywhere else.
fn regex_starts(text: &[u8], at: usize) -> bool {
    let before = text[..at].iter().rposition(|c| !c.is_ascii_whitespace());
    let Some(before) = before else {
        return true;
    };
    if matches!(
        text[before],
        b'(' | b'=' | b',' | b':' | b'[' | b'!' | b'&' | b'|' | b'?' | b'{' | b';'
    ) {
        return true;
    }
    let word = text[..=before]
        .iter()
        .rposition(|c| !is_word_byte(*c))
        .map_or(0, |i| i + 1);
    matches!(&text[word..=before], b"return" | b"typeof" | b"case")
}

fn regex_end(text: &[u8], start: usize) -> usize {
    let mut at = start + 1;
    let mut class = false;
    while at < text.len() {
        match text[at] {
            b'\\' => at += 1,
            b'\n' => return start,
            b'[' => class = true,
            b']' => class = false,
            b'/' if !class => return at + 1,
            _ => {}
        }
        at += 1;
    }
    start
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outline(text: &str, language: LspLanguage) -> Vec<String> {
        Source::new(text, language)
            .symbols()
            .iter()
            .map(|s| {
                format!(
                    "{}-{} {}{}",
                    s.line,
                    s.end_line,
                    "  ".repeat(s.depth.into()),
                    s.signature
                )
            })
            .collect()
    }

    #[test]
    fn rust_signatures_skip_bodies_strings_and_test_modules() {
        let text = r##"//! fn not_this() {}
use std::fmt;
pub const LIMIT: usize = 3;
/* struct Neither { */
#[derive(Debug)]
pub struct Config<'a> {
    pub name: &'a str,
}
impl<'a, T: Fn() -> u8> fmt::Display for Config<'a> {
    // a brace in a string: "}"
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let open = '{';
        fn inner() {}
        write!(f, r#"fn fake() { "#)
    }
    pub(crate) async fn load(
        path: &str, // where from
        deep: bool,
    ) -> Result<Self, String>
    where
        T: Copy,
    {
        todo!()
    }
}
trait Shape {
    fn area(&self) -> f64;
}
macro_rules! twice { ($x:expr) => { $x; $x } }
#[cfg(test)]
mod tests {
    #[test]
    fn hidden() {}
}
"##;
        assert_eq!(
            outline(text, LspLanguage::Rust),
            [
                "3-3 pub const LIMIT: usize",
                "6-8 pub struct Config<'a>",
                "9-25 impl<'a, T: Fn() -> u8> fmt::Display for Config<'a>",
                "11-15   fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result",
                "16-24   pub(crate) async fn load(path: &str, deep: bool) -> Result<Self, String> where T: Copy",
                "26-28 trait Shape",
                "27-27   fn area(&self) -> f64",
                "29-29 macro_rules! twice",
                "31-34 mod tests",
            ]
        );
        let source = Source::new(text, LspLanguage::Rust);
        let config = source.symbols().into_iter().find(|s| s.line == 9).unwrap();
        assert_eq!(
            (config.name.as_str(), config.kind),
            ("Config", SymbolKind::Group)
        );
        assert!(source.declares(16, "load") && !source.declares(16, "path"));
        assert_eq!(source.column_of(16, "load"), Some(24));
    }

    #[test]
    fn typescript_classes_arrows_and_templates() {
        let text = "import { x } from './x';\n\
export const sum = (a: number, b: number): number => a + b;\n\
const local = 3;\n\
const helper = async (id: string) => {\n  return `${id} } { ${`nested ${id}`}`;\n};\n\
export default class Store extends Base {\n\
  private cache = /[{]\\//.test('x');\n\
  constructor(readonly api: Api) { super(); }\n\
  async load(id: string): Promise<Item> {\n    if (id) { return this.api.get(id); }\n  }\n\
  onClick = (e: Event) => { this.load('{'); };\n\
}\n\
export interface Item { id: string }\n\
export type Id = Item['id'];\n";
        assert_eq!(
            outline(text, LspLanguage::TypeScript),
            [
                "2-2 export const sum = (a: number, b: number): number =>",
                "4-6 const helper = async (id: string) =>",
                "7-14 export default class Store extends Base",
                "9-9   constructor(readonly api: Api)",
                "10-12   async load(id: string): Promise<Item>",
                "13-13   onClick = (e: Event) =>",
                "15-15 export interface Item",
                "16-16 export type Id",
            ]
        );
    }

    #[test]
    fn python_blocks_end_with_their_indentation() {
        let text = "\"\"\"def fake():\n\"\"\"\nMAX_ITEMS = 3\nname = 1\n\n\
class Repo(Base):\n    \"\"\"Docs.\n\nmore\n    \"\"\"\n\n    def get(\n        self,\n        key: str = \":\",\n    ) -> dict[str, int]:\n        def inner():\n            pass\n        return {}\n\n\
\x20   async def _close(self): ...\n\n\n# note\ndef main():\n    pass\n";
        assert_eq!(
            outline(text, LspLanguage::Python),
            [
                "3-3 MAX_ITEMS",
                "6-20 class Repo(Base)",
                "12-18   def get(self, key: str = \":\") -> dict[str, int]",
                "20-20   async def _close(self)",
                "24-25 def main()",
            ]
        );
    }

    #[test]
    fn go_methods_and_types() {
        let text = "package main\n\nconst Limit = 3\n\ntype Store struct {\n\titems map[string]int\n}\n\n\
func (s *Store) Get(key string, any interface{}) (int, error) {\n\traw := `}`\n\treturn 0, nil\n}\n\nfunc main() {\n}\n";
        assert_eq!(
            outline(text, LspLanguage::Go),
            [
                "3-3 const Limit",
                "5-7 type Store struct",
                "9-12 func (s *Store) Get(key string, any interface{}) (int, error)",
                "14-15 func main()",
            ]
        );
        let source = Source::new(text, LspLanguage::Go);
        assert!(source.symbols()[2].public && !source.symbols()[3].public);
    }

    #[test]
    fn broken_or_odd_files_never_panic() {
        let samples = [
            "",
            "\n",
            "fn",
            "fn (",
            "}}}} fn a() {",
            "impl",
            "impl<",
            "'",
            "\"",
            "r#\"",
            "`${",
            "class",
            "def é(ç): \"",
            "func (",
            "/*",
            "/",
            "é{'",
            "export const",
            "'\\",
            "\"\\",
        ];
        for text in samples {
            for language in LspLanguage::ALL {
                let source = Source::new(text, language);
                let _ = source.symbols();
                let _ = source.signature_at(1);
                let _ = source.excerpt(1, 9, 9);
                assert!(!source.declares(9, "x"));
            }
        }
    }
}
