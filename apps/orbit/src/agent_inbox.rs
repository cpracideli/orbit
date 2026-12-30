//! Inbox de atencao dos agentes: lista discreta, aberta pela barra de status, com as sessoes
//! de agente de todos os workspaces. As que aguardam entrada vem primeiro (a mais antiga no
//! topo); um clique leva para a aba.

use chrono::{DateTime, Utc};
use iced::widget::text::Wrapping;
use iced::widget::{button, column, container, horizontal_rule, row, scrollable, text, Column};
use iced::{Alignment, Color, Element, Length};
use orbit_core::agent_hooks::{self, AskKind, Decision};
use orbit_core::{CredentialPromptKind, SessionId, WaitReason};
use orbit_host::approvals::{AskId, AutoApprovedEntry, PendingAsk};

use crate::agent_look::AgentLook;
use crate::i18n::{tr, trf};
use crate::icons::{self, Icon};
use crate::theme::{self, ThemeTokens};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboxEntry {
    pub session_id: SessionId,
    pub title: String,
    /// Agente da aba; `None` num terminal comum que pede senha ou confirmacao.
    pub agent: Option<orbit_core::AgentKind>,
    /// Nome do workspace quando nao e o ativo.
    pub workspace: Option<String>,
    pub look: AgentLook,
    pub waiting_since: Option<DateTime<Utc>>,
    /// Pedido de senha/confirmacao parado no terminal da sessao.
    pub prompt: Option<CredentialPromptKind>,
    /// Por que o agente espera, quando ele mesmo avisou.
    pub reason: WaitReason,
    /// Pedido do agente que da para responder daqui.
    pub ask: Option<InboxAsk>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboxAsk {
    pub id: AskId,
    /// "quer rodar um comando: npm test", ou só a pergunta.
    pub text: String,
    /// Uma pergunta se responde no cartao ou na aba, nao com sim ou nao.
    pub yes_or_no: bool,
    /// `text` e so parte do pedido (um comando de varias linhas, uma edicao): quem quer permitir
    /// ve o resto na aba.
    pub partial: bool,
}

impl From<&PendingAsk> for InboxAsk {
    fn from(pending: &PendingAsk) -> Self {
        let ask = &pending.ask;
        Self {
            id: pending.id,
            text: match ask.kind {
                AskKind::Tool => format!("{}: {}", agent_hooks::wants(ask), ask.summary),
                // A linha de cima já diz que é uma pergunta ou um plano.
                AskKind::Question | AskKind::Plan => ask.summary.clone(),
            },
            yes_or_no: ask.kind != AskKind::Question,
            partial: !ask.summary_is_all(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Msg {
    Jump(SessionId),
    Decide(AskId, Decision),
    /// Abre a fila de pedidos.
    Queue,
    /// Abre a Órbita, com os mesmos agentes em tamanho grande.
    Map,
    /// Limpa o registro recente de auto-aprovações.
    ClearAutoLog,
    Close,
    Noop,
}

/// Quem precisa de você primeiro (a espera mais longa no topo), depois quem terminou, rodando,
/// ociosos e encerrados.
pub fn sort_entries(entries: &mut [InboxEntry]) {
    entries.sort_by(|a, b| {
        a.look
            .rank()
            .cmp(&b.look.rank())
            .then_with(|| match (a.waiting_since, b.waiting_since) {
                (Some(x), Some(y)) => x.cmp(&y),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            })
    });
}

pub fn waiting_count(entries: &[InboxEntry]) -> usize {
    entries.iter().filter(|e| e.look.needs_you()).count()
}

/// O próximo da lista depois de `current`, dando a volta: quem precisa de uma resposta e, depois,
/// quem terminou e ainda não foi visto. `None` quando não há outro além do que está à vista.
pub fn next_waiting(entries: &[InboxEntry], current: Option<SessionId>) -> Option<SessionId> {
    let waiting: Vec<SessionId> = entries
        .iter()
        .filter(|e| {
            matches!(
                e.look,
                AgentLook::NeedsYou | AgentLook::Finished { seen: false }
            )
        })
        .map(|e| e.session_id)
        .collect();
    let at = waiting.iter().position(|id| Some(*id) == current);
    let next = at.map_or(0, |at| at + 1) % waiting.len().max(1);
    waiting.get(next).copied().filter(|id| Some(*id) != current)
}

/// "2 aguardando você · 1 terminou", ou que ninguém espera.
fn summary(entries: &[InboxEntry]) -> String {
    let finished = entries
        .iter()
        .filter(|e| matches!(e.look, AgentLook::Finished { .. }))
        .count();
    let waiting = match waiting_count(entries) {
        0 if finished == 0 => return tr("Nenhum agente aguardando").to_string(),
        0 => None,
        1 => Some(tr("1 aguardando você").to_string()),
        n => Some(trf("{count} aguardando você", &[("count", &n)])),
    };
    let finished = match finished {
        0 => None,
        1 => Some(tr("1 terminou").to_string()),
        n => Some(trf("{count} terminaram", &[("count", &n)])),
    };
    [waiting, finished]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
}

/// O que o agente disse que espera (`None` quando ele nao disse).
pub fn wait_text(reason: WaitReason) -> Option<&'static str> {
    match reason {
        WaitReason::Quiet => None,
        WaitReason::Permission => Some(tr("Pede permissão")),
        WaitReason::Question => Some(tr("Fez uma pergunta")),
        WaitReason::Plan => Some(tr("Quer aprovação do plano")),
        WaitReason::Finished => Some(tr("Terminou")),
    }
}

/// " há 3 min"; vazio no primeiro minuto.
pub fn waited_label(since: Option<DateTime<Utc>>, now: DateTime<Utc>) -> String {
    let secs = since
        .map(|since| now.signed_duration_since(since).num_seconds().max(0))
        .unwrap_or(0);
    match secs {
        0..=59 => String::new(),
        60..=3_599 => trf(" há {n} min", &[("n", &(secs / 60))]),
        _ => trf(" há {n} h", &[("n", &(secs / 3_600))]),
    }
}

/// Rotulo de estado da linha: "aguardando há 3 min", "rodando", "aguardando você · senha"...
pub fn status_label(entry: &InboxEntry, now: DateTime<Utc>) -> String {
    if let Some(kind) = entry.prompt {
        return trf(
            "aguardando você{waited} · {kind}",
            &[
                ("waited", &waited_label(entry.waiting_since, now)),
                ("kind", &tr(kind.label())),
            ],
        );
    }
    if let Some(what) = wait_text(entry.reason) {
        return format!(
            "{}{}",
            what.to_lowercase(),
            waited_label(entry.waiting_since, now)
        );
    }
    match (entry.look, entry.waiting_since) {
        (AgentLook::NeedsYou, Some(since)) => {
            let secs = now.signed_duration_since(since).num_seconds().max(0);
            match secs {
                0..=59 => tr("aguardando agora").to_string(),
                60..=3_599 => trf("aguardando há {n} min", &[("n", &(secs / 60))]),
                _ => trf("aguardando há {n} h", &[("n", &(secs / 3_600))]),
            }
        }
        (look, _) => look.label().to_lowercase(),
    }
}

pub fn view<'a>(
    entries: Vec<InboxEntry>,
    auto_log: &'a [AutoApprovedEntry],
    active: Option<SessionId>,
    now: DateTime<Utc>,
    tokens: ThemeTokens,
) -> Element<'a, Msg> {
    let subtitle = summary(&entries);
    let header = row![
        icons::icon(Icon::Agent, 14.0, tokens.text_secondary),
        column![
            text(tr("Agentes"))
                .size(13)
                .font(tokens.font_semibold())
                .color(tokens.text_primary),
            text(subtitle)
                .size(11)
                .font(tokens.font_regular())
                .color(tokens.text_muted),
        ]
        .spacing(1)
        .width(Length::Fill),
        header_button(tr("Órbita"), Msg::Map, tokens),
        header_button(tr("Fila"), Msg::Queue, tokens),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let mut list = Column::new().spacing(2);
    if entries.is_empty() {
        list = list.push(
            container(
                text(tr("Nenhuma sessão de agente aberta"))
                    .size(12)
                    .font(tokens.font_regular())
                    .color(tokens.text_muted),
            )
            .padding([8, 8]),
        );
    }
    for entry in &entries {
        let color = entry.look.color(&tokens);
        let title = text(entry.title.clone())
            .size(13)
            .font(if entry.look.needs_you() {
                tokens.font_medium()
            } else {
                tokens.font_regular()
            })
            .color(tokens.text_primary)
            .wrapping(Wrapping::None);
        // O projeto fica na linha de baixo: na do nome, os dois disputavam a largura.
        let place = entry.workspace.as_ref().map(|name| {
            text(format!("· {name}"))
                .size(11)
                .font(tokens.font_regular())
                .color(tokens.text_muted)
                .wrapping(Wrapping::None)
        });
        let line = row![
            dot(color),
            icons::icon(
                entry.agent.map_or(Icon::Terminal, icons::agent_icon),
                14.0,
                tokens.text_secondary,
            ),
            column![
                title,
                row![text(status_label(entry, now))
                    .size(11)
                    .font(tokens.font_regular())
                    .color(match entry.look {
                        AgentLook::NeedsYou | AgentLook::Finished { seen: false } => color,
                        _ => tokens.text_muted,
                    })]
                .push_maybe(place)
                .spacing(4),
            ]
            .spacing(1)
            .width(Length::Fill),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        list = list.push(
            button(line)
                .width(Length::Fill)
                .padding([5, 8])
                .style(theme::palette_row_button(active == Some(entry.session_id)))
                .on_press(Msg::Jump(entry.session_id)),
        );
        if let Some(ask) = &entry.ask {
            list = list.push(view_ask(entry.session_id, ask, tokens));
        }
    }

    let mut content = column![
        header,
        horizontal_rule(1).style(theme::hairline_rule),
        scrollable(list)
            .direction(theme::thin_scroll())
            .style(theme::subtle_scrollbar)
            .height(Length::Shrink),
    ]
    .spacing(8);

    if !auto_log.is_empty() {
        let auto_header = row![
            icons::icon(Icon::Check, 11.0, tokens.text_muted),
            text(tr("Auto-aprovadas"))
                .size(11)
                .font(tokens.font_medium())
                .color(tokens.text_muted)
                .width(Length::Fill),
            button(
                text(tr("Limpar"))
                    .size(11)
                    .font(tokens.font_regular())
                    .color(tokens.text_muted),
            )
            .padding([2, 6])
            .style(theme::icon_ghost_button)
            .on_press(Msg::ClearAutoLog),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        let mut auto_list = Column::new().spacing(2);
        for item in auto_log.iter().take(5) {
            let line = row![
                text(item.tab.clone())
                    .size(11)
                    .font(tokens.font_medium())
                    .color(tokens.text_secondary)
                    .wrapping(Wrapping::None),
                text(format!("· {}", item.summary))
                    .size(11)
                    .font(tokens.font_regular())
                    .color(tokens.text_muted)
                    .wrapping(Wrapping::None),
            ]
            .spacing(5)
            .align_y(Alignment::Center);
            auto_list = auto_list.push(
                button(container(line).width(Length::Fill).clip(true))
                    .width(Length::Fill)
                    .padding([3, 6])
                    .style(theme::icon_ghost_button)
                    .on_press(Msg::Jump(item.session)),
            );
        }
        content = content
            .push(horizontal_rule(1).style(theme::hairline_rule))
            .push(auto_header)
            .push(auto_list);
    }

    container(content)
        .padding(12)
        .width(Length::Fixed(340.0))
        .max_height(460.0)
        .style(theme::palette_card)
        .into()
}

fn header_button<'a>(label: &'static str, msg: Msg, tokens: ThemeTokens) -> Element<'a, Msg> {
    button(
        text(label)
            .size(12)
            .font(tokens.font_medium())
            .color(tokens.text_secondary)
            .wrapping(Wrapping::None),
    )
    .padding([3, 10])
    .style(theme::secondary_button)
    .on_press(msg)
    .into()
}

/// O pedido embaixo da linha do agente, com os botoes quando sim ou nao resolve.
fn view_ask<'a>(session: SessionId, ask: &InboxAsk, tokens: ThemeTokens) -> Element<'a, Msg> {
    let mut body = column![text(ask.text.clone())
        .size(12)
        .font(tokens.font_regular())
        .color(tokens.text_secondary)]
    .spacing(6);
    if ask.yes_or_no {
        let choice = |label: &str, msg| {
            button(text(label.to_string()).size(11).font(tokens.font_medium()))
                .padding([4, 10])
                .on_press(msg)
        };
        let decide = |decision| Msg::Decide(ask.id, decision);
        let yes = if ask.partial {
            choice(tr("Ver o pedido"), Msg::Jump(session)).style(theme::secondary_button)
        } else {
            choice(tr("Permitir"), decide(Decision::Allow)).style(theme::primary_button)
        };
        body = body.push(
            row![
                yes,
                choice(tr("Negar"), decide(Decision::Deny(None))).style(theme::secondary_button),
            ]
            .spacing(6),
        );
    }
    container(body)
        .padding(iced::Padding {
            top: 0.0,
            right: 8.0,
            bottom: 8.0,
            left: 49.0,
        })
        .width(Length::Fill)
        .into()
}

fn dot<'a>(color: Color) -> Element<'a, Msg> {
    container(iced::widget::Space::new(
        Length::Fixed(7.0),
        Length::Fixed(7.0),
    ))
    .style(theme::status_dot(color, 7.0))
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;
    use uuid::Uuid;

    fn entry(look: AgentLook, since: Option<i64>) -> InboxEntry {
        let t0 = DateTime::from_timestamp(1_700_000_000, 0).unwrap();
        InboxEntry {
            session_id: Uuid::new_v4(),
            title: format!("{look:?}"),
            agent: None,
            workspace: None,
            look,
            waiting_since: since.map(|s| t0 + Duration::seconds(s)),
            prompt: None,
            reason: WaitReason::Quiet,
            ask: None,
        }
    }

    #[test]
    fn waiting_agents_come_first_oldest_on_top() {
        let mut list = vec![
            entry(AgentLook::Running, None),
            entry(AgentLook::Finished { seen: false }, Some(5)),
            entry(AgentLook::NeedsYou, Some(50)),
            entry(AgentLook::Exited, None),
            entry(AgentLook::NeedsYou, Some(10)),
            entry(AgentLook::Idle, None),
        ];
        assert_eq!(summary(&list), "2 aguardando você · 1 terminou");
        sort_entries(&mut list);
        let order: Vec<_> = list.iter().map(|e| (e.look, e.waiting_since)).collect();
        assert_eq!(order[0].0, AgentLook::NeedsYou);
        assert!(order[0].1 < order[1].1);
        assert_eq!(order[2].0, AgentLook::Finished { seen: false });
        assert_eq!(order[3].0, AgentLook::Running);
        assert_eq!(order[4].0, AgentLook::Idle);
        assert_eq!(order[5].0, AgentLook::Exited);
        assert_eq!(waiting_count(&list), 2);
    }

    #[test]
    fn the_shortcut_goes_around_who_needs_you_and_then_who_finished() {
        let list = vec![
            entry(AgentLook::NeedsYou, Some(10)),
            entry(AgentLook::NeedsYou, Some(50)),
            entry(AgentLook::Finished { seen: false }, Some(5)),
            entry(AgentLook::Running, None),
        ];
        let id = |at: usize| Some(list[at].session_id);
        assert_eq!(next_waiting(&list, None), id(0));
        assert_eq!(next_waiting(&list, id(3)), id(0));
        assert_eq!(next_waiting(&list, id(0)), id(1));
        assert_eq!(next_waiting(&list, id(1)), id(2));
        assert_eq!(next_waiting(&list, id(2)), id(0));
        assert_eq!(next_waiting(&list[2..], id(3)), id(2));
        assert_eq!(next_waiting(&list[3..], None), None);
        assert_eq!(next_waiting(&list[1..2], id(1)), None);
        assert_eq!(next_waiting(&[], None), None);
    }

    #[test]
    fn labels_say_how_long_an_agent_waits() {
        let e = entry(AgentLook::NeedsYou, Some(0));
        let since = e.waiting_since.unwrap();
        assert_eq!(
            status_label(&e, since + Duration::seconds(20)),
            "aguardando agora"
        );
        assert_eq!(
            status_label(&e, since + Duration::seconds(185)),
            "aguardando há 3 min"
        );
        assert_eq!(
            status_label(&e, since + Duration::seconds(7_300)),
            "aguardando há 2 h"
        );
        assert_eq!(
            status_label(&entry(AgentLook::Running, None), since),
            "rodando"
        );
    }

    #[test]
    fn labels_say_what_the_agent_told() {
        let mut e = entry(AgentLook::NeedsYou, Some(0));
        let since = e.waiting_since.unwrap();
        e.reason = WaitReason::Permission;
        assert_eq!(status_label(&e, since), "pede permissão");
        e.reason = WaitReason::Finished;
        assert_eq!(
            status_label(&e, since + Duration::seconds(185)),
            "terminou há 3 min"
        );
    }

    #[test]
    fn credential_prompts_say_what_is_asked() {
        let mut e = entry(AgentLook::NeedsYou, Some(0));
        e.prompt = Some(CredentialPromptKind::Password);
        let since = e.waiting_since.unwrap();
        assert_eq!(
            status_label(&e, since + Duration::seconds(5)),
            "aguardando você · senha"
        );
        e.prompt = Some(CredentialPromptKind::Confirmation);
        assert_eq!(
            status_label(&e, since + Duration::seconds(130)),
            "aguardando você há 2 min · confirmação"
        );
        assert_eq!(waiting_count(&[e]), 1);
    }

    #[test]
    fn inbox_labels_have_english() {
        use orbit_core::{AgentStatus, CredentialPromptKind};
        for kind in [
            CredentialPromptKind::Password,
            CredentialPromptKind::Passphrase,
            CredentialPromptKind::Confirmation,
        ] {
            assert!(crate::i18n::has_english(kind.label()), "{:?}", kind.label());
        }
        // "login" is the same word in English.
        assert_eq!(
            crate::i18n::tr(CredentialPromptKind::Login.label()),
            "login"
        );
        for status in [
            AgentStatus::Running,
            AgentStatus::Idle,
            AgentStatus::WaitingInput,
            AgentStatus::Exited,
        ] {
            assert!(
                crate::i18n::has_english(status.label()),
                "{:?}",
                status.label()
            );
            assert!(
                crate::i18n::has_english(status.description()),
                "{:?}",
                status.description()
            );
        }
    }
}
