use super::TouchPhase;

pub(super) fn resolve(
    horizontal: &mut Option<bool>,
    phase: TouchPhase,
    dx: f32,
    dy: f32,
) -> (bool, bool) {
    if phase == TouchPhase::Cancelled {
        return (false, true);
    }
    if horizontal.is_none() && (dx != 0.0 || dy != 0.0) {
        *horizontal = Some(dx.abs() > dy.abs());
    }
    (*horizontal == Some(true), phase == TouchPhase::Ended)
}

#[cfg(any(test, kani))]
fn check(first: bool, reverse: bool, cancelled: bool) {
    let mut horizontal = None;
    let dx = if first { 100.0 } else { 0.0 };
    resolve(&mut horizontal, TouchPhase::Started, dx, 1.0);
    resolve(
        &mut horizontal,
        TouchPhase::Moved,
        if reverse { -120.0 } else { 120.0 },
        0.0,
    );
    let end = if cancelled {
        TouchPhase::Cancelled
    } else {
        TouchPhase::Ended
    };
    let (page, finished) = resolve(&mut horizontal, end, 0.0, 0.0);
    assert!(finished);
    assert_eq!(page, first && !cancelled);
}

#[cfg(kani)]
#[kani::proof]
fn profile_lift() {
    check(kani::any(), kani::any(), kani::any());
}

#[test]
fn all_profile_lifts() {
    for bits in 0..8 {
        check(bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
    }
}
