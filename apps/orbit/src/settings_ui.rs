//! Shared building blocks for the minimal layout v2 settings window (DESIGN-MINIMAL 4.8):
//! option rows (label + description left, control right) separated by hairlines.

use iced::widget::{column, container, horizontal_rule, horizontal_space, row, text};
use iced::{Alignment, Element, Length};

use crate::density::DensityMetrics;
use crate::i18n::tr;
use crate::theme::{self, space, type_scale, ThemeTokens};

/// Width of the settings body column at its widest.
pub const BODY_MAX_WIDTH: f32 = 660.0;
/// Space between two groups of options.
pub const SECTION_GAP: f32 = 24.0;
/// Below this body width, wide controls stack under their label instead of sitting to the right.
pub const STACK_BELOW: f32 = 560.0;

/// Name of a group of options, above its [`card`]. The search scrolls down to it.
pub fn section_title<'a, M: 'a>(label: &'a str, tokens: ThemeTokens) -> Element<'a, M> {
    container(
        text(label)
            .size(type_scale::META)
            .font(tokens.font_medium())
            .color(tokens.text_secondary),
    )
    .id(anchor_id(label))
    .into()
}

/// Card of options split by hairlines.
pub fn card<'a, M: 'a>(content: impl Into<Element<'a, M>>) -> Element<'a, M> {
    framed(content, [space::XS, space::LG])
}

fn framed<'a, M: 'a>(content: impl Into<Element<'a, M>>, padding: [f32; 2]) -> Element<'a, M> {
    container(content)
        .padding(padding)
        .width(Length::Fill)
        .style(theme::settings_section_card)
        .into()
}

/// Options about one subject: the name outside, the rows in a card.
pub fn group<'a, M: 'a>(
    title: &'a str,
    items: Vec<Element<'a, M>>,
    tokens: ThemeTokens,
) -> Element<'a, M> {
    titled(title, None, card(rows(items)), tokens)
}

/// Like [`group`], for a card with its own arrangement. `trailing` sits across from the name.
pub fn panel<'a, M: 'a>(
    title: &'a str,
    trailing: Option<Element<'a, M>>,
    content: impl Into<Element<'a, M>>,
    tokens: ThemeTokens,
) -> Element<'a, M> {
    titled(
        title,
        trailing,
        framed(content, [space::MD + 2.0, space::LG]),
        tokens,
    )
}

fn titled<'a, M: 'a>(
    title: &'a str,
    trailing: Option<Element<'a, M>>,
    card: Element<'a, M>,
    tokens: ThemeTokens,
) -> Element<'a, M> {
    let head = row![section_title(title, tokens), horizontal_space()]
        .push_maybe(trailing)
        .align_y(Alignment::Center);
    column![container(head).padding([0.0, 2.0]), card]
        .spacing(space::SM)
        .into()
}

/// Label (13px, 500) + short description (11.5px, `fg-3`).
pub fn row_label<'a, M: 'a>(
    label: &'a str,
    description: impl Into<String>,
    tokens: ThemeTokens,
) -> Element<'a, M> {
    column![
        text(label)
            .size(13)
            .font(tokens.font_medium())
            .color(tokens.text_primary),
        text(description.into())
            .size(12)
            .font(tokens.font_regular())
            .color(tokens.text_muted),
    ]
    .spacing(3)
    .width(Length::Fill)
    .into()
}

/// Marca onde fica uma opção (pelo nome mostrado), para a busca descer até ela.
pub fn anchor<'a, M: 'a>(label: &str, content: impl Into<Element<'a, M>>) -> Element<'a, M> {
    container(content)
        .id(anchor_id(label))
        .width(Length::Fill)
        .into()
}

/// Id do lugar marcado por [`anchor`].
pub fn anchor_id(label: &str) -> container::Id {
    container::Id::new(format!("setting/{label}"))
}

/// One option row. `stacked` puts the control under the label (narrow windows).
pub fn settings_row<'a, M: 'a>(
    label: &'a str,
    description: impl Into<String>,
    control: Element<'a, M>,
    stacked: bool,
    density: DensityMetrics,
    tokens: ThemeTokens,
) -> Element<'a, M> {
    let id = anchor_id(label);
    let label = row_label(label, description, tokens);
    let content: Element<'a, M> = if stacked {
        column![label, control].spacing(10).into()
    } else {
        row![
            label,
            horizontal_space().width(Length::Fixed(16.0)),
            control
        ]
        .align_y(Alignment::Center)
        .into()
    };
    container(content)
        .id(id)
        .padding([density.settings_row_pad, 0])
        .width(Length::Fill)
        .into()
}

/// Hairline (`line`) between rows.
pub fn hairline<'a, M: 'a>() -> Element<'a, M> {
    horizontal_rule(1).style(theme::hairline_rule).into()
}

/// Stack rows with a hairline between each.
pub fn rows<'a, M: 'a>(items: Vec<Element<'a, M>>) -> Element<'a, M> {
    let mut col = column![];
    let last = items.len().saturating_sub(1);
    for (idx, item) in items.into_iter().enumerate() {
        col = col.push(item);
        if idx != last {
            col = col.push(hairline());
        }
    }
    col.width(Length::Fill).into()
}

/// Id do campo de busca no topo das configuracoes.
pub const SEARCH_INPUT_ID: &str = "orbit-settings-search";

/// Uma opcao das configuracoes que a busca encontra.
#[derive(Debug, Clone, Copy)]
pub struct SettingEntry<S> {
    pub section: S,
    pub label: &'static str,
    pub description: &'static str,
    /// Outras palavras que levam a opcao (sinonimos, termos em ingles).
    pub keywords: &'static str,
}

/// Minusculas sem acentos, para "notificacao" achar "Notificação".
pub fn fold(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            other => other,
        })
        .collect()
}

/// Opcoes em que todas as palavras da busca aparecem (rotulo, descricao ou palavras-chave).
/// Quem casa no rotulo vem antes; dentro disso, a ordem do indice.
pub fn search<S: Copy>(index: &[SettingEntry<S>], query: &str) -> Vec<SettingEntry<S>> {
    let words: Vec<String> = fold(query).split_whitespace().map(String::from).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let mut hits: Vec<(bool, SettingEntry<S>)> = index
        .iter()
        .filter_map(|entry| {
            // Casa no texto mostrado e no original em português.
            let label = format!("{} {}", fold(tr(entry.label)), fold(entry.label));
            let all = format!(
                "{label} {} {} {}",
                fold(tr(entry.description)),
                fold(entry.description),
                fold(entry.keywords)
            );
            words
                .iter()
                .all(|w| all.contains(w.as_str()))
                .then(|| (words.iter().all(|w| label.contains(w.as_str())), *entry))
        })
        .collect();
    hits.sort_by_key(|(in_label, _)| !*in_label);
    hits.into_iter().map(|(_, e)| e).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const INDEX: &[SettingEntry<u8>] = &[
        SettingEntry {
            section: 0,
            label: "Tema",
            description: "Escuro, claro ou do sistema.",
            keywords: "theme cores",
        },
        SettingEntry {
            section: 1,
            label: "Notificar agentes",
            description: "Aviso quando um agente aguarda você.",
            keywords: "notificação",
        },
        SettingEntry {
            section: 1,
            label: "Testar notificação",
            description: "Dispara uma notificação de exemplo.",
            keywords: "",
        },
    ];

    #[test]
    fn search_ignores_accents_and_case() {
        let labels: Vec<_> = search(INDEX, "NOTIFICACAO")
            .iter()
            .map(|e| e.label)
            .collect();
        // Quem tem a palavra no rotulo vem primeiro.
        assert_eq!(labels, ["Testar notificação", "Notificar agentes"]);
        assert_eq!(search(INDEX, "theme")[0].label, "Tema");
        assert!(search(INDEX, "  ").is_empty());
        assert!(search(INDEX, "tema inexistente").is_empty());
        assert_eq!(search(INDEX, "aguarda voce").len(), 1);
    }
}
