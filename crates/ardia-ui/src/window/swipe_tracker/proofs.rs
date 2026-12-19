use super::*;

struct Page;

impl SwipeLookup for Page {
    fn begin(&mut self) -> Option<SwipeBegin> {
        Some(SwipeBegin {
            window: WindowId::default(),
            tab: TabId::default(),
            page: Some(7),
        })
    }
    fn system_swipe(&self) -> bool {
        true
    }
    fn take_swipes(&mut self, _: u64) -> bool {
        true
    }
    fn availability(&self, _: &WindowId, _: &TabId) -> Availability {
        Availability {
            back: true,
            forward: true,
            allows_vertical: false,
        }
    }
}

fn flick(consumed: bool, allowed: bool, early: bool, interrupt: u8, forward: bool) {
    let mut tracker = SwipeTracker::default();
    let input = |phase, dx| ScrollInput {
        phase,
        momentum: ScrollPhase::None,
        dx,
        dy: 0.0,
        precise: true,
        time: 0.0,
    };
    let dx = if forward { -100.0 } else { 100.0 };
    tracker.scroll(input(ScrollPhase::Began, 0.0), &mut Page);
    tracker.scroll(input(ScrollPhase::Changed, dx), &mut Page);
    tracker.scroll(input(ScrollPhase::Ended, 0.0), &mut Page);
    match interrupt {
        0 => (),
        1 => {
            tracker.discrete(dx, &mut Page);
        }
        2 => {
            tracker.scroll(input(ScrollPhase::MayBegin, 0.0), &mut Page);
        }
        3 => {
            tracker.scroll(input(ScrollPhase::Began, 0.0), &mut Page);
        }
        4 => {
            tracker.scroll(input(ScrollPhase::Cancelled, 0.0), &mut Page);
        }
        5 => {
            assert!(tracker.forget(&WindowId::default()));
        }
        _ => {
            tracker.scroll(input(ScrollPhase::None, 1.0), &mut Page);
        }
    }
    tracker.renderer_acked(7, true, false);
    assert!(tracker.settle(&mut Page).is_empty());
    if early {
        tracker.renderer_overscrolled(7, allowed);
    } else {
        tracker.renderer_acked(7, false, consumed);
    }
    assert!(tracker.settle(&mut Page).is_empty());
    if early {
        tracker.renderer_acked(7, false, consumed);
    } else {
        tracker.renderer_overscrolled(7, allowed);
    }
    let events = tracker.settle(&mut Page);
    if interrupt == 0 && allowed && !consumed {
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].1.phase, SwipePhase::Began);
        assert_eq!(events[1].1.phase, SwipePhase::Ended);
        assert_eq!(events[1].1.direction == HistoryDirection::Forward, forward);
    } else {
        assert!(events.is_empty());
    }
    assert!(tracker.settle(&mut Page).is_empty());
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(8)]
fn released_page_flick() {
    flick(
        kani::any(),
        kani::any(),
        kani::any(),
        kani::any(),
        kani::any(),
    );
}

#[test]
fn all_late_answers() {
    for bits in 0..16 {
        for interrupt in 0..7 {
            flick(
                bits & 1 != 0,
                bits & 2 != 0,
                bits & 4 != 0,
                interrupt,
                bits & 8 != 0,
            );
        }
    }
}

fn interrupted(dx: f32, dy: f32) {
    let mut tracker = SwipeTracker::default();
    let input = |phase, dx, dy| ScrollInput {
        phase,
        momentum: ScrollPhase::None,
        dx,
        dy,
        precise: true,
        time: 0.0,
    };
    tracker.scroll(input(ScrollPhase::Began, 0.0, 0.0), &mut Page);
    tracker.renderer_acked(7, true, false);
    tracker.renderer_acked(7, false, false);
    tracker.renderer_overscrolled(7, true);
    assert!(tracker.settle(&mut Page).is_empty());
    let movement = tracker.scroll(input(ScrollPhase::Changed, dx, dy), &mut Page);
    tracker.scroll(input(ScrollPhase::MayBegin, 0.0, 0.0), &mut Page);
    let cancelled = tracker.take_dropped();
    assert_eq!(movement.emitted.is_some(), cancelled.is_some());
    if let Some((window, swipe)) = cancelled {
        assert_eq!(swipe.phase, SwipePhase::Cancelled);
        assert_eq!(window, WindowId::default());
    }
    assert!(!tracker.tracking());
    assert!(tracker.take_dropped().is_none());
    assert!(tracker.settle(&mut Page).is_empty());
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(5)]
fn dropped_end() {
    interrupted(f32::from(kani::any::<i8>()), f32::from(kani::any::<i8>()));
}

#[test]
fn all_interrupted_movements() {
    for dx in i8::MIN..=i8::MAX {
        for dy in i8::MIN..=i8::MAX {
            interrupted(f32::from(dx), f32::from(dy));
        }
    }
}
