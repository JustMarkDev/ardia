#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameWaits {
    pub pre_draw_us: u64,
    pub between_frames_us: u64,
}

pub fn attribute(gap_us: u64, work_us: u64, previous_end_us: u64, start_us: u64) -> FrameWaits {
    let pre_draw_us = gap_us.saturating_sub(work_us);
    FrameWaits {
        pre_draw_us,
        between_frames_us: start_us.saturating_sub(previous_end_us).min(pre_draw_us),
    }
}

pub fn of_ns(gap_us: u64, work_ns: u64, previous_end_ns: u64, start_ns: u64) -> FrameWaits {
    attribute(
        gap_us,
        work_ns / 1_000,
        previous_end_ns / 1_000,
        start_ns / 1_000,
    )
}

#[cfg(any(test, kani))]
fn check(gap_us: u64, work_us: u64, previous_end_us: u64, start_us: u64) {
    let waits = attribute(gap_us, work_us, previous_end_us, start_us);
    assert!(waits.pre_draw_us <= gap_us);
    assert_eq!(waits.pre_draw_us + work_us.min(gap_us), gap_us);
    assert!(waits.between_frames_us <= waits.pre_draw_us);
    if start_us <= previous_end_us {
        assert_eq!(waits.between_frames_us, 0);
    } else if start_us - previous_end_us <= waits.pre_draw_us {
        assert_eq!(waits.between_frames_us, start_us - previous_end_us);
    }
}

#[cfg(kani)]
#[kani::proof]
fn frame_wait_attribution() {
    check(kani::any(), kani::any(), kani::any(), kani::any());
}

#[test]
fn every_edge_attributes_waits_without_wrapping() {
    let edges = [
        0,
        1,
        999,
        1_000,
        8_333,
        9_440,
        u64::MAX / 2,
        u64::MAX - 1,
        u64::MAX,
    ];
    for gap in edges {
        for work in edges {
            for previous_end in edges {
                for start in edges {
                    check(gap, work, previous_end, start);
                }
            }
        }
    }
}

#[test]
fn a_stalled_main_thread_shows_up_as_a_wait_before_the_draw() {
    assert_eq!(
        attribute(25_000, 9_440, 1_000_000, 1_014_000),
        FrameWaits {
            pre_draw_us: 15_560,
            between_frames_us: 14_000,
        }
    );
    assert_eq!(
        attribute(16_667, 16_667, 1_000_000, 1_000_000),
        FrameWaits::default()
    );
}
