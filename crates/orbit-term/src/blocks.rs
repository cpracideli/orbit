use chrono::{DateTime, Utc};
use orbit_core::{BlockId, CommandBlock};
use orbit_pty::{Osc133Event, Osc133Parser};

use crate::emulator::{TermEvent, TerminalEmulator};

const MAX_TRACKED_BLOCKS: usize = 500;

/// Result of feeding raw PTY bytes through [`BlockTracker`] and [`TerminalEmulator`] together.
#[derive(Debug, Default)]
pub struct BlockFeedResult {
    pub term_events: Vec<TermEvent>,
    pub cwd_changed: Option<String>,
    pub blocks_changed: bool,
    pub block_finished: bool,
}

/// Synchronizes OSC 133 / 633 / 7 semantic markers with `alacritty_terminal` absolute grid lines
/// to build Warp-style command blocks with live and scrollback output extraction.
pub struct BlockTracker {
    blocks: Vec<CommandBlock>,
    active_block_idx: Option<usize>,
    selected_block_idx: Option<usize>,
    pending_prompt_start_line: Option<i64>,
    pending_command_start: Option<(i64, usize)>,
    pending_command_text: Option<String>,
    current_cwd: Option<String>,
    osc_parser: Osc133Parser,
}

impl Default for BlockTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl BlockTracker {
    pub fn new() -> Self {
        Self {
            blocks: Vec::new(),
            active_block_idx: None,
            selected_block_idx: None,
            pending_prompt_start_line: None,
            pending_command_start: None,
            pending_command_text: None,
            current_cwd: None,
            osc_parser: Osc133Parser::new(),
        }
    }

    pub fn blocks(&self) -> &[CommandBlock] {
        &self.blocks
    }

    pub fn selected_index(&self) -> Option<usize> {
        self.selected_block_idx
            .filter(|&idx| idx < self.blocks.len())
    }

    pub fn selected_block(&self) -> Option<&CommandBlock> {
        self.selected_index().and_then(|idx| self.blocks.get(idx))
    }

    pub fn block_by_id(&self, id: BlockId) -> Option<&CommandBlock> {
        self.blocks.iter().find(|b| b.id == id)
    }

    pub fn current_cwd(&self) -> Option<&str> {
        self.current_cwd.as_deref()
    }

    /// Feed raw PTY bytes in exact lockstep with `emulator` so each OSC 133/633/7 marker
    /// captures the exact cursor line at the byte where the marker terminates.
    pub fn feed(&mut self, emulator: &mut TerminalEmulator, bytes: &[u8]) -> BlockFeedResult {
        self.feed_at(emulator, bytes, Utc::now())
    }

    /// Deterministic-clock variant of [`Self::feed`] for testing block durations.
    pub fn feed_at(
        &mut self,
        emulator: &mut TerminalEmulator,
        bytes: &[u8],
        now: DateTime<Utc>,
    ) -> BlockFeedResult {
        if bytes.is_empty() {
            return BlockFeedResult::default();
        }

        let located = self.osc_parser.feed_markers_with_offsets(bytes);
        if located.is_empty() {
            emulator.feed(bytes);
            return BlockFeedResult {
                term_events: emulator.drain_events(),
                cwd_changed: None,
                blocks_changed: false,
                block_finished: false,
            };
        }

        let mut result = BlockFeedResult::default();
        let mut consumed = 0usize;

        for marker in located {
            let end = (marker.byte_offset + 1).min(bytes.len());
            if end > consumed {
                emulator.feed(&bytes[consumed..end]);
                result.term_events.extend(emulator.drain_events());
                consumed = end;
            }

            let (changed, finished, cwd) = self.apply_marker(emulator, marker.event, now);
            if changed {
                result.blocks_changed = true;
            }
            if finished {
                result.block_finished = true;
            }
            if let Some(new_cwd) = cwd {
                result.cwd_changed = Some(new_cwd);
            }
        }

        if consumed < bytes.len() {
            emulator.feed(&bytes[consumed..]);
            result.term_events.extend(emulator.drain_events());
        }

        result
    }

    fn apply_marker(
        &mut self,
        emulator: &TerminalEmulator,
        event: Osc133Event,
        now: DateTime<Utc>,
    ) -> (bool, bool, Option<String>) {
        match event {
            Osc133Event::CwdChanged(cwd) => {
                self.current_cwd = Some(cwd.clone());
                (false, false, Some(cwd))
            }
            Osc133Event::PromptStart => {
                if emulator.is_alt_screen() {
                    return (false, false, None);
                }
                let mut changed = false;
                let mut finished = false;
                if self.active_block_idx.is_some() {
                    self.finish_active_block(emulator, None, None, now);
                    changed = true;
                    finished = true;
                }
                self.pending_prompt_start_line = Some(emulator.cursor_abs_line());
                self.pending_command_start = None;
                self.pending_command_text = None;
                (changed, finished, None)
            }
            Osc133Event::CommandStart => {
                if emulator.is_alt_screen() {
                    return (false, false, None);
                }
                self.pending_command_start =
                    Some((emulator.cursor_abs_line(), emulator.cursor_column()));
                (false, false, None)
            }
            Osc133Event::CommandLine(cmd) => {
                if emulator.is_alt_screen() {
                    return (false, false, None);
                }
                let trimmed = cmd.trim();
                if !trimmed.is_empty() {
                    self.pending_command_text = Some(trimmed.to_string());
                }
                (false, false, None)
            }
            Osc133Event::CommandExecuted { command } => {
                if emulator.is_alt_screen() {
                    return (false, false, None);
                }
                let cur_line = emulator.cursor_abs_line();
                let cur_col = emulator.cursor_column();

                let resolved_cmd = command
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| self.pending_command_text.take())
                    .or_else(|| {
                        self.pending_command_start.map(|(sl, sc)| {
                            emulator.extract_inline_range(sl, sc, cur_line, cur_col)
                        })
                    })
                    .unwrap_or_default();

                let cleaned = resolved_cmd.trim().to_string();
                if cleaned.is_empty() {
                    return (false, false, None);
                }

                let mut finished = false;
                if self.active_block_idx.is_some() {
                    self.finish_active_block(emulator, None, None, now);
                    finished = true;
                }

                let mut block = CommandBlock::new_at(cleaned, now);
                block.cwd = self.current_cwd.clone();
                block.prompt_start_line = self
                    .pending_prompt_start_line
                    .take()
                    .or_else(|| self.pending_command_start.map(|(l, _)| l))
                    .or(Some(cur_line));
                block.command_start_line = self.pending_command_start.take().map(|(l, _)| l);
                block.output_start_line = Some(cur_line);
                block.output_start_col = cur_col;

                self.push_block(block);
                (true, finished, None)
            }
            Osc133Event::CommandFinished {
                exit_code,
                duration_us,
            } => {
                if emulator.is_alt_screen() {
                    return (false, false, None);
                }
                if self.active_block_idx.is_some() {
                    self.finish_active_block(emulator, exit_code, duration_us, now);
                    (true, true, None)
                } else {
                    (false, false, None)
                }
            }
            Osc133Event::Text(_) => (false, false, None),
        }
    }

    fn push_block(&mut self, block: CommandBlock) {
        if self.blocks.len() >= MAX_TRACKED_BLOCKS {
            self.blocks.remove(0);
            self.active_block_idx = self.active_block_idx.and_then(|i| i.checked_sub(1));
            self.selected_block_idx = self.selected_block_idx.and_then(|i| i.checked_sub(1));
        }
        self.blocks.push(block);
        let new_idx = self.blocks.len() - 1;
        self.active_block_idx = Some(new_idx);
        self.selected_block_idx = Some(new_idx);
    }

    fn finish_active_block(
        &mut self,
        emulator: &TerminalEmulator,
        exit_code: Option<i32>,
        duration_us: Option<u64>,
        now: DateTime<Utc>,
    ) {
        let Some(idx) = self.active_block_idx.take() else {
            return;
        };
        let Some(block) = self.blocks.get_mut(idx) else {
            return;
        };

        let cur_line = emulator.cursor_abs_line();
        let cur_col = emulator.cursor_column();
        let end_line_excl = if cur_col > 0 { cur_line + 1 } else { cur_line };

        // If `C` arrived before the prompt's trailing newline (e.g. PSReadLine AddToHistoryHandler),
        // advance output_start_line past the empty tail of the command line.
        if block.output_start_col > 0 {
            if let Some(start_l) = block.output_start_line {
                if !emulator.line_has_content_from(start_l, block.output_start_col)
                    && end_line_excl > start_l
                {
                    block.output_start_line = Some(start_l + 1);
                    block.output_start_col = 0;
                }
            }
        }

        let start_l = block.output_start_line.unwrap_or(end_line_excl);
        block.output_end_line = Some(end_line_excl.max(start_l));

        if let Some(extracted) = extract_block_output_from_grid(emulator, block) {
            block.output = extracted;
        }
        block.finish_at_with_duration(exit_code, now, duration_us);
    }

    /// Extract the output text of `block` directly from the `alacritty_terminal` grid/scrollback,
    /// falling back to the snapshotted `block.output` if its lines were evicted from scrollback.
    pub fn extract_block_output(
        &self,
        emulator: &TerminalEmulator,
        block: &CommandBlock,
    ) -> String {
        extract_block_output_from_grid(emulator, block).unwrap_or_else(|| block.output.clone())
    }

    /// Select the previous (older) block. Returns the newly selected block if any.
    pub fn select_prev(&mut self) -> Option<&CommandBlock> {
        if self.blocks.is_empty() {
            self.selected_block_idx = None;
            return None;
        }
        let next = match self.selected_block_idx {
            Some(idx) => idx.saturating_sub(1),
            None => self.blocks.len() - 1,
        };
        self.selected_block_idx = Some(next);
        self.blocks.get(next)
    }

    /// Select the next (newer) block. Returns the newly selected block if any.
    pub fn select_next(&mut self) -> Option<&CommandBlock> {
        if self.blocks.is_empty() {
            self.selected_block_idx = None;
            return None;
        }
        let last = self.blocks.len() - 1;
        let next = match self.selected_block_idx {
            Some(idx) => (idx + 1).min(last),
            None => last,
        };
        self.selected_block_idx = Some(next);
        self.blocks.get(next)
    }

    /// Select the block whose visual span covers `abs_line`. Returns `true` if selection changed.
    pub fn select_at_abs_line(&mut self, abs_line: i64, cursor_abs_line: i64) -> bool {
        let found = self.blocks.iter().enumerate().rev().find_map(|(idx, b)| {
            let (start, end_excl) = block_visual_span(b, cursor_abs_line);
            (abs_line >= start && abs_line < end_excl).then_some(idx)
        });

        if let Some(idx) = found {
            let changed = self.selected_block_idx != Some(idx);
            self.selected_block_idx = Some(idx);
            changed
        } else {
            false
        }
    }

    pub fn clear(&mut self) {
        self.blocks.clear();
        self.active_block_idx = None;
        self.selected_block_idx = None;
        self.pending_prompt_start_line = None;
        self.pending_command_start = None;
        self.pending_command_text = None;
    }

    /// Restore previously persisted finished blocks (detached from any live PTY grid lines).
    pub fn restore_blocks(&mut self, blocks: Vec<CommandBlock>) {
        self.clear();
        let skip = blocks.len().saturating_sub(MAX_TRACKED_BLOCKS);
        for mut block in blocks.into_iter().skip(skip) {
            block.prompt_start_line = None;
            block.command_start_line = None;
            block.output_start_line = None;
            block.output_start_col = 0;
            block.output_end_line = None;
            self.blocks.push(block);
        }
        if !self.blocks.is_empty() {
            self.selected_block_idx = Some(self.blocks.len() - 1);
        }
    }
}

/// Visual `[start_abs, end_abs_exclusive)` span of a block (prompt header through last output line).
pub fn block_visual_span(block: &CommandBlock, cursor_abs_line: i64) -> (i64, i64) {
    let start = block
        .prompt_start_line
        .or(block.command_start_line)
        .or(block.output_start_line)
        .unwrap_or(0);
    let end_excl = match block.output_end_line {
        Some(end) => end.max(start + 1),
        None => (cursor_abs_line + 1).max(start + 1),
    };
    (start, end_excl)
}

fn extract_block_output_from_grid(
    emulator: &TerminalEmulator,
    block: &CommandBlock,
) -> Option<String> {
    let mut start_line = block.output_start_line?;
    let mut start_col = block.output_start_col;

    let end_line_excl = match block.output_end_line {
        Some(end) => end,
        None => {
            let cur_line = emulator.cursor_abs_line();
            let cur_col = emulator.cursor_column();
            if cur_col > 0 {
                cur_line + 1
            } else {
                cur_line
            }
        }
    };

    if start_col > 0
        && !emulator.line_has_content_from(start_line, start_col)
        && end_line_excl > start_line
    {
        start_line += 1;
        start_col = 0;
    }

    emulator.extract_lines_text(start_line, start_col, end_line_excl.max(start_line))
}

#[cfg(test)]
mod tests {
    use chrono::Duration;
    use orbit_core::BlockStatus;

    use super::*;

    #[test]
    fn tracks_block_lifecycle_duration_cwd_and_grid_output_extraction() {
        let mut emu = TerminalEmulator::new(60, 8, 200);
        let mut tracker = BlockTracker::new();
        let t0 = DateTime::from_timestamp(1_700_000_000, 0).unwrap();

        // Single PTY chunk containing CWD, prompt, command, output, and completion
        let stream1 = concat!(
            "\x1b]633;P;Cwd=/home/caio/orbit\x07",
            "\x1b]133;A\x07caio@orbit:~$ \x1b]133;B\x07echo hello world\r\n",
            "\x1b]133;E;echo hello world\x07\x1b]133;C\x07",
            "hello world\r\nsecond line\r\n",
        );
        let r1 = tracker.feed_at(&mut emu, stream1.as_bytes(), t0);
        assert!(r1.blocks_changed);
        assert_eq!(r1.cwd_changed.as_deref(), Some("/home/caio/orbit"));
        assert_eq!(tracker.blocks().len(), 1);
        assert_eq!(tracker.blocks()[0].status, BlockStatus::Running);
        assert_eq!(tracker.blocks()[0].command, "echo hello world");
        assert_eq!(tracker.blocks()[0].cwd.as_deref(), Some("/home/caio/orbit"));

        // Finish block 1.5s later with exit code 0
        let t1 = t0 + Duration::milliseconds(1_500);
        let r2 = tracker.feed_at(&mut emu, b"\x1b]133;D;0\x07", t1);
        assert!(r2.blocks_changed);

        let b0 = &tracker.blocks()[0];
        assert_eq!(b0.status, BlockStatus::Succeeded);
        assert_eq!(b0.exit_code, Some(0));
        assert_eq!(b0.format_duration(t1), "1.5s");
        assert_eq!(b0.output_start_line, Some(1));
        assert_eq!(b0.output_end_line, Some(3));
        assert_eq!(
            tracker.extract_block_output(&emu, b0),
            "hello world\nsecond line"
        );
    }

    #[test]
    fn extracts_output_from_scrollback_after_many_new_lines_and_handles_nonzero_exit() {
        let mut emu = TerminalEmulator::new(40, 4, 200);
        let mut tracker = BlockTracker::new();
        let t0 = DateTime::from_timestamp(1_700_000_000, 0).unwrap();

        // Block 1 (succeeds and gets pushed deep into scrollback)
        let cmd1 = concat!(
            "\x1b]7;file://localhost/tmp/project\x07",
            "\x1b]133;A\x07$ \x1b]133;B\x07seq 1 6\r\n",
            "\x1b]133;E;seq 1 6\x07\x1b]133;C\x07",
            "1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n",
            "\x1b]133;D;0\x07",
        );
        tracker.feed_at(&mut emu, cmd1.as_bytes(), t0);

        // Block 2 (fails with exit code 127)
        let cmd2 = concat!(
            "\x1b]133;A\x07$ \x1b]133;B\x07missing_bin\r\n",
            "\x1b]133;E;missing_bin\x07\x1b]133;C\x07",
            "missing_bin: command not found\r\n",
            "\x1b]133;D;127\x07",
        );
        tracker.feed_at(&mut emu, cmd2.as_bytes(), t0 + Duration::seconds(2));

        assert_eq!(tracker.blocks().len(), 2);
        assert!(emu.history_size() >= 4);

        // First block is now in scrollback; extraction must still return exact lines
        let b0 = &tracker.blocks()[0];
        assert_eq!(b0.cwd.as_deref(), Some("/tmp/project"));
        assert_eq!(tracker.extract_block_output(&emu, b0), "1\n2\n3\n4\n5\n6");

        let b1 = &tracker.blocks()[1];
        assert_eq!(b1.status, BlockStatus::Failed(127));
        assert_eq!(b1.exit_code, Some(127));
        assert_eq!(
            tracker.extract_block_output(&emu, b1),
            "missing_bin: command not found"
        );

        // Navigation selects newest by default, Ctrl+Up moves to b0, Ctrl+Down back to b1
        assert_eq!(tracker.selected_index(), Some(1));
        assert_eq!(tracker.select_prev().unwrap().command, "seq 1 6");
        assert_eq!(tracker.selected_index(), Some(0));
        assert_eq!(tracker.select_next().unwrap().command, "missing_bin");
        assert_eq!(tracker.selected_index(), Some(1));
    }

    #[test]
    fn handles_pre_newline_command_executed_like_powershell_psreadline() {
        let mut emu = TerminalEmulator::new(60, 6, 100);
        let mut tracker = BlockTracker::new();
        let t0 = DateTime::from_timestamp(1_700_000_000, 0).unwrap();

        // PowerShell AddToHistoryHandler emits 133;E and 133;C BEFORE \r\n moves to line 1
        let ps_stream = concat!(
            "\x1b]633;P;Cwd=C:\\x5cUsers\\x5cCaio\x07",
            "\x1b]133;A\x07PS C:\\Users\\Caio> \x1b]133;B\x07Get-Location",
            "\x1b]133;E;Get-Location\x07\x1b]133;C\x07\r\n",
            "C:\\Users\\Caio\r\n",
            "\x1b]133;D;0\x07",
        );
        tracker.feed_at(&mut emu, ps_stream.as_bytes(), t0);

        assert_eq!(tracker.blocks().len(), 1);
        let b = &tracker.blocks()[0];
        assert_eq!(b.command, "Get-Location");
        assert_eq!(b.cwd.as_deref(), Some(r"C:\Users\Caio"));
        assert_eq!(tracker.extract_block_output(&emu, b), r"C:\Users\Caio");
    }

    #[test]
    fn falls_back_to_grid_command_text_when_osc_e_is_absent_and_ignores_alt_screen() {
        let mut emu = TerminalEmulator::new(60, 6, 100);
        let mut tracker = BlockTracker::new();
        let t0 = DateTime::from_timestamp(1_700_000_000, 0).unwrap();

        let stream = concat!(
            "\x1b]133;A\x07$ \x1b]133;B\x07uname -a\r\n",
            "\x1b]133;C\x07",
            "Linux orbit 6.8\r\n",
            "\x1b]133;D;0\x07",
        );
        tracker.feed_at(&mut emu, stream.as_bytes(), t0);
        assert_eq!(tracker.blocks().len(), 1);
        assert_eq!(tracker.blocks()[0].command, "uname -a");
        assert_eq!(
            tracker.extract_block_output(&emu, &tracker.blocks()[0]),
            "Linux orbit 6.8"
        );

        // Entering alt-screen (vim/htop) must not create spurious blocks
        let alt_stream =
            "\x1b[?1049h\x1b]133;E;inside-tui\x07\x1b]133;C\x07hi\x1b]133;D;0\x07\x1b[?1049l";
        tracker.feed_at(&mut emu, alt_stream.as_bytes(), t0);
        assert_eq!(tracker.blocks().len(), 1);
    }

    #[test]
    fn pager_on_alt_screen_stays_out_of_the_block_and_blocks_resume_after_exit() {
        let mut emu = TerminalEmulator::new(60, 6, 100);
        let mut tracker = BlockTracker::new();
        let t0 = DateTime::from_timestamp(1_700_000_000, 0).unwrap();

        // `git log` starts and hands the screen to `less` (alt-screen), split across PTY reads.
        tracker.feed_at(
            &mut emu,
            b"\x1b]133;A\x07$ \x1b]133;B\x07git log\r\n\x1b]133;C\x07\x1b[?1049h",
            t0,
        );
        assert!(emu.is_alt_screen());
        assert_eq!(tracker.blocks().len(), 1);
        assert_eq!(tracker.blocks()[0].status, BlockStatus::Running);

        tracker.feed_at(
            &mut emu,
            b"\x1b[H\x1b[2Jcommit abc123\r\nAuthor: Orbit\r\n...skipping 1 line\r\n:",
            t0,
        );
        // Stray prompt markers while the pager owns the screen are ignored.
        tracker.feed_at(&mut emu, b"\x1b]133;A\x07\x1b]133;D;0\x07", t0);
        assert_eq!(tracker.blocks().len(), 1);
        assert_eq!(tracker.blocks()[0].status, BlockStatus::Running);

        // Quit the pager: back to the primary screen, command finishes, next prompt opens.
        tracker.feed_at(
            &mut emu,
            b"\x1b[?1049l\x1b]133;D;0\x07\x1b]133;A\x07$ \x1b]133;B\x07",
            t0 + Duration::milliseconds(800),
        );
        assert!(!emu.is_alt_screen());
        let block = &tracker.blocks()[0];
        assert_ne!(block.status, BlockStatus::Running);
        let output = tracker.extract_block_output(&emu, block);
        assert!(
            !output.contains("skipping") && !output.contains("commit abc123"),
            "pager screen leaked into the block: {output:?}"
        );

        // Input right after the pager lands in a fresh block with its own output.
        tracker.feed_at(
            &mut emu,
            b"echo ok\r\n\x1b]133;C\x07ok\r\n\x1b]133;D;0\x07",
            t0 + Duration::seconds(1),
        );
        assert_eq!(tracker.blocks().len(), 2);
        assert_eq!(tracker.blocks()[1].command, "echo ok");
        assert_eq!(
            tracker.extract_block_output(&emu, &tracker.blocks()[1]),
            "ok"
        );
    }

    #[test]
    fn restores_persisted_blocks_detached_from_grid_and_preserves_output_navigation() {
        let emu = TerminalEmulator::new(60, 8, 100);
        let mut tracker = BlockTracker::new();
        let t0 = DateTime::from_timestamp(1_700_000_000, 0).unwrap();

        let mut b1 = CommandBlock::new_at("git status", t0);
        b1.output = "On branch main\nnothing to commit".to_string();
        b1.output_start_line = Some(4);
        b1.finish_at(Some(0), t0 + Duration::milliseconds(120));

        let mut b2 = CommandBlock::new_at("cargo check", t0 + Duration::seconds(2));
        b2.output = "Finished dev profile".to_string();
        b2.finish_at(Some(0), t0 + Duration::seconds(5));

        tracker.restore_blocks(vec![b1, b2]);
        assert_eq!(tracker.blocks().len(), 2);
        assert_eq!(tracker.selected_index(), Some(1));
        assert_eq!(tracker.blocks()[0].output_start_line, None);
        assert_eq!(
            tracker.extract_block_output(&emu, &tracker.blocks()[0]),
            "On branch main\nnothing to commit"
        );
        assert_eq!(tracker.select_prev().unwrap().command, "git status");
        assert_eq!(tracker.select_next().unwrap().command, "cargo check");
    }

    #[test]
    fn one_second_command_never_reports_zero_ms() {
        let mut emu = TerminalEmulator::new(60, 8, 200);
        let mut tracker = BlockTracker::new();
        let t0 = DateTime::from_timestamp(1_700_000_000, 0).unwrap();

        tracker.feed_at(
            &mut emu,
            concat!(
                "\x1b]133;A\x07$ \x1b]133;B\x07sleep 1\r\n",
                "\x1b]133;E;sleep 1\x07\x1b]133;C\x07",
            )
            .as_bytes(),
            t0,
        );
        // D arrives 1.2s later, immediately followed by the next prompt (A) in the same chunk.
        let t1 = t0 + Duration::milliseconds(1_200);
        tracker.feed_at(&mut emu, b"\x1b]133;D;0\x07\x1b]133;A\x07$ ", t1);

        let block = &tracker.blocks()[0];
        assert_eq!(block.finished_at, Some(t1));
        assert_eq!(block.format_duration(t1 + Duration::seconds(30)), "1.2s");
    }
    /// The UI drains several PTY reads in one batch; each read must be fed with the time it
    /// was read, so a fast command's C and D markers do not collapse to a single instant.
    #[test]
    fn fast_command_in_one_drained_batch_keeps_per_chunk_duration() {
        let mut emu = TerminalEmulator::new(60, 8, 200);
        let mut tracker = BlockTracker::new();
        let t0 = DateTime::from_timestamp(1_700_000_000, 0).unwrap();

        // Reads as stamped by the PTY reader thread: C at t0, output + D + next prompt 7ms later.
        let chunks = [
            (
                t0,
                "\x1b]133;A\x07$ \x1b]133;B\x07ls\r\n\x1b]133;E;ls\x07\x1b]133;C\x07",
            ),
            (
                t0 + Duration::milliseconds(7),
                "a.txt\r\n\x1b]133;D;0\x07\x1b]133;A\x07$ ",
            ),
        ];
        for (at, bytes) in chunks {
            tracker.feed_at(&mut emu, bytes.as_bytes(), at);
        }

        let block = &tracker.blocks()[0];
        assert_eq!(block.started_at, t0);
        assert_eq!(block.finished_at, Some(t0 + Duration::milliseconds(7)));
        assert_eq!(block.format_duration(t0 + Duration::hours(1)), "7ms");
    }

    /// Markers that genuinely share one read share one instant: the duration is the real
    /// measured value (0ms), never rewritten to a fake minimum.
    #[test]
    fn markers_in_same_chunk_share_instant_without_fake_minimum() {
        let mut emu = TerminalEmulator::new(60, 8, 200);
        let mut tracker = BlockTracker::new();
        let t0 = DateTime::from_timestamp(1_700_000_000, 0).unwrap();
        tracker.feed_at(
            &mut emu,
            "\x1b]133;A\x07$ \x1b]133;B\x07:\r\n\x1b]133;E;:\x07\x1b]133;C\x07\x1b]133;D;0\x07\x1b]133;A\x07$ "
                .as_bytes(),
            t0,
        );
        let block = &tracker.blocks()[0];
        assert_eq!(block.format_duration(t0 + Duration::hours(1)), "0ms");

        tracker.clear();
        tracker.feed_at(
            &mut emu,
            "\x1b]133;A\x07$ \x1b]133;B\x07:\r\n\x1b]133;E;:\x07\x1b]133;C\x07\x1b]133;D;0;dur_us=450\x07\x1b]133;A\x07$ "
                .as_bytes(),
            t0,
        );
        let measured = &tracker.blocks()[0];
        assert_eq!(measured.duration_us, Some(450));
        assert_eq!(measured.format_duration(t0 + Duration::hours(1)), "<1ms");
    }
}
