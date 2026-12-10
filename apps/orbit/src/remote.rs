//! Orbit Remote (desktop side): persisted settings, connection state machine,
//! reconnecting relay subscription and minimal message handling.
//!
//! The view lives in [`crate::remote_settings`]; `app.rs` only owns a
//! [`RemoteState`] field and forwards [`RemoteMsg`] values.
//!
//! TODO(Fase B): stream terminals (Subscribe/Ack/TerminalOutput/Input), agent
//! status, approvals and StartAgent. For now only Hello, Ping and
//! ListWorkspaces are answered; every other message is logged and ignored.

use std::collections::BTreeSet;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, Utc};
use iced::futures::{SinkExt, Stream};
use iced::{Subscription, Task};
use orbit_core::remote::{
    RemoteAgentStatus, RemoteMessage, RemoteSessionKind, RemoteSessionSummary,
    RemoteWorkspaceSummary, PROTOCOL_VERSION,
};
use orbit_core::{AgentStatus, SessionId, Workspace};
use orbit_remote_client::{
    to_ws_endpoint, ClientError, DesktopEvent, DesktopHandle, DesktopIdentity, PairedDevice,
    PairingOffer,
};
use qrcode::{Color as QrColor, EcLevel, QrCode};
use serde::{Deserialize, Serialize};

/// File (inside the Orbit config dir) holding relay URL, identity and devices.
pub const REMOTE_FILE_NAME: &str = "remote.json";
/// Name the desktop announces in `Hello` replies.
const DESKTOP_HELLO_NAME: &str = "Orbit Desktop";
const MAX_BACKOFF_SECS: u64 = 30;
const MAX_ERROR_CHARS: usize = 90;

/// Persisted Orbit Remote settings (`remote.json`, mode 0600 on Unix because
/// it contains the desktop's static private key).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RemoteSettings {
    /// Relay base URL (`https://...`); empty means Orbit Remote is off.
    #[serde(default)]
    pub relay_url: String,
    /// Desktop static identity, generated the first time a relay is set.
    #[serde(default)]
    pub identity: Option<DesktopIdentity>,
    /// Devices authorized to reconnect.
    #[serde(default)]
    pub devices: Vec<PairedDevice>,
}

impl RemoteSettings {
    pub fn path_in(config_dir: &Path) -> PathBuf {
        config_dir.join(REMOTE_FILE_NAME)
    }

    /// Loads settings, defaulting only when the file does not exist.
    pub fn load(path: &Path) -> io::Result<Self> {
        let raw = match std::fs::read_to_string(path) {
            Ok(raw) => raw,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(err) => return Err(err),
        };
        serde_json::from_str::<Self>(&raw)
            .map(Self::sanitized)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
    }

    /// Atomically writes settings and restricts permissions to the owner.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let bytes = serde_json::to_vec_pretty(self)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err.to_string()))?;
        orbit_core::atomic_write(path, &bytes)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        }
        Ok(())
    }

    fn sanitized(mut self) -> Self {
        self.relay_url = normalize_relay_url(&self.relay_url);
        let mut seen = BTreeSet::new();
        self.devices.retain(|d| seen.insert(d.device_id.clone()));
        self
    }

    pub fn is_enabled(&self) -> bool {
        !self.relay_url.is_empty()
    }
}

/// Trims whitespace and trailing slashes from a relay URL.
pub fn normalize_relay_url(raw: &str) -> String {
    raw.trim().trim_end_matches('/').to_string()
}

/// Validates a (normalized) relay URL; empty is valid and means "off".
pub fn validate_relay_url(url: &str) -> Result<(), String> {
    if url.is_empty() {
        return Ok(());
    }
    to_ws_endpoint(url, "/ws/desktop")
        .map(|_| ())
        .map_err(|_| "Use uma URL http://, https://, ws:// ou wss://".to_string())
}

/// Exponential reconnect delay: 1, 2, 4, 8, 16, 30, 30... seconds.
pub fn backoff_delay(attempt: u32) -> Duration {
    let exp = attempt.saturating_sub(1).min(16);
    Duration::from_secs((1u64 << exp).min(MAX_BACKOFF_SECS))
}

/// Connection status shown in Settings and in the status bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionStatus {
    Off,
    Connecting { attempt: u32 },
    Connected,
    Error { message: String },
}

impl ConnectionStatus {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Off => "Desligado",
            Self::Connecting { .. } => "Conectando",
            Self::Connected => "Conectado",
            Self::Error { .. } => "Erro",
        }
    }
}

/// QR matrix ready to be drawn (`dark[y * width + x]`), without quiet zone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrMatrix {
    pub width: usize,
    pub dark: Vec<bool>,
}

impl QrMatrix {
    pub fn encode(data: &str) -> Option<Self> {
        let code = QrCode::with_error_correction_level(data.as_bytes(), EcLevel::M).ok()?;
        let width = code.width();
        let dark = code
            .to_colors()
            .into_iter()
            .map(|c| c == QrColor::Dark)
            .collect();
        Some(Self { width, dark })
    }

    pub fn is_dark(&self, x: usize, y: usize) -> bool {
        self.dark.get(y * self.width + x).copied().unwrap_or(false)
    }
}

/// Pairing panel state.
#[derive(Debug, Clone, PartialEq)]
pub enum PairingUi {
    Idle,
    Requesting,
    Showing { offer: PairingOffer, qr: QrMatrix },
    Done { device_name: String },
    Failed(String),
}

/// `DesktopHandle` wrapper so it can travel inside `Message` (Debug + Clone).
#[derive(Clone)]
pub struct RemoteHandle(pub DesktopHandle);

impl fmt::Debug for RemoteHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RemoteHandle({})", self.0.desktop_id())
    }
}

/// Events produced by the reconnecting relay worker subscription.
#[derive(Debug, Clone)]
pub enum WorkerEvent {
    Connecting { attempt: u32 },
    Connected(RemoteHandle),
    Event(DesktopEvent),
    Lost { message: String },
}

#[derive(Debug, Clone)]
pub enum RemoteMsg {
    UrlInputChanged(String),
    ApplyUrl,
    Worker(u64, WorkerEvent),
    RequestPairing,
    PairingReady(u64, Result<PairingOffer, String>),
    CancelPairing,
    Tick,
    Revoke(String),
    RevokeDone(String, Result<(), String>),
    Sent(Result<(), String>),
}

pub struct RemoteState {
    path: PathBuf,
    pub(crate) settings: RemoteSettings,
    shared_devices: Arc<Mutex<Vec<PairedDevice>>>,
    pub(crate) url_input: String,
    pub(crate) url_error: Option<String>,
    pub(crate) save_error: Option<String>,
    pub(crate) status: ConnectionStatus,
    handle: Option<RemoteHandle>,
    generation: u64,
    pub(crate) connected: BTreeSet<String>,
    pub(crate) pairing: PairingUi,
    pub(crate) now: DateTime<Utc>,
}

impl RemoteState {
    pub fn load(config_dir: &Path) -> Self {
        let path = RemoteSettings::path_in(config_dir);
        let (settings, load_error) = match RemoteSettings::load(&path) {
            Ok(settings) => (settings, None),
            Err(err) => (
                RemoteSettings::default(),
                Some(format!(
                    "Não foi possível carregar {REMOTE_FILE_NAME}: {err}"
                )),
            ),
        };
        let needs_identity = settings.is_enabled() && settings.identity.is_none();
        let mut state = Self::with_settings(path, settings);
        state.save_error = load_error;
        if needs_identity {
            // Hand-edited remote.json with only a relay URL: create the identity now.
            state.settings.identity = Some(DesktopIdentity::generate());
            state.persist();
        }
        state
    }

    fn with_settings(path: PathBuf, settings: RemoteSettings) -> Self {
        let status = if settings.is_enabled() {
            ConnectionStatus::Connecting { attempt: 0 }
        } else {
            ConnectionStatus::Off
        };
        Self {
            path,
            url_input: settings.relay_url.clone(),
            shared_devices: Arc::new(Mutex::new(settings.devices.clone())),
            settings,
            url_error: None,
            save_error: None,
            status,
            handle: None,
            generation: 0,
            connected: BTreeSet::new(),
            pairing: PairingUi::Idle,
            now: Utc::now(),
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.settings.is_enabled()
    }

    pub fn devices(&self) -> &[PairedDevice] {
        &self.settings.devices
    }

    pub fn connected_count(&self) -> usize {
        self.connected.len()
    }

    pub fn can_pair(&self) -> bool {
        self.handle.is_some()
            && self.status == ConnectionStatus::Connected
            && !matches!(self.pairing, PairingUi::Requesting)
    }

    /// Seconds left on the displayed pairing offer.
    pub fn pairing_seconds_left(&self) -> Option<i64> {
        match &self.pairing {
            PairingUi::Showing { offer, .. } => {
                Some((offer.expires_at - self.now).num_seconds().max(0))
            }
            _ => None,
        }
    }

    pub fn subscription(&self) -> Subscription<RemoteMsg> {
        let mut subs = Vec::new();
        if let (true, Some(identity)) = (self.is_enabled(), self.settings.identity.clone()) {
            let generation = self.generation;
            let url = self.settings.relay_url.clone();
            subs.push(Subscription::run_with_id(
                ("orbit-remote", generation, url.clone()),
                relay_worker(generation, url, identity, self.shared_devices.clone()),
            ));
        }
        if matches!(self.pairing, PairingUi::Showing { .. }) {
            subs.push(iced::time::every(Duration::from_secs(1)).map(|_| RemoteMsg::Tick));
        }
        Subscription::batch(subs)
    }

    /// Applies a message. `workspaces` is only evaluated when a device asks
    /// for `ListWorkspaces`.
    pub fn update(
        &mut self,
        msg: RemoteMsg,
        workspaces: impl FnOnce() -> Vec<RemoteWorkspaceSummary>,
    ) -> Task<RemoteMsg> {
        match msg {
            RemoteMsg::UrlInputChanged(value) => {
                self.url_input = value;
                self.url_error = None;
            }
            RemoteMsg::ApplyUrl => self.apply_url(),
            RemoteMsg::Worker(generation, event) => {
                if generation == self.generation {
                    return self.on_worker_event(event, workspaces);
                }
            }
            RemoteMsg::RequestPairing => {
                if let (true, Some(handle)) = (self.can_pair(), self.handle.clone()) {
                    self.pairing = PairingUi::Requesting;
                    let generation = self.generation;
                    return Task::perform(
                        async move { handle.0.request_pairing().await.map_err(short_error) },
                        move |res| RemoteMsg::PairingReady(generation, res),
                    );
                }
            }
            RemoteMsg::PairingReady(generation, result) => {
                if generation != self.generation || self.pairing != PairingUi::Requesting {
                    return Task::none();
                }
                self.now = Utc::now();
                self.pairing = match result {
                    Ok(offer) => match QrMatrix::encode(&offer.pairing_url) {
                        Some(qr) => PairingUi::Showing { offer, qr },
                        None => PairingUi::Failed("Falha ao gerar o QR code".to_string()),
                    },
                    Err(err) => PairingUi::Failed(err),
                };
            }
            RemoteMsg::CancelPairing => self.cancel_pairing(),
            RemoteMsg::Tick => {
                self.now = Utc::now();
                if self.pairing_seconds_left() == Some(0) {
                    self.pairing = PairingUi::Failed("Código expirado. Gere um novo.".to_string());
                }
            }
            RemoteMsg::Revoke(device_id) => return self.revoke(device_id),
            RemoteMsg::RevokeDone(device_id, Err(err)) => {
                // Already removed locally; the relay gets the new list on reconnect.
                eprintln!("orbit remote: revoke {device_id} not confirmed by relay: {err}");
            }
            RemoteMsg::Sent(Err(err)) => eprintln!("orbit remote: send failed: {err}"),
            RemoteMsg::RevokeDone(_, Ok(())) | RemoteMsg::Sent(Ok(())) => {}
        }
        Task::none()
    }

    fn apply_url(&mut self) {
        let next = normalize_relay_url(&self.url_input);
        if let Err(err) = validate_relay_url(&next) {
            self.url_error = Some(err);
            return;
        }
        self.url_input = next.clone();
        self.url_error = None;
        if next == self.settings.relay_url {
            return;
        }
        self.settings.relay_url = next;
        if self.settings.is_enabled() && self.settings.identity.is_none() {
            self.settings.identity = Some(DesktopIdentity::generate());
        }
        self.persist();
        self.reset_connection();
    }

    /// Drops the current connection; the subscription restarts (new id) when
    /// a relay URL is configured.
    fn reset_connection(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.handle = None;
        self.connected.clear();
        self.pairing = PairingUi::Idle;
        self.status = if self.is_enabled() {
            ConnectionStatus::Connecting { attempt: 0 }
        } else {
            ConnectionStatus::Off
        };
    }

    fn cancel_pairing(&mut self) {
        if let (PairingUi::Showing { offer, .. }, Some(handle)) = (&self.pairing, &self.handle) {
            handle.0.cancel_pairing(&offer.code);
        }
        self.pairing = PairingUi::Idle;
    }

    fn revoke(&mut self, device_id: String) -> Task<RemoteMsg> {
        let before = self.settings.devices.len();
        self.settings.devices.retain(|d| d.device_id != device_id);
        if self.settings.devices.len() == before {
            return Task::none();
        }
        self.connected.remove(&device_id);
        self.sync_shared_devices();
        self.persist();
        match self.handle.clone() {
            Some(handle) => Task::perform(
                {
                    let id = device_id.clone();
                    async move { handle.0.revoke_device(&id).await.map_err(short_error) }
                },
                move |res| RemoteMsg::RevokeDone(device_id.clone(), res),
            ),
            // Offline: the relay receives the updated list on the next Register.
            None => Task::none(),
        }
    }

    fn on_worker_event(
        &mut self,
        event: WorkerEvent,
        workspaces: impl FnOnce() -> Vec<RemoteWorkspaceSummary>,
    ) -> Task<RemoteMsg> {
        match event {
            WorkerEvent::Connecting { attempt } => {
                if !matches!(self.status, ConnectionStatus::Error { .. }) || attempt == 0 {
                    self.status = ConnectionStatus::Connecting { attempt };
                }
            }
            WorkerEvent::Connected(handle) => {
                self.handle = Some(handle);
                self.status = ConnectionStatus::Connected;
            }
            WorkerEvent::Lost { message } => {
                self.handle = None;
                self.connected.clear();
                if matches!(
                    self.pairing,
                    PairingUi::Showing { .. } | PairingUi::Requesting
                ) {
                    self.pairing = PairingUi::Idle;
                }
                self.status = ConnectionStatus::Error { message };
            }
            WorkerEvent::Event(event) => return self.on_desktop_event(event, workspaces),
        }
        Task::none()
    }

    fn on_desktop_event(
        &mut self,
        event: DesktopEvent,
        workspaces: impl FnOnce() -> Vec<RemoteWorkspaceSummary>,
    ) -> Task<RemoteMsg> {
        match event {
            DesktopEvent::DevicePaired(device) => {
                self.settings
                    .devices
                    .retain(|d| d.device_id != device.device_id);
                if matches!(self.pairing, PairingUi::Showing { .. }) {
                    self.pairing = PairingUi::Done {
                        device_name: device.name.clone(),
                    };
                }
                self.settings.devices.push(device);
                self.sync_shared_devices();
                self.persist();
            }
            DesktopEvent::DeviceConnected { device_id } => {
                self.connected.insert(device_id);
            }
            DesktopEvent::DeviceDisconnected { device_id } => {
                self.connected.remove(&device_id);
            }
            DesktopEvent::MessageReceived { device_id, message } => {
                let Some(reply) = reply_for(&message, workspaces) else {
                    eprintln!(
                        "orbit remote: ignoring {} from {device_id} (Fase B)",
                        message_kind(&message)
                    );
                    return Task::none();
                };
                if let Some(handle) = self.handle.clone() {
                    return Task::perform(
                        async move { handle.0.send(&device_id, reply).await.map_err(short_error) },
                        RemoteMsg::Sent,
                    );
                }
            }
            DesktopEvent::Error(message) => eprintln!("orbit remote: {message}"),
            // The worker turns the closed channel into `WorkerEvent::Lost`.
            DesktopEvent::Disconnected => {}
        }
        Task::none()
    }

    fn sync_shared_devices(&self) {
        if let Ok(mut guard) = self.shared_devices.lock() {
            *guard = self.settings.devices.clone();
        }
    }

    fn persist(&mut self) {
        self.save_error = self
            .settings
            .save(&self.path)
            .err()
            .map(|err| format!("Não foi possível salvar {REMOTE_FILE_NAME}: {err}"));
    }
}

/// Builds the minimal reply for a device message (Fase A).
pub fn reply_for(
    message: &RemoteMessage,
    workspaces: impl FnOnce() -> Vec<RemoteWorkspaceSummary>,
) -> Option<RemoteMessage> {
    match message {
        RemoteMessage::Ping { nonce } => Some(RemoteMessage::Pong { nonce: *nonce }),
        RemoteMessage::Hello { .. } => Some(RemoteMessage::Hello {
            version: PROTOCOL_VERSION,
            device_name: DESKTOP_HELLO_NAME.to_string(),
        }),
        RemoteMessage::ListWorkspaces => Some(RemoteMessage::Workspaces {
            workspaces: workspaces(),
        }),
        // TODO(Fase B): Subscribe/Ack/Input/ApprovalDecision/StartAgent.
        _ => None,
    }
}

fn message_kind(message: &RemoteMessage) -> &'static str {
    match message {
        RemoteMessage::Hello { .. } => "hello",
        RemoteMessage::Ping { .. } => "ping",
        RemoteMessage::Pong { .. } => "pong",
        RemoteMessage::ListWorkspaces => "list_workspaces",
        RemoteMessage::Workspaces { .. } => "workspaces",
        RemoteMessage::AgentStatus { .. } => "agent_status",
        RemoteMessage::Subscribe { .. } => "subscribe",
        RemoteMessage::Ack { .. } => "ack",
        RemoteMessage::TerminalOutput { .. } => "terminal_output",
        RemoteMessage::Input { .. } => "input",
        RemoteMessage::ApprovalRequest { .. } => "approval_request",
        RemoteMessage::ApprovalDecision { .. } => "approval_decision",
        RemoteMessage::StartAgent { .. } => "start_agent",
        RemoteMessage::Error { .. } => "error",
    }
}

/// Snapshot of the app's workspaces and sessions for `ListWorkspaces`.
pub fn workspace_summaries(
    workspaces: &[Workspace],
    status_of: impl Fn(SessionId) -> Option<AgentStatus>,
) -> Vec<RemoteWorkspaceSummary> {
    workspaces
        .iter()
        .map(|ws| RemoteWorkspaceSummary {
            id: ws.id.to_string(),
            name: ws.name.clone(),
            path: ws.cwd.display().to_string(),
            sessions: ws
                .sessions
                .iter()
                .map(|s| RemoteSessionSummary {
                    id: s.id.to_string(),
                    title: s.title.clone(),
                    kind: RemoteSessionKind::from(s.kind),
                    status: status_of(s.id)
                        .map(RemoteAgentStatus::from)
                        .unwrap_or(RemoteAgentStatus::Idle),
                })
                .collect(),
        })
        .collect()
}

/// Short, user-facing message for a client error.
pub fn short_error(err: ClientError) -> String {
    let msg = match err {
        ClientError::Url(_) => "URL do relay inválida".to_string(),
        ClientError::WebSocket(e) => format!("Relay inacessível ({e})"),
        ClientError::Timeout => "Tempo esgotado".to_string(),
        ClientError::Closed => "Conexão encerrada".to_string(),
        ClientError::RelayError { code, message } => format!("{code}: {message}"),
        other => other.to_string(),
    };
    truncate_chars(&msg, MAX_ERROR_CHARS)
}

fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

/// Reconnecting outbound connection to the relay. Restarted by iced whenever
/// the subscription id (generation, url) changes; dropped when Remote is off.
fn relay_worker(
    generation: u64,
    url: String,
    identity: DesktopIdentity,
    devices: Arc<Mutex<Vec<PairedDevice>>>,
) -> impl Stream<Item = RemoteMsg> {
    iced::stream::channel(64, move |mut output| async move {
        let mut attempt: u32 = 0;
        loop {
            let _ = output
                .send(RemoteMsg::Worker(
                    generation,
                    WorkerEvent::Connecting { attempt },
                ))
                .await;
            let known = devices.lock().map(|g| g.clone()).unwrap_or_default();
            let message = match DesktopHandle::connect(&url, identity.clone(), known).await {
                Ok((handle, mut events)) => {
                    attempt = 0;
                    let _ = output
                        .send(RemoteMsg::Worker(
                            generation,
                            WorkerEvent::Connected(RemoteHandle(handle)),
                        ))
                        .await;
                    while let Some(event) = events.recv().await {
                        if event == DesktopEvent::Disconnected {
                            break;
                        }
                        let _ = output
                            .send(RemoteMsg::Worker(generation, WorkerEvent::Event(event)))
                            .await;
                    }
                    "Conexão com o relay perdida".to_string()
                }
                Err(err) => short_error(err),
            };
            attempt = attempt.saturating_add(1);
            let _ = output
                .send(RemoteMsg::Worker(generation, WorkerEvent::Lost { message }))
                .await;
            tokio::time::sleep(backoff_delay(attempt)).await;
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration as ChronoDuration;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "orbit-remote-test-{label}-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn device(id: &str, name: &str) -> PairedDevice {
        PairedDevice {
            device_id: id.to_string(),
            public_key_b64: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".to_string(),
            name: name.to_string(),
            paired_at: Utc::now(),
        }
    }

    #[test]
    fn settings_default_off_and_roundtrip_with_restricted_permissions() {
        let dir = temp_dir("roundtrip");
        let path = RemoteSettings::path_in(&dir);
        let loaded = RemoteSettings::load(&path).unwrap();
        assert!(!loaded.is_enabled());
        assert!(loaded.identity.is_none());

        let identity = DesktopIdentity::generate();
        let settings = RemoteSettings {
            relay_url: " https://relay.example.com/ ".to_string(),
            identity: Some(identity.clone()),
            devices: vec![
                device("a", "iPhone"),
                device("a", "dup"),
                device("b", "Pixel"),
            ],
        };
        settings.save(&path).unwrap();
        let loaded = RemoteSettings::load(&path).unwrap();
        assert_eq!(loaded.relay_url, "https://relay.example.com");
        assert_eq!(loaded.identity.unwrap().id(), identity.id());
        assert_eq!(loaded.devices.len(), 2);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        std::fs::write(&path, r#"{"relay_url":"http://127.0.0.1:8787"}"#).unwrap();
        let state = RemoteState::load(&dir);
        let generated = state.settings.identity.as_ref().unwrap().id().to_string();
        let reloaded = RemoteSettings::load(&path).unwrap();
        assert_eq!(reloaded.identity.unwrap().id(), generated);

        std::fs::write(&path, "{not json").unwrap();
        assert!(RemoteSettings::load(&path).is_err());
        let state = RemoteState::load(&dir);
        assert!(!state.is_enabled());
        assert!(state
            .save_error
            .as_deref()
            .is_some_and(|message| message.contains(REMOTE_FILE_NAME)));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn url_validation_and_backoff() {
        assert!(validate_relay_url("").is_ok());
        assert!(validate_relay_url("https://relay.example.com").is_ok());
        assert!(validate_relay_url("ws://127.0.0.1:8787").is_ok());
        assert!(validate_relay_url("relay.example.com").is_err());
        assert_eq!(normalize_relay_url("  http://x/// "), "http://x");
        let secs: Vec<u64> = (1..=7).map(|a| backoff_delay(a).as_secs()).collect();
        assert_eq!(secs, vec![1, 2, 4, 8, 16, 30, 30]);
        assert_eq!(backoff_delay(u32::MAX).as_secs(), 30);
    }

    #[test]
    fn applying_url_generates_identity_once_and_persists() {
        let dir = temp_dir("apply");
        let mut state = RemoteState::load(&dir);
        assert_eq!(state.status, ConnectionStatus::Off);

        let _ = state.update(RemoteMsg::UrlInputChanged("ftp://bad".into()), Vec::new);
        let _ = state.update(RemoteMsg::ApplyUrl, Vec::new);
        assert!(state.url_error.is_some());
        assert!(!state.is_enabled());

        let _ = state.update(
            RemoteMsg::UrlInputChanged("https://relay.example.com/".into()),
            Vec::new,
        );
        let _ = state.update(RemoteMsg::ApplyUrl, Vec::new);
        assert!(state.is_enabled());
        assert_eq!(state.status, ConnectionStatus::Connecting { attempt: 0 });
        let id = state.settings.identity.as_ref().unwrap().id().to_string();

        let reloaded = RemoteState::load(&dir);
        assert_eq!(reloaded.settings.relay_url, "https://relay.example.com");
        assert_eq!(reloaded.settings.identity.as_ref().unwrap().id(), id);

        // Turning off keeps the identity so re-enabling preserves pairings.
        let _ = state.update(RemoteMsg::UrlInputChanged(String::new()), Vec::new);
        let _ = state.update(RemoteMsg::ApplyUrl, Vec::new);
        assert_eq!(state.status, ConnectionStatus::Off);
        let _ = state.update(
            RemoteMsg::UrlInputChanged("https://other.example.com".into()),
            Vec::new,
        );
        let _ = state.update(RemoteMsg::ApplyUrl, Vec::new);
        assert_eq!(state.settings.identity.as_ref().unwrap().id(), id);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn worker_events_drive_status_devices_and_ignore_stale_generations() {
        let dir = temp_dir("events");
        let mut state = RemoteState::load(&dir);
        let _ = state.update(
            RemoteMsg::UrlInputChanged("http://127.0.0.1:1".into()),
            Vec::new,
        );
        let _ = state.update(RemoteMsg::ApplyUrl, Vec::new);
        let generation = state.generation;

        let ev = |e: DesktopEvent| RemoteMsg::Worker(generation, WorkerEvent::Event(e));
        let _ = state.update(
            ev(DesktopEvent::DevicePaired(device("d1", "iPhone"))),
            Vec::new,
        );
        let _ = state.update(
            ev(DesktopEvent::DeviceConnected {
                device_id: "d1".into(),
            }),
            Vec::new,
        );
        assert_eq!(state.devices().len(), 1);
        assert_eq!(state.connected_count(), 1);
        assert_eq!(RemoteState::load(&dir).devices().len(), 1);

        // Stale generation is ignored.
        let _ = state.update(
            RemoteMsg::Worker(
                generation.wrapping_sub(1),
                WorkerEvent::Lost {
                    message: "old".into(),
                },
            ),
            Vec::new,
        );
        assert_ne!(
            state.status,
            ConnectionStatus::Error {
                message: "old".into()
            }
        );

        let _ = state.update(
            RemoteMsg::Worker(
                generation,
                WorkerEvent::Lost {
                    message: "Relay inacessível".into(),
                },
            ),
            Vec::new,
        );
        assert_eq!(state.status.label(), "Erro");
        assert_eq!(state.connected_count(), 0);
        assert!(!state.can_pair());

        // Revoking offline removes and persists immediately.
        let _ = state.update(RemoteMsg::Revoke("d1".into()), Vec::new);
        assert!(state.devices().is_empty());
        assert!(RemoteState::load(&dir).devices().is_empty());
        assert!(state.shared_devices.lock().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn pairing_offer_countdown_expires() {
        let dir = temp_dir("pairing");
        let mut state = RemoteState::load(&dir);
        state.pairing = PairingUi::Requesting;
        let offer = PairingOffer {
            code: "AB12-CD34".into(),
            pairing_url: "https://relay.example.com/pair#v=1&code=AB12-CD34&dpk=x&ps=y".into(),
            expires_at: Utc::now() + ChronoDuration::seconds(120),
        };
        let _ = state.update(RemoteMsg::PairingReady(0, Ok(offer.clone())), Vec::new);
        assert!(matches!(state.pairing, PairingUi::Showing { .. }));
        let left = state.pairing_seconds_left().unwrap();
        assert!((118..=120).contains(&left), "{left}");

        if let PairingUi::Showing { offer, .. } = &mut state.pairing {
            offer.expires_at = Utc::now() - ChronoDuration::seconds(1);
        }
        let _ = state.update(RemoteMsg::Tick, Vec::new);
        assert!(matches!(state.pairing, PairingUi::Failed(_)));

        let _ = state.update(RemoteMsg::CancelPairing, Vec::new);
        assert_eq!(state.pairing, PairingUi::Idle);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn replies_to_ping_hello_and_list_workspaces_only() {
        let pong = reply_for(&RemoteMessage::Ping { nonce: 7 }, Vec::new);
        assert_eq!(pong, Some(RemoteMessage::Pong { nonce: 7 }));
        match reply_for(
            &RemoteMessage::Hello {
                version: 1,
                device_name: "iPhone".into(),
            },
            Vec::new,
        ) {
            Some(RemoteMessage::Hello { version, .. }) => assert_eq!(version, PROTOCOL_VERSION),
            other => panic!("unexpected {other:?}"),
        }

        let mut ws = Workspace::new("orbit", "/tmp/orbit");
        let session =
            orbit_core::Session::new(ws.id, "Shell 1", orbit_core::SessionKind::Shell, "/tmp");
        let sid = session.id;
        ws.sessions.push(session);
        let summaries =
            workspace_summaries(&[ws], |id| (id == sid).then_some(AgentStatus::Running));
        match reply_for(&RemoteMessage::ListWorkspaces, || summaries.clone()) {
            Some(RemoteMessage::Workspaces { workspaces }) => {
                assert_eq!(workspaces.len(), 1);
                assert_eq!(workspaces[0].name, "orbit");
                assert_eq!(workspaces[0].sessions[0].title, "Shell 1");
                assert_eq!(workspaces[0].sessions[0].status, RemoteAgentStatus::Running);
                assert_eq!(workspaces[0].sessions[0].kind, RemoteSessionKind::Shell);
            }
            other => panic!("unexpected {other:?}"),
        }
        assert!(reply_for(
            &RemoteMessage::Subscribe {
                session_id: "x".into(),
                window: 8
            },
            Vec::new
        )
        .is_none());
    }

    #[test]
    fn qr_matrix_encodes_pairing_url() {
        let qr = QrMatrix::encode(
            "https://relay.example.com/pair#v=1&code=AB12-CD34&dpk=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA&ps=BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB",
        )
        .unwrap();
        assert!(qr.width >= 21);
        assert_eq!(qr.dark.len(), qr.width * qr.width);
        // Finder pattern corner is dark.
        assert!(qr.is_dark(0, 0));
    }
}
