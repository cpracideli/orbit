//! Motion of the interface: a fill that fades in under the pointer, a selection that slides
//! between items and dialogs that settle into place.
//!
//! The two widgets keep their progress in the widget tree and ask only for the next frame while
//! something is moving, so an idle window draws nothing and no message goes through the app.
//! They never take part in the layout: what they draw sits under the content.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::Quad;
use iced::advanced::widget::{tree, Operation, Tree, Widget};
use iced::advanced::{overlay, renderer, Clipboard, Renderer as _, Shell};
use iced::event::{self, Event};
use iced::{
    mouse, window, Border, Color, Element, Length, Point, Rectangle, Renderer, Shadow, Size, Theme,
    Vector,
};

use crate::theme::{motion as time, with_alpha};

/// Settings > Appearance > Reduce motion. Global, like the interface language, because the
/// widgets are built from many screens.
static REDUCED: AtomicBool = AtomicBool::new(false);

pub fn set_reduced(reduced: bool) {
    REDUCED.store(reduced, Ordering::Relaxed);
}

pub fn reduced() -> bool {
    REDUCED.load(Ordering::Relaxed)
}

/// Fast start and soft landing: the response is visible in the first frame.
pub fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// How much of `duration` has passed since `start`, eased, from 0 to 1.
fn eased(start: Instant, now: Instant, duration: Duration) -> f32 {
    ease_out(now.saturating_duration_since(start).as_secs_f32() / duration.as_secs_f32())
}

// ---- Dialogs ----

/// A dialog over the window: the veil fades in and the dialog settles from a few pixels below.
/// The widget starts when it enters the tree, so a dialog that replaces another, in the same
/// place of the tree, does not play again.
pub fn reveal<'a, Message: 'a>(
    dialog: impl Into<Element<'a, Message>>,
    veil: Color,
) -> Element<'a, Message> {
    Element::new(Under {
        content: dialog.into(),
        paint: Paint::Reveal { veil },
        radius: 0.0,
    })
}

/// Uncovers `content` once, from the color of what is around it. For pictures that are painted
/// after the screen is already up.
pub fn unveil<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    cover: Color,
) -> Element<'a, Message> {
    Element::new(Under {
        content: content.into(),
        paint: Paint::Unveil { cover },
        radius: 0.0,
    })
}

#[derive(Debug, Default)]
struct RevealState {
    since: Option<Instant>,
    /// From 0 (just opened) to 1 (settled).
    shown: f32,
}

impl RevealState {
    /// Says whether the dialog is still coming in.
    fn step(&mut self, now: Instant, duration: Duration) -> bool {
        if self.shown >= 1.0 {
            return false;
        }
        let since = *self.since.get_or_insert(now);
        self.shown = if reduced() {
            1.0
        } else {
            eased(since, now, duration)
        };
        self.shown < 1.0
    }
}

// ---- Hover ----

/// Fades a fill in under `content` while the pointer is over it.
pub fn hover<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    fill: Color,
    radius: f32,
) -> Element<'a, Message> {
    Element::new(Under {
        content: content.into(),
        paint: Paint::Hover { fill },
        radius,
    })
}

/// Draws the selection of a list or bar under `content`, at `target` (relative to the content),
/// and slides it when the target changes.
pub fn glide<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    target: Option<Rectangle>,
    look: Marker,
) -> Element<'a, Message> {
    Element::new(Under {
        content: content.into(),
        radius: look.radius,
        paint: Paint::Glide { target, look },
    })
}

/// Look of the selection drawn by [`glide`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Marker {
    pub fill: Color,
    pub edge: Color,
    pub radius: f32,
}

enum Paint {
    Unveil {
        cover: Color,
    },
    Reveal {
        veil: Color,
    },
    Hover {
        fill: Color,
    },
    Glide {
        target: Option<Rectangle>,
        look: Marker,
    },
}

struct Under<'a, Message> {
    content: Element<'a, Message>,
    paint: Paint,
    radius: f32,
}

#[derive(Debug, Default)]
struct State {
    reveal: RevealState,
    hover: HoverState,
    glide: GlideState,
}

/// Progress of the fill: it goes back from where it is, so a quick pass doesn't flash.
#[derive(Debug, Default)]
struct HoverState {
    over: bool,
    level: f32,
    last: Option<Instant>,
}

impl HoverState {
    fn target(&self) -> f32 {
        f32::from(u8::from(self.over))
    }

    /// Moves toward the target and says whether there is more to do.
    fn step(&mut self, now: Instant) -> bool {
        let target = self.target();
        if reduced() {
            self.level = target;
        }
        if self.level == target {
            self.last = None;
            return false;
        }
        // The first frame after a pause has no previous one to measure from.
        let elapsed = self.last.map_or(Duration::from_millis(16), |l| {
            now.saturating_duration_since(l)
                .min(Duration::from_millis(50))
        });
        self.last = Some(now);
        let change = elapsed.as_secs_f32() / time::HOVER.as_secs_f32();
        self.level = if target > self.level {
            (self.level + change).min(target)
        } else {
            (self.level - change).max(target)
        };
        self.level != target
    }
}

#[derive(Debug, Default)]
struct GlideState {
    from: Option<Rectangle>,
    to: Option<Rectangle>,
    since: Option<Instant>,
}

impl GlideState {
    fn at(&self, now: Instant) -> Option<Rectangle> {
        let to = self.to?;
        match (self.from, self.since) {
            (Some(from), Some(since)) => Some(between(from, to, eased(since, now, time::GLIDE))),
            _ => Some(to),
        }
    }

    /// Follows the target and says whether the selection is still on its way.
    fn step(&mut self, target: Option<Rectangle>, now: Instant) -> bool {
        if target != self.to {
            // From where it is now, so holding an arrow key doesn't make it jump back.
            self.from = self.at(now);
            self.to = target;
            self.since = (self.from.is_some() && target.is_some() && !reduced()).then_some(now);
        }
        if self
            .since
            .is_some_and(|s| now.saturating_duration_since(s) >= time::GLIDE)
        {
            self.since = None;
        }
        self.since.is_some()
    }
}

fn between(from: Rectangle, to: Rectangle, t: f32) -> Rectangle {
    let mix = |a: f32, b: f32| a + (b - a) * t;
    Rectangle::new(
        Point::new(mix(from.x, to.x), mix(from.y, to.y)),
        Size::new(mix(from.width, to.width), mix(from.height, to.height)),
    )
}

impl<Message> Widget<Message, Theme, Renderer> for Under<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let child = self
            .content
            .as_widget()
            .layout(&mut tree.children[0], renderer, limits);
        layout::Node::with_children(child.size(), vec![child])
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let state = tree.state.downcast_ref::<State>();
        let mut shift = 0.0;
        let painted = match &self.paint {
            Paint::Unveil { .. } => None,
            Paint::Reveal { veil } => {
                let shown = state.reveal.shown;
                shift = ((1.0 - shown) * time::REVEAL_SHIFT).round();
                Some((
                    bounds,
                    with_alpha(*veil, veil.a * shown),
                    Color::TRANSPARENT,
                ))
            }
            Paint::Hover { fill } => {
                let level = ease_out(state.hover.level);
                (level > 0.0).then(|| {
                    (
                        bounds,
                        with_alpha(*fill, fill.a * level),
                        Color::TRANSPARENT,
                    )
                })
            }
            // Before the first event of a new widget the selection is already where it belongs.
            Paint::Glide { target, look } => state
                .glide
                .at(Instant::now())
                .or(*target)
                .filter(|_| target.is_some())
                .map(|spot| (spot + Vector::new(bounds.x, bounds.y), look.fill, look.edge)),
        };
        if let Some((bounds, fill, edge)) = painted {
            if bounds.width > 0.0 && bounds.height > 0.0 {
                renderer.fill_quad(
                    Quad {
                        bounds,
                        border: Border {
                            color: edge,
                            width: if edge.a > 0.0 { 1.0 } else { 0.0 },
                            radius: self.radius.into(),
                        },
                        shadow: Shadow::default(),
                    },
                    fill,
                );
            }
        }
        let Some(child) = layout.children().next() else {
            return;
        };
        let content = |renderer: &mut Renderer| {
            self.content.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                child,
                cursor,
                viewport,
            );
        };
        if shift > 0.0 {
            renderer.with_translation(Vector::new(0.0, shift), content);
        } else {
            content(renderer);
        }
        if let Paint::Unveil { cover } = &self.paint {
            let left = 1.0 - state.reveal.shown;
            if left > 0.0 {
                // A layer of its own: inside one, pictures are drawn after the fills.
                renderer.with_layer(bounds, |renderer| {
                    renderer.fill_quad(
                        Quad {
                            bounds,
                            ..Quad::default()
                        },
                        with_alpha(*cover, left),
                    );
                });
            }
        }
    }

    fn operate(
        &self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        if let Some(child) = layout.children().next() {
            self.content
                .as_widget()
                .operate(&mut tree.children[0], child, renderer, operation);
        }
    }

    fn on_event(
        &mut self,
        tree: &mut Tree,
        event: Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) -> event::Status {
        let state = tree.state.downcast_mut::<State>();
        let frame = match event {
            Event::Window(window::Event::RedrawRequested(now)) => Some(now),
            _ => None,
        };
        match &self.paint {
            Paint::Reveal { .. } | Paint::Unveil { .. } => {
                let duration = match self.paint {
                    Paint::Unveil { .. } => time::UNVEIL,
                    _ => time::REVEAL,
                };
                if let Some(now) = frame {
                    if state.reveal.step(now, duration) {
                        shell.request_redraw(window::RedrawRequest::NextFrame);
                    }
                }
            }
            Paint::Hover { .. } => {
                let over = cursor.is_over(layout.bounds()) && cursor.is_over(*viewport);
                if over != state.hover.over {
                    state.hover.over = over;
                    shell.request_redraw(window::RedrawRequest::NextFrame);
                }
                if let Some(now) = frame {
                    if state.hover.step(now) {
                        shell.request_redraw(window::RedrawRequest::NextFrame);
                    }
                }
            }
            Paint::Glide { target, .. } => {
                if let Some(now) = frame {
                    if state.glide.step(*target, now) {
                        shell.request_redraw(window::RedrawRequest::NextFrame);
                    }
                }
            }
        }
        match layout.children().next() {
            Some(child) => self.content.as_widget_mut().on_event(
                &mut tree.children[0],
                event,
                child,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            ),
            None => event::Status::Ignored,
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        layout
            .children()
            .next()
            .map_or_else(Default::default, |child| {
                self.content.as_widget().mouse_interaction(
                    &tree.children[0],
                    child,
                    cursor,
                    viewport,
                    renderer,
                )
            })
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout.children().next()?,
            renderer,
            translation,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(y: f32) -> Option<Rectangle> {
        Some(Rectangle::new(Point::new(0.0, y), Size::new(10.0, 40.0)))
    }

    #[test]
    fn a_dialog_settles_once_and_then_asks_for_no_more_frames() {
        let start = Instant::now();
        let mut reveal = RevealState::default();
        assert!(reveal.step(start, time::REVEAL));
        assert_eq!(reveal.shown, 0.0);
        assert!(reveal.step(start + time::REVEAL / 2, time::REVEAL));
        assert!(reveal.shown > 0.5, "most of the way in half the time");
        assert!(!reveal.step(start + time::REVEAL, time::REVEAL));
        assert_eq!(reveal.shown, 1.0);
        assert!(!reveal.step(start + time::REVEAL * 2, time::REVEAL));
    }

    #[test]
    fn hover_fades_in_and_turns_back_from_where_it_is() {
        let mut state = HoverState::default();
        let mut now = Instant::now();
        assert!(!state.step(now), "idle asks for no frame");
        state.over = true;
        assert!(state.step(now));
        now += Duration::from_millis(40);
        assert!(state.step(now));
        let reached = state.level;
        assert!(reached > 0.3 && reached < 0.7, "{reached}");
        state.over = false;
        now += Duration::from_millis(16);
        state.step(now);
        assert!(state.level < reached && state.level > 0.0);
        while state.step(now) {
            now += Duration::from_millis(16);
        }
        assert_eq!(state.level, 0.0);
    }

    #[test]
    fn the_selection_slides_from_where_it_is_and_stops() {
        let start = Instant::now();
        let mut state = GlideState::default();
        assert!(
            !state.step(at(0.0), start),
            "the first place needs no slide"
        );
        assert_eq!(state.at(start), at(0.0));

        assert!(state.step(at(100.0), start));
        let mid = start + time::GLIDE / 2;
        let y = state.at(mid).unwrap().y;
        assert!(y > 50.0 && y < 100.0, "{y}");
        // Another key press halfway: it goes on from there.
        assert!(state.step(at(200.0), mid));
        assert_eq!(state.at(mid).unwrap().y, y);
        let end = mid + time::GLIDE;
        assert!(!state.step(at(200.0), end));
        assert_eq!(state.at(end), at(200.0));
        assert!(!state.step(None, end));
        assert_eq!(state.at(end), None);
    }
}
