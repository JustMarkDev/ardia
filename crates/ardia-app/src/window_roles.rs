use std::cell::RefCell;

use ardia_engine::NativeWindowHandle;
use ardia_state::WindowId;
use ardia_state::windows::WindowKind;
use ardia_ui::host::UtilityWindowKind;

use crate::AppCoordinator;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowRole {
    Dialog,
    Floating,
}

impl WindowRole {
    pub const fn subrole(self) -> &'static str {
        match self {
            WindowRole::Dialog => "AXDialog",
            WindowRole::Floating => "AXFloatingWindow",
        }
    }
}

pub const STANDARD_SUBROLE: &str = "AXStandardWindow";

pub fn utility_role(kind: UtilityWindowKind) -> WindowRole {
    match kind {
        UtilityWindowKind::Settings
        | UtilityWindowKind::Import
        | UtilityWindowKind::Onboarding
        | UtilityWindowKind::Intro => WindowRole::Dialog,
        UtilityWindowKind::PluginInspector => WindowRole::Floating,
    }
}

pub fn browser_role(kind: WindowKind) -> Option<WindowRole> {
    (kind == WindowKind::LittleArdia).then_some(WindowRole::Floating)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowLayer {
    Normal,
    AboveOtherApps,
}

pub const NORMAL_LEVEL: isize = 0;
pub const FLOATING_LEVEL: isize = 3;

impl WindowLayer {
    pub const fn level(self) -> isize {
        match self {
            WindowLayer::Normal => NORMAL_LEVEL,
            WindowLayer::AboveOtherApps => FLOATING_LEVEL,
        }
    }
}

pub fn browser_layer(kind: WindowKind) -> WindowLayer {
    if kind == WindowKind::LittleArdia {
        WindowLayer::AboveOtherApps
    } else {
        WindowLayer::Normal
    }
}

pub fn utility_layer(floating_window_open: bool) -> WindowLayer {
    if floating_window_open {
        WindowLayer::AboveOtherApps
    } else {
        WindowLayer::Normal
    }
}

pub fn keep_above_other_apps(window: &mut gpui::Window) -> bool {
    #[cfg(target_os = "macos")]
    if let Some(native) = crate::window_frames::utility_native(window) {
        return mac::keep_above_other_apps(native.0.cast());
    }
    window.set_keep_on_top(true)
}

pub fn toggle_keep_on_top(window: &mut gpui::Window) -> Option<bool> {
    #[cfg(target_os = "macos")]
    if crate::window_frames::utility_native(window).is_some() {
        return crate::app_commands::native::toggle_keep_on_top(window);
    }
    let on = !window.is_kept_on_top();
    window.set_keep_on_top(on).then_some(on)
}

pub fn utility_keeps_on_top(
    kind: UtilityWindowKind,
    kept_on_top: bool,
    floating_browser_open: bool,
) -> Option<bool> {
    if kind == UtilityWindowKind::Intro {
        return None;
    }
    let wanted = utility_layer(floating_browser_open) == WindowLayer::AboveOtherApps;
    (kept_on_top != wanted).then_some(wanted)
}

pub fn utility_level(
    kind: UtilityWindowKind,
    current: isize,
    floating_browser_open: bool,
) -> Option<isize> {
    if kind == UtilityWindowKind::Intro || current > FLOATING_LEVEL {
        return None;
    }
    let wanted = utility_layer(floating_browser_open).level();
    (current != wanted).then_some(wanted)
}

fn floats_above_other_apps(window: &mut gpui::Window) -> bool {
    #[cfg(target_os = "macos")]
    if let Some(native) = crate::window_frames::utility_native(window) {
        return mac::floats_above_other_apps(native.0.cast());
    }
    window.is_kept_on_top()
}

fn settle_utility_level(window: &mut gpui::Window, kind: UtilityWindowKind, floating: bool) {
    #[cfg(target_os = "macos")]
    if let Some(native) = crate::window_frames::utility_native(window) {
        mac::settle_utility_level(native.0.cast(), kind, floating);
        return;
    }
    if let Some(on) = utility_keeps_on_top(kind, window.is_kept_on_top(), floating) {
        window.set_keep_on_top(on);
    }
}

thread_local! {
    static UTILITIES: RefCell<Vec<(gpui::AnyWindowHandle, UtilityWindowKind)>> =
        const { RefCell::new(Vec::new()) };
}

pub fn mark_browser_window(
    handle: gpui::AnyWindowHandle,
    window: &WindowId,
    kind: WindowKind,
    cx: &mut gpui::App,
) {
    let layer = browser_layer(kind);
    let kept = handle
        .update(cx, |_, native_window, _| {
            if let Some(native) = crate::window_frames::utility_native(native_window) {
                describe_browser_window(native, kind);
            }
            layer == WindowLayer::AboveOtherApps && keep_above_other_apps(native_window)
        })
        .unwrap_or(false);
    if kept {
        ardia_ui::sidebar::strip_drag::note_window_floating(window, true);
        settle_utilities(true, cx);
    }
}

pub fn forget_floating(window: Option<&WindowId>) {
    if let Some(window) = window {
        ardia_ui::sidebar::strip_drag::note_window_floating(window, false);
    }
}

pub fn float_utility(window: &mut gpui::Window, kind: UtilityWindowKind) {
    if let Some(native) = crate::window_frames::utility_native(window) {
        float_for_window_managers(native, utility_role(kind));
    }
    let handle = window.window_handle();
    UTILITIES.with_borrow_mut(|utilities| {
        utilities.retain(|(known, _)| *known != handle);
        utilities.push((handle, kind));
    });
}

fn browser_windows(coordinator: &AppCoordinator) -> Vec<gpui::AnyWindowHandle> {
    coordinator.bridge.lock().gpui.values().copied().collect()
}

pub fn floating_browser_open(coordinator: &AppCoordinator, cx: &mut gpui::App) -> bool {
    browser_windows(coordinator).into_iter().any(|handle| {
        handle
            .update(cx, |_, window, _| floats_above_other_apps(window))
            .unwrap_or(false)
    })
}

pub fn restack_utilities(coordinator: &AppCoordinator, cx: &mut gpui::App) {
    let floating = floating_browser_open(coordinator, cx);
    settle_utilities(floating, cx);
}

fn settle_utilities(floating: bool, cx: &mut gpui::App) {
    let utilities = UTILITIES.with_borrow(Clone::clone);
    let closed: Vec<gpui::AnyWindowHandle> = utilities
        .into_iter()
        .filter(|(handle, kind)| {
            handle
                .update(cx, |_, window, _| {
                    settle_utility_level(window, *kind, floating)
                })
                .is_err()
        })
        .map(|(handle, _)| handle)
        .collect();
    if !closed.is_empty() {
        UTILITIES.with_borrow_mut(|utilities| {
            utilities.retain(|(handle, _)| !closed.contains(handle));
        });
    }
}

pub fn bring_app_forward(activate: bool, cx: &mut gpui::App) {
    if activate {
        cx.activate(true);
    }
}

pub fn float_for_window_managers(window: NativeWindowHandle, role: WindowRole) {
    #[cfg(target_os = "macos")]
    mac::mark(window.0.cast(), role);
    #[cfg(not(target_os = "macos"))]
    let _ = (window, role);
}

pub fn describe_browser_window(window: NativeWindowHandle, kind: WindowKind) {
    #[cfg(target_os = "macos")]
    mac::answer_own_title(window.0.cast());
    if let Some(role) = browser_role(kind) {
        float_for_window_managers(window, role);
    }
}

pub fn accessibility_title_of(window: NativeWindowHandle) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        mac::accessibility_title(window.0.cast())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = window;
        None
    }
}

pub fn subrole_of(window: NativeWindowHandle) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        mac::subrole(window.0.cast())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = window;
        None
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::c_void;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicPtr, Ordering};

    use block2::{Block, RcBlock};
    use objc2::ffi;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
    use objc2::{msg_send, sel};
    use objc2_foundation::NSString;
    use parking_lot::Mutex;

    use ardia_ui::host::UtilityWindowKind;

    use super::{FLOATING_LEVEL, WindowRole};

    static ROLE_KEY: u8 = 0;
    static TITLE_KEY: u8 = 0;
    static HOOKED: Mutex<Vec<(usize, Sel, Imp)>> = Mutex::new(Vec::new());

    type Getter = unsafe extern "C-unwind" fn(*mut AnyObject, Sel) -> *mut AnyObject;
    type Answer = fn(*mut AnyObject) -> *mut AnyObject;

    fn marked_role(window: *mut AnyObject) -> *mut AnyObject {
        unsafe { ffi::objc_getAssociatedObject(window, std::ptr::addr_of!(ROLE_KEY).cast()) }
            .cast_mut()
    }

    fn marked_title(window: *mut AnyObject) -> *mut AnyObject {
        let marked =
            unsafe { ffi::objc_getAssociatedObject(window, std::ptr::addr_of!(TITLE_KEY).cast()) };
        if marked.is_null() {
            return std::ptr::null_mut();
        }
        let title: *mut AnyObject = unsafe { msg_send![window, title] };
        if title.is_null() {
            return title;
        }
        let length: usize = unsafe { msg_send![title, length] };
        if length == 0 {
            std::ptr::null_mut()
        } else {
            title
        }
    }

    fn answer_for_class(class: *const AnyClass, selector: Sel, answer: Answer) {
        if class.is_null() {
            return;
        }
        let mut hooked = HOOKED.lock();
        if hooked
            .iter()
            .any(|(c, s, _)| *c == class as usize && *s == selector)
        {
            return;
        }
        let method = unsafe { ffi::class_getInstanceMethod(class, selector) };
        if method.is_null() {
            return;
        }
        let Some(inherited) = (unsafe { ffi::method_getImplementation(method) }) else {
            return;
        };
        if hooked
            .iter()
            .any(|(_, _, imp)| std::ptr::fn_addr_eq(*imp, inherited))
        {
            return;
        }
        let types = unsafe { ffi::method_getTypeEncoding(method) };
        let original = Arc::new(AtomicPtr::new(inherited as *mut c_void));
        let fallback = Arc::clone(&original);
        let block = RcBlock::new(move |this: *mut AnyObject| -> *mut AnyObject {
            let answered = answer(this);
            if !answered.is_null() {
                return answered;
            }
            let ptr = fallback.load(Ordering::Acquire);
            if ptr.is_null() {
                return std::ptr::null_mut();
            }
            let getter: Getter = unsafe { std::mem::transmute(ptr) };
            unsafe { getter(this, selector) }
        });
        let raw_block: *const Block<dyn Fn(*mut AnyObject) -> *mut AnyObject> = &*block;
        let answered: Imp =
            unsafe { ffi::imp_implementationWithBlock(raw_block.cast_mut().cast()) };
        let added = unsafe { ffi::class_addMethod(class.cast_mut(), selector, answered, types) };
        if !added.as_bool()
            && let Some(previous) = unsafe { ffi::method_setImplementation(method, answered) }
            && !std::ptr::fn_addr_eq(previous, answered)
        {
            original.store(previous as *mut c_void, Ordering::Release);
        }
        hooked.push((class as usize, selector, answered));
    }

    pub fn mark(window: *mut AnyObject, role: WindowRole) {
        if window.is_null() {
            return;
        }
        let value: Retained<NSString> = NSString::from_str(role.subrole());
        unsafe {
            ffi::objc_setAssociatedObject(
                window,
                std::ptr::addr_of!(ROLE_KEY).cast(),
                Retained::as_ptr(&value).cast_mut().cast(),
                ffi::OBJC_ASSOCIATION_RETAIN_NONATOMIC,
            );
        }
        answer_for_class(
            unsafe { ffi::object_getClass(window) },
            sel!(accessibilitySubrole),
            marked_role,
        );
    }

    pub fn answer_own_title(window: *mut AnyObject) {
        if window.is_null() {
            return;
        }
        let marked = NSString::from_str("title");
        unsafe {
            ffi::objc_setAssociatedObject(
                window,
                std::ptr::addr_of!(TITLE_KEY).cast(),
                Retained::as_ptr(&marked).cast_mut().cast(),
                ffi::OBJC_ASSOCIATION_RETAIN_NONATOMIC,
            );
        }
        answer_for_class(
            unsafe { ffi::object_getClass(window) },
            sel!(accessibilityTitle),
            marked_title,
        );
    }

    pub fn keep_above_other_apps(window: *mut AnyObject) -> bool {
        if window.is_null() {
            return false;
        }
        unsafe {
            let _: () = msg_send![window, setHidesOnDeactivate: false];
            let _: () = msg_send![window, setLevel: FLOATING_LEVEL];
        }
        true
    }

    pub fn floats_above_other_apps(window: *mut AnyObject) -> bool {
        if window.is_null() {
            return false;
        }
        unsafe {
            let visible: bool = msg_send![window, isVisible];
            let level: isize = msg_send![window, level];
            visible && level == FLOATING_LEVEL
        }
    }

    pub fn settle_utility_level(window: *mut AnyObject, kind: UtilityWindowKind, floating: bool) {
        if window.is_null() {
            return;
        }
        let current: isize = unsafe { msg_send![window, level] };
        if let Some(level) = super::utility_level(kind, current, floating) {
            unsafe {
                let _: () = msg_send![window, setLevel: level];
            }
        }
    }

    pub fn subrole(window: *mut AnyObject) -> Option<String> {
        if window.is_null() {
            return None;
        }
        let value: Option<Retained<NSString>> = unsafe { msg_send![window, accessibilitySubrole] };
        value.map(|v| v.to_string())
    }

    pub fn accessibility_title(window: *mut AnyObject) -> Option<String> {
        if window.is_null() {
            return None;
        }
        let value: Option<Retained<NSString>> = unsafe { msg_send![window, accessibilityTitle] };
        value.map(|v| v.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_import_onboarding_and_intro_float_as_dialogs() {
        for kind in [
            UtilityWindowKind::Settings,
            UtilityWindowKind::Import,
            UtilityWindowKind::Onboarding,
            UtilityWindowKind::Intro,
        ] {
            assert_eq!(utility_role(kind).subrole(), "AXDialog", "{kind:?}");
        }
    }

    #[test]
    fn little_ardia_floats_and_main_windows_keep_tiling() {
        assert_eq!(
            browser_role(WindowKind::LittleArdia).map(WindowRole::subrole),
            Some("AXFloatingWindow")
        );
        assert_eq!(browser_role(WindowKind::Main), None);
        assert_eq!(browser_role(WindowKind::Incognito), None);
    }

    #[test]
    fn floating_windows_answer_a_subrole_aerospace_tracks() {
        assert_eq!(
            utility_role(UtilityWindowKind::PluginInspector).subrole(),
            "AXFloatingWindow"
        );
        assert_ne!(WindowRole::Floating.subrole(), "AXSystemFloatingWindow");
    }

    #[test]
    fn little_ardia_stays_above_other_apps_and_browser_windows_stay_normal() {
        assert_eq!(
            browser_layer(WindowKind::LittleArdia),
            WindowLayer::AboveOtherApps
        );
        assert_eq!(browser_layer(WindowKind::LittleArdia).level(), 3);
        assert_eq!(browser_layer(WindowKind::Main), WindowLayer::Normal);
        assert_eq!(browser_layer(WindowKind::Incognito), WindowLayer::Normal);
        assert_eq!(WindowLayer::Normal.level(), 0);
    }

    #[test]
    fn utilities_keep_on_top_only_while_a_kept_on_top_browser_window_is_open() {
        for kind in [
            UtilityWindowKind::Settings,
            UtilityWindowKind::Import,
            UtilityWindowKind::Onboarding,
            UtilityWindowKind::PluginInspector,
        ] {
            assert_eq!(
                utility_keeps_on_top(kind, false, true),
                Some(true),
                "{kind:?}"
            );
            assert_eq!(utility_keeps_on_top(kind, true, true), None, "{kind:?}");
            assert_eq!(
                utility_keeps_on_top(kind, true, false),
                Some(false),
                "{kind:?}"
            );
            assert_eq!(utility_keeps_on_top(kind, false, false), None, "{kind:?}");
        }
        for kept in [true, false] {
            for floating in [true, false] {
                assert_eq!(
                    utility_keeps_on_top(UtilityWindowKind::Intro, kept, floating),
                    None
                );
            }
        }
    }

    #[test]
    fn utility_windows_open_above_a_floating_window_and_normal_otherwise() {
        assert_eq!(utility_layer(true), WindowLayer::AboveOtherApps);
        assert_eq!(utility_layer(false), WindowLayer::Normal);
    }

    #[test]
    fn utilities_rise_with_a_floating_browser_window_and_settle_back_once_it_goes() {
        for kind in [
            UtilityWindowKind::Settings,
            UtilityWindowKind::Import,
            UtilityWindowKind::Onboarding,
            UtilityWindowKind::PluginInspector,
        ] {
            assert_eq!(
                utility_level(kind, NORMAL_LEVEL, true),
                Some(FLOATING_LEVEL)
            );
            assert_eq!(utility_level(kind, FLOATING_LEVEL, true), None);
            assert_eq!(
                utility_level(kind, FLOATING_LEVEL, false),
                Some(NORMAL_LEVEL)
            );
            assert_eq!(utility_level(kind, NORMAL_LEVEL, false), None);
        }
    }

    #[test]
    fn intro_and_any_utility_above_floating_keep_their_own_level() {
        for floating in [true, false] {
            assert_eq!(utility_level(UtilityWindowKind::Intro, 25, floating), None);
            assert_eq!(
                utility_level(UtilityWindowKind::Intro, NORMAL_LEVEL, floating),
                None
            );
            assert_eq!(
                utility_level(UtilityWindowKind::Settings, 25, floating),
                None
            );
        }
    }
}
