#[cfg_attr(target_os = "linux", path = "linux.rs")]
#[cfg_attr(not(target_os = "linux"), path = "fcntl.rs")]
mod socket;

cfg_select! {
    target_os = "macos" => {
        fn set_address_length(addr: &mut libc::sockaddr_un, len: libc::socklen_t) {
            addr.sun_len = len as u8;
        }
    }
    _ => {
        fn set_address_length(_: &mut libc::sockaddr_un, _: libc::socklen_t) {}
    }
}

use std::time::{Duration, Instant};

use super::super::WRITE_TIMEOUT;
use super::super::dial::time_left;
use super::{SOCKET_POLL, STOPPED, StreamParts, validated_unix_socket_path};
use socket::open_nonblocking_unix_socket;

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
    set_address_length(&mut addr, addr_len);
    Ok((addr, addr_len))
}

fn connect_unix_nonblocking(
    path: &std::path::Path,
    deadline: Instant,
    canceled: &dyn Fn() -> bool,
) -> Result<std::os::unix::net::UnixStream, String> {
    connect_unix_nonblocking_with_wait(path, deadline, canceled, &mut std::thread::park_timeout)
}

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

pub(super) fn unix_stream(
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

#[cfg(test)]
mod tests {
    use super::*;

    use super::super::CONNECT_TIMEOUT;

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
}
