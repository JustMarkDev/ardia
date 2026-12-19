use std::sync::Arc;

use parking_lot::Mutex;

use crate::scope::{self, Scope};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Consent {
    epoch: Arc<str>,
    scope: u64,
}

impl Consent {
    pub fn epoch(&self) -> &str {
        &self.epoch
    }

    pub fn from_epoch(epoch: &str) -> Option<Consent> {
        let scope = scope::here(Scope::id);
        (!epoch.is_empty()).then(|| Consent {
            epoch: Arc::from(epoch),
            scope,
        })
    }
}

type Listener = Arc<dyn Fn() + Send + Sync>;

static LISTENERS: Mutex<Vec<Listener>> = Mutex::new(Vec::new());

#[cfg(test)]
pub(crate) static TEST_PERIOD: Mutex<()> = Mutex::new(());

pub fn consent_now() -> Option<Consent> {
    scope::here(|scope| scope.period.read_recursive().clone())
}

pub fn try_consent_now() -> Option<Consent> {
    scope::here(|scope| scope.period.try_read()?.clone())
}

pub fn consent_epoch() -> String {
    consent_now()
        .map(|consent| consent.epoch().to_owned())
        .unwrap_or_default()
}

fn matches_period(consent: Option<&Consent>, period: Option<&Consent>) -> bool {
    matches!((consent, period), (Some(token), Some(current)) if token == current)
}

pub fn still_valid(consent: Option<&Consent>) -> bool {
    scope::here(|scope| matches_period(consent, scope.period.read_recursive().as_ref()))
}

pub fn counted(consent: Option<&Consent>, count: impl FnOnce()) -> bool {
    scope::here(|scope| {
        let period = scope.period.read_recursive();
        let valid = matches_period(consent, period.as_ref());
        if valid {
            count();
        }
        valid
    })
}

#[derive(Debug, Default)]
pub struct PeriodTally<T> {
    buckets: Vec<(Consent, T)>,
}

impl<T: Default> PeriodTally<T> {
    pub const fn new(value: T) -> Self {
        std::mem::forget(value);
        Self {
            buckets: Vec::new(),
        }
    }

    pub fn count(&mut self, consent: Option<&Consent>, change: impl FnOnce(&mut T)) -> bool {
        let Some(token) = consent.filter(|token| still_valid(Some(token))) else {
            return false;
        };
        let at = match self.buckets.iter().position(|(owner, _)| owner == token) {
            Some(at) => at,
            None => {
                self.forget_ended();
                self.buckets.push((token.clone(), T::default()));
                self.buckets.len() - 1
            }
        };
        change(&mut self.buckets[at].1);
        true
    }

    pub fn take(&mut self, consent: Option<&Consent>) -> Option<T> {
        if !still_valid(consent) {
            self.forget_ended();
            return None;
        }
        let at = self
            .buckets
            .iter()
            .position(|(owner, _)| Some(owner) == consent)?;
        Some(self.buckets.remove(at).1)
    }

    pub fn clear(&mut self) {
        self.forget_ended();
    }

    fn forget_ended(&mut self) {
        if self.buckets.is_empty() {
            return;
        }
        let live = scope::live_periods();
        self.buckets.retain(|(owner, _)| live.contains(owner));
    }
}

pub fn native_consent(epoch: Option<&str>) -> Option<Consent> {
    epoch.and_then(Consent::from_epoch)
}

pub fn on_period_change(listener: impl Fn() + Send + Sync + 'static) {
    LISTENERS.lock().push(Arc::new(listener));
}

#[cfg(test)]
pub(crate) fn publish_period(sharing: bool, epoch: Option<&str>) -> bool {
    scope::here(|scope| publish_period_in(scope, sharing, epoch))
}

pub(crate) fn publish_period_in(scope: &Scope, sharing: bool, epoch: Option<&str>) -> bool {
    let epoch = epoch.filter(|epoch| sharing && !epoch.is_empty());
    if scope.period.read_recursive().as_ref().map(Consent::epoch) == epoch {
        return false;
    }
    let next = epoch.map(|epoch| Consent {
        epoch: Arc::from(epoch),
        scope: scope.id(),
    });
    let mut current = scope.period.write();
    let changed = *current != next;
    *current = next;
    if changed {
        scope
            .period_since_ms
            .store(engine_clock_ms(), std::sync::atomic::Ordering::SeqCst);
    }
    changed
}

pub fn engine_clock_ms() -> i64 {
    cfg_select! {
        target_os = "macos" => {
            let mut time = libc::timespec {
                tv_sec: 0,
                tv_nsec: 0,
            };
            let status = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut time) };
            if status != 0 {
                return i64::MAX;
            }
            time.tv_sec * 1_000 + time.tv_nsec / 1_000_000
        }
        _ => crate::ids::now_ms(),
    }
}

pub fn consent_for_engine_count(at: f64) -> Option<Consent> {
    scope::here(|scope| {
        let period = scope.period.read_recursive();
        let since = scope
            .period_since_ms
            .load(std::sync::atomic::Ordering::SeqCst);
        if at.floor() > since as f64 {
            period.clone()
        } else {
            None
        }
    })
}

pub(crate) fn notify_period_change() {
    let listeners: Vec<Listener> = LISTENERS.lock().clone();
    for listener in listeners {
        listener();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set_period(sharing: bool, epoch: Option<&str>) {
        if publish_period(sharing, epoch) {
            notify_period_change();
        }
    }

    #[test]
    fn saving_an_unchanged_choice_keeps_the_active_consent_for_frame_readers() {
        let _scope = crate::scope::isolated();
        assert!(publish_period(true, Some("swiping")));
        let first = try_consent_now().unwrap();
        assert!(!publish_period(true, Some("swiping")));
        let second = try_consent_now().unwrap();
        assert!(Arc::ptr_eq(&first.epoch, &second.epoch));
        assert!(publish_period(false, Some("swiping")));
        assert!(try_consent_now().is_none());
        assert!(!publish_period(true, Some("")));
        assert!(publish_period(true, Some("later")));
        assert!(!still_valid(Some(&first)));
    }

    #[test]
    fn a_count_that_lands_after_the_period_moves_on_is_never_taken_by_the_next_period() {
        let _serial = TEST_PERIOD.lock();
        let _scope = crate::scope::isolated();
        set_period(true, Some("tally-a"));
        let first = consent_now();
        let mut tally = PeriodTally::new(0u64);
        assert!(tally.count(first.as_ref(), |n| {
            set_period(true, Some("tally-b"));
            *n += 1;
        }));
        let second = consent_now();
        assert_eq!(tally.take(second.as_ref()), None);
        assert!(!tally.count(first.as_ref(), |n| *n += 1));
        assert!(tally.count(second.as_ref(), |n| *n += 2));
        assert_eq!(tally.take(second.as_ref()), Some(2));
        set_period(false, None);
    }

    #[test]
    fn a_stale_take_leaves_the_current_period_counts_alone() {
        let _serial = TEST_PERIOD.lock();
        let _scope = crate::scope::isolated();
        set_period(true, Some("stale-a"));
        let stale = consent_now();
        set_period(true, Some("stale-b"));
        let current = consent_now();
        let mut tally = PeriodTally::new(0u64);
        assert!(tally.count(current.as_ref(), |n| *n += 3));
        assert_eq!(tally.take(stale.as_ref()), None);
        assert_eq!(tally.take(None), None);
        assert_eq!(tally.take(current.as_ref()), Some(3));
        set_period(false, None);
    }

    #[test]
    fn two_scopes_counting_at_once_keep_their_own_counts() {
        let mut tally = PeriodTally::new(0u64);
        let _a = crate::scope::isolated();
        set_period(true, Some("bucket-a"));
        let a = consent_now();
        assert!(tally.count(a.as_ref(), |n| *n += 1));
        let (taken_b, mut tally) = std::thread::spawn(move || {
            let _b = crate::scope::isolated();
            set_period(true, Some("bucket-b"));
            let b = consent_now();
            assert!(tally.count(b.as_ref(), |n| *n += 5));
            tally.clear();
            (tally.take(b.as_ref()), tally)
        })
        .join()
        .unwrap();
        assert_eq!(taken_b, Some(5));
        tally.clear();
        assert!(tally.count(a.as_ref(), |n| *n += 1));
        assert_eq!(tally.take(a.as_ref()), Some(2));
        set_period(false, None);
    }
}
