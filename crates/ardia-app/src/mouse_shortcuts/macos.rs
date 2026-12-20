use std::sync::Weak;

use crate::coordinator::AppCoordinator;
use crate::host_window::backend::ns_window_of;
use crate::mouse_shortcuts::{coordinator, handle, is_settings_window};

pub fn window_number_of(window: &gpui::Window) -> Option<isize> {
    let ns_window = ns_window_of(window)?;
    Some(unsafe { objc2::msg_send![&*ns_window, windowNumber] })
}

pub fn native_number_of(window: &gpui::Window) -> Option<isize> {
    window_number_of(window)
}

pub fn install(coordinator_ref: Weak<AppCoordinator>) {
    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_app_kit::{NSEvent, NSEventType};

    use crate::platform::pointer_input::{button_of, keys_of, phase_of};

    if coordinator().set(coordinator_ref).is_err() {
        return;
    }
    let handler = RcBlock::new(|event: std::ptr::NonNull<NSEvent>| -> *mut NSEvent {
        let shown = unsafe { event.as_ref() };
        let kind = shown.r#type();
        let other = matches!(
            kind,
            NSEventType::OtherMouseDown
                | NSEventType::OtherMouseDragged
                | NSEventType::OtherMouseUp
        );
        let (Some(phase), Some(button), true) = (phase_of(kind), button_of(shown), other) else {
            return event.as_ptr();
        };
        let keys = keys_of(shown.modifierFlags());
        let window: Option<Retained<AnyObject>> = unsafe { msg_send![shown, window] };
        let number: isize = unsafe { msg_send![shown, windowNumber] };
        let window_number = (number > 0).then_some(number);
        let in_settings = window_number.is_some_and(is_settings_window);
        let at = shown.locationInWindow();
        let lands_on = || crate::webkit::page::page_under_press(window.as_deref(), at);
        if handle(phase, button, keys, in_settings, window_number, lands_on) {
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
