#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::Arc;

use ardia_engine::{EngineTabId, NativeView, NativeWindow};
use ardia_state::WindowId;
use ardia_ui::{UiHost, UtilityWindowKind};
use parking_lot::Mutex;

use crate::coordinator::{AppCoordinator, ShellEffect};
use crate::shell::PlatformEffect;

type SyncFolderReply = crate::counted::Counted<std::sync::mpsc::SyncSender<Option<String>>>;

#[derive(Default)]
pub(crate) struct State {
    sync_pickers: Mutex<HashMap<uuid::Uuid, SyncFolderReply>>,
}

pub(crate) fn press_uptime_seconds() -> Option<f64> {
    None
}

impl AppCoordinator {
    pub(crate) const USES_PAGE_SCRIPT_TINT: bool = false;
    pub(crate) const SUPPORTS_APP_SHIMS: bool = false;
    pub(crate) const SUPPORTS_PIP_GLASS: bool = false;
    pub(crate) const CAN_WAKE_HIDDEN_PAGE: bool = false;
    pub(crate) const PRELOAD_MENU_EXTENSIONS: bool = false;
    pub(crate) const SUPPORTS_WEBKIT: bool = false;

    pub(crate) fn prepare_little_window(&self, _: &WindowId, native: &NativeWindow) {
        crate::acted_full_screen::join_full_screen_spaces(native.handle());
    }

    pub(crate) fn cancel_scroll_for_engine_tab(&self, _: EngineTabId) {}

    pub(crate) fn docked_devtools_focused(&self, _: ardia_engine::EngineWindowId) -> bool {
        false
    }

    pub(crate) fn choose_sync_folder(
        &self,
        prompt: &'static str,
    ) -> Option<(uuid::Uuid, std::sync::mpsc::Receiver<Option<String>>)> {
        if self.config.background || self.is_shutting_down() {
            return None;
        }
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        let id = uuid::Uuid::new_v4();
        let mut pickers = self.platform.sync_pickers.lock();
        if !pickers.is_empty() {
            return None;
        }
        pickers.insert(id, crate::counted::Counted::new(sender));
        drop(pickers);
        self.effect(ShellEffect::Platform(PlatformEffect::ChooseSyncFolder {
            id,
            prompt,
        }));
        Some((id, receiver))
    }

    pub(crate) fn pending_sync_picker(&self, id: uuid::Uuid) -> bool {
        self.platform.sync_pickers.lock().contains_key(&id)
    }

    pub(crate) fn answer_sync_picker(&self, id: uuid::Uuid, folder: Option<String>) {
        let waiter = self.platform.sync_pickers.lock().remove(&id);
        if let Some(waiter) = waiter {
            let _ = waiter.run(|sender| sender.try_send(folder));
        }
    }

    pub fn settings_is_key(&self) -> bool {
        *self.key_utility.lock() == Some(UtilityWindowKind::Settings)
    }

    pub fn platform_window(&self) -> Option<WindowId> {
        self.platform_focus_window()
    }

    pub(crate) fn load_app_icon(&self) {
        let me = self.weak();
        crate::app_icon_choice::load(self.config.data_dir.clone(), move |changed| {
            if changed && let Some(coordinator) = me.upgrade() {
                coordinator.effect(ShellEffect::Platform(PlatformEffect::ApplyAppIcon));
                coordinator
                    .signal
                    .emit(ardia_ui::host_data::HostTopics::SYNC);
            }
        });
    }

    pub(crate) fn apply_app_icon(&self) {
        self.effect(ShellEffect::Platform(PlatformEffect::ApplyAppIcon));
    }

    pub(crate) fn open_meadow_view(
        &self,
        _: bool,
        _: bool,
    ) -> Option<ardia_engine::NativeViewHandle> {
        None
    }
}

pub(crate) fn forget_replaced_host(
    _: *mut std::ffi::c_void,
    _: Option<(NativeWindow, NativeView)>,
) {
}

pub(crate) fn report_record(
    _: &Arc<crate::report::ReportHub>,
    _: Arc<dyn UiHost>,
    _: &mut gpui::Window,
    _: &mut gpui::App,
) {
}

pub(crate) fn report_player(_: Option<&str>) -> Option<ardia_engine::NativeViewHandle> {
    None
}

pub(crate) fn pip_window_is_key() -> bool {
    false
}

pub(crate) fn set_meadow_alpha(_: f64) {}

pub(crate) fn close_meadow() {}

pub(crate) fn cover_screen(_: &gpui::Window) {}

pub(crate) fn app_active() -> bool {
    true
}

pub(crate) use crate::system_setup::background::{
    apply as apply_onboarding_system, probed as onboarding_system,
};

pub(crate) fn safari_access() -> bool {
    false
}

pub(crate) fn can_exit_page_full_screen(_: &AppCoordinator, _: &gpui::Window) -> bool {
    true
}

pub(crate) fn will_exit_page_full_screen(_: &AppCoordinator) {}

pub(crate) fn settings_pane_shown(_: Option<&'static str>) {}
