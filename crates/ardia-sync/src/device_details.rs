use super::adapters::DeviceDetails;
use super::{COMPUTER_TITLE, OS_NAME};

pub fn device_name() -> String {
    #[cfg(target_os = "macos")]
    {
        use objc2::msg_send;
        use objc2::rc::Retained;
        use objc2::runtime::{AnyClass, AnyObject};
        use objc2_foundation::NSString;
        if let Some(class) = AnyClass::get(c"NSHost") {
            let host: *mut AnyObject = unsafe { msg_send![class, currentHost] };
            if !host.is_null() {
                let name: Option<Retained<NSString>> = unsafe { msg_send![host, localizedName] };
                if let Some(name) = name.map(|n| n.to_string()).filter(|n| !n.is_empty()) {
                    return name;
                }
            }
        }
    }
    format!("This {COMPUTER_TITLE}")
}

pub fn this_device_details(version: String) -> DeviceDetails {
    let version = Some(version);
    let os = os_version().map(|v| format!("{OS_NAME} {v}"));
    DeviceDetails { version, os }
}

fn os_version() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let name = c"kern.osproductversion";
        let mut buffer = [0u8; 64];
        let mut size = buffer.len();
        let ok = unsafe {
            libc::sysctlbyname(
                name.as_ptr(),
                buffer.as_mut_ptr().cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        } == 0;
        if ok {
            let text = String::from_utf8_lossy(&buffer[..size])
                .trim_end_matches('\0')
                .trim()
                .to_owned();
            return (!text.is_empty()).then_some(text);
        }
    }
    None
}
