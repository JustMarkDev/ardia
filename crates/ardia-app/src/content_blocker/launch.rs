use std::sync::Weak;
use std::time::{Duration, Instant};

use ardia_ui::host_data::HostTopics;

use crate::coordinator::AppCoordinator;

use super::{OP_SECONDS, bundled_version, unavailable};

pub const LAUNCH_READ_FOR: Duration = Duration::from_secs(16);
pub const LAUNCH_RECOVERY_FOR: Duration = Duration::from_secs(180);
pub const LAUNCH_READ_LONGEST_WAIT: Duration = Duration::from_secs(8);

pub fn slow_start_wait(retry: u32) -> Duration {
    Duration::from_secs(1 << retry.min(3)).min(LAUNCH_READ_LONGEST_WAIT)
}

pub(super) fn call_deadline(now: Instant, launch_deadline: Option<Instant>) -> Instant {
    let op_deadline = now + OP_SECONDS;
    launch_deadline.map_or(op_deadline, |end| end.min(op_deadline))
}

struct LaunchReading(Weak<AppCoordinator>);

impl Drop for LaunchReading {
    fn drop(&mut self) {
        if let Some(me) = self.0.upgrade() {
            me.bridge.lock().blocker.launch_reading = false;
        }
    }
}

impl AppCoordinator {
    pub(super) fn read_content_blocker_at_launch(&self) {
        let me = self.weak();
        let clock = self.clock();
        let deadline = {
            let mut bridge = self.bridge.lock();
            bridge.blocker.launch_reading = true;
            bridge
                .blocker
                .launch_deadline
                .take()
                .unwrap_or_else(|| clock.now() + LAUNCH_READ_FOR)
        };
        let recover_until = deadline + LAUNCH_RECOVERY_FOR.saturating_sub(LAUNCH_READ_FOR);
        let reading = LaunchReading(me.clone());
        self.spawn(async move {
            let _reading = reading;
            for attempt in 0.. {
                if attempt > 0 {
                    let due = clock.now() + slow_start_wait(attempt - 1);
                    if due >= recover_until {
                        break;
                    }
                    if let Some(me) = me.upgrade() {
                        me.bridge.lock().blocker.launch_read_due = Some(due);
                    }
                    if clock
                        .sleep_until("ardia-blocker-launch-read", due)
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
                let Some(coordinator) = me.upgrade() else {
                    return;
                };
                coordinator.bridge.lock().blocker.launch_read_due = None;
                if coordinator.is_shutting_down() {
                    return;
                }
                if attempt > 0 {
                    if coordinator.blocker_extension().is_none()
                        || coordinator
                            .content_blocker_view()
                            .is_some_and(|view| view.stats.error.is_none())
                    {
                        return;
                    }
                    ardia_telemetry::counts::count("content_blocker_launch_read_retried");
                }
                let now = clock.now();
                if now >= recover_until {
                    break;
                }
                let window = if now < deadline {
                    deadline
                } else {
                    coordinator.publish_launch_read_timed_out();
                    recover_until
                };
                let Some(read) = coordinator.read_content_blocker(Some(window)) else {
                    return;
                };
                drop(coordinator);
                if super::bridge_read::launch_read_stops(read.await) {
                    return;
                }
            }
            if let Some(coordinator) = me.upgrade()
                && !coordinator.is_shutting_down()
            {
                coordinator.publish_launch_read_timed_out();
            }
            ardia_telemetry::counts::count("content_blocker_launch_read_gave_up");
        });
    }

    fn publish_launch_read_timed_out(&self) {
        let Some(extension) = self.blocker_extension() else {
            return;
        };
        let version = bundled_version(Some(&extension));
        let published = {
            let mut bridge = self.bridge.lock();
            if bridge.blocker.view.is_none() {
                bridge.blocker.view =
                    Some(unavailable(version, "the launch read timed out".into()));
                true
            } else {
                false
            }
        };
        if published {
            self.signal.emit(HostTopics::SITE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn call_deadline_caps_long_launch_windows_at_op_seconds() {
        let now = Instant::now();
        assert_eq!(call_deadline(now, None), now + OP_SECONDS);
        assert_eq!(
            call_deadline(now, Some(now + Duration::from_secs(180))),
            now + OP_SECONDS
        );
        assert_eq!(
            call_deadline(now, Some(now + Duration::from_secs(16))),
            now + Duration::from_secs(16)
        );
    }

    #[test]
    fn a_recovery_read_queued_behind_a_successful_refresh_keeps_the_ready_view() {
        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::{BrowserState, BrowserStore, ids::IdGen};
        use ardia_ui::site::model::ContentBlockerView;
        use futures::FutureExt;
        use std::sync::Arc;

        let engine = Arc::new(MockBrowserEngine::started());
        let store = Arc::new(BrowserStore::in_memory(
            BrowserState::default(),
            IdGen::new(1),
        ));
        let app = AppCoordinator::new(store, engine.clone(), crate::CoordinatorConfig::default());
        let started = Instant::now();
        let now = Arc::new(parking_lot::Mutex::new(started));
        let reading = Arc::clone(&now);
        app.set_clock(move || *reading.lock());
        app.set_content_blocker_extension(Some("blocker-fixture".into()));
        app.start();
        app.pump();
        let default = futures::executor::block_on(engine.load_profile("Profile 1")).unwrap();
        let lock = {
            let mut bridge = app.bridge.lock();
            bridge.blocker.default_profile = Some(default);
            bridge.blocker.view = Some(unavailable(
                "1.77.0".into(),
                "uBlock Origin: timed out (1)".into(),
            ));
            bridge.blocker.lock_for(default)
        };
        let refreshing = futures::executor::block_on(lock.lock());
        let mut recovery = Box::pin(
            app.read_content_blocker(Some(started + LAUNCH_RECOVERY_FOR))
                .expect("a default profile to read"),
        );
        assert!(recovery.as_mut().now_or_never().is_none());

        let refreshed = ContentBlockerView {
            enabled: true,
            ..ContentBlockerView::default()
        };
        app.bridge.lock().blocker.view = Some(refreshed.clone());
        *now.lock() = started + LAUNCH_RECOVERY_FOR + Duration::from_secs(1);
        drop(refreshing);

        assert_eq!(
            futures::executor::block_on(recovery),
            super::super::bridge_read::ReadEnd::Answered
        );
        assert_eq!(app.content_blocker_view(), Some(refreshed));
    }
}
