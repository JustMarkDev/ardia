use std::sync::Weak;
use std::time::{Duration, Instant};

use ardia_ui::host_data::HostTopics;

use crate::coordinator::AppCoordinator;

use super::{OP_SECONDS, bundled_version, unavailable};

#[cfg(all(target_os = "macos", target_arch = "x86_64"))]
pub const LAUNCH_READ_FOR: Duration = Duration::from_secs(180);
#[cfg(not(all(target_os = "macos", target_arch = "x86_64")))]
pub const LAUNCH_READ_FOR: Duration = Duration::from_secs(16);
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
        let reading = LaunchReading(me.clone());
        self.spawn(async move {
            let _reading = reading;
            for attempt in 0.. {
                if attempt > 0 {
                    let due = clock.now() + slow_start_wait(attempt - 1);
                    if due >= deadline {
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
                if clock.now() >= deadline {
                    break;
                }
                let Some(read) = coordinator.read_content_blocker(Some(deadline)) else {
                    return;
                };
                drop(coordinator);
                if read.await {
                    return;
                }
            }
            if let Some(coordinator) = me.upgrade()
                && !coordinator.is_shutting_down()
                && let Some(extension) = coordinator.blocker_extension()
            {
                let version = bundled_version(Some(&extension));
                let published = {
                    let mut bridge = coordinator.bridge.lock();
                    if bridge.blocker.view.is_none() {
                        bridge.blocker.view =
                            Some(unavailable(version, "the launch read timed out".into()));
                        true
                    } else {
                        false
                    }
                };
                if published {
                    coordinator.signal.emit(HostTopics::SITE);
                }
            }
            ardia_telemetry::counts::count("content_blocker_launch_read_gave_up");
        });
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
}
