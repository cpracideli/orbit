//! Avisos no celular enviados direto pelo computador (Web Push).
//!
//! O texto vai cifrado para o navegador do celular (RFC 8291, `aes128gcm`): o servico de push do
//! Google, da Mozilla ou da Apple so ve que houve um aviso. A chave VAPID (RFC 8292) e do proprio
//! celular, que a entrega ao computador pelo canal cifrado. Assim o relay nao participa, e
//! reinicia-lo nao perde nenhuma inscricao.

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes128Gcm, Nonce};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use hkdf::Hkdf;
use orbit_core::remote::RemotePushTarget;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use p256::elliptic_curve::sec1::ToEncodedPoint;
use p256::{PublicKey, SecretKey};
use rand::rngs::OsRng;
use rand::RngCore;
use sha2::Sha256;
use thiserror::Error;

/// `sub` do VAPID: a Apple recusa contatos que nao existem.
const VAPID_SUBJECT: &str = "https://github.com/cpracideli/orbit";
const VAPID_TTL_SECS: i64 = 12 * 3600;
const RECORD_SIZE: u32 = 4096;
/// O que cabe num registro, fora o cabecalho e a etiqueta do AES-GCM.
pub const MAX_PAYLOAD: usize = 3000;
const MAX_ENDPOINT_LEN: usize = 2048;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum PushTargetError {
    #[error("push endpoint must be a public https URL")]
    Endpoint,
    #[error("push keys are not valid")]
    Keys,
    #[error("push payload is too large")]
    Payload,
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

struct Keys {
    browser: PublicKey,
    auth: Vec<u8>,
    vapid: SigningKey,
}

fn decode(value: &str) -> Result<Vec<u8>, PushTargetError> {
    URL_SAFE_NO_PAD
        .decode(value.trim_end_matches('='))
        .map_err(|_| PushTargetError::Keys)
}

fn keys(target: &RemotePushTarget) -> Result<Keys, PushTargetError> {
    let auth = decode(&target.auth)?;
    if !(8..=64).contains(&auth.len()) {
        return Err(PushTargetError::Keys);
    }
    Ok(Keys {
        browser: PublicKey::from_sec1_bytes(&decode(&target.p256dh)?)
            .map_err(|_| PushTargetError::Keys)?,
        auth,
        vapid: SigningKey::from_slice(&decode(&target.vapid_key)?)
            .map_err(|_| PushTargetError::Keys)?,
    })
}

/// So testes locais (e nunca num build de release) falam com um servico de push em http.
fn allow_insecure() -> bool {
    cfg!(debug_assertions) && std::env::var_os("ORBIT_PUSH_ALLOW_INSECURE").is_some()
}

/// Confere o que o celular mandou antes de guardar.
pub fn validate(target: &RemotePushTarget) -> Result<(), PushTargetError> {
    let endpoint = target.endpoint.as_str();
    let public = endpoint.starts_with("https://") && !is_internal_host(endpoint);
    if endpoint.len() > MAX_ENDPOINT_LEN
        || !(public || allow_insecure())
        || endpoint
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
        || endpoint_origin(endpoint).is_none_or(|origin| origin.contains('@'))
    {
        return Err(PushTargetError::Endpoint);
    }
    keys(target).map(|_| ())
}

fn hkdf<const N: usize>(salt: &[u8], ikm: &[u8], info: &[u8]) -> [u8; N] {
    let mut out = [0u8; N];
    Hkdf::<Sha256>::new(Some(salt), ikm)
        .expand(info, &mut out)
        .expect("short HKDF output");
    out
}

/// Corpo `aes128gcm` que so o navegador dono de `browser` e `auth` abre.
fn encrypt(
    browser: &PublicKey,
    auth: &[u8],
    payload: &[u8],
    ephemeral: &SecretKey,
    salt: [u8; 16],
) -> Vec<u8> {
    let shared = p256::ecdh::diffie_hellman(ephemeral.to_nonzero_scalar(), browser.as_affine());
    let browser_point = browser.to_encoded_point(false);
    let own_point = ephemeral.public_key().to_encoded_point(false);
    let info = [
        b"WebPush: info\0",
        browser_point.as_bytes(),
        own_point.as_bytes(),
    ]
    .concat();
    let ikm: [u8; 32] = hkdf(auth, shared.raw_secret_bytes(), &info);
    let key: [u8; 16] = hkdf(&salt, &ikm, b"Content-Encoding: aes128gcm\0");
    let nonce: [u8; 12] = hkdf(&salt, &ikm, b"Content-Encoding: nonce\0");
    // 0x02 marca o ultimo (e unico) registro.
    let plain = [payload, &[2]].concat();
    let sealed = Aes128Gcm::new(&key.into())
        .encrypt(Nonce::from_slice(&nonce), plain.as_slice())
        .expect("payload within AES-GCM limits");
    let mut body = salt.to_vec();
    body.extend_from_slice(&RECORD_SIZE.to_be_bytes());
    body.push(own_point.len() as u8);
    body.extend_from_slice(own_point.as_bytes());
    body.extend_from_slice(&sealed);
    body
}

fn authorization(vapid: &SigningKey, endpoint: &str, now_unix: i64) -> Option<String> {
    let header = URL_SAFE_NO_PAD.encode(br#"{"typ":"JWT","alg":"ES256"}"#);
    let claims = serde_json::json!({
        "aud": endpoint_origin(endpoint)?,
        "exp": now_unix + VAPID_TTL_SECS,
        "sub": VAPID_SUBJECT,
    });
    let input = format!("{header}.{}", URL_SAFE_NO_PAD.encode(claims.to_string()));
    let signature: Signature = vapid.sign(input.as_bytes());
    let public = vapid.verifying_key().to_encoded_point(false);
    Some(format!(
        "vapid t={input}.{},k={}",
        URL_SAFE_NO_PAD.encode(signature.to_bytes()),
        URL_SAFE_NO_PAD.encode(public.as_bytes())
    ))
}

/// Um aviso pronto para o servico de push.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushRequest {
    pub endpoint: String,
    pub headers: Vec<(&'static str, String)>,
    pub body: Vec<u8>,
}

/// Monta o pedido HTTP. Um aviso novo com o mesmo `topic` substitui o que ainda nao foi
/// entregue; `urgent` acorda um celular que esta economizando bateria.
pub fn prepare(
    target: &RemotePushTarget,
    payload: &[u8],
    topic: &str,
    urgent: bool,
    now_unix: i64,
) -> Result<PushRequest, PushTargetError> {
    if payload.len() > MAX_PAYLOAD {
        return Err(PushTargetError::Payload);
    }
    validate(target)?;
    let keys = keys(target)?;
    let mut salt = [0u8; 16];
    OsRng.fill_bytes(&mut salt);
    let ephemeral = SecretKey::random(&mut OsRng);
    let body = encrypt(&keys.browser, &keys.auth, payload, &ephemeral, salt);
    // Ate 32 caracteres base64url.
    let topic: String = topic
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(32)
        .collect();
    let mut headers = vec![
        (
            "Authorization",
            authorization(&keys.vapid, &target.endpoint, now_unix)
                .ok_or(PushTargetError::Endpoint)?,
        ),
        ("Content-Encoding", "aes128gcm".to_string()),
        ("Content-Type", "application/octet-stream".to_string()),
        // Um celular sem rede por mais tempo que isto ja nao precisa do aviso.
        ("TTL", (4 * 3600).to_string()),
        (
            "Urgency",
            if urgent { "high" } else { "normal" }.to_string(),
        ),
    ];
    if !topic.is_empty() {
        headers.push(("Topic", topic));
    }
    Ok(PushRequest {
        endpoint: target.endpoint.clone(),
        headers,
        body,
    })
}

/// O que o servico de push respondeu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushSent {
    Delivered,
    /// A inscricao nao existe mais: o app foi removido ou os avisos, desligados.
    Gone,
    Failed(String),
}

#[cfg(feature = "client")]
pub async fn send(request: PushRequest) -> PushSent {
    use std::sync::OnceLock;
    use std::time::Duration;

    static CLIENT: OnceLock<Option<reqwest::Client>> = OnceLock::new();
    let client = CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("orbit")
            .build()
            .ok()
    });
    let Some(client) = client else {
        return PushSent::Failed("no HTTP client".to_string());
    };
    let mut post = client.post(&request.endpoint).body(request.body);
    for (name, value) in request.headers {
        post = post.header(name, value);
    }
    match post.send().await {
        Ok(response) if response.status().is_success() => PushSent::Delivered,
        Ok(response) if matches!(response.status().as_u16(), 404 | 410) => PushSent::Gone,
        Ok(response) => PushSent::Failed(format!("push service answered {}", response.status())),
        // Sem o endereco: ele identifica o aparelho.
        Err(err) => PushSent::Failed(err.without_url().to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::signature::Verifier;

    fn b64(value: &str) -> Vec<u8> {
        URL_SAFE_NO_PAD.decode(value).unwrap()
    }

    // RFC 8291, apendice A.
    const BROWSER_PUBLIC: &str =
        "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
    const AUTH: &str = "BTBZMqHH6r4Tts7J_aSIgg";

    fn target(endpoint: &str) -> RemotePushTarget {
        RemotePushTarget {
            endpoint: endpoint.to_string(),
            p256dh: BROWSER_PUBLIC.to_string(),
            auth: AUTH.to_string(),
            vapid_key: URL_SAFE_NO_PAD.encode([7u8; 32]),
        }
    }

    #[test]
    fn encrypts_like_the_example_in_the_rfc() {
        let ephemeral =
            SecretKey::from_slice(&b64("yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw")).unwrap();
        let body = encrypt(
            &PublicKey::from_sec1_bytes(&b64(BROWSER_PUBLIC)).unwrap(),
            &b64(AUTH),
            b"When I grow up, I want to be a watermelon",
            &ephemeral,
            b64("DGv6ra1nlYgDCS1FRnbzlw").try_into().unwrap(),
        );
        assert_eq!(
            URL_SAFE_NO_PAD.encode(body),
            "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLoc\
             InmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLV\
             WGNWQexSgSxsj_Qulcy4a-fN"
        );
    }

    #[test]
    fn the_request_is_signed_for_the_push_service() {
        let target = target("https://web.push.apple.com/QGh/abc");
        let request = prepare(&target, b"oi", "a1b2-c3d4", true, 1_000).unwrap();
        let header = |name: &str| {
            request
                .headers
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| v.as_str())
                .unwrap()
        };
        assert_eq!(header("Content-Encoding"), "aes128gcm");
        assert_eq!(header("Urgency"), "high");
        assert_eq!(header("Topic"), "a1b2c3d4");
        assert!(!request.body.windows(2).any(|w| w == b"oi"));

        let auth = header("Authorization").strip_prefix("vapid t=").unwrap();
        let (jwt, key) = auth.split_once(",k=").unwrap();
        let (input, signature) = jwt.rsplit_once('.').unwrap();
        let claims: serde_json::Value =
            serde_json::from_slice(&b64(input.split_once('.').unwrap().1)).unwrap();
        assert_eq!(claims["aud"], "https://web.push.apple.com");
        assert_eq!(claims["exp"], 1_000 + 12 * 3600);
        p256::ecdsa::VerifyingKey::from_sec1_bytes(&b64(key))
            .unwrap()
            .verify(
                input.as_bytes(),
                &Signature::from_slice(&b64(signature)).unwrap(),
            )
            .unwrap();
        assert_eq!(
            prepare(&target, &[0; MAX_PAYLOAD + 1], "", true, 0),
            Err(PushTargetError::Payload)
        );
    }

    #[cfg(feature = "client")]
    #[tokio::test]
    async fn learns_from_the_push_service_when_the_phone_is_gone() {
        use std::io::{Read, Write};

        for (status, expected) in [
            ("201 Created", PushSent::Delivered),
            ("410 Gone", PushSent::Gone),
            (
                "403 Forbidden",
                PushSent::Failed("push service answered 403 Forbidden".into()),
            ),
        ] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let endpoint = format!("http://{}/send/a", listener.local_addr().unwrap());
            let service = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let mut got = Vec::new();
                let mut buffer = [0u8; 1024];
                while !got.ends_with(b"corpo") {
                    let read = stream.read(&mut buffer).unwrap();
                    assert!(read > 0);
                    got.extend_from_slice(&buffer[..read]);
                }
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                )
                .unwrap();
                String::from_utf8(got).unwrap().to_ascii_lowercase()
            });
            let sent = send(PushRequest {
                endpoint,
                headers: vec![("TTL", "60".to_string())],
                body: b"corpo".to_vec(),
            })
            .await;
            assert_eq!(sent, expected);
            let got = service.join().unwrap();
            assert!(got.starts_with("post /send/a ") && got.contains("ttl: 60"));
        }
    }

    #[test]
    fn refuses_endpoints_inside_the_network_and_bad_keys() {
        assert_eq!(validate(&target("https://fcm.googleapis.com/x")), Ok(()));
        for endpoint in [
            "http://fcm.googleapis.com/x",
            "https://localhost/x",
            "https://192.168.0.1/x",
            "https://[::1]/x",
            "https://user@fcm.googleapis.com/x",
            "https://fcm.googleapis.com/x y",
            "file:///etc/passwd",
            "",
        ] {
            assert_eq!(
                validate(&target(endpoint)),
                Err(PushTargetError::Endpoint),
                "{endpoint}"
            );
        }
        let good = target("https://fcm.googleapis.com/x");
        for bad in [
            RemotePushTarget {
                p256dh: "AAAA".into(),
                ..good.clone()
            },
            RemotePushTarget {
                auth: "%".into(),
                ..good.clone()
            },
            RemotePushTarget {
                vapid_key: "AAAA".into(),
                ..good
            },
        ] {
            assert_eq!(validate(&bad), Err(PushTargetError::Keys));
        }
    }
}
