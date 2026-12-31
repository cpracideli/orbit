//! The declarative native sidebar: a small tree of nodes Orbit draws itself.
//!
//! The same limits apply to the manifest and to what a process sends later, so a plugin can never
//! show more than it was allowed to declare.

use serde::{Deserialize, Serialize};

/// Most nodes and list items one sidebar may hold, counted together.
pub const MAX_SIDEBAR_ITEMS: usize = 200;
/// Deepest tree, counting the first level of items as 1.
pub const MAX_SIDEBAR_DEPTH: usize = 4;
/// Longest title, item label or button label, in characters.
pub const MAX_SIDEBAR_LABEL: usize = 80;
/// Longest badge, in characters.
pub const MAX_SIDEBAR_BADGE: usize = 24;
/// Longest markdown node, in characters.
pub const MAX_SIDEBAR_MARKDOWN: usize = 4_000;
/// Longest run of indentation and list or quote markers that may start a markdown line.
const MAX_MARKDOWN_PREFIX: usize = 24;
/// Largest `sidebar.set` payload, in bytes of JSON.
pub const MAX_SIDEBAR_UPDATE_BYTES: usize = 32 * 1024;

/// What a plugin declares in `contributes.sidebar`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Sidebar {
    pub title: String,
    #[serde(default)]
    pub nodes: Vec<Node>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Tone {
    #[default]
    Neutral,
    Success,
    Warning,
    Danger,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
pub enum Node {
    /// A flat list: its items have no children.
    List {
        items: Vec<Item>,
    },
    Tree {
        items: Vec<Item>,
    },
    Markdown {
        text: String,
    },
    Badge {
        text: String,
        #[serde(default)]
        tone: Tone,
    },
    Button {
        label: String,
        command: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<String>,
    /// One of the plugin's own commands, run when the item is clicked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Item>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Update {
    nodes: Vec<Node>,
}

/// Reads the params of a `sidebar.set` notification. `has_command` answers whether the plugin
/// declared a command.
pub fn parse_update(
    params: serde_json::Value,
    has_command: impl Fn(&str) -> bool,
) -> Result<Vec<Node>, &'static str> {
    let update: Update = serde_json::from_value(params).map_err(|_| "unknown or missing field")?;
    check_nodes(&update.nodes, &has_command)?;
    Ok(update.nodes)
}

/// Checks every limit of `nodes`.
pub fn check_nodes(nodes: &[Node], has_command: &dyn Fn(&str) -> bool) -> Result<(), &'static str> {
    let mut left = MAX_SIDEBAR_ITEMS;
    for node in nodes {
        take(&mut left)?;
        match node {
            Node::List { items } => check_items(items, 1, 1, has_command, &mut left)?,
            Node::Tree { items } => {
                check_items(items, 1, MAX_SIDEBAR_DEPTH, has_command, &mut left)?
            }
            Node::Markdown { text } => check_markdown(text)?,
            Node::Badge { text, .. } => check_text(text, MAX_SIDEBAR_BADGE)?,
            Node::Button { label, command } => {
                check_text(label, MAX_SIDEBAR_LABEL)?;
                if !has_command(command) {
                    return Err("unknown command");
                }
            }
        }
    }
    Ok(())
}

fn take(left: &mut usize) -> Result<(), &'static str> {
    *left = left.checked_sub(1).ok_or("too many items")?;
    Ok(())
}

fn check_items(
    items: &[Item],
    depth: usize,
    max_depth: usize,
    has_command: &dyn Fn(&str) -> bool,
    left: &mut usize,
) -> Result<(), &'static str> {
    if depth > max_depth && !items.is_empty() {
        return Err("nested too deep");
    }
    for item in items {
        take(left)?;
        check_text(&item.label, MAX_SIDEBAR_LABEL)?;
        if let Some(badge) = &item.badge {
            check_text(badge, MAX_SIDEBAR_BADGE)?;
        }
        if item.command.as_deref().is_some_and(|c| !has_command(c)) {
            return Err("unknown command");
        }
        check_items(&item.children, depth + 1, max_depth, has_command, left)?;
    }
    Ok(())
}

/// Control, bidi and invisible characters, which a plugin may not put on screen. Line breaks
/// are not among them.
pub fn is_hidden(c: char) -> bool {
    (c.is_control() && c != '\n')
        || matches!(c,
            '\u{00ad}' | '\u{034f}' | '\u{061c}' | '\u{115f}' | '\u{1160}'
            | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}'
            | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}'
            | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}'
            | '\u{fff0}'..='\u{fffb}' | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0000}'..='\u{e0fff}')
}

pub(crate) fn has_visible_text(text: &str) -> bool {
    text.chars().any(|c| !c.is_whitespace() && !is_hidden(c))
}

fn check_text(text: &str, max: usize) -> Result<(), &'static str> {
    if !has_visible_text(text) || text.chars().count() > max || text.chars().any(char::is_control) {
        return Err("invalid text");
    }
    Ok(())
}

fn check_markdown(text: &str) -> Result<(), &'static str> {
    if text.chars().count() > MAX_SIDEBAR_MARKDOWN {
        return Err("markdown is too long");
    }
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return Err("invalid text");
    }
    // Thousands of nested lists would overflow the stack of whatever draws them. Hidden
    // characters are skipped because they are gone by then and must not split a run.
    let deep = text.lines().any(|line| {
        line.chars()
            .filter(|c| *c == '\t' || !is_hidden(*c))
            .take_while(|c| c.is_ascii_digit() || " \t-*+>.)".contains(*c))
            .count()
            > MAX_MARKDOWN_PREFIX
    });
    if deep {
        return Err("markdown is nested too deep");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn parse(nodes: Value) -> Result<Vec<Node>, &'static str> {
        parse_update(json!({ "nodes": nodes }), |c| c == "a.go")
    }

    fn tree(depth: usize) -> Value {
        let mut item = json!({ "label": "leaf" });
        for _ in 1..depth {
            item = json!({ "label": "branch", "children": [item] });
        }
        item
    }

    #[test]
    fn every_node_type_is_read() {
        let nodes = parse(json!([
            { "type": "markdown", "text": "# Title\n- one" },
            { "type": "badge", "text": "ok", "tone": "success" },
            { "type": "button", "label": "Go", "command": "a.go" },
            { "type": "list", "items": [{ "label": "x", "badge": "2", "command": "a.go" }] },
            { "type": "tree", "items": [tree(MAX_SIDEBAR_DEPTH)] },
        ]));
        assert_eq!(nodes.unwrap().len(), 5);
    }

    #[test]
    fn unknown_fields_and_types_are_refused() {
        for nodes in [
            json!([{ "type": "markdown", "text": "a", "html": "b" }]),
            json!([{ "type": "badge", "text": "a", "tone": "pink" }]),
            json!([{ "type": "image", "src": "https://example.com/x.png" }]),
            json!([{ "type": "list", "items": [{ "label": "a", "url": "b" }] }]),
        ] {
            assert!(parse(nodes.clone()).is_err(), "{nodes}");
        }
        assert!(parse_update(json!({ "nodes": [], "title": "x" }), |_| true).is_err());
    }

    #[test]
    fn hidden_characters_do_not_get_around_the_checks() {
        for text in ["\u{200b}", " \u{202e}\u{2066} ", "\u{2800}\u{3164}"] {
            for nodes in [
                json!([{ "type": "badge", "text": text }]),
                json!([{ "type": "button", "label": text, "command": "a.go" }]),
                json!([{ "type": "list", "items": [{ "label": text }] }]),
            ] {
                assert!(parse(nodes.clone()).is_err(), "{nodes}");
            }
        }
        for hidden in ["\u{200b}", "\u{202e}", "\u{feff}", "\u{fe0f}"] {
            for marker in ["- ", "> ", "1. ", "\t"] {
                let deep = format!("{hidden}{marker}").repeat(900) + "x";
                let nodes = json!([{ "type": "markdown", "text": deep }]);
                assert_eq!(parse(nodes), Err("markdown is nested too deep"));
            }
        }
    }

    #[test]
    fn limits_are_enforced() {
        let many: Vec<_> = (0..MAX_SIDEBAR_ITEMS)
            .map(|_| json!({ "label": "a" }))
            .collect();
        for nodes in [
            json!([{ "type": "list", "items": many }]),
            json!([{ "type": "tree", "items": [tree(MAX_SIDEBAR_DEPTH + 1)] }]),
            json!([{ "type": "list", "items": [tree(2)] }]),
            json!([{ "type": "badge", "text": "a".repeat(MAX_SIDEBAR_BADGE + 1) }]),
            json!([{ "type": "button", "label": "a".repeat(81), "command": "a.go" }]),
            json!([{ "type": "button", "label": "a", "command": "other.plugin" }]),
            json!([{ "type": "markdown", "text": "- ".repeat(40) }]),
            json!([{ "type": "markdown", "text": "a".repeat(MAX_SIDEBAR_MARKDOWN + 1) }]),
        ] {
            assert!(parse(nodes.clone()).is_err(), "{nodes}");
        }
    }
}
