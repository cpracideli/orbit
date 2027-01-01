//! Keeps the modules of a Deno plugin inside its folder.
//!
//! Deno loads what a module imports statically, and `import()` of a plain string, without asking
//! for read access. A file outside the plugin folder would run, or be read as JSON or text, and
//! the approved hash does not cover it. A computed `import()`, `require` and workers do need read
//! access, which Orbit never grants, so they are not looked at.
//!
//! This is not a JavaScript parser. Whether a piece of text is code, a comment or a string depends
//! on everything before it, and a wrong guess would let an import through. So anything that reads
//! as an import counts, also in a comment or a string.

use std::collections::HashSet;
use std::str::Chars;

/// How many times over the text of a module may be read. Ordinary code stays below one; text made
/// to start the reading over at every byte is refused instead of hanging Orbit.
const MAX_PASSES: usize = 32;
/// How much of an import is shown in an error.
const SHOWN_CHARS: usize = 80;

/// Follows the local imports of `entry`, and refuses one that is not a file of the plugin.
///
/// Paths are relative to the plugin folder, with forward slashes. Only a path that `is_file`
/// accepts, which has to be one of the files that were hashed, is read.
pub(crate) fn check(
    entry: &str,
    is_file: impl Fn(&str) -> bool,
    read: impl Fn(&str) -> Result<Vec<u8>, String>,
) -> Result<(), String> {
    let mut seen = HashSet::from([entry.to_string()]);
    let mut pending = vec![entry.to_string()];
    while let Some(module) = pending.pop() {
        let kind = match kind(&module) {
            // Deno runs an entry of almost any extension as a script.
            Kind::Data if module == entry => Kind::Script,
            Kind::Data => continue,
            kind => kind,
        };
        let bytes = read(&module)?;
        let imports = if kind == Kind::Wasm {
            wasm_imports(&bytes)
                .ok_or_else(|| format!("{module} is not a WebAssembly module Orbit can check"))?
                .into_iter()
                .map(|specifier| (module.clone(), specifier))
                .collect()
        } else {
            script_imports(&module, &bytes)?
        };
        for (place, specifier) in imports {
            let reason = match resolve(&module, &specifier) {
                Target::Elsewhere => continue,
                Target::Local(target) if seen.contains(&target) => continue,
                Target::Local(target) if is_file(&target) => {
                    seen.insert(target.clone());
                    pending.push(target);
                    continue;
                }
                Target::Local(_) => "which is not a file of the plugin folder",
                Target::Outside => "which is outside the plugin folder",
                Target::Refused => {
                    "but a plugin may only import its own files, by a plain relative path"
                }
            };
            let shown: String = specifier.chars().take(SHOWN_CHARS).collect();
            let cut = if shown == specifier { "" } else { "..." };
            return Err(format!("{place} imports {shown:?}{cut}, {reason}"));
        }
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Script,
    Wasm,
    /// Deno imports it only as JSON or text, never as code.
    Data,
}

fn kind(path: &str) -> Kind {
    let name = path.rsplit('/').next().unwrap_or(path);
    let extension = name.rsplit_once('.').map_or("", |(_, e)| e);
    match extension.to_ascii_lowercase().as_str() {
        "" | "js" | "mjs" | "cjs" | "jsx" | "ts" | "mts" | "cts" | "tsx" => Kind::Script,
        "wasm" => Kind::Wasm,
        _ => Kind::Data,
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Target {
    /// A path in the plugin folder. It may not exist.
    Local(String),
    /// Built into Deno, or refused by it with the flags Orbit uses: remote and npm modules, and
    /// names that only an import map would give a meaning to.
    Elsewhere,
    Outside,
    /// Code inside the specifier itself, which may import any file, or a path that does not say
    /// plainly where it leads.
    Refused,
}

/// Where Deno looks for `specifier` when `module` imports it.
fn resolve(module: &str, specifier: &str) -> Target {
    if specifier.starts_with('/') {
        return Target::Outside;
    }
    if !specifier.starts_with("./") && !specifier.starts_with("../") {
        // A URL is read without the spaces around it, and without tabs and line ends.
        let url: String = specifier
            .trim_matches(|c| c <= ' ')
            .chars()
            .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
            .collect();
        let scheme = url.split_once(':').map(|(s, _)| s.to_ascii_lowercase());
        return match scheme.as_deref() {
            Some("file") => Target::Outside,
            Some("data" | "blob") => Target::Refused,
            _ => Target::Elsewhere,
        };
    }
    let path = specifier.split(['?', '#']).next().unwrap_or_default();
    // In a URL `\` separates folders, `%2e%2e` is `..` and a line end inside `..` vanishes.
    if path.contains(|c: char| matches!(c, '\\' | '%') || c.is_control()) {
        return Target::Refused;
    }
    let mut parts: Vec<&str> = module.split('/').collect();
    parts.pop();
    for part in path.split('/') {
        match part {
            "." => {}
            ".." if parts.pop().is_none() => return Target::Outside,
            ".." => {}
            part => parts.push(part),
        }
    }
    Target::Local(parts.join("/"))
}

/// What a script imports, each with its place.
fn script_imports(module: &str, bytes: &[u8]) -> Result<Vec<(String, String)>, String> {
    // Deno also reads UTF-16, where nothing below would be found.
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        return Err(format!("{module} is not UTF-8 text"));
    }
    let source = String::from_utf8_lossy(bytes);
    let mut left_to_read = source.len().saturating_mul(MAX_PASSES);
    let mut found = Vec::new();
    let (mut line, mut counted) = (1, 0);
    for (at, _) in source.match_indices(['f', 'i', '@']) {
        let rest = &source[at..];
        let (specifier, after) = if let Some(after) = rest.strip_prefix("from") {
            after_from(after)
        } else if let Some(after) = rest.strip_prefix("import") {
            after_import(after)
        } else {
            jsx_source(rest)
        };
        left_to_read = left_to_read
            .checked_sub(rest.len() - after.len())
            .ok_or_else(|| format!("{module} is too complex to check what it imports"))?;
        let Some(specifier) = specifier else {
            continue;
        };
        let in_a_name = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '$');
        if source[..at].ends_with(in_a_name) {
            continue;
        }
        line += source[counted..at].matches('\n').count();
        counted = at;
        found.push((format!("{module}:{line}"), specifier));
    }
    Ok(found)
}

// Each of these returns the specifier, if there is one, and the text it did not read.

/// `from "x"`, which ends every `import` and `export` that names something.
fn after_from(after: &str) -> (Option<String>, &str) {
    string(skip_blank(after), &['"', '\''])
}

/// `import "x"`, `import("x")`, `import.defer("x")` and `import.source("x")`.
fn after_import(after: &str) -> (Option<String>, &str) {
    let mut rest = skip_blank(after);
    if let Some(phase) = rest.strip_prefix('.') {
        let name = skip_blank(phase);
        rest = skip_blank(name.trim_start_matches(|c: char| c.is_ascii_alphanumeric()));
    }
    let Some(argument) = rest.strip_prefix('(') else {
        return string(rest, &['"', '\'']);
    };
    let (specifier, rest) = string(skip_blank(argument), &['"', '\'', '`']);
    let rest = skip_blank(rest);
    // Anything else is computed, as in `import("./" + name)`.
    let plain = rest.starts_with([')', ',']);
    (specifier.filter(|_| plain), rest)
}

/// `@jsxImportSource x`, which in a comment makes JSX import `x/jsx-runtime`.
fn jsx_source(rest: &str) -> (Option<String>, &str) {
    const PRAGMA: &str = "@jsxImportSource";
    let Some((_, after)) = rest
        .split_at_checked(PRAGMA.len())
        .filter(|(name, after)| name.eq_ignore_ascii_case(PRAGMA) && after.starts_with(is_blank))
    else {
        return (None, rest);
    };
    let value = after.trim_start_matches(is_blank);
    let end = value.find(char::is_whitespace).unwrap_or(value.len());
    let source = &value[..end];
    let source = source.split_once("*/").map_or(source, |(source, _)| source);
    (Some(format!("{source}/jsx-runtime")), &value[end..])
}

/// Deno skips more than the white space of the standard, such as U+200B. Nothing but ASCII can
/// stand between an import and its string, so every other character is skipped.
fn is_blank(c: char) -> bool {
    !c.is_ascii_graphic()
}

/// Skips white space and comments.
fn skip_blank(mut rest: &str) -> &str {
    loop {
        rest = rest.trim_start_matches(is_blank);
        if let Some(comment) = rest.strip_prefix("/*") {
            rest = comment.split_once("*/").map_or("", |(_, after)| after);
        } else if let Some(comment) = rest.strip_prefix("//") {
            let end = comment.find(['\n', '\r', '\u{2028}', '\u{2029}']);
            rest = &comment[end.unwrap_or(comment.len())..];
        } else {
            return rest;
        }
    }
}

/// The value of the string that `rest` opens with one of `quotes`.
fn string<'a>(rest: &'a str, quotes: &[char]) -> (Option<String>, &'a str) {
    let mut chars = rest.chars();
    let Some(quote) = chars.next().filter(|c| quotes.contains(c)) else {
        return (None, rest);
    };
    let mut value = String::new();
    while let Some(c) = chars.next() {
        match c {
            c if c == quote => return (Some(value), chars.as_str()),
            // Not a string: an apostrophe in a comment, for example.
            '\n' | '\r' if quote != '`' => break,
            // A computed template.
            '$' if quote == '`' && chars.as_str().starts_with('{') => break,
            '\\' => value.extend(escape(&mut chars)),
            c => value.push(c),
        }
    }
    (None, chars.as_str())
}

/// The character after a `\`, or `None` for a line that goes on. What is not a character, such as
/// half of a surrogate pair, becomes U+FFFD and matches no file.
fn escape(chars: &mut Chars) -> Option<char> {
    let code = match chars.clone().next()? {
        // Octal, which scripts that are not modules still accept.
        '0'..='3' => digits(chars, 8, 3),
        '4'..='7' => digits(chars, 8, 2),
        _ => match chars.next()? {
            'x' => digits(chars, 16, 2),
            'u' if chars.as_str().starts_with('{') => {
                chars.next();
                digits(chars, 16, usize::MAX).filter(|_| chars.next() == Some('}'))
            }
            'u' => digits(chars, 16, 4),
            '\r' => {
                if chars.as_str().starts_with('\n') {
                    chars.next();
                }
                return None;
            }
            '\n' | '\u{2028}' | '\u{2029}' => return None,
            'n' => Some(0x0a),
            't' => Some(0x09),
            'r' => Some(0x0d),
            'b' => Some(0x08),
            'f' => Some(0x0c),
            'v' => Some(0x0b),
            c => Some(c.into()),
        },
    };
    Some(code.and_then(char::from_u32).unwrap_or('\u{fffd}'))
}

/// The number that up to `max` digits spell.
fn digits(chars: &mut Chars, radix: u32, max: usize) -> Option<u32> {
    let text = chars.as_str();
    let is_digit = |b: &u8| char::from(*b).is_digit(radix);
    let length = text.bytes().take(max).take_while(is_digit).count();
    *chars = text[length..].chars();
    u32::from_str_radix(&text[..length], radix).ok()
}

/// The modules a WebAssembly module imports from. Deno resolves them like those of a script.
/// `None` for a file with anything unknown in its import section.
fn wasm_imports(bytes: &[u8]) -> Option<Vec<String>> {
    let mut module = Wasm(bytes.strip_prefix(b"\0asm\x01\0\0\0")?);
    let mut found = Vec::new();
    while !module.0.is_empty() {
        let id = module.byte()?;
        let mut section = Wasm(module.vector()?);
        if id != 2 {
            continue;
        }
        for _ in 0..section.number()? {
            let name = section.vector()?;
            found.push(std::str::from_utf8(name).ok()?.to_string());
            section.vector()?;
            match section.byte()? {
                0 => drop(section.number()?),
                1 => {
                    section.value_type()?;
                    section.limits()?;
                }
                2 => section.limits()?,
                3 => {
                    section.value_type()?;
                    section.byte()?;
                }
                4 => {
                    section.byte()?;
                    section.number()?;
                }
                _ => return None,
            }
        }
        if !section.0.is_empty() {
            return None;
        }
    }
    Some(found)
}

struct Wasm<'a>(&'a [u8]);

impl<'a> Wasm<'a> {
    fn byte(&mut self) -> Option<u8> {
        let (first, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(*first)
    }

    /// An unsigned LEB128 number.
    fn number(&mut self) -> Option<u64> {
        let mut value = 0;
        for shift in (0..64).step_by(7) {
            let byte = self.byte()?;
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Some(value);
            }
        }
        None
    }

    /// Bytes after their length.
    fn vector(&mut self) -> Option<&'a [u8]> {
        let length = usize::try_from(self.number()?).ok()?;
        let (vector, rest) = self.0.split_at_checked(length)?;
        self.0 = rest;
        Some(vector)
    }

    fn value_type(&mut self) -> Option<()> {
        // A reference to a given heap type has the type after it.
        if matches!(self.byte()?, 0x63 | 0x64) {
            self.number()?;
        }
        Some(())
    }

    fn limits(&mut self) -> Option<()> {
        let flags = self.byte()?;
        self.number()?;
        // A maximum, and the size of a page.
        for flag in [0x01, 0x08] {
            if flags & flag != 0 {
                self.number()?;
            }
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(files: &[(&str, &[u8])]) -> Result<(), String> {
        let find = |path: &str| files.iter().find(|(name, _)| *name == path);
        check(
            files[0].0,
            |path| find(path).is_some(),
            |path| Ok(find(path).unwrap().1.to_vec()),
        )
    }

    /// Checks `code` as `main.ts`, next to `lib/a.ts` and `data.json`.
    fn main(code: &str) -> Result<(), String> {
        run(&[
            ("main.ts", code.as_bytes()),
            ("lib/a.ts", b"export {};"),
            ("data.json", b"{}"),
        ])
    }

    #[test]
    fn refuses_every_way_to_leave_the_folder() {
        // Deno 2.9.10 loads each of these without read access.
        for code in [
            r#"import "../x.ts";"#,
            r#"import x from '../x.ts'"#,
            r#"import{a}from"../x.ts""#,
            r#"import * as x from "./lib/../../x.ts";"#,
            r#"import defer * as x from "../x.ts";"#,
            r#"import x, { "a b" as y } from "../x.ts";"#,
            r#"export * from "../x.ts";"#,
            r#"export * as "from" from "../x.ts";"#,
            r#"export { a } from "../x.ts";"#,
            r#"import s from "../x.json" with { type: "json" };"#,
            r#"import s from "../x" with { type: "text" };"#,
            r#"import "/etc/x.ts";"#,
            r#"import "file:///etc/x.ts";"#,
            "import ' FI\\tLE:///etc/x.ts';",
            r#"import "../x.ts?a#b";"#,
            r#"import "./lib/%23/../../../x.ts";"#,
            r#"import ".//../../x.ts";"#,
            r#"await import("../x.ts");"#,
            r#"await import(`../x.ts`, { with: {} });"#,
            r#"await import . defer ( /* a */ "../x.ts" /* b */ );"#,
            r#"const x = `${await import("../x.ts")}`;"#,
            r#"const x = [...import("../x.ts")];"#,
            "import /* \" */ // '\n '../x.ts';",
            "import // a\r'../x.ts';",
            "import\u{2028}'../x.ts';",
            "import\u{200b}'../x.ts';",
            r#"import "\x2e\u002e\u{2f}x.ts";"#,
            r#"import("\56./x.ts");"#,
            "import '..\\\n/x.ts';",
            "import '..\\\r\n/x.ts';",
            "\u{feff}import '../x.ts';",
            "/** @jsxImportSource ../x.ts?a= */",
            "/** @jsxImportSource\u{a0}../out*/",
        ] {
            let error = main(code).unwrap_err();
            assert!(
                error.ends_with("which is outside the plugin folder")
                    || error.ends_with("by a plain relative path"),
                "{code}: {error}"
            );
        }
    }

    #[test]
    fn refuses_paths_that_hide_where_they_lead() {
        for specifier in [
            r"./%2e%2e/x.ts",
            r"./lib%2f..%2f..%2fx.ts",
            r"./..\\x.ts",
            r"./\t../x.ts",
            r"./.\n./x.ts",
            r"./lib/a.ts\0",
            r"data:text/javascript,import 'file:///etc/x.ts'",
            r"DATA:text/javascript,1",
        ] {
            let error = main(&format!("import \"{specifier}\";")).unwrap_err();
            assert!(error.ends_with("by a plain relative path"), "{error}");
        }
    }

    #[test]
    fn accepts_imports_that_stay_inside() {
        for code in [
            "",
            r#"import "./lib/a.ts";"#,
            r#"import "./lib/../lib/./a.ts?x#y";"#,
            r#"import data from "./data.json" with { type: "json" };"#,
            r#"await import("./lib/a.ts");"#,
            // Built in, or refused by Deno itself.
            r#"import { join } from "node:path";"#,
            r#"import x from "npm:x"; import y from "https://example.com/../y.ts"; import z from "z";"#,
            // Computed: Deno asks for read access.
            r#"await import("../" + name); await import(`../${name}`); await import(name);"#,
            // Not imports.
            r#"Array.from("../x"); Buffer.from('/x'); import.meta.resolve("../x.ts");"#,
            r#"const wherefrom = "../x"; $import("../x"); _from"../x""#,
            r#"const o = { "from": "../x", 'import': '../y', from: "../z" };"#,
            r#"o["from"].replace(/(.)\1\u/, "/"); ["from", "../x"];"#,
            "// the page it came from 'til now\nconst x = '../x';",
            "// @jsxImportSource",
            "// @jsxImportSourceTypes ../x",
            "// @jsxImportSource preact",
        ] {
            assert_eq!(main(code), Ok(()), "{code}");
        }
    }

    #[test]
    fn says_where_the_import_is() {
        assert_eq!(
            main("const a = 1;\n\n  import x from \"../../secret.json\";").unwrap_err(),
            r#"main.ts:3 imports "../../secret.json", which is outside the plugin folder"#
        );
        assert_eq!(
            main("import './lib/A.ts';").unwrap_err(),
            r#"main.ts:1 imports "./lib/A.ts", which is not a file of the plugin folder"#
        );
        let long = main(&format!("import '/{}\u{202e}';", "a".repeat(200))).unwrap_err();
        assert!(long.contains("aaa\"..., which") && long.len() < 200);
        // Also in a comment or a string, which cannot be told apart for sure.
        for code in [
            "// import '../x.ts';",
            r#"const help = "use import '../x.ts'";"#,
        ] {
            assert!(main(code).is_err(), "{code}");
        }
    }

    #[test]
    fn follows_modules_but_not_data() {
        let bad: &[u8] = b"import '../../x.ts'";
        let with = |name: &str, import: &str| {
            let code = format!("import '{import}';");
            run(&[("src/main.ts", code.as_bytes()), (name, bad), ("x.ts", b"")])
        };
        for name in ["b.ts", "b.JS", "b.mjs", "b.cjs", "b.tsx", ".js", "b"] {
            let error = with(&format!("src/lib/{name}"), &format!("./lib/{name}"));
            assert_eq!(error, Ok(()), "{name} may reach the top folder");
            let error = with(name, &format!("../{name}")).unwrap_err();
            assert!(error.starts_with(&format!("{name}:1 ")), "{error}");
        }
        // Never run as code, so what it says is not an import.
        assert_eq!(with("prompt.md", "../prompt.md"), Ok(()));
        // Not reached from the entry, such as the scripts of a tab.
        assert_eq!(run(&[("main.ts", b""), ("ui/app.js", bad)]), Ok(()));
        // An entry of any extension is a script.
        assert!(run(&[("main.txt", bad)]).is_err());
        // Cycles end.
        let cycle: &[(&str, &[u8])] = &[("a.ts", b"import './b.ts'"), ("b.ts", b"import './a.ts'")];
        assert_eq!(run(cycle), Ok(()));
    }

    #[test]
    fn refuses_text_it_cannot_read() {
        let mut utf16 = vec![0xff, 0xfe];
        utf16.extend("import '../x.ts'".encode_utf16().flat_map(u16::to_le_bytes));
        assert!(run(&[("main.ts", &utf16)]).unwrap_err().contains("UTF-8"));
        // Deno replaces other invalid bytes and goes on.
        assert!(run(&[("main.ts", b"// \xff\nimport '../x.ts'")]).is_err());

        // Ends soon, instead of reading the rest again for every repetition.
        for hostile in ["from/*", "import(/**//*", "@jsxImportSource\u{1}"] {
            let error = main(&hostile.repeat(50_000)).unwrap_err();
            assert!(error.contains("too complex"), "{hostile}: {error}");
        }
    }

    fn wasm(imports: &[(&str, &[u8])]) -> Vec<u8> {
        let sized = |bytes: &[u8]| [&[bytes.len() as u8][..], bytes].concat();
        let mut section = vec![imports.len() as u8];
        for (module, kind) in imports {
            section.extend([sized(module.as_bytes()), sized(b"f"), kind.to_vec()].concat());
        }
        let custom = [&[0][..], &sized(b"\x01x")].concat();
        [b"\0asm\x01\0\0\0", &custom[..], &[2], &sized(&section)].concat()
    }

    #[test]
    fn reads_the_imports_of_webassembly() {
        let run = |bytes: &[u8]| {
            let main: &[u8] = b"import './a.wasm'";
            run(&[("main.ts", main), ("a.wasm", bytes), ("env.js", b"")])
        };
        let kinds: [&[u8]; 9] = [
            &[0, 0x80, 1],
            &[1, 0x70, 0, 1],
            &[1, 0x64, 0x70, 1, 1, 2],
            &[2, 0, 1],
            &[2, 3, 1, 2],
            &[2, 9, 1, 2, 0],
            &[3, 0x7f, 0],
            &[3, 0x63, 5, 1],
            &[4, 0, 1],
        ];
        for kind in kinds {
            let bytes = wasm(&[("env", kind), ("./env.js", kind)]);
            assert_eq!(run(&bytes), Ok(()), "{kind:?}");
            let bytes = wasm(&[("env", kind), ("../x.ts", kind)]);
            assert_eq!(
                run(&bytes).unwrap_err(),
                r#"a.wasm imports "../x.ts", which is outside the plugin folder"#
            );
            assert!(run(&bytes[..bytes.len() - 1]).is_err());
        }
        assert!(run(&wasm(&[("env", &[9, 0])])).is_err());
        assert!(run(b"import '../x.ts'").is_err());
    }
}
