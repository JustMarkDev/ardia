mod dial;
pub(super) mod document;
mod fetch;
#[cfg(test)]
mod redirect_tests;
pub(crate) mod stream;
mod websocket;

use std::collections::HashMap;
use std::io::Write;
use std::net::{Shutdown, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use ardia_shell::{HostModule, Signature};
use base64::Engine as _;
use parking_lot::Mutex;
use serde_json::Value;

use super::{PluginCtx, STOPPED, number_arg, options_arg, text_arg};
use fetch::{fetch_init, run_fetch};
use stream::open_stream;
pub use stream::unix_socket_refusal;
use websocket::open_socket;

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
pub(super) struct Open {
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

fn client_builder(timeout: Duration) -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .use_rustls_tls()
        .timeout(timeout)
        .redirect_policy(crate::net::redirects::policy())
}

fn checked_url(raw: &str, schemes: &[&str]) -> Result<url::Url, String> {
    let url = url::Url::parse(raw).map_err(|_| format!("{raw:?} isn't a URL"))?;
    if !schemes.contains(&url.scheme()) {
        return Err(format!("only {} URLs are allowed here", schemes.join(", ")));
    }
    Ok(url)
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

fn connections(ctx: &PluginCtx) -> Arc<Open> {
    Arc::clone(ctx.connections.get_or_init(|| {
        let open = Arc::new(Open::default());
        let closing = Arc::clone(&open);
        ctx.teardown.on_close(Box::new(move || {
            closing.close_all();
        }));
        open
    }))
}

pub fn module(ctx: &Arc<PluginCtx>) -> HostModule {
    let open = connections(ctx);
    let download_ctx = Arc::clone(ctx);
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
                .opt_param(
                    "init",
                    "{ method?: string; headers?: Record<string, string>; body?: string; bodyBase64?: string; timeoutMs?: number; stream?: boolean; encoding?: \"utf8\" | \"base64\" }",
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
            "fetchToFile",
            Signature::new()
                .param("url", "string")
                .param("path", "string")
                .opt_param("options", "{ method?: string; headers?: Record<string, string>; timeoutMs?: number; maxBytes?: number }")
                .returns("{ status: number; contentType: string | null; bytes: number; path: string; finalUrl: string }"),
            move |args, responder| {
                download_ctx.document_io("plugin_v3_fetch_to_file", responder, move |ctx| document::fetch_to_file(ctx, &args));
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
