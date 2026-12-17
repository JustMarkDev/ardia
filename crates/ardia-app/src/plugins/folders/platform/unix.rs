use std::path::{Path, PathBuf};

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub const PLATFORM_ARTIFACT: &str = "macos-arm64";
#[cfg(all(target_os = "macos", target_arch = "x86_64"))]
pub const PLATFORM_ARTIFACT: &str = "macos-x64";
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub const PLATFORM_ARTIFACT: &str = "linux-x64";
#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
pub const PLATFORM_ARTIFACT: &str = "linux-arm64";

pub(in crate::plugins::folders) fn named_home() -> Option<std::ffi::OsString> {
    std::env::var_os("HOME")
}

pub fn account_home() -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
    let mut found: *mut libc::passwd = std::ptr::null_mut();
    let mut buffer = vec![0u8; 16 << 10];
    let status = unsafe {
        libc::getpwuid_r(
            libc::geteuid(),
            &mut entry,
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            &mut found,
        )
    };
    if status != 0 || found.is_null() || entry.pw_dir.is_null() {
        return None;
    }
    let dir = unsafe { std::ffi::CStr::from_ptr(entry.pw_dir) };
    let path = PathBuf::from(std::ffi::OsStr::from_bytes(dir.to_bytes()));
    path.is_absolute().then_some(path)
}

pub fn folder_id(path: &Path) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::metadata(path).ok()?;
    meta.is_dir()
        .then(|| format!("{}:{}", meta.dev(), meta.ino()))
}
