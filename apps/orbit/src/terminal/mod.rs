pub mod input;
pub mod widget;

use iced::font::{Family, Stretch, Style, Weight};
use iced::widget::canvas;
use iced::Font;
use orbit_core::SessionId;
use orbit_term::{GridSize, Scroll, SelectionType, Side, TermEvent, TerminalEmulator};

pub use widget::{TerminalEvent, TerminalWidget};

/// Embedded JetBrains Mono font weights (OFL-1.1, license in `assets/fonts/OFL.txt`).
pub const JETBRAINS_MONO_REGULAR: &[u8] =
    include_bytes!("../../../../assets/fonts/JetBrainsMono-Regular.ttf");
pub const JETBRAINS_MONO_BOLD: &[u8] =
    include_bytes!("../../../../assets/fonts/JetBrainsMono-Bold.ttf");
pub const JETBRAINS_MONO_ITALIC: &[u8] =
    include_bytes!("../../../../assets/fonts/JetBrainsMono-Italic.ttf");
pub const JETBRAINS_MONO_BOLD_ITALIC: &[u8] =
    include_bytes!("../../../../assets/fonts/JetBrainsMono-BoldItalic.ttf");

pub const FONT_FAMILY: &str = "JetBrains Mono";
pub const FONT_SIZE: f32 = 14.0;
/// Exact monospace advance for JetBrains Mono (600 / 1000 em).
pub const CELL_WIDTH: f32 = FONT_SIZE * 0.6;
/// Line height with breathing room for ascent (1020) + descent (-300) = 1.32 em.
pub const CELL_HEIGHT: f32 = 19.0;
pub const TERMINAL_PADDING: f32 = 10.0;
pub const DEFAULT_SCROLLBACK: usize = 10_000;

pub const FONT_REGULAR: Font = Font {
    family: Family::Name(FONT_FAMILY),
    weight: Weight::Normal,
    stretch: Stretch::Normal,
    style: Style::Normal,
};

pub const FONT_BOLD: Font = Font {
    weight: Weight::Bold,
    ..FONT_REGULAR
};

pub const FONT_ITALIC: Font = Font {
    style: Style::Italic,
    ..FONT_REGULAR
};

pub const FONT_BOLD_ITALIC: Font = Font {
    weight: Weight::Bold,
    style: Style::Italic,
    ..FONT_REGULAR
};

pub fn font_for_style(bold: bool, italic: bool) -> Font {
    match (bold, italic) {
        (false, false) => FONT_REGULAR,
        (true, false) => FONT_BOLD,
        (false, true) => FONT_ITALIC,
        (true, true) => FONT_BOLD_ITALIC,
    }
}

/// Per-session terminal state combining the `alacritty_terminal` emulator and a cached canvas layer.
pub struct TerminalSession {
    pub session_id: SessionId,
    emulator: TerminalEmulator,
    cache: canvas::Cache,
}

impl TerminalSession {
    pub fn new(session_id: SessionId, cols: u16, rows: u16) -> Self {
        let mut emulator = TerminalEmulator::new(cols, rows, DEFAULT_SCROLLBACK);
        emulator.set_cell_metrics(CELL_WIDTH, CELL_HEIGHT);
        Self {
            session_id,
            emulator,
            cache: canvas::Cache::new(),
        }
    }

    pub fn emulator(&self) -> &TerminalEmulator {
        &self.emulator
    }

    pub fn cache(&self) -> &canvas::Cache {
        &self.cache
    }

    /// Feed raw PTY bytes and invalidate the render cache only when bytes were non-empty.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<TermEvent> {
        if bytes.is_empty() {
            return Vec::new();
        }
        self.emulator.feed(bytes);
        self.cache.clear();
        self.emulator.drain_events()
    }

    /// Resize the emulator grid and invalidate cache only when size actually changed.
    pub fn resize(&mut self, cols: u16, rows: u16) -> bool {
        if self.emulator.resize(cols, rows) {
            self.cache.clear();
            true
        } else {
            false
        }
    }

    pub fn size(&self) -> GridSize {
        self.emulator.size()
    }

    pub fn set_focused(&mut self, focused: bool) {
        if self.emulator.set_focused(focused) {
            self.cache.clear();
        }
    }

    pub fn scroll_display(&mut self, scroll: Scroll) {
        if self.emulator.scroll_display(scroll) {
            self.cache.clear();
        }
    }

    pub fn scroll_to_bottom(&mut self) {
        if self.emulator.scroll_to_bottom() {
            self.cache.clear();
        }
    }

    pub fn start_selection(&mut self, col: usize, row: usize, side: Side, ty: SelectionType) {
        self.emulator.start_selection(col, row, side, ty);
        self.cache.clear();
    }

    pub fn update_selection(&mut self, col: usize, row: usize, side: Side) {
        if self.emulator.update_selection(col, row, side) {
            self.cache.clear();
        }
    }

    pub fn clear_selection(&mut self) {
        if self.emulator.clear_selection() {
            self.cache.clear();
        }
    }

    pub fn selection_text(&self) -> Option<String> {
        self.emulator.selection_text()
    }

    pub fn clear(&mut self) {
        self.emulator.clear_screen_and_scrollback();
        self.cache.clear();
    }
}
