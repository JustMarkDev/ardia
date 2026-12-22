use super::{Duration, Instant};

pub(crate) const PAGE_SLOT_ATTEMPTS: u32 = 3;
pub(crate) const PAGE_SLOT_ATTACH_WAITS: u32 = 100;
pub(crate) const PAGE_SLOT_RETRY_DELAY: Duration = Duration::from_millis(50);
pub(crate) const PAGE_SLOT_SLOW_ATTACH_DELAY: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    NothingToPlace,
    WaitingForAttach,
    Failed,
}

pub(crate) trait Refused {
    fn refusal(&self) -> Refusal;
}

pub(crate) trait Slot: PartialEq {
    type Error: Refused;
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum Placement<T> {
    #[default]
    Hidden,
    Placed(T),
    Pending {
        target: Option<T>,
        attempts: u32,
        waits: u32,
        retry_at: Instant,
    },
}

impl<T: Slot> Placement<T> {
    pub(crate) fn is_visible(&self) -> bool {
        matches!(self, Self::Placed(_))
    }

    pub(crate) fn retry_at(&self) -> Option<Instant> {
        match *self {
            Self::Pending {
                attempts, retry_at, ..
            } if attempts < PAGE_SLOT_ATTEMPTS => Some(retry_at),
            _ => None,
        }
    }

    pub(crate) fn needs_retry(&self) -> bool {
        self.retry_at().is_some()
    }

    pub(crate) fn try_update(
        &mut self,
        target: Option<T>,
        now: Instant,
        apply: impl FnOnce(Option<&T>) -> Result<(), T::Error>,
    ) -> Option<Result<(), T::Error>> {
        let (attempts, waits) = match self {
            Self::Hidden if target.is_none() => return None,
            Self::Placed(placed) if target.as_ref() == Some(placed) => return None,
            Self::Pending {
                target: pending,
                attempts,
                waits,
                retry_at,
            } if *pending == target => {
                if *attempts >= PAGE_SLOT_ATTEMPTS || now < *retry_at {
                    return None;
                }
                (*attempts, *waits)
            }
            _ => (0, 0),
        };
        let outcome = apply(target.as_ref());
        *self = match (outcome.as_ref().map_err(Refused::refusal), target) {
            (Ok(()), Some(placed)) => Self::Placed(placed),
            (Ok(()), None) | (Err(Refusal::NothingToPlace), _) => Self::Hidden,
            (Err(Refusal::WaitingForAttach), target) => Self::Pending {
                target,
                attempts,
                waits: waits.saturating_add(1),
                retry_at: now
                    + if waits < PAGE_SLOT_ATTACH_WAITS {
                        PAGE_SLOT_RETRY_DELAY
                    } else {
                        PAGE_SLOT_SLOW_ATTACH_DELAY
                    },
            },
            (Err(Refusal::Failed), target) => Self::Pending {
                target,
                attempts: attempts.saturating_add(1),
                waits,
                retry_at: now + PAGE_SLOT_RETRY_DELAY,
            },
        };
        Some(outcome)
    }
}

#[cfg(any(test, kani))]
pub(crate) mod model {
    use super::{
        Duration, Instant, PAGE_SLOT_ATTEMPTS, PAGE_SLOT_RETRY_DELAY, PAGE_SLOT_SLOW_ATTACH_DELAY,
        Placement, Refusal, Refused, Slot,
    };

    impl Refused for Refusal {
        fn refusal(&self) -> Refusal {
            *self
        }
    }

    impl Slot for u8 {
        type Error = Refusal;
    }

    pub(crate) const SYMBOLS: u8 = 3 * 4 * 3;

    #[derive(Clone, Copy)]
    struct Step {
        target: Option<u8>,
        answer: Result<(), Refusal>,
        elapsed: Duration,
    }

    fn step(symbol: u8) -> Step {
        let symbol = symbol % SYMBOLS;
        Step {
            target: match symbol % 3 {
                0 => None,
                page => Some(page),
            },
            answer: match symbol / 3 % 4 {
                0 => Ok(()),
                1 => Err(Refusal::NothingToPlace),
                2 => Err(Refusal::WaitingForAttach),
                _ => Err(Refusal::Failed),
            },
            elapsed: match symbol / 12 {
                0 => Duration::ZERO,
                1 => PAGE_SLOT_RETRY_DELAY,
                _ => PAGE_SLOT_SLOW_ATTACH_DELAY,
            },
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    struct Asked {
        target: Option<u8>,
        answer: Result<(), Refusal>,
        failures: u32,
        at: Instant,
    }

    fn settled(asked: Option<Asked>) -> Option<Option<u8>> {
        match asked {
            None => Some(None),
            Some(asked) => match asked.answer {
                Ok(()) => Some(asked.target),
                Err(Refusal::NothingToPlace) => Some(None),
                Err(_) => None,
            },
        }
    }

    pub(crate) fn check<const N: usize>(start: Instant, symbols: [u8; N]) {
        let mut placement = Placement::<u8>::default();
        let mut last: Option<Asked> = None;
        let mut now = start;
        for symbol in symbols {
            let Step {
                target,
                answer,
                elapsed,
            } = step(symbol);
            now += elapsed;
            let repeated = last.filter(|asked| settled(last).is_none() && asked.target == target);
            let must_ask = match repeated {
                Some(asked) => {
                    asked.failures < PAGE_SLOT_ATTEMPTS && now >= asked.at + PAGE_SLOT_RETRY_DELAY
                }
                None => settled(last) != Some(target),
            };
            let mut asked = None;
            let outcome = placement.try_update(target, now, |frame| {
                asked = Some(frame.copied());
                answer
            });
            assert!(asked == must_ask.then_some(target));
            assert!(outcome == must_ask.then_some(answer));
            if must_ask {
                let earlier = repeated.map_or(0, |asked| asked.failures);
                last = Some(Asked {
                    target,
                    answer,
                    failures: earlier + u32::from(answer == Err(Refusal::Failed)),
                    at: now,
                });
            }
            assert!(placement.is_visible() == matches!(settled(last), Some(Some(_))));
            match last.filter(|_| settled(last).is_none()) {
                Some(asked) => {
                    assert!(placement.needs_retry() == (asked.failures < PAGE_SLOT_ATTEMPTS));
                    if asked.answer == Err(Refusal::WaitingForAttach) {
                        assert!(placement.needs_retry());
                    }
                    if let Some(retry_at) = placement.retry_at() {
                        assert!(retry_at > asked.at);
                        assert!(retry_at <= asked.at + PAGE_SLOT_SLOW_ATTACH_DELAY);
                    }
                }
                None => assert!(!placement.needs_retry()),
            }
        }
    }
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(6)]
fn a_page_slot_shows_only_what_the_engine_accepted_and_never_strands_a_late_attach() {
    let symbols: [u8; 5] = kani::any();
    kani::assume(symbols.iter().all(|symbol| *symbol < model::SYMBOLS));
    model::check(Instant::now(), symbols);
}

#[cfg(test)]
mod tests {
    use super::{Instant, model};

    #[test]
    fn every_four_step_slot_trace_matches_what_the_engine_accepted() {
        let start = Instant::now();
        let symbols = u32::from(model::SYMBOLS);
        for trace in 0..symbols.pow(4) {
            let mut rest = trace;
            model::check::<4>(
                start,
                std::array::from_fn(|_| {
                    let symbol = (rest % symbols) as u8;
                    rest /= symbols;
                    symbol
                }),
            );
        }
    }
}
