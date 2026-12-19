#[path = "../main_thread.rs"]
mod shared;
pub use shared::*;

pub mod mac {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};

    pub fn on_main_thread() -> bool {
        objc2::MainThreadMarker::new().is_some()
    }

    pub fn app() -> *mut AnyObject {
        unsafe { msg_send![class!(NSApplication), sharedApplication] }
    }

    pub fn app_active() -> bool {
        let app = app();
        !app.is_null() && unsafe { msg_send![app, isActive] }
    }
}
