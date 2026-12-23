//! Celular de teste: linhas `pair URL`, `open`, `close` ou uma mensagem JSON na entrada; o que chega sai em JSON.
use orbit_core::remote::RemoteMessage;
use orbit_remote_client::{DeviceHandle, DeviceIdentity};
use tokio::io::AsyncBufReadExt;
#[tokio::main]
async fn main() {
    let me = DeviceIdentity::generate();
    let (mut handle, mut relay, mut desk, mut key) = (None::<DeviceHandle>, String::new(), String::new(), String::new());
    let mut lines = tokio::io::BufReader::new(tokio::io::stdin()).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let rx = if let Some(url) = line.strip_prefix("pair ") {
            relay = url.split("/pair").next().unwrap().to_string();
            key = url.split('#').nth(1).unwrap().split('&').find_map(|p| p.strip_prefix("dpk=")).unwrap().to_string();
            match DeviceHandle::pair_with_url(url, me.clone(), "Celular").await { Ok((h, d, rx)) => { println!("{{\"type\":\"_paired\",\"device\":\"{}\"}}", h.device_id()); handle = Some(h); desk = d; Some(rx) } Err(e) => { println!("{{\"type\":\"_error\",\"e\":\"{e}\"}}"); None } }
        } else if line == "open" {
            match DeviceHandle::reconnect(&relay, &desk, &key, me.clone()).await { Ok((h, rx)) => { println!("{{\"type\":\"_open\"}}"); handle = Some(h); Some(rx) } Err(e) => { println!("{{\"type\":\"_error\",\"e\":\"{e}\"}}"); None } }
        } else if line == "close" { if let Some(h) = handle.take() { let _ = h.close().await; } println!("{{\"type\":\"_closed\"}}"); None
        } else {
            let message: RemoteMessage = serde_json::from_str(&line).expect("mensagem");
            let sent = match &handle { Some(h) => h.send(message).await.is_ok(), None => false };
            if !sent { println!("{{\"type\":\"_unsent\"}}"); }
            None
        };
        if let Some(mut rx) = rx {
            tokio::spawn(async move { while let Some(event) = rx.recv().await { match event { orbit_remote_client::DeviceEvent::MessageReceived(m) => println!("{}", serde_json::to_string(&m).unwrap()), other => println!("{{\"type\":\"_event\",\"e\":{:?}}}", format!("{other:?}")) } } });
        }
    }
}
