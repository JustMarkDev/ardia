use std::sync::mpsc;
use std::time::Duration;

pub(crate) fn evaluate(reason: &str) -> bool {
    objc2::rc::autoreleasepool(|_| ask(reason))
}

fn ask(reason: &str) -> bool {
    use block2::RcBlock;
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use objc2_foundation::NSString;
    const DEVICE_OWNER_AUTHENTICATION: isize = 2;
    unsafe {
        libc::dlopen(
            c"/System/Library/Frameworks/LocalAuthentication.framework/LocalAuthentication"
                .as_ptr(),
            libc::RTLD_LAZY,
        );
    }
    let Some(class) = AnyClass::get(c"LAContext") else {
        return false;
    };
    let context: Option<Retained<AnyObject>> = unsafe { msg_send![class, new] };
    let Some(context) = context else { return false };
    let mut problem: *mut AnyObject = std::ptr::null_mut();
    let can: bool = unsafe {
        msg_send![&*context, canEvaluatePolicy: DEVICE_OWNER_AUTHENTICATION, error: &mut problem]
    };
    if !can {
        log::warn!("[sync] device owner check unavailable");
        return false;
    }
    let (sender, receiver) = mpsc::sync_channel(1);
    let block = RcBlock::new(move |granted: Bool, _error: *mut AnyObject| {
        let _ = sender.send(granted.as_bool());
    });
    let reason = NSString::from_str(reason);
    let _: () = unsafe {
        msg_send![&*context, evaluatePolicy: DEVICE_OWNER_AUTHENTICATION, localizedReason: &*reason, reply: &*block]
    };
    let granted = receiver
        .recv_timeout(Duration::from_secs(600))
        .unwrap_or(false);
    drop(context);
    granted
}
