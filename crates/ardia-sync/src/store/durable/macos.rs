use crate::store::durable::full_flush_may_fall_back;
use std::io;

pub(crate) fn full_fsync(file: &std::fs::File) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let done = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_FULLFSYNC) };
    if done != -1 {
        return Ok(());
    }
    let problem = io::Error::last_os_error();
    match problem.raw_os_error() {
        Some(errno) if full_flush_may_fall_back(errno) => file.sync_all(),
        _ => Err(problem),
    }
}
