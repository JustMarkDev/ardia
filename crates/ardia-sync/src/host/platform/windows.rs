use super::format_windows_os_version;

pub(crate) fn os_label() -> Option<String> {
    let key = windows_registry::LOCAL_MACHINE
        .open(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
        .ok();
    let build = key
        .as_ref()
        .and_then(|k| k.get_string("CurrentBuildNumber").ok())
        .and_then(|s| s.trim().parse::<u32>().ok())
        .unwrap_or(0);
    let display = key
        .as_ref()
        .and_then(|k| k.get_string("DisplayVersion").ok());
    Some(format_windows_os_version(build, display.as_deref()))
}

pub(crate) fn ordinary_default_folder() -> Option<std::path::PathBuf> {
    crate::cloud_folders::default_windows_sync_folder()
}

pub(in crate::host) fn computer_name() -> Option<String> {
    use windows_sys::Win32::System::SystemInformation::{
        COMPUTER_NAME_FORMAT, ComputerNameDnsHostname, ComputerNamePhysicalNetBIOS,
        GetComputerNameExW,
    };

    fn query(format: COMPUTER_NAME_FORMAT) -> Option<String> {
        let mut len = 0u32;
        let _ = unsafe { GetComputerNameExW(format, std::ptr::null_mut(), &mut len) };
        if len == 0 || len > 1024 {
            return None;
        }
        let mut buf = vec![0u16; len as usize];
        let mut cap = len;
        if unsafe { GetComputerNameExW(format, buf.as_mut_ptr(), &mut cap) } == 0 {
            return None;
        }
        let text = String::from_utf16_lossy(&buf[..(cap as usize).min(buf.len())]);
        let trimmed = text.trim_end_matches('\0').trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    }

    query(ComputerNameDnsHostname).or_else(|| query(ComputerNamePhysicalNetBIOS))
}
