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
