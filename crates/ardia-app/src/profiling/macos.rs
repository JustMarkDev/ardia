use crate::profiling::input_wait;

pub(crate) fn watch_input_waits() {
    use std::ptr::NonNull;
    use std::sync::Once;

    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_app_kit::{NSEvent, NSEventType};

    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let carried = crate::counted::carried();
        let handler = RcBlock::new(move |event: NonNull<NSEvent>| -> *mut NSEvent {
            let _counting = carried.enter();
            let at = unsafe { event.as_ref() }.timestamp();
            let info: Retained<AnyObject> =
                unsafe { msg_send![class!(NSProcessInfo), processInfo] };
            let now: f64 = unsafe { msg_send![&*info, systemUptime] };
            if let Some(waited) = input_wait(at, now) {
                ardia_profile::input_waited(waited);
            }
            event.as_ptr()
        });
        let mask: u64 = (1 << NSEventType::KeyDown.0)
            | (1 << NSEventType::LeftMouseDown.0)
            | (1 << NSEventType::LeftMouseUp.0);
        let monitor: Option<Retained<AnyObject>> = unsafe {
            msg_send![class!(NSEvent), addLocalMonitorForEventsMatchingMask: mask, handler: &*handler]
        };
        std::mem::forget(monitor);
        std::mem::forget(handler);
    });
}

pub(crate) fn watch_app_active() {
    use std::ptr::NonNull;
    use std::sync::Once;

    use block2::RcBlock;
    use objc2::runtime::AnyObject;

    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        ardia_profile::set_app_active(crate::main_thread::mac::app_active());
        for (name, active) in [
            ("NSApplicationDidBecomeActiveNotification", true),
            ("NSApplicationDidResignActiveNotification", false),
        ] {
            let handler = RcBlock::new(move |_: NonNull<AnyObject>| {
                ardia_profile::set_app_active(active);
            });
            crate::note_center::observe_forever(
                crate::note_center::Center::App,
                name,
                crate::note_center::Queue::Posting,
                &handler,
            );
        }
    });
}
