use std::collections::HashMap;

use ardia_crypto::{Backend, Crypto, KEY_BYTES, NONCE_BYTES};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD as BASE64_STD, URL_SAFE_NO_PAD as BASE64_URL};
use serde_json::{Value, json};
use url::Url;
use zeroize::Zeroizing;

use crate::control_protocol::{LINE_BYTE_LIMIT, fitted_reply, mutates, parse_request};
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;

pub const PROTOCOL_VERSION: &str = "ardia-remote-v1";
pub const PAIRING_SCHEME: &str = "ardia-remote";
pub const NONCE_PART_BYTES: usize = 16;
pub const MAX_FRAME_BYTES: usize = LINE_BYTE_LIMIT;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    ClientToHost,
    HostToClient,
}

impl Direction {
    pub const fn byte(self) -> u8 {
        match self {
            Direction::ClientToHost => 1,
            Direction::HostToClient => 2,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Direction::ClientToHost => "c2h",
            Direction::HostToClient => "h2c",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoteError {
    Disabled,
    InvalidPairing(&'static str),
    UnknownSession,
    ReplayOrOrder,
    FrameTooLarge,
    Crypto,
    Revoked,
}

impl RemoteError {
    pub fn code(&self) -> &'static str {
        match self {
            RemoteError::Disabled => "refused",
            RemoteError::InvalidPairing(_) => "bad_request",
            RemoteError::UnknownSession => "unknown_session",
            RemoteError::ReplayOrOrder => "replay",
            RemoteError::FrameTooLarge => "frame_too_large",
            RemoteError::Crypto => "auth_failed",
            RemoteError::Revoked => "revoked",
        }
    }
}

pub fn valid_id(raw: &str) -> bool {
    (4..=64).contains(&raw.len())
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

pub fn valid_relay_url(raw: &str) -> bool {
    let Ok(parsed) = Url::parse(raw) else {
        return false;
    };
    match parsed.scheme() {
        "wss" => parsed.host_str().is_some(),
        "ws" => matches!(parsed.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")),
        _ => false,
    }
}

pub use crate::remote_control_host::PairingBundle;

pub(crate) fn host_auth_token(secret: &[u8; KEY_BYTES], host_id: &str) -> String {
    let mac = Backend::hmac_sha256(
        secret,
        &[
            PROTOCOL_VERSION.as_bytes(),
            b"|host-auth|",
            host_id.as_bytes(),
        ],
    );
    BASE64_URL.encode(mac)
}

pub fn client_auth_token(secret: &[u8; KEY_BYTES], host_id: &str) -> String {
    let mac = Backend::hmac_sha256(
        secret,
        &[
            PROTOCOL_VERSION.as_bytes(),
            b"|client-auth|",
            host_id.as_bytes(),
        ],
    );
    BASE64_URL.encode(mac)
}

pub(crate) fn client_auth_hash(secret: &[u8; KEY_BYTES], host_id: &str) -> String {
    let token = client_auth_token(secret, host_id);
    let digest = Backend::sha256(token.as_bytes());
    let mut hex = String::with_capacity(64);
    for byte in digest {
        hex.push_str(&format!("{byte:02x}"));
    }
    hex
}

pub struct SessionKeys {
    pub c2h: Zeroizing<[u8; KEY_BYTES]>,
    pub h2c: Zeroizing<[u8; KEY_BYTES]>,
}

impl SessionKeys {
    pub fn derive(
        secret: &[u8; KEY_BYTES],
        host_id: &str,
        client_id: &str,
        session_id: &str,
        client_nonce: &[u8; NONCE_PART_BYTES],
        host_nonce: &[u8; NONCE_PART_BYTES],
    ) -> Result<Self, RemoteError> {
        let mut salt = [0u8; NONCE_PART_BYTES * 2];
        salt[..NONCE_PART_BYTES].copy_from_slice(client_nonce);
        salt[NONCE_PART_BYTES..].copy_from_slice(host_nonce);
        let info = format!("{PROTOCOL_VERSION}|{host_id}|{client_id}|{session_id}");
        let mut okm = Zeroizing::new([0u8; KEY_BYTES * 2]);
        Backend::hkdf_sha256(secret, &salt, info.as_bytes(), &mut *okm)
            .map_err(|_| RemoteError::Crypto)?;
        let mut c2h = Zeroizing::new([0u8; KEY_BYTES]);
        let mut h2c = Zeroizing::new([0u8; KEY_BYTES]);
        c2h.copy_from_slice(&okm[..KEY_BYTES]);
        h2c.copy_from_slice(&okm[KEY_BYTES..]);
        Ok(Self { c2h, h2c })
    }
}

fn frame_nonce(dir: Direction, seq: u64) -> [u8; NONCE_BYTES] {
    let mut nonce = [0u8; NONCE_BYTES];
    nonce[0] = dir.byte();
    nonce[4..12].copy_from_slice(&seq.to_be_bytes());
    nonce
}

fn frame_aad(
    host_id: &str,
    client_id: &str,
    session_id: &str,
    dir: Direction,
    seq: u64,
) -> Vec<u8> {
    format!(
        "{PROTOCOL_VERSION}|{host_id}|{client_id}|{session_id}|{}|{seq}",
        dir.label()
    )
    .into_bytes()
}

pub struct RemoteSession {
    pub host_id: String,
    pub client_id: String,
    pub session_id: String,
    pub connection_id: u64,
    keys: SessionKeys,
    next_send_seq: u64,
    last_recv_seq: u64,
}

impl RemoteSession {
    pub fn new(
        host_id: String,
        client_id: String,
        session_id: String,
        connection_id: u64,
        keys: SessionKeys,
    ) -> Self {
        Self {
            host_id,
            client_id,
            session_id,
            connection_id,
            keys,
            next_send_seq: 1,
            last_recv_seq: 0,
        }
    }

    fn key_for(&self, dir: Direction) -> &[u8; KEY_BYTES] {
        match dir {
            Direction::ClientToHost => &self.keys.c2h,
            Direction::HostToClient => &self.keys.h2c,
        }
    }

    pub fn seal(&mut self, dir: Direction, plain: &[u8]) -> Result<(u64, String), RemoteError> {
        if plain.len() > MAX_FRAME_BYTES {
            return Err(RemoteError::FrameTooLarge);
        }
        let seq = self.next_send_seq;
        let next = seq.checked_add(1).ok_or(RemoteError::ReplayOrOrder)?;
        let nonce = frame_nonce(dir, seq);
        let aad = frame_aad(&self.host_id, &self.client_id, &self.session_id, dir, seq);
        let sealed = Backend::aes256gcm_seal(self.key_for(dir), &nonce, &aad, plain)
            .map_err(|_| RemoteError::Crypto)?;
        self.next_send_seq = next;
        Ok((seq, BASE64_STD.encode(sealed)))
    }

    pub fn open(
        &mut self,
        dir: Direction,
        seq: u64,
        ct_b64: &str,
    ) -> Result<Zeroizing<Vec<u8>>, RemoteError> {
        if seq == 0 || seq <= self.last_recv_seq {
            return Err(RemoteError::ReplayOrOrder);
        }
        let sealed = BASE64_STD.decode(ct_b64).map_err(|_| RemoteError::Crypto)?;
        if sealed.len() > MAX_FRAME_BYTES + ardia_crypto::TAG_BYTES {
            return Err(RemoteError::FrameTooLarge);
        }
        let nonce = frame_nonce(dir, seq);
        let aad = frame_aad(&self.host_id, &self.client_id, &self.session_id, dir, seq);
        let plain = Backend::aes256gcm_open(self.key_for(dir), &nonce, &aad, &sealed)
            .map_err(|_| RemoteError::Crypto)?;
        self.last_recv_seq = seq;
        Ok(plain)
    }
}

const REMOTE_CONNECTION_BASE: u64 = 1u64 << 62;

pub fn is_remote_connection(connection: u64) -> bool {
    connection >= REMOTE_CONNECTION_BASE
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairedDevice {
    pub client_id: String,
    pub label: String,
    pub paired_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

#[derive(Default)]
pub struct RemoteControlBook {
    host_id: Option<String>,
    host_name: String,
    relay: Option<String>,
    secret: Option<Zeroizing<[u8; KEY_BYTES]>>,
    loaded_dir: Option<std::path::PathBuf>,
    paired: HashMap<String, PairedDevice>,
    sessions: HashMap<String, RemoteSession>,
    next_connection: u64,
    host_stop: Option<std::sync::Arc<crate::remote_control_host::HostStop>>,
    host_target: Option<(String, String)>,
}

impl RemoteControlBook {
    pub fn host_id(&self) -> Option<&str> {
        self.host_id.as_deref()
    }

    pub fn set_host_id(&mut self, host_id: String) {
        self.host_id = Some(host_id);
    }

    pub(crate) fn relay_url(&self) -> Option<&str> {
        self.relay.as_deref()
    }

    pub(crate) fn host_name(&self) -> &str {
        if self.host_name.is_empty() {
            "Ardia Desktop"
        } else {
            &self.host_name
        }
    }

    pub(crate) fn secret(&self) -> Option<&[u8; KEY_BYTES]> {
        self.secret.as_deref()
    }

    pub(crate) fn configure_host(
        &mut self,
        host_id: String,
        host_name: String,
        relay: String,
        secret: Zeroizing<[u8; KEY_BYTES]>,
    ) {
        self.host_id = Some(host_id);
        self.host_name = host_name;
        self.relay = Some(relay);
        self.secret = Some(secret);
    }

    pub(crate) fn loaded_from(&self, dir: &std::path::Path) -> bool {
        self.loaded_dir.as_deref() == Some(dir)
    }

    pub(crate) fn mark_loaded(&mut self, dir: std::path::PathBuf) {
        self.loaded_dir = Some(dir);
    }

    pub(crate) fn host_runner_target(&self) -> Option<&(String, String)> {
        self.host_target.as_ref()
    }

    pub(crate) fn set_host_runner(
        &mut self,
        target: (String, String),
        stop: std::sync::Arc<crate::remote_control_host::HostStop>,
    ) -> Option<std::sync::Arc<crate::remote_control_host::HostStop>> {
        self.host_target = Some(target);
        self.host_stop.replace(stop)
    }

    pub(crate) fn take_host_runner(
        &mut self,
    ) -> Option<std::sync::Arc<crate::remote_control_host::HostStop>> {
        self.host_target = None;
        self.host_stop.take()
    }

    pub(crate) fn host_runner_stop(
        &self,
    ) -> Option<std::sync::Arc<crate::remote_control_host::HostStop>> {
        self.host_stop.clone()
    }

    pub(crate) fn device_secret(&self, client_id: &str) -> Option<Zeroizing<[u8; KEY_BYTES]>> {
        let device = self.paired.get(client_id)?;
        let decoded = BASE64_URL.decode(device.key.as_deref()?.as_bytes()).ok()?;
        let arr: [u8; KEY_BYTES] = decoded.try_into().ok()?;
        Some(Zeroizing::new(arr))
    }

    pub(crate) fn client_auth_hashes(&self) -> Vec<String> {
        let Some(host_id) = self.host_id.as_deref() else {
            return Vec::new();
        };
        self.devices()
            .into_iter()
            .filter_map(|device| {
                let secret = self.device_secret(&device.client_id)?;
                Some(client_auth_hash(&secret, host_id))
            })
            .collect()
    }

    pub fn register_device(&mut self, device: PairedDevice) {
        self.paired.insert(device.client_id.clone(), device);
    }

    pub fn devices(&self) -> Vec<PairedDevice> {
        let mut list: Vec<PairedDevice> = self.paired.values().cloned().collect();
        list.sort_by(|a, b| a.client_id.cmp(&b.client_id));
        list
    }

    pub fn active_sessions(&self) -> usize {
        self.sessions.len()
    }

    pub fn accept_session(
        &mut self,
        cli_control: bool,
        cli_remote_control: bool,
        host_id: String,
        client_id: String,
        session_id: String,
        keys: SessionKeys,
    ) -> Result<u64, RemoteError> {
        if !cli_control || !cli_remote_control {
            return Err(RemoteError::Disabled);
        }
        if !self.paired.contains_key(&client_id) {
            return Err(RemoteError::Revoked);
        }
        self.next_connection = self.next_connection.saturating_add(1).max(1);
        let connection_id = REMOTE_CONNECTION_BASE.saturating_add(self.next_connection);
        self.sessions.insert(
            session_id.clone(),
            RemoteSession::new(host_id, client_id, session_id, connection_id, keys),
        );
        Ok(connection_id)
    }

    pub(crate) fn remove_session(&mut self, session_id: &str) -> Option<u64> {
        self.sessions
            .remove(session_id)
            .map(|session| session.connection_id)
    }

    pub(crate) fn remove_session_if_conn(
        &mut self,
        session_id: &str,
        connection_id: u64,
    ) -> Option<u64> {
        if self.sessions.get(session_id).map(|s| s.connection_id) == Some(connection_id) {
            self.sessions
                .remove(session_id)
                .map(|session| session.connection_id)
        } else {
            None
        }
    }

    pub fn revoke_device(&mut self, client_id: &str) -> (bool, Vec<(String, u64)>) {
        let removed = self.paired.remove(client_id).is_some();
        let mut closed = Vec::new();
        self.sessions.retain(|sid, session| {
            if session.client_id == client_id {
                closed.push((sid.clone(), session.connection_id));
                false
            } else {
                true
            }
        });
        (removed, closed)
    }

    pub(crate) fn on_switches_changed(
        &mut self,
        cli_control: bool,
        cli_remote_control: bool,
    ) -> Vec<u64> {
        if cli_control && cli_remote_control {
            return Vec::new();
        }
        self.sessions
            .drain()
            .map(|(_, session)| session.connection_id)
            .collect()
    }

    pub(crate) fn session_connection_id(&self, session_id: &str) -> Option<u64> {
        self.sessions.get(session_id).map(|s| s.connection_id)
    }

    pub fn open_client_frame(
        &mut self,
        cli_control: bool,
        cli_remote_control: bool,
        session_id: &str,
        seq: u64,
        ct_b64: &str,
    ) -> Result<(u64, Zeroizing<Vec<u8>>), RemoteError> {
        if !cli_control || !cli_remote_control {
            self.sessions.clear();
            return Err(RemoteError::Disabled);
        }
        let Some(session) = self.sessions.get_mut(session_id) else {
            return Err(RemoteError::UnknownSession);
        };
        if !self.paired.contains_key(&session.client_id) {
            self.sessions.remove(session_id);
            return Err(RemoteError::Revoked);
        }
        match session.open(Direction::ClientToHost, seq, ct_b64) {
            Ok(plain) => Ok((session.connection_id, plain)),
            Err(err) => {
                self.sessions.remove(session_id);
                Err(err)
            }
        }
    }

    pub fn seal_host_frame(
        &mut self,
        session_id: &str,
        plain: &[u8],
    ) -> Result<(u64, String), RemoteError> {
        let Some(session) = self.sessions.get_mut(session_id) else {
            return Err(RemoteError::UnknownSession);
        };
        session.seal(Direction::HostToClient, plain)
    }
}

pub fn dispatch_encrypted_frame(
    coordinator: &AppCoordinator,
    session_id: &str,
    seq: u64,
    ct_b64: &str,
) -> Result<(u64, String), RemoteError> {
    let settings = coordinator.store().snapshot().settings.clone();
    let (connection_id, plain) = coordinator.bridge.lock().remote_control.open_client_frame(
        settings.cli_control,
        settings.cli_remote_control,
        session_id,
        seq,
        ct_b64,
    )?;
    let reply_line = match parse_request(&plain) {
        Err((id, error)) => {
            let reply =
                json!({ "id": id, "error": { "code": error.code, "message": error.message } });
            fitted_reply(&reply, false)
        }
        Ok(req) => {
            let is_mut = mutates(&req.method);
            let answer = match crate::control_ops::table::find(&req.method) {
                Some(entry) if matches!(entry.run, crate::control_ops::table::Run::Later(_)) => {
                    match coordinator
                        .control_admits(connection_id, &req.method)
                        .and_then(|()| entry.checked(&req.params))
                    {
                        Err(problem) => Err(problem),
                        Ok(()) => {
                            let (tx, rx) = std::sync::mpsc::sync_channel(1);
                            if let crate::control_ops::table::Run::Later(run) = entry.run {
                                run(
                                    coordinator,
                                    connection_id,
                                    req.params,
                                    Box::new(move |res| {
                                        let _ = tx.send(res);
                                    }),
                                );
                            }
                            let wait = entry.wait.unwrap_or(crate::ipc::wire::ANSWER_TIMEOUT);
                            rx.recv_timeout(wait).unwrap_or_else(|_| {
                                Err(ControlError::new(
                                    "failed",
                                    crate::control_protocol::NO_ANSWER_IN_TIME,
                                ))
                            })
                        }
                    }
                }
                _ => coordinator.answer_control_from(connection_id, &req.method, &req.params),
            };
            let reply = match answer {
                Ok(result) => json!({ "id": req.id, "result": result }),
                Err(ControlError { code, message }) => {
                    json!({ "id": req.id, "error": { "code": code, "message": message } })
                }
            };
            fitted_reply(&reply, is_mut)
        }
    };
    coordinator
        .bridge
        .lock()
        .remote_control
        .seal_host_frame(session_id, reply_line.as_bytes())
}

pub fn status_json(coordinator: &AppCoordinator) -> Value {
    let settings = coordinator.store().snapshot().settings.clone();
    let book = &coordinator.bridge.lock().remote_control;
    json!({
        "enabled": settings.cli_remote_control,
        "programControl": settings.cli_control,
        "hostId": book.host_id(),
        "activeSessions": book.active_sessions(),
        "pairedDevices": book.devices().len(),
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ardia_engine::{BrowserEngine, MockBrowserEngine};
    use ardia_state::actions::Action;
    use ardia_state::ids::IdGen;
    use ardia_state::settings::SettingsPatch;

    use super::*;
    use crate::coordinator::CoordinatorConfig;

    #[test]
    fn pairing_uri_round_trips_and_rejects_insecure_relays() {
        let bundle = PairingBundle {
            relay: "wss://relay.ardia.dev".into(),
            host_id: "host-a1b2c3d4".into(),
            name: "Work MacBook".into(),
            client_id: Some("cli-a1b2c3d4".into()),
            secret: Zeroizing::new([0x42; KEY_BYTES]),
        };
        let uri = bundle.to_uri().expect("uri");
        let parsed = PairingBundle::parse_uri(&uri).expect("parsed");
        assert_eq!(parsed.relay, "wss://relay.ardia.dev");
        assert_eq!(parsed.host_id, "host-a1b2c3d4");
        assert_eq!(parsed.name, "Work MacBook");
        assert_eq!(parsed.client_id.as_deref(), Some("cli-a1b2c3d4"));
        assert_eq!(*parsed.secret, [0x42; KEY_BYTES]);
        assert!(!host_auth_token(&parsed.secret, &parsed.host_id).is_empty());
        assert!(!client_auth_hash(&parsed.secret, &parsed.host_id).is_empty());
        assert_ne!(
            host_auth_token(&parsed.secret, &parsed.host_id),
            client_auth_hash(&parsed.secret, &parsed.host_id)
        );

        let loopback = PairingBundle {
            relay: "ws://127.0.0.1:8787".into(),
            ..bundle.clone()
        };
        assert!(loopback.to_uri().is_ok());

        let insecure = PairingBundle {
            relay: "ws://evil.example.com:8787".into(),
            ..bundle
        };
        assert!(matches!(
            insecure.to_uri(),
            Err(RemoteError::InvalidPairing(_))
        ));
    }

    #[test]
    fn session_crypto_rejects_replay_reorder_tamper_and_wrong_direction() {
        let secret = [0x11u8; KEY_BYTES];
        let c_nonce = [0x22u8; NONCE_PART_BYTES];
        let h_nonce = [0x33u8; NONCE_PART_BYTES];
        let keys_a =
            SessionKeys::derive(&secret, "host-01", "cli-01", "ses-01", &c_nonce, &h_nonce)
                .expect("derive");
        let keys_b =
            SessionKeys::derive(&secret, "host-01", "cli-01", "ses-01", &c_nonce, &h_nonce)
                .expect("derive");
        let mut client = RemoteSession::new(
            "host-01".into(),
            "cli-01".into(),
            "ses-01".into(),
            1,
            keys_a,
        );
        let mut host = RemoteSession::new(
            "host-01".into(),
            "cli-01".into(),
            "ses-01".into(),
            1,
            keys_b,
        );

        let (s1, ct1) = client
            .seal(Direction::ClientToHost, b"first")
            .expect("seal 1");
        let (s2, ct2) = client
            .seal(Direction::ClientToHost, b"second")
            .expect("seal 2");
        assert_eq!((s1, s2), (1, 2));

        assert_eq!(
            host.open(Direction::ClientToHost, s1, &ct1)
                .expect("open 1")
                .as_slice(),
            b"first"
        );
        assert_eq!(
            host.open(Direction::ClientToHost, s1, &ct1).unwrap_err(),
            RemoteError::ReplayOrOrder
        );
        assert_eq!(
            host.open(Direction::HostToClient, s2, &ct2).unwrap_err(),
            RemoteError::Crypto
        );
        let mut bad = BASE64_STD.decode(&ct2).expect("b64");
        bad[0] ^= 0xff;
        assert_eq!(
            host.open(Direction::ClientToHost, s2, &BASE64_STD.encode(bad))
                .unwrap_err(),
            RemoteError::Crypto
        );
        assert_eq!(
            host.open(Direction::ClientToHost, s2, &ct2)
                .expect("open 2")
                .as_slice(),
            b"second"
        );
    }

    #[test]
    fn encrypted_frame_dispatch_respects_opt_in_and_revocation() {
        let store = Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(
            "remote-ctl",
        )));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = AppCoordinator::new(store, engine, CoordinatorConfig::default());
        app.start();
        app.pump();

        let secret = [0x55u8; KEY_BYTES];
        let c_nonce = [0x66u8; NONCE_PART_BYTES];
        let h_nonce = [0x77u8; NONCE_PART_BYTES];
        app.bridge
            .lock()
            .remote_control
            .set_host_id("host-mac1".into());
        app.bridge
            .lock()
            .remote_control
            .register_device(PairedDevice {
                client_id: "cli-vps1".into(),
                label: "Linux VPS".into(),
                paired_at: 100,
                key: Some(BASE64_URL.encode(secret)),
            });

        let denied = app.bridge.lock().remote_control.accept_session(
            true,
            false,
            "host-mac1".into(),
            "cli-vps1".into(),
            "ses-01".into(),
            SessionKeys::derive(
                &secret,
                "host-mac1",
                "cli-vps1",
                "ses-01",
                &c_nonce,
                &h_nonce,
            )
            .expect("keys"),
        );
        assert_eq!(denied, Err(RemoteError::Disabled));

        app.dispatch_action(Action::UpdateSettings {
            patch: SettingsPatch::new().set("cliRemoteControl", true),
            from_sync: false,
        })
        .expect("enable remote control");

        let host_keys = SessionKeys::derive(
            &secret,
            "host-mac1",
            "cli-vps1",
            "ses-01",
            &c_nonce,
            &h_nonce,
        )
        .expect("keys");
        let client_keys = SessionKeys::derive(
            &secret,
            "host-mac1",
            "cli-vps1",
            "ses-01",
            &c_nonce,
            &h_nonce,
        )
        .expect("keys");
        let conn_id = app
            .bridge
            .lock()
            .remote_control
            .accept_session(
                true,
                true,
                "host-mac1".into(),
                "cli-vps1".into(),
                "ses-01".into(),
                host_keys,
            )
            .expect("accepted");
        app.admit_remote_control_connection(conn_id);

        let mut client = RemoteSession::new(
            "host-mac1".into(),
            "cli-vps1".into(),
            "ses-01".into(),
            1,
            client_keys,
        );
        let req = json!({ "id": 1, "method": "remote.status", "params": {} }).to_string();
        let (seq, ct) = client
            .seal(Direction::ClientToHost, req.as_bytes())
            .expect("seal");
        let (reply_seq, reply_ct) =
            dispatch_encrypted_frame(&app, "ses-01", seq, &ct).expect("dispatch");
        let reply_plain = client
            .open(Direction::HostToClient, reply_seq, &reply_ct)
            .expect("open reply");
        let reply: Value = serde_json::from_slice(&reply_plain).expect("json");
        assert_eq!(reply["id"], json!(1));
        assert_eq!(reply["result"]["enabled"], json!(true));
        assert_eq!(reply["result"]["activeSessions"], json!(1));

        let tab_id = app
            .answer_control("tabs.list", &json!({}))
            .expect("tabs.list")[0]["id"]
            .as_str()
            .expect("tab id")
            .to_owned();
        let hold_req = json!({
            "id": 2,
            "method": "tabs.hold",
            "params": { "session": "remote-test", "tabs": [tab_id], "untilDisconnect": true }
        })
        .to_string();
        let (hold_seq, hold_ct) = client
            .seal(Direction::ClientToHost, hold_req.as_bytes())
            .expect("seal hold");
        let (hold_rseq, hold_rct) =
            dispatch_encrypted_frame(&app, "ses-01", hold_seq, &hold_ct).expect("dispatch hold");
        let hold_plain = client
            .open(Direction::HostToClient, hold_rseq, &hold_rct)
            .expect("open hold");
        let hold_reply: Value = serde_json::from_slice(&hold_plain).expect("hold json");
        assert_eq!(hold_reply["id"], json!(2));
        assert!(hold_reply["error"].is_null(), "{hold_reply}");
        assert!(crate::control_tabs::held_by_cli(&ardia_state::TabId::new(
            tab_id.clone()
        )));

        let revoked = app
            .answer_control("remote.revoke", &json!({ "clientId": "cli-vps1" }))
            .expect("revoke");
        assert_eq!(revoked["revoked"], json!(true));
        assert_eq!(revoked["closedSessions"], json!(1));
        assert!(!crate::control_tabs::held_by_cli(&ardia_state::TabId::new(
            tab_id
        )));

        let (seq2, ct2) = client
            .seal(Direction::ClientToHost, req.as_bytes())
            .expect("seal 2");
        assert_eq!(
            dispatch_encrypted_frame(&app, "ses-01", seq2, &ct2),
            Err(RemoteError::UnknownSession)
        );
        assert_eq!(
            app.bridge
                .lock()
                .remote_control
                .on_switches_changed(true, false)
                .len(),
            0
        );
    }

    #[test]
    fn remote_pairing_admin_is_local_only_and_uses_distinct_per_device_secrets() {
        let store = Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(
            "remote-admin",
        )));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = AppCoordinator::new(store, engine, CoordinatorConfig::default());
        app.start();
        app.pump();

        let p1 = app
            .answer_control("remote.pair", &json!({ "label": "Box A" }))
            .expect("pair 1");
        let p2 = app
            .answer_control("remote.pair", &json!({ "label": "Box B" }))
            .expect("pair 2");
        let b1 = PairingBundle::parse_uri(p1["pairingUri"].as_str().expect("uri 1")).expect("b1");
        let b2 = PairingBundle::parse_uri(p2["pairingUri"].as_str().expect("uri 2")).expect("b2");
        assert_eq!(b1.host_id, b2.host_id);
        assert_ne!(b1.client_id, b2.client_id);
        assert_ne!(*b1.secret, *b2.secret);
        assert_eq!(
            app.bridge.lock().remote_control.client_auth_hashes().len(),
            2
        );

        let remote_conn = REMOTE_CONNECTION_BASE + 1;
        app.admit_remote_control_connection(remote_conn);
        let pair_err = app
            .answer_control_from(remote_conn, "remote.pair", &json!({ "label": "Rogue" }))
            .unwrap_err();
        assert_eq!(pair_err.code, "refused");
        let revoke_err = app
            .answer_control_from(
                remote_conn,
                "remote.revoke",
                &json!({ "clientId": p1["clientId"] }),
            )
            .unwrap_err();
        assert_eq!(revoke_err.code, "refused");

        let cid1 = p1["clientId"].as_str().expect("cid1");
        let cid2 = p2["clientId"].as_str().expect("cid2");
        let _ = app
            .answer_control("remote.revoke", &json!({ "clientId": cid1 }))
            .expect("local revoke");
        assert!(
            app.bridge
                .lock()
                .remote_control
                .device_secret(cid1)
                .is_none()
        );
        assert_eq!(
            app.bridge
                .lock()
                .remote_control
                .device_secret(cid2)
                .as_deref(),
            Some(&*b2.secret)
        );
        assert_eq!(
            app.bridge.lock().remote_control.client_auth_hashes().len(),
            1
        );

        for idx in 1..crate::remote_control_host::MAX_PAIRED_DEVICES {
            app.answer_control("remote.pair", &json!({ "label": format!("Box {idx}") }))
                .expect("pair within limit");
        }
        assert_eq!(
            app.bridge.lock().remote_control.devices().len(),
            crate::remote_control_host::MAX_PAIRED_DEVICES
        );
        let over = app
            .answer_control("remote.pair", &json!({ "label": "Box Over" }))
            .unwrap_err();
        assert_eq!(over.code, "failed");
        assert_eq!(
            app.bridge.lock().remote_control.devices().len(),
            crate::remote_control_host::MAX_PAIRED_DEVICES
        );
    }
}
