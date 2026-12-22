#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThreadRole {
    Interactive,
    Utility,
}

impl ThreadRole {
    pub fn apply(self) -> bool {
        self.try_apply().is_ok()
    }

    pub fn try_apply(self) -> std::io::Result<()> {
        crate::native::set_thread_role(self)
    }
}

pub fn background<T>(work: impl FnOnce() -> T) -> impl FnOnce() -> T {
    move || {
        ThreadRole::Utility.apply();
        work()
    }
}

pub fn drained<T>(work: impl FnOnce() -> T) -> T {
    crate::native::drained(work)
}

pub fn sample_interactively<T>(sample: impl FnOnce() -> T) -> Option<T> {
    with_sample_priority(ThreadRole::apply, sample)
}

fn with_sample_priority<T>(
    mut apply: impl FnMut(ThreadRole) -> bool,
    sample: impl FnOnce() -> T,
) -> Option<T> {
    if !apply(ThreadRole::Interactive) {
        return None;
    }
    struct Restore<F: FnMut(ThreadRole) -> bool>(F);
    impl<F: FnMut(ThreadRole) -> bool> Drop for Restore<F> {
        fn drop(&mut self) {
            (self.0)(ThreadRole::Utility);
        }
    }
    let _restore = Restore(apply);
    Some(sample())
}

#[cfg(any(test, kani))]
fn verify_sample_priority(granted: bool, captured: bool) {
    use std::cell::Cell;
    let role = Cell::new(ThreadRole::Utility);
    let mut transitions = 0;
    let result = with_sample_priority(
        |next| {
            transitions += 1;
            if next == ThreadRole::Interactive && !granted {
                return false;
            }
            assert_ne!(role.replace(next), next);
            true
        },
        || {
            assert_eq!(role.get(), ThreadRole::Interactive);
            captured
        },
    );
    assert_eq!(result, granted.then_some(captured));
    assert_eq!(transitions, if granted { 2 } else { 1 });
    assert_eq!(role.get(), ThreadRole::Utility);
}

#[cfg(kani)]
#[kani::proof]
fn sampler_never_suspends_at_utility_priority() {
    verify_sample_priority(kani::any(), kani::any());
}

#[test]
fn sampling_requires_elevation_and_always_releases_it() {
    for granted in [false, true] {
        for captured in [false, true] {
            verify_sample_priority(granted, captured);
        }
    }
}
