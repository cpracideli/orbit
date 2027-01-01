//! The panel of the declarative plugin sidebars, drawn with Orbit's own widgets.

use iced::widget::text::Wrapping;
use iced::widget::{button, column, container, markdown, row, scrollable, text, Column, Space};
use iced::{Alignment, Element, Length, Padding, Pixels};
use orbit_plugins::sidebar::{Item, Node, Tone};

use super::{Message, OrbitApp};
use crate::i18n::tr;
use crate::links::{link_scheme, suspicious_link, SuspiciousLink};
use crate::plugin_host::{SidebarNotice, SidebarView};
use crate::theme::{self, ThemeTokens};

/// Indentation of one level of a tree.
const INDENT: f32 = 12.0;

/// One plugin sidebar as the UI holds it: its markdown is parsed once, when it arrives.
pub(super) struct Panel {
    view: SidebarView,
    /// One entry per node, empty for nodes that are not markdown.
    markdown: Vec<Vec<markdown::Item>>,
}

impl Panel {
    pub(super) fn new(view: SidebarView) -> Self {
        let markdown = view
            .nodes
            .iter()
            .map(|node| match node {
                Node::Markdown { text } => markdown::parse(text).collect(),
                _ => Vec::new(),
            })
            .collect();
        Self { view, markdown }
    }
}

impl OrbitApp {
    /// A link in plugin markdown: only http and https, and always confirmed, because the
    /// plugin chose the text shown for it.
    pub(super) fn plugin_link(&mut self, url: String) {
        if !matches!(link_scheme(&url).as_deref(), Some("http" | "https")) {
            self.block_notice = Some(tr("Esquema de link bloqueado por segurança").to_string());
            return;
        }
        self.pending_link_open = Some(super::PendingLinkOpen {
            external: true,
            // A sign of a disguised address says more than where the link came from.
            suspicious: suspicious_link(&url).unwrap_or(SuspiciousLink::FromPlugin),
            url,
        });
        self.sync_terminal_focus();
    }

    pub(super) fn view_plugin_sidebar(&self) -> Element<'_, Message> {
        let tokens = self.active_tokens;
        let mut panels = Column::new().spacing(18);
        for panel in &self.plugin_sidebars {
            panels = panels.push(view_panel(panel, tokens));
        }
        // The right padding keeps the scrollbar off the text.
        let list = scrollable(panels.padding(Padding {
            top: 12.0,
            right: 14.0,
            bottom: 12.0,
            left: 10.0,
        }))
        .direction(theme::thin_scroll())
        .height(Length::Fill)
        .style(theme::subtle_scrollbar);
        container(list)
            .width(Length::Fixed(self.side_layout().left))
            .height(Length::Fill)
            .style(theme::sidebar_container)
            .into()
    }
}

fn wrapped<'a>(value: &'a str, size: f32) -> iced::widget::Text<'a> {
    text(value)
        .size(size)
        .wrapping(Wrapping::WordOrGlyph)
        .width(Length::Fill)
}

fn badge<'a>(value: &'a str, tone: Tone, tokens: ThemeTokens) -> Element<'a, Message> {
    let color = match tone {
        Tone::Neutral => tokens.text_secondary,
        Tone::Success => tokens.success,
        Tone::Warning => tokens.warning,
        Tone::Danger => tokens.danger,
    };
    container(
        text(value)
            .size(11)
            .font(tokens.font_medium())
            .color(color)
            .wrapping(Wrapping::WordOrGlyph),
    )
    .padding([1, 6])
    .max_width(110.0)
    .style(move |_| container::Style {
        background: Some(tokens.bg_surface_alt.into()),
        border: iced::border::rounded(6),
        ..Default::default()
    })
    .into()
}

pub(super) fn view_panel(panel: &Panel, tokens: ThemeTokens) -> Element<'_, Message> {
    let view = &panel.view;
    let mut body = column![column![
        wrapped(&view.title, 13.0)
            .font(tokens.font_medium())
            .color(tokens.text_primary),
        row![
            text("Plugin:").size(11).color(tokens.text_muted),
            wrapped(&view.plugin_name, 11.0).color(tokens.text_muted),
        ]
        .spacing(4),
    ]
    .spacing(2)]
    .spacing(8);
    if let Some(notice) = view.notice {
        let message = match notice {
            SidebarNotice::Crashed => tr("O plugin parou com erro. Este é o conteúdo original."),
            SidebarNotice::Disabled => tr("Plugin parado depois de falhar várias vezes."),
        };
        body = body.push(wrapped(message, 12.0).color(tokens.warning));
    }
    for (node, parsed) in view.nodes.iter().zip(&panel.markdown) {
        body = body.push(match node {
            Node::List { items } | Node::Tree { items } => {
                let mut list = Column::new().spacing(2);
                list = push_items(list, items, 0, view, tokens);
                list.into()
            }
            Node::Markdown { .. } => view_markdown(parsed, tokens),
            Node::Badge { text, tone } => row![badge(text, *tone, tokens)].into(),
            Node::Button { label, command } => button(
                wrapped(label, 12.0)
                    .font(tokens.font_medium())
                    .align_x(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([6, 10])
            .style(theme::secondary_button)
            .on_press_maybe(run(view, Some(command)))
            .into(),
        });
    }
    body.into()
}

fn run(view: &SidebarView, command: Option<&String>) -> Option<Message> {
    command
        .filter(|_| view.runnable)
        .map(|command| Message::PluginStatusPressed {
            plugin: view.plugin.clone(),
            command: command.clone(),
        })
}

/// Depth is capped by the manifest limits, so the recursion is short.
fn push_items<'a>(
    mut list: Column<'a, Message>,
    items: &'a [Item],
    depth: usize,
    view: &'a SidebarView,
    tokens: ThemeTokens,
) -> Column<'a, Message> {
    for item in items {
        let mut line = row![
            Space::with_width(depth as f32 * INDENT),
            wrapped(&item.label, 12.0).color(tokens.text_secondary),
        ]
        .spacing(4)
        .align_y(Alignment::Center);
        if let Some(value) = &item.badge {
            line = line.push(badge(value, Tone::Neutral, tokens));
        }
        list = list.push(match run(view, item.command.as_ref()) {
            Some(message) => Element::from(
                button(line)
                    .width(Length::Fill)
                    .padding([3, 4])
                    .style(theme::nav_item_button(false))
                    .on_press(message),
            ),
            None => container(line).padding([3, 4]).into(),
        });
        list = push_items(list, &item.children, depth + 1, view, tokens);
    }
    list
}

/// Images are not drawn by this renderer, so markdown never fetches anything.
fn view_markdown(items: &[markdown::Item], tokens: ThemeTokens) -> Element<'_, Message> {
    markdown::view(
        items,
        markdown::Settings {
            h1_size: Pixels(16.0),
            h2_size: Pixels(15.0),
            h3_size: Pixels(14.0),
            h4_size: Pixels(13.0),
            code_size: Pixels(11.0),
            ..markdown::Settings::with_text_size(12)
        },
        markdown::Style {
            inline_code_highlight: markdown::Highlight {
                background: tokens.bg_surface_alt.into(),
                border: iced::border::rounded(3),
            },
            // Drawn over the space next to the code, which is about 3 px wide.
            inline_code_padding: Padding::from(1),
            inline_code_color: tokens.text_primary,
            link_color: tokens.accent,
        },
    )
    .map(|url| Message::PluginLinkPressed(url.to_string()))
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use iced::futures::{FutureExt, StreamExt};
    use orbit_core::OrbitStorage;
    use serde_json::json;

    use super::super::ActivityItem;
    use super::*;
    use crate::plugin_host::Update;
    use crate::plugins_settings::Msg as Plugins;

    const ID: &str = "acme.desk";

    /// What `orbit plugin install` leaves on disk.
    fn install(config: &std::path::Path) {
        let source = tempfile::tempdir().unwrap();
        let manifest = json!({
            "schemaVersion": 1, "id": ID, "name": "Desk", "version": "1.0.0",
            "engines": { "orbit": "*", "pluginApi": "1" },
            "capabilities": ["ui:sidebar"],
            "contributes": { "sidebar": { "title": "Desk", "nodes": [
                { "type": "markdown", "text": "[a](https://example.com) ![b](https://x.test/i.png)" }
            ] } },
        });
        std::fs::write(source.path().join("plugin.json"), manifest.to_string()).unwrap();
        let orbit = semver::Version::parse(env!("CARGO_PKG_VERSION")).unwrap();
        let inspected = orbit_plugins::inspect(source.path(), &orbit).unwrap();
        orbit_plugins::store::install(config, source.path(), &inspected, &orbit).unwrap();
    }

    fn app(installed: bool) -> (OrbitApp, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        if installed {
            install(dir.path());
        }
        let (mut app, _startup) =
            OrbitApp::with_storage(OrbitStorage::new(dir.path().to_path_buf()));
        app.startup_restore = crate::startup::StartupRestore::new();
        (app, dir)
    }

    fn finish_startup(app: &mut OrbitApp) {
        app.startup_restore.mark_window_ready();
        app.startup_restore.mark_agents_ready();
    }

    /// Passes on what the worker says until `count` sidebars are left.
    fn drain(
        app: &mut OrbitApp,
        updates: &mut iced::futures::channel::mpsc::UnboundedReceiver<Update>,
        count: usize,
    ) {
        let limit = Instant::now() + Duration::from_secs(15);
        while app.plugin_sidebars.len() != count {
            assert!(Instant::now() < limit);
            match updates.next().now_or_never().flatten() {
                Some(update) => drop(app.plugin_update(update)),
                None => std::thread::sleep(Duration::from_millis(5)),
            }
        }
    }

    /// Starts the worker the way the first tick after the startup does.
    fn load(app: &mut OrbitApp) {
        app.start_plugin_host();
        let mut updates = app.plugin_updates.take().unwrap();
        let _ = app.companion_sync();
        drain(app, &mut updates, 1);
        app.plugin_updates = Some(updates);
    }

    #[test]
    fn nothing_starts_before_the_startup_ends_or_without_plugins() {
        let (mut with, _dir) = app(true);
        let _ = with.companion_sync();
        assert!(with.plugin_host.is_none(), "still restoring");
        finish_startup(&mut with);
        let _ = with.companion_sync();
        assert!(with.plugin_host.is_some());

        let (mut without, _dir) = app(false);
        finish_startup(&mut without);
        let _ = without.companion_sync();
        assert!(without.plugin_host.is_none() && without.plugin_sidebars.is_empty());
    }

    #[test]
    fn safe_mode_takes_the_open_panel_away_and_gives_it_back() {
        let (mut app, _dir) = app(true);
        finish_startup(&mut app);
        load(&mut app);
        let _ = app.handle_activity_select(ActivityItem::Plugins);
        assert_eq!(app.shown_activity(), ActivityItem::Plugins);
        let late = Update::Sidebars(vec![app.plugin_sidebars[0].view.clone()]);

        let _ = app.handle_plugins(Plugins::SafeMode(true));
        assert!(app.plugin_host.is_none() && app.plugin_sidebars.is_empty());
        assert_eq!(app.shown_activity(), ActivityItem::Sessions);
        // What the stopped worker still had to say, and the next ticks, bring nothing back.
        let _ = app.plugin_update(late);
        let _ = app.companion_sync();
        assert!(app.plugin_host.is_none() && app.plugin_sidebars.is_empty());

        app.config.plugins.enabled = true;
        load(&mut app);
        assert_eq!(app.shown_activity(), ActivityItem::Plugins);
    }

    #[test]
    fn a_revoked_sidebar_closes_its_panel() {
        let (mut app, dir) = app(true);
        finish_startup(&mut app);
        load(&mut app);
        let _ = app.handle_activity_select(ActivityItem::Plugins);
        orbit_plugins::store::disable(dir.path(), ID).unwrap();
        app.plugin_host.as_ref().unwrap().refresh();
        let mut updates = app.plugin_updates.take().unwrap();
        drain(&mut app, &mut updates, 0);
        assert_eq!(app.shown_activity(), ActivityItem::Sessions);
    }

    #[test]
    fn a_sidebar_approved_in_a_terminal_shows_while_orbit_is_open() {
        let (mut app, dir) = app(false);
        app.check_plugin_approvals();
        finish_startup(&mut app);
        let _ = app.companion_sync();
        app.check_plugin_approvals();
        assert!(app.plugin_host.is_none(), "nothing was installed yet");

        // The first plugin ever: there is no worker to tell about it.
        install(dir.path());
        app.check_plugin_approvals();
        let mut updates = app.plugin_updates.take().unwrap();
        let _ = app.companion_sync();
        drain(&mut app, &mut updates, 1);

        // With nothing left to show, the worker does not look at the disk by itself.
        orbit_plugins::store::disable(dir.path(), ID).unwrap();
        app.check_plugin_approvals();
        drain(&mut app, &mut updates, 0);
        install(dir.path());
        app.check_plugin_approvals();
        drain(&mut app, &mut updates, 1);
    }

    #[test]
    fn safe_mode_ignores_what_is_approved_in_a_terminal() {
        let (mut app, dir) = app(false);
        finish_startup(&mut app);
        app.config.plugins.enabled = false;
        install(dir.path());
        app.check_plugin_approvals();
        assert!(app.plugin_host.is_none());
    }

    #[test]
    fn a_plugin_link_is_web_only_and_always_confirmed() {
        let (mut app, _dir) = app(false);
        for url in [
            "javascript:alert(1)",
            "JaVaScRiPt:alert(1)",
            " javascript:alert(1)",
            "file:///etc/passwd",
            "data:text/html,x",
            "vscode://file/x",
            "mailto:a@example.com",
            "//example.com",
            "example.com",
            "",
        ] {
            let _ = app.update(Message::PluginLinkPressed(url.into()));
            assert!(app.pending_link_open.is_none(), "{url}");
        }
        for (url, reason) in [
            ("https://example.com/", SuspiciousLink::FromPlugin),
            ("http://localhost:3000/", SuspiciousLink::FromPlugin),
            // The specific warning is not hidden by the generic one.
            ("https://github.com@evil.test/", SuspiciousLink::Userinfo),
            ("https://xn--gthub-cta.com/", SuspiciousLink::StrangeHost),
        ] {
            let _ = app.update(Message::PluginLinkPressed(url.into()));
            let pending = app.pending_link_open.take().unwrap();
            assert_eq!((pending.url.as_str(), pending.suspicious), (url, reason));
        }
    }
}
