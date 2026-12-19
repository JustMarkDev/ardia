use ardia_state::{GroupId, TabId};

use crate::sidebar::drag::DropSpot;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lane {
    pub pinned: bool,
    pub group: Option<GroupId>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RowFrame {
    pub hidden_folder: Option<TabId>,
    pub tab: TabId,
    pub top: f32,
    pub left: f32,
    pub width: f32,
    pub lane: Lane,
    pub pinned_section: bool,
    pub splits: bool,
    pub panes: usize,
    pub open_group: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Metrics {
    pub pitch: f32,
    pub height: f32,
}

pub fn group_tail<'a>(frames: &'a [RowFrame], tab: &TabId) -> Option<&'a RowFrame> {
    let at = frames.iter().position(|f| &f.tab == tab)?;
    let mut tail = &frames[at];
    let Some(root) = tab.as_str().strip_prefix("~group:") else {
        return Some(tail);
    };
    let mut active = vec![root];
    for frame in &frames[at + 1..] {
        if frame
            .lane
            .group
            .as_ref()
            .is_some_and(|g| active.contains(&g.as_str()))
        {
            tail = frame;
            if let Some(child) = frame.tab.as_str().strip_prefix("~group:") {
                active.push(child);
            }
        } else {
            break;
        }
    }
    Some(tail)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Opening {
    Shut,
    FromTop(f32),
    Past(f32),
    Unpinned,
}

#[cfg(test)]
thread_local! {
    static ANCHORS_RESOLVED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn anchors_resolved() -> usize {
    ANCHORS_RESOLVED.with(std::cell::Cell::get)
}

#[derive(Clone, Copy, Debug)]
pub struct ShownTops {
    opening: Opening,
    lifted_from: Option<f32>,
    pitch: f32,
}

impl ShownTops {
    pub fn new(
        frames: &[RowFrame],
        source: Option<&RowFrame>,
        gap: Option<&DropSpot>,
        m: Metrics,
    ) -> Self {
        #[cfg(test)]
        ANCHORS_RESOLVED.with(|n| n.set(n.get() + 1));
        let opening = match gap {
            Some(DropSpot::BeforeRow(t)) => frames
                .iter()
                .find(|f| &f.tab == t)
                .map_or(Opening::Shut, |f| Opening::FromTop(f.top)),
            Some(DropSpot::AfterRow(t)) => {
                group_tail(frames, t).map_or(Opening::Shut, |f| Opening::Past(f.top))
            }
            Some(DropSpot::PinnedEnd) => Opening::Unpinned,
            _ => Opening::Shut,
        };
        ShownTops {
            opening,
            lifted_from: gap.and(source).map(|s| s.top),
            pitch: m.pitch,
        }
    }

    pub fn top(&self, frame: &RowFrame) -> f32 {
        let (opened, lifted) = self.moves(frame);
        let mut dy = if opened { self.pitch } else { 0.0 };
        if lifted {
            dy -= self.pitch;
        }
        frame.top + dy
    }

    pub(super) fn moves(&self, frame: &RowFrame) -> (bool, bool) {
        let opened = match self.opening {
            Opening::Shut => false,
            Opening::FromTop(top) => top <= frame.top,
            Opening::Past(top) => top < frame.top,
            Opening::Unpinned => !frame.pinned_section,
        };
        let lifted = self.lifted_from.is_some_and(|top| top < frame.top);
        (opened, lifted)
    }
}

pub fn shown_top(
    frame: &RowFrame,
    frames: &[RowFrame],
    source: Option<&RowFrame>,
    gap: Option<&DropSpot>,
    m: Metrics,
) -> f32 {
    ShownTops::new(frames, source, gap, m).top(frame)
}
