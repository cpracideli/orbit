//! The plugin gallery: a short, versioned index of installable plugins, kept in the Orbit
//! repository as `plugins/gallery.json`.
//!
//! The index is data from the network and only says where a plugin is and what to expect of
//! it. Installing still goes through [`crate::archive::unpack`] and an explicit approval, and
//! [`Entry::check`] refuses a download that is not what the entry announced.

use std::collections::BTreeSet;

use serde::Deserialize;

use crate::archive::{parse_sha256, refuse_in_safe_mode};
use crate::github::{self, Http, Source};
use crate::manifest::{is_valid_id, is_valid_version, Capability, Manifest};
use crate::safe_mode::SafeModeReason;

/// What a gallery source starts with, as in `gallery:dev.example.hello`.
pub const PREFIX: &str = "gallery:";
/// Where the index is read from. It cannot be changed.
pub const INDEX_URL: &str =
    "https://raw.githubusercontent.com/cpracideli/orbit/main/plugins/gallery.json";
const INDEX_HOST: &str = "raw.githubusercontent.com";
pub const MAX_INDEX_BYTES: u64 = 256 * 1024;
pub const MAX_ENTRIES: usize = 500;
const MAX_NAME_CHARS: usize = 80;
const MAX_DESCRIPTION_CHARS: usize = 300;
const SCHEMA_VERSION: u64 = 1;
/// A parse error keeps this much of its start and of its end, where the position is.
const ERROR_HEAD_CHARS: usize = 100;
const ERROR_TAIL_CHARS: usize = 120;

/// One plugin of the gallery, already validated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub description: String,
    /// Always a release, never a commit.
    pub source: Source,
    pub version: String,
    /// Lowercase hexadecimal SHA-256 of the zip file.
    pub sha256: String,
    pub capabilities: BTreeSet<Capability>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RawIndex {
    #[serde(rename = "schemaVersion")]
    _schema_version: u64,
    plugins: Vec<RawEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEntry {
    id: String,
    name: String,
    description: String,
    source: String,
    version: String,
    sha256: String,
    capabilities: Vec<Capability>,
}

fn is_text(text: &str, max: usize) -> bool {
    !text.trim().is_empty() && text.chars().count() <= max && !text.chars().any(char::is_control)
}

fn entry(raw: RawEntry) -> Result<Entry, String> {
    if !is_valid_id(&raw.id) {
        return Err("invalid id".into());
    }
    if !is_text(&raw.name, MAX_NAME_CHARS) {
        return Err(format!("{}: invalid name", raw.id));
    }
    if !is_text(&raw.description, MAX_DESCRIPTION_CHARS) {
        return Err(format!("{}: invalid description", raw.id));
    }
    if !is_valid_version(&raw.version) {
        return Err(format!("{}: invalid version", raw.id));
    }
    let source = Source::parse(&raw.source).map_err(|e| format!("{}: {e}", raw.id))?;
    // GitHub does not promise that the archive of a commit keeps the same bytes.
    if !source.is_release() {
        return Err(format!("{}: the source must be a release", raw.id));
    }
    let sha256 = parse_sha256(&raw.sha256).map_err(|e| format!("{}: {e}", raw.id))?;
    let mut capabilities = BTreeSet::new();
    for capability in raw.capabilities {
        if !capabilities.insert(capability) {
            return Err(format!("{}: duplicate capability", raw.id));
        }
    }
    Ok(Entry {
        id: raw.id,
        name: raw.name,
        description: raw.description,
        source,
        version: raw.version,
        sha256,
        capabilities,
    })
}

/// An error about the content of the index. It can quote that content, such as the name of an
/// unknown field, so control characters are replaced and a long message loses its middle.
fn invalid_index(error: impl std::fmt::Display) -> String {
    let chars: Vec<char> = error
        .to_string()
        .chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .collect();
    let message: String = if chars.len() <= ERROR_HEAD_CHARS + ERROR_TAIL_CHARS {
        chars.iter().collect()
    } else {
        let head = chars[..ERROR_HEAD_CHARS].iter();
        let tail = chars[chars.len() - ERROR_TAIL_CHARS..].iter();
        head.chain(&['.', '.', '.']).chain(tail).collect()
    };
    format!("invalid gallery index: {message}")
}

/// Parses an index. One invalid entry rejects all of it. The entries are sorted by id.
pub fn parse(bytes: &[u8]) -> Result<Vec<Entry>, String> {
    if bytes.len() as u64 > MAX_INDEX_BYTES {
        return Err("the gallery index is too large".into());
    }
    // Read first, so a newer index is reported as such and not as unknown fields.
    let value: serde_json::Value = serde_json::from_slice(bytes).map_err(invalid_index)?;
    if value.get("schemaVersion").and_then(|v| v.as_u64()) != Some(SCHEMA_VERSION) {
        return Err("unknown gallery schema version; a newer Orbit may read it".into());
    }
    // Parsed again from the bytes so that duplicate keys are rejected.
    let raw: RawIndex = serde_json::from_slice(bytes).map_err(invalid_index)?;
    if raw.plugins.len() > MAX_ENTRIES {
        return Err(format!("the gallery has more than {MAX_ENTRIES} entries"));
    }
    let mut entries = raw
        .plugins
        .into_iter()
        .map(entry)
        .collect::<Result<Vec<_>, _>>()
        .map_err(invalid_index)?;
    entries.sort_by(|a, b| a.id.cmp(&b.id));
    if let Some(pair) = entries.windows(2).find(|p| p[0].id == p[1].id) {
        return Err(format!(
            "invalid gallery index: {} is listed twice",
            pair[0].id
        ));
    }
    Ok(entries)
}

/// Downloads and parses the index. Blocking.
pub fn fetch(http: &dyn Http, safe_mode: Option<SafeModeReason>) -> Result<Vec<Entry>, String> {
    refuse_in_safe_mode(safe_mode)?;
    let bytes = github::fetch(http, INDEX_URL, &[INDEX_HOST], MAX_INDEX_BYTES).map_err(|e| {
        if e != github::NOT_FOUND {
            return format!("could not read the gallery: {e}");
        }
        format!(
            "there is no gallery index at {INDEX_URL} (HTTP 404). Try again later or \
                 update Orbit. To install a plugin without the gallery, use: \
                 orbit plugin install {}owner/repo@tag",
            github::PREFIX
        )
    })?;
    parse(&bytes)
}

impl Entry {
    /// Whether every word of `words` is in the id, name or description, ignoring case.
    pub fn matches(&self, words: &[&str]) -> bool {
        let text = format!("{}\n{}\n{}", self.id, self.name, self.description).to_lowercase();
        words.iter().all(|w| text.contains(&w.to_lowercase()))
    }

    /// Refuses a plugin that is not the one the entry announced.
    pub fn check(&self, manifest: &Manifest) -> Result<(), String> {
        let differs = if manifest.id != self.id {
            "id"
        } else if manifest.version != self.version {
            "version"
        } else if manifest.capabilities != self.capabilities {
            "permissions"
        } else {
            return Ok(());
        };
        Err(format!(
            "the plugin does not match the gallery entry of {}: different {differs}",
            self.id
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::Response;

    fn item(id: &str) -> String {
        format!(
            r#"{{"id":"{id}","name":"Hello","description":"Says hello","source":"github:o/r@v1","version":"1.0.0","sha256":"{}","capabilities":["storage"]}}"#,
            "AB".repeat(32)
        )
    }

    fn index(items: &[String]) -> String {
        format!(r#"{{"schemaVersion":1,"plugins":[{}]}}"#, items.join(","))
    }

    #[test]
    fn the_index_of_the_repository_is_valid() {
        parse(include_bytes!("../../../plugins/gallery.json")).unwrap();
    }

    #[test]
    fn entries_are_sorted_and_searched() {
        let found = parse(index(&[item("dev.b.two"), item("dev.a.one")]).as_bytes()).unwrap();
        assert_eq!(found[0].id, "dev.a.one");
        assert_eq!(found[0].sha256, "ab".repeat(32));
        assert!(found[0].matches(&["HELLO", "one"]));
        assert!(!found[0].matches(&["hello", "two"]));
    }

    #[test]
    fn anything_unexpected_rejects_the_index() {
        let good = item("dev.a.one");
        let change = |from: &str, to: &str| {
            let changed = good.replacen(from, to, 1);
            assert_ne!(changed, good, "{from}");
            index(&[changed])
        };
        let many: Vec<_> = (0..=MAX_ENTRIES)
            .map(|i| item(&format!("dev.a.p{i}")))
            .collect();
        for bad in [
            "[]".to_string(),
            r#"{"plugins":[]}"#.into(),
            r#"{"schemaVersion":2,"plugins":[]}"#.into(),
            r#"{"schemaVersion":1,"plugins":[],"x":1}"#.into(),
            r#"{"schemaVersion":1,"plugins":[],"plugins":[]}"#.into(),
            index(&[good.clone(), good.clone()]),
            index(&many),
            change("dev.a.one", "Not an id"),
            change("Hello", " "),
            change("Says hello", &"x".repeat(MAX_DESCRIPTION_CHARS + 1)),
            change("Says hello", "a\\nb"),
            change("github:o/r@v1", "https://evil.example/p.zip"),
            change("github:o/r@v1", &format!("github:o/r@{}", "a".repeat(40))),
            change("1.0.0", "1"),
            change(&"AB".repeat(32), "AB"),
            change(r#"["storage"]"#, r#"["root"]"#),
            change(r#"["storage"]"#, r#"["storage","storage"]"#),
            change(r#","capabilities":["storage"]"#, ""),
            change(r#""id""#, r#""extra":1,"id""#),
        ] {
            assert!(parse(bad.as_bytes()).is_err(), "{bad}");
        }
        let large = format!("{}{}", index(&[]), " ".repeat(MAX_INDEX_BYTES as usize));
        assert!(parse(large.as_bytes()).is_err());
    }

    #[test]
    fn errors_do_not_echo_long_or_control_text() {
        // JSON escapes, which the parser turns into a real ESC and a real line break.
        let text = format!(r"\u001b[2J\n{}", "x".repeat(10_000));
        let field = format!(r#"{{"schemaVersion":1,"plugins":[],"{text}":1}}"#);
        let capability = item("dev.a.one").replace(r#"["storage"]"#, &format!(r#"["{text}"]"#));
        for bad in [field, index(&[capability])] {
            let error = parse(bad.as_bytes()).unwrap_err();
            assert!(error.starts_with("invalid gallery index: "), "{error}");
            assert!(error.contains("`?[2J?xxx"), "{error:?}");
            assert!(error.chars().count() < 260, "{}", error.len());
            assert!(!error.chars().any(char::is_control), "{error:?}");
        }
    }

    /// Answers every address the same way.
    struct Fake(u16, Option<&'static str>, String);

    impl Http for Fake {
        fn get(&self, _: &str) -> Result<Response, String> {
            Ok(Response {
                status: self.0,
                location: self.1.map(str::to_string),
                body: Box::new(std::io::Cursor::new(self.2.clone())),
            })
        }
    }

    #[test]
    fn fetching_is_bounded_and_stays_on_its_host() {
        assert_eq!(fetch(&Fake(200, None, index(&[])), None), Ok(Vec::new()));
        for location in [
            "https://evil.example/g.json",
            "http://raw.githubusercontent.com/x",
        ] {
            let error = fetch(&Fake(302, Some(location), String::new()), None).unwrap_err();
            assert!(error.contains("outside GitHub"), "{error}");
        }
        let large = " ".repeat(MAX_INDEX_BYTES as usize + 1);
        assert!(fetch(&Fake(200, None, large), None).is_err());
        let missing = fetch(&Fake(404, None, String::new()), None).unwrap_err();
        for part in [INDEX_URL, "HTTP 404", "orbit plugin install github:"] {
            assert!(missing.contains(part), "{missing}");
        }
        let safe = Some(SafeModeReason::Flag);
        assert!(fetch(&Fake(200, None, index(&[])), safe).is_err());
    }
}
