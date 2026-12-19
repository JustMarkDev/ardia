use ardia_state::air_traffic::LinkSource;

pub fn current_sender() -> LinkSource {
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2_app_kit::NSRunningApplication;

    let internet_class = u32::from_be_bytes(*b"GURL");
    let get_url = u32::from_be_bytes(*b"GURL");
    let core_class = u32::from_be_bytes(*b"aevt");
    let open_documents = u32::from_be_bytes(*b"odoc");
    let pid = unsafe {
        let Some(manager_class) = AnyClass::get(c"NSAppleEventManager") else {
            return LinkSource::default();
        };
        let manager: *mut AnyObject = msg_send![manager_class, sharedAppleEventManager];
        if manager.is_null() {
            return LinkSource::default();
        }
        let event: *mut AnyObject = msg_send![manager, currentAppleEvent];
        if event.is_null() {
            return LinkSource::default();
        }
        let class: u32 = msg_send![event, eventClass];
        let id: u32 = msg_send![event, eventID];
        let wanted = (class == internet_class && id == get_url)
            || (class == core_class && id == open_documents);
        if !wanted {
            return LinkSource::default();
        }
        let mut pid: i32 = 0;
        let token: *mut AnyObject =
            msg_send![event, attributeDescriptorForKeyword: u32::from_be_bytes(*b"tokn")];
        if !token.is_null() {
            let data: *mut AnyObject = msg_send![token, data];
            if !data.is_null() {
                let length: usize = msg_send![data, length];
                let bytes: *const u32 = msg_send![data, bytes];
                if length == 32 && !bytes.is_null() {
                    pid = *bytes.add(5) as i32;
                }
            }
        }
        if pid <= 0 {
            let sender: *mut AnyObject =
                msg_send![event, attributeDescriptorForKeyword: u32::from_be_bytes(*b"spid")];
            if !sender.is_null() {
                pid = msg_send![sender, int32Value];
            }
        }
        pid
    };
    if pid <= 0 {
        return LinkSource::default();
    }
    let app = NSRunningApplication::runningApplicationWithProcessIdentifier(pid);
    let bundle_id = app
        .as_ref()
        .and_then(|a| a.bundleIdentifier())
        .map(|b| b.to_string());
    let name = app
        .as_ref()
        .and_then(|a| a.localizedName())
        .map(|n| n.to_string())
        .filter(|n| !n.is_empty())
        .or_else(|| process_name(pid));
    LinkSource {
        bundle_id,
        app_name: name,
    }
}

fn process_name(pid: i32) -> Option<String> {
    let mut buffer = [0u8; 64];
    let written = unsafe { libc::proc_name(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
    (written > 0)
        .then(|| String::from_utf8_lossy(&buffer[..written as usize]).into_owned())
        .filter(|n| !n.is_empty())
}
