use std::ffi::{CStr, CString};
use std::sync::Arc;

use objc2::rc::autoreleasepool;
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2::{class, msg_send};

use crate::notifications::{Notifier, PostDone, Responder, RichNotification, Silent};
use crate::webkit::notification_hub as hub;

pub fn system(_background: bool, _responder: Option<Responder>) -> Arc<dyn Notifier> {
    if bundled() {
        Arc::new(UserNotifications)
    } else {
        Arc::new(Silent)
    }
}

pub fn install_responder(responder: Responder) {
    if bundled() {
        hub::install_hub(responder);
    }
}

#[link(name = "UserNotifications", kind = "framework")]
unsafe extern "C" {}

unsafe fn ns_string(text: &str) -> *mut AnyObject {
    let Ok(text) = CString::new(text) else {
        return std::ptr::null_mut();
    };
    unsafe { msg_send![class!(NSString), stringWithUTF8String: text.as_ptr()] }
}

fn bundled() -> bool {
    autoreleasepool(|_| unsafe {
        let bundle: *mut AnyObject = msg_send![class!(NSBundle), mainBundle];
        if bundle.is_null() {
            return false;
        }
        let id: *mut AnyObject = msg_send![bundle, bundleIdentifier];
        if id.is_null() {
            return false;
        }
        let text: *const std::ffi::c_char = msg_send![id, UTF8String];
        !text.is_null()
            && !CStr::from_ptr(text).to_bytes().is_empty()
            && AnyClass::get(c"UNUserNotificationCenter").is_some()
    })
}

struct UserNotifications;

unsafe fn center() -> *mut AnyObject {
    unsafe { msg_send![class!(UNUserNotificationCenter), currentNotificationCenter] }
}

impl Notifier for UserNotifications {
    fn post(&self, id: &str, title: &str, body: &str) {
        hub::post_rich(&RichNotification {
            id: id.to_owned(),
            title: title.to_owned(),
            body: body.to_owned(),
            silent: true,
            ..RichNotification::default()
        });
    }

    fn remove(&self, ids: &[String]) {
        hub::withdraw_waiting(ids);
        autoreleasepool(|_| unsafe {
            let center = center();
            if center.is_null() {
                return;
            }
            let strings: Vec<*mut AnyObject> = ids
                .iter()
                .map(|id| ns_string(id))
                .filter(|s| !s.is_null())
                .collect();
            let list: *mut AnyObject = msg_send![class!(NSArray), arrayWithObjects: strings.as_ptr(), count: strings.len()];
            let _: () = msg_send![center, removeDeliveredNotificationsWithIdentifiers: list];
            let _: () = msg_send![center, removePendingNotificationRequestsWithIdentifiers: list];
        });
    }

    fn cancel_queued_post(&self, id: &str, token: u64) -> bool {
        hub::cancel_waiting(id, token)
    }

    fn post_rich(&self, note: &RichNotification) {
        hub::post_rich(note);
    }

    fn post_rich_reporting(&self, note: &RichNotification, done: PostDone) {
        hub::post_rich_reporting(note, done);
    }

    fn app_active(&self) -> bool {
        autoreleasepool(|_| unsafe {
            let app: *mut AnyObject = msg_send![class!(NSRunningApplication), currentApplication];
            if app.is_null() {
                return true;
            }
            let active: Bool = msg_send![app, isActive];
            active.as_bool()
        })
    }
}
