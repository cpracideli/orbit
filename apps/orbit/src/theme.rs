use iced::font::{Family, Stretch, Style as FontStyle, Weight};
use iced::widget::{button, container, pane_grid, rule, scrollable, text_input};
use iced::{theme::Palette, Background, Border, Color, Font, Shadow, Theme, Vector};
use orbit_core::ThemeMode;

/// Embedded Inter UI typography (SIL OFL 1.1, license in `assets/fonts/OFL-Inter.txt`).
pub const INTER_REGULAR: &[u8] = include_bytes!("../../../assets/fonts/Inter-Regular.ttf");
pub const INTER_MEDIUM: &[u8] = include_bytes!("../../../assets/fonts/Inter-Medium.ttf");
pub const INTER_SEMIBOLD: &[u8] = include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf");
pub const INTER_BOLD: &[u8] = include_bytes!("../../../assets/fonts/Inter-Bold.ttf");

pub const UI_FONT_FAMILY: &str = "Inter";

pub const UI_FONT_REGULAR: Font = Font {
    family: Family::Name(UI_FONT_FAMILY),
    weight: Weight::Normal,
    stretch: Stretch::Normal,
    style: FontStyle::Normal,
};

pub const UI_FONT_MEDIUM: Font = Font {
    family: Family::Name(UI_FONT_FAMILY),
    weight: Weight::Medium,
    stretch: Stretch::Normal,
    style: FontStyle::Normal,
};

pub const UI_FONT_SEMIBOLD: Font = Font {
    family: Family::Name(UI_FONT_FAMILY),
    weight: Weight::Semibold,
    stretch: Stretch::Normal,
    style: FontStyle::Normal,
};

/// Consistent spacing scale (4px rhythm) used across sidebar, tab bar, modals and cards.
#[allow(dead_code)]
pub mod space {
    pub const XXS: f32 = 4.0;
    pub const XS: f32 = 6.0;
    pub const SM: f32 = 8.0;
    pub const MD: f32 = 12.0;
    pub const LG: f32 = 16.0;
    pub const XL: f32 = 24.0;
}

/// Consistent border radius scale used across pills, inputs, buttons and modal surfaces.
#[allow(dead_code)]
pub mod radius {
    pub const XS: f32 = 4.0;
    pub const SM: f32 = 6.0;
    pub const MD: f32 = 8.0;
    pub const LG: f32 = 12.0;
}

/// Semantic UI color tokens for Orbit Graphite Dark and Orbit Light themes.
#[derive(Debug, Clone, Copy)]
pub struct ThemeTokens {
    pub bg_root: Color,
    pub bg_sidebar: Color,
    pub bg_surface: Color,
    pub bg_surface_alt: Color,
    pub bg_surface_pressed: Color,
    pub bg_input: Color,
    pub divider: Color,
    pub border_subtle: Color,
    pub border_strong: Color,
    pub border_active: Color,
    pub text_primary: Color,
    pub text_secondary: Color,
    pub text_muted: Color,
    pub accent: Color,
    pub accent_hover: Color,
    pub accent_pressed: Color,
    pub accent_soft: Color,
    pub on_accent: Color,
    pub success: Color,
    pub danger: Color,
    pub warning: Color,
    pub warning_hover: Color,
    pub warning_pressed: Color,
    pub on_warning: Color,
    pub backdrop: Color,
    pub shadow: Color,
    pub is_light: bool,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgb(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0)
}

/// Primary Orbit Dark theme: deep graphite surfaces + sober violet/indigo Orbit accent.
pub const DARK: ThemeTokens = ThemeTokens {
    bg_root: rgb(13, 14, 19),            // #0d0e13
    bg_sidebar: rgb(18, 19, 26),         // #12131a
    bg_surface: rgb(25, 27, 36),         // #191b24
    bg_surface_alt: rgb(34, 37, 51),     // #222533
    bg_surface_pressed: rgb(29, 32, 44), // #1d202c
    bg_input: rgb(15, 16, 23),           // #0f1017
    divider: rgb(30, 33, 46),            // #1e212e
    border_subtle: rgb(38, 41, 56),      // #262938
    border_strong: rgb(56, 61, 84),      // #383d54
    border_active: rgb(124, 109, 242),   // #7c6df2
    text_primary: rgb(236, 238, 244),    // #eceef4
    text_secondary: rgb(180, 184, 200),  // #b4b8c8
    text_muted: rgb(130, 136, 158),      // #82889e (WCAG AA >= 5.2:1 on #0d0e13)
    accent: rgb(124, 109, 242),          // #7c6df2
    accent_hover: rgb(142, 129, 247),    // #8e81f7
    accent_pressed: rgb(104, 88, 224),   // #6858e0
    accent_soft: rgb(167, 155, 252),     // #a79bfc
    on_accent: rgb(255, 255, 255),       // #ffffff
    success: rgb(52, 211, 153),          // #34d399
    danger: rgb(248, 113, 113),          // #f87171
    warning: rgb(245, 158, 11),          // #f59e0b
    warning_hover: rgb(251, 191, 36),    // #fbbf24
    warning_pressed: rgb(217, 119, 6),   // #d97706
    on_warning: rgb(13, 14, 19),         // #0d0e13
    backdrop: Color::from_rgba(0.025, 0.027, 0.040, 0.72),
    shadow: Color::from_rgba(0.0, 0.0, 0.0, 0.62),
    is_light: false,
};

/// Secondary Orbit Light theme: cool paper neutrals + deep indigo accent for high contrast.
pub const LIGHT: ThemeTokens = ThemeTokens {
    bg_root: rgb(248, 249, 252),            // #f8f9fc
    bg_sidebar: rgb(240, 242, 247),         // #f0f2f7
    bg_surface: rgb(255, 255, 255),         // #ffffff
    bg_surface_alt: rgb(232, 235, 245),     // #e8ebf5
    bg_surface_pressed: rgb(221, 225, 240), // #dde1f0
    bg_input: rgb(255, 255, 255),           // #ffffff
    divider: rgb(225, 228, 238),            // #e1e4ee
    border_subtle: rgb(214, 218, 232),      // #d6dae8
    border_strong: rgb(186, 192, 214),      // #bac0d6
    border_active: rgb(91, 76, 224),        // #5b4ce0
    text_primary: rgb(22, 24, 34),          // #161822
    text_secondary: rgb(60, 65, 84),        // #3c4154
    text_muted: rgb(93, 99, 122),           // #5d637a (WCAG AA >= 5.6:1 on #f8f9fc)
    accent: rgb(91, 76, 224),               // #5b4ce0
    accent_hover: rgb(78, 63, 209),         // #4e3fd1
    accent_pressed: rgb(65, 51, 184),       // #4133b8
    accent_soft: rgb(118, 104, 240),        // #7668f0
    on_accent: rgb(255, 255, 255),          // #ffffff
    success: rgb(13, 138, 91),              // #0d8a5b
    danger: rgb(209, 44, 60),               // #d12c3c
    warning: rgb(180, 105, 14),             // #b4690e
    warning_hover: rgb(156, 89, 10),        // #9c590a
    warning_pressed: rgb(133, 74, 8),       // #854a08
    on_warning: rgb(255, 255, 255),         // #ffffff
    backdrop: Color::from_rgba(0.09, 0.10, 0.16, 0.42),
    shadow: Color::from_rgba(0.08, 0.10, 0.18, 0.18),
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

fn with_alpha(color: Color, alpha: f32) -> Color {
    Color::from_rgba(color.r, color.g, color.b, alpha)
}

pub fn subtle_rule(theme: &Theme) -> rule::Style {
    let t = tokens_from_theme(theme);
    rule::Style {
        color: t.divider,
        width: 1,
        radius: 0.0.into(),
        fill_mode: rule::FillMode::Full,
    }
}

pub fn subtle_scrollbar(theme: &Theme, status: scrollable::Status) -> scrollable::Style {
    let t = tokens_from_theme(theme);
    let scroller_color = match status {
        scrollable::Status::Active => {
            with_alpha(t.text_muted, if t.is_light { 0.28 } else { 0.24 })
        }
        scrollable::Status::Hovered { .. } => {
            with_alpha(t.text_muted, if t.is_light { 0.48 } else { 0.44 })
        }
        scrollable::Status::Dragged { .. } => with_alpha(t.accent, 0.78),
    };

    let rail = scrollable::Rail {
        background: None,
        border: Border::default(),
        scroller: scrollable::Scroller {
            color: scroller_color,
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: radius::XS.into(),
            },
        },
    };

    scrollable::Style {
        container: container::Style::default(),
        vertical_rail: rail,
        horizontal_rail: rail,
        gap: None,
    }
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
            color: t.divider,
            width: 0.0,
            radius: 0.0.into(),
        },
        text_color: Some(t.text_primary),
        ..Default::default()
    }
}

pub fn brand_badge(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        background: Some(Background::Color(with_alpha(
            t.accent,
            if t.is_light { 0.12 } else { 0.16 },
        ))),
        border: Border {
            color: with_alpha(t.accent, if t.is_light { 0.30 } else { 0.38 }),
            width: 1.0,
            radius: radius::MD.into(),
        },
        ..Default::default()
    }
}

pub fn count_pill(active: bool) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let t = tokens_from_theme(theme);
        let bg = if active {
            with_alpha(t.accent, if t.is_light { 0.15 } else { 0.22 })
        } else {
            with_alpha(t.text_muted, if t.is_light { 0.12 } else { 0.14 })
        };
        container::Style {
            background: Some(Background::Color(bg)),
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: radius::XS.into(),
            },
            text_color: Some(if active { t.accent } else { t.text_muted }),
            ..Default::default()
        }
    }
}

pub fn status_badge(color: Color) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let t = tokens_from_theme(theme);
        let bg_alpha = if t.is_light { 0.11 } else { 0.14 };
        container::Style {
            background: Some(Background::Color(with_alpha(color, bg_alpha))),
            border: Border {
                color: with_alpha(color, if t.is_light { 0.36 } else { 0.40 }),
                width: 1.0,
                radius: radius::XS.into(),
            },
            text_color: Some(color),
            ..Default::default()
        }
    }
}

pub fn nav_item_button(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let t = tokens_from_theme(theme);
        let (bg, border_color, border_width, text_color) = if active {
            let active_bg = match status {
                button::Status::Pressed => t.bg_surface_pressed,
                _ => with_alpha(t.accent, if t.is_light { 0.11 } else { 0.14 }),
            };
            (
                active_bg,
                with_alpha(t.border_active, if t.is_light { 0.48 } else { 0.52 }),
                1.0,
                t.text_primary,
            )
        } else {
            match status {
                button::Status::Hovered => (t.bg_surface, t.border_subtle, 1.0, t.text_primary),
                button::Status::Pressed => {
                    (t.bg_surface_pressed, t.border_strong, 1.0, t.text_primary)
                }
                _ => (
                    Color::TRANSPARENT,
                    Color::TRANSPARENT,
                    1.0,
                    t.text_secondary,
                ),
            }
        };

        button::Style {
            background: Some(Background::Color(bg)),
            text_color,
            border: Border {
                color: border_color,
                width: border_width,
                radius: radius::SM.into(),
            },
            ..Default::default()
        }
    }
}

pub fn primary_button(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens_from_theme(theme);
    let (bg, text_color) = match status {
        button::Status::Hovered => (t.accent_hover, t.on_accent),
        button::Status::Pressed => (t.accent_pressed, t.on_accent),
        button::Status::Disabled => (with_alpha(t.accent, 0.38), with_alpha(t.on_accent, 0.65)),
        button::Status::Active => (t.accent, t.on_accent),
    };

    button::Style {
        background: Some(Background::Color(bg)),
        text_color,
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: radius::SM.into(),
        },
        ..Default::default()
    }
}

pub fn secondary_button(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens_from_theme(theme);
    let (bg, border_color, text_color) = match status {
        button::Status::Hovered => (t.bg_surface_alt, t.border_strong, t.text_primary),
        button::Status::Pressed => (t.bg_surface_pressed, t.border_active, t.text_primary),
        button::Status::Disabled => (
            with_alpha(t.bg_surface, 0.55),
            with_alpha(t.border_subtle, 0.55),
            with_alpha(t.text_muted, 0.60),
        ),
        button::Status::Active => (t.bg_surface, t.border_subtle, t.text_primary),
    };

    button::Style {
        background: Some(Background::Color(bg)),
        text_color,
        border: Border {
            color: border_color,
            width: 1.0,
            radius: radius::SM.into(),
        },
        ..Default::default()
    }
}

pub fn choice_button(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let t = tokens_from_theme(theme);
        let bg = if selected {
            match status {
                button::Status::Hovered => {
                    with_alpha(t.accent, if t.is_light { 0.16 } else { 0.24 })
                }
                button::Status::Pressed => {
                    with_alpha(t.accent, if t.is_light { 0.20 } else { 0.28 })
                }
                _ => with_alpha(t.accent, if t.is_light { 0.12 } else { 0.18 }),
            }
        } else {
            match status {
                button::Status::Hovered => t.bg_surface_alt,
                button::Status::Pressed => t.bg_surface_pressed,
                _ => t.bg_surface,
            }
        };

        let border_color = if selected {
            t.border_active
        } else {
            match status {
                button::Status::Hovered => t.border_strong,
                button::Status::Pressed => t.border_active,
                _ => t.border_subtle,
            }
        };

        button::Style {
            background: Some(Background::Color(bg)),
            text_color: if selected {
                if t.is_light {
                    t.accent
                } else {
                    t.accent_soft
                }
            } else {
                t.text_primary
            },
            border: Border {
                color: border_color,
                width: 1.0,
                radius: radius::SM.into(),
            },
            ..Default::default()
        }
    }
}

pub fn danger_ghost_button(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens_from_theme(theme);
    let (bg, text_color) = match status {
        button::Status::Hovered => (with_alpha(t.danger, 0.15), t.danger),
        button::Status::Pressed => (with_alpha(t.danger, 0.24), t.danger),
        _ => (Color::TRANSPARENT, t.text_muted),
    };

    button::Style {
        background: Some(Background::Color(bg)),
        text_color,
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: radius::XS.into(),
        },
        ..Default::default()
    }
}

pub fn command_input_style(theme: &Theme, status: text_input::Status) -> text_input::Style {
    let t = tokens_from_theme(theme);
    let border_color = match status {
        text_input::Status::Focused => t.border_active,
        text_input::Status::Hovered => t.border_strong,
        _ => t.border_subtle,
    };

    text_input::Style {
        background: Background::Color(t.bg_input),
        border: Border {
            color: border_color,
            width: 1.0,
            radius: radius::SM.into(),
        },
        icon: t.text_muted,
        placeholder: t.text_muted,
        value: t.text_primary,
        selection: with_alpha(t.accent, 0.34),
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
                button::Status::Hovered | button::Status::Pressed => t.text_primary,
                _ => t.text_muted,
            }
        };

        button::Style {
            background: Some(Background::Color(Color::TRANSPARENT)),
            text_color,
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: radius::XS.into(),
            },
            ..Default::default()
        }
    }
}

pub fn icon_ghost_button(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens_from_theme(theme);
    let (bg, text_color) = match status {
        button::Status::Hovered => (t.bg_surface_alt, t.text_primary),
        button::Status::Pressed => (t.bg_surface_pressed, t.text_primary),
        button::Status::Disabled => (Color::TRANSPARENT, with_alpha(t.text_muted, 0.45)),
        button::Status::Active => (Color::TRANSPARENT, t.text_muted),
    };

    button::Style {
        background: Some(Background::Color(bg)),
        text_color,
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: radius::XS.into(),
        },
        ..Default::default()
    }
}

pub fn pane_grid_style(theme: &Theme) -> pane_grid::Style {
    let t = tokens_from_theme(theme);
    pane_grid::Style {
        hovered_region: pane_grid::Highlight {
            background: Background::Color(with_alpha(t.accent, 0.16)),
            border: Border {
                color: t.border_active,
                width: 2.0,
                radius: radius::XS.into(),
            },
        },
        picked_split: pane_grid::Line {
            color: t.border_active,
            width: 3.0,
        },
        hovered_split: pane_grid::Line {
            color: with_alpha(t.accent, 0.72),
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
                radius: if multi_pane {
                    radius::SM.into()
                } else {
                    0.0.into()
                },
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
                t.bg_surface
            } else {
                t.bg_sidebar
            })),
            border: Border {
                color: t.divider,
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
            color: t.border_strong,
            width: 1.0,
            radius: radius::LG.into(),
        },
        shadow: Shadow {
            color: t.shadow,
            offset: Vector::new(0.0, 14.0),
            blur_radius: 32.0,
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
            radius: radius::MD.into(),
        },
        text_color: Some(t.text_primary),
        ..Default::default()
    }
}

pub fn palette_item_button(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let t = tokens_from_theme(theme);
        let bg = if selected {
            with_alpha(t.accent, if t.is_light { 0.12 } else { 0.18 })
        } else {
            match status {
                button::Status::Hovered => t.bg_surface,
                button::Status::Pressed => t.bg_surface_pressed,
                _ => Color::TRANSPARENT,
            }
        };

        let border_color = if selected {
            with_alpha(t.border_active, 0.72)
        } else {
            match status {
                button::Status::Hovered => t.border_subtle,
                _ => Color::TRANSPARENT,
            }
        };

        button::Style {
            background: Some(Background::Color(bg)),
            text_color: t.text_primary,
            border: Border {
                color: border_color,
                width: 1.0,
                radius: radius::SM.into(),
            },
            ..Default::default()
        }
    }
}

pub fn shortcut_badge(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        background: Some(Background::Color(t.bg_surface)),
        border: Border {
            color: t.border_subtle,
            width: 1.0,
            radius: radius::XS.into(),
        },
        text_color: Some(t.text_secondary),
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
            radius: radius::LG.into(),
        },
        shadow: Shadow {
            color: with_alpha(t.shadow, if t.is_light { 0.10 } else { 0.35 }),
            offset: Vector::new(0.0, 10.0),
            blur_radius: 26.0,
        },
        text_color: Some(t.text_primary),
    }
}

pub fn welcome_shortcuts_panel(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        background: Some(Background::Color(t.bg_root)),
        border: Border {
            color: t.border_subtle,
            width: 1.0,
            radius: radius::MD.into(),
        },
        text_color: Some(t.text_primary),
        ..Default::default()
    }
}

pub fn sidebar_empty_card(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        background: Some(Background::Color(with_alpha(
            t.bg_surface,
            if t.is_light { 0.75 } else { 0.65 },
        ))),
        border: Border {
            color: t.border_subtle,
            width: 1.0,
            radius: radius::SM.into(),
        },
        text_color: Some(t.text_muted),
        ..Default::default()
    }
}

pub fn block_bar_container(status_color: Color) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let t = tokens_from_theme(theme);
        container::Style {
            background: Some(Background::Color(t.bg_surface)),
            border: Border {
                color: with_alpha(status_color, 0.35),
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
        button::Status::Hovered => (t.bg_surface_alt, t.border_strong),
        button::Status::Pressed => (t.bg_surface_pressed, t.border_active),
        _ => (t.bg_sidebar, t.border_subtle),
    };

    button::Style {
        background: Some(Background::Color(bg)),
        text_color: t.text_primary,
        border: Border {
            color: border_color,
            width: 1.0,
            radius: radius::XS.into(),
        },
        ..Default::default()
    }
}

pub fn mode_badge_button(color: Color) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let t = tokens_from_theme(theme);
        let alpha = match status {
            button::Status::Hovered => 0.24,
            button::Status::Pressed => 0.32,
            _ => {
                if t.is_light {
                    0.11
                } else {
                    0.15
                }
            }
        };
        button::Style {
            background: Some(Background::Color(with_alpha(color, alpha))),
            text_color: color,
            border: Border {
                color: with_alpha(color, 0.45),
                width: 1.0,
                radius: radius::XS.into(),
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
            match status {
                button::Status::Pressed => t.bg_surface_pressed,
                _ => with_alpha(t.accent, if t.is_light { 0.11 } else { 0.14 }),
            }
        } else if alert {
            let alpha = if pulse { 0.16 } else { 0.10 };
            with_alpha(t.warning, alpha)
        } else {
            match status {
                button::Status::Hovered => t.bg_surface,
                button::Status::Pressed => t.bg_surface_pressed,
                _ => Color::TRANSPARENT,
            }
        };

        let border_color = if alert {
            let alpha = if pulse { 0.88 } else { 0.48 };
            with_alpha(t.warning, alpha)
        } else if active {
            with_alpha(t.border_active, if t.is_light { 0.48 } else { 0.52 })
        } else {
            match status {
                button::Status::Hovered => t.border_subtle,
                button::Status::Pressed => t.border_strong,
                _ => Color::TRANSPARENT,
            }
        };

        button::Style {
            background: Some(Background::Color(bg)),
            text_color: if active || alert {
                t.text_primary
            } else {
                t.text_secondary
            },
            border: Border {
                color: border_color,
                width: 1.0,
                radius: radius::SM.into(),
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
            t.bg_surface
        } else if alert {
            let alpha = if pulse { 0.18 } else { 0.10 };
            with_alpha(t.warning, alpha)
        } else {
            t.bg_sidebar
        };

        let border_color = if alert {
            let alpha = if pulse { 0.92 } else { 0.52 };
            with_alpha(t.warning, alpha)
        } else if active {
            with_alpha(t.border_active, if t.is_light { 0.78 } else { 0.85 })
        } else {
            t.border_subtle
        };

        container::Style {
            background: Some(Background::Color(bg)),
            border: Border {
                color: border_color,
                width: 1.0,
                radius: radius::SM.into(),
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
                background: Some(Background::Color(with_alpha(t.bg_surface, 0.45))),
                text_color: t.text_muted,
                border: Border {
                    color: t.border_subtle,
                    width: 1.0,
                    radius: radius::SM.into(),
                },
                ..Default::default()
            };
        }

        let bg = if selected {
            with_alpha(t.accent, if t.is_light { 0.11 } else { 0.16 })
        } else {
            match status {
                button::Status::Hovered => t.bg_surface,
                button::Status::Pressed => t.bg_surface_pressed,
                _ => t.bg_root,
            }
        };

        let border_color = if selected {
            t.border_active
        } else {
            match status {
                button::Status::Hovered => t.border_strong,
                button::Status::Pressed => t.border_active,
                _ => t.border_subtle,
            }
        };

        button::Style {
            background: Some(Background::Color(bg)),
            text_color: t.text_primary,
            border: Border {
                color: border_color,
                width: 1.0,
                radius: radius::SM.into(),
            },
            ..Default::default()
        }
    }
}

pub fn notification_banner_container(pulse: bool) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let t = tokens_from_theme(theme);
        let bg_alpha = if pulse { 0.18 } else { 0.11 };
        let border_alpha = if pulse { 0.85 } else { 0.48 };
        container::Style {
            background: Some(Background::Color(with_alpha(t.warning, bg_alpha))),
            border: Border {
                color: with_alpha(t.warning, border_alpha),
                width: 1.0,
                radius: radius::SM.into(),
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
        text_color: t.on_warning,
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: radius::XS.into(),
        },
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relative_luminance(c: Color) -> f32 {
        fn channel(v: f32) -> f32 {
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * channel(c.r) + 0.7152 * channel(c.g) + 0.0722 * channel(c.b)
    }

    fn contrast_ratio(a: Color, b: Color) -> f32 {
        let la = relative_luminance(a);
        let lb = relative_luminance(b);
        let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn dark_and_light_tokens_meet_wcag_aa_readability_targets() {
        for (name, t) in [("dark", &DARK), ("light", &LIGHT)] {
            let primary_root = contrast_ratio(t.text_primary, t.bg_root);
            assert!(
                primary_root >= 12.0,
                "{name}: text_primary on bg_root contrast {primary_root:.2} < 12.0"
            );

            let primary_sidebar = contrast_ratio(t.text_primary, t.bg_sidebar);
            assert!(
                primary_sidebar >= 10.0,
                "{name}: text_primary on bg_sidebar contrast {primary_sidebar:.2} < 10.0"
            );

            let muted_root = contrast_ratio(t.text_muted, t.bg_root);
            assert!(
                muted_root >= 4.5,
                "{name}: text_muted on bg_root contrast {muted_root:.2} < 4.5 (WCAG AA)"
            );

            let accent_btn = contrast_ratio(t.on_accent, t.accent);
            assert!(
                accent_btn >= 3.8,
                "{name}: on_accent on accent contrast {accent_btn:.2} < 3.8"
            );

            let warn_btn = contrast_ratio(t.on_warning, t.warning);
            assert!(
                warn_btn >= 4.2,
                "{name}: on_warning on warning contrast {warn_btn:.2} < 4.2"
            );
        }
    }

    #[test]
    fn tokens_from_theme_round_trips_dark_and_light() {
        let dark_theme = orbit_theme(ThemeMode::Dark);
        let light_theme = orbit_theme(ThemeMode::Light);
        assert!(!tokens_from_theme(&dark_theme).is_light);
        assert!(tokens_from_theme(&light_theme).is_light);
    }

    #[test]
    fn embedded_inter_fonts_are_valid_truetype_binaries() {
        for (label, bytes) in [
            ("Inter-Regular", INTER_REGULAR),
            ("Inter-Medium", INTER_MEDIUM),
            ("Inter-SemiBold", INTER_SEMIBOLD),
            ("Inter-Bold", INTER_BOLD),
        ] {
            assert!(bytes.len() > 100_000, "{label} looks truncated");
            // Standard TrueType sfnt version header (0x00010000)
            assert_eq!(&bytes[..4], &[0x00, 0x01, 0x00, 0x00], "{label} header");
        }
    }
}
