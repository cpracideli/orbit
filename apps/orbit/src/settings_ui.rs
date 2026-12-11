//! Shared building blocks for the minimal layout v2 settings window (DESIGN-MINIMAL 4.8):
//! option rows (label + description left, control right) separated by hairlines.

use iced::widget::{column, container, horizontal_rule, horizontal_space, row, text};
use iced::{Alignment, Element, Length};

use crate::density::DensityMetrics;
use crate::theme::{self, ThemeTokens};

/// Width of the settings body column at its widest.
pub const BODY_MAX_WIDTH: f32 = 660.0;
/// Below this body width, wide controls stack under their label instead of sitting to the right.
pub const STACK_BELOW: f32 = 560.0;

/// Small section title (11.5px, `fg-3`).
pub fn section_title<'a, M: 'a>(label: &'a str, tokens: ThemeTokens) -> Element<'a, M> {
    text(label)
        .size(11.5)
        .font(tokens.font_medium())
        .color(tokens.text_muted)
        .into()
}

/// Label (13px, 500) + short description (11.5px, `fg-3`).
pub fn row_label<'a, M: 'a>(
    label: &'a str,
    description: impl Into<String>,
    tokens: ThemeTokens,
) -> Element<'a, M> {
    column![
        text(label)
            .size(13)
            .font(tokens.font_medium())
            .color(tokens.text_primary),
        text(description.into())
            .size(11.5)
            .font(tokens.font_regular())
            .color(tokens.text_muted),
    ]
    .spacing(3)
    .width(Length::Fill)
    .into()
}

/// One option row. `stacked` puts the control under the label (narrow windows).
pub fn settings_row<'a, M: 'a>(
    label: &'a str,
    description: impl Into<String>,
    control: Element<'a, M>,
    stacked: bool,
    density: DensityMetrics,
    tokens: ThemeTokens,
) -> Element<'a, M> {
    let label = row_label(label, description, tokens);
    let content: Element<'a, M> = if stacked {
        column![label, control].spacing(10).into()
    } else {
        row![
            label,
            horizontal_space().width(Length::Fixed(16.0)),
            control
        ]
        .align_y(Alignment::Center)
        .into()
    };
    container(content)
        .padding([density.settings_row_pad, 0])
        .width(Length::Fill)
        .into()
}

/// Hairline (`line`) between rows.
pub fn hairline<'a, M: 'a>() -> Element<'a, M> {
    horizontal_rule(1).style(theme::hairline_rule).into()
}

/// Stack rows with a hairline between each.
pub fn rows<'a, M: 'a>(items: Vec<Element<'a, M>>) -> Element<'a, M> {
    let mut col = column![];
    let last = items.len().saturating_sub(1);
    for (idx, item) in items.into_iter().enumerate() {
        col = col.push(item);
        if idx != last {
            col = col.push(hairline());
        }
    }
    col.width(Length::Fill).into()
}
