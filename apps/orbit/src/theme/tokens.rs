//! Design tokens: the one place where color, type, space, corners, depth and motion are decided.
//!
//! Colors come from the TOML theme (`orbit_core::ResolvedTheme`); everything else is a scale in
//! this file. `theme.rs` turns the tokens into widget styles, and screens use those styles.
//! `docs/DESIGN-SYSTEM.md` explains the choices.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use iced::font::{Family, Stretch, Style as FontStyle, Weight};
use iced::theme::{Custom, Palette};
use iced::{gradient, Background, Color, Font, Radians, Shadow, Theme, Vector};
use orbit_core::{
    window_panel_alpha_for_overlay, BackgroundScope, HexColor, ResolvedTheme, DEFAULT_THEME_RADIUS,
    DEFAULT_UI_FONT_FAMILY,
};
use orbit_term::TerminalPalette;

/// Embedded Inter UI typography (SIL OFL 1.1, license in `assets/fonts/OFL-Inter.txt`).
///
/// The files are Inter 4.001 with two changes made by `scripts/build-ui-fonts.py`: digits map to
/// the tabular glyphs (iced 0.13 has no OpenType features, so this is how every number of the
/// interface lines up), and the TrueType hinting is gone, because it stretched the letters at 12
/// to 14 px.
pub const INTER_REGULAR: &[u8] = include_bytes!("../../../../assets/fonts/Inter-Regular.ttf");
pub const INTER_MEDIUM: &[u8] = include_bytes!("../../../../assets/fonts/Inter-Medium.ttf");
pub const INTER_SEMIBOLD: &[u8] = include_bytes!("../../../../assets/fonts/Inter-SemiBold.ttf");
pub const INTER_BOLD: &[u8] = include_bytes!("../../../../assets/fonts/Inter-Bold.ttf");

pub const UI_FONT_FAMILY: &str = DEFAULT_UI_FONT_FAMILY;

pub const UI_FONT_REGULAR: Font = Font {
    family: Family::Name(UI_FONT_FAMILY),
    weight: Weight::Normal,
    stretch: Stretch::Normal,
    style: FontStyle::Normal,
};

/// Spacing on a 4 px grid. `XXS` is the only half step, for what sits inside a control.
#[allow(dead_code)]
pub mod space {
    pub const XXS: f32 = 2.0;
    pub const XS: f32 = 4.0;
    pub const SM: f32 = 8.0;
    pub const MD: f32 = 12.0;
    pub const LG: f32 = 16.0;
    pub const XL: f32 = 24.0;
    pub const XXL: f32 = 32.0;
    pub const HUGE: f32 = 48.0;
}

/// Corner radii at the default theme radius. Styles use the `radius_*` methods of
/// [`ThemeTokens`], which follow the radius of the theme; these are for custom drawing.
#[allow(dead_code)]
pub mod radius {
    /// Key caps, tree items, small chips.
    pub const TREE: f32 = 6.0;
    /// Buttons, fields, rows.
    pub const CONTROL: f32 = 8.0;
    /// Rail buttons.
    pub const RAIL_BUTTON: f32 = 10.0;
    /// Cards and graph nodes.
    pub const PANEL: f32 = 12.0;
    /// Palette and dialogs.
    pub const PALETTE: f32 = 14.0;
}

/// Fixed dimensions of the window.
#[allow(dead_code)]
pub mod dim {
    pub const TOPBAR_HEIGHT: f32 = 44.0;
    pub const RAIL_WIDTH: f32 = 52.0;
    pub const RAIL_BUTTON: f32 = 36.0;
    /// Distance between two rail buttons.
    pub const RAIL_GAP: f32 = 4.0;
    pub const RAIL_ICON: f32 = 18.0;
    pub const STATUS_HEIGHT: f32 = 28.0;
    pub const PALETTE_WIDTH: f32 = 680.0;
    pub const PALETTE_FIELD: f32 = 56.0;
    /// Rows of lists that run a command: palette, home, pickers.
    pub const COMMAND_ROW: f32 = 40.0;
    /// Buttons, fields and segmented controls.
    pub const CONTROL_HEIGHT: f32 = 32.0;
    /// Chrome gap beside the canvas (right side, and left side in focus mode).
    pub const PANEL_MARGIN_RIGHT: f32 = 8.0;
    /// Chrome gap above and below the canvas. The bars around it already carry the air.
    pub const PANEL_MARGIN_Y: f32 = 0.0;
    pub const TAB_HEIGHT: f32 = 28.0;
    pub const WINDOW_BUTTON_WIDTH: f32 = 46.0;
    pub const WINDOW_ICON: f32 = 14.0;
    pub const UI_ICON: f32 = 16.0;
    pub const SEARCH_PILL_WIDTH: f32 = 232.0;
}

/// Type scale in logical pixels: the sizes text may use. Every step is a whole pixel and the
/// `text_sizes_stay_on_the_scale` test keeps new code on it. Hierarchy comes from the ink
/// (`text_primary`, `text_secondary`, `text_muted`) and the weight before the size.
#[allow(dead_code)]
pub mod type_scale {
    /// Badges and tiny captions.
    pub const CAPTION: f32 = 10.0;
    /// Group labels, shortcut hints, small metadata.
    pub const LABEL: f32 = 11.0;
    /// Status bar, descriptions, breadcrumbs, secondary rows.
    pub const META: f32 = 12.0;
    /// UI body, commands, code.
    pub const BODY: f32 = 13.0;
    /// Search and prompt fields.
    pub const INPUT: f32 = 14.0;
    /// Panel, dialog and inspector titles.
    pub const FIELD: f32 = 15.0;
    /// Screen titles (Orchestrator, Settings) and toggles.
    pub const SCREEN_TITLE: f32 = 18.0;
    /// Pairing codes and large metrics.
    pub const CODE: f32 = 22.0;
    /// Home title.
    pub const HERO: f32 = 28.0;

    /// Every step, smallest first.
    pub const ALL: [f32; 9] = [
        CAPTION,
        LABEL,
        META,
        BODY,
        INPUT,
        FIELD,
        SCREEN_TITLE,
        CODE,
        HERO,
    ];
}

/// How long the interface takes to answer. Nothing moves the layout: motion only changes fills,
/// a sliding marker or where a floating layer lands.
pub mod motion {
    use std::time::Duration;

    /// Fill of a control under the pointer.
    pub const HOVER: Duration = Duration::from_millis(120);
    /// Selection that slides from one item to the next.
    pub const GLIDE: Duration = Duration::from_millis(160);
    /// Dialogs and the palette coming in.
    pub const REVEAL: Duration = Duration::from_millis(180);
    /// The picture of the home screen appearing, once.
    pub const UNVEIL: Duration = Duration::from_millis(900);
    /// How far a dialog travels while it comes in, in px.
    pub const REVEAL_SHIFT: f32 = 10.0;
}

/// Where a surface sits. Each step is a slightly lighter fill with a hairline; only `Overlay`
/// casts a shadow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Elevation {
    /// Sunken: text fields, tracks, code.
    Well,
    /// Grouped content on the canvas: settings groups, cards of a page.
    Card,
    /// Content that stands out: composer, graph nodes, notices.
    Raised,
    /// Floating layers: palette, dialogs, menus, tooltips.
    Overlay,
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
    /// `raised`: palette, popovers, graph nodes, tooltips.
    pub raised: Color,
    /// `hover`: translucent row/control hover overlay.
    pub hover: Color,
    /// `sel`: active tab, selected item, control background.
    pub sel: Color,
    /// `line`: 1px hairline between columns.
    pub line: Color,
    /// `line-2`: node edges, slider track, graph edges.
    pub line2: Color,
    /// `fg-4`: line numbers, breadcrumb separators.
    pub fg4: Color,
    /// `accent-soft`: translucent accent (14% dark / 10% light).
    pub accent_tint: Color,
    /// Edge of a surface filled with `accent_tint`.
    pub accent_edge: Color,
    /// Translucent success, behind added lines.
    pub success_tint: Color,
    /// Translucent danger, behind removed lines.
    pub danger_tint: Color,
    pub syntax_string: Color,
    pub syntax_number: Color,
}

/// State layers and hairlines shared by any dark or light theme.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OverlayTokens {
    pub hover: Color,
    pub sel: Color,
    pub line: Color,
    pub line2: Color,
}

/// Translucent hover/selection/hairline overlays (section 2.1 / 2.2): white ink on dark
/// themes, black ink on light themes, so they read correctly over any custom background.
pub const fn overlay_tokens(is_light: bool) -> OverlayTokens {
    if is_light {
        OverlayTokens {
            hover: Color::from_rgba(0.0, 0.0, 0.0, 0.040),
            sel: Color::from_rgba(0.0, 0.0, 0.0, 0.065),
            line: Color::from_rgba(0.0, 0.0, 0.0, 0.07),
            line2: Color::from_rgba(0.0, 0.0, 0.0, 0.11),
        }
    } else {
        OverlayTokens {
            hover: Color::from_rgba(1.0, 1.0, 1.0, 0.045),
            sel: Color::from_rgba(1.0, 1.0, 1.0, 0.075),
            line: Color::from_rgba(1.0, 1.0, 1.0, 0.06),
            line2: Color::from_rgba(1.0, 1.0, 1.0, 0.10),
        }
    }
}

/// `accent-soft` = accent at 14% (dark) / 10% (light).
pub fn accent_tint_for(accent: Color, is_light: bool) -> Color {
    with_alpha(accent, if is_light { 0.10 } else { 0.14 })
}

/// Edge of a surface filled with the accent tint.
pub fn accent_edge_for(accent: Color) -> Color {
    with_alpha(accent, 0.30)
}

/// Background of a line that says something with a status color.
pub fn status_tint_for(color: Color) -> Color {
    with_alpha(color, 0.10)
}

/// `fg-4`, derived by pulling `fg-3` toward the panel background.
pub fn fg4_for(muted: Color, panel: Color) -> Color {
    mix(muted, panel, 0.43)
}

pub fn mix(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    Color::from_rgba(
        a.r + (b.r - a.r) * t,
        a.g + (b.g - a.g) * t,
        a.b + (b.b - a.b) * t,
        a.a + (b.a - a.a) * t,
    )
}

impl ThemeTokens {
    /// Convert a resolved `orbit_core::ResolvedTheme` into render-ready Iced tokens.
    pub fn from_resolved(resolved: &ResolvedTheme) -> Self {
        let overlay = overlay_tokens(resolved.is_light);
        let panel = hex_to_color(resolved.bg_root);
        let muted = hex_to_color(resolved.text_muted);
        let (fg4, syntax_string, syntax_number) =
            if resolved.is_builtin && resolved.id == orbit_core::LIGHT_THEME_ID {
                (
                    rgb(0xBF, 0xBA, 0xB0),
                    rgb(0x2B, 0x75, 0x50),
                    rgb(0x8D, 0x5F, 0x0A),
                )
            } else if resolved.is_builtin && resolved.id == orbit_core::DEFAULT_THEME_ID {
                (
                    rgb(0x4E, 0x51, 0x5C),
                    rgb(0xA3, 0xCF, 0xA0),
                    rgb(0xE0, 0xB3, 0x5B),
                )
            } else if resolved.is_builtin && resolved.id == orbit_core::AURORA_THEME_ID {
                (
                    rgb(0x51, 0x53, 0x72),
                    rgb(0x9F, 0xD6, 0xB4),
                    rgb(0xE8, 0xBD, 0x72),
                )
            } else {
                (
                    fg4_for(muted, panel),
                    mix(
                        hex_to_color(resolved.success),
                        hex_to_color(resolved.text_primary),
                        0.35,
                    ),
                    hex_to_color(resolved.warning),
                )
            };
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
            raised: hex_to_color(resolved.bg_surface),
            hover: overlay.hover,
            sel: overlay.sel,
            line: overlay.line,
            line2: overlay.line2,
            fg4,
            accent_tint: accent_tint_for(hex_to_color(resolved.accent), resolved.is_light),
            accent_edge: accent_edge_for(hex_to_color(resolved.accent)),
            success_tint: status_tint_for(hex_to_color(resolved.success)),
            danger_tint: status_tint_for(hex_to_color(resolved.danger)),
            syntax_string,
            syntax_number,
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

    /// Janela translucida: paineis com a opacidade pedida e terminal sem fundo proprio,
    /// para a area de trabalho aparecer atras. `opacity >= 1.0` nao muda nada.
    pub fn with_window_opacity(mut self, opacity: f32) -> Self {
        if opacity < 1.0 {
            self.transparent_terminal_bg = true;
            self.panel_surface_alpha = self.panel_surface_alpha.min(opacity.max(0.0));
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

    /// Fill of a surface at `level`. In dark themes raised surfaces are lit from above: the top
    /// is a hair lighter, which reads as depth without a heavy border or shadow.
    pub fn fill(self, level: Elevation) -> Background {
        match level {
            Elevation::Well => Background::Color(self.bg_input),
            Elevation::Card => Background::Color(if self.is_light {
                self.bg_surface
            } else {
                mix(self.bg_root, self.bg_surface, 0.45)
            }),
            Elevation::Raised | Elevation::Overlay if self.is_light => {
                Background::Color(self.raised)
            }
            Elevation::Raised | Elevation::Overlay => {
                let lit = mix(self.raised, Color::WHITE, 0.028);
                Background::Gradient(
                    gradient::Linear::new(Radians(std::f32::consts::PI))
                        .add_stop(0.0, lit)
                        .add_stop(0.55, self.raised)
                        .add_stop(1.0, self.raised)
                        .into(),
                )
            }
        }
    }

    /// Hairline of a surface at `level`.
    pub fn edge(self, level: Elevation) -> Color {
        match level {
            Elevation::Well | Elevation::Card => self.line,
            Elevation::Raised => self.line2,
            Elevation::Overlay if self.is_light => with_alpha(Color::BLACK, 0.09),
            Elevation::Overlay => with_alpha(Color::WHITE, 0.12),
        }
    }

    /// Shadow of a surface at `level`.
    pub fn cast(self, level: Elevation) -> Shadow {
        if level != Elevation::Overlay {
            return Shadow::default();
        }
        Shadow {
            color: if self.is_light {
                Color::from_rgba(20.0 / 255.0, 20.0 / 255.0, 30.0 / 255.0, 0.16)
            } else {
                Color::from_rgba(0.0, 0.0, 0.0, 0.55)
            },
            offset: Vector::new(0.0, 20.0),
            blur_radius: 56.0,
        }
    }

    /// Buttons, fields and rows.
    pub fn radius_control(self) -> f32 {
        self.radius_md()
    }

    /// Palette and dialogs. Capped so that a large theme radius doesn't cut their corners.
    pub fn radius_overlay(self) -> f32 {
        (self.radius_base * (14.0 / 6.0)).round().clamp(0.0, 20.0)
    }

    /// Text selection inside fields and editors.
    pub fn text_selection(self) -> Color {
        with_alpha(self.accent, if self.is_light { 0.24 } else { 0.34 })
    }

    /// Fill of a selected item that carries the accent.
    pub fn accent_fill(self) -> Color {
        with_alpha(self.accent, if self.is_light { 0.10 } else { 0.15 })
    }
}

pub fn hex_to_color(hex: HexColor) -> Color {
    Color::from_rgba8(hex.r, hex.g, hex.b, f32::from(hex.a) / 255.0)
}

const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgb(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0)
}

/// Fallback Orbit Obsidian tokens (used when an unregistered Iced `Theme` is passed).
pub const DARK: ThemeTokens = ThemeTokens {
    bg_root: rgb(17, 18, 23),
    bg_chrome: rgb(10, 11, 14),
    bg_sidebar: rgb(14, 15, 19),
    bg_surface: rgb(25, 27, 33),
    bg_surface_alt: rgb(31, 33, 40),
    bg_surface_pressed: rgb(38, 41, 50),
    bg_input: rgb(13, 14, 18),
    divider: rgb(30, 32, 38),
    border_subtle: rgb(35, 37, 44),
    border_strong: rgb(51, 54, 64),
    border_active: rgb(115, 144, 255),
    text_primary: rgb(242, 243, 246),
    text_secondary: rgb(180, 183, 193),
    text_muted: rgb(134, 138, 150),
    accent: rgb(115, 144, 255),
    accent_hover: rgb(141, 165, 255),
    accent_pressed: rgb(92, 122, 240),
    accent_soft: rgb(166, 184, 255),
    on_accent: rgb(10, 11, 14),
    success: rgb(66, 203, 142),
    danger: rgb(251, 100, 112),
    warning: rgb(239, 182, 85),
    warning_hover: rgb(245, 199, 120),
    warning_pressed: rgb(214, 156, 62),
    on_warning: rgb(10, 11, 14),
    backdrop: Color::from_rgba(4.0 / 255.0, 5.0 / 255.0, 7.0 / 255.0, 148.0 / 255.0),
    shadow: Color::from_rgba(0.0 / 255.0, 0.0 / 255.0, 0.0 / 255.0, 153.0 / 255.0),
    is_light: false,
    radius_base: DEFAULT_THEME_RADIUS,
    ui_font_family: Family::Name(UI_FONT_FAMILY),
    terminal_palette: TerminalPalette::dark(),
    transparent_terminal_bg: false,
    panel_surface_alpha: 1.0,
    raised: rgb(25, 27, 33),
    hover: overlay_tokens(false).hover,
    sel: overlay_tokens(false).sel,
    line: overlay_tokens(false).line,
    line2: overlay_tokens(false).line2,
    fg4: rgb(78, 81, 92),
    accent_tint: Color::from_rgba(115.0 / 255.0, 144.0 / 255.0, 1.0, 0.14),
    accent_edge: Color::from_rgba(115.0 / 255.0, 144.0 / 255.0, 1.0, 0.30),
    success_tint: Color::from_rgba(66.0 / 255.0, 203.0 / 255.0, 142.0 / 255.0, 0.10),
    danger_tint: Color::from_rgba(251.0 / 255.0, 100.0 / 255.0, 112.0 / 255.0, 0.10),
    syntax_string: rgb(163, 207, 160),
    syntax_number: rgb(224, 179, 91),
};

/// Fallback Orbit Paper tokens (used when an unregistered light Iced `Theme` is passed).
pub const LIGHT: ThemeTokens = ThemeTokens {
    bg_root: rgb(255, 253, 249),
    bg_chrome: rgb(239, 236, 229),
    bg_sidebar: rgb(248, 246, 241),
    bg_surface: rgb(255, 255, 255),
    bg_surface_alt: rgb(242, 239, 232),
    bg_surface_pressed: rgb(234, 230, 221),
    bg_input: rgb(246, 244, 238),
    divider: rgb(235, 231, 223),
    border_subtle: rgb(235, 231, 223),
    border_strong: rgb(221, 216, 205),
    border_active: rgb(61, 85, 204),
    text_primary: rgb(28, 26, 23),
    text_secondary: rgb(73, 69, 62),
    text_muted: rgb(103, 98, 90),
    accent: rgb(61, 85, 204),
    accent_hover: rgb(51, 73, 184),
    accent_pressed: rgb(42, 61, 158),
    accent_soft: rgb(99, 119, 219),
    on_accent: rgb(255, 255, 255),
    success: rgb(24, 122, 79),
    danger: rgb(191, 47, 64),
    warning: rgb(140, 96, 8),
    warning_hover: rgb(119, 81, 6),
    warning_pressed: rgb(99, 67, 5),
    on_warning: rgb(255, 255, 255),
    backdrop: Color::from_rgba(70.0 / 255.0, 64.0 / 255.0, 50.0 / 255.0, 66.0 / 255.0),
    shadow: Color::from_rgba(60.0 / 255.0, 50.0 / 255.0, 25.0 / 255.0, 41.0 / 255.0),
    is_light: true,
    radius_base: DEFAULT_THEME_RADIUS,
    ui_font_family: Family::Name(UI_FONT_FAMILY),
    terminal_palette: TerminalPalette::light(),
    transparent_terminal_bg: false,
    panel_surface_alpha: 1.0,
    raised: rgb(255, 255, 255),
    hover: overlay_tokens(true).hover,
    sel: overlay_tokens(true).sel,
    line: overlay_tokens(true).line,
    line2: overlay_tokens(true).line2,
    fg4: rgb(191, 186, 176),
    accent_tint: Color::from_rgba(61.0 / 255.0, 85.0 / 255.0, 204.0 / 255.0, 0.10),
    accent_edge: Color::from_rgba(61.0 / 255.0, 85.0 / 255.0, 204.0 / 255.0, 0.30),
    success_tint: Color::from_rgba(24.0 / 255.0, 122.0 / 255.0, 79.0 / 255.0, 0.10),
    danger_tint: Color::from_rgba(191.0 / 255.0, 47.0 / 255.0, 64.0 / 255.0, 0.10),
    syntax_string: rgb(43, 117, 80),
    syntax_number: rgb(141, 95, 10),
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
    hash_color(&mut hasher, tokens.raised);
    hash_color(&mut hasher, tokens.fg4);
    hash_color(&mut hasher, tokens.accent_tint);
    hash_color(&mut hasher, tokens.syntax_string);
    hash_color(&mut hasher, tokens.syntax_number);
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

/// A theme of the app and its tokens.
type Lookup = (Arc<Custom>, ThemeTokens);

thread_local! {
    /// The last themes looked up. Every style closure asks for its tokens at every draw, so the
    /// answer must cost a pointer comparison and not a formatted key, a lock and a hash.
    /// Holding the `Arc` keeps its address from being reused by another theme.
    static RECENT: RefCell<[Option<Lookup>; 2]> = const { RefCell::new([None, None]) };
}

/// Look up the complete [`ThemeTokens`] associated with an Iced [`Theme`].
pub fn tokens_from_theme(theme: &Theme) -> ThemeTokens {
    if let Theme::Custom(custom) = theme {
        let hit = RECENT.with_borrow(|recent| {
            recent
                .iter()
                .flatten()
                .find(|(seen, _)| Arc::ptr_eq(seen, custom))
                .map(|(_, tokens)| *tokens)
        });
        if let Some(tokens) = hit {
            return tokens;
        }
        let registered = theme_registry()
            .read()
            .ok()
            .and_then(|reg| reg.get(&custom.to_string()).copied());
        if let Some(tokens) = registered {
            RECENT.with_borrow_mut(|recent| {
                recent.swap(0, 1);
                recent[0] = Some((custom.clone(), tokens));
            });
            return tokens;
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

pub const fn with_alpha(color: Color, alpha: f32) -> Color {
    Color { a: alpha, ..color }
}
