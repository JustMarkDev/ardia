use std::ffi::OsStr;
use std::io;
use std::os::fd::{AsFd, AsRawFd};
use std::path::PathBuf;

use super::{CopyMode, fstat};

#[cfg_attr(target_os = "linux", path = "linux.rs")]
mod rename;

pub(super) use rename::rename_excl_cstr;

pub fn directory_path(fd: impl AsFd) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/self/fd/{}", fd.as_fd().as_raw_fd())).ok()
}

pub fn clone_file_at(
    _from: impl AsFd,
    _to_dir: impl AsFd,
    _to_name: impl AsRef<OsStr>,
) -> io::Result<()> {
    Err(io::Error::from_raw_os_error(libc::ENOTSUP))
}

pub fn copy_fd(from: impl AsFd, to: impl AsFd, mode: CopyMode) -> io::Result<()> {
    let from_fd = from.as_fd().as_raw_fd();
    let to_fd = to.as_fd().as_raw_fd();
    let mut buffer = vec![0u8; 64 * 1024];
    let mut offset: libc::off_t = 0;
    loop {
        let read =
            unsafe { libc::pread(from_fd, buffer.as_mut_ptr().cast(), buffer.len(), offset) };
        if read < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(err);
        }
        if read == 0 {
            break;
        }
        let count = read as usize;
        let mut written = 0;
        while written < count {
            let n = unsafe {
                libc::write(
                    to_fd,
                    buffer[written..count].as_ptr().cast(),
                    count - written,
                )
            };
            if n < 0 {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(err);
            }
            if n == 0 {
                return Err(io::Error::new(io::ErrorKind::WriteZero, "short write"));
            }
            written += n as usize;
        }
        offset = offset
            .checked_add(read as libc::off_t)
            .ok_or_else(|| io::Error::from_raw_os_error(libc::EOVERFLOW))?;
    }
    if mode == CopyMode::PreserveMetadata
        && let Ok(info) = fstat(from.as_fd())
    {
        let _ = unsafe { libc::fchmod(to_fd, info.st_mode & 0o777) };
    }
    Ok(())
}
