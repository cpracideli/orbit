//! Tela da fila de pedidos ([`orbit_core::agent_queue`]): escrever o próximo, escolher para
//! quem vai, reordenar, pausar e ver o que está rodando.

use chrono::{DateTime, Utc};
use iced::keyboard::key::Named;
use iced::keyboard::Key;
use iced::widget::text::Wrapping;
use iced::widget::{
    button, column, container, horizontal_rule, horizontal_space, pick_list, row, scrollable, text,
    text_editor, Column, Row,
};
use iced::{Alignment, Background, Border, Color, Element, Length, Theme};
use orbit_core::agent_queue::{AgentQueue, Pause, QueueTask, TaskId, TaskState};
use orbit_core::{SessionId, WorkspaceId};

use crate::costs_panel::clock;
use crate::i18n::{tr, trf};
use crate::icons::{self, Icon};
use crate::theme::{self, ThemeTokens};

/// Letras de um pedido mostradas na lista.
const MAX_SHOWN_CHARS: usize = 220;

/// Para quem vai o pedido.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub session: Option<SessionId>,
    pub label: String,
}

impl std::fmt::Display for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

/// Um agente do projeto e o que falta para ele receber um pedido.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentRow {
    pub session: SessionId,
    pub title: String,
    pub hold: Option<Hold>,
}

/// Por que um agente não recebe o próximo agora.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hold {
    Working,
    /// Espera uma resposta da pessoa.
    Asking,
    /// Há texto digitado no campo dele.
    Draft,
    /// Parado no limite de uso da conta, até este horário se ela o informou.
    UsageLimit(Option<DateTime<Utc>>),
}

impl Hold {
    /// Como o motivo vai para o celular.
    pub fn code(self) -> &'static str {
        match self {
            Self::Asking => "asking",
            Self::Draft => "draft",
            Self::UsageLimit(_) => "limit",
            Self::Working => "working",
        }
    }

    /// Quando o motivo passa sozinho, se dá para saber.
    pub fn until(self) -> Option<DateTime<Utc>> {
        match self {
            Self::UsageLimit(reset) => reset,
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Msg {
    Input(text_editor::Action),
    Pick(Target),
    Add,
    Edit(TaskId),
    CancelEdit,
    Remove(TaskId),
    Shift(TaskId, bool),
    ClearDone,
    TogglePause,
    Jump(SessionId),
    OpenAgent,
    Close,
    Noop,
}

#[derive(Debug, Default)]
pub struct QueueForm {
    pub open: bool,
    pub content: text_editor::Content,
    pub target: Option<SessionId>,
    pub editing: Option<TaskId>,
}

impl QueueForm {
    pub fn text(&self) -> String {
        self.content.text().trim().to_string()
    }

    pub fn clear(&mut self) {
        self.content = text_editor::Content::new();
        self.editing = None;
    }

    pub fn edit(&mut self, task: &QueueTask) {
        self.content = text_editor::Content::with_text(&task.text);
        self.content
            .perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
        self.target = task.target;
        self.editing = Some(task.id);
    }
}

/// O que a tela mostra do projeto ativo.
pub struct Scene<'a> {
    pub form: &'a QueueForm,
    pub queue: &'a AgentQueue,
    pub workspace: WorkspaceId,
    pub project: &'a str,
    pub agents: Vec<AgentRow>,
    pub now: DateTime<Utc>,
    pub tokens: ThemeTokens,
}

fn any_agent() -> Target {
    Target {
        session: None,
        label: tr("Primeiro agente livre").to_string(),
    }
}

/// Enter acrescenta; Shift+Enter quebra a linha.
fn key_binding(press: text_editor::KeyPress) -> Option<text_editor::Binding<Msg>> {
    if press.status != text_editor::Status::Focused {
        return None;
    }
    if matches!(press.key.as_ref(), Key::Named(Named::Enter)) && !press.modifiers.shift() {
        return Some(text_editor::Binding::Custom(Msg::Add));
    }
    text_editor::Binding::from_key_press(press)
}

pub fn editor_style(theme: &Theme, status: text_editor::Status) -> text_editor::Style {
    let t = theme::tokens_from_theme(theme);
    text_editor::Style {
        background: Background::Color(t.bg_input),
        border: Border {
            color: if status == text_editor::Status::Focused {
                t.border_active
            } else {
                t.border_subtle
            },
            width: 1.0,
            radius: t.radius_sm().into(),
        },
        icon: t.text_muted,
        placeholder: t.text_muted,
        value: t.text_primary,
        selection: Color {
            a: 0.34,
            ..t.accent
        },
    }
}

fn elapsed(from: DateTime<Utc>, to: DateTime<Utc>) -> String {
    let secs = to.signed_duration_since(from).num_seconds().max(0);
    match secs {
        0..=59 => format!("{secs} s"),
        60..=3_599 => format!("{} min", secs / 60),
        _ => format!("{} h", secs / 3_600),
    }
}

/// Numera as abas de mesmo nome, na ordem em que aparecem: `claude 1`, `claude 2`.
pub fn number_repeated(agents: &mut [AgentRow]) {
    let titles: Vec<String> = agents.iter().map(|a| a.title.clone()).collect();
    for (i, agent) in agents.iter_mut().enumerate() {
        if titles.iter().filter(|t| **t == titles[i]).count() > 1 {
            let n = titles[..=i].iter().filter(|t| **t == titles[i]).count();
            agent.title = format!("{} {n}", titles[i]);
        }
    }
}

/// Por que nada saiu da fila, em uma frase; `None` quando não há o que explicar.
pub fn waiting_reason(
    queue: &AgentQueue,
    workspace: WorkspaceId,
    agents: &[AgentRow],
    now: DateTime<Utc>,
) -> Option<String> {
    let waits = |t: &&QueueTask| t.workspace == workspace && t.state == TaskState::Waiting;
    queue.tasks().iter().find(waits)?;
    match queue.pause() {
        Some(Pause::Asked) => return Some(tr("Fila pausada.").into()),
        Some(Pause::Restored) => {
            return Some(tr("A fila voltou pausada porque o Orbit foi reaberto.").into())
        }
        Some(Pause::Interrupted) => {
            return Some(tr("Pausei a fila porque um agente parou no meio de um pedido. Veja a aba dele antes de continuar.").into())
        }
        None => {}
    }
    if agents.is_empty() {
        return Some(tr("Abra um agente neste projeto para a fila começar.").into());
    }
    let first = |hold: Hold| agents.iter().find(|a| a.hold == Some(hold));
    if agents.iter().any(|a| a.hold.is_none()) {
        return None;
    }
    if let Some(a) = first(Hold::Asking) {
        return Some(trf(
            "{name} espera uma resposta sua.",
            &[("name", &a.title)],
        ));
    }
    if let Some(a) = first(Hold::Draft) {
        return Some(trf(
            "{name} tem um texto digitado e não enviado. Envie ou apague para a fila seguir.",
            &[("name", &a.title)],
        ));
    }
    // Um agente trabalhando ainda pode pegar o próximo antes de o limite voltar.
    let limits: Vec<Option<DateTime<Utc>>> = agents
        .iter()
        .map(|a| match a.hold {
            Some(Hold::UsageLimit(reset)) => Some(reset),
            _ => None,
        })
        .collect::<Option<_>>()?;
    Some(match limits.into_iter().flatten().min() {
        Some(reset) => trf(
            "Limite de uso atingido. A fila continua sozinha a partir de {time}.",
            &[("time", &clock(reset, now))],
        ),
        None => tr("Limite de uso atingido. A fila continua sozinha quando ele voltar.").into(),
    })
}

pub fn view(scene: Scene<'_>) -> Element<'_, Msg> {
    let Scene {
        form,
        queue,
        workspace,
        project,
        agents,
        now,
        tokens,
    } = scene;
    let small = |label: String| text(label).size(12).font(tokens.font_regular());
    let paused = queue.pause().is_some();
    let header = row![
        icons::icon(Icon::Rows, 15.0, tokens.text_secondary),
        text(tr("Fila de pedidos"))
            .size(15)
            .font(tokens.font_semibold())
            .color(tokens.text_primary),
        text(project)
            .size(13)
            .font(tokens.font_regular())
            .color(tokens.text_muted),
        horizontal_space(),
        button(small(
            if paused { tr("Retomar") } else { tr("Pausar") }.into()
        ))
        .padding([4, 12])
        .style(if paused {
            theme::primary_button
        } else {
            theme::secondary_button
        })
        .on_press(Msg::TogglePause),
        button(icons::icon(Icon::Close, 14.0, tokens.text_secondary))
            .padding(5)
            .style(theme::icon_ghost_button)
            .on_press(Msg::Close),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let editor = text_editor(&form.content)
        .placeholder(tr(
            "O que vem depois? Enter põe na fila, Shift+Enter quebra a linha.",
        ))
        .on_action(Msg::Input)
        .key_binding(key_binding)
        .height(Length::Fixed(84.0))
        .padding([8, 10])
        .size(13)
        .font(tokens.font_regular())
        .style(editor_style);

    let mut targets = vec![any_agent()];
    targets.extend(agents.iter().map(|a| Target {
        session: Some(a.session),
        label: a.title.clone(),
    }));
    let selected = targets
        .iter()
        .find(|t| t.session == form.target)
        .cloned()
        .unwrap_or_else(any_agent);
    let mut actions: Row<'_, Msg> = row![
        small(tr("Para").into()).color(tokens.text_muted),
        pick_list(targets, Some(selected), Msg::Pick)
            .text_size(12)
            .padding([4, 8])
            .style(theme::settings_pick_list)
            .menu_style(theme::settings_pick_menu),
        horizontal_space(),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    if form.editing.is_some() {
        actions = actions.push(
            button(small(tr("Cancelar").into()))
                .padding([5, 12])
                .style(theme::secondary_button)
                .on_press(Msg::CancelEdit),
        );
    }
    actions = actions.push(
        button(
            text(if form.editing.is_some() {
                tr("Salvar")
            } else {
                tr("Pôr na fila")
            })
            .size(12)
            .font(tokens.font_medium()),
        )
        .padding([5, 14])
        .style(theme::primary_button)
        .on_press_maybe((!form.text().is_empty()).then_some(Msg::Add)),
    );

    let mut body = column![header, editor, actions].spacing(10);
    if let Some(reason) = waiting_reason(queue, workspace, &agents, now) {
        let mut line = row![
            icons::icon(Icon::Alert, 13.0, tokens.warning),
            small(reason)
                .color(tokens.text_secondary)
                .width(Length::Fill),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        if agents.is_empty() && !paused {
            line = line.push(
                button(small(tr("Abrir agente").into()))
                    .padding([4, 10])
                    .style(theme::secondary_button)
                    .on_press(Msg::OpenAgent),
            );
        }
        body = body.push(line);
    }
    body = body.push(horizontal_rule(1).style(theme::hairline_rule));

    let title_of = |session: SessionId| {
        agents
            .iter()
            .find(|a| a.session == session)
            .map(|a| a.title.clone())
    };
    let here: Vec<&QueueTask> = queue
        .tasks()
        .iter()
        .filter(|t| t.workspace == workspace)
        .collect();
    let elsewhere = queue
        .tasks()
        .iter()
        .filter(|t| t.workspace != workspace && t.state == TaskState::Waiting)
        .count();
    let rank = |t: &QueueTask| match t.state {
        TaskState::Running { .. } => 0,
        TaskState::Waiting => 1,
        TaskState::Done { .. } => 2,
    };
    let limit_of = |session: SessionId| {
        agents.iter().find_map(|a| match a.hold {
            Some(Hold::UsageLimit(reset)) if a.session == session => Some(match reset {
                Some(reset) => trf(
                    "no limite de uso até {time}",
                    &[("time", &clock(reset, now))],
                ),
                None => tr("no limite de uso").to_string(),
            }),
            _ => None,
        })
    };
    let mut list = Column::new().spacing(2);
    if here.is_empty() {
        list = list.push(
            container(
                small(tr("Nada na fila. Cada pedido sai quando um agente do projeto termina o que está fazendo.").into())
                    .color(tokens.text_muted),
            )
            .padding([10, 4]),
        );
    }
    for group in 0..3 {
        let rows: Vec<&&QueueTask> = here.iter().filter(|t| rank(t) == group).collect();
        let last = rows.len().saturating_sub(1);
        if group == 2 && !rows.is_empty() {
            list = list.push(
                row![
                    small(tr("Prontos").into()).color(tokens.text_muted),
                    horizontal_space(),
                    button(small(tr("Limpar").into()).color(tokens.text_muted))
                        .padding([2, 6])
                        .style(theme::icon_ghost_button)
                        .on_press(Msg::ClearDone),
                ]
                .align_y(Alignment::Center)
                .padding([6, 8]),
            );
        }
        for (i, task) in rows.into_iter().enumerate() {
            list = list.push(view_task(
                task,
                (i > 0, i < last),
                form.editing == Some(task.id),
                (&title_of, &limit_of),
                now,
                tokens,
            ));
        }
    }
    if elsewhere > 0 {
        list = list.push(
            container(
                small(if elsewhere == 1 {
                    tr("Mais 1 pedido em outro projeto.").into()
                } else {
                    trf("Mais {n} pedidos em outros projetos.", &[("n", &elsewhere)])
                })
                .color(tokens.text_muted),
            )
            .padding([8, 8]),
        );
    }
    body = body.push(
        scrollable(list)
            .style(theme::subtle_scrollbar)
            .height(Length::Shrink),
    );
    container(body)
        .padding(16)
        .width(Length::Fixed(640.0))
        .max_height(620.0)
        .style(theme::palette_card)
        .into()
}

/// Um texto sobre uma aba, se ela ainda existe.
type OfSession<'a> = dyn Fn(SessionId) -> Option<String> + 'a;

fn view_task<'a>(
    task: &QueueTask,
    (can_up, can_down): (bool, bool),
    editing: bool,
    (title_of, limit_of): (&OfSession<'_>, &OfSession<'_>),
    now: DateTime<Utc>,
    tokens: ThemeTokens,
) -> Element<'a, Msg> {
    let mut shown: String = task.text.chars().take(MAX_SHOWN_CHARS).collect();
    if shown.len() < task.text.len() {
        shown.push('…');
    }
    let closed = || tr("aba fechada").to_string();
    let (icon, color, detail, jump) = match task.state {
        TaskState::Running { session, since } => (
            Icon::Agent,
            tokens.accent,
            match limit_of(session) {
                Some(limit) => {
                    format!("{}, {limit}", title_of(session).unwrap_or_else(closed))
                }
                None => trf(
                    "{name}, há {time}",
                    &[
                        ("name", &title_of(session).unwrap_or_else(closed)),
                        ("time", &elapsed(since, now)),
                    ],
                ),
            },
            Some(session),
        ),
        TaskState::Waiting => (
            Icon::ChevronRight,
            tokens.text_muted,
            match task.target {
                None => tr("Primeiro agente livre").to_string(),
                Some(session) => title_of(session).unwrap_or_else(|| {
                    tr("A aba escolhida fechou. Edite para escolher outro agente.").into()
                }),
            },
            None,
        ),
        TaskState::Done { session, since, at } => (
            Icon::Check,
            tokens.success,
            trf(
                "{name}, em {time}",
                &[
                    ("name", &title_of(session).unwrap_or_else(closed)),
                    ("time", &elapsed(since, at)),
                ],
            ),
            Some(session),
        ),
    };
    let done = matches!(task.state, TaskState::Done { .. });
    let text_block = column![
        text(shown)
            .size(13)
            .font(tokens.font_regular())
            .color(if done {
                tokens.text_secondary
            } else {
                tokens.text_primary
            })
            .wrapping(Wrapping::WordOrGlyph),
        text(detail)
            .size(11)
            .font(tokens.font_regular())
            .color(tokens.text_muted),
    ]
    .spacing(2)
    .width(Length::Fill);
    let mut line = row![icons::icon(icon, 13.0, color), text_block]
        .spacing(10)
        .align_y(Alignment::Center);
    let tool = |icon: Icon, msg: Option<Msg>| {
        let color = if msg.is_some() {
            tokens.text_secondary
        } else {
            tokens.fg4
        };
        button(icons::icon(icon, 13.0, color))
            .padding([4, 5])
            .style(theme::icon_ghost_button)
            .on_press_maybe(msg)
    };
    if task.state == TaskState::Waiting {
        line = line
            .push(tool(
                Icon::ChevronUp,
                can_up.then_some(Msg::Shift(task.id, true)),
            ))
            .push(tool(
                Icon::ChevronDown,
                can_down.then_some(Msg::Shift(task.id, false)),
            ))
            .push(tool(Icon::Edit, Some(Msg::Edit(task.id))))
            .push(tool(Icon::Trash, Some(Msg::Remove(task.id))));
    } else if let Some(session) = jump.filter(|s| title_of(*s).is_some()) {
        line = line.push(
            button(
                text(tr("Abrir"))
                    .size(12)
                    .font(tokens.font_regular())
                    .color(tokens.text_secondary),
            )
            .padding([3, 10])
            .style(theme::secondary_button)
            .on_press(Msg::Jump(session)),
        );
    }
    container(line)
        .width(Length::Fill)
        .padding([7, 8])
        .style(move |theme: &Theme| {
            let t = theme::tokens_from_theme(theme);
            container::Style {
                background: editing.then_some(Background::Color(t.sel)),
                border: Border {
                    radius: t.radius_sm().into(),
                    ..Border::default()
                },
                ..Default::default()
            }
        })
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(n: u128, hold: Option<Hold>) -> AgentRow {
        AgentRow {
            session: SessionId::from_u128(n),
            title: format!("claude {n}"),
            hold,
        }
    }

    #[test]
    fn the_phone_learns_that_the_limit_holds_the_queue() {
        let reset = Utc::now();
        assert_eq!(Hold::UsageLimit(Some(reset)).code(), "limit");
        assert_eq!(Hold::UsageLimit(Some(reset)).until(), Some(reset));
        assert_eq!(Hold::UsageLimit(None).until(), None);
        assert_eq!(
            (Hold::Working.code(), Hold::Working.until()),
            ("working", None)
        );
    }

    #[test]
    fn screen_says_what_the_queue_waits_for() {
        let ws = WorkspaceId::from_u128(9);
        let mut q = AgentQueue::default();
        let now = Utc::now();
        let why = |q: &AgentQueue, agents: &[AgentRow]| waiting_reason(q, ws, agents, now);
        assert_eq!(why(&q, &[]), None);
        q.add(ws, "um", None);
        assert!(why(&q, &[]).unwrap().contains("Abra um agente"));
        // Trabalhando não precisa de explicação: a vez chega sozinha.
        assert_eq!(why(&q, &[agent(1, Some(Hold::Working))]), None);
        assert_eq!(
            why(&q, &[agent(1, None), agent(2, Some(Hold::Draft))]),
            None
        );
        assert!(why(
            &q,
            &[agent(1, Some(Hold::Working)), agent(2, Some(Hold::Draft))]
        )
        .unwrap()
        .starts_with("claude 2 tem um texto"));
        assert!(why(&q, &[agent(3, Some(Hold::Asking))])
            .unwrap()
            .contains("resposta sua"));
        // No limite, só explica quando não sobra ninguém trabalhando.
        let limit = Some(Hold::UsageLimit(Some(now + chrono::Duration::minutes(5))));
        assert!(why(&q, &[agent(1, limit), agent(2, limit)])
            .unwrap()
            .contains("a partir de"));
        let unknown = Some(Hold::UsageLimit(None));
        assert!(why(&q, &[agent(1, unknown)])
            .unwrap()
            .contains("quando ele voltar"));
        assert_eq!(
            why(&q, &[agent(1, limit), agent(2, Some(Hold::Working))]),
            None
        );
        q.set_pause(Some(Pause::Interrupted));
        assert!(why(&q, &[agent(1, None)])
            .unwrap()
            .contains("parou no meio"));
        // Outro projeto não tem nada esperando.
        assert_eq!(
            waiting_reason(&q, WorkspaceId::from_u128(8), &[], now),
            None
        );
    }

    #[test]
    fn tabs_with_the_same_name_get_a_number() {
        let named = |n: u128, title: &str| AgentRow {
            title: title.into(),
            ..agent(n, None)
        };
        let mut agents = vec![named(1, "claude"), named(2, "codex"), named(3, "claude")];
        number_repeated(&mut agents);
        let titles: Vec<&str> = agents.iter().map(|a| a.title.as_str()).collect();
        assert_eq!(titles, ["claude 1", "codex", "claude 2"]);
    }

    #[test]
    fn editing_brings_back_text_and_target() {
        let mut q = AgentQueue::default();
        let ws = WorkspaceId::from_u128(9);
        let id = q
            .add(ws, "linha 1\nlinha 2", Some(SessionId::from_u128(4)))
            .unwrap();
        let mut form = QueueForm::default();
        form.edit(q.task(id).unwrap());
        assert_eq!(form.text(), "linha 1\nlinha 2");
        assert_eq!(form.target, Some(SessionId::from_u128(4)));
        form.clear();
        assert!(form.text().is_empty() && form.editing.is_none());
    }
}
