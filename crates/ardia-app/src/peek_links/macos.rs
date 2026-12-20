use std::time::Instant;

use crate::platform::pointer_input::keys_of;
use crate::pointer::{PointerButton, PointerPhase, note_button, note_input};

pub(crate) fn install() {
    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType};

    let handler = RcBlock::new(|event: std::ptr::NonNull<NSEvent>| -> *mut NSEvent {
        let shown = unsafe { event.as_ref() };
        match shown.r#type() {
            NSEventType::LeftMouseDown => {
                note_button(
                    PointerPhase::Down,
                    PointerButton::Left,
                    keys_of(shown.modifierFlags()),
                    Instant::now(),
                );
                if shown
                    .modifierFlags()
                    .contains(NSEventModifierFlags::Control)
                {
                    let at = shown.locationInWindow();
                    crate::content_blocker::menu_pick::note_right_press(
                        shown.windowNumber(),
                        [at.x, at.y],
                        Instant::now(),
                    );
                }
                if ardia_ui::press_telemetry::awaits_page_press()
                    && let Some(tab) = crate::scroll_zoom::page_tab_under(shown)
                {
                    ardia_ui::press_telemetry::note_page_press(tab.as_str());
                }
            }
            NSEventType::LeftMouseUp => note_button(
                PointerPhase::Up,
                PointerButton::Left,
                keys_of(shown.modifierFlags()),
                Instant::now(),
            ),
            NSEventType::RightMouseDown => {
                let now = Instant::now();
                note_button(
                    PointerPhase::Down,
                    PointerButton::Right,
                    keys_of(shown.modifierFlags()),
                    now,
                );
                let at = shown.locationInWindow();
                crate::content_blocker::menu_pick::note_right_press(
                    shown.windowNumber(),
                    [at.x, at.y],
                    now,
                );
            }
            _ => note_input(Instant::now()),
        }
        event.as_ptr()
    });
    let mask: u64 = (1 << NSEventType::LeftMouseDown.0)
        | (1 << NSEventType::LeftMouseUp.0)
        | (1 << NSEventType::RightMouseDown.0)
        | (1 << NSEventType::OtherMouseDown.0)
        | (1 << NSEventType::OtherMouseUp.0)
        | (1 << NSEventType::KeyDown.0);
    let monitor: Option<Retained<AnyObject>> = unsafe {
        msg_send![class!(NSEvent), addLocalMonitorForEventsMatchingMask: mask, handler: &*handler]
    };
    std::mem::forget(monitor);
    std::mem::forget(handler);
}
