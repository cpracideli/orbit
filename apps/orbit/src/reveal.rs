//! Rola uma lista só o que falta para um item aparecer.
//!
//! A posição sai do próprio layout: uma operação mede a rolagem e o item (um `container` com id)
//! e encadeia o `scroll_to` exato. Usado pela fileira de abas e pelas Configurações.

use iced::advanced::widget::operation::scrollable::{scroll_to, AbsoluteOffset};
use iced::advanced::widget::operation::{Outcome, Scrollable};
use iced::advanced::widget::{operate, Id, Operation};
use iced::widget::{container, scrollable};
use iced::{Rectangle, Task, Vector};

/// Pedaço do vizinho que fica à mostra: diz que há mais itens daquele lado.
const PEEK: f32 = 24.0;
/// Folga acima do item levado ao topo.
const TOP_GAP: f32 = 12.0;

/// Onde o item fica depois de rolar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    /// O menor movimento que o mostra inteiro; já visível, nada anda.
    Nearest,
    /// No começo da área visível. Sem o item na tela, volta ao começo da lista.
    Start,
}

/// Rola `list` até `item` aparecer.
pub fn reveal<M: Send + 'static>(
    list: scrollable::Id,
    item: container::Id,
    align: Align,
) -> Task<M> {
    operate(Reveal {
        list: list.into(),
        item: item.into(),
        align,
        view: None,
        found: None,
    })
}

/// Novo deslocamento num eixo para o trecho `start..start + len` caber em `view`, ou `None`
/// quando não precisa andar.
fn offset_to_show(
    align: Align,
    start: f32,
    len: f32,
    view: f32,
    content: f32,
    current: f32,
) -> Option<f32> {
    let max = (content - view).max(0.0);
    let target = match align {
        Align::Start => start - TOP_GAP,
        Align::Nearest if start < current => start - PEEK,
        // Um item maior que a área mostra o começo dele.
        Align::Nearest if start + len > current + view => (start + len + PEEK - view).min(start),
        Align::Nearest => return None,
    };
    let target = target.clamp(0.0, max);
    ((target - current).abs() > 0.5).then_some(target)
}

struct Reveal {
    list: Id,
    item: Id,
    align: Align,
    /// Área visível, conteúdo e rolagem atual da lista.
    view: Option<(Rectangle, Rectangle, Vector)>,
    found: Option<Rectangle>,
}

impl Reveal {
    fn offset(&self) -> Option<AbsoluteOffset> {
        let (view, content, current) = self.view?;
        let Some(item) = self.found else {
            return (self.align == Align::Start).then(AbsoluteOffset::default);
        };
        let axis = |start, len, view, content, current| {
            offset_to_show(self.align, start, len, view, content, current)
        };
        let x = axis(
            item.x - content.x,
            item.width,
            view.width,
            content.width,
            current.x,
        );
        let y = axis(
            item.y - content.y,
            item.height,
            view.height,
            content.height,
            current.y,
        );
        (x.is_some() || y.is_some()).then(|| AbsoluteOffset {
            x: x.unwrap_or(current.x),
            y: y.unwrap_or(current.y),
        })
    }
}

impl<T: Send + 'static> Operation<T> for Reveal {
    fn container(
        &mut self,
        id: Option<&Id>,
        bounds: Rectangle,
        operate_on_children: &mut dyn FnMut(&mut dyn Operation<T>),
    ) {
        if self.found.is_none() && id == Some(&self.item) {
            self.found = Some(bounds);
        } else {
            operate_on_children(self);
        }
    }

    fn scrollable(
        &mut self,
        _state: &mut dyn Scrollable,
        id: Option<&Id>,
        bounds: Rectangle,
        content_bounds: Rectangle,
        translation: Vector,
    ) {
        if id == Some(&self.list) {
            self.view = Some((bounds, content_bounds, translation));
        }
    }

    fn finish(&self) -> Outcome<T> {
        match self.offset() {
            Some(offset) => Outcome::Chain(Box::new(scroll_to(self.list.clone(), offset))),
            None => Outcome::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_visible_target_does_not_scroll() {
        assert_eq!(
            offset_to_show(Align::Nearest, 100.0, 80.0, 400.0, 2000.0, 50.0),
            None
        );
        assert_eq!(
            offset_to_show(Align::Nearest, 0.0, 80.0, 400.0, 300.0, 0.0),
            None
        );
    }

    #[test]
    fn a_hidden_target_is_brought_whole_into_view_with_a_peek_of_its_neighbour() {
        // À direita: o fim da aba e mais um pedaço da próxima.
        assert_eq!(
            offset_to_show(Align::Nearest, 1000.0, 80.0, 400.0, 2000.0, 0.0),
            Some(1000.0 + 80.0 + PEEK - 400.0)
        );
        // À esquerda: um pedaço da anterior.
        assert_eq!(
            offset_to_show(Align::Nearest, 200.0, 80.0, 400.0, 2000.0, 900.0),
            Some(200.0 - PEEK)
        );
        // Nas pontas não passa do conteúdo.
        assert_eq!(
            offset_to_show(Align::Nearest, 1920.0, 80.0, 400.0, 2000.0, 0.0),
            Some(1600.0)
        );
        assert_eq!(
            offset_to_show(Align::Nearest, 0.0, 80.0, 400.0, 2000.0, 900.0),
            Some(0.0)
        );
        // Maior que a fileira: mostra o começo.
        assert_eq!(
            offset_to_show(Align::Nearest, 500.0, 300.0, 96.0, 2000.0, 0.0),
            Some(500.0)
        );
    }

    #[test]
    fn start_puts_the_target_near_the_top() {
        let at = |start, current| offset_to_show(Align::Start, start, 60.0, 400.0, 2000.0, current);
        assert_eq!(at(1000.0, 0.0), Some(1000.0 - TOP_GAP));
        // Mesmo visível, vai para o topo; no fim da lista vai até onde dá.
        assert_eq!(at(1000.0, 900.0), Some(1000.0 - TOP_GAP));
        assert_eq!(at(1950.0, 0.0), Some(1600.0));
        assert_eq!(at(5.0, 0.0), None);
    }
}
