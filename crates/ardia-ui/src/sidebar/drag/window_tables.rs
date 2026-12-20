use std::borrow::Borrow;

pub(crate) const MAX_WINDOWS: usize = 16;

type Slot<W, K, V> = Option<((W, K, V), u64)>;

pub(crate) struct WindowTables<W, K, V, const CAP: usize = MAX_WINDOWS> {
    slots: [Slot<W, K, V>; CAP],
    uses: u64,
}

impl<W, K, V, const CAP: usize> Default for WindowTables<W, K, V, CAP> {
    fn default() -> Self {
        Self {
            slots: std::array::from_fn(|_| None),
            uses: 0,
        }
    }
}

impl<W, K: PartialEq, V, const CAP: usize> WindowTables<W, K, V, CAP> {
    fn slot<Q: PartialEq + ?Sized>(&self, window: &Q) -> Option<usize>
    where
        W: Borrow<Q>,
    {
        self.slots.iter().position(|slot| {
            slot.as_ref()
                .is_some_and(|((w, ..), _)| w.borrow() == window)
        })
    }

    fn next_use(&mut self) -> u64 {
        self.uses = self.uses.wrapping_add(1);
        self.uses
    }

    pub(crate) fn hit<Q: PartialEq + ?Sized>(&mut self, window: &Q, key: &K) -> Option<&V>
    where
        W: Borrow<Q>,
    {
        let at = self.slot(window)?;
        let used = self.next_use();
        let ((_, cached, tables), last_used) = self.slots[at].as_mut()?;
        if cached != key {
            return None;
        }
        *last_used = used;
        Some(tables)
    }

    pub(crate) fn last<Q: PartialEq + ?Sized>(&self, window: &Q) -> Option<&V>
    where
        W: Borrow<Q>,
    {
        let at = self.slot(window)?;
        self.slots[at].as_ref().map(|((.., tables), _)| tables)
    }

    pub(crate) fn store(&mut self, window: W, key: K, tables: V)
    where
        W: PartialEq,
    {
        let at = self
            .slot(&window)
            .or_else(|| self.slots.iter().position(Option::is_none))
            .or_else(|| {
                self.slots
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, slot)| slot.as_ref().map_or(0, |(_, used)| *used))
                    .map(|(at, _)| at)
            });
        let used = self.next_use();
        if let Some(at) = at {
            self.slots[at] = Some(((window, key, tables), used));
        }
    }

    pub(crate) fn retain(&mut self, mut keep: impl FnMut(&(W, K, V)) -> bool) {
        for slot in &mut self.slots {
            if slot.as_ref().is_some_and(|(held, _)| !keep(held)) {
                *slot = None;
            }
        }
    }

    #[cfg(any(kani, test))]
    pub(crate) fn slots(&self) -> impl Iterator<Item = &(W, K, V)> {
        self.slots.iter().flatten().map(|(held, _)| held)
    }
}

#[cfg(any(kani, test))]
#[derive(Clone, Copy, Debug)]
pub(crate) enum Step {
    Hit { window: u8, key: u8 },
    Store { window: u8, key: u8 },
    Forget { window: u8 },
}

#[cfg(kani)]
impl kani::Arbitrary for Step {
    fn any() -> Self {
        let window = kani::any::<u8>() % 3;
        let key = kani::any::<u8>() % 3;
        match kani::any::<u8>() % 3 {
            0 => Step::Hit { window, key },
            1 => Step::Store { window, key },
            _ => Step::Forget { window },
        }
    }
}

#[cfg(any(kani, test))]
pub(crate) fn check_steps(steps: &[Step]) {
    const CAP: usize = 2;
    let mut cache: WindowTables<u8, u8, (u8, u8, usize), CAP> = WindowTables::default();
    let mut latest: [Option<(u8, usize)>; 3] = [None; 3];
    let mut stored = 0usize;
    for step in steps {
        match *step {
            Step::Hit { window, key } => {
                let found = cache.hit(&window, &key).copied();
                if let Some((w, k, at)) = found {
                    assert_eq!((w, k), (window, key));
                    assert_eq!(latest[usize::from(window)], Some((key, at)));
                }
            }
            Step::Store { window, key } => {
                stored += 1;
                cache.store(window, key, (window, key, stored));
                latest[usize::from(window)] = Some((key, stored));
                assert_eq!(cache.last(&window), Some(&(window, key, stored)));
                for older in 0..key {
                    assert!(cache.hit(&window, &older).is_none());
                }
            }
            Step::Forget { window } => {
                cache.retain(|(w, ..)| *w != window);
                latest[usize::from(window)] = None;
                assert!(cache.last(&window).is_none());
            }
        }
        assert!(cache.slots().count() <= CAP);
        for window in 0..3u8 {
            assert!(cache.slots().filter(|(w, ..)| *w == window).count() <= 1);
        }
        for (w, k, (tw, tk, at)) in cache.slots() {
            assert_eq!((w, k), (tw, tk));
            assert_eq!(latest[usize::from(*w)], Some((*k, *at)));
        }
    }
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(5)]
fn drop_tables_stay_bounded_and_fresh() {
    let steps: [Step; 4] = kani::any();
    check_steps(&steps);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn every_step() -> Vec<Step> {
        let mut out = Vec::new();
        for window in 0..3 {
            out.push(Step::Forget { window });
            for key in 0..3 {
                out.push(Step::Hit { window, key });
                out.push(Step::Store { window, key });
            }
        }
        out
    }

    #[test]
    fn every_four_step_trace_stays_bounded_and_never_serves_an_older_key() {
        let steps = every_step();
        let mut traces = 0usize;
        for a in &steps {
            for b in &steps {
                for c in &steps {
                    for d in &steps {
                        check_steps(&[*a, *b, *c, *d]);
                        traces += 1;
                    }
                }
            }
        }
        assert_eq!(traces, steps.len().pow(4));
    }

    #[test]
    fn a_newer_structural_key_misses_and_other_windows_keep_their_tables() {
        let mut cache: WindowTables<String, u64, &str> = WindowTables::default();
        cache.store("a".to_owned(), 1, "a1");
        cache.store("b".to_owned(), 7, "b7");
        assert_eq!(cache.hit("a", &1), Some(&"a1"));
        assert_eq!(cache.hit("b", &7), Some(&"b7"));
        assert!(cache.hit("a", &2).is_none());
        assert_eq!(cache.last("a"), Some(&"a1"));
        for n in 0..(MAX_WINDOWS as u64 * 2) {
            cache.store(format!("w{n}"), n, "w");
            assert!(cache.slots().count() <= MAX_WINDOWS);
        }
        assert!(cache.last("a").is_none());
    }
}
