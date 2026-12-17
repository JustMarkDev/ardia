pub(super) fn exclusive_rename(from: &std::ffi::CStr, to: &std::ffi::CStr) -> bool {
    unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) == 0 }
}
