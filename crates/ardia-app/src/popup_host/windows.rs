use ardia_platform::HostWindowHandle;
use ardia_state::shortcuts::{Modifiers, Platform};
use ardia_state::{TabId, WindowId};
use windows_sys::Win32::Foundation::POINT;
use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN,
};
use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;

use crate::popup_host::{NativePopupHostBridge, PopupHostBridge};
use crate::{AppCoordinator, page_inert, page_keys, page_pointer};

impl PopupHostBridge for NativePopupHostBridge {
    fn page_surface(&self, window: &gpui::Window) -> Option<HostWindowHandle> {
        crate::host_window::backend::page_surface(window)
    }

    fn watch_keys(&self, owner: HostWindowHandle, handle: gpui::AnyWindowHandle, cx: &gpui::App) {
        page_keys::watch(owner.raw() as isize, handle, cx.to_async());
    }

    fn watch_pointer(
        &self,
        owner: HostWindowHandle,
        handle: gpui::AnyWindowHandle,
        cx: &gpui::App,
    ) {
        page_pointer::watch(owner.raw() as isize, handle, cx.to_async());
    }

    fn hold_page(&self, app: &AppCoordinator, window: &WindowId) {
        if page_inert::holds(window) {
            return;
        }
        if let Some(engine) = app.engine()
            && let Some(id) = app.engine_window(window)
            && let Ok(native) = engine.native_window_handle(id)
            && let Some(owner) = HostWindowHandle::from_ptr(native.handle().as_ptr())
        {
            page_inert::hold(app.weak(), window.clone(), owner.raw() as isize);
        }
    }

    fn release_page(&self, window: &WindowId) {
        page_inert::release(window);
    }

    fn forget_window(&self, app: &AppCoordinator, window: &WindowId) {
        page_inert::forget(window);
        if let Some(handle) = app.gpui_window(window) {
            page_keys::forget(handle);
            page_pointer::forget(handle);
        }
    }

    fn switcher_keys_held(&self, binding: Modifiers) -> bool {
        let down = |key: u16| unsafe { GetKeyState(i32::from(key)) < 0 };
        ardia_ui::sidebar::tab_switcher::keys_held_in(
            Platform::Windows,
            binding,
            &gpui::Modifiers {
                control: down(VK_CONTROL),
                alt: down(VK_MENU),
                platform: down(VK_LWIN) || down(VK_RWIN),
                ..Default::default()
            },
        )
    }

    fn pointer_from_bottom(&self, app: &AppCoordinator, tab: &TabId) -> Option<f64> {
        let state = app.store().snapshot();
        let window = &state.tab(tab.as_str())?.window_id;
        let hwnd = crate::host_window::native_handle(app, window)?.as_ptr();
        let frame = app
            .bridge
            .lock()
            .page_slots
            .get(window)?
            .iter()
            .find(|(id, _)| id == tab)?
            .1;
        let mut point = POINT::default();
        let scale = crate::host_window::backend::window_scale(hwnd)?;
        if unsafe { GetCursorPos(&mut point) == 0 || ScreenToClient(hwnd, &mut point) == 0 } {
            return None;
        }
        crate::popup_host::slot_distance(frame, (point.x, point.y), scale)
    }
}
