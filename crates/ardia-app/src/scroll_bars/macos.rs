use std::sync::OnceLock;
use std::sync::atomic::Ordering;

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::{class, msg_send, sel};
use objc2_foundation::NSString;

use crate::scroll_bars::{self, THIN, thin};

type Preferred = unsafe extern "C-unwind" fn(&AnyClass, Sel) -> isize;

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {
    static NSPreferredScrollerStyleDidChangeNotification: &'static NSString;
}

static SYSTEM: OnceLock<Option<Preferred>> = OnceLock::new();

fn show_scroll_bars() -> Option<String> {
    unsafe {
        let defaults: Retained<AnyObject> = msg_send![class!(NSUserDefaults), standardUserDefaults];
        let key = NSString::from_str("AppleShowScrollBars");
        let value: Option<Retained<NSString>> = msg_send![&*defaults, stringForKey: &*key];
        value.map(|value| value.to_string())
    }
}

unsafe extern "C-unwind" fn preferred(class: &AnyClass, cmd: Sel) -> isize {
    let system = match SYSTEM.get().copied().flatten() {
        Some(system) => unsafe { system(class, cmd) },
        None => scroll_bars::LEGACY_STYLE,
    };
    if !THIN.load(Ordering::Acquire) {
        return system;
    }
    scroll_bars::style(true, show_scroll_bars().as_deref(), system)
}

fn install() -> bool {
    SYSTEM
        .get_or_init(|| {
            let method = class!(NSScroller).class_method(sel!(preferredScrollerStyle))?;
            let replacement: Preferred = preferred;
            let original = unsafe {
                method.set_implementation(std::mem::transmute::<Preferred, Imp>(replacement))
            };
            Some(unsafe { std::mem::transmute::<Imp, Preferred>(original) })
        })
        .is_some()
}

fn announce() {
    unsafe {
        let center: Retained<AnyObject> = msg_send![class!(NSNotificationCenter), defaultCenter];
        let nothing: *const AnyObject = std::ptr::null();
        let _: () = msg_send![
            &*center,
            postNotificationName: NSPreferredScrollerStyleDidChangeNotification,
            object: nothing
        ];
    }
}

#[cfg(test)]
fn preferred_style() -> isize {
    unsafe { msg_send![class!(NSScroller), preferredScrollerStyle] }
}

pub(crate) fn can_apply() -> bool {
    objc2_foundation::MainThreadMarker::new().is_some()
}

pub fn set(on: bool) -> bool {
    if on == thin() {
        return false;
    }
    if on && !install() {
        return false;
    }
    THIN.store(on, Ordering::Release);
    announce();
    true
}

#[cfg(test)]
mod tests {
    use super::{preferred_style, set, show_scroll_bars};
    use crate::scroll_bars::style;

    #[test]
    fn choosing_thin_makes_nsscroller_prefer_overlay_and_system_gives_it_back() {
        let system = preferred_style();
        assert!(!set(false));
        assert_eq!(preferred_style(), system);
        assert!(set(true));
        assert!(!set(true));
        let always = show_scroll_bars();
        assert_eq!(preferred_style(), style(true, always.as_deref(), system));
        assert!(set(false));
        assert_eq!(preferred_style(), system);
    }
}
