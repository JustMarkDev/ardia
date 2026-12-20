use std::cell::RefCell;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use parking_lot::{Mutex, RwLock};

use crate::client::Client;
use crate::consent::Consent;

static NEXT: AtomicU64 = AtomicU64::new(1);
static PROCESS: Scope = Scope::new(0);
static LIVE: Mutex<Vec<Weak<Scope>>> = Mutex::new(Vec::new());

thread_local! {
    static ENTERED: RefCell<Option<Arc<Scope>>> = const { RefCell::new(None) };
}

pub struct Scope {
    id: u64,
    pub(crate) period: RwLock<Option<Consent>>,
    pub(crate) period_since_ms: AtomicI64,
    pub(crate) client: RwLock<Option<Arc<Client>>>,
    pub(crate) journeys: Mutex<Option<crate::journeys::Book>>,
}

impl Scope {
    const fn new(id: u64) -> Self {
        Scope {
            id,
            period: RwLock::new(None),
            period_since_ms: AtomicI64::new(0),
            client: RwLock::new(None),
            journeys: Mutex::new(None),
        }
    }

    pub(crate) fn id(&self) -> u64 {
        self.id
    }
}

#[derive(Clone, Default)]
pub struct Carried(Option<Arc<Scope>>);

impl Carried {
    pub fn here() -> Self {
        Carried(
            ENTERED
                .try_with(|entered| entered.borrow().clone())
                .ok()
                .flatten(),
        )
    }

    pub fn run<R>(&self, job: impl FnOnce() -> R) -> R {
        let _entered = self.enter();
        job()
    }

    pub(crate) fn start_utility(self, name: &str, job: impl FnOnce() + Send + 'static) {
        let _ = std::thread::Builder::new().name(name.into()).spawn(
            ardia_platform::scheduling::background(move || self.run(job)),
        );
    }

    fn enter(&self) -> Entered {
        Entered {
            previous: ENTERED
                .try_with(|entered| entered.replace(self.0.clone()))
                .ok()
                .flatten(),
        }
    }

    pub(crate) fn with<R>(&self, run: impl FnOnce(&Scope) -> R) -> R {
        match &self.0 {
            Some(scope) => run(scope),
            None => run(&PROCESS),
        }
    }
}

#[must_use = "the telemetry scope ends when this guard drops"]
pub struct Entered {
    previous: Option<Arc<Scope>>,
}

impl Drop for Entered {
    fn drop(&mut self) {
        let previous = self.previous.take();
        let _ = ENTERED.try_with(|entered| *entered.borrow_mut() = previous);
    }
}

pub fn isolated() -> Entered {
    let scope = Arc::new(Scope::new(NEXT.fetch_add(1, Ordering::Relaxed)));
    {
        let mut live = LIVE.lock();
        live.retain(|scope| scope.strong_count() > 0);
        live.push(Arc::downgrade(&scope));
    }
    Carried(Some(scope)).enter()
}

pub(crate) fn here<R>(run: impl FnOnce(&Scope) -> R) -> R {
    let entered = ENTERED
        .try_with(|entered| entered.borrow().clone())
        .ok()
        .flatten();
    match entered {
        Some(scope) => run(&scope),
        None => run(&PROCESS),
    }
}

pub(crate) fn live_periods() -> Vec<Consent> {
    let mut periods: Vec<Consent> = PROCESS.period.read_recursive().iter().cloned().collect();
    let live: Vec<Arc<Scope>> = LIVE.lock().iter().filter_map(Weak::upgrade).collect();
    for scope in live {
        periods.extend(scope.period.read_recursive().iter().cloned());
    }
    periods
}

#[cfg(test)]
pub(crate) fn entered_destroyed_for_test() -> bool {
    ENTERED.try_with(|_| ()).is_err()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_isolated_scope_has_its_own_period_and_threads_join_only_when_carried() {
        let _outer = isolated();
        assert!(crate::consent::publish_period(true, Some("scope-outer")));
        let outer = crate::consent_now();
        assert!(outer.is_some());
        {
            let _inner = isolated();
            assert_eq!(crate::consent_now(), None);
            assert!(!crate::still_valid(outer.as_ref()));
        }
        assert_eq!(crate::consent_now(), outer);
        let uncarried = std::thread::spawn(crate::consent_now).join().unwrap();
        assert_ne!(uncarried, outer);
        let carried = Carried::here();
        let seen = std::thread::spawn(move || carried.run(crate::consent_now))
            .join()
            .unwrap();
        assert_eq!(seen, outer);
        assert!(live_periods().contains(outer.as_ref().unwrap()));
        crate::consent::publish_period(false, None);
    }
}
