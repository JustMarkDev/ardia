use std::ffi::CStr;
use std::io;
use std::os::fd::RawFd;

pub(in crate::atomic) fn rename_excl_cstr(
    _from_dir: RawFd,
    _from: &CStr,
    _to_dir: RawFd,
    _to: &CStr,
) -> io::Result<()> {
    Err(io::Error::from_raw_os_error(libc::ENOTSUP))
}
