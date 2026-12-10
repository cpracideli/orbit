use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Mutex, OnceLock, RwLock};

use iced::font::{Family, Stretch, Style as FontStyle, Weight};
use iced::widget::{
    button, container, pane_grid, rule, scrollable, slider, text_editor, text_input,
};
use iced::{theme::Palette, Background, Border, Color, Font, Shadow, Theme, Vector};
use orbit_core::{
    window_panel_alpha_for_overlay, BackgroundScope, HexColor, ResolvedTheme, DEFAULT_THEME_RADIUS,
    DEFAULT_UI_FONT_FAMILY,
};
use orbit_term::TerminalPalette;

/// Embedded Inter UI typography (SIL OFL 1.1, license in `assets/fonts/OFL-Inter.txt`).
pub const INTER_REGULAR: &[u8] = include_bytes!("../../../assets/fonts/Inter-Regular.ttf");
pub const INTER_MEDIUM: &[u8] = include_bytes!("../../../assets/fonts/Inter-Medium.ttf");
pub const INTER_SEMIBOLD: &[u8] = include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf");
pub const INTER_BOLD: &[u8] = include_bytes!("../../../assets/fonts/Inter-Bold.ttf");

pub const UI_FONT_FAMILY: &str = DEFAULT_UI_FONT_FAMILY;

pub const UI_FONT_REGULAR: Font = Font {
    family: Family::Name(UI_FONT_FAMILY),
    weight: Weight::Normal,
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

/// Resolve a UI font family string from a TOML theme into an Iced [`Family`].
///
/// Built-in names avoid allocation; custom system font names are cached in a small bounded
/// interner (max 64 entries) so hot-reloading themes never leaks unbounded memory.
pub fn resolve_ui_font_family(name: &str) -> Family {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case(UI_FONT_FAMILY) {
        return Family::Name(UI_FONT_FAMILY);
    }
    if trimmed.eq_ignore_ascii_case("sans-serif") || trimmed.eq_ignore_ascii_case("sans") {
        return Family::SansSerif;
    }
    if trimmed.eq_ignore_ascii_case("serif") {
        return Family::Serif;
    }
    if trimmed.eq_ignore_ascii_case("monospace") || trimmed.eq_ignore_ascii_case("mono") {
        return Family::Monospace;
    }
    if trimmed.eq_ignore_ascii_case("JetBrains Mono") {
        return Family::Name("JetBrains Mono");
    }

    static INTERNED_UI_FAMILIES: OnceLock<Mutex<HashMap<String, &'static str>>> = OnceLock::new();
    let map = INTERNED_UI_FAMILIES.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(mut guard) = map.lock() {
        if let Some(&existing) = guard.get(trimmed) {
            return Family::Name(existing);
        }
        if guard.len() < 64 {
            let leaked: &'static str = Box::leak(trimmed.to_string().into_boxed_str());
            guard.insert(trimmed.to_string(), leaked);
            return Family::Name(leaked);
        }
    }

    Family::Name(UI_FONT_FAMILY)
}

/// Semantic UI + terminal tokens resolved from the active TOML theme.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeTokens {
    pub bg_root: Color,
    pub bg_chrome: Color,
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
    pub radius_base: f32,
    pub ui_font_family: Family,
    pub terminal_palette: TerminalPalette,
    pub transparent_terminal_bg: bool,
    pub panel_surface_alpha: f32,
}

impl ThemeTokens {
    /// Convert a resolved `orbit_core::ResolvedTheme` into render-ready Iced tokens.
    pub fn from_resolved(resolved: &ResolvedTheme) -> Self {
        Self {
            bg_root: hex_to_color(resolved.bg_root),
            bg_chrome: hex_to_color(resolved.bg_chrome),
            bg_sidebar: hex_to_color(resolved.bg_sidebar),
            bg_surface: hex_to_color(resolved.bg_surface),
            bg_surface_alt: hex_to_color(resolved.bg_surface_alt),
            bg_surface_pressed: hex_to_color(resolved.bg_surface_pressed),
            bg_input: hex_to_color(resolved.bg_input),
            divider: hex_to_color(resolved.divider),
            border_subtle: hex_to_color(resolved.border_subtle),
            border_strong: hex_to_color(resolved.border_strong),
            border_active: hex_to_color(resolved.border_active),
            text_primary: hex_to_color(resolved.text_primary),
            text_secondary: hex_to_color(resolved.text_secondary),
            text_muted: hex_to_color(resolved.text_muted),
            accent: hex_to_color(resolved.accent),
            accent_hover: hex_to_color(resolved.accent_hover),
            accent_pressed: hex_to_color(resolved.accent_pressed),
            accent_soft: hex_to_color(resolved.accent_soft),
            on_accent: hex_to_color(resolved.on_accent),
            success: hex_to_color(resolved.success),
            danger: hex_to_color(resolved.danger),
            warning: hex_to_color(resolved.warning),
            warning_hover: hex_to_color(resolved.warning_hover),
            warning_pressed: hex_to_color(resolved.warning_pressed),
            on_warning: hex_to_color(resolved.on_warning),
            backdrop: hex_to_color(resolved.backdrop),
            shadow: hex_to_color(resolved.shadow),
            is_light: resolved.is_light,
            radius_base: resolved.radius_base.clamp(0.0, 16.0),
            ui_font_family: resolve_ui_font_family(&resolved.ui_font),
            terminal_palette: TerminalPalette::from_resolved_theme(resolved),
            transparent_terminal_bg: false,
            panel_surface_alpha: 1.0,
        }
    }

    /// Apply active background-image transparency rules (terminal cells & whole-window panels).
    pub fn with_background_effects(
        mut self,
        active: bool,
        scope: BackgroundScope,
        overlay: f32,
    ) -> Self {
        if active {
            self.transparent_terminal_bg = true;
            self.panel_surface_alpha = match scope {
                BackgroundScope::Terminal => 1.0,
                BackgroundScope::Window => window_panel_alpha_for_overlay(overlay),
            };
        } else {
            self.transparent_terminal_bg = false;
            self.panel_surface_alpha = 1.0;
        }
        self
    }

    pub fn radius_xs(self) -> f32 {
        (self.radius_base * (4.0 / 6.0)).round().clamp(0.0, 12.0)
    }

    pub fn radius_sm(self) -> f32 {
        self.radius_base.clamp(0.0, 16.0)
    }

    pub fn radius_md(self) -> f32 {
        (self.radius_base * (8.0 / 6.0)).round().clamp(0.0, 20.0)
    }

    pub fn radius_lg(self) -> f32 {
        (self.radius_base * 2.0).round().clamp(0.0, 24.0)
    }

    pub fn font_regular(self) -> Font {
        Font {
            family: self.ui_font_family,
            weight: Weight::Normal,
            stretch: Stretch::Normal,
            style: FontStyle::Normal,
        }
    }

    pub fn font_medium(self) -> Font {
        Font {
            family: self.ui_font_family,
            weight: Weight::Medium,
            stretch: Stretch::Normal,
            style: FontStyle::Normal,
        }
    }

    pub fn font_semibold(self) -> Font {
        Font {
            family: self.ui_font_family,
            weight: Weight::Semibold,
            stretch: Stretch::Normal,
            style: FontStyle::Normal,
        }
    }
}

pub fn hex_to_color(hex: HexColor) -> Color {
    Color::from_rgba8(hex.r, hex.g, hex.b, f32::from(hex.a) / 255.0)
}

const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgb(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0)
}

/// Fallback Orbit Dark tokens (used when an unregistered Iced `Theme` is passed).
pub const DARK: ThemeTokens = ThemeTokens {
    bg_root: rgb(13, 16, 21),
    bg_chrome: rgb(17, 21, 28),
    bg_sidebar: rgb(19, 24, 32),
    bg_surface: rgb(23, 29, 39),
    bg_surface_alt: rgb(29, 37, 50),
    bg_surface_pressed: rgb(35, 45, 61),
    bg_input: rgb(23, 29, 39),
    divider: rgb(35, 43, 56),
    border_subtle: rgb(35, 43, 56),
    border_strong: rgb(50, 61, 80),
    border_active: rgb(76, 154, 255),
    text_primary: rgb(230, 237, 243),
    text_secondary: rgb(155, 166, 181),
    text_muted: rgb(115, 126, 144),
    accent: rgb(76, 154, 255),
    accent_hover: rgb(106, 171, 255),
    accent_pressed: rgb(59, 134, 232),
    accent_soft: rgb(121, 192, 255),
    on_accent: rgb(13, 16, 21),
    success: rgb(63, 185, 80),
    danger: rgb(248, 81, 73),
    warning: rgb(210, 153, 34),
    warning_hover: rgb(227, 179, 65),
    warning_pressed: rgb(181, 130, 26),
    on_warning: rgb(13, 16, 21),
    backdrop: Color::from_rgba(0.020, 0.031, 0.047, 0.72),
    shadow: Color::from_rgba(0.0, 0.0, 0.0, 0.63),
    is_light: false,
    radius_base: DEFAULT_THEME_RADIUS,
    ui_font_family: Family::Name(UI_FONT_FAMILY),
    terminal_palette: TerminalPalette::dark(),
    transparent_terminal_bg: false,
    panel_surface_alpha: 1.0,
};

/// Fallback Orbit Light tokens (used when an unregistered light Iced `Theme` is passed).
pub const LIGHT: ThemeTokens = ThemeTokens {
    bg_root: rgb(255, 255, 255),
    bg_chrome: rgb(244, 246, 249),
    bg_sidebar: rgb(248, 249, 251),
    bg_surface: rgb(255, 255, 255),
    bg_surface_alt: rgb(236, 239, 244),
    bg_surface_pressed: rgb(228, 234, 243),
    bg_input: rgb(255, 255, 255),
    divider: rgb(226, 231, 239),
    border_subtle: rgb(226, 231, 239),
    border_strong: rgb(199, 208, 222),
    border_active: rgb(37, 99, 235),
    text_primary: rgb(17, 22, 29),
    text_secondary: rgb(78, 89, 104),
    text_muted: rgb(100, 112, 130),
    accent: rgb(37, 99, 235),
    accent_hover: rgb(29, 78, 216),
    accent_pressed: rgb(30, 64, 175),
    accent_soft: rgb(59, 130, 246),
    on_accent: rgb(255, 255, 255),
    success: rgb(26, 127, 55),
    danger: rgb(207, 34, 46),
    warning: rgb(154, 103, 0),
    warning_hover: rgb(125, 83, 0),
    warning_pressed: rgb(102, 67, 0),
    on_warning: rgb(255, 255, 255),
    backdrop: Color::from_rgba(0.067, 0.086, 0.114, 0.40),
    shadow: Color::from_rgba(0.067, 0.086, 0.114, 0.14),
    is_light: true,
    radius_base: DEFAULT_THEME_RADIUS,
    ui_font_family: Family::Name(UI_FONT_FAMILY),
    terminal_palette: TerminalPalette::light(),
    transparent_terminal_bg: false,
    panel_surface_alpha: 1.0,
};

fn theme_registry() -> &'static RwLock<HashMap<String, ThemeTokens>> {
    static REGISTRY: OnceLock<RwLock<HashMap<String, ThemeTokens>>> = OnceLock::new();
    REGISTRY.get_or_init(|| RwLock::new(HashMap::new()))
}

fn hash_color<H: Hasher>(state: &mut H, c: Color) {
    c.r.to_bits().hash(state);
    c.g.to_bits().hash(state);
    c.b.to_bits().hash(state);
    c.a.to_bits().hash(state);
}

fn hash_rgb<H: Hasher>(state: &mut H, c: orbit_term::Rgb) {
    c.r.hash(state);
    c.g.hash(state);
    c.b.hash(state);
}

fn tokens_fingerprint(tokens: &ThemeTokens) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    hash_color(&mut hasher, tokens.bg_root);
    hash_color(&mut hasher, tokens.bg_chrome);
    hash_color(&mut hasher, tokens.bg_sidebar);
    hash_color(&mut hasher, tokens.bg_surface);
    hash_color(&mut hasher, tokens.bg_surface_alt);
    hash_color(&mut hasher, tokens.bg_surface_pressed);
    hash_color(&mut hasher, tokens.bg_input);
    hash_color(&mut hasher, tokens.divider);
    hash_color(&mut hasher, tokens.border_subtle);
    hash_color(&mut hasher, tokens.border_strong);
    hash_color(&mut hasher, tokens.border_active);
    hash_color(&mut hasher, tokens.text_primary);
    hash_color(&mut hasher, tokens.text_secondary);
    hash_color(&mut hasher, tokens.text_muted);
    hash_color(&mut hasher, tokens.accent);
    hash_color(&mut hasher, tokens.accent_hover);
    hash_color(&mut hasher, tokens.accent_pressed);
    hash_color(&mut hasher, tokens.accent_soft);
    hash_color(&mut hasher, tokens.on_accent);
    hash_color(&mut hasher, tokens.success);
    hash_color(&mut hasher, tokens.danger);
    hash_color(&mut hasher, tokens.warning);
    hash_rgb(&mut hasher, tokens.terminal_palette.default_bg);
    hash_rgb(&mut hasher, tokens.terminal_palette.default_fg);
    hash_rgb(&mut hasher, tokens.terminal_palette.default_cursor);
    hash_rgb(&mut hasher, tokens.terminal_palette.selection_bg);
    for c in tokens.terminal_palette.ansi_16 {
        hash_rgb(&mut hasher, c);
    }
    tokens.is_light.hash(&mut hasher);
    tokens.radius_base.to_bits().hash(&mut hasher);
    tokens.transparent_terminal_bg.hash(&mut hasher);
    tokens.panel_surface_alpha.to_bits().hash(&mut hasher);
    format!("{:?}", tokens.ui_font_family).hash(&mut hasher);
    hasher.finish()
}

/// Build an Iced [`Theme`] backed by full [`ThemeTokens`] (colors, radius, UI font, ANSI palette).
///
/// Registers the tokens under a content-fingerprinted key so hot-reloaded themes immediately
/// resolve to their updated values in every Iced widget style closure without leaking memory.
pub fn orbit_theme_from_tokens(theme_id: &str, tokens: ThemeTokens) -> Theme {
    let key = format!("orbit:{theme_id}:{:016x}", tokens_fingerprint(&tokens));
    if let Ok(mut reg) = theme_registry().write() {
        if reg.len() >= 64 && !reg.contains_key(&key) {
            reg.clear();
        }
        reg.insert(key.clone(), tokens);
    }

    Theme::custom(
        key,
        Palette {
            background: tokens.bg_root,
            text: tokens.text_primary,
            primary: tokens.accent,
            success: tokens.success,
            danger: tokens.danger,
        },
    )
}

/// Look up the complete [`ThemeTokens`] associated with an Iced [`Theme`].
pub fn tokens_from_theme(theme: &Theme) -> ThemeTokens {
    if let Theme::Custom(custom) = theme {
        let key = custom.to_string();
        if let Ok(reg) = theme_registry().read() {
            if let Some(&tokens) = reg.get(&key) {
                return tokens;
            }
        }
    }

    let bg = theme.palette().background;
    let luma = 0.2126 * bg.r + 0.7152 * bg.g + 0.0722 * bg.b;
    if luma > 0.5 {
        LIGHT
    } else {
        DARK
    }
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
                radius: t.radius_xs().into(),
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
        background: Some(Background::Color(with_alpha(
            t.bg_sidebar,
            t.panel_surface_alpha,
        ))),
        text_color: Some(t.text_primary),
        ..Default::default()
    }
}

pub fn activity_bar_container(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        background: Some(Background::Color(with_alpha(
            t.bg_chrome,
            t.panel_surface_alpha,
        ))),
        text_color: Some(t.text_primary),
        ..Default::default()
    }
}

pub fn activity_bar_indicator(active: bool) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let t = tokens_from_theme(theme);
        container::Style {
            background: if active {
                Some(Background::Color(t.accent))
            } else {
                None
            },
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: 2.0.into(),
            },
            ..Default::default()
        }
    }
}

pub fn activity_bar_button(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let t = tokens_from_theme(theme);
        let (bg, text_color) = if active {
            match status {
                button::Status::Hovered | button::Status::Pressed => {
                    (t.bg_surface_pressed, t.text_primary)
                }
                _ => (t.bg_surface_pressed, t.text_primary),
            }
        } else {
            match status {
                button::Status::Hovered => (t.bg_surface_alt, t.text_primary),
                button::Status::Pressed => (t.bg_surface_pressed, t.text_primary),
                _ => (Color::TRANSPARENT, t.text_muted),
            }
        };

        button::Style {
            background: Some(Background::Color(bg)),
            text_color,
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: t.radius_sm().into(),
            },
            ..Default::default()
        }
    }
}

pub fn tooltip_box(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        background: Some(Background::Color(t.bg_surface)),
        border: Border {
            color: t.border_strong,
            width: 1.0,
            radius: t.radius_xs().into(),
        },
        text_color: Some(t.text_primary),
        shadow: Shadow {
            color: t.shadow,
            offset: Vector::new(0.0, 4.0),
            blur_radius: 12.0,
        },
    }
}

pub fn status_bar_container(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        background: Some(Background::Color(with_alpha(
            t.bg_chrome,
            t.panel_surface_alpha,
        ))),
        text_color: Some(t.text_secondary),
        ..Default::default()
    }
}

pub fn status_bar_button(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens_from_theme(theme);
    let (bg, text_color) = match status {
        button::Status::Hovered => (t.bg_surface_alt, t.text_primary),
        button::Status::Pressed => (t.bg_surface_pressed, t.text_primary),
        _ => (Color::TRANSPARENT, t.text_secondary),
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color,
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: t.radius_xs().into(),
        },
        ..Default::default()
    }
}

pub fn status_bar_kbd_badge(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        background: Some(Background::Color(t.bg_surface)),
        border: Border {
            color: t.border_subtle,
            width: 1.0,
            radius: t.radius_xs().into(),
        },
        text_color: Some(t.text_muted),
        ..Default::default()
    }
}

pub fn topbar_container(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        background: Some(Background::Color(with_alpha(
            t.bg_sidebar,
            t.panel_surface_alpha,
        ))),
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
            radius: t.radius_md().into(),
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
                radius: t.radius_xs().into(),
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
                radius: t.radius_xs().into(),
            },
            text_color: Some(color),
            ..Default::default()
        }
    }
}

pub fn theme_swatch_chip(color: Color, border_color: Color) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let t = tokens_from_theme(theme);
        container::Style {
            background: Some(Background::Color(color)),
            border: Border {
                color: border_color,
                width: 1.0,
                radius: t.radius_xs().min(4.0).into(),
            },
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
                radius: t.radius_sm().into(),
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
            radius: t.radius_sm().into(),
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
            radius: t.radius_sm().into(),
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
                radius: t.radius_sm().into(),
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
            radius: t.radius_xs().into(),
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
            radius: t.radius_sm().into(),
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
        background: Some(Background::Color(with_alpha(
            t.bg_chrome,
            t.panel_surface_alpha,
        ))),
        text_color: Some(t.text_primary),
        ..Default::default()
    }
}

pub fn settings_preview_box(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        background: Some(Background::Color(t.bg_root)),
        border: Border {
            color: t.border_subtle,
            width: 1.0,
            radius: t.radius_sm().into(),
        },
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
                radius: t.radius_xs().into(),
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
            radius: t.radius_xs().into(),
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
                radius: t.radius_xs().into(),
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
            background: if t.transparent_terminal_bg {
                None
            } else {
                Some(Background::Color(t.bg_root))
            },
            border: Border {
                color: border_color,
                width: border_width,
                radius: if multi_pane {
                    t.radius_sm().into()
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
        let base = if focused { t.bg_surface } else { t.bg_sidebar };
        container::Style {
            background: Some(Background::Color(with_alpha(base, t.panel_surface_alpha))),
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
            radius: t.radius_lg().into(),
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
            radius: t.radius_md().into(),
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
                radius: t.radius_sm().into(),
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
            radius: t.radius_xs().into(),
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
            radius: t.radius_lg().into(),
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
            radius: t.radius_md().into(),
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
            radius: t.radius_sm().into(),
        },
        text_color: Some(t.text_muted),
        ..Default::default()
    }
}

pub fn block_bar_container(status_color: Color) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let t = tokens_from_theme(theme);
        container::Style {
            background: Some(Background::Color(with_alpha(
                t.bg_surface,
                t.panel_surface_alpha,
            ))),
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
            radius: t.radius_xs().into(),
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
                radius: t.radius_xs().into(),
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

pub fn code_editor_style(theme: &Theme, _status: text_editor::Status) -> text_editor::Style {
    let t = tokens_from_theme(theme);
    text_editor::Style {
        background: Background::Color(with_alpha(t.bg_root, t.panel_surface_alpha)),
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: 0.0.into(),
        },
        icon: t.text_muted,
        placeholder: t.text_muted,
        value: t.text_primary,
        selection: with_alpha(t.accent, if t.is_light { 0.25 } else { 0.34 }),
    }
}

pub fn editor_find_bar(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        background: Some(Background::Color(with_alpha(
            t.bg_sidebar,
            t.panel_surface_alpha,
        ))),
        border: Border {
            color: t.border_subtle,
            width: 0.0,
            radius: 0.0.into(),
        },
        text_color: Some(t.text_primary),
        ..Default::default()
    }
}

pub fn editor_root_container(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        background: Some(Background::Color(with_alpha(
            t.bg_root,
            t.panel_surface_alpha,
        ))),
        text_color: Some(t.text_primary),
        ..Default::default()
    }
}

pub fn danger_button(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens_from_theme(theme);
    let bg = match status {
        button::Status::Hovered => with_alpha(t.danger, 0.22),
        button::Status::Pressed => with_alpha(t.danger, 0.32),
        _ => with_alpha(t.danger, 0.14),
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color: t.danger,
        border: Border {
            color: with_alpha(t.danger, 0.55),
            width: 1.0,
            radius: t.radius_sm().into(),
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
                radius: t.radius_sm().into(),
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
                radius: t.radius_sm().into(),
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
                    radius: t.radius_sm().into(),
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
                radius: t.radius_sm().into(),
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
                radius: t.radius_sm().into(),
            },
            text_color: Some(t.text_primary),
            ..Default::default()
        }
    }
}

pub fn hex_input_style(invalid: bool) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |theme, status| {
        let t = tokens_from_theme(theme);
        let (border_color, border_width) = if invalid {
            (t.danger, 1.5)
        } else {
            let color = match status {
                text_input::Status::Focused => t.border_active,
                text_input::Status::Hovered => t.border_strong,
                _ => t.border_subtle,
            };
            (color, 1.0)
        };

        text_input::Style {
            background: Background::Color(t.bg_input),
            border: Border {
                color: border_color,
                width: border_width,
                radius: t.radius_xs().into(),
            },
            icon: t.text_muted,
            placeholder: t.text_muted,
            value: if invalid { t.danger } else { t.text_primary },
            selection: with_alpha(t.accent, 0.34),
        }
    }
}

pub fn color_swatch_button(
    swatch: Color,
    active: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let t = tokens_from_theme(theme);
        let (border_color, border_width) = if active {
            (t.border_active, 2.0)
        } else {
            match status {
                button::Status::Hovered | button::Status::Pressed => (t.text_primary, 1.5),
                _ => (t.border_strong, 1.0),
            }
        };

        button::Style {
            background: Some(Background::Color(swatch)),
            text_color: t.text_primary,
            border: Border {
                color: border_color,
                width: border_width,
                radius: t.radius_xs().min(5.0).into(),
            },
            ..Default::default()
        }
    }
}

pub fn ansi_swatch_cell_button(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let t = tokens_from_theme(theme);
        let bg = if selected {
            with_alpha(t.accent, if t.is_light { 0.12 } else { 0.18 })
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
                _ => t.border_subtle,
            }
        };

        button::Style {
            background: Some(Background::Color(bg)),
            text_color: if selected {
                t.text_primary
            } else {
                t.text_secondary
            },
            border: Border {
                color: border_color,
                width: 1.0,
                radius: t.radius_xs().into(),
            },
            ..Default::default()
        }
    }
}

pub fn theme_editor_subcard(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        background: Some(Background::Color(t.bg_sidebar)),
        border: Border {
            color: t.border_subtle,
            width: 1.0,
            radius: t.radius_sm().into(),
        },
        text_color: Some(t.text_primary),
        ..Default::default()
    }
}

pub fn channel_slider_style(fill_color: Color) -> impl Fn(&Theme, slider::Status) -> slider::Style {
    move |theme, status| {
        let t = tokens_from_theme(theme);
        let handle_border = match status {
            slider::Status::Hovered | slider::Status::Dragged => t.text_primary,
            slider::Status::Active => t.border_strong,
        };
        let handle_bg = match status {
            slider::Status::Dragged => fill_color,
            _ => t.bg_surface,
        };

        slider::Style {
            rail: slider::Rail {
                backgrounds: (
                    Background::Color(fill_color),
                    Background::Color(t.bg_surface_alt),
                ),
                width: 4.0,
                border: Border {
                    color: Color::TRANSPARENT,
                    width: 0.0,
                    radius: 2.0.into(),
                },
            },
            handle: slider::Handle {
                shape: slider::HandleShape::Circle { radius: 6.5 },
                background: Background::Color(handle_bg),
                border_width: 1.5,
                border_color: handle_border,
            },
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
            radius: t.radius_xs().into(),
        },
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbit_core::ThemeCatalog;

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
        for (name, t) in [("dark", DARK), ("light", LIGHT)] {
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
    fn custom_themes_round_trip_through_iced_theme_registry_including_radius_and_font() {
        let catalog = ThemeCatalog::builtins_only();

        let nordic = catalog.find("nordic-frost").unwrap();
        let nordic_tokens = ThemeTokens::from_resolved(nordic);
        let nordic_theme = orbit_theme_from_tokens(&nordic.id, nordic_tokens);
        assert_eq!(tokens_from_theme(&nordic_theme), nordic_tokens);

        let gruv = catalog.find("warm-gruv").unwrap();
        let mut gruv_tokens = ThemeTokens::from_resolved(gruv);
        gruv_tokens.radius_base = 12.0;
        gruv_tokens.ui_font_family = resolve_ui_font_family("DejaVu Sans");
        let gruv_theme = orbit_theme_from_tokens(&gruv.id, gruv_tokens);
        let resolved = tokens_from_theme(&gruv_theme);
        assert_eq!(resolved, gruv_tokens);
        assert_eq!(resolved.radius_sm(), 12.0);
        assert_eq!(resolved.radius_lg(), 24.0);
        assert_eq!(resolved.ui_font_family, Family::Name("DejaVu Sans"));

        // Styles must reflect the custom theme's dynamic radius and colors
        let card = palette_card(&gruv_theme);
        assert_eq!(card.border.radius, 24.0.into());
        assert_eq!(
            card.background,
            Some(Background::Color(gruv_tokens.bg_sidebar))
        );
    }

    #[test]
    fn hot_reload_updates_theme_registry_tokens_radius_font_and_terminal_ansi_palette() {
        let dir = std::env::temp_dir().join(format!("orbit-hot-reload-e2e-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        let catalog_v1 = ThemeCatalog::load_or_seed(&dir);
        let mut watcher = orbit_core::ThemeWatcher::new(&dir);
        assert!(!watcher.poll());

        let dark_v1 = catalog_v1.resolve_or_default("orbit-dark");
        let tokens_v1 = ThemeTokens::from_resolved(dark_v1);
        let iced_v1 = orbit_theme_from_tokens(&dark_v1.id, tokens_v1);

        // Simulate user editing orbit-dark.toml on disk: new bg, accent, ANSI red, UI font & radius
        let path = dir.join("orbit-dark.toml");
        let raw = std::fs::read_to_string(&path).expect("seeded orbit-dark.toml");
        let updated = raw
            .replace("font = \"Inter\"", "font = \"DejaVu Sans\"")
            .replace("radius = 6.0", "radius = 11.0")
            .replace("bg = \"#0d1015\"", "bg = \"#11151f\"")
            .replace("base = \"#4c9aff\"", "base = \"#22c55e\"")
            .replace("red = \"#f85149\"", "red = \"#ef4444\"");
        std::fs::write(&path, updated).expect("write modified toml");

        assert!(watcher.poll(), "watcher must detect edited toml");

        let catalog_v2 = ThemeCatalog::load_from_dir(&dir);
        assert!(catalog_v2.errors().is_empty());
        let dark_v2 = catalog_v2.resolve_or_default("orbit-dark");
        let tokens_v2 = ThemeTokens::from_resolved(dark_v2);
        let iced_v2 = orbit_theme_from_tokens(&dark_v2.id, tokens_v2);

        let resolved_v2 = tokens_from_theme(&iced_v2);
        assert_ne!(tokens_from_theme(&iced_v1), resolved_v2);
        assert_eq!(resolved_v2.radius_sm(), 11.0);
        assert_eq!(resolved_v2.ui_font_family, Family::Name("DejaVu Sans"));
        assert_eq!(resolved_v2.bg_root, hex_to_color(HexColor::rgb(17, 21, 31)));
        assert_eq!(resolved_v2.accent, hex_to_color(HexColor::rgb(34, 197, 94)));
        assert_eq!(
            resolved_v2.terminal_palette.ansi_16[1],
            orbit_term::Rgb {
                r: 239,
                g: 68,
                b: 68,
            }
        );

        let appearance = crate::terminal::TerminalAppearance::from_config_and_tokens(
            &orbit_core::AppConfig::default(),
            resolved_v2,
        );
        assert_eq!(
            appearance.palette().ansi_16[1],
            orbit_term::Rgb {
                r: 239,
                g: 68,
                b: 68,
            }
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tokens_fingerprint_tracks_border_and_terminal_ansi_edits() {
        let catalog = ThemeCatalog::builtins_only();
        let dark = catalog.find("orbit-dark").unwrap();
        let base_tokens = ThemeTokens::from_resolved(dark);
        let base_theme = orbit_theme_from_tokens(&dark.id, base_tokens);

        let mut border_tokens = base_tokens;
        border_tokens.border_subtle = hex_to_color(HexColor::rgb(200, 100, 50));
        let border_theme = orbit_theme_from_tokens(&dark.id, border_tokens);
        assert_ne!(base_theme.to_string(), border_theme.to_string());
        assert_eq!(tokens_from_theme(&border_theme), border_tokens);

        let mut ansi_tokens = base_tokens;
        ansi_tokens.terminal_palette.ansi_16[1] = orbit_term::Rgb {
            r: 10,
            g: 200,
            b: 90,
        };
        let ansi_theme = orbit_theme_from_tokens(&dark.id, ansi_tokens);
        assert_ne!(base_theme.to_string(), ansi_theme.to_string());
        assert_eq!(tokens_from_theme(&ansi_theme), ansi_tokens);
    }

    #[test]
    fn background_effects_control_terminal_transparency_and_window_panel_alpha() {
        let catalog = ThemeCatalog::builtins_only();
        let dark = catalog.find("orbit-dark").unwrap();
        let base = ThemeTokens::from_resolved(dark);
        let solid_theme = orbit_theme_from_tokens(&dark.id, base);
        assert!(pane_content_style(true, false)(&solid_theme)
            .background
            .is_some());

        // Terminal scope: terminal panes become transparent, sidebar stays opaque
        let term_tokens = base.with_background_effects(true, BackgroundScope::Terminal, 0.70);
        let term_theme = orbit_theme_from_tokens(&dark.id, term_tokens);
        assert!(pane_content_style(true, false)(&term_theme)
            .background
            .is_none());
        let Some(Background::Color(term_sidebar)) = sidebar_container(&term_theme).background
        else {
            panic!("sidebar should have background color");
        };
        assert!((term_sidebar.a - 1.0).abs() < 0.001);

        // Window scope: both terminal transparency and translucent chrome panels apply
        let win_tokens = base.with_background_effects(true, BackgroundScope::Window, 0.50);
        let win_theme = orbit_theme_from_tokens(&dark.id, win_tokens);
        assert_ne!(term_theme.to_string(), win_theme.to_string());
        assert!(pane_content_style(true, false)(&win_theme)
            .background
            .is_none());
        let Some(Background::Color(win_sidebar)) = sidebar_container(&win_theme).background else {
            panic!("sidebar should have translucent background color");
        };
        assert!(win_sidebar.a < 0.90 && win_sidebar.a > 0.35);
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
