use tracing::info;
use tracing_subscriber::EnvFilter;

use orbit_relay::{RelayConfig, RelayServer};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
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
