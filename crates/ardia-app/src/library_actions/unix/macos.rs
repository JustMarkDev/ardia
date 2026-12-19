pub(crate) fn exclusive_rename(from: &std::ffi::CStr, to: &std::ffi::CStr) -> bool {
    unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) == 0 }
}

#[cfg(test)]
pub(crate) fn rename_into_dir(
    src: &std::ffi::CStr,
    dir_fd: std::os::fd::RawFd,
    name: &std::ffi::CStr,
) -> bool {
    unsafe {
        libc::renameatx_np(
            libc::AT_FDCWD,
            src.as_ptr(),
            dir_fd,
            name.as_ptr(),
            libc::RENAME_EXCL,
        ) == 0
    }
}
