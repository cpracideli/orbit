//! Compositor de prompt multilinha para o terminal (Ctrl+Shift+I).
//!
//! Overlay ancorado no painel do terminal: o texto fica num `text_editor` e so vai ao PTY
//! quando o usuario confirma (Ctrl+Enter), numa unica escrita. O rascunho de cada sessao
//! (painel) vive em memoria e sobrevive a Esc, troca de aba e reabertura.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};

use iced::widget::text_editor;
use orbit_core::SessionId;
use orbit_term::{encode_paste, TermMode};

pub struct ComposerState {
    /// Sessao cujo compositor esta aberto (o overlay so aparece se for a sessao ativa).
    open: Option<SessionId>,
    pub content: text_editor::Content,
    drafts: HashMap<SessionId, String>,
    /// Arquivos do workspace (caminhos relativos com `/`), coletados ao abrir.
    files: Vec<String>,
    suggestions: Vec<String>,
    active: usize,
    /// Esc fecha so a lista; ela volta na proxima edicao.
    dismissed: bool,
}

pub const MAX_SUGGESTIONS: usize = 6;
const MAX_SCAN_ENTRIES: usize = 5000;
const MAX_FILES: usize = 200;
const SKIP_DIRS: [&str; 6] = [".git", "target", "node_modules", ".venv", "dist", "build"];

impl Default for ComposerState {
    fn default() -> Self {
        Self::new()
    }
}

impl ComposerState {
    pub fn new() -> Self {
        Self {
            open: None,
            content: text_editor::Content::new(),
            drafts: HashMap::new(),
            files: Vec::new(),
            suggestions: Vec::new(),
            active: 0,
            dismissed: false,
        }
    }

    /// Carrega a lista de arquivos de `root` (chamar ao abrir o compositor).
    pub fn load_files(&mut self, root: &Path) {
        self.files = collect_files(root);
        self.refresh_suggestions();
    }

    pub fn suggestions(&self) -> &[String] {
        if self.dismissed {
            &[]
        } else {
            &self.suggestions
        }
    }

    pub fn active_suggestion(&self) -> usize {
        self.active
    }

    pub fn list_open(&self) -> bool {
        !self.suggestions().is_empty()
    }

    pub fn suggestion_next(&mut self) {
        let n = self.suggestions.len();
        if n > 0 {
            self.active = (self.active + 1) % n;
        }
    }

    pub fn suggestion_prev(&mut self) {
        let n = self.suggestions.len();
        if n > 0 {
            self.active = (self.active + n - 1) % n;
        }
    }

    pub fn dismiss_suggestions(&mut self) {
        self.dismissed = true;
    }

    /// Insere o caminho escolhido no lugar do token (mantendo o `@`) e fecha a lista.
    pub fn accept_suggestion(&mut self) {
        if !self.list_open() {
            return;
        }
        let Some(path) = self.suggestions.get(self.active).cloned() else {
            return;
        };
        let (line, col) = self.content.cursor_position();
        let line_text = self
            .content
            .line(line)
            .map(|l| l.to_string())
            .unwrap_or_default();
        let Some(token) = at_token(&line_text, col) else {
            return;
        };
        for _ in 0..token.chars().count() {
            self.perform(text_editor::Action::Edit(text_editor::Edit::Backspace));
        }
        self.perform(text_editor::Action::Edit(text_editor::Edit::Paste(
            format!("{path} ").into(),
        )));
        self.dismissed = true;
        self.suggestions.clear();
    }

    fn refresh_suggestions(&mut self) {
        let (line, col) = self.content.cursor_position();
        let token = self
            .content
            .line(line)
            .and_then(|l| at_token(&l, col).map(str::to_string));
        self.suggestions = match token {
            Some(t) => filter_files(&self.files, &t, MAX_SUGGESTIONS),
            None => Vec::new(),
        };
        if self.active >= self.suggestions.len() {
            self.active = 0;
        }
    }

    pub fn open_session(&self) -> Option<SessionId> {
        self.open
    }

    pub fn is_open_for(&self, session: SessionId) -> bool {
        self.open == Some(session)
    }

    /// Abre o compositor para `session`, restaurando o rascunho dela (se houver).
    /// O rascunho da sessao que estava aberta antes e preservado.
    pub fn open(&mut self, session: SessionId) {
        self.stash();
        let draft = self.drafts.get(&session).cloned().unwrap_or_default();
        self.content = text_editor::Content::with_text(&draft);
        self.content
            .perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
        self.open = Some(session);
        self.files.clear();
        self.suggestions.clear();
        self.active = 0;
        self.dismissed = false;
    }

    /// Fecha mantendo o rascunho (Esc).
    pub fn close(&mut self) {
        self.stash();
        self.open = None;
        self.content = text_editor::Content::new();
        self.suggestions.clear();
    }

    pub fn perform(&mut self, action: text_editor::Action) {
        let edit = action.is_edit();
        self.content.perform(action);
        if edit {
            self.stash();
            self.dismissed = false;
        }
        self.refresh_suggestions();
    }

    #[cfg(test)]
    /// Rascunho atual de `session` (o texto vivo, se estiver aberta).
    pub fn draft(&self, session: SessionId) -> String {
        if self.is_open_for(session) {
            return trim_text(&self.content.text());
        }
        self.drafts.get(&session).cloned().unwrap_or_default()
    }

    /// Descarta o rascunho de uma sessao encerrada.
    pub fn forget(&mut self, session: SessionId) {
        self.drafts.remove(&session);
        if self.open == Some(session) {
            self.open = None;
            self.content = text_editor::Content::new();
        }
    }

    /// Confirma o envio: devolve (sessao, bytes para o PTY) e limpa o rascunho.
    /// `None` quando nao ha nada para enviar.
    pub fn take_submission(&mut self, mode: TermMode) -> Option<(SessionId, Vec<u8>)> {
        let session = self.open?;
        let text = trim_text(&self.content.text());
        if text.trim().is_empty() {
            return None;
        }
        self.drafts.remove(&session);
        self.open = None;
        self.content = text_editor::Content::new();
        Some((session, submission_bytes(&text, mode)))
    }

    fn stash(&mut self) {
        let Some(session) = self.open else {
            return;
        };
        let text = trim_text(&self.content.text());
        if text.is_empty() {
            self.drafts.remove(&session);
        } else {
            self.drafts.insert(session, text);
        }
    }
}

/// Token `@...` em edicao ate o cursor (`col` em bytes): `@` no inicio da linha ou apos
/// espaco, seguido de caracteres sem espaco nem `@`. Devolve o texto depois do `@`.
pub fn at_token(line: &str, col: usize) -> Option<&str> {
    let mut end = col.min(line.len());
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    let before = &line[..end];
    let start = before.rfind(|c: char| c.is_whitespace() || c == '@')?;
    if !before[start..].starts_with('@') {
        return None;
    }
    let preceded_ok = start == 0 || before[..start].ends_with(char::is_whitespace);
    preceded_ok.then(|| &before[start + 1..])
}

/// Ate `limit` caminhos que contem `query` (case-insensitive); nome do arquivo primeiro,
/// depois caminho mais curto, depois alfabetico.
pub fn filter_files(files: &[String], query: &str, limit: usize) -> Vec<String> {
    let q = query.to_lowercase();
    let mut hits: Vec<(bool, &String)> = files
        .iter()
        .filter_map(|f| {
            let lower = f.to_lowercase();
            if !lower.contains(&q) {
                return None;
            }
            let name = lower.rsplit('/').next().unwrap_or(&lower);
            Some((name.contains(&q), f))
        })
        .collect();
    hits.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then(a.1.len().cmp(&b.1.len()))
            .then(a.1.cmp(b.1))
    });
    hits.into_iter()
        .take(limit)
        .map(|(_, f)| f.clone())
        .collect()
}

/// Percorre `root` (largura primeiro) sem descer em pastas ignoradas, com limites de
/// entradas visitadas e de arquivos devolvidos.
pub fn collect_files(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = 0usize;
    let mut queue: VecDeque<PathBuf> = VecDeque::from([root.to_path_buf()]);
    while let Some(dir) = queue.pop_front() {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = read.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            seen += 1;
            if seen > MAX_SCAN_ENTRIES || out.len() >= MAX_FILES {
                return out;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name().to_string_lossy().to_string();
            if kind.is_dir() {
                if !SKIP_DIRS.contains(&name.as_str()) {
                    queue.push_back(entry.path());
                }
            } else if kind.is_file() {
                if let Ok(rel) = entry.path().strip_prefix(root) {
                    out.push(rel.to_string_lossy().replace('\\', "/"));
                }
            }
        }
    }
    out
}

/// `text_editor::Content::text` acrescenta um `\n` final; remove-o sem mexer no resto.
fn trim_text(text: &str) -> String {
    text.strip_suffix('\n').unwrap_or(text).to_string()
}

/// Bytes enviados ao PTY: o prompt como colagem (bracketed quando o modo pede) seguido de
/// um unico Enter, numa unica escrita.
pub fn submission_bytes(text: &str, mode: TermMode) -> Vec<u8> {
    let body = text.trim_end_matches(['\n', '\r', ' ', '\t']);
    let mut bytes = encode_paste(body, mode);
    bytes.push(b'\r');
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn twenty_lines() -> String {
        (1..=20)
            .map(|i| format!("linha {i}: reunião, ação, não, coração"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn count(haystack: &[u8], needle: &[u8]) -> usize {
        haystack
            .windows(needle.len())
            .filter(|w| *w == needle)
            .count()
    }

    #[test]
    fn bracketed_submission_is_one_paste_plus_one_enter() {
        let text = twenty_lines();
        let bytes = submission_bytes(&text, TermMode::BRACKETED_PASTE);
        assert!(bytes.starts_with(b"\x1b[200~"));
        assert!(bytes.ends_with(b"\x1b[201~\r"));
        assert_eq!(count(&bytes, b"\x1b[200~"), 1);
        assert_eq!(count(&bytes, b"\x1b[201~"), 1);
        // Unico Enter fora da colagem: o final.
        let end = bytes.len() - 1;
        let marker = bytes.windows(6).rposition(|w| w == b"\x1b[201~").unwrap();
        assert_eq!(marker + 6, end);
        // Dentro da colagem, um separador por quebra de linha (19), nenhum extra.
        let inner = &bytes[6..marker];
        assert_eq!(inner.iter().filter(|b| **b == b'\r').count(), 19);
        assert!(!inner.windows(2).any(|w| w == b"\r\r"));
        let decoded = String::from_utf8(inner.to_vec()).unwrap();
        assert_eq!(decoded.replace('\r', "\n"), text);
        assert!(decoded.contains("reunião") && decoded.contains("coração"));
    }

    #[test]
    fn trailing_newlines_do_not_add_enters() {
        let bytes = submission_bytes("oi\n\n", TermMode::BRACKETED_PASTE);
        assert_eq!(bytes, b"\x1b[200~oi\x1b[201~\r".to_vec());
        let plain = submission_bytes("oi", TermMode::empty());
        assert_eq!(plain, b"oi\r".to_vec());
    }

    #[test]
    fn paste_end_marker_is_stripped() {
        let bytes = submission_bytes("a\x1b[201~b", TermMode::BRACKETED_PASTE);
        assert_eq!(count(&bytes, b"\x1b[201~"), 1);
    }

    #[test]
    fn draft_survives_esc_and_tab_switch_per_session() {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let mut c = ComposerState::new();

        c.open(a);
        c.perform(text_editor::Action::Edit(text_editor::Edit::Paste(
            "rascunho A\nsegunda".to_string().into(),
        )));
        c.close(); // Esc
        assert_eq!(c.open_session(), None);
        assert_eq!(c.draft(a), "rascunho A\nsegunda");

        // Outra aba tem rascunho proprio e comeca vazio.
        c.open(b);
        assert_eq!(c.content.text().trim(), "");
        c.perform(text_editor::Action::Edit(text_editor::Edit::Paste(
            "so B".to_string().into(),
        )));
        // Trocar direto de A para B sem Esc tambem preserva.
        c.open(a);
        assert_eq!(trim_text(&c.content.text()), "rascunho A\nsegunda");
        assert_eq!(c.draft(b), "so B");
    }

    #[test]
    fn at_token_extraction() {
        assert_eq!(at_token("revise @apps/or", 15), Some("apps/or"));
        assert_eq!(at_token("@app", 4), Some("app"));
        assert_eq!(at_token("revise @", 8), Some(""));
        assert_eq!(at_token("revise apps", 11), None);
        assert_eq!(at_token("mail a@b.com", 12), None);
        assert_eq!(at_token("revise @apps e", 14), None);
        assert_eq!(at_token("@a@b", 4), None);
        assert_eq!(at_token("x @abc", 4), Some("a"));
    }

    #[test]
    fn filter_orders_name_match_then_short_then_alpha() {
        let files: Vec<String> = [
            "apps/orbit/src/app.rs",
            "app.rs",
            "docs/app-notes/readme.md",
            "apps/zeta.rs",
            "apps/alpha.rs",
            "other/x.txt",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let r = filter_files(&files, "APP", 6);
        assert_eq!(
            r,
            vec![
                "app.rs",
                "apps/orbit/src/app.rs",
                "apps/zeta.rs",
                "apps/alpha.rs",
                "docs/app-notes/readme.md"
            ]
        );
        assert_eq!(filter_files(&files, "app", 2).len(), 2);
        assert!(filter_files(&files, "zzz", 6).is_empty());
    }

    #[test]
    fn accept_replaces_token_keeping_at() {
        let mut c = ComposerState::new();
        c.open(Uuid::new_v4());
        c.files = vec!["apps/orbit/src/app.rs".into(), "README.md".into()];
        c.perform(text_editor::Action::Edit(text_editor::Edit::Paste(
            "revise @apps/or".to_string().into(),
        )));
        assert_eq!(c.suggestions(), ["apps/orbit/src/app.rs"]);
        c.accept_suggestion();
        assert_eq!(
            trim_text(&c.content.text()),
            "revise @apps/orbit/src/app.rs "
        );
        assert!(!c.list_open());
    }

    #[test]
    fn list_hidden_without_token_and_esc_dismisses_until_edit() {
        let mut c = ComposerState::new();
        c.open(Uuid::new_v4());
        c.files = vec!["a/bar.rs".into()];
        c.perform(text_editor::Action::Edit(text_editor::Edit::Paste(
            "sem token".to_string().into(),
        )));
        assert!(!c.list_open());
        c.perform(text_editor::Action::Edit(text_editor::Edit::Paste(
            " @b".to_string().into(),
        )));
        assert!(c.list_open());
        c.dismiss_suggestions();
        assert!(!c.list_open());
        // Nova edicao reabre a lista quando ainda ha resultado.
        c.perform(text_editor::Action::Edit(text_editor::Edit::Insert('a')));
        assert!(c.list_open());
    }

    #[test]
    fn navigation_wraps() {
        let mut c = ComposerState::new();
        c.open(Uuid::new_v4());
        c.files = vec!["x1.rs".into(), "x2.rs".into()];
        c.perform(text_editor::Action::Edit(text_editor::Edit::Paste(
            "@x".to_string().into(),
        )));
        assert_eq!(c.active_suggestion(), 0);
        c.suggestion_prev();
        assert_eq!(c.active_suggestion(), 1);
        c.suggestion_next();
        assert_eq!(c.active_suggestion(), 0);
    }

    #[test]
    fn collect_skips_ignored_dirs() {
        let base = std::env::temp_dir().join(format!("orbit-comp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("src")).unwrap();
        std::fs::create_dir_all(base.join("target")).unwrap();
        std::fs::create_dir_all(base.join("node_modules/x")).unwrap();
        std::fs::write(base.join("src/a.rs"), "").unwrap();
        std::fs::write(base.join("target/b.rs"), "").unwrap();
        std::fs::write(base.join("node_modules/x/c.js"), "").unwrap();
        std::fs::write(base.join("top.md"), "").unwrap();
        let mut f = collect_files(&base);
        f.sort();
        assert_eq!(f, vec!["src/a.rs", "top.md"]);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn submit_clears_draft_and_closes() {
        let a = Uuid::new_v4();
        let mut c = ComposerState::new();
        assert!(c.take_submission(TermMode::empty()).is_none());
        c.open(a);
        assert!(c.take_submission(TermMode::empty()).is_none());
        c.perform(text_editor::Action::Edit(text_editor::Edit::Paste(
            "x\ny".to_string().into(),
        )));
        let (sid, bytes) = c.take_submission(TermMode::BRACKETED_PASTE).unwrap();
        assert_eq!(sid, a);
        assert_eq!(bytes, b"\x1b[200~x\ry\x1b[201~\r".to_vec());
        assert_eq!(c.open_session(), None);
        assert_eq!(c.draft(a), "");
    }
}
