pub(crate) fn exchange(dir: std::os::fd::RawFd, staged: &std::ffi::CStr, name: &str) -> bool {
    let Ok(name) = std::ffi::CString::new(name) else {
        return false;
    };
    unsafe {
        libc::renameat2(
            dir,
            staged.as_ptr(),
            dir,
            name.as_ptr(),
            libc::RENAME_EXCHANGE,
        ) == 0
    }
}
