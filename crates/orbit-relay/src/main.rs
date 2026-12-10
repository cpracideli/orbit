use tracing::info;
use tracing_subscriber::EnvFilter;

use orbit_relay::{RelayConfig, RelayServer};

/// `orbit-relay --healthcheck`: GET /healthz on the local bind port and exit
/// 0/1. Lets distroless images (no curl/wget) use a Docker HEALTHCHECK.
fn healthcheck() -> i32 {
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::time::Duration;

    let bind = std::env::var("ORBIT_RELAY_BIND").unwrap_or_else(|_| "0.0.0.0:8787".into());
    let port = bind.rsplit(':').next().unwrap_or("8787");
    let addr = format!("127.0.0.1:{port}");
    let Ok(sock) = addr.parse() else { return 1 };
    let Ok(mut stream) = TcpStream::connect_timeout(&sock, Duration::from_secs(3)) else {
        return 1;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let req = format!("GET /healthz HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    if stream.write_all(req.as_bytes()).is_err() {
        return 1;
    }
    let mut resp = String::new();
    let _ = stream.read_to_string(&mut resp);
    if resp.starts_with("HTTP/1.1 200") && resp.contains("\"status\":\"ok\"") {
        0
    } else {
        1
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args().any(|a| a == "--healthcheck") {
        std::process::exit(healthcheck());
    }

    let env_filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("orbit_relay=info"));
    tracing_subscriber::fmt().with_env_filter(env_filter).init();

    let config = RelayConfig::from_env();
    info!(
        bind = %config.bind,
        public_url = %config.public_url,
        web_dir = %config.web_dir.display(),
        pair_ttl_secs = config.pair_ttl.as_secs(),
        max_frame_bytes = config.max_frame_bytes,
        rate_per_sec = config.rate_per_sec,
        max_devices = config.max_devices_per_desktop,
        "starting orbit-relay"
    );

    let server = RelayServer::bind(config, None).await?;
    server
        .serve_with_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
            info!("shutdown signal received");
        })
        .await?;

    Ok(())
}
