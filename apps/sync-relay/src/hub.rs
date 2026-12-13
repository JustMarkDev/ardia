use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::mpsc;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerFrame {
    Hello {
        relay_url: String,
        server_time_ms: i64,
        log_epoch: i64,
        key_epoch: i64,
        session_id: String,
    },
    Op {
        scope_tag: String,
        server_seq: i64,
        file_id: String,
        device_id: String,
        client_seq: i64,
        sha256: String,
        size_bytes: i64,
        key_epoch: i64,
        #[serde(skip_serializing_if = "Option::is_none")]
        inline_b64: Option<String>,
    },
    Compacted {
        scope_tag: String,
        floor_seq: i64,
        snapshot_id: String,
    },
    KeyRotated {
        key_epoch: i64,
    },
    Revoked,
    Goaway {
        jitter_ms: u64,
    },
    Pong {
        server_time_ms: i64,
    },
}

struct SessionHandle {
    conn_id: u64,
    device_id: String,
    session_id: String,
    tx: mpsc::UnboundedSender<ServerFrame>,
}

#[derive(Default)]
pub struct Hub {
    next_conn_id: AtomicU64,
    chains: Mutex<HashMap<String, Vec<SessionHandle>>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceCloned;

impl Hub {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(
        &self,
        chain_tag: &str,
        device_id: &str,
        session_id: &str,
        replace_same_session: bool,
    ) -> Result<(u64, mpsc::UnboundedReceiver<ServerFrame>), DeviceCloned> {
        let mut chains = self.chains.lock();
        let list = chains.entry(chain_tag.to_owned()).or_default();
        list.retain(|s| !s.tx.is_closed());
        if let Some(existing) = list.iter().find(|s| s.device_id == device_id) {
            if existing.session_id != session_id && !replace_same_session {
                return Err(DeviceCloned);
            }
            list.retain(|s| s.device_id != device_id);
        }
        let conn_id = self.next_conn_id.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = mpsc::unbounded_channel();
        list.push(SessionHandle {
            conn_id,
            device_id: device_id.to_owned(),
            session_id: session_id.to_owned(),
            tx,
        });
        Ok((conn_id, rx))
    }

    pub fn unregister(&self, chain_tag: &str, device_id: &str, conn_id: u64) {
        let mut chains = self.chains.lock();
        if let Some(list) = chains.get_mut(chain_tag) {
            list.retain(|s| !(s.device_id == device_id && s.conn_id == conn_id));
            if list.is_empty() {
                chains.remove(chain_tag);
            }
        }
    }

    pub fn broadcast_except(
        &self,
        chain_tag: &str,
        exclude_device: Option<&str>,
        frame: ServerFrame,
    ) {
        let mut chains = self.chains.lock();
        if let Some(list) = chains.get_mut(chain_tag) {
            list.retain(|s| {
                if exclude_device.is_some_and(|d| d == s.device_id) {
                    return !s.tx.is_closed();
                }
                s.tx.send(frame.clone()).is_ok()
            });
            if list.is_empty() {
                chains.remove(chain_tag);
            }
        }
    }

    pub fn disconnect_device(&self, chain_tag: &str, device_id: &str) {
        let mut chains = self.chains.lock();
        if let Some(list) = chains.get_mut(chain_tag) {
            list.retain(|s| {
                if s.device_id == device_id {
                    let _ = s.tx.send(ServerFrame::Revoked);
                    false
                } else {
                    !s.tx.is_closed()
                }
            });
            if list.is_empty() {
                chains.remove(chain_tag);
            }
        }
    }

    pub fn broadcast_goaway(&self) {
        let mut chains = self.chains.lock();
        let mut idx = 0u64;
        for list in chains.values_mut() {
            for handle in list.iter() {
                let jitter_ms = 250 + (idx % 12) * 200;
                idx += 1;
                let _ = handle.tx.send(ServerFrame::Goaway { jitter_ms });
            }
            list.clear();
        }
        chains.clear();
    }
}
