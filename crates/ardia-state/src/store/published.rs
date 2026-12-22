use super::*;

#[derive(Clone)]
pub(super) struct Published {
    pub(super) state: Arc<BrowserState>,
    pub(super) revision: u64,
    pub(super) pin_revision: u64,
    pub(super) download_progress: u64,
}

pub(super) struct Publication {
    last: arc_swap::ArcSwap<Published>,
}

impl Publication {
    pub(super) fn new(state: BrowserState) -> Self {
        Publication {
            last: arc_swap::ArcSwap::from_pointee(Published {
                state: Arc::new(state),
                revision: 0,
                pin_revision: 0,
                download_progress: 0,
            }),
        }
    }

    pub(super) fn latest(&self) -> arc_swap::Guard<Arc<Published>> {
        #[cfg(test)]
        turns::step();
        self.last.load()
    }

    pub(super) fn publish(&self, next: &Arc<BrowserState>, changes: &ChangeSet) -> u64 {
        let before = self.latest();
        let revision = before.revision + 1;
        self.replace(Published {
            state: Arc::clone(next),
            revision,
            pin_revision: before.pin_revision + u64::from(pin_inputs_changed(&before.state, next)),
            download_progress: before.download_progress
                + u64::from(download_progress::only_progressed(changes)),
        });
        revision
    }

    fn replace(&self, next: Published) {
        #[cfg(test)]
        turns::step();
        self.last.store(Arc::new(next));
    }
}

fn pin_inputs_changed(before: &BrowserState, next: &BrowserState) -> bool {
    !Arc::ptr_eq(&before.windows, &next.windows)
        || !Arc::ptr_eq(&before.tabs, &next.tabs)
        || !Arc::ptr_eq(&before.groups, &next.groups)
        || !Arc::ptr_eq(&before.splits, &next.splits)
        || !Arc::ptr_eq(&before.profiles, &next.profiles)
        || !Arc::ptr_eq(&before.persisted, &next.persisted)
        || !Arc::ptr_eq(&before.settings, &next.settings)
        || !Arc::ptr_eq(&before.history, &next.history)
}

#[cfg(test)]
pub(super) mod turns {
    use parking_lot::{Condvar, Mutex};
    use std::cell::RefCell;
    use std::sync::Arc;

    thread_local! {
        static SEAT: RefCell<Option<Seat>> = const { RefCell::new(None) };
    }

    #[derive(Default)]
    struct Table {
        waiting: Vec<bool>,
        finished: Vec<bool>,
        granted: Option<usize>,
    }

    #[derive(Default)]
    struct Turns {
        table: Mutex<Table>,
        changed: Condvar,
    }

    struct Seat {
        turns: Arc<Turns>,
        index: usize,
    }

    impl Drop for Seat {
        fn drop(&mut self) {
            self.turns.table.lock().finished[self.index] = true;
            self.turns.changed.notify_all();
        }
    }

    pub(in crate::store) fn step() {
        SEAT.with_borrow(|seat| {
            let Some(Seat { turns, index }) = seat else {
                return;
            };
            let mut table = turns.table.lock();
            table.waiting[*index] = true;
            turns.changed.notify_all();
            while table.granted != Some(*index) {
                turns.changed.wait(&mut table);
            }
            table.granted = None;
            table.waiting[*index] = false;
        });
    }

    type Job = Box<dyn FnOnce() + Send>;

    fn run(jobs: Vec<Job>, planned: &[usize]) -> Vec<(usize, usize)> {
        let turns = Arc::new(Turns::default());
        {
            let mut table = turns.table.lock();
            table.waiting = vec![false; jobs.len()];
            table.finished = vec![false; jobs.len()];
        }
        let threads: Vec<_> = jobs
            .into_iter()
            .enumerate()
            .map(|(index, job)| {
                let seat = Seat {
                    turns: Arc::clone(&turns),
                    index,
                };
                std::thread::spawn(move || {
                    SEAT.set(Some(seat));
                    let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                    SEAT.set(None);
                    ended
                })
            })
            .collect();
        let mut taken = Vec::new();
        loop {
            let mut table = turns.table.lock();
            while table.granted.is_some()
                || (0..table.waiting.len()).any(|i| !table.waiting[i] && !table.finished[i])
            {
                turns.changed.wait(&mut table);
            }
            let ready: Vec<usize> = (0..table.waiting.len())
                .filter(|&i| table.waiting[i])
                .collect();
            if ready.is_empty() {
                break;
            }
            let choice = planned.get(taken.len()).copied().unwrap_or(0);
            table.granted = Some(ready[choice]);
            taken.push((choice, ready.len()));
            turns.changed.notify_all();
        }
        for thread in threads {
            if let Err(panic) = thread.join().unwrap() {
                std::panic::resume_unwind(panic);
            }
        }
        taken
    }

    pub(in crate::store) fn every_order(mut jobs: impl FnMut() -> Vec<Job>) -> usize {
        let mut planned = Vec::new();
        let mut orders = 0;
        loop {
            let mut taken = run(jobs(), &planned);
            orders += 1;
            while taken
                .pop_if(|(choice, ready)| *choice + 1 == *ready)
                .is_some()
            {}
            let Some((choice, _)) = taken.last_mut() else {
                return orders;
            };
            *choice += 1;
            planned = taken.into_iter().map(|(choice, _)| choice).collect();
        }
    }
}
