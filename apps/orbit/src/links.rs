use std::path::{Path, PathBuf};

/// Normalize a user-entered project URL so schemes are explicit (`https://` default)
/// and only safe web schemes (`http://`, `https://`) are accepted.
pub fn normalize_web_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("URL não pode ficar vazia".to_string());
    }
    if trimmed.contains(char::is_whitespace) {
        return Err("URL não pode conter espaços".to_string());
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Ok(trimmed.to_string());
    }
    if lower.contains("://") {
        return Err("Apenas URLs http:// ou https:// são suportadas".to_string());
    }
    // Reject non-http schemes like `javascript:...` or `mailto:...` while still allowing `localhost:3000`.
    let before_slash = trimmed.split('/').next().unwrap_or(trimmed);
    if let Some((_, after_colon)) = before_slash.split_once(':') {
        if after_colon.is_empty() || !after_colon.chars().all(|c| c.is_ascii_digit()) {
            return Err("Apenas URLs http:// ou https:// são suportadas".to_string());
        }
    }
    Ok(format!("https://{trimmed}"))
}

/// Centralized URL opener for Orbit.
///
/// Today both `external = true` and `external = false` launch the OS default browser via
/// `open::that_detached` so the UI thread never blocks. Milestone M13 will route
/// `external = false` to Orbit's integrated browser view through this single entry point.
pub fn open_url(url: &str, external: bool) -> Result<(), String> {
    let normalized = normalize_web_url(url)?;
    // Reserved for M13 integrated browser routing.
    let _ = external;
    open::that_detached(&normalized)
        .map_err(|err| format!("Não foi possível abrir {normalized}: {err}"))
}

/// Fallback resolver for `[[Note]]` wiki-links until Milestone M11 (Obsidian vault) lands.
///
/// Looks for `<note>.md` (or `<note>` if already ending in `.md`) in the workspace root
/// and common note folders (`notes`, `docs`, `vault`).
pub fn resolve_note_markdown_fallback(
    note: &str,
    workspace_root: Option<&Path>,
) -> Option<PathBuf> {
    let root = workspace_root?;
    let trimmed = note.trim();
    if trimmed.is_empty() || trimmed.contains("..") {
        return None;
    }

    let file_name = if trimmed.to_ascii_lowercase().ends_with(".md") {
        trimmed.to_string()
    } else {
        format!("{trimmed}.md")
    };

    let candidates = [
        root.join(&file_name),
        root.join("notes").join(&file_name),
        root.join("docs").join(&file_name),
        root.join("vault").join(&file_name),
    ];

    candidates.into_iter().find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use uuid::Uuid;

    #[test]
    fn normalizes_and_validates_web_urls() {
        assert_eq!(
            normalize_web_url("https://github.com/cpracideli/orbit").unwrap(),
            "https://github.com/cpracideli/orbit"
        );
        assert_eq!(
            normalize_web_url("http://localhost:3000").unwrap(),
            "http://localhost:3000"
        );
        assert_eq!(
            normalize_web_url("github.com/cpracideli/orbit").unwrap(),
            "https://github.com/cpracideli/orbit"
        );
        assert_eq!(
            normalize_web_url("localhost:3000/docs").unwrap(),
            "https://localhost:3000/docs"
        );
        assert!(normalize_web_url("").is_err());
        assert!(normalize_web_url("javascript:alert(1)").is_err());
        assert!(normalize_web_url("file:///etc/passwd").is_err());
        assert!(normalize_web_url("https://example.com/has space").is_err());
    }

    #[test]
    fn resolves_note_markdown_in_workspace_or_docs() {
        let dir = std::env::temp_dir().join(format!("orbit-note-test-{}", Uuid::new_v4()));
        fs::create_dir_all(dir.join("docs")).unwrap();
        let note_file = dir.join("docs").join("Arquitetura.md");
        fs::write(&note_file, "# Arquitetura\n").unwrap();

        let found = resolve_note_markdown_fallback("Arquitetura", Some(&dir));
        assert_eq!(found, Some(note_file));
        assert!(resolve_note_markdown_fallback("Inexistente", Some(&dir)).is_none());
        assert!(resolve_note_markdown_fallback("../segredo", Some(&dir)).is_none());

        let _ = fs::remove_dir_all(&dir);
    }
}
