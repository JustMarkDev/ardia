use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use ardia_state::sync_api::SyncState;
use ardia_state::sync_engine::Clock;
use parking_lot::{Condvar, Mutex};

use super::commits::{Live, Step};
use super::scope_sync::note_session_writes;
use super::{
    COMPUTER, CYCLE_MS, Inner, QUIT_WAIT, RELAY_KEY_SUPERSEDED, Schedule, SyncEngine, Unlock,
};

impl SyncEngine {
    pub fn start_loop(self: &Arc<Self>) {
        let me = Arc::downgrade(self);
        let schedule = Arc::clone(&self.schedule);
        let wake = Arc::clone(&self.wake);
        let spawned = std::thread::Builder::new()
            .name("ardia-sync".into())
            .spawn(move || run_loop(me, schedule, wake));
        if let Err(problem) = spawned {
            log::warn!("[sync] the sync thread couldn't start: {problem}");
        }
    }

    pub fn prepare(&self) {
        {
            let inner = self.inner.lock();
            inner
                .writer
                .consent_from(ardia_telemetry::counts::consent_in_scope());
            let doc = inner.doc.lock();
            if doc.enabled {
                inner
                    .writer
                    .outside()
                    .using(doc.device_id.as_deref(), doc.folder.as_deref());
            }
        }
        let (enabled, device) = {
            let inner = self.inner.lock();
            let doc = inner.doc.lock();
            (doc.enabled, doc.device_id.clone())
        };
        let problem = self.inner.lock().writer.problem();
        if let Some(problem) = problem {
            self.set_status(SyncState::Stalled, Some(problem), None);
            return;
        }
        if enabled && let Some(device) = device {
            let unlocked = self.unlock(&device);
            self.inner.lock().writer.run_launch_effects();
            match unlocked {
                Unlock::Opened => {
                    self.load_saved_state();
                    self.publish(None);
                    self.schedule(Duration::from_millis(500));
                }
                Unlock::Locked => self.set_status(
                    SyncState::Locked,
                    Some(format!(
                        "Enter your recovery phrase to keep syncing on this {COMPUTER}."
                    )),
                    None,
                ),
                Unlock::Superseded => {
                    ardia_telemetry::counts::count("sync_relay_keys_superseded");
                    self.set_status(
                        SyncState::Locked,
                        Some(RELAY_KEY_SUPERSEDED.to_owned()),
                        None,
                    )
                }
            }
        } else {
            self.inner.lock().writer.run_launch_effects();
            let retired = self.host.state().sync_retired();
            if !retired.is_empty() {
                self.host
                    .post_action(ardia_state::actions::Action::ForgetSyncRetired {
                        profiles: retired,
                    });
            }
            self.settle_settings_without_sync();
            self.publish(None);
        }
    }

    pub fn shutdown(&self) -> bool {
        self.shutdown_within(QUIT_WAIT)
    }

    pub fn shutdown_within(&self, wait: Duration) -> bool {
        self.shutdown_by(Instant::now() + wait).succeeded
    }

    pub fn shutdown_by(&self, deadline: Instant) -> ardia_state::settled::Settled {
        self.quitting.store(true, Ordering::Release);
        let mut settled = true;
        let mut committed = true;
        {
            let mut schedule = self.schedule.lock();
            schedule.stop = true;
            self.wake.notify_all();
            while schedule.running && Instant::now() < deadline {
                self.wake.wait_until(&mut schedule, deadline);
            }
            settled &= !schedule.running;
        }
        while (self.setting_edits.lock().draining || self.stopping.load(Ordering::Acquire))
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(10));
        }
        settled &= !(self.setting_edits.lock().draining || self.stopping.load(Ordering::Acquire));
        let inner = self
            .inner
            .try_lock_for(deadline.saturating_duration_since(Instant::now()));
        let inner_taken = inner.is_some();
        if let Some(mut inner) = inner {
            let Inner {
                doc,
                scopes,
                writer,
                clock,
                ..
            } = &mut *inner;
            note_session_writes(&mut doc.lock(), scopes, writer);
            let step = Step {
                deltas: scopes.keys().cloned().collect(),
                clock: clock.as_ref().map(Clock::last),
                ..Step::default()
            };
            if let Err(problem) = writer.commit(doc, scopes, Live::None, step) {
                log::warn!("[sync] couldn't save sync's state at quit: {problem}");
                committed = false;
            }
        }
        settled &= inner_taken;
        if let Some(store) = &self.store {
            match store.try_lock_for(deadline.saturating_duration_since(Instant::now())) {
                Some(mut store) => store.close(),
                None => {
                    log::warn!("[sync] sync's state was busy at quit, so it wasn't closed");
                    settled = false;
                }
            }
        }
        ardia_state::settled::Settled::of(settled, committed)
    }
}

impl Drop for SyncEngine {
    fn drop(&mut self) {
        self.schedule.lock().stop = true;
        self.wake.notify_all();
    }
}

fn run_loop(
    engine: std::sync::Weak<SyncEngine>,
    schedule_lock: Arc<Mutex<Schedule>>,
    wake: Arc<Condvar>,
) {
    loop {
        let (me, job) = {
            let mut schedule = schedule_lock.lock();
            loop {
                if schedule.stop {
                    return;
                }
                if schedule.running {
                    wake.wait(&mut schedule);
                    continue;
                }
                match schedule.due {
                    Some(due) if due <= Instant::now() => break,
                    Some(due) => {
                        wake.wait_until(&mut schedule, due);
                    }
                    None => {
                        wake.wait(&mut schedule);
                    }
                }
            }
            let Some(me) = engine.upgrade() else {
                return;
            };
            schedule.due = None;
            schedule.running = true;
            let force = std::mem::take(&mut schedule.force_passwords);
            schedule.again = false;
            (me, force)
        };
        me.ensure_relay_stream();
        me.cycle(false, job);
        let mut schedule = schedule_lock.lock();
        schedule.running = false;
        let enabled = me.inner.try_lock().is_none_or(|i| i.doc.lock().enabled);
        if enabled && schedule.due.is_none() && !schedule.stop {
            let delay = if std::mem::take(&mut schedule.again) {
                Duration::ZERO
            } else {
                Duration::from_millis(CYCLE_MS)
            };
            schedule.due = Some(Instant::now() + delay);
        }
        wake.notify_all();
        drop(schedule);
        drop(me);
    }
}
