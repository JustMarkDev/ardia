use crate::content_blocker::menu_pick::{MENU_TITLE, RightPress};
use crate::coordinator::AppCoordinator;

pub(crate) fn pointer_in_view(
    view: ardia_engine::NativeViewHandle,
    press: Option<RightPress>,
) -> Option<([f64; 2], [f64; 2], bool)> {
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Bool};
    use objc2_foundation::{NSPoint, NSRect};

    let view = view.0.cast::<AnyObject>();
    if view.is_null() {
        return None;
    }
    unsafe {
        let window: Option<Retained<AnyObject>> = msg_send![view, window];
        let window = window?;
        let in_window: NSPoint = match press {
            Some(press) => {
                let number: isize = msg_send![&*window, windowNumber];
                if number != press.window {
                    return None;
                }
                NSPoint::new(press.at_point[0], press.at_point[1])
            }
            None => msg_send![&*window, mouseLocationOutsideOfEventStream],
        };
        let nothing: *const AnyObject = std::ptr::null();
        let local: NSPoint = msg_send![view, convertPoint: in_window, fromView: nothing];
        let bounds: NSRect = msg_send![view, bounds];
        let flipped: Bool = msg_send![view, isFlipped];
        Some((
            [local.x - bounds.origin.x, local.y - bounds.origin.y],
            [bounds.size.width, bounds.size.height],
            flipped.as_bool(),
        ))
    }
}

pub fn watch_menu_picks(me: std::sync::Weak<AppCoordinator>) {
    use std::ptr::NonNull;
    use std::sync::Once;

    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Sel};
    use objc2::{class, msg_send, sel};
    use objc2_foundation::NSString;

    static WATCHING: Once = Once::new();
    WATCHING.call_once(|| unsafe {
        let block = RcBlock::new(move |note: NonNull<AnyObject>| {
            let info: Option<Retained<AnyObject>> = msg_send![note.as_ptr(), userInfo];
            let Some(info) = info else {
                return;
            };
            let key = NSString::from_str("MenuItem");
            let item: Option<Retained<AnyObject>> = msg_send![&*info, objectForKey: &*key];
            let Some(item) = item else {
                return;
            };
            let is_item: bool = msg_send![&*item, isKindOfClass: class!(NSMenuItem)];
            if !is_item {
                return;
            }
            let action: Option<Sel> = msg_send![&*item, action];
            if action != Some(sel!(itemSelected:)) {
                return;
            }
            let title: Option<Retained<NSString>> = msg_send![&*item, title];
            if title.is_none_or(|title| title.to_string() != MENU_TITLE) {
                return;
            }
            if let Some(coordinator) = me.upgrade() {
                coordinator.hide_element_menu_picked();
            }
        });
        crate::note_center::observe_forever(
            crate::note_center::Center::App,
            "NSMenuDidSendActionNotification",
            crate::note_center::Queue::Main,
            &block,
        );
    });
}
