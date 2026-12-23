#[cfg(test)]
mod tests {
    use std::time::Duration;

    use futures_util::{SinkExt, StreamExt};
    use tokio::net::TcpListener;
    use tokio_tungstenite::tungstenite::Message as WsMessage;

    use crate::crypto::{encode_key_b64, random_nonce_32, DesktopIdentity, EphemeralKeypair};
    use crate::desktop::{DesktopEvent, DesktopHandle};
    use crate::wire::RelayToDesktop;

    const SILENCE_LIMIT: Duration = Duration::from_millis(600);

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
