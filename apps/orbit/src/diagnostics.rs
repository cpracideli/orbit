//! Diagnosticos de LSP no editor: mapeamento para faixas de coluna, contagem, texto do
//! contador e o overlay de sublinhado ondulado (canvas alinhado as linhas do editor).

use iced::mouse::Cursor;
use iced::widget::canvas::{self, path, Canvas, Frame, Geometry, Path, Stroke};
use iced::{Color, Element, Length, Point, Rectangle, Renderer, Theme};
use orbit_core::lsp::{LspDiagnostic, LspSeverity};

use crate::theme::ThemeTokens;

/// Largura de um caractere monoespacado como fracao do tamanho da fonte.
pub const MONO_ADVANCE_EM: f32 = 0.6;
/// Margem esquerda do `text_editor` (mesmo valor do `Padding` em `view_file_editor`).
pub const EDITOR_PADDING_LEFT: f32 = 12.0;
/// Limite de sublinhados desenhados por quadro.
const MAX_SPANS: usize = 400;

/// Faixa de um diagnostico em linha/colunas do editor (0-based, colunas em caracteres,
/// fim exclusivo).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiagSpan {
    pub line: usize,
    pub col_start: usize,
    pub col_end: usize,
    pub severity: LspSeverity,
}

/// Contagem por severidade (dicas nao entram: ficam fora do contador e da lista).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SeverityCounts {
    pub errors: usize,
    pub warnings: usize,
    pub infos: usize,
}

impl SeverityCounts {
    pub fn total(self) -> usize {
        self.errors + self.warnings + self.infos
    }
}

pub fn count_by_severity(diags: &[LspDiagnostic]) -> SeverityCounts {
    let mut counts = SeverityCounts::default();
    for d in diags {
        match d.severity {
            LspSeverity::Error => counts.errors += 1,
            LspSeverity::Warning => counts.warnings += 1,
            LspSeverity::Information => counts.infos += 1,
            LspSeverity::Hint => {}
        }
    }
    counts
}

/// "1 problema" / "N problemas".
pub fn problems_label(n: usize) -> String {
    if n == 1 {
        "1 problema".to_string()
    } else {
        format!("{n} problemas")
    }
}

/// Converte uma coluna em unidades UTF-16 (LSP) para indice de caractere da linha. Colunas
/// alem do fim da linha ficam no fim.
pub fn utf16_to_char_col(line: &str, utf16: u32) -> usize {
    let mut units = 0u32;
    for (idx, ch) in line.chars().enumerate() {
        if units >= utf16 {
            return idx;
        }
        units += ch.len_utf16() as u32;
    }
    line.chars().count()
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Mapeia um diagnostico para a faixa sublinhada da sua linha inicial. `line_at` devolve o
/// texto de uma linha (sem quebra). Diagnosticos multilinha vao ate o fim da linha inicial;
/// faixa vazia ou invalida estende ate o fim da palavra (ou 1 caractere).
pub fn diagnostic_span(
    diag: &LspDiagnostic,
    line_at: &dyn Fn(usize) -> Option<String>,
) -> Option<DiagSpan> {
    let line_idx = diag.line as usize;
    let text = line_at(line_idx)?;
    let chars: Vec<char> = text.chars().collect();
    let len = chars.len();
    if len == 0 {
        return None;
    }
    let mut start = utf16_to_char_col(&text, diag.column).min(len - 1);
    let end_raw = if diag.end_line > diag.line {
        len
    } else if diag.end_line == diag.line {
        utf16_to_char_col(&text, diag.end_column).min(len)
    } else {
        start
    };
    let mut end = end_raw;
    if end <= start {
        // Sem coluna final valida: ate o fim da palavra sob o inicio, ou 1 caractere.
        end = start;
        while end < len && is_word_char(chars[end]) {
            end += 1;
        }
        if end == start {
            end = start + 1;
        }
    }
    end = end.min(len);
    if start >= end {
        start = end.saturating_sub(1);
    }
    Some(DiagSpan {
        line: line_idx,
        col_start: start,
        col_end: end,
        severity: diag.severity,
    })
}

/// Faixas de todos os diagnosticos relevantes (sem dicas), na ordem recebida.
pub fn diagnostic_spans(
    diags: &[LspDiagnostic],
    line_at: &dyn Fn(usize) -> Option<String>,
) -> Vec<DiagSpan> {
    diags
        .iter()
        .filter(|d| d.severity != LspSeverity::Hint)
        .filter_map(|d| diagnostic_span(d, line_at))
        .collect()
}

/// Item da lista de problemas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProblemItem {
    pub severity: LspSeverity,
    pub message: String,
    /// 0-based.
    pub line: usize,
    /// 0-based, em caracteres do editor.
    pub col: usize,
}

pub fn problem_items(
    diags: &[LspDiagnostic],
    line_at: &dyn Fn(usize) -> Option<String>,
) -> Vec<ProblemItem> {
    diags
        .iter()
        .filter(|d| d.severity != LspSeverity::Hint)
        .map(|d| {
            let col = line_at(d.line as usize)
                .map(|t| utf16_to_char_col(&t, d.column))
                .unwrap_or(0);
            ProblemItem {
                severity: d.severity,
                message: d.message.lines().next().unwrap_or("").to_string(),
                line: d.line as usize,
                col,
            }
        })
        .collect()
}

/// Posicao em pixels (x inicial, x final, y da base da linha) de uma faixa no canvas.
pub fn span_geometry(
    span: &DiagSpan,
    font_size: f32,
    line_height: f32,
    padding_top: f32,
) -> (f32, f32, f32) {
    let advance = font_size * MONO_ADVANCE_EM;
    let x0 = EDITOR_PADDING_LEFT + span.col_start as f32 * advance;
    let x1 = EDITOR_PADDING_LEFT + span.col_end as f32 * advance;
    let y = padding_top + (span.line as f32 + 1.0) * line_height - 2.0;
    (x0, x1, y)
}

/// Canvas transparente por cima do editor: so desenha, nunca captura eventos.
pub struct DiagnosticsOverlay {
    pub spans: Vec<DiagSpan>,
    pub font_size: f32,
    pub line_height: f32,
    pub padding_top: f32,
    pub height: f32,
    pub tokens: ThemeTokens,
}

impl DiagnosticsOverlay {
    pub fn into_element<'a, Message: 'a>(self) -> Element<'a, Message> {
        let height = self.height;
        Canvas::new(self)
            .width(Length::Fill)
            .height(Length::Fixed(height))
            .into()
    }
}

fn wave(x0: f32, x1: f32, y: f32) -> Path {
    const STEP: f32 = 2.0;
    const AMP: f32 = 1.1;
    Path::new(|b: &mut path::Builder| {
        b.move_to(Point::new(x0, y));
        let mut x = x0;
        let mut up = true;
        while x < x1 {
            x = (x + STEP).min(x1);
            let dy = if up { -AMP } else { AMP };
            b.line_to(Point::new(x, y + dy));
            up = !up;
        }
    })
}

impl<Message> canvas::Program<Message> for DiagnosticsOverlay {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        for span in self.spans.iter().take(MAX_SPANS) {
            let color = match span.severity {
                LspSeverity::Error => self.tokens.danger,
                LspSeverity::Warning => Color {
                    a: 0.85,
                    ..self.tokens.warning
                },
                _ => continue,
            };
            let (x0, x1, y) =
                span_geometry(span, self.font_size, self.line_height, self.padding_top);
            if x1 <= x0 || y > bounds.height {
                continue;
            }
            frame.stroke(
                &wave(x0, x1, y),
                Stroke::default().with_color(color).with_width(1.1),
            );
        }
        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diag(sev: LspSeverity, l: u32, c: u32, el: u32, ec: u32) -> LspDiagnostic {
        LspDiagnostic {
            severity: sev,
            line: l,
            column: c,
            end_line: el,
            end_column: ec,
            message: "msg".into(),
            source: None,
        }
    }

    fn lines(v: &'static [&'static str]) -> impl Fn(usize) -> Option<String> {
        move |i| v.get(i).map(|s| s.to_string())
    }

    #[test]
    fn span_maps_simple_range() {
        let f = lines(&["let value = 1;"]);
        let s = diagnostic_span(&diag(LspSeverity::Error, 0, 4, 0, 9), &f).unwrap();
        assert_eq!((s.line, s.col_start, s.col_end), (0, 4, 9));
    }

    #[test]
    fn span_clamps_past_end_of_line() {
        let f = lines(&["abc"]);
        let s = diagnostic_span(&diag(LspSeverity::Warning, 0, 1, 0, 99), &f).unwrap();
        assert_eq!((s.col_start, s.col_end), (1, 3));
        let s = diagnostic_span(&diag(LspSeverity::Warning, 0, 50, 0, 60), &f).unwrap();
        assert_eq!((s.col_start, s.col_end), (2, 3));
    }

    #[test]
    fn span_missing_line_or_empty_line_is_none() {
        let f = lines(&["", "x"]);
        assert!(diagnostic_span(&diag(LspSeverity::Error, 5, 0, 5, 1), &f).is_none());
        assert!(diagnostic_span(&diag(LspSeverity::Error, 0, 0, 0, 1), &f).is_none());
    }

    #[test]
    fn span_empty_range_extends_to_word_end() {
        let f = lines(&["foo.bar_baz(1)"]);
        let s = diagnostic_span(&diag(LspSeverity::Error, 0, 4, 0, 4), &f).unwrap();
        assert_eq!((s.col_start, s.col_end), (4, 11));
        let s = diagnostic_span(&diag(LspSeverity::Error, 0, 3, 0, 3), &f).unwrap();
        assert_eq!((s.col_start, s.col_end), (3, 4));
    }

    #[test]
    fn span_multiline_goes_to_end_of_first_line() {
        let f = lines(&["fn main() {", "}"]);
        let s = diagnostic_span(&diag(LspSeverity::Error, 0, 3, 1, 1), &f).unwrap();
        assert_eq!((s.col_start, s.col_end), (3, 11));
    }

    #[test]
    fn span_converts_utf16_columns() {
        // O emoji ocupa 2 unidades UTF-16 mas e 1 caractere.
        let f = lines(&["a\u{1F600}x = 1"]);
        let s = diagnostic_span(&diag(LspSeverity::Error, 0, 3, 0, 4), &f).unwrap();
        assert_eq!((s.col_start, s.col_end), (2, 3));
        assert_eq!(utf16_to_char_col("a\u{1F600}x", 99), 3);
    }

    #[test]
    fn counts_by_severity_ignore_hints() {
        let d = vec![
            diag(LspSeverity::Error, 0, 0, 0, 1),
            diag(LspSeverity::Error, 1, 0, 1, 1),
            diag(LspSeverity::Warning, 2, 0, 2, 1),
            diag(LspSeverity::Information, 3, 0, 3, 1),
            diag(LspSeverity::Hint, 4, 0, 4, 1),
        ];
        let c = count_by_severity(&d);
        assert_eq!((c.errors, c.warnings, c.infos, c.total()), (2, 1, 1, 4));
        assert_eq!(count_by_severity(&[]).total(), 0);
    }

    #[test]
    fn problems_label_singular_and_plural() {
        assert_eq!(problems_label(1), "1 problema");
        assert_eq!(problems_label(2), "2 problemas");
        assert_eq!(problems_label(0), "0 problemas");
    }

    #[test]
    fn spans_skip_hints_and_problem_items_use_editor_columns() {
        let f = lines(&["a\u{1F600}x = 1"]);
        let d = vec![
            diag(LspSeverity::Hint, 0, 0, 0, 1),
            diag(LspSeverity::Error, 0, 3, 0, 4),
        ];
        assert_eq!(diagnostic_spans(&d, &f).len(), 1);
        let items = problem_items(&d, &f);
        assert_eq!(items.len(), 1);
        assert_eq!((items[0].line, items[0].col), (0, 2));
    }

    #[test]
    fn geometry_follows_monospace_grid() {
        let s = DiagSpan {
            line: 2,
            col_start: 4,
            col_end: 9,
            severity: LspSeverity::Error,
        };
        let (x0, x1, y) = span_geometry(&s, 10.0, 15.0, 10.0);
        assert_eq!(x0, EDITOR_PADDING_LEFT + 24.0);
        assert_eq!(x1, EDITOR_PADDING_LEFT + 54.0);
        assert_eq!(y, 10.0 + 45.0 - 2.0);
    }
}
