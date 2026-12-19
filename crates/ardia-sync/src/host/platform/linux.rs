#[cfg(not(test))]
#[path = "os_release.rs"]
mod os_release;
#[cfg(test)]
use crate::host::os_release;
use os_release::parse_linux_os_release;

pub(crate) fn os_label() -> Option<String> {
    if let Ok(contents) = std::fs::read_to_string("/etc/os-release")
        && let Some(parsed) = parse_linux_os_release(&contents)
    {
        return Some(parsed);
    }
    Some("Linux".to_owned())
}

pub(crate) fn computer_name() -> Option<String> {
    let mut buffer = [0u8; 256];
    if unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len()) } == 0
        && let Ok(name) = std::ffi::CStr::from_bytes_until_nul(&buffer)
        && let Ok(name) = name.to_str().map(str::trim)
        && !name.is_empty()
    {
        return Some(name.to_owned());
    }
    None
}

#[test]
fn device_name_uses_the_linux_hostname() {
    let hostname = std::fs::read("/proc/sys/kernel/hostname").unwrap();
    let expected = std::str::from_utf8(&hostname)
        .ok()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or("This Computer");
    assert_eq!(crate::device_name(), expected);
}
