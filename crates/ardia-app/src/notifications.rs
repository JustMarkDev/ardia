pub use ardia_webkit::notification::*;
use std::sync::Arc;

pub type PostFailure = PostDone;

#[cfg(any(target_os = "linux", windows))]
pub const MAX_TITLE_BYTES: usize = 1024;

#[cfg(any(target_os = "linux", windows))]
pub const MAX_BODY_BYTES: usize = 4096;

#[cfg(any(target_os = "linux", windows))]
const MAX_PENDING: usize = 16;

#[cfg(any(target_os = "linux", windows))]
fn has_pending_capacity(count: usize) -> bool {
    count < MAX_PENDING
}

#[cfg(any(target_os = "linux", windows))]
pub fn cut(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

#[cfg(any(target_os = "linux", windows))]
pub fn shown_body(note: &RichNotification) -> String {
    let body = match note.subtitle.as_deref().filter(|s| !s.is_empty()) {
        Some(subtitle) if note.body.is_empty() => subtitle.to_owned(),
        Some(subtitle) => format!("{subtitle}\n{}", note.body),
        None => note.body.clone(),
    };
    cut(&body, MAX_BODY_BYTES)
}

#[cfg(any(target_os = "linux", windows))]
#[derive(Default)]
pub(super) struct PostCancellation(std::sync::atomic::AtomicU8);

#[cfg(any(target_os = "linux", windows))]
impl PostCancellation {
    const WAITING: u8 = 0;
    const CANCELLED: u8 = 1;
    #[cfg(target_os = "linux")]
    const REMOVED: u8 = 2;
    const COMMITTED: u8 = 3;

    fn advance(&self, state: u8) -> bool {
        use std::sync::atomic::Ordering::Relaxed;
        self.0
            .compare_exchange(Self::WAITING, state, Relaxed, Relaxed)
            .is_ok()
    }

    pub(super) fn cancel(&self) -> bool {
        self.advance(Self::CANCELLED)
    }

    #[cfg(target_os = "linux")]
    pub(super) fn remove(&self) {
        self.advance(Self::REMOVED);
    }

    pub(super) fn commit(&self) -> bool {
        self.advance(Self::COMMITTED)
    }

    pub(super) fn explicitly_cancelled(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Relaxed) == Self::CANCELLED
    }

    #[cfg(target_os = "linux")]
    pub(super) fn cancelled(&self) -> bool {
        matches!(
            self.0.load(std::sync::atomic::Ordering::Relaxed),
            Self::CANCELLED | Self::REMOVED
        )
    }
}

pub trait Notifier: Send + Sync {
    fn post_rich_with_failure(
        &self,
        note: &RichNotification,
        done: PostDone,
        _failure: PostFailure,
    ) {
        self.post_rich_reporting(note, done);
    }

    fn post(&self, id: &str, title: &str, body: &str);
    fn remove(&self, ids: &[String]);

    fn cancel_queued_post(&self, _id: &str, _token: u64) -> bool {
        false
    }
    fn app_active(&self) -> bool;

    fn allows_posts(&self, answer: Box<dyn FnOnce(bool) + Send>) {
        crate::system_permissions::notifications_allowed(answer);
    }

    fn post_rich(&self, note: &RichNotification) {
        self.post(&note.id, &note.title, &note.body);
    }

    fn post_rich_reporting(&self, note: &RichNotification, done: PostDone) {
        self.post_rich(note);
        done(PostReport::default());
    }
}

#[cfg(target_os = "macos")]
pub fn install_responder(responder: Responder) {
    if macos::bundled() {
        macos::install_hub(responder);
    }
}

#[derive(Default)]
pub struct Silent;

impl Notifier for Silent {
    fn post(&self, _id: &str, _title: &str, _body: &str) {}
    fn remove(&self, _ids: &[String]) {}
    fn app_active(&self) -> bool {
        true
    }
}

pub fn system(background: bool, responder: Option<Responder>) -> Arc<dyn Notifier> {
    if cfg!(any(target_os = "linux", windows)) && background {
        return Arc::new(Silent);
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    let _ = responder;
    #[cfg(target_os = "macos")]
    if macos::bundled() {
        return Arc::new(macos::UserNotifications::default());
    }
    #[cfg(target_os = "linux")]
    {
        Arc::new(freedesktop::DesktopNotifications::answering(
            responder, None,
        ))
    }
    #[cfg(windows)]
    {
        Arc::new(toast::DesktopNotifications::answering(responder))
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    Arc::new(Silent)
}

#[cfg(target_os = "linux")]
#[path = "notifications_freedesktop.rs"]
pub mod freedesktop;

#[cfg(windows)]
#[path = "notifications_toast.rs"]
pub mod toast;

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::{CStr, CString};
    use std::sync::atomic::{AtomicBool, Ordering};

    use block2::RcBlock;
    use objc2::rc::autoreleasepool;
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use objc2::{class, msg_send};

    use super::Notifier;

    #[link(name = "UserNotifications", kind = "framework")]
    unsafe extern "C" {}

    const ALERT_AND_SOUND: usize = (1 << 1) | (1 << 2);

    unsafe fn ns_string(text: &str) -> *mut AnyObject {
        let Ok(text) = CString::new(text) else {
            return std::ptr::null_mut();
        };
        unsafe { msg_send![class!(NSString), stringWithUTF8String: text.as_ptr()] }
    }

    pub fn bundled() -> bool {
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

    use crate::webkit::notification_hub as hub;
    pub use crate::webkit::notification_hub::install_hub;

    #[derive(Default)]
    pub struct UserNotifications {
        asked: AtomicBool,
    }

    unsafe fn center() -> *mut AnyObject {
        unsafe { msg_send![class!(UNUserNotificationCenter), currentNotificationCenter] }
    }

    impl Notifier for UserNotifications {
        fn post(&self, id: &str, title: &str, body: &str) {
            autoreleasepool(|_| unsafe {
                let center = center();
                if center.is_null() {
                    return;
                }
                if !self.asked.swap(true, Ordering::AcqRel) {
                    let asked = RcBlock::new(|_granted: Bool, _error: *mut AnyObject| {});
                    let _: () = msg_send![center, requestAuthorizationWithOptions: ALERT_AND_SOUND, completionHandler: &*asked];
                }
                let content: *mut AnyObject = msg_send![class!(UNMutableNotificationContent), new];
                if content.is_null() {
                    return;
                }
                let _: () = msg_send![content, setTitle: ns_string(title)];
                let _: () = msg_send![content, setBody: ns_string(body)];
                let request: *mut AnyObject = msg_send![
                    class!(UNNotificationRequest),
                    requestWithIdentifier: ns_string(id),
                    content: content,
                    trigger: std::ptr::null_mut::<AnyObject>()
                ];
                let _: () = msg_send![content, release];
                if !request.is_null() {
                    let _: () = msg_send![center, addNotificationRequest: request, withCompletionHandler: std::ptr::null_mut::<AnyObject>()];
                }
            });
        }

        fn remove(&self, ids: &[String]) {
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
                let _: () =
                    msg_send![center, removePendingNotificationRequestsWithIdentifiers: list];
            });
        }

        fn post_rich(&self, note: &super::RichNotification) {
            hub::post_rich(note, &self.asked);
        }

        fn post_rich_reporting(&self, note: &super::RichNotification, done: super::PostDone) {
            hub::post_rich_reporting(note, &self.asked, done);
        }

        fn app_active(&self) -> bool {
            autoreleasepool(|_| unsafe {
                let app: *mut AnyObject =
                    msg_send![class!(NSRunningApplication), currentApplication];
                if app.is_null() {
                    return true;
                }
                let active: Bool = msg_send![app, isActive];
                active.as_bool()
            })
        }
    }
}

#[cfg(test)]
pub mod mock {
    use parking_lot::Mutex;

    use super::Notifier;

    #[derive(Default)]
    pub struct MockNotifier {
        pub active: Mutex<bool>,
        pub posted: Mutex<Vec<(String, String, String)>>,
        pub removed: Mutex<Vec<String>>,
    }

    impl Notifier for MockNotifier {
        fn post(&self, id: &str, title: &str, body: &str) {
            self.posted
                .lock()
                .push((id.into(), title.into(), body.into()));
        }

        fn remove(&self, ids: &[String]) {
            self.removed.lock().extend(ids.iter().cloned());
        }

        fn app_active(&self) -> bool {
            *self.active.lock()
        }
    }
}
