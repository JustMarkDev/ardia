use super::AppCoordinator;

impl AppCoordinator {
    pub(crate) fn hold_update_for_quit(
        &self,
        held: crate::windows_updates::Held,
        active_channel: ardia_ui::host::UpdateChannel,
    ) -> bool {
        if held.channel() != active_channel {
            log::info!(
                "[updater] the channel changed while build {} was checked, so it won't install",
                held.ready().offer.build
            );
            crate::updater::held_update_dropped();
            return false;
        }
        let Some(attempt) = self.claim_quit_attempt(false) else {
            log::info!(
                "[updater] another quit is already under way, so build {} stays ready for Update",
                held.ready().offer.build
            );
            crate::updater::held_update_dropped();
            return false;
        };
        self.bridge.lock().windows_installer = Some((attempt, held));
        self.continue_quit(attempt);
        true
    }
}
