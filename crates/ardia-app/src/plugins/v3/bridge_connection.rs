use std::io::ErrorKind;
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::TryRecvError;
use std::time::Instant;

use serde_json::{Value, json};
use tungstenite::Message;
use tungstenite::handshake::server::{ErrorResponse, Request, Response};

use super::{
    AUTH_WINDOW, BridgeEvent, Client, HandshakeSlot, Outlet, Shared, extension_origin, handshake,
    handshake_io, handshake_refusal, incoming, refuse, register, same_secret,
};

#[allow(clippy::result_large_err)]
pub(super) fn serve(stream: TcpStream, id: u64, shared: &Arc<Shared>, slot: HandshakeSlot) {
    let control = match stream.try_clone() {
        Ok(control) => control,
        Err(_) => return,
    };
    if stream.set_nonblocking(true).is_err() {
        return;
    }
    let mut stream = mio::net::TcpStream::from_std(stream);
    let Ok((mut readiness, wake)) = handshake_io::Readiness::register(&mut stream) else {
        return;
    };
    let wake = Arc::new(wake);
    if !slot.wake_on_shut(&wake) {
        return;
    }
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
    let Some(mut socket) = handshake(stream, watched, || open() && readiness.wait(Some(deadline)))
    else {
        return refuse(&control, "the handshake failed");
    };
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
            Ok(Message::Ping(_)) if readiness.flush(&mut socket, deadline) => continue,
            Ok(Message::Pong(_)) => continue,
            Err(tungstenite::Error::Io(error))
                if error.kind() == ErrorKind::WouldBlock && readiness.wait(Some(deadline)) => {}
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
            wake,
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
    if !readiness.send(
        &mut socket,
        json!({ "type": "ready", "client": id }).to_string(),
    ) {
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
                    if !readiness.send(&mut socket, text) {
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
            Ok(Message::Ping(_)) => {
                if !readiness.flush(&mut socket, Instant::now() + AUTH_WINDOW) {
                    return;
                }
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(error))
                if error.kind() == ErrorKind::WouldBlock && readiness.wait(None) => {}
            Err(_) => return,
        }
    }
}
