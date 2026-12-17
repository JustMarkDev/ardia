use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_state::{GroupId, TabId, WindowId};

use crate::sidebar::drag::{
    PreviewLook, SPLIT_HOLD_DEBOUNCE_MS, SPLIT_REST_SLOP, SPLIT_STAGE_DEBOUNCE_MS, SplitHalf,
};
use crate::sidebar::drag_motion::{MORPH_OMEGA, Preview, ROOM_OMEGA, Slide, aim_preview};
use crate::sidebar::motion_clock;
use crate::sidebar::strip_layout::{GAP, STRIP_HEIGHT, Slot};

pub const INCOMING_REACH: f32 = 24.0;
pub const STRIP_LIFT_SLOP: f32 = 16.0;
pub const HOLD_BAND: f32 = 0.25;
pub const HELD_BAND: f32 = 0.10;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl ScreenRect {
    pub fn contains(&self, point: (f32, f32)) -> bool {
        point.0 >= self.x
            && point.0 < self.x + self.w
            && point.1 >= self.y
            && point.1 < self.y + self.h
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum SlotKind {
    Tab(TabId),
    Split {
        lead: TabId,
        panes: Vec<TabId>,
        full: bool,
        stacked: bool,
    },
    Group {
        id: GroupId,
        chip_width: f32,
        collapsed: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct StripSlot {
    pub key: String,
    pub left: f32,
    pub width: f32,
    pub tabs: Vec<TabId>,
    pub kind: SlotKind,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StripSnapshot {
    pub origin_x: f32,
    pub strip_bottom: f32,
    pub hold_groups: bool,
    pub reduced_motion: bool,
    pub default_width: f32,
    pub slots: Vec<StripSlot>,
}

impl StripSnapshot {
    fn contains(&self, tab: &TabId) -> bool {
        self.slots
            .iter()
            .any(|slot| !matches!(slot.kind, SlotKind::Group { .. }) && slot.tabs.contains(tab))
    }

    fn tab_index(&self, tab: &TabId) -> Option<usize> {
        self.slots
            .iter()
            .position(|slot| matches!(&slot.kind, SlotKind::Tab(id) if id == tab))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StripSpot {
    Move(usize),
    Group(TabId),
    IntoGroup(GroupId),
    Split(TabId, SplitHalf),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum HoldTarget {
    Tab(TabId),
    Group(GroupId),
}

#[derive(Clone, Debug)]
struct HoldRest {
    target: HoldTarget,
    at: (f32, f32),
    since: Instant,
    armed: bool,
    split: bool,
    due: Option<Instant>,
}

#[derive(Clone, Debug)]
struct GroupHoldPreview {
    target: HoldTarget,
    shown: Slide,
}

#[derive(Clone, Debug)]
pub struct LocalDrag {
    pub tab: TabId,
    pub from: Option<usize>,
    pub from_split: Vec<TabId>,
    pub drag_width: f32,
    pub pointer: (f32, f32),
    pub grab: f32,
    pub lifted: bool,
    pub gap: Option<usize>,
    pub spot: Option<StripSpot>,
    pub hold_groups: bool,
    pub reduced_motion: bool,
    pub slots: Vec<StripSlot>,
    pub origin_x: f32,
    pub strip_bottom: f32,
    shifts: Vec<Slide>,
    rest: Option<HoldRest>,
    split_preview: Option<Preview>,
    group_preview: Option<GroupHoldPreview>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LocalDrop {
    pub tab: TabId,
    pub from: Option<usize>,
    pub from_split: Vec<TabId>,
    pub spot: StripSpot,
    pub slots: Vec<StripSlot>,
}

#[derive(Clone, Debug, Default)]
pub struct LandedMotion {
    pub offsets: HashMap<String, f32>,
}

#[derive(Default)]
pub struct CrossDrag {
    pub tab: Option<TabId>,
    pub from: Option<WindowId>,
    pub point: Option<(f32, f32)>,
    pub windows: HashMap<WindowId, ScreenRect>,
    window_order: Arc<Vec<WindowId>>,
    floating_windows: HashSet<WindowId>,
    hidden_windows: HashSet<WindowId>,
    pub inserts: HashMap<WindowId, usize>,
    pub external: HashMap<WindowId, ((f32, f32), Instant)>,
    snapshots: HashMap<WindowId, Box<dyn FnOnce() -> StripSnapshot>>,
    pub locals: HashMap<WindowId, LocalDrag>,
    pub landed: HashMap<WindowId, LandedMotion>,
}

thread_local! {
    static CROSS: RefCell<CrossDrag> = RefCell::new(CrossDrag::default());
}

pub fn with<R>(f: impl FnOnce(&mut CrossDrag) -> R) -> R {
    CROSS.with(|c| f(&mut c.borrow_mut()))
}

pub(crate) fn forget_window(window: &WindowId) {
    with(|c| {
        c.windows.remove(window);
        c.floating_windows.remove(window);
        c.hidden_windows.remove(window);
        c.inserts.remove(window);
        c.external.remove(window);
        c.snapshots.remove(window);
        c.locals.remove(window);
        c.landed.remove(window);
    });
}

#[cfg(test)]
pub(crate) fn kept_for(window: &WindowId) -> Vec<(&'static str, usize)> {
    with(|c| {
        let kept = |name, present: bool| (name, usize::from(present));
        vec![
            kept("strip_drag::CROSS.windows", c.windows.contains_key(window)),
            kept(
                "strip_drag::CROSS.floating_windows",
                c.floating_windows.contains(window),
            ),
            kept("strip_drag::CROSS.inserts", c.inserts.contains_key(window)),
            kept(
                "strip_drag::CROSS.external",
                c.external.contains_key(window),
            ),
            kept(
                "strip_drag::CROSS.snapshots",
                c.snapshots.contains_key(window),
            ),
            kept("strip_drag::CROSS.locals", c.locals.contains_key(window)),
            kept("strip_drag::CROSS.landed", c.landed.contains_key(window)),
        ]
    })
}

pub fn note_bounds(window: &WindowId, rect: ScreenRect) {
    with(|c| {
        c.windows.insert(window.clone(), rect);
    });
}

pub fn note_window_order(front_to_back: Arc<Vec<WindowId>>) {
    with(|c| c.window_order = front_to_back);
}

pub fn note_window_visibility(window: &WindowId, visible: bool) {
    with(|c| {
        if visible {
            c.hidden_windows.remove(window);
        } else {
            c.hidden_windows.insert(window.clone());
            c.inserts.remove(window);
        }
    });
}

pub fn window_floating(window: &WindowId) -> bool {
    CROSS.with_borrow(|c| c.floating_windows.contains(window))
}

pub fn note_window_floating(window: &WindowId, floating: bool) {
    with(|c| {
        if floating {
            c.floating_windows.insert(window.clone());
        } else {
            c.floating_windows.remove(window);
        }
    });
}

pub fn active(window: &WindowId) -> bool {
    with(|c| c.locals.contains_key(window))
}

pub fn defer_strip(window: &WindowId, snapshot: impl FnOnce() -> StripSnapshot + 'static) {
    with(|c| c.snapshots.insert(window.clone(), Box::new(snapshot)));
}

pub(super) fn take_snapshot(window: &WindowId) -> Option<StripSnapshot> {
    let snapshot = with(|c| c.snapshots.remove(window))?;
    Some(snapshot())
}

pub fn note_strip(window: &WindowId, snapshot: StripSnapshot) {
    with(|c| {
        if let Some(local) = c.locals.get_mut(window) {
            local.origin_x = snapshot.origin_x;
            local.strip_bottom = snapshot.strip_bottom;
            local.hold_groups = snapshot.hold_groups;
            local.reduced_motion = snapshot.reduced_motion;
            let same_keys = local.slots.len() == snapshot.slots.len()
                && local
                    .slots
                    .iter()
                    .zip(&snapshot.slots)
                    .all(|(old, new)| old.key == new.key);
            if !same_keys {
                if !snapshot.contains(&local.tab) {
                    c.locals.remove(window);
                    return;
                }
                local.from = snapshot.tab_index(&local.tab);
                local.shifts = (0..snapshot.slots.len())
                    .map(|_| Slide::resting(0.0, ROOM_OMEGA))
                    .collect();
                local.rest = None;
                local.split_preview = None;
                local.group_preview = None;
                let max_gap = snapshot
                    .slots
                    .len()
                    .saturating_sub(usize::from(local.from.is_some()));
                local.gap = local.gap.map(|g| g.min(max_gap));
                local.spot = local.gap.map(StripSpot::Move);
            }
            local.slots = snapshot.slots;
            local.drag_width = local
                .from
                .and_then(|i| local.slots.get(i))
                .map_or(snapshot.default_width, |s| s.width);
        }
    });
}

pub fn take_landed(window: &WindowId) -> Option<LandedMotion> {
    with(|c| c.landed.remove(window))
}

pub fn begin_local(
    window: &WindowId,
    tab: &TabId,
    from_split: Vec<TabId>,
    pointer: (f32, f32),
    grab: f32,
) {
    let Some(snapshot) = take_snapshot(window) else {
        return;
    };
    with(|c| {
        if !snapshot.contains(tab) {
            return;
        }
        let from = snapshot.tab_index(tab);
        let drag_width = from
            .and_then(|i| snapshot.slots.get(i))
            .map_or(snapshot.default_width, |s| s.width);
        let shifts = (0..snapshot.slots.len())
            .map(|_| Slide::resting(0.0, ROOM_OMEGA))
            .collect();
        c.locals.insert(
            window.clone(),
            LocalDrag {
                tab: tab.clone(),
                from,
                from_split,
                drag_width,
                pointer,
                grab,
                lifted: false,
                gap: from,
                spot: from.map(StripSpot::Move),
                hold_groups: snapshot.hold_groups,
                reduced_motion: snapshot.reduced_motion,
                slots: snapshot.slots,
                origin_x: snapshot.origin_x,
                strip_bottom: snapshot.strip_bottom,
                shifts,
                rest: None,
                split_preview: None,
                group_preview: None,
            },
        );
    });
}

pub fn local_dragged(window: &WindowId) -> Option<TabId> {
    with(|c| c.locals.get(window).map(|d| d.tab.clone()))
}

pub fn local_hidden_slot(window: &WindowId) -> Option<usize> {
    with(|c| {
        let drag = c.locals.get(window)?;
        (!drag.lifted).then_some(drag.from).flatten()
    })
}

pub fn cancel_local(window: &WindowId) {
    with(|c| {
        c.locals.remove(window);
    });
}

pub fn take_local_drop(window: &WindowId, now: Instant) -> Option<LocalDrop> {
    with(|c| {
        let drag = c.locals.remove(window)?;
        if drag.lifted {
            return None;
        }
        let spot = drag.spot?;
        let ghost = drag.pointer.0 - drag.grab - drag.origin_x;
        let offsets = drag
            .slots
            .iter()
            .enumerate()
            .filter(|(i, _)| drag.from_split.len() < 2 || Some(*i) != drag.from)
            .map(|(i, slot)| match drag.from {
                Some(from) if from == i => (slot.key.clone(), ghost - slot.left),
                _ => (slot.key.clone(), drag.shifts[i].value(now)),
            })
            .collect();
        c.landed.insert(window.clone(), LandedMotion { offsets });
        Some(LocalDrop {
            tab: drag.tab,
            from: drag.from,
            from_split: drag.from_split,
            spot,
            slots: drag.slots,
        })
    })
}

fn slot_shift_target(
    index: usize,
    from: Option<usize>,
    gap: Option<usize>,
    lifted: bool,
    drag_width: f32,
) -> f32 {
    if lifted {
        return 0.0;
    }
    let pitch = drag_width + GAP;
    match (from, gap) {
        (Some(f), Some(to)) => {
            if f < to && index > f && index <= to {
                -pitch
            } else if to < f && index >= to && index < f {
                pitch
            } else {
                0.0
            }
        }
        (None, Some(to)) if index >= to => pitch,
        _ => 0.0,
    }
}

fn shown_left(drag: &LocalDrag, index: usize) -> f32 {
    drag.slots[index].left
        + slot_shift_target(index, drag.from, drag.gap, drag.lifted, drag.drag_width)
}

fn gap_beside_slot(index: usize, from: Option<usize>, gap: Option<usize>) -> bool {
    let Some(to) = gap else {
        return false;
    };
    let rem_pos = match from {
        Some(f) if index > f => index - 1,
        _ => index,
    };
    to == rem_pos || to == rem_pos + 1
}

fn aim_gap(drag: &LocalDrag, sx: f32) -> usize {
    drag.slots
        .iter()
        .enumerate()
        .filter(|(i, _)| Some(*i) != drag.from)
        .filter(|(i, slot)| shown_left(drag, *i) + slot.width / 2.0 < sx)
        .count()
}

fn hold_hit(
    drag: &LocalDrag,
    sx: f32,
    band: f32,
    only_target: Option<&HoldTarget>,
) -> Option<(usize, HoldTarget, SplitHalf)> {
    for (i, slot) in drag.slots.iter().enumerate() {
        if Some(i) == drag.from {
            continue;
        }
        let left = shown_left(drag, i);
        match &slot.kind {
            SlotKind::Tab(id) => {
                if id == &drag.tab || drag.from_split.contains(id) {
                    continue;
                }
                let target = HoldTarget::Tab(id.clone());
                if only_target.is_some_and(|want| want != &target) {
                    continue;
                }
                let inset = slot.width * band;
                if sx > left + inset && sx < left + slot.width - inset {
                    let half = if sx < left + slot.width / 2.0 {
                        SplitHalf::Left
                    } else {
                        SplitHalf::Right
                    };
                    return Some((i, target, half));
                }
            }
            SlotKind::Split {
                lead, panes, full, ..
            } => {
                if panes.contains(&drag.tab) || (*full && !drag.hold_groups) {
                    continue;
                }
                let target = HoldTarget::Tab(lead.clone());
                if only_target.is_some_and(|want| want != &target) {
                    continue;
                }
                let inset = slot.width * band;
                if sx > left + inset && sx < left + slot.width - inset {
                    let half = if sx < left + slot.width / 2.0 {
                        SplitHalf::Left
                    } else {
                        SplitHalf::Right
                    };
                    return Some((i, target, half));
                }
            }
            SlotKind::Group {
                id,
                chip_width,
                collapsed,
            } => {
                if slot.tabs.contains(&drag.tab) {
                    continue;
                }
                let target = HoldTarget::Group(id.clone());
                if only_target.is_some_and(|want| want != &target) {
                    continue;
                }
                let hit_width = if *collapsed { slot.width } else { *chip_width };
                let inset = hit_width * band;
                if sx > left + inset && sx < left + hit_width - inset {
                    return Some((i, target, SplitHalf::Right));
                }
            }
        }
    }
    None
}

fn two_stage_hold(rest: &mut HoldRest, can_split: bool, now: Instant) -> (bool, Option<Duration>) {
    let arm = Duration::from_millis(SPLIT_HOLD_DEBOUNCE_MS);
    let split = Duration::from_millis(SPLIT_STAGE_DEBOUNCE_MS);
    let over = now.saturating_duration_since(rest.since);
    if over >= arm && !rest.armed {
        rest.armed = true;
    }
    if can_split && over >= split && !rest.split {
        rest.split = true;
    }
    let threshold = if over < arm {
        arm
    } else if can_split {
        split
    } else {
        return (rest.armed, None);
    };
    let pending = rest.due.is_some_and(|due| now < due);
    let next = (over < threshold && !pending).then(|| threshold - over + Duration::from_millis(5));
    if let Some(after) = next {
        rest.due = Some(now + after);
    }
    (rest.armed, next)
}

fn aim_group_preview(
    preview: &mut Option<GroupHoldPreview>,
    target: Option<&HoldTarget>,
    now: Instant,
) {
    match (preview.as_mut(), target) {
        (Some(p), Some(target)) if &p.target == target => {
            p.shown.aim(1.0, now);
        }
        (_, Some(target)) => {
            let mut shown = Slide::resting(0.0, MORPH_OMEGA);
            shown.aim(1.0, now);
            *preview = Some(GroupHoldPreview {
                target: target.clone(),
                shown,
            });
        }
        (Some(p), None) => {
            p.shown.aim(0.0, now);
            if !p.shown.moving(now) && p.shown.value(now) <= 1e-3 {
                *preview = None;
            }
        }
        (None, None) => {}
    }
}

fn update_local(
    drag: &mut LocalDrag,
    pointer: (f32, f32),
    now: Instant,
) -> (bool, Option<Duration>) {
    let before_spot = drag.spot.clone();
    let before_gap = drag.gap;
    let before_lifted = drag.lifted;
    drag.pointer = pointer;
    let lifted = pointer.1 > drag.strip_bottom + STRIP_LIFT_SLOP;
    drag.lifted = lifted;
    let mut hold: Option<Duration> = None;

    if lifted {
        drag.rest = None;
        drag.spot = None;
    } else {
        let sx = pointer.0 - drag.origin_x;
        let offered = hold_hit(drag, sx, HOLD_BAND, None).or_else(|| {
            let rest = drag.rest.as_ref().filter(|r| {
                r.armed || (drag.hold_groups && matches!(r.target, HoldTarget::Tab(_)))
            })?;
            hold_hit(drag, sx, HELD_BAND, Some(&rest.target))
        });

        let mut armed: Option<(HoldTarget, SplitHalf)> = None;
        let mut waiting_slot: Option<usize> = None;

        match offered {
            Some((slot_idx, target, half)) => {
                let is_group_target = matches!(target, HoldTarget::Group(_));
                let can_split = !matches!(
                    &drag.slots[slot_idx].kind,
                    SlotKind::Split { full: true, .. }
                );
                let two_stage = drag.hold_groups && !is_group_target;
                if two_stage {
                    if !drag.rest.as_ref().is_some_and(|r| r.target == target) {
                        drag.rest = Some(HoldRest {
                            target: target.clone(),
                            at: pointer,
                            since: now,
                            armed: false,
                            split: false,
                            due: None,
                        });
                    }
                    if let Some(rest) = drag.rest.as_mut() {
                        let (armed_now, next) = two_stage_hold(rest, can_split, now);
                        hold = next;
                        if armed_now {
                            armed = Some((target, half));
                        } else {
                            waiting_slot = Some(slot_idx);
                        }
                    }
                } else {
                    let (ready, started) = match &drag.rest {
                        Some(rest) if rest.target == target => {
                            let dx = pointer.0 - rest.at.0;
                            let dy = pointer.1 - rest.at.1;
                            let still = dx.hypot(dy) <= SPLIT_REST_SLOP;
                            let ready = rest.armed
                                || (still
                                    && now.saturating_duration_since(rest.since)
                                        >= Duration::from_millis(SPLIT_HOLD_DEBOUNCE_MS));
                            if ready || still {
                                (ready, false)
                            } else {
                                (false, true)
                            }
                        }
                        _ => (false, true),
                    };
                    if started {
                        drag.rest = Some(HoldRest {
                            target: target.clone(),
                            at: pointer,
                            since: now,
                            armed: false,
                            split: false,
                            due: None,
                        });
                        hold = Some(Duration::from_millis(SPLIT_HOLD_DEBOUNCE_MS + 5));
                    }
                    if ready {
                        if let Some(rest) = drag.rest.as_mut() {
                            rest.armed = true;
                        }
                        armed = Some((target, half));
                    } else {
                        waiting_slot = Some(slot_idx);
                    }
                }
            }
            None => drag.rest = None,
        }

        if let Some((target, half)) = armed {
            drag.spot = Some(match target {
                HoldTarget::Group(id) => StripSpot::IntoGroup(id),
                HoldTarget::Tab(id) => {
                    if drag.hold_groups && !drag.rest.as_ref().is_some_and(|r| r.split) {
                        StripSpot::Group(id)
                    } else {
                        StripSpot::Split(id, half)
                    }
                }
            });
        } else if !waiting_slot.is_some_and(|idx| {
            !before_lifted
                && drag.spot.is_some()
                && !matches!(
                    drag.spot,
                    Some(StripSpot::Split(..) | StripSpot::Group(_) | StripSpot::IntoGroup(_))
                )
                && gap_beside_slot(idx, drag.from, drag.gap)
        }) {
            let next_gap = aim_gap(drag, sx);
            if drag.gap != Some(next_gap) && !before_lifted {
                crate::primitives::haptics::reorder_tick();
            }
            drag.gap = Some(next_gap);
            drag.spot = Some(StripSpot::Move(next_gap));
        }
    }

    let mut moved = false;
    for (i, slide) in drag.shifts.iter_mut().enumerate() {
        let target = slot_shift_target(i, drag.from, drag.gap, drag.lifted, drag.drag_width);
        if drag.reduced_motion {
            if (slide.to - target).abs() > 1e-3 || (slide.from - target).abs() > 1e-3 {
                *slide = Slide::resting(target, ROOM_OMEGA);
                moved = true;
            }
        } else {
            moved |= slide.aim(target, now);
        }
    }

    let split_arm = match &drag.spot {
        Some(StripSpot::Split(tab, half)) => Some((tab, *half)),
        _ => None,
    };
    if drag.reduced_motion {
        drag.split_preview = split_arm.map(|(tab, half)| Preview {
            tab: tab.clone(),
            half,
            shown: Slide::resting(1.0, MORPH_OMEGA),
            to_left: Slide::resting(if half == SplitHalf::Left { 1.0 } else { 0.0 }, MORPH_OMEGA),
        });
    } else {
        aim_preview(&mut drag.split_preview, split_arm, now);
    }

    let group_arm = match &drag.spot {
        Some(StripSpot::Group(tab)) => Some(HoldTarget::Tab(tab.clone())),
        Some(StripSpot::IntoGroup(id)) => Some(HoldTarget::Group(id.clone())),
        _ => None,
    };
    if drag.reduced_motion {
        drag.group_preview = group_arm.map(|target| GroupHoldPreview {
            target,
            shown: Slide::resting(1.0, MORPH_OMEGA),
        });
    } else {
        aim_group_preview(&mut drag.group_preview, group_arm.as_ref(), now);
    }

    let changed =
        moved || before_spot != drag.spot || before_gap != drag.gap || before_lifted != drag.lifted;
    (changed, hold)
}

pub fn local_moved(
    window: &WindowId,
    pointer: (f32, f32),
    now: Instant,
) -> (bool, Option<Duration>) {
    with(|c| {
        let Some(drag) = c.locals.get_mut(window) else {
            return (false, None);
        };
        update_local(drag, pointer, now)
    })
}

pub fn retarget_local(window: &WindowId, now: Instant) -> (bool, Option<Duration>) {
    with(|c| {
        let Some(drag) = c.locals.get_mut(window) else {
            return (false, None);
        };
        let pointer = drag.pointer;
        update_local(drag, pointer, now)
    })
}

pub fn slot_offset(window: &WindowId, index: usize, now: Instant) -> f32 {
    with(|c| {
        c.locals
            .get(window)
            .and_then(|drag| drag.shifts.get(index))
            .map_or(0.0, |slide| slide.value(now))
    })
}

pub fn local_moving(window: &WindowId, now: Instant) -> bool {
    with(|c| {
        c.locals.get(window).is_some_and(|drag| {
            drag.shifts.iter().any(|s| s.moving(now))
                || drag
                    .split_preview
                    .as_ref()
                    .is_some_and(|p| p.shown.moving(now) || p.to_left.moving(now))
                || drag
                    .group_preview
                    .as_ref()
                    .is_some_and(|p| p.shown.moving(now))
        })
    })
}

pub fn split_preview(
    window: &WindowId,
    tab: &TabId,
    width: f32,
    now: Instant,
) -> Option<PreviewLook> {
    with(|c| {
        let drag = c.locals.get(window)?;
        let p = drag.split_preview.as_ref().filter(|p| &p.tab == tab)?;
        let shown = p.shown.value(now);
        let moving = p.shown.moving(now) || p.to_left.moving(now);
        (shown > 0.0 || moving).then_some(PreviewLook {
            half: p.half,
            shown,
            to_left: p.to_left.value(now),
            moving,
            width: Some(width),
        })
    })
}

pub fn group_preview(window: &WindowId, tab: &TabId, now: Instant) -> Option<(f32, bool)> {
    with(|c| {
        let drag = c.locals.get(window)?;
        let p = drag
            .group_preview
            .as_ref()
            .filter(|p| matches!(&p.target, HoldTarget::Tab(t) if t == tab))?;
        let shown = p.shown.value(now);
        let moving = p.shown.moving(now);
        (shown > 0.0 || moving).then_some((shown, moving))
    })
}

pub fn into_group_preview(window: &WindowId, group: &GroupId, now: Instant) -> Option<(f32, bool)> {
    with(|c| {
        let drag = c.locals.get(window)?;
        let p = drag
            .group_preview
            .as_ref()
            .filter(|p| matches!(&p.target, HoldTarget::Group(g) if g == group))?;
        let shown = p.shown.value(now);
        let moving = p.shown.moving(now);
        (shown > 0.0 || moving).then_some((shown, moving))
    })
}

pub fn moved(window: &WindowId, tab: &TabId, point: (f32, f32)) -> bool {
    with(|c| {
        let was_over = c.point.and_then(|p| over(c, p, &c.window_order)).cloned();
        c.tab = Some(tab.clone());
        c.from = Some(window.clone());
        c.point = Some(point);
        let now_over = over(c, point, &c.window_order).cloned();
        let entered = now_over.as_ref().filter(|w| *w != window);
        if entered.is_some() && entered != was_over.as_ref().filter(|w| *w != window) {
            crate::primitives::haptics::reorder_tick();
        }
        was_over != now_over || now_over.as_ref().is_some_and(|w| w != window)
    })
}

fn over<'a>(c: &'a CrossDrag, point: (f32, f32), order: &[WindowId]) -> Option<&'a WindowId> {
    if let Some(source) = c.from.as_ref().filter(|id| {
        !c.hidden_windows.contains(*id)
            && c.windows.get(*id).is_some_and(|rect| rect.contains(point))
    }) {
        return Some(source);
    }
    c.windows
        .iter()
        .filter(|(id, rect)| !c.hidden_windows.contains(*id) && rect.contains(point))
        .map(|(id, _)| id)
        .min_by_key(|id| {
            let priority = order.iter().position(|window| window == *id);
            (
                !c.floating_windows.contains(*id),
                priority.unwrap_or(usize::MAX),
                *id,
            )
        })
}

pub fn incoming(window: &WindowId, focus_order: &[WindowId]) -> Option<(f32, f32)> {
    with(|c| {
        let point = c.point?;
        if c.from.as_ref() == Some(window)
            || c.tab.is_none()
            || over(c, point, focus_order) != Some(window)
        {
            return None;
        }
        let rect = c.windows.get(window)?;
        Some((point.0 - rect.x, point.1 - rect.y))
    })
}

pub const EXTERNAL_LINGER_WINDOW: Duration = Duration::from_millis(200);

pub fn external_moved(window: &WindowId, point: (f32, f32)) {
    with(|c| {
        c.external
            .insert(window.clone(), (point, motion_clock::now()));
    });
}

pub fn external(window: &WindowId) -> Option<(f32, f32)> {
    with(|c| {
        let (point, at) = c.external.get(window).copied()?;
        if motion_clock::since(at) > EXTERNAL_LINGER_WINDOW {
            c.external.remove(window);
            return None;
        }
        Some(point)
    })
}

pub fn external_dropped(window: &WindowId) -> Option<usize> {
    with(|c| {
        c.external.remove(window);
        c.inserts.get(window).copied()
    })
}

pub fn set_insert(window: &WindowId, index: Option<usize>) {
    with(|c| match index {
        Some(i) => {
            c.inserts.insert(window.clone(), i);
        }
        None => {
            c.inserts.remove(window);
        }
    });
}

pub struct Landing {
    pub tab: TabId,
    pub window: WindowId,
    pub index: Option<usize>,
}

pub enum Release {
    Across(Landing),
    Outside { tab: TabId, at: (f32, f32) },
}

#[cfg(test)]
pub fn has_cross_for(window: &WindowId) -> bool {
    with(|c| c.from.as_ref() == Some(window) && c.tab.is_some())
}

pub fn cancel_cross(window: &WindowId) -> bool {
    with(|c| {
        if c.from.as_ref() != Some(window) {
            return false;
        }
        c.tab = None;
        c.from = None;
        c.point = None;
        c.inserts.clear();
        true
    })
}

pub fn release(window: &WindowId, focus_order: &[WindowId]) -> Option<Release> {
    with(|c| {
        if c.from.as_ref() != Some(window) {
            return None;
        }
        let tab = c.tab.take()?;
        let point = c.point.take();
        let target = point.and_then(|p| over(c, p, focus_order)).cloned();
        let index = target.as_ref().and_then(|w| c.inserts.get(w).copied());
        c.from = None;
        c.inserts.clear();
        let point = point?;
        if let Some(target) = &target
            && c.windows.iter().any(|(id, rect)| {
                id != target && !c.hidden_windows.contains(id) && rect.contains(point)
            })
        {
            ardia_telemetry::counts::count(if target == window {
                "tab_drag_releases_kept_in_overlapping_windows"
            } else {
                "tab_drag_releases_to_frontmost_window"
            });
        }
        match target {
            Some(target) if target == *window => None,
            Some(target) => Some(Release::Across(Landing {
                tab,
                window: target,
                index,
            })),
            None => {
                let source = c.windows.get(window)?;
                Some(Release::Outside {
                    tab,
                    at: (point.0 - source.x, point.1 - source.y),
                })
            }
        }
    })
}

pub fn incoming_index(
    slots: &[Slot],
    x: Option<f32>,
    y: f32,
    pinned_group: &dyn Fn(&TabId) -> bool,
) -> Option<usize> {
    let x = x?;
    if y > STRIP_HEIGHT + INCOMING_REACH {
        return None;
    }
    let mut index = slots.iter().filter(|s| s.left + s.width / 2.0 < x).count();
    while index < slots.len() && slots[index].tabs.first().is_some_and(pinned_group) {
        index += 1;
    }
    Some(index)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32) -> ScreenRect {
        ScreenRect {
            x,
            y,
            w: 500.0,
            h: 400.0,
        }
    }

    fn ms(now: Instant, delta: u64) -> Instant {
        now + Duration::from_millis(delta)
    }

    fn tab_snapshot(ids: &[&str], hold_groups: bool) -> StripSnapshot {
        StripSnapshot {
            origin_x: 100.0,
            strip_bottom: STRIP_HEIGHT,
            hold_groups,
            reduced_motion: false,
            default_width: 100.0,
            slots: ids
                .iter()
                .enumerate()
                .map(|(i, id)| StripSlot {
                    key: (*id).to_owned(),
                    left: i as f32 * (100.0 + GAP),
                    width: 100.0,
                    tabs: vec![TabId::new(*id)],
                    kind: SlotKind::Tab(TabId::new(*id)),
                })
                .collect(),
        }
    }

    fn start_local(name: &str, snap: StripSnapshot) -> (WindowId, Instant) {
        let w = WindowId::new(name);
        defer_strip(&w, move || snap);
        begin_local(&w, &TabId::new("a"), Vec::new(), (150.0, 20.0), 50.0);
        (w, Instant::now())
    }

    fn pair(a: &str, ax: f32, b: &str, bx: f32, y: f32) -> (WindowId, WindowId) {
        let (wa, wb) = (WindowId::new(a), WindowId::new(b));
        note_bounds(&wa, rect(ax, y));
        note_bounds(&wb, rect(bx, y));
        (wa, wb)
    }

    #[test]
    fn cross_window_overlapping_and_tear_off_releases() {
        let tab = TabId::new("t");
        let (a, b) = pair("a", 0.0, "b", 600.0, 0.0);
        moved(&a, &tab, (100.0, 20.0));
        assert_eq!(incoming(&b, &[]), None);
        assert!(moved(&a, &tab, (700.0, 20.0)));
        assert_eq!(
            (incoming(&b, &[]), incoming(&a, &[])),
            (Some((100.0, 20.0)), None)
        );
        set_insert(&b, Some(2));
        let landing = match release(&a, &[]) {
            Some(Release::Across(l)) => l.index.map(|i| (l.tab, l.window, i)),
            _ => None,
        };
        assert_eq!(
            (landing, incoming(&b, &[])),
            (Some((tab.clone(), b.clone(), 2)), None)
        );
        forget_window(&a);
        forget_window(&b);

        let (a, b) = pair("front", 0.0, "behind", 40.0, 0.0);
        for (source, other) in [(&a, &b), (&b, &a)] {
            moved(source, &tab, (90.0, 120.0));
            assert!(incoming(other, &[]).is_none() && release(source, &[]).is_none());
        }
        forget_window(&a);
        forget_window(&b);

        let (a, b) = pair("tear-a", 0.0, "tear-b", 600.0, 100.0);
        moved(&a, &tab, (100.0, 120.0));
        moved(&a, &tab, (550.0, 160.0));
        match release(&a, &[]) {
            Some(Release::Outside { tab: torn, at }) => {
                assert_eq!((torn, at), (tab.clone(), (550.0, 60.0)))
            }
            _ => panic!("expected tear-off"),
        }
        moved(&a, &tab, (200.0, 150.0));
        assert!(release(&a, &[]).is_none());
        moved(&a, &tab, (700.0, 150.0));
        assert!(matches!(release(&a, &[]), Some(Release::Across(_))));
        forget_window(&a);
        forget_window(&b);
    }

    #[test]
    fn external_drags_and_insert_point_skip_pinned_groups() {
        let w = WindowId::new("x");
        external_moved(&w, (10.0, 5.0));
        assert_eq!(external(&w), Some((10.0, 5.0)));
        set_insert(&w, Some(3));
        assert_eq!((external_dropped(&w), external(&w)), (Some(3), None));

        let slots: Vec<Slot> = (0..3)
            .map(|i| Slot {
                tabs: vec![TabId::new(format!("t{i}"))],
                width: 100.0,
                left: i as f32 * 104.0,
            })
            .collect();
        let none = |_: &TabId| false;
        let first = |t: &TabId| t.as_str() == "t0";
        assert_eq!(incoming_index(&slots, Some(10.0), 20.0, &none), Some(0));
        assert_eq!(incoming_index(&slots, Some(160.0), 20.0, &none), Some(2));
        assert_eq!(incoming_index(&slots, Some(160.0), 90.0, &none), None);
        assert_eq!(incoming_index(&slots, Some(10.0), 20.0, &first), Some(1));
    }

    #[test]
    fn local_reorder_uses_the_latest_scrolled_layout_only_at_drag_start() {
        let w = WindowId::new("scrolled-reorder");
        defer_strip(&w, || panic!("superseded layout"));
        defer_strip(&w, || tab_snapshot(&["a", "b", "c"], false));
        assert!(!active(&w));
        begin_local(&w, &TabId::new("a"), Vec::new(), (150., 20.), 50.);
        assert!(active(&w));
        let mut scrolled = tab_snapshot(&["a", "b", "c"], false);
        scrolled.origin_x -= 104.;
        note_strip(&w, scrolled);
        let now = Instant::now();
        local_moved(&w, (290., 20.), now);
        assert_eq!(take_local_drop(&w, now).unwrap().spot, StripSpot::Move(2));
        assert!(!active(&w));
        forget_window(&w);
    }

    #[test]
    fn local_reorder_lift_return_and_reduced_motion() {
        let (w, now) = start_local("local-reorder", tab_snapshot(&["a", "b", "c"], false));
        assert_eq!(local_hidden_slot(&w), Some(0));
        assert!(local_moved(&w, (290.0, 20.0), now).0);
        let shift = slot_offset(&w, 1, ms(now, 16));
        assert!(shift < 0.0 && shift > -(100.0 + GAP), "{shift}");
        assert_eq!(
            take_local_drop(&w, now).expect("drop").spot,
            StripSpot::Move(1)
        );
        forget_window(&w);

        let below = STRIP_HEIGHT + STRIP_LIFT_SLOP + 5.0;
        let (w, now) = start_local("local-lift", tab_snapshot(&["a", "b", "c"], false));
        local_moved(&w, (290.0, 20.0), now);
        local_moved(&w, (290.0, below), ms(now, 16));
        assert_eq!(local_hidden_slot(&w), None);
        assert!(take_local_drop(&w, ms(now, 32)).is_none());
        forget_window(&w);

        let (w, now) = start_local("local-return", tab_snapshot(&["a", "b", "c"], false));
        local_moved(&w, (290.0, 20.0), now);
        local_moved(&w, (290.0, below), ms(now, 16));
        local_moved(&w, (140.0, 20.0), ms(now, 32));
        assert_eq!(
            take_local_drop(&w, ms(now, 48)).expect("restored").spot,
            StripSpot::Move(0)
        );
        forget_window(&w);

        let mut snap = tab_snapshot(&["a", "b", "c"], false);
        snap.reduced_motion = true;
        let (w, now) = start_local("local-reduced", snap);
        local_moved(&w, (290.0, 20.0), now);
        assert!(!local_moving(&w, now));
        assert_eq!(slot_offset(&w, 1, now), -(100.0 + GAP));
        forget_window(&w);
    }

    #[test]
    fn dwelling_on_a_strip_tab_arms_split_only_when_slot_has_room() {
        let (w, now) = start_local("local-hold", tab_snapshot(&["a", "b", "c"], true));
        assert!(local_moved(&w, (240.0, 20.0), now).1.is_some());
        let (changed, next_hold) = retarget_local(&w, ms(now, SPLIT_HOLD_DEBOUNCE_MS + 10));
        assert!(changed && next_hold.is_some());
        assert!(
            group_preview(&w, &TabId::new("b"), ms(now, SPLIT_HOLD_DEBOUNCE_MS + 30)).is_some()
        );
        assert!(retarget_local(&w, ms(now, SPLIT_STAGE_DEBOUNCE_MS + 10)).0);
        let look = split_preview(
            &w,
            &TabId::new("b"),
            100.0,
            ms(now, SPLIT_STAGE_DEBOUNCE_MS + 30),
        )
        .expect("split preview");
        assert_eq!(look.half, SplitHalf::Left);
        let _ = local_moved(&w, (268.0, 20.0), ms(now, SPLIT_STAGE_DEBOUNCE_MS + 40));
        assert_eq!(
            take_local_drop(&w, ms(now, SPLIT_STAGE_DEBOUNCE_MS + 50))
                .expect("split drop")
                .spot,
            StripSpot::Split(TabId::new("b"), SplitHalf::Right),
        );
        forget_window(&w);

        let mut snap = tab_snapshot(&["a"], false);
        snap.slots.push(StripSlot {
            key: "b".to_owned(),
            left: 100.0 + GAP,
            width: 160.0,
            tabs: vec![TabId::new("b"), TabId::new("c")],
            kind: SlotKind::Split {
                lead: TabId::new("b"),
                panes: vec![TabId::new("b"), TabId::new("c")],
                full: true,
                stacked: false,
            },
        });
        let (w, now) = start_local("local-full-split", snap);
        assert!(local_moved(&w, (280.0, 20.0), now).1.is_none());
        let _ = retarget_local(&w, ms(now, SPLIT_STAGE_DEBOUNCE_MS + 20));
        assert!(
            split_preview(
                &w,
                &TabId::new("b"),
                160.0,
                ms(now, SPLIT_STAGE_DEBOUNCE_MS + 40)
            )
            .is_none()
        );
        forget_window(&w);
    }
}
