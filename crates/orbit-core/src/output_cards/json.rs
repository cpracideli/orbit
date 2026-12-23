//! JSON answers as a small table, keeping the order of the fields and the numbers exactly as
//! they came (`129.90` stays `129.90`, and long ids keep every digit).
//!
//! `serde_json` decides whether the text is valid; the slices below only walk a valid text.

use serde::de::IgnoredAny;

use super::clip;

pub const MAX_ROWS: usize = 10;
pub const MAX_COLUMNS: usize = 8;
const MAX_CELL_CHARS: usize = 80;
/// An object printed over more lines than this is already easy to read.
const MAX_OBJECT_LINES: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellKind {
    Text,
    Number,
    True,
    False,
    Null,
    /// A list or an object: `[3]`, `{2}`.
    Nested,
    /// The object of this row does not have the field.
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    pub text: String,
    pub kind: CellKind,
}

/// A list of objects (one row each) or one object (one row per field, `columns` empty).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonTable {
    pub columns: Vec<String>,
    /// Field names, for a single object.
    pub fields: Vec<String>,
    pub rows: Vec<Vec<Cell>>,
    /// Items (or fields) and columns in the whole answer; the table may show fewer.
    pub total_rows: usize,
    pub total_columns: usize,
}

impl JsonTable {
    pub fn is_list(&self) -> bool {
        self.fields.is_empty()
    }
}

/// The whole output is one JSON value that reads better as a table.
pub fn read(output: &str) -> Option<JsonTable> {
    let text = output.trim();
    let list = match (text.as_bytes().first()?, text.as_bytes().last()?) {
        (b'[', b']') => true,
        (b'{', b'}') => false,
        _ => return None,
    };
    serde_json::from_str::<IgnoredAny>(text).ok()?;
    if list {
        read_list(text)
    } else if text.lines().count() <= MAX_OBJECT_LINES {
        read_object(text)
    } else {
        None
    }
}

fn read_list(text: &str) -> Option<JsonTable> {
    let items = parts(text);
    if items.is_empty() || !items.iter().all(|item| item.starts_with('{')) {
        return None;
    }
    let rows: Vec<Vec<(String, &str)>> = items.iter().take(MAX_ROWS).map(|i| members(i)).collect();
    let mut columns: Vec<&str> = Vec::new();
    for (key, _) in rows.iter().flatten() {
        if !columns.contains(&key.as_str()) {
            columns.push(key);
        }
    }
    if columns.is_empty() {
        return None;
    }
    let total_columns = columns.len();
    columns.truncate(MAX_COLUMNS);
    let cells = rows
        .iter()
        .map(|row| {
            columns
                .iter()
                .map(|column| {
                    row.iter().find(|(key, _)| key == column).map_or(
                        Cell {
                            text: String::new(),
                            kind: CellKind::Missing,
                        },
                        |(_, value)| cell(value),
                    )
                })
                .collect()
        })
        .collect();
    Some(JsonTable {
        columns: columns.iter().map(|c| one_line(c)).collect(),
        fields: Vec::new(),
        rows: cells,
        total_rows: items.len(),
        total_columns,
    })
}

fn read_object(text: &str) -> Option<JsonTable> {
    let members = members(text);
    let total_rows = members.len();
    if total_rows == 0 {
        return None;
    }
    let (fields, rows) = members
        .iter()
        .take(MAX_ROWS)
        .map(|(key, value)| (one_line(key), vec![cell(value)]))
        .unzip();
    Some(JsonTable {
        columns: Vec::new(),
        fields,
        rows,
        total_rows,
        total_columns: 1,
    })
}

fn cell(value: &str) -> Cell {
    let (text, kind) = match value.as_bytes().first() {
        Some(b'"') => (one_line(&string(value)), CellKind::Text),
        Some(b'[') => (format!("[{}]", parts(value).len()), CellKind::Nested),
        Some(b'{') => (format!("{{{}}}", parts(value).len()), CellKind::Nested),
        Some(b't') => (value.to_string(), CellKind::True),
        Some(b'f') => (value.to_string(), CellKind::False),
        Some(b'n') => (value.to_string(), CellKind::Null),
        _ => (one_line(value), CellKind::Number),
    };
    Cell { text, kind }
}

fn one_line(text: &str) -> String {
    let flat: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(MAX_CELL_CHARS + 1)
        .collect();
    clip(&flat, MAX_CELL_CHARS)
}

fn string(raw: &str) -> String {
    serde_json::from_str(raw).unwrap_or_else(|_| raw.to_string())
}

/// Top-level pieces of a list or an object: the text between the commas.
fn parts(text: &str) -> Vec<&str> {
    let inner = text[1..text.len() - 1].trim();
    let mut out = Vec::new();
    let (mut depth, mut start) = (0_usize, 0);
    let mut in_string = Quoted::default();
    for (i, b) in inner.bytes().enumerate() {
        if in_string.step(b) {
            continue;
        }
        match b {
            b'[' | b'{' => depth += 1,
            b']' | b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                out.push(inner[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    if !inner.is_empty() {
        out.push(inner[start..].trim());
    }
    out
}

fn members(object: &str) -> Vec<(String, &str)> {
    parts(object)
        .into_iter()
        .filter_map(|member| {
            let mut in_string = Quoted::default();
            let colon = member
                .bytes()
                .position(|b| !in_string.step(b) && b == b':')?;
            Some((string(member[..colon].trim()), member[colon + 1..].trim()))
        })
        .collect()
}

/// Follows the text byte by byte and tells when it is inside a string.
#[derive(Default)]
struct Quoted {
    open: bool,
    escaped: bool,
}

impl Quoted {
    /// `true` when `b` belongs to a string, quotes included.
    fn step(&mut self, b: u8) -> bool {
        if !self.open {
            self.open = b == b'"';
            return self.open;
        }
        if self.escaped {
            self.escaped = false;
        } else if b == b'\\' {
            self.escaped = true;
        } else if b == b'"' {
            self.open = false;
        }
        true
    }
}

/// The same JSON with one value per line and two spaces per level; nothing else changes.
/// `None` when `text` is not valid JSON.
pub fn pretty(text: &str) -> Option<String> {
    let text = text.trim();
    serde_json::from_str::<IgnoredAny>(text).ok()?;
    let mut out = String::with_capacity(text.len() * 2);
    let mut depth = 0_usize;
    let mut in_string = Quoted::default();
    let mut previous = b' ';
    let new_line = |out: &mut String, depth: usize| {
        out.push('\n');
        out.push_str(&"  ".repeat(depth));
    };
    for c in text.chars() {
        // Only ASCII matters for the structure; any other character is inside a string.
        let b = u8::try_from(c).unwrap_or(b'x');
        if in_string.step(b) {
            if matches!(previous, b'[' | b'{') && c == '"' {
                new_line(&mut out, depth);
            }
            previous = b'"';
            out.push(c);
            continue;
        }
        if c.is_ascii_whitespace() {
            continue;
        }
        match b {
            b']' | b'}' => {
                depth = depth.saturating_sub(1);
                if !matches!(previous, b'[' | b'{') {
                    new_line(&mut out, depth);
                }
                out.push(c);
            }
            b',' => {
                out.push(c);
                new_line(&mut out, depth);
            }
            b':' => out.push_str(": "),
            _ => {
                if matches!(previous, b'[' | b'{') {
                    new_line(&mut out, depth);
                }
                out.push(c);
                if matches!(b, b'[' | b'{') {
                    depth += 1;
                }
            }
        }
        previous = b;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(row: &[Cell]) -> Vec<&str> {
        row.iter().map(|c| c.text.as_str()).collect()
    }

    #[test]
    fn a_list_of_objects_keeps_order_and_numbers() {
        let table = read(
            r#" [{"id":81,"cliente":"Ana, \"a\" [1]","total":129.90,"pago":true,"itens":[1,2]},
              {"id":123456789012345678901234567890,"pago":null,"nota":{"a":{"b":1}}}] "#,
        )
        .unwrap();
        assert_eq!(
            table.columns,
            ["id", "cliente", "total", "pago", "itens", "nota"]
        );
        assert_eq!(
            texts(&table.rows[0]),
            ["81", "Ana, \"a\" [1]", "129.90", "true", "[2]", ""]
        );
        assert_eq!(
            texts(&table.rows[1]),
            ["123456789012345678901234567890", "", "", "null", "", "{1}"]
        );
        assert_eq!(table.rows[0][5].kind, CellKind::Missing);
        assert_eq!((table.total_rows, table.total_columns), (2, 6));
        assert!(table.is_list());
    }

    #[test]
    fn long_lists_show_a_part_and_count_everything() {
        let item = (0..12)
            .map(|n| format!("\"c{n}\":{n}"))
            .collect::<Vec<_>>()
            .join(",");
        let list = format!("[{}]", vec![format!("{{{item}}}"); 300].join(","));
        let table = read(&list).unwrap();
        assert_eq!(
            (table.rows.len(), table.columns.len()),
            (MAX_ROWS, MAX_COLUMNS)
        );
        assert_eq!((table.total_rows, table.total_columns), (300, 12));
    }

    #[test]
    fn a_minified_object_lists_its_fields() {
        let table = read(r#"{"nome":"Ana\nSouza","ativo":false,"tags":[],"dados":{}}"#).unwrap();
        assert_eq!(table.fields, ["nome", "ativo", "tags", "dados"]);
        let cells: Vec<&str> = table.rows.iter().map(|r| r[0].text.as_str()).collect();
        assert_eq!(cells, ["Ana Souza", "false", "[0]", "{0}"]);
        assert!(!table.is_list());
    }

    #[test]
    fn anything_else_stays_as_text() {
        for text in [
            "",
            "[]",
            "{}",
            "[1, 2, 3]",
            "[{}]",
            "[{\"a\":1}, 2]",
            "[{\"a\":1}",
            "[{'a':1}]",
            "[INFO] pronto [ok]",
            "{\"a\":1}\n{\"a\":2}",
            "{\n  \"a\": 1,\n  \"b\": 2\n}",
            "null",
        ] {
            assert_eq!(read(text), None, "{text}");
        }
    }

    #[test]
    fn pretty_changes_only_the_spaces() {
        let text = r#"{"b":1.50,"a":["x, y: {z}",[],{}, {"é\"":null}],"c":[[1,2]]}"#;
        let expected = "{\n  \"b\": 1.50,\n  \"a\": [\n    \"x, y: {z}\",\n    [],\n    {},\n    {\n      \"é\\\"\": null\n    }\n  ],\n  \"c\": [\n    [\n      1,\n      2\n    ]\n  ]\n}";
        assert_eq!(pretty(text).as_deref(), Some(expected));
        assert_eq!(pretty(expected).as_deref(), Some(expected));
        assert_eq!(pretty("[1,"), None);
        let value = |t: &str| serde_json::from_str::<serde_json::Value>(t).unwrap();
        assert_eq!(value(text), value(expected));
    }
}
