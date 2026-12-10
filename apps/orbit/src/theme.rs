use iced::widget::{button, container, pane_grid, text_input};
use iced::{theme::Palette, Background, Border, Color, Shadow, Theme, Vector};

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

pub fn command_input_style(_theme: &Theme, status: text_input::Status) -> text_input::Style {
    let border_color = match status {
        text_input::Status::Focused => BORDER_ACTIVE,
        text_input::Status::Hovered => BORDER_SUBTLE,
        _ => BORDER_SUBTLE,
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

pub fn tab_bar_container(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_ROOT)),
        text_color: Some(TEXT_PRIMARY),
        ..Default::default()
    }
}

pub fn tab_select_button(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let text_color = if active {
            TEXT_PRIMARY
        } else {
            match status {
                button::Status::Hovered => TEXT_PRIMARY,
                _ => TEXT_MUTED,
            }
        };

        button::Style {
            background: Some(Background::Color(Color::TRANSPARENT)),
            text_color,
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: 4.0.into(),
            },
            ..Default::default()
        }
    }
}

pub fn icon_ghost_button(_theme: &Theme, status: button::Status) -> button::Style {
    let (bg, text_color) = match status {
        button::Status::Hovered => (BG_SURFACE_ALT, TEXT_PRIMARY),
        button::Status::Pressed => (BG_SURFACE, TEXT_PRIMARY),
        _ => (Color::TRANSPARENT, TEXT_MUTED),
    };

    button::Style {
        background: Some(Background::Color(bg)),
        text_color,
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: 4.0.into(),
        },
        ..Default::default()
    }
}

pub fn pane_grid_style(_theme: &Theme) -> pane_grid::Style {
    pane_grid::Style {
        hovered_region: pane_grid::Highlight {
            background: Background::Color(Color::from_rgba(ACCENT.r, ACCENT.g, ACCENT.b, 0.18)),
            border: Border {
                color: BORDER_ACTIVE,
                width: 2.0,
                radius: 4.0.into(),
            },
        },
        picked_split: pane_grid::Line {
            color: BORDER_ACTIVE,
            width: 3.0,
        },
        hovered_split: pane_grid::Line {
            color: Color::from_rgba(ACCENT.r, ACCENT.g, ACCENT.b, 0.75),
            width: 2.0,
        },
    }
}

pub fn pane_content_style(focused: bool, multi_pane: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let (border_color, border_width) = if multi_pane {
            if focused {
                (BORDER_ACTIVE, 1.5)
            } else {
                (BORDER_SUBTLE, 1.0)
            }
        } else {
            (Color::TRANSPARENT, 0.0)
        };

        container::Style {
            background: Some(Background::Color(BG_ROOT)),
            border: Border {
                color: border_color,
                width: border_width,
                radius: if multi_pane { 4.0.into() } else { 0.0.into() },
            },
            text_color: Some(TEXT_PRIMARY),
            ..Default::default()
        }
    }
}

pub fn pane_header_container(focused: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(Background::Color(if focused {
            BG_SURFACE_ALT
        } else {
            BG_SIDEBAR
        })),
        border: Border {
            color: BORDER_SUBTLE,
            width: 0.0,
            radius: 0.0.into(),
        },
        text_color: Some(if focused { TEXT_PRIMARY } else { TEXT_MUTED }),
        ..Default::default()
    }
}

pub fn palette_backdrop(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(Color::from_rgba(
            0.020, 0.024, 0.035, 0.68,
        ))),
        ..Default::default()
    }
}

pub fn palette_card(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_SIDEBAR)),
        border: Border {
            color: BORDER_SUBTLE,
            width: 1.0,
            radius: 10.0.into(),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.55),
            offset: Vector::new(0.0, 12.0),
            blur_radius: 28.0,
        },
        text_color: Some(TEXT_PRIMARY),
    }
}

pub fn palette_item_button(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let bg = if selected {
            BG_SURFACE_ALT
        } else {
            match status {
                button::Status::Hovered => BG_SURFACE,
                _ => Color::TRANSPARENT,
            }
        };

        let border_color = if selected {
            BORDER_ACTIVE
        } else {
            Color::TRANSPARENT
        };

        button::Style {
            background: Some(Background::Color(bg)),
            text_color: TEXT_PRIMARY,
            border: Border {
                color: border_color,
                width: if selected { 1.0 } else { 0.0 },
                radius: 6.0.into(),
            },
            ..Default::default()
        }
    }
}

pub fn shortcut_badge(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_ROOT)),
        border: Border {
            color: BORDER_SUBTLE,
            width: 1.0,
            radius: 4.0.into(),
        },
        text_color: Some(TEXT_MUTED),
        ..Default::default()
    }
}

pub fn empty_state_card(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_SIDEBAR)),
        border: Border {
            color: BORDER_SUBTLE,
            width: 1.0,
            radius: 8.0.into(),
        },
        text_color: Some(TEXT_PRIMARY),
        ..Default::default()
    }
}

pub fn block_bar_container(status_color: Color) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(Background::Color(BG_SURFACE)),
        border: Border {
            color: Color::from_rgba(status_color.r, status_color.g, status_color.b, 0.35),
            width: 1.0,
            radius: 0.0.into(),
        },
        text_color: Some(TEXT_PRIMARY),
        ..Default::default()
    }
}

pub fn block_action_button(_theme: &Theme, status: button::Status) -> button::Style {
    let (bg, border_color) = match status {
        button::Status::Hovered => (BG_SURFACE_ALT, BORDER_ACTIVE),
        button::Status::Pressed => (BG_SIDEBAR, BORDER_ACTIVE),
        _ => (BG_SIDEBAR, BORDER_SUBTLE),
    };

    button::Style {
        background: Some(Background::Color(bg)),
        text_color: TEXT_PRIMARY,
        border: Border {
            color: border_color,
            width: 1.0,
            radius: 4.0.into(),
        },
        ..Default::default()
    }
}

pub fn mode_badge_button(color: Color) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let alpha = match status {
            button::Status::Hovered => 0.26,
            button::Status::Pressed => 0.32,
            _ => 0.16,
        };
        button::Style {
            background: Some(Background::Color(Color::from_rgba(
                color.r, color.g, color.b, alpha,
            ))),
            text_color: color,
            border: Border {
                color: Color::from_rgba(color.r, color.g, color.b, 0.50),
                width: 1.0,
                radius: 4.0.into(),
            },
            ..Default::default()
        }
    }
}

/// Solid geometric circle dot for status indicators (zero emojis).
pub fn status_dot(color: Color, size: f32) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(Background::Color(color)),
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: (size / 2.0).into(),
        },
        ..Default::default()
    }
}

pub fn nav_item_button_with_alert(
    active: bool,
    alert: bool,
    pulse: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let bg = if active {
            BG_SURFACE_ALT
        } else if alert {
            let alpha = if pulse { 0.16 } else { 0.10 };
            Color::from_rgba(WARNING.r, WARNING.g, WARNING.b, alpha)
        } else {
            match status {
                button::Status::Hovered => BG_SURFACE,
                _ => Color::TRANSPARENT,
            }
        };

        let (border_color, border_width) = if alert {
            let alpha = if pulse { 0.90 } else { 0.50 };
            (
                Color::from_rgba(WARNING.r, WARNING.g, WARNING.b, alpha),
                1.0,
            )
        } else if active {
            (BORDER_ACTIVE, 1.0)
        } else {
            (Color::TRANSPARENT, 0.0)
        };

        button::Style {
            background: Some(Background::Color(bg)),
            text_color: if active || alert {
                TEXT_PRIMARY
            } else {
                TEXT_MUTED
            },
            border: Border {
                color: border_color,
                width: border_width,
                radius: 6.0.into(),
            },
            ..Default::default()
        }
    }
}

pub fn tab_pill_container_with_alert(
    active: bool,
    alert: bool,
    pulse: bool,
) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let bg = if active {
            BG_SURFACE_ALT
        } else if alert {
            let alpha = if pulse { 0.18 } else { 0.10 };
            Color::from_rgba(WARNING.r, WARNING.g, WARNING.b, alpha)
        } else {
            BG_SIDEBAR
        };

        let border_color = if alert {
            let alpha = if pulse { 0.95 } else { 0.55 };
            Color::from_rgba(WARNING.r, WARNING.g, WARNING.b, alpha)
        } else if active {
            BORDER_ACTIVE
        } else {
            BORDER_SUBTLE
        };

        container::Style {
            background: Some(Background::Color(bg)),
            border: Border {
                color: border_color,
                width: 1.0,
                radius: 6.0.into(),
            },
            text_color: Some(if active || alert {
                TEXT_PRIMARY
            } else {
                TEXT_MUTED
            }),
            ..Default::default()
        }
    }
}

pub fn agent_picker_item_button(
    selected: bool,
    available: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        if !available {
            return button::Style {
                background: Some(Background::Color(Color::from_rgba(
                    BG_SURFACE.r,
                    BG_SURFACE.g,
                    BG_SURFACE.b,
                    0.45,
                ))),
                text_color: TEXT_MUTED,
                border: Border {
                    color: BORDER_SUBTLE,
                    width: 1.0,
                    radius: 6.0.into(),
                },
                ..Default::default()
            };
        }

        let bg = if selected {
            BG_SURFACE_ALT
        } else {
            match status {
                button::Status::Hovered => BG_SURFACE,
                button::Status::Pressed => BG_SURFACE_ALT,
                _ => BG_ROOT,
            }
        };

        let border_color = if selected {
            BORDER_ACTIVE
        } else {
            match status {
                button::Status::Hovered => BORDER_ACTIVE,
                _ => BORDER_SUBTLE,
            }
        };

        button::Style {
            background: Some(Background::Color(bg)),
            text_color: TEXT_PRIMARY,
            border: Border {
                color: border_color,
                width: 1.0,
                radius: 6.0.into(),
            },
            ..Default::default()
        }
    }
}

pub fn notification_banner_container(pulse: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let bg_alpha = if pulse { 0.20 } else { 0.13 };
        let border_alpha = if pulse { 0.90 } else { 0.55 };
        container::Style {
            background: Some(Background::Color(Color::from_rgba(
                WARNING.r, WARNING.g, WARNING.b, bg_alpha,
            ))),
            border: Border {
                color: Color::from_rgba(WARNING.r, WARNING.g, WARNING.b, border_alpha),
                width: 1.0,
                radius: 6.0.into(),
            },
            text_color: Some(TEXT_PRIMARY),
            ..Default::default()
        }
    }
}

pub fn warning_action_button(_theme: &Theme, status: button::Status) -> button::Style {
    let bg = match status {
        button::Status::Hovered => Color::from_rgb(0.900, 0.675, 0.200),
        button::Status::Pressed => Color::from_rgb(0.730, 0.520, 0.100),
        _ => WARNING,
    };

    button::Style {
        background: Some(Background::Color(bg)),
        text_color: BG_ROOT,
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: 5.0.into(),
        },
        ..Default::default()
    }
}
