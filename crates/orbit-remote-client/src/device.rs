//! Mobile/device-side Orbit Remote client handle.
//!
//! Supports both initial QR-code pairing (`pair` / `pair_with_url`) and
//! authenticated reconnection (`reconnect`), authenticating the desktop against
//! its out-of-band static public key and establishing an end-to-end encrypted
//! session.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use orbit_core::remote::RemoteMessage;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message as WsMessage;

use zeroize::Zeroizing;

use crate::crypto::{
    compute_pairing_proof, decode_key_b64, derive_identity_id, encode_key_b64, DeviceIdentity,
    E2eeSession, EphemeralKeypair, PeerRole,
};
use crate::link::{self, Liveness, WsStream};
use crate::wire::{
    parse_pairing_url, to_ws_endpoint, DeviceToRelay, PushSubscription, RelayEnvelope,
    RelayToDevice,
};
use crate::ClientError;

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// Asynchronous events emitted by [`DeviceHandle`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceEvent {
    /// An authenticated, decrypted application message arrived from the desktop.
    MessageReceived(RemoteMessage),
    /// The desktop revoked this device; the relay closed the connection.
    Revoked { reason: String },
    /// The desktop disconnected from the relay.
    DesktopDisconnected,
    /// The relay stored this device's Web Push subscription.
    PushRegistered,
    /// Non-fatal relay or cryptographic error notification.
    Error(String),
    /// The WebSocket connection to the relay closed.
    Disconnected,
}

enum DeviceCommand {
    Send {
        message: RemoteMessage,
        reply: oneshot::Sender<Result<(), ClientError>>,
    },
    RegisterPush {
        subscription: PushSubscription,
        reply: oneshot::Sender<Result<(), ClientError>>,
    },
    UnregisterPush {
        reply: oneshot::Sender<Result<(), ClientError>>,
    },
    Close {
        reply: oneshot::Sender<Result<(), ClientError>>,
    },
}

/// Handle to an active mobile device connection to an Orbit Relay.
#[derive(Clone)]
pub struct DeviceHandle {
    device_id: String,
    desktop_id: String,
    cmd_tx: mpsc::UnboundedSender<DeviceCommand>,
}

impl DeviceHandle {
    /// Pairs this device with a desktop using a single-use pairing code and
    /// the desktop's out-of-band static public key (typically scanned from QR).
    ///
    /// `pairing_secret_b64` is the desktop-local secret carried in the QR URL
    /// fragment (`ps`). It never reaches the relay: the device only sends
    /// `BLAKE3::keyed_hash(secret, context || desktop_pub || device_pub ||
    /// device_ephemeral_pub || normalized_code)`, which the desktop verifies before
    /// approving. Without the right secret the desktop rejects the pairing.
    ///
    /// Returns `(DeviceHandle, desktop_id, event_receiver)`.
    pub async fn pair(
        relay_url: impl AsRef<str>,
        code: impl Into<String>,
        desktop_public_key_b64: impl Into<String>,
        pairing_secret_b64: Option<&str>,
        identity: DeviceIdentity,
        device_name: impl Into<String>,
    ) -> Result<(Self, String, mpsc::UnboundedReceiver<DeviceEvent>), ClientError> {
        let code = code.into();
        let desktop_pub_str = desktop_public_key_b64.into();
        let desktop_pub = decode_key_b64(&desktop_pub_str)?;
        let expected_desktop_id = derive_identity_id(&desktop_pub);
        let device_eph = EphemeralKeypair::generate();
        let pairing_proof = match pairing_secret_b64 {
            Some(secret_b64) => {
                let secret = Zeroizing::new(decode_key_b64(secret_b64)?);
                encode_key_b64(&compute_pairing_proof(
                    &secret,
                    &desktop_pub,
                    &identity.public_key_bytes(),
                    &device_eph.public_key_bytes(),
                    &code,
                ))
            }
            None => String::new(),
        };

        let ws_url = to_ws_endpoint(relay_url.as_ref(), "/ws/device")?;
        let mut ws = link::open(&ws_url).await?;

        send_device_msg(
            &mut ws,
            &DeviceToRelay::Pair {
                code,
                device_public_key: identity.public_key_b64(),
                device_ephemeral_key: device_eph.public_key_b64(),
                device_name: device_name.into(),
                pairing_proof,
            },
        )
        .await?;

        complete_auth_challenge(&mut ws, &identity).await?;

        let desktop_eph_b64 = match recv_device_msg(&mut ws, HANDSHAKE_TIMEOUT).await? {
            RelayToDevice::Paired {
                desktop_id,
                device_id,
                desktop_ephemeral_key,
            } => {
                if desktop_id != expected_desktop_id {
                    return Err(ClientError::UnexpectedMessage(format!(
                        "desktop_id mismatch: expected {expected_desktop_id}, got {desktop_id}"
                    )));
                }
                if device_id != identity.id() {
                    return Err(ClientError::UnexpectedMessage(format!(
                        "device_id mismatch: expected {}, got {device_id}",
                        identity.id()
                    )));
                }
                desktop_ephemeral_key
            }
            RelayToDevice::Error { code, message } => {
                return Err(ClientError::RelayError { code, message });
            }
            RelayToDevice::Revoked { reason } => {
                return Err(ClientError::Revoked(reason));
            }
            other => {
                return Err(ClientError::UnexpectedMessage(format!(
                    "expected Paired, got {other:?}"
                )));
            }
        };

        let desktop_eph_pub = decode_key_b64(&desktop_eph_b64)?;
        let session = E2eeSession::establish(
            PeerRole::Device,
            &identity,
            &device_eph,
            &desktop_pub,
            &desktop_eph_pub,
        )?;

        let device_id = identity.id().to_string();
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (event_tx, event_rx) = mpsc::unbounded_channel();

        tokio::spawn(device_loop(
            ws,
            device_id.clone(),
            expected_desktop_id.clone(),
            session,
            cmd_rx,
            event_tx,
        ));

        Ok((
            Self {
                device_id,
                desktop_id: expected_desktop_id.clone(),
                cmd_tx,
            },
            expected_desktop_id,
            event_rx,
        ))
    }

    /// Parses a QR pairing URL (`.../pair#v=1&code=...&dpk=...&ps=...`) and pairs.
    pub async fn pair_with_url(
        pairing_url: &str,
        identity: DeviceIdentity,
        device_name: impl Into<String>,
    ) -> Result<(Self, String, mpsc::UnboundedReceiver<DeviceEvent>), ClientError> {
        let parsed = parse_pairing_url(pairing_url)?;
        Self::pair(
            parsed.relay_ws_url,
            parsed.code,
            parsed.desktop_public_key_b64,
            parsed.pairing_secret_b64.as_deref(),
            identity,
            device_name,
        )
        .await
    }

    /// Reconnects an already-paired device to its desktop.
    pub async fn reconnect(
        relay_url: impl AsRef<str>,
        desktop_id: impl Into<String>,
        desktop_public_key_b64: impl Into<String>,
        identity: DeviceIdentity,
    ) -> Result<(Self, mpsc::UnboundedReceiver<DeviceEvent>), ClientError> {
        let desktop_id = desktop_id.into();
        let desktop_pub = decode_key_b64(&desktop_public_key_b64.into())?;
        let derived_desktop_id = derive_identity_id(&desktop_pub);
        if derived_desktop_id != desktop_id {
            return Err(ClientError::UnexpectedMessage(format!(
                "desktop_id {desktop_id} does not match desktop public key ({derived_desktop_id})"
            )));
        }

        let device_eph = EphemeralKeypair::generate();
        let ws_url = to_ws_endpoint(relay_url.as_ref(), "/ws/device")?;
        let mut ws = link::open(&ws_url).await?;

        send_device_msg(
            &mut ws,
            &DeviceToRelay::Reconnect {
                desktop_id: desktop_id.clone(),
                device_public_key: identity.public_key_b64(),
                device_ephemeral_key: device_eph.public_key_b64(),
            },
        )
        .await?;

        complete_auth_challenge(&mut ws, &identity).await?;

        let desktop_eph_b64 = match recv_device_msg(&mut ws, HANDSHAKE_TIMEOUT).await? {
            RelayToDevice::Ready {
                desktop_id: returned_desktop,
                device_id,
                desktop_ephemeral_key,
            } => {
                if returned_desktop != desktop_id {
                    return Err(ClientError::UnexpectedMessage(format!(
                        "desktop_id mismatch: expected {desktop_id}, got {returned_desktop}"
                    )));
                }
                if device_id != identity.id() {
                    return Err(ClientError::UnexpectedMessage(format!(
                        "device_id mismatch: expected {}, got {device_id}",
                        identity.id()
                    )));
                }
                desktop_ephemeral_key
            }
            RelayToDevice::Error { code, message } => {
                return Err(ClientError::RelayError { code, message });
            }
            RelayToDevice::Revoked { reason } => {
                return Err(ClientError::Revoked(reason));
            }
            other => {
                return Err(ClientError::UnexpectedMessage(format!(
                    "expected Ready, got {other:?}"
                )));
            }
        };

        let desktop_eph_pub = decode_key_b64(&desktop_eph_b64)?;
        let session = E2eeSession::establish(
            PeerRole::Device,
            &identity,
            &device_eph,
            &desktop_pub,
            &desktop_eph_pub,
        )?;

        let device_id = identity.id().to_string();
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (event_tx, event_rx) = mpsc::unbounded_channel();

        tokio::spawn(device_loop(
            ws,
            device_id.clone(),
            desktop_id.clone(),
            session,
            cmd_rx,
            event_tx,
        ));

        Ok((
            Self {
                device_id,
                desktop_id,
                cmd_tx,
            },
            event_rx,
        ))
    }

    /// Returns this device's derived public identifier.
    pub fn device_id(&self) -> &str {
        &self.device_id
    }

    /// Returns the paired desktop's identifier.
    pub fn desktop_id(&self) -> &str {
        &self.desktop_id
    }

    /// Encrypts and sends a [`RemoteMessage`] to the paired desktop.
    pub async fn send(&self, message: RemoteMessage) -> Result<(), ClientError> {
        let (reply, rx) = oneshot::channel();
        self.cmd_tx
            .send(DeviceCommand::Send { message, reply })
            .map_err(|_| ClientError::Closed)?;
        rx.await.map_err(|_| ClientError::Closed)?
    }

    /// Registers this device's Web Push subscription with the relay. The relay
    /// confirms with [`DeviceEvent::PushRegistered`].
    pub async fn register_push(&self, subscription: PushSubscription) -> Result<(), ClientError> {
        let (reply, rx) = oneshot::channel();
        self.cmd_tx
            .send(DeviceCommand::RegisterPush {
                subscription,
                reply,
            })
            .map_err(|_| ClientError::Closed)?;
        rx.await.map_err(|_| ClientError::Closed)?
    }

    /// Removes this device's Web Push subscription from the relay.
    pub async fn unregister_push(&self) -> Result<(), ClientError> {
        let (reply, rx) = oneshot::channel();
        self.cmd_tx
            .send(DeviceCommand::UnregisterPush { reply })
            .map_err(|_| ClientError::Closed)?;
        rx.await.map_err(|_| ClientError::Closed)?
    }

    /// Gracefully closes the WebSocket connection to the relay.
    pub async fn close(&self) -> Result<(), ClientError> {
        let (reply, rx) = oneshot::channel();
        self.cmd_tx
            .send(DeviceCommand::Close { reply })
            .map_err(|_| ClientError::Closed)?;
        rx.await.map_err(|_| ClientError::Closed)?
    }
}

async fn send_device_msg(ws: &mut WsStream, msg: &DeviceToRelay) -> Result<(), ClientError> {
    let text = serde_json::to_string(msg)?;
    link::send(ws, WsMessage::Text(text.into())).await
}

async fn recv_device_msg(
    ws: &mut WsStream,
    timeout: Duration,
) -> Result<RelayToDevice, ClientError> {
    tokio::time::timeout(timeout, async {
        while let Some(frame) = ws.next().await {
            match frame? {
                WsMessage::Text(txt) => {
                    let parsed: RelayToDevice = serde_json::from_str(&txt)?;
                    return Ok(parsed);
                }
                WsMessage::Ping(payload) => {
                    let _ = ws.send(WsMessage::Pong(payload)).await;
                }
                WsMessage::Pong(_) => {}
                WsMessage::Close(_) => return Err(ClientError::Closed),
                WsMessage::Binary(_) | WsMessage::Frame(_) => {
                    return Err(ClientError::UnexpectedMessage(
                        "unexpected binary frame from relay".to_string(),
                    ));
                }
            }
        }
        Err(ClientError::Closed)
    })
    .await
    .map_err(|_| ClientError::Timeout)?
}

async fn complete_auth_challenge(
    ws: &mut WsStream,
    identity: &DeviceIdentity,
) -> Result<(), ClientError> {
    let (relay_eph_b64, nonce_b64) = match recv_device_msg(ws, HANDSHAKE_TIMEOUT).await? {
        RelayToDevice::Challenge {
            relay_ephemeral_key,
            nonce,
        } => (relay_ephemeral_key, nonce),
        RelayToDevice::Error { code, message } => {
            return Err(ClientError::RelayError { code, message });
        }
        RelayToDevice::Revoked { reason } => {
            return Err(ClientError::Revoked(reason));
        }
        other => {
            return Err(ClientError::UnexpectedMessage(format!(
                "expected Challenge, got {other:?}"
            )));
        }
    };

    let relay_eph_pub = decode_key_b64(&relay_eph_b64)?;
    let nonce = decode_key_b64(&nonce_b64)?;
    let proof = identity.prove_relay_challenge(&relay_eph_pub, &nonce, PeerRole::Device)?;

    send_device_msg(
        ws,
        &DeviceToRelay::AuthProof {
            proof: encode_key_b64(&proof),
        },
    )
    .await
}

async fn device_loop(
    mut ws: WsStream,
    device_id: String,
    desktop_id: String,
    mut session: E2eeSession,
    mut cmd_rx: mpsc::UnboundedReceiver<DeviceCommand>,
    event_tx: mpsc::UnboundedSender<DeviceEvent>,
) {
    let mut liveness = Liveness::new();

    loop {
        tokio::select! {
            cmd = cmd_rx.recv() => {
                let Some(cmd) = cmd else {
                    let _ = ws.close(None).await;
                    break;
                };
                match cmd {
                    DeviceCommand::Send { message, reply } => {
                        let res = match session.encrypt_message(&message) {
                            Ok(ciphertext) => {
                                let env = RelayEnvelope {
                                    from: device_id.clone(),
                                    to: desktop_id.clone(),
                                    ciphertext,
                                };
                                send_device_msg(&mut ws, &DeviceToRelay::Envelope(env)).await
                            }
                            Err(e) => Err(ClientError::Crypto(e)),
                        };
                        let stuck = matches!(res, Err(ClientError::Timeout));
                        let _ = reply.send(res);
                        if stuck {
                            break;
                        }
                    }
                    DeviceCommand::RegisterPush { subscription, reply } => {
                        let res = send_device_msg(&mut ws, &DeviceToRelay::RegisterPush { subscription }).await;
                        let _ = reply.send(res);
                    }
                    DeviceCommand::UnregisterPush { reply } => {
                        let res = send_device_msg(&mut ws, &DeviceToRelay::UnregisterPush).await;
                        let _ = reply.send(res);
                    }
                    DeviceCommand::Close { reply } => {
                        let res = ws.close(None).await.map_err(ClientError::from);
                        let _ = reply.send(res);
                        break;
                    }
                }
            }
            () = liveness.tick() => {
                if liveness.check(&mut ws).await.is_err() {
                    let _ = event_tx.send(DeviceEvent::Error("relay stopped answering".to_string()));
                    break;
                }
            }
            ws_item = ws.next() => {
                liveness.heard();
                match ws_item {
                    Some(Ok(WsMessage::Text(txt))) => {
                        let msg: RelayToDevice = match serde_json::from_str(&txt) {
                            Ok(m) => m,
                            Err(e) => {
                                let _ = event_tx.send(DeviceEvent::Error(format!("invalid relay frame: {e}")));
                                continue;
                            }
                        };
                        match msg {
                            RelayToDevice::Envelope(env) => {
                                if env.from != desktop_id {
                                    let _ = event_tx.send(DeviceEvent::Error(format!(
                                        "envelope sender mismatch: expected {desktop_id}, got {}",
                                        env.from
                                    )));
                                    continue;
                                }
                                match session.decrypt_message(&env.ciphertext) {
                                    Ok(message) => {
                                        let _ = event_tx.send(DeviceEvent::MessageReceived(message));
                                    }
                                    Err(e) => {
                                        let _ = event_tx.send(DeviceEvent::Error(format!(
                                            "failed to decrypt envelope: {e}"
                                        )));
                                    }
                                }
                            }
                            RelayToDevice::Revoked { reason } => {
                                let _ = event_tx.send(DeviceEvent::Revoked { reason });
                                break;
                            }
                            RelayToDevice::DesktopDisconnected => {
                                let _ = event_tx.send(DeviceEvent::DesktopDisconnected);
                            }
                            RelayToDevice::Error { code, message } => {
                                let _ = event_tx.send(DeviceEvent::Error(format!("{code}: {message}")));
                            }
                            RelayToDevice::Challenge { .. }
                            | RelayToDevice::Paired { .. }
                            | RelayToDevice::Ready { .. }
                            => {}
                            RelayToDevice::PushRegistered => {
                                let _ = event_tx.send(DeviceEvent::PushRegistered);
                            }
                        }
                    }
                    Some(Ok(WsMessage::Ping(payload))) => {
                        if link::send(&mut ws, WsMessage::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(WsMessage::Pong(_))) => {}
                    Some(Ok(WsMessage::Close(_))) | None => break,
                    Some(Ok(WsMessage::Binary(_))) | Some(Ok(WsMessage::Frame(_))) => {}
                    Some(Err(e)) => {
                        let _ = event_tx.send(DeviceEvent::Error(format!("websocket error: {e}")));
                        break;
                    }
                }
            }
        }
    }

    let _ = event_tx.send(DeviceEvent::Disconnected);
}

#[cfg(test)]
mod tests {
    use futures_util::{SinkExt, StreamExt};
    use tokio::net::TcpListener;

    use super::*;
    use crate::crypto::{random_nonce_32, CryptoError, DesktopIdentity, DeviceIdentity};
    use crate::wire::PairingUrlError;

    /// One scripted relay action after it reads the client's first frame
    /// (`Pair` or `Reconnect`).
    enum Step {
        Send(RelayToDevice),
        Text(&'static str),
        Binary,
        /// Sends a valid challenge and consumes the client's `AuthProof`.
        Challenge,
        Close,
        /// Drops the socket without a close frame, like a relay that died.
        Drop,
    }

    /// A fake relay on loopback that plays `steps` to a single device client.
    async fn scripted_relay(steps: Vec<Step>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            // Pair / Reconnect, sent before the client waits for a challenge.
            let _ = ws.next().await;
            for step in steps {
                match step {
                    Step::Send(message) => {
                        let text = serde_json::to_string(&message).unwrap();
                        let _ = ws.send(WsMessage::Text(text.into())).await;
                    }
                    Step::Text(text) => {
                        let _ = ws.send(WsMessage::Text(text.into())).await;
                    }
                    Step::Binary => {
                        let _ = ws.send(WsMessage::Binary(vec![1, 2, 3].into())).await;
                    }
                    Step::Challenge => {
                        let challenge = RelayToDevice::Challenge {
                            relay_ephemeral_key: EphemeralKeypair::generate().public_key_b64(),
                            nonce: encode_key_b64(&random_nonce_32()),
                        };
                        let text = serde_json::to_string(&challenge).unwrap();
                        let _ = ws.send(WsMessage::Text(text.into())).await;
                        let _ = ws.next().await; // AuthProof
                    }
                    Step::Close => {
                        let _ = ws.close(None).await;
                    }
                    Step::Drop => return,
                }
            }
        });
        url
    }

    /// A loopback address where nothing listens (relay fora do ar).
    async fn dead_relay_url() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        url
    }

    async fn pair_error(
        desktop: &DesktopIdentity,
        device: DeviceIdentity,
        steps: Vec<Step>,
    ) -> ClientError {
        let url = scripted_relay(steps).await;
        match DeviceHandle::pair(
            url,
            "AB12-CD34",
            desktop.public_key_b64(),
            None,
            device,
            "Phone",
        )
        .await
        {
            Ok(_) => panic!("pair unexpectedly succeeded"),
            Err(error) => error,
        }
    }

    async fn reconnect_error(
        desktop: &DesktopIdentity,
        device: DeviceIdentity,
        steps: Vec<Step>,
    ) -> ClientError {
        let url = scripted_relay(steps).await;
        match DeviceHandle::reconnect(url, desktop.id(), desktop.public_key_b64(), device).await {
            Ok(_) => panic!("reconnect unexpectedly succeeded"),
            Err(error) => error,
        }
    }

    fn assert_unexpected(error: &ClientError, needle: &str) {
        match error {
            ClientError::UnexpectedMessage(message) => {
                assert!(
                    message.contains(needle),
                    "{message:?} should mention {needle:?}"
                )
            }
            other => panic!("expected UnexpectedMessage mentioning {needle:?}, got {other:?}"),
        }
    }

    fn relay_error() -> RelayToDevice {
        RelayToDevice::Error {
            code: "invalid_pair_code".to_string(),
            message: "code expired".to_string(),
        }
    }

    #[tokio::test]
    async fn unreachable_relay_and_bad_scheme_fail_pair_and_reconnect() {
        let desktop = DesktopIdentity::generate();
        let dead = dead_relay_url().await;

        let error = DeviceHandle::pair(
            &dead,
            "AB12-CD34",
            desktop.public_key_b64(),
            None,
            DeviceIdentity::generate(),
            "Phone",
        )
        .await
        .err()
        .expect("pair to a dead relay must fail");
        assert!(
            matches!(error, ClientError::WebSocket(_)),
            "expected WebSocket error, got {error:?}"
        );

        let error = DeviceHandle::reconnect(
            &dead,
            desktop.id(),
            desktop.public_key_b64(),
            DeviceIdentity::generate(),
        )
        .await
        .err()
        .expect("reconnect to a dead relay must fail");
        assert!(
            matches!(error, ClientError::WebSocket(_)),
            "expected WebSocket error, got {error:?}"
        );

        for error in [
            DeviceHandle::pair(
                "ftp://relay.example",
                "AB12-CD34",
                desktop.public_key_b64(),
                None,
                DeviceIdentity::generate(),
                "Phone",
            )
            .await
            .err()
            .expect("pair with a bad scheme must fail"),
            DeviceHandle::reconnect(
                "ftp://relay.example",
                desktop.id(),
                desktop.public_key_b64(),
                DeviceIdentity::generate(),
            )
            .await
            .err()
            .expect("reconnect with a bad scheme must fail"),
        ] {
            assert!(
                matches!(error, ClientError::Url(PairingUrlError::InvalidScheme)),
                "expected Url(InvalidScheme), got {error:?}"
            );
        }
    }

    #[tokio::test]
    async fn invalid_desktop_key_or_pairing_secret_fails_before_connecting() {
        let desktop = DesktopIdentity::generate();
        // A dead relay proves these are rejected locally: connecting first
        // would surface a WebSocket error instead of a crypto error.
        let dead = dead_relay_url().await;

        for bad_key in ["!!!not-base64!!!", "AAAA"] {
            let error = DeviceHandle::pair(
                &dead,
                "AB12-CD34",
                bad_key,
                None,
                DeviceIdentity::generate(),
                "Phone",
            )
            .await
            .err()
            .expect("pair with an invalid desktop key must fail");
            assert!(
                matches!(error, ClientError::Crypto(_)),
                "key {bad_key:?}: expected Crypto error, got {error:?}"
            );

            let error =
                DeviceHandle::reconnect(&dead, desktop.id(), bad_key, DeviceIdentity::generate())
                    .await
                    .err()
                    .expect("reconnect with an invalid desktop key must fail");
            assert!(
                matches!(error, ClientError::Crypto(_)),
                "key {bad_key:?}: expected Crypto error, got {error:?}"
            );
        }

        // "AAAA" decodes to 3 bytes: the length, not the encoding, is wrong.
        let error = DeviceHandle::pair(
            &dead,
            "AB12-CD34",
            "AAAA",
            None,
            DeviceIdentity::generate(),
            "Phone",
        )
        .await
        .err()
        .expect("short desktop key must fail");
        assert!(
            matches!(
                error,
                ClientError::Crypto(CryptoError::InvalidKeyLength {
                    expected: 32,
                    actual: 3
                })
            ),
            "expected InvalidKeyLength, got {error:?}"
        );

        for bad_secret in ["!!!not-base64!!!", "AAAA"] {
            let error = DeviceHandle::pair(
                &dead,
                "AB12-CD34",
                desktop.public_key_b64(),
                Some(bad_secret),
                DeviceIdentity::generate(),
                "Phone",
            )
            .await
            .err()
            .expect("pair with an invalid pairing secret must fail");
            assert!(
                matches!(error, ClientError::Crypto(_)),
                "secret {bad_secret:?}: expected Crypto error, got {error:?}"
            );
        }
    }

    #[tokio::test]
    async fn pair_with_url_rejects_malformed_urls_and_secrets() {
        let desktop = DesktopIdentity::generate();
        let dead = dead_relay_url().await;

        let error = DeviceHandle::pair_with_url(
            &format!("{dead}/pair"),
            DeviceIdentity::generate(),
            "Phone",
        )
        .await
        .err()
        .expect("pairing URL without fragment must fail");
        assert!(
            matches!(error, ClientError::Url(PairingUrlError::MissingFragment)),
            "expected Url(MissingFragment), got {error:?}"
        );

        let error = DeviceHandle::pair_with_url(
            &format!("{dead}/pair#v=1&code=AB12-CD34&dpk=AAAA"),
            DeviceIdentity::generate(),
            "Phone",
        )
        .await
        .err()
        .expect("pairing URL with a short desktop key must fail");
        assert!(
            matches!(
                error,
                ClientError::Url(PairingUrlError::InvalidPublicKey(_))
            ),
            "expected Url(InvalidPublicKey), got {error:?}"
        );

        // The secret is only decoded inside `pair`, after URL parsing.
        let url = format!(
            "{dead}/pair#v=1&code=AB12-CD34&dpk={}&ps=AAAA",
            desktop.public_key_b64()
        );
        let error = DeviceHandle::pair_with_url(&url, DeviceIdentity::generate(), "Phone")
            .await
            .err()
            .expect("pairing URL with a short secret must fail");
        assert!(
            matches!(error, ClientError::Crypto(_)),
            "expected Crypto error, got {error:?}"
        );
    }

    #[tokio::test]
    async fn reconnect_rejects_desktop_id_that_does_not_match_the_key() {
        let desktop = DesktopIdentity::generate();
        let other = DesktopIdentity::generate();
        let dead = dead_relay_url().await;

        // Rejected locally, before any connection attempt.
        let error = DeviceHandle::reconnect(
            &dead,
            other.id(),
            desktop.public_key_b64(),
            DeviceIdentity::generate(),
        )
        .await
        .err()
        .expect("mismatched desktop_id must fail");
        assert_unexpected(&error, "does not match desktop public key");
    }

    #[tokio::test]
    async fn error_and_revoked_instead_of_challenge_fail_the_handshake() {
        let desktop = DesktopIdentity::generate();
        let device = DeviceIdentity::generate();

        let error = pair_error(&desktop, device.clone(), vec![Step::Send(relay_error())]).await;
        assert!(
            matches!(
                &error,
                ClientError::RelayError { code, message }
                    if code == "invalid_pair_code" && message == "code expired"
            ),
            "expected RelayError, got {error:?}"
        );

        let error = pair_error(
            &desktop,
            device.clone(),
            vec![Step::Send(RelayToDevice::Revoked {
                reason: "removed by desktop".to_string(),
            })],
        )
        .await;
        assert!(
            matches!(&error, ClientError::Revoked(reason) if reason == "removed by desktop"),
            "expected Revoked, got {error:?}"
        );

        let error =
            reconnect_error(&desktop, device.clone(), vec![Step::Send(relay_error())]).await;
        assert!(
            matches!(error, ClientError::RelayError { .. }),
            "expected RelayError, got {error:?}"
        );

        let error = reconnect_error(
            &desktop,
            device,
            vec![Step::Send(RelayToDevice::Revoked {
                reason: "removed by desktop".to_string(),
            })],
        )
        .await;
        assert!(
            matches!(error, ClientError::Revoked(_)),
            "expected Revoked, got {error:?}"
        );
    }

    #[tokio::test]
    async fn unexpected_messages_instead_of_challenge_fail_the_handshake() {
        let desktop = DesktopIdentity::generate();
        let device = DeviceIdentity::generate();
        let ephemeral = EphemeralKeypair::generate().public_key_b64();

        for message in [
            RelayToDevice::Paired {
                desktop_id: desktop.id().to_string(),
                device_id: device.id().to_string(),
                desktop_ephemeral_key: ephemeral.clone(),
            },
            RelayToDevice::Ready {
                desktop_id: desktop.id().to_string(),
                device_id: device.id().to_string(),
                desktop_ephemeral_key: ephemeral,
            },
            RelayToDevice::DesktopDisconnected,
            RelayToDevice::PushRegistered,
            RelayToDevice::Envelope(RelayEnvelope {
                from: desktop.id().to_string(),
                to: device.id().to_string(),
                ciphertext: "AAAA".to_string(),
            }),
        ] {
            let error = pair_error(&desktop, device.clone(), vec![Step::Send(message)]).await;
            assert_unexpected(&error, "expected Challenge");
        }

        let error = reconnect_error(
            &desktop,
            device,
            vec![Step::Send(RelayToDevice::DesktopDisconnected)],
        )
        .await;
        assert_unexpected(&error, "expected Challenge");
    }

    #[tokio::test]
    async fn invalid_frames_instead_of_challenge_fail_the_handshake() {
        let desktop = DesktopIdentity::generate();
        let device = DeviceIdentity::generate();

        for text in [
            "not json at all",
            r#"{"type":"no_such_message"}"#,
            r#"{"type":"error"}"#, // missing code/message
            r#"{"type":"challenge","relay_ephemeral_key":42,"nonce":"AAAA"}"#,
        ] {
            let error = pair_error(&desktop, device.clone(), vec![Step::Text(text)]).await;
            assert!(
                matches!(error, ClientError::Json(_)),
                "frame {text:?}: expected Json error, got {error:?}"
            );
        }

        let error = pair_error(&desktop, device.clone(), vec![Step::Binary]).await;
        assert_unexpected(&error, "unexpected binary frame");

        let error = pair_error(&desktop, device.clone(), vec![Step::Close]).await;
        assert!(
            matches!(error, ClientError::Closed),
            "expected Closed, got {error:?}"
        );

        // Abrupt drop: tungstenite may surface it as a websocket error
        // instead of a clean end of stream; either way it is not a hang.
        let error = pair_error(&desktop, device.clone(), vec![Step::Drop]).await;
        assert!(
            matches!(error, ClientError::Closed | ClientError::WebSocket(_)),
            "expected Closed or WebSocket, got {error:?}"
        );

        let error = reconnect_error(&desktop, device, vec![Step::Text("garbage")]).await;
        assert!(
            matches!(error, ClientError::Json(_)),
            "expected Json error, got {error:?}"
        );
    }

    #[tokio::test]
    async fn challenge_with_invalid_relay_key_or_nonce_fails() {
        let desktop = DesktopIdentity::generate();
        let device = DeviceIdentity::generate();
        let valid_key = EphemeralKeypair::generate().public_key_b64();
        let valid_nonce = encode_key_b64(&random_nonce_32());
        let zero_key = encode_key_b64(&[0u8; 32]);

        for (relay_ephemeral_key, nonce) in [
            ("!!!not-base64!!!".to_string(), valid_nonce.clone()),
            ("AAAA".to_string(), valid_nonce.clone()),
            (valid_key.clone(), "!!!not-base64!!!".to_string()),
            (valid_key, "AAAA".to_string()),
            // Well-formed but non-contributory: the proof cannot be computed.
            (zero_key, valid_nonce),
        ] {
            let challenge = RelayToDevice::Challenge {
                relay_ephemeral_key,
                nonce,
            };
            let error = pair_error(&desktop, device.clone(), vec![Step::Send(challenge)]).await;
            assert!(
                matches!(error, ClientError::Crypto(_)),
                "expected Crypto error, got {error:?}"
            );
        }

        let challenge = RelayToDevice::Challenge {
            relay_ephemeral_key: "AAAA".to_string(),
            nonce: encode_key_b64(&random_nonce_32()),
        };
        let error = reconnect_error(&desktop, device, vec![Step::Send(challenge)]).await;
        assert!(
            matches!(error, ClientError::Crypto(_)),
            "expected Crypto error, got {error:?}"
        );
    }

    #[tokio::test]
    async fn error_revoked_and_unexpected_after_challenge_fail_the_handshake() {
        let desktop = DesktopIdentity::generate();
        let device = DeviceIdentity::generate();
        let ephemeral = EphemeralKeypair::generate().public_key_b64();

        let error = pair_error(
            &desktop,
            device.clone(),
            vec![Step::Challenge, Step::Send(relay_error())],
        )
        .await;
        assert!(
            matches!(error, ClientError::RelayError { .. }),
            "expected RelayError, got {error:?}"
        );

        let error = pair_error(
            &desktop,
            device.clone(),
            vec![
                Step::Challenge,
                Step::Send(RelayToDevice::Revoked {
                    reason: "removed by desktop".to_string(),
                }),
            ],
        )
        .await;
        assert!(
            matches!(error, ClientError::Revoked(_)),
            "expected Revoked, got {error:?}"
        );

        // Ready is the reconnect answer; pairing must not accept it, and a
        // second Challenge or a disconnect notice is equally out of place.
        for message in [
            RelayToDevice::Ready {
                desktop_id: desktop.id().to_string(),
                device_id: device.id().to_string(),
                desktop_ephemeral_key: ephemeral.clone(),
            },
            RelayToDevice::DesktopDisconnected,
            RelayToDevice::PushRegistered,
        ] {
            let error = pair_error(
                &desktop,
                device.clone(),
                vec![Step::Challenge, Step::Send(message)],
            )
            .await;
            assert_unexpected(&error, "expected Paired");
        }
        let error = pair_error(
            &desktop,
            device.clone(),
            vec![Step::Challenge, Step::Challenge],
        )
        .await;
        assert_unexpected(&error, "expected Paired");

        let error = reconnect_error(
            &desktop,
            device.clone(),
            vec![Step::Challenge, Step::Send(relay_error())],
        )
        .await;
        assert!(
            matches!(error, ClientError::RelayError { .. }),
            "expected RelayError, got {error:?}"
        );

        let error = reconnect_error(
            &desktop,
            device.clone(),
            vec![
                Step::Challenge,
                Step::Send(RelayToDevice::Revoked {
                    reason: "removed by desktop".to_string(),
                }),
            ],
        )
        .await;
        assert!(
            matches!(error, ClientError::Revoked(_)),
            "expected Revoked, got {error:?}"
        );

        // Paired is the pairing answer; reconnect must not accept it.
        let error = reconnect_error(
            &desktop,
            device,
            vec![
                Step::Challenge,
                Step::Send(RelayToDevice::Paired {
                    desktop_id: desktop.id().to_string(),
                    device_id: DeviceIdentity::generate().id().to_string(),
                    desktop_ephemeral_key: ephemeral,
                }),
            ],
        )
        .await;
        assert_unexpected(&error, "expected Ready");
    }

    #[tokio::test]
    async fn invalid_frames_after_challenge_fail_the_handshake() {
        let desktop = DesktopIdentity::generate();
        let device = DeviceIdentity::generate();

        let error = pair_error(
            &desktop,
            device.clone(),
            vec![Step::Challenge, Step::Text("garbage")],
        )
        .await;
        assert!(
            matches!(error, ClientError::Json(_)),
            "expected Json error, got {error:?}"
        );

        let error = pair_error(
            &desktop,
            device.clone(),
            vec![Step::Challenge, Step::Binary],
        )
        .await;
        assert_unexpected(&error, "unexpected binary frame");

        let error = pair_error(&desktop, device.clone(), vec![Step::Challenge, Step::Close]).await;
        assert!(
            matches!(error, ClientError::Closed),
            "expected Closed, got {error:?}"
        );

        let error = reconnect_error(&desktop, device, vec![Step::Challenge, Step::Drop]).await;
        assert!(
            matches!(error, ClientError::Closed | ClientError::WebSocket(_)),
            "expected Closed or WebSocket, got {error:?}"
        );
    }

    #[tokio::test]
    async fn paired_and_ready_with_mismatched_ids_are_rejected() {
        let desktop = DesktopIdentity::generate();
        let device = DeviceIdentity::generate();
        let other = DesktopIdentity::generate();
        let ephemeral = EphemeralKeypair::generate().public_key_b64();

        let error = pair_error(
            &desktop,
            device.clone(),
            vec![
                Step::Challenge,
                Step::Send(RelayToDevice::Paired {
                    desktop_id: other.id().to_string(),
                    device_id: device.id().to_string(),
                    desktop_ephemeral_key: ephemeral.clone(),
                }),
            ],
        )
        .await;
        assert_unexpected(&error, "desktop_id mismatch");

        let error = pair_error(
            &desktop,
            device.clone(),
            vec![
                Step::Challenge,
                Step::Send(RelayToDevice::Paired {
                    desktop_id: desktop.id().to_string(),
                    device_id: other.id().to_string(),
                    desktop_ephemeral_key: ephemeral.clone(),
                }),
            ],
        )
        .await;
        assert_unexpected(&error, "device_id mismatch");

        let error = reconnect_error(
            &desktop,
            device.clone(),
            vec![
                Step::Challenge,
                Step::Send(RelayToDevice::Ready {
                    desktop_id: other.id().to_string(),
                    device_id: device.id().to_string(),
                    desktop_ephemeral_key: ephemeral.clone(),
                }),
            ],
        )
        .await;
        assert_unexpected(&error, "desktop_id mismatch");

        let error = reconnect_error(
            &desktop,
            device,
            vec![
                Step::Challenge,
                Step::Send(RelayToDevice::Ready {
                    desktop_id: desktop.id().to_string(),
                    device_id: other.id().to_string(),
                    desktop_ephemeral_key: ephemeral,
                }),
            ],
        )
        .await;
        assert_unexpected(&error, "device_id mismatch");
    }

    #[tokio::test]
    async fn paired_and_ready_with_invalid_desktop_ephemeral_key_are_rejected() {
        let desktop = DesktopIdentity::generate();
        let device = DeviceIdentity::generate();

        // Invalid encoding, wrong length, and a well-formed but
        // non-contributory (all-zero) key.
        for bad_key in [
            "!!!not-base64!!!".to_string(),
            "AAAA".to_string(),
            encode_key_b64(&[0u8; 32]),
        ] {
            let error = pair_error(
                &desktop,
                device.clone(),
                vec![
                    Step::Challenge,
                    Step::Send(RelayToDevice::Paired {
                        desktop_id: desktop.id().to_string(),
                        device_id: device.id().to_string(),
                        desktop_ephemeral_key: bad_key,
                    }),
                ],
            )
            .await;
            assert!(
                matches!(error, ClientError::Crypto(_)),
                "expected Crypto error, got {error:?}"
            );
        }

        let device_id = device.id().to_string();
        let error = reconnect_error(
            &desktop,
            device,
            vec![
                Step::Challenge,
                Step::Send(RelayToDevice::Ready {
                    desktop_id: desktop.id().to_string(),
                    device_id,
                    desktop_ephemeral_key: "AAAA".to_string(),
                }),
            ],
        )
        .await;
        assert!(
            matches!(error, ClientError::Crypto(_)),
            "expected Crypto error, got {error:?}"
        );
    }

    #[tokio::test]
    async fn weak_desktop_static_key_is_rejected_when_establishing_the_session() {
        // An all-zero desktop key decodes and its id derives normally, so
        // pairing only fails once the E2EE session is established.
        let zero_key = encode_key_b64(&[0u8; 32]);
        let zero_id = derive_identity_id(&[0u8; 32]);
        let device = DeviceIdentity::generate();
        let ephemeral = EphemeralKeypair::generate().public_key_b64();

        let url = scripted_relay(vec![
            Step::Challenge,
            Step::Send(RelayToDevice::Paired {
                desktop_id: zero_id.clone(),
                device_id: device.id().to_string(),
                desktop_ephemeral_key: ephemeral.clone(),
            }),
        ])
        .await;
        let error = DeviceHandle::pair(url, "AB12-CD34", &zero_key, None, device.clone(), "Phone")
            .await
            .err()
            .expect("pair with a weak desktop key must fail");
        assert!(
            matches!(error, ClientError::Crypto(CryptoError::WeakSharedSecret)),
            "expected WeakSharedSecret, got {error:?}"
        );

        let url = scripted_relay(vec![
            Step::Challenge,
            Step::Send(RelayToDevice::Ready {
                desktop_id: zero_id.clone(),
                device_id: device.id().to_string(),
                desktop_ephemeral_key: ephemeral,
            }),
        ])
        .await;
        let error = DeviceHandle::reconnect(url, &zero_id, &zero_key, device)
            .await
            .err()
            .expect("reconnect with a weak desktop key must fail");
        assert!(
            matches!(error, ClientError::Crypto(CryptoError::WeakSharedSecret)),
            "expected WeakSharedSecret, got {error:?}"
        );
    }
}
