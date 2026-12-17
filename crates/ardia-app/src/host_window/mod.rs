#[cfg(test)]
use std::cell::RefCell;
use std::sync::Arc;

use ardia_platform::{
    CallerApp, FrameOpError, HostCapabilities, HostWindowHandle, LogicalRect, WindowGeometry,
    WindowRole,
};
use ardia_state::WindowId;
use ardia_ui::host::UtilityWindowKind;

use crate::coordinator::AppCoordinator;

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub(crate) mod linux;
#[cfg(target_os = "macos")]
pub(crate) mod macos;
#[cfg(target_os = "windows")]
pub(crate) mod windows;
#[cfg(any(target_os = "windows", test))]
mod windows_frame;

#[cfg(test)]
mod conformance;
#[cfg(test)]
pub mod fake;

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
use linux as backend;
#[cfg(target_os = "macos")]
use macos as backend;
#[cfg(target_os = "windows")]
use windows as backend;

pub const MAX_FRAME_COORDINATE: f64 = 100_000.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CornerSample {
    pub window: HostWindowHandle,
    pub square_now: bool,
    pub radius: Option<f64>,
    pub windowed_radius: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyWindowOcclusion {
    pub page_occluded: bool,
    pub shown_on_screen: bool,
}

pub trait HostWindowBridge: Send + Sync {
    fn capabilities(&self) -> HostCapabilities;

    fn native_handle(
        &self,
        coordinator: &AppCoordinator,
        window: &WindowId,
    ) -> Option<HostWindowHandle>;

    fn geometry(&self, coordinator: &AppCoordinator, window: &WindowId) -> Option<WindowGeometry>;

    fn is_visible(&self, coordinator: &AppCoordinator, window: &WindowId) -> bool {
        self.geometry(coordinator, window)
            .is_some_and(|geometry| geometry.is_visible_on_screen())
    }

    fn set_frame(
        &self,
        coordinator: &AppCoordinator,
        window: &WindowId,
        frame: LogicalRect,
    ) -> Result<WindowGeometry, FrameOpError>;

    fn set_zoomed(
        &self,
        coordinator: &AppCoordinator,
        window: &WindowId,
        on: bool,
    ) -> Result<WindowGeometry, FrameOpError>;

    fn is_key_window(&self, coordinator: &AppCoordinator, window: &WindowId) -> Option<bool> {
        self.geometry(coordinator, window)
            .map(|geometry| geometry.is_key())
    }

    fn key_window_occlusion(&self) -> Option<KeyWindowOcclusion>;

    fn set_window_role(&self, handle: HostWindowHandle, role: WindowRole);

    fn set_window_accessibility_title(&self, handle: HostWindowHandle);

    fn accessibility_title(&self, handle: HostWindowHandle) -> Option<String>;

    fn accessibility_subrole(&self, handle: HostWindowHandle) -> Option<String>;

    fn caller_app_for_link(&self, sent_by: Option<&str>) -> Option<CallerApp>;
}

pub trait WindowChromeBridge {
    fn capabilities(&self) -> HostCapabilities;

    fn corner_sample(&self, window: &gpui::Window) -> Option<CornerSample>;

    fn request_hidden_frame(&self, window: &mut gpui::Window);

    fn keep_above_other_apps(&self, window: &mut gpui::Window) -> bool;

    fn toggle_keep_on_top(&self, window: &mut gpui::Window) -> Option<bool>;

    fn floats_above_other_apps(&self, window: &mut gpui::Window) -> bool;

    fn settle_utility_level(
        &self,
        window: &mut gpui::Window,
        kind: UtilityWindowKind,
        floating: bool,
    );
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NativeHostWindowBridge;

impl HostWindowBridge for NativeHostWindowBridge {
    fn capabilities(&self) -> HostCapabilities {
        backend::capabilities()
    }

    fn native_handle(
        &self,
        coordinator: &AppCoordinator,
        window: &WindowId,
    ) -> Option<HostWindowHandle> {
        backend::native_handle(coordinator, window)
    }

    fn geometry(&self, coordinator: &AppCoordinator, window: &WindowId) -> Option<WindowGeometry> {
        backend::geometry(coordinator, window)
    }

    fn is_visible(&self, coordinator: &AppCoordinator, window: &WindowId) -> bool {
        backend::is_visible(coordinator, window)
    }

    fn set_frame(
        &self,
        coordinator: &AppCoordinator,
        window: &WindowId,
        frame: LogicalRect,
    ) -> Result<WindowGeometry, FrameOpError> {
        backend::set_frame(coordinator, window, frame)
    }

    fn set_zoomed(
        &self,
        coordinator: &AppCoordinator,
        window: &WindowId,
        on: bool,
    ) -> Result<WindowGeometry, FrameOpError> {
        backend::set_zoomed(coordinator, window, on)
    }

    fn is_key_window(&self, coordinator: &AppCoordinator, window: &WindowId) -> Option<bool> {
        backend::is_key_window(coordinator, window)
    }

    fn key_window_occlusion(&self) -> Option<KeyWindowOcclusion> {
        backend::key_window_occlusion()
    }

    fn set_window_role(&self, handle: HostWindowHandle, role: WindowRole) {
        backend::set_window_role(handle, role);
    }

    fn set_window_accessibility_title(&self, handle: HostWindowHandle) {
        backend::set_window_accessibility_title(handle);
    }

    fn accessibility_title(&self, handle: HostWindowHandle) -> Option<String> {
        backend::accessibility_title(handle)
    }

    fn accessibility_subrole(&self, handle: HostWindowHandle) -> Option<String> {
        backend::accessibility_subrole(handle)
    }

    fn caller_app_for_link(&self, sent_by: Option<&str>) -> Option<CallerApp> {
        backend::caller_app_for_link(sent_by)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NativeWindowChromeBridge;

impl WindowChromeBridge for NativeWindowChromeBridge {
    fn capabilities(&self) -> HostCapabilities {
        backend::capabilities()
    }

    fn corner_sample(&self, window: &gpui::Window) -> Option<CornerSample> {
        backend::corner_sample(window)
    }

    fn request_hidden_frame(&self, window: &mut gpui::Window) {
        backend::request_hidden_frame(window);
    }

    fn keep_above_other_apps(&self, window: &mut gpui::Window) -> bool {
        backend::keep_above_other_apps(window)
    }

    fn toggle_keep_on_top(&self, window: &mut gpui::Window) -> Option<bool> {
        backend::toggle_keep_on_top(window)
    }

    fn floats_above_other_apps(&self, window: &mut gpui::Window) -> bool {
        backend::floats_above_other_apps(window)
    }

    fn settle_utility_level(
        &self,
        window: &mut gpui::Window,
        kind: UtilityWindowKind,
        floating: bool,
    ) {
        backend::settle_utility_level(window, kind, floating);
    }
}

impl AppCoordinator {
    pub fn gpui_window(&self, window: &WindowId) -> Option<gpui::AnyWindowHandle> {
        self.bridge.lock().gpui.get(window).copied()
    }

    pub(crate) fn register_app_window(&self, window: &WindowId, handle: Option<HostWindowHandle>) {
        let mut bridge = self.bridge.lock();
        match handle {
            Some(handle) if handle.is_valid() => {
                bridge.app_windows.insert(window.clone(), handle);
            }
            _ => {
                bridge.app_windows.remove(window);
            }
        }
    }

    pub(crate) fn unregister_gpui_bridge(&self, window: &WindowId) -> bool {
        let mut bridge = self.bridge.lock();
        bridge.app_windows.remove(window);
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        bridge.gpui_geometry.remove(window);
        bridge.gpui.remove(window).is_some()
    }

    #[cfg(test)]
    pub(crate) fn unregister_app_window(&self, window: &WindowId) {
        self.bridge.lock().app_windows.remove(window);
    }

    #[cfg(any(not(target_os = "macos"), test))]
    pub(crate) fn registered_app_window(&self, window: &WindowId) -> Option<HostWindowHandle> {
        self.bridge.lock().app_windows.get(window).copied()
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn gpui_window_handle(window: &gpui::Window) -> HostWindowHandle {
    HostWindowHandle::from_raw(window.window_handle().window_id().as_u64() as usize)
}

#[cfg(any(not(any(target_os = "macos", target_os = "windows")), test))]
pub(crate) fn linux_corner_sample(
    window: HostWindowHandle,
    fullscreen: bool,
    maximized: bool,
    decorations: gpui::Decorations,
) -> CornerSample {
    let tiled = matches!(
        decorations,
        gpui::Decorations::Client { tiling } if tiling.is_tiled()
    );
    CornerSample {
        window,
        square_now: fullscreen || maximized || tiled,
        radius: None,
        windowed_radius: None,
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn state_geometry(
    coordinator: &AppCoordinator,
    window: &WindowId,
) -> Option<WindowGeometry> {
    use ardia_platform::{WindowStateFlag, WindowStateFlags};
    let state = coordinator.store().snapshot();
    let row = state.window(window.as_str())?;
    let frame = row
        .frame
        .map(|frame| LogicalRect::new(frame.x, frame.y, frame.width, frame.height))
        .unwrap_or_default();
    let full_screen = row.full_screen.is_some();
    let page_full_screen = state.fullscreen_tab(window.as_str()).is_some();
    let zoomed = !full_screen && row.maximized;
    let key = coordinator.platform_focus_window().as_ref() == Some(window);
    let flags = WindowStateFlags::EMPTY
        .with(WindowStateFlag::Zoomed, zoomed)
        .with(WindowStateFlag::FullScreen, full_screen)
        .with(WindowStateFlag::PageFullScreen, page_full_screen)
        .with(WindowStateFlag::Visible, true)
        .with(WindowStateFlag::ShownOnScreen, true)
        .with(WindowStateFlag::Key, key);
    Some(WindowGeometry {
        frame,
        flags,
        display: None,
    })
}

#[cfg(test)]
thread_local! {
    static TEST_BRIDGE: RefCell<Option<Arc<dyn HostWindowBridge>>> = const { RefCell::new(None) };
}

#[cfg(test)]
pub struct TestBridgeGuard {
    previous: Option<Arc<dyn HostWindowBridge>>,
}

#[cfg(test)]
impl Drop for TestBridgeGuard {
    fn drop(&mut self) {
        let previous = self.previous.take();
        let _ = TEST_BRIDGE.try_with(|slot| {
            *slot.borrow_mut() = previous;
        });
    }
}

#[cfg(test)]
pub fn install_test_bridge(bridge: Arc<dyn HostWindowBridge>) -> TestBridgeGuard {
    let previous = TEST_BRIDGE.with(|slot| slot.borrow_mut().replace(bridge));
    TestBridgeGuard { previous }
}

fn with_bridge<T>(body: impl FnOnce(&dyn HostWindowBridge) -> T) -> T {
    #[cfg(test)]
    {
        let installed = TEST_BRIDGE.with(|slot| slot.borrow().clone());
        if let Some(bridge) = installed {
            return body(&*bridge);
        }
    }
    body(&NativeHostWindowBridge)
}

pub fn capabilities() -> HostCapabilities {
    with_bridge(|bridge| bridge.capabilities())
}

pub fn native_handle(coordinator: &AppCoordinator, window: &WindowId) -> Option<HostWindowHandle> {
    with_bridge(|bridge| bridge.native_handle(coordinator, window))
}

pub fn geometry(coordinator: &AppCoordinator, window: &WindowId) -> Option<WindowGeometry> {
    with_bridge(|bridge| bridge.geometry(coordinator, window))
}

pub fn is_visible(coordinator: &AppCoordinator, window: &WindowId) -> bool {
    with_bridge(|bridge| bridge.is_visible(coordinator, window))
}

pub fn set_frame(
    coordinator: &AppCoordinator,
    window: &WindowId,
    frame: LogicalRect,
) -> Result<WindowGeometry, FrameOpError> {
    with_bridge(|bridge| bridge.set_frame(coordinator, window, frame))
}

pub fn set_zoomed(
    coordinator: &AppCoordinator,
    window: &WindowId,
    on: bool,
) -> Result<WindowGeometry, FrameOpError> {
    with_bridge(|bridge| bridge.set_zoomed(coordinator, window, on))
}

pub fn is_key_window(coordinator: &AppCoordinator, window: &WindowId) -> Option<bool> {
    with_bridge(|bridge| bridge.is_key_window(coordinator, window))
}

pub fn key_window_occlusion() -> Option<KeyWindowOcclusion> {
    with_bridge(|bridge| bridge.key_window_occlusion())
}

pub fn set_window_role(handle: HostWindowHandle, role: WindowRole) {
    with_bridge(|bridge| bridge.set_window_role(handle, role));
}

pub fn set_window_accessibility_title(handle: HostWindowHandle) {
    with_bridge(|bridge| bridge.set_window_accessibility_title(handle));
}

pub fn accessibility_title(handle: HostWindowHandle) -> Option<String> {
    with_bridge(|bridge| bridge.accessibility_title(handle))
}

pub fn accessibility_subrole(handle: HostWindowHandle) -> Option<String> {
    with_bridge(|bridge| bridge.accessibility_subrole(handle))
}

pub fn caller_app_for_link(sent_by: Option<&str>) -> Option<CallerApp> {
    with_bridge(|bridge| bridge.caller_app_for_link(sent_by))
}

pub fn handoff_install(coordinator: &Arc<AppCoordinator>) {
    backend::handoff_install(coordinator);
}

pub fn handoff_opened(window: &WindowId, link_from: Option<&crate::little_handoff::LinkReturn>) {
    backend::handoff_opened(window, link_from);
}

pub fn handoff_close_asked(coordinator: &AppCoordinator, window: &WindowId) {
    backend::handoff_close_asked(coordinator, window);
}

pub fn handoff_close_cancelled(window: &WindowId) {
    backend::handoff_close_cancelled(window);
}

pub fn handoff_closed(window: &WindowId) {
    backend::handoff_closed(window);
}

pub fn handoff_disarm(window: &WindowId) {
    backend::handoff_disarm(window);
}

pub fn handoff_app_link_opened_from(tab: Option<ardia_state::TabId>) {
    backend::handoff_app_link_opened_from(tab);
}

pub fn corner_sample(window: &gpui::Window) -> Option<CornerSample> {
    NativeWindowChromeBridge.corner_sample(window)
}

pub fn request_hidden_frame(window: &mut gpui::Window) {
    NativeWindowChromeBridge.request_hidden_frame(window);
}

pub fn keep_above_other_apps(window: &mut gpui::Window) -> bool {
    NativeWindowChromeBridge.keep_above_other_apps(window)
}

pub fn toggle_keep_on_top(window: &mut gpui::Window) -> Option<bool> {
    NativeWindowChromeBridge.toggle_keep_on_top(window)
}

pub fn floats_above_other_apps(window: &mut gpui::Window) -> bool {
    NativeWindowChromeBridge.floats_above_other_apps(window)
}

pub fn settle_utility_level(window: &mut gpui::Window, kind: UtilityWindowKind, floating: bool) {
    NativeWindowChromeBridge.settle_utility_level(window, kind, floating);
}
