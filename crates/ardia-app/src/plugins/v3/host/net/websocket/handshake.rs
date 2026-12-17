use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use super::super::dial::{dial, time_left};
use super::super::{
    Control, MAX_WS_MESSAGE_BYTES, MAX_WS_WRITE_BUFFER_BYTES, WS_CLOSED, WS_WRITE_BUFFER_BYTES,
};
use super::readiness::Readiness;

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

pub(super) struct Deadlined {
    inner: Box<dyn Duplex>,
    pub(super) readiness: Readiness,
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

    fn wait_handshake(&self, left: Duration, want_read: bool, want_write: bool) {
        #[cfg(test)]
        self.handshake_waits.fetch_add(1, Ordering::Relaxed);
        self.readiness.wait_handshake(left, want_read, want_write);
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

pub(super) type Socket = tungstenite::WebSocket<Deadlined>;

pub(super) fn socket_config() -> tungstenite::protocol::WebSocketConfig {
    tungstenite::protocol::WebSocketConfig::default()
        .write_buffer_size(WS_WRITE_BUFFER_BYTES)
        .max_write_buffer_size(MAX_WS_WRITE_BUFFER_BYTES)
        .max_message_size(Some(MAX_WS_MESSAGE_BYTES))
        .max_frame_size(Some(MAX_WS_MESSAGE_BYTES))
}

pub(super) fn connect_socket(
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
    let readiness = Readiness::new(&tcp)?;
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
        readiness,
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

#[cfg(test)]
mod tests {
    use super::*;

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
        let readiness = Readiness::new(&tcp).unwrap();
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
            readiness,
            shared: Arc::clone(&shared),
            blocked: Arc::clone(&blocked),
            deadline: Some(Instant::now() + Duration::from_millis(220)),
            handshake_waits: Arc::clone(&waits),
        };
        let write_err = deadlined.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap_err();
        assert_eq!(write_err.kind(), std::io::ErrorKind::TimedOut);
        let write_waits = waits.load(Ordering::Relaxed);
        assert!(write_waits >= 1, "expected handshake write to wait");
        let max_waits = if cfg!(unix) { 15 } else { 60 };
        assert!(
            write_waits <= max_waits,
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
        let _flush_server = flush_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("flush peer accepted");
        let flush_blocked = Arc::new(AtomicU8::new(0));
        let flush_waits = Arc::new(AtomicUsize::new(0));
        let mut flush_deadlined = Deadlined {
            inner: Box::new(ReadBlockedFlush {
                blocked: Arc::clone(&flush_blocked),
            }),
            readiness: Readiness::new(&flush_tcp).unwrap(),
            shared: Arc::default(),
            blocked: flush_blocked,
            deadline: Some(Instant::now() + Duration::from_millis(220)),
            handshake_waits: Arc::clone(&flush_waits),
        };
        let flush_err = flush_deadlined.flush().unwrap_err();
        assert_eq!(flush_err.kind(), std::io::ErrorKind::TimedOut);
        let flush_count = flush_waits.load(Ordering::Relaxed);
        assert!(flush_count >= 1, "expected handshake flush to wait");
        assert!(
            flush_count <= max_waits,
            "stalled TLS flush spun {flush_count} times"
        );
    }
}
