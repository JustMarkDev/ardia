use std::io::Result;
use std::os::fd::{AsRawFd, OwnedFd};

use crate::beneath::checked;

pub(crate) fn open_relative(
    dir: &OwnedFd,
    name: &std::ffi::CStr,
    flags: libc::c_int,
    mode: libc::mode_t,
) -> Result<OwnedFd> {
    checked(unsafe {
        libc::openat(
            dir.as_raw_fd(),
            name.as_ptr(),
            flags,
            libc::c_uint::from(mode),
        )
    })
}
