use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use ardia_shell::{HostModule, Responder, Signature};
use base64::Engine as _;
use parking_lot::Mutex;
use serde_json::{Map, Value, json};

use super::process::decode;
use super::{PluginCtx, STOPPED, number_arg, options_arg, text_arg};

pub const MODULE: &str = "ardia/net";
pub const MAX_BODY_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_OPEN: usize = 64;
pub const MAX_PENDING_DIALS: usize = MAX_OPEN * 2;
pub const MAX_HEADERS: usize = 128;
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);
pub const MAX_TIMEOUT: Duration = Duration::from_secs(600);
pub const SOCKET_POLL: Duration = Duration::from_millis(50);
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(15);
pub const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);
pub const READ_CHUNK: usize = 64 * 1024;
pub const MAX_WS_SEND_QUEUE_BYTES: usize = 4 * 1024 * 1024;
pub const WS_MESSAGE_OVERHEAD: usize = 64;
pub const WS_WRITE_BUFFER_BYTES: usize = 256 * 1024;
pub const MAX_WS_WRITE_BUFFER_BYTES: usize = 1024 * 1024;
pub const MAX_WS_MESSAGE_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_WS_SEND_MESSAGE_BYTES: usize = 512 * 1024;
pub const WS_MESSAGE_TOO_BIG: &str = "WebSocket messages can be at most 512 KB";
pub const WS_CLOSED: &str = "the WebSocket was closed";

type StreamParts = (
    Box<dyn Read + Send>,
    Box<dyn Write + Send>,
    Box<dyn Fn() + Send>,
);

enum Outgoing {
    Text(String),
    Binary(Vec<u8>),
    Close,
}

impl Outgoing {
    fn charge(&self) -> usize {
        let len = match self {
            Outgoing::Text(text) => text.len(),
            Outgoing::Binary(bytes) => bytes.len(),
            Outgoing::Close => return 0,
        };
        len.saturating_add(WS_MESSAGE_OVERHEAD)
    }
}

#[derive(Default)]
struct SocketControl {
    stream: Mutex<Option<TcpStream>>,
    canceled: AtomicBool,
    closing: AtomicBool,
    close_deadline: Mutex<Option<Instant>>,
}

type Control = Arc<SocketControl>;

enum Handle {
    Fetch(futures::channel::oneshot::Sender<()>),
    Socket {
        outgoing: Sender<Outgoing>,
        queued: Arc<AtomicUsize>,
        control: Control,
        ready: Arc<AtomicBool>,
    },
    Stream {
        writer: Arc<Mutex<Box<dyn Write + Send>>>,
        stop: Arc<AtomicBool>,
        shutdown: Box<dyn Fn() + Send>,
    },
}

#[derive(Default)]
struct Open {
    next: AtomicU64,
    live: Mutex<HashMap<u64, Handle>>,
    dials: Arc<AtomicUsize>,
}

impl Open {
    fn add(&self, handle: Handle) -> Result<u64, String> {
        let mut live = self.live.lock();
        if live.len() >= MAX_OPEN {
            return Err(format!(
                "a plugin keeps at most {MAX_OPEN} connections open"
            ));
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        live.insert(id, handle);
        Ok(id)
    }

    fn reserve(&self) -> u64 {
        self.next.fetch_add(1, Ordering::Relaxed) + 1
    }

    fn insert(&self, id: u64, handle: Handle) -> Result<(), String> {
        let mut live = self.live.lock();
        if live.len() >= MAX_OPEN {
            return Err(format!(
                "a plugin keeps at most {MAX_OPEN} connections open"
            ));
        }
        live.insert(id, handle);
        Ok(())
    }

    fn remove(&self, id: u64) -> Option<Handle> {
        self.live.lock().remove(&id)
    }

    fn holds(&self, id: u64) -> bool {
        self.live.lock().contains_key(&id)
    }

    fn close_one(&self, id: u64) -> bool {
        self.close_one_within(id, CLOSE_TIMEOUT)
    }

    fn close_one_within(&self, id: u64, timeout: Duration) -> bool {
        let mut live = self.live.lock();
        if let Some(Handle::Socket {
            outgoing,
            control,
            ready,
            ..
        }) = live.get(&id)
        {
            if control.closing.swap(true, Ordering::AcqRel) {
                return false;
            }
            *control.close_deadline.lock() = Some(Instant::now() + timeout);
            let _ = outgoing.send(Outgoing::Close);
            if !ready.load(Ordering::Acquire) {
                cut(control);
            }
            return true;
        }
        let Some(handle) = live.remove(&id) else {
            return false;
        };
        drop(live);
        close(handle, false);
        true
    }

    fn close_all(&self) -> usize {
        let all: Vec<Handle> = self.live.lock().drain().map(|(_, handle)| handle).collect();
        let count = all.len();
        for handle in all {
            close(handle, true);
        }
        count
    }
}

fn cut(control: &Control) {
    control.canceled.store(true, Ordering::Release);
    if let Some(stream) = control.stream.lock().as_ref() {
        let _ = stream.shutdown(Shutdown::Both);
    }
}

fn close(handle: Handle, now: bool) {
    match handle {
        Handle::Fetch(abort) => {
            let _ = abort.send(());
        }
        Handle::Socket {
            outgoing,
            control,
            ready,
            ..
        } => {
            control.closing.store(true, Ordering::Release);
            let _ = outgoing.send(Outgoing::Close);
            if now || !ready.load(Ordering::Acquire) {
                cut(&control);
            }
        }
        Handle::Stream { stop, shutdown, .. } => {
            stop.store(true, Ordering::Release);
            shutdown();
        }
    }
}

fn time_left(deadline: Instant) -> Result<Duration, String> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|left| !left.is_zero())
        .ok_or_else(|| "connecting timed out".to_owned())
}

enum Waited<T> {
    Got(T),
    TimedOut,
    Canceled,
}

fn wait_for<T>(
    answer: &std::sync::mpsc::Receiver<T>,
    deadline: Instant,
    canceled: &dyn Fn() -> bool,
) -> Waited<T> {
    loop {
        if canceled() {
            return Waited::Canceled;
        }
        let Ok(left) = time_left(deadline) else {
            return Waited::TimedOut;
        };
        match answer.recv_timeout(left.min(SOCKET_POLL)) {
            Ok(value) => return Waited::Got(value),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Waited::TimedOut,
        }
    }
}

struct DialSlot(Arc<AtomicUsize>);

impl Drop for DialSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

fn claim_dial_slot(in_flight: &Arc<AtomicUsize>) -> Result<DialSlot, String> {
    in_flight
        .try_update(Ordering::AcqRel, Ordering::Acquire, |current| {
            (current < MAX_PENDING_DIALS).then_some(current + 1)
        })
        .map_err(|_| "too many network connections are still starting".to_owned())?;
    Ok(DialSlot(Arc::clone(in_flight)))
}

fn resolve(
    host: &str,
    port: u16,
    deadline: Instant,
    in_flight: &Arc<AtomicUsize>,
    canceled: &dyn Fn() -> bool,
) -> Result<Vec<SocketAddr>, String> {
    if canceled() {
        return Err(WS_CLOSED.into());
    }
    let slot = claim_dial_slot(in_flight)?;
    let (found, answer) = std::sync::mpsc::sync_channel(1);
    let name = host.to_owned();
    crate::counted::thread_under("ardia-plugin-resolve", crate::counted::token(), move || {
        let _slot = slot;
        let addresses = (name.as_str(), port)
            .to_socket_addrs()
            .map(Iterator::collect::<Vec<SocketAddr>>);
        let _ = found.send(addresses);
    })
    .map_err(|error| format!("couldn't find {host} ({error})"))?;
    match wait_for(&answer, deadline, canceled) {
        Waited::Got(Ok(addresses)) => Ok(addresses),
        Waited::Got(Err(error)) => Err(format!("couldn't find {host} ({error})")),
        Waited::TimedOut => Err(format!("couldn't find {host} in time")),
        Waited::Canceled => Err(WS_CLOSED.into()),
    }
}

fn connect_one(
    address: SocketAddr,
    deadline: Instant,
    in_flight: &Arc<AtomicUsize>,
    canceled: &dyn Fn() -> bool,
) -> Result<std::io::Result<TcpStream>, String> {
    let budget = time_left(deadline)?;
    let slot = claim_dial_slot(in_flight)?;
    let (connected, answer) = std::sync::mpsc::sync_channel(1);
    crate::counted::thread_under("ardia-plugin-dial", crate::counted::token(), move || {
        let _slot = slot;
        let _ = connected.send(TcpStream::connect_timeout(&address, budget));
    })
    .map_err(|error| format!("couldn't connect ({error})"))?;
    match wait_for(&answer, deadline, canceled) {
        Waited::Got(outcome) => Ok(outcome),
        Waited::TimedOut => Err("connecting timed out".to_owned()),
        Waited::Canceled => Err(WS_CLOSED.into()),
    }
}

fn dial(
    host: &str,
    port: u16,
    deadline: Instant,
    in_flight: &Arc<AtomicUsize>,
    canceled: &dyn Fn() -> bool,
) -> Result<TcpStream, String> {
    let addresses = resolve(host, port, deadline, in_flight, canceled)?;
    let mut last = None;
    for address in addresses {
        if canceled() {
            return Err(WS_CLOSED.into());
        }
        match connect_one(address, deadline, in_flight, canceled)? {
            Ok(stream) => {
                if canceled() {
                    let _ = stream.shutdown(Shutdown::Both);
                    return Err(WS_CLOSED.into());
                }
                stream
                    .set_write_timeout(Some(WRITE_TIMEOUT))
                    .map_err(|error| error.to_string())?;
                return Ok(stream);
            }
            Err(error) => last = Some(error),
        }
    }
    Err(match last {
        Some(error) => format!("couldn't connect ({error})"),
        None => format!("couldn't find {host}"),
    })
}

struct FetchInit {
    method: String,
    headers: Vec<(String, String)>,
    body: Option<Vec<u8>>,
    timeout: Duration,
    stream: bool,
}

fn fetch_init(options: &Map<String, Value>) -> Result<FetchInit, String> {
    let method = options
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or("GET")
        .to_ascii_uppercase();
    if method.is_empty() || method.len() > 16 || !method.chars().all(|c| c.is_ascii_alphabetic()) {
        return Err("method must be an HTTP method like GET or POST".into());
    }
    let headers = header_list(options.get("headers"))?;
    let body = match (options.get("body"), options.get("bodyBase64")) {
        (Some(Value::String(text)), _) => Some(text.as_bytes().to_vec()),
        (_, Some(Value::String(encoded))) => Some(
            base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .map_err(|_| "bodyBase64 isn't base64")?,
        ),
        (None | Some(Value::Null), None | Some(Value::Null)) => None,
        _ => return Err("body must be a string".into()),
    };
    let timeout = match options.get("timeoutMs").and_then(Value::as_u64) {
        Some(ms) => Duration::from_millis(ms).min(MAX_TIMEOUT),
        None => DEFAULT_TIMEOUT,
    };
    Ok(FetchInit {
        method,
        headers,
        body,
        timeout,
        stream: options
            .get("stream")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

fn header_list(value: Option<&Value>) -> Result<Vec<(String, String)>, String> {
    match value {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Object(map)) if map.len() <= MAX_HEADERS => map
            .iter()
            .map(|(name, value)| {
                let value = value.as_str().ok_or("header values must be strings")?;
                if name.is_empty()
                    || name.contains(['\r', '\n', ':'])
                    || value.contains(['\r', '\n'])
                {
                    return Err("headers can't hold line breaks".to_owned());
                }
                Ok((name.clone(), value.to_owned()))
            })
            .collect(),
        Some(_) => Err(format!(
            "headers must be an object of at most {MAX_HEADERS}"
        )),
    }
}

fn checked_url(raw: &str, schemes: &[&str]) -> Result<url::Url, String> {
    let url = url::Url::parse(raw).map_err(|_| format!("{raw:?} isn't a URL"))?;
    if !schemes.contains(&url.scheme()) {
        return Err(format!("only {} URLs are allowed here", schemes.join(", ")));
    }
    Ok(url)
}

fn header_map(headers: &reqwest::header::HeaderMap) -> Value {
    let mut out = Map::new();
    for (name, value) in headers {
        let Ok(value) = value.to_str() else {
            continue;
        };
        match out.get_mut(name.as_str()) {
            Some(Value::String(joined)) => {
                joined.push_str(", ");
                joined.push_str(value);
            }
            _ => {
                out.insert(name.as_str().to_owned(), Value::String(value.to_owned()));
            }
        }
    }
    Value::Object(out)
}

fn describe(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        "the request timed out".into()
    } else if error.is_connect() {
        "the server couldn't be reached".into()
    } else {
        format!("the request failed ({error})")
    }
}

fn run_fetch(
    ctx: &Arc<PluginCtx>,
    open: &Arc<Open>,
    url: url::Url,
    init: FetchInit,
    responder: Responder,
) {
    let id = open.reserve();
    let (abort_tx, mut abort_rx) = futures::channel::oneshot::channel::<()>();
    if let Err(problem) = open.insert(id, Handle::Fetch(abort_tx)) {
        return responder.reject(problem);
    }
    let kept = Arc::clone(open);
    ctx.audit.record("net", &format!("{} {url}", init.method));
    let started = ctx.spawn_thread("fetch", move |ctx| {
        let mut responder = Some(responder);
        let outcome = (|| -> Result<(), String> {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|error| format!("the request couldn't be made ({error})"))?;
            let client = reqwest::Client::builder()
                .use_rustls_tls()
                .timeout(init.timeout)
                .build()
                .map_err(|error| format!("the request couldn't be made ({error})"))?;
            let method = reqwest::Method::from_bytes(init.method.as_bytes())
                .map_err(|_| "the method isn't valid".to_owned())?;
            let mut request = client.request(method, url);
            for (name, value) in &init.headers {
                request = request.header(name.as_str(), value.as_str());
            }
            if let Some(body) = init.body {
                request = request.body(body);
            }
            runtime.block_on(async {
                let sent = futures::future::select(Box::pin(request.send()), &mut abort_rx).await;
                let mut response = match sent {
                    futures::future::Either::Left((Ok(response), _)) => response,
                    futures::future::Either::Left((Err(error), _)) => return Err(describe(&error)),
                    futures::future::Either::Right(_) => {
                        return Err("the request was aborted".into());
                    }
                };
                let status = response.status().as_u16();
                let headers = header_map(response.headers());
                if init.stream
                    && let Some(responder) = responder.take()
                {
                    responder.resolve(json!({ "id": id, "status": status, "headers": headers }));
                }
                let mut carry = Vec::new();
                let mut body = Vec::new();
                loop {
                    let next =
                        futures::future::select(Box::pin(response.chunk()), &mut abort_rx).await;
                    let chunk = match next {
                        futures::future::Either::Left((Ok(Some(chunk)), _)) => chunk,
                        futures::future::Either::Left((Ok(None), _)) => break,
                        futures::future::Either::Left((Err(error), _)) => {
                            return Err(describe(&error));
                        }
                        futures::future::Either::Right(_) => {
                            return Err("the request was aborted".into());
                        }
                    };
                    if init.stream {
                        let data = decode(&mut carry, &chunk);
                        if !data.is_empty()
                            && !ctx.emit_waiting(
                                MODULE,
                                "chunk",
                                &json!({ "id": id, "data": data }),
                                &|| kept.holds(id),
                            )
                        {
                            return Err(STOPPED.into());
                        }
                    } else {
                        body.extend_from_slice(&chunk);
                        if body.len() > MAX_BODY_BYTES {
                            return Err(format!(
                                "the answer is over {} MB",
                                MAX_BODY_BYTES / 1024 / 1024
                            ));
                        }
                    }
                }
                if let Some(responder) = responder.take() {
                    responder.resolve(json!({
                        "status": status,
                        "headers": headers,
                        "body": String::from_utf8_lossy(&body),
                    }));
                }
                Ok(())
            })
        })();
        kept.remove(id);
        match (responder, outcome) {
            (Some(responder), Err(problem)) => responder.reject(problem),
            (Some(responder), Ok(())) => responder.reject("the request ended without an answer"),
            (None, outcome) if init.stream => {
                ctx.emit_waiting(
                    MODULE,
                    "end",
                    &json!({ "id": id, "error": outcome.err() }),
                    &|| true,
                );
            }
            (None, _) => {}
        }
    });
    if !started {
        open.remove(id);
    }
}

fn tls_config() -> Result<Arc<rustls::ClientConfig>, String> {
    let mut roots = rustls::RootCertStore::empty();
    for cert in rustls_native_certs::load_native_certs().certs {
        let _ = roots.add(cert);
    }
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|error| error.to_string())?
    .with_root_certificates(roots)
    .with_no_client_auth();
    Ok(Arc::new(config))
}

trait Duplex: Read + Write + Send {}
impl<T: Read + Write + Send> Duplex for T {}

const BLOCKED_READ: u8 = 1;
const BLOCKED_WRITE: u8 = 2;

struct GuardedTcp {
    tcp: TcpStream,
    shared: Control,
    blocked: Arc<AtomicU8>,
}

impl GuardedTcp {
    fn check(&self) -> std::io::Result<()> {
        if self.shared.canceled.load(Ordering::Acquire) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::ConnectionAborted,
                WS_CLOSED,
            ));
        }
        if let Some(deadline) = *self.shared.close_deadline.lock()
            && Instant::now() >= deadline
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::ConnectionAborted,
                WS_CLOSED,
            ));
        }
        Ok(())
    }
}

impl Read for GuardedTcp {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.check()?;
        let outcome = self.tcp.read(buf);
        if let Err(ref error) = outcome
            && error.kind() == std::io::ErrorKind::WouldBlock
        {
            self.blocked.fetch_or(BLOCKED_READ, Ordering::AcqRel);
        }
        outcome
    }
}

impl Write for GuardedTcp {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.check()?;
        let outcome = self.tcp.write(buf);
        if let Err(ref error) = outcome
            && error.kind() == std::io::ErrorKind::WouldBlock
        {
            self.blocked.fetch_or(BLOCKED_WRITE, Ordering::AcqRel);
        }
        outcome
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.check()?;
        let outcome = self.tcp.flush();
        if let Err(ref error) = outcome
            && error.kind() == std::io::ErrorKind::WouldBlock
        {
            self.blocked.fetch_or(BLOCKED_WRITE, Ordering::AcqRel);
        }
        outcome
    }
}

struct Deadlined {
    inner: Box<dyn Duplex>,
    #[cfg(unix)]
    control: TcpStream,
    shared: Control,
    blocked: Arc<AtomicU8>,
    deadline: Option<Instant>,
    #[cfg(test)]
    handshake_waits: Arc<AtomicUsize>,
}

impl Deadlined {
    fn check_handshake(&self, deadline: Instant) -> std::io::Result<Duration> {
        if self.shared.canceled.load(Ordering::Acquire) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::ConnectionAborted,
                WS_CLOSED,
            ));
        }
        time_left(deadline)
            .map_err(|problem| std::io::Error::new(std::io::ErrorKind::TimedOut, problem))
    }

    fn settle(&mut self) {
        self.deadline = None;
    }

    #[cfg(unix)]
    fn wait_io(&self, timeout: Duration, want_write: bool) {
        self.wait_io_events(timeout, true, want_write);
    }

    #[cfg(unix)]
    fn wait_io_events(&self, timeout: Duration, want_read: bool, want_write: bool) {
        use std::os::fd::AsRawFd as _;
        let events = (if want_read { libc::POLLIN } else { 0 })
            | (if want_write { libc::POLLOUT } else { 0 });
        let mut fds = [libc::pollfd {
            fd: self.control.as_raw_fd(),
            events,
            revents: 0,
        }];
        let ms = timeout.as_millis().clamp(1, i32::MAX as u128) as libc::c_int;
        unsafe {
            libc::poll(fds.as_mut_ptr(), 1, ms);
        }
    }

    fn wait_handshake(&self, left: Duration, want_read: bool, want_write: bool) {
        #[cfg(test)]
        self.handshake_waits.fetch_add(1, Ordering::Relaxed);
        #[cfg(unix)]
        {
            self.wait_io_events(left.min(SOCKET_POLL), want_read, want_write);
        }
        #[cfg(not(unix))]
        {
            let _ = (want_read, want_write);
            std::thread::park_timeout(left.min(Duration::from_millis(10)));
        }
    }

    fn wait_blocked(&self, left: Duration, mask: u8, default_read: bool, default_write: bool) {
        let (want_read, want_write) = if mask != 0 {
            ((mask & BLOCKED_READ) != 0, (mask & BLOCKED_WRITE) != 0)
        } else {
            (default_read, default_write)
        };
        self.wait_handshake(left, want_read, want_write);
    }
}

impl Read for Deadlined {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let Some(deadline) = self.deadline else {
            return self.inner.read(buf);
        };
        loop {
            let left = self.check_handshake(deadline)?;
            self.blocked.store(0, Ordering::Release);
            match self.inner.read(buf) {
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock
                            | std::io::ErrorKind::TimedOut
                            | std::io::ErrorKind::Interrupted
                    ) =>
                {
                    let mask = self.blocked.swap(0, Ordering::AcqRel);
                    self.wait_blocked(left, mask, true, false);
                }
                other => return other,
            }
        }
    }
}

impl Write for Deadlined {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.shared.canceled.load(Ordering::Acquire) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::ConnectionAborted,
                WS_CLOSED,
            ));
        }
        let Some(deadline) = self.deadline else {
            return self.inner.write(buf);
        };
        loop {
            let left = self.check_handshake(deadline)?;
            self.blocked.store(0, Ordering::Release);
            match self.inner.write(buf) {
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock
                            | std::io::ErrorKind::TimedOut
                            | std::io::ErrorKind::Interrupted
                    ) =>
                {
                    let mask = self.blocked.swap(0, Ordering::AcqRel);
                    self.wait_blocked(left, mask, false, true);
                }
                other => return other,
            }
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if self.shared.canceled.load(Ordering::Acquire) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::ConnectionAborted,
                WS_CLOSED,
            ));
        }
        let Some(deadline) = self.deadline else {
            return self.inner.flush();
        };
        loop {
            let left = self.check_handshake(deadline)?;
            self.blocked.store(0, Ordering::Release);
            match self.inner.flush() {
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock
                            | std::io::ErrorKind::TimedOut
                            | std::io::ErrorKind::Interrupted
                    ) =>
                {
                    let mask = self.blocked.swap(0, Ordering::AcqRel);
                    self.wait_blocked(left, mask, false, true);
                }
                other => return other,
            }
        }
    }
}

type Socket = tungstenite::WebSocket<Deadlined>;

fn socket_config() -> tungstenite::protocol::WebSocketConfig {
    tungstenite::protocol::WebSocketConfig::default()
        .write_buffer_size(WS_WRITE_BUFFER_BYTES)
        .max_write_buffer_size(MAX_WS_WRITE_BUFFER_BYTES)
        .max_message_size(Some(MAX_WS_MESSAGE_BYTES))
        .max_frame_size(Some(MAX_WS_MESSAGE_BYTES))
}

fn connect_socket(
    url: &url::Url,
    headers: &[(String, String)],
    shared: &Control,
    in_flight: &Arc<AtomicUsize>,
    still_open: &dyn Fn() -> bool,
    deadline: Instant,
) -> Result<Socket, String> {
    use tungstenite::client::IntoClientRequest as _;
    let host = url.host_str().ok_or("the URL has no host")?.to_owned();
    let port = url.port_or_known_default().unwrap_or(443);
    let canceled = || !still_open() || shared.canceled.load(Ordering::Acquire);
    let tcp = dial(&host, port, deadline, in_flight, &canceled)?;
    tcp.set_nodelay(true).ok();
    tcp.set_nonblocking(true)
        .map_err(|error| error.to_string())?;
    #[cfg(unix)]
    let control = tcp.try_clone().map_err(|error| error.to_string())?;
    *shared.stream.lock() = Some(tcp.try_clone().map_err(|error| error.to_string())?);
    if canceled() {
        let _ = tcp.shutdown(Shutdown::Both);
        return Err(WS_CLOSED.into());
    }
    let blocked = Arc::new(AtomicU8::new(0));
    let guarded = GuardedTcp {
        tcp,
        shared: Arc::clone(shared),
        blocked: Arc::clone(&blocked),
    };
    let inner: Box<dyn Duplex> = if url.scheme() == "wss" {
        let name = rustls::pki_types::ServerName::try_from(host)
            .map_err(|_| "the host name isn't valid for TLS".to_owned())?;
        let connection = rustls::ClientConnection::new(tls_config()?, name)
            .map_err(|error| format!("TLS failed ({error})"))?;
        Box::new(rustls::StreamOwned::new(connection, guarded))
    } else {
        Box::new(guarded)
    };
    let stream = Deadlined {
        inner,
        #[cfg(unix)]
        control,
        shared: Arc::clone(shared),
        blocked,
        deadline: Some(deadline),
        #[cfg(test)]
        handshake_waits: Arc::new(AtomicUsize::new(0)),
    };
    let mut request = url
        .as_str()
        .into_client_request()
        .map_err(|error| format!("the request isn't valid ({error})"))?;
    for (name, value) in headers {
        let name = tungstenite::http::HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| format!("{name:?} isn't a header name"))?;
        let value = tungstenite::http::HeaderValue::from_str(value)
            .map_err(|_| "a header value isn't valid".to_owned())?;
        request.headers_mut().insert(name, value);
    }
    let (mut socket, _) =
        tungstenite::client::client_with_config(request, stream, Some(socket_config()))
            .map_err(|error| format!("the WebSocket handshake failed ({error})"))?;
    socket.get_mut().settle();
    Ok(socket)
}

fn transient(error: &tungstenite::Error) -> bool {
    matches!(
        error,
        tungstenite::Error::Io(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
            )
    )
}

type Pending = Option<(tungstenite::Message, usize)>;

#[derive(Default)]
struct Outbox {
    pending: Pending,
    needs_flush: bool,
    buffered: Option<Outgoing>,
}

fn close_or_error(control: &SocketControl, id: u64, error: &tungstenite::Error) -> Value {
    if control.closing.load(Ordering::Acquire) || control.canceled.load(Ordering::Acquire) {
        json!({ "id": id, "code": 1000 })
    } else {
        json!({ "id": id, "error": error.to_string() })
    }
}

fn send_outgoing<S: Read + Write>(
    socket: &mut tungstenite::WebSocket<S>,
    id: u64,
    outgoing: &Receiver<Outgoing>,
    queued: &AtomicUsize,
    outbox: &mut Outbox,
    control: &SocketControl,
) -> Option<Value> {
    use tungstenite::Message;
    let mut flushed_for_it = false;
    loop {
        if control.closing.load(Ordering::Acquire) {
            let deadline = *control
                .close_deadline
                .lock()
                .get_or_insert_with(|| Instant::now() + CLOSE_TIMEOUT);
            if let Some((_, charge)) = outbox.pending.take() {
                queued.fetch_sub(charge, Ordering::AcqRel);
            }
            if Instant::now() >= deadline {
                return Some(json!({ "id": id, "code": 1000 }));
            }
            let _ = socket.close(None);
            return match socket.flush() {
                Ok(()) => {
                    outbox.needs_flush = false;
                    Some(json!({ "id": id, "code": 1000 }))
                }
                Err(error) if transient(&error) => {
                    (Instant::now() >= deadline).then(|| json!({ "id": id, "code": 1000 }))
                }
                Err(_) => Some(json!({ "id": id, "code": 1000 })),
            };
        }
        let (message, charge) = match outbox.pending.take() {
            Some(waiting) => waiting,
            None => {
                let next = match outbox.buffered.take() {
                    Some(waiting) => Ok(waiting),
                    None => outgoing.try_recv(),
                };
                let charge = next.as_ref().map_or(0, Outgoing::charge);
                match next {
                    Ok(Outgoing::Text(text)) => (Message::text(text), charge),
                    Ok(Outgoing::Binary(bytes)) => (Message::binary(bytes), charge),
                    Ok(Outgoing::Close) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        let _ = socket.close(None);
                        let _ = socket.flush();
                        outbox.needs_flush = false;
                        return Some(json!({ "id": id, "code": 1000 }));
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        if outbox.needs_flush {
                            match socket.flush() {
                                Ok(()) => outbox.needs_flush = false,
                                Err(error) if transient(&error) => {}
                                Err(error) => {
                                    let _ = socket.close(None);
                                    return Some(close_or_error(control, id, &error));
                                }
                            }
                        }
                        return None;
                    }
                }
            }
        };
        match socket.send(message) {
            Ok(()) => {
                flushed_for_it = false;
                outbox.needs_flush = false;
                queued.fetch_sub(charge, Ordering::AcqRel);
            }
            Err(tungstenite::Error::WriteBufferFull(message)) => {
                outbox.pending = Some((*message, charge));
                outbox.needs_flush = true;
                match socket.flush() {
                    Ok(()) if !flushed_for_it => {
                        outbox.needs_flush = false;
                        flushed_for_it = true;
                    }
                    Ok(()) => {
                        let _ = socket.close(None);
                        return Some(
                            json!({ "id": id, "error": "a WebSocket message didn't fit its write buffer" }),
                        );
                    }
                    Err(error) if transient(&error) => return None,
                    Err(error) => {
                        let _ = socket.close(None);
                        return Some(close_or_error(control, id, &error));
                    }
                }
            }
            Err(error) if transient(&error) => {
                flushed_for_it = false;
                outbox.needs_flush = true;
                queued.fetch_sub(charge, Ordering::AcqRel);
            }
            Err(error) => {
                let _ = socket.close(None);
                return Some(close_or_error(control, id, &error));
            }
        }
    }
}

#[cfg(unix)]
fn wait_pump(
    socket: &Socket,
    _outgoing: &Receiver<Outgoing>,
    _outbox: &mut Outbox,
    timeout: Duration,
    want_write: bool,
) {
    socket.get_ref().wait_io(timeout, want_write);
}

#[cfg(any(not(unix), test))]
fn wait_outgoing_slice(
    outgoing: &Receiver<Outgoing>,
    outbox: &mut Outbox,
    timeout: Duration,
    want_write: bool,
) {
    let slice = if want_write {
        timeout.min(Duration::from_millis(10))
    } else {
        timeout
    };
    if outbox.buffered.is_some() {
        std::thread::park_timeout(slice);
        return;
    }
    match outgoing.recv_timeout(slice) {
        Ok(next) => outbox.buffered = Some(next),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            outbox.buffered = Some(Outgoing::Close);
        }
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
    }
}

#[cfg(not(unix))]
fn wait_pump(
    _socket: &Socket,
    outgoing: &Receiver<Outgoing>,
    outbox: &mut Outbox,
    timeout: Duration,
    want_write: bool,
) {
    wait_outgoing_slice(outgoing, outbox, timeout, want_write);
}

fn run_socket_pump(
    id: u64,
    mut socket: Socket,
    outgoing: &Receiver<Outgoing>,
    queued: &AtomicUsize,
    control: &Control,
    alive: &dyn Fn() -> bool,
    on_message: &dyn Fn(&Value),
) -> Value {
    use tungstenite::Message;
    let mut outbox = Outbox::default();
    loop {
        if !alive() {
            let _ = socket.close(None);
            return json!({ "id": id, "error": STOPPED });
        }
        if control.canceled.load(Ordering::Acquire) {
            return json!({ "id": id, "code": 1000 });
        }
        let close_deadline = if control.closing.load(Ordering::Acquire) {
            let deadline = *control
                .close_deadline
                .lock()
                .get_or_insert_with(|| Instant::now() + CLOSE_TIMEOUT);
            if Instant::now() >= deadline {
                return json!({ "id": id, "code": 1000 });
            }
            Some(deadline)
        } else {
            None
        };
        if let Some(closed) = send_outgoing(&mut socket, id, outgoing, queued, &mut outbox, control)
        {
            return closed;
        }
        match socket.read() {
            Ok(Message::Text(text)) => {
                on_message(&json!({ "id": id, "data": text.as_str(), "binary": false }));
            }
            Ok(Message::Binary(bytes)) => {
                let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
                on_message(&json!({ "id": id, "data": data, "binary": true }));
            }
            Ok(Message::Close(frame)) => {
                return match frame {
                    Some(frame) => json!({
                        "id": id,
                        "code": u16::from(frame.code),
                        "reason": frame.reason.as_str(),
                    }),
                    None => json!({ "id": id }),
                };
            }
            Ok(_) => {}
            Err(error) if transient(&error) => {
                let wait = match close_deadline {
                    Some(deadline) => match deadline.checked_duration_since(Instant::now()) {
                        Some(left) if !left.is_zero() => left.min(SOCKET_POLL),
                        _ => return json!({ "id": id, "code": 1000 }),
                    },
                    None => SOCKET_POLL,
                };
                let want_write = outbox.pending.is_some()
                    || outbox.needs_flush
                    || control.closing.load(Ordering::Acquire);
                wait_pump(&socket, outgoing, &mut outbox, wait, want_write);
            }
            Err(tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed) => {
                return json!({ "id": id });
            }
            Err(_) if control.closing.load(Ordering::Acquire) => {
                return json!({ "id": id, "code": 1000 });
            }
            Err(error) => return json!({ "id": id, "error": error.to_string() }),
        }
    }
}

fn pump_socket(
    ctx: &Arc<PluginCtx>,
    id: u64,
    socket: Socket,
    outgoing: &Receiver<Outgoing>,
    queued: &AtomicUsize,
    control: &Control,
    still_open: &dyn Fn() -> bool,
) -> Value {
    run_socket_pump(
        id,
        socket,
        outgoing,
        queued,
        control,
        &|| ctx.alive(),
        &|payload| {
            ctx.emit_waiting(MODULE, "message", payload, still_open);
        },
    )
}

fn open_socket(ctx: &Arc<PluginCtx>, open: &Arc<Open>, args: &[Value], responder: Responder) {
    let url = match text_arg(args, 0, "url").and_then(|raw| checked_url(&raw, &["ws", "wss"])) {
        Ok(url) => url,
        Err(problem) => return responder.reject(problem),
    };
    let headers = match header_list(options_arg(args, 1).get("headers")) {
        Ok(headers) => headers,
        Err(problem) => return responder.reject(problem),
    };
    let (tx, rx) = channel();
    let id = open.reserve();
    let queued = Arc::new(AtomicUsize::new(0));
    let control: Control = Arc::default();
    let ready = Arc::new(AtomicBool::new(false));
    let handle = Handle::Socket {
        outgoing: tx,
        queued: Arc::clone(&queued),
        control: Arc::clone(&control),
        ready: Arc::clone(&ready),
    };
    if let Err(problem) = open.insert(id, handle) {
        return responder.reject(problem);
    }
    let kept = Arc::clone(open);
    let started = ctx.spawn_thread("websocket", move |ctx| {
        let still_open =
            || ctx.alive() && kept.holds(id) && !control.closing.load(Ordering::Acquire);
        let deadline = Instant::now() + HANDSHAKE_TIMEOUT;
        let socket =
            match connect_socket(&url, &headers, &control, &kept.dials, &still_open, deadline) {
                Ok(socket) => socket,
                Err(problem) => {
                    kept.remove(id);
                    return responder.reject(problem);
                }
            };
        ready.store(true, Ordering::Release);
        responder.resolve(json!({ "id": id }));
        let closed = pump_socket(&ctx, id, socket, &rx, &queued, &control, &still_open);
        kept.remove(id);
        cut(&control);
        ctx.emit_waiting(MODULE, "closed", &closed, &|| true);
    });
    if !started {
        open.remove(id);
    }
}

fn open_stream(ctx: &Arc<PluginCtx>, open: &Arc<Open>, args: &[Value]) -> Result<Value, String> {
    let options = options_arg(args, 0);
    let (reader, writer, shutdown): StreamParts = match (
        options.get("path").and_then(Value::as_str),
        options.get("host").and_then(Value::as_str),
    ) {
        (Some(path), _) => unix_stream(
            path,
            ctx.storage_dir.parent().and_then(std::path::Path::parent),
            Instant::now() + CONNECT_TIMEOUT,
            &|| !ctx.alive(),
        )?,
        (None, Some(host)) => {
            let port = options
                .get("port")
                .and_then(Value::as_u64)
                .filter(|port| (1..=65535).contains(port))
                .ok_or("port must be 1 to 65535")? as u16;
            let stream = dial(
                host,
                port,
                Instant::now() + CONNECT_TIMEOUT,
                &open.dials,
                &|| !ctx.alive(),
            )?;
            stream.set_read_timeout(Some(SOCKET_POLL)).ok();
            let writer = stream.try_clone().map_err(|error| error.to_string())?;
            let control = stream.try_clone().map_err(|error| error.to_string())?;
            (
                Box::new(stream),
                Box::new(writer),
                Box::new(move || {
                    let _ = control.shutdown(std::net::Shutdown::Both);
                }),
            )
        }
        (None, None) => return Err("connect needs { host, port } or { path }".into()),
    };
    let stop = Arc::new(AtomicBool::new(false));
    let id = open.add(Handle::Stream {
        writer: Arc::new(Mutex::new(writer)),
        stop: Arc::clone(&stop),
        shutdown,
    })?;
    let kept = Arc::clone(open);
    let base64_mode = options.get("encoding").and_then(Value::as_str) == Some("base64");
    let started = ctx.spawn_thread("socket", move |ctx| {
        let mut reader = reader;
        let mut buffer = vec![0u8; READ_CHUNK];
        let mut carry = Vec::new();
        while !stop.load(Ordering::Acquire) && ctx.alive() {
            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => {
                    let data = if base64_mode {
                        base64::engine::general_purpose::STANDARD.encode(&buffer[..read])
                    } else {
                        decode(&mut carry, &buffer[..read])
                    };
                    let flowing = || !stop.load(Ordering::Acquire);
                    if !ctx.emit_waiting(
                        MODULE,
                        "data",
                        &json!({ "id": id, "data": data }),
                        &flowing,
                    ) {
                        break;
                    }
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock
                            | std::io::ErrorKind::TimedOut
                            | std::io::ErrorKind::Interrupted
                    ) => {}
                Err(_) => break,
            }
        }
        if let Some(handle) = kept.remove(id) {
            close(handle, true);
        }
        ctx.emit_waiting(MODULE, "closed", &json!({ "id": id }), &|| true);
    });
    if !started {
        if let Some(handle) = open.remove(id) {
            close(handle, true);
        }
        return Err(STOPPED.into());
    }
    Ok(json!({ "id": id }))
}

fn resolved_socket_path(path: &std::path::Path) -> std::path::PathBuf {
    if let Ok(real) = std::fs::canonicalize(path) {
        return real;
    }
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name())
        && let Ok(real_parent) = std::fs::canonicalize(parent)
    {
        return real_parent.join(name);
    }
    path.to_path_buf()
}

fn validated_unix_socket_path(path: &str) -> Result<std::path::PathBuf, String> {
    if path.is_empty() || path.contains('\0') {
        return Err("socket path isn't valid".into());
    }
    Ok(resolved_socket_path(std::path::Path::new(path)))
}

pub fn unix_socket_refusal(path: &str, _data_dir: Option<&std::path::Path>) -> Option<String> {
    validated_unix_socket_path(path).err()
}

#[cfg(unix)]
fn unix_sockaddr(path: &std::path::Path) -> Result<(libc::sockaddr_un, libc::socklen_t), String> {
    use std::os::unix::ffi::OsStrExt as _;
    let bytes = path.as_os_str().as_bytes();
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    if bytes.is_empty() || bytes.len() >= addr.sun_path.len() {
        return Err("socket path is too long".into());
    }
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (dst, &byte) in addr.sun_path.iter_mut().zip(bytes.iter()) {
        *dst = byte as libc::c_char;
    }
    let addr_len =
        (std::mem::offset_of!(libc::sockaddr_un, sun_path) + bytes.len() + 1) as libc::socklen_t;
    #[cfg(target_os = "macos")]
    {
        addr.sun_len = addr_len as u8;
    }
    Ok((addr, addr_len))
}

#[cfg(unix)]
fn open_nonblocking_unix_socket() -> Result<std::os::fd::OwnedFd, String> {
    use std::os::fd::{FromRawFd as _, OwnedFd};
    #[cfg(target_os = "linux")]
    {
        let raw_fd = unsafe {
            libc::socket(
                libc::AF_UNIX,
                libc::SOCK_STREAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
                0,
            )
        };
        if raw_fd < 0 {
            return Err(format!(
                "couldn't open socket ({})",
                std::io::Error::last_os_error()
            ));
        }
        Ok(unsafe { OwnedFd::from_raw_fd(raw_fd) })
    }
    #[cfg(not(target_os = "linux"))]
    {
        use std::os::fd::AsRawFd as _;
        let raw_fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
        if raw_fd < 0 {
            return Err(format!(
                "couldn't open socket ({})",
                std::io::Error::last_os_error()
            ));
        }
        let fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };
        if unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
            return Err(format!(
                "couldn't configure socket ({})",
                std::io::Error::last_os_error()
            ));
        }
        let flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFL) };
        if flags < 0
            || unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0
        {
            return Err(format!(
                "couldn't configure socket ({})",
                std::io::Error::last_os_error()
            ));
        }
        Ok(fd)
    }
}

#[cfg(unix)]
fn connect_unix_nonblocking(
    path: &std::path::Path,
    deadline: Instant,
    canceled: &dyn Fn() -> bool,
) -> Result<std::os::unix::net::UnixStream, String> {
    connect_unix_nonblocking_with_wait(path, deadline, canceled, &mut std::thread::park_timeout)
}

#[cfg(unix)]
fn connect_unix_nonblocking_with_wait(
    path: &std::path::Path,
    deadline: Instant,
    canceled: &dyn Fn() -> bool,
    on_wait: &mut dyn FnMut(Duration),
) -> Result<std::os::unix::net::UnixStream, String> {
    use std::os::fd::AsRawFd as _;
    if canceled() {
        return Err(STOPPED.into());
    }
    let _ = time_left(deadline)?;
    let (addr, addr_len) = unix_sockaddr(path)?;
    let fd = open_nonblocking_unix_socket()?;
    loop {
        if canceled() {
            return Err(STOPPED.into());
        }
        let _ = time_left(deadline)?;
        let connected = unsafe {
            libc::connect(
                fd.as_raw_fd(),
                (&raw const addr).cast::<libc::sockaddr>(),
                addr_len,
            )
        };
        if connected == 0 {
            break;
        }
        let error = std::io::Error::last_os_error();
        match error.raw_os_error() {
            Some(libc::EINTR) => continue,
            Some(libc::EAGAIN) => {
                let left = time_left(deadline)?;
                on_wait(left.min(SOCKET_POLL));
            }
            Some(libc::EINPROGRESS) => {
                loop {
                    if canceled() {
                        return Err(STOPPED.into());
                    }
                    let left = time_left(deadline)?;
                    let mut pfd = [libc::pollfd {
                        fd: fd.as_raw_fd(),
                        events: libc::POLLOUT,
                        revents: 0,
                    }];
                    let ms =
                        left.min(SOCKET_POLL).as_millis().clamp(1, i32::MAX as u128) as libc::c_int;
                    let ready = unsafe { libc::poll(pfd.as_mut_ptr(), 1, ms) };
                    if ready < 0 {
                        let poll_err = std::io::Error::last_os_error();
                        if poll_err.raw_os_error() == Some(libc::EINTR) {
                            continue;
                        }
                        return Err(format!("couldn't connect ({poll_err})"));
                    }
                    if ready > 0 {
                        let mut so_error: libc::c_int = 0;
                        let mut len = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
                        let ok = unsafe {
                            libc::getsockopt(
                                fd.as_raw_fd(),
                                libc::SOL_SOCKET,
                                libc::SO_ERROR,
                                (&raw mut so_error).cast(),
                                &raw mut len,
                            )
                        };
                        if ok != 0 {
                            return Err(format!(
                                "couldn't connect ({})",
                                std::io::Error::last_os_error()
                            ));
                        }
                        if so_error != 0 {
                            return Err(format!(
                                "couldn't connect ({})",
                                std::io::Error::from_raw_os_error(so_error)
                            ));
                        }
                        break;
                    }
                }
                break;
            }
            _ => {
                return Err(format!("couldn't connect to {} ({error})", path.display()));
            }
        }
    }
    let stream = std::os::unix::net::UnixStream::from(fd);
    stream
        .set_nonblocking(false)
        .map_err(|error| error.to_string())?;
    if canceled() {
        let _ = stream.shutdown(std::net::Shutdown::Both);
        return Err(STOPPED.into());
    }
    if let Err(timeout) = time_left(deadline) {
        let _ = stream.shutdown(std::net::Shutdown::Both);
        return Err(timeout);
    }
    Ok(stream)
}

#[cfg(unix)]
fn unix_stream(
    path: &str,
    _data_dir: Option<&std::path::Path>,
    deadline: Instant,
    canceled: &dyn Fn() -> bool,
) -> Result<StreamParts, String> {
    let real = validated_unix_socket_path(path)?;
    let stream = connect_unix_nonblocking(&real, deadline, canceled)?;
    stream.set_read_timeout(Some(SOCKET_POLL)).ok();
    stream.set_write_timeout(Some(WRITE_TIMEOUT)).ok();
    let writer = stream.try_clone().map_err(|error| error.to_string())?;
    let control = stream.try_clone().map_err(|error| error.to_string())?;
    Ok((
        Box::new(stream),
        Box::new(writer),
        Box::new(move || {
            let _ = control.shutdown(std::net::Shutdown::Both);
        }),
    ))
}

#[cfg(not(unix))]
fn unix_stream(
    _path: &str,
    _data_dir: Option<&std::path::Path>,
    _deadline: Instant,
    _canceled: &dyn Fn() -> bool,
) -> Result<StreamParts, String> {
    Err("Unix sockets aren't available on this platform; connect with { host, port }".into())
}

fn send_on(open: &Open, args: &[Value]) -> Result<Value, String> {
    let id = number_arg(args, 0, "id")?;
    let data = text_arg(args, 1, "data")?;
    let binary = options_arg(args, 2).get("binary").and_then(Value::as_bool) == Some(true);
    let live = open.live.lock();
    match live.get(&id) {
        Some(Handle::Socket {
            outgoing,
            queued,
            control,
            ..
        }) => {
            if control.closing.load(Ordering::Acquire) {
                return Err("the WebSocket is closed".to_owned());
            }
            let message = if binary {
                Outgoing::Binary(
                    base64::engine::general_purpose::STANDARD
                        .decode(&data)
                        .map_err(|_| "binary data must be base64")?,
                )
            } else {
                Outgoing::Text(data)
            };
            if message.charge() > MAX_WS_SEND_MESSAGE_BYTES + WS_MESSAGE_OVERHEAD {
                return Err(WS_MESSAGE_TOO_BIG.to_owned());
            }
            let len = message.charge();
            queued
                .try_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                    let next = current.checked_add(len)?;
                    (next <= MAX_WS_SEND_QUEUE_BYTES).then_some(next)
                })
                .map_err(|_| "the WebSocket send buffer is full".to_owned())?;
            if outgoing.send(message).is_err() {
                queued.fetch_sub(len, Ordering::AcqRel);
                return Err("the WebSocket is closed".to_owned());
            }
            Ok(Value::Null)
        }
        Some(Handle::Stream { writer, .. }) => {
            let bytes = if binary {
                base64::engine::general_purpose::STANDARD
                    .decode(&data)
                    .map_err(|_| "binary data must be base64")?
            } else {
                data.into_bytes()
            };
            let writer = Arc::clone(writer);
            drop(live);
            let mut writer = writer.lock();
            writer
                .write_all(&bytes)
                .and_then(|()| writer.flush())
                .map(|()| Value::Null)
                .map_err(|error| format!("couldn't send ({error})"))
        }
        _ => Err(format!("there's no open connection {id}")),
    }
}

pub fn module(ctx: &Arc<PluginCtx>) -> HostModule {
    let open = Arc::new(Open::default());
    {
        let open = Arc::clone(&open);
        ctx.teardown.on_close(Box::new(move || {
            open.close_all();
        }));
    }
    let fetch_ctx = Arc::clone(ctx);
    let fetch_open = Arc::clone(&open);
    let socket_ctx = Arc::clone(ctx);
    let socket_open = Arc::clone(&open);
    let connect_ctx = Arc::clone(ctx);
    let connect_open = Arc::clone(&open);
    let send_ctx = Arc::clone(ctx);
    let send_open = Arc::clone(&open);
    let close_open = Arc::clone(&open);
    HostModule::new(MODULE)
        .doc("Network access: streaming fetch, WebSockets and raw sockets.")
        .async_fn(
            "fetch",
            Signature::new()
                .param("url", "string")
                .param(
                    "init",
                    "{ method?: string; headers?: Record<string, string>; body?: string; bodyBase64?: string; timeoutMs?: number; stream?: boolean }",
                )
                .returns("{ id?: number; status: number; headers: Record<string, string>; body?: string }"),
            move |args, responder| {
                if !fetch_ctx.alive() {
                    return responder.reject(STOPPED);
                }
                let prepared = text_arg(&args, 0, "url")
                    .and_then(|raw| checked_url(&raw, &["http", "https"]))
                    .and_then(|url| Ok((url, fetch_init(&options_arg(&args, 1))?)));
                match prepared {
                    Ok((url, init)) => run_fetch(&fetch_ctx, &fetch_open, url, init, responder),
                    Err(problem) => responder.reject(problem),
                }
            },
        )
        .async_fn(
            "websocket",
            Signature::new()
                .param("url", "string")
                .param("options", "{ headers?: Record<string, string> }")
                .returns("{ id: number }"),
            move |args, responder| {
                if !socket_ctx.alive() {
                    return responder.reject(STOPPED);
                }
                open_socket(&socket_ctx, &socket_open, &args, responder);
            },
        )
        .async_fn(
            "connect",
            Signature::new()
                .param(
                    "target",
                    "{ host: string; port: number; encoding?: \"utf8\" | \"base64\" } | { path: string; encoding?: \"utf8\" | \"base64\" }",
                )
                .returns("{ id: number }"),
            move |args, responder| {
                let open = Arc::clone(&connect_open);
                connect_ctx.io(responder, move |ctx| open_stream(ctx, &open, &args));
            },
        )
        .async_fn(
            "send",
            Signature::new()
                .param("id", "number")
                .param("data", "string")
                .param("options", "{ binary?: boolean }")
                .returns("void"),
            move |args, responder| {
                let open = Arc::clone(&send_open);
                send_ctx.io(responder, move |_| send_on(&open, &args));
            },
        )
        .sync_fn(
            "close",
            Signature::new().param("id", "number").returns("boolean"),
            move |args| {
                let id = number_arg(&args, 0, "id")?;
                Ok(Value::Bool(close_open.close_one(id)))
            },
        )
        .event("chunk", "{ id: number; data: string }")
        .event("end", "{ id: number; error: string | null }")
        .event("message", "{ id: number; data: string; binary: boolean }")
        .event("data", "{ id: number; data: string }")
        .event(
            "closed",
            "{ id: number; code?: number; reason?: string; error?: string }",
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fetch_options_are_checked() {
        let mut options = Map::new();
        options.insert("method".into(), json!("post"));
        options.insert("headers".into(), json!({ "x-a": "1" }));
        options.insert("body".into(), json!("hi"));
        options.insert("stream".into(), json!(true));
        let init = fetch_init(&options).unwrap();
        assert_eq!(init.method, "POST");
        assert!(init.stream);
        assert_eq!(init.body.as_deref(), Some(&b"hi"[..]));
        options.insert("headers".into(), json!({ "x-a": "1\r\nInjected: yes" }));
        assert!(fetch_init(&options).is_err());
        assert!(checked_url("file:///etc/passwd", &["http", "https"]).is_err());
        assert!(checked_url("wss://example.com/socket", &["ws", "wss"]).is_ok());
    }

    #[test]
    fn a_tcp_connection_streams_data_both_ways() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut got = [0u8; 4];
            stream.read_exact(&mut got).unwrap();
            stream.write_all(&got).unwrap();
        });
        let open = Open::default();
        let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let writer = stream.try_clone().unwrap();
        let id = open
            .add(Handle::Stream {
                writer: Arc::new(Mutex::new(Box::new(writer))),
                stop: Arc::new(AtomicBool::new(false)),
                shutdown: Box::new(|| {}),
            })
            .unwrap();
        send_on(&open, &[json!(id), json!("ping")]).unwrap();
        let mut echoed = [0u8; 4];
        let mut reader = stream;
        reader.read_exact(&mut echoed).unwrap();
        assert_eq!(&echoed, b"ping");
        server.join().unwrap();
        assert_eq!(open.close_all(), 1);
        assert!(send_on(&open, &[json!(id), json!("x")]).is_err());
    }

    #[test]
    fn teardown_ends_a_websocket_stuck_on_a_silent_server_at_once() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (accepted, held) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            if let Ok((stream, _)) = listener.accept() {
                let _ = accepted.send(stream);
            }
        });
        let open = Arc::new(Open::default());
        let control: Control = Arc::default();
        let (outgoing, _incoming) = channel();
        let id = open
            .add(Handle::Socket {
                outgoing,
                queued: Arc::new(AtomicUsize::new(0)),
                control: Arc::clone(&control),
                ready: Arc::new(AtomicBool::new(false)),
            })
            .unwrap();
        let url = url::Url::parse(&format!("ws://127.0.0.1:{port}/socket")).unwrap();
        let dialer = {
            let open = Arc::clone(&open);
            let control = Arc::clone(&control);
            std::thread::spawn(move || {
                let started = std::time::Instant::now();
                let deadline = std::time::Instant::now() + HANDSHAKE_TIMEOUT;
                let outcome = connect_socket(
                    &url,
                    &[],
                    &control,
                    &open.dials,
                    &|| open.holds(id),
                    deadline,
                );
                (outcome.err(), started.elapsed())
            })
        };
        let _server_side = held
            .recv_timeout(Duration::from_secs(10))
            .expect("the silent server accepted");
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while control.stream.lock().is_none() {
            assert!(std::time::Instant::now() < deadline, "never connected");
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(100));
        let closing = std::time::Instant::now();
        assert_eq!(open.close_all(), 1);
        assert!(closing.elapsed() < Duration::from_millis(500));
        let (failed, took) = dialer.join().unwrap();
        assert!(failed.is_some(), "the handshake can't succeed");
        assert!(
            took < Duration::from_secs(5),
            "the handshake was cut after {took:?}, not left to its {HANDSHAKE_TIMEOUT:?} timeout"
        );
    }

    #[test]
    fn a_websocket_closed_before_it_connects_never_starts_its_handshake() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let control: Control = Arc::default();
        let url = url::Url::parse(&format!("ws://127.0.0.1:{port}/")).unwrap();
        let started = std::time::Instant::now();
        let deadline = std::time::Instant::now() + HANDSHAKE_TIMEOUT;
        let dials = Arc::new(AtomicUsize::new(0));
        let outcome = connect_socket(&url, &[], &control, &dials, &|| false, deadline);
        assert_eq!(outcome.err().as_deref(), Some("the WebSocket was closed"));
        assert!(started.elapsed() < Duration::from_secs(5));
        drop(listener);
    }

    #[test]
    fn a_websocket_send_buffer_caps_queued_bytes() {
        let open = Open::default();
        let (outgoing, incoming) = channel();
        let queued = Arc::new(AtomicUsize::new(0));
        let id = open
            .add(Handle::Socket {
                outgoing,
                queued: Arc::clone(&queued),
                control: Arc::default(),
                ready: Arc::new(AtomicBool::new(true)),
            })
            .unwrap();
        let chunk = "x".repeat(MAX_WS_SEND_MESSAGE_BYTES - WS_MESSAGE_OVERHEAD);
        for _ in 0..MAX_WS_SEND_QUEUE_BYTES / MAX_WS_SEND_MESSAGE_BYTES {
            send_on(&open, &[json!(id), json!(chunk)]).unwrap();
        }
        assert_eq!(queued.load(Ordering::Acquire), MAX_WS_SEND_QUEUE_BYTES);
        let overflow = send_on(&open, &[json!(id), json!("y")]);
        assert!(overflow.is_err(), "exceeding send queue cap must reject");
        assert_eq!(queued.load(Ordering::Acquire), MAX_WS_SEND_QUEUE_BYTES);
        let first = incoming.recv().unwrap();
        queued.fetch_sub(first.charge(), Ordering::AcqRel);
        send_on(&open, &[json!(id), json!("y")]).unwrap();
    }

    #[test]
    fn an_oversized_websocket_message_is_refused_without_closing_the_socket() {
        const {
            assert!(
                MAX_WS_SEND_MESSAGE_BYTES + WS_MESSAGE_OVERHEAD + 14 < MAX_WS_WRITE_BUFFER_BYTES
            );
        }
        let open = Open::default();
        let (outgoing, incoming) = channel();
        let queued = Arc::new(AtomicUsize::new(0));
        let id = open
            .add(Handle::Socket {
                outgoing,
                queued: Arc::clone(&queued),
                control: Arc::default(),
                ready: Arc::new(AtomicBool::new(true)),
            })
            .unwrap();
        let too_big = "x".repeat(MAX_WS_SEND_MESSAGE_BYTES + 1);
        assert_eq!(
            send_on(&open, &[json!(id), json!(too_big)]),
            Err(WS_MESSAGE_TOO_BIG.to_owned())
        );
        let too_big_binary =
            base64::engine::general_purpose::STANDARD
                .encode(vec![0u8; MAX_WS_SEND_MESSAGE_BYTES + 1]);
        assert_eq!(
            send_on(
                &open,
                &[json!(id), json!(too_big_binary), json!({ "binary": true })]
            ),
            Err(WS_MESSAGE_TOO_BIG.to_owned())
        );
        assert_eq!(queued.load(Ordering::Acquire), 0, "nothing was reserved");
        assert!(incoming.try_recv().is_err(), "nothing was queued");
        assert!(open.holds(id), "the socket stays open");
        let largest = "x".repeat(MAX_WS_SEND_MESSAGE_BYTES);
        send_on(&open, &[json!(id), json!(largest)]).unwrap();
        assert!(
            matches!(incoming.try_recv(), Ok(Outgoing::Text(text)) if text.len() == MAX_WS_SEND_MESSAGE_BYTES)
        );
    }

    #[derive(Clone, Default)]
    struct Gate {
        open: Arc<AtomicBool>,
        written: Arc<AtomicUsize>,
        bytes: Arc<Mutex<Vec<u8>>>,
    }

    impl Read for Gate {
        fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::WouldBlock.into())
        }
    }

    impl Write for Gate {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if !self.open.load(Ordering::Acquire) {
                return Err(std::io::ErrorKind::WouldBlock.into());
            }
            self.written.fetch_add(buf.len(), Ordering::AcqRel);
            self.bytes.lock().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            if self.open.load(Ordering::Acquire) {
                Ok(())
            } else {
                Err(std::io::ErrorKind::WouldBlock.into())
            }
        }
    }

    #[test]
    fn a_full_write_buffer_is_backpressure_and_never_closes_the_socket() {
        let gate = Gate::default();
        let mut socket = tungstenite::WebSocket::from_raw_socket(
            gate.clone(),
            tungstenite::protocol::Role::Client,
            Some(socket_config()),
        );
        let (outgoing, incoming) = channel();
        let queued = AtomicUsize::new(0);
        let message = "x".repeat(MAX_WS_SEND_MESSAGE_BYTES);
        let charge = Outgoing::Text(message.clone()).charge();
        for _ in 0..3 {
            outgoing.send(Outgoing::Text(message.clone())).unwrap();
            queued.fetch_add(charge, Ordering::AcqRel);
        }
        let mut outbox = Outbox::default();
        let control = SocketControl::default();
        assert_eq!(
            send_outgoing(&mut socket, 7, &incoming, &queued, &mut outbox, &control),
            None,
            "a full write buffer waits instead of closing"
        );
        assert!(
            outbox.pending.is_some(),
            "the message that didn't fit is kept"
        );
        assert!(
            queued.load(Ordering::Acquire) >= charge,
            "a message still waiting keeps its place in the send budget"
        );
        gate.open.store(true, Ordering::Release);
        for _ in 0..4 {
            assert_eq!(
                send_outgoing(&mut socket, 7, &incoming, &queued, &mut outbox, &control),
                None
            );
        }
        assert!(outbox.pending.is_none());
        assert!(!outbox.needs_flush);
        assert_eq!(queued.load(Ordering::Acquire), 0);
        assert!(gate.written.load(Ordering::Acquire) >= 3 * MAX_WS_SEND_MESSAGE_BYTES);
        drop(outgoing);
        assert_eq!(
            send_outgoing(&mut socket, 7, &incoming, &queued, &mut outbox, &control),
            Some(json!({ "id": 7, "code": 1000 }))
        );
    }

    #[test]
    fn a_transient_write_flushes_without_another_message() {
        let gate = Gate::default();
        let mut socket = tungstenite::WebSocket::from_raw_socket(
            gate.clone(),
            tungstenite::protocol::Role::Client,
            Some(socket_config()),
        );
        let (outgoing, incoming) = channel();
        let queued = AtomicUsize::new(0);
        let msg = Outgoing::Text("hello".into());
        queued.fetch_add(msg.charge(), Ordering::AcqRel);
        outgoing.send(msg).unwrap();
        let mut outbox = Outbox::default();
        let control = SocketControl::default();
        assert_eq!(
            send_outgoing(&mut socket, 9, &incoming, &queued, &mut outbox, &control),
            None
        );
        assert!(outbox.pending.is_none());
        assert!(outbox.needs_flush);
        assert_eq!(queued.load(Ordering::Acquire), 0);
        assert_eq!(gate.written.load(Ordering::Acquire), 0);
        gate.open.store(true, Ordering::Release);
        assert_eq!(
            send_outgoing(&mut socket, 9, &incoming, &queued, &mut outbox, &control),
            None
        );
        assert!(!outbox.needs_flush);
        assert!(gate.written.load(Ordering::Acquire) >= 5);
    }

    #[test]
    fn closing_a_stalled_websocket_keeps_its_slot_until_exit_and_hits_its_deadline() {
        let open = Open::default();
        let (outgoing, incoming) = channel();
        let queued = Arc::new(AtomicUsize::new(0));
        let control: Control = Arc::default();
        let id = open
            .add(Handle::Socket {
                outgoing: outgoing.clone(),
                queued: Arc::clone(&queued),
                control: Arc::clone(&control),
                ready: Arc::new(AtomicBool::new(true)),
            })
            .unwrap();

        let gate = Gate::default();
        let mut socket = tungstenite::WebSocket::from_raw_socket(
            gate,
            tungstenite::protocol::Role::Client,
            Some(socket_config()),
        );
        let message = "x".repeat(MAX_WS_SEND_MESSAGE_BYTES);
        let charge = Outgoing::Text(message.clone()).charge();
        for _ in 0..3 {
            outgoing.send(Outgoing::Text(message.clone())).unwrap();
            queued.fetch_add(charge, Ordering::AcqRel);
        }
        let mut outbox = Outbox::default();
        assert_eq!(
            send_outgoing(&mut socket, id, &incoming, &queued, &mut outbox, &control),
            None
        );
        assert!(outbox.pending.is_some());

        assert!(open.close_one_within(id, Duration::from_millis(20)));
        assert!(open.holds(id), "slot stays occupied until the worker exits");
        assert!(control.close_deadline.lock().is_some());
        assert!(!open.close_one(id), "duplicate close returns false");
        assert!(send_on(&open, &[json!(id), json!("late")]).is_err());

        let first = send_outgoing(&mut socket, id, &incoming, &queued, &mut outbox, &control);
        assert!(outbox.pending.is_none());
        let closed = if first.is_some() {
            first
        } else {
            std::thread::sleep(Duration::from_millis(30));
            send_outgoing(&mut socket, id, &incoming, &queued, &mut outbox, &control)
        };
        assert_eq!(closed, Some(json!({ "id": id, "code": 1000 })));
        open.remove(id);
        assert!(!open.holds(id));

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let stop = Arc::new(AtomicBool::new(false));
        let trickling = Arc::clone(&stop);
        let server = std::thread::spawn(move || {
            let Ok((stream, _)) = listener.accept() else {
                return;
            };
            let Ok(ws) = tungstenite::accept(stream) else {
                return;
            };
            let mut raw = ws.into_inner();
            let header = [0x81u8, 126u8, 0x10u8, 0x00u8];
            if raw.write_all(&header).is_err() {
                return;
            }
            while !trickling.load(Ordering::Acquire) {
                if raw.write_all(b"a").is_err() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
        });
        let live = Arc::new(Open::default());
        let (tx, rx) = channel();
        let live_queued = Arc::new(AtomicUsize::new(0));
        let live_control: Control = Arc::default();
        let ready = Arc::new(AtomicBool::new(false));
        let live_id = live
            .add(Handle::Socket {
                outgoing: tx,
                queued: Arc::clone(&live_queued),
                control: Arc::clone(&live_control),
                ready: Arc::clone(&ready),
            })
            .unwrap();
        let url = url::Url::parse(&format!("ws://127.0.0.1:{port}/")).unwrap();
        let live_socket = connect_socket(
            &url,
            &[],
            &live_control,
            &live.dials,
            &|| live.holds(live_id),
            Instant::now() + HANDSHAKE_TIMEOUT,
        )
        .unwrap();
        ready.store(true, Ordering::Release);
        let worker = {
            let kept = Arc::clone(&live);
            let control = Arc::clone(&live_control);
            let queued = Arc::clone(&live_queued);
            std::thread::spawn(move || {
                let outcome = run_socket_pump(
                    live_id,
                    live_socket,
                    &rx,
                    &queued,
                    &control,
                    &|| true,
                    &|_| {},
                );
                kept.remove(live_id);
                cut(&control);
                outcome
            })
        };
        std::thread::sleep(Duration::from_millis(60));
        let closing_at = Instant::now();
        assert!(live.close_one_within(live_id, Duration::from_millis(150)));
        assert!(!live.close_one_within(live_id, Duration::from_millis(150)));
        let outcome = worker.join().unwrap();
        let elapsed = closing_at.elapsed();
        stop.store(true, Ordering::Release);
        let _ = server.join();
        assert_eq!(outcome, json!({ "id": live_id, "code": 1000 }));
        assert!(!live.holds(live_id), "worker released its own slot");
        assert!(
            elapsed < Duration::from_secs(2),
            "trickling peer kept close worker alive for {elapsed:?}"
        );
    }

    #[test]
    fn wait_outgoing_slice_never_overwrites_a_buffered_message_under_backpressure() {
        let gate = Gate::default();
        let mut socket = tungstenite::WebSocket::from_raw_socket(
            gate.clone(),
            tungstenite::protocol::Role::Client,
            Some(socket_config()),
        );
        let (outgoing, incoming) = channel();
        let queued = AtomicUsize::new(0);
        let big = "x".repeat(MAX_WS_SEND_MESSAGE_BYTES);
        let big_charge = Outgoing::Text(big.clone()).charge();
        for _ in 0..2 {
            queued.fetch_add(big_charge, Ordering::AcqRel);
            outgoing.send(Outgoing::Text(big.clone())).unwrap();
        }
        let mut outbox = Outbox::default();
        let control = SocketControl::default();
        assert_eq!(
            send_outgoing(&mut socket, 11, &incoming, &queued, &mut outbox, &control),
            None
        );
        assert!(outbox.pending.is_some());

        for label in ["first", "second"] {
            let msg = Outgoing::Text(label.into());
            queued.fetch_add(msg.charge(), Ordering::AcqRel);
            outgoing.send(msg).unwrap();
        }
        wait_outgoing_slice(&incoming, &mut outbox, Duration::from_millis(5), true);
        wait_outgoing_slice(&incoming, &mut outbox, Duration::from_millis(5), true);
        assert!(matches!(outbox.buffered, Some(Outgoing::Text(ref t)) if t == "first"));

        gate.open.store(true, Ordering::Release);
        for _ in 0..6 {
            assert_eq!(
                send_outgoing(&mut socket, 11, &incoming, &queued, &mut outbox, &control),
                None
            );
        }
        assert!(outbox.pending.is_none());
        assert!(outbox.buffered.is_none());
        assert!(!outbox.needs_flush);
        assert_eq!(queued.load(Ordering::Acquire), 0);

        let captured = gate.bytes.lock().clone();
        let mut server = tungstenite::WebSocket::from_raw_socket(
            std::io::Cursor::new(captured),
            tungstenite::protocol::Role::Server,
            Some(socket_config()),
        );
        let mut texts = Vec::new();
        while let Ok(frame) = server.read() {
            if let tungstenite::Message::Text(text) = frame {
                texts.push(text.to_string());
            }
        }
        assert_eq!(
            texts,
            vec![big.clone(), big, "first".into(), "second".into()]
        );
    }

    #[test]
    fn closing_an_in_flight_write_exits_at_the_deadline_with_code_1000() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let stop = Arc::new(AtomicBool::new(false));
        let draining = Arc::clone(&stop);
        let (seen_tx, seen_rx) = std::sync::mpsc::sync_channel(1);
        let server = std::thread::spawn(move || {
            let Ok((stream, _)) = listener.accept() else {
                return;
            };
            let Ok(ws) = tungstenite::accept(stream) else {
                return;
            };
            let mut raw = ws.into_inner();
            let _ = raw.set_read_timeout(Some(Duration::from_millis(50)));
            let mut byte = [0u8; 1];
            let mut notified = false;
            while !draining.load(Ordering::Acquire) {
                match raw.read(&mut byte) {
                    Ok(0) => return,
                    Ok(_) => {
                        if !notified {
                            let _ = seen_tx.try_send(());
                            notified = true;
                        }
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    Err(error)
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) => {}
                    Err(_) => return,
                }
            }
        });
        let live = Arc::new(Open::default());
        let (tx, rx) = channel();
        let live_queued = Arc::new(AtomicUsize::new(0));
        let live_control: Control = Arc::default();
        let ready = Arc::new(AtomicBool::new(false));
        let live_id = live
            .add(Handle::Socket {
                outgoing: tx.clone(),
                queued: Arc::clone(&live_queued),
                control: Arc::clone(&live_control),
                ready: Arc::clone(&ready),
            })
            .unwrap();
        let url = url::Url::parse(&format!("ws://127.0.0.1:{port}/")).unwrap();
        let live_socket = connect_socket(
            &url,
            &[],
            &live_control,
            &live.dials,
            &|| live.holds(live_id),
            Instant::now() + HANDSHAKE_TIMEOUT,
        )
        .unwrap();
        ready.store(true, Ordering::Release);
        let payload = "w".repeat(MAX_WS_SEND_MESSAGE_BYTES);
        let charge = Outgoing::Text(payload.clone()).charge();
        for _ in 0..24 {
            live_queued.fetch_add(charge, Ordering::AcqRel);
            tx.send(Outgoing::Text(payload.clone())).unwrap();
        }
        let initial_queued = live_queued.load(Ordering::Acquire);
        let worker = {
            let kept = Arc::clone(&live);
            let control = Arc::clone(&live_control);
            let queued = Arc::clone(&live_queued);
            std::thread::spawn(move || {
                let outcome = run_socket_pump(
                    live_id,
                    live_socket,
                    &rx,
                    &queued,
                    &control,
                    &|| true,
                    &|_| {},
                );
                kept.remove(live_id);
                cut(&control);
                outcome
            })
        };
        seen_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("server started reading the in-flight write");
        let wait_started = Instant::now();
        while live_queued.load(Ordering::Acquire) == initial_queued
            && wait_started.elapsed() < Duration::from_secs(2)
        {
            std::thread::sleep(Duration::from_millis(5));
        }
        let remaining = live_queued.load(Ordering::Acquire);
        assert!(
            remaining > 0 && remaining < initial_queued,
            "write should be stalled mid-burst under backpressure (remaining={remaining}, initial={initial_queued})"
        );
        let budget = Duration::from_millis(200);
        let closing_at = Instant::now();
        assert!(live.close_one_within(live_id, budget));
        let outcome = worker.join().unwrap();
        let elapsed = closing_at.elapsed();
        stop.store(true, Ordering::Release);
        let _ = server.join();
        assert_eq!(outcome, json!({ "id": live_id, "code": 1000 }));
        assert!(!live.holds(live_id), "worker released its own slot");
        assert!(
            elapsed < budget * 4,
            "slow-draining write kept close worker alive for {elapsed:?} (budget {budget:?})"
        );
    }

    #[test]
    fn a_canceled_websocket_stops_resolving_and_dialing_at_once() {
        let started = std::time::Instant::now();
        let deadline = started + HANDSHAKE_TIMEOUT;
        let dials = Arc::new(AtomicUsize::new(0));
        assert_eq!(
            resolve("example.invalid", 80, deadline, &dials, &|| true)
                .err()
                .as_deref(),
            Some(WS_CLOSED)
        );
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        assert_eq!(
            dial("127.0.0.1", port, deadline, &dials, &|| true)
                .err()
                .as_deref(),
            Some(WS_CLOSED)
        );
        let saturated = Arc::new(AtomicUsize::new(MAX_PENDING_DIALS));
        assert!(resolve("127.0.0.1", port, deadline, &saturated, &|| false).is_err());
        assert!(dial("127.0.0.1", port, deadline, &saturated, &|| false).is_err());
        let flip = Arc::new(AtomicBool::new(false));
        let flipper = Arc::clone(&flip);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            flipper.store(true, Ordering::Release);
        });
        let canceled = || flip.load(Ordering::Acquire);
        let dialing = std::time::Instant::now();
        let blackholed = dial(
            "10.255.255.1",
            9,
            dialing + CONNECT_TIMEOUT,
            &dials,
            &canceled,
        );
        assert!(blackholed.is_err());
        assert!(
            dialing.elapsed() < Duration::from_secs(2),
            "dialing kept going for {:?} after it was canceled",
            dialing.elapsed()
        );
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn empty_websocket_messages_still_fill_the_send_buffer() {
        let open = Open::default();
        let (outgoing, _incoming) = channel();
        let queued = Arc::new(AtomicUsize::new(0));
        let id = open
            .add(Handle::Socket {
                outgoing,
                queued: Arc::clone(&queued),
                control: Arc::default(),
                ready: Arc::new(AtomicBool::new(true)),
            })
            .unwrap();
        let mut accepted = 0;
        while send_on(&open, &[json!(id), json!("")]).is_ok() {
            accepted += 1;
            assert!(
                accepted <= MAX_WS_SEND_QUEUE_BYTES / WS_MESSAGE_OVERHEAD,
                "empty messages flood the queue for free"
            );
        }
        assert_eq!(accepted, MAX_WS_SEND_QUEUE_BYTES / WS_MESSAGE_OVERHEAD);
        assert_eq!(queued.load(Ordering::Acquire), MAX_WS_SEND_QUEUE_BYTES);
        assert!(
            send_on(&open, &[json!(id), json!(""), json!({ "binary": true })]).is_err(),
            "empty binary messages are charged too"
        );
    }

    #[test]
    fn a_trickling_server_cannot_stretch_the_handshake_past_its_deadline() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let stop = Arc::new(AtomicBool::new(false));
        let trickling = Arc::clone(&stop);
        std::thread::spawn(move || {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut request = [0u8; 4096];
            let _ = stream.read(&mut request);
            let _ = stream.write_all(b"HTTP/1.1 101 Switching Protocols\r\n");
            while !trickling.load(Ordering::Acquire) {
                if stream.write_all(b"X-Pad: a\r\n").is_err() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        let control: Control = Arc::default();
        let url = url::Url::parse(&format!("ws://127.0.0.1:{port}/")).unwrap();
        let started = std::time::Instant::now();
        let deadline = started + Duration::from_millis(700);
        let dials = Arc::new(AtomicUsize::new(0));
        let outcome = connect_socket(&url, &[], &control, &dials, &|| true, deadline);
        let took = started.elapsed();
        stop.store(true, Ordering::Release);
        assert!(outcome.is_err(), "the handshake never completes");
        assert!(
            took < Duration::from_secs(3),
            "the handshake ran for {took:?}, past its shared deadline"
        );
    }

    #[test]
    fn unix_socket_validation_only_rejects_empty_and_nul_paths() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        let control = data_dir.join(crate::control_protocol::SOCKET_NAME);
        std::fs::write(&control, b"").unwrap();
        assert_eq!(
            unix_socket_refusal(control.to_str().unwrap(), Some(&data_dir)),
            None
        );
        assert!(unix_socket_refusal("", Some(&data_dir)).is_some());
        assert!(unix_socket_refusal("\0abstract", Some(&data_dir)).is_some());
        let external = dir.path().join("plugin-helper.sock");
        assert_eq!(
            unix_socket_refusal(external.to_str().unwrap(), Some(&data_dir)),
            None
        );
    }

    #[cfg(unix)]
    #[test]
    fn unix_stream_honors_cancel_and_connects_to_local_sockets() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        let helper = dir.path().join("helper.sock");
        let _listener = std::os::unix::net::UnixListener::bind(&helper).unwrap();
        assert_eq!(
            unix_stream(
                helper.to_str().unwrap(),
                Some(&data_dir),
                Instant::now() + CONNECT_TIMEOUT,
                &|| true,
            )
            .err()
            .as_deref(),
            Some(STOPPED)
        );
        assert!(
            unix_stream(
                helper.to_str().unwrap(),
                Some(&data_dir),
                Instant::now() + CONNECT_TIMEOUT,
                &|| false,
            )
            .is_ok()
        );
    }

    #[cfg(unix)]
    #[test]
    fn unix_nonblocking_socket_sets_cloexec_and_honors_expired_deadline() {
        use std::os::fd::AsRawFd as _;
        let fd = open_nonblocking_unix_socket().unwrap();
        let fd_flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFD) };
        assert!(fd_flags >= 0 && (fd_flags & libc::FD_CLOEXEC) != 0);
        let fl_flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFL) };
        assert!(fl_flags >= 0 && (fl_flags & libc::O_NONBLOCK) != 0);

        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("deadline.sock");
        let _listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let expired = Instant::now()
            .checked_sub(Duration::from_millis(1))
            .unwrap();
        assert_eq!(
            connect_unix_nonblocking(&sock, expired, &|| false)
                .err()
                .as_deref(),
            Some("connecting timed out")
        );
        assert_eq!(
            connect_unix_nonblocking(&sock, Instant::now() + CONNECT_TIMEOUT, &|| true)
                .err()
                .as_deref(),
            Some(STOPPED)
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn unix_connect_times_out_and_cancels_when_listen_backlog_is_full() {
        use std::os::fd::AsRawFd as _;
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("full-backlog.sock");
        let (addr, addr_len) = unix_sockaddr(&sock).unwrap();
        let listener = open_nonblocking_unix_socket().unwrap();
        assert_eq!(
            unsafe {
                libc::bind(
                    listener.as_raw_fd(),
                    (&raw const addr).cast::<libc::sockaddr>(),
                    addr_len,
                )
            },
            0
        );
        assert_eq!(unsafe { libc::listen(listener.as_raw_fd(), 1) }, 0);

        let mut fillers = Vec::new();
        let mut saturated = false;
        for _ in 0..64 {
            let filler = open_nonblocking_unix_socket().unwrap();
            let rc = unsafe {
                libc::connect(
                    filler.as_raw_fd(),
                    (&raw const addr).cast::<libc::sockaddr>(),
                    addr_len,
                )
            };
            if rc == 0 {
                fillers.push(filler);
                continue;
            }
            if std::io::Error::last_os_error().raw_os_error() == Some(libc::EAGAIN) {
                saturated = true;
                break;
            }
            panic!(
                "unexpected connect error while filling backlog: {}",
                std::io::Error::last_os_error()
            );
        }
        assert!(saturated, "expected listen(1) unix backlog to saturate");

        let started = Instant::now();
        let timed_out =
            connect_unix_nonblocking(&sock, started + Duration::from_millis(100), &|| false);
        let waited = started.elapsed();
        assert_eq!(timed_out.err().as_deref(), Some("connecting timed out"));
        assert!(
            waited < Duration::from_secs(1),
            "backlog timeout took too long: {waited:?}"
        );

        let cancel_flag = Arc::new(AtomicBool::new(false));
        let flipper = Arc::clone(&cancel_flag);
        let cancel_thread = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(60));
            flipper.store(true, Ordering::Release);
        });
        let cancel_started = Instant::now();
        let canceled = connect_unix_nonblocking(&sock, cancel_started + CONNECT_TIMEOUT, &|| {
            cancel_flag.load(Ordering::Acquire)
        });
        let cancel_waited = cancel_started.elapsed();
        cancel_thread.join().unwrap();
        assert_eq!(canceled.err().as_deref(), Some(STOPPED));
        assert!(
            cancel_waited < Duration::from_secs(1),
            "backlog cancellation took too long: {cancel_waited:?}"
        );

        let mut freed = Vec::new();
        let expiry_deadline = Instant::now() + Duration::from_millis(40);
        let freed_on_expiry =
            connect_unix_nonblocking_with_wait(&sock, expiry_deadline, &|| false, &mut |delay| {
                std::thread::sleep(delay + Duration::from_millis(20));
                if freed.is_empty() {
                    let accepted = unsafe {
                        libc::accept(
                            listener.as_raw_fd(),
                            std::ptr::null_mut(),
                            std::ptr::null_mut(),
                        )
                    };
                    assert!(accepted >= 0, "expected a queued filler to accept");
                    freed.push(unsafe {
                        <std::os::fd::OwnedFd as std::os::fd::FromRawFd>::from_raw_fd(accepted)
                    });
                }
            });
        assert_eq!(
            freed_on_expiry.err().as_deref(),
            Some("connecting timed out")
        );
        assert_eq!(
            freed.len(),
            1,
            "wait hook should have freed one backlog slot"
        );

        let mut accepted_total = freed.len();
        loop {
            let next = unsafe {
                libc::accept(
                    listener.as_raw_fd(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if next >= 0 {
                accepted_total += 1;
                freed.push(unsafe {
                    <std::os::fd::OwnedFd as std::os::fd::FromRawFd>::from_raw_fd(next)
                });
                continue;
            }
            assert_eq!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(libc::EAGAIN)
            );
            break;
        }
        assert_eq!(
            accepted_total,
            fillers.len(),
            "connect must not initiate another attempt after the deadline expires"
        );
        drop(freed);
        drop(fillers);
    }

    #[test]
    fn a_stalled_tls_handshake_waits_for_read_readiness_without_spinning() {
        struct ReadBlockedFlush {
            blocked: Arc<AtomicU8>,
        }

        impl Read for ReadBlockedFlush {
            fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
                self.blocked.fetch_or(BLOCKED_READ, Ordering::AcqRel);
                Err(std::io::Error::from(std::io::ErrorKind::WouldBlock))
            }
        }

        impl Write for ReadBlockedFlush {
            fn write(&mut self, _buf: &[u8]) -> std::io::Result<usize> {
                self.blocked.fetch_or(BLOCKED_READ, Ordering::AcqRel);
                Err(std::io::Error::from(std::io::ErrorKind::WouldBlock))
            }

            fn flush(&mut self) -> std::io::Result<()> {
                self.blocked.fetch_or(BLOCKED_READ, Ordering::AcqRel);
                Err(std::io::Error::from(std::io::ErrorKind::WouldBlock))
            }
        }

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (accepted, held) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            if let Ok((stream, _)) = listener.accept() {
                let _ = accepted.send(stream);
            }
        });
        let tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
        tcp.set_nonblocking(true).unwrap();
        let _server_side = held
            .recv_timeout(Duration::from_secs(5))
            .expect("the silent TLS server accepted");
        #[cfg(unix)]
        let control = tcp.try_clone().unwrap();
        let shared: Control = Arc::default();
        let blocked = Arc::new(AtomicU8::new(0));
        let waits = Arc::new(AtomicUsize::new(0));
        let guarded = GuardedTcp {
            tcp,
            shared: Arc::clone(&shared),
            blocked: Arc::clone(&blocked),
        };
        let name = rustls::pki_types::ServerName::try_from("localhost").unwrap();
        let connection = rustls::ClientConnection::new(tls_config().unwrap(), name).unwrap();
        let mut deadlined = Deadlined {
            inner: Box::new(rustls::StreamOwned::new(connection, guarded)),
            #[cfg(unix)]
            control,
            shared: Arc::clone(&shared),
            blocked: Arc::clone(&blocked),
            deadline: Some(Instant::now() + Duration::from_millis(220)),
            handshake_waits: Arc::clone(&waits),
        };
        let write_err = deadlined.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap_err();
        assert_eq!(write_err.kind(), std::io::ErrorKind::TimedOut);
        let write_waits = waits.load(Ordering::Relaxed);
        assert!(write_waits >= 1, "expected handshake write to wait");
        #[cfg(unix)]
        assert!(
            write_waits <= 15,
            "stalled TLS write spun {write_waits} times instead of waiting for POLLIN"
        );
        #[cfg(not(unix))]
        assert!(
            write_waits <= 60,
            "stalled TLS write spun {write_waits} times"
        );

        let flush_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let flush_port = flush_listener.local_addr().unwrap().port();
        let (flush_tx, flush_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            if let Ok((stream, _)) = flush_listener.accept() {
                let _ = flush_tx.send(stream);
            }
        });
        let flush_tcp = TcpStream::connect(("127.0.0.1", flush_port)).unwrap();
        flush_tcp.set_nonblocking(true).unwrap();
        #[cfg(not(unix))]
        let _flush_tcp_guard = flush_tcp;
        let _flush_server = flush_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("flush peer accepted");
        let flush_blocked = Arc::new(AtomicU8::new(0));
        let flush_waits = Arc::new(AtomicUsize::new(0));
        let mut flush_deadlined = Deadlined {
            inner: Box::new(ReadBlockedFlush {
                blocked: Arc::clone(&flush_blocked),
            }),
            #[cfg(unix)]
            control: flush_tcp,
            shared: Arc::default(),
            blocked: flush_blocked,
            deadline: Some(Instant::now() + Duration::from_millis(220)),
            handshake_waits: Arc::clone(&flush_waits),
        };
        let flush_err = flush_deadlined.flush().unwrap_err();
        assert_eq!(flush_err.kind(), std::io::ErrorKind::TimedOut);
        let flush_count = flush_waits.load(Ordering::Relaxed);
        assert!(flush_count >= 1, "expected handshake flush to wait");
        #[cfg(unix)]
        assert!(
            flush_count <= 15,
            "stalled TLS flush spun {flush_count} times instead of waiting for POLLIN"
        );
        #[cfg(not(unix))]
        assert!(
            flush_count <= 60,
            "stalled TLS flush spun {flush_count} times"
        );
    }
}
