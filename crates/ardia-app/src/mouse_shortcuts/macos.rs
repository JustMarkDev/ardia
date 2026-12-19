use std::sync::Weak;

use crate::coordinator::AppCoordinator;
use crate::host_window::backend::ns_window_of;
use crate::mouse_shortcuts::{MouseEventKind, coordinator, handle};

pub fn window_number_of(window: &gpui::Window) -> Option<isize> {
    let ns_window = ns_window_of(window)?;
    Some(unsafe { objc2::msg_send![&*ns_window, windowNumber] })
}

pub fn install(coordinator_ref: Weak<AppCoordinator>) {
    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_app_kit::{NSEvent, NSEventType};

    if coordinator().set(coordinator_ref).is_err() {
        return;
    }
    let handler = RcBlock::new(|event: std::ptr::NonNull<NSEvent>| -> *mut NSEvent {
        let shown = unsafe { event.as_ref() };
        let kind = match shown.r#type() {
            NSEventType::OtherMouseDown => MouseEventKind::Down,
            NSEventType::OtherMouseDragged => MouseEventKind::Dragged,
            NSEventType::OtherMouseUp => MouseEventKind::Up,
            _ => return event.as_ptr(),
        };
        let button = shown.buttonNumber() as i64;
        let flags = shown.modifierFlags().0 as u64;
        let window: Option<Retained<AnyObject>> = unsafe { msg_send![shown, window] };
        let in_settings = window.as_ref().is_some_and(|window| {
            let title: Option<Retained<objc2_foundation::NSString>> =
                unsafe { msg_send![&**window, title] };
            title.is_some_and(|title| title.to_string() == "Settings")
        });
        let number: isize = unsafe { msg_send![shown, windowNumber] };
        let window_number = (number > 0).then_some(number);
        let at = shown.locationInWindow();
        let lands_on = || crate::webkit::page::page_under_press(window.as_deref(), at);
        if handle(kind, button, flags, in_settings, window_number, lands_on) {
            std::ptr::null_mut()
        } else {
            event.as_ptr()
        }
    });
    let mask: u64 = (1 << NSEventType::OtherMouseDown.0)
        | (1 << NSEventType::OtherMouseDragged.0)
        | (1 << NSEventType::OtherMouseUp.0);
    let monitor: Option<Retained<AnyObject>> = unsafe {
        msg_send![class!(NSEvent), addLocalMonitorForEventsMatchingMask: mask, handler: &*handler]
    };
    std::mem::forget(monitor);
    std::mem::forget(handler);
}
