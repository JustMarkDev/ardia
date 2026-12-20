use crate::coordinator::AppCoordinator;

impl AppCoordinator {
    pub(super) fn recover_dropped_events(&self, count: u64, resync: bool) {
        log::warn!("the engine dropped {count} events");
        self.invalidate_autoplay();
        if resync {
            self.resync();
        }
        self.invalidate_resize_acks_after_overflow(resync);
        self.hidden_reconcile();
        self.post(move |coordinator| {
            if resync && !coordinator.is_shutting_down() {
                coordinator.refresh_engine_bookmarks(None);
                coordinator.invalidate_engine_history();
                coordinator.extensions_changed(None);
            }
            crate::control_ops::devtools::reconcile(coordinator);
            coordinator.reconcile_control_status();
            coordinator.relist_engine_downloads();
        });
    }
}
