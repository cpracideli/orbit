//! The open note of a vault: edited already formatted, and saved by itself.

use iced::widget::column;

use super::*;
use crate::git_panel::run_blocking;
use crate::live_note::{self, markdown::Target, Action};

const NOTE_ID: &str = "orbit-note-editor";
const NOTE_SCROLL_ID: &str = "orbit-note-scroll";
/// Widest the text gets. Longer lines are hard to follow.
const NOTE_WIDTH: f32 = 780.0;

#[derive(Debug, Clone)]
pub enum Msg {
    Do(Action),
    /// Time to look at the file, and to save.
    Tick,
    Indexed(u64, Option<orbit_core::VaultIndex>),
    /// The file and the note changed in the same lines.
    UseDisk,
    KeepMine,
    ShowDisk,
    /// The last save failed.
    Retry,
    Discard,
    /// Something was dragged in the list of notes.
    Tree(crate::tree_drag::Outcome),
    /// The links were put right after a move.
    Moved(Option<Box<super::note_move::Finished>>),
}

/// The note in a Markdown link to a file of the vault, like `[text](Projects/My%20note.md#Goals)`.
fn note_in_link(url: &str) -> Option<String> {
    let path = crate::deep_link::percent_decode(url);
    let (file, heading) = match path.split_once('#') {
        Some((file, heading)) => (file, Some(heading)),
        None => (path.as_str(), None),
    };
    let mut note = if file.is_empty() {
        String::new()
    } else {
        let stem = file.strip_suffix(".md").filter(|_| !file.contains(':'))?;
        stem.trim_start_matches(['.', '/']).to_string()
    };
    if let Some(heading) = heading {
        note.push('#');
        note.push_str(heading);
    }
    (!note.is_empty()).then_some(note)
}

/// Whether `path` is a Markdown note that the list of one of the vaults shows.
fn note_in_vaults(vaults: &[PathBuf], path: &Path) -> bool {
    let is_note = path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"));
    is_note
        && vaults.iter().any(|vault| {
            let vault = dunce::canonicalize(vault).unwrap_or_else(|_| vault.clone());
            path.strip_prefix(vault).is_ok_and(|inside| {
                !inside
                    .iter()
                    .any(|part| part.to_string_lossy().starts_with('.'))
            })
        })
}

impl OrbitApp {
    /// The note on screen has the keyboard.
    pub(super) fn note_has_keyboard(&self) -> bool {
        self.notes.is_writing()
            && self.tool_tab_active(ToolTabKind::Notes)
            && !self.floating.is_focused()
    }

    /// Time between two looks at the open note, when there is something to look for.
    pub(super) fn note_tick_interval(&self) -> Option<StdDuration> {
        let note = self.notes.note()?;
        if !note.is_safe() {
            Some(StdDuration::from_millis(500))
        } else {
            self.tool_tab_active(ToolTabKind::Notes)
                .then_some(StdDuration::from_millis(1500))
        }
    }

    pub(super) fn focus_note(&self) -> Task<Message> {
        live_note::focus(live_note::Id::new(NOTE_ID))
    }

    /// The note that was asked for is open: it is ready to write in, with no other click.
    pub(super) fn focus_opened_note(&self) -> Task<Message> {
        if self.notes.error.is_none() {
            self.focus_note()
        } else {
            Task::none()
        }
    }

    /// A note of a vault opens already formatted, whatever opened it: the explorer, a search, a
    /// link. `None` leaves the file to the code editor.
    pub(super) fn open_as_note(
        &mut self,
        path: &Path,
        line: Option<usize>,
    ) -> Option<Task<Message>> {
        if !self.config.panels.notes {
            return None;
        }
        let path = dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        // The list leaves out the ones that are too large, and so does the note editor.
        let fits = std::fs::metadata(&path).is_ok_and(|m| m.len() <= orbit_core::MAX_NOTE_BYTES);
        if !fits || !note_in_vaults(&self.config.vaults, &path) {
            return None;
        }
        // Whoever is editing it as text goes on there.
        let as_text = self.active_tabs().is_some_and(|tabs| {
            let active = self.active_file_id();
            tabs.file_ids().into_iter().any(|id| {
                self.editors
                    .get(&id)
                    .is_some_and(|doc| doc.path == path && (doc.is_dirty() || active == Some(id)))
            })
        });
        if as_text {
            return None;
        }
        if let Err(err) = self.notes.open_note_at_line(path, line) {
            self.block_notice = Some(err);
            return None;
        }
        self.block_notice = None;
        self.remote_tabs.active = None;
        self.open_tool_tab(ToolTabKind::Notes);
        self.sync_terminal_focus();
        self.persist_state();
        Some(Task::batch([
            self.focus_note(),
            self.scan_vaults_if_stale(),
        ]))
    }

    pub(super) fn handle_note(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Do(action) => return self.handle_note_action(action),
            Msg::Tick => self.notes.tick(),
            Msg::Indexed(number, index) => {
                self.notes.finish_scan(number, index);
                self.vault_jobs.forget_contexts();
                self.queue_vault_context(self.active_workspace);
            }
            Msg::UseDisk => self.notes.use_disk(),
            Msg::KeepMine => self.notes.keep_mine(),
            Msg::ShowDisk => {
                if let Some(path) = self.notes.active_note_path().map(Path::to_path_buf) {
                    return self.open_file_as_text(path, None, None);
                }
            }
            Msg::Retry => self.notes.save(),
            Msg::Discard => self.notes.discard(),
            Msg::Tree(outcome) => return self.handle_note_tree(outcome),
            Msg::Moved(finished) => self.finish_note_move(finished),
        }
        self.scan_vaults_if_stale()
    }

    /// Read links, tags and titles again after a save, away from the window.
    pub(super) fn scan_vaults_if_stale(&mut self) -> Task<Message> {
        let Some(number) = self.notes.start_scan() else {
            return Task::none();
        };
        let vaults = self.config.vaults.clone();
        Task::perform(
            run_blocking(move || orbit_core::VaultIndex::scan(&vaults)),
            move |index| Message::Note(Msg::Indexed(number, index)),
        )
    }

    fn handle_note_action(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::Focus(focused) => {
                if focused {
                    self.floating.set_focused(false);
                }
                self.notes.set_writing(focused);
                self.sync_terminal_focus();
            }
            Action::ScrollBy(y) => {
                return scrollable::scroll_by(
                    scrollable::Id::new(NOTE_SCROLL_ID),
                    scrollable::AbsoluteOffset { x: 0.0, y },
                );
            }
            Action::Command { code, lang, run } => {
                let code = note_cells::clean_code(&lang, &code);
                if !code.is_empty() {
                    return self.run_note_command(code, run);
                }
            }
            Action::Open(Target::Tag(tag)) => {
                self.notes.toggle_tag_filter(&tag.to_lowercase());
            }
            Action::Open(Target::Url(url)) => {
                if let Some(note) = note_in_link(&url) {
                    return self.open_note_link(&note);
                }
                let external = self.modifiers.shift();
                self.open_web_url(&url, external);
            }
            Action::Open(Target::Note(target)) => return self.open_note_link(&target),
            edit => self.notes.act(&edit),
        }
        Task::none()
    }

    /// Open the note a link names, or create it, as in Obsidian.
    fn open_note_link(&mut self, target: &str) -> Task<Message> {
        let vault = self.notes_target_vault();
        let template = self.note_template_text();
        if let Err(err) = self.notes.open_or_create_wikilink(
            target,
            &self.config.vaults,
            vault.as_deref(),
            template.as_deref(),
        ) {
            self.notes.error = Some(err);
        }
        self.focus_opened_note()
    }

    /// Run the shell block of a note, or only put it at the prompt.
    fn run_note_command(&mut self, code: String, run: bool) -> Task<Message> {
        let name = self
            .notes
            .active_note_meta()
            .map(|meta| meta.title.clone())
            .unwrap_or_else(|| tr("Nota").to_string());
        let outcome = self.snippet_runner.start(orbit_core::snippets::Snippet {
            name,
            command: code,
            description: String::new(),
        });
        // Sem variáveis o runner já devolve "rodar"; o botão Inserir vira inserir.
        let outcome = match outcome {
            snippet_runner::Outcome::Run { name, command } if !run => {
                snippet_runner::Outcome::Insert { name, command }
            }
            other => other,
        };
        self.apply_snippet_outcome(outcome)
    }

    fn view_note_choice(&self) -> Option<Element<'_, Message>> {
        let tokens = self.active_tokens;
        let note = self.notes.note()?;
        let action = |label: &'static str, msg: Msg| {
            button(ui_text(label, tokens).size(12).wrapping(Wrapping::None))
                .padding([4, 10])
                .style(theme::secondary_button)
                .on_press(Message::Note(msg))
        };
        let about = |title: String, detail: String| {
            column![
                ui_text(title, tokens).size(12),
                ui_text(detail, tokens).size(11).color(tokens.text_muted),
            ]
            .spacing(2)
            .width(Length::Fill)
        };
        let content = if note.has_conflict() {
            row![
                about(
                    tr("A nota mudou fora do Orbit nas mesmas linhas que você mudou aqui.")
                        .to_string(),
                    tr("Nada foi perdido. Escolha com qual versão continuar.").to_string(),
                ),
                action(tr("Ver a do disco"), Msg::ShowDisk),
                action(tr("Usar a do disco"), Msg::UseDisk),
                action(tr("Manter a minha"), Msg::KeepMine),
            ]
        } else {
            row![
                about(
                    tr("As últimas mudanças ainda não foram salvas.").to_string(),
                    note.error()?.to_string(),
                ),
                action(tr("Descartar"), Msg::Discard),
                action(tr("Tentar de novo"), Msg::Retry),
            ]
        };
        Some(editor_strip(content, tokens))
    }

    pub(super) fn view_notes_stage(&self) -> Element<'_, Message> {
        let tokens = self.active_tokens;
        let Some(note) = self
            .notes
            .note()
            .filter(|note| !self.config.vaults.is_empty() || !note.is_safe())
        else {
            return self.view_no_note();
        };
        let path = note.path();
        let meta = self.notes.active_note_meta();
        let title = meta
            .map(|m| m.title.clone())
            .or_else(|| path.file_stem().map(|s| s.to_string_lossy().to_string()))
            .unwrap_or_else(|| tr("Nota").to_string());
        let place = meta
            .map(|m| m.relative_path.clone())
            .unwrap_or_else(|| path.display().to_string());
        let (state, color) = if note.has_conflict() || note.error().is_some() {
            (tr("Não salva"), tokens.warning)
        } else if note.is_dirty() {
            (tr("Salvando..."), tokens.text_muted)
        } else if note.is_missing() {
            (tr("Apagada do disco"), tokens.warning)
        } else {
            (tr("Salva"), tokens.text_muted)
        };
        let tip = |content: Element<'static, Message>, label: &'static str| {
            tooltip(
                content,
                container(
                    text(label)
                        .size(11)
                        .font(tokens.font_medium())
                        .color(tokens.text_primary),
                )
                .padding([4, 8])
                .style(theme::tooltip_box),
                tooltip::Position::Bottom,
            )
            .gap(6)
        };
        let small = |icon: Icon, msg: Message| -> Element<'static, Message> {
            button(icons::icon(icon, 11.0, tokens.text_muted))
                .padding([4, 5])
                .style(theme::icon_ghost_button)
                .on_press(msg)
                .into()
        };

        let mut header = row![column![
            text(title)
                .size(13)
                .font(tokens.font_semibold())
                .color(tokens.text_primary)
                .wrapping(Wrapping::None),
            row![
                container(
                    ui_text(place, tokens)
                        .size(10)
                        .color(tokens.text_muted)
                        .wrapping(Wrapping::None)
                )
                .clip(true),
                ui_text(state, tokens)
                    .size(10)
                    .color(color)
                    .wrapping(Wrapping::None),
            ]
            .spacing(8),
        ]
        .spacing(1)
        .width(Length::Fill)
        .clip(true)]
        .spacing(4)
        .align_y(Alignment::Center);
        if meta.is_some_and(|m| m.obsidian_url().is_some()) {
            header = header.push(tip(
                button(ui_text("Obsidian", tokens).size(10))
                    .padding([4, 8])
                    .style(theme::secondary_button)
                    .on_press(Message::NotesOpenInObsidian)
                    .into(),
                tr("Abrir no Obsidian"),
            ));
        }
        header = header
            .push(tip(
                small(
                    Icon::ExternalLink,
                    Message::NotesOpenInEditorTab(path.to_path_buf()),
                ),
                tr("Abrir o arquivo no editor"),
            ))
            .push(tip(
                small(Icon::Close, Message::NotesCloseActiveNote),
                tr("Fechar a nota"),
            ));

        let mut page = column![].spacing(12);
        if let Some(meta) = meta.filter(|m| !m.tags.is_empty()) {
            let tags = meta.tags.iter().map(|tag| {
                button(ui_text(format!("#{tag}"), tokens).size(10))
                    .padding([2, 6])
                    .style(theme::choice_button(
                        self.notes.selected_tag.as_deref() == Some(tag.as_str()),
                    ))
                    .on_press(Message::NotesToggleTag(tag.clone()))
                    .into()
            });
            page = page.push(container(row(tags).spacing(4).wrap()).padding([0, 6]));
        }
        let (opened, moves) = self.notes.place();
        page = page
            .push(
                live_note::live_note(
                    &note.buffer,
                    live_note::Id::new(NOTE_ID),
                    tokens,
                    self.appearance.font_for_style(false, false),
                    |action| Message::Note(Msg::Do(action)),
                )
                .blink(self.config.cursor_blink)
                .opened(opened, moves)
                .covered(self.floating.is_focused()),
            )
            .push(horizontal_rule(1).style(theme::subtle_rule))
            .push(container(self.view_backlinks()).padding([0, 6]));

        let mut stage = column![container(header).padding(Padding {
            top: 12.0,
            right: 16.0,
            bottom: 8.0,
            left: 16.0,
        })];
        stage = stage.push_maybe(self.view_note_choice());
        stage = stage.push(
            scrollable(
                container(
                    container(page)
                        .max_width(NOTE_WIDTH)
                        .padding([8, 20])
                        .width(Length::Fill),
                )
                .center_x(Length::Fill),
            )
            .id(scrollable::Id::new(NOTE_SCROLL_ID))
            .height(Length::Fill)
            .width(Length::Fill)
            .direction(theme::thin_scroll())
            .style(theme::subtle_scrollbar),
        );
        container(stage)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(theme::editor_root_container)
            .into()
    }

    fn view_no_note(&self) -> Element<'_, Message> {
        let tokens = self.active_tokens;
        let (message, label, msg) = if self.config.vaults.is_empty() {
            (
                tr("Configure um vault Obsidian para abrir notas."),
                tr("Configurar vault"),
                Message::OpenSettingsNotes,
            )
        } else {
            (
                tr("Selecione uma nota na lista ao lado."),
                tr("Nota de hoje"),
                Message::NotesOpenDailyNote,
            )
        };
        container(
            column![
                icons::icon(Icon::FileMarkdown, 22.0, tokens.text_muted),
                ui_text(message, tokens).size(12).color(tokens.text_muted),
                button(ui_text(label, tokens).size(11))
                    .padding([6, 12])
                    .style(theme::secondary_button)
                    .on_press(msg),
            ]
            .spacing(10)
            .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .style(theme::editor_root_container)
        .into()
    }

    fn view_backlinks(&self) -> Element<'_, Message> {
        let tokens = self.active_tokens;
        let backlinks = self.notes.active_backlinks();
        let mut list = column![text(format!("Backlinks ({})", backlinks.len()))
            .size(10)
            .font(tokens.font_semibold())
            .color(tokens.text_muted)]
        .spacing(4);
        if backlinks.is_empty() {
            list = list.push(
                ui_text(tr("Nenhuma outra nota aponta para esta."), tokens)
                    .size(11)
                    .color(tokens.text_muted),
            );
        }
        for link in backlinks {
            let label = match link.heading.as_deref() {
                Some(heading) => format!("{} (#{heading})", link.source_title),
                None => link.source_title.clone(),
            };
            list = list.push(
                button(
                    column![
                        row![
                            icons::icon(Icon::Link, 10.0, tokens.accent),
                            text(label)
                                .size(11)
                                .font(tokens.font_medium())
                                .color(tokens.text_primary),
                        ]
                        .spacing(5)
                        .align_y(Alignment::Center),
                        ui_text(link.context.clone(), tokens)
                            .size(10)
                            .color(tokens.text_muted),
                    ]
                    .spacing(2),
                )
                .width(Length::Fill)
                .padding([5, 7])
                .style(theme::nav_item_button(false))
                .on_press(Message::NotesSelectNote(link.source_path.clone())),
            );
        }
        list.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_markdown_file_of_a_vault_is_a_note() {
        let vaults = [PathBuf::from("/nowhere/Vault")];
        let is_note = |path: &str| note_in_vaults(&vaults, Path::new(path));
        assert!(is_note("/nowhere/Vault/Plan.md"));
        assert!(is_note("/nowhere/Vault/Projects/Plan.MD"));
        assert!(!is_note("/nowhere/Vault/data.json"));
        assert!(!is_note("/nowhere/Vault/.obsidian/x.md"));
        assert!(!is_note("/nowhere/project/README.md"));
        assert!(!is_note("/nowhere/Vault 2/Plan.md"));
    }

    #[test]
    fn links_to_files_of_the_vault_name_a_note() {
        let note = |url: &str| note_in_link(url).unwrap_or_default();
        assert_eq!(note("Projects/My%20note.md"), "Projects/My note");
        assert_eq!(note("../Plan.md#Goals"), "Plan#Goals");
        assert_eq!(note("#Goals"), "#Goals");
        assert_eq!(note("https://example.com/readme.md"), "");
        assert_eq!(note("https://example.com/#top"), "");
        assert_eq!(note("photo.png"), "");
    }
}
