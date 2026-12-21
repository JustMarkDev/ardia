use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use ardia_crypto::{Backend, KEY_BYTES};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as BASE64_URL;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::coordinator::AppCoordinator;
use crate::fs_modes::UnixMode as _;
use crate::remote_control::{PAIRING_SCHEME, PairedDevice, RemoteError, valid_id, valid_relay_url};

#[derive(Clone)]
pub struct PairingBundle {
    pub relay: String,
    pub host_id: String,
    pub name: String,
    pub client_id: Option<String>,
    pub secret: Zeroizing<[u8; KEY_BYTES]>,
}

impl PairingBundle {
    pub fn to_uri(&self) -> Result<String, RemoteError> {
        if !valid_relay_url(&self.relay) {
            return Err(RemoteError::InvalidPairing(
                "relay must be wss:// or loopback ws://",
            ));
        }
        if !valid_id(&self.host_id) {
            return Err(RemoteError::InvalidPairing("invalid host id"));
        }
        if let Some(cid) = &self.client_id
            && !valid_id(cid)
        {
            return Err(RemoteError::InvalidPairing("invalid client id"));
        }
        let mut url = url::Url::parse(&format!("{PAIRING_SCHEME}://v1"))
            .map_err(|_| RemoteError::InvalidPairing("bad scheme"))?;
        {
            let mut pairs = url.query_pairs_mut();
            pairs
                .append_pair("relay", &self.relay)
                .append_pair("host", &self.host_id)
                .append_pair("name", &self.name)
                .append_pair("key", &BASE64_URL.encode(*self.secret));
            if let Some(cid) = &self.client_id {
                pairs.append_pair("client", cid);
            }
        }
        Ok(url.into())
    }

    pub fn parse_uri(raw: &str) -> Result<Self, RemoteError> {
        let parsed =
            url::Url::parse(raw).map_err(|_| RemoteError::InvalidPairing("malformed URI"))?;
        if parsed.scheme() != PAIRING_SCHEME || parsed.host_str() != Some("v1") {
            return Err(RemoteError::InvalidPairing(
                "unsupported pairing URI version",
            ));
        }
        let mut relay = None;
        let mut host_id = None;
        let mut name = None;
        let mut client_id = None;
        let mut key_b64 = None;
        for (k, v) in parsed.query_pairs() {
            match k.as_ref() {
                "relay" => relay = Some(v.into_owned()),
                "host" => host_id = Some(v.into_owned()),
                "name" => name = Some(v.into_owned()),
                "client" => client_id = Some(v.into_owned()),
                "key" => key_b64 = Some(v.into_owned()),
                _ => {}
            }
        }
        let relay = relay
            .filter(|r| valid_relay_url(r))
            .ok_or(RemoteError::InvalidPairing(
                "relay must be wss:// or loopback ws://",
            ))?;
        let host_id = host_id
            .filter(|h| valid_id(h))
            .ok_or(RemoteError::InvalidPairing("invalid host id"))?;
        let name = name
            .map(|n| n.trim().chars().take(64).collect::<String>())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| host_id.clone());
        let client_id = match client_id {
            Some(cid) if valid_id(&cid) => Some(cid),
            Some(_) => return Err(RemoteError::InvalidPairing("invalid client id")),
            None => None,
        };
        let decoded = key_b64
            .as_deref()
            .and_then(|k| BASE64_URL.decode(k).ok())
            .ok_or(RemoteError::InvalidPairing("missing or invalid key"))?;
        let secret_arr: [u8; KEY_BYTES] = decoded
            .try_into()
            .map_err(|_| RemoteError::InvalidPairing("key must be 32 bytes"))?;
        Ok(Self {
            relay,
            host_id,
            name,
            client_id,
            secret: Zeroizing::new(secret_arr),
        })
    }
}

pub(crate) struct HostStop {
    stopped: std::sync::Mutex<bool>,
    wake: std::sync::Condvar,
    clients_dirty: AtomicBool,
    revoked_sessions: Mutex<Vec<String>>,
}

impl HostStop {
    pub(crate) fn new() -> Self {
        Self {
            stopped: std::sync::Mutex::new(false),
            wake: std::sync::Condvar::new(),
            clients_dirty: AtomicBool::new(false),
            revoked_sessions: Mutex::new(Vec::new()),
        }
    }

    pub(crate) fn signal(&self) {
        if let Ok(mut stopped) = self.stopped.lock() {
            *stopped = true;
            self.wake.notify_all();
        }
    }

    pub(crate) fn mark_clients_dirty(&self) {
        self.clients_dirty.store(true, Ordering::Release);
    }

    pub(crate) fn take_clients_dirty(&self) -> bool {
        self.clients_dirty.swap(false, Ordering::AcqRel)
    }

    pub(crate) fn close_sessions(&self, session_ids: Vec<String>) {
        if !session_ids.is_empty() {
            self.revoked_sessions.lock().extend(session_ids);
        }
    }

    pub(crate) fn take_closed_sessions(&self) -> Vec<String> {
        std::mem::take(&mut *self.revoked_sessions.lock())
    }

    pub(crate) fn is_stopped(&self) -> bool {
        self.stopped.lock().map(|g| *g).unwrap_or(true)
    }

    pub(crate) fn wait(&self, duration: Duration) -> bool {
        let Ok(guard) = self.stopped.lock() else {
            return true;
        };
        if *guard {
            return true;
        }
        self.wake
            .wait_timeout_while(guard, duration, |stopped| !*stopped)
            .map(|(g, _)| *g)
            .unwrap_or(true)
    }
}

const STORE_FILE: &str = "remote-control.json";
const DEFAULT_RELAY: &str = "wss://relay.ardia.dev";
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
pub(super) const READ_POLL: Duration = Duration::from_millis(200);
pub(crate) const MAX_PAIRED_DEVICES: usize = 64;
const MAX_OUTBOUND_MESSAGES: usize = 256;
const MAX_OUTBOUND_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone)]
pub(super) struct OutboundSender {
    tx: mpsc::SyncSender<crate::counted::Counted<String>>,
    bytes: Arc<AtomicUsize>,
}

pub(super) struct OutboundReceiver {
    rx: mpsc::Receiver<crate::counted::Counted<String>>,
    bytes: Arc<AtomicUsize>,
}

pub(super) fn outbound_channel() -> (OutboundSender, OutboundReceiver) {
    let (tx, rx) = mpsc::sync_channel(MAX_OUTBOUND_MESSAGES);
    let bytes = Arc::new(AtomicUsize::new(0));
    (
        OutboundSender {
            tx,
            bytes: Arc::clone(&bytes),
        },
        OutboundReceiver { rx, bytes },
    )
}

impl OutboundSender {
    pub(super) fn try_send(&self, text: String) -> bool {
        let len = text.len();
        let reserved = self
            .bytes
            .try_update(Ordering::AcqRel, Ordering::Acquire, |cur| {
                cur.checked_add(len)
                    .filter(|&next| next <= MAX_OUTBOUND_BYTES)
            })
            .is_ok();
        if !reserved {
            return false;
        }
        if self
            .tx
            .try_send(crate::counted::Counted::new(text))
            .is_err()
        {
            self.bytes.fetch_sub(len, Ordering::AcqRel);
            return false;
        }
        true
    }
}

impl OutboundReceiver {
    pub(super) fn try_recv(&self) -> Option<crate::counted::Counted<String>> {
        self.rx.try_recv().ok()
    }

    pub(super) fn release_bytes(&self, len: usize) {
        self.bytes.fetch_sub(len, Ordering::AcqRel);
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersistedRemote {
    host_id: String,
    name: String,
    relay: String,
    key: String,
    devices: Vec<PairedDevice>,
}

pub(super) enum RelayStream {
    Plain(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
}

impl RelayStream {
    pub(super) fn set_read_timeout(&self, timeout: Option<Duration>) {
        match self {
            RelayStream::Plain(s) => {
                let _ = s.set_read_timeout(timeout);
            }
            RelayStream::Tls(s) => {
                let _ = s.sock.set_read_timeout(timeout);
            }
        }
    }
}

impl Read for RelayStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            RelayStream::Plain(s) => s.read(buf),
            RelayStream::Tls(s) => s.read(buf),
        }
    }
}

impl Write for RelayStream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            RelayStream::Plain(s) => s.write(buf),
            RelayStream::Tls(s) => s.write(buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            RelayStream::Plain(s) => s.flush(),
            RelayStream::Tls(s) => s.flush(),
        }
    }
}

pub(super) fn fill_random(buf: &mut [u8]) -> Result<(), String> {
    <Backend as ardia_crypto::Crypto>::fill_random(buf)
        .map_err(|_| "random source unavailable".to_owned())
}

fn hex_random(bytes: usize) -> Result<String, String> {
    let mut raw = vec![0u8; bytes];
    fill_random(&mut raw)?;
    Ok(raw.iter().map(|b| format!("{b:02x}")).collect())
}

pub(super) fn connect_relay(ws_url: &str) -> Result<tungstenite::WebSocket<RelayStream>, String> {
    let parsed = url::Url::parse(ws_url).map_err(|e| e.to_string())?;
    let host = parsed
        .host_str()
        .ok_or_else(|| "missing relay host".to_owned())?
        .to_owned();
    let port = parsed
        .port_or_known_default()
        .ok_or_else(|| "missing relay port".to_owned())?;
    let tcp = TcpStream::connect((host.as_str(), port)).map_err(|e| e.to_string())?;
    let _ = tcp.set_read_timeout(Some(HANDSHAKE_TIMEOUT));
    let _ = tcp.set_write_timeout(Some(HANDSHAKE_TIMEOUT));
    let stream = if parsed.scheme() == "wss" {
        let mut roots = rustls::RootCertStore::empty();
        for cert in rustls_native_certs::load_native_certs().certs {
            let _ = roots.add(cert);
        }
        let config = Arc::new(
            rustls::ClientConfig::builder_with_provider(Arc::new(
                rustls::crypto::aws_lc_rs::default_provider(),
            ))
            .with_safe_default_protocol_versions()
            .map_err(|e| e.to_string())?
            .with_root_certificates(roots)
            .with_no_client_auth(),
        );
        let server_name =
            rustls::pki_types::ServerName::try_from(host).map_err(|e| e.to_string())?;
        let conn = rustls::ClientConnection::new(config, server_name).map_err(|e| e.to_string())?;
        RelayStream::Tls(Box::new(rustls::StreamOwned::new(conn, tcp)))
    } else {
        RelayStream::Plain(tcp)
    };
    let (mut ws, _) = tungstenite::client(ws_url, stream).map_err(|e| e.to_string())?;
    ws.get_mut().set_read_timeout(Some(READ_POLL));
    Ok(ws)
}

fn load_store(dir: &Path) -> Option<PersistedRemote> {
    let bytes = std::fs::read(dir.join(STORE_FILE)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn save_store(dir: &Path, persisted: &PersistedRemote) -> Result<(), String> {
    let bytes = serde_json::to_vec(persisted).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!(".{STORE_FILE}.{}", std::process::id()));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true).unix_mode(0o600);
    let written = opts
        .open(&tmp)
        .and_then(|mut f| {
            f.write_all(&bytes)?;
            f.sync_all()
        })
        .and_then(|()| std::fs::rename(&tmp, dir.join(STORE_FILE)));
    if let Err(err) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(err.to_string());
    }
    Ok(())
}

pub(crate) fn ensure_loaded(coordinator: &AppCoordinator) {
    let Some(dir) = coordinator.config.data_dir.clone() else {
        return;
    };
    let mut bridge = coordinator.bridge.lock();
    if bridge.remote_control.loaded_from(&dir) {
        return;
    }
    bridge.remote_control.mark_loaded(dir.clone());
    let Some(saved) = load_store(&dir) else {
        return;
    };
    let Ok(raw_key) = BASE64_URL.decode(saved.key.as_bytes()) else {
        return;
    };
    if raw_key.len() != KEY_BYTES || !valid_id(&saved.host_id) || !valid_relay_url(&saved.relay) {
        return;
    }
    let mut key = [0u8; KEY_BYTES];
    key.copy_from_slice(&raw_key);
    bridge.remote_control.configure_host(
        saved.host_id,
        saved.name,
        saved.relay,
        Zeroizing::new(key),
    );
    for device in saved.devices.into_iter().take(MAX_PAIRED_DEVICES) {
        if valid_id(&device.client_id) {
            bridge.remote_control.register_device(device);
        }
    }
}

pub(crate) fn persist_current(coordinator: &AppCoordinator) -> Result<(), String> {
    let Some(dir) = coordinator.config.data_dir.clone() else {
        return Ok(());
    };
    let persisted = {
        let bridge = coordinator.bridge.lock();
        let book = &bridge.remote_control;
        let (Some(host_id), Some(relay), Some(secret)) =
            (book.host_id(), book.relay_url(), book.secret())
        else {
            return Ok(());
        };
        PersistedRemote {
            host_id: host_id.to_owned(),
            name: book.host_name().to_owned(),
            relay: relay.to_owned(),
            key: BASE64_URL.encode(*secret),
            devices: book.devices(),
        }
    };
    save_store(&dir, &persisted)
}

pub(crate) fn pair_device(
    coordinator: &AppCoordinator,
    relay: Option<&str>,
    name: Option<&str>,
    label: Option<&str>,
) -> Result<Value, String> {
    ensure_loaded(coordinator);
    let requested_relay = relay.map(str::trim).filter(|s| !s.is_empty());
    if let Some(url) = requested_relay
        && !valid_relay_url(url)
    {
        return Err("relay must be a wss:// URL or a loopback ws:// URL".to_owned());
    }
    let requested_name = name.map(str::trim).filter(|s| !s.is_empty());
    let device_label = label
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Remote CLI")
        .to_owned();
    let client_id = format!("cli-{}", hex_random(8)?);
    let paired_at = (ardia_state::store::now_ms().max(0) as u64) / 1000;
    let new_host_id = format!("host-{}", hex_random(8)?);
    let mut fresh_host_secret = [0u8; KEY_BYTES];
    fill_random(&mut fresh_host_secret)?;
    let mut fresh_device_secret = [0u8; KEY_BYTES];
    fill_random(&mut fresh_device_secret)?;
    let device_secret = Zeroizing::new(fresh_device_secret);
    let bundle = {
        let mut bridge = coordinator.bridge.lock();
        let book = &mut bridge.remote_control;
        if book.devices().len() >= MAX_PAIRED_DEVICES {
            return Err(format!(
                "maximum of {MAX_PAIRED_DEVICES} paired remote devices reached; revoke an existing device first"
            ));
        }
        let relay_url = requested_relay
            .or_else(|| book.relay_url())
            .unwrap_or(DEFAULT_RELAY)
            .to_owned();
        if !valid_relay_url(&relay_url) {
            return Err("relay must be a wss:// URL or a loopback ws:// URL".to_owned());
        }
        let host_name = requested_name
            .unwrap_or_else(|| book.host_name())
            .to_owned();
        let host_id = book.host_id().map(str::to_owned).unwrap_or(new_host_id);
        let host_secret = match book.secret() {
            Some(existing) => Zeroizing::new(*existing),
            None => Zeroizing::new(fresh_host_secret),
        };
        book.configure_host(
            host_id.clone(),
            host_name.clone(),
            relay_url.clone(),
            host_secret,
        );
        book.register_device(PairedDevice {
            client_id: client_id.clone(),
            label: device_label,
            paired_at,
            key: Some(BASE64_URL.encode(*device_secret)),
        });
        PairingBundle {
            relay: relay_url,
            host_id,
            name: host_name,
            client_id: Some(client_id.clone()),
            secret: device_secret,
        }
    };
    persist_current(coordinator)?;
    coordinator.sync_remote_control_host();
    let pairing_uri = bundle.to_uri().map_err(|e| format!("{e:?}"))?;
    Ok(json!({
        "hostId": bundle.host_id,
        "clientId": client_id,
        "relay": bundle.relay,
        "pairingUri": pairing_uri,
    }))
}
