use crate::OS_NAME;

pub(crate) fn os_label() -> Option<String> {
    let mut buffer = [0u8; 64];
    let mut size = buffer.len();
    let ok = unsafe {
        libc::sysctlbyname(
            c"kern.osproductversion".as_ptr(),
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
        return (!text.is_empty()).then(|| format!("{OS_NAME} {text}"));
    }
    None
}

pub(crate) fn computer_name() -> Option<String> {
    objc2::rc::autoreleasepool(|_| localized_host_name())
}

fn localized_host_name() -> Option<String> {
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2_foundation::NSString;
    if let Some(class) = AnyClass::get(c"NSHost") {
        let host: *mut AnyObject = unsafe { msg_send![class, currentHost] };
        if !host.is_null() {
            let name: Option<Retained<NSString>> = unsafe { msg_send![host, localizedName] };
            if let Some(name) = name.map(|n| n.to_string()).filter(|n| !n.is_empty()) {
                return Some(name);
            }
        }
    }
    None
}
