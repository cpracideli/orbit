//! Plugin tabs: opening them, keeping their WebViews in step with the interface and drawing
//! the fallback where there is no WebView. Plugin tabs are never persisted.

use std::collections::BTreeMap;

use iced::widget::{column, container, scrollable, text, Column};
use iced::{Color, Element, Length};
use orbit_plugins::assets::{TabSurface, WebViewSupport};
use orbit_plugins::bridge::Views;

use super::{plugin_sidebar, Message, OrbitApp};
use crate::i18n::{tr, trf};
use crate::plugin_host::SidebarView;
use crate::plugin_view::{self, Host, PageTheme, TabView};
use crate::tabs::{TabContent, TerminalTab};
use crate::theme;

#[derive(Debug, Clone)]
pub enum Msg {
    Viewport(crate::browser::Viewport),
    Tick,
}

struct Entry {
    view: TabView,
    fallback: plugin_sidebar::Panel,
}

/// An open tab: which declared tab it shows and the version its WebView was made from.
struct Open {
    plugin: String,
    tab: String,
    sha: Option<String>,
    error: Option<String>,
}

#[derive(Default)]
pub(super) struct PluginTabs {
    catalog: Vec<Entry>,
    open: BTreeMap<u64, Open>,
    next: u64,
    views: Views,
    host: Host,
}

impl PluginTabs {
    fn entry(&self, plugin: &str, tab: &str) -> Option<&Entry> {
        self.catalog
            .iter()
            .find(|e| e.view.plugin.manifest.id == plugin && e.view.tab.id == tab)
    }

    pub(super) fn set_catalog(&mut self, tabs: Vec<TabView>) {
        self.catalog = tabs
            .into_iter()
            .map(|view| {
                let fallback = plugin_sidebar::Panel::new(SidebarView {
                    plugin: view.plugin.manifest.id.clone(),
                    plugin_name: view.plugin_name.clone(),
                    title: crate::plugin_host::tab_title(&view.tab),
                    nodes: crate::plugin_host::safe_nodes(&view.tab.fallback),
                    runnable: view.plugin.manifest.process.is_some(),
                    notice: None,
                });
                Entry { view, fallback }
            })
            .collect();
    }

    pub(super) fn set_parent(&mut self, hwnd: Option<isize>) {
        self.host.set_parent(hwnd);
    }

    pub(super) fn has_webview(&self) -> bool {
        !self.host.is_empty()
    }

    fn close(&mut self, id: u64) {
        self.views.close(&id.to_string());
        self.host.retain(|other| other != id);
    }
}

fn hex(color: Color) -> String {
    let [r, g, b, _] = color.into_rgba8();
    format!("#{r:02x}{g:02x}{b:02x}")
}

impl OrbitApp {
    /// Runs a palette entry or button of a plugin: a command, or `tab:<id>` to open a tab.
    /// Manifest ids cannot contain `:`.
    pub(super) fn run_plugin_command(&mut self, plugin: String, command: String) {
        match command.strip_prefix("tab:") {
            Some(tab) => self.open_plugin_tab(&plugin, tab),
            None => {
                if let Some(host) = &self.plugin_host {
                    host.run(plugin, command);
                }
            }
        }
    }

    fn open_plugin_tab(&mut self, plugin: &str, tab: &str) {
        let Some(entry) = self.plugin_tabs.entry(plugin, tab) else {
            return;
        };
        let title = crate::plugin_host::tab_title(&entry.view.tab);
        let same: Vec<u64> = self
            .plugin_tabs
            .open
            .iter()
            .filter(|(_, o)| o.plugin == plugin && o.tab == tab)
            .map(|(id, _)| *id)
            .collect();
        let existing = self.active_tabs_mut().and_then(|tabs| {
            tabs.tabs()
                .iter()
                .find(|t| matches!(t.content, TabContent::Plugin(id) if same.contains(&id)))
                .map(|t| t.id)
        });
        if let Some(id) = existing {
            if let Some(tabs) = self.active_tabs_mut() {
                tabs.select_tab(id);
            }
        } else {
            let id = self.plugin_tabs.next + 1;
            let Some(tabs) = self.active_tabs_mut() else {
                return;
            };
            tabs.open_plugin_tab(id, title);
            self.plugin_tabs.next = id;
            self.plugin_tabs.open.insert(
                id,
                Open {
                    plugin: plugin.to_string(),
                    tab: tab.to_string(),
                    sha: None,
                    error: None,
                },
            );
        }
        self.sync_terminal_focus();
    }

    /// Runs after every update: drops the views of closed tabs and of plugins that were
    /// disabled, revoked or changed (Safe Mode empties the catalog), and shows only the view
    /// of the tab on screen, never over an overlay.
    pub fn sync_plugin_views(&mut self) {
        if self.plugin_tabs.open.is_empty() {
            return;
        }
        let mut live = Vec::new();
        for manager in self.workspace_tabs.values() {
            live.extend(manager.tabs().iter().filter_map(|t| match t.content {
                TabContent::Plugin(id) => Some(id),
                _ => None,
            }));
        }
        let closed: Vec<u64> = self
            .plugin_tabs
            .open
            .keys()
            .filter(|id| !live.contains(id))
            .copied()
            .collect();
        for id in closed {
            self.plugin_tabs.close(id);
            self.plugin_tabs.open.remove(&id);
        }
        let stale: Vec<u64> = self
            .plugin_tabs
            .open
            .iter()
            .filter(|(_, open)| {
                open.sha.as_ref().is_some_and(|sha| {
                    self.plugin_tabs
                        .entry(&open.plugin, &open.tab)
                        .is_none_or(|e| e.view.plugin.sha256 != *sha)
                })
            })
            .map(|(id, _)| *id)
            .collect();
        for id in stale {
            self.plugin_tabs.close(id);
            if let Some(open) = self.plugin_tabs.open.get_mut(&id) {
                open.sha = None;
                open.error = None;
            }
        }

        let covered = self.input_overlay_active()
            || self.agent_inbox_open
            || self.remote_tabs.active_tab().is_some();
        let shown = match self.active_tab().map(|t| &t.content) {
            Some(TabContent::Plugin(id)) if !covered => Some(*id),
            _ => None,
        };
        if let Some(id) = shown {
            self.create_plugin_view(id);
        }
        self.plugin_tabs.host.show_only(shown);
    }

    fn create_plugin_view(&mut self, id: u64) {
        let tabs = &mut self.plugin_tabs;
        if tabs.host.contains(id) || plugin_view::support() != WebViewSupport::Embedded {
            return;
        }
        let Some(open) = tabs.open.get_mut(&id) else {
            return;
        };
        if open.error.is_some() {
            return;
        }
        let Some(entry) = tabs
            .catalog
            .iter()
            .find(|e| e.view.plugin.manifest.id == open.plugin && e.view.tab.id == open.tab)
        else {
            return;
        };
        match tabs.host.open(id, &entry.view) {
            Ok(()) if tabs.host.contains(id) => {
                open.sha = Some(entry.view.plugin.sha256.clone());
                tabs.views.open(id.to_string(), entry.view.plugin.clone());
            }
            Ok(()) => {}
            Err(err) => open.error = Some(err),
        }
    }

    pub(super) fn plugin_tab_message(&mut self, msg: Msg) {
        match msg {
            Msg::Viewport(viewport) => self.plugin_tabs.host.set_viewport(viewport),
            Msg::Tick => {
                let t = self.active_tokens;
                let colors = PageTheme {
                    dark: !t.is_light,
                    background: hex(t.bg_root),
                    surface: hex(t.bg_surface),
                    text: hex(t.text_primary),
                    accent: hex(t.accent),
                };
                for (id, origin, body) in self.plugin_tabs.host.messages() {
                    let Some(entry) = self
                        .plugin_tabs
                        .open
                        .get(&id)
                        .and_then(|o| self.plugin_tabs.entry(&o.plugin, &o.tab))
                    else {
                        continue;
                    };
                    let reply = plugin_view::answer(
                        &self.plugin_tabs.views,
                        &entry.view.grants,
                        &id.to_string(),
                        &origin,
                        &body,
                        &colors,
                    );
                    if let Some(json) = reply.json {
                        self.plugin_tabs.host.reply(id, &json);
                    }
                    if let (Some((plugin, command)), Some(host)) = (reply.run, &self.plugin_host) {
                        host.run(plugin, command);
                    }
                }
            }
        }
    }

    pub(super) fn view_plugin_tab(&self, tab: &TerminalTab, id: u64) -> Element<'_, Message> {
        let tokens = self.active_tokens;
        let open = self.plugin_tabs.open.get(&id);
        let entry = open.and_then(|o| self.plugin_tabs.entry(&o.plugin, &o.tab));
        let (Some(open), Some(entry)) = (open, entry) else {
            let name = tab.custom_title.as_deref().unwrap_or("Plugin");
            return notice_page(
                trf(
                    "{name}: esta aba de plugin não está mais disponível.",
                    &[("name", &name)],
                ),
                tokens,
            );
        };
        let surface = entry.view.tab.surface(plugin_view::support());
        if matches!(surface, TabSurface::WebView) && open.error.is_none() {
            return crate::webview_slot::WebViewSlot::new(tokens.bg_root, |viewport| {
                Message::PluginTab(Msg::Viewport(viewport))
            })
            .into();
        }
        let mut body = Column::new().spacing(12).max_width(640);
        if let Some(error) = &open.error {
            body = body.push(
                text(trf("WebView2 indisponível ({err})", &[("err", error)]))
                    .size(12)
                    .color(tokens.danger),
            );
        }
        body = body.push(
            text(tr(
                "Esta aba precisa de um WebView, indisponível neste sistema. Os ganchos e comandos do plugin continuam funcionando.",
            ))
            .size(12)
            .color(tokens.text_secondary),
        );
        body = body.push(plugin_sidebar::view_panel(&entry.fallback, tokens));
        container(
            scrollable(container(body).padding(20).center_x(Length::Fill))
                .direction(theme::thin_scroll())
                .style(theme::subtle_scrollbar),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    }
}

fn notice_page<'a>(message: String, tokens: crate::theme::ThemeTokens) -> Element<'a, Message> {
    container(column![text(message).size(13).color(tokens.text_secondary)])
        .padding(20)
        .center_x(Length::Fill)
        .height(Length::Fill)
        .into()
}
