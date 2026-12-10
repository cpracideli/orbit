//! Wire-level control and envelope messages exchanged with the Orbit Relay
//! server, plus pairing URL helpers.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::crypto::{decode_key_b64, derive_identity_id};

/// Version tag carried in the pairing URL fragment (`#v=1&...`).
pub const PAIRING_URL_VERSION: u32 = 1;

/// Opaque end-to-end encrypted envelope routed by the relay.
///
/// The relay validates `from` against the authenticated connection and forwards
/// `ciphertext` verbatim without ever inspecting or storing its contents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelayEnvelope {
    pub from: String,
    pub to: String,
    pub ciphertext: String,
}

/// Messages sent from the Orbit desktop client to the relay (`/ws/desktop`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DesktopToRelay {
    /// Initial registration carrying the desktop's static X25519 public key
    /// and the list of previously paired device IDs currently authorized.
    Register {
        public_key: String,
        #[serde(default)]
        authorized_devices: Vec<String>,
    },
    /// Proof-of-possession response to [`RelayToDesktop::Challenge`].
    AuthProof { proof: String },
    /// Requests a fresh single-use pairing code with expiration.
    RequestPairing,
    /// Approves an incoming pairing request and provides the desktop's
    /// ephemeral public key for the newly established E2EE session.
    PairApprove {
        device_id: String,
        desktop_ephemeral_key: String,
    },
    /// Rejects an incoming pairing request.
    PairReject { device_id: String, reason: String },
    /// Completes session key setup for a reconnecting authorized device.
    SessionReady {
        device_id: String,
        desktop_ephemeral_key: String,
    },
    /// Replaces the relay's in-memory set of authorized device IDs for this desktop.
    SyncAuthorizedDevices { device_ids: Vec<String> },
    /// Revokes a device: removes it from the authorized set and disconnects it.
    RevokeDevice { device_id: String },
    /// Forwards an end-to-end encrypted envelope to a connected device.
    Envelope(RelayEnvelope),
    /// Asks the relay to send a content-free Web Push wake-up to the given
    /// authorized devices. Nothing is forwarded to the devices over the relay.
    NotifyPush {
        device_ids: Vec<String>,
        reason: PushReason,
    },
}

/// Why a Web Push wake-up is being requested. Only used for relay-side logs;
/// the push itself carries no payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PushReason {
    AwaitingInput,
    Done,
}

/// Browser Web Push subscription (`PushSubscription.toJSON()` fields).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushSubscription {
    pub endpoint: String,
    pub p256dh: String,
    pub auth: String,
}

/// Why a [`PushSubscription`] was rejected.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum PushSubscriptionError {
    #[error("push endpoint must be a valid https URL")]
    InvalidEndpoint,
    #[error("push key `{0}` is not valid base64url")]
    InvalidKey(&'static str),
}

const MAX_PUSH_ENDPOINT_LEN: usize = 2048;

impl PushSubscription {
    /// Validates the subscription shape. `allow_insecure` additionally accepts
    /// plain `http://` endpoints (tests / local push stubs only).
    pub fn validate(&self, allow_insecure: bool) -> Result<(), PushSubscriptionError> {
        let ep = self.endpoint.as_str();
        let rest = if let Some(r) = ep.strip_prefix("https://") {
            r
        } else if let (true, Some(r)) = (allow_insecure, ep.strip_prefix("http://")) {
            r
        } else {
            return Err(PushSubscriptionError::InvalidEndpoint);
        };
        let host_part = rest.split(['/', '?', '#']).next().unwrap_or("");
        if ep.len() > MAX_PUSH_ENDPOINT_LEN
            || host_part.is_empty()
            || host_part.contains('@')
            || ep.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return Err(PushSubscriptionError::InvalidEndpoint);
        }
        if !is_b64url(&self.p256dh, 65, 128) {
            return Err(PushSubscriptionError::InvalidKey("p256dh"));
        }
        if !is_b64url(&self.auth, 8, 64) {
            return Err(PushSubscriptionError::InvalidKey("auth"));
        }
        Ok(())
    }
}

fn is_b64url(s: &str, min: usize, max: usize) -> bool {
    (min..=max).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'=')
}

/// Messages sent from the relay to the Orbit desktop client (`/ws/desktop`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RelayToDesktop {
    /// Challenge requiring proof of possession of the desktop's static X25519 key.
    Challenge {
        relay_ephemeral_key: String,
        nonce: String,
    },
    /// Registration and authentication succeeded.
    Registered { desktop_id: String },
    /// Single-use pairing code and QR URL generated by the relay.
    PairingCreated {
        code: String,
        pairing_url: String,
        expires_at: DateTime<Utc>,
    },
    /// A mobile device presented a valid pairing code and proved key possession.
    PairRequest {
        device_id: String,
        device_public_key: String,
        device_ephemeral_key: String,
        device_name: String,
        /// Pairing code the device presented (as typed/scanned).
        #[serde(default)]
        code: String,
        /// Opaque device pairing proof, verified only by the desktop.
        #[serde(default, alias = "pair_proof")]
        pairing_proof: String,
    },
    /// An already-authorized device connected and proved key possession.
    DeviceConnected {
        device_id: String,
        device_ephemeral_key: String,
    },
    /// A connected device closed its WebSocket or was disconnected.
    DeviceDisconnected { device_id: String },
    /// End-to-end encrypted envelope forwarded from a connected device.
    Envelope(RelayEnvelope),
    /// Outcome of a [`DesktopToRelay::NotifyPush`]: how many push services
    /// accepted the wake-up.
    NotifyPushResult { delivered: u32 },
    /// Relay-level error notification.
    Error { code: String, message: String },
}

/// Messages sent from a mobile device to the relay (`/ws/device`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DeviceToRelay {
    /// Initial pairing request presenting a single-use code and the device's keys.
    Pair {
        code: String,
        device_public_key: String,
        device_ephemeral_key: String,
        device_name: String,
        /// Keyed BLAKE3 proof that the device scanned the desktop's QR code.
        /// Opaque to the relay (forwarded verbatim).
        #[serde(default, alias = "pair_proof")]
        pairing_proof: String,
    },
    /// Reconnect request for a previously paired device.
    Reconnect {
        desktop_id: String,
        device_public_key: String,
        device_ephemeral_key: String,
    },
    /// Proof-of-possession response to [`RelayToDevice::Challenge`].
    AuthProof { proof: String },
    /// End-to-end encrypted envelope addressed to the desktop.
    Envelope(RelayEnvelope),
    /// Registers (or replaces) this device's Web Push subscription. Only the
    /// authenticated device itself can register for its own `device_id`.
    RegisterPush { subscription: PushSubscription },
    /// Removes this device's Web Push subscription.
    UnregisterPush,
}

/// Messages sent from the relay to a mobile device (`/ws/device`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RelayToDevice {
    /// Challenge requiring proof of possession of the device's static X25519 key.
    Challenge {
        relay_ephemeral_key: String,
        nonce: String,
    },
    /// Desktop accepted the pairing and returned its ephemeral public key.
    Paired {
        desktop_id: String,
        device_id: String,
        desktop_ephemeral_key: String,
    },
    /// Desktop completed key exchange for a reconnected device.
    Ready {
        desktop_id: String,
        device_id: String,
        desktop_ephemeral_key: String,
    },
    /// Desktop revoked this device; the relay is closing the connection.
    Revoked { reason: String },
    /// Desktop disconnected from the relay.
    DesktopDisconnected,
    /// End-to-end encrypted envelope forwarded from the desktop.
    Envelope(RelayEnvelope),
    /// Web Push subscription stored by the relay (in memory).
    PushRegistered,
    /// Relay-level error notification.
    Error { code: String, message: String },
}

/// Well-known relay wire error codes.
pub mod relay_error_codes {
    pub const INVALID_MESSAGE: &str = "invalid_message";
    pub const AUTH_FAILED: &str = "auth_failed";
    pub const INVALID_PAIR_CODE: &str = "invalid_pair_code";
    pub const PAIR_CODE_EXPIRED: &str = "pair_code_expired";
    pub const PAIR_TOO_MANY_ATTEMPTS: &str = "pair_too_many_attempts";
    pub const DESKTOP_OFFLINE: &str = "desktop_offline";
    pub const UNAUTHORIZED: &str = "unauthorized";
    pub const MAX_DEVICES_REACHED: &str = "max_devices_reached";
    pub const RATE_LIMITED: &str = "rate_limited";
    pub const FRAME_TOO_LARGE: &str = "frame_too_large";
    pub const PAIR_REJECTED: &str = "pair_rejected";
    pub const PEER_NOT_CONNECTED: &str = "peer_not_connected";
}

/// Errors encountered when parsing or normalizing pairing/relay URLs.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum PairingUrlError {
    #[error("invalid URL scheme (expected http://, https://, ws://, or wss://)")]
    InvalidScheme,
    #[error("pairing URL missing fragment (#v=1&code=...&dpk=...)")]
    MissingFragment,
    #[error("missing required pairing parameter: {0}")]
    MissingParam(&'static str),
    #[error("unsupported pairing URL version: {0}")]
    UnsupportedVersion(String),
    #[error("invalid desktop public key in pairing URL: {0}")]
    InvalidPublicKey(String),
}

/// Parsed contents of an Orbit Remote pairing URL (encoded in a QR code).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedPairingUrl {
    /// Base HTTP(S) URL of the relay (e.g. `https://relay.example.com`).
    pub relay_http_url: String,
    /// Base WS(S) URL of the relay (e.g. `wss://relay.example.com`).
    pub relay_ws_url: String,
    pub version: u32,
    pub code: String,
    pub desktop_public_key_b64: String,
    pub desktop_id: String,
    /// Desktop-generated pairing secret (`ps`), base64url. Never sent to the relay.
    pub pairing_secret_b64: Option<String>,
}

/// Builds the QR-code pairing URL.
///
/// The desktop public key (`dpk`) and code are placed in the URL fragment
/// (`#...`) so web browsers do not transmit them in HTTP `GET /pair` requests
/// when loading the static mobile UI, while the mobile client authenticates the
/// desktop directly against `dpk`.
pub fn build_pairing_url(
    public_base_url: &str,
    code: &str,
    desktop_public_key_b64: &str,
) -> String {
    let base = public_base_url.trim().trim_end_matches('/');
    format!("{base}/pair#v={PAIRING_URL_VERSION}&code={code}&dpk={desktop_public_key_b64}")
}

/// Appends the desktop-local pairing secret to a relay-built pairing URL
/// fragment (`...#v=1&code=..&dpk=..&ps=<base64url>`).
///
/// The secret lives only in the fragment, which browsers never send to the
/// server, so the relay that built the base URL never learns it.
pub fn append_pairing_secret(pairing_url: &str, pairing_secret_b64: &str) -> String {
    let base = pairing_url.trim();
    let sep = if base.contains('#') { "&" } else { "#" };
    format!("{base}{sep}ps={pairing_secret_b64}")
}

/// Parses a pairing URL generated by [`build_pairing_url`].
pub fn parse_pairing_url(raw: &str) -> Result<ParsedPairingUrl, PairingUrlError> {
    let trimmed = raw.trim();
    let (before_hash, fragment) = trimmed
        .split_once('#')
        .ok_or(PairingUrlError::MissingFragment)?;

    let base_http = before_hash
        .strip_suffix("/pair")
        .unwrap_or(before_hash)
        .trim_end_matches('/')
        .to_string();
    let relay_ws_url = http_to_ws_base(&base_http)?;

    let mut version: Option<u32> = None;
    let mut code: Option<String> = None;
    let mut dpk: Option<String> = None;
    let mut ps: Option<String> = None;

    for pair in fragment.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            match k {
                "v" => {
                    let parsed = v
                        .parse::<u32>()
                        .map_err(|_| PairingUrlError::UnsupportedVersion(v.to_string()))?;
                    version = Some(parsed);
                }
                "code" if !v.is_empty() => code = Some(v.to_string()),
                "dpk" if !v.is_empty() => dpk = Some(v.to_string()),
                "ps" if !v.is_empty() => ps = Some(v.to_string()),
                _ => {}
            }
        }
    }

    let version = version.unwrap_or(PAIRING_URL_VERSION);
    if version != PAIRING_URL_VERSION {
        return Err(PairingUrlError::UnsupportedVersion(version.to_string()));
    }
    let code = code.ok_or(PairingUrlError::MissingParam("code"))?;
    let desktop_public_key_b64 = dpk.ok_or(PairingUrlError::MissingParam("dpk"))?;

    let pub_bytes = decode_key_b64(&desktop_public_key_b64)
        .map_err(|e| PairingUrlError::InvalidPublicKey(e.to_string()))?;
    let desktop_id = derive_identity_id(&pub_bytes);

    Ok(ParsedPairingUrl {
        relay_http_url: base_http,
        relay_ws_url,
        version,
        code,
        desktop_public_key_b64,
        desktop_id,
        pairing_secret_b64: ps,
    })
}

/// Converts an `http(s)://` or `ws(s)://` relay base URL into a WebSocket
/// endpoint URL for `path` (e.g. `"/ws/desktop"` or `"/ws/device"`).
pub fn to_ws_endpoint(base_url: &str, path: &str) -> Result<String, PairingUrlError> {
    let ws_base = http_to_ws_base(base_url.trim().trim_end_matches('/'))?;
    let clean_path = if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{path}")
    };
    if ws_base.ends_with(&clean_path) {
        Ok(ws_base)
    } else {
        Ok(format!("{ws_base}{clean_path}"))
    }
}

fn http_to_ws_base(base: &str) -> Result<String, PairingUrlError> {
    if let Some(rest) = base.strip_prefix("http://") {
        Ok(format!("ws://{rest}"))
    } else if let Some(rest) = base.strip_prefix("https://") {
        Ok(format!("wss://{rest}"))
    } else if base.starts_with("ws://") || base.starts_with("wss://") {
        Ok(base.to_string())
    } else {
        Err(PairingUrlError::InvalidScheme)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::DesktopIdentity;

    #[test]
    fn pairing_url_roundtrip_and_desktop_id_derivation() {
        let desktop = DesktopIdentity::generate();
        let url = build_pairing_url(
            "https://relay.orbit.local/",
            "AB12-CD34",
            &desktop.public_key_b64(),
        );
        assert!(url.starts_with("https://relay.orbit.local/pair#v=1&code=AB12-CD34&dpk="));

        let parsed = parse_pairing_url(&url).unwrap();
        assert_eq!(parsed.relay_http_url, "https://relay.orbit.local");
        assert_eq!(parsed.relay_ws_url, "wss://relay.orbit.local");
        assert_eq!(parsed.code, "AB12-CD34");
        assert_eq!(parsed.desktop_public_key_b64, desktop.public_key_b64());
        assert_eq!(parsed.desktop_id, desktop.id());
        assert_eq!(parsed.pairing_secret_b64, None);

        let with_secret = append_pairing_secret(&url, "c2VjcmV0");
        assert!(with_secret.ends_with("&ps=c2VjcmV0"));
        let parsed = parse_pairing_url(&with_secret).unwrap();
        assert_eq!(parsed.pairing_secret_b64.as_deref(), Some("c2VjcmV0"));
        assert_eq!(parsed.code, "AB12-CD34");
    }

    #[test]
    fn to_ws_endpoint_normalizes_schemes() {
        assert_eq!(
            to_ws_endpoint("http://127.0.0.1:8787/", "/ws/desktop").unwrap(),
            "ws://127.0.0.1:8787/ws/desktop"
        );
        assert_eq!(
            to_ws_endpoint("https://example.com", "/ws/device").unwrap(),
            "wss://example.com/ws/device"
        );
        assert_eq!(
            to_ws_endpoint("ws://127.0.0.1:8787/ws/desktop", "/ws/desktop").unwrap(),
            "ws://127.0.0.1:8787/ws/desktop"
        );
        assert!(to_ws_endpoint("ftp://example.com", "/ws/desktop").is_err());
    }

    fn sample_sub(endpoint: &str) -> PushSubscription {
        PushSubscription {
            endpoint: endpoint.to_string(),
            p256dh: "B".repeat(87),
            auth: "a-_".repeat(7),
        }
    }

    #[test]
    fn push_subscription_validation() {
        assert!(sample_sub("https://push.example.com/send/abc")
            .validate(false)
            .is_ok());
        assert_eq!(
            sample_sub("http://push.example.com/x").validate(false),
            Err(PushSubscriptionError::InvalidEndpoint)
        );
        assert!(sample_sub("http://127.0.0.1:9/x").validate(true).is_ok());
        for bad in [
            "https://",
            "https://u@h/x",
            "https:///x",
            "ftp://a/b",
            "https://a b/c",
        ] {
            assert!(sample_sub(bad).validate(false).is_err(), "{bad}");
        }
        let mut s = sample_sub("https://p.example.com/x");
        s.auth = "not base64!".into();
        assert_eq!(
            s.validate(false),
            Err(PushSubscriptionError::InvalidKey("auth"))
        );
        let mut s = sample_sub("https://p.example.com/x");
        s.p256dh = "short".into();
        assert_eq!(
            s.validate(false),
            Err(PushSubscriptionError::InvalidKey("p256dh"))
        );
        let mut s = sample_sub("https://p.example.com/");
        s.endpoint.push_str(&"a".repeat(3000));
        assert!(s.validate(false).is_err());
    }

    #[test]
    fn push_frames_roundtrip() {
        let m = DeviceToRelay::RegisterPush {
            subscription: sample_sub("https://p.example.com/x"),
        };
        let v = serde_json::to_value(&m).unwrap();
        assert_eq!(v["type"], "register_push");
        assert_eq!(serde_json::from_value::<DeviceToRelay>(v).unwrap(), m);
        let n = DesktopToRelay::NotifyPush {
            device_ids: vec!["d1".into()],
            reason: PushReason::AwaitingInput,
        };
        let v = serde_json::to_value(&n).unwrap();
        assert_eq!(v["reason"], "awaiting_input");
        assert_eq!(serde_json::from_value::<DesktopToRelay>(v).unwrap(), n);
    }

    #[test]
    fn pairing_proof_uses_new_wire_name_and_reads_legacy_alias() {
        let message = DeviceToRelay::Pair {
            code: "AB12-CD34".to_string(),
            device_public_key: "pub".to_string(),
            device_ephemeral_key: "eph".to_string(),
            device_name: "Phone".to_string(),
            pairing_proof: "proof".to_string(),
        };
        let mut value = serde_json::to_value(&message).unwrap();
        assert_eq!(value["pairing_proof"], "proof");
        value["pair_proof"] = value["pairing_proof"].take();
        value.as_object_mut().unwrap().remove("pairing_proof");
        assert_eq!(
            serde_json::from_value::<DeviceToRelay>(value).unwrap(),
            message
        );
    }
}
