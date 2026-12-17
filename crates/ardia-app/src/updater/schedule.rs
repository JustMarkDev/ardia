use super::staging::{FEED, hurrying_drop, read_feed_for, staged_action_waiting};
use super::{
    BUSY_RETRY_AFTER, FAILURES_DEFAULTS_KEY, INSTALLED_DEFAULTS_KEY, LAST_ATTEMPT_DEFAULTS_KEY,
    SWITCH_RETRY_EVERY, UPDATER, Updater, channel_name, platform, retries_stopped, staged,
};
use crate::update_cadence::{self, InstallStamp, LaunchCheck, Plan, Schedule};
use std::time::Duration;

thread_local! {
    pub(super) static TICK_GENERATION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

pub(super) fn arm_tick(after: Duration) {
    if retries_stopped() {
        return;
    }
    let generation = TICK_GENERATION.with(|current| {
        let next = current.get().wrapping_add(1);
        current.set(next);
        next
    });
    platform::later(after, move || scheduled_tick(generation));
}

pub fn scheduled_tick(generation: u64) {
    if retries_stopped() || TICK_GENERATION.with(|current| current.get()) != generation {
        return;
    }
    let ran = UPDATER.with(|cell| match cell.try_borrow_mut() {
        Ok(mut cell) => {
            if let Some(updater) = cell.as_mut() {
                updater.tick();
            }
            true
        }
        Err(_) => false,
    });
    if !ran {
        arm_tick(SWITCH_RETRY_EVERY);
    }
}

impl Updater {
    pub(super) fn remember_install(now: i64) -> (i64, bool) {
        let version = platform::short_version().unwrap_or_default();
        let stored = platform::default_string(INSTALLED_DEFAULTS_KEY)
            .as_deref()
            .and_then(update_cadence::parse_stamp);
        let (stamp, changed): (InstallStamp, bool) =
            update_cadence::install_stamp(stored, &version, now);
        if changed {
            platform::set_default_string(
                INSTALLED_DEFAULTS_KEY,
                &update_cadence::format_stamp(&stamp),
            );
        }
        (stamp.at, changed)
    }

    fn last_check(&self, now: i64) -> Option<i64> {
        let ours =
            platform::default_string(LAST_ATTEMPT_DEFAULTS_KEY).and_then(|at| at.parse().ok());
        let sparkle = self
            .sparkle
            .as_ref()
            .and_then(platform::Sparkle::last_check_ms)
            .filter(|ms| ms.is_finite())
            .map(|ms| (ms / 1000.0) as i64);
        update_cadence::latest_past_check(ours, sparkle, now)
    }

    pub(super) fn failures() -> u32 {
        platform::default_string(FAILURES_DEFAULTS_KEY)
            .and_then(|n| n.parse().ok())
            .unwrap_or(0)
    }

    pub fn plan(&self, now: i64) -> Plan {
        update_cadence::plan(Schedule {
            channel: self.channel(),
            installed_at: self.installed_at,
            now,
            last_check: self.last_check(now),
            failures: Self::failures(),
        })
    }

    fn tick(&mut self) {
        if self.sparkle.is_none() {
            return;
        }
        if staged_action_waiting() {
            if !self.answer_now() {
                arm_tick(if hurrying_drop() {
                    Duration::from_secs(1)
                } else {
                    BUSY_RETRY_AFTER
                });
            }
            return;
        }
        let Some(sparkle) = &self.sparkle else {
            return;
        };
        let now = platform::now_secs();
        let plan = self.plan(now);
        let launch = if self.first_tick {
            update_cadence::launch_check(self.just_installed, plan, now)
        } else {
            LaunchCheck::Wait
        };
        let wanted = self.force_next || self.just_installed || plan.due(now);
        if !wanted {
            self.first_tick = false;
            return arm_tick(Duration::from_secs(plan.wait_from(now) as u64));
        }
        if !sparkle.automatic_checks() && !self.force_next {
            return arm_tick(Duration::from_secs(update_cadence::RECHECK_AT_MOST as u64));
        }
        if let Some(feed) = sparkle.feed_url() {
            FEED.with(|slot| *slot.borrow_mut() = Some(feed));
        }
        if sparkle.session_in_progress() || self.switch.pending() || !sparkle.can_check() {
            return arm_tick(BUSY_RETRY_AFTER);
        }
        if let Some(field) = launch.count_field() {
            ardia_telemetry::counts::count(field);
        }
        self.first_tick = false;
        self.force_next = false;
        self.just_installed = false;
        let channel = self.channel();
        platform::set_default_string(LAST_ATTEMPT_DEFAULTS_KEY, &now.to_string());
        ardia_telemetry::counts::count(plan.cadence.count_field(channel));
        log::info!(
            "[updater] scheduled {} check ({:?}, {:?}, every {} min)",
            channel_name(channel),
            plan.cadence,
            launch,
            plan.every / 60
        );
        match staged() {
            Some(staged) => read_feed_for(staged),
            None => {
                self.scheduled_check = Some(plan.cadence);
                sparkle.check_in_background();
            }
        }
        let after = self.plan(now);
        arm_tick(Duration::from_secs(after.wait_from(now).max(1) as u64));
    }
}
