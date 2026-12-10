use std::time::{Duration, Instant};

use chrono::Utc;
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
use orbit_core::{BlockStatus, LinkDetector, SessionId, WorkspaceLinkContext};
use orbit_term::{
    block_visual_span, encode_mouse_wheel_alt_scroll, point_to_viewport, AnsiColor, CellFlags,
    CursorShape, GridSize, NamedColor, Rgb, Scroll, SelectionType, Side, TermMode,
};

use super::input::{map_iced_key, KeyAction};
use super::{TerminalAppearance, TerminalSession, TERMINAL_LEFT_PADDING, TERMINAL_PADDING};
use crate::theme;

const DOUBLE_CLICK_MS: u64 = 400;
const WHEEL_LINES_PER_NOTCH: f32 = 3.0;
const BLOCK_GAP_PX: f32 = 12.0;

/// Events emitted by [`TerminalWidget`] back to [`crate::app::OrbitApp`].
#[derive(Debug, Clone)]
pub enum TerminalEvent {
    Input(Vec<u8>),
    Copy,
    Paste,
    Resize {
        cols: u16,
        rows: u16,
        inner_width: f32,
        inner_height: f32,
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
    SelectBlockAtLine(i64),
    CtrlClick {
        col: usize,
        row: usize,
        shift: bool,
    },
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
    modifiers: keyboard::Modifiers,
}

/// Custom Iced widget rendering a real `alacritty_terminal` grid via cached canvas geometry.
pub struct TerminalWidget<'a, Message> {
    session: &'a TerminalSession,
    appearance: TerminalAppearance,
    focused: bool,
    blocks_mode: bool,
    link_detector: &'a LinkDetector,
    link_context: &'a WorkspaceLinkContext,
    on_event: fn(SessionId, TerminalEvent) -> Message,
}

impl<'a, Message> TerminalWidget<'a, Message> {
    pub fn new(
        session: &'a TerminalSession,
        appearance: TerminalAppearance,
        focused: bool,
        blocks_mode: bool,
        link_detector: &'a LinkDetector,
        link_context: &'a WorkspaceLinkContext,
        on_event: fn(SessionId, TerminalEvent) -> Message,
    ) -> Self {
        Self {
            session,
            appearance,
            focused,
            blocks_mode,
            link_detector,
            link_context,
            on_event,
        }
    }

    fn effective_blocks_mode(&self) -> bool {
        self.blocks_mode && !self.session.is_alt_screen()
    }

    fn inner_dimensions(bounds: Rectangle) -> (f32, f32) {
        let inner_w = (bounds.width - TERMINAL_LEFT_PADDING - TERMINAL_PADDING).max(0.0);
        let inner_h = (bounds.height - TERMINAL_PADDING * 2.0).max(0.0);
        (inner_w, inner_h)
    }

    pub fn grid_size_for_bounds(bounds: Rectangle, appearance: &TerminalAppearance) -> GridSize {
        let (inner_w, inner_h) = Self::inner_dimensions(bounds);
        GridSize::from_pixels(
            inner_w,
            inner_h,
            appearance.cell_width,
            appearance.cell_height,
        )
    }

    fn position_to_cell(&self, bounds: Rectangle, pos: Point) -> (usize, usize, Side) {
        let grid_size = self.session.size();
        let max_col = usize::from(grid_size.cols).saturating_sub(1);
        let max_row = usize::from(grid_size.rows).saturating_sub(1);

        let local_x = (pos.x - bounds.x - TERMINAL_LEFT_PADDING).max(0.0);
        let local_y = (pos.y - bounds.y - TERMINAL_PADDING).max(0.0);

        let col_f = local_x / self.appearance.cell_width;
        let row = if self.effective_blocks_mode() {
            BlockRowLayout::for_session(self.session, self.appearance.cell_height)
                .row_for_y(local_y)
        } else {
            (local_y / self.appearance.cell_height).floor() as usize
        };

        let col = (col_f.floor() as usize).min(max_col);
        let row = row.min(max_row);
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
        let (inner_width, inner_height) = Self::inner_dimensions(bounds);
        let target = Self::grid_size_for_bounds(bounds, &self.appearance);
        let current = self.session.size();
        let key = (self.session.session_id, target.cols, target.rows);

        if target != current && state.last_resized != Some(key) {
            state.last_resized = Some(key);
            shell.publish((self.on_event)(
                self.session.session_id,
                TerminalEvent::Resize {
                    cols: target.cols,
                    rows: target.rows,
                    inner_width,
                    inner_height,
                },
            ));
        } else if target == current {
            state.last_resized = Some(key);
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
                state.modifiers = keyboard::Modifiers::empty();
                event::Status::Ignored
            }
            Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) => {
                state.modifiers = modifiers;
                event::Status::Ignored
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some(pos) = cursor.position_over(bounds) {
                    let (col, row, side) = self.position_to_cell(bounds, pos);

                    // Ctrl+click (Cmd+click on macOS) opens path:line references in the editor.
                    if (state.modifiers.control() || state.modifiers.command())
                        && !state.modifiers.alt()
                    {
                        shell.publish((self.on_event)(
                            session_id,
                            TerminalEvent::CtrlClick {
                                col,
                                row,
                                shift: state.modifiers.shift(),
                            },
                        ));
                        return event::Status::Captured;
                    }

                    // Clicking the colored left gutter in Blocks Mode selects that block.
                    if self.effective_blocks_mode()
                        && (pos.x - bounds.x) <= TERMINAL_LEFT_PADDING + 2.0
                        && !self.session.blocks().blocks().is_empty()
                    {
                        let abs_line = self.session.emulator().viewport_row_to_abs_line(row);
                        shell.publish((self.on_event)(
                            session_id,
                            TerminalEvent::SelectBlockAtLine(abs_line),
                        ));
                        return event::Status::Captured;
                    }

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

                let cell_height = self.appearance.cell_height;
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
                        let whole = (state.scroll_accum_y / cell_height).trunc() as i32;
                        state.scroll_accum_y -= whole as f32 * cell_height;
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
                state.modifiers = modifiers;
                // Only the focused pane accepts keyboard input, and app shortcuts always win over PTY.
                // Block navigation shortcuts (Ctrl+Up/Down) only intercept when Blocks Mode is active.
                // Editor-only shortcuts (Ctrl+S/Ctrl+F) flow straight through to the PTY.
                if !self.focused {
                    return event::Status::Ignored;
                }
                if let Some(sc) = crate::shortcuts::match_shortcut(&key, &modified_key, modifiers) {
                    let should_intercept = !sc.is_terminal_passthrough()
                        && (!sc.is_block_navigation() || self.effective_blocks_mode());
                    if should_intercept {
                        return event::Status::Ignored;
                    }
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
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        if cursor.is_over(layout.bounds()) {
            let state = tree.state.downcast_ref::<WidgetState>();
            if (state.modifiers.control() || state.modifiers.command()) && !state.modifiers.alt() {
                mouse::Interaction::Pointer
            } else {
                mouse::Interaction::Text
            }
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

        let effective_blocks = self.effective_blocks_mode();
        let appearance = self.appearance;
        let link_detector = self.link_detector;
        let link_context = self.link_context;
        let geometry = self.session.cache().draw(renderer, bounds.size(), |frame| {
            draw_terminal(
                frame,
                self.session,
                bounds.size(),
                effective_blocks,
                appearance,
                link_detector,
                link_context,
            );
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
    y: f32,
    start_col: usize,
    style: RunStyle,
    text: String,
}

impl TextRun {
    fn flush(&mut self, frame: &mut Frame, appearance: TerminalAppearance) {
        if self.text.is_empty() {
            return;
        }
        let x = TERMINAL_LEFT_PADDING + self.start_col as f32 * appearance.cell_width;
        let y = TERMINAL_PADDING + self.y;
        frame.fill_text(CanvasText {
            content: std::mem::take(&mut self.text),
            position: Point::new(x, y),
            color: rgb_to_color(self.style.fg),
            size: Pixels(appearance.font_size),
            line_height: LineHeight::Absolute(Pixels(appearance.cell_height)),
            font: appearance.font_for_style(self.style.bold, self.style.italic),
            horizontal_alignment: alignment::Horizontal::Left,
            vertical_alignment: alignment::Vertical::Top,
            shaping: Shaping::Basic,
        });
    }
}

struct BgRun {
    row: usize,
    y: f32,
    start_col: usize,
    col_span: usize,
    color: Rgb,
}

impl BgRun {
    fn flush(&mut self, frame: &mut Frame, appearance: TerminalAppearance) {
        if self.col_span == 0 {
            return;
        }
        let x = TERMINAL_LEFT_PADDING + self.start_col as f32 * appearance.cell_width;
        let y = TERMINAL_PADDING + self.y;
        let width = self.col_span as f32 * appearance.cell_width;
        frame.fill_rectangle(
            Point::new(x, y),
            Size::new(width.ceil(), appearance.cell_height),
            rgb_to_color(self.color),
        );
        self.col_span = 0;
    }
}

fn draw_terminal(
    frame: &mut Frame,
    session: &TerminalSession,
    size: Size,
    blocks_mode: bool,
    appearance: TerminalAppearance,
    link_detector: &LinkDetector,
    link_context: &WorkspaceLinkContext,
) {
    let palette = appearance.palette();
    let default_bg_color = rgb_to_color(palette.default_bg);
    let transparent_bg = appearance.tokens.transparent_terminal_bg;
    if !transparent_bg {
        frame.fill_rectangle(Point::ORIGIN, size, default_bg_color);
    }

    let emu = session.emulator();
    let row_layout = if blocks_mode {
        BlockRowLayout::for_session(session, appearance.cell_height)
    } else {
        BlockRowLayout::linear(session, appearance.cell_height)
    };
    let cell_w = appearance.cell_width;
    let cell_h = appearance.cell_height;

    // Draw Warp-style block backgrounds, dividers, and colored left gutters behind terminal text.
    if blocks_mode {
        draw_block_underlay(frame, session, size, appearance, &row_layout);
    }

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

    // Track visible viewport rows for smart-link detection & underlining.
    let grid_rows = usize::from(emu.size().rows);
    let mut visible_rows: Vec<(String, Vec<(usize, usize)>)> =
        vec![(String::new(), Vec::new()); grid_rows];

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

        let (mut fg, mut bg) = palette.resolve_cell_colors(cell.fg, cell.bg, flags, colors);
        if is_selected {
            bg = palette.selection_bg;
            if fg == bg {
                fg = palette.default_fg;
            }
        }

        // Batch adjacent non-default background cells on the same row.
        // When a background image is active, cells with the default terminal background remain
        // transparent so the image shows through, while explicit ANSI backgrounds stay opaque.
        let is_default_bg = !is_selected
            && !flags.contains(CellFlags::INVERSE)
            && matches!(cell.bg, AnsiColor::Named(NamedColor::Background));
        let paint_cell_bg = if transparent_bg {
            !is_default_bg
        } else {
            bg != palette.default_bg
        };

        if paint_cell_bg {
            match bg_run.as_mut() {
                Some(run)
                    if run.row == row && run.start_col + run.col_span == col && run.color == bg =>
                {
                    run.col_span += 1;
                }
                _ => {
                    if let Some(mut prev) = bg_run.take() {
                        prev.flush(frame, appearance);
                    }
                    bg_run = Some(BgRun {
                        row,
                        y: row_layout.row_y(row),
                        start_col: col,
                        col_span: 1,
                        color: bg,
                    });
                }
            }
        } else if let Some(mut prev) = bg_run.take() {
            prev.flush(frame, appearance);
        }

        // Skip trailing spacer of double-width glyphs after painting its background.
        if flags.contains(CellFlags::WIDE_CHAR_SPACER)
            || flags.contains(CellFlags::LEADING_WIDE_CHAR_SPACER)
        {
            if let Some(mut prev) = text_run.take() {
                prev.flush(frame, appearance);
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

        if let Some((row_text, col_map)) = visible_rows.get_mut(row) {
            let next_col = col_map
                .last()
                .map(|&(c_start, c_span)| c_start + c_span)
                .unwrap_or(0);
            if col > next_col {
                for gap_col in next_col..col {
                    row_text.push(' ');
                    col_map.push((gap_col, 1));
                }
            }
            let ch = if c == '\0' { ' ' } else { c };
            row_text.push(ch);
            col_map.push((col, if is_wide { 2 } else { 1 }));
        }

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
                            prev.flush(frame, appearance);
                        }
                        let mut s = String::with_capacity(32);
                        s.push(c);
                        text_run = Some(TextRun {
                            row,
                            y: row_layout.row_y(row),
                            start_col: col,
                            style,
                            text: s,
                        });
                    }
                }
            } else {
                if let Some(mut prev) = text_run.take() {
                    prev.flush(frame, appearance);
                }
                let mut glyph = String::with_capacity(8);
                glyph.push(c);
                if let Some(zw) = cell.zerowidth() {
                    for &extra in zw {
                        glyph.push(extra);
                    }
                }
                let x = TERMINAL_LEFT_PADDING + col as f32 * cell_w;
                let y = TERMINAL_PADDING + row_layout.row_y(row);
                frame.fill_text(CanvasText {
                    content: glyph,
                    position: Point::new(x, y),
                    color: rgb_to_color(fg),
                    size: Pixels(appearance.font_size),
                    line_height: LineHeight::Absolute(Pixels(cell_h)),
                    font: appearance.font_for_style(bold, italic),
                    horizontal_alignment: alignment::Horizontal::Left,
                    vertical_alignment: alignment::Vertical::Top,
                    shaping: Shaping::Advanced,
                });
            }
        } else if let Some(mut prev) = text_run.take() {
            prev.flush(frame, appearance);
        }

        // Underlines and strikeout decorations.
        if flags.intersects(CellFlags::ALL_UNDERLINES | CellFlags::STRIKEOUT) {
            let x = TERMINAL_LEFT_PADDING + col as f32 * cell_w;
            let y = TERMINAL_PADDING + row_layout.row_y(row);
            let width = cell_span * cell_w;
            let deco_rgb = cell
                .underline_color()
                .map(|c| palette.resolve_color(c, colors))
                .unwrap_or(fg);
            let deco_color = rgb_to_color(deco_rgb);

            if flags.contains(CellFlags::DOUBLE_UNDERLINE) {
                frame.fill_rectangle(
                    Point::new(x, y + cell_h - 4.0),
                    Size::new(width, 1.0),
                    deco_color,
                );
                frame.fill_rectangle(
                    Point::new(x, y + cell_h - 1.5),
                    Size::new(width, 1.0),
                    deco_color,
                );
            } else if flags.intersects(CellFlags::ALL_UNDERLINES) {
                frame.fill_rectangle(
                    Point::new(x, y + cell_h - 2.0),
                    Size::new(width, 1.0),
                    deco_color,
                );
            }

            if flags.contains(CellFlags::STRIKEOUT) {
                frame.fill_rectangle(
                    Point::new(x, y + (cell_h * 0.52).round()),
                    Size::new(width, 1.0),
                    rgb_to_color(fg),
                );
            }
        }
    }

    if let Some(mut prev) = bg_run.take() {
        prev.flush(frame, appearance);
    }
    if let Some(mut prev) = text_run.take() {
        prev.flush(frame, appearance);
    }

    // Underline detected smart links (URLs, AB#1234, #123, owner/repo#123, path:line, [[note]]).
    let link_underline_color = Color::from_rgba(
        appearance.tokens.accent.r,
        appearance.tokens.accent.g,
        appearance.tokens.accent.b,
        0.72,
    );
    for (row, (row_text, col_map)) in visible_rows.iter().enumerate() {
        if row_text.trim().is_empty() {
            continue;
        }
        let detected = link_detector.detect_in_line(row_text, link_context);
        for link in detected {
            if link.char_range.is_empty() || link.char_range.end > col_map.len() {
                continue;
            }
            let start_col = col_map[link.char_range.start].0;
            let (end_col, end_span) = col_map[link.char_range.end - 1];
            let span_cols = (end_col + end_span).saturating_sub(start_col);
            if span_cols == 0 {
                continue;
            }
            let x = TERMINAL_LEFT_PADDING + start_col as f32 * cell_w;
            let y = TERMINAL_PADDING + row_layout.row_y(row);
            frame.fill_rectangle(
                Point::new(x, y + cell_h - 1.5),
                Size::new(span_cols as f32 * cell_w, 1.0),
                link_underline_color,
            );
        }
    }

    // Draw terminal cursor.
    if cursor.shape != CursorShape::Hidden {
        if let Some(vp) = cursor_vp {
            let x = TERMINAL_LEFT_PADDING + vp.column.0 as f32 * cell_w;
            let y = TERMINAL_PADDING + row_layout.row_y(vp.line);
            let cursor_rgb = palette.resolve_color(AnsiColor::Named(NamedColor::Cursor), colors);
            let cursor_color = rgb_to_color(cursor_rgb);

            let effective_shape = if emu.is_focused() {
                cursor.shape
            } else {
                CursorShape::HollowBlock
            };

            match effective_shape {
                CursorShape::Block => {
                    frame.fill_rectangle(Point::new(x, y), Size::new(cell_w, cell_h), cursor_color);
                    if let Some((ch, bold, italic)) = cursor_cell_char {
                        if ch != ' ' {
                            frame.fill_text(CanvasText {
                                content: ch.to_string(),
                                position: Point::new(x, y),
                                color: default_bg_color,
                                size: Pixels(appearance.font_size),
                                line_height: LineHeight::Absolute(Pixels(cell_h)),
                                font: appearance.font_for_style(bold, italic),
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
                        Size::new(cell_w - 1.0, cell_h - 1.0),
                    );
                    frame.stroke(
                        &rect,
                        Stroke::default().with_color(cursor_color).with_width(1.2),
                    );
                }
                CursorShape::Underline => {
                    frame.fill_rectangle(
                        Point::new(x, y + cell_h - 2.0),
                        Size::new(cell_w, 2.0),
                        cursor_color,
                    );
                }
                CursorShape::Beam => {
                    frame.fill_rectangle(Point::new(x, y), Size::new(2.0, cell_h), cursor_color);
                }
                CursorShape::Hidden => {}
            }
        }
    }

    // Draw compact inline status/duration pills at top-right of each visible block header.
    if blocks_mode {
        draw_block_badges(frame, session, size, appearance, &row_layout);
    }

    // Draw subtle scrollback indicator bar when viewing scrollback history.
    let history = emu.history_size();
    if history > 0 && display_offset > 0 {
        let tokens = &appearance.tokens;
        let screen_lines = usize::from(emu.size().rows).max(1);
        let total = (history + screen_lines) as f32;
        let track_h = (size.height - TERMINAL_PADDING * 2.0).max(20.0);
        let thumb_h = ((screen_lines as f32 / total) * track_h).clamp(24.0, track_h);
        let progress = 1.0 - (display_offset as f32 / history as f32).clamp(0.0, 1.0);
        let thumb_y = TERMINAL_PADDING + progress * (track_h - thumb_h);
        frame.fill_rectangle(
            Point::new(size.width - 6.0, thumb_y),
            Size::new(4.0, thumb_h),
            Color::from_rgba(
                tokens.text_muted.r,
                tokens.text_muted.g,
                tokens.text_muted.b,
                0.55,
            ),
        );
    }
}

fn block_has_grid_anchor(block: &orbit_core::CommandBlock) -> bool {
    block.prompt_start_line.is_some()
        || block.command_start_line.is_some()
        || block.output_start_line.is_some()
}

#[derive(Debug, Clone)]
struct BlockRowLayout {
    viewport_top: i64,
    cell_height: f32,
    row_ys: Vec<f32>,
    gap_boundaries: Vec<i64>,
    total_gaps: usize,
}

impl BlockRowLayout {
    fn linear(session: &TerminalSession, cell_height: f32) -> Self {
        let emu = session.emulator();
        let (viewport_top, viewport_bottom) = emu.viewport_abs_line_range();
        Self::from_viewport(
            viewport_top,
            viewport_bottom,
            usize::from(emu.size().rows),
            Vec::new(),
            cell_height,
        )
    }

    fn for_session(session: &TerminalSession, cell_height: f32) -> Self {
        let emu = session.emulator();
        let (viewport_top, viewport_bottom) = emu.viewport_abs_line_range();
        let cursor_abs = emu.cursor_abs_line();
        let mut spans = session
            .blocks()
            .blocks()
            .iter()
            .filter(|block| block_has_grid_anchor(block))
            .map(|block| block_visual_span(block, cursor_abs))
            .collect::<Vec<_>>();
        spans.sort_unstable_by_key(|span| span.0);

        let gap_boundaries = spans
            .windows(2)
            .filter_map(|pair| {
                let (_, previous_end) = pair[0];
                let (next_start, _) = pair[1];
                (previous_end <= next_start).then_some(next_start)
            })
            .collect::<Vec<_>>();
        // Keep emulator row coordinates and scrollback unchanged; only the canvas mapping moves.
        Self::from_viewport(
            viewport_top,
            viewport_bottom,
            usize::from(emu.size().rows),
            gap_boundaries,
            cell_height,
        )
    }

    fn from_viewport(
        viewport_top: i64,
        viewport_bottom: i64,
        rows: usize,
        mut gap_boundaries: Vec<i64>,
        cell_height: f32,
    ) -> Self {
        gap_boundaries.sort_unstable();
        gap_boundaries.dedup();
        let total_gaps = gap_boundaries
            .iter()
            .filter(|&&boundary| boundary > viewport_top && boundary < viewport_bottom)
            .count();
        let row_ys = (0..rows)
            .map(|row| {
                let abs_line = viewport_top + row as i64;
                let gaps_before = gap_boundaries
                    .iter()
                    .filter(|&&boundary| boundary > viewport_top && boundary <= abs_line)
                    .count();
                row as f32 * cell_height + (gaps_before as f32 - total_gaps as f32) * BLOCK_GAP_PX
            })
            .collect();

        Self {
            viewport_top,
            cell_height,
            row_ys,
            gap_boundaries,
            total_gaps,
        }
    }

    fn row_y(&self, row: usize) -> f32 {
        self.row_ys.get(row).copied().unwrap_or_else(|| {
            self.row_ys.last().copied().unwrap_or(0.0)
                + row.saturating_sub(self.row_ys.len().saturating_sub(1)) as f32 * self.cell_height
        })
    }

    fn line_end_y(&self, abs_line: i64) -> f32 {
        let row = (abs_line - self.viewport_top).max(0) as f32;
        let gaps_before = self
            .gap_boundaries
            .iter()
            .filter(|&&boundary| boundary > self.viewport_top && boundary < abs_line)
            .count();
        row * self.cell_height + (gaps_before as f32 - self.total_gaps as f32) * BLOCK_GAP_PX
    }

    fn row_for_y(&self, y: f32) -> usize {
        self.row_ys
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                (*a + self.cell_height / 2.0 - y)
                    .abs()
                    .total_cmp(&(*b + self.cell_height / 2.0 - y).abs())
            })
            .map(|(row, _)| row)
            .unwrap_or(0)
    }
}

fn block_status_color(status: BlockStatus, tokens: &theme::ThemeTokens) -> Color {
    match status {
        BlockStatus::Succeeded => tokens.success,
        BlockStatus::Failed(_) => tokens.danger,
        BlockStatus::Running | BlockStatus::Pending => tokens.accent,
    }
}

fn draw_block_underlay(
    frame: &mut Frame,
    session: &TerminalSession,
    size: Size,
    appearance: TerminalAppearance,
    row_layout: &BlockRowLayout,
) {
    let emu = session.emulator();
    let tracker = session.blocks();
    let blocks = tracker.blocks();
    if blocks.is_empty() {
        return;
    }

    let tokens = &appearance.tokens;
    let (vp_top, vp_bot) = emu.viewport_abs_line_range();
    let cursor_abs = emu.cursor_abs_line();
    let selected_idx = tracker.selected_index();
    let card_left = TERMINAL_LEFT_PADDING - 5.0;
    let card_width = (size.width - card_left - 8.0).max(0.0);

    for (idx, block) in blocks.iter().enumerate() {
        if !block_has_grid_anchor(block) {
            continue;
        }
        let (start_abs, end_abs_excl) = block_visual_span(block, cursor_abs);
        if end_abs_excl <= vp_top || start_abs >= vp_bot {
            continue;
        }

        let vis_start = (start_abs.max(vp_top) - vp_top) as usize;
        let vis_end = (end_abs_excl.min(vp_bot) - vp_top) as usize;
        if vis_end <= vis_start {
            continue;
        }

        let y_top = TERMINAL_PADDING + row_layout.row_y(vis_start);
        let end_abs = vp_top + vis_end as i64;
        let y_bottom = TERMINAL_PADDING + row_layout.line_end_y(end_abs);
        let height = y_bottom - y_top;
        let is_selected = selected_idx == Some(idx);
        let status_color = block_status_color(block.status, tokens);

        // Calm card backdrop: a barely-there neutral surface; status is signalled by the
        // 2px left bar and the EXIT pill, not by flooding the block with colour.
        let neutral = |alpha: f32| {
            if tokens.is_light {
                Color::from_rgba(0.0, 0.0, 0.0, alpha)
            } else {
                Color::from_rgba(1.0, 1.0, 1.0, alpha)
            }
        };
        let is_failed = matches!(block.status, BlockStatus::Failed(_));
        let bg_tint = if is_failed {
            Color::from_rgba(
                tokens.danger.r,
                tokens.danger.g,
                tokens.danger.b,
                if is_selected { 0.06 } else { 0.045 },
            )
        } else if is_selected {
            neutral(0.05)
        } else {
            neutral(if tokens.is_light { 0.02 } else { 0.03 })
        };
        let card_top = y_top;
        let card_height = height.max(8.0);
        let radius = 8.0_f32.min(card_height / 2.0);
        if card_width > 0.0 {
            let card = Path::rounded_rectangle(
                Point::new(card_left, card_top),
                Size::new(card_width, card_height),
                radius.into(),
            );
            frame.fill(&card, bg_tint);
            frame.stroke(
                &card,
                Stroke::default()
                    .with_color(Color::from_rgba(
                        tokens.border_subtle.r,
                        tokens.border_subtle.g,
                        tokens.border_subtle.b,
                        if is_selected { 0.9 } else { 0.55 },
                    ))
                    .with_width(1.0),
            );
        }

        // 2px semantic status bar on the card's left edge, inset from the rounded corners.
        let bar_inset = (radius * 0.6).min(card_height / 4.0);
        frame.fill_rectangle(
            Point::new(card_left, card_top + bar_inset),
            Size::new(2.0, (card_height - bar_inset * 2.0).max(2.0)),
            Color::from_rgba(
                status_color.r,
                status_color.g,
                status_color.b,
                if is_selected { 1.0 } else { 0.85 },
            ),
        );
    }
}

fn draw_block_badges(
    frame: &mut Frame,
    session: &TerminalSession,
    size: Size,
    appearance: TerminalAppearance,
    row_layout: &BlockRowLayout,
) {
    if size.width < 260.0 {
        return;
    }

    let emu = session.emulator();
    let tracker = session.blocks();
    let blocks = tracker.blocks();
    if blocks.is_empty() {
        return;
    }

    let tokens = &appearance.tokens;
    let cell_h = appearance.cell_height;
    let now = Utc::now();
    let (vp_top, vp_bot) = emu.viewport_abs_line_range();
    let cursor_abs = emu.cursor_abs_line();
    let selected_idx = tracker.selected_index();

    for (idx, block) in blocks.iter().enumerate() {
        if !block_has_grid_anchor(block) {
            continue;
        }
        let (start_abs, _) = block_visual_span(block, cursor_abs);
        if start_abs < vp_top || start_abs >= vp_bot {
            continue;
        }

        let vis_row = (start_abs - vp_top) as usize;
        let y_top = TERMINAL_PADDING + row_layout.row_y(vis_row);
        let status_color = block_status_color(block.status, tokens);
        let is_selected = selected_idx == Some(idx);

        // Status/exit code lives in the pill; the duration is separate, plain muted text so
        // "OK 0ms" is not crammed into one square box.
        let badge_text = match block.status {
            BlockStatus::Running | BlockStatus::Pending => "RUN".to_string(),
            BlockStatus::Succeeded => "OK".to_string(),
            BlockStatus::Failed(code) => format!("EXIT {code}"),
        };
        let duration_text = block.format_duration(now);

        let pill_font_size = (appearance.font_size - 2.5).clamp(9.5, 13.0);
        let char_w = pill_font_size * 0.62;
        let pill_w = (badge_text.len() as f32 * char_w + 16.0).min(120.0);
        let pill_h = (cell_h - 3.0).max(14.0);
        let dur_w = duration_text.len() as f32 * char_w;
        let pill_x = size.width - TERMINAL_PADDING - pill_w - 10.0;
        let pill_y = y_top + 1.5;
        let dur_x = pill_x - 8.0 - dur_w;

        if dur_x < TERMINAL_LEFT_PADDING + 120.0 {
            continue;
        }

        let pill = Path::rounded_rectangle(
            Point::new(pill_x, pill_y),
            Size::new(pill_w, pill_h),
            (pill_h / 2.0).into(),
        );
        frame.fill(
            &pill,
            Color::from_rgba(
                status_color.r,
                status_color.g,
                status_color.b,
                if is_selected { 0.20 } else { 0.13 },
            ),
        );
        frame.fill_text(CanvasText {
            content: badge_text,
            position: Point::new(pill_x + 8.0, pill_y + 1.5),
            color: status_color,
            size: Pixels(pill_font_size),
            line_height: LineHeight::Absolute(Pixels(pill_h - 2.0)),
            font: appearance.font_for_style(true, false),
            horizontal_alignment: alignment::Horizontal::Left,
            vertical_alignment: alignment::Vertical::Top,
            shaping: Shaping::Basic,
        });
        frame.fill_text(CanvasText {
            content: duration_text,
            position: Point::new(dur_x, pill_y + 1.5),
            color: tokens.text_muted,
            size: Pixels(pill_font_size),
            line_height: LineHeight::Absolute(Pixels(pill_h - 2.0)),
            font: appearance.font_for_style(false, false),
            horizontal_alignment: alignment::Horizontal::Left,
            vertical_alignment: alignment::Vertical::Top,
            shaping: Shaping::Basic,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::{cell_metrics_for_font_size, FONT_SIZE};

    #[test]
    fn computes_widget_grid_size_subtracting_padding() {
        let mut appearance = TerminalAppearance::default();
        let (cw, ch) = cell_metrics_for_font_size(FONT_SIZE);
        appearance.font_size = FONT_SIZE;
        appearance.cell_width = cw;
        appearance.cell_height = ch;

        let bounds = Rectangle::new(
            Point::ORIGIN,
            Size::new(
                80.0 * cw + TERMINAL_LEFT_PADDING + TERMINAL_PADDING,
                24.0 * ch + TERMINAL_PADDING * 2.0,
            ),
        );
        assert_eq!(
            TerminalWidget::<()>::grid_size_for_bounds(bounds, &appearance),
            GridSize { cols: 80, rows: 24 }
        );
    }

    #[test]
    fn clamps_tiny_widget_bounds_to_minimum_grid() {
        let appearance = TerminalAppearance::default();
        let bounds = Rectangle::new(Point::ORIGIN, Size::new(12.0, 12.0));
        assert_eq!(
            TerminalWidget::<()>::grid_size_for_bounds(bounds, &appearance),
            GridSize { cols: 2, rows: 1 }
        );
    }

    #[test]
    fn larger_font_size_produces_fewer_grid_columns_and_rows() {
        let bounds = Rectangle::new(Point::ORIGIN, Size::new(900.0, 500.0));
        let small = TerminalAppearance::from_config(&orbit_core::AppConfig {
            font_size: 11.0,
            ..Default::default()
        });
        let large = TerminalAppearance::from_config(&orbit_core::AppConfig {
            font_size: 20.0,
            ..Default::default()
        });
        let small_grid = TerminalWidget::<()>::grid_size_for_bounds(bounds, &small);
        let large_grid = TerminalWidget::<()>::grid_size_for_bounds(bounds, &large);
        assert!(small_grid.cols > large_grid.cols);
        assert!(small_grid.rows > large_grid.rows);
    }

    #[test]
    fn block_layout_inserts_twelve_pixel_gap_without_changing_one_line_card_height() {
        let layout = BlockRowLayout::from_viewport(10, 14, 4, vec![12], 20.0);
        let linear = BlockRowLayout::from_viewport(10, 14, 4, Vec::new(), 20.0);

        assert_eq!(linear.row_y(2), 40.0);
        assert_eq!(layout.row_y(1), 8.0);
        assert_eq!(layout.row_y(2) - (layout.row_y(1) + 20.0), BLOCK_GAP_PX);
        assert_eq!(layout.row_y(3) - layout.row_y(2), 20.0);
        assert_eq!(layout.row_for_y(35.0), 2);
    }
}
