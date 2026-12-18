use std::ffi::CStr;
use std::io;
use std::os::fd::RawFd;

use crate::atomic::check_zero;

pub(in crate::atomic) fn rename_excl_cstr(
    from_dir: RawFd,
    from: &CStr,
    to_dir: RawFd,
    to: &CStr,
) -> io::Result<()> {
    check_zero(unsafe {
        libc::renameat2(
            from_dir,
            from.as_ptr(),
            to_dir,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    })
}
