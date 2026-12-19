use std::ptr::NonNull;
use std::sync::Once;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send};

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceSecondsSinceLastEventType(source: i32, event_type: u32) -> f64;
}

const HID_SYSTEM_STATE: i32 = 1;
const ANY_INPUT: u32 = u32::MAX;

pub fn seconds_since_input() -> f64 {
    let seconds = unsafe { CGEventSourceSecondsSinceLastEventType(HID_SYSTEM_STATE, ANY_INPUT) };
    if seconds.is_finite() {
        seconds.max(0.0)
    } else {
        0.0
    }
}

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {
    static NSApp: *mut AnyObject;
}

fn app_active() -> bool {
    let app = unsafe { NSApp };
    if app.is_null() {
        return false;
    }
    let active: Bool = unsafe { msg_send![app, isActive] };
    active.as_bool()
}

fn add_observer(center: &AnyObject, name: &str, run: impl Fn() + 'static) {
    let block = RcBlock::new(move |_: NonNull<AnyObject>| run());
    std::mem::forget(crate::note_center::observe_on(
        center,
        name,
        None,
        crate::note_center::Queue::Main,
        &block,
    ));
}

pub fn observe() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        crate::control_signals::note_app_active(app_active());
        let center: Option<Retained<AnyObject>> =
            msg_send![class!(NSNotificationCenter), defaultCenter];
        if let Some(center) = center {
            add_observer(&center, "NSApplicationDidBecomeActiveNotification", || {
                crate::control_signals::note_app_active(true)
            });
            add_observer(&center, "NSApplicationDidResignActiveNotification", || {
                crate::control_signals::note_app_active(false)
            });
        }
        let workspace: Option<Retained<AnyObject>> =
            msg_send![class!(NSWorkspace), sharedWorkspace];
        let Some(workspace) = workspace else {
            return;
        };
        let center: Option<Retained<AnyObject>> = msg_send![&*workspace, notificationCenter];
        if let Some(center) = center {
            add_observer(&center, "NSWorkspaceWillSleepNotification", || {
                crate::control_signals::note_sleep(true)
            });
            add_observer(&center, "NSWorkspaceDidWakeNotification", || {
                crate::control_signals::note_sleep(false)
            });
        }
    });
}
