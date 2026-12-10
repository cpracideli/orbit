//! Web Push (VAPID, RFC 8292) support: key handling, JWT signing, a per-device
//! rate limiter and the HTTP sender.
//!
//! Pushes are always sent with an empty body (no payload encryption needed):
//! the service worker shows a generic notification, so the relay and the push
//! service never see any terminal content.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use rand::rngs::OsRng;
use serde_json::json;

/// Minimum spacing between two pushes to the same device.
pub const PUSH_MIN_INTERVAL: Duration = Duration::from_secs(5);
/// Timeout for one push-service HTTP request.
pub const PUSH_HTTP_TIMEOUT: Duration = Duration::from_secs(5);
/// Lifetime of each VAPID JWT (push services accept at most 24h).
pub const VAPID_JWT_TTL_SECS: i64 = 12 * 3600;
/// Fallback `sub` claim when `ORBIT_VAPID_SUBJECT` is unset.
pub const DEFAULT_VAPID_SUBJECT: &str = "mailto:orbit-relay@localhost";

/// Result of one push attempt against a push service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushOutcome {
    /// 2xx: accepted by the push service.
    Delivered,
    /// 404/410: the subscription no longer exists and must be dropped.
    Gone,
    /// Any other failure (network, timeout, 4xx/5xx).
    Failed,
}

/// VAPID signing identity of the relay.
pub struct Vapid {
    key: SigningKey,
    public_key_b64: String,
    subject: String,
    /// True when the key was generated at startup (subscriptions made with it
    /// stop working after a restart).
    pub ephemeral: bool,
}

impl Vapid {
    /// Builds the identity from the configured base64url private scalar, or
    /// generates an ephemeral key when absent/invalid.
    pub fn from_config(private_b64: Option<&str>, subject: Option<&str>) -> Self {
        let subject = subject
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_VAPID_SUBJECT)
            .to_string();
        let parsed = private_b64.and_then(|raw| {
            let bytes = URL_SAFE_NO_PAD
                .decode(raw.trim().trim_end_matches('='))
                .ok()?;
            SigningKey::from_slice(&bytes).ok()
        });
        match (private_b64, parsed) {
            (_, Some(key)) => Self::with_key(key, subject, false),
            (Some(_), None) => {
                tracing::warn!(
                    "ORBIT_VAPID_PRIVATE_KEY is not a valid base64url P-256 scalar (32 bytes); \
                     using an EPHEMERAL VAPID key: push subscriptions stop working on restart"
                );
                Self::with_key(SigningKey::random(&mut OsRng), subject, true)
            }
            (None, None) => {
                tracing::warn!(
                    "ORBIT_VAPID_PRIVATE_KEY not set; using an EPHEMERAL VAPID key: push \
                     subscriptions stop working when the relay restarts"
                );
                Self::with_key(SigningKey::random(&mut OsRng), subject, true)
            }
        }
    }

    fn with_key(key: SigningKey, subject: String, ephemeral: bool) -> Self {
        let public = key.verifying_key().to_encoded_point(false);
        Self {
            public_key_b64: URL_SAFE_NO_PAD.encode(public.as_bytes()),
            key,
            subject,
            ephemeral,
        }
    }

    /// Uncompressed P-256 public point, base64url (the `applicationServerKey`).
    pub fn public_key_b64(&self) -> &str {
        &self.public_key_b64
    }

    /// Signs a VAPID JWT (ES256) for the push service at `endpoint`.
    pub fn jwt(&self, endpoint: &str, now_unix: i64) -> Result<String, String> {
        let aud = endpoint_origin(endpoint).ok_or("invalid push endpoint")?;
        let header = URL_SAFE_NO_PAD.encode(br#"{"typ":"JWT","alg":"ES256"}"#);
        let claims = URL_SAFE_NO_PAD.encode(
            json!({"aud": aud, "exp": now_unix + VAPID_JWT_TTL_SECS, "sub": self.subject})
                .to_string(),
        );
        let signing_input = format!("{header}.{claims}");
        // `Signature::to_bytes` is the fixed-size r||s form JWS requires (no DER).
        let sig: Signature = self.key.sign(signing_input.as_bytes());
        Ok(format!(
            "{signing_input}.{}",
            URL_SAFE_NO_PAD.encode(sig.to_bytes())
        ))
    }

    /// Value of the `Authorization` header: `vapid t=<jwt>,k=<public key>`.
    pub fn authorization(&self, endpoint: &str, now_unix: i64) -> Result<String, String> {
        Ok(format!(
            "vapid t={},k={}",
            self.jwt(endpoint, now_unix)?,
            self.public_key_b64
        ))
    }
}

/// `scheme://host[:port]` of a push endpoint (the JWT `aud` claim).
pub fn endpoint_origin(endpoint: &str) -> Option<String> {
    let (scheme, rest) = endpoint.split_once("://")?;
    let host = rest.split(['/', '?', '#']).next()?;
    if host.is_empty() || !matches!(scheme, "https" | "http") {
        return None;
    }
    Some(format!("{scheme}://{host}"))
}

/// True for hosts that must never be contacted on behalf of a device
/// (loopback, private and link-local literals, `localhost`).
pub fn is_internal_host(endpoint: &str) -> bool {
    let Some(origin) = endpoint_origin(endpoint) else {
        return true;
    };
    let host = origin.split_once("://").map_or("", |(_, h)| h);
    let host = if let Some(v6) = host.strip_prefix('[') {
        v6.split(']').next().unwrap_or("")
    } else {
        host.rsplit_once(':').map_or(host, |(h, _)| h)
    };
    let host = host.to_ascii_lowercase();
    if host == "localhost" || host.ends_with(".localhost") || host.ends_with(".local") {
        return true;
    }
    match host.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => {
            ip.is_loopback()
                || ip.is_private()
                || ip.is_link_local()
                || ip.is_unspecified()
                || ip.is_broadcast()
        }
        Ok(std::net::IpAddr::V6(ip)) => {
            ip.is_loopback()
                || ip.is_unspecified()
                || (ip.segments()[0] & 0xfe00) == 0xfc00
                || (ip.segments()[0] & 0xffc0) == 0xfe80
        }
        Err(_) => false,
    }
}

/// At most one push per key (desktop + device) per [`PUSH_MIN_INTERVAL`].
#[derive(Default)]
pub struct PushRateLimiter {
    last: HashMap<(String, String), Instant>,
}

impl PushRateLimiter {
    /// Returns true (and records the attempt) when a push may be sent now.
    pub fn allow(&mut self, desktop_id: &str, device_id: &str, now: Instant) -> bool {
        let key = (desktop_id.to_string(), device_id.to_string());
        if let Some(prev) = self.last.get(&key) {
            if now.saturating_duration_since(*prev) < PUSH_MIN_INTERVAL {
                return false;
            }
        }
        if self.last.len() > 4096 {
            self.last
                .retain(|_, t| now.saturating_duration_since(*t) < PUSH_MIN_INTERVAL);
        }
        self.last.insert(key, now);
        true
    }

    pub fn forget(&mut self, desktop_id: &str, device_id: &str) {
        self.last
            .remove(&(desktop_id.to_string(), device_id.to_string()));
    }
}

/// Builds the HTTP client used for push services (no redirects, short timeout).
pub fn build_http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(PUSH_HTTP_TIMEOUT)
        .connect_timeout(PUSH_HTTP_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("orbit-relay")
        .build()
        .expect("push HTTP client")
}

/// Sends one empty-body push (`TTL: 0`, `Urgency: normal`) with VAPID auth.
pub async fn send_push(
    client: &reqwest::Client,
    vapid: &Vapid,
    endpoint: &str,
    now_unix: i64,
) -> PushOutcome {
    let Ok(auth) = vapid.authorization(endpoint, now_unix) else {
        return PushOutcome::Failed;
    };
    let resp = client
        .post(endpoint)
        .header("Authorization", auth)
        .header("TTL", "0")
        .header("Urgency", "normal")
        .header("Content-Length", "0")
        .body(Vec::<u8>::new())
        .send()
        .await;
    match resp {
        Ok(r) if r.status().is_success() => PushOutcome::Delivered,
        Ok(r) if matches!(r.status().as_u16(), 404 | 410) => PushOutcome::Gone,
        Ok(r) => {
            tracing::debug!(status = r.status().as_u16(), "push service rejected push");
            PushOutcome::Failed
        }
        Err(e) => {
            tracing::debug!(error = %e, "push request failed");
            PushOutcome::Failed
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::signature::Verifier;
    use p256::ecdsa::VerifyingKey;

    #[test]
    fn jwt_has_expected_shape_and_verifies() {
        let v = Vapid::from_config(None, Some("mailto:me@example.com"));
        assert!(v.ephemeral);
        let jwt = v
            .jwt("https://fcm.googleapis.com/fcm/send/abc", 1_000)
            .unwrap();
        let parts: Vec<&str> = jwt.split('.').collect();
        assert_eq!(parts.len(), 3);
        let header: serde_json::Value =
            serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[0]).unwrap()).unwrap();
        assert_eq!(header, json!({"typ":"JWT","alg":"ES256"}));
        let claims: serde_json::Value =
            serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1]).unwrap()).unwrap();
        assert_eq!(claims["aud"], "https://fcm.googleapis.com");
        assert_eq!(claims["exp"], 1_000 + 12 * 3600);
        assert_eq!(claims["sub"], "mailto:me@example.com");

        let sig_bytes = URL_SAFE_NO_PAD.decode(parts[2]).unwrap();
        assert_eq!(sig_bytes.len(), 64, "r||s, not DER");
        let pubkey = URL_SAFE_NO_PAD.decode(v.public_key_b64()).unwrap();
        assert_eq!(pubkey.len(), 65);
        assert_eq!(pubkey[0], 4);
        let vk = VerifyingKey::from_sec1_bytes(&pubkey).unwrap();
        let sig = Signature::from_slice(&sig_bytes).unwrap();
        vk.verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &sig)
            .unwrap();
        // tampered input must fail
        assert!(vk.verify(b"x.y", &sig).is_err());

        let auth = v.authorization("https://a.example:8443/p", 5).unwrap();
        assert!(auth.starts_with("vapid t="));
        assert!(auth.ends_with(&format!(",k={}", v.public_key_b64())));
    }

    #[test]
    fn configured_key_is_stable() {
        let k = URL_SAFE_NO_PAD.encode([7u8; 32]);
        let a = Vapid::from_config(Some(&k), None);
        let b = Vapid::from_config(Some(&k), None);
        assert!(!a.ephemeral);
        assert_eq!(a.public_key_b64(), b.public_key_b64());
        let bad = Vapid::from_config(Some("%%%"), None);
        assert!(bad.ephemeral);
    }

    #[test]
    fn origin_and_internal_hosts() {
        assert_eq!(
            endpoint_origin("https://h.example:8443/a?b#c").as_deref(),
            Some("https://h.example:8443")
        );
        assert_eq!(endpoint_origin("nope"), None);
        for h in [
            "https://localhost/x",
            "https://127.0.0.1/x",
            "https://10.1.2.3/x",
            "https://192.168.0.1/x",
            "https://169.254.1.1/x",
            "https://[::1]/x",
            "https://[fd00::1]/x",
            "https://srv.local/x",
        ] {
            assert!(is_internal_host(h), "{h}");
        }
        assert!(!is_internal_host("https://fcm.googleapis.com/fcm/send/x"));
        assert!(!is_internal_host(
            "https://updates.push.services.mozilla.com/x"
        ));
    }

    #[test]
    fn rate_limiter_one_per_five_seconds() {
        let mut rl = PushRateLimiter::default();
        let t0 = Instant::now();
        assert!(rl.allow("d", "m", t0));
        assert!(!rl.allow("d", "m", t0 + Duration::from_secs(4)));
        assert!(rl.allow("d", "other", t0 + Duration::from_secs(4)));
        assert!(rl.allow("d", "m", t0 + Duration::from_secs(5)));
        rl.forget("d", "m");
        assert!(rl.allow("d", "m", t0 + Duration::from_secs(6)));
    }
}
