use std::net::TcpStream;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use super::{Outbox, Outgoing, SOCKET_POLL};

pub(super) struct Readiness(TcpStream);

impl Readiness {
    pub(super) fn new(tcp: &TcpStream) -> Result<Self, String> {
        tcp.try_clone().map(Self).map_err(|error| error.to_string())
    }

    pub(super) fn wait_handshake(&self, left: Duration, want_read: bool, want_write: bool) {
        self.wait_io_events(left.min(SOCKET_POLL), want_read, want_write);
    }

    pub(super) fn wait_pump(
        &self,
        _outgoing: &Receiver<Outgoing>,
        _outbox: &mut Outbox,
        timeout: Duration,
        want_write: bool,
    ) {
        self.wait_io_events(timeout, true, want_write);
    }

    fn wait_io_events(&self, timeout: Duration, want_read: bool, want_write: bool) {
        use std::os::fd::AsRawFd as _;
        let events = (if want_read { libc::POLLIN } else { 0 })
            | (if want_write { libc::POLLOUT } else { 0 });
        let mut fds = [libc::pollfd {
            fd: self.0.as_raw_fd(),
            events,
            revents: 0,
        }];
        let ms = timeout.as_millis().clamp(1, i32::MAX as u128) as libc::c_int;
        unsafe {
            libc::poll(fds.as_mut_ptr(), 1, ms);
        }
    }
}
