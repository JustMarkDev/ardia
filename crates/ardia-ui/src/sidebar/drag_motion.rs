use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use ardia_state::{GroupId, TabId};
use ardia_theme::layout::sidebar;
use gpui::{
    AnchoredPositionMode, AnyElement, App, Bounds, IntoElement, ParentElement, Pixels, Point,
    Window, anchored, deferred, div, point, size,
};

use crate::scale::px;
use crate::sidebar::drag::{DropSpot, SplitHalf, with_drag};

mod row_frames;

pub use row_frames::{Lane, Metrics, RowFrame, ShownTops, group_tail, shown_top};

pub const ROOM_OMEGA: f32 = 90.0;
pub const MORPH_OMEGA: f32 = std::f32::consts::TAU / 0.1;
pub const REST_PROGRESS: f32 = 0.998;
pub const LIFT_SLOP: f32 = 10.0;
pub const AWAY_SLOP: f32 = 40.0;
pub const SETTLE_TIMEOUT_MS: u64 = 600;
pub const PANE_INSET: f32 = ardia_theme::tokens::space::XS;
pub const PANE_GAP: f32 = ardia_theme::tokens::space::XS;
pub const SCROLL_EDGE: f32 = 28.0;
pub const PINNED_END_HOLD: f32 = 4.0;
pub const LEVEL_HOLD: f32 = 2.0;
pub const LEVEL_HOLD_SHARE: f32 = 0.4;

pub fn edge_scroll_speed(y: f32, top: f32, height: f32, edge: f32) -> f32 {
    if y < top + edge {
        -((top + edge - y) / 4.0).ceil()
    } else if y > top + height - edge {
        ((y - (top + height - edge)) / 4.0).ceil()
    } else {
        0.0
    }
}

pub fn critical(elapsed: Duration, omega: f32) -> f32 {
    let t = elapsed.as_secs_f32() * omega;
    (1.0 - (1.0 + t) * (-t).exp()).clamp(0.0, 1.0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slide {
    pub from: f32,
    pub to: f32,
    pub since: Instant,
    pub omega: f32,
}

impl Slide {
    pub fn resting(value: f32, omega: f32) -> Self {
        Slide {
            from: value,
            to: value,
            since: crate::sidebar::motion_clock::now(),
            omega,
        }
    }

    pub fn progress(&self, now: Instant) -> f32 {
        if self.from == self.to {
            return 1.0;
        }
        let p = critical(now.saturating_duration_since(self.since), self.omega);
        if p >= REST_PROGRESS { 1.0 } else { p }
    }

    pub fn value(&self, now: Instant) -> f32 {
        self.from + (self.to - self.from) * self.progress(now)
    }

    pub fn moving(&self, now: Instant) -> bool {
        self.progress(now) < 1.0
    }

    pub fn target_value(&self) -> f32 {
        self.to
    }

    pub fn aim(&mut self, to: f32, now: Instant) -> bool {
        if (self.to - to).abs() < f32::EPSILON {
            return false;
        }
        self.from = self.value(now);
        self.to = to;
        self.since = now;
        true
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum RoomKey {
    Above(TabId),
    Below(TabId),
    End,
    PinnedEnd,
    Source,
}

#[derive(Clone, Debug, Default)]
pub struct Room {
    slides: HashMap<RoomKey, Slide>,
}

impl Room {
    pub fn aim(&mut self, targets: &[(RoomKey, f32)], now: Instant) -> bool {
        let mut changed = false;
        for (key, slide) in self.slides.iter_mut() {
            if !targets.iter().any(|(k, _)| k == key) {
                changed |= slide.aim(0.0, now);
            }
        }
        for (key, to) in targets {
            match self.slides.get_mut(key) {
                Some(slide) => changed |= slide.aim(*to, now),
                None => {
                    let mut slide = Slide::resting(0.0, ROOM_OMEGA);
                    changed |= slide.aim(*to, now);
                    self.slides.insert(key.clone(), slide);
                }
            }
        }
        self.slides
            .retain(|_, slide| slide.moving(now) || slide.to != 0.0);
        changed
    }

    pub fn start(&mut self, key: RoomKey, value: f32) {
        self.slides.insert(key, Slide::resting(value, ROOM_OMEGA));
    }

    pub fn value(&self, key: &RoomKey, now: Instant) -> f32 {
        self.slides.get(key).map_or(0.0, |s| s.value(now))
    }

    pub fn has(&self, key: &RoomKey) -> bool {
        self.slides.contains_key(key)
    }

    pub fn still_to_move(&self, now: Instant) -> impl Iterator<Item = (&RoomKey, f32)> {
        self.slides
            .iter()
            .map(move |(key, slide)| (key, slide.to - slide.value(now)))
    }

    pub fn moving(&self, now: Instant) -> bool {
        self.slides.values().any(|s| s.moving(now))
    }

    pub fn rows(&self) -> impl Iterator<Item = &TabId> {
        self.slides.keys().filter_map(|key| match key {
            RoomKey::Above(tab) | RoomKey::Below(tab) => Some(tab),
            RoomKey::End | RoomKey::PinnedEnd | RoomKey::Source => None,
        })
    }
}

impl Metrics {
    pub fn now() -> Self {
        Metrics {
            pitch: f32::from(px(sidebar::row_pitch())),
            height: f32::from(px(sidebar::row_height())),
        }
    }
}

pub fn aim_rows(
    frames: &[RowFrame],
    source: Option<&RowFrame>,
    gap: Option<&DropSpot>,
    y: f32,
    m: Metrics,
) -> DropSpot {
    aim_among(frames, frames.iter().collect(), source, gap, y, m, None).unwrap_or(DropSpot::RowsEnd)
}

pub fn aim_section(
    frames: &[RowFrame],
    source: Option<&RowFrame>,
    gap: Option<&DropSpot>,
    y: f32,
    m: Metrics,
    pinned: bool,
    section_end: Option<f32>,
) -> DropSpot {
    let section = frames
        .iter()
        .filter(|f| f.pinned_section == pinned)
        .collect();
    aim_among(frames, section, source, gap, y, m, section_end).unwrap_or(if pinned {
        DropSpot::PinnedEnd
    } else {
        DropSpot::RowsEnd
    })
}

fn aim_among(
    frames: &[RowFrame],
    among: Vec<&RowFrame>,
    source: Option<&RowFrame>,
    gap: Option<&DropSpot>,
    y: f32,
    m: Metrics,
    section_end: Option<f32>,
) -> Option<DropSpot> {
    let tops = ShownTops::new(frames, source, gap, m);
    let top = |f: &RowFrame| tops.top(f);
    let mid = |f: &RowFrame| top(f) + m.height / 2.0;
    let held = |spots: &[DropSpot]| gap.is_some_and(|g| spots.contains(g));
    let Some(at) = among.iter().position(|f| mid(f) > y) else {
        let last = among.last()?;
        if last.open_group || last.lane.group.is_none() {
            return None;
        }
        let spots = levels_after(frames, last, None);
        let bottom = top(last) + m.height;
        let tail = bottom + m.pitch / 2.0;
        let split = match section_end.map(|end| (bottom + end) / 2.0) {
            Some(seam) if seam < tail => seam,
            _ => tail,
        };
        let reach = if split < tail && held(&spots) {
            (split + PINNED_END_HOLD).min(tail)
        } else {
            split
        };
        return (y < reach).then(|| level_at(spots, mid(last), split, y, gap));
    };
    let below = among[at];
    if at > 0 {
        let above = among[at - 1];
        if !above.open_group && above.lane != below.lane {
            let mut spots = levels_after(frames, above, below.lane.group.as_ref());
            spots.push(DropSpot::BeforeRow(below.tab.clone()));
            let opened = ShownTops::new(frames, None, gap, m);
            let resting = ShownTops::new(frames, None, None, m);
            let opens = |f: &RowFrame| opened.top(f) - resting.top(f);
            let from = mid(above);
            let to = if gap.is_none() || opens(below) > opens(above) {
                let lifted = source.is_some_and(|s| above.top < s.top && s.top < below.top);
                from + below.top - above.top - if lifted { m.pitch } else { 0.0 }
            } else {
                mid(below)
            };
            return Some(level_at(spots, from, to, y, gap));
        }
    }
    Some(DropSpot::BeforeRow(below.tab.clone()))
}

fn levels_after(frames: &[RowFrame], row: &RowFrame, outer: Option<&GroupId>) -> Vec<DropSpot> {
    let mut spots = vec![DropSpot::AfterRow(row.tab.clone())];
    let mut levels = Vec::new();
    let mut group = row.lane.group.clone();
    while let Some(inner) = group {
        let key = group_row_key(&inner);
        let Some(head) = frames.iter().find(|f| f.tab == key) else {
            break;
        };
        group = head.lane.group.clone();
        if group.as_ref() == outer {
            spots.append(&mut levels);
            break;
        }
        levels.push(DropSpot::AfterRow(key));
    }
    spots
}

fn level_at(spots: Vec<DropSpot>, from: f32, to: f32, y: f32, gap: Option<&DropSpot>) -> DropSpot {
    let last = spots.len().saturating_sub(1);
    let band = (to - from).max(f32::EPSILON) / spots.len().max(1) as f32;
    let place = (y - from) / band;
    let at = place.floor().clamp(0.0, last as f32) as usize;
    let hold = LEVEL_HOLD.min(band * LEVEL_HOLD_SHARE) / band;
    let kept = gap
        .and_then(|g| spots.iter().position(|s| s == g))
        .filter(|&held| {
            let reaches_up = held == 0 || place > held as f32 - hold;
            let reaches_down = held == last || place < (held + 1) as f32 + hold;
            reaches_up && reaches_down
        });
    spots
        .into_iter()
        .nth(kept.unwrap_or(at))
        .unwrap_or(DropSpot::RowsEnd)
}

pub fn pins_a_row(frames: &[RowFrame], spot: Option<&DropSpot>) -> bool {
    let pinned = |tab: &TabId| frames.iter().any(|f| &f.tab == tab && f.lane.pinned);
    match spot {
        Some(DropSpot::PinnedEnd) => true,
        Some(DropSpot::BeforeRow(tab) | DropSpot::AfterRow(tab)) => pinned(tab),
        _ => false,
    }
}

pub fn split_hit(
    frames: &[RowFrame],
    source: Option<&RowFrame>,
    gap: Option<&DropSpot>,
    pointer: Point<f32>,
    m: Metrics,
) -> Option<(TabId, SplitHalf)> {
    let tops = ShownTops::new(frames, source, gap, m);
    frames.iter().find_map(|f| {
        let top = tops.top(f);
        let inside_x = pointer.x >= f.left && pointer.x <= f.left + f.width;
        let band = pointer.y > top + m.height * 0.25 && pointer.y < top + m.height * 0.75;
        (f.splits && inside_x && band).then(|| {
            let half = if pointer.x < f.left + f.width / 2.0 {
                SplitHalf::Left
            } else {
                SplitHalf::Right
            };
            (f.tab.clone(), half)
        })
    })
}

pub fn gap_beside(frames: &[RowFrame], gap: Option<&DropSpot>, tab: &TabId) -> bool {
    match gap {
        Some(DropSpot::BeforeRow(t)) => {
            if t == tab {
                return true;
            }
            let at = frames.iter().position(|f| &f.tab == tab);
            at.and_then(|i| frames.get(i + 1))
                .is_some_and(|next| &next.tab == t)
        }
        Some(DropSpot::AfterRow(t)) => t == tab,
        Some(DropSpot::RowsEnd) => frames.last().is_some_and(|f| &f.tab == tab),
        Some(DropSpot::PinnedEnd) => frames
            .iter()
            .rfind(|f| f.pinned_section)
            .is_some_and(|f| &f.tab == tab),
        _ => false,
    }
}

pub fn room_targets(
    gap: Option<&DropSpot>,
    collapse_source: bool,
    m: Metrics,
) -> Vec<(RoomKey, f32)> {
    let mut out = Vec::new();
    match gap {
        Some(DropSpot::BeforeRow(t)) => out.push((RoomKey::Above(t.clone()), m.pitch)),
        Some(DropSpot::AfterRow(t)) => out.push((RoomKey::Below(t.clone()), m.pitch)),
        Some(DropSpot::RowsEnd) => out.push((RoomKey::End, m.pitch)),
        Some(DropSpot::PinnedEnd) => out.push((RoomKey::PinnedEnd, m.pitch)),
        _ => {}
    }
    if collapse_source {
        out.push((RoomKey::Source, 0.0));
    }
    out
}

pub fn slot_of(
    frames: &[RowFrame],
    source: Option<&RowFrame>,
    gap: Option<&DropSpot>,
    m: Metrics,
) -> Option<Point<f32>> {
    let find = |tab: &TabId| frames.iter().find(|f| &f.tab == tab);
    let tops = ShownTops::new(frames, source, gap, m);
    let top = |f: &RowFrame| tops.top(f);
    match gap? {
        DropSpot::BeforeRow(t) => find(t).map(|f| point(f.left, top(f) - m.pitch)),
        DropSpot::AfterRow(t) => find(t).map(|f| {
            let tail = group_tail(frames, t).unwrap_or(f);
            point(f.left, top(tail) + m.pitch)
        }),
        DropSpot::RowsEnd => frames
            .last()
            .map(|f| point(f.left, top(f) + m.pitch))
            .or_else(|| source.map(|s| point(s.left, s.top))),
        DropSpot::PinnedEnd => frames
            .iter()
            .rfind(|f| f.pinned_section)
            .map(|f| point(f.left, top(f) + m.pitch)),
        _ => None,
    }
}

pub fn pane_slot(frame: &RowFrame, top: f32, half: SplitHalf, m: Metrics) -> Bounds<Pixels> {
    let inset = f32::from(px(PANE_INSET));
    let gap = f32::from(px(PANE_GAP));
    let panes = frame.panes.max(1) as f32;
    let slot = ((frame.width - inset * 2.0 - gap * panes) / (panes + 1.0)).max(0.0);
    let x = frame.left
        + inset
        + match half {
            SplitHalf::Left => 0.0,
            SplitHalf::Right => panes * (slot + gap),
        };
    Bounds::new(
        point(gpui::px(x), gpui::px(top + inset)),
        size(gpui::px(slot), gpui::px(m.height - inset * 2.0)),
    )
}

#[derive(Clone, Debug)]
pub struct Preview {
    pub tab: TabId,
    pub half: SplitHalf,
    pub shown: Slide,
    pub to_left: Slide,
}

pub fn aim_preview(
    preview: &mut Option<Preview>,
    armed: Option<(&TabId, SplitHalf)>,
    now: Instant,
) {
    let left = |h: SplitHalf| if h == SplitHalf::Left { 1.0 } else { 0.0 };
    match (preview.as_mut(), armed) {
        (Some(p), Some((tab, half))) if &p.tab == tab => {
            p.shown.aim(1.0, now);
            p.to_left.aim(left(half), now);
            p.half = half;
        }
        (_, Some((tab, half))) => {
            let mut shown = Slide::resting(0.0, MORPH_OMEGA);
            shown.aim(1.0, now);
            *preview = Some(Preview {
                tab: tab.clone(),
                half,
                shown,
                to_left: Slide::resting(left(half), MORPH_OMEGA),
            });
        }
        (Some(p), None) => {
            p.shown.aim(0.0, now);
        }
        (None, None) => {}
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct RowRoom {
    pub above: f32,
    pub below: f32,
    pub collapse: Option<f32>,
    pub moving: bool,
    pub hidden: bool,
}

#[derive(Clone)]
pub struct Landing {
    pub ghost: Rc<crate::sidebar::drag::Ghost>,
    pub face: Option<crate::sidebar::drag::GhostFace>,
    pub from: Point<f32>,
    pub to: Point<f32>,
    pub since: Instant,
    pub row: Option<TabId>,
    pub dropped_pass: u64,
    pub followed: bool,
    pub guessed: bool,
    pub placed: bool,
}

impl Landing {
    fn at(&self, p: f32) -> Point<f32> {
        point(
            self.from.x + (self.to.x - self.from.x) * p,
            self.from.y + (self.to.y - self.from.y) * p,
        )
    }

    fn follow_row(&mut self, window: &str, since: u64, now: Instant) {
        let Some(placed) = self
            .row
            .as_ref()
            .and_then(|row| crate::sidebar::list_motion::row_origin_since(window, row, since))
        else {
            return;
        };
        self.placed = true;
        let p = landing_progress(self, now);
        let off = (placed.x - self.to.x)
            .abs()
            .max((placed.y - self.to.y).abs());
        if p >= 1.0 || off < 0.5 {
            return;
        }
        let at = self.at(p);
        let rest = 1.0 - p;
        self.from = point((at.x - p * placed.x) / rest, (at.y - p * placed.y) / rest);
        self.to = placed;
        if !self.followed {
            self.followed = true;
            ardia_telemetry::counts::count("sidebar_landings_moved_to_placed_row");
        }
    }
}

#[derive(Clone)]
pub struct Settle {
    pub source: TabId,
    pub room: Room,
    pub order: Rc<Vec<TabId>>,
    pub lanes: Option<Rc<crate::sidebar::drag::DropLanes>>,
    pub since: Instant,
    pub released: bool,
    pub released_pass: Option<u64>,
    pub until_landed: bool,
    pub landing: Option<Landing>,
    pub group: Option<ardia_state::GroupId>,
}

crate::window::forget::window_state! {
    static SETTLES: HashMap<String, Settle>;
    static INCOMING: HashMap<(String, TabId), (Slide, Slide)>;
}

pub fn settle(window: &str, settle: Settle) {
    SETTLES.with(|s| s.borrow_mut().insert(window.to_owned(), settle));
}

pub fn clear_settle(window: &str) {
    SETTLES.with(|s| s.borrow_mut().remove(window));
}

pub fn note_order(window: &str, order: &[TabId], lanes: &crate::sidebar::drag::DropLanes) {
    SETTLES.with(|s| {
        if let Some(settle) = s.borrow_mut().get_mut(window)
            && !settle.released
            && (settle.order.as_slice() != order
                || settle
                    .lanes
                    .as_ref()
                    .is_some_and(|at_drop| **at_drop != *lanes))
        {
            settle.released = true;
            settle.released_pass = Some(crate::sidebar::list_motion::pass(window));
        }
    });
}

fn landing_progress(landing: &Landing, now: Instant) -> f32 {
    let p = critical(now.saturating_duration_since(landing.since), ROOM_OMEGA);
    if p >= REST_PROGRESS { 1.0 } else { p }
}

fn with_settle<R>(window: &str, f: impl FnOnce(&mut Settle, Instant) -> R) -> Option<R> {
    let now = crate::sidebar::motion_clock::now();
    SETTLES.with(|cell| {
        let mut map = cell.borrow_mut();
        let settle = map.get_mut(window)?;
        if now.saturating_duration_since(settle.since) >= Duration::from_millis(SETTLE_TIMEOUT_MS) {
            settle.released = true;
        }
        let landed = settle
            .landing
            .as_ref()
            .is_none_or(|l| landing_progress(l, now) >= 1.0);
        if (settle.released || settle.until_landed) && landed {
            map.remove(window);
            return None;
        }
        Some(f(settle, now))
    })
}

pub fn group_row_key(group: &GroupId) -> TabId {
    TabId::from(format!("~group:{}", group.as_str()).as_str())
}

pub fn rows_in_motion(window: &str) -> Vec<TabId> {
    let mut rows = with_drag(window, |s| {
        let mut rows = vec![s.tab.clone()];
        rows.extend(s.aim.room.rows().cloned());
        rows.extend(s.aim.preview.as_ref().map(|p| p.tab.clone()));
        rows.extend(s.subject.group_id().map(group_row_key));
        rows
    });
    SETTLES.with(|cell| {
        if let Some(settle) = cell.borrow().get(window) {
            rows.push(settle.source.clone());
            rows.extend(settle.room.rows().cloned());
            rows.extend(settle.group.as_ref().map(group_row_key));
        }
    });
    rows
}

pub fn busy(window: &str) -> bool {
    with_drag(window, |s| s.grip.lift.is_lifted())
        || SETTLES.with(|s| s.borrow().contains_key(window))
}

pub fn incoming_room(window: &str, tab: &TabId, above: f32, below: f32, now: Instant) -> RowRoom {
    INCOMING.with(|cell| {
        let mut rooms = cell.borrow_mut();
        let key = (window.to_owned(), tab.clone());
        if above <= 0.0 && below <= 0.0 && !rooms.contains_key(&key) {
            return RowRoom::default();
        }
        let (up, down) = rooms.entry(key.clone()).or_insert_with(|| {
            (
                Slide::resting(0.0, ROOM_OMEGA),
                Slide::resting(0.0, ROOM_OMEGA),
            )
        });
        up.aim(above, now);
        down.aim(below, now);
        let room = RowRoom {
            above: up.value(now),
            below: down.value(now),
            moving: up.moving(now) || down.moving(now),
            ..RowRoom::default()
        };
        if !room.moving && above <= 0.0 && below <= 0.0 {
            rooms.remove(&key);
        }
        room
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroupRoom {
    pub height: Option<f32>,
    pub moving: bool,
}

pub fn group_room(window: &str, group: &ardia_state::GroupId) -> Option<GroupRoom> {
    let live = with_drag(window, |s| {
        if !s.grip.lift.is_lifted() || s.subject.group_id() != Some(group) {
            return None;
        }
        let now = crate::sidebar::motion_clock::now();
        Some(GroupRoom {
            height: Some(s.aim.room.value(&RoomKey::Source, now)),
            moving: s.aim.room.moving(now),
        })
    });
    if live.is_some() {
        return live;
    }
    with_settle(window, |settle, now| {
        if settle.group.as_ref() != Some(group) {
            return None;
        }
        if settle.released {
            let landing = settle
                .landing
                .as_ref()
                .is_some_and(|l| landing_progress(l, now) < 1.0);
            return landing.then_some(GroupRoom {
                height: None,
                moving: true,
            });
        }
        Some(GroupRoom {
            height: Some(settle.room.value(&RoomKey::Source, now)),
            moving: true,
        })
    })
    .flatten()
}

pub fn row_room(window: &str, tab: &TabId) -> Option<RowRoom> {
    let live = with_drag(window, |s| {
        let now = crate::sidebar::motion_clock::now();
        let mine = s.grip.lift.is_lifted() && &s.tab == tab;
        let source = mine && s.aim.room.has(&RoomKey::Source);
        Some(RowRoom {
            above: s.aim.room.value(&RoomKey::Above(tab.clone()), now),
            below: s.aim.room.value(&RoomKey::Below(tab.clone()), now),
            collapse: source.then(|| s.aim.room.value(&RoomKey::Source, now)),
            moving: s.aim.room.moving(now) || s.preview_moving(now),
            hidden: mine,
        })
    });
    if live.is_some() {
        return live;
    }
    with_settle(window, |settle, now| {
        let landing = settle
            .landing
            .as_ref()
            .filter(|l| landing_progress(l, now) < 1.0);
        let hidden = &settle.source == tab && (landing.is_some() || !settle.released);
        if settle.released {
            return RowRoom {
                hidden,
                moving: landing.is_some(),
                collapse: hidden.then(|| Metrics::now().pitch),
                ..RowRoom::default()
            };
        }
        let source = &settle.source == tab;
        RowRoom {
            above: settle.room.value(&RoomKey::Above(tab.clone()), now),
            below: settle.room.value(&RoomKey::Below(tab.clone()), now),
            collapse: source.then(|| settle.room.value(&RoomKey::Source, now)),
            moving: true,
            hidden,
        }
    })
}

pub fn end_room(window: &str) -> Option<(f32, bool)> {
    open_room(window, &RoomKey::End)
}

pub fn pinned_end_room(window: &str) -> Option<f32> {
    open_room(window, &RoomKey::PinnedEnd).map(|(height, _)| height)
}

fn open_room(window: &str, key: &RoomKey) -> Option<(f32, bool)> {
    let at = |room: &Room, now| {
        room.slides
            .get(key)
            .map_or((0.0, false), |slide| (slide.value(now), slide.moving(now)))
    };
    let live = with_drag(window, |s| {
        Some(at(&s.aim.room, crate::sidebar::motion_clock::now()))
    });
    live.or_else(|| {
        with_settle(window, |settle, now| {
            if settle.released {
                (0.0, false)
            } else {
                at(&settle.room, now)
            }
        })
    })
}

pub fn landing_ghost(window: &str) -> Option<AnyElement> {
    let (landing, p) = with_settle(window, |settle, now| {
        let released = settle.released;
        let released_pass = settle.released_pass;
        let landing = settle.landing.as_mut()?;
        let since = released_pass.unwrap_or(landing.dropped_pass);
        if released {
            landing.follow_row(window, since, now);
        }
        if landing.row.is_some()
            && !landing.placed
            && (landing.guessed || released)
            && crate::sidebar::list_motion::pass(window) >= since + 2
        {
            settle.landing = None;
            return None;
        }
        let landing = settle.landing.as_ref()?;
        let p = landing_progress(landing, now);
        (p < 1.0).then(|| (landing.clone(), p))
    })
    .flatten()?;
    let at = landing.at(p);
    let shape = crate::sidebar::drag::GhostFace::landing(landing.face, &landing.ghost, p);
    Some(
        deferred(
            anchored()
                .position_mode(AnchoredPositionMode::Window)
                .position(point(gpui::px(at.x), gpui::px(at.y)))
                .child(
                    div()
                        .child(crate::sidebar::drag::ghost_face(
                            &landing.ghost,
                            shape.w,
                            shape.h,
                            shape.corner,
                            shape.tile > 0.5,
                            1.0,
                            p,
                        ))
                        .child(crate::sidebar::tab_row::frame_pump()),
                ),
        )
        .with_priority(2)
        .into_any_element(),
    )
}

#[cfg(test)]
pub fn landing_target(window: &str) -> Option<Point<f32>> {
    with_settle(window, |settle, _| settle.landing.as_ref().map(|l| l.to)).flatten()
}

pub fn retarget_later(window_key: &str, after: Duration, win: &mut Window, cx: &mut App) {
    let key = window_key.to_owned();
    win.spawn(cx, async move |cx| {
        cx.background_executor().timer(after).await;
        let _ = cx.update(|window, cx| {
            if crate::sidebar::drag::retarget(&key, window, cx) {
                window.refresh();
            }
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gap_for_a_tab_from_elsewhere_opens_and_closes_on_the_room_spring() {
        let now = Instant::now();
        let tab = TabId::new("incoming-gap");
        assert_eq!(incoming_room("w", &tab, 0.0, 0.0, now).above, 0.0);
        let opening = incoming_room("w", &tab, 36.0, 0.0, now);
        assert_eq!(opening.above, 0.0);
        assert!(opening.moving);
        let mid = incoming_room(
            "w",
            &tab,
            36.0,
            0.0,
            now + std::time::Duration::from_millis(16),
        )
        .above;
        assert!(mid > 0.0 && mid < 36.0, "{mid}");
        let open = incoming_room(
            "w",
            &tab,
            36.0,
            0.0,
            now + std::time::Duration::from_millis(300),
        );
        assert!((open.above - 36.0).abs() < 0.5 && !open.moving);
        incoming_room(
            "w",
            &tab,
            0.0,
            0.0,
            now + std::time::Duration::from_millis(316),
        );
        let closing = incoming_room(
            "w",
            &tab,
            0.0,
            0.0,
            now + std::time::Duration::from_millis(332),
        )
        .above;
        assert!(closing > 0.0 && closing < 36.0, "{closing}");
    }

    fn frame(id: &str, top: f32, pinned: bool) -> RowFrame {
        RowFrame {
            tab: TabId::from(id),
            hidden_folder: None,
            top,
            left: 9.0,
            width: 200.0,
            lane: Lane {
                pinned,
                group: None,
            },
            pinned_section: pinned,
            splits: !pinned,
            panes: 1,
            open_group: false,
        }
    }

    fn m() -> Metrics {
        Metrics {
            pitch: 37.0,
            height: 34.0,
        }
    }

    fn rescanned_top(
        frame: &RowFrame,
        frames: &[RowFrame],
        source: Option<&RowFrame>,
        gap: Option<&DropSpot>,
        m: Metrics,
    ) -> f32 {
        let anchor = |tab: &TabId| frames.iter().find(|f| &f.tab == tab).map(|f| f.top);
        let opened = match gap {
            Some(DropSpot::BeforeRow(t)) => anchor(t).is_some_and(|top| top <= frame.top),
            Some(DropSpot::AfterRow(t)) => group_tail(frames, t).is_some_and(|f| f.top < frame.top),
            Some(DropSpot::PinnedEnd) => !frame.pinned_section,
            _ => false,
        };
        let mut dy = if opened { m.pitch } else { 0.0 };
        if gap.is_some() && source.is_some_and(|s| s.top < frame.top) {
            dy -= m.pitch;
        }
        frame.top + dy
    }

    fn in_group(id: &str, group: Option<&str>, top: f32) -> RowFrame {
        RowFrame {
            lane: Lane {
                pinned: false,
                group: group.map(GroupId::new),
            },
            ..frame(id, top, false)
        }
    }

    #[test]
    fn hoisted_tops_match_a_full_rescan_across_every_small_list() {
        let mut one = Vec::new();
        for tab in ["a", "~group:g", "~group:h"] {
            for group in [None, Some("g"), Some("h")] {
                for top in [0.0, 37.0, 74.0] {
                    one.push(in_group(tab, group, top));
                }
            }
        }
        let mut lists: Vec<Vec<RowFrame>> = vec![Vec::new()];
        for a in &one {
            lists.push(vec![a.clone()]);
            for b in &one {
                lists.push(vec![a.clone(), b.clone()]);
                for c in &one {
                    lists.push(vec![a.clone(), b.clone(), c.clone()]);
                }
            }
        }
        let tab = |id: &str| TabId::from(id);
        let gaps = [
            None,
            Some(DropSpot::BeforeRow(tab("a"))),
            Some(DropSpot::BeforeRow(tab("~group:g"))),
            Some(DropSpot::BeforeRow(tab("missing"))),
            Some(DropSpot::AfterRow(tab("a"))),
            Some(DropSpot::AfterRow(tab("~group:g"))),
            Some(DropSpot::AfterRow(tab("~group:h"))),
            Some(DropSpot::AfterRow(tab("missing"))),
            Some(DropSpot::PinnedEnd),
            Some(DropSpot::RowsEnd),
        ];
        let sources = [None, Some(frame("s", 37.0, false))];
        let mut probes = Vec::new();
        for top in [-1.0, 0.0, 36.5, 37.0, 74.0, 111.0, f32::NAN, f32::INFINITY] {
            probes.push(frame("p", top, false));
            probes.push(frame("p", top, true));
        }
        let mut checked = 0usize;
        for frames in &lists {
            for gap in &gaps {
                for source in &sources {
                    let tops = ShownTops::new(frames, source.as_ref(), gap.as_ref(), m());
                    for probe in probes.iter().chain(frames) {
                        let rescanned =
                            rescanned_top(probe, frames, source.as_ref(), gap.as_ref(), m());
                        assert_eq!(
                            tops.top(probe).to_bits(),
                            rescanned.to_bits(),
                            "{probe:?} in {frames:?} with {gap:?} from {source:?}"
                        );
                        checked += 1;
                    }
                }
            }
        }
        assert!(checked > 7_000_000, "{checked}");
    }

    #[test]
    fn aiming_resolves_the_gap_anchor_as_often_at_two_hundred_rows_as_at_ten() {
        let resolved = |n: usize| {
            let frames: Vec<RowFrame> = (0..n)
                .map(|i| frame(&format!("t{i}"), i as f32 * 37.0, false))
                .collect();
            let gap = DropSpot::BeforeRow(TabId::from(format!("t{}", n / 2)));
            let y = n as f32 * 37.0 - 10.0;
            let before = super::row_frames::anchors_resolved();
            aim_rows(&frames, None, Some(&gap), y, m());
            aim_section(&frames, None, Some(&gap), y, m(), false, None);
            split_hit(&frames, None, Some(&gap), point(50.0, y), m());
            slot_of(&frames, None, Some(&gap), m());
            super::row_frames::anchors_resolved() - before
        };
        assert_eq!(resolved(10), resolved(200));
        assert!(resolved(200) <= 4, "{}", resolved(200));
    }

    #[test]
    fn the_room_spring_is_critically_damped_and_settles_in_about_a_tenth_of_a_second() {
        assert_eq!(critical(Duration::ZERO, ROOM_OMEGA), 0.0);
        let early = critical(Duration::from_millis(16), ROOM_OMEGA);
        assert!(early > 0.35 && early < 0.5, "{early}");
        assert!(critical(Duration::from_millis(100), ROOM_OMEGA) > REST_PROGRESS);
        let mut last = 0.0;
        for ms in 0..120 {
            let p = critical(Duration::from_millis(ms), ROOM_OMEGA);
            assert!(p >= last && p <= 1.0);
            last = p;
        }
    }

    #[test]
    fn a_retargeted_slide_starts_from_where_it_is() {
        let now = Instant::now();
        let mut slide = Slide::resting(0.0, ROOM_OMEGA);
        slide.aim(37.0, now);
        let mid = now + Duration::from_millis(16);
        let at = slide.value(mid);
        slide.aim(0.0, mid);
        assert!((slide.value(mid) - at).abs() < 1e-3);
    }

    #[test]
    fn the_first_aim_reads_the_rows_where_they_rest() {
        let frames = vec![frame("a", 0.0, false), frame("c", 74.0, false)];
        let source = frame("b", 37.0, false);
        assert_eq!(
            aim_rows(&frames, Some(&source), None, 60.0, m()),
            DropSpot::BeforeRow(TabId::from("c"))
        );
    }

    #[test]
    fn picking_up_a_row_opens_the_gap_where_it_was() {
        let frames = vec![frame("a", 0.0, false), frame("c", 74.0, false)];
        let source = frame("b", 37.0, false);
        let spot = aim_rows(&frames, Some(&source), None, 50.0, m());
        assert_eq!(spot, DropSpot::BeforeRow(TabId::from("c")));
        let gap = Some(&spot);
        assert_eq!(
            shown_top(&frames[1], &frames, Some(&source), gap, m()),
            74.0
        );
    }

    #[test]
    fn the_gap_only_moves_once_the_pointer_passes_the_shifted_centre() {
        let frames = vec![
            frame("a", 0.0, false),
            frame("b", 37.0, false),
            frame("c", 74.0, false),
        ];
        let gap = DropSpot::BeforeRow(TabId::from("b"));
        assert_eq!(
            aim_rows(&frames, None, Some(&gap), 60.0, m()),
            DropSpot::BeforeRow(TabId::from("b"))
        );
        assert_eq!(
            aim_rows(&frames, None, Some(&gap), 92.0, m()),
            DropSpot::BeforeRow(TabId::from("c"))
        );
        assert_eq!(
            aim_rows(&frames, None, Some(&gap), 200.0, m()),
            DropSpot::RowsEnd
        );
    }

    #[test]
    fn the_pinned_rows_and_the_list_are_aimed_apart_without_splitting_the_space_between() {
        let frames = vec![frame("p", 0.0, true), frame("l", 60.0, false)];
        assert_eq!(
            aim_section(&frames, None, None, 40.0, m(), true, None),
            DropSpot::PinnedEnd
        );
        assert_eq!(
            aim_section(&frames, None, None, 5.0, m(), true, None),
            DropSpot::BeforeRow(TabId::from("p"))
        );
        assert_eq!(
            aim_section(&frames, None, None, 40.0, m(), false, None),
            DropSpot::BeforeRow(TabId::from("l"))
        );
        assert_eq!(
            aim_section(&frames, None, None, 90.0, m(), false, None),
            DropSpot::RowsEnd
        );
        assert_eq!(
            aim_section(
                &[frame("l", 60.0, false)],
                None,
                None,
                10.0,
                m(),
                true,
                None
            ),
            DropSpot::PinnedEnd
        );
    }

    #[test]
    fn below_a_pinned_group_that_ends_the_pinned_rows_the_pinned_end_comes_before_the_list() {
        let frames = vec![
            grouped("a", 0.0),
            grouped("b", 37.0),
            frame("l", 101.0, false),
        ];
        let end = Some(95.0);
        let aim = |y: f32| aim_section(&frames, None, None, y, m(), true, end);
        assert_eq!(aim(77.0), DropSpot::AfterRow(TabId::from("b")));
        assert_eq!(aim(84.0), DropSpot::PinnedEnd);
        assert_eq!(aim(94.0), DropSpot::PinnedEnd);
        assert_eq!(
            aim_section(&frames, None, None, 84.0, m(), true, None),
            DropSpot::AfterRow(TabId::from("b"))
        );
    }

    fn grouped(id: &str, top: f32) -> RowFrame {
        RowFrame {
            lane: Lane {
                pinned: false,
                group: Some(GroupId::new("g")),
            },
            ..frame(id, top, true)
        }
    }

    fn collapsed_folder() -> (Vec<RowFrame>, RowFrame) {
        let header = frame("~group:k", 180.0, true);
        let hidden_first = RowFrame {
            left: 21.0,
            lane: Lane {
                pinned: false,
                group: Some(GroupId::new("k")),
            },
            ..frame("k-first", 214.5, true)
        };
        let next = frame("~group:n", 254.5, true);
        (
            vec![header, hidden_first, next],
            frame("dragged", 420.0, false),
        )
    }

    fn aim_from(
        frames: &[RowFrame],
        source: &RowFrame,
        from: DropSpot,
        ys: &[f32],
    ) -> Vec<DropSpot> {
        let mut gap = from;
        ys.iter()
            .map(|&y| {
                gap = aim_section(frames, Some(source), Some(&gap), y, m(), true, None);
                gap.clone()
            })
            .collect()
    }

    #[test]
    fn a_tremor_at_a_collapsed_folders_bottom_edge_keeps_the_drop_spot() {
        let (frames, source) = collapsed_folder();
        let after = DropSpot::AfterRow(TabId::from("~group:k"));
        let inside = DropSpot::BeforeRow(TabId::from("k-first"));
        let edge = 214.25;
        let tremor: Vec<f32> = (0..16)
            .map(|i| edge + if i % 2 == 0 { 0.25 } else { -0.25 })
            .collect();
        for start in [after, inside] {
            let spots = aim_from(&frames, &source, start.clone(), &tremor);
            assert!(
                spots.iter().all(|spot| *spot == start),
                "a ±0.25 pt tremor from {start:?} flips to {spots:?}"
            );
        }
    }

    #[test]
    fn a_deliberate_move_across_a_collapsed_folders_bottom_edge_still_switches() {
        let (frames, source) = collapsed_folder();
        let after = DropSpot::AfterRow(TabId::from("~group:k"));
        let inside = DropSpot::BeforeRow(TabId::from("k-first"));
        let down: Vec<f32> = (0..=16).map(|i| 210.0 + i as f32 * 0.5).collect();
        let spots = aim_from(&frames, &source, after.clone(), &down);
        let switched = spots.iter().position(|s| *s == inside).map(|i| down[i]);
        assert_eq!(switched, Some(216.5), "{spots:?}");
        assert!(spots[spots.len() - 1] == inside);
        let up: Vec<f32> = down.iter().rev().copied().collect();
        let spots = aim_from(&frames, &source, inside.clone(), &up);
        let switched = spots.iter().position(|s| *s == after).map(|i| up[i]);
        assert_eq!(switched, Some(212.0), "{spots:?}");
        assert!(spots[spots.len() - 1] == after);
        for (spot, next) in spots.iter().zip(spots.iter().skip(1)) {
            assert!(!(*spot == after && *next == inside), "{spots:?}");
        }
    }

    #[test]
    fn a_slow_sweep_below_a_deeply_nested_row_visits_every_level() {
        let depth = 20;
        let mut frames: Vec<RowFrame> = (0..depth)
            .map(|level| RowFrame {
                open_group: true,
                lane: Lane {
                    pinned: false,
                    group: (level > 0).then(|| GroupId::new(format!("g{}", level - 1))),
                },
                ..frame(&format!("~group:g{level}"), level as f32 * 37.0, false)
            })
            .collect();
        let deepest = RowFrame {
            lane: Lane {
                pinned: false,
                group: Some(GroupId::new(format!("g{}", depth - 1))),
            },
            ..frame("deepest", depth as f32 * 37.0, false)
        };
        let mid = deepest.top + m().height / 2.0;
        let tail = deepest.top + m().height + m().pitch / 2.0;
        frames.push(deepest);
        let levels: Vec<DropSpot> =
            std::iter::once(DropSpot::AfterRow(TabId::from("deepest")))
                .chain((1..depth).rev().map(|level| {
                    DropSpot::AfterRow(TabId::from(format!("~group:g{level}").as_str()))
                }))
                .collect();
        assert_eq!(levels.len(), 20);
        assert!((tail - mid) / levels.len() as f32 <= LEVEL_HOLD);
        let steps = ((tail - mid) / 0.05) as usize;
        let down: Vec<f32> = (1..steps).map(|i| mid + i as f32 * 0.05).collect();
        let up: Vec<f32> = down.iter().rev().copied().collect();
        let visited = |from: &DropSpot, ys: &[f32]| {
            let mut gap = from.clone();
            let mut seen = vec![gap.clone()];
            for &y in ys {
                gap = aim_rows(&frames, None, Some(&gap), y, m());
                if seen.last() != Some(&gap) {
                    seen.push(gap.clone());
                }
            }
            seen
        };
        assert_eq!(visited(&levels[0], &down), levels);
        let reversed: Vec<DropSpot> = levels.iter().rev().cloned().collect();
        assert_eq!(visited(&levels[levels.len() - 1], &up), reversed);
    }

    #[test]
    fn the_tail_of_a_pinned_group_holds_a_few_points_past_its_new_boundary() {
        let frames = vec![
            grouped("a", 0.0),
            grouped("b", 37.0),
            frame("l", 101.0, false),
        ];
        let tail = DropSpot::AfterRow(TabId::from("b"));
        let aim = |y: f32, gap: Option<&DropSpot>| {
            aim_section(&frames, None, gap, y, m(), true, Some(95.0))
        };
        assert_eq!(aim(84.0, None), DropSpot::PinnedEnd);
        assert_eq!(aim(84.0, Some(&DropSpot::PinnedEnd)), DropSpot::PinnedEnd);
        assert_eq!(aim(84.0, Some(&tail)), tail);
        assert_eq!(aim(86.5, Some(&tail)), tail);
        assert_eq!(aim(87.5, Some(&tail)), DropSpot::PinnedEnd);
    }

    #[test]
    fn a_source_from_above_the_pinned_group_is_aimed_as_before_once_a_gap_is_open() {
        let source = frame("r", 0.0, true);
        let frames = vec![
            grouped("a", 37.0),
            grouped("b", 74.0),
            frame("l", 132.0, false),
        ];
        let gaps = [
            DropSpot::BeforeRow(TabId::from("a")),
            DropSpot::BeforeRow(TabId::from("b")),
            DropSpot::AfterRow(TabId::from("b")),
            DropSpot::PinnedEnd,
        ];
        let settled = |y: f32, from: &DropSpot, end: Option<f32>| {
            let mut gap = from.clone();
            for _ in 0..8 {
                let next = aim_section(&frames, Some(&source), Some(&gap), y, m(), true, end);
                if next == gap {
                    return gap;
                }
                gap = next;
            }
            panic!("the aim at {y} never settles from {from:?}")
        };
        for gap in &gaps {
            for step in 0..260 {
                let y = step as f32 * 0.5;
                assert_eq!(
                    settled(y, gap, Some(126.0)),
                    settled(y, gap, None),
                    "at {y} from {gap:?}"
                );
            }
        }
    }

    #[test]
    fn the_pinned_end_gap_opens_above_the_list_only() {
        let frames = vec![frame("p", 0.0, true), frame("l", 60.0, false)];
        let gap = Some(&DropSpot::PinnedEnd);
        assert_eq!(shown_top(&frames[0], &frames, None, gap, m()), 0.0);
        assert_eq!(shown_top(&frames[1], &frames, None, gap, m()), 97.0);
        assert_eq!(slot_of(&frames, None, gap, m()), Some(point(9.0, 37.0)));
        assert!(pins_a_row(&frames, gap));
        assert!(pins_a_row(
            &frames,
            Some(&DropSpot::AfterRow(TabId::from("p")))
        ));
        assert!(!pins_a_row(
            &frames,
            Some(&DropSpot::BeforeRow(TabId::from("l")))
        ));
    }

    #[test]
    fn split_bands_follow_the_shown_rows_and_skip_pinned_targets() {
        let frames = vec![frame("p", 0.0, true), frame("a", 37.0, false)];
        let pointer = |x: f32, y: f32| point(x, y);
        assert!(split_hit(&frames, None, None, pointer(50.0, 17.0), m()).is_none());
        assert_eq!(
            split_hit(&frames, None, None, pointer(50.0, 54.0), m()),
            Some((TabId::from("a"), SplitHalf::Left))
        );
        let gap = DropSpot::BeforeRow(TabId::from("a"));
        assert!(split_hit(&frames, None, Some(&gap), pointer(50.0, 54.0), m()).is_none());
        assert_eq!(
            split_hit(&frames, None, Some(&gap), pointer(180.0, 91.0), m()),
            Some((TabId::from("a"), SplitHalf::Right))
        );
    }

    #[test]
    fn moving_the_gap_closes_the_old_one_from_where_it_was() {
        let now = Instant::now();
        let mut room = Room::default();
        room.start(RoomKey::Source, 37.0);
        let first = room_targets(Some(&DropSpot::BeforeRow(TabId::from("c"))), true, m());
        assert!(room.aim(&first, now));
        let later = now + Duration::from_millis(16);
        let opened = room.value(&RoomKey::Above(TabId::from("c")), later);
        let closed = room.value(&RoomKey::Source, later);
        assert!((opened + closed - 37.0).abs() < 1e-3);
        let next = room_targets(Some(&DropSpot::BeforeRow(TabId::from("d"))), true, m());
        assert!(room.aim(&next, later));
        assert!((room.value(&RoomKey::Above(TabId::from("c")), later) - opened).abs() < 1e-3);
        let done = later + Duration::from_millis(200);
        assert_eq!(room.value(&RoomKey::Above(TabId::from("c")), done), 0.0);
        assert_eq!(room.value(&RoomKey::Above(TabId::from("d")), done), 37.0);
        assert!(!room.moving(done));
    }

    #[test]
    fn the_list_scrolls_faster_the_deeper_the_pointer_sits_in_its_edge() {
        assert_eq!(edge_scroll_speed(100.0, 0.0, 400.0, 28.0), 0.0);
        assert_eq!(edge_scroll_speed(27.0, 0.0, 400.0, 28.0), -1.0);
        assert_eq!(edge_scroll_speed(0.0, 0.0, 400.0, 28.0), -7.0);
        assert_eq!(edge_scroll_speed(399.0, 0.0, 400.0, 28.0), 7.0);
    }

    fn waiting_settle(window: &str, until_landed: bool) {
        settle(
            window,
            Settle {
                source: TabId::from("t"),
                room: Room::default(),
                order: Rc::new(vec![TabId::from("t")]),
                lanes: None,
                released_pass: None,
                since: Instant::now(),
                released: false,
                until_landed,
                landing: None,
                group: None,
            },
        );
    }

    #[test]
    fn a_settle_that_waits_for_nothing_shows_the_row_at_once() {
        waiting_settle("refused", true);
        assert!(row_room("refused", &TabId::from("t")).is_none());
        waiting_settle("pinning", false);
        assert!(row_room("pinning", &TabId::from("t")).is_some_and(|r| r.hidden));
        note_order("pinning", &[], &crate::sidebar::drag::DropLanes::default());
        assert!(row_room("pinning", &TabId::from("t")).is_none());
    }

    #[test]
    fn the_landing_slot_is_the_open_gap() {
        let frames = vec![frame("a", 0.0, false), frame("c", 74.0, false)];
        let source = frame("b", 37.0, false);
        let gap = DropSpot::BeforeRow(TabId::from("c"));
        assert_eq!(
            slot_of(&frames, Some(&source), Some(&gap), m()),
            Some(point(9.0, 37.0))
        );
    }

    #[test]
    fn the_waiting_split_row_keeps_an_adjacent_gap() {
        let frames = vec![frame("a", 0.0, false), frame("b", 37.0, false)];
        let before_b = DropSpot::BeforeRow(TabId::from("b"));
        assert!(gap_beside(&frames, Some(&before_b), &TabId::from("a")));
        assert!(gap_beside(&frames, Some(&before_b), &TabId::from("b")));
        assert!(!gap_beside(
            &frames,
            Some(&DropSpot::RowsEnd),
            &TabId::from("a")
        ));
    }

    #[test]
    fn around_a_folded_groups_kept_rows_its_open_gap_aims_inside_its_parent() {
        let in_lane = |id: &str, top: f32, group: &str| RowFrame {
            lane: Lane {
                pinned: false,
                group: Some(GroupId::new(group)),
            },
            ..frame(id, top, false)
        };
        let parent = RowFrame {
            open_group: true,
            ..frame("~group:p", 0.0, false)
        };
        let frames = vec![
            parent,
            in_lane("~group:c", 37.0, "p"),
            in_lane("k", 74.0, "c"),
        ];
        let after_fold = DropSpot::AfterRow(TabId::from("~group:c"));
        assert_eq!(
            aim_rows(&frames, None, Some(&after_fold), 70.0, m()),
            after_fold
        );
        let mut frames = frames;
        frames.push(in_lane("b", 111.0, "p"));
        assert_eq!(
            aim_rows(&frames, None, Some(&after_fold), 116.0, m()),
            DropSpot::BeforeRow(TabId::from("b"))
        );
    }

    #[test]
    fn an_open_group_header_aims_before_the_group_above_its_mid_and_enters_below() {
        let header = RowFrame {
            open_group: true,
            ..frame("~group:g", 0.0, true)
        };
        let frames = vec![header, grouped("a", 37.0), grouped("b", 74.0)];
        assert_eq!(
            aim_section(&frames, None, None, 10.0, m(), true, None),
            DropSpot::BeforeRow(TabId::from("~group:g"))
        );
        assert_eq!(
            aim_section(&frames, None, None, 25.0, m(), true, None),
            DropSpot::BeforeRow(TabId::from("a"))
        );
    }

    #[test]
    fn landing_after_a_collapsed_group_clears_its_peeked_active_tabs() {
        let header = frame("~group:g", 100.0, false);
        let peeked = RowFrame {
            left: 21.0,
            pinned_section: false,
            ..grouped("active", 137.0)
        };
        let next = frame("below", 174.0, false);
        let frames = vec![header, peeked, next];
        let gap = DropSpot::AfterRow(TabId::from("~group:g"));
        assert_eq!(shown_top(&frames[1], &frames, None, Some(&gap), m()), 137.0);
        assert_eq!(shown_top(&frames[2], &frames, None, Some(&gap), m()), 211.0);
        assert_eq!(
            slot_of(&frames, None, Some(&gap), m()),
            Some(point(9.0, 174.0))
        );
        let outer = frame("~group:outer", 100.0, false);
        let inner = RowFrame {
            left: 21.0,
            lane: Lane {
                pinned: false,
                group: Some(GroupId::new("outer")),
            },
            ..frame("~group:inner", 137.0, false)
        };
        let deep = RowFrame {
            left: 33.0,
            lane: Lane {
                pinned: false,
                group: Some(GroupId::new("inner")),
            },
            ..frame("deep-active", 174.0, false)
        };
        let after = frame("after", 211.0, false);
        let nested = vec![outer, inner, deep, after];
        let outer_gap = DropSpot::AfterRow(TabId::from("~group:outer"));
        assert_eq!(
            slot_of(&nested, None, Some(&outer_gap), m()),
            Some(point(9.0, 211.0))
        );
    }
}
