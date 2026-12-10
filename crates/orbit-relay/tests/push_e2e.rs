//! Web Push integration tests: a local axum server plays the push service.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::Router;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use orbit_relay::config::SecretString;
use orbit_relay::{RelayConfig, RelayServer, RelayState};
use orbit_remote_client::{
    DesktopEvent, DesktopHandle, DesktopIdentity, DeviceEvent, DeviceHandle, DeviceIdentity,
    PushReason, PushSubscription,
};
use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{Signature, VerifyingKey};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};

struct TestRelay {
    base_url: String,
    state: Arc<RelayState>,
    shutdown_tx: Option<oneshot::Sender<()>>,
}

impl Drop for TestRelay {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

async fn spawn_relay(vapid_private: Option<&str>) -> TestRelay {
    let config = RelayConfig {
        bind: "127.0.0.1:0".to_string(),
        public_url: String::new(),
        web_dir: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("web"),
        vapid_private_key: vapid_private.map(SecretString::new),
        vapid_subject: Some("mailto:test@example.com".to_string()),
        push_allow_insecure_endpoints: true,
        ..RelayConfig::default()
    };
    let server = RelayServer::bind(config, None).await.expect("bind relay");
    let base_url = format!("http://{}", server.local_addr);
    let state = server.state.clone();
    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    tokio::spawn(async move {
        let _ = server
            .serve_with_shutdown(async move {
                let _ = shutdown_rx.await;
            })
            .await;
    });
    TestRelay {
        base_url,
        state,
        shutdown_tx: Some(shutdown_tx),
    }
}

#[derive(Debug, Clone)]
struct Received {
    uri: String,
    headers: HeaderMap,
    body: Vec<u8>,
}

#[derive(Clone)]
struct StubState {
    received: Arc<Mutex<Vec<Received>>>,
    status: Arc<AtomicU16>,
}

struct PushStub {
    base: String,
    received: Arc<Mutex<Vec<Received>>>,
    status: Arc<AtomicU16>,
}

async fn stub_handler(
    State(st): State<StubState>,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> StatusCode {
    st.received.lock().unwrap().push(Received {
        uri: uri.to_string(),
        headers,
        body: body.to_vec(),
    });
    StatusCode::from_u16(st.status.load(Ordering::SeqCst)).unwrap()
}

async fn spawn_push_stub() -> PushStub {
    let st = StubState {
        received: Arc::new(Mutex::new(Vec::new())),
        status: Arc::new(AtomicU16::new(201)),
    };
    let app = Router::new().fallback(stub_handler).with_state(st.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    PushStub {
        base,
        received: st.received,
        status: st.status,
    }
}

impl PushStub {
    async fn wait_count(&self, n: usize) -> Vec<Received> {
        for _ in 0..100 {
            {
                let g = self.received.lock().unwrap();
                if g.len() >= n {
                    return g.clone();
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!(
            "push stub saw {} requests, expected {n}",
            self.received.lock().unwrap().len()
        );
    }

    fn count(&self) -> usize {
        self.received.lock().unwrap().len()
    }
}

async fn http_get_body(base: &str, path: &str) -> String {
    let host_port = base.strip_prefix("http://").unwrap();
    let mut stream = TcpStream::connect(host_port).await.unwrap();
    let req = format!("GET {path} HTTP/1.1\r\nHost: {host_port}\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).await.unwrap();
    let mut resp = String::new();
    stream.read_to_string(&mut resp).await.unwrap();
    assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
    resp.split("\r\n\r\n").nth(1).unwrap_or("").to_string()
}

fn subscription(endpoint: String) -> PushSubscription {
    PushSubscription {
        endpoint,
        p256dh: URL_SAFE_NO_PAD.encode([4u8; 65]),
        auth: URL_SAFE_NO_PAD.encode([9u8; 16]),
    }
}

struct Paired {
    desktop: DesktopHandle,
    desktop_rx: mpsc::UnboundedReceiver<DesktopEvent>,
    device: DeviceHandle,
    device_rx: mpsc::UnboundedReceiver<DeviceEvent>,
    device_id: String,
}

async fn pair(relay: &TestRelay) -> Paired {
    let (desktop, mut desktop_rx) =
        DesktopHandle::connect(&relay.base_url, DesktopIdentity::generate(), Vec::new())
            .await
            .expect("desktop connect");
    let offer = desktop.request_pairing().await.expect("pairing");
    let identity = DeviceIdentity::generate();
    let (device, _desk_id, device_rx) =
        DeviceHandle::pair_with_url(&offer.pairing_url, identity.clone(), "Phone")
            .await
            .expect("device pair");
    for _ in 0..2 {
        let ev = tokio::time::timeout(Duration::from_secs(5), desktop_rx.recv())
            .await
            .expect("desktop event")
            .unwrap();
        assert!(
            matches!(
                ev,
                DesktopEvent::DevicePaired(_) | DesktopEvent::DeviceConnected { .. }
            ),
            "{ev:?}"
        );
    }
    Paired {
        desktop,
        desktop_rx,
        device,
        device_rx,
        device_id: identity.id().to_string(),
    }
}

async fn register(p: &mut Paired, endpoint: String) {
    p.device
        .register_push(subscription(endpoint))
        .await
        .expect("send register");
    loop {
        let ev = tokio::time::timeout(Duration::from_secs(5), p.device_rx.recv())
            .await
            .expect("device event")
            .unwrap();
        match ev {
            DeviceEvent::PushRegistered => break,
            DeviceEvent::Error(e) => panic!("register failed: {e}"),
            _ => {}
        }
    }
}

#[tokio::test]
async fn public_key_endpoint_matches_configured_vapid_key() {
    let private = URL_SAFE_NO_PAD.encode([42u8; 32]);
    let a = spawn_relay(Some(&private)).await;
    let b = spawn_relay(Some(&private)).await;
    let ka: serde_json::Value =
        serde_json::from_str(&http_get_body(&a.base_url, "/push/public-key").await).unwrap();
    let kb: serde_json::Value =
        serde_json::from_str(&http_get_body(&b.base_url, "/push/public-key").await).unwrap();
    assert_eq!(ka, kb, "configured key must be stable across instances");
    let raw = URL_SAFE_NO_PAD
        .decode(ka["public_key"].as_str().unwrap())
        .unwrap();
    assert_eq!((raw.len(), raw[0]), (65, 4));
}

#[tokio::test]
async fn notify_push_posts_empty_vapid_signed_request_and_rate_limits() {
    let relay = spawn_relay(None).await;
    let stub = spawn_push_stub().await;
    let mut p = pair(&relay).await;
    let endpoint = format!("{}/push/abc123", stub.base);
    register(&mut p, endpoint).await;
    assert_eq!(relay.state.push_subscription_count(), 1);

    p.desktop
        .notify_push(vec![p.device_id.clone()], PushReason::AwaitingInput)
        .await
        .unwrap();
    let got = stub.wait_count(1).await;
    let req = &got[0];
    assert_eq!(req.uri, "/push/abc123");
    assert!(req.body.is_empty(), "push must carry no payload");
    assert_eq!(req.headers.get("ttl").unwrap(), "0");
    assert_eq!(req.headers.get("urgency").unwrap(), "normal");
    assert_eq!(req.headers.get("content-length").unwrap(), "0");

    // Authorization: vapid t=<jwt>,k=<public key>, signature verifiable.
    let auth = req.headers.get("authorization").unwrap().to_str().unwrap();
    let rest = auth.strip_prefix("vapid t=").expect("vapid scheme");
    let (jwt, k) = rest.split_once(",k=").expect("k= parameter");
    let key_json: serde_json::Value =
        serde_json::from_str(&http_get_body(&relay.base_url, "/push/public-key").await).unwrap();
    assert_eq!(k, key_json["public_key"].as_str().unwrap());
    let parts: Vec<&str> = jwt.split('.').collect();
    assert_eq!(parts.len(), 3);
    let claims: serde_json::Value =
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1]).unwrap()).unwrap();
    assert_eq!(claims["aud"], stub.base.as_str());
    assert_eq!(claims["sub"], "mailto:test@example.com");
    let now = chrono::Utc::now().timestamp();
    let exp = claims["exp"].as_i64().unwrap();
    assert!(
        (now + 11 * 3600..=now + 12 * 3600 + 5).contains(&exp),
        "exp {exp}"
    );
    let vk = VerifyingKey::from_sec1_bytes(&URL_SAFE_NO_PAD.decode(k).unwrap()).unwrap();
    let sig = Signature::from_slice(&URL_SAFE_NO_PAD.decode(parts[2]).unwrap()).unwrap();
    vk.verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &sig)
        .expect("JWT signature verifies against advertised key");

    // Second notify inside the 5s window is dropped by the relay.
    p.desktop
        .notify_push(vec![p.device_id.clone()], PushReason::Done)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(stub.count(), 1, "rate limit: max 1 push per device / 5s");
    drop(p.desktop_rx);
}

#[tokio::test]
async fn gone_subscription_is_dropped_and_unknown_device_is_refused() {
    let relay = spawn_relay(None).await;
    let stub = spawn_push_stub().await;
    stub.status.store(410, Ordering::SeqCst);
    let mut p = pair(&relay).await;
    register(&mut p, format!("{}/push/gone", stub.base)).await;

    p.desktop
        .notify_push(vec![p.device_id.clone()], PushReason::Done)
        .await
        .unwrap();
    stub.wait_count(1).await;
    for _ in 0..50 {
        if relay.state.push_subscription_count() == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        relay.state.push_subscription_count(),
        0,
        "410 drops the subscription"
    );

    // A device id that is not authorized for this desktop is refused.
    p.desktop
        .notify_push(vec!["not-a-device".to_string()], PushReason::Done)
        .await
        .unwrap();
    let ev = loop {
        let ev = tokio::time::timeout(Duration::from_secs(5), p.desktop_rx.recv())
            .await
            .expect("desktop event")
            .unwrap();
        if let DesktopEvent::Error(e) = ev {
            break e;
        }
    };
    assert!(ev.contains("unauthorized"), "{ev}");
    assert_eq!(stub.count(), 1);
}

#[tokio::test]
async fn revoking_a_device_removes_its_subscription() {
    let relay = spawn_relay(None).await;
    let stub = spawn_push_stub().await;
    let mut p = pair(&relay).await;
    register(&mut p, format!("{}/push/rev", stub.base)).await;
    assert_eq!(relay.state.push_subscription_count(), 1);
    p.desktop.revoke_device(&p.device_id).await.unwrap();
    for _ in 0..50 {
        if relay.state.push_subscription_count() == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(relay.state.push_subscription_count(), 0);
}

#[tokio::test]
async fn invalid_subscription_is_rejected() {
    let relay = spawn_relay(None).await;
    let mut p = pair(&relay).await;
    let mut bad = subscription("ftp://nope/x".to_string());
    bad.auth = "!!".to_string();
    p.device.register_push(bad).await.unwrap();
    let err = loop {
        let ev = tokio::time::timeout(Duration::from_secs(5), p.device_rx.recv())
            .await
            .expect("device event")
            .unwrap();
        if let DeviceEvent::Error(e) = ev {
            break e;
        }
    };
    assert!(err.contains("invalid_message"), "{err}");
    assert_eq!(relay.state.push_subscription_count(), 0);
}
