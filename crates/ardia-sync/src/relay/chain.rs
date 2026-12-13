use std::collections::BTreeMap;
use std::time::Duration;

use ardia_state::sync_engine::sync_core::SyncKeys;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::SigningKey;
use reqwest::Method;
use serde::Deserialize;
use serde_json::json;

use super::{HTTP, Relay, RelayError, classify_error};

#[derive(Debug, Clone, Deserialize)]
pub struct ScopeHead {
    pub head_seq: i64,
    pub floor_seq: i64,
    pub snapshot_id: Option<String>,
    pub snapshot_seq: i64,
    pub cutoff_hlc: Option<String>,
    pub device_highest_seq: i64,
    pub device_highest_hash: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HelloReply {
    pub relay_url: String,
    pub server_time_ms: i64,
    pub log_epoch: i64,
    pub key_epoch: i64,
    pub quota_bytes: i64,
    pub used_bytes: i64,
    pub retention_days: u64,
    pub wrapped_cdk: Option<String>,
    #[serde(default)]
    pub scopes: BTreeMap<String, ScopeHead>,
}

impl Relay {
    pub fn bootstrap(&self, recovery_entropy: &[u8]) -> Result<(), RelayError> {
        let recovery_seed = SyncKeys::derive_recovery_seed(recovery_entropy);
        let recovery_key = SigningKey::from_bytes(&recovery_seed);
        let recovery_pub = URL_SAFE_NO_PAD.encode(recovery_key.verifying_key().to_bytes());
        let body = serde_json::to_vec(&json!({
            "device_id": self.device_id,
            "ed25519_pub": self.public_key_b64(),
            "recovery_pub": recovery_pub,
        }))
        .map_err(|_| RelayError::Invalid)?;
        let path = format!("/v1/chains/{}/bootstrap", self.chain_tag);
        let resp = self.signed_request(Method::POST, &path, "", body, &[], None)?;
        if resp.status.is_success() {
            Ok(())
        } else {
            Err(classify_error(resp.status, &resp.body, &resp.retry_after))
        }
    }

    pub fn recover_with_entropy(&self, recovery_entropy: &[u8]) -> Result<(), RelayError> {
        let recovery_seed = SyncKeys::derive_recovery_seed(recovery_entropy);
        let recovery_key = SigningKey::from_bytes(&recovery_seed);
        let body = serde_json::to_vec(&json!({
            "device_id": self.device_id,
            "ed25519_pub": self.public_key_b64(),
        }))
        .map_err(|_| RelayError::Invalid)?;
        let path = format!("/v1/chains/{}/recover", self.chain_tag);
        let resp = self.signed_request(Method::POST, &path, "", body, &[], Some(&recovery_key))?;
        if resp.status.is_success() {
            Ok(())
        } else {
            Err(classify_error(resp.status, &resp.body, &resp.retry_after))
        }
    }

    pub fn probe_health(base_url: &str) -> bool {
        let Some((runtime, client)) = HTTP.as_ref() else {
            return false;
        };
        let url = format!("{}/healthz", base_url.trim_end_matches('/'));
        runtime.block_on(async {
            client
                .get(url)
                .timeout(Duration::from_secs(4))
                .send()
                .await
                .is_ok_and(|r| r.status().is_success())
        })
    }

    pub fn hello(&self) -> Result<HelloReply, RelayError> {
        let path = format!("/v1/chains/{}/hello", self.chain_tag);
        let resp = self.signed_request(Method::GET, &path, "", Vec::new(), &[], None)?;
        if !resp.status.is_success() {
            return Err(classify_error(resp.status, &resp.body, &resp.retry_after));
        }
        let reply: HelloReply =
            serde_json::from_slice(&resp.body).map_err(|_| RelayError::Invalid)?;
        let mut st = self.state.lock();
        if let Some(prev) = st.log_epoch
            && prev != reply.log_epoch
        {
            st.scope_cursors.clear();
        }
        st.log_epoch = Some(reply.log_epoch);
        st.key_epoch = reply.key_epoch;
        if !reply.relay_url.is_empty()
            && ardia_state::sync_api::relay_url(&format!("ardia-relay:{}", reply.relay_url))
                .is_some()
        {
            st.relay_url = reply.relay_url.trim_end_matches('/').to_owned();
        }
        for (scope_tag, head) in &reply.scopes {
            let entry = st.client_seqs.entry(scope_tag.clone()).or_insert(0);
            if head.device_highest_seq > *entry {
                *entry = head.device_highest_seq;
            }
        }
        Ok(reply)
    }
}
