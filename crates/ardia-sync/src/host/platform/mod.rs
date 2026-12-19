#[cfg_attr(target_os = "linux", path = "linux.rs")]
#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod native;

pub(super) use native::computer_name;
#[cfg(windows)]
pub(crate) use native::ordinary_default_folder;
pub(crate) use native::os_label;

#[cfg(not(windows))]
pub(crate) fn ordinary_default_folder() -> Option<std::path::PathBuf> {
    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_default();
    crate::vault::icloud_default_folder(&home)
}

#[cfg(any(windows, test))]
pub(crate) fn format_windows_os_version(build: u32, display_version: Option<&str>) -> String {
    let base = if build >= 22_000 {
        "Windows 11"
    } else if build > 0 {
        "Windows 10"
    } else {
        "Windows"
    };
    match display_version.map(str::trim).filter(|v| !v.is_empty()) {
        Some(ver) => format!("{base} {ver}"),
        None => base.to_owned(),
    }
}

#[cfg(any(target_os = "linux", test))]
pub(crate) mod os_release;
