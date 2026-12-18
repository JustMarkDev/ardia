use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, Bool, NSObject};
use objc2::{AnyThread, class, define_class, msg_send, sel};
use objc2_foundation::NSString;

const DOMAIN: &str = "com.apple.WindowManager";
const ENABLED_KEY: &str = "GloballyEnabled";
const NEW_VALUE_KEY: &str = "new";
const OBSERVE_NEW_VALUE: usize = 1;

const UNKNOWN: u8 = 0;
const OFF: u8 = 1;
const ON: u8 = 2;

static STATE: AtomicU8 = AtomicU8::new(UNKNOWN);
static WATCHING: AtomicBool = AtomicBool::new(false);

fn encoded(enabled: bool) -> u8 {
    if enabled { ON } else { OFF }
}

fn first_read(state: &AtomicU8, enabled: bool) {
    let _ = state.compare_exchange(
        UNKNOWN,
        encoded(enabled),
        Ordering::AcqRel,
        Ordering::Acquire,
    );
}

fn changed(state: &AtomicU8, enabled: bool) {
    state.store(encoded(enabled), Ordering::Release);
}

fn enabled_in(state: &AtomicU8) -> bool {
    state.load(Ordering::Acquire) == ON
}

pub(super) fn on() -> bool {
    enabled_in(&STATE)
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "ArdiaGpuiStageManagerWatcher"]
    struct StageManagerWatcher;

    impl StageManagerWatcher {
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe(
            &self,
            _key: Option<&NSString>,
            _object: Option<&AnyObject>,
            change: Option<&AnyObject>,
            _context: *mut c_void,
        ) {
            changed(&STATE, change.is_some_and(new_value_enabled));
        }
    }
);

fn new_value_enabled(change: &AnyObject) -> bool {
    let key = NSString::from_str(NEW_VALUE_KEY);
    let value: Option<Retained<AnyObject>> = unsafe { msg_send![change, objectForKey: &*key] };
    let Some(value) = value else {
        return false;
    };
    let answers: Bool = unsafe { msg_send![&*value, respondsToSelector: sel!(boolValue)] };
    answers.as_bool() && unsafe { msg_send![&*value, boolValue] }
}

fn suite() -> Option<Retained<AnyObject>> {
    let name = NSString::from_str(DOMAIN);
    let alloc: *mut AnyObject = unsafe { msg_send![class!(NSUserDefaults), alloc] };
    let made: *mut AnyObject = unsafe { msg_send![alloc, initWithSuiteName: &*name] };
    unsafe { Retained::from_raw(made) }
}

fn watch_off_main() {
    let Some(defaults) = suite() else {
        return;
    };
    let watcher: Option<Retained<StageManagerWatcher>> =
        unsafe { msg_send![StageManagerWatcher::alloc(), init] };
    let Some(watcher) = watcher else {
        return;
    };
    let key = NSString::from_str(ENABLED_KEY);
    let _: () = unsafe {
        msg_send![&*defaults, addObserver: &*watcher, forKeyPath: &*key, options: OBSERVE_NEW_VALUE, context: std::ptr::null_mut::<c_void>()]
    };
    let enabled: bool = unsafe { msg_send![&*defaults, boolForKey: &*key] };
    first_read(&STATE, enabled);
    std::mem::forget(watcher);
    std::mem::forget(defaults);
}

pub(super) fn watch() {
    if WATCHING.swap(true, Ordering::AcqRel) {
        return;
    }
    let started = crate::counted::thread_under("ardia-stage-manager", None, || {
        autoreleasepool(|_| watch_off_main());
    });
    if started.is_err() {
        WATCHING.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_manager_reads_off_until_the_first_read_lands() {
        let state = AtomicU8::new(UNKNOWN);
        assert!(!enabled_in(&state));
        first_read(&state, true);
        assert!(enabled_in(&state));
    }

    #[test]
    fn a_change_seen_before_the_first_read_lands_wins() {
        let state = AtomicU8::new(UNKNOWN);
        changed(&state, true);
        first_read(&state, false);
        assert!(enabled_in(&state));
    }

    #[test]
    fn every_change_after_the_first_read_is_kept() {
        let state = AtomicU8::new(UNKNOWN);
        first_read(&state, false);
        changed(&state, true);
        assert!(enabled_in(&state));
        changed(&state, false);
        assert!(!enabled_in(&state));
        first_read(&state, true);
        assert!(!enabled_in(&state));
    }
}
