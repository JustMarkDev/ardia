mod store;

use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::sync::{Arc, Weak};
use std::time::Duration;

use ardia_crypto::KEY_BYTES;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as BASE64_URL;
use parking_lot::Mutex;
use serde_json::{Value, json};
use tungstenite::Message;
use zeroize::Zeroizing;

#[cfg(test)]
pub(crate) use store::MAX_PAIRED_DEVICES;
pub use store::PairingBundle;
pub(crate) use store::{HostStop, ensure_loaded, pair_device, persist_current};

use crate::coordinator::AppCoordinator;
use crate::remote_control::{NONCE_PART_BYTES, SessionKeys, host_auth_token, valid_id};
use store::{OutboundSender, connect_relay, fill_random, outbound_channel};

const RECONNECT_DELAY: Duration = Duration::from_secs(2);
const MAX_PENDING_REQUESTS: usize = 32;
const MAX_PENDING_BYTES: usize = 4 * 1024 * 1024;

struct SessionQueueState {
    running: bool,
    closed: bool,
    pending_bytes: usize,
    pending: VecDeque<crate::counted::Counted<(u64, Vec<u8>)>>,
}

#[derive(Clone)]
struct SessionQueue {
    weak: Weak<AppCoordinator>,
    session_id: String,
    conn_id: u64,
    out_tx: OutboundSender,
    state: Arc<Mutex<SessionQueueState>>,
}

impl SessionQueue {
    fn new(
        weak: Weak<AppCoordinator>,
        session_id: String,
        conn_id: u64,
        out_tx: OutboundSender,
    ) -> Self {
        Self {
            weak,
            session_id,
            conn_id,
            out_tx,
            state: Arc::new(Mutex::new(SessionQueueState {
                running: false,
                closed: false,
                pending_bytes: 0,
                pending: VecDeque::new(),
            })),
        }
    }

    fn enqueue(&self, seq: u64, plain: Vec<u8>) -> bool {
        let len = plain.len();
        let start = {
            let mut st = self.state.lock();
            if st.closed
                || st.pending.len() >= MAX_PENDING_REQUESTS
                || st.pending_bytes.saturating_add(len) > MAX_PENDING_BYTES
            {
                return false;
            }
            st.pending_bytes += len;
            st.pending
                .push_back(crate::counted::Counted::new((seq, plain)));
            if st.running {
                false
            } else {
                st.running = true;
                true
            }
        };
        if start {
            let queue = self.clone();
            let _ = crate::counted::utility_under(
                "ardia-remote-rpc",
                crate::counted::token(),
                move || queue.drain(),
            );
        }
        true
    }

    fn close(&self) {
        let mut st = self.state.lock();
        st.closed = true;
        st.pending_bytes = 0;
        st.pending.clear();
    }

    fn drain(&self) {
        loop {
            let item = {
                let mut st = self.state.lock();
                if st.closed {
                    st.running = false;
                    return;
                }
                match st.pending.pop_front() {
                    Some(next) => next,
                    None => {
                        st.running = false;
                        return;
                    }
                }
            };
            let ok = item.run(|(seq, plain)| {
                {
                    let mut st = self.state.lock();
                    st.pending_bytes = st.pending_bytes.saturating_sub(plain.len());
                }
                let Some(app) = self.weak.upgrade() else {
                    return false;
                };
                let reply_line =
                    crate::ipc::wire::answer_wire_line(self.conn_id, seq, &plain, &self.weak);
                let sent =
                    seal_and_send(&app, &self.session_id, reply_line.as_bytes(), &self.out_tx);
                crate::control_events::after_reply(self.conn_id, seq);
                sent
            });
            if !ok {
                self.close();
                return;
            }
        }
    }
}

fn seal_and_send(
    app: &AppCoordinator,
    session_id: &str,
    plain: &[u8],
    out_tx: &OutboundSender,
) -> bool {
    let (sent, dropped) = {
        let mut bridge = app.bridge.lock();
        let Ok((seq, ct)) = bridge.remote_control.seal_host_frame(session_id, plain) else {
            return false;
        };
        let frame = json!({
            "type": "frame",
            "sessionId": session_id,
            "dir": "h2c",
            "seq": seq,
            "ct": ct,
        })
        .to_string();
        if out_tx.try_send(frame) {
            (true, None)
        } else {
            let conn = bridge.remote_control.remove_session(session_id);
            let runner = bridge.remote_control.host_runner_stop();
            (false, conn.map(|c| (c, runner)))
        }
    };
    if let Some((conn_id, runner)) = dropped {
        if let Some(stop) = runner {
            stop.close_sessions(vec![session_id.to_owned()]);
        }
        close_remote_connection(&app.weak(), conn_id);
    }
    sent
}

struct RemoteEventWriter {
    weak: Weak<AppCoordinator>,
    session_id: String,
    out_tx: OutboundSender,
    buffer: Vec<u8>,
}

impl Write for RemoteEventWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.buffer.extend_from_slice(buf);
        while let Some(pos) = self.buffer.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.buffer.drain(..=pos).collect();
            let trimmed = line.strip_suffix(b"\n").unwrap_or(&line);
            if trimmed.is_empty() {
                continue;
            }
            let Some(app) = self.weak.upgrade() else {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "host gone",
                ));
            };
            if !seal_and_send(&app, &self.session_id, trimmed, &self.out_tx) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "session closed",
                ));
            }
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn close_remote_connection(weak: &Weak<AppCoordinator>, conn_id: u64) {
    let owner = crate::control_ops::devtools::owner_of(conn_id);
    crate::ipc::wire::connection_ended(conn_id, weak, owner);
}

fn run_host_loop(
    weak: Weak<AppCoordinator>,
    relay: String,
    host_id: String,
    host_secret: Zeroizing<[u8; KEY_BYTES]>,
    stop: Arc<HostStop>,
) {
    let base = relay.trim_end_matches('/');
    let ws_url = format!("{base}/v1/host/{host_id}");
    while !stop.is_stopped() {
        let Some(app) = weak.upgrade() else {
            break;
        };
        let settings = app.store().snapshot().settings.clone();
        if !settings.cli_control || !settings.cli_remote_control {
            break;
        }
        let Ok(mut ws) = connect_relay(&ws_url) else {
            if stop.wait(RECONNECT_DELAY) {
                break;
            }
            continue;
        };
        let hashes = app.bridge.lock().remote_control.client_auth_hashes();
        let register = json!({
            "type": "register",
            "hostId": host_id,
            "hostToken": host_auth_token(&host_secret, &host_id),
            "clientAuthHashes": hashes,
        });
        if ws.send(Message::Text(register.to_string().into())).is_err() {
            continue;
        }
        let (out_tx, out_rx) = outbound_channel();
        let mut queues: HashMap<String, SessionQueue> = HashMap::new();
        while !stop.is_stopped() {
            if stop.take_clients_dirty()
                && let Some(app) = weak.upgrade()
            {
                let updated = app.bridge.lock().remote_control.client_auth_hashes();
                let sync = json!({ "type": "sync_clients", "clientAuthHashes": updated });
                if ws.send(Message::Text(sync.to_string().into())).is_err() {
                    break;
                }
            }
            let mut send_failed = false;
            for revoked_sid in stop.take_closed_sessions() {
                if let Some(queue) = queues.remove(&revoked_sid) {
                    queue.close();
                }
                let close_msg = json!({
                    "type": "close",
                    "sessionId": revoked_sid,
                    "code": "revoked",
                    "reason": "device revoked",
                });
                if ws
                    .send(Message::Text(close_msg.to_string().into()))
                    .is_err()
                {
                    send_failed = true;
                    break;
                }
            }
            if send_failed {
                break;
            }
            while let Some(outbound) = out_rx.try_recv() {
                if !outbound.run(|text| {
                    out_rx.release_bytes(text.len());
                    ws.send(Message::Text(text.into())).is_ok()
                }) {
                    send_failed = true;
                    break;
                }
            }
            if send_failed {
                break;
            }
            match ws.read() {
                Ok(Message::Text(raw)) => {
                    handle_relay_message(&weak, &host_id, raw.as_str(), &out_tx, &mut queues);
                }
                Ok(Message::Ping(payload)) => {
                    let _ = ws.send(Message::Pong(payload));
                }
                Ok(Message::Close(_)) => break,
                Ok(_) => {}
                Err(tungstenite::Error::Io(ref err))
                    if matches!(
                        err.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(_) => break,
            }
        }
        let owned: Vec<(String, u64)> = queues
            .drain()
            .map(|(sid, queue)| {
                queue.close();
                (sid, queue.conn_id)
            })
            .collect();
        let _ = ws.close(None);
        if let Some(app) = weak.upgrade() {
            let mut dropped = Vec::new();
            {
                let mut bridge = app.bridge.lock();
                for (sid, conn_id) in owned {
                    if let Some(removed) =
                        bridge.remote_control.remove_session_if_conn(&sid, conn_id)
                    {
                        dropped.push(removed);
                    }
                }
            }
            for conn in dropped {
                close_remote_connection(&weak, conn);
            }
        }
        if stop.wait(RECONNECT_DELAY) {
            break;
        }
    }
}

fn handle_relay_message(
    weak: &Weak<AppCoordinator>,
    host_id: &str,
    raw: &str,
    out_tx: &OutboundSender,
    queues: &mut HashMap<String, SessionQueue>,
) {
    let Ok(msg) = serde_json::from_str::<Value>(raw) else {
        return;
    };
    let Some(kind) = msg.get("type").and_then(Value::as_str) else {
        return;
    };
    let Some(app) = weak.upgrade() else {
        return;
    };
    match kind {
        "join" => {
            let (Some(session_id), Some(client_id), Some(client_nonce_b64)) = (
                msg.get("sessionId").and_then(Value::as_str),
                msg.get("clientId").and_then(Value::as_str),
                msg.get("clientNonce").and_then(Value::as_str),
            ) else {
                return;
            };
            let Ok(c_raw) = BASE64_URL.decode(client_nonce_b64.as_bytes()) else {
                return;
            };
            if c_raw.len() != NONCE_PART_BYTES || !valid_id(session_id) || !valid_id(client_id) {
                return;
            }
            let Some(device_secret) = app.bridge.lock().remote_control.device_secret(client_id)
            else {
                let _ = out_tx.try_send(
                    json!({
                        "type": "refused",
                        "sessionId": session_id,
                        "code": "refused",
                        "reason": "remote session not authorized",
                    })
                    .to_string(),
                );
                return;
            };
            let mut c_nonce = [0u8; NONCE_PART_BYTES];
            c_nonce.copy_from_slice(&c_raw);
            let mut h_nonce = [0u8; NONCE_PART_BYTES];
            if fill_random(&mut h_nonce).is_err() {
                return;
            }
            let Ok(keys) = SessionKeys::derive(
                &device_secret,
                host_id,
                client_id,
                session_id,
                &c_nonce,
                &h_nonce,
            ) else {
                return;
            };
            let settings = app.store().snapshot().settings.clone();
            let accepted = app.bridge.lock().remote_control.accept_session(
                settings.cli_control,
                settings.cli_remote_control,
                host_id.to_owned(),
                client_id.to_owned(),
                session_id.to_owned(),
                keys,
            );
            match accepted {
                Ok(conn_id) => {
                    app.admit_remote_control_connection(conn_id);
                    let writer = RemoteEventWriter {
                        weak: weak.clone(),
                        session_id: session_id.to_owned(),
                        out_tx: out_tx.clone(),
                        buffer: Vec::new(),
                    };
                    crate::control_events::connected(
                        conn_id,
                        Arc::new(Mutex::new(Box::new(writer))),
                    );
                    let queue = SessionQueue::new(
                        weak.clone(),
                        session_id.to_owned(),
                        conn_id,
                        out_tx.clone(),
                    );
                    queues.insert(session_id.to_owned(), queue);
                    let _ = out_tx.try_send(
                        json!({
                            "type": "ready",
                            "sessionId": session_id,
                            "hostNonce": BASE64_URL.encode(h_nonce),
                        })
                        .to_string(),
                    );
                }
                Err(_) => {
                    let _ = out_tx.try_send(
                        json!({
                            "type": "refused",
                            "sessionId": session_id,
                            "code": "refused",
                            "reason": "remote session not authorized",
                        })
                        .to_string(),
                    );
                }
            }
        }
        "frame" => {
            let (Some(session_id), Some(seq), Some(ct)) = (
                msg.get("sessionId").and_then(Value::as_str),
                msg.get("seq").and_then(Value::as_u64),
                msg.get("ct").and_then(Value::as_str),
            ) else {
                return;
            };
            let settings = app.store().snapshot().settings.clone();
            let existing_conn = app
                .bridge
                .lock()
                .remote_control
                .session_connection_id(session_id);
            let opened = app.bridge.lock().remote_control.open_client_frame(
                settings.cli_control,
                settings.cli_remote_control,
                session_id,
                seq,
                ct,
            );
            match opened {
                Ok((conn_id, plain)) => {
                    let accepted = queues
                        .get(session_id)
                        .is_some_and(|queue| queue.enqueue(seq, plain.to_vec()));
                    if !accepted {
                        if let Some(queue) = queues.remove(session_id) {
                            queue.close();
                        }
                        app.bridge.lock().remote_control.remove_session(session_id);
                        close_remote_connection(weak, conn_id);
                        let _ = out_tx.try_send(
                            json!({
                                "type": "close",
                                "sessionId": session_id,
                                "code": "busy",
                                "reason": "session queue overloaded",
                            })
                            .to_string(),
                        );
                    }
                }
                Err(_) => {
                    if let Some(queue) = queues.remove(session_id) {
                        queue.close();
                    }
                    if let Some(conn_id) = existing_conn {
                        close_remote_connection(weak, conn_id);
                    }
                }
            }
        }
        "close" => {
            if let Some(session_id) = msg.get("sessionId").and_then(Value::as_str) {
                if let Some(queue) = queues.remove(session_id) {
                    queue.close();
                }
                if let Some(conn_id) = app.bridge.lock().remote_control.remove_session(session_id) {
                    close_remote_connection(weak, conn_id);
                }
            }
        }
        _ => {}
    }
}

impl AppCoordinator {
    pub(crate) fn sync_remote_control_host(&self) {
        ensure_loaded(self);
        let settings = self.store().snapshot().settings.clone();
        let active = settings.cli_control && settings.cli_remote_control;
        let (stop_old, start_args, closed_conns) = {
            let mut bridge = self.bridge.lock();
            let book = &mut bridge.remote_control;
            let closed =
                book.on_switches_changed(settings.cli_control, settings.cli_remote_control);
            if !active || book.devices().is_empty() {
                (book.take_host_runner(), None, closed)
            } else if let (Some(relay), Some(host_id), Some(secret)) =
                (book.relay_url(), book.host_id(), book.secret())
            {
                let relay = relay.to_owned();
                let host_id = host_id.to_owned();
                let secret = Zeroizing::new(*secret);
                let target = (relay.clone(), host_id.clone());
                if book.host_runner_target() == Some(&target) {
                    if let Some(running) = book.host_runner_stop() {
                        running.mark_clients_dirty();
                    }
                    (None, None, closed)
                } else {
                    let stop = Arc::new(HostStop::new());
                    let prev = book.set_host_runner(target, stop.clone());
                    (prev, Some((relay, host_id, secret, stop)), closed)
                }
            } else {
                (book.take_host_runner(), None, closed)
            }
        };
        if let Some(prev) = stop_old {
            prev.signal();
        }
        let weak = self.weak();
        for conn in closed_conns {
            close_remote_connection(&weak, conn);
        }
        if let Some((relay, host_id, secret, stop)) = start_args {
            let weak = self.weak();
            let carried = crate::counted::carried();
            let _ = std::thread::Builder::new()
                .name("ardia-remote-host".into())
                .spawn(move || {
                    let _counting = carried.enter();
                    run_host_loop(weak, relay, host_id, secret, stop);
                });
        }
    }

    pub(crate) fn stop_remote_control_host(&self) {
        let (stop, closed) = {
            let mut bridge = self.bridge.lock();
            let book = &mut bridge.remote_control;
            let stop = book.take_host_runner();
            let closed = book.on_switches_changed(false, false);
            (stop, closed)
        };
        if let Some(stop) = stop {
            stop.signal();
        }
        let weak = self.weak();
        for conn in closed {
            close_remote_connection(&weak, conn);
        }
    }
}
