//! Um arquivo com edições não salvas mudou fora do Orbit: o aviso aparece na hora, com o que dá
//! para fazer, e não só quando a pessoa salva.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Msg {
    Merge,
    UseDisk,
    KeepMine,
    /// Abre a versão do disco em outra aba, só para olhar.
    ShowDisk,
}

impl OrbitApp {
    /// Confere os arquivos abertos no disco: recarrega o que está na tela, se não tiver edições,
    /// e avisa dos que têm.
    pub(super) fn check_editors_on_disk(&mut self) {
        let lh = self.editor_line_height();
        let active = self.active_file_id();
        let mut elsewhere = Vec::new();
        for (id, doc) in &mut self.editors {
            let on_screen = active == Some(*id);
            if doc.is_dirty() {
                if doc.check_conflict() && !on_screen {
                    elsewhere.push(doc.file_name());
                }
            } else if on_screen
                && doc.reload_if_changed_on_disk(lh)
                && self.lsp_files.contains_key(id)
            {
                self.lsp_pending.insert(*id);
            }
        }
        if !elsewhere.is_empty() {
            elsewhere.sort();
            self.block_notice = Some(trf(
                "{name} mudou fora do Orbit e tem alterações suas não salvas. Abra a aba para escolher.",
                &[("name", &elsewhere.join(", "))],
            ));
        }
    }

    pub(super) fn handle_disk_conflict(&mut self, msg: Msg) -> Task<Message> {
        if msg == Msg::ShowDisk {
            let Some(doc) = self.active_editor() else {
                return Task::none();
            };
            let path = doc.path.clone();
            let title = trf("{name} (no disco)", &[("name", &doc.file_name())]);
            return match EditorDocument::from_file(path.clone()) {
                Ok(disk) => {
                    let task = self.open_virtual_buffer(title, &disk.serialize_text());
                    if let Some(doc) = self.active_editor_mut() {
                        doc.color_as(&path);
                    }
                    task
                }
                Err(err) => {
                    self.block_notice = Some(err);
                    Task::none()
                }
            };
        }
        let task = self.editor_replace_step(|doc, lh| {
            match msg {
                Msg::Merge => doc.merge_disk(lh),
                Msg::UseDisk => doc.use_disk(lh),
                Msg::KeepMine => doc.keep_mine(),
                Msg::ShowDisk => {}
            }
            Some(scrollable::AbsoluteOffset {
                x: 0.0,
                y: doc.viewport_y,
            })
        });
        Task::batch([task, focus_code_editor()])
    }

    pub(super) fn view_disk_conflict_strip(
        &self,
        doc: &EditorDocument,
    ) -> Option<Element<'_, Message>> {
        let tokens = self.active_tokens;
        let note = doc.conflict_note()?;
        let action = |label: &'static str, msg: Msg, style: fn(&Theme, button::Status) -> _| {
            button(ui_text(label, tokens).size(12).wrapping(Wrapping::None))
                .padding([4, 10])
                .style(style)
                .on_press(Message::DiskConflict(msg))
        };
        Some(editor_strip(
            row![
                iced::widget::column![
                    ui_text(
                        trf(
                            "{name} mudou fora do Orbit, e você tem alterações não salvas aqui.",
                            &[("name", &doc.file_name())],
                        ),
                        tokens,
                    )
                    .size(12),
                    ui_text(note, tokens).size(11).color(tokens.text_muted),
                ]
                .spacing(2)
                .width(Length::Fill),
                action(
                    tr("Ver a do disco"),
                    Msg::ShowDisk,
                    theme::icon_ghost_button
                ),
                action(tr("Usar a do disco"), Msg::UseDisk, theme::secondary_button),
                action(tr("Manter a minha"), Msg::KeepMine, theme::secondary_button),
                action(tr("Juntar as duas"), Msg::Merge, theme::primary_button),
            ],
            tokens,
        ))
    }
}
