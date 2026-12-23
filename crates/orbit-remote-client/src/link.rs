//! Opening, writing to and watching the WebSocket to the relay.
//!
//! A connection can die without a word: the computer sleeps, the Wi-Fi changes, a router drops
//! the flow. The socket then stays "open" for many minutes, and only silence tells. The relay
//! pings its peers and drops the silent ones; these are the same checks on this side.

use std::time::Duration;

use futures_util::SinkExt;
use tokio::time::{Instant, Interval, MissedTickBehavior};
use tokio_tungstenite::tungstenite::Message as WsMessage;

use crate::ClientError;

pub(crate) type WsStream =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const SEND_TIMEOUT: Duration = Duration::from_secs(20);
#[cfg(not(test))]
const PING_EVERY: Duration = Duration::from_secs(20);
#[cfg(not(test))]
const SILENCE_LIMIT: Duration = Duration::from_secs(60);
#[cfg(test)]
const PING_EVERY: Duration = Duration::from_millis(100);
#[cfg(test)]
const SILENCE_LIMIT: Duration = Duration::from_millis(600);

pub(crate) async fn open(ws_url: &str) -> Result<WsStream, ClientError> {
    let (ws, _) = tokio::time::timeout(CONNECT_TIMEOUT, tokio_tungstenite::connect_async(ws_url))
        .await
        .map_err(|_| ClientError::Timeout)??;
    Ok(ws)
}

/// Writes one frame. After a [`ClientError::Timeout`] the connection is of no more use.
pub(crate) async fn send(ws: &mut WsStream, frame: WsMessage) -> Result<(), ClientError> {
    tokio::time::timeout(SEND_TIMEOUT, ws.send(frame))
        .await
        .map_err(|_| ClientError::Timeout)??;
    Ok(())
}

/// Knows whether the relay is still there. Call [`Self::heard`] for every frame received and
/// [`Self::check`] each time [`Self::tick`] completes.
pub(crate) struct Liveness {
    interval: Interval,
    last_heard: Instant,
}

impl Liveness {
    pub(crate) fn new() -> Self {
        let mut interval = tokio::time::interval(PING_EVERY);
        // After a long pause (sleep) one ping is enough.
        interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
        Self {
            interval,
            last_heard: Instant::now(),
        }
    }

    pub(crate) fn heard(&mut self) {
        self.last_heard = Instant::now();
    }

    pub(crate) async fn tick(&mut self) {
        self.interval.tick().await;
    }

    /// Pings the relay. `Err` when it has been silent for too long or cannot be written to.
    pub(crate) async fn check(&self, ws: &mut WsStream) -> Result<(), ClientError> {
        if self.last_heard.elapsed() > SILENCE_LIMIT {
            return Err(ClientError::Timeout);
        }
        send(ws, WsMessage::Ping(Vec::new().into())).await
    }
}

#[cfg(test)]
mod tests {
    use futures_util::StreamExt;
    use tokio::net::TcpListener;

    use super::*;
    use crate::crypto::{encode_key_b64, random_nonce_32, DesktopIdentity, EphemeralKeypair};
    use crate::desktop::{DesktopEvent, DesktopHandle};
    use crate::wire::RelayToDesktop;

    /// A relay that authenticates one desktop. Then it answers pings, or goes mute with the
    /// socket still open, like a network that disappeared.
    async fn relay(mute: bool) -> (String, DesktopIdentity) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let identity = DesktopIdentity::generate();
        let desktop_id = identity.id().to_string();
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            let reply = |message: &RelayToDesktop| {
                WsMessage::Text(serde_json::to_string(message).unwrap().into())
            };
            ws.next().await.unwrap().unwrap(); // Register
            ws.send(reply(&RelayToDesktop::Challenge {
                relay_ephemeral_key: EphemeralKeypair::generate().public_key_b64(),
                nonce: encode_key_b64(&random_nonce_32()),
            }))
            .await
            .unwrap();
            ws.next().await.unwrap().unwrap(); // AuthProof
            ws.send(reply(&RelayToDesktop::Registered { desktop_id }))
                .await
                .unwrap();
            if mute {
                std::future::pending::<()>().await;
            }
            while ws.next().await.is_some() {}
        });
        (url, identity)
    }

    #[tokio::test]
    async fn a_mute_relay_counts_as_disconnected() {
        let (url, identity) = relay(true).await;
        let (_desktop, mut events) = DesktopHandle::connect(&url, identity, Vec::new())
            .await
            .expect("connect");
        let ended = tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(event) = events.recv().await {
                if event == DesktopEvent::Disconnected {
                    return true;
                }
            }
            false
        });
        assert!(ended.await.expect("still thinks it is connected"));
    }

    #[tokio::test]
    async fn a_quiet_relay_that_answers_pings_stays_connected() {
        let (url, identity) = relay(false).await;
        let (_desktop, mut events) = DesktopHandle::connect(&url, identity, Vec::new())
            .await
            .expect("connect");
        let quiet = tokio::time::timeout(SILENCE_LIMIT * 3, events.recv()).await;
        assert!(quiet.is_err(), "unexpected event: {quiet:?}");
    }
}
