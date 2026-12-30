//! Charts of the Statistics screen that the activity panel does not have: commits over time, one
//! line per person, and the share of each one. The bars come from [`crate::activity_charts`],
//! and so does the geometry of the axes, so every chart of the app lines up the same way.

use std::cell::Cell;
use std::f32::consts::{FRAC_PI_2, TAU};

use iced::widget::canvas::{self, path, Frame, Geometry, LineCap, LineJoin, Path, Stroke, Text};
use iced::{alignment, mouse, Color, Pixels, Point, Radians, Rectangle, Renderer, Size, Theme};
use orbit_core::git_stats::MAX_SERIES;

use crate::activity_charts::{format_grouped, label_step, BarLayout};
use crate::i18n::{self, tr, Language};
use crate::theme::{type_scale, with_alpha, ThemeTokens};

/// Ink of what is not under the pointer while something else is.
const DIMMED: f32 = 0.16;

/// Color of a series. The order was checked for color blindness, neighbor by neighbor, on dark
/// and light canvases; the slot past the last one is everyone else, in neutral ink.
pub fn series_color(slot: usize, tokens: &ThemeTokens) -> Color {
    const DARK: [u32; MAX_SERIES] = [
        0x338ced, 0xe76624, 0x00a888, 0xd28e05, 0xe24d8b, 0x0aac23, 0x9887ef, 0xeb6263,
    ];
    const LIGHT: [u32; MAX_SERIES] = [
        0x257de0, 0xf47230, 0x00b894, 0xf2a600, 0xee7fac, 0x008a17, 0x6a4ce2, 0xec4647,
    ];
    let palette = if tokens.is_light { LIGHT } else { DARK };
    match palette.get(slot) {
        Some(hex) => Color::from_rgb8((hex >> 16) as u8, (hex >> 8) as u8, *hex as u8),
        None => tokens.text_muted,
    }
}

/// What a drawing depends on besides the data: a new key draws it again.
type Key = (u64, [u8; 4], [u8; 4], Option<usize>, bool);

fn key(version: u64, tokens: &ThemeTokens, focus: Option<usize>) -> Key {
    (
        version,
        tokens.bg_root.into_rgba8(),
        tokens.text_muted.into_rgba8(),
        focus,
        i18n::language() == Language::Portuguese,
    )
}

#[derive(Debug, Default)]
pub struct ChartState {
    cache: canvas::Cache,
    drawn: Cell<Option<Key>>,
    hovered: Option<usize>,
}

impl ChartState {
    /// Clears the drawing when anything it depends on changed.
    fn refresh(&self, key: Key) {
        if self.drawn.replace(Some(key)) != Some(key) {
            self.cache.clear();
        }
    }

    /// The hit under the pointer, when it changed since the last event.
    fn hover_change(&mut self, event: &canvas::Event, hit: Option<usize>) -> Option<Option<usize>> {
        let moved = matches!(
            event,
            canvas::Event::Mouse(mouse::Event::CursorMoved { .. } | mouse::Event::CursorLeft)
        );
        if !moved || hit == self.hovered {
            return None;
        }
        self.hovered = hit;
        Some(hit)
    }
}

fn ink(color: Color, index: usize, focus: Option<usize>) -> Color {
    if focus.is_some_and(|f| f != index) {
        with_alpha(color, DIMMED)
    } else {
        color
    }
}

// ---- Commits over time ----

#[derive(Debug, Clone)]
pub struct Line<'a> {
    pub color: Color,
    pub name: String,
    pub counts: &'a [u32],
}

pub struct LinesCanvas<'a, Message> {
    pub lines: Vec<Line<'a>>,
    /// Axis label of each point, and the longer one of its tooltip.
    pub labels: Vec<(String, String)>,
    /// Line that stays in full ink.
    pub focus: Option<usize>,
    pub hovered: Option<usize>,
    pub version: u64,
    pub tokens: ThemeTokens,
    pub on_hover: fn(Option<usize>) -> Message,
}

/// Top of the axis: the first round number that covers `max`, close to it so that small counts
/// fill the chart. Always even, for the line in the middle to be a whole number too.
fn axis_top(max: u64) -> u64 {
    let mut power = 1;
    loop {
        for step in [2, 4, 6, 8] {
            if step * power >= max {
                return step * power;
            }
        }
        if 10 * power >= max {
            return 10 * power;
        }
        power *= 10;
    }
}

/// Slope at each point of a curve that never goes past the values it joins: between two months
/// without commits it stays at zero, and a peak is never higher than the count (Fritsch and
/// Carlson). `ys` are equally spaced and the slopes are per step.
fn monotone_slopes(ys: &[f32]) -> Vec<f32> {
    let steps: Vec<f32> = ys.windows(2).map(|w| w[1] - w[0]).collect();
    let mut slopes = vec![0.0; ys.len()];
    let (Some(first), Some(last)) = (steps.first(), steps.last()) else {
        return slopes;
    };
    slopes[0] = *first;
    slopes[ys.len() - 1] = *last;
    for (i, pair) in steps.windows(2).enumerate() {
        if pair[0] * pair[1] > 0.0 {
            // Harmonic mean: at most twice the smaller step, which keeps the curve in bounds.
            slopes[i + 1] = 2.0 * pair[0] * pair[1] / (pair[0] + pair[1]);
        }
    }
    slopes
}

impl<Message> LinesCanvas<'_, Message> {
    fn points(&self) -> usize {
        self.labels.len()
    }

    fn top(&self) -> u64 {
        axis_top(
            self.lines
                .iter()
                .flat_map(|l| l.counts)
                .copied()
                .max()
                .unwrap_or(0)
                .into(),
        )
    }

    fn y(layout: BarLayout, value: u32, top: u64) -> f32 {
        layout.baseline - (f64::from(value) / top.max(1) as f64) as f32 * layout.span
    }

    fn text(&self, content: String, position: Point, align: alignment::Horizontal) -> Text {
        Text {
            content,
            position,
            color: self.tokens.text_muted,
            size: Pixels(type_scale::CAPTION),
            font: self.tokens.font_regular(),
            horizontal_alignment: align,
            vertical_alignment: alignment::Vertical::Center,
            ..Text::default()
        }
    }

    fn draw_static(&self, frame: &mut Frame, layout: BarLayout) {
        let top = self.top();
        let plot = layout.plot;
        let right = plot.x + plot.width;
        for (share, value) in [(1.0, top), (0.5, top / 2), (0.0, 0)] {
            let y = layout.baseline - layout.span * share;
            frame.stroke(
                &Path::line(Point::new(plot.x, y), Point::new(right, y)),
                Stroke::default()
                    .with_width(1.0)
                    .with_color(self.tokens.border_subtle),
            );
            frame.fill_text(self.text(
                format_grouped(value),
                Point::new(plot.x - 6.0, y),
                alignment::Horizontal::Right,
            ));
        }

        // The person with the most commits is drawn last, on top.
        for (index, line) in self.lines.iter().enumerate().rev() {
            let color = ink(line.color, index, self.focus);
            let ys: Vec<f32> = line
                .counts
                .iter()
                .map(|n| Self::y(layout, *n, top))
                .collect();
            let at = |i: usize| Point::new(layout.center_x(i), ys[i]);
            match ys.len() {
                0 => {}
                1 => frame.fill(&Path::circle(at(0), 4.0), color),
                len => {
                    let slopes = monotone_slopes(&ys);
                    let third = layout.slot / 3.0;
                    let curve = Path::new(|b| {
                        b.move_to(at(0));
                        for i in 1..len {
                            let (from, to) = (at(i - 1), at(i));
                            b.bezier_curve_to(
                                Point::new(from.x + third, from.y + slopes[i - 1] / 3.0),
                                Point::new(to.x - third, to.y - slopes[i] / 3.0),
                                to,
                            );
                        }
                    });
                    frame.stroke(
                        &curve,
                        Stroke::default()
                            .with_width(2.0)
                            .with_color(color)
                            .with_line_cap(LineCap::Round)
                            .with_line_join(LineJoin::Round),
                    );
                }
            }
        }

        // Anchored on the newest point, which always has its name.
        let widest = self
            .labels
            .iter()
            .map(|(label, _)| label.chars().count())
            .max()
            .unwrap_or(0) as f32
            * 5.6;
        // The last label is pushed left when it does not fit under its point, so it gets that room.
        let step = label_step(layout.slot, widest * 1.5 + 8.0);
        for (index, (label, _)) in self.labels.iter().enumerate() {
            if !(self.points() - 1 - index).is_multiple_of(step) {
                continue;
            }
            let half = label.chars().count() as f32 * 2.8;
            let x = layout.center_x(index).min(right + 4.0 - half).max(half);
            frame.fill_text(self.text(
                label.clone(),
                Point::new(x, plot.y + plot.height + 11.0),
                alignment::Horizontal::Center,
            ));
        }
    }

    fn draw_hover(&self, frame: &mut Frame, layout: BarLayout, index: usize) {
        const ROW: f32 = 17.0;
        const PAD: f32 = 10.0;
        let Some((_, title)) = self.labels.get(index) else {
            return;
        };
        let t = &self.tokens;
        let top = self.top();
        let plot = layout.plot;
        let x = layout.center_x(index);
        frame.stroke(
            &Path::line(Point::new(x, plot.y), Point::new(x, plot.y + plot.height)),
            Stroke::default()
                .with_width(1.0)
                .with_color(t.border_strong),
        );

        let mut rows: Vec<(&Line<'_>, u32)> = self
            .lines
            .iter()
            .filter_map(|l| Some((l, l.counts.get(index).copied().filter(|n| *n > 0)?)))
            .collect();
        for (line, n) in &rows {
            let center = Point::new(x, Self::y(layout, *n, top));
            frame.fill(&Path::circle(center, 6.0), t.bg_surface);
            frame.fill(&Path::circle(center, 4.0), line.color);
        }
        rows.sort_by_key(|(_, n)| std::cmp::Reverse(*n));

        let nobody = tr("Nenhum commit");
        let chars = rows
            .iter()
            .map(|(l, n)| l.name.chars().count() + format_grouped(u64::from(*n)).len() + 5)
            .chain([title.chars().count(), nobody.chars().count()])
            .max()
            .unwrap_or(0);
        let size = Size::new(
            chars as f32 * 6.1 + PAD * 2.0,
            ROW * (rows.len().max(1) + 1) as f32 + PAD * 1.4,
        );
        // On the side with room, so the box never covers its own point.
        let left = if x + 12.0 + size.width <= plot.x + plot.width {
            x + 12.0
        } else {
            (x - 12.0 - size.width).max(plot.x + 2.0)
        };
        let card =
            Path::rounded_rectangle(Point::new(left, plot.y + 2.0), size, t.radius_sm().into());
        frame.fill(&card, t.raised);
        frame.stroke(
            &card,
            Stroke::default()
                .with_width(1.0)
                .with_color(with_alpha(t.border_strong, 0.9)),
        );
        let line_y = |row: usize| plot.y + 2.0 + PAD * 0.7 + ROW * (row as f32 + 0.5);
        let text = |content: String, x: f32, row: usize, color: Color, align| Text {
            color,
            size: Pixels(type_scale::LABEL),
            ..self.text(content, Point::new(x, line_y(row)), align)
        };
        use alignment::Horizontal::{Left, Right};
        frame.fill_text(Text {
            font: t.font_semibold(),
            ..text(title.clone(), left + PAD, 0, t.text_primary, Left)
        });
        if rows.is_empty() {
            frame.fill_text(text(nobody.to_string(), left + PAD, 1, t.text_muted, Left));
        }
        for (row, (line, n)) in rows.iter().enumerate() {
            let row = row + 1;
            frame.fill(
                &Path::circle(Point::new(left + PAD + 3.5, line_y(row)), 3.5),
                line.color,
            );
            frame.fill_text(text(
                line.name.clone(),
                left + PAD + 13.0,
                row,
                t.text_secondary,
                Left,
            ));
            frame.fill_text(text(
                format_grouped(u64::from(*n)),
                left + size.width - PAD,
                row,
                t.text_primary,
                Right,
            ));
        }
    }
}

impl<Message> canvas::Program<Message> for LinesCanvas<'_, Message> {
    type State = ChartState;

    fn update(
        &self,
        state: &mut ChartState,
        event: canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> (canvas::event::Status, Option<Message>) {
        let layout = BarLayout::compute(bounds.size(), self.points(), false);
        let hit = cursor
            .position_in(bounds)
            .and_then(|at| layout.hit_test(at, self.points()));
        let change = state.hover_change(&event, hit);
        (canvas::event::Status::Ignored, change.map(self.on_hover))
    }

    fn draw(
        &self,
        state: &ChartState,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let size = bounds.size();
        let layout = BarLayout::compute(size, self.points(), false);
        state.refresh(key(self.version, &self.tokens, self.focus));
        let chart = state
            .cache
            .draw(renderer, size, |frame| self.draw_static(frame, layout));
        let mut overlay = Frame::new(renderer, size);
        if let Some(index) = self.hovered {
            self.draw_hover(&mut overlay, layout, index);
        }
        vec![chart, overlay.into_geometry()]
    }
}

// ---- Share of each person ----

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Slice {
    pub color: Color,
    pub value: u32,
}

pub struct ShareCanvas<Message> {
    pub slices: Vec<Slice>,
    /// Slice that stays in full ink; the middle of the ring speaks of it.
    pub focus: Option<usize>,
    /// Large and small text in the middle.
    pub center: (String, String),
    pub version: u64,
    pub tokens: ThemeTokens,
    pub on_hover: fn(Option<usize>) -> Message,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Ring {
    center: Point,
    outer: f32,
    inner: f32,
}

impl Ring {
    /// Room around the ring for the percentages.
    const MARGIN: f32 = 24.0;

    fn compute(size: Size) -> Self {
        let outer = (size.width.min(size.height) * 0.5 - Self::MARGIN).max(8.0);
        Self {
            center: Point::new(size.width * 0.5, size.height * 0.5),
            outer,
            inner: outer * 0.62,
        }
    }

    /// Which slice is at `point`; `ends` are the shares of the turn where each one ends.
    fn hit_test(&self, point: Point, ends: &[f32]) -> Option<usize> {
        let (dx, dy) = (point.x - self.center.x, point.y - self.center.y);
        let distance = dx.hypot(dy);
        if distance < self.inner || distance > self.outer {
            return None;
        }
        // Clockwise from the top, as the slices are drawn.
        let turn = (dy.atan2(dx) + FRAC_PI_2).rem_euclid(TAU) / TAU;
        ends.iter().position(|end| turn < *end)
    }
}

impl<Message> ShareCanvas<Message> {
    /// Share of the turn where each slice ends.
    fn ends(&self) -> Vec<f32> {
        let total: u64 = self.slices.iter().map(|s| u64::from(s.value)).sum();
        let mut sum = 0u64;
        self.slices
            .iter()
            .map(|s| {
                sum += u64::from(s.value);
                (sum as f64 / total.max(1) as f64) as f32
            })
            .collect()
    }

    fn draw_ring(&self, frame: &mut Frame, ring: Ring) {
        let t = &self.tokens;
        let width = ring.outer - ring.inner;
        let radius = ring.inner + width * 0.5;
        // Two pixels of canvas between neighbors.
        let gap = if self.slices.len() > 1 {
            2.0 / radius
        } else {
            0.0
        };
        let mut start = 0.0;
        for (index, (slice, end)) in self.slices.iter().zip(self.ends()).enumerate() {
            let color = ink(slice.color, index, self.focus);
            let stroke = Stroke::default().with_width(width).with_color(color);
            if self.slices.len() == 1 {
                frame.stroke(&Path::circle(ring.center, radius), stroke);
                break;
            }
            let (from, to) = (start * TAU - FRAC_PI_2, end * TAU - FRAC_PI_2);
            let middle = (from + to) * 0.5;
            // A slice too thin for the gap keeps a hairline, so nobody disappears.
            let half = ((to - from - gap) * 0.5).max(0.5 / radius);
            frame.stroke(
                &Path::new(|b| {
                    b.arc(path::Arc {
                        center: ring.center,
                        radius,
                        start_angle: Radians(middle - half),
                        end_angle: Radians(middle + half),
                    });
                }),
                stroke,
            );
            // Thinner slices have no room for a number; the list beside the ring has it.
            if end - start >= 0.03 {
                let far = ring.outer + 14.0;
                frame.fill_text(Text {
                    content: percent(end - start),
                    position: Point::new(
                        ring.center.x + middle.cos() * far,
                        ring.center.y + middle.sin() * far,
                    ),
                    color: ink(t.text_secondary, index, self.focus),
                    size: Pixels(type_scale::LABEL),
                    font: t.font_regular(),
                    horizontal_alignment: alignment::Horizontal::Center,
                    vertical_alignment: alignment::Vertical::Center,
                    ..Text::default()
                });
            }
            start = end;
        }
        let (large, small) = &self.center;
        for (content, y, size, color, font) in [
            (
                large,
                -9.0,
                type_scale::CODE,
                t.text_primary,
                t.font_semibold(),
            ),
            (
                small,
                13.0,
                type_scale::LABEL,
                t.text_muted,
                t.font_regular(),
            ),
        ] {
            frame.fill_text(Text {
                content: content.clone(),
                position: Point::new(ring.center.x, ring.center.y + y),
                color,
                size: Pixels(size),
                font,
                horizontal_alignment: alignment::Horizontal::Center,
                vertical_alignment: alignment::Vertical::Center,
                ..Text::default()
            });
        }
    }
}

/// A share as a whole percentage. Something never shows as nothing.
pub fn percent(share: f32) -> String {
    let rounded = (share * 100.0).round();
    if share > 0.0 && rounded < 1.0 {
        "<1%".to_string()
    } else {
        format!("{rounded}%")
    }
}

impl<Message> canvas::Program<Message> for ShareCanvas<Message> {
    type State = ChartState;

    fn update(
        &self,
        state: &mut ChartState,
        event: canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> (canvas::event::Status, Option<Message>) {
        let hit = cursor
            .position_in(bounds)
            .and_then(|at| Ring::compute(bounds.size()).hit_test(at, &self.ends()));
        let change = state.hover_change(&event, hit);
        (canvas::event::Status::Ignored, change.map(self.on_hover))
    }

    fn draw(
        &self,
        state: &ChartState,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let size = bounds.size();
        state.refresh(key(self.version, &self.tokens, self.focus));
        vec![state.cache.draw(renderer, size, |frame| {
            self.draw_ring(frame, Ring::compute(size))
        })]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curves_never_go_past_the_values_they_join() {
        let ys = [0.0, 0.0, 9.0, 0.0, 0.0, 3.0, 4.0, 20.0, 20.0];
        let slopes = monotone_slopes(&ys);
        for i in 1..ys.len() {
            let (a, b) = (ys[i - 1], ys[i]);
            let (c1, c2) = (a + slopes[i - 1] / 3.0, b - slopes[i] / 3.0);
            for step in 0..=20 {
                let t = step as f32 / 20.0;
                let u = 1.0 - t;
                let y = u * u * u * a + 3.0 * u * u * t * c1 + 3.0 * u * t * t * c2 + t * t * t * b;
                assert!(
                    y >= a.min(b) - 1e-3 && y <= a.max(b) + 1e-3,
                    "{y} between {a} and {b}"
                );
            }
        }
        assert_eq!(monotone_slopes(&[]), Vec::<f32>::new());
        assert_eq!(monotone_slopes(&[5.0]), [0.0]);
    }

    #[test]
    fn the_axis_stays_close_to_the_highest_count() {
        for (max, top) in [
            (0, 2),
            (2, 2),
            (3, 4),
            (9, 10),
            (10, 10),
            (11, 20),
            (36, 40),
        ] {
            assert_eq!(axis_top(max), top, "{max}");
        }
        assert_eq!(axis_top(627), 800);
        assert_eq!(axis_top(u64::from(u32::MAX)), 6_000_000_000);
    }

    #[test]
    fn the_ring_knows_the_slice_under_the_pointer() {
        let ring = Ring::compute(Size::new(200.0, 200.0));
        let ends = [0.5, 0.75, 1.0];
        let r = (ring.inner + ring.outer) * 0.5;
        let c = ring.center;
        // Right half, then the quarter from the bottom to the left, then the last quarter.
        assert_eq!(ring.hit_test(Point::new(c.x + r, c.y), &ends), Some(0));
        assert_eq!(
            ring.hit_test(Point::new(c.x - r * 0.7, c.y + r * 0.7), &ends),
            Some(1)
        );
        assert_eq!(
            ring.hit_test(Point::new(c.x - r * 0.7, c.y - r * 0.7), &ends),
            Some(2)
        );
        assert_eq!(ring.hit_test(c, &ends), None);
        assert_eq!(ring.hit_test(Point::new(1.0, 1.0), &ends), None);
    }

    #[test]
    fn percentages_never_hide_a_person() {
        assert_eq!(percent(0.0), "0%");
        assert_eq!(percent(0.001), "<1%");
        assert_eq!(percent(0.496), "50%");
        assert_eq!(percent(1.0), "100%");
    }
}
