//! O lugar em que a pessoa estava no editor: rolagem ao trocar de aba e cursor ao fechar um painel.

use super::*;

/// O que estava na tela depois da última mensagem.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct EditorPlace {
    file: Option<FileId>,
    /// Um painel (paleta, Configurações, confirmação) recebia o teclado.
    covered: bool,
}

impl EditorPlace {
    /// Outra aba de arquivo apareceu. Todas usam a mesma rolagem do iced, então sem ajuste a
    /// aba nova abriria onde a anterior estava.
    fn switched_to(self, now: Self) -> bool {
        now.file.is_some() && now.file != self.file
    }

    fn uncovered(self, now: Self) -> bool {
        self.covered && !now.covered
    }
}

impl OrbitApp {
    /// Depois de cada mensagem.
    pub fn keep_editor_place(&mut self) -> Task<Message> {
        let now = EditorPlace {
            file: self.active_file_id(),
            covered: self.input_overlay_active(),
        };
        let before = std::mem::replace(&mut self.editor_place, now);
        let Some(doc) = self.active_editor() else {
            return Task::none();
        };
        let mut tasks = Vec::new();
        if before.switched_to(now) {
            tasks.push(scrollable::scroll_to(
                doc.scroll_id.clone(),
                scrollable::AbsoluteOffset {
                    x: 0.0,
                    y: doc.viewport_y,
                },
            ));
        }
        if before.uncovered(now) && !doc.find_open {
            tasks.push(focus_code_editor());
        }
        Task::batch(tasks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tab_gets_its_scroll_back_and_a_closed_panel_gives_the_keyboard_back() {
        let file = FileId::new_v4();
        let nothing = EditorPlace::default();
        let editing = EditorPlace {
            file: Some(file),
            covered: false,
        };
        let covered = EditorPlace {
            covered: true,
            ..editing
        };
        assert!(nothing.switched_to(editing));
        assert!(!editing.switched_to(editing));
        assert!(!editing.switched_to(nothing));
        assert!(!editing.switched_to(covered));
        assert!(covered.uncovered(editing));
        assert!(!editing.uncovered(covered));
        assert!(!editing.uncovered(editing));
    }
}
