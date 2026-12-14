use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Sender, TryRecvError};
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};
use serde_json::{Value, json};
use tungstenite::Message;
use tungstenite::handshake::server::{ErrorResponse, Request, Response};

use super::bridge_shim::BridgeConfig;

pub const MAX_CLIENTS: usize = 8;
pub const MAX_WAITING: usize = 32;
pub use ardia_webkit::plugin_bridge::{MAX_MESSAGE_BYTES, MAX_TOPIC_BYTES};
pub const MAX_QUEUE_BYTES: usize = 4 * 1024 * 1024;
pub const AUTH_WINDOW: Duration = Duration::from_secs(3);
pub const READ_WAIT: Duration = Duration::from_millis(40);
pub const ACCEPT_WAIT: Duration = Duration::from_millis(100);
pub const EVICT_WAIT: Duration = Duration::from_millis(400);
pub const CLOSE_BUDGET: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq)]
pub enum BridgeEvent {
    Connected {
        client: u64,
        extension: String,
    },
    Message {
        client: u64,
        topic: String,
        payload: Value,
        source: String,
        request: Option<u64>,
    },
    Disconnected {
        client: u64,
    },
}

impl BridgeEvent {
    pub fn to_json(&self) -> Value {
        match self {
            BridgeEvent::Connected { client, extension } => {
                json!({ "client": client, "extension": extension })
            }
            BridgeEvent::Message {
                client,
                topic,
                payload,
                source,
                request,
            } => json!({
                "client": client,
                "topic": topic,
                "payload": payload,
                "source": source,
                "requestId": request,
            }),
            BridgeEvent::Disconnected { client } => json!({ "client": client }),
        }
    }
}

pub type Events = Arc<dyn Fn(BridgeEvent) + Send + Sync>;

#[path = "bridge_handshake.rs"]
mod handshake_io;

pub use handshake_io::{extension_origin, fresh_token, handshake, handshake_refusal, same_secret};

#[path = "bridge_local.rs"]
mod local;

pub type LocalSink = Arc<dyn Fn(Value) + Send + Sync>;

enum Outlet {
    Socket {
        outgoing: Sender<String>,
        queued: Arc<AtomicUsize>,
        stream: TcpStream,
    },
    Local(LocalSink),
}

impl Outlet {
    fn shut(&self) {
        if let Outlet::Socket { stream, .. } = self {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
}

struct Client {
    extension: String,
    outlet: Outlet,
    authed: bool,
}

struct Shared {
    plugin_id: String,
    token: String,
    port: u16,
    closed: AtomicBool,
    next: AtomicU64,
    handshakes: Mutex<usize>,
    handshake_freed: Condvar,
    clients: Mutex<BTreeMap<u64, Client>>,
    waiting: Mutex<BTreeMap<u64, (Instant, TcpStream)>>,
    events: Events,
}

struct HandshakeSlot(Arc<Shared>);

impl HandshakeSlot {
    fn acquire(shared: &Arc<Shared>) -> Option<Self> {
        let mut count = shared.handshakes.lock();
        if *count < MAX_WAITING {
            *count += 1;
            return Some(Self(Arc::clone(shared)));
        }
        drop(count);
        {
            let mut waiting = shared.waiting.lock();
            evict_oldest(&mut waiting);
        }
        let deadline = Instant::now() + EVICT_WAIT;
        let mut count = shared.handshakes.lock();
        while *count >= MAX_WAITING {
            if shared.closed.load(Ordering::Acquire) {
                return None;
            }
            if shared
                .handshake_freed
                .wait_until(&mut count, deadline)
                .timed_out()
            {
                return None;
            }
        }
        *count += 1;
        Some(Self(Arc::clone(shared)))
    }
}

impl Drop for HandshakeSlot {
    fn drop(&mut self) {
        let mut count = self.0.handshakes.lock();
        *count = count.saturating_sub(1);
        self.0.handshake_freed.notify_one();
    }
}

pub struct Bridge {
    #[cfg(unix)]
    close: Mutex<Option<std::io::PipeWriter>>,
    shared: Arc<Shared>,
}

impl Bridge {
    pub fn start(plugin_id: &str, events: Events) -> Result<Arc<Bridge>, String> {
        let listener =
            TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|error| error.to_string())?;
        let port = listener
            .local_addr()
            .map_err(|error| error.to_string())?
            .port();
        let shared = Arc::new(Shared {
            plugin_id: plugin_id.to_owned(),
            token: fresh_token(),
            port,
            closed: AtomicBool::new(false),
            next: AtomicU64::new(1),
            handshakes: Mutex::new(0),
            handshake_freed: Condvar::new(),
            clients: Mutex::new(BTreeMap::new()),
            waiting: Mutex::new(BTreeMap::new()),
            events,
        });
        listener
            .set_nonblocking(true)
            .map_err(|error| error.to_string())?;
        #[cfg(unix)]
        let (closing, close) = std::io::pipe().map_err(|error| error.to_string())?;
        let accepting = Arc::clone(&shared);
        crate::counted::thread_under(
            &format!("ardia-plugin-bridge-{plugin_id}"),
            crate::counted::token(),
            move || {
                accept_all(
                    &listener,
                    &accepting,
                    #[cfg(unix)]
                    &closing,
                )
            },
        )
        .map_err(|error| error.to_string())?;
        Ok(Arc::new(Bridge {
            shared,
            #[cfg(unix)]
            close: Mutex::new(Some(close)),
        }))
    }

    pub fn config(&self) -> BridgeConfig {
        BridgeConfig {
            port: self.shared.port,
            token: self.shared.token.clone(),
            plugin_id: self.shared.plugin_id.clone(),
        }
    }

    pub fn is_closed(&self) -> bool {
        self.shared.closed.load(Ordering::Acquire)
    }

    pub fn clients(&self) -> Vec<Value> {
        self.shared
            .clients
            .lock()
            .iter()
            .filter(|(_, client)| client.authed)
            .map(|(id, client)| json!({ "client": id, "extension": client.extension }))
            .collect()
    }

    fn deliver(&self, client: u64, frame: &Value) -> Result<(), String> {
        let text = frame.to_string();
        let clients = self.shared.clients.lock();
        let target = clients
            .get(&client)
            .filter(|client| client.authed)
            .ok_or_else(|| format!("there's no bridge client {client}"))?;
        let (outgoing, queued) = match &target.outlet {
            Outlet::Socket {
                outgoing, queued, ..
            } => (outgoing, queued),
            Outlet::Local(sink) => {
                if text.len() > MAX_MESSAGE_BYTES {
                    return Err("the message is too large for the page".into());
                }
                let sink = Arc::clone(sink);
                drop(clients);
                sink(frame.clone());
                return Ok(());
            }
        };
        let charged = queued.fetch_add(text.len(), Ordering::AcqRel) + text.len();
        if text.len() > MAX_MESSAGE_BYTES || charged > MAX_QUEUE_BYTES {
            queued.fetch_sub(text.len(), Ordering::AcqRel);
            return Err("the extension isn't keeping up; the message was dropped".into());
        }
        let length = text.len();
        outgoing.send(text).map_err(|_| {
            queued.fetch_sub(length, Ordering::AcqRel);
            "the extension disconnected".to_owned()
        })
    }

    pub fn send(&self, client: u64, topic: &str, payload: Value) -> Result<(), String> {
        check_topic(topic)?;
        self.deliver(
            client,
            &json!({ "type": "message", "topic": topic, "payload": payload }),
        )
    }

    pub fn respond(
        &self,
        client: u64,
        request: u64,
        outcome: Result<Value, String>,
    ) -> Result<(), String> {
        let frame = match outcome {
            Ok(payload) => {
                json!({ "type": "response", "id": request, "ok": true, "payload": payload })
            }
            Err(error) => json!({ "type": "response", "id": request, "ok": false, "error": error }),
        };
        self.deliver(client, &frame)
    }

    pub fn broadcast(&self, topic: &str, payload: Value) -> Result<usize, String> {
        check_topic(topic)?;
        let ids: Vec<u64> = self
            .shared
            .clients
            .lock()
            .iter()
            .filter(|(_, client)| client.authed)
            .map(|(id, _)| *id)
            .collect();
        let frame = json!({ "type": "message", "topic": topic, "payload": payload });
        let mut sent = 0;
        for id in ids {
            if self.deliver(id, &frame).is_ok() {
                sent += 1;
            }
        }
        Ok(sent)
    }

    pub fn close(&self) -> bool {
        if self.shared.closed.swap(true, Ordering::AcqRel) {
            return self.wait_idle();
        }
        #[cfg(unix)]
        self.close.lock().take();
        let clients = std::mem::take(&mut *self.shared.clients.lock());
        for client in clients.values() {
            client.outlet.shut();
        }
        let waiting = std::mem::take(&mut *self.shared.waiting.lock());
        for (_, stream) in waiting.values() {
            let _ = stream.shutdown(Shutdown::Both);
        }
        self.shared.handshake_freed.notify_all();
        self.wait_idle()
    }

    fn wait_idle(&self) -> bool {
        let deadline = Instant::now() + CLOSE_BUDGET;
        while workers(&self.shared) > 0 {
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        true
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.close();
    }
}

fn check_topic(topic: &str) -> Result<(), String> {
    if topic.is_empty() || topic.len() > MAX_TOPIC_BYTES || topic.chars().any(char::is_control) {
        return Err(format!("topic must be 1 to {MAX_TOPIC_BYTES} bytes"));
    }
    Ok(())
}

fn workers(shared: &Arc<Shared>) -> usize {
    Arc::strong_count(shared) - 1
}

fn expire(shared: &Shared) -> Option<Instant> {
    let now = Instant::now();
    let mut waiting = shared.waiting.lock();
    waiting.retain(|_, (deadline, stream)| {
        let open = *deadline > now;
        if !open {
            let _ = stream.shutdown(Shutdown::Both);
        }
        open
    });
    waiting.values().map(|(deadline, _)| *deadline).min()
}

fn evict_oldest(waiting: &mut BTreeMap<u64, (Instant, TcpStream)>) {
    if let Some((_, (_, oldest))) = waiting.pop_first() {
        let _ = oldest.shutdown(Shutdown::Both);
        ardia_telemetry::counts::count("plugins_v3_bridge_crowded");
    }
}

pub(super) fn accept_blocking(listener: &TcpListener) -> std::io::Result<(TcpStream, SocketAddr)> {
    let (stream, peer) = listener.accept()?;
    stream.set_nonblocking(false)?;
    Ok((stream, peer))
}

#[cfg(unix)]
#[path = "bridge_poll.rs"]
mod readiness;

fn accept_all(
    listener: &TcpListener,
    shared: &Arc<Shared>,
    #[cfg(unix)] closing: &std::io::PipeReader,
) {
    while !shared.closed.load(Ordering::Acquire) {
        let deadline = expire(shared);
        let (stream, peer) = match accept_blocking(listener) {
            Ok(connection) => connection,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(_error) => {
                #[cfg(unix)]
                if _error.kind() == ErrorKind::WouldBlock {
                    match readiness::wait_for_accept(listener, closing, deadline) {
                        Ok(true) => continue,
                        Ok(false) => break,
                        Err(error) if readiness::temporary(&error) => {}
                        Err(_) => break,
                    }
                }
                let wait = deadline.map_or(ACCEPT_WAIT, |at| {
                    at.saturating_duration_since(Instant::now())
                        .min(ACCEPT_WAIT)
                });
                let mut count = shared.handshakes.lock();
                if !shared.closed.load(Ordering::Acquire) {
                    shared.handshake_freed.wait_for(&mut count, wait);
                }
                continue;
            }
        };
        if shared.closed.load(Ordering::Acquire) {
            break;
        }
        if !peer.ip().is_loopback() {
            refuse(&stream, "only loopback may connect");
            continue;
        }
        let Some(slot) = HandshakeSlot::acquire(shared) else {
            refuse(
                &stream,
                "the bridge already has its most pending handshakes",
            );
            continue;
        };
        let Ok(control) = stream.try_clone() else {
            continue;
        };
        let id = shared.next.fetch_add(1, Ordering::AcqRel);
        {
            let mut waiting = shared.waiting.lock();
            if shared.closed.load(Ordering::Acquire) {
                return;
            }
            if waiting.len() >= MAX_WAITING {
                evict_oldest(&mut waiting);
            }
            waiting.insert(id, (Instant::now() + AUTH_WINDOW, control));
        }
        let serving = Arc::clone(shared);
        let started = crate::counted::thread_under(
            &format!("ardia-plugin-bridge-client-{}", shared.plugin_id),
            crate::counted::token(),
            move || {
                serve(stream, id, &serving, slot);
                serving.waiting.lock().remove(&id);
                let was = serving.clients.lock().remove(&id);
                if was.is_some_and(|client| client.authed) {
                    (serving.events)(BridgeEvent::Disconnected { client: id });
                }
            },
        );
        if started.is_err() {
            shared.waiting.lock().remove(&id);
        }
    }
}

fn register(shared: &Shared, id: u64, client: Client) -> Result<(), &'static str> {
    let mut clients = shared.clients.lock();
    if shared.waiting.lock().remove(&id).is_none() || shared.closed.load(Ordering::Acquire) {
        return Err("the socket was shut while it authenticated");
    }
    if clients.len() >= MAX_CLIENTS {
        ardia_telemetry::counts::count("plugins_v3_bridge_crowded");
        return Err("the bridge already has its most clients");
    }
    clients.insert(id, client);
    Ok(())
}

fn refuse(stream: &TcpStream, why: &str) {
    log::debug!(target: "ardia_app::plugins::v3", "the plugin bridge refused a connection: {why}");
    ardia_telemetry::counts::count("plugins_v3_bridge_refused");
    let _ = stream.shutdown(Shutdown::Both);
}

#[allow(clippy::result_large_err)]
fn serve(stream: TcpStream, id: u64, shared: &Arc<Shared>, slot: HandshakeSlot) {
    let control = match stream.try_clone() {
        Ok(control) => control,
        Err(_) => return,
    };
    let _ = stream.set_write_timeout(Some(AUTH_WINDOW));
    let deadline = Instant::now() + AUTH_WINDOW;
    let open = || Instant::now() < deadline && !shared.closed.load(Ordering::Acquire);
    let port = shared.port;
    let callback = |request: &Request, response: Response| -> Result<Response, ErrorResponse> {
        match handshake_refusal(request, port) {
            None => Ok(response),
            Some(why) => {
                let mut refused = ErrorResponse::new(Some(why.to_owned()));
                *refused.status_mut() = tungstenite::http::StatusCode::FORBIDDEN;
                Err(refused)
            }
        }
    };
    let mut origin = String::new();
    let watched = |request: &Request, response: Response| {
        origin = extension_origin(
            request
                .headers()
                .get("origin")
                .and_then(|value| value.to_str().ok()),
        )
        .unwrap_or_default();
        callback(request, response)
    };
    let Some(mut socket) = handshake(stream, watched, open) else {
        return refuse(&control, "the handshake failed");
    };
    let _ = socket.get_ref().set_read_timeout(Some(READ_WAIT));
    let authed = loop {
        if !open() {
            break false;
        }
        match socket.read() {
            Ok(Message::Text(text)) => {
                let frame: Value = serde_json::from_str(text.as_str()).unwrap_or(Value::Null);
                let token = frame
                    .get("token")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let plugin = frame
                    .get("pluginId")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                break frame.get("type").and_then(Value::as_str) == Some("auth")
                    && same_secret(&shared.token, token)
                    && plugin == shared.plugin_id;
            }
            Ok(Message::Ping(_) | Message::Pong(_)) => continue,
            Err(tungstenite::Error::Io(error))
                if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            _ => break false,
        }
    };
    if !authed {
        let _ = socket.close(None);
        return refuse(&control, "the first frame didn't carry the bridge secret");
    }
    let (outgoing, waiting) = std::sync::mpsc::channel::<String>();
    let queued = Arc::new(AtomicUsize::new(0));
    let Ok(outlet_stream) = control.try_clone() else {
        return;
    };
    let client = Client {
        extension: origin.clone(),
        outlet: Outlet::Socket {
            outgoing,
            queued: Arc::clone(&queued),
            stream: outlet_stream,
        },
        authed: true,
    };
    if let Err(why) = register(shared, id, client) {
        let _ = socket.close(None);
        return refuse(&control, why);
    }
    drop(slot);
    let _ = socket.get_ref().set_write_timeout(Some(AUTH_WINDOW));
    if socket
        .send(Message::text(
            json!({ "type": "ready", "client": id }).to_string(),
        ))
        .is_err()
    {
        return;
    }
    (shared.events)(BridgeEvent::Connected {
        client: id,
        extension: origin,
    });
    loop {
        if shared.closed.load(Ordering::Acquire) {
            let _ = socket.close(None);
            return;
        }
        loop {
            match waiting.try_recv() {
                Ok(text) => {
                    queued.fetch_sub(text.len(), Ordering::AcqRel);
                    if socket.send(Message::text(text)).is_err() {
                        return;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        match socket.read() {
            Ok(Message::Text(text)) => {
                if let Some(event) = incoming(id, text.as_str()) {
                    (shared.events)(event);
                }
            }
            Ok(Message::Close(_)) => return,
            Ok(_) => {}
            Err(tungstenite::Error::Io(error))
                if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(_) => return,
        }
    }
}

pub fn incoming(client: u64, text: &str) -> Option<BridgeEvent> {
    let frame: Value = serde_json::from_str(text).ok()?;
    let kind = frame.get("type").and_then(Value::as_str)?;
    let topic = frame.get("topic").and_then(Value::as_str)?;
    check_topic(topic).ok()?;
    let source = match frame.get("source").and_then(Value::as_str) {
        Some("content") => "content",
        _ => "background",
    };
    let request = match kind {
        "send" => None,
        "request" => Some(frame.get("id").and_then(Value::as_u64)?),
        _ => return None,
    };
    Some(BridgeEvent::Message {
        client,
        topic: topic.to_owned(),
        payload: frame.get("payload").cloned().unwrap_or(Value::Null),
        source: source.to_owned(),
        request,
    })
}
