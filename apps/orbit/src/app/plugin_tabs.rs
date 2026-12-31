//! Plugin tabs: opening them, keeping their WebViews in step with the interface and drawing
//! the fallback where there is no WebView. Plugin tabs are never persisted.

use std::collections::BTreeMap;

use iced::widget::{button, column, container, scrollable, text, Column};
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
    /// "Open in window" of a tab, where the WebView has a window of its own.
    OpenWindow(u64),
}

struct Entry {
    view: TabView,
    fallback: plugin_sidebar::Panel,
}

/// An open tab: which declared tab it shows and the version its WebView, or its error, came from.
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

    /// Removes every WebView before the main window closes; none can be embedded afterwards.
    pub(super) fn shutdown(&mut self) {
        self.host.retain(|_| false);
        self.host.set_parent(None);
        self.views = Views::default();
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

        let shown = self.shown_plugin_view();
        if let Some(id) = shown {
            self.create_plugin_view(id);
        }
        self.plugin_tabs.host.show_only(shown);
    }

    /// The view of the tab on screen, unless Orbit draws something over it. A child WebView
    /// is always above what Orbit draws, so a plugin page would hide it.
    fn shown_plugin_view(&self) -> Option<u64> {
        let covered = self.input_overlay_active()
            || self.agent_inbox_open
            || self.git.is_open()
            || self.agent_options.is_open()
            || self.floating.is_visible()
            || self.remote_tabs.active_tab().is_some();
        match self.active_tab()?.content {
            TabContent::Plugin(id) if !covered => Some(id),
            _ => None,
        }
    }

    fn create_plugin_view(&mut self, id: u64) {
        let tabs = &mut self.plugin_tabs;
        if tabs.host.contains(id) || plugin_view::support() != WebViewSupport::Embedded {
            return;
        }
        self.open_plugin_view(id);
    }

    fn open_plugin_view(&mut self, id: u64) {
        let tabs = &mut self.plugin_tabs;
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
            Err(err) => {
                open.sha = Some(entry.view.plugin.sha256.clone());
                open.error = Some(err);
            }
        }
    }

    pub(super) fn plugin_tab_message(&mut self, msg: Msg) {
        match msg {
            Msg::Viewport(viewport) => self.plugin_tabs.host.set_viewport(viewport),
            Msg::OpenWindow(id) => {
                if let Some(open) = self.plugin_tabs.open.get_mut(&id) {
                    open.error = None;
                }
                self.open_plugin_view(id);
            }
            Msg::Tick => {
                // A window the user closed: its tab offers to open it again.
                for id in self.plugin_tabs.host.closed() {
                    self.plugin_tabs.views.close(&id.to_string());
                    if let Some(open) = self.plugin_tabs.open.get_mut(&id) {
                        open.sha = None;
                    }
                }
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
        let windowed = matches!(surface, TabSurface::OpenInWindow(_));
        if let Some(error) = &open.error {
            let message = if windowed {
                "Não foi possível abrir a janela ({err})"
            } else {
                "WebView indisponível ({err})"
            };
            body = body.push(
                text(trf(message, &[("err", error)]))
                    .size(12)
                    .color(tokens.danger),
            );
        }
        let explanation = if windowed {
            "Esta aba abre em uma janela própria. Fechar a aba fecha a janela."
        } else {
            "Esta aba precisa de um WebView, indisponível neste sistema. Os ganchos e comandos do plugin continuam funcionando."
        };
        body = body.push(text(tr(explanation)).size(12).color(tokens.text_secondary));
        if windowed {
            let label = if self.plugin_tabs.host.contains(id) {
                "Mostrar janela"
            } else {
                "Abrir em janela"
            };
            body = body.push(
                button(text(tr(label)).size(12))
                    .padding([6, 14])
                    .style(theme::primary_button)
                    .on_press(Message::PluginTab(Msg::OpenWindow(id))),
            );
        }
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use orbit_core::OrbitStorage;
    use orbit_plugins::grants::GrantStore;
    use serde_json::json;

    use super::*;

    fn tab_view(page: &str) -> TabView {
        let source = tempfile::tempdir().unwrap();
        let manifest = json!({
            "schemaVersion": 1, "id": "acme.board", "name": "Board", "version": "1.0.0",
            "engines": { "orbit": "*", "pluginApi": "1" },
            "capabilities": ["ui:tab"],
            "contributes": { "tabs": [
                { "id": "board", "title": "Board", "entry": "ui/index.html" }
            ] },
        });
        std::fs::write(source.path().join("plugin.json"), manifest.to_string()).unwrap();
        std::fs::create_dir(source.path().join("ui")).unwrap();
        std::fs::write(source.path().join("ui/index.html"), page).unwrap();
        let orbit = semver::Version::parse(env!("CARGO_PKG_VERSION")).unwrap();
        let plugin = orbit_plugins::inspect(source.path(), &orbit).unwrap();
        TabView {
            plugin_name: "Board".into(),
            tab: plugin.manifest.contributes.tabs[0].clone(),
            plugin,
            assets: None,
            grants: Arc::new(GrantStore::default()),
        }
    }

    /// An app with the plugin tab open, as if its WebView had been created.
    fn app() -> (OrbitApp, u64, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, _startup) =
            OrbitApp::with_storage(OrbitStorage::new(dir.path().to_path_buf()));
        app.first_run_open = false;
        app.whats_new.open = false;
        let view = tab_view("one");
        app.plugin_tabs.set_catalog(vec![view.clone()]);
        app.run_plugin_command("acme.board".into(), "tab:board".into());
        let id = app.shown_plugin_view().expect("the plugin tab is active");
        app.plugin_tabs.open.get_mut(&id).unwrap().sha = Some(view.plugin.sha256.clone());
        app.plugin_tabs.views.open(id.to_string(), view.plugin);
        (app, id, dir)
    }

    fn registered(app: &OrbitApp, id: u64) -> bool {
        let body = json!({ "v": 1, "id": "1", "view": id.to_string(), "method": "theme.current" });
        // Nothing is granted here: a known view is told so, an unknown one gets no id back.
        app.plugin_tabs
            .views
            .validate(
                &GrantStore::default(),
                &id.to_string(),
                "orbit-plugin://acme.board/ui/index.html",
                &body.to_string(),
            )
            .unwrap_err()
            .id
            .is_some()
    }

    #[test]
    fn a_tab_opens_once_and_its_view_goes_away_with_it() {
        let (mut app, id, _dir) = app();
        app.run_plugin_command("acme.board".into(), "tab:board".into());
        app.run_plugin_command("acme.board".into(), "tab:missing".into());
        app.sync_plugin_views();
        assert_eq!(app.plugin_tabs.open.len(), 1);
        assert!(registered(&app, id));

        let tab = app.active_tab().unwrap();
        assert!(!tab.is_persisted());
        let tab = tab.id;
        app.active_tabs_mut().unwrap().close_tab(tab);
        app.sync_plugin_views();
        assert!(app.plugin_tabs.open.is_empty());
        assert!(!registered(&app, id));
    }

    #[test]
    fn a_changed_or_missing_plugin_loses_its_view_and_its_error() {
        let (mut app, id, _dir) = app();
        app.plugin_tabs.set_catalog(vec![tab_view("two")]);
        app.plugin_tabs.open.get_mut(&id).unwrap().error = Some("failed".into());
        app.sync_plugin_views();
        assert!(!registered(&app, id));
        let open = &app.plugin_tabs.open[&id];
        assert!(open.sha.is_none() && open.error.is_none());

        let (mut app, id, _dir) = self::app();
        let _ = app.stop_plugin_host();
        app.sync_plugin_views();
        assert!(!registered(&app, id), "Safe Mode");
    }

    #[test]
    fn a_webview_that_failed_keeps_its_error_while_the_plugin_is_unchanged() {
        let (mut app, id, _dir) = app();
        app.plugin_tabs.open.get_mut(&id).unwrap().error = Some("failed".into());
        app.sync_plugin_views();
        app.sync_plugin_views();
        assert_eq!(app.plugin_tabs.open[&id].error.as_deref(), Some("failed"));
        assert!(!app.plugin_tabs.host.contains(id));
    }

    #[test]
    fn closing_orbit_forgets_every_view() {
        let (mut app, id, _dir) = app();
        app.plugin_tabs.shutdown();
        app.sync_plugin_views();
        assert!(app.plugin_tabs.host.is_empty() && !registered(&app, id));
    }

    #[test]
    fn a_view_is_never_shown_over_a_dialog() {
        let (mut app, id, _dir) = app();
        app.palette.open();
        assert_eq!(app.shown_plugin_view(), None, "palette");
        app.palette.close();
        app.agent_inbox_open = true;
        assert_eq!(app.shown_plugin_view(), None, "agent inbox");
        app.agent_inbox_open = false;
        let _ = app.git.open(None);
        assert_eq!(app.shown_plugin_view(), None, "git dialog");
        app.git.close();
        assert_eq!(app.shown_plugin_view(), Some(id));
    }

    #[cfg(all(feature = "browser", target_os = "linux"))]
    #[test]
    fn a_window_goes_away_with_its_tab_its_plugin_and_safe_mode() {
        // Closed by the user: the tab stays and offers to open it again.
        let (mut app, id, _dir) = app();
        let key = app.plugin_tabs.host.adopt(id);
        app.plugin_tabs.host.user_closed(id, key);
        app.plugin_tab_message(Msg::Tick);
        assert!(!app.plugin_tabs.host.contains(id) && !registered(&app, id));
        assert!(app.plugin_tabs.open[&id].sha.is_none());

        let close_tab = |app: &mut OrbitApp| {
            let tab = app.active_tab().unwrap().id;
            app.active_tabs_mut().unwrap().close_tab(tab);
        };
        let change = |app: &mut OrbitApp| app.plugin_tabs.set_catalog(vec![tab_view("two")]);
        let disable = |app: &mut OrbitApp| app.plugin_tabs.set_catalog(Vec::new());
        let safe_mode = |app: &mut OrbitApp| drop(app.stop_plugin_host());
        for end in [close_tab, change, disable, safe_mode] {
            let (mut app, id, _dir) = self::app();
            app.plugin_tabs.host.adopt(id);
            app.sync_plugin_views();
            assert!(app.plugin_tabs.host.contains(id), "another tick keeps it");
            end(&mut app);
            app.sync_plugin_views();
            assert!(app.plugin_tabs.host.is_empty() && !registered(&app, id));
        }
    }
}
