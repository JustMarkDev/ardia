pub mod auth;
pub mod blobs;
pub mod config;
pub mod http;
pub mod hub;
pub mod rate;
pub mod store;

use crate::blobs::BlobStore;
use crate::config::RelayConfig;
use crate::http::{AppState, router};
use crate::hub::{Hub, ServerFrame};
use crate::store::RelayStore;
use futures::StreamExt;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio_postgres::AsyncMessage;

pub async fn build_state(config: RelayConfig) -> Result<AppState, Box<dyn std::error::Error>> {
    let blobs = match &config.objects_url {
        Some(url) => BlobStore::seaweed(url.clone())?,
        None => BlobStore::memory(),
    };
    let hub = Arc::new(Hub::new());
    let store = match &config.database_url {
        Some(url) => {
            spawn_pg_notify_listener(url.clone(), Arc::clone(&hub));
            RelayStore::postgres(url, blobs, config.clone()).await?
        }
        None => RelayStore::memory(blobs, config.clone()),
    };
    Ok(AppState::new(config, store, hub))
}

fn spawn_pg_notify_listener(database_url: String, hub: Arc<Hub>) {
    tokio::spawn(async move {
        loop {
            match tokio_postgres::connect(&database_url, tokio_postgres::NoTls).await {
                Ok((client, mut conn)) => {
                    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
                    tokio::spawn(async move {
                        let mut stream = futures::stream::poll_fn(move |cx| conn.poll_message(cx));
                        while let Some(item) = stream.next().await {
                            match item {
                                Ok(AsyncMessage::Notification(n)) => {
                                    let _ = tx.send(n.payload().to_owned());
                                }
                                Ok(_) => {}
                                Err(_) => break,
                            }
                        }
                    });
                    if client.batch_execute("LISTEN ardia_sync_op").await.is_ok() {
                        while let Some(payload) = rx.recv().await {
                            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&payload)
                                && let (
                                    Some(chain_tag),
                                    Some(scope_tag),
                                    Some(server_seq),
                                    Some(file_id),
                                    Some(device_id),
                                ) = (
                                    val.get("c").and_then(|v| v.as_str()),
                                    val.get("s").and_then(|v| v.as_str()),
                                    val.get("q").and_then(|v| v.as_i64()),
                                    val.get("f").and_then(|v| v.as_str()),
                                    val.get("d").and_then(|v| v.as_str()),
                                )
                            {
                                hub.broadcast_except(
                                    chain_tag,
                                    Some(device_id),
                                    ServerFrame::Op {
                                        scope_tag: scope_tag.to_owned(),
                                        server_seq,
                                        file_id: file_id.to_owned(),
                                        device_id: device_id.to_owned(),
                                        client_seq: val
                                            .get("cs")
                                            .and_then(|v| v.as_i64())
                                            .unwrap_or(0),
                                        sha256: val
                                            .get("h")
                                            .and_then(|v| v.as_str())
                                            .unwrap_or_default()
                                            .to_owned(),
                                        size_bytes: val
                                            .get("sz")
                                            .and_then(|v| v.as_i64())
                                            .unwrap_or(0),
                                        key_epoch: val
                                            .get("ke")
                                            .and_then(|v| v.as_i64())
                                            .unwrap_or(1),
                                        inline_b64: None,
                                    },
                                );
                            }
                        }
                    }
                }
                Err(err) => {
                    tracing::warn!("postgres notify listener reconnect: {err}");
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
    });
}

pub async fn bind_and_serve(
    state: AppState,
) -> Result<(SocketAddr, tokio::task::JoinHandle<()>), std::io::Error> {
    let bind_addr = format!("{}:{}", state.config.host, state.config.port);
    let listener = TcpListener::bind(&bind_addr).await?;
    let addr = listener.local_addr()?;
    let app = router(state);
    let handle = tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    });
    Ok((addr, handle))
}
