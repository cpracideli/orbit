//! Nome e descrição no começo de um arquivo de skill, agente ou comando.

use crate::notes::extract_frontmatter_and_body;

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Meta {
    pub name: Option<String>,
    pub description: Option<String>,
}

/// O que a lista mostra de uma descrição longa.
const MAX_TEXT: usize = 300;

/// Numa linha só, sem caracteres de controle e com tamanho limitado.
pub(super) fn tidy(text: &str) -> String {
    let mut out = String::new();
    for word in text.split(|c: char| c.is_whitespace() || c.is_control()) {
        if word.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
        if out.chars().count() > MAX_TEXT {
            return out.chars().take(MAX_TEXT).chain(['…']).collect();
        }
    }
    out
}

pub(super) fn from_markdown(text: &str) -> Meta {
    let (front, _) = extract_frontmatter_and_body(text);
    let get = |key| {
        front
            .and_then(|front| yaml_value(front, key))
            .map(|value| tidy(&value))
            .filter(|value| !value.is_empty())
    };
    Meta {
        name: get("name"),
        description: get("description"),
    }
}

pub(super) fn from_toml(text: &str) -> Option<Meta> {
    let table: toml::Table = text.parse().ok()?;
    let get = |key: &str| {
        let value = table.get(key)?.as_str()?;
        Some(tidy(value)).filter(|value| !value.is_empty())
    };
    Some(Meta {
        name: get("name"),
        description: get("description"),
    })
}

/// A primeira linha com texto, sem as marcas de título nem o cabeçalho YAML.
pub(super) fn first_line(text: &str) -> String {
    let (_, body) = extract_frontmatter_and_body(text);
    body.lines()
        .map(|line| tidy(line.trim_start_matches(['#', '>', '-', '*', ' '])))
        .find(|line| !line.is_empty() && !line.starts_with("<!--"))
        .unwrap_or_default()
}

/// O texto de uma chave do primeiro nível de um cabeçalho YAML: simples, entre aspas, em bloco
/// (`|`, `>`) ou continuado nas linhas de baixo. É só para mostrar: o Orbit nunca regrava o
/// cabeçalho, então o que ele não entende continua no arquivo.
fn yaml_value(front: &str, key: &str) -> Option<String> {
    let mut lines = front.lines().peekable();
    let value = loop {
        let line = lines.next()?;
        if let Some(rest) = line.strip_prefix(key) {
            if let Some(value) = rest.trim_start().strip_prefix(':') {
                break value.trim();
            }
        }
    };
    let mut more = Vec::new();
    while let Some(line) = lines.peek() {
        let inside = line.starts_with([' ', '\t']) || line.trim().is_empty();
        if !inside {
            break;
        }
        more.push(line.trim());
        lines.next();
    }
    let block = value.starts_with(['|', '>'])
        && value[1..]
            .chars()
            .take_while(|c| *c != '#')
            .all(|c| matches!(c, '+' | '-' | ' ') || c.is_ascii_digit());
    if block {
        return Some(more.join(" "));
    }
    let whole = std::iter::once(value)
        .chain(more)
        .collect::<Vec<_>>()
        .join(" ");
    let whole = whole.trim();
    Some(match whole.chars().next() {
        Some('"') => double_quoted(&whole[1..]),
        Some('\'') => single_quoted(&whole[1..]),
        _ => match whole.find(" #") {
            _ if whole.starts_with('#') => String::new(),
            Some(comment) => whole[..comment].to_string(),
            None => whole.to_string(),
        },
    })
}

fn double_quoted(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => break,
            '\\' => match chars.next() {
                Some('n' | 't' | 'r') => out.push(' '),
                Some('u') => {
                    let code: String = chars.by_ref().take(4).collect();
                    let c = u32::from_str_radix(&code, 16).ok().and_then(char::from_u32);
                    out.extend(c);
                }
                Some(other) => out.push(other),
                None => break,
            },
            c => out.push(c),
        }
    }
    out
}

fn single_quoted(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\'' {
            if chars.peek() != Some(&'\'') {
                break;
            }
            chars.next();
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn description(front: &str) -> String {
        from_markdown(&format!("---\n{front}\n---\ncorpo"))
            .description
            .unwrap_or_default()
    }

    #[test]
    fn reads_the_ways_people_write_yaml_text() {
        for (front, expected) in [
            ("description: Revisa PRs", "Revisa PRs"),
            ("description: Revisa PRs # nota", "Revisa PRs"),
            (
                "description: \"Usa \\\"aspas\\\": sim\"",
                "Usa \"aspas\": sim",
            ),
            ("description: \"caf\\u00e9\"", "café"),
            ("description: 'copo d''agua' # nota", "copo d'agua"),
            ("description: >-\n  Uma\n  duas\nmodel: opus", "Uma duas"),
            ("description: |\n  Uma\n\n  duas", "Uma duas"),
            ("description: Uma\n  duas\nname: x", "Uma duas"),
            ("description:\n  embaixo", "embaixo"),
            ("description:", ""),
            ("description: # só nota", ""),
            ("descriptions: outra\ndescription: certa", "certa"),
            (
                "hooks:\n  description: de dentro\ndescription: certa",
                "certa",
            ),
        ] {
            assert_eq!(description(front), expected, "{front:?}");
        }
    }

    #[test]
    fn a_file_without_a_header_has_no_name() {
        assert_eq!(from_markdown("# Título\nname: x"), Meta::default());
        assert_eq!(from_markdown("\n---\nname: x\n---\n"), Meta::default());
        let crlf = from_markdown("\u{feff}---\r\nname: x\r\n---\r\ncorpo");
        assert_eq!(crlf.name.as_deref(), Some("x"));
    }

    #[test]
    fn text_from_a_file_stays_on_one_short_line() {
        assert_eq!(tidy(" a\n\tb\u{1b}[2J "), "a b [2J");
        assert_eq!(tidy(&"palavra ".repeat(100)).chars().count(), MAX_TEXT + 1);
    }

    #[test]
    fn instructions_show_their_first_line() {
        assert_eq!(
            first_line("\n<!-- nota -->\n# Regras da loja\n"),
            "Regras da loja"
        );
        assert_eq!(first_line("---\npaths: src\n---\n\n- Use Rust"), "Use Rust");
        assert_eq!(first_line(""), "");
    }
}
