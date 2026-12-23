//! Fileira de abas quando elas não cabem: a rolagem acompanha a aba ativa.
//!
//! Vale para a barra superior e para a barra vertical. A posição sai do próprio layout (uma
//! operação que mede a fileira e a aba ativa), então só rola o que falta para a aba aparecer
//! inteira: clicar numa aba já visível não mexe na fileira.

use super::*;
use iced::advanced::widget::operation::scrollable::{scroll_to, AbsoluteOffset};
use iced::advanced::widget::operation::Outcome;
use iced::advanced::widget::{operate, Id, Operation};
use iced::{Rectangle, Vector};

const STRIP_ID: &str = "tab-strip";
const ACTIVE_TAB_ID: &str = "tab-strip-active";
/// Pedaço da vizinha que fica à mostra: diz que há mais abas daquele lado.
const PEEK: f32 = 24.0;
/// Menor largura da fileira, para a aba ativa caber mesmo na menor janela.
const MIN_STRIP_WIDTH: f32 = 96.0;
/// Pedaço vazio da barra que sempre sobra para arrastar a janela.
const DRAG_GAP: f32 = 24.0;

pub(super) fn strip_id() -> scrollable::Id {
    scrollable::Id::new(STRIP_ID)
}

/// A aba na fileira; a ativa leva o id que a rolagem procura.
pub(super) fn mark_tab<'a>(tab: Element<'a, Message>, is_active: bool) -> Element<'a, Message> {
    if is_active {
        container(tab).id(container::Id::new(ACTIVE_TAB_ID)).into()
    } else {
        tab
    }
}

/// O que muda o lugar da aba ativa na fileira.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Revealed {
    tab: TabId,
    index: usize,
    count: usize,
    vertical: bool,
    window: Size,
}

/// Largura máxima da fileira na barra superior: o que sobra depois do nome do workspace, do
/// "+", da busca e dos controles da janela, que nunca saem da tela.
pub(super) fn strip_max_width(window_width: f32, workspace_chars: usize) -> f32 {
    // Nome em Inter 13 (perto de 7 px por letra, com folga), seta, espaços, separador e margens.
    let switcher = workspace_chars as f32 * 7.5 + 36.0 + 13.0;
    let new_tab = 30.0;
    let search = theme::dim::SEARCH_PILL_WIDTH + 8.0;
    let controls = theme::dim::WINDOW_BUTTON_WIDTH * 3.0;
    (window_width - theme::dim::RAIL_WIDTH - switcher - new_tab - search - controls - DRAG_GAP)
        .max(MIN_STRIP_WIDTH)
}

/// Novo deslocamento num eixo para o trecho `start..start + len` caber em `view`, ou `None`
/// quando ele já está inteiro à mostra.
fn offset_to_show(start: f32, len: f32, view: f32, content: f32, current: f32) -> Option<f32> {
    let max = (content - view).max(0.0);
    let target = if start < current {
        start - PEEK
    } else if start + len > current + view {
        // Uma aba maior que a fileira mostra o começo dela.
        (start + len + PEEK - view).min(start)
    } else {
        return None;
    };
    let target = target.clamp(0.0, max);
    ((target - current).abs() > 0.5).then_some(target)
}

impl OrbitApp {
    /// Depois de cada mensagem: se a aba ativa mudou de lugar, a fileira rola até ela.
    pub fn reveal_active_tab(&mut self) -> Task<Message> {
        let revealed = self.active_tabs().and_then(|manager| {
            let index = manager.active_index()?;
            Some(Revealed {
                tab: manager.tabs().get(index)?.id,
                index,
                count: manager.tabs().len(),
                vertical: self.config.vertical_tabs,
                window: self.window_size,
            })
        });
        if revealed == self.revealed_tab {
            return Task::none();
        }
        self.revealed_tab = revealed;
        if revealed.is_some() {
            operate(Reveal::default())
        } else {
            Task::none()
        }
    }
}

/// Mede a fileira e a aba ativa; ao terminar, encadeia a rolagem que falta.
#[derive(Default)]
struct Reveal {
    strip: Option<(Rectangle, Rectangle, Vector)>,
    tab: Option<Rectangle>,
}

impl Reveal {
    fn offset(&self) -> Option<AbsoluteOffset> {
        let (view, content, translation) = self.strip?;
        let tab = self.tab?;
        let x = offset_to_show(
            tab.x - content.x,
            tab.width,
            view.width,
            content.width,
            translation.x,
        );
        let y = offset_to_show(
            tab.y - content.y,
            tab.height,
            view.height,
            content.height,
            translation.y,
        );
        (x.is_some() || y.is_some()).then(|| AbsoluteOffset {
            x: x.unwrap_or(translation.x),
            y: y.unwrap_or(translation.y),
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
        if id == Some(&container::Id::new(ACTIVE_TAB_ID).into()) {
            self.tab = Some(bounds);
        } else {
            operate_on_children(self);
        }
    }

    fn scrollable(
        &mut self,
        _state: &mut dyn iced::advanced::widget::operation::Scrollable,
        id: Option<&Id>,
        bounds: Rectangle,
        content_bounds: Rectangle,
        translation: Vector,
    ) {
        if id == Some(&strip_id().into()) {
            self.strip = Some((bounds, content_bounds, translation));
        }
    }

    fn finish(&self) -> Outcome<T> {
        match self.offset() {
            Some(offset) => Outcome::Chain(Box::new(scroll_to(strip_id().into(), offset))),
            None => Outcome::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_visible_tab_does_not_move_the_strip() {
        assert_eq!(offset_to_show(100.0, 80.0, 400.0, 2000.0, 50.0), None);
        assert_eq!(offset_to_show(0.0, 80.0, 400.0, 300.0, 0.0), None);
    }

    #[test]
    fn a_hidden_tab_is_brought_whole_into_view_with_a_peek_of_its_neighbour() {
        // À direita: o fim da aba e mais um pedaço da próxima.
        assert_eq!(
            offset_to_show(1000.0, 80.0, 400.0, 2000.0, 0.0),
            Some(1000.0 + 80.0 + PEEK - 400.0)
        );
        // À esquerda: um pedaço da anterior.
        assert_eq!(
            offset_to_show(200.0, 80.0, 400.0, 2000.0, 900.0),
            Some(200.0 - PEEK)
        );
        // Nas pontas não passa do conteúdo.
        assert_eq!(
            offset_to_show(1920.0, 80.0, 400.0, 2000.0, 0.0),
            Some(1600.0)
        );
        assert_eq!(offset_to_show(0.0, 80.0, 400.0, 2000.0, 900.0), Some(0.0));
        // Maior que a fileira: mostra o começo.
        assert_eq!(offset_to_show(500.0, 300.0, 96.0, 2000.0, 0.0), Some(500.0));
    }

    #[test]
    fn the_strip_leaves_room_for_search_and_window_buttons() {
        let fixed = theme::dim::RAIL_WIDTH
            + theme::dim::SEARCH_PILL_WIDTH
            + theme::dim::WINDOW_BUTTON_WIDTH * 3.0;
        for (window, chars) in [(1280.0, 5), (1280.0, 24), (1920.0, 12)] {
            let strip = strip_max_width(window, chars);
            assert!(strip + fixed < window, "{window} {chars}: {strip}");
            assert!(strip > MIN_STRIP_WIDTH);
        }
        // Na menor janela a fileira ainda mostra uma aba e a soma cabe.
        let min = crate::window_chrome::MIN_WINDOW_SIZE.width;
        assert!(strip_max_width(min, 24) >= MIN_STRIP_WIDTH);
        assert!(strip_max_width(min, 24) + fixed + 24.0 * 8.0 + 79.0 <= min);
    }
}
