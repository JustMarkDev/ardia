use objc2::{
    class, msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject},
};
use objc2_app_kit::{NSEvent, NSEventType, NSView};
use objc2_foundation::{NSObjectProtocol, NSPoint};
use std::sync::atomic::{AtomicUsize, Ordering};

static COMPLETED: AtomicUsize = AtomicUsize::new(0);

pub(super) fn completed() -> usize {
    COMPLETED.load(Ordering::Relaxed)
}

fn gpui_view(window: &AnyObject) -> Option<Retained<NSView>> {
    let content: Option<Retained<NSView>> = unsafe { msg_send![window, contentView] };
    let mut pending = vec![content?];
    while let Some(view) = pending.pop() {
        if view.isKindOfClass(class!(GPUIView)) {
            return Some(view);
        }
        pending.extend(view.subviews().iter());
    }
    None
}

pub(super) fn focus_gpui(window: &AnyObject) -> bool {
    gpui_view(window).is_some_and(|view| unsafe { msg_send![window, makeFirstResponder: &*view] })
}

pub(super) fn cursor_update(window: &AnyObject, number: isize) -> bool {
    let Some(gpui) = gpui_view(window) else {
        return false;
    };
    let Some(host) = (unsafe { gpui.superview() }) else {
        return false;
    };
    let Some(class) = AnyClass::get(c"GPUINativeViewContainer") else {
        return false;
    };
    let Some(container) = host
        .subviews()
        .iter()
        .skip_while(|v| *v != gpui)
        .find(|v| !v.isHidden() && v.isKindOfClass(class))
    else {
        return false;
    };
    let frame = container.frame();
    let center = NSPoint::new(
        frame.origin.x + frame.size.width / 2.,
        frame.origin.y + frame.size.height / 2.,
    );
    let at = host.convertPoint_toView(center, None);
    let parent = unsafe { host.superview() };
    let Some(hit) = host.hitTest(host.convertPoint_toView(center, parent.as_deref())) else {
        return false;
    };
    let Some(page) = container.subviews().iter().find(|v| hit.isDescendantOf(v)) else {
        return false;
    };
    unsafe {
        let cursor: Option<Retained<NSEvent>> = msg_send![
            class!(NSEvent), enterExitEventWithType: NSEventType::CursorUpdate,
            location: at, modifierFlags: 0usize, timestamp: 0f64, windowNumber: number,
            context: std::ptr::null::<AnyObject>(), eventNumber: 0isize, trackingNumber: 0isize,
            userData: std::ptr::null_mut::<std::ffi::c_void>()
        ];
        let other: Option<Retained<NSEvent>> = msg_send![
            class!(NSEvent), mouseEventWithType: NSEventType::OtherMouseDown,
            location: at, modifierFlags: 0usize, timestamp: 0f64, windowNumber: number,
            context: std::ptr::null::<AnyObject>(), eventNumber: 0isize, clickCount: 1isize, pressure: 1f32
        ];
        let (Some(cursor), Some(other)) = (cursor, other) else {
            return false;
        };
        hit.cursorUpdate(&cursor);
        let _: () = msg_send![super(&*page, class!(NSView)), otherMouseDown: &*other];
    }
    COMPLETED.fetch_add(1, Ordering::Relaxed);
    true
}
