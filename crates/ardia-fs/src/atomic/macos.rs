use std::ffi::{CStr, OsStr};
use std::io;
use std::os::fd::{AsFd, AsRawFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

use crate::atomic::{CopyMode, c_os_str, check_zero};

pub(crate) fn rename_excl_cstr(
    from_dir: RawFd,
    from: &CStr,
    to_dir: RawFd,
    to: &CStr,
) -> io::Result<()> {
    check_zero(unsafe {
        libc::renameatx_np(
            from_dir,
            from.as_ptr(),
            to_dir,
            to.as_ptr(),
            libc::RENAME_EXCL,
        )
    })
}

pub fn directory_path(fd: impl AsFd) -> Option<PathBuf> {
    let mut buffer = vec![0u8; libc::PATH_MAX as usize];
    if unsafe { libc::fcntl(fd.as_fd().as_raw_fd(), libc::F_GETPATH, buffer.as_mut_ptr()) } != 0 {
        return None;
    }
    let end = buffer.iter().position(|b| *b == 0)?;
    Some(PathBuf::from(OsStr::from_bytes(&buffer[..end])))
}

pub fn clone_file_at(
    from: impl AsFd,
    to_dir: impl AsFd,
    to_name: impl AsRef<OsStr>,
) -> io::Result<()> {
    let to_name = c_os_str(to_name.as_ref())?;
    check_zero(unsafe {
        libc::fclonefileat(
            from.as_fd().as_raw_fd(),
            to_dir.as_fd().as_raw_fd(),
            to_name.as_ptr(),
            0,
        )
    })
}

pub fn copy_fd(from: impl AsFd, to: impl AsFd, mode: CopyMode) -> io::Result<()> {
    let from_fd = from.as_fd().as_raw_fd();
    if unsafe { libc::lseek(from_fd, 0, libc::SEEK_SET) } < 0 {
        return Err(io::Error::last_os_error());
    }
    let flags = match mode {
        CopyMode::DataOnly => libc::COPYFILE_DATA,
        CopyMode::PreserveMetadata => {
            libc::COPYFILE_DATA | libc::COPYFILE_STAT | libc::COPYFILE_XATTR
        }
    };
    check_zero(unsafe {
        libc::fcopyfile(from_fd, to.as_fd().as_raw_fd(), std::ptr::null_mut(), flags)
    })
}
