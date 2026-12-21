use std::io::ErrorKind;
use std::time::Instant;

use mio::net::TcpStream;

use sha2::{Digest, Sha256};
use tungstenite::handshake::server::Request;

use super::super::staging::valid_extension_id;
use super::{MAX_MESSAGE_BYTES, MAX_QUEUE_BYTES};

pub fn fresh_token() -> String {
    let mut hasher = Sha256::new();
    for _ in 0..3 {
        hasher.update(uuid::Uuid::new_v4().as_bytes());
    }
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub fn same_secret(expected: &str, given: &str) -> bool {
    let expected = expected.as_bytes();
    let given = given.as_bytes();
    let mut differs = expected.len() ^ given.len();
    for (index, byte) in expected.iter().enumerate() {
        differs |= usize::from(byte ^ given.get(index).copied().unwrap_or(0));
    }
    differs == 0
}

pub fn extension_origin(origin: Option<&str>) -> Option<String> {
    let id = origin?.strip_prefix("chrome-extension://")?;
    valid_extension_id(id).then(|| id.to_owned())
}

pub fn handshake_refusal(request: &Request, port: u16) -> Option<&'static str> {
    let header = |name: &str| {
        request
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
    };
    if header("host") != Some(format!("127.0.0.1:{port}").as_str()) {
        return Some("wrong host");
    }
    if extension_origin(header("origin")).is_none() {
        return Some("only a Chrome extension may connect");
    }
    None
}

pub fn socket_config() -> tungstenite::protocol::WebSocketConfig {
    tungstenite::protocol::WebSocketConfig::default()
        .max_message_size(Some(MAX_MESSAGE_BYTES))
        .max_frame_size(Some(MAX_MESSAGE_BYTES))
        .max_write_buffer_size(MAX_QUEUE_BYTES)
}

#[allow(clippy::result_large_err)]
pub fn handshake<C>(
    stream: TcpStream,
    callback: C,
    mut wait: impl FnMut() -> bool,
) -> Option<tungstenite::WebSocket<TcpStream>>
where
    C: tungstenite::handshake::server::Callback,
{
    let mut attempt = tungstenite::accept_hdr_with_config(stream, callback, Some(socket_config()));
    loop {
        match attempt {
            Ok(socket) => return Some(socket),
            Err(tungstenite::HandshakeError::Interrupted(mid)) if wait() => {
                attempt = mid.handshake();
            }
            Err(_) => return None,
        }
    }
}

const STREAM: mio::Token = mio::Token(0);

pub(super) struct Readiness {
    poll: mio::Poll,
    events: mio::Events,
}

impl Readiness {
    pub(super) fn register(stream: &mut TcpStream) -> std::io::Result<(Self, mio::Waker)> {
        let poll = mio::Poll::new()?;
        poll.registry()
            .register(stream, STREAM, mio::Interest::READABLE)?;
        let wake = mio::Waker::new(poll.registry(), mio::Token(1))?;
        Ok((
            Self {
                poll,
                events: mio::Events::with_capacity(4),
            },
            wake,
        ))
    }

    pub(super) fn wait(&mut self, deadline: Option<Instant>) -> bool {
        loop {
            let timeout = deadline.map(|at| at.saturating_duration_since(Instant::now()));
            if timeout.is_some_and(|left| left.is_zero()) {
                return false;
            }
            match self.poll.poll(&mut self.events, timeout) {
                Ok(()) if !self.events.is_empty() => return true,
                Ok(()) => {}
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(_) => return false,
            }
        }
    }

    pub(super) fn flush(
        &mut self,
        socket: &mut tungstenite::WebSocket<TcpStream>,
        deadline: Instant,
    ) -> bool {
        let mut writing = false;
        let flushed = loop {
            match socket.flush() {
                Ok(()) => break true,
                Err(tungstenite::Error::Io(error)) if error.kind() == ErrorKind::WouldBlock => {
                    if !writing {
                        writing = self.watch(socket.get_mut(), mio::Interest::WRITABLE);
                    }
                    if !writing || !self.wait(Some(deadline)) {
                        break false;
                    }
                }
                Err(_) => break false,
            }
        };
        let rested = !writing || self.watch(socket.get_mut(), mio::Interest::READABLE);
        flushed && rested
    }

    fn watch(&self, stream: &mut TcpStream, interest: mio::Interest) -> bool {
        self.poll
            .registry()
            .reregister(stream, STREAM, interest)
            .is_ok()
    }

    pub(super) fn send(
        &mut self,
        socket: &mut tungstenite::WebSocket<TcpStream>,
        text: String,
    ) -> bool {
        match socket.send(tungstenite::Message::text(text)) {
            Ok(()) => true,
            Err(tungstenite::Error::Io(error)) if error.kind() == ErrorKind::WouldBlock => {
                self.flush(socket, Instant::now() + super::AUTH_WINDOW)
            }
            Err(_) => false,
        }
    }
}
