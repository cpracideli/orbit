//! The one GTK thread of Linux. GTK may only be used from the thread that initialised it, so the
//! integrated browser and the plugin windows all live on this `tao` event loop.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;

use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop, EventLoopBuilder, EventLoopProxy};
use tao::platform::run_return::EventLoopExtRunReturn;
use tao::platform::unix::{EventLoopBuilderExtUnix, WindowExtUnix};
use tao::window::{Icon, Window, WindowBuilder};
use wry::{NewWindowResponse, WebView, WebViewBuilder, WebViewBuilderExtUnix};

use crate::browser::{popup_action, BrowserEvent, PopupAction};
use crate::i18n::{tr, trf};

const ICON_RGBA: &[u8] = include_bytes!("../../../assets/icons/orbit-64.rgba");
const TIMEOUT: Duration = Duration::from_secs(10);

/// Identifies one window for the whole process; never reused.
pub type Key = u64;

pub fn next_key() -> Key {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// What the user's close button does.
pub enum Close {
    Hide(Box<dyn FnMut()>),
    Destroy(Box<dyn FnMut()>),
}

pub struct Slot {
    // Declared first: the WebView is destroyed before its window.
    pub webview: WebView,
    pub window: Window,
    pub close: Close,
}

pub type Windows = BTreeMap<Key, Slot>;

pub type Target = tao::event_loop::EventLoopWindowTarget<Command>;

type Job = Box<dyn FnOnce(&Target, &mut Windows) + Send>;

pub struct Command(Job);

static PROXY: Mutex<Option<EventLoopProxy<Command>>> = Mutex::new(None);

/// Creates a window with the WebView `builder` in it. Only called from a job.
pub fn open_window(
    target: &Target,
    title: &str,
    size: (f64, f64),
    builder: WebViewBuilder<'_>,
) -> Result<(Window, WebView), String> {
    let window = WindowBuilder::new()
        .with_title(title)
        .with_inner_size(LogicalSize::new(size.0, size.1))
        .with_window_icon(Icon::from_rgba(ICON_RGBA.to_vec(), 64, 64).ok())
        .build(target)
        .map_err(|err| err.to_string())?;
    // WebKitGTK needs a GTK container; `build(&window)` only works on X11.
    let vbox = window
        .default_vbox()
        .ok_or_else(|| "the window has no GTK container".to_string())?;
    let webview = builder.build_gtk(vbox).map_err(|err| err.to_string())?;
    Ok((window, webview))
}

fn run_thread(ready: mpsc::Sender<EventLoopProxy<Command>>) {
    // Panics without a display, which drops `ready` and reaches the caller as an error.
    let mut event_loop: EventLoop<Command> = EventLoopBuilder::with_user_event()
        .with_any_thread(true)
        .build();
    let _ = ready.send(event_loop.create_proxy());
    let mut windows = Windows::new();
    event_loop.run_return(move |event, target, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(Command(job)) => job(target, &mut windows),
            Event::WindowEvent {
                window_id,
                event: WindowEvent::CloseRequested,
                ..
            } => {
                let mut destroyed = None;
                for (key, slot) in &mut windows {
                    if slot.window.id() != window_id {
                        continue;
                    }
                    match &mut slot.close {
                        Close::Hide(notify) => {
                            slot.window.set_visible(false);
                            notify();
                        }
                        Close::Destroy(notify) => {
                            notify();
                            destroyed = Some(*key);
                        }
                    }
                }
                if let Some(key) = destroyed {
                    windows.remove(&key);
                }
            }
            _ => {}
        }
    });
}

fn start() -> Result<EventLoopProxy<Command>, String> {
    let mut proxy = PROXY.lock().map_err(|err| err.to_string())?;
    if let Some(proxy) = proxy.as_ref() {
        return Ok(proxy.clone());
    }
    let (ready_tx, ready_rx) = mpsc::channel();
    thread::Builder::new()
        .name("orbit-gtk".to_string())
        .spawn(move || run_thread(ready_tx))
        .map_err(|err| err.to_string())?;
    let started = ready_rx
        .recv_timeout(TIMEOUT)
        .map_err(|_| "GTK could not start".to_string())?;
    *proxy = Some(started.clone());
    Ok(started)
}

/// Runs `job` on the GTK thread and waits for its answer, starting the thread if needed. An
/// answer that arrives too late is handed to `abandon`, so no window is left behind.
pub fn call<T: Send + 'static>(
    job: impl FnOnce(&Target, &mut Windows) -> T + Send + 'static,
    abandon: impl FnOnce() + Send + 'static,
) -> Result<T, String> {
    let (tx, rx) = mpsc::channel();
    start()?
        .send_event(Command(Box::new(move |target, windows| {
            let _ = tx.send(job(target, windows));
        })))
        .map_err(|_| "the GTK thread stopped".to_string())?;
    rx.recv_timeout(TIMEOUT).map_err(|_| {
        post(move |_, _| abandon());
        "the GTK thread did not answer".to_string()
    })
}

/// Runs `job` later, only if the thread is already running.
pub fn post(job: impl FnOnce(&Target, &mut Windows) + Send + 'static) {
    if let Some(proxy) = PROXY.lock().ok().and_then(|proxy| proxy.clone()) {
        let _ = proxy.send_event(Command(Box::new(job)));
    }
}

/// Removes a window from the GTK thread.
pub fn close(key: Key) {
    post(move |_, windows| {
        windows.remove(&key);
    });
}

type Events = Arc<Mutex<VecDeque<BrowserEvent>>>;

fn push_event(events: &Events, event: BrowserEvent) {
    if let Ok(mut queue) = events.lock() {
        queue.push_back(event);
    }
}

/// The integrated browser window.
#[derive(Default)]
pub struct LinuxBrowser {
    key: Option<Key>,
    events: Events,
}

impl LinuxBrowser {
    pub fn is_running(&self) -> bool {
        self.key.is_some()
    }

    pub fn open_or_navigate(&mut self, url: &str) -> Result<(), String> {
        if self.key.is_some() {
            let url = url.to_string();
            self.with_window(move |slot, events| {
                if let Err(err) = slot.webview.load_url(&url) {
                    let message = trf(
                        "Falha ao abrir {url}: {err}",
                        &[("url", &url), ("err", &err)],
                    );
                    push_event(events, BrowserEvent::Error(message));
                }
            });
            return self.show();
        }
        let key = next_key();
        let url = url.to_string();
        let events = Arc::clone(&self.events);
        call(
            move |target, windows| {
                let nav_events = Arc::clone(&events);
                let title_events = Arc::clone(&events);
                let builder = WebViewBuilder::new()
                    .with_url(&url)
                    .with_new_window_req_handler(|url, _| match popup_action(&url) {
                        PopupAction::Allow => NewWindowResponse::Allow,
                        PopupAction::Deny => NewWindowResponse::Deny,
                    })
                    .with_navigation_handler(move |url| {
                        push_event(&nav_events, BrowserEvent::UrlChanged(url));
                        true
                    })
                    .with_document_title_changed_handler(move |title| {
                        push_event(&title_events, BrowserEvent::TitleChanged(title));
                    });
                let (window, webview) =
                    open_window(target, "Orbit Browser", (1100.0, 760.0), builder)?;
                push_event(&events, BrowserEvent::WindowShown);
                let close = Close::Hide(Box::new(move || {
                    push_event(&events, BrowserEvent::WindowHidden)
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
            move || close(key),
        )
        .and_then(|built| built)
        .map_err(|err| {
            trf(
                "Navegador integrado indisponível ({err}); usando navegador do sistema",
                &[("err", &err)],
            )
        })?;
        self.key = Some(key);
        Ok(())
    }

    fn with_window(&self, job: impl FnOnce(&Slot, &Events) + Send + 'static) {
        let Some(key) = self.key else {
            return;
        };
        let events = Arc::clone(&self.events);
        post(move |_, windows| {
            if let Some(slot) = windows.get(&key) {
                job(slot, &events);
            }
        });
    }

    fn running(&self) -> Result<(), String> {
        match self.key {
            Some(_) => Ok(()),
            None => Err(tr("Janela do navegador ainda não está aberta").to_string()),
        }
    }

    pub fn reload(&self) -> Result<(), String> {
        self.running()?;
        self.with_window(|slot, events| {
            if let Err(err) = slot.webview.reload() {
                let message = trf("Falha ao recarregar: {err}", &[("err", &err)]);
                push_event(events, BrowserEvent::Error(message));
            }
        });
        Ok(())
    }

    pub fn show(&self) -> Result<(), String> {
        self.running()?;
        self.with_window(|slot, events| {
            slot.window.set_visible(true);
            slot.window.set_focus();
            push_event(events, BrowserEvent::WindowShown);
        });
        Ok(())
    }

    pub fn hide(&self) {
        self.with_window(|slot, events| {
            slot.window.set_visible(false);
            push_event(events, BrowserEvent::WindowHidden);
        });
    }

    pub fn drain_events(&self) -> Vec<BrowserEvent> {
        self.events
            .lock()
            .map(|mut queue| queue.drain(..).collect())
            .unwrap_or_default()
    }

    pub fn shutdown(&mut self) {
        if let Some(key) = self.key.take() {
            close(key);
        }
    }
}
