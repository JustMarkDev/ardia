use std::os::unix::net::UnixStream;

use super::IpcTransport;

pub(in crate::control_doorbell) struct PeerHandle(UnixStream);

impl PeerHandle {
    pub(in crate::control_doorbell) fn capture(stream: &UnixStream) -> std::io::Result<Self> {
        stream.try_clone().map(Self)
    }

    #[cfg(test)]
    pub(in crate::control_doorbell) fn pair() -> (Self, Self) {
        let (stream, other) = UnixStream::pair().expect("a socket pair");
        (Self(stream), Self(other))
    }
}

impl IpcTransport for PeerHandle {
    const CONNECTION_TOKENS_ONLY: bool = false;
    const DETACH_ON_STOP: bool = false;

    fn left(&self) -> bool {
        peer_left(&self.0)
    }

    fn hung_up(&self) -> bool {
        crate::ipc::socket::peer_hung_up(&self.0)
    }

    fn hang_up(&self) {
        let _ = self.0.shutdown(std::net::Shutdown::Both);
    }
}

pub fn peer_left(stream: &UnixStream) -> bool {
    use std::os::fd::AsRawFd;
    let fd = stream.as_raw_fd();
    let mut probe = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    if unsafe { libc::poll(&mut probe, 1, 0) } > 0
        && probe.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0
    {
        return true;
    }
    let mut byte = 0u8;
    let got = unsafe {
        libc::recv(
            fd,
            (&mut byte as *mut u8).cast(),
            1,
            libc::MSG_PEEK | libc::MSG_DONTWAIT,
        )
    };
    if got == 0 {
        return true;
    }
    if got > 0 {
        return false;
    }
    let error = std::io::Error::last_os_error().raw_os_error();
    !matches!(error, Some(libc::EAGAIN | libc::EINTR))
}

const PROBE_FLAGS: libc::c_int = cfg_select! {
    any(target_os = "linux", target_os = "android") => { libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL }
    _ => { libc::MSG_DONTWAIT }
};

pub fn peer_hung_up(stream: &UnixStream) -> bool {
    use std::os::fd::AsRawFd;
    let nothing = 0u8;
    let sent = unsafe {
        libc::send(
            stream.as_raw_fd(),
            (&nothing as *const u8).cast(),
            0,
            PROBE_FLAGS,
        )
    };
    sent < 0
        && matches!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::EPIPE | libc::ECONNRESET | libc::ENOTCONN)
        )
}
