pub(super) fn exclusive_rename(from: &std::ffi::CStr, to: &std::ffi::CStr) -> bool {
    rename_into_dir(from, libc::AT_FDCWD, to)
}

pub(crate) fn rename_into_dir(
    _: &std::ffi::CStr,
    _: std::os::fd::RawFd,
    _: &std::ffi::CStr,
) -> bool {
    false
}
