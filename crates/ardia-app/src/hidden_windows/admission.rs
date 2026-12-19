#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Purpose {
    Offscreen,
    Blocker,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Admission<W> {
    Wait,
    Reuse(W),
    Create,
}

pub(super) fn usable<P: Eq>(owner: (P, Purpose), wanted: (P, Purpose), closing: bool) -> bool {
    !closing && owner == wanted
}

pub(super) fn swipe_active(
    settling: bool,
    sample: impl FnOnce(),
    active: impl FnOnce() -> bool,
) -> bool {
    if settling {
        sample();
    }
    active()
}

pub(super) fn defer_creation(was_swiping: &mut bool, swiping: bool) -> bool {
    std::mem::replace(was_swiping, swiping) || swiping
}

pub(super) fn admit<P: Copy, W>(
    creating: &mut Option<P>,
    profile: P,
    existing: Option<W>,
    defer: bool,
) -> Admission<W> {
    if creating.is_some() {
        return Admission::Wait;
    }
    if let Some(window) = existing {
        return Admission::Reuse(window);
    }
    if defer {
        return Admission::Wait;
    }
    *creating = Some(profile);
    Admission::Create
}

pub(crate) fn finish_hold<P: Eq>(held: &mut Option<P>, profile: P, loaded: bool) -> bool {
    held.take_if(|owner| *owner == profile).is_some() && loaded
}

#[cfg(any(test, kani))]
fn check(events: [u8; 5]) {
    let mut creating = None;
    let mut held = Some(false);
    let mut creating_blocker = false;
    let mut loaded = true;
    let mut swiping = false;
    let mut was_swiping = false;
    let mut ready = false;
    let mut released = false;
    for event in events {
        match event {
            0 => swiping = true,
            1 => swiping = false,
            2 => {
                loaded = false;
                ready = false;
            }
            3 => {
                ready |= creating.take() == Some(false) && loaded && creating_blocker;
            }
            4 | 8 | 9 => {
                let other = event == 8;
                let failed = event == 9;
                if ready || other || failed || !loaded {
                    let release = finish_hold(&mut held, other, loaded);
                    assert!(release == (loaded && !other && !released));
                    if release {
                        assert!(ready || failed);
                        released = true;
                    }
                }
            }
            _ => {
                let other = event == 5;
                let purpose = if event == 6 {
                    Purpose::Offscreen
                } else {
                    Purpose::Blocker
                };
                let available = usable((false, Purpose::Blocker), (other, purpose), !loaded);
                let before = creating;
                let settling = was_swiping;
                match admit(
                    &mut creating,
                    other,
                    (ready && available).then_some(()),
                    defer_creation(&mut was_swiping, swiping),
                ) {
                    Admission::Wait => {
                        assert!(before.is_some() || swiping || settling);
                        assert!(creating == before);
                    }
                    Admission::Reuse(()) => {
                        assert!(loaded && !other && purpose == Purpose::Blocker && ready);
                        assert!(before.is_none());
                    }
                    Admission::Create => {
                        assert!(!swiping && !settling && before.is_none());
                        assert!(creating == Some(other));
                        creating_blocker = purpose == Purpose::Blocker;
                    }
                }
            }
        }
        assert!(!loaded || held.is_some() != released);
    }
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(6)]
fn swipes_and_navigation() {
    check(kani::any());
}

#[cfg(kani)]
#[kani::proof]
fn only_the_owner_can_resume_after_settling() {
    let owner: u64 = kani::any();
    let request: u64 = kani::any();
    let closing: bool = kani::any();
    let reusable = usable(
        (owner, Purpose::Blocker),
        (request, Purpose::Blocker),
        closing,
    );
    let mut creating = None;
    let mut was_swiping = false;
    let during = admit(
        &mut creating,
        request,
        reusable.then_some(owner),
        defer_creation(&mut was_swiping, true),
    );
    assert!(creating.is_none());
    if request == owner && !closing {
        assert!(during == Admission::Reuse(request));
    } else {
        assert!(during == Admission::Wait);
        let settling = admit(
            &mut creating,
            request,
            None::<u64>,
            defer_creation(&mut was_swiping, false),
        );
        assert!(settling == Admission::Wait && creating.is_none());
        let resumed = admit(
            &mut creating,
            request,
            None::<u64>,
            defer_creation(&mut was_swiping, false),
        );
        assert!(resumed == Admission::Create && creating == Some(request));
        assert!(admit(&mut creating, owner, Some(owner), false) == Admission::Wait);
    }
    let mut held = Some(owner);
    assert!(finish_hold(&mut held, request, !closing) == (request == owner && !closing));
    assert!(finish_hold(&mut held, owner, !closing) == (request != owner && !closing));
}

#[test]
fn every_five_step_admission_sequence() {
    for mut code in 0..10usize.pow(5) {
        check(std::array::from_fn(|_| {
            let event = (code % 10) as u8;
            code /= 10;
            event
        }));
    }
}

#[cfg(any(test, kani))]
fn check_suspended_pager(suspended: bool, held: bool, finished: bool) {
    let cached = std::cell::Cell::new(suspended || !finished);
    let observe = || {
        swipe_active(
            cached.get(),
            || cached.set(!finished),
            || held || cached.get(),
        )
    };
    let mut creating = None;
    let mut was_swiping = true;
    for _ in 0..2 {
        let defer = defer_creation(&mut was_swiping, observe());
        let result = admit(&mut creating, 1u8, None::<u8>, defer);
        assert!(result != Admission::Create || (finished && !held));
    }
    assert!(creating.is_some() == (finished && !held));
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(3)]
fn settling_does_not_require_a_render() {
    check_suspended_pager(kani::any(), kani::any(), kani::any());
}

#[test]
fn a_suspended_pager_does_not_starve_cold_profiles() {
    for flags in 0..8 {
        check_suspended_pager(flags & 1 != 0, flags & 2 != 0, flags & 4 != 0);
    }
}
