//! Cards under a command: a test run or a JSON answer drawn from what
//! [`orbit_core::output_cards`] read, in the canvas of the terminal.
//!
//! The card lives in space opened below the output (see `BlockRowLayout`), so the grid, the
//! selection and "copy output" keep the original text. Nothing here reads the output: the size
//! of a card depends only on what it shows, never on how long the output is.

use iced::widget::canvas::{Frame, Path, Stroke, Text as CanvasText};
use iced::widget::text::{LineHeight, Shaping};
use iced::{alignment, Color, Font, Pixels, Point, Rectangle, Size};
use orbit_core::output_cards::{
    Cell, CellKind, Failure, JsonTable, OutputCard, Reason, TestReport,
};
use orbit_core::secrets::mask_secrets;
use orbit_core::SessionId;

use super::TerminalAppearance;
use crate::i18n::{tr, trf};

const MAX_FAILURES: usize = 8;
const PAD: f32 = 14.0;
/// Space between the command and its card.
const MARGIN_TOP: f32 = 6.0;
/// Space between the card and the next prompt.
const MARGIN_BOTTOM: f32 = 8.0;
const HEADER: f32 = 36.0;
const FOOTER: f32 = 44.0;
const BUTTON_H: f32 = 26.0;
const TITLE_SIZE: f32 = 13.0;
const LABEL_SIZE: f32 = 12.0;
const RADIUS: f32 = 8.0;
/// Narrower than this many columns, the output stays as text.
const MIN_COLUMNS: u16 = 44;
/// Grid rows that a card always leaves for the command and the next prompt.
const FREE_ROWS: f32 = 3.0;
/// Average width of a character of the interface font, relative to its size.
const UI_CHAR: f32 = 0.55;
/// Characters between two columns.
const COLUMN_GAP: usize = 3;
const MAX_NAME_CHARS: usize = 28;

/// Who receives the failures when the button is pressed. It only changes when the agent closes
/// or the person picks another one, so what the button says is what happens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardTarget {
    /// `None` opens a new agent.
    pub session: Option<SessionId>,
    pub name: String,
}

/// A card and what its buttons do.
#[derive(Debug, Clone, PartialEq)]
pub struct BlockCard {
    pub card: OutputCard,
    /// Command that runs only the tests that failed.
    pub rerun: Option<String>,
    pub target: Option<CardTarget>,
    pub other_targets: bool,
    /// The person chose the target.
    pub picked: bool,
    /// Asked for the target after the current one, at the next check.
    pub pick_next: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardAction {
    /// Show or hide the original output.
    ToggleOutput,
    SendToAgent,
    NextAgent,
    RerunFailed,
    /// Open the file of this failure.
    OpenFailure(usize),
    /// Open the JSON, one value per line, in the editor.
    OpenJson,
}

/// The output of the block, as it is on screen now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputShown {
    /// Folded into the card; the number of lines that it hides.
    Folded(usize),
    Expanded,
    /// Too long to fold: it is right above the card.
    Above,
}

impl BlockCard {
    pub fn new(card: OutputCard, command: &str) -> Self {
        let rerun = match &card {
            OutputCard::Tests(report) => orbit_core::output_cards::rerun_failed(command, report),
            OutputCard::Json(_) => None,
        };
        Self {
            card,
            rerun,
            target: None,
            other_targets: false,
            picked: false,
            pick_next: false,
        }
    }

    /// The test run has something to send to an agent.
    pub fn failures(&self) -> Option<&TestReport> {
        match &self.card {
            OutputCard::Tests(report) if !report.failures.is_empty() => Some(report),
            _ => None,
        }
    }

    fn items(&self) -> usize {
        match &self.card {
            OutputCard::Tests(report) => report.failures.len(),
            OutputCard::Json(table) => table.rows.len(),
        }
    }

    /// Items that exist but are not in the list that the reader kept.
    fn beyond(&self) -> usize {
        match &self.card {
            OutputCard::Tests(_) => 0,
            OutputCard::Json(table) => table.total_rows - table.rows.len(),
        }
    }

    fn column_header(&self) -> bool {
        matches!(&self.card, OutputCard::Json(table) if table.is_list())
    }
}

fn row_height(appearance: &TerminalAppearance) -> f32 {
    (appearance.cell_height + 8.0).max(24.0)
}

/// What fits: how many items are listed and whether a last row counts the ones left out.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Plan {
    shown: usize,
    more: bool,
    height: f32,
}

fn plan(card: &BlockCard, cols: u16, rows: u16, appearance: &TerminalAppearance) -> Option<Plan> {
    if cols < MIN_COLUMNS {
        return None;
    }
    let row = row_height(appearance);
    let fixed = HEADER
        + if card.column_header() { row } else { 0.0 }
        + if card.failures().is_some() {
            FOOTER
        } else {
            0.0
        };
    let space =
        (f32::from(rows) - FREE_ROWS) * appearance.cell_height - MARGIN_TOP - MARGIN_BOTTOM - fixed;
    if space < 0.0 {
        return None;
    }
    let items = card.items();
    let limit = match card.card {
        OutputCard::Tests(_) => MAX_FAILURES,
        OutputCard::Json(_) => items,
    };
    let slots = (space / row) as usize;
    let mut shown = items.min(limit).min(slots);
    let more = shown < items || card.beyond() > 0;
    if more {
        shown = shown.min(slots.saturating_sub(1));
    }
    if items > 0 && shown == 0 {
        return None;
    }
    let height = fixed + (shown + usize::from(more)) as f32 * row;
    Some(Plan {
        shown,
        more,
        height,
    })
}

/// Space to open below the output, or `None` to leave the block as plain text.
pub fn slot_height(
    card: &BlockCard,
    cols: u16,
    rows: u16,
    appearance: &TerminalAppearance,
) -> Option<f32> {
    plan(card, cols, rows, appearance).map(|plan| plan.height + MARGIN_TOP + MARGIN_BOTTOM)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    Primary,
    Secondary,
    /// Text only.
    Quiet,
    /// File and line, underlined, in the terminal font.
    Link,
}

#[derive(Debug, Clone)]
struct Button {
    rect: Rectangle,
    action: CardAction,
    label: String,
    look: Look,
}

/// A card placed on screen: `rect` in frame coordinates.
pub struct PlacedCard<'a> {
    card: &'a BlockCard,
    plan: Plan,
    rect: Rectangle,
    output: OutputShown,
    appearance: TerminalAppearance,
    /// Height of the canvas; what does not fit whole is not drawn.
    bottom: f32,
}

impl<'a> PlacedCard<'a> {
    /// `slot` is the space opened for the card, in frame coordinates.
    pub fn new(
        card: &'a BlockCard,
        slot: Rectangle,
        (cols, rows): (u16, u16),
        output: OutputShown,
        appearance: TerminalAppearance,
        bottom: f32,
    ) -> Option<Self> {
        let plan = plan(card, cols, rows, &appearance)?;
        Some(Self {
            card,
            plan,
            rect: Rectangle {
                y: slot.y + MARGIN_TOP,
                height: plan.height,
                ..slot
            },
            output,
            appearance,
            bottom,
        })
    }

    /// Button or link under `point`.
    pub fn action_at(&self, point: Point) -> Option<CardAction> {
        if !self.rect.contains(point) {
            return None;
        }
        self.buttons()
            .into_iter()
            .find(|b| self.fits(b.rect) && b.rect.contains(point))
            .map(|b| b.action)
    }

    /// The card itself is under `point`, buttons or not.
    pub fn contains(&self, point: Point) -> bool {
        self.rect.contains(point)
    }

    fn fits(&self, rect: Rectangle) -> bool {
        rect.y >= 0.0 && rect.y + rect.height <= self.bottom
    }

    fn char_width(&self) -> f32 {
        self.appearance.cell_width * self.mono_size() / self.appearance.font_size
    }

    fn mono_size(&self) -> f32 {
        (self.appearance.font_size - 1.0).max(9.0)
    }

    /// Characters of the terminal font between the two margins, `mark` pixels aside.
    fn columns(&self, mark: f32) -> usize {
        ((self.rect.width - PAD * 2.0 - mark) / self.char_width()).max(0.0) as usize
    }

    fn header(&self) -> Rectangle {
        Rectangle {
            height: HEADER,
            ..self.rect
        }
    }

    fn list_top(&self) -> f32 {
        self.rect.y + HEADER
    }

    fn row_rect(&self, index: usize) -> Rectangle {
        let height = row_height(&self.appearance);
        Rectangle {
            x: self.rect.x,
            y: self.list_top() + index as f32 * height,
            width: self.rect.width,
            height,
        }
    }

    // ---- Tests ----

    /// Characters given to the name and to the location of the failures.
    fn failure_columns(&self, report: &TestReport) -> (usize, usize) {
        let all = self.columns(MARK);
        let shown = &report.failures[..self.plan.shown];
        let longest = |len: &dyn Fn(&Failure) -> usize| shown.iter().map(len).max().unwrap_or(0);
        let name = longest(&|f| f.name.chars().count()).min(all * 42 / 100);
        let place = longest(&|f| {
            f.location
                .as_ref()
                .map_or(0, |l| l.to_string().chars().count())
        });
        (name, place.min(all * 30 / 100))
    }

    fn buttons(&self) -> Vec<Button> {
        let mut out = Vec::new();
        let right = self.rect.x + self.rect.width - PAD;
        let toggle = match self.output {
            OutputShown::Folded(1) => Some(tr("Ver a saída original (1 linha)").to_string()),
            OutputShown::Folded(lines) => Some(trf(
                "Ver a saída original ({count} linhas)",
                &[("count", &lines)],
            )),
            OutputShown::Expanded => Some(tr("Esconder a saída original").to_string()),
            OutputShown::Above => None,
        };
        let header = self.rect.y + (HEADER - BUTTON_H) / 2.0;
        let on_the_right = |right: f32, y: f32, label: String, action, look| {
            let width = button_width(&label);
            Button {
                rect: Rectangle::new(Point::new(right - width, y), Size::new(width, BUTTON_H)),
                action,
                label,
                look,
            }
        };
        let Some(report) = self.card.failures() else {
            // A header only: the buttons sit at its right end.
            let mut right = right + BUTTON_PAD;
            if let Some(label) = toggle {
                let b = on_the_right(right, header, label, CardAction::ToggleOutput, Look::Quiet);
                right = b.rect.x;
                out.push(b);
            }
            if matches!(self.card.card, OutputCard::Json(_)) {
                let label = tr("Abrir formatado").to_string();
                out.push(on_the_right(
                    right,
                    header,
                    label,
                    CardAction::OpenJson,
                    Look::Quiet,
                ));
            }
            return out;
        };

        let (name, place) = self.failure_columns(report);
        for (i, failure) in report.failures[..self.plan.shown].iter().enumerate() {
            let Some(at) = &failure.location else {
                continue;
            };
            let label = clip_start(&at.to_string(), place);
            let row = self.row_rect(i);
            let width = label.chars().count() as f32 * self.char_width();
            let x = row.x + PAD + MARK + (name + COLUMN_GAP) as f32 * self.char_width();
            out.push(Button {
                rect: Rectangle::new(Point::new(x, row.y), Size::new(width, row.height)),
                action: CardAction::OpenFailure(i),
                label,
                look: Look::Link,
            });
        }

        let y = self.rect.y + self.rect.height - FOOTER + (FOOTER - BUTTON_H) / 2.0;
        let mut x = self.rect.x + PAD;
        let mut end = right;
        if let Some(label) = toggle {
            let right = right + BUTTON_PAD;
            let b = on_the_right(right, y, label, CardAction::ToggleOutput, Look::Quiet);
            end = b.rect.x;
            out.push(b);
        }
        let mut left = |label: String, action, look| {
            let width = button_width(&label);
            if x + width <= end {
                out.push(Button {
                    rect: Rectangle::new(Point::new(x, y), Size::new(width, BUTTON_H)),
                    action,
                    label,
                    look,
                });
                x += width + 8.0;
            }
        };
        if let Some(target) = &self.card.target {
            let name = clip_end(&target.name, MAX_NAME_CHARS);
            let label = match target.session {
                Some(_) => trf("Mandar a {name}", &[("name", &name)]),
                None => trf("Abrir {name} e mandar", &[("name", &name)]),
            };
            left(label, CardAction::SendToAgent, Look::Primary);
            if self.card.other_targets {
                left(
                    tr("Trocar agente").to_string(),
                    CardAction::NextAgent,
                    Look::Secondary,
                );
            }
        }
        if self.card.rerun.is_some() {
            left(
                tr("Rodar só as que falharam").to_string(),
                CardAction::RerunFailed,
                Look::Secondary,
            );
        }
        out
    }

    // ---- Drawing ----

    pub fn draw(&self, frame: &mut Frame, hovered: Option<CardAction>) {
        let tokens = &self.appearance.tokens;
        let top = self.rect.y.max(0.0);
        let bottom = (self.rect.y + self.rect.height).min(self.bottom);
        if bottom <= top {
            return;
        }
        let shape = Path::rounded_rectangle(
            Point::new(self.rect.x + 0.5, top + 0.5),
            Size::new(self.rect.width - 1.0, bottom - top - 1.0),
            RADIUS.into(),
        );
        frame.fill(&shape, tokens.bg_surface);
        let line = super::widget::over(tokens.bg_surface, tokens.line2);
        frame.stroke(&shape, Stroke::default().with_color(line).with_width(1.0));

        let buttons = self.buttons();
        match &self.card.card {
            OutputCard::Tests(report) => self.draw_tests(frame, report, &buttons),
            OutputCard::Json(table) => self.draw_json(frame, table, &buttons),
        }
        for button in &buttons {
            if self.fits(button.rect) {
                self.draw_button(frame, button, hovered == Some(button.action));
            }
        }
    }

    fn draw_tests(&self, frame: &mut Frame, report: &TestReport, buttons: &[Button]) {
        let tokens = &self.appearance.tokens;
        let (title, rest) = (title(report), summary(report));
        let right = match self.card.failures() {
            Some(_) => self.rect.x + self.rect.width - PAD,
            None => left_of(buttons).unwrap_or(self.rect.x + self.rect.width - PAD),
        };
        let title_end = self.rect.x + PAD + ui_width(&title, TITLE_SIZE);
        let rest_start = right - ui_width(&rest, LABEL_SIZE);
        self.header_text(
            frame,
            title,
            self.rect.x + PAD,
            TITLE_SIZE,
            tokens.text_primary,
        );
        if !rest.is_empty() && rest_start > title_end + 12.0 && self.fits(self.header()) {
            fill_text(
                frame,
                rest,
                Point::new(right, self.header().center_y()),
                tokens.text_muted,
                LABEL_SIZE,
                tokens.font_regular(),
                alignment::Horizontal::Right,
            );
        }
        let bar = Rectangle {
            x: title_end + 14.0,
            y: self.rect.y + HEADER / 2.0 - 2.5,
            width: rest_start - title_end - 28.0,
            height: 5.0,
        };
        if bar.width >= 60.0 && self.fits(bar) && report.ran() > 0 {
            // A single failure among thousands still shows.
            let failed = if report.failed == 0 {
                0.0
            } else {
                (bar.width * report.failed as f32 / report.ran() as f32).clamp(4.0, bar.width)
            };
            let split = bar.x + bar.width - failed;
            let piece = |x: f32, width: f32| {
                Path::rounded_rectangle(Point::new(x, bar.y), Size::new(width, 5.0), 2.5.into())
            };
            if report.passed > 0 {
                frame.fill(&piece(bar.x, split - bar.x), tokens.success);
            }
            if failed > 0.0 {
                frame.fill(&piece(split, failed), tokens.danger);
            }
        }

        if report.failures.is_empty() {
            return;
        }
        let (name, place) = self.failure_columns(report);
        let char_w = self.char_width();
        let after = name + COLUMN_GAP + if place > 0 { place + COLUMN_GAP } else { 0 };
        let room = self.columns(MARK).saturating_sub(after);
        for (i, failure) in report.failures[..self.plan.shown].iter().enumerate() {
            let row = self.row_rect(i);
            if !self.fits(row) {
                continue;
            }
            self.rule(frame, row.y);
            let x = row.x + PAD;
            draw_cross(frame, Point::new(x + 4.0, row.center_y()), tokens.danger);
            let label = clip_start(&failure.name, name);
            self.mono(frame, label, x + MARK, row, tokens.text_primary);
            let reason = match &failure.reason {
                Reason::Text(text) => self.shown("", text),
                Reason::Expected { expected, received } => trf(
                    "esperado {expected}, veio {received}",
                    &[
                        ("expected", &self.shown("", expected)),
                        ("received", &self.shown("", received)),
                    ],
                ),
            };
            if room >= 8 {
                let x = x + MARK + after as f32 * char_w;
                self.mono(
                    frame,
                    clip_end(&reason, room),
                    x,
                    row,
                    tokens.text_secondary,
                );
            }
        }
        if self.plan.more {
            let left = report.failures.len() - self.plan.shown;
            let text = if left == 1 {
                tr("mais 1 falha na saída original").to_string()
            } else {
                trf("mais {count} falhas na saída original", &[("count", &left)])
            };
            self.more_row(frame, self.plan.shown, text);
        }
        self.rule(frame, self.rect.y + self.rect.height - FOOTER);
    }

    fn draw_json(&self, frame: &mut Frame, table: &JsonTable, buttons: &[Button]) {
        let tokens = &self.appearance.tokens;
        let title = match (table.is_list(), table.total_rows) {
            (true, 1) => "1 item".to_string(),
            (true, n) => trf("{count} itens", &[("count", &n)]),
            (false, 1) => tr("1 campo").to_string(),
            (false, n) => trf("{count} campos", &[("count", &n)]),
        };
        let x = self.rect.x + PAD;
        let next = x + ui_width(&title, TITLE_SIZE) + 10.0;
        self.header_text(frame, title, x, TITLE_SIZE, tokens.text_primary);
        if left_of(buttons).is_none_or(|left| next + 40.0 < left) {
            self.header_text(frame, "JSON".into(), next, LABEL_SIZE, tokens.text_muted);
        }

        let rows = &table.rows[..self.plan.shown];
        let head: Vec<&str> = if table.is_list() {
            table.columns.iter().map(String::as_str).collect()
        } else {
            Vec::new()
        };
        let keys: Option<&[String]> = (!table.is_list()).then_some(&table.fields);
        let mut widths: Vec<usize> = match keys {
            Some(keys) => {
                let longest = |it: &mut dyn Iterator<Item = usize>| it.max().unwrap_or(0);
                vec![
                    longest(&mut keys.iter().map(|k| k.chars().count())),
                    longest(&mut rows.iter().map(|r| r[0].text.chars().count())),
                ]
            }
            None => (0..head.len())
                .map(|c| {
                    let cells = rows.iter().map(|r| r[c].text.chars().count());
                    cells.chain([head[c].chars().count()]).max().unwrap_or(0)
                })
                .collect(),
        };
        let fitting = fit_columns(&mut widths, self.columns(0.0));
        let offsets: Vec<f32> = widths
            .iter()
            .scan(0_usize, |at, width| {
                let x = *at;
                *at += width + COLUMN_GAP;
                Some(x as f32 * self.char_width())
            })
            .collect();

        let mut first = 0;
        if table.is_list() {
            let row = self.row_rect(0);
            if self.fits(row) {
                self.rule(frame, row.y);
                for c in 0..fitting {
                    let text = clip_end(head[c], widths[c]);
                    self.mono(frame, text, x + offsets[c], row, tokens.text_muted);
                }
            }
            first = 1;
        }
        for (i, cells) in rows.iter().enumerate() {
            let row = self.row_rect(first + i);
            if !self.fits(row) {
                continue;
            }
            self.rule(frame, row.y);
            if let Some(keys) = keys {
                let key = clip_end(&keys[i], widths[0]);
                self.mono(frame, key, x, row, tokens.text_muted);
                let value = clip_end(&self.shown(&keys[i], &cells[0].text), widths[1]);
                self.mono(
                    frame,
                    value,
                    x + offsets[1],
                    row,
                    self.cell_color(&cells[0]),
                );
                continue;
            }
            for c in 0..fitting {
                let text = clip_end(&self.shown(head[c], &cells[c].text), widths[c]);
                self.mono(frame, text, x + offsets[c], row, self.cell_color(&cells[c]));
            }
        }
        if self.plan.more {
            let left = table.total_rows - self.plan.shown;
            let text = match (table.is_list(), left) {
                (true, 1) => tr("mais 1 item na saída original").to_string(),
                (true, n) => trf("mais {count} itens na saída original", &[("count", &n)]),
                (false, 1) => tr("mais 1 campo na saída original").to_string(),
                (false, n) => trf("mais {count} campos na saída original", &[("count", &n)]),
            };
            self.more_row(frame, first + self.plan.shown, text);
        }
    }

    fn cell_color(&self, cell: &Cell) -> Color {
        let tokens = &self.appearance.tokens;
        match cell.kind {
            CellKind::Text | CellKind::Number => tokens.text_primary,
            CellKind::True => tokens.success,
            CellKind::False => tokens.danger,
            CellKind::Null | CellKind::Nested | CellKind::Missing => tokens.text_muted,
        }
    }

    /// `text` in one line, with dots over it when secrets are hidden and it looks like one. The
    /// field name counts: `token` says more than its value.
    fn shown(&self, field: &str, text: &str) -> String {
        if self.appearance.hide_secrets && !text.is_empty() {
            if field.is_empty() {
                return one_line(&mask_secrets(text).0);
            }
            if mask_secrets(&format!("{field}={text}")).1 > 0 {
                return "••••".into();
            }
        }
        one_line(text)
    }

    fn rule(&self, frame: &mut Frame, y: f32) {
        if (0.0..self.bottom).contains(&y) {
            let tokens = &self.appearance.tokens;
            frame.fill_rectangle(
                Point::new(self.rect.x + 1.0, y),
                Size::new(self.rect.width - 2.0, 1.0),
                super::widget::over(tokens.bg_surface, tokens.line),
            );
        }
    }

    fn more_row(&self, frame: &mut Frame, index: usize, text: String) {
        let row = self.row_rect(index);
        if self.fits(row) {
            self.rule(frame, row.y);
            let color = self.appearance.tokens.text_muted;
            self.mono(frame, text, row.x + PAD, row, color);
        }
    }

    fn mono(&self, frame: &mut Frame, content: String, x: f32, row: Rectangle, color: Color) {
        let font = self.appearance.font_for_style(false, false);
        fill_text(
            frame,
            content,
            Point::new(x, row.center_y()),
            color,
            self.mono_size(),
            font,
            alignment::Horizontal::Left,
        );
    }

    fn header_text(&self, frame: &mut Frame, content: String, x: f32, size: f32, color: Color) {
        let header = self.header();
        if self.fits(header) {
            let font = if size == TITLE_SIZE {
                self.appearance.tokens.font_medium()
            } else {
                self.appearance.tokens.font_regular()
            };
            let at = Point::new(x, header.center_y());
            fill_text(
                frame,
                content,
                at,
                color,
                size,
                font,
                alignment::Horizontal::Left,
            );
        }
    }

    fn draw_button(&self, frame: &mut Frame, button: &Button, hovered: bool) {
        let tokens = &self.appearance.tokens;
        let rect = button.rect;
        if button.look == Look::Link {
            let color = if hovered {
                tokens.text_primary
            } else {
                tokens.accent
            };
            self.mono(frame, button.label.clone(), rect.x, rect, color);
            frame.fill_rectangle(
                Point::new(rect.x, rect.center_y() + self.mono_size() * 0.62),
                Size::new(rect.width, 1.0),
                color,
            );
            return;
        }
        let shape = Path::rounded_rectangle(rect.position(), rect.size(), 6.0.into());
        let surface = tokens.bg_surface;
        let color = match (button.look, hovered) {
            (Look::Primary, _) => {
                let fill = if hovered {
                    tokens.accent_hover
                } else {
                    tokens.accent
                };
                frame.fill(&shape, fill);
                tokens.on_accent
            }
            (Look::Secondary, _) => {
                if hovered {
                    frame.fill(&shape, super::widget::over(surface, tokens.sel));
                }
                let line = super::widget::over(surface, tokens.line2);
                frame.stroke(&shape, Stroke::default().with_color(line).with_width(1.0));
                tokens.text_primary
            }
            (_, true) => {
                frame.fill(&shape, super::widget::over(surface, tokens.hover));
                tokens.text_primary
            }
            (_, false) => tokens.text_muted,
        };
        // The width of a label is an estimate: text without a frame lines up by its right end.
        let (x, align) = match button.look {
            Look::Quiet => (
                rect.x + rect.width - BUTTON_PAD,
                alignment::Horizontal::Right,
            ),
            _ => (rect.center_x(), alignment::Horizontal::Center),
        };
        fill_text(
            frame,
            button.label.clone(),
            Point::new(x, rect.center_y()),
            color,
            LABEL_SIZE,
            tokens.font_medium(),
            align,
        );
    }
}

/// Space taken by the mark before the name of a failure.
const MARK: f32 = 18.0;
const BUTTON_PAD: f32 = 10.0;

fn ui_width(text: &str, size: f32) -> f32 {
    text.chars().count() as f32 * size * UI_CHAR
}

fn button_width(label: &str) -> f32 {
    ui_width(label, LABEL_SIZE) + BUTTON_PAD * 2.0
}

fn left_of(buttons: &[Button]) -> Option<f32> {
    buttons.iter().map(|b| b.rect.x).reduce(f32::min)
}

fn title(report: &TestReport) -> String {
    let ran = report.ran();
    match (report.failed, report.files_not_run) {
        (0, 0) if ran == 1 => tr("1 teste passou").into(),
        (0, 0) => trf("{count} testes passaram", &[("count", &ran)]),
        (0, 1) => tr("1 arquivo de teste não rodou").into(),
        (0, n) => trf("{count} arquivos de teste não rodaram", &[("count", &n)]),
        (1, _) => trf("1 de {total} testes falhou", &[("total", &ran)]),
        (n, _) => trf(
            "{count} de {total} testes falharam",
            &[("count", &n), ("total", &ran)],
        ),
    }
}

/// The other counts, at the right of the header.
fn summary(report: &TestReport) -> String {
    let mut parts = Vec::new();
    if report.failed > 0 || report.files_not_run > 0 {
        parts.push(match report.passed {
            1 => tr("1 passou").into(),
            n => trf("{count} passaram", &[("count", &n)]),
        });
    }
    if report.skipped > 0 {
        parts.push(match report.skipped {
            1 => tr("1 ignorado").into(),
            n => trf("{count} ignorados", &[("count", &n)]),
        });
    }
    if report.failed > 0 && report.files_not_run > 0 {
        parts.push(match report.files_not_run {
            1 => tr("1 arquivo não rodou").into(),
            n => trf("{count} arquivos não rodaram", &[("count", &n)]),
        });
    }
    parts.join(" · ")
}

/// Narrows the widest columns until everything fits in `room` characters. Returns how many
/// columns fit; the ones after that are dropped.
fn fit_columns(widths: &mut [usize], room: usize) -> usize {
    const MIN: usize = 6;
    let gaps = |n: usize| n.saturating_sub(1) * COLUMN_GAP;
    let mut fitting = widths.len();
    while fitting > 1 {
        let least: usize = widths[..fitting].iter().map(|w| (*w).min(MIN)).sum();
        if least + gaps(fitting) <= room {
            break;
        }
        fitting -= 1;
    }
    let shown = &mut widths[..fitting];
    while shown.iter().sum::<usize>() + gaps(fitting) > room {
        match shown.iter_mut().max_by_key(|w| **w) {
            Some(widest) if *widest > 1 => *widest -= 1,
            _ => break,
        }
    }
    fitting
}

fn one_line(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

fn clip_end(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Keeps the end: the last part of a path or of a test name says which one it is.
fn clip_start(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_string();
    }
    let tail: String = text.chars().skip(count - max.saturating_sub(1)).collect();
    format!("…{tail}")
}

fn fill_text(
    frame: &mut Frame,
    content: String,
    position: Point,
    color: Color,
    size: f32,
    font: Font,
    horizontal: alignment::Horizontal,
) {
    frame.fill_text(CanvasText {
        content,
        position,
        color,
        size: Pixels(size),
        line_height: LineHeight::Absolute(Pixels(size * 1.4)),
        font,
        horizontal_alignment: horizontal,
        vertical_alignment: alignment::Vertical::Center,
        shaping: Shaping::Advanced,
    });
}

fn draw_cross(frame: &mut Frame, center: Point, color: Color) {
    let half = 3.5;
    let path = Path::new(|b| {
        b.move_to(Point::new(center.x - half, center.y - half));
        b.line_to(Point::new(center.x + half, center.y + half));
        b.move_to(Point::new(center.x + half, center.y - half));
        b.line_to(Point::new(center.x - half, center.y + half));
    });
    frame.stroke(&path, Stroke::default().with_color(color).with_width(1.5));
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbit_core::output_cards::{read_output, Location, TestTool};

    fn failing(count: usize) -> BlockCard {
        let failures = (0..count)
            .map(|n| Failure {
                name: format!("tests::caso_{n}"),
                location: Some(Location {
                    path: "src/lib.rs".into(),
                    line: n as u32 + 1,
                }),
                ..Failure::default()
            })
            .collect();
        let report = TestReport {
            tool: TestTool::Cargo,
            passed: 34,
            failed: count as u32,
            skipped: 0,
            files_not_run: 0,
            failures,
        };
        let mut card = BlockCard::new(OutputCard::Tests(report), "cargo test");
        card.target = Some(CardTarget {
            session: Some(SessionId::nil()),
            name: "claude".into(),
        });
        card
    }

    fn json(text: &str) -> BlockCard {
        BlockCard::new(read_output("curl", text, Some(0)).unwrap(), "curl")
    }

    fn placed(card: &BlockCard, width: f32, y: f32, output: OutputShown) -> PlacedCard<'_> {
        let slot = Rectangle {
            x: 40.0,
            y,
            width,
            height: 0.0,
        };
        let appearance = TerminalAppearance::default();
        PlacedCard::new(card, slot, (120, 40), output, appearance, 800.0).unwrap()
    }

    fn actions(card: &PlacedCard<'_>) -> Vec<CardAction> {
        card.buttons().iter().map(|b| b.action).collect()
    }

    #[test]
    fn a_long_list_ends_with_a_row_that_counts_the_rest() {
        let appearance = TerminalAppearance::default();
        let of = |card: &BlockCard, rows| plan(card, 120, rows, &appearance);
        let few = of(&failing(3), 40).unwrap();
        assert_eq!((few.shown, few.more), (3, false));
        let many = of(&failing(30), 60).unwrap();
        assert_eq!((many.shown, many.more), (MAX_FAILURES, true));
        // A short pane lists fewer, and a tiny one keeps the text.
        let short = of(&failing(30), 14).unwrap();
        assert!(short.shown >= 1 && short.shown < MAX_FAILURES && short.more);
        assert!(short.height < 14.0 * appearance.cell_height);
        assert_eq!(of(&failing(30), 6), None);
        assert_eq!(plan(&failing(1), 30, 40, &appearance), None);
        // Every size leaves room for the command and the prompt.
        for rows in 1..80 {
            for card in [failing(1), failing(30), json(r#"[{"a":1},{"a":2}]"#)] {
                if let Some(plan) = of(&card, rows) {
                    let free = f32::from(rows) * appearance.cell_height - plan.height;
                    assert!(free >= 2.0 * appearance.cell_height, "{rows} linhas");
                }
            }
        }
    }

    #[test]
    fn buttons_do_not_overlap_and_the_agent_is_named() {
        let mut card = failing(2);
        card.other_targets = true;
        for width in [420.0, 700.0, 1200.0] {
            let card = placed(&card, width, 100.0, OutputShown::Folded(212));
            let buttons = card.buttons();
            for (i, a) in buttons.iter().enumerate() {
                assert!(a.rect.x >= 40.0 && a.rect.x + a.rect.width <= 40.0 + width);
                assert_eq!(card.action_at(a.rect.center()), Some(a.action));
                for b in &buttons[i + 1..] {
                    assert!(a.rect.intersection(&b.rect).is_none(), "{a:?} {b:?}");
                }
            }
        }
        let wide = placed(&card, 1200.0, 100.0, OutputShown::Above);
        assert_eq!(
            actions(&wide),
            [
                CardAction::OpenFailure(0),
                CardAction::OpenFailure(1),
                CardAction::SendToAgent,
                CardAction::NextAgent,
                CardAction::RerunFailed,
            ]
        );
        assert!(wide.buttons()[2].label.contains("claude"));
        assert_eq!(wide.action_at(Point::new(60.0, 110.0)), None);
    }

    #[test]
    fn what_is_off_screen_cannot_be_clicked() {
        let card = failing(2);
        let card = placed(&card, 1200.0, -100.0, OutputShown::Above);
        let first = card.buttons()[0].rect;
        assert!(first.y < 0.0);
        assert_eq!(card.action_at(first.center()), None);
    }

    #[test]
    fn json_offers_the_text_and_the_editor() {
        let card = json(r#"[{"a":1},{"a":2}]"#);
        let card = placed(&card, 800.0, 0.0, OutputShown::Folded(1));
        assert_eq!(
            actions(&card),
            [CardAction::ToggleOutput, CardAction::OpenJson]
        );
    }

    #[test]
    fn columns_shrink_from_the_widest_and_then_drop() {
        let mut widths = [3, 40, 8];
        assert_eq!(fit_columns(&mut widths, 40), 3);
        assert_eq!(widths, [3, 23, 8]);
        let mut many = [20; 8];
        let fitting = fit_columns(&mut many, 30);
        assert!(fitting < 8);
        let used: usize = many[..fitting].iter().sum::<usize>() + (fitting - 1) * COLUMN_GAP;
        assert!(used <= 30);
        assert_eq!(fit_columns(&mut [], 30), 0);
    }

    #[test]
    fn secrets_are_hidden_by_field_name() {
        let card = json(r#"{"password":"hunter2hunter2","nome":"Ana"}"#);
        let mut placed = placed(&card, 800.0, 0.0, OutputShown::Folded(1));
        assert_eq!(placed.shown("password", "hunter2hunter2"), "hunter2hunter2");
        placed.appearance.hide_secrets = true;
        assert_eq!(placed.shown("password", "hunter2hunter2"), "••••");
        assert_eq!(placed.shown("nome", "Ana"), "Ana");
    }

    #[test]
    fn long_names_keep_the_end_and_long_values_the_start() {
        assert_eq!(clip_start("tests::caso", 6), "…:caso");
        assert_eq!(clip_end("tests::caso", 6), "tests…");
        assert_eq!(clip_start("caso", 6), "caso");
    }
}
