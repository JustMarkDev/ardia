use ardia_sync_relay::build_state;
use ardia_sync_relay::config::RelayConfig;
use ardia_sync_relay::http::router;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::TcpListener;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env().add_directive("info".parse().unwrap()))
        .init();

    let config = match RelayConfig::from_env() {
        Ok(cfg) => cfg,
        Err(err) => {
            tracing::error!("{err}");
            std::process::exit(1);
        }
    };
    let bind_addr = format!("{}:{}", config.host, config.port);
    let state = match build_state(config).await {
        Ok(s) => s,
        Err(err) => {
            tracing::error!("failed to initialize relay: {err}");
            std::process::exit(1);
        }
    };
    let hub = Arc::clone(&state.hub);
    let listener = match TcpListener::bind(&bind_addr).await {
        Ok(l) => l,
        Err(err) => {
            tracing::error!("failed to bind {bind_addr}: {err}");
            std::process::exit(1);
        }
    };
    tracing::info!("ardia-sync-relay listening on {bind_addr}");

    let app = router(state);
    let shutdown = async move {
        let _ = tokio::signal::ctrl_c().await;
        tracing::info!("draining websockets with goaway");
        hub.broadcast_goaway();
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    };

    if let Err(err) = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown)
    .await
    {
        tracing::error!("relay server exited with error: {err}");
        std::process::exit(1);
    }
}
