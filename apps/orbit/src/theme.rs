use iced::widget::{button, container, pane_grid, text_input};
use iced::{theme::Palette, Background, Border, Color, Shadow, Theme, Vector};
use orbit_core::ThemeMode;

/// Semantic UI color tokens for Orbit Dark and Orbit Light themes.
#[derive(Debug, Clone, Copy)]
pub struct ThemeTokens {
    pub bg_root: Color,
    pub bg_sidebar: Color,
    pub bg_surface: Color,
    pub bg_surface_alt: Color,
    pub bg_input: Color,
    pub border_subtle: Color,
    pub border_active: Color,
    pub text_primary: Color,
    pub text_muted: Color,
    pub accent: Color,
    pub accent_hover: Color,
    pub accent_pressed: Color,
    pub on_accent: Color,
    pub success: Color,
    pub danger: Color,
    pub warning: Color,
    pub warning_hover: Color,
    pub warning_pressed: Color,
    pub backdrop: Color,
    pub shadow: Color,
    pub is_light: bool,
}

pub const DARK: ThemeTokens = ThemeTokens {
    bg_root: Color::from_rgb(0.055, 0.067, 0.090), // #0e1117
    bg_sidebar: Color::from_rgb(0.075, 0.090, 0.122), // #13171f
    bg_surface: Color::from_rgb(0.094, 0.114, 0.153), // #181d27
    bg_surface_alt: Color::from_rgb(0.118, 0.145, 0.196), // #1e2532
    bg_input: Color::from_rgb(0.071, 0.086, 0.118), // #12161e
    border_subtle: Color::from_rgb(0.145, 0.176, 0.239), // #252d3d
    border_active: Color::from_rgb(0.298, 0.604, 1.0), // #4c9aff
    text_primary: Color::from_rgb(0.902, 0.929, 0.953), // #e6edf3
    text_muted: Color::from_rgb(0.545, 0.580, 0.620), // #8b949e
    accent: Color::from_rgb(0.298, 0.604, 1.0),    // #4c9aff
    accent_hover: Color::from_rgb(0.365, 0.655, 1.0),
    accent_pressed: Color::from_rgb(0.220, 0.510, 0.900),
    on_accent: Color::from_rgb(0.055, 0.067, 0.090),
    success: Color::from_rgb(0.247, 0.725, 0.314), // #3fb950
    danger: Color::from_rgb(248.0 / 255.0, 81.0 / 255.0, 73.0 / 255.0), // #f85149
    warning: Color::from_rgb(0.824, 0.600, 0.133), // #d29922
    warning_hover: Color::from_rgb(0.900, 0.675, 0.200),
    warning_pressed: Color::from_rgb(0.730, 0.520, 0.100),
    backdrop: Color::from_rgba(0.020, 0.024, 0.035, 0.68),
    shadow: Color::from_rgba(0.0, 0.0, 0.0, 0.55),
    is_light: false,
};

pub const LIGHT: ThemeTokens = ThemeTokens {
    bg_root: Color::from_rgb(1.0, 1.0, 1.0), // #ffffff
    bg_sidebar: Color::from_rgb(243.0 / 255.0, 245.0 / 255.0, 248.0 / 255.0), // #f3f5f8
    bg_surface: Color::from_rgb(234.0 / 255.0, 238.0 / 255.0, 243.0 / 255.0), // #eaeef3
    bg_surface_alt: Color::from_rgb(220.0 / 255.0, 227.0 / 255.0, 236.0 / 255.0), // #dce3ec
    bg_input: Color::from_rgb(1.0, 1.0, 1.0), // #ffffff
    border_subtle: Color::from_rgb(208.0 / 255.0, 215.0 / 255.0, 222.0 / 255.0), // #d0d7de
    border_active: Color::from_rgb(9.0 / 255.0, 105.0 / 255.0, 218.0 / 255.0), // #0969da
    text_primary: Color::from_rgb(31.0 / 255.0, 35.0 / 255.0, 40.0 / 255.0), // #1f2328
    text_muted: Color::from_rgb(89.0 / 255.0, 99.0 / 255.0, 110.0 / 255.0), // #59636e
    accent: Color::from_rgb(9.0 / 255.0, 105.0 / 255.0, 218.0 / 255.0), // #0969da
    accent_hover: Color::from_rgb(5.0 / 255.0, 88.0 / 255.0, 190.0 / 255.0),
    accent_pressed: Color::from_rgb(3.0 / 255.0, 73.0 / 255.0, 161.0 / 255.0),
    on_accent: Color::from_rgb(1.0, 1.0, 1.0),
    success: Color::from_rgb(26.0 / 255.0, 127.0 / 255.0, 55.0 / 255.0), // #1a7f37
    danger: Color::from_rgb(207.0 / 255.0, 34.0 / 255.0, 46.0 / 255.0),  // #cf222e
    warning: Color::from_rgb(154.0 / 255.0, 103.0 / 255.0, 0.0),         // #9a6700
    warning_hover: Color::from_rgb(132.0 / 255.0, 88.0 / 255.0, 0.0),
    warning_pressed: Color::from_rgb(110.0 / 255.0, 72.0 / 255.0, 0.0),
    backdrop: Color::from_rgba(0.10, 0.14, 0.20, 0.42),
    shadow: Color::from_rgba(0.06, 0.10, 0.16, 0.22),
    is_light: true,
};

pub fn tokens(mode: ThemeMode) -> &'static ThemeTokens {
    match mode {
        ThemeMode::Dark => &DARK,
        ThemeMode::Light => &LIGHT,
    }
}

pub fn tokens_from_theme(theme: &Theme) -> &'static ThemeTokens {
    let bg = theme.palette().background;
    let luma = 0.2126 * bg.r + 0.7152 * bg.g + 0.0722 * bg.b;
    if luma > 0.5 {
        &LIGHT
    } else {
        &DARK
    }
}

pub fn orbit_theme(mode: ThemeMode) -> Theme {
    let t = tokens(mode);
    let name = match mode {
        ThemeMode::Dark => "Orbit Dark",
        ThemeMode::Light => "Orbit Light",
    };
    Theme::custom(
        name.to_string(),
        Palette {
            background: t.bg_root,
            text: t.text_primary,
            primary: t.accent,
            success: t.success,
            danger: t.danger,
        },
    )
}

pub fn sidebar_container(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        background: Some(Background::Color(t.bg_sidebar)),
        text_color: Some(t.text_primary),
        ..Default::default()
    }
}

pub fn topbar_container(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        background: Some(Background::Color(t.bg_sidebar)),
        border: Border {
            color: t.border_subtle,
            width: 0.0,
            radius: 0.0.into(),
        },
        text_color: Some(t.text_primary),
        ..Default::default()
    }
}

pub fn status_badge(color: Color) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let t = tokens_from_theme(theme);
        let bg_alpha = if t.is_light { 0.12 } else { 0.16 };
        container::Style {
            background: Some(Background::Color(Color::from_rgba(
                color.r, color.g, color.b, bg_alpha,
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
}

pub fn nav_item_button(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let t = tokens_from_theme(theme);
        let bg = if active {
            t.bg_surface_alt
        } else {
            match status {
                button::Status::Hovered => t.bg_surface,
                _ => Color::TRANSPARENT,
            }
        };

        let border_color = if active {
            t.border_active
        } else {
            Color::TRANSPARENT
        };

        button::Style {
            background: Some(Background::Color(bg)),
            text_color: if active { t.text_primary } else { t.text_muted },
            border: Border {
                color: border_color,
                width: if active { 1.0 } else { 0.0 },
                radius: 6.0.into(),
            },
            ..Default::default()
        }
    }
}

pub fn primary_button(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens_from_theme(theme);
    let bg = match status {
        button::Status::Hovered => t.accent_hover,
        button::Status::Pressed => t.accent_pressed,
        _ => t.accent,
    };

    button::Style {
        background: Some(Background::Color(bg)),
        text_color: t.on_accent,
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: 6.0.into(),
        },
        ..Default::default()
    }
}

pub fn secondary_button(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens_from_theme(theme);
    let bg = match status {
        button::Status::Hovered => t.bg_surface_alt,
        button::Status::Pressed => t.bg_surface,
        _ => t.bg_surface,
    };

    button::Style {
        background: Some(Background::Color(bg)),
        text_color: t.text_primary,
        border: Border {
            color: t.border_subtle,
            width: 1.0,
            radius: 6.0.into(),
        },
        ..Default::default()
    }
}

pub fn choice_button(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let t = tokens_from_theme(theme);
        let bg = if selected {
            Color::from_rgba(
                t.accent.r,
                t.accent.g,
                t.accent.b,
                if t.is_light { 0.14 } else { 0.22 },
            )
        } else {
            match status {
                button::Status::Hovered => t.bg_surface_alt,
                button::Status::Pressed => t.bg_surface,
                _ => t.bg_surface,
            }
        };

        let border_color = if selected {
            t.border_active
        } else {
            match status {
                button::Status::Hovered => t.border_active,
                _ => t.border_subtle,
            }
        };

        button::Style {
            background: Some(Background::Color(bg)),
            text_color: if selected { t.accent } else { t.text_primary },
            border: Border {
                color: border_color,
                width: 1.0,
                radius: 6.0.into(),
            },
            ..Default::default()
        }
    }
}

pub fn danger_ghost_button(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens_from_theme(theme);
    let (bg, text_color) = match status {
        button::Status::Hovered | button::Status::Pressed => (
            Color::from_rgba(t.danger.r, t.danger.g, t.danger.b, 0.16),
            t.danger,
        ),
        _ => (Color::TRANSPARENT, t.text_muted),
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

pub fn command_input_style(theme: &Theme, status: text_input::Status) -> text_input::Style {
    let t = tokens_from_theme(theme);
    let border_color = match status {
        text_input::Status::Focused => t.border_active,
        text_input::Status::Hovered => t.border_subtle,
        _ => t.border_subtle,
    };

    text_input::Style {
        background: Background::Color(t.bg_input),
        border: Border {
            color: border_color,
            width: 1.0,
            radius: 6.0.into(),
        },
        icon: t.text_muted,
        placeholder: t.text_muted,
        value: t.text_primary,
        selection: Color::from_rgba(t.accent.r, t.accent.g, t.accent.b, 0.35),
    }
}

pub fn tab_bar_container(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        background: Some(Background::Color(t.bg_root)),
        text_color: Some(t.text_primary),
        ..Default::default()
    }
}

pub fn tab_select_button(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let t = tokens_from_theme(theme);
        let text_color = if active {
            t.text_primary
        } else {
            match status {
                button::Status::Hovered => t.text_primary,
                _ => t.text_muted,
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

pub fn icon_ghost_button(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens_from_theme(theme);
    let (bg, text_color) = match status {
        button::Status::Hovered => (t.bg_surface_alt, t.text_primary),
        button::Status::Pressed => (t.bg_surface, t.text_primary),
        _ => (Color::TRANSPARENT, t.text_muted),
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

pub fn pane_grid_style(theme: &Theme) -> pane_grid::Style {
    let t = tokens_from_theme(theme);
    pane_grid::Style {
        hovered_region: pane_grid::Highlight {
            background: Background::Color(Color::from_rgba(
                t.accent.r, t.accent.g, t.accent.b, 0.18,
            )),
            border: Border {
                color: t.border_active,
                width: 2.0,
                radius: 4.0.into(),
            },
        },
        picked_split: pane_grid::Line {
            color: t.border_active,
            width: 3.0,
        },
        hovered_split: pane_grid::Line {
            color: Color::from_rgba(t.accent.r, t.accent.g, t.accent.b, 0.75),
            width: 2.0,
        },
    }
}

pub fn pane_content_style(focused: bool, multi_pane: bool) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let t = tokens_from_theme(theme);
        let (border_color, border_width) = if multi_pane {
            if focused {
                (t.border_active, 1.5)
            } else {
                (t.border_subtle, 1.0)
            }
        } else {
            (Color::TRANSPARENT, 0.0)
        };

        container::Style {
            background: Some(Background::Color(t.bg_root)),
            border: Border {
                color: border_color,
                width: border_width,
                radius: if multi_pane { 4.0.into() } else { 0.0.into() },
            },
            text_color: Some(t.text_primary),
            ..Default::default()
        }
    }
}

pub fn pane_header_container(focused: bool) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let t = tokens_from_theme(theme);
        container::Style {
            background: Some(Background::Color(if focused {
                t.bg_surface_alt
            } else {
                t.bg_sidebar
            })),
            border: Border {
                color: t.border_subtle,
                width: 0.0,
                radius: 0.0.into(),
            },
            text_color: Some(if focused {
                t.text_primary
            } else {
                t.text_muted
            }),
            ..Default::default()
        }
    }
}

pub fn palette_backdrop(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        background: Some(Background::Color(t.backdrop)),
        ..Default::default()
    }
}

pub fn palette_card(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        background: Some(Background::Color(t.bg_sidebar)),
        border: Border {
            color: t.border_subtle,
            width: 1.0,
            radius: 10.0.into(),
        },
        shadow: Shadow {
            color: t.shadow,
            offset: Vector::new(0.0, 12.0),
            blur_radius: 28.0,
        },
        text_color: Some(t.text_primary),
    }
}

pub fn settings_section_card(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        background: Some(Background::Color(t.bg_root)),
        border: Border {
            color: t.border_subtle,
            width: 1.0,
            radius: 8.0.into(),
        },
        text_color: Some(t.text_primary),
        ..Default::default()
    }
}

pub fn palette_item_button(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let t = tokens_from_theme(theme);
        let bg = if selected {
            t.bg_surface_alt
        } else {
            match status {
                button::Status::Hovered => t.bg_surface,
                _ => Color::TRANSPARENT,
            }
        };

        let border_color = if selected {
            t.border_active
        } else {
            Color::TRANSPARENT
        };

        button::Style {
            background: Some(Background::Color(bg)),
            text_color: t.text_primary,
            border: Border {
                color: border_color,
                width: if selected { 1.0 } else { 0.0 },
                radius: 6.0.into(),
            },
            ..Default::default()
        }
    }
}

pub fn shortcut_badge(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        background: Some(Background::Color(t.bg_root)),
        border: Border {
            color: t.border_subtle,
            width: 1.0,
            radius: 4.0.into(),
        },
        text_color: Some(t.text_muted),
        ..Default::default()
    }
}

pub fn empty_state_card(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        background: Some(Background::Color(t.bg_sidebar)),
        border: Border {
            color: t.border_subtle,
            width: 1.0,
            radius: 8.0.into(),
        },
        text_color: Some(t.text_primary),
        ..Default::default()
    }
}

pub fn block_bar_container(status_color: Color) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let t = tokens_from_theme(theme);
        container::Style {
            background: Some(Background::Color(t.bg_surface)),
            border: Border {
                color: Color::from_rgba(status_color.r, status_color.g, status_color.b, 0.35),
                width: 1.0,
                radius: 0.0.into(),
            },
            text_color: Some(t.text_primary),
            ..Default::default()
        }
    }
}

pub fn block_action_button(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens_from_theme(theme);
    let (bg, border_color) = match status {
        button::Status::Hovered => (t.bg_surface_alt, t.border_active),
        button::Status::Pressed => (t.bg_sidebar, t.border_active),
        _ => (t.bg_sidebar, t.border_subtle),
    };

    button::Style {
        background: Some(Background::Color(bg)),
        text_color: t.text_primary,
        border: Border {
            color: border_color,
            width: 1.0,
            radius: 4.0.into(),
        },
        ..Default::default()
    }
}

pub fn mode_badge_button(color: Color) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let t = tokens_from_theme(theme);
        let alpha = match status {
            button::Status::Hovered => 0.26,
            button::Status::Pressed => 0.32,
            _ => {
                if t.is_light {
                    0.12
                } else {
                    0.16
                }
            }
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
    move |theme, status| {
        let t = tokens_from_theme(theme);
        let bg = if active {
            t.bg_surface_alt
        } else if alert {
            let alpha = if pulse { 0.16 } else { 0.10 };
            Color::from_rgba(t.warning.r, t.warning.g, t.warning.b, alpha)
        } else {
            match status {
                button::Status::Hovered => t.bg_surface,
                _ => Color::TRANSPARENT,
            }
        };

        let (border_color, border_width) = if alert {
            let alpha = if pulse { 0.90 } else { 0.50 };
            (
                Color::from_rgba(t.warning.r, t.warning.g, t.warning.b, alpha),
                1.0,
            )
        } else if active {
            (t.border_active, 1.0)
        } else {
            (Color::TRANSPARENT, 0.0)
        };

        button::Style {
            background: Some(Background::Color(bg)),
            text_color: if active || alert {
                t.text_primary
            } else {
                t.text_muted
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
    move |theme| {
        let t = tokens_from_theme(theme);
        let bg = if active {
            t.bg_surface_alt
        } else if alert {
            let alpha = if pulse { 0.18 } else { 0.10 };
            Color::from_rgba(t.warning.r, t.warning.g, t.warning.b, alpha)
        } else {
            t.bg_sidebar
        };

        let border_color = if alert {
            let alpha = if pulse { 0.95 } else { 0.55 };
            Color::from_rgba(t.warning.r, t.warning.g, t.warning.b, alpha)
        } else if active {
            t.border_active
        } else {
            t.border_subtle
        };

        container::Style {
            background: Some(Background::Color(bg)),
            border: Border {
                color: border_color,
                width: 1.0,
                radius: 6.0.into(),
            },
            text_color: Some(if active || alert {
                t.text_primary
            } else {
                t.text_muted
            }),
            ..Default::default()
        }
    }
}

pub fn agent_picker_item_button(
    selected: bool,
    available: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let t = tokens_from_theme(theme);
        if !available {
            return button::Style {
                background: Some(Background::Color(Color::from_rgba(
                    t.bg_surface.r,
                    t.bg_surface.g,
                    t.bg_surface.b,
                    0.45,
                ))),
                text_color: t.text_muted,
                border: Border {
                    color: t.border_subtle,
                    width: 1.0,
                    radius: 6.0.into(),
                },
                ..Default::default()
            };
        }

        let bg = if selected {
            t.bg_surface_alt
        } else {
            match status {
                button::Status::Hovered => t.bg_surface,
                button::Status::Pressed => t.bg_surface_alt,
                _ => t.bg_root,
            }
        };

        let border_color = if selected {
            t.border_active
        } else {
            match status {
                button::Status::Hovered => t.border_active,
                _ => t.border_subtle,
            }
        };

        button::Style {
            background: Some(Background::Color(bg)),
            text_color: t.text_primary,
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
    move |theme| {
        let t = tokens_from_theme(theme);
        let bg_alpha = if pulse { 0.20 } else { 0.13 };
        let border_alpha = if pulse { 0.90 } else { 0.55 };
        container::Style {
            background: Some(Background::Color(Color::from_rgba(
                t.warning.r,
                t.warning.g,
                t.warning.b,
                bg_alpha,
            ))),
            border: Border {
                color: Color::from_rgba(t.warning.r, t.warning.g, t.warning.b, border_alpha),
                width: 1.0,
                radius: 6.0.into(),
            },
            text_color: Some(t.text_primary),
            ..Default::default()
        }
    }
}

pub fn warning_action_button(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens_from_theme(theme);
    let bg = match status {
        button::Status::Hovered => t.warning_hover,
        button::Status::Pressed => t.warning_pressed,
        _ => t.warning,
    };

    button::Style {
        background: Some(Background::Color(bg)),
        text_color: t.on_accent,
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: 5.0.into(),
        },
        ..Default::default()
    }
}
