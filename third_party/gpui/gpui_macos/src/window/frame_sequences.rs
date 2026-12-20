use super::commit_request::{BeforeWaiting, CommitRequest};
use crate::display_link::FrameDemand;
use std::time::Duration;

pub(super) fn check(events: [u8; 4]) {
    #[cfg(kani)]
    let now = Duration::ZERO;
    #[cfg(not(kani))]
    let now = std::time::Instant::now();
    let wait = Duration::from_micros(31_250);
    let demand = FrameDemand::default();
    let mut commit = CommitRequest::default();
    let mut attached = true;
    let mut visible = true;
    let mut paused = true;
    let mut resize = false;
    let mut parked = false;
    let mut owed = false;
    for event in events {
        match event {
            0 => {
                owed = true;
                commit.request();
                if demand.request() && attached {
                    paused = false;
                }
            }
            1 if visible && !parked && commit.is_pending() => {
                if attached && demand.has_follow_up(paused) && !resize {
                    assert!(!paused);
                    commit.yield_to_link(now, 1.0 / 64.0);
                    assert_eq!(
                        commit.before_waiting(false, now),
                        BeforeWaiting::YieldFor(wait)
                    );
                    assert!(commit.is_pending());
                    commit.yield_to_link(now + wait, 1.0 / 64.0);
                    assert_eq!(
                        commit.before_waiting(false, now + wait),
                        BeforeWaiting::Commit
                    );
                    assert_eq!(commit.take_for_layer(false), owed);
                    assert!(commit.link_deadline().is_none());
                    owed = false;
                } else {
                    assert_eq!(commit.take_for_layer(false), owed);
                    owed = false;
                }
            }
            2..=4 if attached && !paused && visible && !parked => {
                demand.take();
                let requested = commit.take();
                let drew = event != 3;
                if drew {
                    demand.request();
                    owed = false;
                }
                paused = demand.end_update(drew);
                commit.after_link_frame(requested && !drew, false, paused);
            }
            5 => {
                visible = !visible;
                attached = visible;
                demand.reset_link();
                paused = !demand.pending();
            }
            6 => {
                attached = false;
                demand.reset_link();
            }
            7 => parked = !parked,
            8 => resize = !resize,
            9 => {
                demand.reset_link();
                if demand.request() && attached {
                    paused = false;
                }
            }
            10 => paused = true,
            11 => {
                commit.display();
            }
            _ => {
                assert!(!commit.take_for_layer(true));
            }
        }
        assert_eq!(commit.requested(), owed);
        assert!(!owed || commit.is_pending());
    }
}

#[test]
fn all_frame_sequences() {
    const EVENTS: usize = 13;
    for mut code in 0..EVENTS.pow(4) {
        check(std::array::from_fn(|_| {
            let event = (code % EVENTS) as u8;
            code /= EVENTS;
            event
        }));
    }
}

pub(super) fn acquisition(resize: bool, driver: bool, pending: bool, failures: u32) {
    use super::drawable_budget::{PRESENT_RETRIES, frame_drawable_wait};
    let wait = frame_drawable_wait(resize, driver);
    assert_eq!(wait.as_micros(), if driver && resize { 0 } else { 1500 });
    let mut commit = CommitRequest::default();
    commit.request();
    assert_eq!(commit.take_for_layer(pending), !pending);
    assert_eq!(commit.is_pending(), pending);
    assert_eq!(commit.requested(), pending);
    assert_eq!(commit.hand_off_to_next_frame(), pending);
    assert!(!commit.is_pending());
    assert_eq!(commit.take(), pending);
    commit.retry_after_acquisition(pending, failures);
    assert_eq!(commit.requested(), pending && failures < PRESENT_RETRIES);
}

#[test]
fn all_acquisition_boundaries() {
    for bits in 0..8 {
        for failures in [0, 1, 2, 3, 4, u32::MAX] {
            acquisition(bits & 1 != 0, bits & 2 != 0, bits & 4 != 0, failures);
        }
    }
}
