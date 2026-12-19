use crate::swipe_pager::{Phase, release_target};

pub(super) fn target(
    phase: Phase,
    position: f32,
    velocity: f32,
    home: usize,
    pages: usize,
) -> usize {
    if phase == Phase::Cancelled {
        home.min(pages.saturating_sub(1))
    } else {
        release_target(position, velocity, home, pages)
    }
}

#[cfg(any(test, kani))]
fn check(home: usize, pages: usize, cancel: bool, direction: bool) {
    let phase = if cancel {
        Phase::Cancelled
    } else {
        Phase::Ended
    };
    let velocity = if direction { 8.0 } else { -8.0 };
    let at = target(phase, home as f32, velocity, home, pages);
    assert!(at < pages);
    let start = home.min(pages - 1);
    assert!(at.abs_diff(start) <= 1);
    if cancel {
        assert_eq!(at, start);
    } else if direction {
        assert!(at >= start);
    } else {
        assert!(at <= start);
    }
}

#[cfg(kani)]
#[kani::proof]
fn landing_after_profile_removal() {
    check(
        (kani::any::<u8>() & 3) as usize,
        2 + (kani::any::<u8>() & 3) as usize,
        kani::any(),
        kani::any(),
    );
}

#[test]
fn all_landings() {
    for home in 0..5 {
        for pages in 2..=5 {
            for cancel in [false, true] {
                for direction in [false, true] {
                    check(home, pages, cancel, direction);
                }
            }
        }
    }
}
