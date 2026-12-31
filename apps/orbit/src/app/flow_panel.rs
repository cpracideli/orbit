//! Desktop Flow screen: the conversation with every run ([`super::flow_stream`]), the composer that
//! starts the next one, and the inspector.

use iced::widget::text::Wrapping;
use iced::widget::{
    column, container, horizontal_rule, horizontal_space, opaque, row, scrollable, stack, text,
    text_input, vertical_rule, Space,
};
use iced::{Alignment, Color, Element, Length, Padding};

use orbit_core::agent_costs::{start_of_local_day, UsageHistory};
use orbit_core::agent_hooks;
use orbit_core::agent_usage;
use orbit_core::flow::{
    usd_to_micros, ContextAlertLevel, FlowAgentSummary, FlowAttentionItem, FlowAttentionKind,
    FlowNodeSummary, FlowQueueState, FlowView, SessionMetrics,
};
use orbit_core::orchestrator_advisor::Role;
use orbit_core::orchestrator_history::{ConvergenceStatus, OrchestratorRunRecord};
use orbit_core::orchestrator_outcome::Verdict;
use orbit_core::remote::RemoteAgentStatus;
use orbit_core::{AgentKind, OrchestratorMode, TaskTier};

use crate::i18n::{from_english, tr};
use crate::icons::{self, Icon};
use crate::orchestrator_ui::{
    format_cost_micros, short_provider_name, state_color, truncate_chars, FlowInspectorTab, Phase,
    ProviderPick, RunnerConfig,
};
use crate::theme::{self, ThemeTokens};

use super::flow_stream::{self, hinted, stream_fit, StreamFit, COLUMN_WIDTH};
use super::side_panels::SidePanel;
use super::*;

pub(super) const INSPECTOR_WIDTH: f32 = 316.0;
/// Room the conversation keeps when the inspector is widened.
const STREAM_MIN_WIDTH: f32 = 540.0;
/// Below this window width the inspector is a drawer over the conversation.
const DOCK_MIN_WINDOW: f32 = 1100.0;
/// The same for the pane, which other side panels make narrower.
const DOCK_MIN_PANE: f32 = 880.0;
const CACHE_COOLING_SECS: u64 = 60;
/// Characters per line of a request inside an inspector card.
const ASK_LINE_CHARS: usize = 34;
/// Lines of a patch shown in the inspector.
const DIFF_LINES: usize = 200;

/// Whether the inspector goes beside the conversation instead of over it.
fn docks_inspector(window: f32, pane: f32) -> bool {
    window >= DOCK_MIN_WINDOW && pane >= DOCK_MIN_PANE
}

/// Largest inspector that still leaves the conversation usable.
pub(super) fn inspector_room(pane_width: f32) -> f32 {
    pane_width - 1.0 - STREAM_MIN_WIDTH
}

/// Flow opens automatically ONLY on a brand-new install (no `config.toml` and no `state.json`).
/// Existing users' saved tabs and active view are never overridden.
pub(super) fn should_open_flow_on_startup(is_new_install: bool) -> bool {
    is_new_install
}

/// Optional badge color shown on the Flow activity-rail icon.
pub(super) fn flow_rail_badge(flow: &FlowView, tokens: &ThemeTokens) -> Option<Color> {
    if !flow.attention.is_empty() {
        return Some(tokens.warning);
    }
    if flow.runs.iter().any(|r| r.status.is_active()) {
        return Some(tokens.accent);
    }
    None
}

/// Remaining seconds and formatted countdown (`45s`, `4m18s` or `1h05m`) derived from
/// [`SessionMetrics::cache_expires_at_ms`]. Returns `None` once expired.
pub(super) fn format_countdown(expires_at_ms: u64, now_ms: u64) -> Option<(u64, String)> {
    let remaining_ms = expires_at_ms.checked_sub(now_ms)?;
    if remaining_ms == 0 {
        return None;
    }
    let secs = remaining_ms.div_ceil(1000);
    let label = if secs >= 3600 {
        let hours = secs / 3600;
        let mins = (secs % 3600) / 60;
        format!("{hours}h{mins:02}m")
    } else if secs >= 60 {
        format!("{}m{:02}s", secs / 60, secs % 60)
    } else {
        format!("{secs}s")
    };
    Some((secs, label))
}

/// Picks the best open agent session reporting prompt-cache state (preferring warm Claude sessions,
/// then warm any-agent sessions, then the most recently cached cold session).
pub(super) fn primary_cache_session(
    agents: &[FlowAgentSummary],
    now_ms: u64,
) -> Option<(&FlowAgentSummary, &SessionMetrics)> {
    agents
        .iter()
        .filter(|agent| agent.agent_kind.as_deref() == Some("claude"))
        .filter_map(|agent| {
            let m = agent.metrics.as_ref()?;
            (m.cache_ttl_secs.is_some() || m.cached_tokens > 0).then_some((agent, m))
        })
        .max_by_key(|(_, m)| {
            let warm = m.cache_expires_at_ms.is_some_and(|exp| exp > now_ms)
                || (m.cache_expires_at_ms.is_none() && m.cache_warm);
            (warm, m.cache_expires_at_ms.unwrap_or(0), m.cached_tokens)
        })
}

/// Picks the open agent with the highest context usage percentage for the Context Health radar.
pub(super) fn highest_context_session(
    agents: &[FlowAgentSummary],
) -> Option<(&FlowAgentSummary, &SessionMetrics)> {
    agents
        .iter()
        .filter_map(|agent| {
            let m = agent.metrics.as_ref()?;
            m.context_percent.map(|pct| (pct, agent, m))
        })
        .max_by_key(|(pct, _, m)| (*pct, m.context_tokens))
        .map(|(_, agent, m)| (agent, m))
}

/// Fraction clamped to `[0.0, 1.0]` converted to integer fill portions `[0..=1000]`.
fn fill_portions(fraction: f32) -> (u16, u16) {
    let filled = (fraction.clamp(0.0, 1.0) * 1000.0).round() as u16;
    (filled, 1000u16.saturating_sub(filled))
}

/// Clean 6px horizontal progress bar matching `.bar` in the Flow v2 prototype.
fn progress_bar<'a>(fraction: f32, color: Color) -> Element<'a, Message> {
    let (filled, rest) = fill_portions(fraction);
    let inner: Element<'a, Message> = if filled == 0 {
        Space::new(Length::Fill, Length::Fixed(6.0)).into()
    } else if rest == 0 {
        container(Space::new(Length::Fill, Length::Fixed(6.0)))
            .width(Length::Fill)
            .height(Length::Fixed(6.0))
            .style(theme::flow_progress_fill(color))
            .into()
    } else {
        row![
            container(Space::new(Length::Fill, Length::Fixed(6.0)))
                .width(Length::FillPortion(filled))
                .height(Length::Fixed(6.0))
                .style(theme::flow_progress_fill(color)),
            Space::new(Length::FillPortion(rest), Length::Fixed(6.0)),
        ]
        .width(Length::Fill)
        .height(Length::Fixed(6.0))
        .into()
    };
    container(inner)
        .width(Length::Fill)
        .height(Length::Fixed(6.0))
        .style(theme::flow_progress_track)
        .into()
}

/// Compact 3-bar signal strength indicator for a [`TaskTier`].
fn tier_bars<'a>(tier: TaskTier, tokens: ThemeTokens) -> Element<'a, Message> {
    let lit = match tier {
        TaskTier::Light => 1,
        TaskTier::Standard => 2,
        TaskTier::Heavy => 3,
    };
    let bar = |height: f32, active: bool| {
        let color = if active {
            tokens.text_secondary
        } else {
            tokens.fg4
        };
        container(Space::new(Length::Fixed(3.0), Length::Fixed(height)))
            .style(theme::flow_kind_bar(color))
    };
    row![
        row![bar(4.0, lit >= 1), bar(6.5, lit >= 2), bar(9.0, lit >= 3)]
            .spacing(2)
            .align_y(Alignment::End),
        text(tr(tier.display_name()))
            .size(12)
            .font(tokens.font_regular())
            .color(tokens.text_secondary),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .into()
}

/// 28x28 rounded brand badge (`sel` bg, 8px radius) matching `.brand` in the Flow v2 prototype.
fn brand_badge<'a>(kind: Option<AgentKind>, tokens: ThemeTokens) -> Element<'a, Message> {
    let icon = kind.map_or(Icon::Agent, icons::agent_icon);
    container(icons::icon(icon, 16.0, tokens.text_primary))
        .width(Length::Fixed(28.0))
        .height(Length::Fixed(28.0))
        .center_x(Length::Fixed(28.0))
        .center_y(Length::Fixed(28.0))
        .style(theme::flow_brand_badge)
        .into()
}

fn agent_status_dot(status: RemoteAgentStatus, finished: bool, tokens: ThemeTokens) -> Color {
    match status {
        RemoteAgentStatus::Running => tokens.accent,
        RemoteAgentStatus::AwaitingApproval => tokens.warning,
        RemoteAgentStatus::AwaitingInput if !finished => tokens.warning,
        RemoteAgentStatus::AwaitingInput | RemoteAgentStatus::Done => tokens.success,
        RemoteAgentStatus::Error => tokens.danger,
        RemoteAgentStatus::Idle => tokens.fg4,
    }
}

fn agent_status_label(status: RemoteAgentStatus, finished: bool) -> &'static str {
    match status {
        RemoteAgentStatus::Running => from_english("Running"),
        RemoteAgentStatus::AwaitingApproval => from_english("Waiting for you"),
        RemoteAgentStatus::AwaitingInput if !finished => from_english("Waiting for you"),
        RemoteAgentStatus::AwaitingInput | RemoteAgentStatus::Done => from_english("Done"),
        RemoteAgentStatus::Error => from_english("Error"),
        RemoteAgentStatus::Idle => from_english("Idle"),
    }
}

fn verdict_label(verdict: Verdict) -> &'static str {
    match verdict {
        Verdict::Approved => from_english("Approved"),
        Verdict::ChangesRequested => from_english("Changes requested"),
        Verdict::Blocked => from_english("Blocked"),
    }
}

/// Padding of a block of the inspector.
fn section(content: Element<'_, Message>) -> Element<'_, Message> {
    container(content)
        .padding([14, 16])
        .width(Length::Fill)
        .into()
}

/// The past-run label above the title of a step.
fn past_line(tag: Element<'_, Message>) -> Element<'_, Message> {
    container(tag)
        .padding(Padding {
            top: 14.0,
            right: 16.0,
            bottom: 0.0,
            left: 16.0,
        })
        .into()
}

/// Ink and background of a line of a patch.
fn diff_colors(line: &str, t: &ThemeTokens) -> (Color, Color) {
    let header = ["+++", "---", "@@", "diff ", "index "];
    if header.iter().any(|start| line.starts_with(start)) {
        (t.text_muted, Color::TRANSPARENT)
    } else if line.starts_with('+') {
        (t.success, t.success_tint)
    } else if line.starts_with('-') {
        (t.danger, t.danger_tint)
    } else {
        (t.text_secondary, Color::TRANSPARENT)
    }
}

fn now_unix_ms(now: DateTime<Utc>) -> u64 {
    u64::try_from(now.timestamp_millis()).unwrap_or(0)
}

fn today_spend_usd(history: &UsageHistory, now: DateTime<Utc>) -> f64 {
    history.totals(Some(start_of_local_day(now)), |_| true).usd
}

impl OrbitApp {
    /// Unified Flow view used by both the desktop Flow screen and remote Flow watchers.
    pub(super) fn flow_view(&self) -> FlowView {
        self.remote_flow_view()
    }

    /// True while the Flow screen is visible and an open agent has a live prompt-cache timer.
    pub(super) fn flow_needs_cache_tick(&self) -> bool {
        if !self.tool_tab_active(ToolTabKind::Orchestrator) {
            return false;
        }
        let now = Utc::now();
        self.agent_usage
            .values()
            .any(|u| u.cache.as_ref().is_some_and(|c| c.is_warm(now)))
    }

    /// Badge color for the Flow icon on the activity rail.
    pub(super) fn flow_activity_badge(&self) -> Option<Color> {
        // Drawn on every frame: skip the run history, the queue and the usage metrics.
        flow_rail_badge(&self.flow_badge_view(), &self.active_tokens)
    }

    /// Whether the inspector has room beside the conversation.
    pub(super) fn flow_inspector_fits(&self) -> bool {
        docks_inspector(self.window_size.width, self.side_layout().main)
    }

    /// Width of the inspector beside the conversation, as the person left it. `None` while it is
    /// closed or a drawer.
    pub(super) fn flow_inspector_width(&self, pane: f32) -> Option<f32> {
        let docked =
            docks_inspector(self.window_size.width, pane) && !self.flow_stream.inspector_closed;
        let chosen = SidePanel::FlowInspector.chosen(self.side_widths);
        docked.then(|| chosen.map_or(INSPECTOR_WIDTH, |w| w.min(inspector_room(pane))))
    }

    /// The Flow screen: conversation, composer and inspector.
    pub(super) fn view_flow_tab(&self) -> Element<'_, Message> {
        let flow = self.flow_view();
        let now = Instant::now();
        let pane = self.side_layout().main;

        // The conversation has the same place in the tree with the inspector docked, over it or
        // closed: a widget that moves there starts again, and would lose its scroll.
        let docked = self.flow_inspector_width(pane);
        let width = docked.map_or(pane, |side| pane - side - 1.0);
        let mut beside = row![self.view_flow_main(&flow, width, now)]
            .width(Length::Fill)
            .height(Length::Fill);
        if let Some(side) = docked {
            beside = beside
                .push(vertical_rule(1).style(theme::hairline_rule))
                .push(self.view_flow_inspector(&flow, side, now));
        }
        let mut layers = stack![beside].width(Length::Fill).height(Length::Fill);
        if !self.flow_inspector_fits() && self.flow_stream.drawer_open {
            let drawer = opaque(
                container(row![
                    vertical_rule(1).style(theme::hairline_rule),
                    self.view_flow_inspector(&flow, INSPECTOR_WIDTH, now),
                ])
                .width(Length::Shrink)
                .height(Length::Fill)
                .style(theme::flow_drawer),
            );
            layers = layers.push(row![horizontal_space(), drawer].height(Length::Fill));
        }
        layers.into()
    }

    fn view_flow_main(&self, flow: &FlowView, width: f32, now: Instant) -> Element<'_, Message> {
        let fit = stream_fit(width);
        let orch = &self.orchestrator;
        let empty = orch.history.is_empty() && orch.queued.is_empty() && orch.phase == Phase::Idle;
        let conversation = if empty {
            self.view_flow_empty()
        } else {
            self.view_flow_stream(fit, now)
        };
        // What floats over the conversation, right above the composer.
        let mut layers = stack![conversation]
            .width(Length::Fill)
            .height(Length::Fill);
        if let Some(jump) = self.view_flow_jump().filter(|_| !empty) {
            layers = layers.push(
                container(jump)
                    .padding(Padding {
                        top: 0.0,
                        right: 20.0,
                        bottom: 12.0,
                        left: 0.0,
                    })
                    .align_right(Length::Fill)
                    .align_bottom(Length::Fill),
            );
        }
        if let Some(menu) = self.view_flow_composer_menu() {
            layers = layers.push(
                container(container(opaque(menu)).max_width(COLUMN_WIDTH + 2.0 * fit.side))
                    .padding(Padding {
                        top: 0.0,
                        right: fit.side,
                        bottom: 4.0,
                        left: fit.side + ((width - 2.0 * fit.side - fit.card) / 2.0).max(0.0),
                    })
                    .align_left(Length::Fill)
                    .align_bottom(Length::Fill),
            );
        }
        column![
            self.view_flow_bar(flow, fit),
            horizontal_rule(1).style(theme::hairline_rule),
            layers,
            horizontal_rule(1).style(theme::hairline_rule),
            self.view_flow_composer(fit),
        ]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    }

    /// First use: what the screen is for and the ways in.
    fn view_flow_empty(&self) -> Element<'_, Message> {
        let tokens = self.active_tokens;
        let action = |icon: Icon, label: &'static str, message: Message| -> Element<'_, Message> {
            button(
                row![
                    icons::icon(icon, 13.0, tokens.text_primary),
                    text(label).size(12).font(tokens.font_medium()),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([7, 12])
            .style(theme::secondary_button)
            .on_press(message)
            .into()
        };
        container(crate::ui::empty_state(
            Icon::Flow,
            from_english("Ready to orchestrate"),
            from_english(
                "Describe a task below to plan steps in parallel, or jump straight into a terminal or agent session.",
            ),
            vec![
                action(Icon::Terminal, from_english("New terminal"), Message::NewTab),
                action(Icon::Agent, from_english("Open agent"), Message::OpenAgentPicker),
            ],
            tokens,
        ))
        .center(Length::Fill)
        .into()
    }

    /// What the agent button and "Models" of the composer open.
    fn view_flow_composer_menu(&self) -> Option<Element<'_, Message>> {
        let tokens = self.active_tokens;
        if self.flow_stream.profile_open
            && self.config.orchestrator_mode == OrchestratorMode::Manual
        {
            return Some(
                container(self.view_orchestrator_profile())
                    .padding(12)
                    .width(Length::Shrink)
                    .style(theme::menu_card)
                    .into(),
            );
        }
        if !self.orchestrator_menu_open {
            return None;
        }
        let providers = self.flow_providers();
        let active =
            resolve_active_provider(&providers, self.config.orchestrator_provider.as_deref())
                .map(|p| p.id.clone());
        let mut list = column![].spacing(2);
        for p in providers.iter().filter(|p| p.available) {
            let on = active.as_ref() == Some(&p.id);
            let mut line = row![
                icons::icon(icons::agent_icon(p.kind), 14.0, tokens.text_primary),
                text(truncate_chars(&p.name, 32))
                    .size(12)
                    .font(tokens.font_medium())
                    .wrapping(Wrapping::None),
                horizontal_space(),
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            if p.custom {
                line = line.push(
                    text(from_english("Custom"))
                        .size(11)
                        .font(tokens.font_regular())
                        .color(tokens.text_muted),
                );
            }
            if on {
                line = line.push(icons::icon(Icon::Check, 12.0, tokens.accent));
            }
            list = list.push(
                button(line)
                    .padding([7, 8])
                    .width(Length::Fill)
                    .style(theme::menu_row)
                    .on_press(Message::OrchestratorProviderSelected(p.id.clone())),
            );
        }
        Some(
            container(
                scrollable(list)
                    .direction(theme::thin_scroll())
                    .style(theme::subtle_scrollbar),
            )
            .padding(4)
            .width(Length::Fixed(280.0))
            .max_height(260.0)
            .style(theme::menu_card)
            .into(),
        )
    }

    /// The field where a run starts, always at hand below the conversation.
    fn view_flow_composer(&self, fit: StreamFit) -> Element<'_, Message> {
        let tokens = self.active_tokens;
        let orch = &self.orchestrator;
        let providers = self.flow_providers();
        let active =
            resolve_active_provider(&providers, self.config.orchestrator_provider.as_deref());
        let can_run = RunnerConfig::resolve(active, PathBuf::from(".")).is_some();
        let mode = self.config.orchestrator_mode;
        let busy = orch.is_active();
        let reviewing = orch.phase == Phase::Review;

        let placeholder = if reviewing {
            from_english("Run or discard the plan above to continue")
        } else if busy {
            from_english("Send a follow-up, it is queued")
        } else {
            from_english("Describe a task to plan and run...")
        };
        let mut input = text_input(placeholder, &orch.task_input)
            .size(13)
            .padding([9, 12])
            .font(tokens.font_regular())
            .style(theme::flow_command_input)
            .width(Length::Fill);
        if !reviewing {
            input = input
                .id(text_input::Id::new(ORCHESTRATOR_INPUT))
                .on_input(Message::OrchestratorTaskInput)
                .on_submit(Message::OrchestratorStart);
        }

        let mut controls = row![].spacing(2).align_y(Alignment::Center);
        for target in [
            OrchestratorMode::Auto,
            OrchestratorMode::Squad,
            OrchestratorMode::Advisor,
            OrchestratorMode::Manual,
        ] {
            let chip = button(
                text(target.display_name())
                    .size(12)
                    .font(tokens.font_medium())
                    .wrapping(Wrapping::None),
            )
            .padding([6, 9])
            .style(theme::flow_preset_button(mode == target))
            .on_press_maybe((!busy).then_some(Message::OrchestratorSetMode(target)));
            controls = controls.push(chip);
        }
        let models = match mode {
            OrchestratorMode::Advisor => Some(Message::OrchestratorOpenSettings),
            OrchestratorMode::Manual => Some(Message::Flow(flow_stream::Msg::ToggleProfile)),
            OrchestratorMode::Auto | OrchestratorMode::Squad => None,
        };
        if let Some(open) = models {
            controls = controls.push(
                button(
                    text(from_english("Models"))
                        .size(12)
                        .font(tokens.font_medium())
                        .color(tokens.accent)
                        .wrapping(Wrapping::None),
                )
                .padding([6, 8])
                .style(theme::chrome_ghost_button)
                .on_press_maybe((!busy).then_some(open)),
            );
        }
        controls = controls
            .push(Space::new(4, 0))
            .push(container(Space::new(1, 16)).style(theme::vertical_separator))
            .push(Space::new(4, 0));
        controls = controls.push(match active {
            Some(p) => Element::from(
                button(
                    row![
                        icons::icon(icons::agent_icon(p.kind), 13.0, tokens.text_secondary),
                        text(truncate_chars(&p.name, if fit.narrow { 18 } else { 24 }))
                            .size(12)
                            .font(tokens.font_medium())
                            .color(tokens.text_secondary)
                            .wrapping(Wrapping::None),
                        icons::icon(Icon::ChevronDown, 11.0, tokens.text_muted),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                )
                .padding([6, 8])
                .style(theme::chrome_ghost_button)
                .on_press(Message::ToggleOrchestratorMenu),
            ),
            None => text(from_english("No agent CLI on PATH"))
                .size(12)
                .font(tokens.font_regular())
                .color(tokens.text_muted)
                .into(),
        });
        let hint: Element<'_, Message> = if fit.narrow {
            horizontal_space().into()
        } else {
            container(
                text(self.flow_mode_hint())
                    .size(11)
                    .font(tokens.font_regular())
                    .color(tokens.text_muted)
                    .wrapping(Wrapping::None),
            )
            .width(Length::Fill)
            .align_x(Alignment::End)
            .clip(true)
            .into()
        };
        let controls = row![controls, hint, self.view_flow_send(can_run)]
            .spacing(10)
            .align_y(Alignment::Center);

        let field = container(column![
            input,
            container(controls)
                .padding(Padding {
                    top: 2.0,
                    right: 8.0,
                    bottom: 8.0,
                    left: 8.0,
                })
                .width(Length::Fill),
        ])
        .width(Length::Fill)
        .style(theme::flow_composer);

        let mut content = column![].spacing(6).width(Length::Fill);
        for note in self.flow_notes(can_run) {
            content = content.push(note);
        }
        // A short window keeps its height for the conversation.
        let gap = if self.window_size.height < 620.0 {
            6.0
        } else {
            12.0
        };
        container(
            container(content.push(field))
                .max_width(COLUMN_WIDTH)
                .width(Length::Fill),
        )
        .padding([gap, fit.side])
        .center_x(Length::Fill)
        .into()
    }

    fn flow_mode_hint(&self) -> String {
        match self.config.orchestrator_mode {
            OrchestratorMode::Auto => {
                from_english("Routes each step by tier, in parallel").to_string()
            }
            OrchestratorMode::Advisor => {
                let s = self.advisor_settings();
                format!(
                    "{} + {}",
                    crate::advisor_settings::entry_label(&s.executor),
                    crate::advisor_settings::entry_label(&s.advisor),
                )
            }
            OrchestratorMode::Manual => from_english("Review the plan before it runs").to_string(),
            OrchestratorMode::Squad => {
                from_english("Agents share the steps and review each other").to_string()
            }
        }
    }

    /// The buttons that start, queue, stop or approve.
    fn view_flow_send(&self, can_run: bool) -> Element<'_, Message> {
        let tokens = self.active_tokens;
        let orch = &self.orchestrator;
        let written = !orch.task_input.trim().is_empty();
        let named = |name: &'static str| {
            text(name)
                .size(12)
                .font(tokens.font_semibold())
                .wrapping(Wrapping::None)
        };
        if orch.phase == Phase::Review {
            return row![
                button(named(from_english("Discard")))
                    .padding([7, 12])
                    .style(theme::secondary_button)
                    .on_press(Message::OrchestratorStop),
                button(named(from_english("Run")))
                    .padding([7, 14])
                    .style(theme::primary_button)
                    .on_press(Message::OrchestratorConfirm),
            ]
            .spacing(6)
            .into();
        }
        if orch.is_active() {
            let stop = icons::icon(Icon::Interrupt, 12.0, tokens.text_primary);
            if !written {
                return button(
                    row![stop, named(from_english("Stop"))]
                        .spacing(6)
                        .align_y(Alignment::Center),
                )
                .padding([7, 12])
                .style(theme::secondary_button)
                .on_press(Message::OrchestratorStop)
                .into();
            }
            let stop = button(container(stop).padding([1, 0]))
                .padding([7, 9])
                .style(theme::secondary_button)
                .on_press(Message::OrchestratorStop);
            return row![
                hinted(stop, from_english("Stop"), tokens),
                button(named(from_english("Queue")))
                    .padding([7, 14])
                    .style(theme::primary_button)
                    .on_press(Message::OrchestratorStart),
            ]
            .spacing(6)
            .into();
        }
        let name = if self.config.orchestrator_mode == OrchestratorMode::Manual {
            from_english("Plan")
        } else {
            from_english("Plan & Run")
        };
        button(named(name))
            .padding([7, 14])
            .style(theme::primary_button)
            .on_press_maybe((can_run && written).then_some(Message::OrchestratorStart))
            .into()
    }

    /// What the next run should know, above the field.
    fn flow_notes(&self, can_run: bool) -> Vec<Element<'_, Message>> {
        let tokens = self.active_tokens;
        let note = |content: String, ink: Color| {
            text(content)
                .size(11)
                .font(tokens.font_regular())
                .color(ink)
        };
        let mut notes: Vec<Element<'_, Message>> = Vec::new();
        let names = super::project_config_ui::linked_names(&self.vault_state);
        if !names.is_empty() {
            let linked = format!("{}: {}", from_english("Reference"), names.join(", "));
            notes.push(
                row![
                    icons::icon(Icon::Link, 11.0, tokens.text_muted),
                    note(linked, tokens.text_muted),
                ]
                .spacing(6)
                .align_y(Alignment::Center)
                .into(),
            );
            if self.config.claude_defaults.skip_permissions {
                let risk = from_english("Unrestricted runs can bypass read-only vault rules.");
                notes.push(note(risk.to_string(), tokens.warning).into());
            }
        }
        if !can_run {
            let missing = from_english(
                "No agent CLI found on PATH. Install claude, codex, or agy to start a Flow.",
            );
            notes.push(note(missing.to_string(), tokens.warning).into());
        }
        notes
    }

    /// Whether the work of the run is in the branch it started from, and the way to send it.
    pub(super) fn view_flow_convergence(&self) -> Option<Element<'_, Message>> {
        let tokens = self.active_tokens;
        let orch = &self.orchestrator;
        let retry = matches!(
            orch.convergence,
            Some(ConvergenceStatus::NeedsAttention { .. })
        );
        let (dot, label) = if orch.is_converging() {
            let label = from_english("Merging the work into the branch of the run...");
            (tokens.accent, label.to_string())
        } else {
            let done = matches!(orch.convergence, Some(ConvergenceStatus::Converged { .. }));
            let dot = if done { tokens.success } else { tokens.warning };
            (dot, orch.convergence_text()?)
        };
        let mut content = row![
            status_dot(dot, 6.0),
            text(label)
                .size(12)
                .font(tokens.font_regular())
                .color(tokens.text_secondary)
                .width(Length::Fill),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        if let Some(branch) = orch.can_converge() {
            let label = if retry {
                from_english("Retry merging into {branch}")
            } else {
                from_english("Merge into {branch}")
            };
            let label = orbit_core::i18n::fill(label, &[("branch", &truncate_chars(branch, 32))]);
            content = content.push(
                button(text(label).size(12).font(tokens.font_medium()))
                    .padding([4, 10])
                    .style(theme::secondary_button)
                    .on_press(Message::OrchestratorConverge),
            );
        }
        Some(content.into())
    }

    fn view_flow_agent_card(&self, agent: &FlowAgentSummary) -> Element<'_, Message> {
        let tokens = self.active_tokens;
        let kind = agent.agent_kind.as_deref().and_then(AgentKind::from_id);
        let dot = agent_status_dot(agent.status, agent.finished, tokens);
        let status_text = agent_status_label(agent.status, agent.finished);
        let sid = agent.session_id.parse::<SessionId>().ok();

        let meta = match &agent.metrics {
            Some(m) => {
                let mut parts = Vec::new();
                if let Some(pct) = m.context_percent {
                    parts.push(format!("{pct}% ctx"));
                }
                if m.cost_micros > 0 {
                    parts.push(format_cost_micros(m.cost_micros));
                }
                if parts.is_empty() {
                    status_text.to_string()
                } else {
                    parts.join(" · ")
                }
            }
            None => status_text.to_string(),
        };

        let body = row![
            brand_badge(kind, tokens),
            column![
                text(truncate_chars(&agent.title, 28))
                    .size(13)
                    .font(tokens.font_semibold())
                    .color(tokens.text_primary)
                    .wrapping(Wrapping::None),
                text(meta)
                    .size(12)
                    .font(crate::terminal::FONT_REGULAR)
                    .color(tokens.text_muted)
                    .wrapping(Wrapping::None),
            ]
            .spacing(2)
            .width(Length::Fill),
            container(Space::new(7, 7)).style(theme::status_dot(dot, 7.0)),
        ]
        .spacing(10)
        .align_y(Alignment::Center);

        let needs_you = matches!(
            agent.status,
            RemoteAgentStatus::AwaitingApproval | RemoteAgentStatus::AwaitingInput
        ) && !agent.finished;

        button(body)
            .padding([11, 12])
            .width(Length::Fill)
            .style(theme::flow_overview_card(needs_you))
            .on_press_maybe(sid.map(Message::FlowFocusSession))
            .into()
    }

    // -------------------------------------------------------------------------
    // Inspector: Step | Economy | Cache | Context | Spend
    // -------------------------------------------------------------------------

    /// The run and the past record the inspector talks about.
    fn inspected_run(&self) -> (&OrchestratorState, Option<&OrchestratorRunRecord>) {
        let past = self.flow_stream.past_step().and_then(|(id, state)| {
            let rec = self.orchestrator.history.iter().find(|r| r.id == id)?;
            Some((state, Some(rec)))
        });
        past.unwrap_or((&self.orchestrator, None))
    }

    fn view_flow_inspector(
        &self,
        flow: &FlowView,
        width: f32,
        now: Instant,
    ) -> Element<'_, Message> {
        let tokens = self.active_tokens;
        let tab = self.orchestrator.inspector_tab;
        let segment = |label: &'static str, target: FlowInspectorTab| {
            let active = tab == target;
            button(
                text(label)
                    .size(11)
                    .font(tokens.font_medium())
                    .wrapping(Wrapping::None),
            )
            .padding([5, 6])
            .style(theme::settings_segment_button(active))
            .on_press(Message::FlowInspectorTab(target))
        };
        let tabs = container(row![
            segment(from_english("Step"), FlowInspectorTab::Step),
            segment(from_english("Economy"), FlowInspectorTab::Economy),
            segment(from_english("Cache"), FlowInspectorTab::Cache),
            segment(from_english("Context"), FlowInspectorTab::Context),
            segment(from_english("Spend"), FlowInspectorTab::Spend),
        ])
        .padding(2)
        .style(theme::settings_segment_track);
        let close = button(icons::icon(Icon::Close, 12.0, tokens.text_secondary))
            .padding(7)
            .style(theme::chrome_ghost_button)
            .on_press(Message::Flow(flow_stream::Msg::ToggleInspector));
        let header = container(
            row![
                container(tabs).width(Length::Fill).clip(true),
                hinted(close, from_english("Close inspector"), tokens),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        )
        .padding([7, 10])
        .width(Length::Fill);

        let now_utc = Utc::now();
        let now_ms = now_unix_ms(now_utc);
        let mut body = column![].width(Length::Fill);
        // Who waits for the person comes first, whatever is on screen. The step tab shows the
        // one of its own step.
        let shown_in_step = |item: &FlowAttentionItem| {
            tab == FlowInspectorTab::Step
                && self.flow_stream.past_step().is_none()
                && item.node_id.is_some()
                && item.node_id == self.orchestrator.selected
        };
        let mut waiting = flow
            .attention
            .iter()
            .filter(|item| !shown_in_step(item))
            .take(4)
            .peekable();
        if waiting.peek().is_some() {
            let mut asks = column![text(from_english("Needs you"))
                .size(12)
                .font(tokens.font_medium())
                .color(tokens.text_muted)]
            .spacing(8);
            for item in waiting {
                asks = asks.push(self.view_flow_attention_card(item));
            }
            body = body
                .push(section(asks.into()))
                .push(horizontal_rule(1).style(theme::hairline_rule));
        }
        body = match tab {
            FlowInspectorTab::Step => body.push(self.view_flow_step_inspector(flow, now)),
            FlowInspectorTab::Economy => {
                body = body.push(section(self.view_flow_economy()));
                match self.view_flow_prompt_queue(flow) {
                    Some(queue) => body
                        .push(horizontal_rule(1).style(theme::hairline_rule))
                        .push(section(queue)),
                    None => body,
                }
            }
            FlowInspectorTab::Cache => {
                body.push(section(self.view_flow_cache_section(flow, now_ms)))
            }
            FlowInspectorTab::Context => {
                body = body.push(section(self.view_flow_context_section(flow)));
                match self.view_flow_open_agents(flow) {
                    Some(agents) => body
                        .push(horizontal_rule(1).style(theme::hairline_rule))
                        .push(section(agents)),
                    None => body,
                }
            }
            FlowInspectorTab::Spend => {
                body.push(section(self.view_flow_spend_section(flow, now_utc)))
            }
        };

        column![
            header,
            horizontal_rule(1).style(theme::hairline_rule),
            scrollable(body)
                .width(Length::Fill)
                .height(Length::Fill)
                .direction(theme::thin_scroll())
                .style(theme::subtle_scrollbar),
        ]
        .width(Length::Fixed(width))
        .height(Length::Fill)
        .into()
    }

    /// Cost of the run in the inspector, by step. Only what the agents reported.
    fn view_flow_economy(&self) -> Element<'_, Message> {
        let tokens = self.active_tokens;
        let (orch, past) = self.inspected_run();
        let mut col = column![].spacing(8);
        let title = if let Some(rec) = past {
            col = col.push(self.view_past_tag(rec));
            from_english("Past run")
        } else {
            from_english("This run")
        };
        col = col.push(
            text(title)
                .size(12)
                .font(tokens.font_medium())
                .color(tokens.text_muted),
        );
        let Some(rec) = past.cloned().or_else(|| orch.to_record()) else {
            return col
                .push(
                    text(from_english(
                        "The cost of a run shows up once it has a plan.",
                    ))
                    .size(12)
                    .font(tokens.font_regular())
                    .color(tokens.text_muted),
                )
                .into();
        };
        let total = rec.cost_micros();
        if total == 0 {
            return col
                .push(
                    text(from_english("The agents of this run reported no cost."))
                        .size(12)
                        .font(tokens.font_regular())
                        .color(tokens.text_muted),
                )
                .into();
        }
        col = col.push(
            text(format_cost_micros(total))
                .size(22)
                .font(tokens.font_semibold())
                .color(tokens.text_primary),
        );
        let line = |name: String, cost: String| {
            row![
                text(name)
                    .size(12)
                    .font(tokens.font_regular())
                    .color(tokens.text_secondary)
                    .width(Length::Fill),
                text(cost)
                    .size(12)
                    .font(tokens.font_regular())
                    .color(tokens.text_primary),
            ]
            .spacing(8)
        };
        let mut steps = 0;
        for step in &rec.subtasks {
            let cost = step.usage.and_then(|u| u.cost_usd).map(usd_to_micros);
            if let Some(cost) = cost.filter(|c| *c > 0) {
                steps += cost;
                let model = crate::orchestrator_ui::short_model(&step.model);
                col = col.push(line(
                    format!("{} · {model}", step.title),
                    format_cost_micros(cost),
                ));
            }
        }
        // Advisor role comparison when the run uses Advisor mode.
        if orch.is_advisor() {
            let advisor = orch.usage_for(Role::Advisor).cost_usd.map(usd_to_micros);
            if let Some(cost) = advisor.filter(|c| *c > 0) {
                steps += cost;
                let name = from_english("Advisor").to_string();
                col = col.push(line(name, format_cost_micros(cost)));
            }
            let (used, limit) = orch.advisor_budget();
            col = col.push(line(
                from_english("Advisor calls").to_string(),
                format!("{used} {} {limit}", from_english("of")),
            ));
        }
        if total > steps {
            let name = from_english("Planning and wrap-up").to_string();
            col = col.push(line(name, format_cost_micros(total - steps)));
        }
        col.push(self.estimate_note()).into()
    }

    fn estimate_note(&self) -> Element<'_, Message> {
        text(from_english(
            "Estimated from API pricing, not your invoice.",
        ))
        .size(11)
        .font(self.active_tokens.font_regular())
        .color(self.active_tokens.text_muted)
        .into()
    }

    /// Prompts that wait in the queue of the agents, if any.
    fn view_flow_prompt_queue(&self, flow: &FlowView) -> Option<Element<'_, Message>> {
        let tokens = self.active_tokens;
        if flow.queue.is_empty() {
            return None;
        }
        let mut q_col = column![row![
            text(from_english("Prompt queue"))
                .size(12)
                .font(tokens.font_medium())
                .color(tokens.text_muted),
            horizontal_space(),
            button(
                text(from_english("Open"))
                    .size(11)
                    .font(tokens.font_medium())
                    .color(tokens.accent),
            )
            .padding([2, 6])
            .style(theme::chrome_ghost_button)
            .on_press(Message::QueueOpen),
        ]
        .align_y(Alignment::Center)]
        .spacing(6);
        for item in flow.queue.iter().take(4) {
            let dot = match item.state {
                FlowQueueState::Running => tokens.accent,
                FlowQueueState::Waiting => tokens.fg4,
                FlowQueueState::Stopped => tokens.warning,
                FlowQueueState::Unknown => tokens.fg4,
            };
            q_col = q_col.push(
                row![
                    container(Space::new(6, 6)).style(theme::status_dot(dot, 6.0)),
                    text(truncate_chars(&item.text, 34))
                        .size(12)
                        .font(tokens.font_regular())
                        .color(tokens.text_secondary)
                        .wrapping(Wrapping::None),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
        Some(q_col.into())
    }

    /// Agents open in the tabs. A click goes to one.
    fn view_flow_open_agents(&self, flow: &FlowView) -> Option<Element<'_, Message>> {
        let tokens = self.active_tokens;
        if flow.agents.is_empty() {
            return None;
        }
        let mut cards = column![text(from_english("Open agents"))
            .size(12)
            .font(tokens.font_medium())
            .color(tokens.text_muted)]
        .spacing(8);
        for agent in &flow.agents {
            cards = cards.push(self.view_flow_agent_card(agent));
        }
        Some(cards.into())
    }

    /// Says that what is on screen belongs to a run that ended.
    fn view_past_tag(&self, rec: &OrchestratorRunRecord) -> Element<'_, Message> {
        let name = from_english("Past run");
        let label = match flow_stream::started_label(rec) {
            Some(at) => format!("{name} · {at}"),
            None => name.to_string(),
        };
        flow_stream::tag(Icon::History, label, self.active_tokens)
    }

    fn view_flow_attention_card(&self, item: &FlowAttentionItem) -> Element<'_, Message> {
        let tokens = self.active_tokens;

        // Match live pending hook asks so 1-click Approve/Deny resolves directly.
        if matches!(
            item.kind,
            FlowAttentionKind::Approval | FlowAttentionKind::Question | FlowAttentionKind::Plan
        ) {
            if let Some(pending) = self
                .approvals
                .pending
                .iter()
                .find(|p| p.id.to_string() == item.id)
            {
                let kind = self.session_active_agent(pending.session);
                let wants = agent_hooks::wants(&pending.ask);
                let subtitle = kind.map(short_provider_name).unwrap_or("Agent").to_string();
                let header = row![
                    brand_badge(kind, tokens),
                    column![
                        text(truncate_chars(&item.title, 26))
                            .size(13)
                            .font(tokens.font_semibold())
                            .color(tokens.text_primary)
                            .wrapping(Wrapping::None),
                        text(truncate_chars(&format!("{subtitle} · {wants}"), 30))
                            .size(11)
                            .font(tokens.font_regular())
                            .color(tokens.text_muted)
                            .wrapping(Wrapping::None),
                    ]
                    .spacing(1)
                    .width(Length::Fill),
                ]
                .spacing(9)
                .align_y(Alignment::Center);

                // Same body as the corner card: the whole request, and no approval when it
                // does not fit.
                let body = self.ask_body(pending, ASK_LINE_CHARS);

                return container(column![header, body].spacing(9))
                    .padding(12)
                    .width(Length::Fill)
                    .style(theme::flow_ask_card)
                    .into();
            }
        }

        // Non-hook attention items: RunPlan, BlockedNode, WaitingAgent.
        let (subtitle, actions): (&str, Element<'_, Message>) = match item.kind {
            FlowAttentionKind::RunPlan => (
                from_english("Plan awaiting review"),
                row![
                    button(
                        container(
                            text(from_english("Discard"))
                                .size(12)
                                .font(tokens.font_medium()),
                        )
                        .width(Length::Fill)
                        .center_x(Length::Fill),
                    )
                    .width(Length::Fill)
                    .padding([6, 10])
                    .style(theme::secondary_button)
                    .on_press(Message::OrchestratorStop),
                    button(
                        container(
                            text(from_english("Run"))
                                .size(12)
                                .font(tokens.font_semibold()),
                        )
                        .width(Length::Fill)
                        .center_x(Length::Fill),
                    )
                    .width(Length::Fill)
                    .padding([6, 10])
                    .style(theme::primary_button)
                    .on_press(Message::OrchestratorConfirm),
                ]
                .spacing(6)
                .into(),
            ),
            FlowAttentionKind::BlockedNode => {
                let node_id = item.node_id.clone();
                (
                    from_english("Step blocked"),
                    button(
                        container(
                            text(from_english("Inspect step"))
                                .size(12)
                                .font(tokens.font_semibold()),
                        )
                        .width(Length::Fill)
                        .center_x(Length::Fill),
                    )
                    .width(Length::Fill)
                    .padding([6, 10])
                    .style(theme::primary_button)
                    .on_press_maybe(node_id.map(Message::OrchestratorSelect))
                    .into(),
                )
            }
            _ => {
                let sid = item
                    .session_id
                    .as_deref()
                    .and_then(|s| s.parse::<SessionId>().ok());
                (
                    from_english("Waiting for reply"),
                    button(
                        container(
                            text(from_english("Open session"))
                                .size(12)
                                .font(tokens.font_semibold()),
                        )
                        .width(Length::Fill)
                        .center_x(Length::Fill),
                    )
                    .width(Length::Fill)
                    .padding([6, 10])
                    .style(theme::primary_button)
                    .on_press_maybe(sid.map(Message::FlowFocusSession))
                    .into(),
                )
            }
        };

        let mut card = column![row![
            brand_badge(None, tokens),
            column![
                text(truncate_chars(&item.title, 26))
                    .size(13)
                    .font(tokens.font_semibold())
                    .color(tokens.text_primary)
                    .wrapping(Wrapping::None),
                text(subtitle)
                    .size(11)
                    .font(tokens.font_regular())
                    .color(tokens.text_muted),
            ]
            .spacing(1)
            .width(Length::Fill),
        ]
        .spacing(9)
        .align_y(Alignment::Center)]
        .spacing(9);

        if !item.detail.is_empty() {
            card = card.push(
                container(
                    text(truncate_chars(&item.detail, 120))
                        .size(12)
                        .font(crate::terminal::FONT_REGULAR)
                        .color(tokens.text_primary),
                )
                .padding([7, 9])
                .width(Length::Fill)
                .style(theme::flow_code_box),
            );
        }
        card = card.push(actions);

        container(card)
            .padding(12)
            .width(Length::Fill)
            .style(theme::flow_ask_card)
            .into()
    }

    fn view_flow_cache_section(&self, flow: &FlowView, now_ms: u64) -> Element<'_, Message> {
        let tokens = self.active_tokens;
        let Some((agent, metrics)) = primary_cache_session(&flow.agents, now_ms) else {
            return column![
                row![
                    text(from_english("Claude Prompt Cache"))
                        .size(12)
                        .font(tokens.font_medium())
                        .color(tokens.text_muted),
                    horizontal_space(),
                    text(from_english("idle"))
                        .size(12)
                        .font(tokens.font_medium())
                        .color(tokens.text_muted),
                ]
                .align_y(Alignment::Center),
                text("--")
                    .size(22)
                    .font(tokens.font_semibold())
                    .color(tokens.text_muted),
                progress_bar(0.0, tokens.fg4),
                text(from_english(
                    "Open a Claude session to track prompt cache warmth and TTL.",
                ))
                .size(12)
                .font(tokens.font_regular())
                .color(tokens.text_muted),
            ]
            .spacing(8)
            .into();
        };

        let ttl_secs = metrics.cache_ttl_secs.unwrap_or(300).max(1) as u64;
        let countdown = metrics
            .cache_expires_at_ms
            .and_then(|exp| format_countdown(exp, now_ms));

        let (pill_label, pill_color, big_text, fraction) = match countdown {
            Some((rem, label)) if rem <= CACHE_COOLING_SECS => (
                from_english("cooling"),
                tokens.warning,
                label,
                rem as f32 / ttl_secs as f32,
            ),
            Some((rem, label)) => (
                from_english("warm"),
                tokens.success,
                label,
                rem as f32 / ttl_secs as f32,
            ),
            None => (
                from_english("cold"),
                tokens.text_muted,
                from_english("Cold").to_string(),
                0.0,
            ),
        };

        let detail = if metrics.cached_tokens > 0 {
            format!(
                "{} · {} cached tokens. {}",
                truncate_chars(&agent.title, 18),
                agent_usage::compact_count(metrics.cached_tokens),
                from_english(
                    "Replying before it hits zero reuses the context you already paid for."
                )
            )
        } else {
            from_english("Replying before it hits zero reuses the context you already paid for.")
                .to_string()
        };

        column![
            row![
                text(from_english("Claude Prompt Cache"))
                    .size(12)
                    .font(tokens.font_medium())
                    .color(tokens.text_muted),
                horizontal_space(),
                row![
                    container(Space::new(6, 6)).style(theme::status_dot(pill_color, 6.0)),
                    text(pill_label)
                        .size(12)
                        .font(tokens.font_medium())
                        .color(pill_color),
                ]
                .spacing(5)
                .align_y(Alignment::Center),
            ]
            .align_y(Alignment::Center),
            text(big_text)
                .size(22)
                .font(tokens.font_semibold())
                .color(tokens.text_primary),
            progress_bar(
                fraction,
                if pill_color == tokens.warning {
                    tokens.warning
                } else {
                    tokens.accent
                }
            ),
            text(detail)
                .size(12)
                .font(tokens.font_regular())
                .color(tokens.text_muted),
        ]
        .spacing(8)
        .into()
    }

    fn view_flow_context_section(&self, flow: &FlowView) -> Element<'_, Message> {
        let tokens = self.active_tokens;
        let Some((agent, metrics)) = highest_context_session(&flow.agents) else {
            return column![
                row![
                    text(from_english("Context Health"))
                        .size(12)
                        .font(tokens.font_medium())
                        .color(tokens.text_muted),
                    horizontal_space(),
                    text(from_english("idle"))
                        .size(12)
                        .font(tokens.font_medium())
                        .color(tokens.text_muted),
                ]
                .align_y(Alignment::Center),
                text("--")
                    .size(22)
                    .font(tokens.font_semibold())
                    .color(tokens.text_muted),
                progress_bar(0.0, tokens.fg4),
                text(from_english(
                    "Context window usage appears once an agent replies.",
                ))
                .size(12)
                .font(tokens.font_regular())
                .color(tokens.text_muted),
            ]
            .spacing(8)
            .into();
        };

        let pct = metrics.context_percent.unwrap_or(0);
        let (pill_label, pill_color, bar_color) = match metrics.context_alert {
            Some(ContextAlertLevel::Critical) => {
                (from_english("critical"), tokens.danger, tokens.danger)
            }
            Some(ContextAlertLevel::Advisory) => {
                (from_english("advisory"), tokens.warning, tokens.warning)
            }
            _ => (from_english("light"), tokens.success, tokens.success),
        };

        let sid = agent.session_id.parse::<SessionId>().ok();
        let kind = agent.agent_kind.as_deref().and_then(AgentKind::from_id);
        let can_compact = sid.is_some() && !matches!(kind, Some(AgentKind::Agy));

        let usage_detail = if metrics.context_limit > 0 {
            format!(
                "{} · {} / {} tokens",
                truncate_chars(&agent.title, 18),
                agent_usage::compact_count(metrics.context_tokens),
                agent_usage::compact_count(metrics.context_limit),
            )
        } else {
            truncate_chars(&agent.title, 26)
        };

        let mut actions = row![].spacing(6);
        if let Some(sid) = sid {
            if can_compact {
                actions = actions.push(
                    button(
                        text(from_english("Compact"))
                            .size(12)
                            .font(tokens.font_medium()),
                    )
                    .padding([5, 10])
                    .style(theme::secondary_button)
                    .on_press(Message::ContextGuard(
                        context_guard::Msg::CompactSession(sid),
                    )),
                );
            }
            actions = actions.push(
                button(
                    text(from_english("Continue clean"))
                        .size(12)
                        .font(tokens.font_medium()),
                )
                .padding([5, 10])
                .style(theme::secondary_button)
                .on_press(Message::ContextGuard(
                    context_guard::Msg::ContinueClean(sid),
                )),
            );
        }

        column![
            row![
                text(from_english("Context Health"))
                    .size(12)
                    .font(tokens.font_medium())
                    .color(tokens.text_muted),
                horizontal_space(),
                text(pill_label)
                    .size(12)
                    .font(tokens.font_medium())
                    .color(pill_color),
            ]
            .align_y(Alignment::Center),
            row![
                text(format!("{pct}%"))
                    .size(22)
                    .font(tokens.font_semibold())
                    .color(tokens.text_primary),
                text(from_english("of window"))
                    .size(12)
                    .font(tokens.font_regular())
                    .color(tokens.text_muted),
            ]
            .spacing(6)
            .align_y(Alignment::End),
            progress_bar(pct as f32 / 100.0, bar_color),
            text(usage_detail)
                .size(12)
                .font(tokens.font_regular())
                .color(tokens.text_muted),
            actions,
        ]
        .spacing(8)
        .into()
    }

    fn view_flow_spend_section(
        &self,
        flow: &FlowView,
        now_utc: DateTime<Utc>,
    ) -> Element<'_, Message> {
        let tokens = self.active_tokens;
        let orch = &self.orchestrator;
        let today = today_spend_usd(&self.usage_history, now_utc);
        let run_cost = orch.displayed_summary().map_or(0, |r| r.cost_micros);

        let mut col = column![
            row![
                text(from_english("Spend & Usage"))
                    .size(12)
                    .font(tokens.font_medium())
                    .color(tokens.text_muted),
                horizontal_space(),
                button(
                    text(from_english("Report"))
                        .size(11)
                        .font(tokens.font_medium())
                        .color(tokens.accent),
                )
                .padding([2, 6])
                .style(theme::chrome_ghost_button)
                .on_press(Message::CostsOpen),
            ]
            .align_y(Alignment::Center),
            row![
                text(format!("${today:.2}"))
                    .size(22)
                    .font(tokens.font_semibold())
                    .color(tokens.text_primary),
                text(from_english("today"))
                    .size(12)
                    .font(tokens.font_regular())
                    .color(tokens.text_muted),
            ]
            .spacing(6)
            .align_y(Alignment::End),
        ]
        .spacing(8);

        if run_cost > 0 {
            col = col.push(
                row![
                    text(from_english("This Flow"))
                        .size(12)
                        .font(tokens.font_regular())
                        .color(tokens.text_secondary)
                        .width(Length::Fixed(78.0)),
                    progress_bar(1.0, tokens.accent),
                    text(format_cost_micros(run_cost))
                        .size(12)
                        .font(crate::terminal::FONT_REGULAR)
                        .color(tokens.text_secondary),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }

        {
            // Show per-agent cost bars for open agents that report cost.
            let mut priced: Vec<(&str, u64)> = flow
                .agents
                .iter()
                .filter_map(|a| {
                    let cost = a.metrics.as_ref()?.cost_micros;
                    (cost > 0).then_some((a.title.as_str(), cost))
                })
                .collect();
            priced.sort_by_key(|(_, cost)| std::cmp::Reverse(*cost));
            if let Some(&(_, max_cost)) = priced.first() {
                for (title, cost) in priced.into_iter().take(3) {
                    col = col.push(
                        row![
                            text(truncate_chars(title, 11))
                                .size(12)
                                .font(tokens.font_regular())
                                .color(tokens.text_secondary)
                                .width(Length::Fixed(78.0))
                                .wrapping(Wrapping::None),
                            progress_bar(cost as f32 / max_cost as f32, tokens.accent),
                            text(format_cost_micros(cost))
                                .size(12)
                                .font(crate::terminal::FONT_REGULAR)
                                .color(tokens.text_secondary),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    );
                }
            }
        }

        // Only the runs whose agents reported a cost.
        let priced: Vec<&OrchestratorRunRecord> = orch
            .history
            .iter()
            .filter(|rec| rec.cost_micros() > 0)
            .collect();
        if !priced.is_empty() {
            col = col.push(
                text(from_english("By run"))
                    .size(12)
                    .font(tokens.font_medium())
                    .color(tokens.text_muted),
            );
        }
        for rec in priced.into_iter().take(12) {
            let when = flow_stream::started_label(rec).unwrap_or_default();
            col = col.push(
                row![
                    column![
                        text(truncate_chars(rec.task.lines().next().unwrap_or(""), 34))
                            .size(12)
                            .font(tokens.font_regular())
                            .color(tokens.text_secondary)
                            .wrapping(Wrapping::None),
                        text(when)
                            .size(11)
                            .font(tokens.font_regular())
                            .color(tokens.text_muted),
                    ]
                    .width(Length::Fill)
                    .clip(true),
                    text(format_cost_micros(rec.cost_micros()))
                        .size(12)
                        .font(tokens.font_regular())
                        .color(tokens.text_primary),
                ]
                .spacing(8),
            );
        }

        col.push(self.estimate_note()).into()
    }

    fn view_flow_step_inspector(&self, flow: &FlowView, now: Instant) -> Element<'_, Message> {
        let tokens = self.active_tokens;
        let (orch, past) = self.inspected_run();

        if let Some(id) = orch
            .selected
            .as_deref()
            .filter(|id| orch.advisor_call(id).is_some())
        {
            return self.view_flow_advisor_step(id, orch, past, now);
        }

        let (Some(run), Some(sub)) = (orch.selected_run(), orch.selected_subtask()) else {
            return container(
                column![
                    text(from_english("No step selected"))
                        .size(13)
                        .font(tokens.font_medium())
                        .color(tokens.text_secondary),
                    text(from_english(
                        "Click a step of any run to see its model, worktree, diff and latest output.",
                    ))
                    .size(12)
                    .font(tokens.font_regular())
                    .color(tokens.text_muted),
                ]
                .spacing(6),
            )
            .padding([18, 16])
            .width(Length::Fill)
            .into();
        };

        let kind = orch.subtask_agent_kind(&sub.id, sub.tier);
        let flow_node: Option<FlowNodeSummary> = orch
            .displayed_summary()
            .and_then(|s| s.nodes.into_iter().find(|n| n.id == sub.id));

        let kv = |k: &'static str, v: String, mono: bool| -> Element<'_, Message> {
            row![
                text(k)
                    .size(12)
                    .font(tokens.font_regular())
                    .color(tokens.text_muted)
                    .width(Length::Fixed(84.0)),
                text(v)
                    .size(13)
                    .font(if mono {
                        crate::terminal::FONT_REGULAR
                    } else {
                        tokens.font_regular()
                    })
                    .color(tokens.text_primary),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .into()
        };

        // Header section: brand badge + title + provider + status dot.
        let header = container(
            row![
                brand_badge(Some(kind), tokens),
                column![
                    text(run.title.clone())
                        .size(15)
                        .font(tokens.font_semibold())
                        .color(tokens.text_primary),
                    text(orch.short_name_of(kind))
                        .size(12)
                        .font(tokens.font_regular())
                        .color(tokens.text_muted),
                ]
                .spacing(2)
                .width(Length::Fill),
                container(Space::new(7, 7))
                    .style(theme::status_dot(state_color(run.state, &tokens), 7.0)),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        )
        .padding([14, 16])
        .width(Length::Fill);

        let mut sections = column![].width(Length::Fill);
        if let Some(rec) = past {
            sections = sections.push(past_line(self.view_past_tag(rec)));
        }
        sections = sections
            .push(header)
            .push(horizontal_rule(1).style(theme::hairline_rule));

        // Attention callout if this node is blocked in `FlowView.attention`.
        if let Some(att) = flow
            .attention
            .iter()
            .filter(|_| past.is_none())
            .find(|a| a.node_id.as_deref() == Some(sub.id.as_str()))
        {
            sections = sections
                .push(
                    container(self.view_flow_attention_card(att))
                        .padding([12, 16])
                        .width(Length::Fill),
                )
                .push(horizontal_rule(1).style(theme::hairline_rule));
        }

        // Key-value details section.
        let mut status = tr(run.state.display_name()).to_string();
        if let Some(code) = run.exit_code {
            status.push_str(&format!(" (exit {code})"));
        }
        let duration = run
            .elapsed(now)
            .map_or("-".to_string(), orbit_core::format_duration);

        let editable =
            orch.phase == Phase::Review && orch.cfg.as_ref().is_some_and(|c| c.manual.is_some());

        let mut details = column![kv(from_english("Status"), status, false)].spacing(8);
        if editable {
            let cfg = orch.cfg.as_ref();
            let (resolved_kind, model) = cfg.map_or(
                (
                    AgentKind::Claude,
                    orbit_core::model_for(AgentKind::Claude, sub.tier),
                ),
                |c| c.resolve_model(&sub.id, sub.tier),
            );
            let sid = sub.id.clone();
            let sid2 = sub.id.clone();
            let label = |k: &'static str| {
                text(k)
                    .size(12)
                    .font(tokens.font_regular())
                    .color(tokens.text_muted)
                    .width(Length::Fixed(84.0))
            };
            let provider_pick = pick_list(
                self.manual_provider_picks(),
                Some(ProviderPick {
                    kind: resolved_kind,
                    name: cfg
                        .map_or(resolved_kind.display_name(), |c| c.name_of(resolved_kind))
                        .to_string(),
                }),
                move |p| Message::OrchestratorOverrideProvider(sid.clone(), p),
            )
            .text_size(12)
            .padding([5, 8])
            .width(Length::Fill)
            .style(theme::settings_pick_list);
            let model_pick = pick_list(
                orbit_core::model_options(resolved_kind),
                Some(model),
                move |m| Message::OrchestratorOverrideModel(sid2.clone(), m),
            )
            .text_size(12)
            .padding([5, 8])
            .width(Length::Fill)
            .style(theme::settings_pick_list);
            details = details
                .push(row![label(from_english("Agent")), provider_pick].align_y(Alignment::Center))
                .push(row![label(from_english("Model")), model_pick].align_y(Alignment::Center));
            if orch
                .cfg
                .as_ref()
                .and_then(|c| c.override_for(&sub.id))
                .is_some()
            {
                details = details.push(
                    button(
                        text(from_english("Restore profile default"))
                            .size(12)
                            .font(tokens.font_medium()),
                    )
                    .padding([5, 10])
                    .style(theme::sel_button)
                    .on_press(Message::OrchestratorOverrideClear(sub.id.clone())),
                );
            }
        } else {
            details = details
                .push(kv(
                    from_english("Agent"),
                    orch.subtask_provider_name(&sub.id, sub.tier),
                    false,
                ))
                .push(kv(
                    from_english("Model"),
                    orch.model_label(&sub.id, sub.tier),
                    true,
                ));
        }

        details = details
            .push(
                row![
                    text(from_english("Tier"))
                        .size(12)
                        .font(tokens.font_regular())
                        .color(tokens.text_muted)
                        .width(Length::Fixed(84.0)),
                    tier_bars(sub.tier, tokens),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .push(kv(
                from_english("Worktree"),
                if sub.changes_code {
                    from_english("isolated git worktree").to_string()
                } else {
                    from_english("main (read-only)").to_string()
                },
                true,
            ))
            .push(kv(from_english("Duration"), duration, true));

        if let Some(node) = &flow_node {
            if node.cost_micros > 0 {
                details = details.push(kv(
                    from_english("Cost"),
                    format_cost_micros(node.cost_micros),
                    true,
                ));
            }
            if node.files_changed > 0 || node.additions > 0 || node.deletions > 0 {
                details = details.push(kv(
                    from_english("Diff"),
                    format!(
                        "{} {} · +{} -{}",
                        node.files_changed,
                        if node.files_changed == 1 {
                            from_english("file")
                        } else {
                            from_english("files")
                        },
                        node.additions,
                        node.deletions
                    ),
                    true,
                ));
            }
            if let Some(commit) = &node.commit {
                details = details.push(kv(
                    from_english("Commit"),
                    commit.chars().take(10).collect(),
                    true,
                ));
            }
            if let Some(passed) = node.tests_passed {
                details = details.push(kv(
                    from_english("Tests"),
                    if passed {
                        from_english("Passed").to_string()
                    } else {
                        from_english("Failed").to_string()
                    },
                    false,
                ));
            }
            if let Some(verdict) = node.verdict {
                details = details.push(kv(
                    from_english("Verdict"),
                    verdict_label(verdict).to_string(),
                    false,
                ));
            }
        }

        if !orch.usage_of(&sub.id).is_empty() {
            details = details.push(kv(
                from_english("Usage"),
                usage_label(orch.usage_of(&sub.id)),
                false,
            ));
        }

        let deps = orch.dependency_titles(&sub.id);
        if !deps.is_empty() {
            details = details.push(kv(from_english("Depends on"), deps.join(", "), false));
        }
        let attempts = orch.attempt_count(&sub.id);
        if attempts > 1 {
            details = details.push(kv(from_english("Attempts"), attempts.to_string(), false));
        }

        sections = sections
            .push(container(details).padding([14, 16]).width(Length::Fill))
            .push(horizontal_rule(1).style(theme::hairline_rule));

        // Why this model section.
        let reason = if orch.is_advisor() {
            from_english("Advisor mode: every step runs on the configured executor.").to_string()
        } else if sub.reason.trim().is_empty() {
            from_english("Tier {tier} set by the planner.")
                .replace("{tier}", tr(sub.tier.display_name()))
        } else {
            sub.reason.clone()
        };
        sections = sections
            .push(
                container(
                    column![
                        text(from_english("Why this model"))
                            .size(12)
                            .font(tokens.font_medium())
                            .color(tokens.text_muted),
                        text(reason)
                            .size(13)
                            .font(tokens.font_regular())
                            .color(tokens.text_secondary),
                    ]
                    .spacing(6),
                )
                .padding([14, 16])
                .width(Length::Fill),
            )
            .push(horizontal_rule(1).style(theme::hairline_rule));

        // Outcome summary (if reported by NodeOutcome).
        if let Some(summary) = flow_node
            .as_ref()
            .map(|n| n.summary.as_str())
            .filter(|s| !s.is_empty())
        {
            sections = sections
                .push(
                    container(
                        column![
                            text(from_english("Outcome"))
                                .size(12)
                                .font(tokens.font_medium())
                                .color(tokens.text_muted),
                            text(summary.to_string())
                                .size(12)
                                .font(tokens.font_regular())
                                .color(tokens.text_secondary),
                        ]
                        .spacing(6),
                    )
                    .padding([14, 16])
                    .width(Length::Fill),
                )
                .push(horizontal_rule(1).style(theme::hairline_rule));
        }

        if let Some(patch) = self.view_step_changes(orch, &sub.id) {
            sections = sections
                .push(container(patch).padding([14, 16]).width(Length::Fill))
                .push(horizontal_rule(1).style(theme::hairline_rule));
        }

        // Latest output section.
        let tail = orbit_core::tail_lines(&run.output_tail, 16);
        sections = sections
            .push(
                container(
                    column![
                        text(from_english("Latest output"))
                            .size(12)
                            .font(tokens.font_medium())
                            .color(tokens.text_muted),
                        container(
                            text(if tail.is_empty() {
                                from_english("(no output yet)").to_string()
                            } else {
                                tail
                            })
                            .size(12)
                            .font(crate::terminal::FONT_REGULAR)
                            .color(tokens.text_secondary),
                        )
                        .padding([8, 10])
                        .width(Length::Fill)
                        .style(theme::flow_code_box),
                    ]
                    .spacing(6),
                )
                .padding([14, 16])
                .width(Length::Fill),
            )
            .push(horizontal_rule(1).style(theme::hairline_rule));

        if let Some(rec) = past {
            return sections.push(self.view_run_again(rec)).into();
        }

        // Footer actions (step stop/rerun + run-level stop/rerun/confirm).
        let mut actions_col = column![].spacing(8);
        if let Some(hint) = orch.skipped_hint(&sub.id) {
            actions_col = actions_col.push(
                text(hint)
                    .size(12)
                    .font(tokens.font_regular())
                    .color(tokens.text_muted),
            );
        }
        if orch.can_stop_node(&sub.id) {
            actions_col = actions_col.push(
                button(
                    row![
                        icons::icon(Icon::Interrupt, 12.0, tokens.text_primary),
                        text(from_english("Stop step"))
                            .size(12)
                            .font(tokens.font_medium()),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .padding([7, 12])
                .width(Length::Fill)
                .style(theme::secondary_button)
                .on_press(Message::OrchestratorStopNode(sub.id.clone())),
            );
        } else if orch.can_rerun_node(&sub.id) {
            actions_col = actions_col.push(
                button(
                    row![
                        icons::icon(Icon::Refresh, 12.0, tokens.text_primary),
                        text(from_english("Rerun step"))
                            .size(12)
                            .font(tokens.font_medium()),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .padding([7, 12])
                .width(Length::Fill)
                .style(theme::secondary_button)
                .on_press(Message::OrchestratorRerunNode(sub.id.clone())),
            );
        }
        actions_col = actions_col.push(self.view_orchestrator_footer());
        sections = sections.push(container(actions_col).padding([14, 16]).width(Length::Fill));

        sections.into()
    }

    /// Files of a step and its patch, read from the repository while its commit is there.
    fn view_step_changes(
        &self,
        orch: &OrchestratorState,
        node: &str,
    ) -> Option<Element<'_, Message>> {
        let tokens = self.active_tokens;
        let run = orch.runs.iter().find(|r| r.id == node)?;
        let outcome = run.outcome.as_ref()?;
        if outcome.files.is_empty() {
            return None;
        }
        let heading = |name: &'static str| {
            text(name)
                .size(12)
                .font(tokens.font_medium())
                .color(tokens.text_muted)
        };
        let muted = |content: String| {
            text(content)
                .size(11)
                .font(tokens.font_regular())
                .color(tokens.text_muted)
        };
        let mut col = column![heading(from_english("Files"))].spacing(6);
        for file in outcome.files.iter().take(20) {
            col = col.push(
                row![
                    text(file.path.clone())
                        .size(11)
                        .font(crate::terminal::FONT_REGULAR)
                        .color(tokens.text_secondary)
                        .wrapping(Wrapping::Glyph)
                        .width(Length::Fill),
                    flow_stream::line_counts(file.additions, file.deletions, tokens),
                ]
                .spacing(8),
            );
        }
        if outcome.files.len() > 20 {
            col = col.push(muted(orbit_core::i18n::fill(
                from_english("{n} more files"),
                &[("n", &(outcome.files.len() - 20))],
            )));
        }
        let run_id = orch.current_run_id().unwrap_or(orch.run_id());
        match self
            .flow_stream
            .diff_of(run_id, node, outcome.commit.as_deref())
        {
            None => {}
            Some(None) => col = col.push(muted(from_english("Reading the diff...").to_string())),
            Some(Some(Err(_))) => {
                let gone = from_english(
                    "The diff is not available: no open project has the commit of this step.",
                );
                col = col.push(muted(gone.to_string()));
            }
            Some(Some(Ok(patch))) => {
                let total = patch.diff.lines().count();
                let mut lines = column![].width(Length::Fill);
                for line in patch.diff.lines().take(DIFF_LINES) {
                    let (ink, fill) = diff_colors(line, &tokens);
                    lines = lines.push(
                        container(
                            text(if line.is_empty() {
                                " ".to_string()
                            } else {
                                line.replace('\t', "    ")
                            })
                            .size(11)
                            .font(crate::terminal::FONT_REGULAR)
                            .color(ink)
                            .wrapping(Wrapping::Glyph),
                        )
                        .padding([1, 8])
                        .width(Length::Fill)
                        .style(theme::flow_diff_line(fill)),
                    );
                }
                col = col.push(heading(from_english("Diff"))).push(
                    container(lines)
                        .padding([6, 1])
                        .width(Length::Fill)
                        .style(theme::flow_code_box),
                );
                if total > DIFF_LINES || patch.truncated {
                    col = col.push(muted(
                        from_english("The rest of the diff is not shown.").to_string(),
                    ));
                }
            }
        }
        Some(col.into())
    }

    /// The one action a past run has.
    fn view_run_again(&self, rec: &OrchestratorRunRecord) -> Element<'_, Message> {
        let tokens = self.active_tokens;
        container(
            button(
                row![
                    icons::icon(Icon::Refresh, 12.0, tokens.text_primary),
                    text(from_english("Run this request again"))
                        .size(12)
                        .font(tokens.font_medium()),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([7, 12])
            .style(theme::secondary_button)
            .on_press_maybe(
                (self.orchestrator.phase != Phase::Review)
                    .then(|| Message::Flow(flow_stream::Msg::RunAgain(rec.id.clone()))),
            ),
        )
        .padding([14, 16])
        .width(Length::Fill)
        .into()
    }

    fn view_flow_advisor_step(
        &self,
        id: &str,
        orch: &OrchestratorState,
        past: Option<&OrchestratorRunRecord>,
        now: Instant,
    ) -> Element<'_, Message> {
        let tokens = self.active_tokens;
        let Some(call) = orch.advisor_call(id) else {
            return Space::new(0, 0).into();
        };

        let header = container(
            row![
                brand_badge(Some(call.kind), tokens),
                column![
                    text(from_english("Advisor"))
                        .size(15)
                        .font(tokens.font_semibold())
                        .color(tokens.text_primary),
                    text(tr(call.point.display_name()))
                        .size(12)
                        .font(tokens.font_regular())
                        .color(tokens.text_muted),
                ]
                .spacing(2)
                .width(Length::Fill),
                container(Space::new(7, 7))
                    .style(theme::status_dot(state_color(call.state, &tokens), 7.0)),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        )
        .padding([14, 16])
        .width(Length::Fill);

        let mut details = column![
            self.orchestrator_kv(
                from_english("Status"),
                tr(call.state.display_name()).to_string(),
                false,
            ),
            self.orchestrator_kv(
                from_english("Agent"),
                orch.custom_provider_name(call.kind)
                    .unwrap_or(call.kind.display_name())
                    .to_string(),
                false,
            ),
            self.orchestrator_kv(from_english("Model"), call.model.clone(), true),
            self.orchestrator_kv(
                from_english("Duration"),
                call.elapsed(now)
                    .map_or("-".to_string(), orbit_core::format_duration),
                true,
            ),
            self.orchestrator_kv(from_english("Usage"), usage_label(orch.usage_of(id)), false,),
        ]
        .spacing(8);

        if let Some(title) = call.subtask.as_deref().and_then(|sid| {
            orch.runs
                .iter()
                .find(|r| r.id == sid)
                .map(|r| r.title.clone())
        }) {
            details = details.push(self.orchestrator_kv(from_english("Step"), title, false));
        }

        let mut sections = column![].width(Length::Fill);
        if let Some(rec) = past {
            sections = sections.push(past_line(self.view_past_tag(rec)));
        }
        sections = sections.push(column![
            header,
            horizontal_rule(1).style(theme::hairline_rule),
            container(details).padding([14, 16]).width(Length::Fill),
            horizontal_rule(1).style(theme::hairline_rule),
        ]);

        if let Some(outcome) = &call.outcome {
            sections = sections
                .push(
                    container(
                        column![
                            text(from_english("Result"))
                                .size(12)
                                .font(tokens.font_medium())
                                .color(tokens.text_muted),
                            text(outcome.clone())
                                .size(13)
                                .font(tokens.font_regular())
                                .color(tokens.text_secondary),
                        ]
                        .spacing(6),
                    )
                    .padding([14, 16])
                    .width(Length::Fill),
                )
                .push(horizontal_rule(1).style(theme::hairline_rule));
        }

        let tail = orbit_core::tail_lines(&call.output_tail, 16);
        sections = sections
            .push(
                container(
                    column![
                        text(from_english("Latest output"))
                            .size(12)
                            .font(tokens.font_medium())
                            .color(tokens.text_muted),
                        container(
                            text(if tail.is_empty() {
                                from_english("(no output yet)").to_string()
                            } else {
                                tail
                            })
                            .size(12)
                            .font(crate::terminal::FONT_REGULAR)
                            .color(tokens.text_secondary),
                        )
                        .padding([8, 10])
                        .width(Length::Fill)
                        .style(theme::flow_code_box),
                    ]
                    .spacing(6),
                )
                .padding([14, 16])
                .width(Length::Fill),
            )
            .push(horizontal_rule(1).style(theme::hairline_rule));
        if let Some(rec) = past {
            return sections.push(self.view_run_again(rec)).into();
        }
        sections
            .push(
                container(self.view_orchestrator_footer())
                    .padding([14, 16])
                    .width(Length::Fill),
            )
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbit_core::flow::{
        FlowAgentSummary, FlowAttentionItem, FlowRunStatus, FlowRunSummary, SessionMetrics,
    };

    fn sample_agent(
        id: &str,
        kind: Option<&str>,
        metrics: Option<SessionMetrics>,
    ) -> FlowAgentSummary {
        FlowAgentSummary {
            session_id: id.to_string(),
            workspace_id: "ws-1".to_string(),
            title: format!("agent-{id}"),
            agent_kind: kind.map(str::to_string),
            status: RemoteAgentStatus::Running,
            finished: false,
            metrics,
        }
    }

    #[test]
    fn a_custom_agent_can_be_chosen_and_runs_the_flow() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("claude-work");
        std::fs::write(&program, "").unwrap();
        let (mut app, _startup) =
            OrbitApp::with_storage(OrbitStorage::new(dir.path().join("config")));
        app.detected_agents = vec![orbit_core::DetectedAgent::new(
            AgentKind::Claude,
            Some("/usr/bin/claude".into()),
        )];
        let command = format!("'{}' --settings my.json", program.display());
        app.config.custom_agents =
            vec![orbit_core::custom_agents::validate_new("Work", &command, &[]).unwrap()];
        app.refresh_custom_agents();

        let _ = app.update(Message::OrchestratorProviderSelected("nope".into()));
        assert_eq!(app.config.orchestrator_provider, None);
        let _ = app.update(Message::OrchestratorProviderSelected("work".into()));
        assert_eq!(app.config.orchestrator_provider.as_deref(), Some("work"));
        // It is still the choice after a restart.
        let saved = app.storage.load_config().orchestrator_provider;
        assert_eq!(saved.as_deref(), Some("work"));

        let providers = app.flow_providers();
        let active = resolve_active_provider(&providers, saved.as_deref());
        let cfg = RunnerConfig::resolve(active, dir.path().to_path_buf()).unwrap();
        assert_eq!(cfg.kind, AgentKind::Claude);
        assert_eq!(cfg.provider_name, "Work");
        assert_eq!(cfg.program, program);
        assert_eq!(cfg.base_args, ["--settings", "my.json"]);
        // The manual table has one line per CLI, with the name of what runs it.
        let names: Vec<String> = app
            .manual_provider_picks()
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(names, ["Work"]);

        // Removed in the settings: back to the built-in one.
        app.config.custom_agents.clear();
        app.refresh_custom_agents();
        let providers = app.flow_providers();
        let active = resolve_active_provider(&providers, Some("work")).unwrap();
        assert_eq!(active.id, "claude");
    }

    #[test]
    fn a_narrow_window_makes_the_inspector_a_drawer() {
        assert!(docks_inspector(1280.0, 1220.0));
        assert!(!docks_inspector(1099.0, 1039.0));
        // Wide enough, but other side panels took the room.
        assert!(!docks_inspector(1280.0, 800.0));
        assert!(inspector_room(DOCK_MIN_PANE) >= INSPECTOR_WIDTH);
        assert!(stream_fit(780.0).narrow && !stream_fit(963.0).narrow);
        assert_eq!(stream_fit(1240.0).card, COLUMN_WIDTH);
    }

    #[test]
    fn flow_opens_by_default_only_on_new_installs() {
        assert!(should_open_flow_on_startup(true));
        assert!(!should_open_flow_on_startup(false));
    }

    #[test]
    fn format_countdown_renders_seconds_minutes_and_hours() {
        assert_eq!(format_countdown(1000, 1000), None);
        assert_eq!(format_countdown(999, 1000), None);
        assert_eq!(format_countdown(45_000, 0), Some((45, "45s".to_string())));
        assert_eq!(
            format_countdown(258_000, 0),
            Some((258, "4m18s".to_string()))
        );
        assert_eq!(
            format_countdown(3_900_000, 0),
            Some((3900, "1h05m".to_string()))
        );
    }

    #[test]
    fn primary_cache_session_picks_the_warm_claude_cache_and_ignores_others() {
        let now_ms = 1_000_000;
        let cold_claude = sample_agent(
            "1",
            Some("claude"),
            Some(SessionMetrics {
                cache_ttl_secs: Some(300),
                cache_warm: false,
                cache_expires_at_ms: Some(now_ms - 5_000),
                cached_tokens: 90_000,
                ..SessionMetrics::default()
            }),
        );
        let warm_codex = sample_agent(
            "2",
            Some("codex"),
            Some(SessionMetrics {
                cache_ttl_secs: Some(300),
                cache_warm: true,
                cache_expires_at_ms: Some(now_ms + 120_000),
                cached_tokens: 10_000,
                ..SessionMetrics::default()
            }),
        );
        let warm_claude = sample_agent(
            "3",
            Some("claude"),
            Some(SessionMetrics {
                cache_ttl_secs: Some(300),
                cache_warm: true,
                cache_expires_at_ms: Some(now_ms + 180_000),
                cached_tokens: 50_000,
                ..SessionMetrics::default()
            }),
        );

        let agents = vec![cold_claude, warm_codex, warm_claude];
        let picked = primary_cache_session(&agents, now_ms).expect("cache session");
        assert_eq!(picked.0.session_id, "3");
    }

    #[test]
    fn highest_context_session_picks_largest_context_percent() {
        let low = sample_agent(
            "1",
            Some("claude"),
            Some(SessionMetrics {
                context_percent: Some(22),
                context_tokens: 44_000,
                context_limit: 200_000,
                ..SessionMetrics::default()
            }),
        );
        let high = sample_agent(
            "2",
            Some("claude"),
            Some(SessionMetrics {
                context_percent: Some(68),
                context_tokens: 136_000,
                context_limit: 200_000,
                context_alert: Some(ContextAlertLevel::Advisory),
                ..SessionMetrics::default()
            }),
        );
        let agents = vec![low, high];
        let picked = highest_context_session(&agents).expect("context session");
        assert_eq!(picked.0.session_id, "2");
        assert_eq!(picked.1.context_percent, Some(68));
    }

    #[test]
    fn flow_rail_badge_prioritizes_attention_over_active_run() {
        let tokens = crate::theme::DARK;
        let mut view = FlowView::default();
        assert_eq!(flow_rail_badge(&view, &tokens), None);

        view.runs.push(FlowRunSummary {
            id: "r1".into(),
            status: FlowRunStatus::Running,
            ..FlowRunSummary::default()
        });
        assert_eq!(flow_rail_badge(&view, &tokens), Some(tokens.accent));

        view.attention.push(FlowAttentionItem {
            id: "a1".into(),
            kind: FlowAttentionKind::Approval,
            ..FlowAttentionItem::default()
        });
        assert_eq!(flow_rail_badge(&view, &tokens), Some(tokens.warning));
    }
}
