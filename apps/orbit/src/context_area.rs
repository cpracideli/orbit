//! Clique com o botao direito que diz onde foi: o `mouse_area` do iced avisa do clique, mas
//! nao da a posicao para abrir um menu ali.

use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{tree, Operation, Tree, Widget};
use iced::advanced::{overlay, renderer, Clipboard, Shell};
use iced::event::{self, Event};
use iced::{mouse, Element, Length, Point, Rectangle, Renderer, Size, Theme, Vector};

struct ContextArea<'a, Message> {
    content: Element<'a, Message>,
    on_open: Box<dyn Fn(Point) -> Message + 'a>,
}

/// `content` que publica `on_open` com a posicao na janela quando recebe o botao direito.
///
/// A mensagem sai antes das de `content`: dentro de uma lista rolada o cursor vem nas
/// coordenadas da lista, entao quem esta por fora diz onde abrir e a linha diz, em seguida, de
/// que item e o menu.
pub fn context_area<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    on_open: impl Fn(Point) -> Message + 'a,
) -> Element<'a, Message> {
    Element::new(ContextArea {
        content: content.into(),
        on_open: Box::new(on_open),
    })
}

impl<Message> Widget<Message, Theme, Renderer> for ContextArea<'_, Message> {
    fn tag(&self) -> tree::Tag {
        self.content.as_widget().tag()
    }

    fn state(&self) -> tree::State {
        self.content.as_widget().state()
    }

    fn children(&self) -> Vec<Tree> {
        self.content.as_widget().children()
    }

    fn diff(&self, tree: &mut Tree) {
        self.content.as_widget().diff(tree);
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
        self.content.as_widget().layout(tree, renderer, limits)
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
        self.content
            .as_widget()
            .draw(tree, renderer, theme, style, layout, cursor, viewport);
    }

    fn operate(
        &self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget()
            .operate(tree, layout, renderer, operation);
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
        let pressed = matches!(
            event,
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right))
        );
        let mut opened = false;
        if pressed {
            if let Some(at) = cursor.position_over(layout.bounds()) {
                shell.publish((self.on_open)(at));
                opened = true;
            }
        }
        let status = self.content.as_widget_mut().on_event(
            tree, event, layout, cursor, renderer, clipboard, shell, viewport,
        );
        if opened {
            event::Status::Captured
        } else {
            status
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
        self.content
            .as_widget()
            .mouse_interaction(tree, layout, cursor, viewport, renderer)
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content
            .as_widget_mut()
            .overlay(tree, layout, renderer, translation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::widget::{column, mouse_area, scrollable, Space};
    use iced::Font;

    #[derive(Debug, Clone, PartialEq)]
    enum Msg {
        At(Point),
        Row(usize),
    }

    #[test]
    fn says_where_in_the_window_and_then_which_row() {
        let rows = column((0..50).map(|row| {
            mouse_area(Space::new(Length::Fill, Length::Fixed(20.0)))
                .on_right_press(Msg::Row(row))
                .into()
        }));
        let mut area = context_area(
            scrollable(rows)
                .height(Length::Fixed(100.0))
                .direction(crate::theme::thin_scroll())
                .style(crate::theme::subtle_scrollbar),
            Msg::At,
        );
        let mut tree = Tree::new(&area);
        let mut renderer = Renderer::Secondary(iced_tiny_skia::Renderer::new(
            Font::DEFAULT,
            iced::Pixels(14.0),
        ));
        let size = Size::new(200.0, 100.0);
        let node =
            area.as_widget()
                .layout(&mut tree, &renderer, &layout::Limits::new(Size::ZERO, size));
        let mut messages = Vec::new();
        let mut send = |event: mouse::Event| {
            area.as_widget_mut().on_event(
                &mut tree,
                Event::Mouse(event),
                Layout::new(&node),
                mouse::Cursor::Available(Point::new(30.0, 50.0)),
                &renderer,
                &mut iced::advanced::clipboard::Null,
                &mut Shell::new(&mut messages),
                &Rectangle::with_size(size),
            )
        };
        send(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Pixels { x: 0.0, y: -200.0 },
        });
        send(mouse::Event::ButtonPressed(mouse::Button::Left));
        let status = send(mouse::Event::ButtonPressed(mouse::Button::Right));
        assert_eq!(status, event::Status::Captured);
        assert_eq!(messages, [Msg::At(Point::new(30.0, 50.0)), Msg::Row(12)]);
        let _ = &mut renderer;
    }
}
