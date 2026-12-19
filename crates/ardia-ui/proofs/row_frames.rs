pub(crate) mod ardia_state {
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct TabId(pub u8);

    impl TabId {
        pub fn as_str(&self) -> &str {
            match self.0 {
                0 => "a",
                1 => "~group:g",
                _ => "~group:h",
            }
        }
    }

    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct GroupId(pub u8);

    impl GroupId {
        pub fn as_str(&self) -> &str {
            match self.0 {
                0 => "g",
                _ => "h",
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum DropSpot {
    BeforeRow(ardia_state::TabId),
    AfterRow(ardia_state::TabId),
    RowsEnd,
    PinnedEnd,
    Tile(usize),
}

mod frames {
    use super::ardia_state;
    include!("../src/sidebar/drag_motion/row_frames.rs");
}

use ardia_state::{GroupId, TabId};
use frames::{Lane, Metrics, RowFrame, ShownTops, group_tail};

const ROWS: usize = 3;

fn rescanned_moves(
    frame: &RowFrame,
    frames: &[RowFrame],
    source: Option<&RowFrame>,
    gap: Option<&DropSpot>,
) -> (bool, bool) {
    let anchor = |tab: &TabId| frames.iter().find(|f| &f.tab == tab).map(|f| f.top);
    let opened = match gap {
        Some(DropSpot::BeforeRow(t)) => anchor(t).is_some_and(|top| top <= frame.top),
        Some(DropSpot::AfterRow(t)) => group_tail(frames, t).is_some_and(|f| f.top < frame.top),
        Some(DropSpot::PinnedEnd) => !frame.pinned_section,
        _ => false,
    };
    let lifted = gap.is_some() && source.is_some_and(|s| s.top < frame.top);
    (opened, lifted)
}

fn last_with_tab<'a>(frames: &'a [RowFrame], tab: &TabId) -> Option<&'a RowFrame> {
    frames.iter().rev().find(|f| &f.tab == tab)
}

fn any_tab() -> TabId {
    TabId(kani::any_where(|t: &u8| *t < 3))
}

fn any_frame() -> RowFrame {
    let grouped: bool = kani::any();
    RowFrame {
        hidden_folder: None,
        tab: any_tab(),
        top: kani::any(),
        left: 0.0,
        width: 0.0,
        lane: Lane {
            pinned: false,
            group: grouped.then(|| GroupId(kani::any_where(|g: &u8| *g < 2))),
        },
        pinned_section: kani::any(),
        splits: false,
        panes: 1,
        open_group: false,
    }
}

fn any_gap() -> Option<DropSpot> {
    match kani::any_where(|k: &u8| *k < 6) {
        0 => None,
        1 => Some(DropSpot::BeforeRow(any_tab())),
        2 => Some(DropSpot::AfterRow(any_tab())),
        3 => Some(DropSpot::PinnedEnd),
        4 => Some(DropSpot::RowsEnd),
        _ => Some(DropSpot::Tile(0)),
    }
}

fn any_rows() -> ([RowFrame; ROWS], usize) {
    (
        [any_frame(), any_frame(), any_frame()],
        kani::any_where(|n: &usize| *n <= ROWS),
    )
}

#[kani::proof]
#[kani::stub(frames::group_tail, last_with_tab)]
#[kani::unwind(5)]
fn hoisted_tops_match_a_full_rescan() {
    let (rows, len) = any_rows();
    let frames = &rows[..len];
    let source = kani::any::<bool>().then(any_frame);
    let gap = any_gap();
    let m = Metrics {
        pitch: 37.0,
        height: 34.0,
    };
    let tops = ShownTops::new(frames, source.as_ref(), gap.as_ref(), m);
    let probe = any_frame();
    let rescanned = rescanned_moves(&probe, frames, source.as_ref(), gap.as_ref());
    assert_eq!(tops.moves(&probe), rescanned);
}

#[kani::proof]
#[kani::stub(frames::group_tail, last_with_tab)]
#[kani::unwind(5)]
fn hoisted_tops_match_for_every_listed_row() {
    let (rows, len) = any_rows();
    let frames = &rows[..len];
    let gap = any_gap();
    let m = Metrics {
        pitch: 37.0,
        height: 34.0,
    };
    let source = frames.first();
    let tops = ShownTops::new(frames, source, gap.as_ref(), m);
    for frame in frames {
        let rescanned = rescanned_moves(frame, frames, source, gap.as_ref());
        assert_eq!(tops.moves(frame), rescanned);
    }
}
