use std::cell::RefCell;
use std::sync::Once;

use block2::RcBlock;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2_foundation::{NSArray, NSString};

use ardia_state::TabId;

pub fn seen(tab: &TabId) -> bool {
    let Some(web) = crate::page::web_of(tab) else {
        return false;
    };
    unsafe {
        let hidden: bool = msg_send![&*web, isHiddenOrHasHiddenAncestor];
        if hidden {
            return false;
        }
        let window: Option<Retained<AnyObject>> = msg_send![&*web, window];
        let Some(window) = window else {
            return false;
        };
        if std::env::var_os("ARDIA_BACKGROUND").is_some_and(|v| !v.is_empty() && v != "0") {
            return true;
        }
        let state: usize = msg_send![&*window, occlusionState];
        let miniaturized: bool = msg_send![&*window, isMiniaturized];
        state & (1 << 1) != 0 && !miniaturized
    }
}

pub fn full_screen_state(tab: &TabId) -> isize {
    let Some(web) = crate::page::web_of(tab) else {
        return 0;
    };
    unsafe {
        let answers: bool = msg_send![&*web, respondsToSelector: objc2::sel!(fullscreenState)];
        if !answers {
            return 0;
        }
        msg_send![&*web, fullscreenState]
    }
}

pub fn held_in_full_screen(tab: &TabId, state: isize) -> Option<bool> {
    if state == 0 {
        return None;
    }
    let web = crate::page::web_of(tab)?;
    unsafe {
        let superview: Option<Retained<AnyObject>> = msg_send![&*web, superview];
        let superview = superview?;
        let class = NSString::from_class(superview.class());
        if class.to_string() == "GPUINativeViewContainer" {
            return None;
        }
        let window: Option<Retained<AnyObject>> = msg_send![&*web, window];
        let Some(window) = window else {
            return Some(false);
        };
        let state: usize = msg_send![&*window, occlusionState];
        Some(state & (1 << 1) != 0)
    }
}

unsafe extern "C" {
    fn ardia_pip_user_in_another_app() -> bool;
}

fn user_in() -> bool {
    !unsafe { ardia_pip_user_in_another_app() }
}

pub fn on_tab(tab: &TabId) -> bool {
    let Some(web) = crate::page::web_of(tab) else {
        return false;
    };
    let Some(apps) = AnyClass::get(c"NSApplication") else {
        return false;
    };
    unsafe {
        let app: *mut AnyObject = msg_send![apps, sharedApplication];
        if app.is_null() {
            return false;
        }
        let window: *mut AnyObject = msg_send![&*web, window];
        let key: *mut AnyObject = msg_send![app, keyWindow];
        super::back_on_tab(
            user_in(),
            (!window.is_null()).then_some(window as usize),
            (!key.is_null()).then_some(key as usize),
            |key| owner_window(key as *mut AnyObject),
        )
    }
}

fn owner_window(window: *mut AnyObject) -> Option<usize> {
    unsafe {
        let parent: *mut AnyObject = msg_send![window, parentWindow];
        let owner: *mut AnyObject = if parent.is_null() {
            msg_send![window, sheetParent]
        } else {
            parent
        };
        (!owner.is_null()).then_some(owner as usize)
    }
}

type SightChanged = std::rc::Rc<dyn Fn(bool)>;

thread_local! {
    static SIGHTS: RefCell<crate::media::WindowSights> = RefCell::new(crate::media::WindowSights::default());
    static CHANGED: RefCell<Option<SightChanged>> = const { RefCell::new(None) };
}

pub fn full_screen_changed() {
    let changed = CHANGED.with(|changed| changed.borrow().clone());
    if let Some(changed) = changed {
        changed(false);
    }
}

fn background() -> bool {
    std::env::var_os("ARDIA_BACKGROUND").is_some_and(|v| !v.is_empty() && v != "0")
}

unsafe fn shows(window: *mut AnyObject) -> bool {
    unsafe {
        let visible: bool = msg_send![window, isVisible];
        let miniaturized: bool = msg_send![window, isMiniaturized];
        if !visible || miniaturized {
            return false;
        }
        let state: usize = msg_send![window, occlusionState];
        let style: usize = msg_send![window, styleMask];
        state & (1 << 1) != 0 || style & (1 << 14) != 0
    }
}

fn note_window(window: *mut AnyObject) {
    if window.is_null() {
        return;
    }
    let shows = unsafe { shows(window) };
    SIGHTS.with(|sights| sights.borrow_mut().note(window as usize, shows));
}

fn note_every_window() {
    let Some(apps) = AnyClass::get(c"NSApplication") else {
        return;
    };
    unsafe {
        let app: *mut AnyObject = msg_send![apps, sharedApplication];
        if app.is_null() {
            return;
        }
        let windows: Option<Retained<NSArray<AnyObject>>> = msg_send![app, windows];
        for window in windows.iter().flat_map(|windows| windows.to_vec()) {
            note_window(Retained::as_ptr(&window).cast_mut());
        }
    }
}

pub fn window_seen(handle: ardia_engine::NativeWindowHandle) -> Option<bool> {
    if !crate::media::plausible_object(handle) {
        return None;
    }
    if background() {
        return Some(true);
    }
    let window = handle.0.cast::<AnyObject>();
    let miniaturized: bool = unsafe { msg_send![window, isMiniaturized] };
    if miniaturized {
        return Some(false);
    }
    Some(SIGHTS.with(|sights| sights.borrow().seen(window as usize)))
}

pub fn watch(changed: impl Fn(bool) + 'static) {
    static ONCE: Once = Once::new();
    let changed: SightChanged = std::rc::Rc::new(changed);
    CHANGED.with(|slot| {
        slot.borrow_mut().get_or_insert_with(|| changed.clone());
    });
    ONCE.call_once(|| {
        let Some(centers) = AnyClass::get(c"NSNotificationCenter") else {
            return;
        };
        unsafe {
            let center: Retained<AnyObject> = msg_send![centers, defaultCenter];
            for (name, scope) in [
                ("NSWindowDidChangeOcclusionStateNotification", Scope::Window),
                ("NSWindowDidMiniaturizeNotification", Scope::Window),
                ("NSWindowDidDeminiaturizeNotification", Scope::Window),
                ("NSWindowWillCloseNotification", Scope::Closing),
                ("NSWindowDidBecomeKeyNotification", Scope::Key),
                ("NSApplicationDidHideNotification", Scope::App),
                ("NSApplicationDidUnhideNotification", Scope::App),
                ("NSApplicationDidResignActiveNotification", Scope::App),
                (
                    "NSApplicationDidBecomeActiveNotification",
                    Scope::BecameActive,
                ),
            ] {
                let changed = changed.clone();
                let block = RcBlock::new(move |note: *mut AnyObject| {
                    let object: *mut AnyObject = if note.is_null() {
                        std::ptr::null_mut()
                    } else {
                        msg_send![note, object]
                    };
                    match scope {
                        Scope::Window => note_window(object),
                        Scope::Closing => {
                            SIGHTS.with(|sights| sights.borrow_mut().forget(object as usize))
                        }
                        Scope::App | Scope::BecameActive => note_every_window(),
                        Scope::Key => {}
                    }
                    changed(matches!(scope, Scope::BecameActive))
                });
                let observer: Option<Retained<AnyObject>> = msg_send![
                    &*center,
                    addObserverForName: &*NSString::from_str(name),
                    object: std::ptr::null::<AnyObject>(),
                    queue: std::ptr::null::<AnyObject>(),
                    usingBlock: &*block
                ];
                std::mem::forget(observer);
            }
        }
    });
}

#[derive(Clone, Copy)]
enum Scope {
    Window,
    Closing,
    Key,
    App,
    BecameActive,
}
