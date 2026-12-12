use std::ffi::c_void;
use std::ptr::NonNull;

use ardia_engine::Modifiers;
use ardia_engine::macos::{HostedWindowRoutes, SuperCall};
use gpui_platform::macos_hosted_window;
use objc2::{MainThreadOnly, msg_send, rc::Retained};
use objc2_app_kit::{
    NSApplication, NSEvent, NSEventType, NSNormalWindowLevel, NSWindow, NSWindowCollectionBehavior,
    NSWindowOrderingMode, NSWindowStyleMask,
};
use objc2_foundation::NSArray;

const WINDOW_CYCLE_KEY_CODE: u16 = 50;

fn is_window_cycle_shortcut(key_code: u16, modifiers: Modifiers) -> bool {
    key_code == WINDOW_CYCLE_KEY_CODE
        && (modifiers.chord() == Modifiers::COMMAND
            || modifiers.chord() == Modifiers::COMMAND | Modifiers::SHIFT)
}

fn participates_in_cycle(window: &NSWindow) -> bool {
    let behavior = window.collectionBehavior();
    !behavior.contains(NSWindowCollectionBehavior::IgnoresCycle)
        && (window.level() == NSNormalWindowLevel
            || behavior.contains(NSWindowCollectionBehavior::ParticipatesInCycle))
        && window.isVisible()
        && !window.isMiniaturized()
        && window.isOnActiveSpace()
        && window.canBecomeKeyWindow()
        && window.parentWindow().is_none()
        && window.attachedSheet().is_none()
        && !window.styleMask().contains(NSWindowStyleMask::FullScreen)
}

fn cycle_window(current: &NSWindow, reverse: bool) -> bool {
    let app = NSApplication::sharedApplication(current.mtm());
    if app.modalWindow().is_some() || !participates_in_cycle(current) {
        return false;
    }
    let windows: Retained<NSArray<NSWindow>> = unsafe { msg_send![&*app, orderedWindows] };
    let mut others = windows
        .iter()
        .filter(|w| !std::ptr::eq(&**w, current) && participates_in_cycle(w));
    let Some(next) = others.next() else {
        return false;
    };
    if let Some(last) = others.last() {
        if reverse {
            last.makeKeyAndOrderFront(None);
            return true;
        }
        current.orderWindow_relativeTo(NSWindowOrderingMode::Below, last.windowNumber());
    }
    next.makeKeyAndOrderFront(None);
    true
}

#[derive(Clone, Copy, Debug, Default)]
pub struct GpuiInputRoutes;

impl HostedWindowRoutes for GpuiInputRoutes {
    fn send_event(
        &self,
        window: NonNull<c_void>,
        event: NonNull<c_void>,
        call_super: SuperCall<'_, ()>,
    ) {
        unsafe { macos_hosted_window::send_event(window, event, || call_super.call()) }
    }

    fn key_down(
        &self,
        window: NonNull<c_void>,
        event: NonNull<c_void>,
        call_super: SuperCall<'_, ()>,
    ) {
        unsafe { macos_hosted_window::key_down(window, event, || call_super.call()) }
    }

    fn make_first_responder(
        &self,
        window: NonNull<c_void>,
        responder: Option<NonNull<c_void>>,
        call_super: SuperCall<'_, bool>,
    ) -> bool {
        unsafe {
            macos_hosted_window::make_first_responder(window, responder, || call_super.call())
        }
    }

    fn perform_key_equivalent(
        &self,
        window: NonNull<c_void>,
        event: NonNull<c_void>,
        call_super: SuperCall<'_, bool>,
    ) -> bool {
        let native_event = unsafe { event.cast::<NSEvent>().as_ref() };
        let modifiers = Modifiers(native_event.modifierFlags().bits() as u32);
        if native_event.r#type() == NSEventType::KeyDown
            && is_window_cycle_shortcut(native_event.keyCode(), modifiers)
        {
            let current = unsafe { window.cast::<NSWindow>().as_ref() };
            if call_super.call() || cycle_window(current, modifiers.contains(Modifiers::SHIFT)) {
                return true;
            }
            return unsafe { macos_hosted_window::perform_key_equivalent(window, event, || false) };
        }
        unsafe { macos_hosted_window::perform_key_equivalent(window, event, || call_super.call()) }
    }
}

pub fn main_window() -> Option<usize> {
    use objc2::runtime::AnyObject;

    #[link(name = "AppKit", kind = "framework")]
    unsafe extern "C" {
        static NSApp: *mut AnyObject;
    }

    if unsafe { libc::pthread_main_np() } == 0 {
        return None;
    }
    let app = unsafe { NSApp };
    if app.is_null() {
        return None;
    }
    let window: *mut AnyObject = unsafe { objc2::msg_send![app, mainWindow] };
    (!window.is_null()).then_some(window as usize)
}

#[cfg(test)]
mod tests {
    use super::{Modifiers, is_window_cycle_shortcut};

    #[test]
    fn window_cycle_uses_the_physical_key_across_keyboard_layouts() {
        let cmd = Modifiers::COMMAND;
        assert!(is_window_cycle_shortcut(50, cmd));
        assert!(is_window_cycle_shortcut(50, cmd | Modifiers::SHIFT));
        assert!(is_window_cycle_shortcut(50, cmd | Modifiers::CAPS_LOCK));
        assert!(!is_window_cycle_shortcut(50, Modifiers::NONE));
        assert!(!is_window_cycle_shortcut(49, cmd));
        for extra in [Modifiers::OPTION, Modifiers::CONTROL, Modifiers::FUNCTION] {
            assert!(!is_window_cycle_shortcut(50, cmd | extra));
            assert!(!is_window_cycle_shortcut(
                50,
                cmd | Modifiers::SHIFT | extra
            ));
        }
    }
}
