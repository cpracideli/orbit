//! Âncoras que sobrevivem ao redimensionamento.
//!
//! Mudar a largura do terminal refaz as quebras de linha: uma linha comprida passa a ocupar mais
//! (ou menos) linhas da grade, e tudo que vem depois muda de número. Quem guarda números de linha
//! absolutos (blocos de comando, imagens) precisa trocá-los junto, ou passa a apontar para o texto
//! de outro comando.
//!
//! Uma posição é traduzida para algo que a quebra não muda: a linha de texto a que ela pertence,
//! contada a partir da linha do cursor, e a célula dentro dela.

use alacritty_terminal::grid::{Dimensions, Grid};
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::{Cell, Flags};

/// Posição na grade: linha absoluta (`histórico + linha`) e coluna.
pub type GridPos = (i64, usize);

/// Posição que não depende da largura.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TextPos {
    /// Linhas de texto até a do cursor (positivo: acima dela).
    above_cursor: i64,
    /// Células de texto antes da posição, dentro da linha de texto.
    cell: usize,
}

/// As linhas de texto de uma grade: onde cada uma começa.
struct TextLines<'a> {
    grid: &'a Grid<Cell>,
    starts: Vec<i64>,
    total: i64,
}

impl<'a> TextLines<'a> {
    fn read(grid: &'a Grid<Cell>) -> Self {
        let total = grid.history_size() as i64 + grid.screen_lines() as i64;
        let mut starts = Vec::with_capacity(total as usize);
        let mut continues = false;
        for abs in 0..total {
            if !continues {
                starts.push(abs);
            }
            continues = last_cell(grid, abs).contains(Flags::WRAPLINE);
        }
        Self {
            grid,
            starts,
            total,
        }
    }

    /// Índice da linha de texto que contém `abs`; depois do fim, continua contando.
    fn index_of(&self, abs: i64) -> i64 {
        if abs >= self.total {
            return self.starts.len() as i64 + (abs - self.total);
        }
        self.starts.partition_point(|start| *start <= abs) as i64 - 1
    }

    fn cursor(&self) -> i64 {
        let line = i64::from(self.grid.cursor.point.line.0);
        self.index_of(self.grid.history_size() as i64 + line)
    }

    /// Células de texto da linha da grade `abs`: o espaço que só empurra um caractere largo para
    /// a linha seguinte não é texto.
    fn cells_in(&self, abs: i64) -> usize {
        let spacer = last_cell(self.grid, abs).contains(Flags::LEADING_WIDE_CHAR_SPACER);
        self.grid.columns() - usize::from(spacer)
    }

    fn to_text(&self, (abs, col): GridPos) -> Option<TextPos> {
        if abs < 0 {
            return None;
        }
        let index = self.index_of(abs);
        let start = self.starts.get(index as usize).copied().unwrap_or(abs);
        let before: usize = (start..abs).map(|line| self.cells_in(line)).sum();
        Some(TextPos {
            above_cursor: self.cursor() - index,
            cell: before + col,
        })
    }

    fn to_grid(&self, pos: TextPos) -> Option<GridPos> {
        let index = self.cursor() - pos.above_cursor;
        if index < 0 {
            // Saiu do histórico: com menos colunas, o mesmo texto pode passar do limite.
            return None;
        }
        let Some(mut line) = self.starts.get(index as usize).copied() else {
            return Some((self.total + index - self.starts.len() as i64, pos.cell));
        };
        let end = self
            .starts
            .get(index as usize + 1)
            .copied()
            .unwrap_or(self.total);
        let mut cell = pos.cell;
        while line + 1 < end && cell >= self.cells_in(line) {
            cell -= self.cells_in(line);
            line += 1;
        }
        Some((line, cell.min(self.grid.columns() - 1)))
    }
}

fn last_cell(grid: &Grid<Cell>, abs: i64) -> Flags {
    let line = Line((abs - grid.history_size() as i64) as i32);
    grid[Point::new(line, Column(grid.columns() - 1))].flags
}

/// Posições de antes do redimensionamento, prontas para virar as de depois.
pub(crate) struct Anchors(Vec<Option<TextPos>>);

impl Anchors {
    pub(crate) fn take(grid: &Grid<Cell>, points: &[GridPos]) -> Self {
        let lines = TextLines::read(grid);
        Self(points.iter().map(|p| lines.to_text(*p)).collect())
    }

    /// Uma posição por ponto recebido, na mesma ordem; `None` quando o texto saiu do histórico.
    pub(crate) fn place(&self, grid: &Grid<Cell>) -> Vec<Option<GridPos>> {
        let lines = TextLines::read(grid);
        self.0.iter().map(|p| lines.to_grid((*p)?)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emulator::TerminalEmulator;

    /// Alimenta um emulador e redimensiona levando `points`; devolve as posições novas e o
    /// emulador já no tamanho novo, para conferir tamanho e texto.
    fn resized(
        cols: u16,
        rows: u16,
        feed: &str,
        points: &[GridPos],
        new_cols: u16,
    ) -> (Vec<Option<GridPos>>, TerminalEmulator) {
        let mut emu = TerminalEmulator::new(cols, rows, 100);
        emu.feed(feed.as_bytes());
        let placed = emu
            .resize_keeping(new_cols, rows, points)
            .expect("tamanho mudou");
        (placed, emu)
    }

    #[test]
    fn long_line_anchors_follow_the_text_when_widening_and_narrowing() {
        // 30 caracteres: 3 linhas de grade a 10 colunas, prompt na linha 3.
        let feed = "0123456789ABCDEFGHIJ0123456789\r\n$ ";
        let points = [(0, 0), (1, 5), (2, 9), (3, 0), (3, 2)];

        let (placed, emu) = resized(10, 10, feed, &points, 20);
        assert_eq!(
            placed,
            vec![
                Some((0, 0)),
                Some((0, 15)),
                Some((1, 9)),
                Some((2, 0)),
                Some((2, 2))
            ]
        );
        assert_eq!(
            emu.scrollback_text(),
            "0123456789ABCDEFGHIJ\n0123456789\n$\n"
        );

        // Estreitar de volta a partir das posições novas devolve as originais.
        let mut emu = emu;
        let back: Vec<GridPos> = placed.iter().map(|p| p.expect("não saiu")).collect();
        assert_eq!(
            emu.resize_keeping(10, 10, &back).expect("tamanho mudou"),
            points.iter().copied().map(Some).collect::<Vec<_>>()
        );

        let (placed, _) = resized(10, 10, feed, &points, 5);
        assert_eq!(
            placed,
            vec![
                Some((0, 0)),
                Some((3, 0)),
                Some((5, 4)),
                Some((6, 0)),
                Some((6, 2))
            ]
        );
    }

    #[test]
    fn long_line_that_fills_the_last_column_exactly() {
        // 20 caracteres a 10 colunas enchem duas linhas sem sobrar célula para a quebra.
        let feed = "0123456789ABCDEFGHIJ\r\n$ ";
        let points = [(0, 0), (1, 9), (2, 0)];

        let (placed, _) = resized(10, 6, feed, &points, 20);
        assert_eq!(placed, vec![Some((0, 0)), Some((0, 19)), Some((1, 0))]);

        let (placed, _) = resized(10, 6, feed, &points, 7);
        assert_eq!(placed, vec![Some((0, 0)), Some((2, 5)), Some((3, 0))]);
    }

    #[test]
    fn long_line_without_trailing_newline_keeps_the_cursor_line() {
        // Sem quebra no fim, o cursor está na mesma linha de texto da saída.
        let feed = "0123456789ABCDEFGHIJ01234";
        let points = [(0, 0), (1, 5), (2, 4)];

        let (placed, _) = resized(10, 6, feed, &points, 30);
        assert_eq!(placed, vec![Some((0, 0)), Some((0, 15)), Some((0, 24))]);

        let (placed, _) = resized(10, 6, feed, &points, 5);
        assert_eq!(placed, vec![Some((0, 0)), Some((3, 0)), Some((4, 4))]);
    }

    #[test]
    fn long_line_anchor_in_scrollback_history() {
        // A linha comprida já saiu da tela (histórico de 2) quando a largura muda.
        let feed = "0123456789ABCDEFGHIJ\r\nlinha2\r\nlinha3\r\nlinha4\r\n$ ";
        let (placed, emu) = resized(10, 4, feed, &[(0, 0), (1, 0), (2, 0)], 20);
        assert_eq!(placed, vec![Some((0, 0)), Some((0, 10)), Some((1, 0))]);
        assert_eq!(
            emu.scrollback_text(),
            "0123456789ABCDEFGHIJ\nlinha2\nlinha3\nlinha4\n$\n"
        );
    }

    #[test]
    fn anchor_is_lost_when_narrowing_pushes_it_out_of_history() {
        // Histórico de 4 mais 4 linhas de tela: a 5 colunas as cinco linhas de 10
        // caracteres viram dez linhas de grade e a primeira sai do histórico.
        let mut emu = TerminalEmulator::new(10, 4, 4);
        emu.feed(b"0123456789\r\nABCDEFGHIJ\r\nKLMNOPQRST\r\nUVWXYZabcd\r\nefghijklmn\r\n$ ");
        let placed = emu
            .resize_keeping(5, 4, &[(0, 0), (5, 0)])
            .expect("tamanho mudou");
        assert_eq!(placed, vec![None, Some((7, 0))]);
    }

    #[test]
    fn cjk_wide_char_pushed_to_the_next_line_by_a_spacer() {
        // A 5 colunas o caractere largo não cabe na última célula: ela vira espaçador
        // (LEADING_WIDE_CHAR_SPACER) e o caractere abre a linha seguinte.
        let feed = "abcd\u{65e5}e\r\n$ ";
        let points = [(0, 0), (0, 3), (0, 4), (1, 0), (1, 2), (2, 0)];

        let (placed, emu) = resized(5, 6, feed, &points, 10);
        // O espaçador não é texto: a âncora dele cai no caractere largo que ele empurrou.
        assert_eq!(
            placed,
            vec![
                Some((0, 0)),
                Some((0, 3)),
                Some((0, 4)),
                Some((0, 4)),
                Some((0, 6)),
                Some((1, 0))
            ]
        );
        assert_eq!(emu.scrollback_text(), "abcd\u{65e5} e\n$\n");

        // E o caminho inverso recria o espaçador sem perder as âncoras.
        let (placed, _) = resized(10, 6, feed, &[(0, 4), (0, 6), (1, 0)], 5);
        assert_eq!(placed, vec![Some((1, 0)), Some((1, 2)), Some((2, 0))]);
    }

    #[test]
    fn cjk_only_line_narrows_to_three_and_two_columns() {
        let feed = "\u{65e5}\u{672c}\u{8a9e}x\r\n$ ";
        let points = [(0, 0), (0, 2), (1, 0), (1, 2), (2, 0)];

        // A 3 colunas sobra uma célula por linha; nenhum caractere largo é cortado.
        let (placed, _) = resized(4, 6, feed, &points, 3);
        assert_eq!(
            placed,
            vec![
                Some((0, 0)),
                Some((1, 0)),
                Some((2, 0)),
                Some((2, 2)),
                Some((3, 0))
            ]
        );

        // A 2 colunas cada caractere largo ocupa a linha inteira e o `x` desce sozinho.
        let (placed, _) = resized(4, 6, feed, &points, 2);
        assert_eq!(
            placed,
            vec![
                Some((0, 0)),
                Some((1, 0)),
                Some((2, 0)),
                Some((3, 0)),
                Some((4, 0))
            ]
        );
    }

    #[test]
    fn emoji_wide_char_pushed_to_the_next_line_by_a_spacer() {
        // Emoji simples ocupa duas células, como um caractere CJK.
        let feed = "abcd\u{1f600}e\r\n$ ";
        let points = [(0, 4), (1, 0), (1, 2), (2, 0)];

        let (placed, _) = resized(5, 6, feed, &points, 10);
        assert_eq!(
            placed,
            vec![Some((0, 4)), Some((0, 4)), Some((0, 6)), Some((1, 0))]
        );

        let (placed, _) = resized(10, 6, feed, &[(0, 4), (0, 6), (1, 0)], 5);
        assert_eq!(placed, vec![Some((1, 0)), Some((1, 2)), Some((2, 0))]);
    }

    #[test]
    fn emoji_zwj_sequence_anchors_follow_each_wide_char() {
        // Sequência com ZWJ: cada emoji ocupa duas células e o ZWJ nenhuma, então
        // `b` está na célula 7 mesmo sendo o quinto caractere visível.
        let feed = "a\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}b\r\n$ ";
        let points = [(0, 0), (0, 1), (0, 3), (0, 5), (0, 7), (1, 0)];

        let (placed, _) = resized(10, 6, feed, &points, 5);
        assert_eq!(
            placed,
            vec![
                Some((0, 0)),
                Some((0, 1)),
                Some((0, 3)),
                Some((1, 0)),
                Some((1, 2)),
                Some((2, 0))
            ]
        );
    }

    #[test]
    fn empty_terminal_and_empty_lines_keep_their_anchors() {
        // Sem texto nenhum, cada linha da grade é uma linha de texto própria.
        let (placed, _) = resized(10, 4, "", &[(0, 0), (0, 5), (1, 3)], 20);
        assert_eq!(placed, vec![Some((0, 0)), Some((0, 5)), Some((1, 3))]);

        // Posição abaixo do fim da grade continua contando a partir dela; acima do
        // início do histórico não há texto para ancorar.
        let (placed, _) = resized(10, 4, "", &[(10, 0), (-1, 0)], 5);
        assert_eq!(placed, vec![Some((10, 0)), None]);

        // Linhas vazias entre o início e o prompt não somem ao estreitar.
        let (placed, emu) = resized(10, 6, "\r\n\r\n$ ", &[(0, 0), (1, 0), (2, 0), (2, 2)], 5);
        assert_eq!(
            placed,
            vec![Some((0, 0)), Some((1, 0)), Some((2, 0)), Some((2, 2))]
        );
        assert_eq!(emu.scrollback_text(), "\n\n$\n");

        // Sem pontos, e sem mudança de tamanho, nada a recolocar.
        let mut emu = TerminalEmulator::new(10, 4, 100);
        assert_eq!(emu.resize_keeping(20, 4, &[]), Some(vec![]));
        assert_eq!(emu.resize_keeping(20, 4, &[(0, 0)]), None);
    }

    /// Grade montada à mão, para larguras que o emulador não aceita.
    fn grid(cols: usize, rows: &[&str], wrapped: &[bool], cursor_row: i32) -> Grid<Cell> {
        let mut grid: Grid<Cell> = Grid::new(rows.len(), cols, 0);
        for (row, text) in rows.iter().enumerate() {
            for (col, c) in text.chars().enumerate() {
                grid[Point::new(Line(row as i32), Column(col))].c = c;
            }
            if wrapped[row] {
                grid[Point::new(Line(row as i32), Column(cols - 1))]
                    .flags
                    .insert(Flags::WRAPLINE);
            }
        }
        grid.cursor.point = Point::new(Line(cursor_row), Column(0));
        grid
    }

    #[test]
    fn width_one_grid_places_one_cell_per_line() {
        // O emulador trava em 2 colunas (MIN_COLUMNS do alacritty_terminal), então a
        // largura 1 é exercitada direto nas âncoras: uma célula por linha de grade.
        let before = grid(
            4,
            &["abcd", "ef", "$ ", ""],
            &[true, false, false, false],
            2,
        );
        let after = grid(
            1,
            &["a", "b", "c", "d", "e", "f", "$", ""],
            &[true, true, true, true, true, false, false, false],
            6,
        );
        let points = [(0, 0), (0, 3), (1, 0), (1, 1), (2, 0)];

        let placed = Anchors::take(&before, &points).place(&after);
        assert_eq!(
            placed,
            vec![
                Some((0, 0)),
                Some((3, 0)),
                Some((4, 0)),
                Some((5, 0)),
                Some((6, 0))
            ]
        );

        // E de volta: as âncoras da grade de largura 1 reassentam na grade larga.
        let back: Vec<GridPos> = placed.iter().map(|p| p.expect("não saiu")).collect();
        assert_eq!(
            Anchors::take(&after, &back).place(&before),
            points.iter().copied().map(Some).collect::<Vec<_>>()
        );

        // Texto vazio em largura 1 também não se perde.
        let empty = grid(1, &["", "", ""], &[false, false, false], 0);
        let wide = grid(5, &["", "", ""], &[false, false, false], 0);
        assert_eq!(
            Anchors::take(&empty, &[(0, 0), (1, 0), (-1, 0)]).place(&wide),
            vec![Some((0, 0)), Some((1, 0)), None]
        );
    }

    #[test]
    fn width_one_request_is_clamped_to_two_columns() {
        // Pedir 1 coluna ao emulador para em 2; as âncoras seguem a grade real.
        let feed = "0123456789\r\n$ ";
        let (placed, emu) = resized(10, 10, feed, &[(0, 0), (0, 5), (0, 9), (1, 0)], 1);
        assert_eq!(emu.size().cols, 2);
        assert_eq!(
            placed,
            vec![Some((0, 0)), Some((2, 1)), Some((4, 1)), Some((5, 0))]
        );
    }
}
