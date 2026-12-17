use std::time::{Duration, Instant};

use super::Glide;
use crate::primitives::tokens::duration;

pub const PULSE_QUIET: Duration = Duration::from_millis(1000);
pub const PULSE_STEP: f32 = 0.025;
pub const PULSE_PERIOD: Duration = Duration::from_millis(1800);
pub const PULSE_LOW: f32 = 0.87;
pub const PULSE_CALM: Duration = duration::SLOW;

pub fn pulse_since(since: Instant, now: Instant) -> f32 {
    let start = since + PULSE_QUIET;
    if now < start {
        return 0.0;
    }
    let t = now.saturating_duration_since(start).as_secs_f32() / PULSE_PERIOD.as_secs_f32();
    (1.0 - (std::f32::consts::TAU * t.fract()).cos()) / 2.0
}

pub fn pulse_brightness(pulse: f32) -> f32 {
    1.0 - (1.0 - PULSE_LOW) * pulse
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pulse {
    since: Option<Instant>,
    calm: Glide,
}

impl Pulse {
    pub fn rest(now: Instant) -> Self {
        Pulse {
            since: None,
            calm: Glide::rest(0.0, now),
        }
    }

    pub fn wait_from(&mut self, since: Option<Instant>, now: Instant) {
        self.calm = Glide::rest(self.value(now), now);
        self.calm.go(0.0, PULSE_CALM, Duration::ZERO, false, now);
        self.since = since;
    }

    pub fn value(&self, now: Instant) -> f32 {
        let live = self.since.map_or(0.0, |since| pulse_since(since, now));
        live.max(self.calm.value(now))
    }
}
