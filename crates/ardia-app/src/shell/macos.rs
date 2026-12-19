use super::{
    AnyWindowHandle, App, AppCoordinator, Arc, DownloadsChoice, DownloadsQuestion, Shell,
    ShellBackend, ShellMode, ShownWindow, UtilityWindowKind, WindowId, WindowKind,
};

#[path = "menu.rs"]
mod menu;
#[cfg(test)]
#[path = "macos_tests.rs"]
mod tests;

pub(super) use menu::MenuState;
pub use menu::{gpui_dock_menu, gpui_menus, localize_menus};

#[derive(Clone, Debug, PartialEq)]
pub enum PlatformEffect {}

impl PlatformEffect {
    pub(super) fn apply(self, _: &mut Shell, _: &mut App) {
        match self {}
    }
}

pub(super) fn install_shift_layer(cx: &mut App) {
    ardia_ui::keybindings::set_shift_layer(crate::global_hotkey::live_shift_layer(), cx);
}

impl ShellBackend for Shell {
    const SHOW_ONBOARDING_INTRO: bool = true;

    fn install_controls(cx: &mut App, mode: ShellMode) {
        if mode == ShellMode::Standalone {
            menu::bind_menu_keys(cx);
        }
    }

    fn install_scripting(cx: &mut App, coordinator: &Arc<AppCoordinator>) {
        crate::scripting::mac::install(cx, coordinator.clone());
    }

    fn window_closed(coordinator: &AppCoordinator, closed: gpui::WindowId) {
        coordinator.unregister_settings_window(closed);
    }

    fn observe_browser(
        &self,
        window: &WindowId,
        kind: WindowKind,
        handle: AnyWindowHandle,
        cx: &mut App,
    ) {
        if kind == WindowKind::LittleArdia {
            let _ = handle.update(cx, |_, native_window, _| {
                if let Some(native) = crate::window_frames::utility_native(native_window) {
                    crate::native_ui::platform::route_little_zoom(
                        native,
                        &self.coordinator,
                        window,
                    );
                }
            });
        }
    }

    fn observe_utility(&self, kind: UtilityWindowKind, handle: AnyWindowHandle, cx: &mut App) {
        if kind == UtilityWindowKind::Settings {
            let _ = handle.update(cx, |_, window, _| {
                if let Some(native) = crate::window_frames::utility_native(window) {
                    self.coordinator
                        .register_settings_window(handle.window_id(), native);
                }
            });
        }
    }

    fn activate_app(cx: &mut App) {
        cx.activate(true);
    }

    fn restore_minimized(window: &mut gpui::Window) {
        if let Some(native) = crate::window_frames::utility_native(window) {
            crate::window_frames::restore_minimized(native);
        }
    }

    fn utility_placement(kind: UtilityWindowKind) -> Option<ardia_ui::UtilityPlacement> {
        if let Some(saved) = crate::window_frames::saved_utility_placement(kind) {
            return Some(saved);
        }
        let design = crate::window_frames::aux_sizes(kind).map_or([800.0, 600.0], |(size, _)| size);
        let scale = ardia_ui::scale::current();
        Some(ardia_ui::UtilityPlacement::centered([
            design[0] * scale,
            design[1] * scale,
        ]))
    }

    fn dismiss_quit_question(attempt: u64) {
        let tag = crate::close_warnings::quit_question_tag(attempt);
        if let Err(problem) = ardia_engine::macos::dialogs::Alert::dismiss(&tag) {
            log::warn!("the question for quit {attempt} couldn't close: {problem}");
        }
    }

    fn ask_without_a_window(
        coordinator: &AppCoordinator,
        question: DownloadsQuestion,
        _: bool,
        answer: impl FnOnce(DownloadsChoice) + 'static,
    ) {
        use ardia_engine::macos::dialogs::Alert;
        let reply = Alert::confirm(
            &question.title,
            &question.detail,
            &question.leave,
            &question.keep,
        )
        .show(None);
        coordinator.spawn(async move {
            answer(match reply.await {
                Ok(choice) => DownloadsChoice::chosen(choice.chose(0)),
                Err(_) => DownloadsChoice::unchosen(false),
            });
        });
    }

    fn shown_windows() -> Vec<ShownWindow> {
        use objc2::rc::Retained;
        use objc2::runtime::{AnyClass, AnyObject, Bool};
        use objc2::{class, msg_send};

        let app: Option<Retained<AnyObject>> =
            unsafe { msg_send![class!(NSApplication), sharedApplication] };
        let Some(app) = app else {
            return Vec::new();
        };
        let list: Option<Retained<AnyObject>> = unsafe { msg_send![&*app, windows] };
        let Some(list) = list else {
            return Vec::new();
        };
        let count: usize = unsafe { msg_send![&*list, count] };
        (0..count)
            .filter_map(|index| {
                let window: Option<Retained<AnyObject>> =
                    unsafe { msg_send![&*list, objectAtIndex: index] };
                let window = window?;
                let class: &AnyClass = window.class();
                let parent: *mut AnyObject = unsafe { msg_send![&*window, parentWindow] };
                let flag = |value: Bool| value.as_bool();
                Some(ShownWindow {
                    visible: flag(unsafe { msg_send![&*window, isVisible] }),
                    miniaturized: flag(unsafe { msg_send![&*window, isMiniaturized] }),
                    on_active_space: flag(unsafe { msg_send![&*window, isOnActiveSpace] }),
                    panel: flag(unsafe { msg_send![&*window, isKindOfClass: class!(NSPanel)] }),
                    ours: class.name().to_bytes().starts_with(b"GPUI"),
                    child: !parent.is_null(),
                    level: unsafe { msg_send![&*window, level] },
                })
            })
            .collect()
    }

    fn shown_on_this_space(window: &mut gpui::Window) -> bool {
        use objc2::msg_send;
        use objc2::runtime::{AnyObject, Bool};
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return false;
        };
        let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
            return false;
        };
        let view = appkit.ns_view.as_ptr().cast::<AnyObject>();
        let ns_window: *mut AnyObject = unsafe { msg_send![view, window] };
        if ns_window.is_null() {
            return false;
        }
        let flag = |value: Bool| value.as_bool();
        flag(unsafe { msg_send![ns_window, isVisible] })
            && !flag(unsafe { msg_send![ns_window, isMiniaturized] })
            && flag(unsafe { msg_send![ns_window, isOnActiveSpace] })
    }
}

impl Shell {
    pub(super) fn note_app_active(_: &AppCoordinator, _: bool) {}

    pub(super) fn ask_about_quitting_with_downloads(
        &mut self,
        count: u32,
        attempt: u64,
        cx: &mut App,
    ) {
        use ardia_engine::macos::dialogs::Alert;
        let question = DownloadsQuestion::new(count, true);
        let parent = cx.active_window().and_then(|handle| {
            handle
                .update(cx, |_, window, _| {
                    crate::host_window::backend::sheet_parent(window)
                })
                .ok()
                .flatten()
        });
        let reply = Alert::confirm(
            &question.title,
            &question.detail,
            &question.leave,
            &question.keep,
        )
        .dismissable_as(&crate::close_warnings::quit_question_tag(attempt))
        .show(parent.as_ref());
        let coordinator = self.coordinator.clone();
        self.coordinator.spawn(async move {
            match reply.await {
                Ok(response) if response.dismissed => {
                    ardia_telemetry::counts::count("quit_questions_dismissed");
                    log::info!("the downloads question closed because its quit ended");
                }
                Ok(response) if response.chose(0) => {
                    coordinator.quit_with_downloads_confirmed(attempt)
                }
                _ => coordinator.quit_with_downloads_declined(attempt),
            }
        });
    }
}
