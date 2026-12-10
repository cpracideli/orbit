use std::time::{Duration, Instant};

use iced::advanced::graphics::geometry::Renderer as GeometryRenderer;
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer;
use iced::advanced::widget::tree::{self, Tree};
use iced::advanced::{Clipboard, Renderer as _, Shell, Widget};
use iced::alignment;
use iced::event::{self, Event};
use iced::keyboard;
use iced::mouse::{self, ScrollDelta};
use iced::widget::canvas::{Frame, Path, Stroke, Text as CanvasText};
use iced::widget::text::{LineHeight, Shaping};
use iced::window;
use iced::{Color, Element, Length, Pixels, Point, Rectangle, Renderer, Size, Theme, Vector};
use orbit_core::SessionId;
use orbit_term::{
    encode_mouse_wheel_alt_scroll, point_to_viewport, resolve_cell_colors, resolve_color,
    AnsiColor, CellFlags, CursorShape, GridSize, NamedColor, Rgb, Scroll, SelectionType, Side,
    TermMode, DEFAULT_BG, DEFAULT_FG, SELECTION_BG,
};

use super::input::{map_iced_key, KeyAction};
use super::{
    font_for_style, TerminalSession, CELL_HEIGHT, CELL_WIDTH, FONT_SIZE, TERMINAL_PADDING,
};

const DOUBLE_CLICK_MS: u64 = 400;
const WHEEL_LINES_PER_NOTCH: f32 = 3.0;

/// Events emitted by [`TerminalWidget`] back to [`crate::app::OrbitApp`].
#[derive(Debug, Clone)]
pub enum TerminalEvent {
    Input(Vec<u8>),
    Copy,
    Paste,
    Resize {
        cols: u16,
        rows: u16,
    },
    Scroll(Scroll),
    SelectionStart {
        col: usize,
        row: usize,
        side: Side,
        ty: SelectionType,
    },
    SelectionUpdate {
        col: usize,
        row: usize,
        side: Side,
    },
    SelectionClear,
}

#[derive(Default)]
struct WidgetState {
    dragging: bool,
    drag_moved: bool,
    last_click_time: Option<Instant>,
    last_click_cell: Option<(usize, usize)>,
    click_count: u8,
    last_resized: Option<(SessionId, u16, u16)>,
    scroll_accum_y: f32,
}

/// Custom Iced widget rendering a real `alacritty_terminal` grid via cached canvas geometry.
pub struct TerminalWidget<'a, Message> {
    session: &'a TerminalSession,
    focused: bool,
    on_event: fn(SessionId, TerminalEvent) -> Message,
}

impl<'a, Message> TerminalWidget<'a, Message> {
    pub fn new(
        session: &'a TerminalSession,
        focused: bool,
        on_event: fn(SessionId, TerminalEvent) -> Message,
    ) -> Self {
        Self {
            session,
            focused,
            on_event,
        }
    }

    fn grid_size_for_bounds(bounds: Rectangle) -> GridSize {
        let inner_w = (bounds.width - TERMINAL_PADDING * 2.0).max(0.0);
        let inner_h = (bounds.height - TERMINAL_PADDING * 2.0).max(0.0);
        GridSize::from_pixels(inner_w, inner_h, CELL_WIDTH, CELL_HEIGHT)
    }

    fn position_to_cell(&self, bounds: Rectangle, pos: Point) -> (usize, usize, Side) {
        let grid_size = self.session.size();
        let max_col = usize::from(grid_size.cols).saturating_sub(1);
        let max_row = usize::from(grid_size.rows).saturating_sub(1);

        let local_x = (pos.x - bounds.x - TERMINAL_PADDING).max(0.0);
        let local_y = (pos.y - bounds.y - TERMINAL_PADDING).max(0.0);

        let col_f = local_x / CELL_WIDTH;
        let row_f = local_y / CELL_HEIGHT;

        let col = (col_f.floor() as usize).min(max_col);
        let row = (row_f.floor() as usize).min(max_row);
        let side = if col_f.fract() < 0.5 {
            Side::Left
        } else {
            Side::Right
        };

        (col, row, side)
    }

    fn maybe_publish_resize(
        &self,
        state: &mut WidgetState,
        bounds: Rectangle,
        shell: &mut Shell<'_, Message>,
    ) {
        if bounds.width < 1.0 || bounds.height < 1.0 {
            return;
        }
        let target = Self::grid_size_for_bounds(bounds);
        let current = self.session.size();
        let key = (self.session.session_id, target.cols, target.rows);

        if target != current && state.last_resized != Some(key) {
            state.last_resized = Some(key);
            shell.publish((self.on_event)(
                self.session.session_id,
                TerminalEvent::Resize {
                    cols: target.cols,
                    rows: target.rows,
                },
            ));
        }
    }
}

impl<Message> Widget<Message, Theme, Renderer> for TerminalWidget<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<WidgetState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(WidgetState::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &self,
        _tree: &mut Tree,
        _renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::atomic(limits, Length::Fill, Length::Fill)
    }

    fn on_event(
        &mut self,
        tree: &mut Tree,
        event: Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) -> event::Status {
        let bounds = layout.bounds();
        let state = tree.state.downcast_mut::<WidgetState>();

        // Keep PTY and emulator grid dimensions synchronized with the widget's allocated bounds.
        self.maybe_publish_resize(state, bounds, shell);

        let session_id = self.session.session_id;

        match event {
            Event::Window(window::Event::Unfocused) => {
                state.dragging = false;
                event::Status::Ignored
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some(pos) = cursor.position_over(bounds) {
                    let (col, row, side) = self.position_to_cell(bounds, pos);
                    let now = Instant::now();
                    let is_repeat = state
                        .last_click_time
                        .map(|t| now.duration_since(t) <= Duration::from_millis(DOUBLE_CLICK_MS))
                        .unwrap_or(false)
                        && state.last_click_cell == Some((col, row));

                    state.click_count = if is_repeat {
                        (state.click_count % 3) + 1
                    } else {
                        1
                    };
                    state.last_click_time = Some(now);
                    state.last_click_cell = Some((col, row));
                    state.dragging = true;
                    state.drag_moved = state.click_count > 1;

                    let ty = match state.click_count {
                        2 => SelectionType::Semantic,
                        3 => SelectionType::Lines,
                        _ => SelectionType::Simple,
                    };

                    shell.publish((self.on_event)(
                        session_id,
                        TerminalEvent::SelectionStart { col, row, side, ty },
                    ));
                    return event::Status::Captured;
                }
                event::Status::Ignored
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) if state.dragging => {
                let (col, row, side) = self.position_to_cell(bounds, position);
                state.drag_moved = true;
                shell.publish((self.on_event)(
                    session_id,
                    TerminalEvent::SelectionUpdate { col, row, side },
                ));
                event::Status::Captured
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) if state.dragging => {
                state.dragging = false;
                if !state.drag_moved && state.click_count == 1 {
                    shell.publish((self.on_event)(session_id, TerminalEvent::SelectionClear));
                }
                event::Status::Captured
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                if cursor.position_over(bounds).is_none() {
                    return event::Status::Ignored;
                }

                let lines = match delta {
                    ScrollDelta::Lines { y, .. } => {
                        if y.abs() < f32::EPSILON {
                            0
                        } else {
                            let scaled = (y * WHEEL_LINES_PER_NOTCH).round() as i32;
                            if scaled == 0 {
                                if y > 0.0 {
                                    1
                                } else {
                                    -1
                                }
                            } else {
                                scaled
                            }
                        }
                    }
                    ScrollDelta::Pixels { y, .. } => {
                        state.scroll_accum_y += y;
                        let whole = (state.scroll_accum_y / CELL_HEIGHT).trunc() as i32;
                        state.scroll_accum_y -= whole as f32 * CELL_HEIGHT;
                        whole
                    }
                };

                if lines != 0 {
                    let mode = self.session.emulator().mode();
                    if mode.contains(TermMode::ALT_SCREEN)
                        && mode.contains(TermMode::ALTERNATE_SCROLL)
                    {
                        let seq = encode_mouse_wheel_alt_scroll(lines, mode);
                        if !seq.is_empty() {
                            shell.publish((self.on_event)(session_id, TerminalEvent::Input(seq)));
                        }
                    } else {
                        shell.publish((self.on_event)(
                            session_id,
                            TerminalEvent::Scroll(Scroll::Delta(lines)),
                        ));
                    }
                }
                event::Status::Captured
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                modified_key,
                modifiers,
                text,
                ..
            }) => {
                // Only the focused pane accepts keyboard input, and app shortcuts always win over PTY.
                if !self.focused
                    || crate::shortcuts::match_shortcut(&key, &modified_key, modifiers).is_some()
                {
                    return event::Status::Ignored;
                }

                let mode = self.session.emulator().mode();
                if let Some(action) =
                    map_iced_key(&key, &modified_key, modifiers, text.as_deref(), mode)
                {
                    let term_ev = match action {
                        KeyAction::Copy => TerminalEvent::Copy,
                        KeyAction::Paste => TerminalEvent::Paste,
                        KeyAction::Scroll(scroll) => TerminalEvent::Scroll(scroll),
                        KeyAction::SendBytes(bytes) => TerminalEvent::Input(bytes),
                    };
                    shell.publish((self.on_event)(session_id, term_ev));
                    return event::Status::Captured;
                }
                event::Status::Ignored
            }
            _ => event::Status::Ignored,
        }
    }

    fn mouse_interaction(
        &self,
        _tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        if cursor.is_over(layout.bounds()) {
            mouse::Interaction::Text
        } else {
            mouse::Interaction::default()
        }
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        if bounds.width < 1.0 || bounds.height < 1.0 {
            return;
        }

        let geometry = self.session.cache().draw(renderer, bounds.size(), |frame| {
            draw_terminal(frame, self.session, bounds.size());
        });

        renderer.with_translation(Vector::new(bounds.x, bounds.y), |renderer| {
            renderer.draw_geometry(geometry);
        });
    }
}

impl<'a, Message: 'a> From<TerminalWidget<'a, Message>> for Element<'a, Message, Theme, Renderer> {
    fn from(widget: TerminalWidget<'a, Message>) -> Self {
        Element::new(widget)
    }
}

#[inline]
fn rgb_to_color(rgb: Rgb) -> Color {
    Color::from_rgb8(rgb.r, rgb.g, rgb.b)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct RunStyle {
    fg: Rgb,
    bold: bool,
    italic: bool,
}

struct TextRun {
    row: usize,
    start_col: usize,
    style: RunStyle,
    text: String,
}

impl TextRun {
    fn flush(&mut self, frame: &mut Frame) {
        if self.text.is_empty() {
            return;
        }
        let x = TERMINAL_PADDING + self.start_col as f32 * CELL_WIDTH;
        let y = TERMINAL_PADDING + self.row as f32 * CELL_HEIGHT;
        frame.fill_text(CanvasText {
            content: std::mem::take(&mut self.text),
            position: Point::new(x, y),
            color: rgb_to_color(self.style.fg),
            size: Pixels(FONT_SIZE),
            line_height: LineHeight::Absolute(Pixels(CELL_HEIGHT)),
            font: font_for_style(self.style.bold, self.style.italic),
            horizontal_alignment: alignment::Horizontal::Left,
            vertical_alignment: alignment::Vertical::Top,
            shaping: Shaping::Basic,
        });
    }
}

struct BgRun {
    row: usize,
    start_col: usize,
    col_span: usize,
    color: Rgb,
}

impl BgRun {
    fn flush(&mut self, frame: &mut Frame) {
        if self.col_span == 0 {
            return;
        }
        let x = TERMINAL_PADDING + self.start_col as f32 * CELL_WIDTH;
        let y = TERMINAL_PADDING + self.row as f32 * CELL_HEIGHT;
        let width = self.col_span as f32 * CELL_WIDTH;
        frame.fill_rectangle(
            Point::new(x, y),
            Size::new(width.ceil(), CELL_HEIGHT),
            rgb_to_color(self.color),
        );
        self.col_span = 0;
    }
}

fn draw_terminal(frame: &mut Frame, session: &TerminalSession, size: Size) {
    let default_bg_color = rgb_to_color(DEFAULT_BG);
    frame.fill_rectangle(Point::ORIGIN, size, default_bg_color);

    let emu = session.emulator();
    let content = emu.renderable_content();
    let display_offset = content.display_offset;
    let cursor = content.cursor;
    let selection = content.selection;
    let colors = content.colors;
    let cursor_vp = point_to_viewport(display_offset, cursor.point);
    let cursor_is_filled_block =
        emu.is_focused() && cursor.shape == CursorShape::Block && cursor_vp.is_some();

    let mut bg_run: Option<BgRun> = None;
    let mut text_run: Option<TextRun> = None;
    let mut cursor_cell_char: Option<(char, bool, bool)> = None;

    for indexed in content.display_iter {
        let Some(vp) = point_to_viewport(display_offset, indexed.point) else {
            continue;
        };
        let row = vp.line;
        let col = vp.column.0;
        let cell = indexed.cell;
        let flags = cell.flags;

        let is_selected = selection
            .map(|sel| sel.contains_cell(&indexed, cursor.point, cursor.shape))
            .unwrap_or(false);

        let (mut fg, mut bg) = resolve_cell_colors(cell.fg, cell.bg, flags, colors);
        if is_selected {
            bg = SELECTION_BG;
            if fg == bg {
                fg = DEFAULT_FG;
            }
        }

        // Batch adjacent non-default background cells on the same row.
        if bg != DEFAULT_BG {
            match bg_run.as_mut() {
                Some(run)
                    if run.row == row && run.start_col + run.col_span == col && run.color == bg =>
                {
                    run.col_span += 1;
                }
                _ => {
                    if let Some(mut prev) = bg_run.take() {
                        prev.flush(frame);
                    }
                    bg_run = Some(BgRun {
                        row,
                        start_col: col,
                        col_span: 1,
                        color: bg,
                    });
                }
            }
        } else if let Some(mut prev) = bg_run.take() {
            prev.flush(frame);
        }

        // Skip trailing spacer of double-width glyphs after painting its background.
        if flags.contains(CellFlags::WIDE_CHAR_SPACER)
            || flags.contains(CellFlags::LEADING_WIDE_CHAR_SPACER)
        {
            if let Some(mut prev) = text_run.take() {
                prev.flush(frame);
            }
            continue;
        }

        let bold = flags.contains(CellFlags::BOLD);
        let italic = flags.contains(CellFlags::ITALIC);
        let c = cell.c;

        if cursor_is_filled_block && cursor_vp == Some(vp) {
            cursor_cell_char = Some((c, bold, italic));
        }

        let has_zerowidth = cell.zerowidth().is_some_and(|zw| !zw.is_empty());
        let is_wide = flags.contains(CellFlags::WIDE_CHAR);
        let cell_span = if is_wide { 2.0 } else { 1.0 };

        // Draw cell text: batch printable ASCII runs; draw non-ASCII/wide/combining cells individually.
        if c != ' ' || has_zerowidth {
            let is_simple_ascii = c.is_ascii_graphic() && !is_wide && !has_zerowidth;
            let style = RunStyle { fg, bold, italic };

            if is_simple_ascii {
                match text_run.as_mut() {
                    Some(run)
                        if run.row == row
                            && run.start_col + run.text.len() == col
                            && run.style == style =>
                    {
                        run.text.push(c);
                    }
                    _ => {
                        if let Some(mut prev) = text_run.take() {
                            prev.flush(frame);
                        }
                        let mut s = String::with_capacity(32);
                        s.push(c);
                        text_run = Some(TextRun {
                            row,
                            start_col: col,
                            style,
                            text: s,
                        });
                    }
                }
            } else {
                if let Some(mut prev) = text_run.take() {
                    prev.flush(frame);
                }
                let mut glyph = String::with_capacity(8);
                glyph.push(c);
                if let Some(zw) = cell.zerowidth() {
                    for &extra in zw {
                        glyph.push(extra);
                    }
                }
                let x = TERMINAL_PADDING + col as f32 * CELL_WIDTH;
                let y = TERMINAL_PADDING + row as f32 * CELL_HEIGHT;
                frame.fill_text(CanvasText {
                    content: glyph,
                    position: Point::new(x, y),
                    color: rgb_to_color(fg),
                    size: Pixels(FONT_SIZE),
                    line_height: LineHeight::Absolute(Pixels(CELL_HEIGHT)),
                    font: font_for_style(bold, italic),
                    horizontal_alignment: alignment::Horizontal::Left,
                    vertical_alignment: alignment::Vertical::Top,
                    shaping: Shaping::Advanced,
                });
            }
        } else if let Some(mut prev) = text_run.take() {
            prev.flush(frame);
        }

        // Underlines and strikeout decorations.
        if flags.intersects(CellFlags::ALL_UNDERLINES | CellFlags::STRIKEOUT) {
            let x = TERMINAL_PADDING + col as f32 * CELL_WIDTH;
            let y = TERMINAL_PADDING + row as f32 * CELL_HEIGHT;
            let width = cell_span * CELL_WIDTH;
            let deco_rgb = cell
                .underline_color()
                .map(|c| resolve_color(c, colors))
                .unwrap_or(fg);
            let deco_color = rgb_to_color(deco_rgb);

            if flags.contains(CellFlags::DOUBLE_UNDERLINE) {
                frame.fill_rectangle(
                    Point::new(x, y + CELL_HEIGHT - 4.0),
                    Size::new(width, 1.0),
                    deco_color,
                );
                frame.fill_rectangle(
                    Point::new(x, y + CELL_HEIGHT - 1.5),
                    Size::new(width, 1.0),
                    deco_color,
                );
            } else if flags.intersects(CellFlags::ALL_UNDERLINES) {
                frame.fill_rectangle(
                    Point::new(x, y + CELL_HEIGHT - 2.0),
                    Size::new(width, 1.0),
                    deco_color,
                );
            }

            if flags.contains(CellFlags::STRIKEOUT) {
                frame.fill_rectangle(
                    Point::new(x, y + (CELL_HEIGHT * 0.52).round()),
                    Size::new(width, 1.0),
                    rgb_to_color(fg),
                );
            }
        }
    }

    if let Some(mut prev) = bg_run.take() {
        prev.flush(frame);
    }
    if let Some(mut prev) = text_run.take() {
        prev.flush(frame);
    }

    // Draw terminal cursor.
    if cursor.shape != CursorShape::Hidden {
        if let Some(vp) = cursor_vp {
            let x = TERMINAL_PADDING + vp.column.0 as f32 * CELL_WIDTH;
            let y = TERMINAL_PADDING + vp.line as f32 * CELL_HEIGHT;
            let cursor_rgb = resolve_color(AnsiColor::Named(NamedColor::Cursor), colors);
            let cursor_color = rgb_to_color(cursor_rgb);

            let effective_shape = if emu.is_focused() {
                cursor.shape
            } else {
                CursorShape::HollowBlock
            };

            match effective_shape {
                CursorShape::Block => {
                    frame.fill_rectangle(
                        Point::new(x, y),
                        Size::new(CELL_WIDTH, CELL_HEIGHT),
                        cursor_color,
                    );
                    if let Some((ch, bold, italic)) = cursor_cell_char {
                        if ch != ' ' {
                            frame.fill_text(CanvasText {
                                content: ch.to_string(),
                                position: Point::new(x, y),
                                color: default_bg_color,
                                size: Pixels(FONT_SIZE),
                                line_height: LineHeight::Absolute(Pixels(CELL_HEIGHT)),
                                font: font_for_style(bold, italic),
                                horizontal_alignment: alignment::Horizontal::Left,
                                vertical_alignment: alignment::Vertical::Top,
                                shaping: if ch.is_ascii() {
                                    Shaping::Basic
                                } else {
                                    Shaping::Advanced
                                },
                            });
                        }
                    }
                }
                CursorShape::HollowBlock => {
                    let rect = Path::rectangle(
                        Point::new(x + 0.5, y + 0.5),
                        Size::new(CELL_WIDTH - 1.0, CELL_HEIGHT - 1.0),
                    );
                    frame.stroke(
                        &rect,
                        Stroke::default().with_color(cursor_color).with_width(1.2),
                    );
                }
                CursorShape::Underline => {
                    frame.fill_rectangle(
                        Point::new(x, y + CELL_HEIGHT - 2.0),
                        Size::new(CELL_WIDTH, 2.0),
                        cursor_color,
                    );
                }
                CursorShape::Beam => {
                    frame.fill_rectangle(
                        Point::new(x, y),
                        Size::new(2.0, CELL_HEIGHT),
                        cursor_color,
                    );
                }
                CursorShape::Hidden => {}
            }
        }
    }

    // Draw subtle scrollback indicator bar when viewing scrollback history.
    let history = emu.history_size();
    if history > 0 && display_offset > 0 {
        let screen_lines = usize::from(emu.size().rows).max(1);
        let total = (history + screen_lines) as f32;
        let track_h = (size.height - TERMINAL_PADDING * 2.0).max(20.0);
        let thumb_h = ((screen_lines as f32 / total) * track_h).clamp(24.0, track_h);
        let progress = 1.0 - (display_offset as f32 / history as f32).clamp(0.0, 1.0);
        let thumb_y = TERMINAL_PADDING + progress * (track_h - thumb_h);
        frame.fill_rectangle(
            Point::new(size.width - 6.0, thumb_y),
            Size::new(4.0, thumb_h),
            Color::from_rgba(0.55, 0.62, 0.72, 0.55),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_widget_grid_size_subtracting_padding() {
        let bounds = Rectangle::new(
            Point::ORIGIN,
            Size::new(
                80.0 * CELL_WIDTH + TERMINAL_PADDING * 2.0,
                24.0 * CELL_HEIGHT + TERMINAL_PADDING * 2.0,
            ),
        );
        assert_eq!(
            TerminalWidget::<()>::grid_size_for_bounds(bounds),
            GridSize { cols: 80, rows: 24 }
        );
    }

    #[test]
    fn clamps_tiny_widget_bounds_to_minimum_grid() {
        let bounds = Rectangle::new(Point::ORIGIN, Size::new(12.0, 12.0));
        assert_eq!(
            TerminalWidget::<()>::grid_size_for_bounds(bounds),
            GridSize { cols: 2, rows: 1 }
        );
    }
}
