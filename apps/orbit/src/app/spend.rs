//! Aviso de gasto por agente (Configurações > Agentes > Custos e uso).
//!
//! Com um valor definido, cada aba do Claude ou do Antigravity que chega a 80% dele, e depois
//! passa dele, mostra um cartão com o custo e um botão para interromper o agente. Fora da aba
//! também sai um aviso do sistema. Quando avisar é decidido em [`orbit_core::spend_alert`]; o
//! Orbit nunca interrompe sozinho.

use super::*;
use iced::widget::column;
use orbit_core::agent_costs::{CostSource, DisplayMode as CostDisplay};
use orbit_core::spend_alert::{SpendStage, SpendWatch};

/// Cartões mostrados de uma vez; os outros esperam estes saírem.
const VISIBLE_ALERTS: usize = 2;

#[derive(Debug, Clone)]
pub enum Msg {
    /// Vai para a aba e fecha o cartão.
    Open(SessionId),
    /// Manda Esc ao agente, como quem aperta a tecla na aba.
    Interrupt(SessionId),
    Dismiss(SessionId),
}

/// Um cartão na tela.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Alert {
    sid: SessionId,
    stage: SpendStage,
}

#[derive(Debug, Clone, Default)]
pub(super) struct SpendState {
    watch: SpendWatch,
    alerts: Vec<Alert>,
}

impl SpendState {
    /// Parte do histórico salvo, para reabrir o Orbit não repetir avisos.
    pub(super) fn restored(amount: Option<f64>, history: &UsageHistory) -> Self {
        let tabs: HashSet<SessionId> = history.records.iter().map(|r| r.tab).collect();
        Self {
            watch: SpendWatch::restored(
                amount,
                tabs.into_iter()
                    .map(|tab| (tab, history.tab_cost(tab).map(|(cost, _)| cost))),
            ),
            alerts: Vec::new(),
        }
    }

    /// Troca o cartão da aba pelo mais novo.
    fn push(&mut self, alert: Alert) {
        self.dismiss(alert.sid);
        self.alerts.push(alert);
    }

    fn dismiss(&mut self, sid: SessionId) {
        self.alerts.retain(|a| a.sid != sid);
    }
}

/// O que ressalvar sobre o valor. Na assinatura ele não é cobrado; nos outros casos é uma
/// estimativa que pode diferir da fatura.
fn amount_note(display: CostDisplay, billing: Billing, source: CostSource) -> &'static str {
    if display == CostDisplay::Limits {
        tr("Valor equivalente na API. A assinatura não cobra por ele.")
    } else if billing.partner_pricing() {
        tr("Estimado a preço da Anthropic. No Bedrock e no Vertex o preço é do parceiro.")
    } else if source == CostSource::Orbit {
        tr("Estimado pelo Orbit pelos tokens. Pode diferir da fatura.")
    } else {
        tr("Estimado a preço de tabela. Pode diferir da fatura.")
    }
}

/// Título do aviso do sistema.
fn alert_title(stage: SpendStage) -> &'static str {
    match stage {
        SpendStage::Over(_) => tr("Agente passou do valor definido"),
        _ => tr("Agente perto do valor definido"),
    }
}

fn alert_text(stage: SpendStage, charged: bool, cost: f64, amount: f64) -> String {
    let fields: [(&str, &dyn std::fmt::Display); 2] = [
        ("cost", &costs_panel::usd(cost)),
        ("amount", &costs_panel::usd(amount)),
    ];
    match stage {
        SpendStage::Over(_) if charged => trf("Passou de {amount}: já gastou {cost}", &fields),
        SpendStage::Over(_) => trf("Passou de {amount}: o uso equivale a {cost}", &fields),
        _ if charged => trf("Já gastou {cost} de {amount}", &fields),
        _ => trf("O uso equivale a {cost} de {amount}", &fields),
    }
}

impl OrbitApp {
    /// Confere o custo de cada aba depois de uma leitura de uso. Com as Configurações abertas
    /// espera: o valor pode estar sendo digitado.
    pub(super) fn check_spend_alerts(&mut self) {
        if self.settings_open {
            return;
        }
        let amount = self.config.usage.spend_alert();
        let tabs: Vec<SessionId> = self
            .workspaces
            .iter()
            .flat_map(|w| w.sessions.iter())
            .filter(|s| matches!(s.agent_kind, Some(AgentKind::Claude | AgentKind::Agy)))
            .map(|s| s.id)
            .collect();
        let open: HashSet<SessionId> = tabs.iter().copied().collect();
        self.spend.watch.retain(|tab| open.contains(tab));
        self.spend
            .alerts
            .retain(|a| amount.is_some() && open.contains(&a.sid));
        for sid in tabs {
            let cost = self.usage_history.tab_cost(sid).map_or(0.0, |(c, _)| c);
            let Some(stage) = self.spend.watch.observe(sid, cost, amount) else {
                continue;
            };
            self.spend.push(Alert { sid, stage });
            if self.config.notify_agent_events && !self.session_in_view(sid) {
                let (note, charged) = self.spend_note(sid);
                crate::notify::deliver(crate::notify::Notification {
                    title: alert_title(stage).to_string(),
                    body: format!(
                        "{} · {}\n{}",
                        self.session_tab_title(sid),
                        alert_text(stage, charged, cost, amount.unwrap_or_default()),
                        note
                    ),
                });
            }
        }
    }

    /// Ressalva do valor da aba e se ele é cobrado (na assinatura não é).
    fn spend_note(&self, sid: SessionId) -> (&'static str, bool) {
        let agent = self
            .session_ref(sid)
            .and_then(|s| s.agent_kind)
            .unwrap_or(AgentKind::Claude);
        let billing = self
            .session_billing
            .get(&sid)
            .copied()
            .unwrap_or(Billing::Unknown);
        let display = agent_costs::display_mode(
            self.config.usage.billing,
            billing,
            costs_panel::account_has_limits(&self.usage_history, agent),
        );
        let source = self
            .usage_history
            .tab_cost(sid)
            .map_or(CostSource::ClaudeCode, |(_, source)| source);
        (
            amount_note(display, billing, source),
            display == CostDisplay::Cost,
        )
    }

    pub(super) fn handle_spend(&mut self, msg: Msg) {
        match msg {
            Msg::Open(sid) => {
                self.spend.dismiss(sid);
                self.focus_session_anywhere(sid);
            }
            Msg::Interrupt(sid) => {
                self.spend.dismiss(sid);
                if self.agent_is_running(sid) {
                    self.write_to_pty(sid, b"\x1b");
                }
            }
            Msg::Dismiss(sid) => self.spend.dismiss(sid),
        }
    }

    fn agent_is_running(&self, sid: SessionId) -> bool {
        self.host.contains(sid)
            && self
                .agent_trackers
                .get(&sid)
                .is_some_and(|t| t.status() == orbit_core::AgentStatus::Running)
    }

    /// Cartões do aviso de gasto, no mesmo canto dos avisos de agente.
    pub(super) fn view_spend_alerts(&self) -> Option<Element<'_, Message>> {
        let amount = self.config.usage.spend_alert()?;
        if self.spend.alerts.is_empty() {
            return None;
        }
        let tokens = self.active_tokens;
        let mut cards = column![].spacing(8).width(Length::Fixed(NOTICE_CARD_WIDTH));
        for alert in self.spend.alerts.iter().rev().take(VISIBLE_ALERTS) {
            let sid = alert.sid;
            let cost = self.usage_history.tab_cost(sid).map_or(0.0, |(c, _)| c);
            let (note, charged) = self.spend_note(sid);
            let small = |label: &'static str| {
                text(label)
                    .size(theme::type_scale::META)
                    .font(tokens.font_medium())
            };
            let head = row![
                icons::icon(
                    self.session_active_agent(sid)
                        .map_or(Icon::Agent, icons::agent_icon),
                    16.0,
                    tokens.warning
                ),
                text(truncate_single_line(&self.session_tab_title(sid), 36))
                    .size(theme::type_scale::BODY)
                    .font(tokens.font_medium())
                    .color(tokens.text_primary)
                    .wrapping(Wrapping::None)
                    .width(Length::Fill),
                button(icons::icon(Icon::Close, 12.0, tokens.text_muted))
                    .padding([5, 5])
                    .style(theme::icon_ghost_button)
                    .on_press(Message::Spend(Msg::Dismiss(sid))),
            ]
            .spacing(10)
            .align_y(Alignment::Center);
            let mut actions = row![].spacing(8);
            let mut has_action = false;
            // Já na aba, "Abrir" não teria o que fazer.
            if !self.session_in_view(sid) {
                has_action = true;
                actions = actions.push(
                    button(small(tr("Abrir")))
                        .padding([5, 12])
                        .style(theme::secondary_button)
                        .on_press(Message::Spend(Msg::Open(sid))),
                );
            }
            if self.agent_is_running(sid) {
                has_action = true;
                actions = actions.push(
                    button(small(tr("Interromper")))
                        .padding([5, 12])
                        .style(theme::secondary_button)
                        .on_press(Message::Spend(Msg::Interrupt(sid))),
                );
            }
            cards = cards.push(
                container(
                    column![
                        head,
                        text(alert_text(alert.stage, charged, cost, amount))
                            .size(theme::type_scale::BODY)
                            .font(tokens.font_regular())
                            .color(tokens.text_primary),
                        text(note)
                            .size(theme::type_scale::META)
                            .font(tokens.font_regular())
                            .color(tokens.text_muted),
                    ]
                    .push_maybe(has_action.then_some(actions))
                    .spacing(6),
                )
                .padding([10, 12])
                .width(Length::Fill)
                .style(theme::notice_card),
            );
        }
        Some(
            row![horizontal_space(), cards]
                .padding(Padding {
                    top: if self.view_agent_notifications().is_some() {
                        8.0
                    } else {
                        40.0
                    },
                    right: 16.0,
                    bottom: 0.0,
                    left: 16.0,
                })
                .width(Length::Fill)
                .into(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbit_core::agent_costs::{SessionUpdate, StatusSnapshot};

    fn history(tab: SessionId, cost: f64) -> UsageHistory {
        let mut history = UsageHistory::default();
        history.apply(
            &SessionUpdate {
                tab,
                billing: Billing::Foundry,
                status: Some(StatusSnapshot {
                    session_id: Some("s".into()),
                    cost_usd: Some(cost),
                    ..StatusSnapshot::default()
                }),
                ..SessionUpdate::default()
            },
            Utc::now(),
        );
        history
    }

    #[test]
    fn saved_history_does_not_warn_again() {
        let tab = SessionId::new_v4();
        let mut state = SpendState::restored(Some(5.0), &history(tab, 4.5));
        assert_eq!(state.watch.observe(tab, 4.5, Some(5.0)), None);
        assert_eq!(
            state.watch.observe(tab, 5.5, Some(5.0)),
            Some(SpendStage::Over(1))
        );
    }

    #[test]
    fn a_tab_keeps_only_its_newest_card() {
        let (a, b) = (SessionId::new_v4(), SessionId::new_v4());
        let mut state = SpendState::default();
        for (sid, stage) in [
            (a, SpendStage::Near),
            (b, SpendStage::Near),
            (a, SpendStage::Over(1)),
        ] {
            state.push(Alert { sid, stage });
        }
        assert_eq!(state.alerts.len(), 2);
        assert_eq!(state.alerts[1].stage, SpendStage::Over(1));
        state.dismiss(b);
        assert_eq!(state.alerts.len(), 1);
    }

    #[test]
    fn the_note_never_calls_a_subscription_a_charge() {
        let sub = amount_note(
            CostDisplay::Limits,
            Billing::Subscription,
            CostSource::ClaudeCode,
        );
        assert!(sub.contains("não cobra"), "{sub}");
        for (billing, source) in [
            (Billing::Foundry, CostSource::ClaudeCode),
            (Billing::AnthropicApi, CostSource::Orbit),
            (Billing::Bedrock, CostSource::ClaudeCode),
        ] {
            assert!(amount_note(CostDisplay::Cost, billing, source).starts_with("Estimado"));
        }
    }

    #[test]
    fn texts_say_how_much_of_what() {
        assert_eq!(
            alert_text(SpendStage::Near, true, 4.2, 5.0),
            "Já gastou US$ 4,20 de US$ 5,00"
        );
        assert_eq!(
            alert_text(SpendStage::Over(1), true, 5.3, 5.0),
            "Passou de US$ 5,00: já gastou US$ 5,30"
        );
        // Na assinatura nada foi gasto em dinheiro.
        for stage in [SpendStage::Near, SpendStage::Over(1)] {
            assert!(!alert_text(stage, false, 5.3, 5.0).contains("gast"));
        }
    }
}
