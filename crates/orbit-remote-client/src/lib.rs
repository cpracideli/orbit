//! Reusable end-to-end cryptography, wire protocol, and async WebSocket clients
//! for Orbit Remote (desktop and mobile device sides).
//!
//! Disable default features (`default-features = false`) when only the wire
//! schema and cryptographic primitives are needed (e.g. inside `orbit-relay`).

pub mod crypto;
pub mod webpush;
pub mod wire;

#[cfg(feature = "client")]
pub mod desktop;
#[cfg(feature = "client")]
pub mod device;
#[cfg(feature = "client")]
mod link;

pub use crypto::{
    compute_auth_proof, compute_pairing_proof, decode_key_b64, derive_identity_id, encode_key_b64,
    generate_pairing_secret, normalize_pair_code, random_nonce_32, safety_number,
    verify_auth_proof, verify_pairing_proof, CryptoError, DesktopIdentity, DeviceIdentity,
    E2eeSession, EphemeralKeypair, KeypairIdentity, PeerRole,
};
pub use wire::{
    append_pairing_secret, build_pairing_url, parse_pairing_url, relay_error_codes, to_ws_endpoint,
    DesktopToRelay, DeviceToRelay, PairingUrlError, ParsedPairingUrl, PushReason, PushSubscription,
    PushSubscriptionError, RelayEnvelope, RelayToDesktop, RelayToDevice, PAIRING_URL_VERSION,
};

#[cfg(feature = "client")]
pub use desktop::{DesktopEvent, DesktopHandle, PairedDevice, PairingOffer};
#[cfg(feature = "client")]
pub use device::{DeviceEvent, DeviceHandle};

/// Errors produced by the async WebSocket clients (`client` feature).
#[cfg(feature = "client")]
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("invalid relay or pairing URL: {0}")]
    Url(#[from] PairingUrlError),
    #[error("websocket error: {0}")]
    WebSocket(#[from] tokio_tungstenite::tungstenite::Error),
    #[error("cryptographic error: {0}")]
    Crypto(#[from] CryptoError),
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("relay rejected request ({code}): {message}")]
    RelayError { code: String, message: String },
    #[error("device revoked: {0}")]
    Revoked(String),
    #[error("device {0} is not currently connected")]
    DeviceNotConnected(String),
    #[error("unexpected protocol message: {0}")]
    UnexpectedMessage(String),
    #[error("handshake or request timed out")]
    Timeout,
    #[error("connection closed")]
    Closed,
}
