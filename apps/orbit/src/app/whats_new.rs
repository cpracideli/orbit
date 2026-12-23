//! Novidades: uma tela curta, na primeira abertura depois de atualizar, com o que há de novo e um
//! botão para abrir cada coisa. Volta pela paleta (**Novidades do Orbit**).
//!
//! Ao lançar recursos que a pessoa não acharia sozinha: some um a [`EDITION`], acrescente os itens
//! com a edição nova e tire os antigos.

use super::*;
use iced::widget::{column, row};

/// Edição atual da lista. Vai para o `state.json` quando a pessoa fecha a tela.
pub(super) const EDITION: u32 = 2;
/// Itens de uma vez: mais do que isso ninguém lê.
const LIMIT: usize = 6;
const CARD_WIDTH: f32 = 560.0;

struct Item {
    edition: u32,
    icon: Icon,
    title: &'static str,
    text: &'static str,
    command: Command,
}

const ITEMS: &[Item] = &[
    Item {
        edition: 2,
        icon: Icon::Orbit,
        title: "Órbita",
        text: "Os agentes de todos os projetos num mapa. Responda, veja quem terminou e mande o próximo pedido sem trocar de aba.",
        command: Command::OpenAgentMap,
    },
    Item {
        edition: 2,
        icon: Icon::History,
        title: "Enquanto você estava fora",
        text: "Quem espera você, o que terminou e o gasto, quando você volta depois de 15 minutos.",
        command: Command::OpenAwaySummary,
    },
    Item {
        edition: 1,
        icon: Icon::Rows,
        title: "Fila de pedidos",
        text: "Escreva os próximos pedidos: cada agente que fica livre pega um.",
        command: Command::OpenQueue,
    },
    Item {
        edition: 1,
        icon: Icon::Bell,
        title: "Responda sem trocar de aba",
        text:
            "Os pedidos dos agentes aparecem no canto. Ctrl+Shift+J vai ao próximo que espera você.",
        command: Command::ToggleAgentInbox,
    },
    Item {
        edition: 1,
        icon: Icon::GitBranch,
        title: "Worktrees do projeto",
        text: "PR, testes e limpeza de cada worktree numa tela só.",
        command: Command::OpenWorktrees,
    },
    Item {
        edition: 1,
        icon: Icon::GitFork,
        title: "A mesma tarefa em vários agentes",
        text: "Cada um trabalha numa worktree e você fica com o melhor resultado.",
        command: Command::RaceAgents,
    },
    Item {
        edition: 1,
        icon: Icon::History,
        title: "Desfazer um pedido",
        text: "Volta os arquivos ao que eram antes do que o agente fez.",
        command: Command::UndoRequest,
    },
    Item {
        edition: 1,
        icon: Icon::GitCommit,
        title: "Comentar o diff",
        text: "Clique numa linha da área de Git, escreva e mande os comentários ao agente.",
        command: Command::OpenGitArea,
    },
];

/// O que mudou desde a edição que a pessoa viu, do mais novo ao mais antigo.
fn since(seen: u32) -> Vec<&'static Item> {
    let mut items: Vec<_> = ITEMS.iter().filter(|item| item.edition > seen).collect();
    items.sort_by_key(|item| std::cmp::Reverse(item.edition));
    items.truncate(LIMIT);
    items
}

#[derive(Debug, Default)]
pub(super) struct WhatsNew {
    pub(super) open: bool,
    /// Última edição que a pessoa viu.
    pub(super) seen: u32,
}

impl WhatsNew {
    /// Numa instalação nova não há o que comparar: quem chega começa em dia.
    pub(super) fn at_start(new_install: bool, seen: u32) -> Self {
        let seen = if new_install { EDITION } else { seen };
        Self {
            open: !since(seen).is_empty(),
            seen,
        }
    }

    /// Os itens da tela: os novos ou, reaberta pela paleta, os da última edição.
    fn items(&self) -> Vec<&'static Item> {
        let new = since(self.seen);
        if new.is_empty() {
            since(EDITION - 1)
        } else {
            new
        }
    }
}

impl OrbitApp {
    pub(super) fn open_whats_new(&mut self) {
        self.whats_new.open = true;
        self.sync_terminal_focus();
    }

    /// Fecha e lembra que esta edição foi vista.
    pub(super) fn close_whats_new(&mut self) {
        self.whats_new.open = false;
        if self.whats_new.seen != EDITION {
            self.whats_new.seen = EDITION;
            self.persist_state();
        }
        self.sync_terminal_focus();
    }

    pub(super) fn view_whats_new(&self) -> Element<'_, Message> {
        let tokens = self.active_tokens;
        let muted = |value: String| {
            text(value)
                .size(11)
                .font(tokens.font_regular())
                .color(tokens.text_muted)
        };
        let mut list = column![].spacing(12);
        for item in self.whats_new.items() {
            list = list.push(
                row![
                    icons::icon(item.icon, 16.0, tokens.accent),
                    column![
                        text(tr(item.title))
                            .size(13)
                            .font(tokens.font_medium())
                            .color(tokens.text_primary),
                        text(tr(item.text))
                            .size(12)
                            .font(tokens.font_regular())
                            .color(tokens.text_secondary),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                    button(text(tr("Abrir")).size(12).font(tokens.font_medium()))
                        .padding([5, 12])
                        .style(theme::secondary_button)
                        .on_press(Message::WhatsNewOpen(item.command.clone())),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            );
        }
        let actions = row![
            muted(tr("Reabra pela paleta: Novidades.").to_string()),
            horizontal_space(),
            button(
                text(tr("Todas as mudanças"))
                    .size(12)
                    .font(tokens.font_regular())
            )
            .padding([7, 12])
            .style(theme::secondary_button)
            .on_press(Message::About(crate::about_settings::Msg::OpenUrl(
                crate::about_settings::RELEASES_URL,
            ))),
            button(text(tr("Entendi")).size(12).font(tokens.font_medium()))
                .padding([7, 14])
                .style(theme::primary_button)
                .on_press(Message::WhatsNewClose),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        container(
            column![
                column![
                    text(tr("Novidades do Orbit"))
                        .size(15)
                        .font(tokens.font_semibold())
                        .color(tokens.text_primary),
                    muted(trf(
                        "Você está na versão {version}.",
                        &[("version", &env!("CARGO_PKG_VERSION"))]
                    )),
                ]
                .spacing(4),
                horizontal_rule(1).style(theme::subtle_rule),
                list,
                horizontal_rule(1).style(theme::subtle_rule),
                actions,
            ]
            .spacing(14),
        )
        .padding(18)
        .width(Length::Fixed(CARD_WIDTH))
        .style(theme::palette_card)
        .into()
    }
}

pub(super) fn listen_whats_new_events(
    event: Event,
    _status: event::Status,
    window: window::Id,
) -> Option<Message> {
    if let Some(msg) = window_event_message(&event, window) {
        return Some(msg);
    }
    match event {
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: Key::Named(Named::Escape | Named::Enter),
            ..
        }) => Some(Message::WhatsNewClose),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn news_show_once_after_an_update_and_never_on_a_new_install() {
        assert!(
            WhatsNew::at_start(false, 0).open,
            "veio de uma versão sem a tela"
        );
        assert!(!WhatsNew::at_start(false, EDITION).open);
        assert!(!WhatsNew::at_start(true, 0).open);
        assert_eq!(WhatsNew::at_start(true, 0).seen, EDITION);
        // Pela paleta, a tela nunca abre vazia.
        assert!(!WhatsNew::at_start(true, 0).items().is_empty());
    }

    #[test]
    fn every_item_belongs_to_a_known_edition_and_the_last_one_has_items() {
        assert!(ITEMS.iter().all(|i| (1..=EDITION).contains(&i.edition)));
        assert!(ITEMS.iter().any(|i| i.edition == EDITION));
        assert!(since(0).len() <= LIMIT);
    }
}
