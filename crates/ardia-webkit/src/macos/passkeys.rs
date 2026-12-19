use std::ffi::c_void;
use std::sync::OnceLock;

use objc2::runtime::{AnyClass, AnyObject, Bool, Sel};
use objc2::{msg_send, sel};
use objc2_foundation::NSString;

use crate::passkeys::ENTITLEMENT;

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    fn SecTaskCreateFromSelf(allocator: *const c_void) -> *mut c_void;
    fn SecTaskCopyValueForEntitlement(
        task: *mut c_void,
        entitlement: *const c_void,
        error: *mut *mut c_void,
    ) -> *mut c_void;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(value: *const c_void);
    fn CFBooleanGetValue(value: *const c_void) -> u8;
    fn CFGetTypeID(value: *const c_void) -> usize;
    fn CFBooleanGetTypeID() -> usize;
}

#[link(name = "AuthenticationServices", kind = "framework")]
unsafe extern "C" {}

pub fn entitled() -> bool {
    static ENTITLED: OnceLock<bool> = OnceLock::new();
    *ENTITLED.get_or_init(|| unsafe {
        let task = SecTaskCreateFromSelf(std::ptr::null());
        if task.is_null() {
            return false;
        }
        let name = NSString::from_str(ENTITLEMENT);
        let value = SecTaskCopyValueForEntitlement(
            task,
            (&*name as *const NSString).cast(),
            std::ptr::null_mut(),
        );
        CFRelease(task);
        if value.is_null() {
            return false;
        }
        let yes = CFGetTypeID(value) == CFBooleanGetTypeID() && CFBooleanGetValue(value) != 0;
        CFRelease(value);
        yes
    })
}

fn manager_class() -> Option<&'static AnyClass> {
    AnyClass::get(c"ASAuthorizationWebBrowserPublicKeyCredentialManager")
}

fn device_configured() -> bool {
    let Some(class) = manager_class() else {
        return true;
    };
    let selector: Sel = sel!(isDeviceConfiguredForPasskeys);
    let responds: Bool = unsafe { msg_send![class, respondsToSelector: selector] };
    if !responds.as_bool() {
        return true;
    }
    let configured: Bool = unsafe { msg_send![class, isDeviceConfiguredForPasskeys] };
    configured.as_bool()
}

fn manager() -> Option<objc2::rc::Retained<AnyObject>> {
    let class = manager_class()?;
    unsafe { msg_send![class, new] }
}

pub fn access() -> Option<(bool, isize)> {
    if !entitled() {
        return None;
    }
    let state: isize = match manager() {
        Some(manager) => unsafe { msg_send![&*manager, authorizationStateForPlatformCredentials] },
        None => 2,
    };
    Some((device_configured(), state))
}

pub fn request(done: impl FnOnce() + Send + 'static) {
    if !entitled() || !device_configured() {
        done();
        return;
    }
    let Some(manager) = manager() else {
        done();
        return;
    };
    let slot = std::sync::Mutex::new(Some(done));
    let carried = crate::counted::carried();
    let reply = block2::RcBlock::new(move |_state: isize| {
        let _counting = carried.enter();
        if let Some(done) = slot.lock().ok().and_then(|mut slot| slot.take()) {
            done();
        }
    });
    unsafe {
        let _: () = msg_send![&*manager, requestAuthorizationForPublicKeyCredentials: &*reply];
    }
}
