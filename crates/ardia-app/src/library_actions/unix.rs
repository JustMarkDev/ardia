use ardia_state::downloads::FileIdentity;

#[cfg(target_os = "linux")]
#[path = "unix/linux.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "unix/macos.rs"]
mod platform;
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod platform {
    pub(super) fn exclusive_rename(_: &std::ffi::CStr, _: &std::ffi::CStr) -> bool {
        false
    }
}

pub(super) fn open_without_following(path: &str) -> Option<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    use std::os::unix::fs::OpenOptionsExt as _;
    options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    options.open(path).ok()
}

pub(super) fn identity_without_following(path: &std::path::Path) -> Option<FileIdentity> {
    if path.as_os_str().is_empty() {
        return None;
    }
    std::fs::symlink_metadata(path)
        .ok()
        .map(|found| FileIdentity::from_metadata(&found))
}

pub(super) fn regular_file_identity(path: &std::path::Path) -> Option<FileIdentity> {
    if path.as_os_str().is_empty() {
        return None;
    }
    let meta = std::fs::symlink_metadata(path).ok()?;
    meta.is_file().then(|| FileIdentity::from_metadata(&meta))
}

pub(crate) fn exclusive_rename_path(
    from: impl AsRef<std::path::Path>,
    to: impl AsRef<std::path::Path>,
) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let c_path = |path: &std::path::Path| std::ffi::CString::new(path.as_os_str().as_bytes());
    let (Ok(c_from), Ok(c_to)) = (c_path(from.as_ref()), c_path(to.as_ref())) else {
        return false;
    };
    platform::exclusive_rename(&c_from, &c_to)
}
