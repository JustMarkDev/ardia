pub(super) fn exclusive_rename(from: &std::ffi::CStr, to: &std::ffi::CStr) -> bool {
    unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        ) == 0
    }
}
