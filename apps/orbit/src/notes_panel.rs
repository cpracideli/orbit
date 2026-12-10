use std::fs;
use std::path::{Path, PathBuf};

use chrono::Local;
use iced::widget::{markdown, text_editor};
use orbit_core::{
    atomic_write, create_note_in_vault, ensure_daily_note, ensure_project_note,
    preprocess_markdown_for_render, split_wikilink_target_and_heading, Backlink, NoteMeta,
    VaultIndex,
};

/// State for Orbit's Obsidian vault notes panel.
pub struct NotesPanel {
    open: bool,
    index: VaultIndex,
    pub search_query: String,
    pub selected_tag: Option<String>,
    active_note_path: Option<PathBuf>,
    active_heading: Option<String>,
    active_content: String,
    markdown_items: Vec<markdown::Item>,
    editing: bool,
    pub editor_content: text_editor::Content,
    editor_dirty: bool,
    pub creating_note: bool,
    pub new_note_input: String,
    pub notice: Option<String>,
    pub error: Option<String>,
}

impl NotesPanel {
    pub fn new(vaults: &[PathBuf], open: bool) -> Self {
        let index = VaultIndex::scan(vaults);
        Self {
            open,
            index,
            search_query: String::new(),
            selected_tag: None,
            active_note_path: None,
            active_heading: None,
            active_content: String::new(),
            markdown_items: Vec::new(),
            editing: false,
            editor_content: text_editor::Content::new(),
            editor_dirty: false,
            creating_note: false,
            new_note_input: String::new(),
            notice: None,
            error: None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn set_open(&mut self, open: bool) {
        self.open = open;
    }

    pub fn toggle_open(&mut self) -> bool {
        self.open = !self.open;
        self.open
    }

    pub fn index(&self) -> &VaultIndex {
        &self.index
    }

    pub fn active_note_path(&self) -> Option<&Path> {
        self.active_note_path.as_deref()
    }

    pub fn active_note_meta(&self) -> Option<&NoteMeta> {
        let path = self.active_note_path.as_deref()?;
        self.index.note_by_path(path)
    }

    pub fn active_heading(&self) -> Option<&str> {
        self.active_heading.as_deref()
    }

    pub fn markdown_items(&self) -> &[markdown::Item] {
        &self.markdown_items
    }

    pub fn is_editing(&self) -> bool {
        self.editing
    }

    pub fn is_editor_dirty(&self) -> bool {
        self.editor_dirty
    }

    pub fn active_backlinks(&self) -> &[Backlink] {
        match self.active_note_path.as_deref() {
            Some(path) => self.index.backlinks_for(path),
            None => &[],
        }
    }

    pub fn filtered_notes(&self) -> Vec<&NoteMeta> {
        self.index
            .search(&self.search_query, self.selected_tag.as_deref())
    }

    pub fn rescan(&mut self, vaults: &[PathBuf]) {
        self.index = VaultIndex::scan(vaults);
        if let Some(ref tag) = self.selected_tag {
            if !self.index.tags().iter().any(|(t, _)| t == tag) {
                self.selected_tag = None;
            }
        }
        if let Some(path) = self.active_note_path.clone() {
            if !path.is_file() {
                self.clear_active_note();
            } else if !self.editor_dirty {
                let heading = self.active_heading.clone();
                let _ = self.open_note(path, heading);
            }
        }
    }

    pub fn clear_active_note(&mut self) {
        self.active_note_path = None;
        self.active_heading = None;
        self.active_content.clear();
        self.markdown_items.clear();
        self.editing = false;
        self.editor_content = text_editor::Content::new();
        self.editor_dirty = false;
    }

    pub fn open_note(&mut self, path: PathBuf, heading: Option<String>) -> Result<(), String> {
        let content = fs::read_to_string(&path)
            .map_err(|err| format!("Não foi possível ler {}: {err}", path.display()))?;
        let canonical = dunce::canonicalize(&path).unwrap_or(path);
        self.active_note_path = Some(canonical);
        self.active_heading = heading.filter(|h| !h.trim().is_empty());
        self.active_content = content;
        self.rebuild_markdown_preview();
        self.editor_content = text_editor::Content::with_text(&self.active_content);
        self.editor_dirty = false;
        self.editing = false;
        self.error = None;
        Ok(())
    }

    pub fn open_wikilink(&mut self, raw_target: &str) -> Result<PathBuf, String> {
        let (target, heading) = split_wikilink_target_and_heading(raw_target);
        if target.is_empty() {
            if heading.is_some() && self.active_note_path.is_some() {
                self.active_heading = heading;
                return Ok(self.active_note_path.clone().unwrap_or_default());
            }
            return Err("Link de nota vazio".to_string());
        }

        if self.index.vaults().is_empty() {
            return Err(format!(
                "Configure um vault em Configurações para abrir [[{raw_target}]]"
            ));
        }

        let Some(note) = self.index.resolve_wikilink(&target) else {
            return Err(format!(
                "Nota [[{raw_target}]] não encontrada nos vaults configurados"
            ));
        };
        let path = note.path.clone();
        self.open_note(path.clone(), heading)?;
        Ok(path)
    }

    pub fn set_editing(&mut self, editing: bool) {
        if self.active_note_path.is_none() {
            self.editing = false;
            return;
        }
        if editing && !self.editing {
            self.editor_content = text_editor::Content::with_text(&self.active_content);
            self.editor_dirty = false;
        }
        self.editing = editing;
    }

    pub fn apply_editor_action(&mut self, action: text_editor::Action) {
        let is_edit = action.is_edit();
        self.editor_content.perform(action);
        if is_edit {
            self.editor_dirty = true;
            self.notice = None;
            self.error = None;
        }
    }

    pub fn save_active_note(&mut self, vaults: &[PathBuf]) -> Result<(), String> {
        let Some(path) = self.active_note_path.clone() else {
            return Err("Nenhuma nota aberta".to_string());
        };
        let text = self.editor_content.text();
        atomic_write(&path, text.as_bytes())
            .map_err(|err| format!("Erro ao salvar nota: {err}"))?;
        self.active_content = text;
        self.rebuild_markdown_preview();
        self.editor_dirty = false;
        self.index = VaultIndex::scan(vaults);
        self.error = None;
        self.notice = Some("Nota salva".to_string());
        Ok(())
    }

    pub fn open_project_note(
        &mut self,
        workspace_name: &str,
        vaults: &[PathBuf],
    ) -> Result<(PathBuf, bool), String> {
        let Some(primary) = vaults.first() else {
            return Err("Configure ao menos um vault em Configurações primeiro".to_string());
        };
        let (path, created) = ensure_project_note(primary, workspace_name)
            .map_err(|err| format!("Erro ao abrir nota do projeto: {err}"))?;
        self.index = VaultIndex::scan(vaults);
        self.open_note(path.clone(), None)?;
        if created {
            self.set_editing(true);
            self.notice = Some(format!(
                "Nota do projeto criada: Projects/{workspace_name}.md"
            ));
        } else {
            self.notice = None;
        }
        Ok((path, created))
    }

    pub fn open_daily_note(&mut self, vaults: &[PathBuf]) -> Result<(PathBuf, bool), String> {
        let Some(primary) = vaults.first() else {
            return Err("Configure ao menos um vault em Configurações primeiro".to_string());
        };
        let today = Local::now().date_naive();
        let (path, created) = ensure_daily_note(primary, today)
            .map_err(|err| format!("Erro ao abrir nota diária: {err}"))?;
        self.index = VaultIndex::scan(vaults);
        self.open_note(path.clone(), None)?;
        if created {
            self.set_editing(true);
            self.notice = Some(format!(
                "Daily note criada: Daily/{}.md",
                today.format("%Y-%m-%d")
            ));
        } else {
            self.notice = None;
        }
        Ok((path, created))
    }

    pub fn begin_create_note(&mut self) {
        self.creating_note = true;
        self.new_note_input.clear();
        self.error = None;
        self.notice = None;
    }

    pub fn cancel_create_note(&mut self) {
        self.creating_note = false;
        self.new_note_input.clear();
    }

    pub fn submit_create_note(&mut self, vaults: &[PathBuf]) -> Result<PathBuf, String> {
        let Some(primary) = vaults.first() else {
            return Err("Configure ao menos um vault em Configurações primeiro".to_string());
        };
        let raw_name = self.new_note_input.trim().to_string();
        let path = create_note_in_vault(primary, &raw_name)
            .map_err(|err| format!("Erro ao criar nota: {err}"))?;
        self.creating_note = false;
        self.new_note_input.clear();
        self.index = VaultIndex::scan(vaults);
        self.open_note(path.clone(), None)?;
        self.set_editing(true);
        self.notice = Some("Nota criada".to_string());
        Ok(path)
    }

    pub fn toggle_tag_filter(&mut self, tag: &str) {
        if self.selected_tag.as_deref() == Some(tag) {
            self.selected_tag = None;
        } else {
            self.selected_tag = Some(tag.to_string());
        }
    }

    fn rebuild_markdown_preview(&mut self) {
        let processed = preprocess_markdown_for_render(&self.active_content);
        self.markdown_items = markdown::parse(&processed).collect();
    }
}
