pub const RECHECK_MS: u64 = 100;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Hold<T> {
    #[default]
    Running,
    Held(T),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step<T> {
    pub hold: Hold<T>,
    pub elapsed: T,
    pub resumed: bool,
}

impl<T: Copy> Hold<T> {
    pub fn step(self, elapsed: T, gesturing: bool) -> Step<T> {
        match (self, gesturing) {
            (Hold::Running, false) => Step {
                hold: Hold::Running,
                elapsed,
                resumed: false,
            },
            (Hold::Running, true) => Step {
                hold: Hold::Held(elapsed),
                elapsed,
                resumed: false,
            },
            (Hold::Held(kept), true) => Step {
                hold: self,
                elapsed: kept,
                resumed: false,
            },
            (Hold::Held(kept), false) => Step {
                hold: Hold::Running,
                elapsed: kept,
                resumed: true,
            },
        }
    }

    pub fn is_held(self) -> bool {
        matches!(self, Hold::Held(_))
    }

    pub fn map(self, f: impl FnOnce(T) -> T) -> Self {
        match self {
            Hold::Running => Hold::Running,
            Hold::Held(kept) => Hold::Held(f(kept)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wake {
    Done,
    After(u64),
    Frame,
}

pub fn pace<T: Copy>(hold: Hold<T>, wanted: Wake) -> Wake {
    match wanted {
        Wake::Done => Wake::Done,
        _ if hold.is_held() => Wake::After(RECHECK_MS),
        wanted => wanted,
    }
}

#[cfg(any(test, kani))]
fn check_run<const N: usize>(gestures: [bool; N], deltas: [u8; N], wanted: [Wake; N]) {
    let mut now: u32 = 0;
    let mut started: u32 = 0;
    let mut hold = Hold::Running;
    let mut last: Option<u32> = None;
    for at in 0..N {
        now += u32::from(deltas[at]);
        assert!(started <= now);
        let raw = now - started;
        let was_held = hold.is_held();
        let step = hold.step(raw, gestures[at]);
        assert!(step.elapsed <= raw);
        if let Some(previous) = last {
            assert!(step.elapsed >= previous);
            if was_held {
                assert_eq!(step.elapsed, previous);
            }
        }
        if step.resumed {
            assert!(was_held && !gestures[at]);
            started = now - step.elapsed;
        }
        hold = step.hold;
        assert_eq!(hold.is_held(), gestures[at]);
        if !gestures[at] {
            assert_eq!(now - started, step.elapsed);
        }
        let paced = pace(hold, wanted[at]);
        match (hold.is_held(), wanted[at]) {
            (_, Wake::Done) => assert_eq!(paced, Wake::Done),
            (true, _) => assert_eq!(paced, Wake::After(RECHECK_MS)),
            (false, wanted) => assert_eq!(paced, wanted),
        }
        last = Some(step.elapsed);
    }
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(5)]
fn ambient_hold_resumes_after_every_gesture() {
    let wake = || match kani::any::<u8>() % 3 {
        0 => Wake::Done,
        1 => Wake::After(u64::from(kani::any::<u16>())),
        _ => Wake::Frame,
    };
    check_run::<4>(kani::any(), kani::any(), [wake(), wake(), wake(), wake()]);
}

#[test]
fn every_gesture_pattern_freezes_and_resumes_without_a_jump() {
    let deltas = [0, 1, 8, 250];
    let wakes = [Wake::Done, Wake::After(1_500), Wake::Frame];
    for pattern in 0..(1u32 << 6) {
        let gestures: [bool; 6] = std::array::from_fn(|bit| pattern & (1 << bit) != 0);
        for first in deltas {
            for rest in deltas {
                for wanted in wakes {
                    let mut steps = [rest; 6];
                    steps[0] = first;
                    check_run(gestures, steps, [wanted; 6]);
                }
            }
        }
    }
}
