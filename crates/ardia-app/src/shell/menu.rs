use super::{App, AppCoordinator, MenuSyncKey, Shell, UnboundedReceiver};
use futures::future::{Fuse, FusedFuture};
use futures::{FutureExt as _, StreamExt as _};
use std::time::Duration;

pub(super) struct PendingMenu {
    tab: Option<ardia_state::TabId>,
    timer: Fuse<gpui::Task<()>>,
}

impl Shell {
    pub(super) fn menu_idle(&mut self, key: &MenuSyncKey, cx: &App) -> bool {
        let switching = match &mut self.pending_menu {
            Some(pending) if pending.tab == key.active_tab => {
                if !pending.timer.is_terminated() {
                    return false;
                }
                let Some(left) = ardia_ui::window::hover_hold::dock_slides_left() else {
                    return true;
                };
                ardia_telemetry::counts::count("menu_syncs_held_for_sidebar_slides");
                pending.timer = cx.background_executor().timer(left).fuse();
                return false;
            }
            Some(_) => true,
            None => self
                .menu_sync_key
                .as_ref()
                .is_some_and(|last| last.active_tab != key.active_tab),
        };
        let delay = Duration::from_millis(if switching { 150 } else { 50 });
        self.pending_menu = Some(PendingMenu {
            tab: key.active_tab.clone(),
            timer: cx.background_executor().timer(delay).fuse(),
        });
        false
    }

    pub(super) async fn wait_for_pump(
        &mut self,
        wakes: &mut UnboundedReceiver<()>,
        mut flush: impl FnMut(&mut Self),
    ) -> bool {
        while let Some(pending) = &mut self.pending_menu
            && !pending.timer.is_terminated()
        {
            futures::select_biased! {
                wake = wakes.next().fuse() => return wake.is_some(),
                () = &mut pending.timer => {}
            }
            flush(self);
        }
        wakes.next().await.is_some()
    }
}

pub(super) fn install_hosted(
    bar: &ardia_engine::macos::menu::MenuBar,
    dock: &ardia_engine::macos::menu::Menu,
    shortcuts_changed: bool,
    coordinator: &AppCoordinator,
) -> bool {
    if let Err(problem) = bar.install() {
        log::warn!("the menu bar didn't install: {problem}");
        return false;
    }
    if shortcuts_changed {
        let layer = crate::global_hotkey::live_shift_layer();
        let state = coordinator.store().snapshot();
        let map = state.shortcut_map_on(ardia_state::shortcuts::Platform::Mac, &layer);
        let (forward, reverse) =
            crate::policy::window_cycle_claimed(&map, crate::global_hotkey::window_cycle_key());
        crate::hosted_input::set_window_cycle_claimed(forward, reverse);
        if let Some(engine) = coordinator.engine() {
            engine.set_policy(std::sync::Arc::new(crate::policy::AppPolicy::new(
                coordinator.weak(),
                crate::policy::reserved_chords(bar),
            )));
        }
    }
    if let Err(problem) = ardia_engine::macos::dock_menu::install_dock_menu(dock) {
        log::warn!("the Dock menu didn't install: {problem}");
    }
    true
}
