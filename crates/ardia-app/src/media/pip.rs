use ardia_engine::{EngineTabId, PipState};
use ardia_state::TabId;
use ardia_ui::host_data::HostTopics;

use crate::coordinator::AppCoordinator;

impl AppCoordinator {
    #[cfg(target_os = "macos")]
    pub(crate) fn hold_auto_pip_for_window_exit(&self) {
        if let Some(engine) = self.engine() {
            let now = self.clock_now();
            self.bridge
                .lock()
                .media
                .full_screen_pip_hold
                .hold_for(now, super::AUTO_PIP_FULL_SCREEN_TAIL);
            self.apply_auto_pip_for(&self.store.snapshot(), &engine);
        }
    }

    pub(super) fn note_pip_changed(&self, tab: EngineTabId, state: &PipState) {
        let Some(tab) = self.engine_media_tab(tab) else {
            return;
        };
        let changed = {
            let mut bridge = self.bridge.lock();
            if state.active {
                bridge.media.pip_kinds.insert(tab.clone(), state.kind);
            } else {
                bridge.media.pip_kinds.remove(&tab);
            }
            bridge.media.book.set_pip(&tab, state.active)
        };
        if !changed {
            return;
        }
        if state.active {
            self.refocus_after_hidden_pip_entry(&tab);
        }
        self.signal.emit(HostTopics::PAGE);
        self.wake_lifecycle();
    }

    fn refocus_after_hidden_pip_entry(&self, source: &TabId) {
        let snapshot = self.store.snapshot();
        let Some(window) = snapshot
            .tab(source.as_str())
            .and_then(|tab| snapshot.window(tab.window_id.as_str()))
        else {
            return;
        };
        let hidden = self
            .bridge
            .lock()
            .shown
            .get(&window.id)
            .is_some_and(|shown| !shown.contains(source));
        let target = snapshot
            .shown_peek(window.id.as_str())
            .map(|peek| &peek.tab_id)
            .or_else(|| window.active_tab());
        if hidden && let Some(target) = target {
            self.ask_to_refocus_page(target);
        }
    }
}
