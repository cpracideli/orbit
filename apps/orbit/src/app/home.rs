//! The home screen: the first thing the person sees, and what stays when every tab is closed.
//! The command field, the ways to start and the recent projects, over the horizon.

use super::*;
use crate::{horizon, motion, ui};
use iced::widget::{column, image, row};
use iced::{Point, Rectangle};
use theme::{dim, space, type_scale};

const WIDTH: f32 = 560.0;
/// Windows lower than this have no room to lift the content above the planet.
const TALL: f32 = 720.0;

impl OrbitApp {
    /// Called after every message: paints the horizon again when the theme or the window changed.
    pub fn sync_home_art(&mut self) -> Task<Message> {
        // The widgets that move read it from here, whichever way the setting changed.
        crate::motion::set_reduced(self.config.reduce_motion);
        if cfg!(test) || !self.welcome_visible() {
            return Task::none();
        }
        let area = Size::new(
            self.window_size.width - dim::RAIL_WIDTH - dim::PANEL_MARGIN_RIGHT,
            self.window_size.height - dim::TOPBAR_HEIGHT - dim::STATUS_HEIGHT,
        );
        let key = horizon::Key::new(&self.active_tokens, area);
        let Some(key) = self.horizon.wants(key) else {
            return Task::none();
        };
        Task::perform(
            tokio::task::spawn_blocking(move || horizon::paint(key)),
            move |painted| match painted {
                Ok(handle) => Message::HorizonPainted(key, handle),
                Err(_) => Message::Noop,
            },
        )
    }

    pub(super) fn view_empty_state(&self) -> Element<'_, Message> {
        let tokens = self.active_tokens;
        let art: Element<'_, Message> = match self.horizon.handle() {
            // A window with a picture or the desktop behind it already has something to look at.
            Some(handle) if tokens.panel_surface_alpha >= 1.0 => motion::unveil(
                image(handle)
                    .content_fit(iced::ContentFit::Cover)
                    .width(Length::Fill)
                    .height(Length::Fill),
                tokens.bg_root,
            ),
            _ => Space::new(Length::Fill, Length::Fill).into(),
        };
        let lift = if self.window_size.height >= TALL {
            (self.window_size.height * 0.14).min(150.0)
        } else {
            0.0
        };
        let content = container(self.home_content())
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .padding(Padding {
                bottom: space::XL + lift,
                ..Padding::from(space::XL)
            });
        container(
            stack![art, content]
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .style(theme::editor_root_container)
        .into()
    }

    fn home_content(&self) -> Element<'_, Message> {
        let tokens = self.active_tokens;
        let title = row![
            icons::orbit_logo(40.0, tokens.text_primary),
            column![
                text("Orbit")
                    .size(type_scale::HERO)
                    .font(tokens.font_semibold())
                    .color(tokens.text_primary),
                ui_text(tr("Abra um projeto ou comece direto no terminal."), tokens)
                    .size(type_scale::INPUT)
                    .color(tokens.text_secondary),
            ]
            .spacing(space::XXS),
        ]
        .spacing(space::LG)
        .align_y(Alignment::Center);

        let field = button(
            container(
                row![
                    icons::icon(Icon::Search, 16.0, tokens.text_muted),
                    ui_text(tr("Buscar ou executar"), tokens)
                        .size(type_scale::INPUT)
                        .color(tokens.text_muted),
                    horizontal_space(),
                    ui::keys(&crate::shortcuts::effective_hint("Ctrl+K"), tokens),
                ]
                .spacing(space::MD)
                .align_y(Alignment::Center),
            )
            .center_y(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fixed(48.0))
        .padding([0.0, space::LG])
        .style(theme::home_field)
        .on_press(Message::PaletteOpen);

        let label = |label: &'static str| {
            container(ui::group_label(label, tokens)).padding(Padding {
                left: space::MD,
                bottom: space::SM,
                ..Padding::ZERO
            })
        };

        let mut content = column![
            title,
            Space::with_height(space::XL),
            field,
            Space::with_height(space::XL),
            label(tr("Começar")),
            self.home_actions(),
        ]
        .width(Length::Fill);
        if self.recent_shown() > 0 {
            content = content
                .push(Space::with_height(space::LG + space::XS))
                .push(label(tr("Recentes")))
                .push(self.home_recent());
        }
        container(content).width(Length::Fixed(WIDTH)).into()
    }

    /// The ways to start. The arrows move the highlight and Enter runs it.
    fn home_actions(&self) -> Element<'_, Message> {
        let tokens = self.active_tokens;
        let actions = [
            (
                Icon::Flow,
                "Flow",
                None,
                Message::ActivitySelect(ActivityItem::Orchestrator),
            ),
            (
                Icon::FolderOpen,
                tr("Abrir pasta"),
                None,
                Message::BrowseNewWorkspaceFolder(true),
            ),
            (
                Icon::GitBranch,
                tr("Clonar repositório"),
                None,
                Message::OpenClone,
            ),
            (
                Icon::Terminal,
                tr("Novo terminal"),
                Some("Ctrl+T"),
                Message::NewTab,
            ),
            (
                Icon::Agent,
                tr("Nova tarefa com agente"),
                Some("Ctrl+Shift+A"),
                Message::OpenAgentPicker,
            ),
        ];
        let mut rows = column![].spacing(space::XXS);
        for (index, (icon, label, shortcut, message)) in actions.into_iter().enumerate() {
            let focused = self.welcome_focus == index;
            let ink = if focused {
                tokens.accent
            } else {
                tokens.text_secondary
            };
            let trailing: Element<'_, Message> = match shortcut {
                _ if focused => ui::keys("↵", tokens),
                Some(shortcut) => ui::keys(&crate::shortcuts::effective_hint(shortcut), tokens),
                None => Space::new(0, 0).into(),
            };
            rows = rows.push(home_row(
                icons::icon(icon, 16.0, ink),
                text(label)
                    .size(type_scale::BODY)
                    .font(if focused {
                        tokens.font_medium()
                    } else {
                        tokens.font_regular()
                    })
                    .color(tokens.text_primary)
                    .into(),
                trailing,
                message,
                tokens,
            ));
        }
        let step = dim::COMMAND_ROW + space::XXS;
        motion::glide(
            rows,
            Some(Rectangle::new(
                Point::new(0.0, self.welcome_focus as f32 * step),
                Size::new(WIDTH, dim::COMMAND_ROW),
            )),
            motion::Marker {
                fill: tokens.accent_fill(),
                edge: Color::TRANSPARENT,
                radius: tokens.radius_control(),
            },
        )
    }

    /// Recent projects that fit: on a low window the list gives way before the actions do.
    fn recent_shown(&self) -> usize {
        match self.window_size.height {
            h if h >= TALL => 4,
            h if h >= 640.0 => 2,
            h if h >= 590.0 => 1,
            _ => 0,
        }
    }

    fn home_recent(&self) -> Element<'_, Message> {
        let tokens = self.active_tokens;
        let mut recent: Vec<_> = self.workspaces.iter().filter(|w| !w.hidden).collect();
        recent.sort_by_key(|w| std::cmp::Reverse(w.last_opened_at.unwrap_or(w.created_at)));
        let shown = self.recent_shown();
        let mut rows = column![].spacing(space::XXS);
        for workspace in recent.into_iter().take(shown) {
            let age = workspace
                .last_opened_at
                .map(relative_age_label)
                .unwrap_or_default();
            let name = row![
                text(truncate_single_line(&workspace.name, 28))
                    .size(type_scale::BODY)
                    .font(tokens.font_regular())
                    .color(tokens.text_primary)
                    .wrapping(Wrapping::None),
                text(display_workspace_path(&workspace.cwd))
                    .size(type_scale::META)
                    .font(FONT_REGULAR)
                    .color(tokens.text_muted)
                    .wrapping(Wrapping::None),
            ]
            .spacing(10)
            .align_y(Alignment::Center);
            rows = rows.push(home_row(
                self.workspace_icon(workspace, 16.0, tokens.text_muted),
                name.into(),
                text(age)
                    .size(type_scale::META)
                    .font(tokens.font_regular())
                    .color(tokens.text_muted)
                    .into(),
                Message::SelectWorkspace(workspace.id),
                tokens,
            ));
        }
        rows.into()
    }
}

fn home_row<'a>(
    icon: Element<'a, Message>,
    label: Element<'a, Message>,
    trailing: Element<'a, Message>,
    message: Message,
    tokens: ThemeTokens,
) -> Element<'a, Message> {
    let body = row![
        icon,
        container(label).width(Length::Fill).clip(true),
        trailing
    ]
    .spacing(space::MD)
    .align_y(Alignment::Center);
    motion::hover(
        button(container(body).center_y(Length::Fill))
            .width(Length::Fill)
            .height(Length::Fixed(dim::COMMAND_ROW))
            .padding([0.0, space::MD])
            .style(theme::bare_button)
            .on_press(message),
        tokens.hover,
        tokens.radius_control(),
    )
}
