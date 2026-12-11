//! Estado da barra de busca no scrollback de um terminal.

use std::time::{Duration, Instant};

use iced::widget::text_input;
use orbit_term::{search_rows, SearchHit, SearchIndex, SearchOptions, TerminalEmulator};

/// Intervalo minimo entre varreduras automaticas causadas por nova saida do PTY.
const RESCAN_INTERVAL: Duration = Duration::from_millis(300);

/// Barra de busca aberta sobre um terminal: consulta, opcoes, ocorrencias e posicao a restaurar.
pub struct TerminalSearch {
    pub query: String,
    pub options: SearchOptions,
    pub index: SearchIndex,
    pub error: Option<String>,
    pub input_id: text_input::Id,
    /// `display_offset` no momento em que a barra abriu (restaurado ao fechar).
    saved_offset: usize,
    /// Blocos expandidos pela navegacao (recolhidos de novo ao fechar a busca).
    pub auto_expanded: Vec<orbit_core::BlockId>,
    stale: bool,
    last_scan: Option<Instant>,
}

impl TerminalSearch {
    pub fn open(emulator: &TerminalEmulator) -> Self {
        Self {
            query: String::new(),
            options: SearchOptions::default(),
            index: SearchIndex::default(),
            error: None,
            input_id: text_input::Id::unique(),
            saved_offset: emulator.display_offset(),
            auto_expanded: Vec::new(),
            stale: false,
            last_scan: None,
        }
    }

    pub fn saved_offset(&self) -> usize {
        self.saved_offset
    }

    /// Texto do contador ("3/17"); vazio quando nao ha consulta.
    pub fn counter(&self) -> String {
        if self.query.is_empty() {
            String::new()
        } else {
            self.index.counter()
        }
    }

    /// Varre todo o scrollback. Mantem a ocorrencia atual por posicao quando `keep_current`;
    /// do contrario escolhe a mais proxima do topo do viewport.
    pub fn rescan(&mut self, emulator: &TerminalEmulator, keep_current: bool) {
        let previous = self.index.current();
        let rows = emulator.searchable_rows();
        match search_rows(
            rows.iter().map(|(n, s)| (*n, s.as_str())),
            &self.query,
            self.options,
        ) {
            Ok(hits) => {
                self.error = None;
                self.index = SearchIndex::new(hits);
            }
            Err(e) => {
                self.error = Some(e);
                self.index = SearchIndex::default();
            }
        }
        if keep_current {
            self.index.select_near(previous);
        } else {
            let (top, _) = emulator.viewport_abs_line_range();
            self.index.select_from(top);
        }
        self.stale = false;
        self.last_scan = Some(Instant::now());
    }

    /// Nova saida do PTY: remarca como desatualizada e re-varre no maximo a cada 300 ms.
    /// Devolve `true` se o conjunto de ocorrencias foi recalculado.
    pub fn on_output(&mut self, emulator: &TerminalEmulator) -> bool {
        if self.query.is_empty() {
            return false;
        }
        self.stale = true;
        let due = self
            .last_scan
            .is_none_or(|t| t.elapsed() >= RESCAN_INTERVAL);
        if due {
            self.rescan(emulator, true);
        }
        due
    }

    pub fn is_stale(&self) -> bool {
        self.stale
    }

    pub fn step(&mut self, forward: bool) -> Option<SearchHit> {
        if forward {
            self.index.next_hit()
        } else {
            self.index.prev_hit()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn emu_with(lines: usize) -> TerminalEmulator {
        let mut emu = TerminalEmulator::new(40, 5, 10_000);
        for i in 0..lines {
            emu.feed(
                format!("linha {i} {}\r\n", if i % 100 == 0 { "ALVO" } else { "x" }).as_bytes(),
            );
        }
        emu
    }

    #[test]
    fn open_remembers_scroll_offset_and_starts_empty() {
        let mut emu = emu_with(50);
        emu.scroll_display(orbit_term::Scroll::Delta(7));
        let s = TerminalSearch::open(&emu);
        assert_eq!(s.saved_offset(), 7);
        assert_eq!(s.counter(), "");
        assert!(s.index.is_empty() && s.error.is_none());
    }

    #[test]
    fn rescan_counts_and_selects_first_hit_from_viewport_top() {
        let emu = emu_with(1000);
        let mut s = TerminalSearch::open(&emu);
        s.query = "alvo".into();
        s.rescan(&emu, false);
        assert_eq!(s.index.len(), 10);
        // Viewport no fundo: nenhuma ocorrencia abaixo, cai na ultima.
        assert_eq!(s.index.current().unwrap().abs_line, 900);
        assert_eq!(s.counter(), "10/10");
    }

    #[test]
    fn invalid_regex_sets_error_and_clears_hits() {
        let emu = emu_with(10);
        let mut s = TerminalSearch::open(&emu);
        s.options.regex = true;
        s.query = "(".into();
        s.rescan(&emu, false);
        assert!(s.error.is_some());
        assert!(s.index.is_empty());
        s.query = "linha".into();
        s.rescan(&emu, false);
        assert!(s.error.is_none());
        assert_eq!(s.index.len(), 10);
    }

    #[test]
    fn output_marks_stale_and_throttles_rescans() {
        let mut emu = emu_with(20);
        let mut s = TerminalSearch::open(&emu);
        s.query = "linha".into();
        s.rescan(&emu, false);
        emu.feed(b"linha nova\r\n");
        assert!(!s.on_output(&emu), "dentro do intervalo nao re-varre");
        assert!(s.is_stale());
        s.last_scan = Some(Instant::now() - Duration::from_secs(1));
        assert!(s.on_output(&emu));
        assert_eq!(s.index.len(), 21);
        assert!(!s.is_stale());
    }

    #[test]
    fn searches_alt_screen_content_only() {
        let mut emu = emu_with(30);
        emu.feed(b"\x1b[?1049h\x1b[Hconteudo alt");
        let mut s = TerminalSearch::open(&emu);
        s.query = "alt".into();
        s.rescan(&emu, false);
        assert_eq!(s.index.len(), 1);
        s.query = "linha".into();
        s.rescan(&emu, false);
        assert_eq!(s.index.len(), 0);
    }

    #[test]
    fn far_hit_5k_lines_back_is_found_fast() {
        let mut emu = TerminalEmulator::new(120, 30, 10_000);
        emu.feed(b"agulha-unica\r\n");
        for i in 0..5200 {
            emu.feed(
                format!("saida de teste numero {i} com algum texto de preenchimento\r\n")
                    .as_bytes(),
            );
        }
        let mut s = TerminalSearch::open(&emu);
        s.query = "agulha".into();
        let t = Instant::now();
        s.rescan(&emu, false);
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        eprintln!("busca em {} linhas: {ms:.1} ms", emu.history_size());
        assert_eq!(s.index.len(), 1);
        assert_eq!(s.index.current().unwrap().abs_line, 0);
        assert!(ms < 1000.0, "demorou {ms} ms");
    }
}
