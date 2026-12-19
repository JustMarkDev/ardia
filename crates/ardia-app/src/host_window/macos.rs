#[path = "native_geometry.rs"]
mod native_geometry;
pub(crate) use native_geometry::GeometryCache;

use std::sync::Arc;

use ardia_platform::{
    CallerApp, FrameOpError, HostCapabilities, HostWindowHandle, LogicalRect, OsKind,
    WindowGeometry, WindowRole, WindowStateFlag, WindowStateFlags,
};
use ardia_state::WindowId;
use ardia_ui::host::UtilityWindowKind;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2::{class, msg_send, sel};
use objc2_foundation::{MainThreadMarker, NSPoint, NSRect, NSSize};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use crate::coordinator::AppCoordinator;
use crate::host_window::{CornerSample, KeyWindowOcclusion, MAX_FRAME_COORDINATE};
use crate::window_roles::{FLOATING_LEVEL, NORMAL_LEVEL, utility_level};

pub const FULL_SCREEN_MASK: usize = 1 << 14;
const OCCLUSION_VISIBLE: usize = 1 << 1;

pub fn capabilities() -> HostCapabilities {
    HostCapabilities::for_os(OsKind::Mac)
}

pub fn ns_window_ptr(window: &gpui::Window) -> Option<*mut AnyObject> {
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return None;
    };
    let view = appkit.ns_view.as_ptr().cast::<AnyObject>();
    let ns_window: *mut AnyObject = unsafe { msg_send![view, window] };
    (!ns_window.is_null()).then_some(ns_window)
}

pub(crate) fn sheet_parent(window: &gpui::Window) -> Option<ardia_engine::NativeWindow> {
    let ns_window = ns_window_ptr(window)?;
    unsafe { ardia_engine::macos::retain_window(ns_window.cast()) }
}

pub fn ns_window_of(window: &gpui::Window) -> Option<Retained<AnyObject>> {
    let ns_window = ns_window_ptr(window)?;
    unsafe { Retained::retain(ns_window) }
}

fn with_native_try_lock<T>(
    coordinator: &AppCoordinator,
    window: &WindowId,
    act: impl FnOnce(*mut AnyObject) -> T,
) -> Option<T> {
    let engine_window = coordinator
        .bridge
        .try_lock()?
        .windows
        .by_left(window)
        .copied()?;
    let native = coordinator.hosted_native_window(engine_window)?;
    let pointer = native.handle().as_ptr().cast::<AnyObject>();
    let result = (!pointer.is_null()).then(|| act(pointer));
    drop(native);
    result
}

pub fn native_handle(coordinator: &AppCoordinator, window: &WindowId) -> Option<HostWindowHandle> {
    with_native_try_lock(coordinator, window, |ns| HostWindowHandle::from_ptr(ns))?
}

fn with_native<T>(
    coordinator: &AppCoordinator,
    window: &WindowId,
    act: impl FnOnce(*mut AnyObject) -> T,
) -> Option<T> {
    let engine_window = coordinator.engine_window(window)?;
    let native = coordinator.hosted_native_window(engine_window)?;
    let pointer = native.handle().as_ptr().cast::<AnyObject>();
    (!pointer.is_null()).then(|| act(pointer))
}

fn page_full_screen(coordinator: &AppCoordinator, window: &WindowId) -> bool {
    coordinator
        .store()
        .snapshot()
        .fullscreen_tab(window.as_str())
        .is_some()
}

fn stored_full_screen(coordinator: &AppCoordinator, window: &WindowId) -> bool {
    coordinator
        .store()
        .snapshot()
        .window(window.as_str())
        .is_some_and(|win| win.full_screen.is_some())
}

unsafe fn ns_frame(window: *mut AnyObject) -> LogicalRect {
    let frame: NSRect = unsafe { msg_send![window, frame] };
    LogicalRect::new(
        frame.origin.x,
        frame.origin.y,
        frame.size.width,
        frame.size.height,
    )
}

unsafe fn ns_full_screen(window: *mut AnyObject) -> bool {
    let style: usize = unsafe { msg_send![window, styleMask] };
    style & FULL_SCREEN_MASK != 0
}

unsafe fn ns_display(window: *mut AnyObject) -> Option<String> {
    let screen: *mut AnyObject = unsafe { msg_send![window, screen] };
    unsafe { crate::acted_full_screen::screen_identifier(screen) }
}

unsafe fn ns_has_parent(window: *mut AnyObject) -> bool {
    let parent: *mut AnyObject = unsafe { msg_send![window, parentWindow] };
    !parent.is_null()
}

unsafe fn screen_holding(frame: LogicalRect) -> Option<*mut AnyObject> {
    unsafe {
        let class = AnyClass::get(c"NSScreen")?;
        let screens: *mut AnyObject = msg_send![class, screens];
        let count: usize = msg_send![screens, count];
        let mut best: Option<(*mut AnyObject, f64)> = None;
        for index in 0..count {
            let screen: *mut AnyObject = msg_send![screens, objectAtIndex: index];
            let bounds: NSRect = msg_send![screen, frame];
            let rect = LogicalRect::new(
                bounds.origin.x,
                bounds.origin.y,
                bounds.size.width,
                bounds.size.height,
            );
            let shared = rect.overlap_area(frame);
            if shared > 0.0 && best.is_none_or(|(_, area)| shared > area) {
                best = Some((screen, shared));
            }
        }
        best.map(|(screen, _)| screen)
    }
}

unsafe fn ns_place(window: *mut AnyObject, wanted: LogicalRect) -> bool {
    unsafe {
        let Some(screen) = screen_holding(wanted) else {
            return false;
        };
        let room: NSRect = msg_send![screen, visibleFrame];
        let min: NSSize = msg_send![window, minSize];
        let size = NSSize::new(
            wanted
                .width
                .max(min.width)
                .min(room.size.width.max(min.width)),
            wanted
                .height
                .max(min.height)
                .min(room.size.height.max(min.height)),
        );
        let rect = NSRect::new(NSPoint::new(wanted.x, wanted.y), size);
        let fitted: NSRect = msg_send![window, constrainFrameRect: rect, toScreen: screen];
        let visible: bool = msg_send![window, isVisible];
        let _: () = msg_send![window, setFrame: fitted, display: visible];
        true
    }
}

unsafe fn ns_zoom(window: *mut AnyObject) {
    let nobody: *mut AnyObject = std::ptr::null_mut();
    let _: () = unsafe { msg_send![window, zoom: nobody] };
}

pub fn geometry(coordinator: &AppCoordinator, window: &WindowId) -> Option<WindowGeometry> {
    let page = page_full_screen(coordinator, window);
    let stored = stored_full_screen(coordinator, window);
    with_native(coordinator, window, |ns| unsafe {
        let full_screen = stored || ns_full_screen(ns);
        let zoomed: bool = !full_screen && {
            let zoomed: bool = msg_send![ns, isZoomed];
            zoomed
        };
        let miniaturized: bool = msg_send![ns, isMiniaturized];
        let visible: bool = msg_send![ns, isVisible];
        let key: bool = msg_send![ns, isKeyWindow];
        let level: isize = msg_send![ns, level];
        let occlusion_state: usize = msg_send![ns, occlusionState];
        let flags = WindowStateFlags::EMPTY
            .with(WindowStateFlag::Zoomed, zoomed)
            .with(WindowStateFlag::FullScreen, full_screen)
            .with(WindowStateFlag::PageFullScreen, page)
            .with(WindowStateFlag::Miniaturized, miniaturized)
            .with(WindowStateFlag::Visible, visible)
            .with(WindowStateFlag::Key, key)
            .with(
                WindowStateFlag::ShownOnScreen,
                occlusion_state & OCCLUSION_VISIBLE != 0,
            )
            .with(
                WindowStateFlag::KeptOnTop,
                visible && level == FLOATING_LEVEL,
            );
        WindowGeometry {
            frame: ns_frame(ns),
            flags,
            display: ns_display(ns),
        }
    })
}

pub fn is_visible(coordinator: &AppCoordinator, window: &WindowId) -> bool {
    with_native(coordinator, window, |ns| unsafe {
        let visible: bool = msg_send![ns, isVisible];
        let miniaturized: bool = msg_send![ns, isMiniaturized];
        visible && !miniaturized
    })
    .unwrap_or(false)
}

pub fn set_frame(
    coordinator: &AppCoordinator,
    window: &WindowId,
    frame: LogicalRect,
) -> Result<WindowGeometry, FrameOpError> {
    let (native_full_screen, has_parent) = with_native(coordinator, window, |ns| unsafe {
        (ns_full_screen(ns), ns_has_parent(ns))
    })
    .ok_or(FrameOpError::NotOnScreen)?;
    if stored_full_screen(coordinator, window) || native_full_screen {
        return Err(FrameOpError::FullScreen);
    }
    if has_parent {
        return Err(FrameOpError::HasParent);
    }
    if !frame.is_usable(MAX_FRAME_COORDINATE) {
        return Err(FrameOpError::InvalidFrame);
    }
    let placed = with_native(coordinator, window, |ns| unsafe { ns_place(ns, frame) })
        .ok_or(FrameOpError::NotOnScreen)?;
    if !placed {
        return Err(FrameOpError::Offscreen);
    }
    geometry(coordinator, window).ok_or(FrameOpError::NotOnScreen)
}

pub fn set_zoomed(
    coordinator: &AppCoordinator,
    window: &WindowId,
    on: bool,
) -> Result<WindowGeometry, FrameOpError> {
    let before = geometry(coordinator, window).ok_or(FrameOpError::NotOnScreen)?;
    if before.is_full_screen() {
        return Err(FrameOpError::FullScreen);
    }
    if before.is_zoomed() != on {
        with_native(coordinator, window, |ns| unsafe { ns_zoom(ns) })
            .ok_or(FrameOpError::NotOnScreen)?;
    }
    geometry(coordinator, window).ok_or(FrameOpError::NotOnScreen)
}

pub fn is_key_window(coordinator: &AppCoordinator, window: &WindowId) -> Option<bool> {
    with_native_try_lock(coordinator, window, |ns| {
        if MainThreadMarker::new().is_none() {
            return false;
        }
        unsafe { msg_send![ns, isKeyWindow] }
    })
}

pub fn key_window_occlusion() -> Option<KeyWindowOcclusion> {
    MainThreadMarker::new()?;
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        if app.is_null() {
            return None;
        }
        let key: *mut AnyObject = msg_send![app, keyWindow];
        if key.is_null() {
            return None;
        }
        let visible: Bool = msg_send![key, isVisible];
        if !visible.as_bool() {
            return None;
        }
        let tracked: Bool = msg_send![key, respondsToSelector: sel!(isOccluded)];
        let page_occluded = tracked.as_bool() && {
            let occluded: Bool = msg_send![key, isOccluded];
            occluded.as_bool()
        };
        let state: usize = msg_send![key, occlusionState];
        Some(KeyWindowOcclusion {
            page_occluded,
            shown_on_screen: state & OCCLUSION_VISIBLE != 0,
        })
    }
}

fn effective_radius(view: &AnyObject) -> Option<f64> {
    unsafe {
        let answers: Bool = msg_send![view, respondsToSelector: sel!(effectiveCornerRadii)];
        if !answers.as_bool() {
            return None;
        }
        let radii: Option<Retained<AnyObject>> = msg_send![view, effectiveCornerRadii];
        let radii = radii?;
        let left: f64 = msg_send![&*radii, bottomLeft];
        let right: f64 = msg_send![&*radii, bottomRight];
        Some(left.max(right))
    }
}

pub fn corner_sample(window: &gpui::Window) -> Option<CornerSample> {
    MainThreadMarker::new()?;
    let ns_window = ns_window_ptr(window)?;
    unsafe {
        let ns_window = ns_window.as_ref()?;
        let style: usize = msg_send![ns_window, styleMask];
        let content: *mut AnyObject = msg_send![ns_window, contentView];
        let content = content.as_ref();
        let frame = content.and_then(|content| {
            let frame: *mut AnyObject = msg_send![content, superview];
            frame.as_ref()
        });
        let radius = content
            .and_then(effective_radius)
            .or_else(|| frame.and_then(effective_radius));
        Some(CornerSample {
            window: HostWindowHandle::from_raw(std::ptr::from_ref(ns_window) as usize),
            square_now: style & FULL_SCREEN_MASK != 0,
            radius,
            windowed_radius: None,
        })
    }
}

pub fn request_hidden_frame(window: &mut gpui::Window) {
    window.redraw_this_turn();
}

pub fn keep_above_other_apps(window: &mut gpui::Window) -> bool {
    if let Some(ns) = ns_window_of(window) {
        unsafe {
            let _: () = msg_send![&*ns, setHidesOnDeactivate: false];
            let _: () = msg_send![&*ns, setLevel: FLOATING_LEVEL];
        }
        return true;
    }
    window.set_keep_on_top(true)
}

pub fn toggle_keep_on_top(window: &mut gpui::Window) -> Option<bool> {
    if let Some(ns) = ns_window_of(window) {
        let level: isize = unsafe { msg_send![&*ns, level] };
        let on = level != FLOATING_LEVEL;
        let next = if on { FLOATING_LEVEL } else { NORMAL_LEVEL };
        let _: () = unsafe { msg_send![&*ns, setLevel: next] };
        return Some(on);
    }
    let on = !window.is_kept_on_top();
    window.set_keep_on_top(on).then_some(on)
}

pub fn floats_above_other_apps(window: &mut gpui::Window) -> bool {
    if let Some(ns) = ns_window_of(window) {
        return unsafe {
            let visible: bool = msg_send![&*ns, isVisible];
            let level: isize = msg_send![&*ns, level];
            visible && level == FLOATING_LEVEL
        };
    }
    window.is_kept_on_top()
}

pub fn settle_utility_level(window: &mut gpui::Window, kind: UtilityWindowKind, floating: bool) {
    if let Some(ns) = ns_window_of(window) {
        let current: isize = unsafe { msg_send![&*ns, level] };
        if let Some(level) = utility_level(kind, current, floating) {
            unsafe {
                let _: () = msg_send![&*ns, setLevel: level];
            }
        }
        return;
    }
    if let Some(on) =
        crate::window_roles::utility_keeps_on_top(kind, window.is_kept_on_top(), floating)
    {
        window.set_keep_on_top(on);
    }
}

pub fn set_window_role(handle: HostWindowHandle, role: WindowRole) {
    crate::window_roles::mac::mark(handle.as_ptr(), role);
}

pub fn set_window_accessibility_title(handle: HostWindowHandle) {
    crate::window_roles::mac::answer_own_title(handle.as_ptr());
}

pub fn accessibility_title(handle: HostWindowHandle) -> Option<String> {
    crate::window_roles::mac::accessibility_title(handle.as_ptr())
}

pub fn accessibility_subrole(handle: HostWindowHandle) -> Option<String> {
    crate::window_roles::mac::subrole(handle.as_ptr())
}

pub fn caller_app_for_link(sent_by: Option<&str>) -> Option<CallerApp> {
    crate::platform::little_handoff::app_for_link(sent_by).map(|(id, pid)| CallerApp::new(id, pid))
}

pub fn handoff_install(coordinator: &Arc<AppCoordinator>) {
    crate::platform::little_handoff::install(coordinator);
}

pub fn handoff_opened(window: &WindowId, link_from: Option<&crate::little_handoff::LinkReturn>) {
    crate::platform::little_handoff::opened(window, link_from);
}

pub fn handoff_close_asked(coordinator: &AppCoordinator, window: &WindowId) {
    crate::platform::little_handoff::close_asked(coordinator, window);
}

pub fn handoff_close_cancelled(window: &WindowId) {
    crate::platform::little_handoff::close_cancelled(window);
}

pub fn handoff_closed(window: &WindowId) {
    crate::platform::little_handoff::closed(window);
}

pub fn handoff_disarm(window: &WindowId) {
    crate::platform::little_handoff::disarm(window);
}

pub fn handoff_app_link_opened_from(tab: Option<ardia_state::TabId>) {
    crate::platform::little_handoff::app_link_opened_from(tab);
}
