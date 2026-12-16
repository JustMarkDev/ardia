#[path = "native_geometry.rs"]
mod native_geometry;
pub(crate) use native_geometry::GeometryCache;

use std::sync::{Arc, OnceLock};

use ardia_platform::{
    CallerApp, FrameOpError, HostCapabilities, HostWindowHandle, LogicalRect, OsKind,
    WindowGeometry, WindowRole, WindowStateFlag, WindowStateFlags,
};
use ardia_state::WindowId;
use ardia_ui::host::UtilityWindowKind;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromRect};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetForegroundWindow, GetWindowRect, IsIconic, IsWindow, IsWindowVisible,
    IsZoomed, SW_MAXIMIZE, SW_RESTORE, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos, ShowWindow,
};

use crate::coordinator::AppCoordinator;
use crate::host_window::windows_frame::{WindowBorderOffset, client_pixels};
use crate::host_window::{CornerSample, KeyWindowOcclusion, MAX_FRAME_COORDINATE, state_geometry};
use crate::platform::gpui_window_handle;

const FIRST_ROUNDED_BUILD: u32 = 22000;
const ROUNDED_RADIUS: f64 = 8.0;

type IsWindowArranged = unsafe extern "system" fn(HWND) -> i32;

pub fn capabilities() -> HostCapabilities {
    HostCapabilities::for_os(OsKind::Windows)
}

pub(crate) fn windowed_radius(build: u32) -> f64 {
    if build >= FIRST_ROUNDED_BUILD {
        ROUNDED_RADIUS
    } else {
        0.0
    }
}

pub(crate) fn page_radius(build: u32) -> f64 {
    if build >= FIRST_ROUNDED_BUILD {
        f64::from(ardia_theme::layout::DEFAULT_WINDOW_CORNER_RADIUS)
    } else {
        0.0
    }
}

pub(crate) fn build() -> u32 {
    static BUILD: OnceLock<u32> = OnceLock::new();
    *BUILD.get_or_init(|| {
        windows_registry::LOCAL_MACHINE
            .open(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
            .and_then(|key| key.get_string("CurrentBuildNumber"))
            .ok()
            .and_then(|build| build.trim().parse().ok())
            .unwrap_or(0)
    })
}

fn is_window_arranged() -> Option<IsWindowArranged> {
    static FOUND: OnceLock<Option<usize>> = OnceLock::new();
    let address = *FOUND.get_or_init(|| unsafe {
        let user32 = GetModuleHandleW(windows_sys::w!("user32.dll"));
        if user32.is_null() {
            return None;
        }
        GetProcAddress(user32, windows_sys::s!("IsWindowArranged")).map(|found| found as usize)
    });
    address.map(|address| unsafe { std::mem::transmute::<usize, IsWindowArranged>(address) })
}

fn snapped_or_maximized(hwnd: HWND) -> bool {
    unsafe {
        IsZoomed(hwnd) != 0 || is_window_arranged().is_some_and(|arranged| arranged(hwnd) != 0)
    }
}

pub(crate) fn window_scale(hwnd: HWND) -> Option<f64> {
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    (dpi != 0).then_some(f64::from(dpi) / 96.0)
}

fn window_metrics(hwnd: HWND) -> Option<([i32; 4], WindowBorderOffset)> {
    let mut window = RECT::default();
    let mut client = RECT::default();
    if unsafe {
        GetWindowRect(hwnd, &raw mut window) == 0 || GetClientRect(hwnd, &raw mut client) == 0
    } {
        return None;
    }
    let width = window.right - window.left;
    let height = window.bottom - window.top;
    let border = WindowBorderOffset {
        width: width - (client.right - client.left),
        height: height - (client.bottom - client.top),
    };
    Some(([window.left, window.top, width, height], border))
}

pub fn native_handle(coordinator: &AppCoordinator, window: &WindowId) -> Option<HostWindowHandle> {
    coordinator.store().snapshot().window(window.as_str())?;
    let handle = coordinator.registered_app_window(window)?;
    let hwnd: HWND = handle.as_ptr();
    (unsafe { IsWindow(hwnd) != 0 }).then_some(handle)
}

pub fn geometry(coordinator: &AppCoordinator, window: &WindowId) -> Option<WindowGeometry> {
    let state = coordinator.store().snapshot();
    let row = state.window(window.as_str())?;
    let full_screen = row.full_screen.is_some();
    let page_full_screen = state.fullscreen_tab(window.as_str()).is_some();
    if let Some(handle) = coordinator.registered_app_window(window) {
        let hwnd: HWND = handle.as_ptr();
        if unsafe { IsWindow(hwnd) == 0 } {
            return None;
        }
        let (outer, border) = window_metrics(hwnd)?;
        let frame = border.logical(outer, window_scale(hwnd)?);
        let zoomed = !full_screen && unsafe { IsZoomed(hwnd) != 0 };
        let miniaturized = unsafe { IsIconic(hwnd) != 0 };
        let visible = unsafe { IsWindowVisible(hwnd) != 0 };
        let key = unsafe { GetForegroundWindow() == hwnd };
        let flags = WindowStateFlags::EMPTY
            .with(WindowStateFlag::Zoomed, zoomed)
            .with(WindowStateFlag::FullScreen, full_screen)
            .with(WindowStateFlag::PageFullScreen, page_full_screen)
            .with(WindowStateFlag::Miniaturized, miniaturized)
            .with(WindowStateFlag::Visible, visible)
            .with(WindowStateFlag::ShownOnScreen, visible && !miniaturized)
            .with(WindowStateFlag::Key, key);
        return Some(WindowGeometry {
            frame,
            flags,
            display: None,
        });
    }
    coordinator.gpui_window(window)?;
    state_geometry(coordinator, window)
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
    let handle = coordinator
        .registered_app_window(window)
        .ok_or(FrameOpError::Unsupported)?;
    let hwnd: HWND = handle.as_ptr();
    let scale = window_scale(hwnd).ok_or(FrameOpError::NotOnScreen)?;
    let [left, top, width, height] = client_pixels(frame, scale);
    if width <= 0 || height <= 0 {
        return Err(FrameOpError::InvalidFrame);
    }
    let rect = RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    };
    if unsafe { MonitorFromRect(&rect, MONITOR_DEFAULTTONULL) }.is_null() {
        return Err(FrameOpError::Offscreen);
    }
    if unsafe { IsZoomed(hwnd) != 0 || IsIconic(hwnd) != 0 } {
        unsafe {
            ShowWindow(hwnd, SW_RESTORE);
        }
    }
    let (_, border) = window_metrics(hwnd).ok_or(FrameOpError::NotOnScreen)?;
    let [x, y, width, height] = border.window_pixels([left, top, width, height]);
    let moved = unsafe {
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            x,
            y,
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        ) != 0
    };
    if !moved {
        return Err(if unsafe { IsWindow(hwnd) == 0 } {
            FrameOpError::NotOnScreen
        } else {
            FrameOpError::Offscreen
        });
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
    let handle = coordinator
        .registered_app_window(window)
        .ok_or(FrameOpError::Unsupported)?;
    let hwnd: HWND = handle.as_ptr();
    if unsafe { IsWindow(hwnd) == 0 } {
        return Err(FrameOpError::NotOnScreen);
    }
    if before.is_zoomed() != on {
        unsafe {
            ShowWindow(hwnd, if on { SW_MAXIMIZE } else { SW_RESTORE });
        }
    }
    geometry(coordinator, window).ok_or(FrameOpError::NotOnScreen)
}

pub fn is_key_window(coordinator: &AppCoordinator, window: &WindowId) -> Option<bool> {
    geometry(coordinator, window).map(|geometry| geometry.is_key())
}

pub fn key_window_occlusion() -> Option<KeyWindowOcclusion> {
    None
}

pub(crate) fn page_surface(window: &gpui::Window) -> Option<HostWindowHandle> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(win32) => HostWindowHandle::new(win32.hwnd.get() as usize),
        _ => None,
    }
}

pub fn corner_sample(window: &gpui::Window) -> Option<CornerSample> {
    let surface = page_surface(window);
    let hwnd = surface.map(HostWindowHandle::as_ptr);
    let build = build();
    let windowed = windowed_radius(build);
    let square_now =
        window.is_fullscreen() || window.is_maximized() || hwnd.is_some_and(snapped_or_maximized);
    let key = surface.unwrap_or_else(|| gpui_window_handle(window));
    Some(CornerSample {
        window: key,
        square_now,
        radius: Some(windowed),
        windowed_radius: Some(page_radius(build)),
    })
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
