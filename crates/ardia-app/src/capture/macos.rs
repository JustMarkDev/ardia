use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::NSPoint;

use crate::coordinator::AppCoordinator;
use ardia_state::TabId;

pub(crate) const SUPPORTED: bool = true;

const SCROLL_WHEEL: usize = 22;

pub(crate) fn forward_current_scroll(app: &AppCoordinator, tab: &TabId) {
    let Some(page) = app.tab_views(tab).and_then(|views| views.page_view) else {
        return;
    };
    let view = page.0.cast::<AnyObject>();
    if view.is_null() {
        return;
    }
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        if app.is_null() {
            return;
        }
        let event: *mut AnyObject = msg_send![app, currentEvent];
        if event.is_null() {
            return;
        }
        let kind: usize = msg_send![event, type];
        if kind != SCROLL_WHEEL {
            return;
        }
        let location: NSPoint = msg_send![event, locationInWindow];
        let holder: *mut AnyObject = msg_send![view, superview];
        let nothing: *const AnyObject = std::ptr::null();
        let local: NSPoint = if holder.is_null() {
            location
        } else {
            msg_send![holder, convertPoint: location, fromView: nothing]
        };
        let hit: *mut AnyObject = msg_send![view, hitTest: local];
        let target = if hit.is_null() { view } else { hit };
        let _: () = msg_send![target, scrollWheel: event];
    }
}
