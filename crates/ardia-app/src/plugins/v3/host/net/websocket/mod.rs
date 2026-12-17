mod handshake;
#[cfg(unix)]
#[path = "unix.rs"]
mod readiness;
#[cfg(not(unix))]
#[path = "fallback.rs"]
mod readiness;

use std::io::{Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::Instant;

use ardia_shell::Responder;
use base64::Engine as _;
use serde_json::{Value, json};

use super::{
    CLOSE_TIMEOUT, Control, HANDSHAKE_TIMEOUT, Handle, MODULE, Open, Outgoing, PluginCtx,
    SOCKET_POLL, STOPPED, SocketControl, checked_url, cut, header_list, options_arg, text_arg,
};
use handshake::{Socket, connect_socket};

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

#[cfg(any(not(unix), test))]
fn wait_outgoing_slice(
    outgoing: &Receiver<Outgoing>,
    outbox: &mut Outbox,
    timeout: std::time::Duration,
    want_write: bool,
) {
    let slice = if want_write {
        timeout.min(std::time::Duration::from_millis(10))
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
                socket
                    .get_ref()
                    .readiness
                    .wait_pump(outgoing, &mut outbox, wait, want_write);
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

pub(super) fn open_socket(
    ctx: &Arc<PluginCtx>,
    open: &Arc<Open>,
    args: &[Value],
    responder: Responder,
) {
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

#[cfg(test)]
mod tests;
