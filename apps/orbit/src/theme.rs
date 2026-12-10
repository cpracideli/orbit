use iced::widget::{button, container, text_input};
use iced::{theme::Palette, Background, Border, Color, Theme};

pub const BG_ROOT: Color = Color::from_rgb(0.055, 0.067, 0.090);
pub const BG_SIDEBAR: Color = Color::from_rgb(0.075, 0.090, 0.122);
pub const BG_SURFACE: Color = Color::from_rgb(0.094, 0.114, 0.153);
pub const BG_SURFACE_ALT: Color = Color::from_rgb(0.118, 0.145, 0.196);
#[allow(dead_code)]
pub const BG_INPUT: Color = Color::from_rgb(0.071, 0.086, 0.118);

pub const BORDER_SUBTLE: Color = Color::from_rgb(0.145, 0.176, 0.239);
pub const BORDER_ACTIVE: Color = Color::from_rgb(0.298, 0.604, 1.0);

pub const TEXT_PRIMARY: Color = Color::from_rgb(0.902, 0.929, 0.953);
pub const TEXT_MUTED: Color = Color::from_rgb(0.545, 0.580, 0.620);

pub const ACCENT: Color = Color::from_rgb(0.298, 0.604, 1.0);
pub const SUCCESS: Color = Color::from_rgb(0.247, 0.725, 0.314);
pub const DANGER: Color = Color::from_rgb(248.0 / 255.0, 81.0 / 255.0, 73.0 / 255.0);
pub const WARNING: Color = Color::from_rgb(0.824, 0.600, 0.133);

pub fn orbit_theme() -> Theme {
    Theme::custom(
        "Orbit Dark".to_string(),
        Palette {
            background: BG_ROOT,
            text: TEXT_PRIMARY,
            primary: ACCENT,
            success: SUCCESS,
            danger: DANGER,
        },
    )
}

pub fn sidebar_container(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_SIDEBAR)),
        text_color: Some(TEXT_PRIMARY),
        ..Default::default()
    }
}

pub fn topbar_container(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_SIDEBAR)),
        border: Border {
            color: BORDER_SUBTLE,
            width: 0.0,
            radius: 0.0.into(),
        },
        text_color: Some(TEXT_PRIMARY),
        ..Default::default()
    }
}

#[allow(dead_code)]
pub fn block_card(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_SURFACE)),
        border: Border {
            color: BORDER_SUBTLE,
            width: 1.0,
            radius: 8.0.into(),
        },
        text_color: Some(TEXT_PRIMARY),
        ..Default::default()
    }
}

#[allow(dead_code)]
pub fn composer_container(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_SIDEBAR)),
        border: Border {
            color: BORDER_SUBTLE,
            width: 1.0,
            radius: 10.0.into(),
        },
        text_color: Some(TEXT_PRIMARY),
        ..Default::default()
    }
}

pub fn status_badge(color: Color) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(Background::Color(Color::from_rgba(
            color.r, color.g, color.b, 0.16,
        ))),
        border: Border {
            color: Color::from_rgba(color.r, color.g, color.b, 0.45),
            width: 1.0,
            radius: 4.0.into(),
        },
        text_color: Some(color),
        ..Default::default()
    }
}

pub fn nav_item_button(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let bg = if active {
            BG_SURFACE_ALT
        } else {
            match status {
                button::Status::Hovered => BG_SURFACE,
                _ => Color::TRANSPARENT,
            }
        };

        let border_color = if active {
            BORDER_ACTIVE
        } else {
            Color::TRANSPARENT
        };

        button::Style {
            background: Some(Background::Color(bg)),
            text_color: if active { TEXT_PRIMARY } else { TEXT_MUTED },
            border: Border {
                color: border_color,
                width: if active { 1.0 } else { 0.0 },
                radius: 6.0.into(),
            },
            ..Default::default()
        }
    }
}

#[allow(dead_code)]
pub fn primary_button(_theme: &Theme, status: button::Status) -> button::Style {
    let bg = match status {
        button::Status::Hovered => Color::from_rgb(0.365, 0.655, 1.0),
        button::Status::Pressed => Color::from_rgb(0.220, 0.510, 0.900),
        _ => ACCENT,
    };

    button::Style {
        background: Some(Background::Color(bg)),
        text_color: BG_ROOT,
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: 6.0.into(),
        },
        ..Default::default()
    }
}

pub fn secondary_button(_theme: &Theme, status: button::Status) -> button::Style {
    let bg = match status {
        button::Status::Hovered => BG_SURFACE_ALT,
        button::Status::Pressed => BG_SURFACE,
        _ => BG_SURFACE,
    };

    button::Style {
        background: Some(Background::Color(bg)),
        text_color: TEXT_PRIMARY,
        border: Border {
            color: BORDER_SUBTLE,
            width: 1.0,
            radius: 6.0.into(),
        },
        ..Default::default()
    }
}

#[allow(dead_code)]
pub fn command_input_style(_theme: &Theme, status: text_input::Status) -> text_input::Style {
    let border_color = match status {
        text_input::Status::Focused => BORDER_ACTIVE,
        text_input::Status::Hovered => BORDER_SUBTLE,
        _ => Color::TRANSPARENT,
    };

    text_input::Style {
        background: Background::Color(BG_INPUT),
        border: Border {
            color: border_color,
            width: 1.0,
            radius: 6.0.into(),
        },
        icon: TEXT_MUTED,
        placeholder: TEXT_MUTED,
        value: TEXT_PRIMARY,
        selection: Color::from_rgba(ACCENT.r, ACCENT.g, ACCENT.b, 0.35),
    }
}
