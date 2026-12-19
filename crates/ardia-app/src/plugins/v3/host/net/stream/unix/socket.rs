pub(super) fn open_nonblocking_unix_socket() -> Result<std::os::fd::OwnedFd, String> {
    use std::os::fd::AsRawFd as _;
    use std::os::fd::{FromRawFd as _, OwnedFd};
    let raw_fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
    if raw_fd < 0 {
        return Err(format!(
            "couldn't open socket ({})",
            std::io::Error::last_os_error()
        ));
    }
    let fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };
    if unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
        return Err(format!(
            "couldn't configure socket ({})",
            std::io::Error::last_os_error()
        ));
    }
    let flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFL) };
    if flags < 0
        || unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0
    {
        return Err(format!(
            "couldn't configure socket ({})",
            std::io::Error::last_os_error()
        ));
    }
    Ok(fd)
}
