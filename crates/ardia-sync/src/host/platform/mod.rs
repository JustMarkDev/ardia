#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod native;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod native;
#[cfg(windows)]
#[path = "windows.rs"]
mod native;
#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
#[path = "other.rs"]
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
pub(crate) fn parse_linux_os_release(contents: &str) -> Option<String> {
    let mut name = None;
    for line in contents.lines() {
        let Some((key, raw)) = line.trim().split_once('=') else {
            continue;
        };
        let value = raw.trim().trim_matches('"').trim_matches('\'').trim();
        if value.is_empty() {
            continue;
        }
        if key == "PRETTY_NAME" {
            return Some(format_linux_os_label(value));
        }
        if key == "NAME" && name.is_none() {
            name = Some(format_linux_os_label(value));
        }
    }
    name
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn format_linux_os_label(distro: &str) -> String {
    if distro.to_ascii_lowercase().starts_with("linux") {
        distro.to_owned()
    } else {
        format!("Linux ({distro})")
    }
}
