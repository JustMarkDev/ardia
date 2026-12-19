use std::cell::RefCell;
use std::ptr::NonNull;

use block2::RcBlock;
use objc2::rc::{Retained, Weak};
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_app_kit::{NSEvent, NSEventType};

thread_local! {
    static PRESSED_IN: RefCell<Vec<(u16, Weak<AnyObject>)>> = const { RefCell::new(Vec::new()) };
    static MONITOR: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
}

fn still_open(window: &AnyObject) -> bool {
    unsafe {
        let visible: bool = msg_send![window, isVisible];
        let miniaturized: bool = msg_send![window, isMiniaturized];
        visible || miniaturized
    }
}

fn forget(key: u16) {
    PRESSED_IN.with_borrow_mut(|held| held.retain(|(code, _)| *code != key));
}

fn outlived_its_window(event: &NSEvent) -> bool {
    let key = event.keyCode();
    if event.r#type() == NSEventType::KeyUp {
        forget(key);
        return false;
    }
    if !event.isARepeat() {
        let window: Option<Retained<AnyObject>> = unsafe { msg_send![event, window] };
        PRESSED_IN.with_borrow_mut(|held| {
            held.retain(|(code, _)| *code != key);
            if let Some(window) = window.as_ref() {
                held.push((key, Weak::from_retained(window)));
            }
        });
        return false;
    }
    let pressed_in = PRESSED_IN.with_borrow(|held| {
        held.iter()
            .find(|(code, _)| *code == key)
            .map(|(_, origin)| origin.clone())
    });
    let Some(pressed_in) = pressed_in else {
        return false;
    };
    pressed_in
        .load()
        .is_none_or(|pressed_in| !still_open(&pressed_in))
}

pub fn install() {
    if objc2_foundation::MainThreadMarker::new().is_none() || MONITOR.with_borrow(Option::is_some) {
        return;
    }
    let handler = RcBlock::new(|event: NonNull<NSEvent>| -> *mut NSEvent {
        if outlived_its_window(unsafe { event.as_ref() }) {
            std::ptr::null_mut()
        } else {
            event.as_ptr()
        }
    });
    let mask: u64 = (1 << NSEventType::KeyDown.0) | (1 << NSEventType::KeyUp.0);
    MONITOR.set(unsafe {
        msg_send![class!(NSEvent), addLocalMonitorForEventsMatchingMask: mask, handler: &*handler]
    });
}
