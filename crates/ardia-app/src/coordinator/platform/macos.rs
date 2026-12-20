use ardia_engine::{EngineBackend, EngineTabId, EngineWindowId, NativeView, NativeWindow};
use ardia_state::WindowId;
use ardia_ui::UtilityWindowKind;
use parking_lot::Mutex;

use crate::coordinator::{AppCoordinator, EngineSide};
pub(crate) use crate::main_thread::mac::app_active;
pub(crate) use crate::meadow::mac::cover_screen;
pub(crate) use crate::recorder::start as report_record;

impl Drop for EngineSide {
    fn drop(&mut self) {
        for (_, view) in self.hosted.values() {
            crate::hidden_pages::mac::forget_host(view.handle().as_ptr());
        }
    }
}

#[derive(Default)]
pub(crate) struct State {
    settings_window: Mutex<Option<(gpui::WindowId, isize)>>,
}

pub(crate) fn press_uptime_seconds() -> Option<f64> {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    (unsafe { libc::clock_gettime(libc::CLOCK_UPTIME_RAW, &mut now) } == 0)
        .then(|| now.tv_sec as f64 + now.tv_nsec as f64 / 1e9)
}

impl AppCoordinator {
    pub(crate) const USES_PAGE_SCRIPT_TINT: bool = true;
    pub(crate) const SUPPORTS_APP_SHIMS: bool = true;
    pub(crate) const SUPPORTS_PIP_GLASS: bool = true;
    pub(crate) const CAN_WAKE_HIDDEN_PAGE: bool = true;
    pub(crate) const PRELOAD_MENU_EXTENSIONS: bool = true;
    pub(crate) const SUPPORTS_WEBKIT: bool = true;

    pub(crate) fn prepare_little_window(&self, window: &WindowId, native: &NativeWindow) {
        if crate::little_handoff::opens_link_over_other_spaces(window, self.config.background) {
            ardia_engine::macos::platform::prepare_little_link_window(native);
        }
        crate::acted_full_screen::join_full_screen_spaces(native.handle());
    }

    pub(crate) fn cancel_scroll_for_engine_tab(&self, engine_tab: EngineTabId) {
        let Some(side) = self.side() else {
            return;
        };
        let handle = side
            .borrow()
            .views
            .get(&engine_tab)
            .map(|view| view.handle().0.cast_const());
        if let Some(handle) = handle {
            unsafe {
                crate::scroll_phase::cancel_for_ancestor_view_ptr(handle);
            }
        }
    }

    pub(crate) fn docked_devtools_focused(&self, window: EngineWindowId) -> bool {
        use objc2_app_kit::{NSView, NSWindow};

        let Some(side) = self.side.get().and_then(|side| side.try_borrow().ok()) else {
            return false;
        };
        let Some((native, _)) = side.hosted.get(&window) else {
            return false;
        };
        if side.devtools.is_empty() || !native.is_owned() {
            return false;
        }
        let window = unsafe { &*native.handle().as_ptr().cast::<NSWindow>() };
        let responder = window.firstResponder();
        let Some(focused) = responder.as_ref().and_then(|r| r.downcast_ref::<NSView>()) else {
            return false;
        };
        side.devtools.values().any(|view| {
            view.is_owned()
                && focused.isDescendantOf(unsafe { &*view.handle().as_ptr().cast::<NSView>() })
        })
    }

    pub fn settings_is_key(&self) -> bool {
        if self.backend() == EngineBackend::Mac {
            use objc2::runtime::AnyObject;
            use objc2::{class, msg_send};
            if objc2_foundation::MainThreadMarker::new().is_some() {
                let Some((_, number)) = *self.platform.settings_window.lock() else {
                    return false;
                };
                return unsafe {
                    let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
                    let key: *mut AnyObject = msg_send![app, keyWindow];
                    if key.is_null() {
                        return false;
                    }
                    let key_number: isize = msg_send![key, windowNumber];
                    key_number == number
                };
            }
        }
        *self.key_utility.lock() == Some(UtilityWindowKind::Settings)
    }

    pub(crate) fn register_settings_window(
        &self,
        id: gpui::WindowId,
        handle: ardia_engine::NativeWindowHandle,
    ) {
        let native = handle.0.cast::<objc2::runtime::AnyObject>();
        let number: isize = unsafe { objc2::msg_send![native, windowNumber] };
        *self.platform.settings_window.lock() = Some((id, number));
    }

    pub(crate) fn unregister_settings_window(&self, id: gpui::WindowId) {
        let mut settings = self.platform.settings_window.lock();
        if settings.is_some_and(|(window, _)| window == id) {
            *settings = None;
            self.follow_key_utility(None);
        }
    }

    pub fn platform_window(&self) -> Option<WindowId> {
        if self.config.hosts_native_windows {
            return self.app_key_window();
        }
        self.platform_focus_window()
    }

    fn app_key_window(&self) -> Option<WindowId> {
        crate::hosted_input::key_and_main_windows()
            .into_iter()
            .flatten()
            .find_map(|native| {
                let engine_window = self.hosted_engine_window(native)?;
                self.bridge.lock().windows.by_right(&engine_window).cloned()
            })
    }

    pub(crate) fn window_of_native(&self, native: usize) -> Option<WindowId> {
        let id = self.hosted_engine_window(native)?;
        self.bridge.try_lock()?.windows.by_right(&id).cloned()
    }

    fn hosted_engine_window(&self, native: usize) -> Option<EngineWindowId> {
        let side = self.side.get()?.try_borrow().ok()?;
        side.hosted
            .iter()
            .find(|(_, (window, _))| window.handle().as_ptr() as usize == native)
            .map(|(engine_window, _)| *engine_window)
    }

    pub(crate) fn load_app_icon(&self) {}

    pub(crate) fn apply_app_icon(&self) {}

    pub(crate) fn open_meadow_view(
        &self,
        night: bool,
        creeper: bool,
    ) -> Option<ardia_engine::NativeViewHandle> {
        let page = crate::meadow::write_page(self.config.data_dir.as_deref()?)?;
        let meadow = crate::meadow::mac::create(&page, night, creeper)?;
        let handle = ardia_engine::NativeViewHandle(meadow.view_ptr());
        *crate::meadow::shown().lock() = Some(crate::meadow::Shown(meadow));
        Some(handle)
    }
}

pub(crate) fn forget_replaced_host(
    new_ptr: *mut std::ffi::c_void,
    replaced: Option<(NativeWindow, NativeView)>,
) {
    if let Some((_, old_view)) = replaced
        && old_view.handle().as_ptr() != new_ptr
    {
        crate::hidden_pages::mac::forget_host(old_view.handle().as_ptr());
    }
}

pub(crate) fn report_player(path: Option<&str>) -> Option<ardia_engine::NativeViewHandle> {
    match path {
        Some(path) => crate::recorder::open_player(path),
        None => {
            crate::recorder::close_player();
            None
        }
    }
}

pub(crate) fn pip_window_is_key() -> bool {
    unsafe extern "C" {
        fn ardia_pip_window_is_key() -> bool;
    }
    unsafe { ardia_pip_window_is_key() }
}

pub(crate) fn set_meadow_alpha(alpha: f64) {
    if let Some(shown) = crate::meadow::shown().lock().as_ref() {
        shown.0.set_alpha(alpha);
    }
}

pub(crate) fn close_meadow() {
    crate::meadow::shown().lock().take();
}

pub(crate) fn onboarding_system() -> ardia_ui::OnboardingSystem {
    crate::system_setup::probe(&crate::system_setup::PlatformSystem)
}

pub(crate) fn apply_onboarding_system(
    choice: ardia_ui::OnboardingSystemChoice,
    allowed: bool,
    dir: Option<std::path::PathBuf>,
) {
    let started = crate::counted::thread_under(
        "ardia-default-browser",
        crate::counted::token(),
        move || {
            let calls = crate::system_setup::PlatformSystem;
            let before = crate::system_setup::probe(&calls);
            let applied = crate::system_setup::apply(&calls, choice, before, allowed);
            if applied.became_default
                && choice.trial
                && let Some(dir) = dir
            {
                crate::onboarding_doc::record_trial(&dir, ardia_state::store::now_ms());
            }
        },
    );
    if let Err(problem) = started {
        log::warn!("[system] the default-browser choice wasn't applied: {problem}");
    }
}

pub(crate) fn safari_access() -> bool {
    std::env::var_os("HOME")
        .is_some_and(|home| crate::import_readers::safari_has_access(std::path::Path::new(&home)))
}

pub(crate) fn can_exit_page_full_screen(app: &AppCoordinator, window: &gpui::Window) -> bool {
    if ardia_ui::window::keeps_key_look() {
        return true;
    }
    crate::full_screen_menu_bar::watch(app);
    window.is_visible() && crate::full_screen_menu_bar::on_active_space(window)
}

pub(crate) fn will_exit_page_full_screen(app: &AppCoordinator) {
    app.hold_auto_pip_for_window_exit();
}

pub(crate) fn settings_pane_shown(pane: Option<&'static str>) {
    if pane == Some("general") {
        crate::updater::prepare_install();
    }
}
