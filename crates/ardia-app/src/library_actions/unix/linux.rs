pub(crate) fn exclusive_rename(from: &std::ffi::CStr, to: &std::ffi::CStr) -> bool {
    rename_into_dir(from, libc::AT_FDCWD, to)
}

pub(crate) fn rename_into_dir(
    src: &std::ffi::CStr,
    dir_fd: std::os::fd::RawFd,
    name: &std::ffi::CStr,
) -> bool {
    unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            src.as_ptr(),
            dir_fd,
            name.as_ptr(),
            libc::RENAME_NOREPLACE,
        ) == 0
    }
}
