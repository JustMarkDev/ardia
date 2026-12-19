use super::os_release::parse_linux_os_release;

pub(crate) fn os_label() -> Option<String> {
    if let Ok(contents) = std::fs::read_to_string("/etc/os-release")
        && let Some(parsed) = parse_linux_os_release(&contents)
    {
        return Some(parsed);
    }
    Some("Linux".to_owned())
}

pub(in crate::host) fn computer_name() -> Option<String> {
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
