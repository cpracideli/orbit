//! Menu do botão direito no Explorador, a confirmação antes da lixeira e o que acontece com os
//! arquivos abertos quando um item muda de nome ou sai do disco.

use super::*;
use crate::context_area::context_area;
use iced::widget::column;
use iced::Point;

const WIDTH: f32 = 232.0;
const ROW: f32 = 28.0;
/// Bordas, folgas e divisórias do cartão.
const EXTRA: f32 = 30.0;

#[derive(Debug, Clone)]
pub enum Msg {
    /// Botão direito no painel, na posição da janela. Vale para a pasta aberta, até a linha
    /// debaixo do mouse dizer qual é o item.
    OpenAt(Point),
    Target(PathBuf, bool),
    Close,
    Run(Action),
    /// Pede confirmação antes de mandar para a lixeira.
    AskDelete(PathBuf),
    CancelDelete,
    ConfirmDelete,
    Escape,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Open,
    NewFile,
    NewFolder,
    Terminal,
    ExternalEditor,
    FileManager,
    Mention,
    ReviewWithAgent,
    GenerateTests,
    CopyPath,
    CopyRelativePath,
    Rename,
    Delete,
}

impl Action {
    fn icon(self) -> Icon {
        match self {
            Self::Open => Icon::FileText,
            Self::NewFile => Icon::FilePlus,
            Self::NewFolder => Icon::FolderPlus,
            Self::Terminal => Icon::Terminal,
            Self::ExternalEditor => Icon::ExternalLink,
            Self::FileManager => Icon::FolderOpen,
            Self::Mention | Self::ReviewWithAgent => Icon::Agent,
            Self::GenerateTests => Icon::Check,
            Self::CopyPath | Self::CopyRelativePath => Icon::Copy,
            Self::Rename => Icon::Edit,
            Self::Delete => Icon::Trash,
        }
    }
}

/// Um item do menu, ou uma divisória.
type Entry = Option<Action>;

struct Menu {
    at: Point,
    target: PathBuf,
    is_dir: bool,
    /// A pasta do Explorador: não dá para renomear nem apagar por aqui.
    is_root: bool,
    editor: Option<ExternalEditor>,
}

impl Menu {
    fn entries(&self, has_session: bool) -> Vec<Entry> {
        let mut out: Vec<Entry> = Vec::new();
        if !self.is_dir {
            out.push(Some(Action::Open));
        }
        out.extend([
            Some(Action::NewFile),
            Some(Action::NewFolder),
            None,
            Some(Action::Terminal),
        ]);
        if self.editor.is_some() {
            out.push(Some(Action::ExternalEditor));
        }
        out.push(Some(Action::FileManager));
        out.push(None);
        if has_session && !self.is_root {
            out.push(Some(Action::Mention));
        }
        if !self.is_dir && !self.is_root {
            out.push(Some(Action::ReviewWithAgent));
            out.push(Some(Action::GenerateTests));
        }
        out.push(Some(Action::CopyPath));
        if !self.is_root {
            out.extend([
                Some(Action::CopyRelativePath),
                None,
                Some(Action::Rename),
                Some(Action::Delete),
            ]);
        }
        out
    }
}

/// Canto do menu para ele caber inteiro na janela.
fn place(at: Point, rows: usize, window: Size) -> Point {
    let height = rows as f32 * ROW + EXTRA;
    let fit = |at: f32, size: f32, room: f32| at.min(room - size - 8.0).max(8.0);
    Point::new(
        fit(at.x, WIDTH, window.width),
        fit(at.y, height, window.height),
    )
}

/// Onde fica `path` depois que `old` virou `new`.
fn moved(path: &Path, old: &Path, new: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(old).ok()?;
    Some(if rest.as_os_str().is_empty() {
        new.to_path_buf()
    } else {
        new.join(rest)
    })
}

#[derive(Default)]
pub(super) struct ExplorerMenu {
    menu: Option<Menu>,
    /// Item que espera a confirmação para ir para a lixeira.
    delete: Option<PathBuf>,
}

impl ExplorerMenu {
    pub(super) fn is_open(&self) -> bool {
        self.menu.is_some() || self.delete.is_some()
    }
}

impl OrbitApp {
    pub(super) fn handle_explorer_menu(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::OpenAt(at) => {
                self.explorer_menu.menu = Some(Menu {
                    at,
                    target: self.explorer.root().to_path_buf(),
                    is_dir: true,
                    is_root: true,
                    editor: ExternalEditor::first_installed(),
                });
                self.sync_terminal_focus();
            }
            Msg::Target(path, is_dir) => {
                if let Some(menu) = self.explorer_menu.menu.as_mut() {
                    self.explorer.select(path.clone());
                    menu.target = path;
                    menu.is_dir = is_dir;
                    menu.is_root = false;
                }
            }
            Msg::Close => {
                self.explorer_menu.menu = None;
                self.sync_terminal_focus();
            }
            Msg::Run(action) => {
                let Some(menu) = self.explorer_menu.menu.take() else {
                    return Task::none();
                };
                self.sync_terminal_focus();
                return self.run_explorer_action(action, menu);
            }
            Msg::AskDelete(path) => {
                self.explorer_menu.menu = None;
                self.explorer_menu.delete = Some(path);
                self.sync_terminal_focus();
            }
            Msg::CancelDelete => {
                self.explorer_menu.delete = None;
                self.sync_terminal_focus();
            }
            Msg::Escape => {
                self.explorer_menu.menu = None;
                self.explorer_menu.delete = None;
                self.sync_terminal_focus();
            }
            Msg::ConfirmDelete => {
                if let Some(path) = self.explorer_menu.delete.take() {
                    if let Err(err) = self.explorer.delete_to_trash(&path) {
                        self.explorer.set_error(err);
                    }
                    // Os arquivos abertos ficam nas abas, com o aviso de apagado.
                    let lh = self.editor_line_height();
                    for doc in self.editors.values_mut() {
                        if doc.path.starts_with(&path) {
                            doc.reload_if_changed_on_disk(lh);
                        }
                    }
                }
                self.sync_terminal_focus();
            }
        }
        Task::none()
    }

    fn run_explorer_action(&mut self, action: Action, menu: Menu) -> Task<Message> {
        let path = menu.target;
        let folder = if menu.is_dir {
            path.clone()
        } else {
            path.parent()
                .map_or_else(|| self.explorer.root().to_path_buf(), Path::to_path_buf)
        };
        let relative = path
            .strip_prefix(self.explorer.root())
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        match action {
            Action::Open => self.update(Message::ExplorerOpenFile(path)),
            Action::NewFile => self.update(Message::ExplorerStartNewFile(Some(folder))),
            Action::NewFolder => self.update(Message::ExplorerStartNewFolder(Some(folder))),
            Action::Terminal => self.update(Message::ExplorerOpenTerminalAt(folder)),
            Action::ExternalEditor => self.update(Message::ExplorerOpenInExternalEditor(path)),
            Action::FileManager => {
                if let Err(err) = open::that_detached(&folder) {
                    self.explorer.set_error(trf(
                        "Não foi possível abrir a pasta: {err}",
                        &[("err", &err)],
                    ));
                }
                Task::none()
            }
            Action::Mention
            | Action::ReviewWithAgent
            | Action::GenerateTests
            | Action::CopyPath
            | Action::CopyRelativePath => {
                let action = match action {
                    Action::Mention => FileAction::InsertMention,
                    Action::ReviewWithAgent => FileAction::ReviewWithAgent,
                    Action::GenerateTests => FileAction::GenerateTests,
                    Action::CopyPath => FileAction::CopyAbsolutePath,
                    _ => FileAction::CopyRelativePath,
                };
                self.run_palette_file_action(
                    action,
                    FileActionTarget {
                        path,
                        relative,
                        line: None,
                        changed: false,
                    },
                )
            }
            Action::Rename => self.update(Message::ExplorerStartRename(path)),
            Action::Delete => self.handle_explorer_menu(Msg::AskDelete(path)),
        }
    }

    /// Um item mudou de nome: as abas abertas acompanham, com o texto que ainda não foi salvo.
    pub(super) fn follow_renamed_files(&mut self, old: &Path, new: &Path) {
        let moves: Vec<(FileId, PathBuf)> = self
            .editors
            .iter()
            .filter_map(|(id, doc)| Some((*id, moved(&doc.path, old, new)?)))
            .collect();
        for (id, path) in moves {
            // O servidor de linguagem conhece o arquivo pelo caminho.
            let root = self.lsp_files.get(&id).cloned();
            if root.is_some() {
                self.lsp_close_file(id);
            }
            if let Some(doc) = self.editors.get_mut(&id) {
                doc.renamed_to(path);
            }
            if let Some(root) = root {
                self.lsp_open_file(id, root);
            }
        }
    }

    /// O painel do Explorador, que abre o menu com o botão direito.
    pub(super) fn explorer_with_menu<'a>(
        &self,
        panel: Element<'a, Message>,
    ) -> Element<'a, Message> {
        context_area(panel, |at| Message::ExplorerMenu(Msg::OpenAt(at)))
    }

    /// O menu ou a confirmação, por cima da janela.
    pub(super) fn view_explorer_menu(&self) -> Option<[Element<'_, Message>; 2]> {
        let tokens = self.active_tokens;
        if let Some(path) = &self.explorer_menu.delete {
            let backdrop = mouse_area(
                container(horizontal_space())
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .style(theme::palette_backdrop),
            )
            .on_press(Message::ExplorerMenu(Msg::CancelDelete));
            let overlay = container(self.view_delete_modal(path))
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .padding(Padding {
                    top: 110.0,
                    ..Padding::from(24.0)
                });
            return Some([backdrop.into(), overlay.into()]);
        }
        let menu = self.explorer_menu.menu.as_ref()?;
        let entries = menu.entries(self.active_session_id().is_some());
        let rows = entries.iter().flatten().count();
        let mut list = column![].width(Length::Fill);
        for entry in entries {
            let Some(action) = entry else {
                list = list
                    .push(container(horizontal_rule(1).style(theme::subtle_rule)).padding([3, 4]));
                continue;
            };
            let label = match action {
                Action::Open => tr("Abrir").to_string(),
                Action::NewFile => tr("Novo arquivo aqui").to_string(),
                Action::NewFolder => tr("Nova pasta aqui").to_string(),
                Action::Terminal => tr("Abrir terminal aqui").to_string(),
                Action::ExternalEditor => trf(
                    "Abrir no {editor}",
                    &[("editor", &menu.editor.map_or("", ExternalEditor::label))],
                ),
                Action::FileManager => tr("Abrir a pasta no sistema").to_string(),
                Action::Mention => tr("Mencionar no pedido ao agente").to_string(),
                Action::ReviewWithAgent => tr("Revisar arquivo com agente").to_string(),
                Action::GenerateTests => tr("Gerar testes para este arquivo").to_string(),
                Action::CopyPath => tr("Copiar caminho").to_string(),
                Action::CopyRelativePath => tr("Copiar caminho relativo").to_string(),
                Action::Rename => tr("Renomear").to_string(),
                Action::Delete => tr("Mover para a lixeira").to_string(),
            };
            let color = if action == Action::Delete {
                tokens.danger
            } else {
                tokens.text_secondary
            };
            list = list.push(
                button(
                    row![
                        icons::icon(action.icon(), 13.0, color),
                        ui_text(label, tokens)
                            .size(12)
                            .color(if action == Action::Delete {
                                color
                            } else {
                                tokens.text_primary
                            })
                            .wrapping(Wrapping::None),
                    ]
                    .spacing(9)
                    .height(Length::Fill)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .height(Length::Fixed(ROW))
                .padding([0, 9])
                .style(theme::nav_item_button(false))
                .on_press(Message::ExplorerMenu(Msg::Run(action))),
            );
        }
        let card = container(list)
            .padding(4)
            .width(Length::Fixed(WIDTH))
            .style(theme::palette_card);
        let at = place(menu.at, rows, self.window_size);
        let backdrop = mouse_area(
            container(horizontal_space())
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .on_press(Message::ExplorerMenu(Msg::Close))
        .on_right_press(Message::ExplorerMenu(Msg::Close));
        let overlay = container(mouse_area(card).on_press(Message::Noop)).padding(Padding {
            top: at.y,
            left: at.x,
            ..Padding::ZERO
        });
        Some([backdrop.into(), overlay.into()])
    }

    fn view_delete_modal(&self, path: &Path) -> Element<'_, Message> {
        let tokens = self.active_tokens;
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let what = if path.is_dir() {
            trf(
                "A pasta \"{name}\" e tudo o que está dentro dela vão para a lixeira do sistema.",
                &[("name", &name)],
            )
        } else {
            trf(
                "\"{name}\" vai para a lixeira do sistema.",
                &[("name", &name)],
            )
        };
        let mut unsaved: Vec<String> = self
            .editors
            .values()
            .filter(|doc| doc.is_dirty() && doc.path.starts_with(path))
            .map(EditorDocument::file_name)
            .collect();
        unsaved.sort();
        let mut body =
            column![ui_text(what, tokens).size(13).color(tokens.text_secondary)].spacing(8);
        if !unsaved.is_empty() {
            body = body.push(
                ui_text(
                    trf(
                        "Com alterações não salvas: {list}. O texto continua na aba aberta, e salvar cria o arquivo de novo.",
                        &[("list", &unsaved.join(", "))],
                    ),
                    tokens,
                )
                .size(13)
                .color(tokens.warning),
            );
        }
        let actions = row![
            horizontal_space(),
            button(ui_text(tr("Cancelar"), tokens).size(12))
                .padding([7, 12])
                .style(theme::secondary_button)
                .on_press(Message::ExplorerMenu(Msg::CancelDelete)),
            button(
                text(tr("Mover para a lixeira"))
                    .size(12)
                    .font(tokens.font_medium())
            )
            .padding([7, 12])
            .style(theme::danger_button)
            .on_press(Message::ExplorerMenu(Msg::ConfirmDelete)),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let card = container(
            column![
                row![
                    icons::icon(Icon::Trash, 16.0, tokens.warning),
                    text(tr("Mover para a lixeira?"))
                        .size(15)
                        .font(tokens.font_semibold())
                        .color(tokens.text_primary),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                body,
                horizontal_rule(1).style(theme::subtle_rule),
                actions,
            ]
            .spacing(14),
        )
        .padding(18)
        .width(Length::Fixed(460.0))
        .style(theme::palette_card);
        mouse_area(card).on_press(Message::Noop).into()
    }
}

/// Com o menu ou a confirmação na tela: `Esc` fecha, e `Enter` não apaga nada.
pub(super) fn listen_explorer_menu_events(
    event: Event,
    _status: event::Status,
    window: window::Id,
) -> Option<Message> {
    if let Some(msg) = window_event_message(&event, window) {
        return Some(msg);
    }
    match event {
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: Key::Named(Named::Escape),
            ..
        }) => Some(Message::ExplorerMenu(Msg::Escape)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn menu(is_dir: bool, is_root: bool) -> Vec<Action> {
        Menu {
            at: Point::ORIGIN,
            target: PathBuf::from("/loja/src"),
            is_dir,
            is_root,
            editor: None,
        }
        .entries(true)
        .into_iter()
        .flatten()
        .collect()
    }

    #[test]
    fn the_open_folder_cannot_be_renamed_or_deleted() {
        let root = menu(true, true);
        assert!(root.contains(&Action::NewFile) && root.contains(&Action::CopyPath));
        for action in [Action::Rename, Action::Delete, Action::Open] {
            assert!(!root.contains(&action), "{action:?}");
        }
        assert!(menu(true, false).contains(&Action::Delete));
        assert_eq!(menu(false, false)[0], Action::Open);
    }

    #[test]
    fn the_menu_stays_inside_the_window() {
        let window = Size::new(1280.0, 800.0);
        assert_eq!(
            place(Point::new(80.0, 200.0), 10, window),
            Point::new(80.0, 200.0)
        );
        let low = place(Point::new(1270.0, 790.0), 10, window);
        assert!(low.x + WIDTH < 1280.0 && low.y + 10.0 * ROW + EXTRA < 800.0);
        assert_eq!(place(Point::new(5.0, 5.0), 40, window).y, 8.0);
    }

    #[test]
    fn open_files_follow_a_renamed_folder() {
        let (old, new) = (Path::new("/loja/src"), Path::new("/loja/fonte"));
        assert_eq!(
            moved(Path::new("/loja/src/a/b.rs"), old, new),
            Some(PathBuf::from("/loja/fonte/a/b.rs"))
        );
        assert_eq!(moved(old, old, new), Some(new.to_path_buf()));
        assert_eq!(moved(Path::new("/loja/src2/b.rs"), old, new), None);
    }
}
