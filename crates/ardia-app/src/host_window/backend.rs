use std::sync::Arc;

use ardia_platform::{
    CallerApp, FrameOpError, HostCapabilities, HostWindowHandle, LogicalRect, OsKind,
    WindowGeometry, WindowRole, WindowStateFlag, WindowStateFlags,
};
use ardia_state::WindowId;
use ardia_ui::host::UtilityWindowKind;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use crate::coordinator::AppCoordinator;
use crate::host_window::{CornerSample, KeyWindowOcclusion, MAX_FRAME_COORDINATE};
use crate::platform::gpui_window_handle;
use crate::platform::window_corners::linux_corner_sample;

pub(crate) type GeometryCache = std::collections::HashMap<WindowId, WindowGeometry>;

pub fn capabilities() -> HostCapabilities {
    HostCapabilities::for_os(OsKind::Linux)
}

pub(crate) fn page_surface(window: &gpui::Window) -> Option<HostWindowHandle> {
    HasWindowHandle::window_handle(window)
        .ok()
        .and_then(|handle| match handle.as_raw() {
            RawWindowHandle::Xlib(xlib) => HostWindowHandle::new(xlib.window as usize),
            RawWindowHandle::Xcb(xcb) => HostWindowHandle::new(xcb.window.get() as usize),
            RawWindowHandle::Wayland(wayland) => {
                HostWindowHandle::from_ptr(wayland.surface.as_ptr())
            }
            _ => None,
        })
}

fn window_handle_key(window: &gpui::Window) -> HostWindowHandle {
    page_surface(window).unwrap_or_else(|| gpui_window_handle(window))
}

pub fn native_handle(coordinator: &AppCoordinator, window: &WindowId) -> Option<HostWindowHandle> {
    coordinator.store().snapshot().window(window.as_str())?;
    coordinator.registered_app_window(window)
}

pub fn observe(
    coordinator: &Arc<AppCoordinator>,
    id: &WindowId,
    handle: gpui::AnyWindowHandle,
    cx: &mut gpui::App,
) {
    if let Some(view) = handle.downcast::<ardia_ui::BrowserWindowView>() {
        watch(coordinator, id, view, cx);
    } else if let Some(view) = handle.downcast::<ardia_ui::little_ardia::LittleArdiaWindowView>() {
        watch(coordinator, id, view, cx);
    } else if let Some(view) = handle.downcast::<crate::shell::PlaceholderView>() {
        watch(coordinator, id, view, cx);
    }
}

fn watch<V: gpui::Render + 'static>(
    coordinator: &Arc<AppCoordinator>,
    id: &WindowId,
    handle: gpui::WindowHandle<V>,
    cx: &mut gpui::App,
) {
    let weak = Arc::downgrade(coordinator);
    let id = id.clone();
    let record = move |window: &gpui::Window| {
        let Some(app) = weak.upgrade() else { return };
        let bounds = window.bounds();
        let frame = LogicalRect::new(
            bounds.origin.x.into(),
            bounds.origin.y.into(),
            bounds.size.width.into(),
            bounds.size.height.into(),
        );
        let flags = WindowStateFlags::EMPTY
            .with(WindowStateFlag::Visible, window.is_visible())
            .with(WindowStateFlag::ShownOnScreen, window.is_visible())
            .with(WindowStateFlag::FullScreen, window.is_fullscreen())
            .with(
                WindowStateFlag::Zoomed,
                window.is_maximized() && !window.is_fullscreen(),
            );
        let mut bridge = app.bridge.lock();
        if bridge.gpui.get(&id) != Some(&window.window_handle()) {
            return;
        }
        let look_changed = bridge.gpui_geometry.get(&id).is_some_and(|old| {
            old.flags.is_zoomed() != flags.is_zoomed()
                || old.flags.is_full_screen() != flags.is_full_screen()
        });
        bridge.gpui_geometry.insert(
            id.clone(),
            WindowGeometry {
                frame,
                flags,
                display: None,
            },
        );
        drop(bridge);
        if look_changed {
            app.wake();
        }
    };
    let _ = handle.update(cx, |_, window, cx| {
        record(window);
        let resized = record.clone();
        cx.observe_window_bounds(window, move |_, window, _| resized(window))
            .detach();
        cx.observe_window_visibility(window, move |_, _, window, _| record(window))
            .detach();
    });
}

pub fn geometry(coordinator: &AppCoordinator, window: &WindowId) -> Option<WindowGeometry> {
    let state = coordinator.store().snapshot();
    let row = state.window(window.as_str())?;
    let mut geometry = coordinator.bridge.lock().gpui_geometry.get(window)?.clone();
    let fullscreen = geometry.is_full_screen() || row.full_screen.is_some();
    geometry.flags = geometry
        .flags
        .with(WindowStateFlag::FullScreen, fullscreen)
        .with(WindowStateFlag::Zoomed, !fullscreen && geometry.is_zoomed())
        .with(
            WindowStateFlag::PageFullScreen,
            state.fullscreen_tab(window.as_str()).is_some(),
        )
        .with(
            WindowStateFlag::Key,
            coordinator.platform_focus_window().as_ref() == Some(window),
        );
    Some(geometry)
}

pub fn is_visible(coordinator: &AppCoordinator, window: &WindowId) -> bool {
    geometry(coordinator, window).is_some_and(|geometry| geometry.is_visible_on_screen())
}

pub fn set_frame(
    coordinator: &AppCoordinator,
    window: &WindowId,
    frame: LogicalRect,
) -> Result<WindowGeometry, FrameOpError> {
    let before = geometry(coordinator, window).ok_or(FrameOpError::NotOnScreen)?;
    if before.is_full_screen() {
        return Err(FrameOpError::FullScreen);
    }
    if !frame.is_usable(MAX_FRAME_COORDINATE) {
        return Err(FrameOpError::InvalidFrame);
    }
    Err(FrameOpError::Unsupported)
}

pub fn set_zoomed(
    coordinator: &AppCoordinator,
    window: &WindowId,
    _on: bool,
) -> Result<WindowGeometry, FrameOpError> {
    let before = geometry(coordinator, window).ok_or(FrameOpError::NotOnScreen)?;
    if before.is_full_screen() {
        return Err(FrameOpError::FullScreen);
    }
    Err(FrameOpError::Unsupported)
}

pub fn is_key_window(coordinator: &AppCoordinator, window: &WindowId) -> Option<bool> {
    geometry(coordinator, window).map(|geometry| geometry.is_key())
}

pub fn key_window_occlusion() -> Option<KeyWindowOcclusion> {
    None
}

pub fn corner_sample(window: &gpui::Window) -> Option<CornerSample> {
    let mut sample = linux_corner_sample(
        window_handle_key(window),
        window.is_fullscreen(),
        window.is_maximized(),
        window.window_decorations(),
    );
    sample.square_now |= ardia_ui::window::client_frame::desktop_shapes_windows();
    Some(sample)
}

pub fn request_hidden_frame(_window: &mut gpui::Window) {}

pub fn keep_above_other_apps(window: &mut gpui::Window) -> bool {
    window.set_keep_on_top(true)
}

pub fn toggle_keep_on_top(window: &mut gpui::Window) -> Option<bool> {
    let on = !window.is_kept_on_top();
    window.set_keep_on_top(on).then_some(on)
}

pub fn floats_above_other_apps(window: &mut gpui::Window) -> bool {
    window.is_kept_on_top()
}

pub fn settle_utility_level(window: &mut gpui::Window, kind: UtilityWindowKind, floating: bool) {
    if let Some(on) =
        crate::window_roles::utility_keeps_on_top(kind, window.is_kept_on_top(), floating)
    {
        window.set_keep_on_top(on);
    }
}

pub fn set_window_role(_handle: HostWindowHandle, _role: WindowRole) {}

pub fn set_window_accessibility_title(_handle: HostWindowHandle) {}

pub fn accessibility_title(_handle: HostWindowHandle) -> Option<String> {
    None
}

pub fn accessibility_subrole(_handle: HostWindowHandle) -> Option<String> {
    None
}

pub fn caller_app_for_link(_sent_by: Option<&str>) -> Option<CallerApp> {
    None
}

pub fn handoff_install(_coordinator: &Arc<AppCoordinator>) {}

pub fn handoff_opened(_window: &WindowId, _link_from: Option<&crate::little_handoff::LinkReturn>) {}

pub fn handoff_close_asked(_coordinator: &AppCoordinator, _window: &WindowId) {}

pub fn handoff_close_cancelled(_window: &WindowId) {}

pub fn handoff_closed(_window: &WindowId) {}

pub fn handoff_disarm(_window: &WindowId) {}

pub fn handoff_app_link_opened_from(_tab: Option<ardia_state::TabId>) {}
