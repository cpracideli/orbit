//! Two pieces side by side while there is room for both, one above the other when there is not.
//! It decides with the width it really gets, whatever panels are open beside it.

use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree, Widget};
use iced::advanced::{overlay, renderer, Clipboard, Shell};
use iced::event::{self, Event};
use iced::{mouse, Element, Length, Point, Rectangle, Renderer, Size, Theme, Vector};

/// How the width is divided while the two are side by side.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Split {
    /// Share of the width that goes to the first piece.
    Share(f32),
    /// The second piece takes what it needs, at the right end, and both are centered in height.
    Trailing,
}

pub struct SideBySide<'a, Message> {
    pieces: [Element<'a, Message>; 2],
    split: Split,
    /// Width from which the two fit side by side.
    room: f32,
    gap: f32,
}

pub fn side_by_side<'a, Message: 'a>(
    first: impl Into<Element<'a, Message>>,
    second: impl Into<Element<'a, Message>>,
    split: Split,
    room: f32,
    gap: f32,
) -> Element<'a, Message> {
    Element::new(SideBySide {
        pieces: [first.into(), second.into()],
        split,
        room,
        gap,
    })
}

/// Widths of the two pieces for `Split::Share`.
fn shares(width: f32, first: f32, gap: f32) -> (f32, f32) {
    let free = (width - gap).max(0.0);
    let left = (free * first).round();
    (left, free - left)
}

impl<Message> Widget<Message, Theme, Renderer> for SideBySide<'_, Message> {
    fn children(&self) -> Vec<Tree> {
        self.pieces.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.pieces);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(
        &self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let width = limits.max().width;
        let [first, second] = &self.pieces;
        let [first_tree, second_tree] = &mut tree.children[..] else {
            return layout::Node::new(Size::ZERO);
        };
        let within =
            |width: f32| layout::Limits::new(Size::ZERO, Size::new(width.max(0.0), f32::INFINITY));
        if width < self.room {
            let a = first
                .as_widget()
                .layout(first_tree, renderer, &within(width));
            let b = second
                .as_widget()
                .layout(second_tree, renderer, &within(width))
                .move_to(Point::new(0.0, a.size().height + self.gap));
            let height = a.size().height + self.gap + b.size().height;
            return layout::Node::with_children(Size::new(width, height), vec![a, b]);
        }
        match self.split {
            Split::Share(share) => {
                let (left, right) = shares(width, share, self.gap);
                let mut a = first
                    .as_widget()
                    .layout(first_tree, renderer, &within(left));
                let mut b = second
                    .as_widget()
                    .layout(second_tree, renderer, &within(right));
                // The shorter one stretches, so two cards end on the same line.
                let height = a.size().height.max(b.size().height);
                let tall = |width: f32| {
                    layout::Limits::new(
                        Size::new(0.0, height),
                        Size::new(width.max(0.0), f32::INFINITY),
                    )
                };
                if a.size().height < height {
                    a = first.as_widget().layout(first_tree, renderer, &tall(left));
                } else if b.size().height < height {
                    b = second
                        .as_widget()
                        .layout(second_tree, renderer, &tall(right));
                }
                let b = b.move_to(Point::new(left + self.gap, 0.0));
                layout::Node::with_children(Size::new(width, height), vec![a, b])
            }
            Split::Trailing => {
                let b = second
                    .as_widget()
                    .layout(second_tree, renderer, &within(width));
                let left = width - b.size().width;
                let a = first
                    .as_widget()
                    .layout(first_tree, renderer, &within(left - self.gap));
                let height = a.size().height.max(b.size().height);
                let middle = |node: &layout::Node| ((height - node.size().height) * 0.5).round();
                let (a_top, b_top) = (middle(&a), middle(&b));
                layout::Node::with_children(
                    Size::new(width, height),
                    vec![
                        a.move_to(Point::new(0.0, a_top)),
                        b.move_to(Point::new(left, b_top)),
                    ],
                )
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
        operation.container(None, layout.bounds(), &mut |operation| {
            for ((piece, tree), layout) in self
                .pieces
                .iter()
                .zip(&mut tree.children)
                .zip(layout.children())
            {
                piece.as_widget().operate(tree, layout, renderer, operation);
            }
        });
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
        self.pieces
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
            .map(|((piece, tree), layout)| {
                piece.as_widget_mut().on_event(
                    tree,
                    event.clone(),
                    layout,
                    cursor,
                    renderer,
                    clipboard,
                    shell,
                    viewport,
                )
            })
            .fold(event::Status::Ignored, event::Status::merge)
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.pieces
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
            .map(|((piece, tree), layout)| {
                piece
                    .as_widget()
                    .mouse_interaction(tree, layout, cursor, viewport, renderer)
            })
            .max()
            .unwrap_or_default()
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
        for ((piece, tree), layout) in self
            .pieces
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
        {
            piece
                .as_widget()
                .draw(tree, renderer, theme, style, layout, cursor, viewport);
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        overlay::from_children(&mut self.pieces, tree, layout, renderer, translation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shares_fill_the_width_without_the_gap() {
        assert_eq!(shares(812.0, 0.5, 12.0), (400.0, 400.0));
        let (left, right) = shares(1001.0, 0.4, 12.0);
        assert_eq!(left + right + 12.0, 1001.0);
        assert_eq!(shares(5.0, 0.5, 12.0), (0.0, 0.0));
    }
}
