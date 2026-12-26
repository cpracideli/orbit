//! A janela por trás de um painel aberto (paleta, Configurações, confirmações).
//!
//! O conteúdo continua na mesma posição da árvore do iced, então a rolagem do editor, das listas
//! e da fileira de abas não se perde quando um painel abre ou fecha. Em troca, ele precisa parar
//! de ouvir o teclado: sem isto, o que se digita no painel entraria também no arquivo aberto.

use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{tree, Operation, Tree, Widget};
use iced::advanced::{overlay, renderer, Clipboard, Shell};
use iced::event::{self, Event};
use iced::{keyboard, mouse, Element, Length, Rectangle, Renderer, Size, Theme, Vector};

struct Behind<'a, Message> {
    content: Element<'a, Message>,
}

/// `content` sem as teclas apertadas.
pub fn behind<'a, Message: 'a>(content: Element<'a, Message>) -> Element<'a, Message> {
    Element::new(Behind { content })
}

fn is_typing(event: &Event) -> bool {
    matches!(event, Event::Keyboard(keyboard::Event::KeyPressed { .. }))
}

impl<Message> Widget<Message, Theme, Renderer> for Behind<'_, Message> {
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
        if is_typing(&event) {
            return event::Status::Ignored;
        }
        self.content.as_widget_mut().on_event(
            tree, event, layout, cursor, renderer, clipboard, shell, viewport,
        )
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
    use iced::keyboard::{key, Key, Location, Modifiers};
    use iced::widget::{container, horizontal_space, scrollable, stack, text};

    fn panel<'a>() -> Element<'a, ()> {
        container(horizontal_space()).into()
    }

    /// Abrir e fechar um painel mantém os mesmos widgets por trás: a rolagem mora neles.
    #[test]
    fn the_window_keeps_its_widgets_when_a_panel_opens() {
        let page = || -> Element<'_, ()> { container(scrollable(text("a"))).into() };
        let closed: Element<'_, ()> = stack![page()].into();
        let open: Element<'_, ()> = stack![behind(page()), panel(), panel()].into();
        assert_eq!(closed.as_widget().tag(), open.as_widget().tag());
        let before = closed.as_widget().children();
        let after = open.as_widget().children();
        assert_eq!(before[0].tag, after[0].tag);
        assert_eq!(before[0].children[0].tag, after[0].children[0].tag);
    }

    #[test]
    fn only_pressed_keys_stop_at_the_panel() {
        let key = Key::Character("a".into());
        assert!(is_typing(&Event::Keyboard(keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: key::Physical::Code(key::Code::KeyA),
            location: Location::Standard,
            modifiers: Modifiers::empty(),
            text: Some("a".into()),
        })));
        assert!(!is_typing(&Event::Keyboard(
            keyboard::Event::ModifiersChanged(Modifiers::SHIFT)
        )));
        assert!(!is_typing(&Event::Mouse(mouse::Event::CursorLeft)));
    }
}
