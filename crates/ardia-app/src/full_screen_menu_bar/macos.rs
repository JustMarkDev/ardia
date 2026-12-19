use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::Once;

use crate::host_window::backend::ns_window_ptr;
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send};
use objc2_foundation::{MainThreadMarker, NSEdgeInsets, NSPoint, NSRect, NSString};

#[path = "visibility.rs"]
mod visibility;

use visibility::{MenuBarSample, ScreenPoint, ScreenRect, menu_bar_shown_over_window};

const MENU_CLASS: u32 = u32::from_be_bytes(*b"menu");
const MENU_BAR_SHOWN: u32 = 2000;
const MENU_BAR_HIDDEN: u32 = 2001;
const NOT_HANDLED: i32 = -9874;

#[repr(C)]
struct EventTypeSpec {
    event_class: u32,
    event_kind: u32,
}

type Handler = extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetApplicationEventTarget() -> *mut c_void;
    fn InstallEventHandler(
        target: *mut c_void,
        handler: Handler,
        count: u32,
        list: *const EventTypeSpec,
        data: *mut c_void,
        out: *mut *mut c_void,
    ) -> i32;
}

thread_local! {
    static CHANGED: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
}

fn changed() {
    CHANGED.with(|changed| {
        if let Some(changed) = changed.borrow().as_ref() {
            changed();
        }
    });
}

fn changed_without_unwinding() {
    if std::panic::catch_unwind(changed).is_err() {
        log::error!("full screen: a menu bar listener panicked");
    }
}

extern "C" fn menu_bar_moved(_: *mut c_void, _: *mut c_void, _: *mut c_void) -> i32 {
    changed_without_unwinding();
    NOT_HANDLED
}

pub(crate) fn watch(on_change: impl Fn() + 'static) {
    if MainThreadMarker::new().is_none() {
        return;
    }
    CHANGED.with(|changed| *changed.borrow_mut() = Some(Box::new(on_change)));
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let kinds = [MENU_BAR_SHOWN, MENU_BAR_HIDDEN].map(|event_kind| EventTypeSpec {
            event_class: MENU_CLASS,
            event_kind,
        });
        let mut handler = std::ptr::null_mut();
        let status = unsafe {
            InstallEventHandler(
                GetApplicationEventTarget(),
                menu_bar_moved,
                kinds.len() as u32,
                kinds.as_ptr(),
                std::ptr::null_mut(),
                &mut handler,
            )
        };
        if status != 0 {
            log::warn!(
                "full screen: menu bar events unavailable, InstallEventHandler returned {status}"
            );
        }
        observe_space_changes();
    });
}

fn observe_space_changes() {
    let block = RcBlock::new(|_: NonNull<AnyObject>| changed_without_unwinding());
    crate::note_center::observe_forever(
        crate::note_center::Center::Workspace,
        "NSWorkspaceActiveSpaceDidChangeNotification",
        crate::note_center::Queue::Main,
        &block,
    );
}

fn always_visible_in_full_screen() -> bool {
    unsafe {
        let defaults: Option<Retained<AnyObject>> =
            msg_send![class!(NSUserDefaults), standardUserDefaults];
        let Some(defaults) = defaults else {
            return false;
        };
        let key = NSString::from_str("AppleMenuBarVisibleInFullscreen");
        let visible: Bool = msg_send![&*defaults, boolForKey: &*key];
        visible.as_bool()
    }
}

fn rect(rect: NSRect) -> ScreenRect {
    ScreenRect {
        x: rect.origin.x,
        y: rect.origin.y,
        width: rect.size.width,
        height: rect.size.height,
    }
}

pub fn on_active_space(window: &gpui::Window) -> bool {
    ns_window_ptr(window).is_none_or(|ns_window| unsafe { msg_send![ns_window, isOnActiveSpace] })
}

pub fn shown_over(window: &gpui::Window) -> bool {
    if MainThreadMarker::new().is_none() {
        return false;
    }
    let Some(ns_window) = ns_window_ptr(window) else {
        return false;
    };
    let on_active_space: Bool = unsafe { msg_send![ns_window, isOnActiveSpace] };
    if !on_active_space.as_bool() {
        return false;
    }
    let screen: *mut AnyObject = unsafe { msg_send![ns_window, screen] };
    if screen.is_null() {
        return false;
    }
    let screen_frame: NSRect = unsafe { msg_send![screen, frame] };
    let window_frame: NSRect = unsafe { msg_send![ns_window, frame] };
    let safe_area: NSEdgeInsets = unsafe { msg_send![screen, safeAreaInsets] };
    let visible: Bool = unsafe { msg_send![class!(NSMenu), menuBarVisible] };
    let pointer: NSPoint = unsafe { msg_send![class!(NSEvent), mouseLocation] };
    let separate_spaces: Bool = unsafe { msg_send![class!(NSScreen), screensHaveSeparateSpaces] };
    let is_primary_screen = screen_frame.origin.x.abs() < 0.5 && screen_frame.origin.y.abs() < 0.5;
    menu_bar_shown_over_window(MenuBarSample {
        on_active_space: on_active_space.as_bool(),
        screen_frame: rect(screen_frame),
        window_frame: rect(window_frame),
        safe_area_top: safe_area.top,
        menu_bar_visible: visible.as_bool(),
        always_visible_in_full_screen: safe_area.top > 0.0 && always_visible_in_full_screen(),
        screen_has_menu_bar: separate_spaces.as_bool() || is_primary_screen,
        pointer: ScreenPoint {
            x: pointer.x,
            y: pointer.y,
        },
    })
}
