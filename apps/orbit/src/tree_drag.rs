//! Moving the items of a tree by dragging them, as in Obsidian.
//!
//! Wraps the column with the rows of the tree. A press that moves becomes a drag instead of a
//! click; the folder that would receive the item lights up, opens after a moment under the
//! pointer, and the list scrolls near its edges. The app only hears about it on the drop.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use iced::advanced::layout::{self, Layout};
use iced::advanced::text::{self, Paragraph as _, Renderer as _};
use iced::advanced::widget::{tree, Operation, Tree, Widget};
use iced::advanced::{overlay, renderer, Clipboard, Renderer as _, Shell};
use iced::event::{self, Event};
use iced::keyboard::{self, key::Named, Key};
use iced::widget::Column;
use iced::{
    alignment, mouse, window, Background, Border, Color, Element, Length, Pixels, Point, Rectangle,
    Renderer, Size, Theme, Vector,
};
use orbit_core::vault_move::VaultMove;

use crate::i18n::tr;
use crate::theme::{with_alpha, ThemeTokens};

/// A smaller move is a click with an unsteady hand.
const THRESHOLD: f32 = 5.0;
/// Time over a closed folder until it opens.
const OPEN_AFTER: Duration = Duration::from_millis(650);
/// Height, at the top and at the bottom of the list, that scrolls it.
const EDGE: f32 = 26.0;
const SCROLL_TICK: Duration = Duration::from_millis(16);

/// One row of the tree, in the order it is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub path: PathBuf,
    pub name: String,
    /// Root of the vault this row is in.
    pub vault: PathBuf,
    pub depth: usize,
    pub kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Vault,
    Folder { open: bool },
    Note,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// Put `item` in `folder`, which can take it.
    Drop {
        item: PathBuf,
        folder: PathBuf,
    },
    /// The pointer waits over this closed folder.
    Open(PathBuf),
    ScrollBy(f32),
}

/// Where the pointer is, for the item being dragged.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Over {
    /// Outside of the list, or over the folder where the item already is.
    Nothing,
    Folder(PathBuf),
    /// Another vault, whose notes have links of their own.
    OtherVault,
}

/// The folder a drop at row `at` goes to, or at the blank space below the rows.
fn over(rows: &[Row], at: Option<usize>, item: &Row) -> Over {
    let folder = match at.map(|at| &rows[at]) {
        None => item.vault.clone(),
        Some(row) if row.vault != item.vault => return Over::OtherVault,
        Some(row) if row.kind == Kind::Note => match row.path.parent() {
            Some(folder) => folder.to_path_buf(),
            None => return Over::Nothing,
        },
        Some(row) => row.path.clone(),
    };
    match VaultMove::into_folder(&item.vault, &item.path, &folder) {
        Some(_) => Over::Folder(folder),
        None => Over::Nothing,
    }
}

/// Rows from `folder` to the last one inside it. `None` when the folder has no row of its own.
fn extent(rows: &[Row], folder: &Path) -> Option<(usize, usize)> {
    let first = rows
        .iter()
        .position(|row| row.kind != Kind::Note && row.path == folder)?;
    let inside = rows[first + 1..]
        .iter()
        .take_while(|row| row.depth > rows[first].depth)
        .count();
    Some((first, first + inside))
}

#[derive(Debug, Default)]
enum Phase {
    #[default]
    Idle,
    Pressed {
        item: Row,
        at: Point,
    },
    Dragging {
        item: Row,
        over: Over,
        since: Instant,
        /// The folder under the pointer was already asked to open.
        asked: bool,
    },
    /// Called off, with the button still down.
    Dropped,
}

struct TreeDrag<'a, Message> {
    content: Element<'a, Message>,
    rows: Vec<Row>,
    tokens: ThemeTokens,
    on_outcome: Box<dyn Fn(Outcome) -> Message + 'a>,
}

/// `list` ends with one element for each of `rows`.
pub fn tree_drag<'a, Message: 'a>(
    list: Column<'a, Message>,
    rows: Vec<Row>,
    tokens: ThemeTokens,
    on_outcome: impl Fn(Outcome) -> Message + 'a,
) -> Element<'a, Message> {
    Element::new(TreeDrag {
        content: list.into(),
        rows,
        tokens,
        on_outcome: Box::new(on_outcome),
    })
}

impl<Message> TreeDrag<'_, Message> {
    fn lines<'l>(&self, layout: Layout<'l>) -> Vec<Layout<'l>> {
        let all: Vec<Layout<'l>> = layout.children().collect();
        let skip = all.len().saturating_sub(self.rows.len());
        all[skip..].to_vec()
    }

    /// What is under the pointer: a row, or `Err(true)` for the space below them.
    fn row_at(&self, layout: Layout<'_>, at: Point) -> Result<usize, bool> {
        let lines = self.lines(layout);
        let last = lines.last().map(|line| line.bounds());
        if last.is_none_or(|last| at.y > last.y + last.height) {
            return Err(true);
        }
        // The rows have a small space between them, which belongs to the one above.
        let after = lines
            .iter()
            .position(|line| at.y < line.bounds().y)
            .unwrap_or(lines.len());
        after.checked_sub(1).ok_or(false)
    }

    fn look(&self, layout: Layout<'_>, cursor: mouse::Cursor, item: &Row) -> Over {
        let Some(at) = cursor.position() else {
            return Over::Nothing;
        };
        match self.row_at(layout, at) {
            Ok(row) => over(&self.rows, Some(row), item),
            Err(true) => over(&self.rows, None, item),
            Err(false) => Over::Nothing,
        }
    }

    fn on_redraw(
        &self,
        phase: &mut Phase,
        now: Instant,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        shell: &mut Shell<'_, Message>,
    ) {
        let Phase::Dragging {
            item,
            over,
            since,
            asked,
        } = phase
        else {
            return;
        };
        let new = self.look(layout, cursor, item);
        if *over != new {
            *over = new;
            *since = now;
            *asked = false;
        }
        if let Over::Folder(folder) = over {
            let closed = Kind::Folder { open: false };
            let waits = !*asked
                && self
                    .rows
                    .iter()
                    .any(|row| row.kind == closed && row.path == *folder);
            if waits && now.saturating_duration_since(*since) >= OPEN_AFTER {
                *asked = true;
                shell.publish((self.on_outcome)(Outcome::Open(folder.clone())));
            } else if waits {
                shell.request_redraw(window::RedrawRequest::At(*since + OPEN_AFTER));
            }
        }
        if let Some(by) = cursor.position().and_then(|at| scroll(at.y, viewport)) {
            let end = layout.bounds().y + layout.bounds().height;
            let more = if by < 0.0 {
                viewport.y > layout.bounds().y
            } else {
                viewport.y + viewport.height < end
            };
            if more {
                shell.publish((self.on_outcome)(Outcome::ScrollBy(by)));
                shell.request_redraw(window::RedrawRequest::At(now + SCROLL_TICK));
            }
        }
    }

    fn draw_drag(
        &self,
        renderer: &mut Renderer,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        item: &Row,
        over: &Over,
    ) {
        let tokens = &self.tokens;
        let lines = self.lines(layout);
        renderer.with_layer(*viewport, |renderer| {
            if let Some(at) = self.rows.iter().position(|row| row.path == item.path) {
                let veil = with_alpha(tokens.bg_surface, 0.55);
                fill(renderer, lines[at].bounds(), veil, Color::TRANSPARENT);
            }
            if let Over::Folder(folder) = over {
                let area = match extent(&self.rows, folder) {
                    Some((first, last)) => lines[first].bounds().union(&lines[last].bounds()),
                    // The root of the only vault: the whole list.
                    None => *viewport,
                };
                fill(
                    renderer,
                    area.shrink(0.5),
                    with_alpha(tokens.accent, 0.12),
                    with_alpha(tokens.accent, 0.7),
                );
            }
        });
        let Some(at) = cursor.position() else {
            return;
        };
        let (label, color) = match over {
            Over::OtherVault => (tr("Fica no mesmo vault").to_string(), tokens.warning),
            _ => (item.name.clone(), tokens.text_primary),
        };
        let content = |label: &str, bounds: Size| text::Text {
            content: label.to_string(),
            bounds,
            size: Pixels(11.0),
            line_height: text::LineHeight::default(),
            font: tokens.font_medium(),
            horizontal_alignment: alignment::Horizontal::Left,
            vertical_alignment: alignment::Vertical::Center,
            shaping: text::Shaping::Advanced,
            wrapping: text::Wrapping::None,
        };
        let measure = |label: &str| {
            let content = content(label, Size::INFINITY);
            <Renderer as text::Renderer>::Paragraph::with_text(text::Text {
                content: content.content.as_str(),
                bounds: content.bounds,
                size: content.size,
                line_height: content.line_height,
                font: content.font,
                horizontal_alignment: content.horizontal_alignment,
                vertical_alignment: content.vertical_alignment,
                shaping: content.shaping,
                wrapping: content.wrapping,
            })
            .min_bounds()
            .width
        };
        let (label, width) = shorten(label, viewport.width - 28.0, measure);
        const HEIGHT: f32 = 24.0;
        let width = width + 20.0;
        let right = viewport.x + viewport.width - width - 4.0;
        let bottom = viewport.y + viewport.height - HEIGHT - 2.0;
        let chip = Rectangle {
            x: (at.x + 12.0).min(right).max(viewport.x + 4.0),
            y: (at.y + 10.0).min(bottom),
            width,
            height: HEIGHT,
        };
        renderer.with_layer(*viewport, |renderer| {
            fill(renderer, chip, tokens.raised, tokens.border_strong);
            let inside = Rectangle {
                x: chip.x + 9.0,
                width: chip.width - 12.0,
                ..chip
            };
            renderer.fill_text(
                content(&label, inside.size()),
                Point::new(inside.x, chip.center_y()),
                color,
                inside,
            );
        });
    }
}

/// The label as it fits in `room`, with an ellipsis when it was cut, and its width.
fn shorten(label: String, room: f32, measure: impl Fn(&str) -> f32) -> (String, f32) {
    let width = measure(&label);
    if width <= room {
        return (label, width);
    }
    let mut kept: Vec<char> = label.chars().collect();
    while kept.pop().is_some() {
        let short = format!("{}…", kept.iter().collect::<String>().trim_end());
        let width = measure(&short);
        if width <= room {
            return (short, width);
        }
    }
    (String::new(), 0.0)
}

/// How much to scroll with the pointer at `y`, faster closer to the edge.
fn scroll(y: f32, viewport: &Rectangle) -> Option<f32> {
    let above = viewport.y + EDGE - y;
    let below = y - (viewport.y + viewport.height - EDGE);
    if above > 0.0 {
        Some(-(above * 0.35).clamp(1.0, 9.0))
    } else if below > 0.0 {
        Some((below * 0.35).clamp(1.0, 9.0))
    } else {
        None
    }
}

fn fill(renderer: &mut Renderer, bounds: Rectangle, back: Color, line: Color) {
    renderer.fill_quad(
        renderer::Quad {
            bounds,
            border: Border {
                color: line,
                width: if line.a > 0.0 { 1.0 } else { 0.0 },
                radius: 6.0.into(),
            },
            ..renderer::Quad::default()
        },
        Background::Color(back),
    );
}

impl<Message> Widget<Message, Theme, Renderer> for TreeDrag<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Phase>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Phase::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let phase = tree.state.downcast_ref::<Phase>();
        // No row lights up as if it was about to be clicked.
        let inner = match phase {
            Phase::Dragging { .. } => mouse::Cursor::Unavailable,
            _ => cursor,
        };
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            inner,
            viewport,
        );
        if let Phase::Dragging { item, over, .. } = phase {
            self.draw_drag(renderer, layout, cursor, viewport, item, over);
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        match tree.state.downcast_ref::<Phase>() {
            Phase::Dragging {
                over: Over::OtherVault,
                ..
            } => mouse::Interaction::NotAllowed,
            Phase::Dragging { .. } => mouse::Interaction::Grabbing,
            _ => self.content.as_widget().mouse_interaction(
                &tree.children[0],
                layout,
                cursor,
                viewport,
                renderer,
            ),
        }
    }

    fn on_event(
        &mut self,
        tree: &mut Tree,
        event: Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) -> event::Status {
        let phase = tree.state.downcast_mut::<Phase>();
        let mut inner = cursor;
        let mut ours = false;
        match &event {
            Event::Mouse(mouse::Event::ButtonPressed(button)) => {
                *phase = match phase {
                    Phase::Dragging { .. } => Phase::Dropped,
                    _ => Phase::Idle,
                };
                let at = cursor
                    .position_over(*viewport)
                    .filter(|_| *button == mouse::Button::Left && matches!(phase, Phase::Idle));
                if let Some(at) = at {
                    let item = self
                        .row_at(layout, at)
                        .ok()
                        .filter(|row| self.rows[*row].kind != Kind::Vault);
                    if let Some(row) = item {
                        *phase = Phase::Pressed {
                            item: self.rows[row].clone(),
                            at,
                        };
                    }
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if let Phase::Pressed { item, at } = phase {
                    let still = cursor
                        .position()
                        .is_some_and(|now| now.distance(*at) <= THRESHOLD);
                    if !still {
                        *phase = Phase::Dragging {
                            over: self.look(layout, cursor, item),
                            item: item.clone(),
                            since: Instant::now(),
                            asked: false,
                        };
                    }
                } else if let Phase::Dragging {
                    item,
                    over,
                    since,
                    asked,
                } = phase
                {
                    let new = self.look(layout, cursor, item);
                    if *over != new {
                        *over = new;
                        *since = Instant::now();
                        *asked = false;
                    }
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                match std::mem::take(phase) {
                    Phase::Dragging { item, .. } => {
                        if let Over::Folder(folder) = self.look(layout, cursor, &item) {
                            shell.publish((self.on_outcome)(Outcome::Drop {
                                item: item.path,
                                folder,
                            }));
                        }
                        ours = true;
                    }
                    Phase::Dropped => ours = true,
                    Phase::Idle | Phase::Pressed { .. } => {}
                }
                if ours {
                    // The row still has to know that the button is up, but it was not clicked.
                    inner = mouse::Cursor::Unavailable;
                }
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: Key::Named(Named::Escape),
                ..
            }) if matches!(phase, Phase::Dragging { .. }) => {
                *phase = Phase::Dropped;
                return event::Status::Captured;
            }
            Event::Window(window::Event::RedrawRequested(now)) => {
                self.on_redraw(phase, *now, layout, cursor, viewport, shell);
            }
            _ => {}
        }
        if matches!(phase, Phase::Dragging { .. } | Phase::Dropped) {
            // No hover, buttons or tooltips of the rows on the way.
            inner = mouse::Cursor::Unavailable;
        }
        let status = self.content.as_widget_mut().on_event(
            &mut tree.children[0],
            event,
            layout,
            inner,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        if ours {
            event::Status::Captured
        } else {
            status
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content
            .as_widget_mut()
            .overlay(&mut tree.children[0], layout, renderer, translation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(path: &str, depth: usize, kind: Kind) -> Row {
        let path = PathBuf::from(path);
        Row {
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            vault: path.iter().take(2).collect(),
            path,
            depth,
            kind,
        }
    }

    fn rows() -> Vec<Row> {
        let open = Kind::Folder { open: true };
        vec![
            row("/one", 0, Kind::Vault),
            row("/one/a", 1, open),
            row("/one/a/b", 2, Kind::Folder { open: false }),
            row("/one/a/x.md", 2, Kind::Note),
            row("/one/home.md", 1, Kind::Note),
            row("/two", 0, Kind::Vault),
            row("/two/y.md", 1, Kind::Note),
        ]
    }

    #[test]
    fn a_drop_goes_to_the_folder_or_to_the_one_of_the_note() {
        let rows = rows();
        let folder = |path: &str| Over::Folder(PathBuf::from(path));
        let note = &rows[3];
        assert_eq!(over(&rows, Some(0), note), folder("/one"));
        assert_eq!(over(&rows, Some(4), note), folder("/one"), "beside a note");
        assert_eq!(over(&rows, None, note), folder("/one"), "the blank space");
        assert_eq!(over(&rows, Some(2), note), folder("/one/a/b"));
        assert_eq!(over(&rows, Some(1), note), Over::Nothing, "already there");
        assert_eq!(over(&rows, Some(6), note), Over::OtherVault);
        let a = &rows[1];
        for at in [1, 2, 3] {
            assert_eq!(over(&rows, Some(at), a), Over::Nothing, "into itself");
        }
    }

    #[test]
    fn a_folder_lights_up_with_what_is_inside_it() {
        let rows = rows();
        assert_eq!(extent(&rows, Path::new("/one/a")), Some((1, 3)));
        assert_eq!(extent(&rows, Path::new("/one")), Some((0, 4)));
        assert_eq!(extent(&rows, Path::new("/one/a/b")), Some((2, 2)));
        assert_eq!(extent(&rows, Path::new("/three")), None);
    }

    #[test]
    fn the_list_scrolls_only_near_its_edges() {
        let view = Rectangle::new(Point::new(0.0, 100.0), Size::new(200.0, 300.0));
        assert!(scroll(105.0, &view).is_some_and(|by| by < 0.0));
        assert!(scroll(395.0, &view).is_some_and(|by| by > 0.0));
        assert_eq!(scroll(250.0, &view), None);
    }

    #[test]
    fn a_long_name_is_cut_with_an_ellipsis() {
        let letters = |label: &str| label.chars().count() as f32;
        let cut = |label: &str, room| shorten(label.to_string(), room, letters);
        assert_eq!(cut("Bolo", 4.0), ("Bolo".to_string(), 4.0));
        assert_eq!(cut("Pão de queijo", 8.0), ("Pão de…".to_string(), 7.0));
        assert_eq!(cut("Bolo", 0.5), (String::new(), 0.0));
    }
}
