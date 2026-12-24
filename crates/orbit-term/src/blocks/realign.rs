//! Finds the blocks again after someone else redraws the screen.
//!
//! On Windows the console (ConPTY) keeps its own copy of the screen and, when the size changes,
//! writes all of it again. It does not repeat the OSC 133 marks, and its rows are not always where
//! Orbit's were: a block would point at the text of another one. For a moment after a resize, each
//! read looks for the line of every command on the screen and moves the block there. A block whose
//! command cannot be found lets go of the grid; its output is already saved.

use super::*;

/// How long after a resize the console may still be redrawing.
const REDRAW: chrono::Duration = chrono::Duration::seconds(3);

/// How to recognize the prompt of a block on the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Sign {
    /// Its last line: the end of the prompt and, once it ran, the command.
    text: String,
    /// Lines of the prompt above that one.
    above: usize,
    /// The prompt began after an output without a final line break, in the same line.
    shared: bool,
}

#[derive(Debug, Default)]
pub(super) struct Realign {
    enabled: bool,
    until: Option<DateTime<Utc>>,
    signs: HashMap<BlockId, Sign>,
    /// The prompt on the screen, before its command runs.
    prompt: Option<Sign>,
    /// Column where it began: not zero after an output without a final line break.
    prompt_col: usize,
    /// Blocks that lost their place in this redraw and may still show up.
    adrift: HashSet<BlockId>,
}

/// A line of text, over one or more rows of the grid.
struct Line {
    start: i64,
    end: i64,
    text: String,
}

/// Where a prompt was found.
struct Place {
    /// Index of its first line.
    line: usize,
    prompt: GridPos,
    command: i64,
    output: i64,
}

/// The lines from row `from` to the one that holds row `last`.
fn lines(emulator: &TerminalEmulator, from: i64, last: i64) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    let mut open = false;
    let mut row = from;
    while row <= last || open {
        let Some((text, wrapped)) = emulator.row_text(row) else {
            break;
        };
        match out.last_mut().filter(|_| open) {
            Some(line) => {
                line.text.push_str(&text);
                line.end = row + 1;
            }
            None => out.push(Line {
                start: row,
                end: row + 1,
                text,
            }),
        }
        open = wrapped;
        row += 1;
    }
    out
}

impl Sign {
    /// The prompt that starts at `prompt` and ends in the line of row `last`.
    fn read(
        emulator: &TerminalEmulator,
        prompt: GridPos,
        last: i64,
        command: Option<&str>,
    ) -> Option<Self> {
        let lines = lines(emulator, prompt.0, last);
        let line = lines.last()?;
        let mut text = line.text.trim_end();
        if let Some(command) = command.and_then(|c| c.lines().last()).map(str::trim) {
            // What comes after the command (a prompt on the right) changes place with the width.
            let at = text.rfind(command)?;
            text = &text[..at + command.len()];
        }
        let shared = prompt.1 > 0 && lines.len() == 1;
        if shared {
            text = &text[text.char_indices().nth(prompt.1)?.0..];
        }
        (!text.trim().is_empty()).then(|| Self {
            text: text.to_string(),
            above: lines.len() - 1,
            shared,
        })
    }

    /// The last place among `lines` where this prompt is.
    fn find(&self, lines: &[Line], cols: i64) -> Option<Place> {
        lines.iter().enumerate().rev().find_map(|(i, line)| {
            let at = match self.shared {
                true => line.text.rfind(&self.text)?,
                false => line.text.starts_with(&self.text).then_some(0)?,
            };
            let first = i.saturating_sub(self.above);
            let col = line.text[..at].chars().count() as i64;
            let prompt = (lines[first].start + col / cols, (col % cols) as usize);
            Some(Place {
                line: first,
                prompt,
                command: line.start.max(prompt.0),
                output: line.end,
            })
        })
    }
}

impl BlockTracker {
    /// Says that whoever is on the other side redraws the whole screen after a resize.
    pub fn set_redraws_on_resize(&mut self, redraws: bool) {
        self.realign.enabled = redraws;
    }

    pub(super) fn note_prompt_start(&mut self, emulator: &TerminalEmulator) {
        self.realign.prompt = None;
        self.realign.prompt_col = emulator.cursor_column();
        self.realign.until = None;
        self.realign.adrift.clear();
    }

    /// The prompt is complete on the screen: `OSC 133;B`.
    pub(super) fn note_prompt(&mut self, emulator: &TerminalEmulator) {
        if self.realign.enabled {
            let cursor = emulator.cursor_abs_line();
            let start = self.pending_prompt_start_line.unwrap_or(cursor);
            self.realign.prompt =
                Sign::read(emulator, (start, self.realign.prompt_col), cursor, None);
        }
    }

    /// The command of the newest block is complete on the screen: `OSC 133;C`.
    pub(super) fn note_command(&mut self, emulator: &TerminalEmulator) {
        let Some(block) = self.blocks.last().filter(|_| self.realign.enabled) else {
            return;
        };
        let (row, col) = (emulator.cursor_abs_line(), emulator.cursor_column());
        let last = if col > 0 { row } else { row - 1 };
        let sign = block.prompt_start_line.and_then(|start| {
            let start = (start, self.realign.prompt_col);
            Sign::read(emulator, start, last, Some(&block.command))
        });
        let id = block.id;
        let blocks = &self.blocks;
        self.realign
            .signs
            .retain(|id, _| blocks.iter().any(|b| b.id == *id));
        if let Some(sign) = sign {
            self.realign.signs.insert(id, sign);
        }
    }

    pub(super) fn note_resize(&mut self, now: DateTime<Utc>) {
        if self.realign.enabled {
            self.realign.until = Some(now + REDRAW);
        }
    }

    /// After a read: moves the blocks to where their commands are now. Returns whether any moved.
    pub(super) fn realign(&mut self, emulator: &TerminalEmulator, now: DateTime<Utc>) -> bool {
        if self.realign.until.is_none_or(|until| now > until) || emulator.is_alt_screen() {
            return false;
        }
        let top = emulator.history_size() as i64;
        let cols = i64::from(emulator.size().cols.max(1));
        let lines = lines(emulator, top, emulator.cursor_abs_line());
        let mut changed = false;

        // Down here is the running command or the prompt; without it, the redraw is halfway.
        let (mut upper, mut next, mut end, older) = match self.active_block_idx {
            Some(idx) => {
                let Some(block) = self.blocks.get_mut(idx) else {
                    return false;
                };
                let sign = self.realign.signs.get(&block.id);
                let Some(place) = sign.and_then(|sign| sign.find(&lines, cols)) else {
                    return false;
                };
                changed |= move_to(block, &place);
                (place.line, place.prompt, place.end_before(&lines), idx)
            }
            None => {
                let sign = self.realign.prompt.as_ref();
                let place = sign
                    .and_then(|sign| sign.find(&lines, cols))
                    .filter(|place| lines.last().is_some_and(|line| line.end == place.output));
                let (Some(place), Some(command)) = (place, self.pending_command_start.as_mut())
                else {
                    return false;
                };
                changed |= self.pending_prompt_start_line != Some(place.prompt.0);
                self.pending_prompt_start_line = Some(place.prompt.0);
                command.0 = place.command;
                let older = self.blocks.len();
                (place.line, place.prompt, place.end_before(&lines), older)
            }
        };

        let mut gap = false;
        for block in self.blocks[..older].iter_mut().rev() {
            let id = block.id;
            let start = block.prompt_start_line;
            if start.is_none() && !self.realign.adrift.contains(&id) {
                break;
            }
            let sign = self.realign.signs.get(&id).filter(|_| !gap);
            if let Some(place) = sign.and_then(|sign| sign.find(&lines[..upper], cols)) {
                let ends = end.max(place.output);
                if move_to(block, &place) || block.output_end_line != Some(ends) {
                    block.output_end_line = Some(ends);
                    changed = true;
                    // The rows between may be missing or repeated; what it printed is saved.
                    self.overwritten.insert(id);
                }
                self.open_ends.remove(&id);
                if next.1 > 0 {
                    self.open_ends.insert(id, next.1);
                }
                self.realign.adrift.remove(&id);
                (upper, next, end) = (place.line, place.prompt, place.end_before(&lines));
                continue;
            }
            let ended = block.output_end_line.unwrap_or(top);
            if start.is_some_and(|start| start < top) && (!gap || ended <= top) {
                // It starts above the screen, where nothing was redrawn.
                if ended > top {
                    let ends = end.max(block.output_start_line.unwrap_or(top));
                    changed |= ended != ends;
                    block.output_end_line = Some(ends);
                    self.overwritten.insert(id);
                }
                break;
            }
            gap = true;
            if start.is_some() {
                detach(block);
                changed = true;
            }
            self.realign.adrift.insert(id);
        }
        changed
    }
}

impl Place {
    /// Row where the output of the block before this one ends.
    fn end_before(&self, lines: &[Line]) -> i64 {
        match self.prompt.1 {
            0 => self.prompt.0,
            _ => lines[self.line].end,
        }
    }
}

fn move_to(block: &mut CommandBlock, place: &Place) -> bool {
    let before = (block.prompt_start_line, block.output_start_line);
    // Before the command runs, its output may start in the rest of the command's own line.
    let output = match block.output_start_col {
        0 => place.output,
        _ => place.output - 1,
    };
    block.prompt_start_line = Some(place.prompt.0);
    block.command_start_line = Some(place.command);
    block.output_start_line = Some(output);
    before != (block.prompt_start_line, block.output_start_line)
}

#[cfg(test)]
mod tests {
    use super::*;

    const COLS: u16 = 60;

    fn at(secs: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_700_000_000 + secs, 0).unwrap()
    }

    fn run(command: &str, output: &str) -> String {
        format!("\x1b]133;A\x07PS C:\\l> \x1b]133;B\x07{command}\x1b]133;C\x07\r\n{output}\x1b]133;D;0\x07")
    }

    /// Three commands and the prompt, on a screen where all of it fits.
    fn terminal(rows: u16, commands: &[(&str, &str)]) -> (TerminalEmulator, BlockTracker) {
        let mut emulator = TerminalEmulator::new(COLS, rows, 500);
        let mut tracker = BlockTracker::new();
        tracker.set_redraws_on_resize(true);
        for (command, output) in commands {
            tracker.feed_at(&mut emulator, run(command, output).as_bytes(), at(0));
        }
        let prompt = b"\x1b]133;A\x07PS C:\\l> \x1b]133;B\x07";
        tracker.feed_at(&mut emulator, prompt, at(0));
        (emulator, tracker)
    }

    /// What ConPTY writes: every row of its screen, and the cursor at the end of the last text.
    fn redraw(rows: &[&str]) -> String {
        let last = rows.iter().rposition(|r| !r.is_empty()).unwrap();
        let text: Vec<String> = rows.iter().map(|r| format!("{r}\x1b[K")).collect();
        let col = rows[last].chars().count() + 1;
        format!(
            "\x1b[?25l\x1b[H{}\x1b[J\x1b[{};{col}H\x1b[?25h",
            text.join("\r\n"),
            last + 1
        )
    }

    /// The first row and the rows of the output of each block that is on the grid.
    fn seen(emulator: &TerminalEmulator, tracker: &BlockTracker) -> Vec<(String, Vec<String>)> {
        let rows = emulator.searchable_rows();
        let row = |line: i64| rows[line as usize].1.clone();
        tracker
            .blocks()
            .iter()
            .filter_map(|b| {
                let output = b.output_start_line?..b.output_end_line?;
                Some((row(b.prompt_start_line?), output.map(row).collect()))
            })
            .collect()
    }

    fn block(command: &str, output: &[&str]) -> (String, Vec<String>) {
        let output = output.iter().map(|l| l.to_string()).collect();
        (format!("PS C:\\l> {command}"), output)
    }

    #[test]
    fn blocks_go_where_the_console_puts_their_text() {
        let commands = [
            ("dir", "a\r\nb\r\n"),
            ("cargo test", "ok\r\n"),
            ("dir", "a\r\nb\r\n"),
        ];
        let (mut emu, mut tracker) = terminal(6, &commands);
        // Orbit brings lines back from the history; the console leaves the rows empty.
        tracker.resize_at(&mut emu, COLS, 9, &[], at(1)).unwrap();
        let rows = [
            "b",
            "PS C:\\l> cargo test",
            "ok",
            "PS C:\\l> dir",
            "a",
            "b",
            "PS C:\\l>",
        ];
        tracker.feed_at(&mut emu, redraw(&rows).as_bytes(), at(1));
        assert_eq!(
            // The first `dir` is gone from the screen, and lets go of the grid.
            seen(&emu, &tracker),
            [block("cargo test", &["ok"]), block("dir", &["a", "b"])]
        );
        assert_eq!(
            tracker.prompt_input_start().unwrap().0,
            emu.cursor_abs_line()
        );
        assert!(tracker.blocks().iter().all(|b| {
            tracker.extract_block_output(&emu, b) == b.output && !b.output.is_empty()
        }));

        // Another command lands in the right place, and an old redraw moves nothing.
        tracker.feed_at(
            &mut emu,
            b" ver\x1b]133;C\x07\r\n11\r\n\x1b]133;D;0\x07",
            at(9),
        );
        assert_eq!(seen(&emu, &tracker).last(), Some(&block("ver", &["11"])));
    }

    #[test]
    fn a_redraw_that_arrives_in_pieces_ends_right() {
        let commands = [("one", "1\r\n"), ("two", "2\r\n"), ("three", "3\r\n")];
        let (mut emu, mut tracker) = terminal(7, &commands);
        tracker.resize_at(&mut emu, COLS, 12, &[], at(1)).unwrap();
        let rows = [
            "",
            "PS C:\\l> one",
            "1",
            "PS C:\\l> two",
            "2",
            "PS C:\\l> three",
            "3",
            "PS C:\\l>",
        ];
        for byte in redraw(&rows).as_bytes() {
            tracker.feed_at(&mut emu, &[*byte], at(1));
        }
        assert_eq!(
            seen(&emu, &tracker),
            [
                block("one", &["1"]),
                block("two", &["2"]),
                block("three", &["3"])
            ]
        );
    }

    #[test]
    fn a_block_that_is_no_longer_there_lets_go_of_the_grid() {
        let commands = [("one", "1\r\n"), ("two", "2\r\n"), ("three", "3\r\n")];
        let (mut emu, mut tracker) = terminal(20, &commands);
        tracker.resize_at(&mut emu, COLS, 18, &[], at(1)).unwrap();
        let rows = [
            "PS C:\\l> one",
            "1",
            "something else",
            "2",
            "PS C:\\l> three",
            "3",
            "PS C:\\l>",
        ];
        tracker.feed_at(&mut emu, redraw(&rows).as_bytes(), at(1));
        // Without "two", nobody knows where "one" ends either.
        assert_eq!(seen(&emu, &tracker), [block("three", &["3"])]);
        assert_eq!(tracker.blocks()[1].output, "2");
    }

    #[test]
    fn a_block_that_starts_above_the_screen_ends_at_the_next_one() {
        let long: String = (0..12).map(|i| format!("line {i}\r\n")).collect();
        let (mut emu, mut tracker) = terminal(8, &[("long", &long), ("two", "2\r\n")]);
        tracker.resize_at(&mut emu, COLS, 7, &[], at(1)).unwrap();
        let rows = [
            "line 9",
            "line 10",
            "line 11",
            "PS C:\\l> two",
            "2",
            "PS C:\\l>",
        ];
        tracker.feed_at(&mut emu, redraw(&rows).as_bytes(), at(1));
        let seen = seen(&emu, &tracker);
        assert_eq!(seen[0].0, "PS C:\\l> long");
        assert_eq!(seen[0].1.last().unwrap(), "line 11");
        assert_eq!(seen[1], block("two", &["2"]));
        let long = &tracker.blocks()[0];
        assert_eq!(tracker.extract_block_output(&emu, long), long.output);
    }

    #[test]
    fn a_prompt_after_an_output_without_a_final_line_break_is_found_too() {
        let (mut emu, mut tracker) = terminal(10, &[("curl", "[1]"), ("two", "2\r\n")]);
        let curl = tracker.blocks()[0].id;
        assert_eq!(tracker.open_end(curl), Some(3));
        tracker.resize_at(&mut emu, COLS, 12, &[], at(1)).unwrap();
        let rows = [
            "",
            "",
            "PS C:\\l> curl",
            "[1]PS C:\\l> two",
            "2",
            "PS C:\\l>",
        ];
        tracker.feed_at(&mut emu, redraw(&rows).as_bytes(), at(1));
        assert_eq!(tracker.open_end(curl), Some(3));
        assert_eq!(
            seen(&emu, &tracker)[0],
            block("curl", &["[1]PS C:\\l> two"])
        );
        assert_eq!(seen(&emu, &tracker)[1].1, ["2"]);

        // At the prompt, right after it.
        let (mut emu, mut tracker) = terminal(10, &[("curl", "[1]")]);
        tracker.resize_at(&mut emu, COLS, 12, &[], at(1)).unwrap();
        let rows = ["", "PS C:\\l> curl", "[1]PS C:\\l>"];
        tracker.feed_at(&mut emu, redraw(&rows).as_bytes(), at(1));
        let block = &tracker.blocks()[0];
        assert_eq!(block.prompt_start_line, Some(1));
        assert_eq!(tracker.open_end(block.id), Some(3));
        assert_eq!(tracker.extract_block_output(&emu, block), "[1]");
    }

    #[test]
    fn a_running_command_and_its_neighbours_follow_the_redraw() {
        let mut emu = TerminalEmulator::new(COLS, 10, 500);
        let mut tracker = BlockTracker::new();
        tracker.set_redraws_on_resize(true);
        tracker.feed_at(&mut emu, run("one", "1\r\n").as_bytes(), at(0));
        let start = b"\x1b]133;A\x07PS C:\\l> \x1b]133;B\x07build\x1b]133;C\x07\r\na\r\n";
        tracker.feed_at(&mut emu, start, at(0));
        tracker.resize_at(&mut emu, COLS, 14, &[], at(1)).unwrap();
        let rows = ["", "", "PS C:\\l> one", "1", "PS C:\\l> build", "a"];
        tracker.feed_at(&mut emu, redraw(&rows).as_bytes(), at(1));
        tracker.feed_at(&mut emu, b"\r\nb\r\n\x1b]133;D;0\x07", at(2));
        assert_eq!(
            seen(&emu, &tracker),
            [block("one", &["1"]), block("build", &["a", "b"])]
        );
        assert_eq!(tracker.blocks()[1].output, "a\nb");
    }
}
