use crate::coordinator::{
    AppCoordinator, DownloadQuitHold, QUIT_HOLDS_FOR_UPDATES_TIMED_OUT,
    QUITS_HELD_FOR_REJECTED_UPDATE,
};

const UPDATE_HOLD_CHECK: std::time::Duration = std::time::Duration::from_millis(100);

impl AppCoordinator {
    pub(super) fn finish_quit(&self) {
        if !crate::updater::rejected_update_outstanding() {
            return self.finish_quit_now();
        }
        let held = match self.quit_attempt.lock().as_mut() {
            None => None,
            Some(attempt) if attempt.update_hold_until.is_some() => return,
            Some(attempt) => {
                attempt.update_hold_until =
                    Some(std::time::Instant::now() + crate::updater::REJECTED_UPDATE_HOLD);
                Some(attempt.id)
            }
        };
        let Some(attempt) = held else {
            return self.finish_quit_now();
        };
        crate::updater::hurry_drop_for_quit();
        ardia_telemetry::counts::count(QUITS_HELD_FOR_REJECTED_UPDATE);
        log::info!("[updater] quitting waits for the rejected update to be cancelled");
        self.check_update_hold_later(attempt);
    }

    fn check_update_hold_later(&self, attempt: u64) {
        let scheduled = self.later_under(
            "ardia-quit-update-hold",
            crate::counted::token(),
            UPDATE_HOLD_CHECK,
            move |coordinator| coordinator.check_update_hold(attempt, std::time::Instant::now()),
        );
        if !scheduled {
            log::warn!(
                "[updater] the quit couldn't wait for the rejected update, so it goes ahead"
            );
            self.release_update_hold(attempt);
        }
    }

    pub(crate) fn check_update_hold(&self, attempt: u64, now: std::time::Instant) {
        let until = self
            .quit_attempt
            .lock()
            .as_ref()
            .filter(|held| held.id == attempt)
            .and_then(|held| held.update_hold_until);
        let Some(until) = until else {
            return;
        };
        if crate::updater::rejected_update_outstanding() {
            if now < until {
                return self.check_update_hold_later(attempt);
            }
            ardia_telemetry::counts::count(QUIT_HOLDS_FOR_UPDATES_TIMED_OUT);
            log::warn!(
                "[updater] Sparkle didn't drop the rejected update before the quit deadline; quitting, and it may install"
            );
        }
        self.release_update_hold(attempt);
    }

    fn release_update_hold(&self, attempt: u64) {
        let released = match self.quit_attempt.lock().as_mut() {
            Some(held) if held.id == attempt && held.update_hold_until.is_some() => {
                held.update_hold_until = None;
                true
            }
            _ => false,
        };
        if released {
            self.finish_quit_now();
        }
    }

    pub(crate) fn hold_download_quit_for_update(
        &self,
        request: u64,
        chosen: bool,
        asked: Option<ardia_engine::EngineEvent>,
    ) -> bool {
        {
            let mut holds = self.download_quit_holds.lock();
            if holds.contains_key(&request) {
                return true;
            }
            holds.insert(
                request,
                DownloadQuitHold {
                    chosen,
                    asked,
                    until: std::time::Instant::now() + crate::updater::REJECTED_UPDATE_HOLD,
                },
            );
        }
        crate::updater::hurry_drop_for_quit();
        ardia_telemetry::counts::count(QUITS_HELD_FOR_REJECTED_UPDATE);
        log::info!(
            "[updater] quitting with downloads waits for the rejected update to be cancelled"
        );
        self.check_download_quit_hold_later(request);
        true
    }

    pub(crate) fn cancel_download_quit_hold(&self, request: u64) {
        self.download_quit_holds.lock().remove(&request);
    }

    pub(crate) fn has_download_quit_hold(&self, request: u64) -> bool {
        self.download_quit_holds.lock().contains_key(&request)
    }

    fn check_download_quit_hold_later(&self, request: u64) {
        let scheduled = self.later_under(
            "ardia-quit-download-update-hold",
            crate::counted::token(),
            UPDATE_HOLD_CHECK,
            move |coordinator| {
                coordinator.check_download_quit_hold(request, std::time::Instant::now())
            },
        );
        if !scheduled {
            log::warn!(
                "[updater] the quit couldn't wait for the rejected update, so it goes ahead"
            );
            self.release_download_quit_hold(request);
        }
    }

    pub(crate) fn check_download_quit_hold(&self, request: u64, now: std::time::Instant) {
        let until = self
            .download_quit_holds
            .lock()
            .get(&request)
            .map(|hold| hold.until);
        let Some(until) = until else {
            return;
        };
        let key = ardia_engine::PromptKey::CloseWithDownloads(request);
        if self
            .engine()
            .is_some_and(|engine| !engine.events().has_open_prompt(&key))
        {
            self.download_quit_holds.lock().remove(&request);
            return;
        }
        if crate::updater::rejected_update_outstanding() {
            if now < until {
                return self.check_download_quit_hold_later(request);
            }
            ardia_telemetry::counts::count(QUIT_HOLDS_FOR_UPDATES_TIMED_OUT);
            log::warn!(
                "[updater] Sparkle didn't drop the rejected update before the quit deadline; quitting, and it may install"
            );
        }
        self.release_download_quit_hold(request);
    }

    fn release_download_quit_hold(&self, request: u64) {
        let Some(hold) = self.download_quit_holds.lock().remove(&request) else {
            return;
        };
        let key = ardia_engine::PromptKey::CloseWithDownloads(request);
        if self
            .engine()
            .is_some_and(|engine| !engine.events().has_open_prompt(&key))
        {
            return;
        }
        self.resolve_downloads_question_now(request, true, hold.chosen, hold.asked);
    }
}
