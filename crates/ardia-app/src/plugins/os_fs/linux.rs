use crate::plugins::os_fs::Published;

pub(crate) fn publish_staged(
    dir: std::os::fd::RawFd,
    staged: &std::ffi::CStr,
    name: &str,
) -> Published {
    let Ok(name) = std::ffi::CString::new(name) else {
        return Published::Failed;
    };
    let exchanged = unsafe {
        libc::renameat2(
            dir,
            staged.as_ptr(),
            dir,
            name.as_ptr(),
            libc::RENAME_EXCHANGE,
        ) == 0
    };
    if exchanged {
        Published::Exchanged
    } else {
        Published::Failed
    }
}
