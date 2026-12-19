use std::time::{Duration, Instant};

use ardia_theme::motion::SpringCurve;

use super::SMOOTH;

thread_local! {
    static SPRUNG_SETTLES: std::cell::Cell<Option<(SpringCurve, Duration)>> =
        const { std::cell::Cell::new(None) };
}

fn sprung_settles() -> Duration {
    let curve = SMOOTH.snapshot();
    SPRUNG_SETTLES.with(|kept| match kept.get() {
        Some((seen, settles)) if seen == curve => settles,
        _ => {
            let settles = Duration::from_secs_f64(curve.settling_time(1e-4));
            kept.set(Some((curve, settles)));
            settles
        }
    })
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Sprung {
    from: f32,
    to: f32,
    start: Instant,
}

impl Sprung {
    pub(super) fn at(value: f32, now: Instant) -> Sprung {
        Sprung {
            from: value,
            to: value,
            start: now,
        }
    }

    pub(super) fn moving(&self, now: Instant) -> bool {
        self.from != self.to && now.saturating_duration_since(self.start) < sprung_settles()
    }

    pub(super) fn value(&self, now: Instant) -> f32 {
        if !self.moving(now) {
            return self.to;
        }
        let t = now.saturating_duration_since(self.start).as_secs_f64();
        let progress = SMOOTH.value(t, 0.0) as f32;
        self.from + (self.to - self.from) * progress
    }

    pub(super) fn aim(&mut self, to: f32, now: Instant) {
        if (self.to - to).abs() > 0.01 {
            *self = Sprung {
                from: self.value(now),
                to,
                start: now,
            };
        }
    }
}
