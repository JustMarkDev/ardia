use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use super::super::crash_guard::{self, UnsavedLaunch};
use super::super::host::PluginCtx;
use super::super::hot_reload::Tracked;
use super::super::manifest::ManifestV3;
use super::super::safe_mode::{SafeModeReason, SafeModeWish};
use super::super::ui::UiOp;
use super::Manager;

#[derive(Default)]
pub(super) struct LaunchGate {
    file: Mutex<()>,
    waiting: AtomicBool,
}

impl LaunchGate {
    pub(super) fn waiting(&self) -> bool {
        self.waiting.load(Ordering::Acquire)
    }
}

pub struct Inspected {
    pub id: String,
    pub manifest: Option<ManifestV3>,
    pub problems: Vec<String>,
    pub ctx: Option<Arc<PluginCtx>>,
}

fn counted(reason: SafeModeReason) -> &'static str {
    match reason {
        SafeModeReason::Flag => "plugins_v3_safe_mode_flag",
        SafeModeReason::ShiftAtLaunch => "plugins_v3_safe_mode_shift",
        SafeModeReason::CrashGuard => "plugins_v3_safe_mode_crash_guard",
        SafeModeReason::Chord => "plugins_v3_safe_mode_chord",
        SafeModeReason::Inspector => "plugins_v3_safe_mode_inspector",
    }
}

impl Manager {
    pub fn safe_mode(&self) -> Option<SafeModeReason> {
        *self.safe_mode.lock()
    }

    pub fn hold_until_launch_is_saved(&self) {
        self.launch.waiting.store(true, Ordering::Release);
    }

    pub fn release_launch(&self) {
        self.launch.waiting.store(false, Ordering::Release);
    }

    pub fn save_launch(&self, launch: &UnsavedLaunch) -> bool {
        let _serial = self.launch.file.lock();
        if self.closing() {
            return false;
        }
        launch.save();
        self.release_launch();
        true
    }

    pub fn mark_launch_healthy(&self, launch: &UnsavedLaunch) {
        let _serial = self.launch.file.lock();
        launch.mark_healthy();
    }

    pub(super) fn clear_launches_by(&self, deadline: Instant) {
        let Some(_serial) = self.launch.file.try_lock_until(deadline) else {
            log::warn!(target: "ardia_app::plugins::v3", "the crash guard was still saving when Ardia closed");
            return;
        };
        crash_guard::mark_healthy(
            &crash_guard::path(&self.config.data_dir),
            ardia_shell::diagnostics::now_ms(),
        );
    }

    #[cfg(test)]
    pub fn hold_launch_file(&self) -> parking_lot::MutexGuard<'_, ()> {
        self.launch.file.lock()
    }

    pub(super) fn refuses_in_safe_mode(&self) -> bool {
        self.safe_mode.lock().is_some()
    }

    pub fn enter_safe_mode(self: &Arc<Self>, reason: SafeModeReason) -> bool {
        let _serial = self.lifecycle.lock();
        self.enter_locked(reason)
    }

    pub fn exit_safe_mode(self: &Arc<Self>) -> Result<usize, String> {
        let _serial = self.lifecycle.lock();
        self.exit_locked()
    }

    pub fn request_safe_mode(self: &Arc<Self>, wish: Option<SafeModeReason>) {
        *self.safe_mode_wish.lock() = Some(wish.map_or(SafeModeWish::Exit, SafeModeWish::Enter));
        let manager = Arc::clone(self);
        let spawned = crate::counted::thread_under(
            "ardia-plugins-v3-safe-mode",
            crate::counted::token(),
            move || manager.settle_safe_mode(),
        );
        if spawned.is_err() {
            log::warn!(target: "ardia_app::plugins::v3", "couldn't change Safe Mode");
        }
    }

    pub fn settle_safe_mode(self: &Arc<Self>) {
        let _serial = self.lifecycle.lock();
        let (wish, published) = {
            let mut slot = self.safe_mode_wish.lock();
            let Some(wish) = slot.take() else {
                return;
            };
            let published = match wish {
                SafeModeWish::Enter(reason) => self.publish_safe_mode(reason),
                SafeModeWish::Exit => false,
            };
            (wish, published)
        };
        match wish {
            SafeModeWish::Enter(reason) => {
                if published {
                    self.pause_for_safe_mode(reason);
                }
            }
            SafeModeWish::Exit => {
                if let Err(problem) = self.exit_locked() {
                    log::warn!(target: "ardia_app::plugins::v3", "plugins didn't all resume: {problem}");
                }
            }
        }
    }

    pub fn commands_paused(&self) -> bool {
        let wish = self.safe_mode_wish.lock();
        matches!(*wish, Some(SafeModeWish::Enter(_))) || self.safe_mode.lock().is_some()
    }

    #[cfg(test)]
    pub(crate) fn hold_safe_mode(&self) -> parking_lot::MutexGuard<'_, Option<SafeModeReason>> {
        self.safe_mode.lock()
    }

    #[cfg(test)]
    pub(crate) fn wish_safe_mode(&self, wish: SafeModeWish) {
        *self.safe_mode_wish.lock() = Some(wish);
    }

    #[cfg(test)]
    pub(crate) fn peek_safe_mode_wish(&self) -> Option<Option<SafeModeWish>> {
        self.safe_mode_wish.try_lock().map(|wish| *wish)
    }

    fn publish_safe_mode(&self, reason: SafeModeReason) -> bool {
        let mut on = self.safe_mode.lock();
        if on.is_some() {
            return false;
        }
        *on = Some(reason);
        true
    }

    fn enter_locked(self: &Arc<Self>, reason: SafeModeReason) -> bool {
        if !self.publish_safe_mode(reason) {
            return false;
        }
        self.pause_for_safe_mode(reason);
        true
    }

    fn pause_for_safe_mode(self: &Arc<Self>, reason: SafeModeReason) {
        self.ui.send(UiOp::SafeMode { on: true });
        let paused = self
            .ids()
            .iter()
            .filter(|id| self.stop_locked(id, false))
            .count();
        for entry in self.plugins.lock().values_mut() {
            entry.failure = None;
        }
        self.pillar_shared.set_safe(true);
        self.refresh_hot();
        ardia_telemetry::counts::count(counted(reason));
        ardia_telemetry::counts::add("plugins_v3_safe_mode_paused", paused as u64);
        log::warn!(target: "ardia_app::plugins::v3", "Safe Mode is on ({}): paused {paused} plugin(s)", reason.as_str());
        self.env.toast("Plugins are paused", reason.banner());
        self.env.changed();
    }

    fn exit_locked(self: &Arc<Self>) -> Result<usize, String> {
        if self.safe_mode.lock().take().is_none() {
            return Ok(0);
        }
        self.ui.send(UiOp::SafeMode { on: false });
        self.pillar_shared.set_safe(false);
        let mut started = 0;
        let mut problems = Vec::new();
        for id in self.ids() {
            if !self
                .effective(&id)
                .is_some_and(|effective| effective.enabled)
            {
                continue;
            }
            match self.start_or_retire(&id) {
                Ok(()) => started += 1,
                Err(problem) => problems.push(format!("{id}: {problem}")),
            }
        }
        self.refresh_hot();
        ardia_telemetry::counts::count("plugins_v3_safe_mode_exited");
        self.env.changed();
        if problems.is_empty() {
            Ok(started)
        } else {
            Err(problems.join("; "))
        }
    }

    pub fn reload_timed(self: &Arc<Self>, id: &str) -> Result<Duration, String> {
        let started = Instant::now();
        let outcome = self.reload(id);
        let took = started.elapsed();
        self.note_reload(id, took);
        outcome.map(|()| took)
    }

    pub fn note_reload(&self, id: &str, took: Duration) {
        self.reload_times
            .lock()
            .insert(id.to_owned(), took.as_secs_f64() * 1000.0);
    }

    pub fn start_hot_reload(self: &Arc<Self>) {
        if self.closing() {
            return;
        }
        let hot = super::super::hot_reload::HotReloader::start(self);
        if let Some(previous) = self.hot.lock().replace(hot) {
            previous.stop();
        }
        self.refresh_hot();
    }

    pub(super) fn refresh_hot(&self) {
        let Some(hot) = self.hot.lock().clone() else {
            return;
        };
        hot.track(self.hot_targets());
    }

    pub fn hot_targets(&self) -> Vec<Tracked> {
        if self.closing() || self.refuses_in_safe_mode() {
            return Vec::new();
        }
        let book = self.book.lock();
        self.plugins
            .lock()
            .iter()
            .filter_map(|(id, entry)| match &entry.running {
                Some(running) => Some(Tracked {
                    id: id.clone(),
                    dir: running.dir.clone(),
                    manifest: Some(running.ctx.manifest.clone()),
                }),
                None => {
                    let grants = book.get(id)?;
                    let enabled = match &entry.found.manifest {
                        Ok(manifest) => super::super::grants::effective(manifest, grants).enabled,
                        Err(_) => grants.is_enabled(),
                    };
                    enabled.then(|| Tracked {
                        id: id.clone(),
                        dir: entry.found.dir.clone(),
                        manifest: entry.found.manifest.as_ref().ok().cloned(),
                    })
                }
            })
            .collect()
    }

    #[cfg(test)]
    pub fn install_hot(&self, hot: Arc<super::super::hot_reload::HotReloader>) {
        if let Some(previous) = self.hot.lock().replace(hot) {
            previous.stop();
        }
    }

    pub(super) fn stop_hot_reload(&self) {
        if let Some(hot) = self.hot.lock().take() {
            hot.stop();
        }
    }

    pub fn last_reload_ms(&self, id: &str) -> Option<f64> {
        self.reload_times.lock().get(id).copied()
    }

    pub fn plugins_would_run(&self) -> bool {
        let found = super::super::discovery::discover(&self.roots());
        let book = self.book.lock();
        found.iter().any(|found| {
            found.manifest.as_ref().is_ok_and(|manifest| {
                book.get(&found.id)
                    .is_some_and(|grants| super::super::grants::effective(manifest, grants).enabled)
            })
        })
    }

    pub fn inspected(&self) -> Vec<Inspected> {
        self.plugins
            .lock()
            .iter()
            .map(|(id, entry)| Inspected {
                id: id.clone(),
                manifest: entry.found.manifest.as_ref().ok().cloned(),
                problems: entry.problems(),
                ctx: entry
                    .running
                    .as_ref()
                    .map(|running| Arc::clone(&running.ctx)),
            })
            .collect()
    }
}
