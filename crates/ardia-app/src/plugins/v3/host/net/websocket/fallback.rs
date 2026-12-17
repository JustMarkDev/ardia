use std::net::TcpStream;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use super::{Outbox, Outgoing, wait_outgoing_slice};

pub(super) struct Readiness;

impl Readiness {
    pub(super) fn new(_tcp: &TcpStream) -> Result<Self, String> {
        Ok(Self)
    }

    pub(super) fn wait_handshake(&self, left: Duration, _want_read: bool, _want_write: bool) {
        std::thread::park_timeout(left.min(Duration::from_millis(10)));
    }

    pub(super) fn wait_pump(
        &self,
        outgoing: &Receiver<Outgoing>,
        outbox: &mut Outbox,
        timeout: Duration,
        want_write: bool,
    ) {
        wait_outgoing_slice(outgoing, outbox, timeout, want_write);
    }
}
