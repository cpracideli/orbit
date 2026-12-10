//! Configuration for the Orbit Relay server, loaded from environment variables.
//!
//! # TLS note
//!
//! `orbit-relay` binds plain HTTP/WebSocket by default and is intended to run
//! behind a TLS-terminating reverse proxy (e.g. Caddy, Traefik, Nginx) in
//! production. Native/optional TLS termination is intentionally deferred as a
//! documented follow-up.

use std::path::PathBuf;
use std::time::Duration;

pub const DEFAULT_BIND: &str = "0.0.0.0:8787";
pub const DEFAULT_WEB_DIR: &str = "./web";
pub const DEFAULT_PAIR_TTL_SECS: u64 = 300;
pub const DEFAULT_MAX_FRAME_BYTES: usize = 256 * 1024;
pub const DEFAULT_RATE_PER_SEC: u32 = 60;
pub const DEFAULT_MAX_DEVICES: usize = 8;
pub const DEFAULT_MAX_PAIR_ATTEMPTS: u32 = 5;
pub const DEFAULT_PING_INTERVAL_SECS: u64 = 30;
pub const DEFAULT_PING_TIMEOUT_SECS: u64 = 60;

/// String whose `Debug` output never reveals the value (keeps secrets out of logs).
#[derive(Clone)]
pub struct SecretString(String);

impl SecretString {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for SecretString {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretString(<redacted>)")
    }
}

/// Runtime configuration for [`crate::RelayServer`].
#[derive(Debug, Clone)]
pub struct RelayConfig {
    /// Socket address to bind (env: `ORBIT_RELAY_BIND`, default `0.0.0.0:8787`).
    pub bind: String,
    /// Public base URL embedded in pairing QR links
    /// (env: `ORBIT_RELAY_PUBLIC_URL`, defaults to `http://localhost:<port>`).
    pub public_url: String,
    /// Directory served as static files at `/`
    /// (env: `ORBIT_RELAY_WEB_DIR`, default `./web`).
    pub web_dir: PathBuf,
    /// Expiration duration for single-use pairing codes
    /// (env: `ORBIT_RELAY_PAIR_TTL_SECS`, default `300`).
    pub pair_ttl: Duration,
    /// Maximum WebSocket frame/message size in bytes
    /// (env: `ORBIT_RELAY_MAX_FRAME`, default `262144` = 256 KiB).
    pub max_frame_bytes: usize,
    /// Sustained per-connection message rate limit (messages per second)
    /// (env: `ORBIT_RELAY_RATE_PER_SEC`, default `60`).
    pub rate_per_sec: u32,
    /// Maximum simultaneous connected mobile devices per desktop
    /// (env: `ORBIT_RELAY_MAX_DEVICES`, default `8`).
    pub max_devices_per_desktop: usize,
    /// Maximum failed pairing attempts allowed per code before invalidation.
    pub max_pair_attempts: u32,
    /// Interval between server WebSocket pings.
    pub ping_interval: Duration,
    /// Maximum silence before a non-responsive WebSocket is closed.
    pub ping_timeout: Duration,
    /// Base64url P-256 private scalar for VAPID (env: `ORBIT_VAPID_PRIVATE_KEY`).
    /// When absent an ephemeral key is generated at startup.
    pub vapid_private_key: Option<SecretString>,
    /// VAPID `sub` claim (env: `ORBIT_VAPID_SUBJECT`, e.g. `mailto:you@example.com`).
    pub vapid_subject: Option<String>,
    /// Accept plain-http / loopback push endpoints. Never enabled from the
    /// environment: only integration tests set it.
    pub push_allow_insecure_endpoints: bool,
}

impl Default for RelayConfig {
    fn default() -> Self {
        Self {
            bind: DEFAULT_BIND.to_string(),
            public_url: "http://localhost:8787".to_string(),
            web_dir: PathBuf::from(DEFAULT_WEB_DIR),
            pair_ttl: Duration::from_secs(DEFAULT_PAIR_TTL_SECS),
            max_frame_bytes: DEFAULT_MAX_FRAME_BYTES,
            rate_per_sec: DEFAULT_RATE_PER_SEC,
            max_devices_per_desktop: DEFAULT_MAX_DEVICES,
            max_pair_attempts: DEFAULT_MAX_PAIR_ATTEMPTS,
            ping_interval: Duration::from_secs(DEFAULT_PING_INTERVAL_SECS),
            ping_timeout: Duration::from_secs(DEFAULT_PING_TIMEOUT_SECS),
            vapid_private_key: None,
            vapid_subject: None,
            push_allow_insecure_endpoints: false,
        }
    }
}

impl RelayConfig {
    /// Loads relay configuration from process environment variables.
    pub fn from_env() -> Self {
        let bind = env_string("ORBIT_RELAY_BIND").unwrap_or_else(|| DEFAULT_BIND.to_string());
        let public_url = env_string("ORBIT_RELAY_PUBLIC_URL")
            .unwrap_or_else(|| default_public_url_for_bind(&bind));
        let web_dir = env_string("ORBIT_RELAY_WEB_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_WEB_DIR));
        let pair_ttl_secs = env_parse::<u64>("ORBIT_RELAY_PAIR_TTL_SECS")
            .filter(|&v| v > 0)
            .unwrap_or(DEFAULT_PAIR_TTL_SECS);
        let max_frame_bytes = env_parse::<usize>("ORBIT_RELAY_MAX_FRAME")
            .filter(|&v| v >= 1024)
            .unwrap_or(DEFAULT_MAX_FRAME_BYTES);
        let rate_per_sec = env_parse::<u32>("ORBIT_RELAY_RATE_PER_SEC")
            .filter(|&v| v > 0)
            .unwrap_or(DEFAULT_RATE_PER_SEC);
        let max_devices_per_desktop = env_parse::<usize>("ORBIT_RELAY_MAX_DEVICES")
            .filter(|&v| v > 0)
            .unwrap_or(DEFAULT_MAX_DEVICES);

        Self {
            bind,
            public_url,
            web_dir,
            pair_ttl: Duration::from_secs(pair_ttl_secs),
            max_frame_bytes,
            rate_per_sec,
            max_devices_per_desktop,
            vapid_private_key: env_string("ORBIT_VAPID_PRIVATE_KEY").map(SecretString::new),
            vapid_subject: env_string("ORBIT_VAPID_SUBJECT"),
            ..Self::default()
        }
    }
}

fn env_string(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn env_parse<T: std::str::FromStr>(key: &str) -> Option<T> {
    env_string(key)?.parse::<T>().ok()
}

fn default_public_url_for_bind(bind: &str) -> String {
    if let Some(port) = bind.strip_prefix("0.0.0.0:") {
        format!("http://localhost:{port}")
    } else if let Some(port) = bind.strip_prefix("[::]:") {
        format!("http://localhost:{port}")
    } else {
        format!("http://{bind}")
    }
}
