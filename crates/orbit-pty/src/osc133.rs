use vte::{Params, Parser, Perform};

/// Parsed terminal output and OSC 133 semantic shell integration markers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Osc133Event {
    /// `OSC 133 ; A` - Start of shell prompt.
    PromptStart,
    /// `OSC 133 ; B` - End of prompt / start of user command input.
    CommandStart,
    /// `OSC 133 ; C` - Command submitted / start of command output.
    CommandExecuted,
    /// `OSC 133 ; D [; exit_code]` - End of command output with optional exit code.
    CommandFinished { exit_code: Option<i32> },
    /// Plain text output stripped of ANSI CSI escape codes.
    Text(String),
}

/// Stateful stream parser that extracts OSC 133 markers and clean text from raw PTY bytes.
pub struct Osc133Parser {
    parser: Parser,
}

impl Default for Osc133Parser {
    fn default() -> Self {
        Self::new()
    }
}

impl Osc133Parser {
    pub fn new() -> Self {
        Self {
            parser: Parser::new(),
        }
    }

    /// Feed a chunk of raw bytes from the PTY and collect parsed events in order.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Osc133Event> {
        let mut collector = EventCollector::default();
        for &byte in bytes {
            self.parser.advance(&mut collector, byte);
        }
        collector.finish()
    }
}

#[derive(Default)]
struct EventCollector {
    events: Vec<Osc133Event>,
    text_buf: String,
}

impl EventCollector {
    fn flush_text(&mut self) {
        if !self.text_buf.is_empty() {
            let chunk = std::mem::take(&mut self.text_buf);
            self.events.push(Osc133Event::Text(chunk));
        }
    }

    fn finish(mut self) -> Vec<Osc133Event> {
        self.flush_text();
        self.events
    }
}

impl Perform for EventCollector {
    fn print(&mut self, c: char) {
        self.text_buf.push(c);
    }

    fn execute(&mut self, byte: u8) {
        match byte {
            b'\n' => self.text_buf.push('\n'),
            b'\t' => self.text_buf.push('\t'),
            0x08 => {
                self.text_buf.pop();
            }
            _ => {}
        }
    }

    fn hook(&mut self, _params: &Params, _intermediates: &[u8], _ignore: bool, _action: char) {}
    fn put(&mut self, _byte: u8) {}
    fn unhook(&mut self) {}

    fn osc_dispatch(&mut self, params: &[&[u8]], _bell_terminated: bool) {
        if params.len() < 2 || params[0] != b"133" {
            return;
        }

        let marker = params[1];
        let event = match marker {
            b"A" => Some(Osc133Event::PromptStart),
            b"B" => Some(Osc133Event::CommandStart),
            b"C" => Some(Osc133Event::CommandExecuted),
            b"D" => {
                let exit_code = params
                    .get(2)
                    .and_then(|raw| std::str::from_utf8(raw).ok())
                    .and_then(|s| s.split(';').next())
                    .and_then(|s| s.trim().parse::<i32>().ok());
                Some(Osc133Event::CommandFinished { exit_code })
            }
            _ => None,
        };

        if let Some(ev) = event {
            self.flush_text();
            self.events.push(ev);
        }
    }

    fn csi_dispatch(
        &mut self,
        _params: &Params,
        _intermediates: &[u8],
        _ignore: bool,
        _action: char,
    ) {
        // ANSI SGR / cursor CSI sequences are intentionally stripped for clean block output.
    }

    fn esc_dispatch(&mut self, _intermediates: &[u8], _ignore: bool, _byte: u8) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_full_osc133_lifecycle_with_bel() {
        let mut parser = Osc133Parser::new();
        let stream = concat!(
            "\x1b]133;A\x07",
            "user@host:~$ ",
            "\x1b]133;B\x07",
            "echo orbit\r\n",
            "\x1b]133;C\x07",
            "orbit\r\n",
            "\x1b]133;D;0\x07",
        );

        let events = parser.feed(stream.as_bytes());
        assert_eq!(
            events,
            vec![
                Osc133Event::PromptStart,
                Osc133Event::Text("user@host:~$ ".to_string()),
                Osc133Event::CommandStart,
                Osc133Event::Text("echo orbit\n".to_string()),
                Osc133Event::CommandExecuted,
                Osc133Event::Text("orbit\n".to_string()),
                Osc133Event::CommandFinished { exit_code: Some(0) },
            ]
        );
    }

    #[test]
    fn parses_osc133_with_st_terminator_and_nonzero_exit() {
        let mut parser = Osc133Parser::new();
        let stream = "\x1b]133;C\x1b\\error: missing file\n\x1b]133;D;127\x1b\\";

        let events = parser.feed(stream.as_bytes());
        assert_eq!(
            events,
            vec![
                Osc133Event::CommandExecuted,
                Osc133Event::Text("error: missing file\n".to_string()),
                Osc133Event::CommandFinished {
                    exit_code: Some(127)
                },
            ]
        );
    }

    #[test]
    fn parses_command_finished_without_exit_code() {
        let mut parser = Osc133Parser::new();
        let events = parser.feed(b"\x1b]133;D\x07");

        assert_eq!(
            events,
            vec![Osc133Event::CommandFinished { exit_code: None }]
        );
    }

    #[test]
    fn strips_ansi_color_codes_and_preserves_text() {
        let mut parser = Osc133Parser::new();
        let events = parser.feed(b"\x1b[32mok\x1b[0m: \x1b[1;34mready\x1b[0m\n");

        assert_eq!(events, vec![Osc133Event::Text("ok: ready\n".to_string())]);
    }

    #[test]
    fn handles_chunked_osc133_bytes() {
        let mut parser = Osc133Parser::new();
        let mut collected = Vec::new();
        for &byte in b"\x1b]133;A\x07hi\x1b]133;D;2\x07" {
            collected.extend(parser.feed(&[byte]));
        }

        assert_eq!(collected.first(), Some(&Osc133Event::PromptStart));
        assert_eq!(
            collected.last(),
            Some(&Osc133Event::CommandFinished { exit_code: Some(2) })
        );
        let text: String = collected
            .iter()
            .filter_map(|e| match e {
                Osc133Event::Text(t) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(text, "hi");
    }
}
