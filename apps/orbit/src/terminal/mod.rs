pub mod input;
pub mod widget;

use iced::font::{Family, Stretch, Style, Weight};
use iced::widget::canvas;
use iced::Font;
use orbit_core::{BlockId, SessionId};
use orbit_term::{
    BlockFeedResult, BlockTracker, GridSize, Scroll, SelectionType, Side, TerminalEmulator,
};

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
/// Slightly wider left inset to host the Warp-style block status gutter cleanly without shifting grid cols.
pub const TERMINAL_LEFT_PADDING: f32 = 14.0;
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

/// Per-session terminal state combining the `alacritty_terminal` emulator, semantic
/// OSC 133 [`BlockTracker`], and a cached canvas layer.
pub struct TerminalSession {
    pub session_id: SessionId,
    emulator: TerminalEmulator,
    blocks: BlockTracker,
    cache: canvas::Cache,
}

impl TerminalSession {
    pub fn new(session_id: SessionId, cols: u16, rows: u16) -> Self {
        let mut emulator = TerminalEmulator::new(cols, rows, DEFAULT_SCROLLBACK);
        emulator.set_cell_metrics(CELL_WIDTH, CELL_HEIGHT);
        Self {
            session_id,
            emulator,
            blocks: BlockTracker::new(),
            cache: canvas::Cache::new(),
        }
    }

    pub fn emulator(&self) -> &TerminalEmulator {
        &self.emulator
    }

    pub fn blocks(&self) -> &BlockTracker {
        &self.blocks
    }

    pub fn cache(&self) -> &canvas::Cache {
        &self.cache
    }

    pub fn is_alt_screen(&self) -> bool {
        self.emulator.is_alt_screen()
    }

    pub fn invalidate_cache(&mut self) {
        self.cache.clear();
    }

    /// Feed raw PTY bytes in exact lockstep with OSC 133 block tracking and invalidate the render cache.
    pub fn feed(&mut self, bytes: &[u8]) -> BlockFeedResult {
        if bytes.is_empty() {
            return BlockFeedResult::default();
        }
        let result = self.blocks.feed(&mut self.emulator, bytes);
        self.cache.clear();
        result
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

    pub fn select_prev_block(&mut self) -> bool {
        let target_line = self
            .blocks
            .select_prev()
            .and_then(|b| b.prompt_start_line.or(b.output_start_line));
        if let Some(line) = target_line {
            self.emulator.scroll_to_abs_line(line);
            self.cache.clear();
            true
        } else {
            false
        }
    }

    pub fn select_next_block(&mut self) -> bool {
        let target_line = self
            .blocks
            .select_next()
            .and_then(|b| b.prompt_start_line.or(b.output_start_line));
        if let Some(line) = target_line {
            self.emulator.scroll_to_abs_line(line);
            self.cache.clear();
            true
        } else {
            false
        }
    }

    pub fn select_block_at_abs_line(&mut self, abs_line: i64) -> bool {
        let cursor_abs = self.emulator.cursor_abs_line();
        if self.blocks.select_at_abs_line(abs_line, cursor_abs) {
            self.cache.clear();
            true
        } else {
            false
        }
    }

    pub fn block_command(&self, block_id: BlockId) -> Option<String> {
        self.blocks.block_by_id(block_id).map(|b| b.command.clone())
    }

    pub fn extract_block_output(&self, block_id: BlockId) -> Option<String> {
        let block = self.blocks.block_by_id(block_id)?;
        Some(self.blocks.extract_block_output(&self.emulator, block))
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
        self.blocks.clear();
        self.cache.clear();
    }
}
