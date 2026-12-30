//! Pieces shared by the screens: key caps, dialogs over the window, empty states and labels.
//! Colors and sizes come from `theme.rs`; motion from `motion.rs`.

use iced::widget::canvas::{self, Canvas, Frame, Geometry, Path, Stroke};
use iced::widget::{
    button, column, container, horizontal_rule, horizontal_space, mouse_area, row, scrollable,
    stack, text, text_input,
};
use iced::{
    alignment, mouse, Alignment, Color, Element, Length, Padding, Point, Rectangle, Renderer,
    Theme, Vector,
};

use crate::icons::{self, Icon};
use crate::motion;
use crate::theme::{self, space, type_scale, with_alpha, ThemeTokens};

// ---- Keyboard ----

/// The keys of a shortcut (`Ctrl+Shift+A`), one cap for each.
pub fn keys<'a, M: 'a>(shortcut: &str, tokens: ThemeTokens) -> Element<'a, M> {
    let mut caps = row![].spacing(space::XXS + 1.0).align_y(Alignment::Center);
    for key in split_keys(shortcut) {
        caps = caps.push(
            container(
                text(key.to_string())
                    .size(type_scale::CAPTION)
                    .font(tokens.font_medium())
                    .color(tokens.text_secondary),
            )
            .height(Length::Fixed(18.0))
            .center_y(Length::Fixed(18.0))
            .padding([0.0, 5.0])
            .style(theme::shortcut_badge),
        );
    }
    caps.into()
}

/// The parts of a shortcut. The plus key itself (`Ctrl++`) is a part too.
fn split_keys(shortcut: &str) -> Vec<&str> {
    let mut parts: Vec<&str> = shortcut
        .split('+')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    if shortcut.trim_end().ends_with("++") || shortcut.trim() == "+" {
        parts.push("+");
    }
    parts
}

/// A key and what it does, for the foot of a dialog.
pub fn key_hint<'a, M: 'a>(shortcut: &str, does: &'a str, tokens: ThemeTokens) -> Element<'a, M> {
    row![
        keys(shortcut, tokens),
        text(does)
            .size(type_scale::META)
            .font(tokens.font_regular())
            .color(tokens.text_muted),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .into()
}

/// Hints written as "Enter: Abrir · Esc: Fechar", as they are in the catalog: each key turns into
/// a cap and what it does follows in lowercase. Text with no key stays as it is.
pub fn hints<'a, M: 'a>(label: &str, tokens: ThemeTokens) -> Element<'a, M> {
    let word = |value: String| {
        text(value)
            .size(type_scale::META)
            .font(tokens.font_regular())
            .color(tokens.text_muted)
            .wrapping(text::Wrapping::None)
    };
    let mut line = row![].spacing(space::MD).align_y(Alignment::Center);
    for part in label.split(" · ") {
        line = match split_hint(part) {
            Some((key, does)) => line.push(
                row![keys(key, tokens), word(does)]
                    .spacing(6)
                    .align_y(Alignment::Center),
            ),
            None => line.push(word(part.to_string())),
        };
    }
    line.into()
}

/// The key and what it does in "Enter: Abrir". The arrows and Enter show their symbol.
fn split_hint(part: &str) -> Option<(&str, String)> {
    let (key, does) = part.split_once(": ")?;
    let key = match key.trim() {
        "Setas" | "Arrows" => "↑↓",
        "Enter" => "↵",
        "Shift+Enter" => "Shift+↵",
        other => other,
    };
    let mut letters = does.trim().chars();
    let first = letters.next()?;
    Some((key, first.to_lowercase().chain(letters).collect()))
}

// ---- Dialogs ----

/// The area behind a dialog. A click there closes it.
pub fn backdrop<'a, M: Clone + 'a>(close: M) -> Element<'a, M> {
    mouse_area(
        container(horizontal_space())
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .on_press(close)
    .into()
}

/// A dialog over the window, `top` below its edge, with the veil that sets it apart.
pub fn dialog<'a, M: 'a>(
    card: impl Into<Element<'a, M>>,
    top: f32,
    tokens: ThemeTokens,
) -> Element<'a, M> {
    motion::reveal(
        container(card)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .padding(Padding {
                top,
                ..Padding::from(space::XL)
            }),
        tokens.backdrop,
    )
}

/// Where the palette and the other quick lists open: a little above the middle, lower on tall
/// windows, so the field stays at the same height for the eyes.
pub fn command_top(window_height: f32) -> f32 {
    (window_height * 0.12).clamp(56.0, 128.0).round()
}

/// The field at the top of a quick list: no box of its own, the card is the field.
pub fn command_field<'a, M: Clone + 'a>(
    icon: Icon,
    placeholder: &str,
    value: &str,
    id: text_input::Id,
    on_input: impl Fn(String) -> M + 'a,
    on_submit: M,
    tokens: ThemeTokens,
) -> Element<'a, M> {
    row![
        icons::icon(icon, 16.0, tokens.text_muted),
        text_input(placeholder, value)
            .id(id)
            .on_input(on_input)
            .on_submit(on_submit)
            .font(tokens.font_regular())
            .padding([4, 0])
            .size(type_scale::FIELD)
            .style(theme::palette_search_input),
    ]
    .spacing(space::MD)
    .align_y(Alignment::Center)
    .width(Length::Fill)
    .into()
}

/// Card of a quick list: field, list and keys, split by lines that reach the edges.
pub fn command_card<'a, M: 'a>(
    head: impl Into<Element<'a, M>>,
    list: impl Into<Element<'a, M>>,
    foot: impl Into<Element<'a, M>>,
    size: (f32, f32),
) -> Element<'a, M> {
    let line = || horizontal_rule(1).style(theme::hairline_rule);
    container(column![
        container(head)
            .height(Length::Fixed(52.0))
            .center_y(Length::Fixed(52.0))
            .padding([0.0, space::LG]),
        line(),
        container(
            scrollable(container(list).padding(space::SM).width(Length::Fill))
                .height(Length::Shrink)
                .width(Length::Fill)
                .direction(theme::thin_scroll())
                .style(theme::subtle_scrollbar)
        )
        .max_height((size.1 - 52.0 - 40.0 - 4.0).max(80.0)),
        line(),
        container(foot)
            .height(Length::Fixed(40.0))
            .center_y(Length::Fixed(40.0))
            .padding([0.0, space::LG]),
    ])
    // The lines and the scroll bar stay inside the 1px edge.
    .padding(1)
    .width(Length::Fixed(size.0))
    .max_height(size.1)
    .style(theme::palette_card)
    .into()
}

// ---- Labels ----

/// Name of a group of rows.
pub fn group_label<'a, M: 'a>(label: &'a str, tokens: ThemeTokens) -> Element<'a, M> {
    text(label)
        .size(type_scale::LABEL)
        .font(tokens.font_medium())
        .color(tokens.text_muted)
        .into()
}

/// Thin bar filled up to `fraction` (0 to 1).
pub fn progress<'a, M: 'a>(fraction: f32, color: Color) -> Element<'a, M> {
    const HEIGHT: f32 = 6.0;
    let filled = (fraction.clamp(0.0, 1.0) * 1000.0).round() as u16;
    let mut bar = row![].height(Length::Fixed(HEIGHT));
    if filled > 0 {
        bar = bar.push(
            container(horizontal_space())
                .width(Length::FillPortion(filled))
                .height(Length::Fixed(HEIGHT))
                .style(theme::flow_progress_fill(color)),
        );
    }
    if filled < 1000 {
        bar = bar.push(iced::widget::Space::with_width(Length::FillPortion(
            1000 - filled,
        )));
    }
    container(bar)
        .width(Length::Fill)
        .height(Length::Fixed(HEIGHT))
        .style(theme::flow_progress_track)
        .into()
}

// ---- Rows ----

/// Row of a side list: quiet, with a fill that fades in under the pointer and a steady one when
/// it is the current item.
pub fn list_row<'a, M: Clone + 'a>(
    content: impl Into<Element<'a, M>>,
    active: bool,
    on_press: Option<M>,
    tokens: ThemeTokens,
) -> Element<'a, M> {
    motion::hover(
        button(content)
            .width(Length::Fill)
            .padding([6, 10])
            .style(theme::quiet_row(active))
            .on_press_maybe(on_press),
        if active {
            Color::TRANSPARENT
        } else {
            tokens.hover
        },
        tokens.radius_control(),
    )
}

/// Name of a section of a side list, aligned with its rows, and what sits at its right end.
pub fn section<'a, M: 'a>(
    label: &'a str,
    trailing: impl Into<Element<'a, M>>,
    tokens: ThemeTokens,
) -> Element<'a, M> {
    container(
        row![
            group_label(label, tokens),
            horizontal_space(),
            trailing.into()
        ]
        .align_y(Alignment::Center),
    )
    .height(Length::Fixed(24.0))
    .center_y(Length::Fixed(24.0))
    .padding(Padding {
        left: 10.0,
        ..Padding::ZERO
    })
    .into()
}

/// A count at the right end of a section or row.
pub fn count<'a, M: 'a>(value: usize, tokens: ThemeTokens) -> Element<'a, M> {
    container(
        text(value.to_string())
            .size(type_scale::LABEL)
            .font(tokens.font_regular())
            .color(tokens.text_muted),
    )
    .padding([0, 8])
    .into()
}

// ---- Empty states ----

/// A screen with nothing in it yet: what it is for and the next step.
pub fn empty_state<'a, M: 'a>(
    icon: Icon,
    title: impl text::IntoFragment<'a>,
    body: impl text::IntoFragment<'a>,
    actions: Vec<Element<'a, M>>,
    tokens: ThemeTokens,
) -> Element<'a, M> {
    let mark = stack![
        Canvas::new(Rings { tokens })
            .width(Length::Fixed(Rings::SIDE))
            .height(Length::Fixed(Rings::SIDE)),
        container(icons::icon(icon, 20.0, tokens.text_secondary))
            .width(Length::Fixed(Rings::SIDE))
            .height(Length::Fixed(Rings::SIDE))
            .center_x(Length::Fixed(Rings::SIDE))
            .center_y(Length::Fixed(Rings::SIDE)),
    ];
    let mut content = column![
        mark,
        text(title)
            .size(type_scale::FIELD)
            .font(tokens.font_semibold())
            .color(tokens.text_primary)
            .align_x(alignment::Horizontal::Center),
        container(centered(&body.into_fragment(), tokens)).padding(Padding {
            top: 6.0,
            ..Padding::ZERO
        }),
    ]
    .align_x(Alignment::Center);
    if !actions.is_empty() {
        content = content.push(
            container(row(actions).spacing(space::SM).align_y(Alignment::Center)).padding(
                Padding {
                    top: space::LG,
                    ..Padding::ZERO
                },
            ),
        );
    }
    content.into()
}

/// Short text on centered lines of similar length. iced 0.13 aligns a paragraph as a block, with
/// its lines to the left, so each line is a text of its own.
fn centered<'a, M: 'a>(body: &str, tokens: ThemeTokens) -> Element<'a, M> {
    let mut lines = column![].spacing(2).align_x(Alignment::Center);
    for line in balanced_lines(body, 54) {
        lines = lines.push(
            text(line)
                .size(type_scale::BODY)
                .font(tokens.font_regular())
                .color(tokens.text_muted),
        );
    }
    lines.into()
}

/// Splits `body` in the fewest lines of up to `max` letters, close to each other in length.
fn balanced_lines(body: &str, max: usize) -> Vec<String> {
    let total = body.chars().count();
    let target = total.div_ceil(total.div_ceil(max).max(1)).max(1);
    let mut lines: Vec<String> = Vec::new();
    for word in body.split_whitespace() {
        let word_len = word.chars().count();
        match lines.last_mut() {
            // A line may pass the target by half a word, so the last one is not left alone.
            Some(line) if line.chars().count() + 1 + word_len / 2 <= target => {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(word.to_string()),
        }
    }
    lines
}

/// Two orbits around the icon of an empty state, with a small body on each.
#[derive(Debug, Clone, Copy)]
struct Rings {
    tokens: ThemeTokens,
}

impl Rings {
    const SIDE: f32 = 112.0;
}

impl<M> canvas::Program<M> for Rings {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let t = &self.tokens;
        let center = frame.center();
        frame.fill(
            &Path::circle(center, 22.0),
            if t.is_light { t.bg_surface } else { t.hover },
        );
        for (radius, ink) in [(22.0, t.line2), (36.0, t.line2), (50.0, t.line)] {
            frame.stroke(
                &Path::circle(center, radius),
                Stroke::default().with_width(1.0).with_color(ink),
            );
        }
        let on_orbit = |radius: f32, degrees: f32| {
            let angle = degrees.to_radians();
            center + Vector::new(angle.cos() * radius, -angle.sin() * radius)
        };
        let body = |frame: &mut Frame, at: Point, radius: f32, color| {
            frame.fill(&Path::circle(at, radius), color);
        };
        let near = on_orbit(36.0, 38.0);
        body(&mut frame, near, 7.0, with_alpha(t.accent, 0.16));
        body(&mut frame, near, 3.0, t.accent);
        body(&mut frame, on_orbit(50.0, 205.0), 2.0, t.fg4);
        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_split_into_caps() {
        assert_eq!(split_keys("Ctrl+Shift+A"), ["Ctrl", "Shift", "A"]);
        assert_eq!(split_keys("Ctrl+,"), ["Ctrl", ","]);
        assert_eq!(split_keys("Ctrl++"), ["Ctrl", "+"]);
        assert_eq!(split_keys("↑↓"), ["↑↓"]);
        assert!(split_keys("").is_empty());
    }

    #[test]
    fn hints_split_into_key_and_action() {
        assert_eq!(split_hint("Enter: Abrir"), Some(("↵", "abrir".into())));
        assert_eq!(split_hint("Setas: Navegar"), Some(("↑↓", "navegar".into())));
        assert_eq!(split_hint("Esc: Fechar"), Some(("Esc", "fechar".into())));
        assert_eq!(split_hint("4 comandos"), None);
    }

    #[test]
    fn centered_text_keeps_every_word_on_even_lines() {
        let body = "Os agentes de todos os seus projetos aparecem aqui, e você responde a eles sem trocar de aba.";
        let lines = balanced_lines(body, 54);
        assert_eq!(lines.join(" "), body);
        assert_eq!(lines.len(), 2, "{lines:?}");
        let sizes: Vec<usize> = lines.iter().map(|l| l.chars().count()).collect();
        assert!(sizes[0].abs_diff(sizes[1]) < 12, "{lines:?}");
        assert_eq!(balanced_lines("Uma linha", 54), ["Uma linha"]);
        assert!(balanced_lines("", 54).is_empty());
    }

    #[test]
    fn quick_lists_open_at_a_comfortable_height() {
        assert_eq!(command_top(520.0), 62.0);
        assert_eq!(command_top(900.0), 108.0);
        assert_eq!(command_top(2000.0), 128.0);
    }
}
