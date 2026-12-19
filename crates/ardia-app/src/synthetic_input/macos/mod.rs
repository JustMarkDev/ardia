use gpui::{Keystroke, Modifiers, MouseButton};
use objc2_app_kit::NSEventType;
use serde_json::Value;

use crate::platform::synthetic_input_characters::native_key_characters;
use crate::synthetic_input::key_codes::native_key_code;
use crate::synthetic_input::{NativeKey, NativeMouse, NativeScroll, NativeText, Step};

mod native_view;

pub(crate) const SUPPORTS_CURSOR_UPDATE: bool = true;

pub(crate) fn needs_mixed_scroll_sequence(steps: &[Step]) -> bool {
    steps.iter().any(|s| s.native().is_some()) && steps.iter().any(|s| s.native().is_none())
}

pub(crate) fn add_status(status: &mut Value) {
    status["cursorUpdates"] = Value::from(native_view::completed());
}

fn modifier_flags(modifiers: Modifiers) -> objc2_app_kit::NSEventModifierFlags {
    use objc2_app_kit::NSEventModifierFlags as Flags;
    let mut flags = Flags::empty();
    for (on, flag) in [
        (modifiers.shift, Flags::Shift),
        (modifiers.control, Flags::Control),
        (modifiers.alt, Flags::Option),
        (modifiers.platform, Flags::Command),
        (modifiers.function, Flags::Function),
    ] {
        if on {
            flags |= flag;
        }
    }
    flags
}

fn native_key_flags(keystroke: &Keystroke) -> objc2_app_kit::NSEventModifierFlags {
    use objc2_app_kit::NSEventModifierFlags as Flags;
    let mut flags = modifier_flags(keystroke.modifiers);
    if matches!(keystroke.key.as_str(), "up" | "down" | "left" | "right") {
        flags |= Flags::Function | Flags::NumericPad;
    } else if matches!(
        keystroke.key.as_str(),
        "delete" | "home" | "end" | "pageup" | "pagedown"
    ) {
        flags |= Flags::Function;
    }
    flags
}

mod event_place {
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_core_foundation::CGPoint;
    use objc2_foundation::NSRect;
    use std::ffi::c_void;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSetLocation(event: *mut c_void, location: CGPoint);
        fn CGEventSetIntegerValueField(event: *mut c_void, field: u32, value: i64);
    }
    unsafe extern "C" {
        fn dlsym(handle: *mut c_void, symbol: *const std::ffi::c_char) -> *mut c_void;
    }
    const WINDOW_NUMBER: u32 = 51;

    #[derive(Clone, Copy, Debug)]
    pub struct EventPoints {
        pub in_window: CGPoint,
        screen_from_top: CGPoint,
        window_from_top: CGPoint,
    }

    pub fn points(window: &AnyObject, x: f32, y: f32) -> Option<EventPoints> {
        let content: *mut AnyObject = unsafe { msg_send![window, contentView] };
        if content.is_null() {
            return None;
        }
        let bounds: NSRect = unsafe { msg_send![content, bounds] };
        let in_content = CGPoint::new(f64::from(x), bounds.size.height - f64::from(y));
        let in_window: CGPoint = unsafe {
            msg_send![content, convertPoint: in_content, toView: std::ptr::null::<AnyObject>()]
        };
        let screen: CGPoint = unsafe { msg_send![window, convertPointToScreen: in_window] };
        let screens: Option<Retained<AnyObject>> = unsafe { msg_send![class!(NSScreen), screens] };
        let main_height = screens
            .and_then(|screens| {
                let first: Option<Retained<AnyObject>> =
                    unsafe { msg_send![&*screens, firstObject] };
                first
            })
            .map(|screen| {
                let frame: NSRect = unsafe { msg_send![&*screen, frame] };
                frame.size.height
            })
            .unwrap_or(0.0);
        let window_frame: NSRect = unsafe { msg_send![window, frame] };
        Some(EventPoints {
            in_window,
            screen_from_top: CGPoint::new(screen.x, main_height - screen.y),
            window_from_top: CGPoint::new(in_window.x, window_frame.size.height - in_window.y),
        })
    }

    pub fn place(event: *mut c_void, points: &EventPoints, window_number: isize) {
        const RTLD_DEFAULT: *mut c_void = -2isize as *mut c_void;
        let set_window_location =
            unsafe { dlsym(RTLD_DEFAULT, c"CGEventSetWindowLocation".as_ptr()) };
        unsafe {
            CGEventSetLocation(event, points.screen_from_top);
            CGEventSetIntegerValueField(event, WINDOW_NUMBER, window_number as i64);
            if !set_window_location.is_null() {
                let set_window_location = std::mem::transmute::<
                    *mut c_void,
                    unsafe extern "C" fn(*mut c_void, CGPoint),
                >(set_window_location);
                set_window_location(event, points.window_from_top);
            }
        }
    }
}

pub fn post_native_scrolls(window_number: isize, scrolls: &[NativeScroll]) -> usize {
    dispatch_scrolls(window_number, scrolls, ScrollDelivery::Queued)
}

enum ScrollDelivery {
    Queued,
    Synchronous,
}

fn dispatch_scrolls(
    window_number: isize,
    scrolls: &[NativeScroll],
    delivery: ScrollDelivery,
) -> usize {
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use std::ffi::c_void;

    #[repr(C)]
    struct CgEventRef([u8; 0]);

    unsafe impl objc2::encode::RefEncode for CgEventRef {
        const ENCODING_REF: objc2::encode::Encoding =
            objc2::encode::Encoding::Pointer(&objc2::encode::Encoding::Struct("__CGEvent", &[]));
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventCreateScrollWheelEvent2(
            source: *const c_void,
            units: u32,
            wheel_count: u32,
            wheel1: i32,
            wheel2: i32,
            wheel3: i32,
        ) -> *mut c_void;
        fn CGEventSetIntegerValueField(event: *mut c_void, field: u32, value: i64);
        fn CGEventSetDoubleValueField(event: *mut c_void, field: u32, value: f64);
        fn CGEventSetFlags(event: *mut c_void, flags: u64);
        fn CGEventSetTimestamp(event: *mut c_void, timestamp: u64);
    }
    unsafe extern "C" {
        fn clock_gettime_nsec_np(clock: u32) -> u64;
    }
    const CLOCK_UPTIME_RAW: u32 = 8;
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(object: *const c_void);
    }

    const PIXEL_UNITS: u32 = 0;
    const IS_CONTINUOUS: u32 = 88;
    const FIXED_DELTA_Y: u32 = 93;
    const FIXED_DELTA_X: u32 = 94;
    const SCROLL_PHASE: u32 = 99;
    const MOMENTUM_PHASE: u32 = 123;

    fn cg_phase(phase: gpui::ScrollPhase) -> i64 {
        match phase {
            gpui::ScrollPhase::Began => 1,
            gpui::ScrollPhase::Changed => 2,
            gpui::ScrollPhase::Ended => 4,
            gpui::ScrollPhase::Cancelled => 8,
            gpui::ScrollPhase::MayBegin => 128,
            _ => 0,
        }
    }

    fn cg_momentum(phase: gpui::ScrollPhase) -> i64 {
        match phase {
            gpui::ScrollPhase::Began => 1,
            gpui::ScrollPhase::Changed | gpui::ScrollPhase::Stationary => 2,
            gpui::ScrollPhase::Ended | gpui::ScrollPhase::Cancelled => 3,
            _ => 0,
        }
    }

    let app: *mut AnyObject = unsafe { msg_send![class!(NSApplication), sharedApplication] };
    let window: Option<Retained<AnyObject>> =
        unsafe { msg_send![app, windowWithWindowNumber: window_number] };
    let Some(window) = window else {
        return 0;
    };
    let mut delivered = 0;
    for scroll in scrolls {
        let Some(points) = event_place::points(&window, scroll.x, scroll.y) else {
            continue;
        };
        let event = unsafe {
            CGEventCreateScrollWheelEvent2(
                std::ptr::null(),
                PIXEL_UNITS,
                2,
                scroll.dy.round() as i32,
                scroll.dx.round() as i32,
                0,
            )
        };
        if event.is_null() {
            continue;
        }
        unsafe {
            CGEventSetTimestamp(event, clock_gettime_nsec_np(CLOCK_UPTIME_RAW));
            CGEventSetFlags(event, modifier_flags(scroll.modifiers).bits() as u64);
            CGEventSetIntegerValueField(event, IS_CONTINUOUS, 1);
            CGEventSetDoubleValueField(event, FIXED_DELTA_Y, f64::from(scroll.dy));
            CGEventSetDoubleValueField(event, FIXED_DELTA_X, f64::from(scroll.dx));
            CGEventSetIntegerValueField(event, SCROLL_PHASE, cg_phase(scroll.phase));
            CGEventSetIntegerValueField(event, MOMENTUM_PHASE, cg_momentum(scroll.momentum));
        }
        event_place::place(event, &points, window_number);
        let ns_event: Option<Retained<AnyObject>> =
            unsafe { msg_send![class!(NSEvent), eventWithCGEvent: event.cast::<CgEventRef>()] };
        unsafe { CFRelease(event) };
        if let Some(ns_event) = ns_event {
            let _: () = unsafe {
                match delivery {
                    ScrollDelivery::Queued => msg_send![app, postEvent: &*ns_event, atStart: false],
                    ScrollDelivery::Synchronous => msg_send![app, sendEvent: &*ns_event],
                }
            };
            delivered += 1;
        }
    }
    delivered
}

pub fn deliver_through_appkit(window_number: isize, step: &Step) -> bool {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send, sel};
    use objc2_foundation::{NSPoint, NSRange, NSString};

    if let Step::NativeScroll(scroll) = step {
        return dispatch_scrolls(
            window_number,
            std::slice::from_ref(scroll),
            ScrollDelivery::Synchronous,
        ) == 1;
    }
    let app: *mut AnyObject = unsafe { msg_send![class!(NSApplication), sharedApplication] };
    let window: Option<Retained<AnyObject>> =
        unsafe { msg_send![app, windowWithWindowNumber: window_number] };
    let Some(window) = window else {
        return false;
    };
    let range = |pair: Option<(usize, usize)>| match pair {
        Some((location, length)) => NSRange::new(location, length),
        None => NSRange::new(usize::MAX >> 1, 0),
    };
    match step {
        Step::NativeKey(NativeKey { keystroke, down }) => {
            let (Some(code), Some((typed, ignoring))) = (
                native_key_code(&keystroke.key),
                native_key_characters(keystroke),
            ) else {
                return false;
            };
            let flags = native_key_flags(keystroke);
            let typed = NSString::from_str(&typed);
            let ignoring = NSString::from_str(&ignoring);
            let timestamp: f64 = unsafe {
                let info: *mut AnyObject = msg_send![class!(NSProcessInfo), processInfo];
                msg_send![info, systemUptime]
            };
            let event: Option<Retained<AnyObject>> = unsafe {
                msg_send![
                    class!(NSEvent),
                    keyEventWithType: if *down { NSEventType::KeyDown } else { NSEventType::KeyUp },
                    location: NSPoint::new(0.0, 0.0),
                    modifierFlags: flags,
                    timestamp: timestamp,
                    windowNumber: window_number,
                    context: std::ptr::null::<AnyObject>(),
                    characters: &*typed,
                    charactersIgnoringModifiers: &*ignoring,
                    isARepeat: false,
                    keyCode: code
                ]
            };
            let Some(event) = event else {
                return false;
            };
            let m = keystroke.modifiers;
            if *down && (m.platform || m.control || m.alt) {
                let performed: Bool = unsafe { msg_send![&*window, performKeyEquivalent: &*event] };
                if performed.as_bool() {
                    return true;
                }
                let menu: *mut AnyObject = unsafe { msg_send![app, mainMenu] };
                if !menu.is_null() {
                    let performed: Bool = unsafe { msg_send![menu, performKeyEquivalent: &*event] };
                    if performed.as_bool() {
                        return true;
                    }
                }
            }
            let _: () = unsafe { msg_send![&*window, sendEvent: &*event] };
            true
        }
        Step::NativeText(text) => {
            let responder: *mut AnyObject = unsafe { msg_send![&*window, firstResponder] };
            if responder.is_null() {
                return false;
            }
            let selector = match text {
                NativeText::Insert { .. } => sel!(insertText:replacementRange:),
                NativeText::Mark { .. } => sel!(setMarkedText:selectedRange:replacementRange:),
                NativeText::Unmark => sel!(unmarkText),
            };
            let answers: Bool = unsafe { msg_send![responder, respondsToSelector: selector] };
            if !answers.as_bool() {
                return false;
            }
            match text {
                NativeText::Insert { text, replacing } => {
                    let text = NSString::from_str(text);
                    let _: () = unsafe {
                        msg_send![responder, insertText: &*text, replacementRange: range(*replacing)]
                    };
                }
                NativeText::Mark {
                    text,
                    selected,
                    replacing,
                } => {
                    let text = NSString::from_str(text);
                    let _: () = unsafe {
                        msg_send![
                            responder,
                            setMarkedText: &*text,
                            selectedRange: range(Some(*selected)),
                            replacementRange: range(*replacing)
                        ]
                    };
                }
                NativeText::Unmark => {
                    let _: () = unsafe { msg_send![responder, unmarkText] };
                }
            }
            true
        }
        Step::CursorUpdate => native_view::cursor_update(&window, window_number),
        Step::FocusGpuiView => native_view::focus_gpui(&window),
        Step::NativeMouse(mouse) => post_native_mouse(&window, window_number, mouse),
        _ => false,
    }
}

fn post_native_mouse(
    window: &objc2::runtime::AnyObject,
    window_number: isize,
    mouse: &NativeMouse,
) -> bool {
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_core_foundation::CGPoint;
    use std::ffi::c_void;

    #[repr(C)]
    struct CgEventRef([u8; 0]);

    unsafe impl objc2::encode::RefEncode for CgEventRef {
        const ENCODING_REF: objc2::encode::Encoding =
            objc2::encode::Encoding::Pointer(&objc2::encode::Encoding::Struct("__CGEvent", &[]));
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventCreateMouseEvent(
            source: *const c_void,
            kind: u32,
            location: CGPoint,
            button: u32,
        ) -> *mut c_void;
        fn CGEventSetFlags(event: *mut c_void, flags: u64);
        fn CGEventSetIntegerValueField(event: *mut c_void, field: u32, value: i64);
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(object: *const c_void);
    }
    const CLICK_STATE: u32 = 1;
    const BUTTON_NUMBER: u32 = 3;

    let (kind, button) = match (mouse.button, mouse.down) {
        (MouseButton::Right, _) if mouse.dragged => (NSEventType::RightMouseDragged, 1),
        (MouseButton::Middle, _) if mouse.dragged => (NSEventType::OtherMouseDragged, 2),
        _ if mouse.dragged => (NSEventType::LeftMouseDragged, 0),
        (MouseButton::Right, true) => (NSEventType::RightMouseDown, 1),
        (MouseButton::Right, false) => (NSEventType::RightMouseUp, 1),
        (MouseButton::Middle, true) => (NSEventType::OtherMouseDown, 2),
        (MouseButton::Middle, false) => (NSEventType::OtherMouseUp, 2),
        (_, true) => (NSEventType::LeftMouseDown, 0),
        (_, false) => (NSEventType::LeftMouseUp, 0),
    };
    let Some(points) = event_place::points(window, mouse.x, mouse.y) else {
        return false;
    };
    let event = unsafe {
        CGEventCreateMouseEvent(
            std::ptr::null(),
            kind.0 as u32,
            CGPoint::new(0.0, 0.0),
            button,
        )
    };
    if event.is_null() {
        return false;
    }
    unsafe {
        CGEventSetFlags(event, modifier_flags(mouse.modifiers).bits() as u64);
        CGEventSetIntegerValueField(event, CLICK_STATE, mouse.clicks as i64);
        CGEventSetIntegerValueField(event, BUTTON_NUMBER, i64::from(button));
    }
    event_place::place(event, &points, window_number);
    let ns_event: Option<Retained<AnyObject>> =
        unsafe { msg_send![class!(NSEvent), eventWithCGEvent: event.cast::<CgEventRef>()] };
    unsafe { CFRelease(event) };
    let Some(ns_event) = ns_event else {
        return false;
    };
    let button_number: isize = unsafe { msg_send![&*ns_event, buttonNumber] };
    let landed: CGPoint = unsafe { msg_send![&*ns_event, locationInWindow] };
    let off = (landed.x - points.in_window.x)
        .abs()
        .max((landed.y - points.in_window.y).abs());
    if button_number != button as isize || off > 0.5 {
        log::warn!(
            "native click landed at {landed:?} for {:?} (button {button_number})",
            points.in_window
        );
        return false;
    }
    if mouse.button == MouseButton::Right {
        let app: Option<Retained<AnyObject>> =
            unsafe { msg_send![class!(NSApplication), sharedApplication] };
        let Some(app) = app else {
            return false;
        };
        crate::mouse_gestures::driving(|| {
            let _: () = unsafe { msg_send![&*app, sendEvent: &*ns_event] };
        });
        return true;
    }
    let _: () = unsafe { msg_send![window, sendEvent: &*ns_event] };
    true
}

#[cfg(test)]
mod tests;
