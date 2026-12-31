//! Native plugin companions: loading their assets off the UI thread, following the agents and
//! drawing the docked or floating card. No WebView is involved.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use iced::advanced::image::{self as renderer_image, FilterMethod, Renderer as _};
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer;
use iced::advanced::widget::{Tree, Widget};
use iced::advanced::{Clipboard, Shell};
use iced::widget::{
    button, column, container, image as picture, mouse_area, opaque, row, text, Space,
};
use iced::{
    event, mouse, window, Alignment, Background, Border, Element, Length, Padding, Point, Radians,
    Rectangle, Renderer, Size, Theme,
};
use orbit_core::{SessionId, WaitReason as AgentWait};
use orbit_plugins::companion::{
    load_companion, CompanionAsset, CompanionEvent, FrameRect, ImageFormat, SpriteAtlas, WaitReason,
};
use orbit_plugins::manifest::Companion as Declared;
use orbit_plugins::{
    Capability, CompanionReducer, CompanionSnapshot, CompanionState, GrantStore, Plugin,
};

use crate::agent_look::AgentLook;
use crate::theme::{self, Elevation, ThemeTokens};

pub const CARD_WIDTH: f32 = 208.0;
pub const CARD_HEIGHT: f32 = 270.0;
/// Space between a docked card and the window edges.
const DOCK_MARGIN: f32 = 16.0;
const ART_SIZE: f32 = 128.0;
/// Pixels per side of a drawn SVG: twice the size it is shown at.
const SVG_RASTER: u32 = 240;
/// Pointer travel before a press becomes a drag.
const DRAG_SLOP: f32 = 4.0;
/// Largest side of a sprite sheet, so a small file cannot expand without bound.
const MAX_SHEET_SIDE: u32 = 4096;
/// Memory for the cropped frames of one companion.
const MAX_FRAME_BYTES: u64 = 64 * 1024 * 1024;
/// Largest side of a frame kept in memory: twice the size it is drawn at. Each frame of an
/// animation is sent to the GPU again, so a bigger one only costs power.
const MAX_FRAME_SIDE: u32 = 256;
/// How many companions are loaded, over all plugins.
const MAX_COMPANIONS: usize = 32;

const STATES: [CompanionState; 6] = [
    CompanionState::Idle,
    CompanionState::Thinking,
    CompanionState::Working,
    CompanionState::Finished,
    CompanionState::Error,
    CompanionState::NeedsApproval,
];

// ---- Loading (worker thread) ----

/// A companion an approved plugin declares.
#[derive(Debug, Clone)]
pub struct Source {
    /// Plugin id, content hash and companion id: changes when the assets must be read again.
    pub key: (String, String, String),
    pub name: String,
    root: std::path::PathBuf,
    declared: Declared,
}

/// The `sprite` and `svg` companions of the plugins the user approved for `ui:companion`.
pub fn sources(plugins: &BTreeMap<String, Plugin>, grants: &GrantStore) -> Vec<Source> {
    let mut out = Vec::new();
    for plugin in plugins.values() {
        if !grants.allows(plugin, Capability::UiCompanion) {
            continue;
        }
        let companions: Vec<&Declared> = plugin
            .manifest
            .contributes
            .companions
            .iter()
            .filter(|c| matches!(c.renderer.as_str(), "sprite" | "svg"))
            .collect();
        for declared in &companions {
            let name = if companions.len() > 1 {
                format!("{} {}", plugin.manifest.name, declared.id)
            } else {
                plugin.manifest.name.clone()
            };
            out.push(Source {
                key: (
                    plugin.manifest.id.clone(),
                    plugin.sha256.clone(),
                    declared.id.clone(),
                ),
                name,
                root: plugin.dir.clone(),
                declared: (*declared).clone(),
            });
        }
    }
    out
}

/// Cropped frames by `(x, y, width, height)`.
type Frames = HashMap<(u32, u32, u32, u32), renderer_image::Handle>;

enum Art {
    Sprite {
        atlas: SpriteAtlas,
        frames: Frames,
    },
    /// One picture per state.
    Svg(Vec<(CompanionState, renderer_image::Handle)>),
}

/// A companion ready to draw.
pub struct Loaded {
    pub key: (String, String, String),
    pub name: String,
    art: Art,
}

/// The key already covers the content, through its hash.
impl PartialEq for Loaded {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl Eq for Loaded {}

impl std::fmt::Debug for Loaded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Loaded").field("key", &self.key).finish()
    }
}

/// Reads and decodes every source. One that fails is reported and left out.
pub fn load(sources: Vec<Source>) -> Vec<Arc<Loaded>> {
    sources
        .into_iter()
        .take(MAX_COMPANIONS)
        .filter_map(|source| match load_art(&source.root, &source.declared) {
            Ok(art) => Some(Arc::new(Loaded {
                key: source.key,
                name: source.name,
                art,
            })),
            Err(err) => {
                eprintln!("orbit: companion {}: {err}", source.key.0);
                None
            }
        })
        .collect()
}

fn load_art(root: &Path, declared: &Declared) -> Result<Art, String> {
    match load_companion(root, declared).map_err(|e| e.to_string())? {
        CompanionAsset::Sprite(atlas) => {
            let frames = crop_frames(&atlas)?;
            Ok(Art::Sprite { atlas, frames })
        }
        CompanionAsset::Svg(set) => {
            let mut cache: HashMap<&str, renderer_image::Handle> = HashMap::new();
            STATES
                .iter()
                .map(|&state| {
                    let document = set.document(state);
                    let handle = match cache.get(document) {
                        Some(handle) => handle.clone(),
                        None => {
                            // Drawn here, once per distinct SVG: an SVG widget would parse and
                            // draw it on the UI thread.
                            let pixels = crate::mermaid::raster_square(document, SVG_RASTER)?;
                            let handle =
                                renderer_image::Handle::from_rgba(SVG_RASTER, SVG_RASTER, pixels);
                            cache.insert(document, handle.clone());
                            handle
                        }
                    };
                    Ok((state, handle))
                })
                .collect::<Result<_, String>>()
                .map(Art::Svg)
        }
    }
}

/// Whether `rect` is a real area inside a `width` x `height` sheet.
fn fits(rect: FrameRect, width: u32, height: u32) -> bool {
    rect.w > 0
        && rect.h > 0
        && rect.x.checked_add(rect.w).is_some_and(|end| end <= width)
        && rect.y.checked_add(rect.h).is_some_and(|end| end <= height)
}

fn crop_frames(atlas: &SpriteAtlas) -> Result<Frames, String> {
    let format = match atlas.format {
        ImageFormat::Png => image::ImageFormat::Png,
        ImageFormat::WebP => image::ImageFormat::WebP,
    };
    let (width, height) =
        image::io::Reader::with_format(std::io::Cursor::new(&atlas.image), format)
            .into_dimensions()
            .map_err(|e| e.to_string())?;
    if width > MAX_SHEET_SIDE || height > MAX_SHEET_SIDE {
        return Err(format!("sprite sheet {width}x{height} is too large"));
    }
    // Every rectangle is checked before the pixels are decoded.
    let mut bytes = 0u64;
    let mut rects = std::collections::HashSet::new();
    for rect in atlas.rects() {
        if !fits(rect, width, height) {
            return Err(format!(
                "frame {}x{} at {},{} is outside the {width}x{height} sheet",
                rect.w, rect.h, rect.x, rect.y
            ));
        }
        if rects.insert((rect.x, rect.y, rect.w, rect.h)) {
            bytes += u64::from(rect.w) * u64::from(rect.h) * 4;
        }
    }
    if bytes > MAX_FRAME_BYTES {
        return Err("sprite frames need too much memory".to_string());
    }
    let sheet = image::load_from_memory_with_format(&atlas.image, format)
        .map_err(|e| e.to_string())?
        .into_rgba8();
    Ok(rects
        .into_iter()
        .map(|(x, y, w, h)| {
            let mut pixels = image::imageops::crop_imm(&sheet, x, y, w, h).to_image();
            let side = w.max(h);
            if side > MAX_FRAME_SIDE {
                let fit = |v: u32| (v * MAX_FRAME_SIDE / side).max(1);
                let filter = image::imageops::FilterType::Triangle;
                pixels = image::imageops::resize(&pixels, fit(w), fit(h), filter);
            }
            let (width, height) = pixels.dimensions();
            let handle = renderer_image::Handle::from_rgba(width, height, pixels.into_raw());
            ((x, y, w, h), handle)
        })
        .collect())
}

/// Milliseconds until the picture changes; `None` means no redraw is ever asked for.
fn next_tick(
    art: &Art,
    state: CompanionState,
    elapsed: Duration,
    reduced_motion: bool,
    software_renderer: bool,
) -> Option<u64> {
    match art {
        Art::Sprite { atlas, .. } => {
            atlas
                .select_frame(
                    state,
                    elapsed.as_millis() as u64,
                    true,
                    reduced_motion,
                    software_renderer,
                )
                .next_tick_ms
        }
        Art::Svg(_) => None,
    }
}

// ---- Following the agents ----

fn wait_reason(reason: AgentWait) -> WaitReason {
    match reason {
        AgentWait::Permission => WaitReason::Permission,
        AgentWait::Question => WaitReason::Question,
        AgentWait::Plan => WaitReason::PlanApproval,
        AgentWait::Quiet => WaitReason::Input,
        AgentWait::Finished => WaitReason::Other,
    }
}

/// The event a session's new look stands for.
fn look_event(look: AgentLook, reason: AgentWait) -> CompanionEvent {
    match look {
        AgentLook::NeedsYou => CompanionEvent::ScreenWaiting(wait_reason(reason)),
        AgentLook::Finished { seen: false } => CompanionEvent::ScreenFinished,
        AgentLook::Running => CompanionEvent::ScreenWorking,
        AgentLook::Finished { seen: true } | AgentLook::Idle | AgentLook::Exited => {
            CompanionEvent::ScreenIdle
        }
    }
}

// ---- State ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Docked,
    Floating,
}

#[derive(Debug, Clone, Copy)]
pub enum Msg {
    Pressed,
    Moved(Point),
    Released,
    CancelDrag,
    ToggleMode,
    Cycle,
    ToggleHidden,
}

#[derive(Debug, Clone, Copy)]
struct Drag {
    /// Pointer and card position when the pointer was first seen moving.
    start: Option<(Point, Point)>,
    moved: bool,
}

/// What the app must do after a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Focus(SessionId),
}

#[derive(Default)]
pub struct Panel {
    companions: Vec<Arc<Loaded>>,
    selected: usize,
    pub mode: Mode,
    pub hidden: bool,
    /// Top-left corner of the floating card; clamped when used.
    position: Option<Point>,
    drag: Option<Drag>,
    reducer: CompanionReducer,
    looks: HashMap<SessionId, (AgentLook, AgentWait)>,
    focused: Option<SessionId>,
    shown: Option<(CompanionState, Instant)>,
}

impl Panel {
    pub fn set_companions(&mut self, companions: Vec<Arc<Loaded>>) {
        let current = self.current().map(|c| c.key.clone());
        self.selected = current
            .and_then(|key| {
                companions
                    .iter()
                    .position(|c| c.key.0 == key.0 && c.key.2 == key.2)
            })
            .unwrap_or(0);
        self.companions = companions;
        self.drag = None;
    }

    /// Forgets the companions and the agents, as in Safe Mode. The agents are followed from
    /// their looks again when companions come back.
    pub fn clear(&mut self) {
        self.set_companions(Vec::new());
        self.reducer = CompanionReducer::default();
        self.looks.clear();
        self.focused = None;
        self.shown = None;
    }

    pub fn len(&self) -> usize {
        self.companions.len()
    }

    fn current(&self) -> Option<&Loaded> {
        self.companions.get(self.selected).map(Arc::as_ref)
    }

    /// A hook of `session` ran.
    pub fn hook(&mut self, session: SessionId, event: CompanionEvent) {
        self.reducer.apply(&session.to_string(), event);
        self.note_state();
    }

    /// Takes the looks of the agent sessions that exist now and the session the user is looking
    /// at. Only changes reach the reducer.
    pub fn observe(
        &mut self,
        looks: impl Iterator<Item = (SessionId, AgentLook, AgentWait)>,
        focused: Option<SessionId>,
    ) {
        let mut seen = HashMap::new();
        for (session, look, reason) in looks {
            let state = (look, reason);
            let before = self.looks.get(&session);
            if before != Some(&state) {
                let id = session.to_string();
                // An agent only goes from waiting to quiet when the user looked or typed.
                let waited = before.is_some_and(|(look, _)| {
                    matches!(look, AgentLook::NeedsYou | AgentLook::Finished { .. })
                });
                if look == (AgentLook::Finished { seen: true })
                    || (look == AgentLook::Idle && waited)
                {
                    self.reducer.apply(&id, CompanionEvent::Acknowledge);
                }
                self.reducer.apply(&id, look_event(look, reason));
            }
            seen.insert(session, state);
        }
        // Also drops a session whose hook came just before it closed.
        self.reducer
            .retain(|id| id.parse().is_ok_and(|id: SessionId| seen.contains_key(&id)));
        self.looks = seen;
        if self.focused != focused {
            self.focused = focused;
            if let Some(session) = focused {
                self.reducer
                    .apply(&session.to_string(), CompanionEvent::Acknowledge);
            }
        }
        self.note_state();
    }

    pub fn snapshot(&self) -> CompanionSnapshot {
        self.reducer.snapshot()
    }

    /// Restarts the animation clock when the state changes.
    fn note_state(&mut self) {
        let state = self.reducer.snapshot().state;
        if self.shown.is_none_or(|(shown, _)| shown != state) {
            self.shown = Some((state, Instant::now()));
        }
    }

    fn click(&mut self) -> Option<Action> {
        let snapshot = self.snapshot();
        if snapshot.state == CompanionState::Idle {
            return None;
        }
        let id = snapshot.session?;
        let session = id.parse::<SessionId>().ok()?;
        self.reducer.apply(&id, CompanionEvent::Acknowledge);
        self.note_state();
        Some(Action::Focus(session))
    }

    pub fn update(&mut self, message: Msg, area: Rectangle) -> Option<Action> {
        match message {
            Msg::Pressed => {
                self.drag = Some(Drag {
                    start: None,
                    moved: false,
                });
            }
            Msg::Moved(pointer) => {
                let origin = self.origin(area);
                let drag = self.drag.as_mut()?;
                let (from, card) = *drag.start.get_or_insert((pointer, origin));
                let delta = pointer - from;
                drag.moved |= delta.x.abs() > DRAG_SLOP || delta.y.abs() > DRAG_SLOP;
                if drag.moved && self.mode == Mode::Floating {
                    self.position = Some(clamp(card + delta, area));
                }
            }
            Msg::Released => {
                if self.drag.take().is_some_and(|d| !d.moved) {
                    return self.click();
                }
            }
            Msg::CancelDrag => {
                self.drag = None;
            }
            Msg::ToggleMode => {
                self.drag = None;
                self.mode = match self.mode {
                    Mode::Docked => Mode::Floating,
                    Mode::Floating => Mode::Docked,
                };
            }
            Msg::Cycle => {
                if !self.companions.is_empty() {
                    self.selected = (self.selected + 1) % self.companions.len();
                }
            }
            Msg::ToggleHidden => {
                self.drag = None;
                self.hidden = !self.hidden;
            }
        }
        None
    }

    /// Where the card is drawn, given the part of the window it may cover.
    fn origin(&self, area: Rectangle) -> Point {
        let docked = clamp(
            Point::new(
                area.x + area.width - CARD_WIDTH - DOCK_MARGIN,
                area.y + area.height - CARD_HEIGHT - DOCK_MARGIN,
            ),
            area,
        );
        match self.mode {
            Mode::Docked => docked,
            Mode::Floating => clamp(self.position.unwrap_or(docked), area),
        }
    }

    /// The layer with the card. Only the card takes the pointer. `None` when there is nothing to
    /// draw, so nothing asks for frames.
    pub fn view(
        &self,
        tokens: ThemeTokens,
        area: Rectangle,
        reduced_motion: bool,
    ) -> Option<Element<'_, Msg>> {
        let companion = self.current().filter(|_| !self.hidden)?;
        let origin = self.origin(area);
        let layer = container(opaque(self.card(companion, tokens, reduced_motion)))
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(Padding {
                top: origin.y,
                left: origin.x,
                right: 0.0,
                bottom: 0.0,
            });
        let mut area = mouse_area(layer);
        if self.drag.is_some() {
            area = area
                .on_move(Msg::Moved)
                .on_release(Msg::Released)
                .on_exit(Msg::CancelDrag);
            if self.mode == Mode::Floating {
                area = area.interaction(mouse::Interaction::Grabbing);
            }
        }
        Some(area.into())
    }

    fn card<'a>(
        &'a self,
        companion: &'a Loaded,
        tokens: ThemeTokens,
        reduced_motion: bool,
    ) -> Element<'a, Msg> {
        let snapshot = self.snapshot();
        let copy = copy(snapshot.state, snapshot.reason);
        let ring = match snapshot.state {
            CompanionState::Idle => tokens.text_muted,
            CompanionState::Thinking | CompanionState::Working => tokens.accent,
            CompanionState::NeedsApproval => tokens.warning,
            CompanionState::Finished => tokens.success,
            CompanionState::Error => tokens.danger,
        };
        let line = |content: &'static str, size: f32, font, color| {
            text(content).size(size).font(font).color(color)
        };
        let bubble = container(
            column![
                line(
                    copy.headline,
                    12.0,
                    tokens.font_semibold(),
                    tokens.text_primary
                ),
                line(copy.detail, 11.0, tokens.font_regular(), tokens.text_muted),
            ]
            .spacing(2)
            .align_x(Alignment::Center),
        )
        .center_x(Length::Fill)
        .center_y(Length::Fixed(52.0))
        .padding([0, 8])
        .style(move |_: &Theme| theme::surface(&tokens, Elevation::Well, tokens.radius_lg()));

        let since = self.shown.map_or_else(Instant::now, |(_, at)| at);
        let art: Element<'a, Msg> = match &companion.art {
            Art::Sprite { .. } => Element::new(Sprite {
                art: &companion.art,
                state: snapshot.state,
                since,
                reduced_motion,
            }),
            Art::Svg(documents) => documents
                .iter()
                .find(|(state, _)| *state == snapshot.state)
                .map_or_else(
                    || Space::new(ART_SIZE - 8.0, ART_SIZE - 8.0).into(),
                    |(_, handle)| {
                        picture(handle.clone())
                            .width(Length::Fixed(ART_SIZE - 8.0))
                            .height(Length::Fixed(ART_SIZE - 8.0))
                            .into()
                    },
                ),
        };
        let avatar = container(art)
            .center_x(Length::Fixed(ART_SIZE + 4.0))
            .center_y(Length::Fixed(ART_SIZE + 4.0))
            .style(move |_: &Theme| container::Style {
                background: Some(Background::Color(iced::Color { a: 0.10, ..ring })),
                border: Border {
                    color: ring,
                    width: 2.0,
                    radius: ((ART_SIZE + 4.0) / 2.0).into(),
                },
                ..Default::default()
            });

        let dot = container(Space::new(7.0, 7.0)).style(move |_: &Theme| container::Style {
            background: Some(Background::Color(ring)),
            border: Border {
                radius: 3.5.into(),
                ..Border::default()
            },
            ..Default::default()
        });
        let caption = row![
            dot,
            container(
                text(format!("{} · {}", short(&companion.name), copy.label))
                    .size(11)
                    .font(tokens.font_semibold())
                    .color(tokens.text_primary)
                    .wrapping(text::Wrapping::None)
            )
            .clip(true),
        ]
        .spacing(7)
        .align_y(Alignment::Center);

        let control = |label: &'static str, message: Msg| {
            button(text(label).size(11).font(tokens.font_regular()))
                .padding([3, 8])
                .style(theme::icon_ghost_button)
                .on_press(message)
        };
        let mut controls = row![control(
            match self.mode {
                Mode::Docked => "Float",
                Mode::Floating => "Dock",
            },
            Msg::ToggleMode
        )]
        .spacing(4);
        if self.companions.len() > 1 {
            controls = controls.push(control("Next", Msg::Cycle));
        }
        controls = controls.push(control("Hide", Msg::ToggleHidden));

        let body = mouse_area(
            column![bubble, avatar, caption]
                .spacing(8)
                .width(Length::Fill)
                .align_x(Alignment::Center),
        )
        .on_press(Msg::Pressed)
        .interaction(mouse::Interaction::Pointer);

        container(
            column![body, controls]
                .spacing(6)
                .align_x(Alignment::Center),
        )
        .width(Length::Fixed(CARD_WIDTH))
        .height(Length::Fixed(CARD_HEIGHT))
        .padding(10)
        .style(move |_: &Theme| theme::surface(&tokens, Elevation::Overlay, tokens.radius_lg()))
        .into()
    }
}

/// Keeps the whole card inside `area`, or its top-left corner when it does not fit.
fn clamp(position: Point, area: Rectangle) -> Point {
    Point::new(
        position.x.min(area.x + area.width - CARD_WIDTH).max(area.x),
        position
            .y
            .min(area.y + area.height - CARD_HEIGHT)
            .max(area.y),
    )
}

/// Plugin names are untrusted: no invisible characters, and short enough for the caption.
fn short(name: &str) -> String {
    let clean = crate::plugin_host::one_line(name, 16);
    if clean.is_empty() {
        return "Companion".to_string();
    }
    clean
}

struct StateCopy {
    headline: &'static str,
    detail: &'static str,
    label: &'static str,
}

fn copy(state: CompanionState, reason: Option<WaitReason>) -> StateCopy {
    let (headline, detail, label) = match state {
        CompanionState::Idle => ("All quiet", "No agent needs you.", "Idle"),
        CompanionState::Thinking => ("Thinking…", "An agent has your request.", "Thinking"),
        CompanionState::Working => ("Working…", "An agent is running.", "Working"),
        CompanionState::NeedsApproval => (
            match reason {
                Some(WaitReason::Permission) => "Needs your approval",
                Some(WaitReason::Question) => "Has a question",
                Some(WaitReason::PlanApproval) => "Plan ready to review",
                _ => "Waiting for you",
            },
            "Click to open the session.",
            "Needs you",
        ),
        CompanionState::Finished => ("Done!", "Click to see the result.", "Finished"),
        CompanionState::Error => ("Something failed", "Click to open the session.", "Error"),
    };
    StateCopy {
        headline,
        detail,
        label,
    }
}

/// A sprite that asks for its own next frame, so no app message is sent while it moves.
struct Sprite<'a> {
    art: &'a Art,
    state: CompanionState,
    since: Instant,
    reduced_motion: bool,
}

fn is_software(renderer: &Renderer) -> bool {
    matches!(renderer, Renderer::Secondary(_))
}

impl<Message> Widget<Message, Theme, Renderer> for Sprite<'_> {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(ART_SIZE), Length::Fixed(ART_SIZE))
    }

    fn layout(&self, _: &mut Tree, _: &Renderer, _: &layout::Limits) -> layout::Node {
        layout::Node::new(Size::new(ART_SIZE, ART_SIZE))
    }

    fn draw(
        &self,
        _: &Tree,
        renderer: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
        let Art::Sprite { atlas, frames } = self.art else {
            return;
        };
        let rect = atlas
            .select_frame(
                self.state,
                self.since.elapsed().as_millis() as u64,
                true,
                self.reduced_motion,
                is_software(renderer),
            )
            .frame;
        let Some(handle) = frames.get(&(rect.x, rect.y, rect.w, rect.h)) else {
            return;
        };
        let bounds = layout.bounds();
        let scale = (bounds.width / rect.w as f32).min(bounds.height / rect.h as f32);
        let size = Size::new(rect.w as f32 * scale, rect.h as f32 * scale);
        let target = Rectangle::new(
            Point::new(
                bounds.center_x() - size.width / 2.0,
                bounds.center_y() - size.height / 2.0,
            ),
            size,
        );
        renderer.draw_image(
            renderer_image::Image {
                handle: handle.clone(),
                filter_method: FilterMethod::Linear,
                rotation: Radians(0.0),
                opacity: 1.0,
                snap: true,
            },
            target,
        );
    }

    fn on_event(
        &mut self,
        _: &mut Tree,
        event: iced::Event,
        _: Layout<'_>,
        _: mouse::Cursor,
        renderer: &Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _: &Rectangle,
    ) -> event::Status {
        if let iced::Event::Window(window::Event::RedrawRequested(now)) = event {
            let elapsed = now.saturating_duration_since(self.since);
            if let Some(ms) = next_tick(
                self.art,
                self.state,
                elapsed,
                self.reduced_motion,
                is_software(renderer),
            ) {
                shell.request_redraw(window::RedrawRequest::At(now + Duration::from_millis(ms)));
            }
        }
        event::Status::Ignored
    }
}

#[cfg(test)]
mod tests;
