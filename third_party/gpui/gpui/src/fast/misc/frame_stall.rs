use std::time::{Duration, Instant};

pub(crate) const STALL_FRAMES: u32 = 8;
pub(crate) const STALL_FLOOR: Duration = Duration::from_millis(250);
pub(crate) const RECOVERY_GAP: Duration = Duration::from_secs(2);
pub(crate) const FIRST_RETRY_GAP: Duration = Duration::from_millis(250);

pub(crate) fn threshold(refresh_interval: Option<Duration>) -> Duration {
    refresh_interval
        .map_or(STALL_FLOOR, |interval| interval * STALL_FRAMES)
        .max(STALL_FLOOR)
}

pub(crate) fn retry_gap(failures: u32) -> Duration {
    FIRST_RETRY_GAP
        .saturating_mul(1 << failures.saturating_sub(1).min(8))
        .min(RECOVERY_GAP)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Decision {
    Nothing,
    Restart,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct FrameStall {
    watching: Option<(u64, Instant)>,
    next_try: Option<Instant>,
    failures: u32,
}

impl FrameStall {
    pub(crate) fn decide(
        &mut self,
        owed: Option<u64>,
        now: Instant,
        threshold: Duration,
    ) -> Decision {
        let Some(marker) = owed else {
            self.watching = None;
            self.presented();
            return Decision::Nothing;
        };
        let since = match self.watching {
            Some((watched, since)) if watched == marker => since,
            _ => {
                self.presented();
                self.watching = Some((marker, now));
                now
            }
        };
        let stalled = now.saturating_duration_since(since) >= threshold;
        let allowed = self.next_try.is_none_or(|next| now >= next);
        if stalled && allowed {
            Decision::Restart
        } else {
            Decision::Nothing
        }
    }

    fn presented(&mut self) {
        if self.failures > 0 {
            self.failures = 0;
            self.next_try = None;
        }
    }

    pub(crate) fn restarted(&mut self, succeeded: bool, now: Instant) {
        let wait = if succeeded {
            self.failures = 0;
            RECOVERY_GAP
        } else {
            self.failures = self.failures.saturating_add(1);
            retry_gap(self.failures)
        };
        self.next_try = Some(now + wait);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);
    const THRESHOLD: Duration = Duration::from_millis(250);

    #[test]
    fn the_threshold_is_a_few_refreshes_and_never_below_the_floor() {
        assert_eq!(threshold(None), STALL_FLOOR);
        assert_eq!(
            threshold(Some(Duration::from_secs_f64(1. / 120.))),
            STALL_FLOOR
        );
        assert_eq!(threshold(Some(Duration::from_millis(50))), 400 * MS);
    }

    #[test]
    fn failed_restarts_wait_longer_each_time_up_to_the_recovery_gap() {
        let gaps: Vec<u128> = (1..=6)
            .map(|failures| retry_gap(failures).as_millis())
            .collect();
        assert_eq!(gaps, [250, 500, 1_000, 2_000, 2_000, 2_000]);
        assert_eq!(retry_gap(u32::MAX), RECOVERY_GAP);
    }

    #[test]
    fn a_window_that_keeps_presenting_while_typed_into_never_restarts() {
        let start = Instant::now();
        let mut stall = FrameStall::default();
        for key in 0..400u64 {
            let now = start + MS * (key as u32 * 120);
            assert_eq!(stall.decide(Some(key), now, THRESHOLD), Decision::Nothing);
            assert_eq!(
                stall.decide(None, now + 8 * MS, THRESHOLD),
                Decision::Nothing
            );
        }
    }

    #[test]
    fn a_stall_restarts_after_the_threshold_and_again_two_seconds_after_a_restart() {
        let start = Instant::now();
        let mut stall = FrameStall::default();
        assert_eq!(stall.decide(Some(7), start, THRESHOLD), Decision::Nothing);
        assert_eq!(
            stall.decide(Some(7), start + 249 * MS, THRESHOLD),
            Decision::Nothing
        );
        assert_eq!(
            stall.decide(Some(7), start + 250 * MS, THRESHOLD),
            Decision::Restart
        );
        stall.restarted(true, start + 250 * MS);
        for later in [300, 1_000, 2_249] {
            assert_eq!(
                stall.decide(Some(7), start + MS * later, THRESHOLD),
                Decision::Nothing,
                "no second restart inside 2 s ({later} ms)"
            );
        }
        assert_eq!(
            stall.decide(Some(7), start + 2_250 * MS, THRESHOLD),
            Decision::Restart,
            "a stall the restart didn't end is restarted again"
        );
    }

    #[test]
    fn failed_restarts_back_off_and_a_present_clears_the_backoff() {
        let start = Instant::now();
        let mut stall = FrameStall::default();
        stall.decide(Some(1), start, THRESHOLD);
        let mut now = start + 250 * MS;
        let mut tries = Vec::new();
        while now < start + 9_000 * MS {
            if stall.decide(Some(1), now, THRESHOLD) == Decision::Restart {
                stall.restarted(false, now);
                tries.push((now - start).as_millis() as u64);
            }
            now += 16 * MS;
        }
        let gaps: Vec<u64> = tries.windows(2).map(|pair| pair[1] - pair[0]).collect();
        assert!(gaps.len() >= 5, "{tries:?}");
        assert!(gaps.iter().all(|gap| *gap >= 250), "{gaps:?}");
        assert!(gaps.windows(2).all(|pair| pair[1] >= pair[0]), "{gaps:?}");
        assert!(
            gaps.iter()
                .rev()
                .take(2)
                .all(|gap| (2_000..2_016).contains(gap)),
            "{gaps:?}"
        );
        assert_eq!(stall.decide(None, now, THRESHOLD), Decision::Nothing);
        let healed = now + RECOVERY_GAP;
        stall.decide(Some(2), healed, THRESHOLD);
        assert_eq!(
            stall.decide(Some(2), healed + THRESHOLD, THRESHOLD),
            Decision::Restart
        );
        stall.restarted(false, healed + THRESHOLD);
        assert_eq!(
            stall.decide(Some(2), healed + THRESHOLD + FIRST_RETRY_GAP, THRESHOLD),
            Decision::Restart,
            "a present starts the backoff over at the first gap"
        );
    }

    #[derive(Clone, Copy, Debug)]
    enum Event {
        Input,
        Wait100,
        Wait900,
        RefusedPresent,
        Present,
        PlatformBreaks,
        PlatformHeals,
    }

    const EVENTS: [Event; 7] = [
        Event::Input,
        Event::Wait100,
        Event::Wait900,
        Event::RefusedPresent,
        Event::Present,
        Event::PlatformBreaks,
        Event::PlatformHeals,
    ];

    #[derive(Clone, Copy)]
    struct LastRestart {
        at: Instant,
        succeeded: bool,
        failures: u32,
        presents: u64,
    }

    #[derive(Clone, Copy)]
    struct World {
        now: Instant,
        stall: FrameStall,
        presents: u64,
        owes: bool,
        owed_since: Instant,
        platform_works: bool,
        watch: Option<(u64, Instant)>,
        last: Option<LastRestart>,
    }

    impl World {
        fn new() -> Self {
            let now = Instant::now();
            Self {
                now,
                stall: FrameStall::default(),
                presents: 0,
                owes: false,
                owed_since: now,
                platform_works: true,
                watch: None,
                last: None,
            }
        }

        fn backoff_lifted(&self, last: &LastRestart) -> bool {
            last.presents != self.presents
        }

        fn expected(&self) -> Decision {
            let Some((_, since)) = self.watch.filter(|_| self.owes) else {
                return Decision::Nothing;
            };
            let allowed = match self.last {
                None => true,
                Some(last) if last.succeeded => self.now >= last.at + RECOVERY_GAP,
                Some(last) => {
                    self.backoff_lifted(&last) || self.now >= last.at + retry_gap(last.failures)
                }
            };
            if self.now - since >= THRESHOLD && allowed {
                Decision::Restart
            } else {
                Decision::Nothing
            }
        }

        fn step(&mut self, event: Event, path: &[Event]) {
            match event {
                Event::Wait100 => self.now += 100 * MS,
                Event::Wait900 => self.now += 900 * MS,
                Event::RefusedPresent => {
                    if !self.owes {
                        self.owes = true;
                        self.owed_since = self.now;
                    }
                }
                Event::Present => {
                    self.presents += 1;
                    self.owes = false;
                }
                Event::PlatformBreaks => self.platform_works = false,
                Event::PlatformHeals => self.platform_works = true,
                Event::Input => self.input(path),
            }
        }

        fn input(&mut self, path: &[Event]) {
            let now = self.now;
            self.watch = match self.watch {
                _ if !self.owes => None,
                Some((marker, since)) if marker == self.presents => Some((marker, since)),
                _ => Some((self.presents, now)),
            };
            let expected = self.expected();
            let decided = self
                .stall
                .decide(self.owes.then_some(self.presents), now, THRESHOLD);
            assert_eq!(
                decided, expected,
                "the decision restarts exactly when the window has owed a present for the threshold and no wait is in force: {path:?}"
            );
            if decided != Decision::Restart {
                return;
            }
            assert!(self.owes, "a healthy window never resets: {path:?}");
            assert!(
                now - self.owed_since >= THRESHOLD,
                "never before the threshold: {path:?}"
            );
            if let Some(last) = self.last {
                let limit = match last.succeeded {
                    true => RECOVERY_GAP,
                    false if self.backoff_lifted(&last) => FIRST_RETRY_GAP,
                    false => retry_gap(last.failures),
                };
                assert!(
                    now - last.at >= limit && now - last.at >= FIRST_RETRY_GAP,
                    "resets never come faster than the limit: {path:?}"
                );
            }
            let failures = match self.last {
                _ if self.platform_works => 0,
                Some(last) if !last.succeeded && !self.backoff_lifted(&last) => last.failures + 1,
                _ => 1,
            };
            self.stall.restarted(self.platform_works, now);
            self.last = Some(LastRestart {
                at: now,
                succeeded: self.platform_works,
                failures,
                presents: self.presents,
            });
        }
    }

    const STARTS: [&[Event]; 3] = [
        &[],
        &[
            Event::PlatformBreaks,
            Event::RefusedPresent,
            Event::Input,
            Event::Wait900,
            Event::Input,
            Event::Wait900,
            Event::Input,
        ],
        &[
            Event::RefusedPresent,
            Event::Input,
            Event::Wait900,
            Event::Input,
        ],
    ];

    #[test]
    fn every_short_sequence_retries_stalled_windows_spares_healthy_ones_and_respects_the_limits() {
        const STEPS: u32 = 7;
        for start in STARTS {
            let mut prefix = World::new();
            for &event in start {
                prefix.step(event, start);
            }
            for mut code in 0..EVENTS.len().pow(STEPS) {
                let mut world = prefix;
                let mut path = start.to_vec();
                for _ in 0..STEPS {
                    let event = EVENTS[code % EVENTS.len()];
                    code /= EVENTS.len();
                    path.push(event);
                    world.step(event, &path);
                }
                if world.owes {
                    let mut probe = world.stall;
                    let mut later = world.now;
                    let retried = (0..200).any(|_| {
                        later += 16 * MS;
                        probe.decide(Some(world.presents), later, THRESHOLD) == Decision::Restart
                    });
                    assert!(
                        retried,
                        "a stalled window fed input always gets another try: {path:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_present_between_two_stalls_starts_the_refusal_backoff_over() {
        let mut world = World::new();
        let path = [
            Event::PlatformBreaks,
            Event::RefusedPresent,
            Event::Input,
            Event::Wait900,
            Event::Input,
            Event::Wait900,
            Event::Input,
            Event::Present,
            Event::RefusedPresent,
            Event::Input,
            Event::Wait100,
            Event::Wait100,
            Event::Wait100,
            Event::Input,
        ];
        for (index, &event) in path.iter().enumerate() {
            world.step(event, &path[..=index]);
        }
        assert_eq!(
            world.last.map(|last| (last.at - world.now, last.failures)),
            Some((Duration::ZERO, 1)),
            "the new stall restarted at its threshold and counts as a first failure"
        );
    }
}
