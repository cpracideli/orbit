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
