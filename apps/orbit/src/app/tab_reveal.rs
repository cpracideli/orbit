//! Fileira de abas quando elas não cabem: a rolagem acompanha a aba ativa.
//!
//! Vale para a barra superior e para a barra vertical. A posição sai do próprio layout (uma
//! operação que mede a fileira e a aba ativa), então só rola o que falta para a aba aparecer
//! inteira: clicar numa aba já visível não mexe na fileira.

use super::*;
use crate::reveal::{self, Align};

const STRIP_ID: &str = "tab-strip";
const ACTIVE_TAB_ID: &str = "tab-strip-active";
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
            reveal::reveal(
                strip_id(),
                container::Id::new(ACTIVE_TAB_ID),
                Align::Nearest,
            )
        } else {
            Task::none()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
