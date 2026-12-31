//! Widget styles of the interface, all built from the tokens in `theme/tokens.rs`.
//!
//! The rules every style follows: one accent, used for focus, selection and the primary action;
//! hairlines instead of boxes; shadow only under floating layers; controls quiet until the
//! pointer or the keyboard reaches them.

mod tokens;

use iced::widget::{
    button, checkbox, container, pane_grid, rule, scrollable, slider, text_editor, text_input,
    toggler,
};
use iced::{Background, Border, Color, Shadow, Theme, Vector};

pub use tokens::*;

// ---- Building blocks ----

/// What the pointer is doing to a control.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Touch {
    Idle,
    Hover,
    Press,
    Disabled,
}

impl From<button::Status> for Touch {
    fn from(status: button::Status) -> Self {
        match status {
            button::Status::Active => Self::Idle,
            button::Status::Hovered => Self::Hover,
            button::Status::Pressed => Self::Press,
            button::Status::Disabled => Self::Disabled,
        }
    }
}

impl Touch {
    fn reached(self) -> bool {
        matches!(self, Self::Hover | Self::Press)
    }

    /// Translucent layer over whatever is behind the control.
    fn layer(self, t: &ThemeTokens) -> Color {
        match self {
            Self::Hover => t.hover,
            Self::Press => t.sel,
            Self::Idle | Self::Disabled => Color::TRANSPARENT,
        }
    }
}

fn outline(color: Color, width: f32, radius: f32) -> Border {
    Border {
        color,
        width,
        radius: radius.into(),
    }
}

fn rounded(radius: f32) -> Border {
    outline(Color::TRANSPARENT, 0.0, radius)
}

/// A control with a flat fill and no edge.
fn plain(fill: Color, ink: Color, radius: f32) -> button::Style {
    button::Style {
        background: (fill.a > 0.0).then_some(Background::Color(fill)),
        text_color: ink,
        border: rounded(radius),
        ..Default::default()
    }
}

/// A flat block of color.
fn block(fill: Color, radius: f32) -> container::Style {
    container::Style {
        background: Some(Background::Color(fill)),
        border: rounded(radius),
        ..Default::default()
    }
}

/// A surface of the depth scale: fill, hairline and, for floating layers, shadow.
pub fn surface(t: &ThemeTokens, level: Elevation, radius: f32) -> container::Style {
    container::Style {
        background: Some(t.fill(level)),
        border: outline(t.edge(level), 1.0, radius),
        shadow: t.cast(level),
        text_color: Some(t.text_primary),
    }
}

// ---- Lines and scrollbars ----

fn line(color: Color) -> rule::Style {
    rule::Style {
        color,
        width: 1,
        radius: 0.0.into(),
        fill_mode: rule::FillMode::Full,
    }
}

pub fn subtle_rule(theme: &Theme) -> rule::Style {
    line(tokens_from_theme(theme).line)
}

/// 1px `line` hairline between columns inside the content panel.
pub fn hairline_rule(theme: &Theme) -> rule::Style {
    line(tokens_from_theme(theme).line)
}

/// Short vertical `line-2` separator (title bar: workspace switcher | tabs).
pub fn vertical_separator(theme: &Theme) -> container::Style {
    block(tokens_from_theme(theme).line2, 0.0)
}

/// Thin vertical scrollbar, for every list and page.
pub fn thin_scroll() -> scrollable::Direction {
    scrollable::Direction::Vertical(thin_bar())
}

/// The bar of [`thin_scroll`], for scrollables that set their own direction.
pub fn thin_bar() -> scrollable::Scrollbar {
    scrollable::Scrollbar::new()
        .width(6)
        .scroller_width(4)
        .margin(2)
}

/// Nearly invisible until the pointer is over the list, and clear once it is over the bar.
pub fn subtle_scrollbar(theme: &Theme, status: scrollable::Status) -> scrollable::Style {
    let t = tokens_from_theme(theme);
    let scroller_color = match status {
        scrollable::Status::Active => with_alpha(t.text_muted, 0.14),
        scrollable::Status::Hovered {
            is_horizontal_scrollbar_hovered: false,
            is_vertical_scrollbar_hovered: false,
        } => with_alpha(t.text_muted, 0.30),
        scrollable::Status::Hovered { .. } => with_alpha(t.text_muted, 0.62),
        scrollable::Status::Dragged { .. } => with_alpha(t.accent, 0.85),
    };
    let rail = scrollable::Rail {
        background: None,
        border: Border::default(),
        scroller: scrollable::Scroller {
            color: scroller_color,
            border: rounded(3.0),
        },
    };
    scrollable::Style {
        container: container::Style::default(),
        vertical_rail: rail,
        horizontal_rail: rail,
        gap: None,
    }
}

// ---- Window chrome ----

/// Sidebars live inside the content panel and share its `bg` (no own surface).
pub fn sidebar_container(theme: &Theme) -> container::Style {
    container::Style {
        text_color: Some(tokens_from_theme(theme).text_primary),
        ..Default::default()
    }
}

pub fn activity_bar_container(theme: &Theme) -> container::Style {
    chrome_container(theme)
}

/// Ink of a rail button. Its fills are drawn by `motion::glide` and `motion::hover`.
pub fn activity_bar_button(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let t = tokens_from_theme(theme);
        let ink = if active || Touch::from(status).reached() {
            t.text_primary
        } else {
            t.text_muted
        };
        plain(Color::TRANSPARENT, ink, radius::RAIL_BUTTON)
    }
}

pub fn tooltip_box(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        shadow: short_shadow(&t),
        ..surface(&t, Elevation::Overlay, t.radius_sm())
    }
}

pub fn status_bar_container(theme: &Theme) -> container::Style {
    container::Style {
        text_color: Some(tokens_from_theme(theme).text_muted),
        ..chrome_container(theme)
    }
}

pub fn status_bar_button(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens_from_theme(theme);
    let touch = Touch::from(status);
    let ink = if touch.reached() {
        t.text_primary
    } else {
        t.text_muted
    };
    plain(touch.layer(&t), ink, t.radius_sm())
}

pub fn topbar_container(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        text_color: Some(t.text_primary),
        ..block(with_alpha(t.bg_sidebar, t.panel_surface_alpha), 0.0)
    }
}

/// Window background (`chrome`): title/tab bar, activity bar, status bar.
pub fn chrome_container(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        text_color: Some(t.text_primary),
        ..block(
            with_alpha(t.bg_chrome, t.bg_chrome.a * t.panel_surface_alpha),
            0.0,
        )
    }
}

/// The floating content canvas. Its hairline comes from [`panel_ring`], drawn above the panel
/// content by `PanelFrame`, so children with their own background cannot cover it.
pub fn content_panel(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        shadow: panel_shadow(&t),
        text_color: Some(t.text_primary),
        ..block(
            with_alpha(t.bg_root, t.bg_root.a * t.panel_surface_alpha),
            panel_radius(&t),
        )
    }
}

/// Canvas corner radius. Capped at 12px because native web views are square: a larger custom
/// radius would let their corners stick out of the canvas.
pub fn panel_radius(t: &ThemeTokens) -> f32 {
    t.radius_lg().min(12.0)
}

/// 1px hairline around the canvas.
pub fn panel_ring(t: &ThemeTokens) -> Color {
    t.line2
}

/// Only light themes cast a shadow: on dark chrome it is invisible and costs a software blur.
fn panel_shadow(t: &ThemeTokens) -> Shadow {
    if t.is_light {
        Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.04),
            offset: Vector::new(0.0, 1.0),
            blur_radius: 2.0,
        }
    } else {
        Shadow::default()
    }
}

/// Tab radius: the one of the other controls.
pub fn tab_radius(t: &ThemeTokens) -> f32 {
    t.radius_control().min(14.0)
}

/// Shadow of small floating pieces: tooltips and notices.
fn short_shadow(t: &ThemeTokens) -> Shadow {
    Shadow {
        color: if t.is_light {
            Color::from_rgba(20.0 / 255.0, 20.0 / 255.0, 30.0 / 255.0, 0.12)
        } else {
            Color::from_rgba(0.0, 0.0, 0.0, 0.45)
        },
        offset: Vector::new(0.0, 8.0),
        blur_radius: 24.0,
    }
}

/// Tab in the title bar. The active one is a piece of canvas with a hairline; the others are
/// only text until the pointer reaches them.
pub fn topbar_tab(active: bool, hovered: bool) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let t = tokens_from_theme(theme);
        let radius = tab_radius(&t);
        let (fill, ink, edge) = if active {
            let fill = if t.is_light { t.bg_root } else { t.bg_surface };
            (fill, t.text_primary, t.line2)
        } else if hovered {
            (t.hover, t.text_secondary, Color::TRANSPARENT)
        } else {
            (Color::TRANSPARENT, t.text_muted, Color::TRANSPARENT)
        };
        container::Style {
            text_color: Some(ink),
            border: outline(edge, 1.0, radius),
            ..block(fill, radius)
        }
    }
}

/// Pill of the vertical tab list. It sits on the canvas instead of the chrome, where the light
/// canvas color would not stand out, so the active tab uses the selection overlay.
pub fn vertical_tab(active: bool, hovered: bool) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let mut style = topbar_tab(active, hovered)(theme);
        if active {
            style.background = Some(Background::Color(tokens_from_theme(theme).sel));
            style.border.color = Color::TRANSPARENT;
        }
        style
    }
}

/// Accent line that marks where a dragged tab will land.
pub fn topbar_tab_marker(theme: &Theme) -> container::Style {
    block(tokens_from_theme(theme).accent, 1.0)
}

/// Transparent text/icon button with `hover` background (workspace switcher, `+`).
pub fn chrome_ghost_button(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens_from_theme(theme);
    let touch = Touch::from(status);
    let ink = match touch {
        Touch::Hover | Touch::Press => t.text_primary,
        Touch::Disabled => t.fg4,
        Touch::Idle => t.text_muted,
    };
    plain(touch.layer(&t), ink, t.radius_control())
}

/// Search field of the title bar: a well with a hairline that opens the palette.
pub fn search_pill(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens_from_theme(theme);
    let touch = Touch::from(status);
    let radius = t.radius_control();
    button::Style {
        border: outline(if touch.reached() { t.line2 } else { t.line }, 1.0, radius),
        ..plain(
            if touch.reached() { t.sel } else { t.hover },
            t.text_muted,
            radius,
        )
    }
}

/// The command field of the home screen: the same field, larger and on the canvas.
pub fn home_field(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens_from_theme(theme);
    let radius = t.radius_lg();
    let edge = if Touch::from(status).reached() {
        with_alpha(t.accent, 0.55)
    } else {
        t.edge(Elevation::Overlay)
    };
    button::Style {
        background: Some(t.fill(Elevation::Raised)),
        text_color: t.text_muted,
        border: outline(edge, 1.0, radius),
        ..Default::default()
    }
}

/// Filled accent preset circle (22px).
pub fn accent_swatch(color: Color) -> impl Fn(&Theme) -> container::Style {
    move |_theme| block(color, 11.0)
}

/// Outer ring around an accent swatch: the 3px gap plus a 2px ring form the double ring.
pub fn accent_swatch_ring(color: Color, selected: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        border: outline(if selected { color } else { Color::TRANSPARENT }, 2.0, 16.0),
        ..Default::default()
    }
}

/// Button without any chrome (the content draws its own states).
pub fn bare_button(_theme: &Theme, _status: button::Status) -> button::Style {
    button::Style {
        background: None,
        ..Default::default()
    }
}

/// Small `x` inside a title-bar tab.
pub fn tab_close_button(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens_from_theme(theme);
    let (fill, ink) = if Touch::from(status).reached() {
        (t.sel, t.text_primary)
    } else {
        (Color::TRANSPARENT, t.text_muted)
    };
    plain(fill, ink, t.radius_xs())
}

/// Own window controls: hover `hover`; the close button turns `danger` on hover.
pub fn window_control_button(is_close: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let t = tokens_from_theme(theme);
        let hovered = Touch::from(status).reached();
        let fill = match (hovered, is_close) {
            (true, true) => t.danger,
            (true, false) => t.hover,
            _ => Color::TRANSPARENT,
        };
        plain(fill, window_control_icon_color(&t, hovered, is_close), 0.0)
    }
}

/// Icon color for a window control button given its hover state.
pub fn window_control_icon_color(t: &ThemeTokens, hovered: bool, is_close: bool) -> Color {
    match (hovered, is_close) {
        (true, true) => Color::WHITE,
        (true, false) => t.text_primary,
        _ => t.text_muted,
    }
}

// ---- Badges ----

pub fn count_pill(active: bool) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let t = tokens_from_theme(theme);
        let (fill, ink) = if active {
            (t.accent_fill(), t.accent)
        } else {
            (t.hover, t.text_muted)
        };
        container::Style {
            text_color: Some(ink),
            ..block(fill, t.radius_xs())
        }
    }
}

/// Tinted label of a state. The tint is enough, so it has no edge of its own.
pub fn status_badge(color: Color) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let t = tokens_from_theme(theme);
        container::Style {
            text_color: Some(color),
            border: outline(with_alpha(color, 0.22), 1.0, t.radius_xs()),
            ..block(
                with_alpha(color, if t.is_light { 0.09 } else { 0.12 }),
                t.radius_xs(),
            )
        }
    }
}

pub fn theme_swatch_chip(color: Color, border_color: Color) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let radius = tokens_from_theme(theme).radius_xs().min(4.0);
        container::Style {
            border: outline(border_color, 1.0, radius),
            ..block(color, radius)
        }
    }
}

/// Solid geometric circle dot for status indicators (zero emojis).
pub fn status_dot(color: Color, size: f32) -> impl Fn(&Theme) -> container::Style {
    move |_theme| block(color, size / 2.0)
}

/// Key cap of a shortcut: the bottom edge is a little stronger, like a real key.
pub fn shortcut_badge(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        text_color: Some(t.text_secondary),
        border: outline(t.line2, 1.0, t.radius_xs().max(1.0)),
        ..block(t.hover, t.radius_xs())
    }
}

// ---- Rows ----

/// Row of a list: quiet, `hover` under the pointer, `sel` when it is the current one.
fn list_row(t: &ThemeTokens, active: bool, status: button::Status) -> button::Style {
    let touch = Touch::from(status);
    let fill = if active { t.sel } else { touch.layer(t) };
    let ink = if active || touch.reached() {
        t.text_primary
    } else {
        t.text_secondary
    };
    plain(fill, ink, t.radius_control())
}

/// [`nav_item_button`] whose hover is drawn by `motion::hover`.
pub fn quiet_row(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let t = tokens_from_theme(theme);
        let mut style = list_row(&t, active, status);
        if !active {
            style.background = None;
        }
        style
    }
}

pub fn nav_item_button(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| list_row(&tokens_from_theme(theme), active, status)
}

/// Explorer tree row: no ring, `sel` when current, `hover` on hover.
pub fn explorer_row_button(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let t = tokens_from_theme(theme);
        button::Style {
            text_color: t.text_primary,
            border: rounded(t.radius_sm()),
            ..list_row(&t, active, status)
        }
    }
}

/// Linha de um agente na lateral. Quem espera você ganha um fundo leve; o resto do aviso fica no
/// ponto e no texto, para dois agentes esperando não virarem dois blocos amarelos.
pub fn nav_item_button_with_alert(
    active: bool,
    alert: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    let calm = nav_item_button(active);
    move |theme, status| {
        let style = calm(theme, status);
        if active || !alert {
            return style;
        }
        let t = tokens_from_theme(theme);
        let strength = if Touch::from(status).reached() {
            0.14
        } else {
            0.08
        };
        button::Style {
            background: Some(Background::Color(with_alpha(t.warning, strength))),
            text_color: t.text_primary,
            ..style
        }
    }
}

// ---- Buttons ----

/// The one filled button of a screen. In dark themes its top catches the light.
pub fn primary_button(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens_from_theme(theme);
    let radius = t.radius_control();
    match Touch::from(status) {
        // Off is gray, not a faded accent, which still looked like the button to press.
        Touch::Disabled => button::Style {
            border: outline(t.line, 1.0, radius),
            ..plain(t.hover, with_alpha(t.text_muted, 0.75), radius)
        },
        touch => {
            let fill = match touch {
                Touch::Hover => t.accent_hover,
                Touch::Press => t.accent_pressed,
                _ => t.accent,
            };
            button::Style {
                border: outline(
                    mix(fill, Color::WHITE, if t.is_light { 0.0 } else { 0.22 }),
                    1.0,
                    radius,
                ),
                ..plain(fill, t.on_accent, radius)
            }
        }
    }
}

/// Discreet filled button: `sel` background, brighter on hover.
pub fn sel_button(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens_from_theme(theme);
    let (fill, ink) = if Touch::from(status).reached() {
        (with_alpha(t.sel, (t.sel.a * 1.7).min(1.0)), t.text_primary)
    } else {
        (t.sel, t.text_secondary)
    };
    plain(fill, ink, t.radius_control())
}

/// Every other button: a translucent fill with a hairline, so it sits on any surface.
pub fn secondary_button(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens_from_theme(theme);
    let radius = t.radius_control();
    let (fill, edge, ink) = match Touch::from(status) {
        Touch::Idle => (t.hover, t.line, t.text_primary),
        Touch::Hover => (t.sel, t.line2, t.text_primary),
        Touch::Press => (t.line2, t.line2, t.text_primary),
        Touch::Disabled => (Color::TRANSPARENT, t.line, with_alpha(t.text_muted, 0.55)),
    };
    button::Style {
        border: outline(edge, 1.0, radius),
        ..plain(fill, ink, radius)
    }
}

/// Option of a group: accent tint and edge when chosen, a secondary button otherwise.
pub fn choice_button(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        if !selected {
            return secondary_button(theme, status);
        }
        let t = tokens_from_theme(theme);
        let radius = t.radius_control();
        let base = t.accent_fill();
        let fill = if Touch::from(status).reached() {
            with_alpha(base, base.a + 0.06)
        } else {
            base
        };
        button::Style {
            border: outline(with_alpha(t.accent, 0.55), 1.0, radius),
            ..plain(
                fill,
                if t.is_light { t.accent } else { t.accent_soft },
                radius,
            )
        }
    }
}

pub fn danger_ghost_button(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens_from_theme(theme);
    let (fill, ink) = match Touch::from(status) {
        Touch::Hover => (with_alpha(t.danger, 0.13), t.danger),
        Touch::Press => (with_alpha(t.danger, 0.22), t.danger),
        _ => (Color::TRANSPARENT, t.text_muted),
    };
    plain(fill, ink, t.radius_sm())
}

pub fn danger_button(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens_from_theme(theme);
    let radius = t.radius_control();
    let fill = match Touch::from(status) {
        Touch::Hover => 0.20,
        Touch::Press => 0.28,
        _ => 0.12,
    };
    button::Style {
        border: outline(with_alpha(t.danger, 0.34), 1.0, radius),
        ..plain(with_alpha(t.danger, fill), t.danger, radius)
    }
}

pub fn icon_ghost_button(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens_from_theme(theme);
    let touch = Touch::from(status);
    let ink = match touch {
        Touch::Hover | Touch::Press => t.text_primary,
        Touch::Disabled => with_alpha(t.text_muted, 0.45),
        Touch::Idle => t.text_muted,
    };
    plain(touch.layer(&t), ink, t.radius_sm())
}

pub fn mode_badge_button(color: Color) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let t = tokens_from_theme(theme);
        let alpha = match Touch::from(status) {
            Touch::Hover => 0.20,
            Touch::Press => 0.28,
            _ if t.is_light => 0.10,
            _ => 0.12,
        };
        button::Style {
            border: outline(with_alpha(color, 0.26), 1.0, t.radius_sm()),
            ..plain(with_alpha(color, alpha), color, t.radius_sm())
        }
    }
}

// ---- Fields ----

fn field(
    t: &ThemeTokens,
    background: Background,
    border: Border,
    value: Color,
) -> text_input::Style {
    text_input::Style {
        background,
        border,
        icon: t.text_muted,
        placeholder: t.text_muted,
        value,
        selection: t.text_selection(),
    }
}

/// A field inside a surface that already frames it.
fn frameless_field(theme: &Theme) -> text_input::Style {
    let t = tokens_from_theme(theme);
    field(
        &t,
        Background::Color(Color::TRANSPARENT),
        rounded(0.0),
        t.text_primary,
    )
}

fn field_edge(t: &ThemeTokens, status: text_input::Status) -> Color {
    match status {
        text_input::Status::Focused => t.border_active,
        text_input::Status::Hovered => t.border_strong,
        _ => t.line2,
    }
}

pub fn command_input_style(theme: &Theme, status: text_input::Status) -> text_input::Style {
    let t = tokens_from_theme(theme);
    field(
        &t,
        t.fill(Elevation::Well),
        outline(field_edge(&t, status), 1.0, t.radius_control()),
        t.text_primary,
    )
}

/// Campo da barra de busca do terminal: sem caixa (fundo transparente, sem borda).
pub fn terminal_search_input_style(
    theme: &Theme,
    _status: text_input::Status,
) -> text_input::Style {
    frameless_field(theme)
}

/// Borderless search field of the Ctrl+K palette.
pub fn palette_search_input(theme: &Theme, _status: text_input::Status) -> text_input::Style {
    frameless_field(theme)
}

/// Frameless text input embedded inside [`flow_command_card`].
pub fn flow_command_input(theme: &Theme, _status: text_input::Status) -> text_input::Style {
    frameless_field(theme)
}

pub fn hex_input_style(invalid: bool) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |theme, status| {
        let t = tokens_from_theme(theme);
        let (edge, value) = if invalid {
            (t.danger, t.danger)
        } else {
            (field_edge(&t, status), t.text_primary)
        };
        field(
            &t,
            t.fill(Elevation::Well),
            outline(edge, 1.0, t.radius_sm()),
            value,
        )
    }
}

pub fn code_editor_style(theme: &Theme, _status: text_editor::Status) -> text_editor::Style {
    let t = tokens_from_theme(theme);
    text_editor::Style {
        background: Background::Color(with_alpha(t.bg_root, t.panel_surface_alpha)),
        border: rounded(0.0),
        icon: t.text_muted,
        placeholder: t.text_muted,
        value: t.text_primary,
        selection: t.text_selection(),
    }
}

/// Editor do compositor de prompt: sem fundo nem borda, o cartao `raised` fica por fora.
pub fn composer_editor_style(theme: &Theme, status: text_editor::Status) -> text_editor::Style {
    code_editor_transparent_style(theme, status)
}

/// Transparent variant for the file editor: the current-line band is drawn underneath.
pub fn code_editor_transparent_style(
    theme: &Theme,
    status: text_editor::Status,
) -> text_editor::Style {
    text_editor::Style {
        background: Background::Color(Color::TRANSPARENT),
        ..code_editor_style(theme, status)
    }
}

// ---- Panes and editor ----

pub fn pane_grid_style(theme: &Theme) -> pane_grid::Style {
    let t = tokens_from_theme(theme);
    pane_grid::Style {
        hovered_region: pane_grid::Highlight {
            background: Background::Color(with_alpha(t.accent, 0.12)),
            border: outline(with_alpha(t.accent, 0.7), 1.0, t.radius_control()),
        },
        picked_split: pane_grid::Line {
            color: t.accent,
            width: 2.0,
        },
        hovered_split: pane_grid::Line {
            color: with_alpha(t.accent, 0.55),
            width: 2.0,
        },
    }
}

/// Line under the header of a pane in a split: accent on the pane that has the keyboard.
pub fn pane_edge(focused: bool) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let t = tokens_from_theme(theme);
        block(if focused { t.accent } else { t.line }, 0.0)
    }
}

/// What shows between the panes of a split: one hairline. With a background image the panes
/// are see-through, so the line is drawn by [`pane_content_style`] instead.
pub fn pane_gap(multi_pane: bool) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let t = tokens_from_theme(theme);
        if multi_pane && !t.transparent_terminal_bg {
            block(t.line2, 0.0)
        } else {
            container::Style::default()
        }
    }
}

pub fn pane_content_style(multi_pane: bool) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let t = tokens_from_theme(theme);
        let clear = t.transparent_terminal_bg;
        container::Style {
            background: (!clear).then_some(Background::Color(t.bg_root)),
            border: if clear && multi_pane {
                outline(t.line, 1.0, 0.0)
            } else {
                rounded(0.0)
            },
            text_color: Some(t.text_primary),
            ..Default::default()
        }
    }
}

/// Header of a pane in a split. The ring says which one has the keyboard, so the header only
/// brightens its text.
pub fn pane_header_container(focused: bool) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let t = tokens_from_theme(theme);
        container::Style {
            text_color: Some(if focused {
                t.text_primary
            } else {
                t.text_muted
            }),
            ..Default::default()
        }
    }
}

pub fn editor_find_bar(theme: &Theme) -> container::Style {
    topbar_container(theme)
}

pub fn editor_root_container(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        text_color: Some(t.text_primary),
        ..block(with_alpha(t.bg_root, t.panel_surface_alpha), 0.0)
    }
}

// ---- Floating layers ----

/// Card of the palette and of every dialog.
pub fn palette_card(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    surface(&t, Elevation::Overlay, t.radius_overlay())
}

/// Menu that opens from a control: status strip, context menus.
pub fn menu_card(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    surface(&t, Elevation::Overlay, t.radius_lg())
}

/// Row of a [`menu_card`].
pub fn menu_row(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens_from_theme(theme);
    let touch = Touch::from(status);
    let ink = if touch.reached() {
        t.text_primary
    } else {
        t.text_secondary
    };
    plain(touch.layer(&t), ink, t.radius_control())
}

/// On and off. The knob is light on the accent and the track is a quiet well when off.
pub fn switch(theme: &Theme, status: toggler::Status) -> toggler::Style {
    let t = tokens_from_theme(theme);
    let (on, reached, enabled) = match status {
        toggler::Status::Active { is_toggled } => (is_toggled, false, true),
        toggler::Status::Hovered { is_toggled } => (is_toggled, true, true),
        toggler::Status::Disabled => (false, false, false),
    };
    let track = match (on, reached) {
        (true, false) => t.accent,
        (true, true) => t.accent_hover,
        // The pressed fill of a light theme is close to the paper: the track would vanish.
        (false, false) if t.is_light => t.border_strong,
        (false, false) => t.bg_surface_pressed,
        (false, true) => with_alpha(t.text_muted, if t.is_light { 0.6 } else { 0.35 }),
    };
    let knob = if on || t.is_light {
        Color::WHITE
    } else {
        t.text_secondary
    };
    let fade = if enabled { 1.0 } else { 0.45 };
    toggler::Style {
        background: with_alpha(track, track.a * fade),
        background_border_width: 0.0,
        background_border_color: Color::TRANSPARENT,
        foreground: with_alpha(knob, knob.a * fade),
        foreground_border_width: 0.0,
        foreground_border_color: Color::TRANSPARENT,
    }
}

/// Box of a yes or no that goes with a form.
pub fn tick(theme: &Theme, status: checkbox::Status) -> checkbox::Style {
    let t = tokens_from_theme(theme);
    let (on, reached) = match status {
        checkbox::Status::Active { is_checked } | checkbox::Status::Disabled { is_checked } => {
            (is_checked, false)
        }
        checkbox::Status::Hovered { is_checked } => (is_checked, true),
    };
    let edge = match (on, reached) {
        (true, _) => t.accent,
        (false, true) => with_alpha(t.accent, 0.55),
        (false, false) => t.border_strong,
    };
    checkbox::Style {
        background: if on {
            Background::Color(t.accent)
        } else {
            t.fill(Elevation::Well)
        },
        icon_color: t.on_accent,
        border: outline(edge, 1.0, t.radius_sm()),
        text_color: Some(t.text_primary),
    }
}

/// Side column of a dialog, one step below the card. Its outer corners follow the card's.
pub fn dialog_side(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    let radius = (t.radius_overlay() - 1.0).max(0.0);
    container::Style {
        background: Some(Background::Color(t.bg_sidebar)),
        border: Border {
            radius: iced::border::left(radius),
            ..Default::default()
        },
        ..Default::default()
    }
}

/// Cartao do compositor de prompt: `raised` e anel discreto, sem sombra.
pub fn composer_card(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    surface(&t, Elevation::Raised, t.radius_lg())
}

/// Lista de sugestoes do compositor, igual ao cartao do editor.
/// Sem `shadow`: o blur sangrava uma faixa escura fora da borda direita no renderer por
/// software (tiny-skia); o anel separa a lista do terminal.
pub fn composer_suggestions_card(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        shadow: Shadow::default(),
        ..surface(&t, Elevation::Overlay, t.radius_lg())
    }
}

/// Selected row of a list driven by the keyboard. The accent tint says "Enter runs this one".
fn command_row(t: &ThemeTokens, selected: bool, status: button::Status) -> button::Style {
    let touch = Touch::from(status);
    let fill = if selected {
        t.accent_fill()
    } else {
        touch.layer(t)
    };
    plain(fill, t.text_primary, t.radius_control())
}

pub fn palette_item_button(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| command_row(&tokens_from_theme(theme), selected, status)
}

/// Flat palette row: accent tint when active, `hover` overlay otherwise.
pub fn palette_row_button(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    palette_item_button(selected)
}

/// Cartao de aviso no canto do painel: `raised`, anel discreto e sombra curta.
pub fn notice_card(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        shadow: short_shadow(&t),
        ..surface(&t, Elevation::Overlay, t.radius_lg())
    }
}

/// Aviso recolhido numa linha: o mesmo cartão, inteiro clicável.
pub fn notice_card_line(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens_from_theme(theme);
    let card = notice_card(theme);
    button::Style {
        background: card.background,
        text_color: t.text_primary,
        border: Border {
            color: if Touch::from(status).reached() {
                t.border_strong
            } else {
                card.border.color
            },
            ..card.border
        },
        shadow: card.shadow,
    }
}

/// Quadrado com o icone do agente no cartao de aviso, tingido de aviso.
pub fn notice_card_badge(theme: &Theme) -> container::Style {
    notice_card_badge_in(tokens_from_theme(theme).warning)(theme)
}

/// O mesmo quadrado de ícone, na cor do que o cartão conta.
pub fn notice_card_badge_in(color: Color) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        block(
            with_alpha(color, 0.13),
            tokens_from_theme(theme).radius_control(),
        )
    }
}

/// Cartão de um agente na Órbita: a borda diz se ele espera você ou está sob o mouse.
pub fn agent_map_card(edge: Color) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let t = tokens_from_theme(theme);
        container::Style {
            border: outline(edge, 1.0, t.radius_lg()),
            ..surface(&t, Elevation::Raised, t.radius_lg())
        }
    }
}

// ---- Cards of a page ----

/// Group of settings and other grouped content.
pub fn settings_section_card(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    surface(&t, Elevation::Card, t.radius_lg())
}

pub fn settings_preview_box(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    surface(&t, Elevation::Well, t.radius_control())
}

pub fn sidebar_empty_card(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        text_color: Some(t.text_muted),
        ..surface(&t, Elevation::Card, t.radius_control())
    }
}

pub fn theme_editor_subcard(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    surface(&t, Elevation::Card, t.radius_control())
}

// ---- Theme editor ----

pub fn color_swatch_button(
    swatch: Color,
    active: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let t = tokens_from_theme(theme);
        let (edge, width) = match (active, Touch::from(status).reached()) {
            (true, _) => (t.border_active, 2.0),
            (false, true) => (t.text_primary, 1.5),
            (false, false) => (t.border_strong, 1.0),
        };
        let radius = t.radius_xs().min(5.0);
        button::Style {
            background: Some(Background::Color(swatch)),
            text_color: t.text_primary,
            border: outline(edge, width, radius),
            ..Default::default()
        }
    }
}

pub fn ansi_swatch_cell_button(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    choice_button(selected)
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
                border: rounded(2.0),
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

// ---- Settings ----

/// Section in the settings list: `sel` when current, quiet otherwise.
pub fn settings_nav_button(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    // Ink only: the fills are drawn by `motion::glide` and `motion::hover`.
    move |theme, status| {
        let t = tokens_from_theme(theme);
        button::Style {
            text_color: if active || Touch::from(status).reached() {
                t.text_primary
            } else {
                t.text_secondary
            },
            ..Default::default()
        }
    }
}

/// Theme thumbnail frame: 2px accent ring when selected, 1px `line` otherwise.
pub fn settings_theme_thumb(
    fill: Color,
    ring: Color,
    selected: bool,
    line: Color,
) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let (edge, width) = if selected { (ring, 2.0) } else { (line, 1.0) };
        container::Style {
            border: outline(edge, width, radius::CONTROL),
            ..block(fill, radius::CONTROL)
        }
    }
}

/// Plain filled block used to draw the "text lines" inside a theme thumbnail.
pub fn settings_thumb_block(color: Color, radius: f32) -> impl Fn(&Theme) -> container::Style {
    move |_theme| block(color, radius)
}

/// Pick list: the same fill and edge as a secondary button.
pub fn settings_pick_list(
    theme: &Theme,
    status: iced::widget::pick_list::Status,
) -> iced::widget::pick_list::Style {
    use iced::widget::pick_list::Status;
    let t = tokens_from_theme(theme);
    let (fill, edge) = match status {
        Status::Active => (t.hover, t.line),
        Status::Hovered => (t.sel, t.line2),
        Status::Opened => (t.sel, t.border_active),
    };
    iced::widget::pick_list::Style {
        text_color: t.text_primary,
        placeholder_color: t.text_muted,
        handle_color: t.text_muted,
        background: Background::Color(fill),
        border: outline(edge, 1.0, t.radius_control()),
    }
}

pub fn settings_pick_menu(theme: &Theme) -> iced::overlay::menu::Style {
    let t = tokens_from_theme(theme);
    iced::overlay::menu::Style {
        background: Background::Color(t.raised),
        border: outline(t.edge(Elevation::Overlay), 1.0, t.radius_control()),
        text_color: t.text_secondary,
        selected_text_color: t.text_primary,
        selected_background: Background::Color(t.accent_fill()),
    }
}

pub fn settings_stepper_button(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens_from_theme(theme);
    let mut style = secondary_button(theme, status);
    if status == button::Status::Disabled {
        style.text_color = t.fg4;
    }
    style
}

/// Ghost text action (no chrome, `fg-3` turning `fg` on hover).
pub fn settings_text_action(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let t = tokens_from_theme(theme);
        let touch = Touch::from(status);
        let ink = if active {
            t.accent
        } else if touch.reached() {
            t.text_primary
        } else {
            t.text_muted
        };
        plain(touch.layer(&t), ink, t.radius_sm())
    }
}

/// Segmented control track: a well with a hairline.
pub fn settings_segment_track(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        text_color: None,
        ..surface(&t, Elevation::Well, t.radius_control())
    }
}

/// Segment inside [`settings_segment_track`]: the active one rises out of the well.
pub fn settings_segment_button(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let t = tokens_from_theme(theme);
        let radius = (t.radius_control() - 2.0).max(0.0);
        if active {
            let fill = if t.is_light {
                t.bg_surface
            } else {
                t.bg_surface_pressed
            };
            return button::Style {
                border: outline(t.line2, 1.0, radius),
                ..plain(fill, t.text_primary, radius)
            };
        }
        let touch = Touch::from(status);
        let ink = if touch.reached() {
            t.text_primary
        } else {
            t.text_muted
        };
        plain(touch.layer(&t), ink, radius)
    }
}

/// Row slider: `line-2` track, accent fill, white handle.
pub fn settings_row_slider(accent: Color) -> impl Fn(&Theme, slider::Status) -> slider::Style {
    move |theme, _status| {
        let t = tokens_from_theme(theme);
        slider::Style {
            rail: slider::Rail {
                backgrounds: (Background::Color(accent), Background::Color(t.line2)),
                width: 4.0,
                border: rounded(2.0),
            },
            handle: slider::Handle {
                shape: slider::HandleShape::Circle { radius: 7.0 },
                background: Background::Color(Color::WHITE),
                border_width: 0.0,
                border_color: Color::TRANSPARENT,
            },
        }
    }
}

// ---- Flow ----

/// Colored bar next to a step in the trace flow detail view.
pub fn flow_kind_bar(color: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| block(color, 2.0)
}

/// Workflow preset button in the Flow command card row 2.
pub fn flow_preset_button(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let t = tokens_from_theme(theme);
        let touch = Touch::from(status);
        let (fill, ink) = if active {
            (t.accent_tint, t.accent)
        } else if touch.reached() {
            (touch.layer(&t), t.text_primary)
        } else {
            (Color::TRANSPARENT, t.text_muted)
        };
        plain(fill, ink, t.radius_control())
    }
}

/// Request of the person in the Flow conversation. The corner next to the reply is tighter.
pub fn flow_prompt_bubble(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    let radius = iced::border::Radius::new(t.radius_lg()).bottom_right(3.0);
    container::Style {
        border: Border {
            color: t.accent_edge,
            width: 1.0,
            radius,
        },
        text_color: Some(t.text_primary),
        ..block(t.accent_tint, 0.0)
    }
}

/// Request that waits in the Flow queue.
pub fn flow_queued_bubble(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        text_color: Some(t.text_secondary),
        ..surface(&t, Elevation::Card, t.radius_lg())
    }
}

/// What a run did, under its request. The active run stands out.
pub fn flow_turn_card(active: bool) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let t = tokens_from_theme(theme);
        let level = if active {
            Elevation::Raised
        } else {
            Elevation::Card
        };
        surface(&t, level, t.radius_lg())
    }
}

/// Graph and timeline inside [`flow_turn_card`]. As its last section, it follows the corners
/// of the card.
pub fn flow_graph_well(last: bool) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let t = tokens_from_theme(theme);
        let mut style = block(t.bg_input, 0.0);
        if last {
            // One pixel in from the hairline of the card.
            let corner = t.radius_lg() - 1.0;
            style.border.radius.bottom_right = corner;
            style.border.radius.bottom_left = corner;
        }
        style
    }
}

/// Small outlined label: mode, agent, past run.
pub fn flow_tag(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        border: outline(t.line2, 1.0, t.radius_xs()),
        ..Default::default()
    }
}

/// Step or file of a run, which opens in the inspector.
pub fn flow_step_chip(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let t = tokens_from_theme(theme);
        let hovered = Touch::from(status).reached();
        let edge = if selected { t.accent } else { t.line2 };
        button::Style {
            border: outline(edge, 1.0, t.radius_sm()),
            ..plain(
                if hovered { t.bg_surface_alt } else { t.bg_root },
                t.text_primary,
                t.radius_sm(),
            )
        }
    }
}

/// Field and controls where a Flow run starts.
pub fn flow_composer(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        border: outline(t.border_strong, 1.0, t.radius_lg()),
        ..surface(&t, Elevation::Well, t.radius_lg())
    }
}

/// Button that floats over the Flow conversation.
pub fn flow_jump_button(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens_from_theme(theme);
    let hovered = Touch::from(status).reached();
    button::Style {
        border: outline(t.border_strong, 1.0, t.radius_control()),
        shadow: short_shadow(&t),
        ..plain(
            if hovered { t.bg_surface_alt } else { t.raised },
            t.text_primary,
            t.radius_control(),
        )
    }
}

/// Flow inspector over the conversation, in a narrow window.
pub fn flow_drawer(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        shadow: short_shadow(&t),
        ..block(t.bg_sidebar, 0.0)
    }
}

/// Line of a patch: `fill` is one of the status tints, or transparent.
pub fn flow_diff_line(fill: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| block(fill, 0.0)
}

/// Attention / approval card inside the Flow Economy inspector.
pub fn flow_ask_card(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    container::Style {
        border: outline(with_alpha(t.warning, 0.24), 1.0, t.radius_lg()),
        ..block(with_alpha(t.warning, 0.09), t.radius_lg())
    }
}

/// Monospace command box inside [`flow_ask_card`].
pub fn flow_code_box(theme: &Theme) -> container::Style {
    settings_preview_box(theme)
}

/// 28x28 rounded brand container.
pub fn flow_brand_badge(theme: &Theme) -> container::Style {
    let t = tokens_from_theme(theme);
    block(t.sel, t.radius_control())
}

/// Progress bar track.
pub fn flow_progress_track(theme: &Theme) -> container::Style {
    block(tokens_from_theme(theme).sel, 3.0)
}

/// Progress bar fill.
pub fn flow_progress_fill(color: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| block(color, 3.0)
}

/// Interactive card on the Flow overview canvas (open agent or recent run).
pub fn flow_overview_card(accent_border: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let t = tokens_from_theme(theme);
        let hovered = Touch::from(status).reached();
        let edge = if accent_border {
            with_alpha(t.accent, 0.6)
        } else if hovered {
            t.border_strong
        } else {
            t.line2
        };
        button::Style {
            background: Some(if hovered {
                Background::Color(t.bg_surface_alt)
            } else {
                t.fill(Elevation::Raised)
            }),
            text_color: t.text_primary,
            border: outline(edge, 1.0, t.radius_lg()),
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::font::Family;
    use orbit_core::{BackgroundScope, HexColor, ThemeCatalog};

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
    fn dark_and_light_tokens_meet_minimum_readability_targets() {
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

            // WCAG AA (4.5:1) for secondary and muted text on every background they sit on.
            for (bg_name, bg) in [
                ("bg_root", t.bg_root),
                ("bg_chrome", t.bg_chrome),
                ("bg_surface", t.bg_surface),
                ("bg_input", t.bg_input),
            ] {
                for (text_name, text) in [
                    ("text_secondary", t.text_secondary),
                    ("text_muted", t.text_muted),
                ] {
                    let ratio = contrast_ratio(text, bg);
                    assert!(
                        ratio >= 4.5,
                        "{name}: {text_name} on {bg_name} contrast {ratio:.2} < 4.5"
                    );
                }
            }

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
    fn shell_radii_follow_the_theme_and_stay_capped() {
        for (base, panel, tab) in [
            (0.0, 0.0, 0.0),
            (3.0, 6.0, 4.0),
            (6.0, 12.0, 8.0),
            (16.0, 12.0, 14.0),
        ] {
            let t = ThemeTokens {
                radius_base: base,
                ..DARK
            };
            assert_eq!(panel_radius(&t), panel, "panel at {base}");
            assert_eq!(tab_radius(&t), tab, "tab at {base}");
        }
    }

    #[test]
    fn fallback_tokens_match_the_builtin_themes() {
        let catalog = ThemeCatalog::builtins_only();
        for (id, fallback) in [("orbit-dark", DARK), ("orbit-light", LIGHT)] {
            let resolved = ThemeTokens::from_resolved(catalog.find(id).unwrap());
            assert_eq!(resolved, fallback, "{id}");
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
        assert_eq!(card.border.radius, gruv_tokens.radius_overlay().into());
        assert_eq!(card.background, Some(gruv_tokens.fill(Elevation::Overlay)));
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
            .replace("bg = \"#111217\"", "bg = \"#11151f\"")
            .replace("base = \"#7390ff\"", "base = \"#22c55e\"")
            .replace("red = \"#fb6470\"", "red = \"#ef4444\"");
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
        assert!(pane_content_style(false)(&solid_theme).background.is_some());

        // Terminal scope: panes become transparent while the panel stays opaque.
        let term_tokens = base.with_background_effects(true, BackgroundScope::Terminal, 0.70);
        let term_theme = orbit_theme_from_tokens(&dark.id, term_tokens);
        assert!(pane_content_style(false)(&term_theme).background.is_none());
        let Some(Background::Color(term_panel)) = content_panel(&term_theme).background else {
            panic!("content panel should have background color");
        };
        assert!((term_panel.a - 1.0).abs() < 0.001);

        // Window scope: terminal panes and the single content panel become translucent.
        let win_tokens = base.with_background_effects(true, BackgroundScope::Window, 0.50);
        let win_theme = orbit_theme_from_tokens(&dark.id, win_tokens);
        assert_ne!(term_theme.to_string(), win_theme.to_string());
        assert!(pane_content_style(false)(&win_theme).background.is_none());
        let Some(Background::Color(win_panel)) = content_panel(&win_theme).background else {
            panic!("content panel should have translucent background color");
        };
        assert!(win_panel.a < 0.90 && win_panel.a > 0.35);
    }

    /// Luminance of a fill, for a gradient the one of its first stop.
    fn fill_luminance(fill: Background) -> f32 {
        match fill {
            Background::Color(color) => relative_luminance(color),
            Background::Gradient(iced::Gradient::Linear(linear)) => {
                relative_luminance(linear.stops[0].expect("first stop").color)
            }
        }
    }

    #[test]
    fn each_elevation_is_lighter_than_the_one_below_and_only_overlays_cast_shadow() {
        for id in ["orbit-dark", "orbit-aurora"] {
            let catalog = ThemeCatalog::builtins_only();
            let t = ThemeTokens::from_resolved(catalog.find(id).unwrap());
            let steps = [
                relative_luminance(t.bg_chrome),
                relative_luminance(t.bg_root),
                fill_luminance(t.fill(Elevation::Card)),
                fill_luminance(t.fill(Elevation::Raised)),
            ];
            assert!(steps.windows(2).all(|w| w[0] < w[1]), "{id}: {steps:?}");
            // Never pure black, not even behind the canvas.
            assert!(steps[0] > 0.0, "{id}");
        }
        for level in [Elevation::Well, Elevation::Card, Elevation::Raised] {
            assert_eq!(DARK.cast(level), Shadow::default());
        }
        assert!(DARK.cast(Elevation::Overlay).color.a > 0.0);
    }

    #[test]
    fn space_and_controls_sit_on_the_4px_grid() {
        for step in [
            space::XS,
            space::SM,
            space::MD,
            space::LG,
            space::XL,
            space::XXL,
            space::HUGE,
            dim::TOPBAR_HEIGHT,
            dim::RAIL_WIDTH,
            dim::RAIL_BUTTON,
            dim::STATUS_HEIGHT,
            dim::TAB_HEIGHT,
            dim::CONTROL_HEIGHT,
            dim::COMMAND_ROW,
            dim::PALETTE_FIELD,
        ] {
            assert_eq!(step % 4.0, 0.0, "{step}");
        }
    }

    #[test]
    fn micro_interactions_stay_between_120_and_200_ms() {
        for time in [motion::HOVER, motion::GLIDE, motion::REVEAL] {
            assert!((120..=200).contains(&time.as_millis()), "{time:?}");
        }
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

    /// Text sizes written as literals (`.size(12)`) must be steps of
    /// `type_scale`, so screens don't drift back to near-identical sizes.
    #[test]
    fn text_sizes_stay_on_the_scale() {
        fn visit(dir: &std::path::Path, bad: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).expect("read src dir") {
                let path = entry.expect("dir entry").path();
                if path.is_dir() {
                    visit(&path, bad);
                    continue;
                }
                if path.extension().and_then(|e| e.to_str()) != Some("rs") {
                    continue;
                }
                let source = std::fs::read_to_string(&path).expect("read source");
                for (line_no, line) in source.lines().enumerate() {
                    let mut rest = line;
                    while let Some(at) = rest.find(".size(") {
                        rest = &rest[at + ".size(".len()..];
                        let arg: String = rest
                            .chars()
                            .take_while(|c| c.is_ascii_digit() || *c == '.')
                            .collect();
                        if arg.is_empty() || !rest[arg.len()..].starts_with(')') {
                            continue;
                        }
                        let value: f32 = arg.parse().expect("numeric size");
                        if !super::type_scale::ALL.contains(&value) {
                            bad.push(format!("{}:{} .size({arg})", path.display(), line_no + 1));
                        }
                    }
                }
            }
        }
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut bad = Vec::new();
        visit(&src, &mut bad);
        assert!(
            bad.is_empty(),
            "sizes off the type scale:\n{}",
            bad.join("\n")
        );
    }
}
