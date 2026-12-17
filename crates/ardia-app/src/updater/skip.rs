use super::staged_copies;
use std::cell::RefCell;

thread_local! {
    static SKIP_PROBE: RefCell<Option<SkipProbe>> = const { RefCell::new(None) };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ProbeStatus {
    Pending,
    Present,
    Absent,
    Unreadable,
}

struct ProbeState {
    status: ProbeStatus,
    running: bool,
}

struct SkipProbe {
    build: String,
    target: staged_copies::ProbeTarget,
    state: std::sync::Arc<(parking_lot::Mutex<ProbeState>, parking_lot::Condvar)>,
}

impl SkipProbe {
    fn new(build: String) -> Self {
        let probe = Self {
            build,
            target: staged_copies::capture_target(),
            state: std::sync::Arc::new((
                parking_lot::Mutex::new(ProbeState {
                    status: ProbeStatus::Pending,
                    running: false,
                }),
                parking_lot::Condvar::new(),
            )),
        };
        probe.start();
        probe
    }

    fn start(&self) {
        {
            let mut state = self.state.0.lock();
            if state.running {
                return;
            }
            state.running = true;
        }
        let target = self.target.clone();
        let build = self.build.clone();
        let shared = self.state.clone();
        let carried = crate::counted::carried();
        let spawned = std::thread::Builder::new()
            .name("ardia-updater-skip-probe".into())
            .spawn(move || {
                let _counting = carried.enter();
                let outcome = staged_copies::probe(&target, &build);
                let mut state = shared.0.lock();
                state.status = outcome;
                state.running = false;
                shared.1.notify_all();
            });
        if spawned.is_err() {
            let mut state = self.state.0.lock();
            state.status = ProbeStatus::Present;
            state.running = false;
            self.state.1.notify_all();
        }
    }
}

pub(super) fn mark_skip_sent(build: String) {
    SKIP_PROBE.with(|slot| *slot.borrow_mut() = Some(SkipProbe::new(build)));
}

pub(super) fn clear_skip_sent(other_than: Option<&str>) {
    SKIP_PROBE.with(|slot| {
        let mut slot = slot.borrow_mut();
        let clear = match (slot.as_ref(), other_than) {
            (Some(_), None) => true,
            (Some(probe), Some(build)) => probe.build != build,
            (None, _) => false,
        };
        if clear {
            *slot = None;
        }
    });
}

pub(super) fn skip_unconfirmed() -> bool {
    enum Step {
        None,
        Clear,
        Hold,
    }
    let step = SKIP_PROBE.with(|slot| {
        let slot = slot.borrow();
        let Some(probe) = slot.as_ref() else {
            return Step::None;
        };
        let (status, running) = {
            let state = probe.state.0.lock();
            (state.status, state.running)
        };
        match status {
            ProbeStatus::Absent => Step::Clear,
            ProbeStatus::Unreadable | ProbeStatus::Pending => Step::Hold,
            ProbeStatus::Present => {
                if !running {
                    probe.start();
                }
                Step::Hold
            }
        }
    });
    match step {
        Step::None => false,
        Step::Clear => {
            clear_skip_sent(None);
            false
        }
        Step::Hold => true,
    }
}

#[cfg(test)]
pub fn wait_for_skip_probe_for_test() {
    let shared = SKIP_PROBE.with(|slot| slot.borrow().as_ref().map(|probe| probe.state.clone()));
    let Some(shared) = shared else {
        return;
    };
    let mut state = shared.0.lock();
    while state.running {
        shared.1.wait(&mut state);
    }
}

#[cfg(test)]
pub fn recheck_skip_probe_for_test() {
    wait_for_skip_probe_for_test();
    let shared = SKIP_PROBE.with(|slot| {
        let slot = slot.borrow();
        let probe = slot.as_ref()?;
        probe.start();
        Some(probe.state.clone())
    });
    let Some(shared) = shared else {
        return;
    };
    let mut state = shared.0.lock();
    while state.running {
        shared.1.wait(&mut state);
    }
}
