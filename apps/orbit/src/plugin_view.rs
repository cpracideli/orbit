//! WebViews of plugin tabs (`contributes.tabs`), apart from [`crate::browser::NativeBrowser`]:
//! one view per tab, their own data directory, no pop-ups, downloads, external navigation,
//! device permissions or Windows sign-on. Assets and messages only go through the core in `orbit_plugins`.
//!
//! Windows and macOS embed them in the Orbit window and Linux opens each one in a window of its
//! own; elsewhere the tab shows its declared fallback.

use std::sync::Arc;

use orbit_plugins::assets::{AssetRoot, WebViewSupport};
use orbit_plugins::bridge::{Call, ErrorCode, Views};
use orbit_plugins::grants::GrantStore;
use orbit_plugins::manifest::Tab;
use orbit_plugins::scan::Plugin;
use serde_json::{json, Value};

/// One declared tab of an approved plugin.
#[derive(Debug, Clone)]
pub struct TabView {
    pub plugin: Plugin,
    /// Safe to draw.
    pub plugin_name: String,
    pub tab: Tab,
    /// The files to serve; absent without an embedded WebView or if they changed.
    #[cfg_attr(
        not(all(
            feature = "browser",
            any(windows, target_os = "linux", target_os = "macos")
        )),
        allow(dead_code)
    )]
    pub assets: Option<Arc<AssetRoot>>,
    pub grants: Arc<GrantStore>,
}

impl PartialEq for TabView {
    fn eq(&self, other: &Self) -> bool {
        self.plugin.manifest.id == other.plugin.manifest.id
            && self.plugin.sha256 == other.plugin.sha256
            && self.tab == other.tab
    }
}

impl Eq for TabView {}

/// What this build and machine can do for a plugin tab.
pub fn support() -> WebViewSupport {
    #[cfg(all(any(windows, target_os = "macos"), feature = "browser"))]
    if wry::webview_version().is_ok() {
        return WebViewSupport::Embedded;
    }
    #[cfg(all(target_os = "linux", feature = "browser"))]
    if wry::webview_version().is_ok() {
        return WebViewSupport::SeparateWindow;
    }
    WebViewSupport::Unavailable
}

/// The page's colors, answered to `theme.current`.
#[derive(Debug, Clone, PartialEq)]
pub struct PageTheme {
    pub dark: bool,
    pub background: String,
    pub surface: String,
    pub text: String,
    pub accent: String,
}

/// The answer to one message, and the command it asked the host to run.
#[derive(Debug, PartialEq)]
pub struct Reply {
    pub json: Option<String>,
    pub run: Option<(String, String)>,
}

/// Validates one message with the core and executes what Orbit can. Calls without an executor
/// (storage, events, files, network) are refused with `not_supported`.
pub fn answer(
    views: &Views,
    grants: &GrantStore,
    view: &str,
    origin: &str,
    body: &str,
    theme: &PageTheme,
) -> Reply {
    let failure = |id: Option<String>, code: ErrorCode, message: &str| {
        id.map(|id| {
            json!({ "v": 1, "id": id, "ok": false,
                    "error": { "code": code, "message": message } })
            .to_string()
        })
    };
    let request = match views.validate(grants, view, &document_origin(origin), body) {
        Ok(request) => request,
        Err(refusal) => {
            return Reply {
                json: failure(refusal.id, refusal.error.code, refusal.error.message),
                run: None,
            }
        }
    };
    let success = |result: Value| {
        Some(json!({ "v": 1, "id": request.id, "ok": true, "result": result }).to_string())
    };
    match request.call {
        Call::Theme => Reply {
            json: success(json!({
                "dark": theme.dark,
                "background": theme.background,
                "surface": theme.surface,
                "text": theme.text,
                "accent": theme.accent,
            })),
            run: None,
        },
        Call::RunCommand {
            command,
            args: Value::Null,
        } => Reply {
            json: success(Value::Null),
            run: Some((request.plugin, command)),
        },
        _ => Reply {
            json: failure(
                Some(request.id),
                ErrorCode::NotSupported,
                "not supported yet",
            ),
            run: None,
        },
    }
}

/// WebView2 serves a custom scheme as `http://<scheme>.<host>/`; both forms name one origin.
/// Only there is every request under that prefix answered by Orbit itself. WKWebView and
/// WebKitGTK would send it to the network, where `orbit-plugin.<id>` can be a real host.
fn document_origin(url: &str) -> String {
    origin_of(url, cfg!(windows))
}

fn origin_of(url: &str, webview2: bool) -> String {
    match url.strip_prefix("http://orbit-plugin.") {
        Some(rest) if webview2 => format!("orbit-plugin://{rest}"),
        _ => url.to_string(),
    }
}

#[cfg(all(any(windows, target_os = "macos"), feature = "browser"))]
pub use child_host::Host;

#[cfg(not(all(
    feature = "browser",
    any(windows, target_os = "linux", target_os = "macos")
)))]
pub use no_host::Host;

#[cfg(all(target_os = "linux", feature = "browser"))]
pub use window_host::Host;

#[cfg(not(all(
    feature = "browser",
    any(windows, target_os = "linux", target_os = "macos")
)))]
mod no_host {
    use super::TabView;
    use crate::browser::Viewport;

    /// No WebView is ever created on this system.
    #[derive(Default)]
    pub struct Host;

    impl Host {
        pub fn set_parent(&mut self, _: Option<isize>) {}
        pub fn set_viewport(&mut self, _: Viewport) {}
        pub fn closed(&mut self) -> Vec<u64> {
            Vec::new()
        }
        pub fn open(&mut self, _: u64, _: &TabView) -> Result<(), String> {
            Ok(())
        }
        pub fn contains(&self, _: u64) -> bool {
            false
        }
        pub fn is_empty(&self) -> bool {
            true
        }
        pub fn show_only(&mut self, _: Option<u64>) {}
        pub fn retain(&mut self, _: impl Fn(u64) -> bool) {}
        pub fn messages(&mut self) -> Vec<(u64, String, String)> {
            Vec::new()
        }
        pub fn reply(&self, _: u64, _: &str) {}
    }
}

/// Child WebViews of the Orbit window: WebView2 on Windows, WKWebView on macOS.
#[cfg(all(any(windows, target_os = "macos"), feature = "browser"))]
mod child_host {
    use std::collections::{BTreeMap, VecDeque};
    use std::num::NonZeroIsize;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use wry::dpi::{LogicalPosition, LogicalSize};
    use wry::raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, WindowHandle};
    use wry::{Rect, WebContext, WebView, WebViewBuilder};

    use super::{page, TabView, MAX_QUEUED};
    use crate::browser::Viewport;

    /// The main Orbit window: its `HWND` on Windows, its content `NSView` on macOS.
    struct ParentWindow(NonZeroIsize);

    impl HasWindowHandle for ParentWindow {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            #[cfg(windows)]
            let raw =
                RawWindowHandle::Win32(wry::raw_window_handle::Win32WindowHandle::new(self.0));
            #[cfg(target_os = "macos")]
            let raw = RawWindowHandle::AppKit(wry::raw_window_handle::AppKitWindowHandle::new(
                std::ptr::NonNull::new(self.0.get() as *mut std::ffi::c_void)
                    .ok_or(HandleError::Unavailable)?,
            ));
            // SAFETY: the main Orbit window and its view live until Orbit closes them on exit,
            // and `PluginTabs::shutdown` forgets the handle before that.
            Ok(unsafe { WindowHandle::borrow_raw(raw) })
        }
    }

    type Queue = Arc<Mutex<VecDeque<(u64, String, String)>>>;

    struct View {
        webview: WebView,
        visible: bool,
    }

    /// The child WebViews, used only from the UI thread, which is the main thread (AppKit
    /// requires it; wry refuses to create a WKWebView anywhere else).
    #[derive(Default)]
    pub struct Host {
        parent: Option<NonZeroIsize>,
        viewport: Option<Viewport>,
        views: BTreeMap<u64, View>,
        context: Option<WebContext>,
        queue: Queue,
    }

    fn rect(viewport: Viewport) -> Rect {
        Rect {
            position: LogicalPosition::new(viewport.x as f64, viewport.y as f64).into(),
            size: LogicalSize::new(
                viewport.width.max(0.0) as f64,
                viewport.height.max(0.0) as f64,
            )
            .into(),
        }
    }

    /// Apart from the browser's profile.
    fn data_dir() -> PathBuf {
        std::env::temp_dir().join("orbit-plugin-webview")
    }

    impl Host {
        pub fn closed(&mut self) -> Vec<u64> {
            Vec::new()
        }

        pub fn set_parent(&mut self, handle: Option<isize>) {
            self.parent = handle.and_then(NonZeroIsize::new);
        }

        pub fn set_viewport(&mut self, viewport: Viewport) {
            self.viewport = Some(viewport);
            for view in self.views.values() {
                let _ = view.webview.set_bounds(rect(viewport));
            }
        }

        /// Creates the hidden WebView of a tab, once the window and the area are known.
        pub fn open(&mut self, id: u64, tab: &TabView) -> Result<(), String> {
            let (Some(parent), Some(viewport), Some(assets)) =
                (self.parent, self.viewport, tab.assets.clone())
            else {
                return match tab.assets {
                    Some(_) => Ok(()),
                    None => Err("the plugin files cannot be served".to_string()),
                };
            };
            let queue = Arc::clone(&self.queue);
            let context = self
                .context
                .get_or_insert_with(|| WebContext::new(Some(data_dir())));
            let builder = WebViewBuilder::new_with_web_context(context)
                .with_bounds(rect(viewport))
                .with_visible(false);
            let webview = page(builder, id, tab, assets, move |origin, body| {
                if let Ok(mut queue) = queue.lock() {
                    if queue.len() < MAX_QUEUED {
                        queue.push_back((id, origin, body));
                    }
                }
            })
            .build_as_child(&ParentWindow(parent))
            .map_err(|err| err.to_string())?;
            self.views.insert(
                id,
                View {
                    webview,
                    visible: false,
                },
            );
            Ok(())
        }

        pub fn contains(&self, id: u64) -> bool {
            self.views.contains_key(&id)
        }

        pub fn is_empty(&self) -> bool {
            self.views.is_empty()
        }

        pub fn show_only(&mut self, shown: Option<u64>) {
            for (id, view) in &mut self.views {
                let visible = Some(*id) == shown;
                if view.visible != visible {
                    view.visible = visible;
                    let _ = view.webview.set_visible(visible);
                    if !visible {
                        let _ = view.webview.focus_parent();
                    }
                }
            }
        }

        pub fn retain(&mut self, keep: impl Fn(u64) -> bool) {
            self.views.retain(|id, view| {
                let kept = keep(*id);
                if !kept {
                    let _ = view.webview.focus_parent();
                }
                kept
            });
            // The id may be reused by a newer version of the plugin.
            if let Ok(mut queue) = self.queue.lock() {
                queue.retain(|(id, ..)| self.views.contains_key(id));
            }
        }

        pub fn messages(&mut self) -> Vec<(u64, String, String)> {
            self.queue
                .lock()
                .map(|mut queue| queue.drain(..).collect())
                .unwrap_or_default()
        }

        /// `json` is a JSON document, which is also a JavaScript literal.
        pub fn reply(&self, id: u64, json: &str) {
            if let Some(view) = self.views.get(&id) {
                let _ = view
                    .webview
                    .evaluate_script(&format!("window.__orbitReply({json})"));
            }
        }
    }
}

#[cfg(all(target_os = "linux", feature = "browser"))]
mod window_host {
    use std::collections::{BTreeMap, VecDeque};
    use std::sync::{Arc, Mutex};

    use wry::WebViewBuilder;

    use super::{page, TabView, MAX_QUEUED};
    use crate::browser::Viewport;
    use crate::linux_gtk::{self, Close, Key, Slot};

    type Queue<T> = Arc<Mutex<VecDeque<T>>>;

    /// One window per open plugin tab, on the shared GTK thread. Each window has a key that
    /// is never reused, so whatever a closed one still sends is recognised and dropped.
    #[derive(Default)]
    pub struct Host {
        views: BTreeMap<u64, Key>,
        messages: Queue<(u64, Key, String, String)>,
        closed: Queue<(u64, Key)>,
    }

    impl Host {
        pub fn set_parent(&mut self, _: Option<isize>) {}
        pub fn set_viewport(&mut self, _: Viewport) {}
        pub fn show_only(&mut self, _: Option<u64>) {}

        /// Opens the window of a tab, or brings it to the front.
        pub fn open(&mut self, id: u64, tab: &TabView) -> Result<(), String> {
            if let Some(&key) = self.views.get(&id) {
                linux_gtk::post(move |_, windows| {
                    if let Some(slot) = windows.get(&key) {
                        slot.window.set_visible(true);
                        slot.window.set_focus();
                    }
                });
                return Ok(());
            }
            let Some(assets) = tab.assets.clone() else {
                return Err("the plugin files cannot be served".to_string());
            };
            let key = linux_gtk::next_key();
            let title = format!(
                "{} - {}",
                tab.plugin_name,
                crate::plugin_host::tab_title(&tab.tab)
            );
            let tab = tab.clone();
            let messages = Arc::clone(&self.messages);
            let closed = Arc::clone(&self.closed);
            linux_gtk::call(
                move |target, windows| {
                    let builder = page(
                        WebViewBuilder::new(),
                        id,
                        &tab,
                        assets,
                        move |origin, body| {
                            if let Ok(mut queue) = messages.lock() {
                                if queue.len() < MAX_QUEUED {
                                    queue.push_back((id, key, origin, body));
                                }
                            }
                        },
                    );
                    let (window, webview) =
                        linux_gtk::open_window(target, &title, (900.0, 640.0), builder)?;
                    let close = Close::Destroy(Box::new(move || {
                        if let Ok(mut queue) = closed.lock() {
                            queue.push_back((id, key));
                        }
                    }));
                    windows.insert(
                        key,
                        Slot {
                            webview,
                            window,
                            close,
                        },
                    );
                    Ok::<_, String>(())
                },
                move || linux_gtk::close(key),
            )??;
            self.views.insert(id, key);
            Ok(())
        }

        /// The tabs whose window the user closed.
        pub fn closed(&mut self) -> Vec<u64> {
            let drained: Vec<(u64, Key)> = self
                .closed
                .lock()
                .map(|mut queue| queue.drain(..).collect())
                .unwrap_or_default();
            drained
                .into_iter()
                .filter(|(id, key)| {
                    let current = self.views.get(id) == Some(key);
                    if current {
                        self.views.remove(id);
                    }
                    current
                })
                .map(|(id, _)| id)
                .collect()
        }

        pub fn contains(&self, id: u64) -> bool {
            self.views.contains_key(&id)
        }

        pub fn is_empty(&self) -> bool {
            self.views.is_empty()
        }

        pub fn retain(&mut self, keep: impl Fn(u64) -> bool) {
            self.views.retain(|id, key| {
                let kept = keep(*id);
                if !kept {
                    linux_gtk::close(*key);
                }
                kept
            });
        }

        pub fn messages(&mut self) -> Vec<(u64, String, String)> {
            let drained: Vec<(u64, Key, String, String)> = self
                .messages
                .lock()
                .map(|mut queue| queue.drain(..).collect())
                .unwrap_or_default();
            drained
                .into_iter()
                .filter(|(id, key, ..)| self.views.get(id) == Some(key))
                .map(|(id, _, origin, body)| (id, origin, body))
                .collect()
        }

        /// `json` is a JSON document, which is also a JavaScript literal.
        pub fn reply(&self, id: u64, json: &str) {
            let Some(&key) = self.views.get(&id) else {
                return;
            };
            let script = format!("window.__orbitReply({json})");
            linux_gtk::post(move |_, windows| {
                if let Some(slot) = windows.get(&key) {
                    let _ = slot.webview.evaluate_script(&script);
                }
            });
        }

        /// A window that exists only on this side, for lifecycle tests without a display.
        #[cfg(test)]
        pub fn adopt(&mut self, id: u64) -> Key {
            let key = linux_gtk::next_key();
            self.views.insert(id, key);
            key
        }

        #[cfg(test)]
        pub fn receive(&self, id: u64, key: Key, body: &str) {
            let message = (id, key, String::new(), body.to_string());
            self.messages.lock().unwrap().push_back(message);
        }

        #[cfg(test)]
        pub fn user_closed(&self, id: u64, key: Key) {
            self.closed.lock().unwrap().push_back((id, key));
        }
    }

    impl Drop for Host {
        fn drop(&mut self) {
            self.retain(|_| false);
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_replaced_window_cannot_speak_or_close_for_the_new_one() {
            let mut host = Host::default();
            let old = host.adopt(1);
            host.retain(|_| false);
            let new = host.adopt(1);
            host.receive(1, old, "stale");
            host.receive(1, new, "fresh");
            let bodies: Vec<String> = host.messages().into_iter().map(|m| m.2).collect();
            assert_eq!(bodies, ["fresh"]);

            host.user_closed(1, old);
            assert!(host.closed().is_empty() && host.contains(1));
            host.user_closed(1, new);
            assert_eq!(host.closed(), [1]);
            assert!(host.is_empty());
        }
    }
}

/// Messages kept between two ticks; the rest are dropped.
#[cfg(all(
    feature = "browser",
    any(windows, target_os = "linux", target_os = "macos")
))]
const MAX_QUEUED: usize = 64;

#[cfg(all(
    feature = "browser",
    any(windows, target_os = "linux", target_os = "macos")
))]
use page::page;

/// The WebView setup both hosts share, so their restrictions cannot drift apart.
#[cfg(all(
    feature = "browser",
    any(windows, target_os = "linux", target_os = "macos")
))]
mod page {
    use std::borrow::Cow;
    use std::sync::Arc;

    use orbit_plugins::assets::AssetRoot;
    use orbit_plugins::bridge::MAX_MESSAGE_BYTES;
    use wry::http::{Request, Response};
    use wry::{NewWindowResponse, PermissionResponse, WebViewBuilder};

    use super::{document_origin, TabView};

    /// Serves `tab` from the core, keeps it on its own origin and denies everything no
    /// capability covers. `message` receives the origin and body of each page message.
    pub fn page<'a>(
        builder: WebViewBuilder<'a>,
        view: u64,
        tab: &TabView,
        assets: Arc<AssetRoot>,
        message: impl Fn(String, String) + 'static,
    ) -> WebViewBuilder<'a> {
        let url = assets.url(&tab.tab);
        let grants = Arc::clone(&tab.grants);
        let own = format!("orbit-plugin://{}/", tab.plugin.manifest.id);
        builder
            .with_incognito(true)
            .with_initialization_script(init_script(view))
            .with_custom_protocol("orbit-plugin".into(), move |_, request| {
                let url = request.uri().to_string();
                respond(assets.resolve(&document_origin(&url), &grants).ok())
            })
            .with_ipc_handler(move |request: Request<String>| {
                let origin = request.uri().to_string();
                let body = request.into_body();
                if body.len() <= MAX_MESSAGE_BYTES {
                    message(origin, body);
                }
            })
            .with_navigation_handler(move |url| document_origin(&url).starts_with(&own))
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_download_started_handler(|_, _| false)
            // Camera, microphone, location, clipboard: no capability covers them. On macOS wry
            // only asks about the camera and microphone; WebKit decides the rest.
            .with_permission_handler(|_| PermissionResponse::Deny)
            .with_url(url)
    }

    fn init_script(view: u64) -> String {
        format!(
            r#"(() => {{
  const waiting = new Map();
  let next = 0;
  const call = (method, params) => new Promise((resolve, reject) => {{
    const id = String(++next);
    waiting.set(id, {{ resolve, reject }});
    window.ipc.postMessage(JSON.stringify({{ v: 1, id, view: "{view}", method, params }}));
  }});
  window.__orbitReply = (m) => {{
    const w = waiting.get(m.id);
    if (!w) return;
    waiting.delete(m.id);
    m.ok ? w.resolve(m.result) : w.reject(m.error);
  }};
  window.orbit = Object.freeze({{
    apiVersion: 1,
    call,
    commands: {{ run: (id, args) => call("commands.run", {{ id, args }}) }},
    theme: {{ current: () => call("theme.current") }},
  }});
}})();"#
        )
    }

    fn respond(asset: Option<orbit_plugins::assets::Asset>) -> Response<Cow<'static, [u8]>> {
        let mut builder = Response::builder();
        let body = match asset {
            Some(asset) => {
                for (name, value) in asset.headers() {
                    builder = builder.header(name, value);
                }
                Cow::Owned(asset.bytes)
            }
            None => {
                builder = builder.status(404);
                Cow::Borrowed(&[][..])
            }
        };
        builder
            .body(body)
            .unwrap_or_else(|_| Response::new(Cow::Borrowed(&[][..])))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_webview2_maps_its_http_form_to_the_plugin_scheme() {
        let http = "http://orbit-plugin.dev.a/ui/index.html";
        assert_eq!(origin_of(http, true), "orbit-plugin://dev.a/ui/index.html");
        assert_eq!(origin_of(http, false), http, "a real host elsewhere");
        for webview2 in [true, false] {
            for url in ["https://example.com/", "orbit-plugin://dev.a/ui/index.html"] {
                assert_eq!(origin_of(url, webview2), url);
            }
        }
        assert_eq!(document_origin(http), origin_of(http, cfg!(windows)));
    }

    #[test]
    fn answers_match_the_sdk_schema() {
        let dir = tempfile::tempdir().unwrap();
        let manifest = json!({
            "schemaVersion": 1, "id": "dev.a", "name": "A", "version": "1.0.0",
            "engines": { "orbit": "*", "pluginApi": "1" },
            "capabilities": ["ui:tab", "storage"],
        });
        std::fs::write(dir.path().join("plugin.json"), manifest.to_string()).unwrap();
        let plugin = orbit_plugins::inspect(dir.path(), &semver::Version::new(1, 0, 0)).unwrap();
        let mut grants = GrantStore::default();
        grants.approve(&plugin);
        let mut views = Views::default();
        views.open("1", plugin);
        let theme = PageTheme {
            dark: true,
            background: "#000000".into(),
            surface: "#111111".into(),
            text: "#ffffff".into(),
            accent: "#3366ff".into(),
        };
        let ask = |method: &str, params: Value| {
            let body =
                json!({ "v": 1, "id": "1", "view": "1", "method": method, "params": params });
            let origin = "orbit-plugin://dev.a/";
            let reply = answer(&views, &grants, "1", origin, &body.to_string(), &theme);
            let reply: Value = serde_json::from_str(&reply.json.unwrap()).unwrap();
            crate::sdk_schema::assert_fits("BridgeReply", &reply);
            reply
        };
        let reply = ask("theme.current", json!({}));
        crate::sdk_schema::assert_fits("ThemeTokens", &reply["result"]);
        let refused = ask("storage.get", json!({ "key": "k" }));
        assert_eq!(refused["error"]["code"], "not_supported");
    }

    #[test]
    fn a_message_from_an_unknown_view_gets_no_answer_and_runs_nothing() {
        let theme = PageTheme {
            dark: true,
            background: "#000000".into(),
            surface: "#111111".into(),
            text: "#ffffff".into(),
            accent: "#3366ff".into(),
        };
        let body = r#"{"v":1,"id":"1","view":"1","method":"theme.current"}"#;
        let reply = answer(
            &Views::default(),
            &GrantStore::default(),
            "1",
            "orbit-plugin://dev.a/",
            body,
            &theme,
        );
        assert_eq!(
            reply,
            Reply {
                json: None,
                run: None
            }
        );
    }
}
