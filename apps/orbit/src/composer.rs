//! Compositor de prompt multilinha para o terminal (Ctrl+Shift+I).
//!
//! Overlay ancorado no painel do terminal: o texto fica num `text_editor` e so vai ao PTY
//! quando o usuario confirma (Ctrl+Enter), numa unica escrita. O rascunho de cada sessao
//! (painel) vive em memoria e sobrevive a Esc, troca de aba e reabertura.

use std::collections::HashMap;

use iced::widget::text_editor;
use orbit_core::SessionId;
use orbit_term::{encode_paste, TermMode};

pub struct ComposerState {
    /// Sessao cujo compositor esta aberto (o overlay so aparece se for a sessao ativa).
    open: Option<SessionId>,
    pub content: text_editor::Content,
    drafts: HashMap<SessionId, String>,
}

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
    }

    /// Fecha mantendo o rascunho (Esc).
    pub fn close(&mut self) {
        self.stash();
        self.open = None;
        self.content = text_editor::Content::new();
    }

    pub fn perform(&mut self, action: text_editor::Action) {
        let edit = action.is_edit();
        self.content.perform(action);
        if edit {
            self.stash();
        }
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
