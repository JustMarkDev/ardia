#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

use std::f64::consts::TAU;

pub use SpringParams::{SnappyPreset, SoftSpringPreset};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct VsyncNs(pub u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SpringParams {
    SnappyPreset,
    SoftSpringPreset,
}

impl SpringParams {
    pub const fn settle_ns(self) -> u64 {
        match self {
            SnappyPreset => 600_000_000,
            SoftSpringPreset => 1_600_000_000,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub value: f64,
    pub velocity: f64,
}

impl Sample {
    fn rest(value: f64) -> Self {
        Self {
            value,
            velocity: 0.0,
        }
    }

    fn finite(self) -> bool {
        self.value.is_finite() && self.velocity.is_finite()
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Spring {
    params: SpringParams,
    target: f64,
    start: Sample,
    started: VsyncNs,
    current: Sample,
    last: VsyncNs,
}

impl Spring {
    pub fn new(params: SpringParams, from: f64, target: f64, now: VsyncNs) -> Option<Self> {
        let start = Sample::rest(from);
        (from.is_finite() && target.is_finite()).then_some(Self {
            params,
            target,
            start,
            started: now,
            current: start,
            last: now,
        })
    }

    pub fn is_settled(&self) -> bool {
        self.current == Sample::rest(self.target)
    }

    pub fn retarget(&mut self, target: f64, now: VsyncNs) -> Option<Sample> {
        if !target.is_finite() {
            return None;
        }
        let sample = self.sample(now);
        if target != self.target {
            self.start = sample;
            self.started = self.last;
            self.target = target;
        }
        Some(sample)
    }

    pub fn sample(&mut self, now: VsyncNs) -> Sample {
        if now <= self.last {
            return self.current;
        }
        self.last = now;
        let elapsed = now.0 - self.started.0;
        if self.is_settled() || elapsed >= self.params.settle_ns() {
            return self.settle();
        }
        let mut next = self.solve(elapsed);
        if !next.finite() {
            return self.settle();
        }
        if self.params == SnappyPreset {
            let previous = self.current.value;
            next.value = next
                .value
                .clamp(previous.min(self.target), previous.max(self.target));
            if next.value == self.target {
                return self.settle();
            }
        }
        self.current = next;
        next
    }

    fn settle(&mut self) -> Sample {
        self.current = Sample::rest(self.target);
        self.current
    }

    fn solve(&self, elapsed_ns: u64) -> Sample {
        let t = elapsed_ns as f64 * 1e-9;
        let x = self.start.value - self.target;
        let v = self.start.velocity;
        let (decay, offset, speed) = match self.params {
            SnappyPreset => {
                let omega = TAU / 0.18;
                let v = if (x > 0.0 && v > 0.0) || (x < 0.0 && v < 0.0) {
                    0.0
                } else {
                    v
                };
                let drift = (v + omega * x) * t;
                (omega, x + drift, v - omega * drift)
            }
            SoftSpringPreset => {
                let omega = TAU / 0.4;
                let decay = 0.85 * omega;
                let frequency = (omega * omega - decay * decay).sqrt();
                let (sin, cos) = (frequency * t).sin_cos();
                let b = (v + decay * x) / frequency;
                (
                    decay,
                    x * cos + b * sin,
                    v * cos - (decay * b + frequency * x) * sin,
                )
            }
        };
        let envelope = (-decay * t).exp();
        Sample {
            value: self.target + envelope * offset,
            velocity: envelope * speed,
        }
    }
}

#[cfg(kani)]
mod proofs;

#[cfg(test)]
mod tests;
