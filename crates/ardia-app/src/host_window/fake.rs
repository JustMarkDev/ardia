use std::collections::HashMap;
use std::sync::Arc;

use ardia_platform::{
    CallerApp, FrameOpError, HostCapabilities, HostCapability, HostWindowHandle, LogicalRect,
    OsKind, WindowGeometry, WindowRole, WindowStateFlag, WindowStateFlags,
};
use ardia_state::WindowId;
use parking_lot::Mutex;

use super::{HostWindowBridge, KeyWindowOcclusion, MAX_FRAME_COORDINATE};
use crate::coordinator::AppCoordinator;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DesktopProfile {
    MacOs,
    Windows,
    LinuxX11,
    LinuxWayland,
    LinuxTilingWm,
}

impl DesktopProfile {
    pub const ALL: [Self; 5] = [
        Self::MacOs,
        Self::Windows,
        Self::LinuxX11,
        Self::LinuxWayland,
        Self::LinuxTilingWm,
    ];

    pub const fn os(self) -> OsKind {
        match self {
            Self::MacOs => OsKind::Mac,
            Self::Windows => OsKind::Windows,
            Self::LinuxX11 | Self::LinuxWayland | Self::LinuxTilingWm => OsKind::Linux,
        }
    }

    pub const fn capabilities(self) -> HostCapabilities {
        match self {
            Self::MacOs => HostCapabilities::for_os(OsKind::Mac),
            Self::Windows => HostCapabilities::for_os(OsKind::Windows),
            Self::LinuxX11 => HostCapabilities::for_os(OsKind::Linux)
                .with(HostCapability::CanSetWindowOrigin, true),
            Self::LinuxWayland => HostCapabilities::for_os(OsKind::Linux)
                .with(HostCapability::CanSetWindowOrigin, false),
            Self::LinuxTilingWm => HostCapabilities::for_os(OsKind::Linux)
                .with(HostCapability::CanSetWindowOrigin, false)
                .with(HostCapability::CanKeepOnTop, false),
        }
    }

    pub const fn is_tiling_wm(self) -> bool {
        matches!(self, Self::LinuxTilingWm)
    }
}

#[derive(Clone, Debug)]
pub struct FakeWindowEntry {
    pub handle: HostWindowHandle,
    pub geometry: WindowGeometry,
    pub has_parent: bool,
    pub role: Option<WindowRole>,
    pub accessibility_title: Option<String>,
}

impl FakeWindowEntry {
    pub fn visible(handle: usize, frame: LogicalRect) -> Self {
        let flags = WindowStateFlags::EMPTY
            .with(WindowStateFlag::Visible, true)
            .with(WindowStateFlag::ShownOnScreen, true);
        Self {
            handle: HostWindowHandle::from_raw(handle),
            geometry: WindowGeometry {
                frame,
                flags,
                display: Some("display-1".to_owned()),
            },
            has_parent: false,
            role: None,
            accessibility_title: None,
        }
    }
}

struct FakeState {
    profile: DesktopProfile,
    capabilities: HostCapabilities,
    windows: HashMap<WindowId, FakeWindowEntry>,
    handles: HashMap<HostWindowHandle, WindowId>,
    displays: Vec<LogicalRect>,
    key_occlusion: Option<KeyWindowOcclusion>,
    caller_app: Option<CallerApp>,
}

pub struct FakeHostWindowBridge {
    state: Mutex<FakeState>,
}

impl FakeHostWindowBridge {
    pub fn for_profile(profile: DesktopProfile) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(FakeState {
                profile,
                capabilities: profile.capabilities(),
                windows: HashMap::new(),
                handles: HashMap::new(),
                displays: vec![LogicalRect::new(0.0, 0.0, 1440.0, 900.0)],
                key_occlusion: None,
                caller_app: None,
            }),
        })
    }

    pub fn profile(&self) -> DesktopProfile {
        self.state.lock().profile
    }

    pub fn set_displays(&self, displays: Vec<LogicalRect>) {
        self.state.lock().displays = displays;
    }

    pub fn set_window(&self, window: WindowId, mut entry: FakeWindowEntry) {
        let mut state = self.state.lock();
        if state.profile.is_tiling_wm() {
            entry.geometry.flags = entry.geometry.flags.with(WindowStateFlag::Tiled, true);
        }
        if entry.handle.is_valid() {
            state.handles.insert(entry.handle, window.clone());
        }
        state.windows.insert(window, entry);
    }

    pub fn remove_window(&self, window: &WindowId) {
        let mut state = self.state.lock();
        if let Some(entry) = state.windows.remove(window) {
            state.handles.remove(&entry.handle);
        }
    }

    pub fn set_key_occlusion(&self, occlusion: Option<KeyWindowOcclusion>) {
        self.state.lock().key_occlusion = occlusion;
    }

    pub fn set_caller_app(&self, caller: Option<CallerApp>) {
        self.state.lock().caller_app = caller;
    }

    pub fn set_title_text(&self, window: &WindowId, title: impl Into<String>) {
        if let Some(entry) = self.state.lock().windows.get_mut(window) {
            entry.accessibility_title = Some(title.into());
        }
    }
}

impl HostWindowBridge for FakeHostWindowBridge {
    fn capabilities(&self) -> HostCapabilities {
        self.state.lock().capabilities
    }

    fn native_handle(
        &self,
        _coordinator: &AppCoordinator,
        window: &WindowId,
    ) -> Option<HostWindowHandle> {
        self.state
            .lock()
            .windows
            .get(window)
            .map(|entry| entry.handle)
            .filter(|handle| handle.is_valid())
    }

    fn geometry(&self, _coordinator: &AppCoordinator, window: &WindowId) -> Option<WindowGeometry> {
        self.state
            .lock()
            .windows
            .get(window)
            .map(|entry| entry.geometry.clone())
    }

    fn set_frame(
        &self,
        _coordinator: &AppCoordinator,
        window: &WindowId,
        frame: LogicalRect,
    ) -> Result<WindowGeometry, FrameOpError> {
        let mut state = self.state.lock();
        let can_place = state.capabilities.can_set_window_origin();
        let displays = state.displays.clone();
        let entry = state
            .windows
            .get_mut(window)
            .ok_or(FrameOpError::NotOnScreen)?;
        if entry.geometry.is_full_screen() {
            return Err(FrameOpError::FullScreen);
        }
        if entry.has_parent {
            return Err(FrameOpError::HasParent);
        }
        if !frame.is_usable(MAX_FRAME_COORDINATE) {
            return Err(FrameOpError::InvalidFrame);
        }
        if !can_place {
            return Err(FrameOpError::Unsupported);
        }
        let overlaps = displays
            .iter()
            .any(|display| display.overlap_area(frame) > 0.0);
        if !overlaps {
            return Err(FrameOpError::Offscreen);
        }
        entry.geometry.frame = frame;
        Ok(entry.geometry.clone())
    }

    fn set_zoomed(
        &self,
        _coordinator: &AppCoordinator,
        window: &WindowId,
        on: bool,
    ) -> Result<WindowGeometry, FrameOpError> {
        let mut state = self.state.lock();
        let tiling = state.profile.is_tiling_wm();
        let entry = state
            .windows
            .get_mut(window)
            .ok_or(FrameOpError::NotOnScreen)?;
        if entry.geometry.is_full_screen() {
            return Err(FrameOpError::FullScreen);
        }
        if tiling {
            return Err(FrameOpError::Unsupported);
        }
        entry.geometry.flags = entry.geometry.flags.with(WindowStateFlag::Zoomed, on);
        Ok(entry.geometry.clone())
    }

    fn key_window_occlusion(&self) -> Option<KeyWindowOcclusion> {
        self.state.lock().key_occlusion
    }

    fn set_window_role(&self, handle: HostWindowHandle, role: WindowRole) {
        let mut state = self.state.lock();
        if !state.capabilities.can_join_fullscreen_spaces() {
            return;
        }
        if let Some(window) = state.handles.get(&handle).cloned()
            && let Some(entry) = state.windows.get_mut(&window)
        {
            entry.role = Some(role);
        }
    }

    fn set_window_accessibility_title(&self, handle: HostWindowHandle) {
        let mut state = self.state.lock();
        if !state.capabilities.can_join_fullscreen_spaces() {
            return;
        }
        if let Some(window) = state.handles.get(&handle).cloned()
            && let Some(entry) = state.windows.get_mut(&window)
            && entry.accessibility_title.is_none()
        {
            entry.accessibility_title = Some("Ardia".to_owned());
        }
    }

    fn accessibility_title(&self, handle: HostWindowHandle) -> Option<String> {
        let state = self.state.lock();
        if !state.capabilities.can_join_fullscreen_spaces() {
            return None;
        }
        let window = state.handles.get(&handle)?;
        state.windows.get(window)?.accessibility_title.clone()
    }

    fn accessibility_subrole(&self, handle: HostWindowHandle) -> Option<String> {
        let state = self.state.lock();
        if !state.capabilities.can_join_fullscreen_spaces() {
            return None;
        }
        let window = state.handles.get(&handle)?;
        state
            .windows
            .get(window)?
            .role
            .map(|role| role.subrole().to_owned())
    }

    fn caller_app_for_link(&self, _sent_by: Option<&str>) -> Option<CallerApp> {
        let state = self.state.lock();
        state
            .capabilities
            .can_handoff_caller_app()
            .then(|| state.caller_app.clone())
            .flatten()
    }
}
