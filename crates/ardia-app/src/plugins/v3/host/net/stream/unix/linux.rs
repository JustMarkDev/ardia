pub(crate) fn open_nonblocking_unix_socket() -> Result<std::os::fd::OwnedFd, String> {
    use std::os::fd::{FromRawFd as _, OwnedFd};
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

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use crate::plugins::v3::host::STOPPED;
    use crate::plugins::v3::host::net::CONNECT_TIMEOUT;
    use crate::plugins::v3::host::net::stream::unix::{
        connect_unix_nonblocking, connect_unix_nonblocking_with_wait, unix_sockaddr,
    };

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
}
