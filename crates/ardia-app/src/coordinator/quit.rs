use std::sync::atomic::{AtomicU64, Ordering};

use super::{AppCoordinator, QuitAttempt, ShellEffect};

static QUIT_ATTEMPTS: AtomicU64 = AtomicU64::new(0);

pub(crate) mod saving;
mod updates;
#[cfg(windows)]
mod windows;

impl AppCoordinator {
    pub fn hold_for_quit(&self) {
        let first = !self.shutting_down.swap(true, Ordering::AcqRel);
        crate::mouse_gestures::shut_down();
        crate::window_frames::flush_all();
        self.flush_all_deferred_visits();
        if first {
            self.invalidate_autoplay();
            crate::control_events::emit_quitting();
        }
        self.wake_lifecycle();
        crate::webkit::page::capture_history();
    }

    pub fn begin_shutdown(&self) -> bool {
        self.begin_shutdown_within(crate::sync_engine::QUIT_WAIT)
    }

    pub fn begin_shutdown_within(&self, sync_wait: std::time::Duration) -> bool {
        self.hold_for_quit();
        self.finish_shutdown_by(std::time::Instant::now() + sync_wait)
    }

    pub fn finish_shutdown_by(&self, deadline: std::time::Instant) -> bool {
        let sync_settled = self.stop_sync_by(deadline);
        self.stop_extras();
        sync_settled.succeeded
    }

    pub fn stop_sync_by(&self, deadline: std::time::Instant) -> ardia_state::settled::Settled {
        crate::sync_engine::ui_bridge::shutdown_by(self, deadline)
    }

    pub fn stop_extras(&self) {
        crate::config_theme::stop();
        let scripts = self.user_scripts.lock().take();
        if let Some(scripts) = scripts {
            scripts.stop();
        }
        self.retire_plugins_v3();
        self.plugin_ui.disconnect();
        self.stop_control_socket();
    }

    pub fn request_quit(&self) {
        self.disarm_held_update("another quit was asked for");
        if let Some(attempt) = self.claim_quit_attempt(false) {
            self.continue_quit(attempt);
        }
    }

    pub(crate) fn claim_quit_attempt(&self, from_system: bool) -> Option<u64> {
        if from_system
            && self
                .take_quit_attempt(|pending| pending.from_system && !pending.handed_to_engine)
                .is_some()
        {
            ardia_telemetry::counts::count("quit_answers_for_ended_attempts");
            log::info!("a new system quit replaced a question left from an older one");
        }
        let mut attempt = self.quit_attempt.lock();
        let (id, fresh) = match attempt.as_mut() {
            Some(pending) => {
                pending.from_system |= from_system;
                (pending.id, false)
            }
            None => {
                let id = QUIT_ATTEMPTS.fetch_add(1, Ordering::Relaxed) + 1;
                *attempt = Some(QuitAttempt {
                    id,
                    from_system,
                    from_app: !from_system,
                    downloads_confirmed: false,
                    handed_to_engine: false,
                    update_hold_until: None,
                    relaunch: false,
                });
                (id, true)
            }
        };
        drop(attempt);
        if from_system {
            self.system_quit.lock().bind_app(id);
        }
        if fresh {
            self.drop_held_update_if(|held_for, _| held_for != id, "a new quit began");
        }
        fresh.then_some(id)
    }

    pub(crate) fn mark_quit_relaunches(&self) {
        if let Some(attempt) = self.quit_attempt.lock().as_mut()
            && !attempt.handed_to_engine
        {
            attempt.relaunch = true;
        }
    }

    pub(crate) fn quit_relaunches(&self) -> bool {
        self.quit_attempt
            .lock()
            .is_some_and(|attempt| attempt.relaunch && attempt.handed_to_engine)
    }

    fn take_quit_attempt(&self, ends: impl FnOnce(&QuitAttempt) -> bool) -> Option<QuitAttempt> {
        let ended = {
            let mut attempt = self.quit_attempt.lock();
            if attempt.as_ref().is_some_and(ends) {
                attempt.take()
            } else {
                None
            }
        };
        if let Some(ended) = ended {
            self.effect(ShellEffect::DismissQuitQuestion { attempt: ended.id });
            self.drop_update_held_for(ended.id);
        }
        ended
    }

    fn drop_update_held_for(&self, attempt: u64) {
        self.drop_held_update_if(
            |held_for, _| held_for == attempt,
            "the quit ended without quitting",
        );
    }

    fn drop_held_update_if(
        &self,
        drops: impl FnOnce(u64, &crate::windows_updates::Held) -> bool,
        why: &str,
    ) -> bool {
        let dropped = self
            .bridge
            .lock()
            .windows_installer
            .take_if(|(held_for, held)| drops(*held_for, held));
        if dropped.is_none() {
            return false;
        }
        log::info!("[updater] {why}, so the held update won't install");
        crate::updater::held_update_dropped();
        true
    }

    pub(crate) fn disarm_held_update(&self, why: &str) -> bool {
        self.drop_held_update_if(|_, _| true, why)
    }

    pub(crate) fn take_update_for_committed_quit(
        &self,
        channel: ardia_ui::host::UpdateChannel,
    ) -> Option<crate::windows_updates::Held> {
        let committed = self
            .quit_attempt
            .lock()
            .as_ref()
            .filter(|attempt| attempt.handed_to_engine)
            .map(|attempt| attempt.id);
        let (held_for, held) = self.bridge.lock().windows_installer.take()?;
        if committed != Some(held_for) {
            log::info!(
                "[updater] Ardia is stopping without the quit the update asked for, so it won't install"
            );
            return None;
        }
        if held.channel() != channel {
            log::info!("[updater] the held update is from another channel, so it won't install");
            return None;
        }
        Some(held)
    }

    #[cfg(test)]
    pub(crate) fn commit_quit_for_test(&self) -> u64 {
        let attempt = self.claim_quit_attempt(false).unwrap_or_default();
        self.mark_quit_handed(attempt);
        attempt
    }

    pub(crate) fn quit_attempt_is_live(&self, id: u64) -> bool {
        let Some(attempt) = *self.quit_attempt.lock() else {
            return false;
        };
        if attempt.id != id {
            return false;
        }
        if !attempt.from_system {
            return true;
        }
        let engine_attempt = self.system_quit.lock().attempt().cloned();
        engine_attempt.is_some_and(|engine_attempt| self.engine_quit_is_open(&engine_attempt))
    }

    pub(crate) fn retire_quit_attempt(&self, id: u64) {
        let Some(ended) = self.take_quit_attempt(|attempt| attempt.id == id) else {
            return;
        };
        if ended.from_system {
            let mut system_quit = self.system_quit.lock();
            if system_quit.app_decided(id, false).is_some() {
                system_quit.answer_refused();
            }
        }
    }

    pub(crate) fn continue_quit(&self, attempt: u64) {
        let downloading = self.downloads_in_progress();
        let windowless = self.bridge.lock().windows.is_empty();
        let engine_wont_ask = windowless || self.webkit_downloads_in_progress() > 0;
        if downloading > 0 && engine_wont_ask && !self.config.background && !self.is_shutting_down()
        {
            self.effect(ShellEffect::ConfirmQuitWithDownloads {
                count: downloading,
                attempt,
            });
            return;
        }
        self.finish_quit();
    }

    fn finish_quit_now(&self) {
        let Some(attempt) = *self.quit_attempt.lock() else {
            return;
        };
        if !attempt.from_system {
            self.mark_quit_handed(attempt.id);
            let ended = self.system_quit.lock().committed_by_app();
            if ended.app != Some(attempt.id) {
                self.engine_quit_ended(ended.app);
            }
            return self.quit_now();
        }
        if self.system_quit.lock().is_saving_for(attempt.id) {
            return;
        }
        let decided = self.system_quit.lock().app_decided(attempt.id, true);
        if decided.is_none_or(|engine_attempt| !self.engine_quit_is_open(&engine_attempt)) {
            let ended = self.system_quit.lock().answer_refused();
            self.take_quit_attempt(|open| open.id == attempt.id);
            self.apply_quit_end(ended);
            ardia_telemetry::counts::count("quit_answers_for_ended_attempts");
            log::info!("the system quit was answered after the engine had already ended it");
            return;
        }
        self.mark_quit_handed(attempt.id);
        self.hold_for_quit();
        saving::then_answer(self, attempt.id);
    }

    fn answer_saved_quit(&self, id: u64) {
        let Some(engine_attempt) = self.system_quit.lock().saved(id) else {
            ardia_telemetry::counts::count("quit_answers_for_ended_attempts");
            log::info!("the session was saved for a quit that had already ended");
            return;
        };
        if !self.engine_quit_is_open(&engine_attempt)
            || !self.answer_engine_quit(true, &engine_attempt)
        {
            let ended = self.system_quit.lock().answer_refused();
            self.take_quit_attempt(|_| true);
            self.apply_quit_end(ended);
        }
    }

    fn mark_quit_handed(&self, id: u64) {
        if let Some(attempt) = self.quit_attempt.lock().as_mut()
            && attempt.id == id
        {
            attempt.handed_to_engine = true;
        }
    }

    fn answer_engine_quit(
        &self,
        quit: bool,
        engine_attempt: &crate::system_quit::EngineAttempt,
    ) -> bool {
        let Some(engine) = self.engine() else {
            return true;
        };
        match engine.answer_terminate_attempt(quit, engine_attempt.arg().as_deref()) {
            Ok(()) => true,
            Err(problem) => {
                ardia_telemetry::counts::count("system_quit_answers_failed");
                log::error!("the system quit couldn't be answered: {problem}");
                false
            }
        }
    }

    pub(crate) fn holds_system_quit(&self) -> bool {
        self.system_quit.lock().is_held()
    }

    pub(crate) fn end_quit_attempt(&self, id: u64) {
        let Some(ended) = self.take_quit_attempt(|attempt| attempt.id == id) else {
            ardia_telemetry::counts::count("quit_answers_for_ended_attempts");
            log::info!("an answer for a quit that already ended changed nothing");
            return;
        };
        if !ended.from_system {
            return;
        }
        let decided = self.system_quit.lock().app_decided(id, false);
        let Some(engine_attempt) = decided else {
            return;
        };
        if !self.engine_quit_is_open(&engine_attempt) {
            self.system_quit.lock().answer_refused();
            ardia_telemetry::counts::count("quit_answers_for_ended_attempts");
            log::info!("a decline arrived after the engine had already ended that quit");
            return;
        }
        if !self.answer_engine_quit(false, &engine_attempt) {
            let refused = self.system_quit.lock().answer_refused();
            self.apply_quit_end(refused);
        }
    }

    fn engine_quit_ended(&self, app: Option<u64>) {
        let Some(app) = app else {
            return;
        };
        let kept_for_user = {
            let mut attempt = self.quit_attempt.lock();
            let Some(open) = attempt.as_mut().filter(|open| open.id == app) else {
                return;
            };
            if !open.from_app {
                attempt.take();
                false
            } else {
                open.from_system = false;
                true
            }
        };
        if kept_for_user {
            ardia_telemetry::counts::count("quit_questions_kept_for_the_user");
            log::info!("the system quit ended, and the user's own quit question stays");
        } else {
            self.effect(ShellEffect::DismissQuitQuestion { attempt: app });
        }
    }

    fn apply_quit_end(&self, ended: crate::system_quit::Ended) {
        self.engine_quit_ended(ended.app);
        if ended.leave_shutdown {
            self.leave_shutdown();
        }
    }

    fn leave_shutdown(&self) {
        self.take_quit_attempt(|attempt| attempt.handed_to_engine);
        self.download_quit_holds.lock().clear();
        self.shutting_down.store(false, Ordering::Release);
        crate::gpu_access::resume(self);
        self.hidden_wake();
        self.wake_lifecycle();
        self.resume_new_tab_wait_expiry();
        self.control_quit_cancelled();
    }

    pub(crate) fn quit_cancelled_by_engine(&self) {
        let seen = self
            .engine()
            .map_or(u64::MAX, |engine| engine.events().quit_cancellations());
        let applied = self.quit_cancels_applied.load(Ordering::Acquire);
        self.quit_cancels_applied
            .store(applied.saturating_add(1).min(seen), Ordering::Release);
        let ended = self.system_quit.lock().cancelled();
        self.engine_quit_ended(ended.app);
        if !self.engine_shutting_down_again() {
            self.leave_shutdown();
        }
        if let Some(open) = self
            .engine_quit_open()
            .filter(|_| !self.quit_cancel_in_flight())
        {
            let request = ardia_engine::EngineEvent::MenuCommand {
                command: "terminateRequested".into(),
                arg: open.arg(),
            };
            if !self.event_in_flight(&request) {
                self.terminate_requested(open.arg().as_deref());
            }
        }
    }

    pub(crate) fn engine_still_shutting_down(&self) -> bool {
        self.engine()
            .is_none_or(|engine| engine.events().engine_shutting_down())
    }

    fn engine_shutting_down_again(&self) -> bool {
        self.engine()
            .is_some_and(|engine| engine.events().engine_shutting_down())
    }

    pub(crate) fn engine_will_shut_down(&self) {
        self.system_quit.lock().will_shut_down();
        self.take_quit_attempt(|open| !open.handed_to_engine);
        self.shutting_down.store(true, Ordering::Release);
        self.invalidate_autoplay();
        crate::webkit::page::flush_history();
    }

    pub(crate) fn engine_quit_unanswered(&self, attempt: Option<&str>) {
        let Some(attempt) = crate::system_quit::EngineAttempt::from_arg(attempt) else {
            return;
        };
        let ended = self.system_quit.lock().unanswered(&attempt);
        self.apply_quit_end(ended);
    }

    pub(crate) fn resync_system_quit(&self) {
        let Some(engine) = self.engine() else {
            return;
        };
        let events = engine.events();
        let (seen, queued) = self.feed.quit_cancellations_in_flight().unwrap_or((0, 0));
        let batched = self
            .events_ahead
            .lock()
            .iter()
            .filter(|event| matches!(event, ardia_engine::EngineEvent::QuitCancelled))
            .count() as u64;
        let accounted = seen.saturating_sub(queued + batched);
        if accounted > self.quit_cancels_applied.swap(accounted, Ordering::AcqRel) {
            log::info!("a quit cancellation was lost to an event overflow");
            let ended = self.system_quit.lock().cancelled();
            self.engine_quit_ended(ended.app);
            if !events.engine_shutting_down() {
                self.leave_shutdown();
            }
        }
        if events.engine_shutting_down() {
            self.engine_will_shut_down();
        }
        let open = self.engine_quit_open();
        let ended = self.system_quit.lock().engine_holds(open.as_ref());
        if ended != crate::system_quit::Ended::default() {
            ardia_telemetry::counts::count("quit_answers_for_ended_attempts");
            log::info!("a system quit ended while its events were lost to an overflow");
        }
        self.apply_quit_end(ended);
    }

    fn engine_quit_open(&self) -> Option<crate::system_quit::EngineAttempt> {
        let (arg, _) = self.engine()?.events().open_quit()?;
        crate::system_quit::EngineAttempt::from_arg(arg.as_deref())
    }

    fn engine_quit_is_open(&self, attempt: &crate::system_quit::EngineAttempt) -> bool {
        self.engine().is_none() || self.engine_quit_open().as_ref() == Some(attempt)
    }

    pub(crate) fn terminate_requested(&self, attempt: Option<&str>) {
        let Some(attempt) = crate::system_quit::EngineAttempt::from_arg(attempt) else {
            return;
        };
        if !self.engine_quit_is_open(&attempt) {
            ardia_telemetry::counts::count("quit_answers_for_ended_attempts");
            log::info!("a system quit request arrived after that quit had already ended");
            return;
        }
        let step = self.system_quit.lock().requested(attempt.clone());
        match step {
            crate::system_quit::OnRequest::Replay => {}
            crate::system_quit::OnRequest::AnswerYes => {
                if !self.answer_engine_quit(true, &attempt) {
                    let engine_shutting_down = self
                        .engine()
                        .is_some_and(|engine| engine.events().engine_shutting_down());
                    let ended = self
                        .system_quit
                        .lock()
                        .automatic_yes_refused(engine_shutting_down);
                    self.apply_quit_end(ended);
                }
            }
            crate::system_quit::OnRequest::Ask { superseded } => {
                if superseded.is_some() {
                    ardia_telemetry::counts::count("quit_answers_for_ended_attempts");
                    log::info!(
                        "a newer system quit replaced the one the app was still asking about"
                    );
                }
                self.engine_quit_ended(superseded);
                self.ask_before_quitting(true);
            }
        }
    }

    pub(crate) fn quit_downloads_confirmed(&self) -> bool {
        self.quit_attempt
            .lock()
            .as_ref()
            .is_some_and(|attempt| attempt.downloads_confirmed)
    }

    pub fn quit_with_downloads_confirmed(&self, attempt: u64) {
        let current = match self.quit_attempt.lock().as_mut() {
            Some(pending) if pending.id == attempt => {
                pending.downloads_confirmed = true;
                true
            }
            _ => false,
        };
        if !current {
            ardia_telemetry::counts::count("quit_answers_for_ended_attempts");
            log::info!("quitting was confirmed for a quit that already ended");
            return;
        }
        self.finish_quit();
    }

    pub fn quit_with_downloads_declined(&self, attempt: u64) {
        log::info!("quitting stopped so the downloads can finish");
        self.end_quit_attempt(attempt);
    }

    pub fn webkit_downloads_in_progress(&self) -> u32 {
        let state = self.store.snapshot();
        let active = state
            .downloads
            .items()
            .iter()
            .filter(|download| {
                download.is_active() && crate::webkit::downloads::handles(download.id.as_str())
            })
            .count();
        u32::try_from(active).unwrap_or(u32::MAX)
    }

    pub fn quit_now(&self) {
        self.hold_for_quit();
        self.store.flush_soon();
        self.effect(ShellEffect::Quit);
    }

    pub fn downloads_in_progress(&self) -> u32 {
        let state = self.store.snapshot();
        let active = state
            .downloads
            .items()
            .iter()
            .filter(|download| download.is_active())
            .count();
        u32::try_from(active).unwrap_or(u32::MAX)
    }

    pub fn flush(&self) -> bool {
        self.store.is_shut_down() || saving::finish(&self.store)
    }
}

#[cfg(any(windows, test))]
impl AppCoordinator {
    pub(crate) fn drop_held_update_off_channel(&self, channel: ardia_ui::host::UpdateChannel) {
        self.drop_held_update_if(
            |_, held| held.channel() != channel,
            "the update channel changed",
        );
    }

    pub(crate) fn show_update_notice(&self, message: String) -> bool {
        let state = self.store().snapshot();
        let Some(window) = crate::approval_notices::notice_window(&state) else {
            return false;
        };
        let now = ardia_state::store::now_ms();
        self.dispatch_quietly(ardia_state::Action::PushToast {
            window,
            toast: ardia_state::windows::Toast {
                id: ardia_ui::popovers::toast::next_toast_id(),
                kind: ardia_state::windows::ToastKind::Error,
                message,
                action: None,
                icon: None,
                created_at: now,
                expires_at: Some(now + ardia_ui::popovers::toast::TOAST_MS),
            },
        });
        true
    }
}
