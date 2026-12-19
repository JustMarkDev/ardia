use crate::telemetry::ENGINE_MATCH_KEY;

pub fn os_version() -> Option<String> {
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
        return Some(text).filter(|t| !t.is_empty());
    }
    None
}

pub fn boot_time_ms() -> Option<i64> {
    let name = c"kern.boottime";
    let mut value = libc::timeval {
        tv_sec: 0,
        tv_usec: 0,
    };
    let mut size = std::mem::size_of::<libc::timeval>();
    let ok = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            (&mut value as *mut libc::timeval).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    } == 0;
    if ok && value.tv_sec > 0 {
        return Some(value.tv_sec * 1000 + i64::from(value.tv_usec) / 1000);
    }
    None
}

pub(crate) fn recorded_engine_match() -> Option<String> {
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;

    let bundle: Option<Retained<AnyObject>> = unsafe { msg_send![class!(NSBundle), mainBundle] };
    let bundle = bundle?;
    let key = NSString::from_str(ENGINE_MATCH_KEY);
    let value: Option<Retained<AnyObject>> =
        unsafe { msg_send![&*bundle, objectForInfoDictionaryKey: &*key] };
    let value = value?;
    let is_string: bool = unsafe { msg_send![&*value, isKindOfClass: class!(NSString)] };
    if !is_string {
        return None;
    }
    let text: Retained<NSString> = unsafe { Retained::cast_unchecked(value) };
    Some(text.to_string())
}

pub fn memory_gb() -> Option<u64> {
    let name = c"hw.memsize";
    let mut value: u64 = 0;
    let mut size = std::mem::size_of::<u64>();
    let ok = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            (&mut value as *mut u64).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    } == 0;
    if ok && value > 0 {
        return Some(value.div_ceil(1 << 30));
    }
    None
}

pub(crate) fn share_native_consent() {
    ardia_engine::macos::platform::set_consent_epoch(&ardia_telemetry::consent_epoch());
}
