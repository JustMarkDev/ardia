mod chain;
mod scope_log;
mod stream;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ardia_state::sync_engine::scope::TransportError;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::{Signer, SigningKey};
use parking_lot::Mutex;
use reqwest::{Method, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use url::Url;
use zeroize::Zeroizing;

use super::keys::KeyStore;

pub use chain::{HelloReply, ScopeHead};
use scope_log::Upload;
pub use scope_log::{PullReply, PullResult, PulledOp};
pub use stream::StreamGuard;

pub const RELAY_MAX_BLOB_BYTES: usize = 8 * 1024 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(12);
const DEVICE_KEY_PREFIX: &str = "relay-ed25519-";

static HTTP: LazyLock<Option<(tokio::runtime::Runtime, reqwest::Client)>> = LazyLock::new(|| {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .ok()?;
    let client = reqwest::Client::builder()
        .redirect_policy(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .build()
        .ok()?;
    Some((runtime, client))
});

#[derive(Debug, thiserror::Error)]
pub enum RelayError {
    #[error("Sync relay is unreachable. Check your connection and try again.")]
    Unavailable,
    #[error("This device was removed from sync.")]
    Unauthorized,
    #[error("This sync chain was not found on the relay.")]
    ChainMissing,
    #[error("Sync relay storage quota was reached.")]
    QuotaExceeded,
    #[error("Sync relay is rate limiting requests.")]
    RateLimited(u64),
    #[error("Sync relay returned an invalid response.")]
    Invalid,
    #[error("Sync sequence reused on relay.")]
    SeqReused {
        highest_seq: u64,
        highest_hash: Option<String>,
    },
    #[error("Sync relay requires snapshot catch-up.")]
    CatchUpRequired {
        floor_seq: u64,
        snapshot_id: Option<String>,
        cutoff_hlc: Option<String>,
    },
    #[error("Sync relay log epoch changed.")]
    EpochChanged { log_epoch: i64 },
    #[error("Sync relay conflict: {0}")]
    Conflict(String),
    #[error("This device’s sync relay key couldn’t be read. Sync resumes once it can be.")]
    Credentials,
    #[error("This pairing code is invalid or has expired. Get a new code on your other device.")]
    PairingExpired,
    #[error("The sync relay no longer has that item.")]
    NotFound,
}

impl From<RelayError> for TransportError {
    fn from(value: RelayError) -> Self {
        match value {
            RelayError::ChainMissing => TransportError::ChainMissing,
            other => TransportError::Unreadable(other.to_string()),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct PushReply {
    pub already_have: bool,
    pub server_seq: i64,
    pub file_id: String,
    pub server_time_ms: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PairOpenReply {
    pub slot_id: String,
    pub code: String,
    pub expires_at_ms: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PairJoinReply {
    pub slot_id: String,
    pub opener_payload: String,
    pub expires_at_ms: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PairPollReply {
    pub status: String,
    pub chain_tag: Option<String>,
    pub confirm_bundle: Option<String>,
    pub joiner_device_name: Option<String>,
    pub joiner_ed25519_pub: Option<String>,
    pub joiner_payload: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StreamEvent {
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

struct CursorState {
    log_epoch: Option<i64>,
    key_epoch: i64,
    scope_cursors: HashMap<String, i64>,
    client_seqs: HashMap<String, i64>,
    unresolved_uploads: HashMap<String, Upload>,
    inline_cache: HashMap<(String, String), Vec<u8>>,
    relay_url: String,
}

pub struct Relay {
    chain_tag: String,
    device_id: String,
    signing_key: SigningKey,
    state: Mutex<CursorState>,
    ws_connected: AtomicBool,
}

impl Relay {
    pub fn load_or_create_device_key(
        key_store: &dyn KeyStore,
        device_id: &str,
    ) -> Result<SigningKey, RelayError> {
        let account = format!("{DEVICE_KEY_PREFIX}{device_id}");
        let saved = key_store
            .load_checked(&account)
            .map_err(|_| RelayError::Credentials)?;
        if let Some(saved) = saved {
            let seed = Zeroizing::new(
                <[u8; 32]>::try_from(&saved[..]).map_err(|_| RelayError::Credentials)?,
            );
            return Ok(SigningKey::from_bytes(&seed));
        }
        let seed = Zeroizing::new(random_seed()?);
        if !key_store.save(&seed[..], &account) {
            return Err(RelayError::Credentials);
        }
        Ok(SigningKey::from_bytes(&seed))
    }

    pub fn device_key_gone(key_store: &dyn KeyStore, device_id: &str) -> bool {
        let account = format!("{DEVICE_KEY_PREFIX}{device_id}");
        key_store.delete(&account);
        matches!(key_store.load_checked(&account), Ok(None))
    }

    pub fn new(
        base_url: String,
        chain_tag: String,
        device_id: String,
        signing_key: SigningKey,
    ) -> Self {
        Relay {
            chain_tag,
            device_id,
            signing_key,
            state: Mutex::new(CursorState {
                log_epoch: None,
                key_epoch: 1,
                scope_cursors: HashMap::new(),
                client_seqs: HashMap::new(),
                unresolved_uploads: HashMap::new(),
                inline_cache: HashMap::new(),
                relay_url: base_url.trim_end_matches('/').to_owned(),
            }),
            ws_connected: AtomicBool::new(false),
        }
    }

    pub fn ws_connected(&self) -> bool {
        self.ws_connected.load(Ordering::Acquire)
    }

    pub fn public_key_b64(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.signing_key.verifying_key().to_bytes())
    }

    pub fn base_url(&self) -> String {
        self.state.lock().relay_url.clone()
    }

    pub fn chain_tag(&self) -> &str {
        &self.chain_tag
    }

    pub fn device_id(&self) -> &str {
        &self.device_id
    }

    pub fn leave(&self) -> Result<(), RelayError> {
        match self.revoke_device(&self.device_id) {
            Ok(_) | Err(RelayError::NotFound | RelayError::Unauthorized) => Ok(()),
            Err(problem) => Err(problem),
        }
    }

    pub fn remove_files(&self, scope_tag: &str, ids: &[String]) -> Result<(), RelayError> {
        if ids.is_empty() {
            return Ok(());
        }
        let path = format!("/v1/chains/{}/scopes/{scope_tag}/ops", self.chain_tag);
        let body =
            serde_json::to_vec(&json!({ "file_ids": ids })).map_err(|_| RelayError::Invalid)?;
        let resp = self.signed_request(Method::DELETE, &path, "", body, &[], None)?;
        if resp.status.is_success() {
            Ok(())
        } else {
            Err(classify_error(resp.status, &resp.body, &resp.retry_after))
        }
    }

    pub fn revoke_device(&self, target_device_id: &str) -> Result<Vec<String>, RelayError> {
        let path = format!("/v1/chains/{}/devices/{target_device_id}", self.chain_tag);
        let resp = self.signed_request(Method::DELETE, &path, "", Vec::new(), &[], None)?;
        if !resp.status.is_success() {
            return Err(classify_error(resp.status, &resp.body, &resp.retry_after));
        }
        let val: Value = serde_json::from_slice(&resp.body).unwrap_or(Value::Null);
        let children = val
            .get("enrolled_children")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        Ok(children)
    }

    pub fn generate_device_key_seed() -> Result<Zeroizing<[u8; 32]>, RelayError> {
        Ok(Zeroizing::new(random_seed()?))
    }

    pub fn device_key_pub_b64(seed: &[u8; 32]) -> String {
        let key = SigningKey::from_bytes(seed);
        URL_SAFE_NO_PAD.encode(key.verifying_key().to_bytes())
    }

    pub fn save_device_key_seed(
        key_store: &dyn KeyStore,
        device_id: &str,
        seed: &[u8; 32],
    ) -> bool {
        let account = format!("{DEVICE_KEY_PREFIX}{device_id}");
        key_store.save(seed, &account)
    }

    pub fn join_pairing_anonymous(
        base_url: &str,
        code: &str,
        device_name: &str,
        ed25519_pub: &str,
        joiner_payload: &str,
    ) -> Result<PairJoinReply, RelayError> {
        let (runtime, client) = HTTP.as_ref().ok_or(RelayError::Unavailable)?;
        let url = format!("{}/v1/pair/join", base_url.trim_end_matches('/'));
        let body = serde_json::to_vec(&json!({
            "code": code,
            "device_name": device_name,
            "ed25519_pub": ed25519_pub,
            "joiner_payload": joiner_payload,
        }))
        .map_err(|_| RelayError::Invalid)?;
        let resp = runtime.block_on(async move {
            let answer = client
                .post(url)
                .timeout(REQUEST_TIMEOUT)
                .header("content-type", "application/json")
                .body(body)
                .send()
                .await
                .map_err(|_| RelayError::Unavailable)?;
            let status = answer.status();
            let retry_after = answer
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u64>().ok());
            let bytes = answer
                .bytes()
                .await
                .map_err(|_| RelayError::Unavailable)?
                .to_vec();
            Ok::<RawResponse, RelayError>(RawResponse {
                status,
                body: bytes,
                retry_after,
            })
        })?;
        if resp.status.is_success() {
            serde_json::from_slice(&resp.body).map_err(|_| RelayError::Invalid)
        } else if matches!(resp.status, StatusCode::NOT_FOUND | StatusCode::GONE) {
            Err(RelayError::PairingExpired)
        } else {
            Err(classify_error(resp.status, &resp.body, &resp.retry_after))
        }
    }

    pub fn poll_pairing_anonymous(
        base_url: &str,
        slot_id: &str,
        consume: bool,
    ) -> Result<PairPollReply, RelayError> {
        let (runtime, client) = HTTP.as_ref().ok_or(RelayError::Unavailable)?;
        let suffix = if consume { "?consume=true" } else { "" };
        let url = format!(
            "{}/v1/pair/{slot_id}/poll{suffix}",
            base_url.trim_end_matches('/')
        );
        let resp = runtime.block_on(async move {
            let answer = client
                .get(url)
                .timeout(REQUEST_TIMEOUT)
                .send()
                .await
                .map_err(|_| RelayError::Unavailable)?;
            let status = answer.status();
            let retry_after = answer
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u64>().ok());
            let bytes = answer
                .bytes()
                .await
                .map_err(|_| RelayError::Unavailable)?
                .to_vec();
            Ok::<RawResponse, RelayError>(RawResponse {
                status,
                body: bytes,
                retry_after,
            })
        })?;
        if resp.status.is_success() {
            serde_json::from_slice(&resp.body).map_err(|_| RelayError::Invalid)
        } else if matches!(resp.status, StatusCode::NOT_FOUND | StatusCode::GONE) {
            Err(RelayError::PairingExpired)
        } else {
            Err(classify_error(resp.status, &resp.body, &resp.retry_after))
        }
    }

    pub fn open_pairing(&self, opener_payload: &str) -> Result<PairOpenReply, RelayError> {
        let body = serde_json::to_vec(&json!({
            "chain_tag": self.chain_tag,
            "opener_payload": opener_payload,
        }))
        .map_err(|_| RelayError::Invalid)?;
        let resp = self.signed_request(Method::POST, "/v1/pair/open", "", body, &[], None)?;
        if resp.status.is_success() {
            serde_json::from_slice(&resp.body).map_err(|_| RelayError::Invalid)
        } else {
            Err(classify_error(resp.status, &resp.body, &resp.retry_after))
        }
    }

    pub fn confirm_pairing(
        &self,
        slot_id: &str,
        new_device_id: &str,
        confirm_bundle: &str,
        wrapped_cdk: Option<&str>,
    ) -> Result<(), RelayError> {
        let path = format!("/v1/pair/{slot_id}/confirm");
        let body = serde_json::to_vec(&json!({
            "chain_tag": self.chain_tag,
            "new_device_id": new_device_id,
            "confirm_bundle": confirm_bundle,
            "wrapped_cdk": wrapped_cdk,
        }))
        .map_err(|_| RelayError::Invalid)?;
        let resp = self.signed_request(Method::POST, &path, "", body, &[], None)?;
        if resp.status.is_success() {
            Ok(())
        } else {
            Err(classify_error(resp.status, &resp.body, &resp.retry_after))
        }
    }

    pub fn spawn_stream(self: &Arc<Self>, on_wake: Arc<dyn Fn() + Send + Sync>) -> StreamGuard {
        let stop = Arc::new(AtomicBool::new(false));
        let notify = Arc::new(tokio::sync::Notify::new());
        stream::spawn(self, on_wake, stop, notify)
    }

    fn sign(
        &self,
        method: &str,
        path: &str,
        ts: i64,
        body: &[u8],
        override_key: Option<&SigningKey>,
    ) -> String {
        let key = override_key.unwrap_or(&self.signing_key);
        let msg = format!("{method}\n{path}\n{ts}\n{}", sha256_hex(body));
        URL_SAFE_NO_PAD.encode(key.sign(msg.as_bytes()).to_bytes())
    }

    fn signed_request(
        &self,
        method: Method,
        path: &str,
        query: &str,
        body: Vec<u8>,
        extra: &[(&str, &str)],
        override_key: Option<&SigningKey>,
    ) -> Result<RawResponse, RelayError> {
        let (runtime, client) = HTTP.as_ref().ok_or(RelayError::Unavailable)?;
        let base = self.base_url();
        let full = if query.is_empty() {
            format!("{base}{path}")
        } else {
            format!("{base}{path}?{query}")
        };
        let url = Url::parse(&full).map_err(|_| RelayError::Invalid)?;
        let ts = now_ms();
        let sig = self.sign(method.as_str(), path, ts, &body, override_key);
        let device_id = self.device_id.clone();
        let extra_owned: Vec<(String, String)> = extra
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();

        runtime.block_on(async move {
            let mut req = client
                .request(method, url)
                .timeout(REQUEST_TIMEOUT)
                .header("x-ardia-device", device_id)
                .header("x-ardia-timestamp", ts.to_string())
                .header("x-ardia-signature", sig);
            for (k, v) in extra_owned {
                req = req.header(k, v);
            }
            if !body.is_empty() {
                req = req.body(body);
            }
            let resp = req.send().await.map_err(|_| RelayError::Unavailable)?;
            let status = resp.status();
            let retry_after = resp
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u64>().ok());
            let mut out = Vec::new();
            let mut answer = resp;
            let cap = if status.is_success() {
                RELAY_MAX_BLOB_BYTES + 256 * 1024
            } else {
                64 * 1024
            };
            while let Some(chunk) = answer.chunk().await.map_err(|_| RelayError::Unavailable)? {
                if out.len() + chunk.len() > cap {
                    return Err(RelayError::Invalid);
                }
                out.extend_from_slice(&chunk);
            }
            Ok(RawResponse {
                status,
                body: out,
                retry_after,
            })
        })
    }
}

struct RawResponse {
    status: StatusCode,
    body: Vec<u8>,
    retry_after: Option<u64>,
}

fn classify_error(status: StatusCode, body: &[u8], retry_after: &Option<u64>) -> RelayError {
    let val: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let code = val.get("error").and_then(Value::as_str).unwrap_or("");
    match (status, code) {
        (StatusCode::UNAUTHORIZED, _) => RelayError::Unauthorized,
        (StatusCode::NOT_FOUND, "chain_not_found") => RelayError::ChainMissing,
        (StatusCode::NOT_FOUND, "not_found") => RelayError::NotFound,
        (StatusCode::PAYLOAD_TOO_LARGE, _) => RelayError::QuotaExceeded,
        (StatusCode::TOO_MANY_REQUESTS, _) => RelayError::RateLimited(retry_after.unwrap_or(5)),
        (StatusCode::CONFLICT, "seq_reused") => RelayError::SeqReused {
            highest_seq: val.get("highest_seq").and_then(Value::as_u64).unwrap_or(0),
            highest_hash: val
                .get("highest_hash")
                .and_then(Value::as_str)
                .map(str::to_owned),
        },
        (StatusCode::CONFLICT, "catch_up_required") => RelayError::CatchUpRequired {
            floor_seq: val.get("floor_seq").and_then(Value::as_u64).unwrap_or(0),
            snapshot_id: val
                .get("snapshot_id")
                .and_then(Value::as_str)
                .map(str::to_owned),
            cutoff_hlc: val
                .get("cutoff_hlc")
                .and_then(Value::as_str)
                .map(str::to_owned),
        },
        (StatusCode::CONFLICT, "epoch_changed") => RelayError::EpochChanged {
            log_epoch: val.get("log_epoch").and_then(Value::as_i64).unwrap_or(1),
        },
        (StatusCode::CONFLICT, _) => RelayError::Conflict(code.to_owned()),
        _ => RelayError::Unavailable,
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn random_seed() -> Result<[u8; 32], RelayError> {
    use ardia_crypto::Crypto as _;
    let mut bytes = [0u8; 32];
    ardia_crypto::Backend::fill_random(&mut bytes).map_err(|_| RelayError::Unavailable)?;
    Ok(bytes)
}

#[cfg(test)]
pub(super) mod stub {
    use std::collections::HashMap;
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpListener, TcpStream};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use parking_lot::Mutex;
    use serde_json::{Value, json};

    #[derive(Clone)]
    pub struct Seen {
        pub method: String,
        pub path: String,
        pub query: String,
        pub headers: HashMap<String, String>,
        pub body: Vec<u8>,
    }

    impl Seen {
        pub fn is(&self, method: &str, ending: &str) -> bool {
            self.method == method && self.path.ends_with(ending)
        }
    }

    pub enum Reply {
        Json(u16, Value),
        Hang,
    }

    type Script = Box<dyn Fn(&Seen) -> Option<Reply> + Send + Sync>;

    struct StoredOp {
        client_seq: i64,
        file_id: String,
        bytes: Vec<u8>,
    }

    #[derive(Default)]
    struct Shared {
        seen: Mutex<Vec<Seen>>,
        script: Mutex<Option<Script>>,
        scopes: Mutex<HashMap<String, Vec<StoredOp>>>,
        offline: AtomicBool,
        closed: AtomicBool,
    }

    pub struct StubRelay {
        pub url: String,
        address: SocketAddr,
        shared: Arc<Shared>,
    }

    impl StubRelay {
        pub fn start() -> StubRelay {
            let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port");
            let address = listener.local_addr().expect("the bound address");
            let shared = Arc::new(Shared::default());
            let serving = Arc::clone(&shared);
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    if serving.closed.load(Ordering::Acquire) {
                        return;
                    }
                    if let Ok(stream) = stream {
                        serve(&serving, stream);
                    }
                }
            });
            StubRelay {
                url: format!("http://{address}"),
                address,
                shared,
            }
        }

        pub fn scripted(script: impl Fn(&Seen) -> Option<Reply> + Send + Sync + 'static) -> Self {
            let relay = StubRelay::start();
            *relay.shared.script.lock() = Some(Box::new(script));
            relay
        }

        #[cfg(unix)]
        pub fn go_offline(&self) {
            self.shared.offline.store(true, Ordering::Release);
        }

        pub fn seen(&self, method: &str, ending: &str) -> Vec<Seen> {
            self.shared
                .seen
                .lock()
                .iter()
                .filter(|seen| seen.is(method, ending))
                .cloned()
                .collect()
        }
    }

    impl Drop for StubRelay {
        fn drop(&mut self) {
            self.shared.closed.store(true, Ordering::Release);
            let _ = TcpStream::connect(self.address);
        }
    }

    fn read_request(stream: &mut TcpStream) -> Option<Seen> {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let mut raw = Vec::new();
        let mut chunk = [0u8; 16 * 1024];
        let head_end = loop {
            if let Some(at) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                break at;
            }
            let read = stream.read(&mut chunk).ok()?;
            if read == 0 {
                return None;
            }
            raw.extend_from_slice(&chunk[..read]);
        };
        let head = String::from_utf8_lossy(&raw[..head_end]).into_owned();
        let mut lines = head.split("\r\n");
        let mut first = lines.next()?.split(' ');
        let method = first.next()?.to_owned();
        let target = first.next()?.to_owned();
        let (path, query) = target.split_once('?').unwrap_or((target.as_str(), ""));
        let headers: HashMap<String, String> = lines
            .filter_map(|line| line.split_once(':'))
            .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_owned()))
            .collect();
        let length = headers
            .get("content-length")
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(0);
        let mut body = raw[head_end + 4..].to_vec();
        while body.len() < length {
            let read = stream.read(&mut chunk).ok()?;
            if read == 0 {
                return None;
            }
            body.extend_from_slice(&chunk[..read]);
        }
        Some(Seen {
            method,
            path: path.to_owned(),
            query: query.to_owned(),
            headers,
            body,
        })
    }

    fn serve(shared: &Shared, mut stream: TcpStream) {
        let Some(seen) = read_request(&mut stream) else {
            return;
        };
        shared.seen.lock().push(seen.clone());
        let scripted = shared
            .script
            .lock()
            .as_ref()
            .and_then(|script| script(&seen));
        let reply = match scripted {
            Some(reply) => reply,
            None if shared.offline.load(Ordering::Acquire) => Reply::Hang,
            None => answer(shared, &seen),
        };
        let Reply::Json(status, value) = reply else {
            return;
        };
        let body = value.to_string();
        let _ = write!(
            stream,
            "HTTP/1.1 {status} Stub\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.flush();
    }

    fn answer(shared: &Shared, seen: &Seen) -> Reply {
        let parts: Vec<&str> = seen.path.split('/').skip(4).collect();
        let mut scopes = shared.scopes.lock();
        match (seen.method.as_str(), parts.as_slice()) {
            ("POST", ["bootstrap"]) => Reply::Json(201, json!({ "ok": true })),
            ("POST", ["recover"]) => Reply::Json(200, json!({ "ok": true })),
            ("GET", ["hello"]) => {
                let heads: serde_json::Map<String, Value> = scopes
                    .iter()
                    .map(|(tag, ops)| {
                        let highest = ops.iter().map(|op| op.client_seq).max().unwrap_or(0);
                        let head = json!({
                            "head_seq": ops.len(),
                            "floor_seq": 0,
                            "snapshot_seq": 0,
                            "device_highest_seq": highest,
                        });
                        (tag.clone(), head)
                    })
                    .collect();
                Reply::Json(
                    200,
                    json!({
                        "relay_url": "",
                        "server_time_ms": 0,
                        "log_epoch": 1,
                        "key_epoch": 1,
                        "quota_bytes": 1 << 30,
                        "used_bytes": 0,
                        "retention_days": 365,
                        "scopes": heads,
                    }),
                )
            }
            ("POST", ["scopes", scope, "ops"]) => {
                let ops = scopes.entry((*scope).to_owned()).or_default();
                let client_seq = seen.headers["x-ardia-client-seq"].parse().unwrap_or(0);
                let known = ops.iter().position(|op| op.client_seq == client_seq);
                let server_seq = known.unwrap_or(ops.len()) + 1;
                if known.is_none() {
                    ops.push(StoredOp {
                        client_seq,
                        file_id: seen.headers["x-ardia-file-id"].clone(),
                        bytes: seen.body.clone(),
                    });
                }
                Reply::Json(
                    if known.is_some() { 200 } else { 201 },
                    json!({
                        "already_have": known.is_some(),
                        "server_seq": server_seq,
                        "file_id": ops[server_seq - 1].file_id,
                        "server_time_ms": 0,
                    }),
                )
            }
            ("GET", ["scopes", scope, "ops"]) => {
                let since: usize = seen
                    .query
                    .split('&')
                    .find_map(|pair| pair.strip_prefix("since="))
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(0);
                let ops = scopes.get(*scope).map(Vec::as_slice).unwrap_or_default();
                let listed: Vec<Value> = ops
                    .iter()
                    .enumerate()
                    .skip(since)
                    .map(|(at, op)| {
                        json!({
                            "server_seq": at + 1,
                            "file_id": op.file_id,
                            "device_id": seen.headers["x-ardia-device"],
                            "client_seq": op.client_seq,
                            "sha256": "",
                            "size_bytes": op.bytes.len(),
                            "key_epoch": 1,
                            "created_at_ms": 0,
                            "inline_b64": STANDARD.encode(&op.bytes),
                        })
                    })
                    .collect();
                Reply::Json(
                    200,
                    json!({
                        "log_epoch": 1,
                        "head_seq": ops.len(),
                        "floor_seq": 0,
                        "snapshot_seq": 0,
                        "server_time_ms": 0,
                        "has_more": false,
                        "ops": listed,
                    }),
                )
            }
            ("DELETE", ["scopes", _, "ops"]) => Reply::Json(200, json!({ "ok": true })),
            ("DELETE", ["devices", _]) => {
                Reply::Json(200, json!({ "ok": true, "enrolled_children": [] }))
            }
            _ => Reply::Json(404, json!({ "error": "not_found" })),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::stream::{WsOutcome, run_ws_session, wait_or_stop};
    use super::stub::{Reply, StubRelay};
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::time::Instant;
    use tungstenite::Message;

    const SCOPE: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbb";

    fn client(url: &str) -> Relay {
        Relay::new(
            url.to_owned(),
            "aaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned(),
            "dev-test".to_owned(),
            SigningKey::from_bytes(&[7u8; 32]),
        )
    }

    fn sealing(count: &AtomicUsize) -> impl Fn(&str) -> Result<Vec<u8>, RelayError> + '_ {
        move |id| {
            let nth = count.fetch_add(1, Ordering::AcqRel);
            Ok(format!("{id}:{nth}").into_bytes())
        }
    }

    #[test]
    fn relay_ws_connected_starts_false_and_wait_or_stop_exits_promptly() {
        let relay = client("https://sync.ardia.dev");
        assert!(!relay.ws_connected());
        let (runtime, _) = HTTP.as_ref().expect("relay runtime");
        let notify = Arc::new(tokio::sync::Notify::new());
        let stop = Arc::new(AtomicBool::new(true));
        let started = Instant::now();
        runtime.block_on(wait_or_stop(&notify, &stop, Duration::from_secs(10)));
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn an_unanswered_push_is_retried_under_the_same_identity() {
        let dropped = AtomicBool::new(false);
        let stub = StubRelay::scripted(move |seen| {
            (seen.is("POST", "/ops") && !dropped.swap(true, Ordering::AcqRel))
                .then_some(Reply::Hang)
        });
        let relay = client(&stub.url);
        let seals = AtomicUsize::new(0);
        assert!(matches!(
            relay.upload(SCOPE, b"first", sealing(&seals)),
            Err(RelayError::Unavailable)
        ));
        let first = relay.upload(SCOPE, b"first", sealing(&seals)).unwrap();
        let second = relay.upload(SCOPE, b"second", sealing(&seals)).unwrap();
        let pushes = stub.seen("POST", "/ops");
        let identity = |at: usize| {
            (
                pushes[at].headers["x-ardia-client-seq"].clone(),
                pushes[at].headers["x-ardia-file-id"].clone(),
                pushes[at].body.clone(),
            )
        };
        assert_eq!(pushes.len(), 3);
        assert_eq!(identity(0), identity(1));
        assert_eq!(identity(0).0, "1");
        assert_eq!(identity(0).1, first);
        assert_eq!(identity(2).0, "2");
        assert_eq!(identity(2).1, second);
        assert_ne!(first, second);
        assert_eq!(seals.load(Ordering::Acquire), 2);
    }

    #[test]
    fn only_a_finished_pull_becomes_the_cursor_a_push_sends() {
        let pulls = AtomicUsize::new(0);
        let page = |has_more: bool| {
            Reply::Json(
                200,
                json!({
                    "log_epoch": 1, "head_seq": 500, "floor_seq": 0, "snapshot_seq": 0,
                    "server_time_ms": 0, "has_more": has_more,
                    "ops": [{
                        "server_seq": 1, "file_id": "cccccccccccccccccccccccccc", "device_id": "other",
                        "client_seq": 1, "sha256": "", "size_bytes": 1, "key_epoch": 1,
                        "created_at_ms": 0, "inline_b64": "eA==",
                    }],
                }),
            )
        };
        let stub = StubRelay::scripted(move |seen| {
            if !seen.is("GET", "/ops") {
                return None;
            }
            Some(match pulls.fetch_add(1, Ordering::AcqRel) {
                0 => page(true),
                1 => Reply::Hang,
                _ => page(false),
            })
        });
        let relay = client(&stub.url);
        let seals = AtomicUsize::new(0);
        let known = std::collections::HashSet::new();
        assert!(relay.pull_scope(SCOPE, &known).is_err());
        relay.upload(SCOPE, b"one", sealing(&seals)).unwrap();
        relay.upload(SCOPE, b"two", sealing(&seals)).unwrap();
        let pulled = relay.pull_scope(SCOPE, &known).unwrap();
        assert_eq!(pulled.present, ["cccccccccccccccccccccccccc"]);
        relay.upload(SCOPE, b"three", sealing(&seals)).unwrap();
        let cursors: Vec<Option<String>> = stub
            .seen("POST", "/ops")
            .iter()
            .map(|push| push.headers.get("x-ardia-cursor-seq").cloned())
            .collect();
        assert_eq!(cursors, [None, None, Some("500".to_owned())]);
    }

    #[test]
    fn a_snapshot_that_cannot_be_downloaded_fails_the_pull() {
        let stub = StubRelay::scripted(|seen| {
            seen.is("GET", "/ops").then(|| {
                Reply::Json(
                    200,
                    json!({
                        "log_epoch": 1, "head_seq": 3, "floor_seq": 3, "snapshot_seq": 3,
                        "snapshot_id": "dddddddddddddddddddddddddd",
                        "server_time_ms": 0, "has_more": false, "ops": [],
                    }),
                )
            })
        });
        let relay = client(&stub.url);
        let unknown = std::collections::HashSet::new();
        assert!(matches!(
            relay.pull_scope(SCOPE, &unknown),
            Err(RelayError::NotFound)
        ));
        let known = std::collections::HashSet::from(["dddddddddddddddddddddddddd".to_owned()]);
        let pulled = relay.pull_scope(SCOPE, &known).unwrap();
        assert_eq!(pulled.present, ["dddddddddddddddddddddddddd"]);
        assert!(pulled.fetched.is_empty());
    }

    #[test]
    fn an_advertised_relay_address_replaces_the_base_only_when_it_is_valid() {
        let advertised = Arc::new(Mutex::new(String::new()));
        let told = Arc::clone(&advertised);
        let stub = StubRelay::scripted(move |seen| {
            seen.is("GET", "/hello").then(|| {
                Reply::Json(
                    200,
                    json!({
                        "relay_url": *told.lock(), "server_time_ms": 0, "log_epoch": 1,
                        "key_epoch": 1, "quota_bytes": 1, "used_bytes": 0, "retention_days": 1,
                    }),
                )
            })
        });
        let relay = client(&stub.url);
        for refused in ["https://?x", "http://localhost:80@relay.example"] {
            *advertised.lock() = refused.to_owned();
            relay.hello().unwrap();
            assert_eq!(relay.base_url(), stub.url, "{refused}");
        }
        *advertised.lock() = "https://moved.example/".to_owned();
        relay.hello().unwrap();
        assert_eq!(relay.base_url(), "https://moved.example");
    }

    #[test]
    fn a_new_stream_connection_wakes_the_engine_once() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let serving = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            let hello = json!({
                "type": "hello", "relay_url": "", "server_time_ms": 0, "log_epoch": 1,
                "key_epoch": 1, "session_id": "s",
            });
            socket
                .send(Message::Text(hello.to_string().into()))
                .unwrap();
            let pong = json!({ "type": "pong", "server_time_ms": 0 });
            socket.send(Message::Text(pong.to_string().into())).unwrap();
            let _ = socket.close(None);
            while socket.read().is_ok() {}
        });
        let relay = client(&format!("http://{address}"));
        let woken = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&woken);
        let on_wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            counted.fetch_add(1, Ordering::AcqRel);
        });
        let stop = AtomicBool::new(false);
        assert!(matches!(
            run_ws_session(&relay, &stop, &on_wake, "session"),
            WsOutcome::ClosedAfterConnect
        ));
        serving.join().unwrap();
        assert_eq!(woken.load(Ordering::Acquire), 1);
    }
}
