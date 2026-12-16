use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use crate::scale::px;
use crate::sidebar::motion_clock;
use ardia_state::model::Orientation;
use ardia_state::splits::{SplitSide, SplitSlot, SplitView};
use ardia_state::windows::BrowserWindow;
use ardia_state::{Action, BrowserState, SplitId, TabId};
use gpui::{
    AnyElement, App, CursorStyle, DispatchPhase, DragMoveEvent, FontWeight, Hsla, IntoElement,
    MouseButton, MouseDownEvent, MouseUpEvent, ParentElement, RenderOnce, SharedString, Styled,
    Window, div, prelude::*,
};

pub use crate::content::held_viewport::{
    HeldSplit, PlacedSpan, Raster, held_split_geometry, place_held_pane, quantize_held_card,
    visible_pane_rects,
};
use crate::msg::Msg;
use crate::primitives::controls::EmptyDrag;
use crate::primitives::icons::{Icon, icon};
use crate::primitives::tokens::space;
use crate::window::chrome::{Chrome, TabDrag};
use crate::window::layout::Rect;

pub const MIN_PANE: f64 = 0.12;
pub const MIN_PANE_POINTS: f32 = 220.0;
pub const HANDLE_SLOP: f32 = 2.0;
pub const HANDLE_THICKNESS: f32 = 4.0;
pub const HANDLE_LENGTH: f32 = 36.0;
pub const HANDLE_HOVER_OPACITY: f32 = 0.32;
pub const HANDLE_DRAG_OPACITY: f32 = 0.55;
pub const FOCUS_RING_WIDTH: f32 = 2.0;
pub const FOCUS_RING_GAP: f32 = 1.0;
pub const SEPARATOR_THICKNESS: f32 = 1.0;
pub const PANE_GROUP: &str = "split-pane";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DividerKind {
    Root(usize),
    Stack,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Divider {
    pub kind: DividerKind,
    pub rect: Rect,
    pub vertical: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SplitHandleDrag {
    pub split: SplitId,
    pub divider: DividerKind,
}

#[derive(Clone, Debug, PartialEq)]
struct HandleGrab {
    split: SplitId,
    divider: DividerKind,
    sizes: Vec<f64>,
    pointer: f32,
}

thread_local! {
    static HANDLE_GRAB: std::cell::RefCell<Option<HandleGrab>> = const { std::cell::RefCell::new(None) };
}

pub(crate) fn cut(total: f32, sizes: &[f64], gap: f32) -> Vec<(f32, f32)> {
    let free = (total - gap * sizes.len().saturating_sub(1) as f32).max(0.0);
    let mut fraction = 0.0;
    let mut edge = 0.0;
    sizes
        .iter()
        .enumerate()
        .map(|(index, share)| {
            let start = edge;
            fraction += share;
            edge = if index + 1 == sizes.len() {
                free
            } else if sizes.len() == 2 {
                (free.floor() * fraction as f32).round()
            } else {
                (f64::from(free) * fraction) as f32
            };
            (start + index as f32 * gap, edge - start)
        })
        .collect()
}

pub(crate) fn build_split_geometry(
    split: &SplitView,
    width: f32,
    height: f32,
    gap: f32,
    cut_x: &impl Fn(&[f64]) -> Vec<(f32, f32)>,
) -> (Vec<(TabId, Rect)>, Vec<Divider>) {
    let horizontal = split.orientation == Orientation::Horizontal;
    let sizes: Vec<f64> = split.slots.iter().map(|slot| slot.size()).collect();
    let main = if horizontal {
        cut_x(&sizes)
    } else {
        cut(height, &sizes, gap)
    };
    let mut panes = Vec::new();
    let mut dividers = Vec::new();
    for (index, (slot, &(start, size))) in split.slots.iter().zip(&main).enumerate() {
        let slot_rect = if horizontal {
            Rect::new(start, 0.0, size, height)
        } else {
            Rect::new(0.0, start, width, size)
        };
        match slot {
            SplitSlot::Pane { tab_id, .. } => panes.push((tab_id.clone(), slot_rect)),
            SplitSlot::Stack {
                stack, stack_sizes, ..
            } => {
                let inner = if horizontal {
                    cut(slot_rect.h, stack_sizes, gap)
                } else {
                    cut_x(stack_sizes)
                };
                for (tab, (s, z)) in stack.iter().zip(inner.iter().copied()) {
                    let rect = if horizontal {
                        Rect::new(slot_rect.x, s, slot_rect.w, z)
                    } else {
                        Rect::new(s, slot_rect.y, z, slot_rect.h)
                    };
                    panes.push((tab.clone(), rect));
                }
                let first = inner.first().map_or(0.0, |(_, z)| *z);
                let inner_gap = inner
                    .get(1)
                    .map_or(gap, |(next, _)| (*next - first).max(0.0));
                dividers.push(Divider {
                    kind: DividerKind::Stack,
                    vertical: !horizontal,
                    rect: if horizontal {
                        Rect::new(slot_rect.x, first, slot_rect.w, inner_gap)
                    } else {
                        Rect::new(first, slot_rect.y, inner_gap, slot_rect.h)
                    },
                });
            }
        }
        if index + 1 < split.slots.len() {
            let next_start = main
                .get(index + 1)
                .map_or(start + size + gap, |&(next, _)| next);
            let divider_span = (next_start - (start + size)).max(0.0);
            dividers.push(Divider {
                kind: DividerKind::Root(index),
                vertical: horizontal,
                rect: if horizontal {
                    Rect::new(start + size, 0.0, divider_span, height)
                } else {
                    Rect::new(0.0, start + size, width, divider_span)
                },
            });
        }
    }
    (panes, dividers)
}

pub fn split_geometry(
    split: &SplitView,
    width: f32,
    height: f32,
    gap: f32,
) -> (Vec<(TabId, Rect)>, Vec<Divider>) {
    build_split_geometry(split, width, height, gap, &|sizes| cut(width, sizes, gap))
}

pub fn pane_rects(split: &SplitView, width: f32, height: f32, gap: f32) -> Vec<(TabId, Rect)> {
    split_geometry(split, width, height, gap).0
}

pub fn handle_rect(divider: &Divider) -> Rect {
    let r = divider.rect;
    if divider.vertical {
        Rect::new(r.x - HANDLE_SLOP, r.y, r.w + 2.0 * HANDLE_SLOP, r.h)
    } else {
        Rect::new(r.x, r.y - HANDLE_SLOP, r.w, r.h + 2.0 * HANDLE_SLOP)
    }
}

pub fn separator_dots(raster: Raster) -> f32 {
    raster.device_dots(SEPARATOR_THICKNESS).max(1.0)
}

fn cross_span(divider: &Divider) -> (f32, f32) {
    let r = divider.rect;
    if divider.vertical {
        (r.x, r.right())
    } else {
        (r.y, r.bottom())
    }
}

fn along_span(divider: &Divider) -> (f32, f32) {
    let r = divider.rect;
    if divider.vertical {
        (r.y, r.bottom())
    } else {
        (r.x, r.right())
    }
}

fn laid_out_gap(divider: &Divider, panes: &[(TabId, Rect)], raster: Raster) -> (f32, f32) {
    let snap = |points: f32| raster.device_dots(points);
    let (near, far) = cross_span(divider);
    let (from, to) = along_span(divider);
    let across = |rect: &Rect| {
        if divider.vertical {
            (rect.x, rect.w, rect.y, rect.bottom())
        } else {
            (rect.y, rect.h, rect.x, rect.right())
        }
    };
    let mut lead_end = None::<f32>;
    let mut trail_start = None::<f32>;
    for (_, rect) in panes {
        let (origin, size, reach_from, reach_to) = across(rect);
        if reach_to <= from || reach_from >= to {
            continue;
        }
        if (origin + size - near).abs() < 0.5 {
            let end = snap(origin) + snap(size);
            lead_end = Some(lead_end.map_or(end, |known| known.max(end)));
        }
        if (origin - far).abs() < 0.5 {
            let start = snap(origin);
            trail_start = Some(trail_start.map_or(start, |known| known.min(start)));
        }
    }
    (
        lead_end.unwrap_or_else(|| snap(near)),
        trail_start.unwrap_or_else(|| snap(far)),
    )
}

pub fn separator_rects(
    panes: &[(TabId, Rect)],
    dividers: &[Divider],
    framed: bool,
    raster: Raster,
) -> Vec<(DividerKind, Rect)> {
    if framed {
        return Vec::new();
    }
    let thickness = separator_dots(raster);
    let snap = |points: f32| raster.device_dots(points);
    let strokes: Vec<(f32, f32)> = dividers
        .iter()
        .map(|divider| {
            let (near, far) = laid_out_gap(divider, panes, raster);
            let stroke = thickness.min((far - near).max(1.0));
            let origin = near + ((far - near - stroke) / 2.0).floor();
            (origin, origin + stroke)
        })
        .collect();
    dividers
        .iter()
        .zip(&strokes)
        .map(|(divider, &(near, far))| {
            let (from, to) = along_span(divider);
            let (cross_from, cross_to) = cross_span(divider);
            let middle = (cross_from + cross_to) / 2.0;
            let (mut start, mut end) = (snap(from), snap(to));
            for (other, &(other_near, other_far)) in dividers.iter().zip(&strokes) {
                let (reach_from, reach_to) = along_span(other);
                if other.vertical == divider.vertical || middle < reach_from || middle > reach_to {
                    continue;
                }
                let (gap_from, gap_to) = cross_span(other);
                if (gap_to - from).abs() < 0.5 {
                    start = other_far;
                }
                if (gap_from - to).abs() < 0.5 {
                    end = other_near;
                }
            }
            let points = |value: f32| raster.points(value);
            let rect = if divider.vertical {
                Rect::new(
                    points(near),
                    points(start),
                    points(far - near),
                    points(end - start),
                )
            } else {
                Rect::new(
                    points(start),
                    points(near),
                    points(end - start),
                    points(far - near),
                )
            };
            (divider.kind, rect)
        })
        .collect()
}

fn pane_separator(kind: DividerKind, rect: Rect, color: Hsla) -> gpui::Stateful<gpui::Div> {
    let key = match kind {
        DividerKind::Root(index) => index,
        DividerKind::Stack => usize::MAX,
    };
    div()
        .id(("split-separator", key))
        .debug_selector(move || match kind {
            DividerKind::Root(index) => format!("split-separator-{index}"),
            DividerKind::Stack => "split-separator-stack".to_owned(),
        })
        .absolute()
        .left(px(rect.x))
        .top(px(rect.y))
        .w(px(rect.w))
        .h(px(rect.h))
        .bg(color)
}

pub fn handle_rects(split: &SplitView, width: f32, height: f32, gap: f32) -> Vec<(usize, Rect)> {
    split_geometry(split, width, height, gap)
        .1
        .iter()
        .filter_map(|d| match d.kind {
            DividerKind::Root(index) => Some((index, handle_rect(d))),
            DividerKind::Stack => None,
        })
        .collect()
}

pub fn resize_shares(
    sizes: &[f64],
    a: usize,
    delta: f32,
    total: f32,
    gap: f32,
) -> Option<Vec<f64>> {
    let b = a.checked_add(1).filter(|b| *b < sizes.len())?;
    if !delta.is_finite() {
        return None;
    }
    let free = f64::from((total - gap * sizes.len().saturating_sub(1) as f32).max(1.0));
    let points: Vec<f64> = sizes.iter().map(|share| share * free).collect();
    let pair = points[a] + points[b];
    let min = f64::from(MIN_PANE_POINTS).min(points[a]).min(points[b]);
    let left = (points[a] + f64::from(delta)).max(min).min(pair - min);
    let mut next = points;
    next[a] = left;
    next[b] = pair - left;
    Some(next.into_iter().map(|p| p / free).collect())
}

fn stack_sizes_of(split: &SplitView) -> Option<[f64; 2]> {
    split.slots.iter().find_map(|slot| match slot {
        SplitSlot::Stack { stack_sizes, .. } => Some(*stack_sizes),
        SplitSlot::Pane { .. } => None,
    })
}

fn divider_sizes(split: &SplitView, divider: DividerKind) -> Vec<f64> {
    match divider {
        DividerKind::Root(_) => split.slots.iter().map(|slot| slot.size()).collect(),
        DividerKind::Stack => stack_sizes_of(split).map(Vec::from).unwrap_or_default(),
    }
}

pub fn evened(split: &SplitView, divider: DividerKind) -> Option<Action> {
    match divider {
        DividerKind::Root(index) => even_pair(split, index).map(|sizes| Action::ResizeSplit {
            split: split.id.clone(),
            sizes,
        }),
        DividerKind::Stack => stack_sizes_of(split).map(|_| Action::RestackSplit {
            split: split.id.clone(),
            stack_sizes: [0.5, 0.5],
        }),
    }
}

pub fn dragged(
    split: &SplitId,
    divider: DividerKind,
    start: &[f64],
    delta: f32,
    total: f32,
    gap: f32,
) -> Option<Action> {
    match divider {
        DividerKind::Root(index) => {
            resize_shares(start, index, delta, total, gap).map(|sizes| Action::ResizeSplit {
                split: split.clone(),
                sizes,
            })
        }
        DividerKind::Stack => resize_shares(start, 0, delta, total, gap)
            .filter(|sizes| sizes.len() == 2)
            .map(|sizes| Action::RestackSplit {
                split: split.clone(),
                stack_sizes: [sizes[0], sizes[1]],
            }),
    }
}

pub fn even_pair(split: &SplitView, handle: usize) -> Option<Vec<f64>> {
    let mut sizes: Vec<f64> = split.slots.iter().map(|slot| slot.size()).collect();
    let next = handle.checked_add(1).filter(|next| *next < sizes.len())?;
    let half = (sizes[handle] + sizes[next]) / 2.0;
    sizes[handle] = half;
    sizes[next] = half;
    Some(sizes)
}

pub fn resized(split: &SplitView, handle: usize, fraction: f64) -> Option<Vec<f64>> {
    let sizes: Vec<f64> = split.slots.iter().map(|slot| slot.size()).collect();
    let next_slot = handle.checked_add(1).filter(|next| *next < sizes.len())?;
    if !fraction.is_finite() {
        return None;
    }
    let before: f64 = sizes[..handle].iter().sum();
    let after = before + sizes[handle] + sizes[next_slot];
    let low = before + MIN_PANE;
    let high = after - MIN_PANE;
    if low > high {
        return None;
    }
    let boundary = fraction.clamp(low, high);
    let mut next = sizes;
    next[handle] = boundary - before;
    next[next_slot] = after - boundary;
    Some(next)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneDropSide {
    Left,
    Right,
    Top,
    Bottom,
    Center,
    Replace,
}

impl PaneDropSide {
    pub const EDGES: [PaneDropSide; 4] = [
        PaneDropSide::Left,
        PaneDropSide::Right,
        PaneDropSide::Top,
        PaneDropSide::Bottom,
    ];
    pub const ALL: [PaneDropSide; 5] = [
        PaneDropSide::Left,
        PaneDropSide::Right,
        PaneDropSide::Top,
        PaneDropSide::Bottom,
        PaneDropSide::Center,
    ];
    pub const EDGES_OR_REPLACE: [PaneDropSide; 5] = [
        PaneDropSide::Left,
        PaneDropSide::Right,
        PaneDropSide::Top,
        PaneDropSide::Bottom,
        PaneDropSide::Replace,
    ];
    pub const REPLACE: [PaneDropSide; 1] = [PaneDropSide::Replace];

    pub fn fills_pane(self) -> bool {
        matches!(self, PaneDropSide::Center | PaneDropSide::Replace)
    }

    pub fn vertical(self) -> bool {
        matches!(self, PaneDropSide::Top | PaneDropSide::Bottom)
    }

    pub fn leading(self) -> bool {
        matches!(self, PaneDropSide::Left | PaneDropSide::Top)
    }

    pub fn glyph(self, stacked: bool) -> Icon {
        match self {
            PaneDropSide::Left => Icon::HalfLeft,
            PaneDropSide::Right => Icon::HalfRight,
            PaneDropSide::Top => Icon::HalfTop,
            PaneDropSide::Bottom => Icon::HalfBottom,
            PaneDropSide::Center if stacked => Icon::SwapVertical,
            PaneDropSide::Center => Icon::SwapHorizontal,
            PaneDropSide::Replace => Icon::ScreenShare,
        }
    }

    pub fn label(self, short: bool) -> &'static str {
        match (self, short) {
            (PaneDropSide::Left, false) => "Add left split",
            (PaneDropSide::Right, false) => "Add right split",
            (PaneDropSide::Top, false) => "Add top split",
            (PaneDropSide::Bottom, false) => "Add bottom split",
            (PaneDropSide::Center, false) => "Swap panes",
            (PaneDropSide::Replace, false) => "Replace tab",
            (PaneDropSide::Left, true) => "Left",
            (PaneDropSide::Right, true) => "Right",
            (PaneDropSide::Top, true) => "Top",
            (PaneDropSide::Bottom, true) => "Bottom",
            (PaneDropSide::Center, true) => "Swap",
            (PaneDropSide::Replace, true) => "Replace",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PaneDrop {
    pub tab: TabId,
    pub side: PaneDropSide,
}

pub const EDGE_BAND_SHARE: f32 = 0.25;
pub const EDGE_BAND_MIN: f32 = 48.0;
pub const EDGE_BAND_MAX: f32 = 180.0;
pub const HELD_SLACK: f32 = 16.0;
pub const DROP_PREVIEW_INSET: f32 = ardia_theme::tokens::space::S;
pub const DROP_PREVIEW_RADIUS: f32 = ardia_theme::tokens::radius::PANEL;
pub const DROP_PREVIEW_FADE: Duration = Duration::from_millis(100);

fn edge_band(length: f32) -> f32 {
    (length * EDGE_BAND_SHARE)
        .clamp(EDGE_BAND_MIN, EDGE_BAND_MAX)
        .min(length / 2.0)
}

fn contains(rect: Rect, x: f32, y: f32) -> bool {
    x >= rect.x && x <= rect.right() && y >= rect.y && y <= rect.bottom()
}

pub fn pane_side_at(
    pane: Rect,
    x: f32,
    y: f32,
    sides: &[PaneDropSide],
    held: Option<PaneDropSide>,
) -> Option<PaneDropSide> {
    let mut best: Option<(PaneDropSide, f32)> = None;
    for side in sides.iter().copied().filter(|s| !s.fills_pane()) {
        let depth = match side {
            PaneDropSide::Left => x - pane.x,
            PaneDropSide::Right => pane.right() - x,
            PaneDropSide::Top => y - pane.y,
            _ => pane.bottom() - y,
        };
        let band = edge_band(if side.vertical() { pane.h } else { pane.w });
        if band <= 0.0 {
            continue;
        }
        let slack = match held {
            Some(h) if h == side => -HELD_SLACK,
            Some(h) if h.fills_pane() => HELD_SLACK,
            _ => 0.0,
        };
        let reach = (depth + slack) / band;
        if reach <= 1.0 && best.is_none_or(|(_, r)| reach < r) {
            best = Some((side, reach));
        }
    }
    best.map(|(side, _)| side)
        .or_else(|| sides.iter().copied().find(|s| s.fills_pane()))
}

pub fn pane_drop_target(
    panes: &[(TabId, Rect)],
    x: f32,
    y: f32,
    current: Option<&PaneDrop>,
    sides: &[PaneDropSide],
) -> Option<PaneDrop> {
    let (tab, pane) = panes.iter().find(|(_, pane)| contains(*pane, x, y))?;
    let held = current.filter(|c| &c.tab == tab).map(|c| c.side);
    pane_side_at(*pane, x, y, sides, held).map(|side| PaneDrop {
        tab: tab.clone(),
        side,
    })
}

pub fn drop_preview_rect(pane: Rect, side: PaneDropSide) -> Rect {
    let inset = DROP_PREVIEW_INSET;
    let whole = Rect::new(
        pane.x + inset,
        pane.y + inset,
        pane.w - inset * 2.0,
        pane.h - inset * 2.0,
    );
    match side {
        PaneDropSide::Center | PaneDropSide::Replace => whole,
        PaneDropSide::Top | PaneDropSide::Bottom => {
            let h = pane.h / 2.0 - inset * 1.5;
            let y = if side == PaneDropSide::Top {
                whole.y
            } else {
                pane.bottom() - inset - h
            };
            Rect::new(whole.x, y, whole.w, h)
        }
        _ => {
            let w = pane.w / 2.0 - inset * 1.5;
            let x = if side == PaneDropSide::Left {
                whole.x
            } else {
                pane.right() - inset - w
            };
            Rect::new(x, whole.y, w, whole.h)
        }
    }
}

pub fn stacked_panes(a: Rect, b: Rect) -> bool {
    let dy = (a.y + a.h / 2.0 - (b.y + b.h / 2.0)).abs();
    let dx = (a.x + a.w / 2.0 - (b.x + b.w / 2.0)).abs();
    dy > dx
}

pub struct DropRules {
    pub sides: &'static [PaneDropSide],
    pub candidates: Vec<(TabId, Rect)>,
}

impl DropRules {
    fn in_span(mut self, [left, right]: [f32; 2]) -> Self {
        self.candidates.retain_mut(|(_, pane)| {
            let exposed_left = pane.x.max(left);
            let exposed_right = pane.right().min(right);
            pane.x = exposed_left;
            pane.w = exposed_right - exposed_left;
            pane.w > 0.0
        });
        self
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DropContext {
    pub droppable: HashSet<TabId>,
    pub recent: Vec<TabId>,
}

impl DropContext {
    pub fn new(state: &BrowserState, window: &BrowserWindow) -> Self {
        let mut tabs: Vec<_> = window
            .tab_ids
            .iter()
            .filter_map(|id| state.tab(id.as_str()))
            .filter(|t| t.profile_id == window.profile_id)
            .collect();
        tabs.sort_by_key(|t| std::cmp::Reverse(t.last_active_at));
        let recent: Vec<TabId> = tabs.into_iter().map(|t| t.id.clone()).collect();
        DropContext {
            droppable: recent.iter().cloned().collect(),
            recent,
        }
    }

    pub fn fallback_for(&self, dragged: &TabId) -> Option<&TabId> {
        self.recent.iter().find(|id| *id != dragged)
    }
}

pub const MAXED_OUT_TITLE: &str = "Cannot Add New Pane";

pub fn maxed_out_message() -> String {
    format!(
        "{MAXED_OUT_TITLE}\nSplit View can show up to {} tabs at once.",
        ardia_state::splits::MAX_SPLIT_PANES
    )
}

pub fn split_maxed_out(state: &ardia_state::BrowserState, window: &str) -> bool {
    state
        .active_tab(window)
        .and_then(|tab| state.split_of(tab.id.as_str()))
        .is_some_and(|split| split.pane_count() >= ardia_state::splits::MAX_SPLIT_PANES)
}

pub fn maxed_out_toast(window: &ardia_state::WindowId) -> Action {
    Action::PushToast {
        window: window.clone(),
        toast: crate::popovers::toast::toast(
            maxed_out_message(),
            ardia_state::windows::ToastKind::Info,
            None,
            crate::sidebar::motion_clock::now_ms(),
        ),
    }
}

pub fn drop_rules(
    ctx: &DropContext,
    panes: &[(TabId, Rect)],
    dragged: &TabId,
) -> Option<DropRules> {
    if !ctx.droppable.contains(dragged) {
        return None;
    }
    if let [(alone, rect)] = panes
        && alone == dragged
    {
        let fallback = ctx.fallback_for(dragged)?;
        return Some(DropRules {
            sides: &PaneDropSide::EDGES,
            candidates: vec![(fallback.clone(), *rect)],
        });
    }
    let split = panes.len() > 1;
    let own_pane = split && panes.iter().any(|(t, _)| t == dragged);
    let full = panes.len() >= ardia_state::splits::MAX_SPLIT_PANES;
    let candidates: Vec<(TabId, Rect)> = panes
        .iter()
        .filter(|(t, _)| t != dragged)
        .cloned()
        .collect();
    let sides: &'static [PaneDropSide] = match (own_pane, split, full) {
        (true, ..) => &PaneDropSide::ALL,
        (false, true, true) => &PaneDropSide::REPLACE,
        (false, true, false) => &PaneDropSide::EDGES_OR_REPLACE,
        (false, false, _) => &PaneDropSide::EDGES,
    };
    (!candidates.is_empty()).then_some(DropRules { sides, candidates })
}

pub fn split_side(side: PaneDropSide) -> Option<SplitSide> {
    match side {
        PaneDropSide::Left => Some(SplitSide::Left),
        PaneDropSide::Right => Some(SplitSide::Right),
        PaneDropSide::Top => Some(SplitSide::Top),
        PaneDropSide::Bottom => Some(SplitSide::Bottom),
        PaneDropSide::Center | PaneDropSide::Replace => None,
    }
}

pub fn note_drop(dragged: &TabId, target: &PaneDrop, panes: &[(TabId, Rect)]) {
    let member = panes.iter().any(|(tab, _)| tab == dragged);
    if target.side == PaneDropSide::Replace {
        ardia_telemetry::counts::count("split_pane_drop_replaces");
        return;
    }
    match split_side(target.side) {
        None => ardia_telemetry::counts::count("split_pane_drag_swaps"),
        Some(_) if member => ardia_telemetry::counts::count("split_pane_drag_redocks"),
        Some(SplitSide::Top | SplitSide::Bottom) => {
            ardia_telemetry::counts::count("split_stacked_drops")
        }
        Some(_) => {}
    }
}

pub fn drop_actions(dragged: &TabId, target: &PaneDrop) -> Vec<Action> {
    if target.side == PaneDropSide::Replace {
        return vec![Action::PutTabInPane {
            pane: target.tab.clone(),
            tab: dragged.clone(),
        }];
    }
    match split_side(target.side) {
        None => vec![Action::SwapPanes {
            a: dragged.clone(),
            b: target.tab.clone(),
        }],
        Some(side) => vec![Action::DropIntoSplit {
            tab: dragged.clone(),
            anchor: target.tab.clone(),
            side,
        }],
    }
}

#[derive(Default)]
struct HeldDrop {
    dragged: Option<TabId>,
    target: Option<PaneDrop>,
    on_page: bool,
    landing: LandingPresence,
    layer: Option<gpui::HitboxLayer>,
    counted_under_band: Option<u64>,
}

impl HeldDrop {
    fn forget(&mut self) {
        self.dragged = None;
        self.target = None;
        self.on_page = false;
        self.counted_under_band = None;
    }
}

pub type Landing = (Rect, PaneDropSide, bool);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LandingPresence {
    shown: Option<Landing>,
    showing: bool,
    from: f32,
    since: Option<std::time::Instant>,
}

impl LandingPresence {
    pub fn aim(&mut self, landing: Option<Landing>, now: std::time::Instant) {
        let showing = landing.is_some();
        if showing != self.showing || self.since.is_none() && showing {
            self.from = self.appear(now);
            self.since = Some(now);
            self.showing = showing;
        }
        if let Some(landing) = landing {
            self.shown = Some(landing);
        }
    }

    pub fn appear(&self, now: std::time::Instant) -> f32 {
        let Some(since) = self.since else {
            return 0.0;
        };
        let t = (now.saturating_duration_since(since).as_secs_f32()
            / DROP_PREVIEW_FADE.as_secs_f32())
        .clamp(0.0, 1.0);
        let (to, eased) = if self.showing {
            (1.0, 1.0 - (1.0 - t).powi(3))
        } else {
            (0.0, t * t)
        };
        self.from + (to - self.from) * eased
    }

    pub fn visible(&self, now: std::time::Instant) -> Option<(Landing, f32)> {
        let appear = self.appear(now);
        if !self.showing && appear <= 0.0 {
            return None;
        }
        self.shown.map(|landing| (landing, appear))
    }

    pub fn moving(&self, now: std::time::Instant) -> bool {
        self.since
            .is_some_and(|since| now.saturating_duration_since(since) < DROP_PREVIEW_FADE)
    }
}

#[derive(IntoElement)]
struct PaneDropTargets {
    panes: Vec<(TabId, Rect)>,
    ctx: Arc<DropContext>,
    emit: crate::msg::Emit,
    window_key: String,
    tears_off: bool,
    area: Rect,
    exposed: [f32; 2],
    page: Rect,
    band: Option<Rect>,
    bar: (Arc<dyn crate::UiHost>, crate::look::Palette),
}

crate::window::forget::window_state! {
    static STRIP_DRAGS: std::collections::HashMap<String, TabId>;
}

pub fn note_strip_drag(window: &str, tab: &TabId) {
    STRIP_DRAGS.with(|d| d.borrow_mut().insert(window.to_owned(), tab.clone()));
}

pub(crate) fn strip_drag(window: &str) -> Option<TabId> {
    STRIP_DRAGS.with(|d| d.borrow().get(window).cloned())
}

pub(crate) fn clear_strip_drag(window: &str) {
    STRIP_DRAGS.with(|d| d.borrow_mut().remove(window));
}

struct DropAim<'a> {
    ctx: &'a DropContext,
    panes: &'a [(TabId, Rect)],
    area: Rect,
    exposed: [f32; 2],
    band: Option<Rect>,
    key: &'a str,
}

impl DropAim<'_> {
    fn apply(
        &self,
        held: &gpui::Entity<HeldDrop>,
        drag: TabId,
        position: gpui::Point<gpui::Pixels>,
        window: &Window,
        cx: &mut App,
    ) -> bool {
        let (x, y) = crate::scale::logical_point(position);
        let (px_, py_) = (x - self.area.x, y - self.area.y);
        let in_band = self.band.is_some_and(|band| band.contains(x, y));
        let covered = self.area.contains(x, y)
            && !in_band
            && held
                .read(cx)
                .layer
                .is_some_and(|layer| !layer.is_hovered_at(position, window));
        let inside = self.area.contains(x, y) && !in_band && !covered;
        let one_tab = crate::sidebar::drag::dragged_folder(self.key).is_none();
        let rules = drop_rules(self.ctx, self.panes, &drag).filter(|_| inside && one_tab);
        let on_page = rules.is_some();
        let next = rules.and_then(|rules| {
            let current = held.read(cx).target.clone();
            let rules = rules.in_span(self.exposed);
            pane_drop_target(&rules.candidates, px_, py_, current.as_ref(), rules.sides)
        });
        let changed = {
            let now = held.read(cx);
            now.target != next || now.on_page != on_page || now.dragged.as_ref() != Some(&drag)
        };
        let paged = crate::sidebar::drag::note_page(self.key, on_page, next.is_some());
        if changed {
            held.update(cx, |held, cx| {
                held.dragged = Some(drag);
                held.target = next;
                held.on_page = on_page;
                cx.notify();
            });
        }
        changed || paged
    }
}

struct PaneLanding {
    held: gpui::Entity<HeldDrop>,
    ctx: Arc<DropContext>,
    panes: Vec<(TabId, Rect)>,
    emit: crate::msg::Emit,
    tears_off: bool,
    bar_host: Arc<dyn crate::UiHost>,
    bar_palette: crate::look::Palette,
    window_key: String,
    area: Rect,
    exposed: [f32; 2],
    page: Rect,
    band: Option<Rect>,
}

impl PaneLanding {
    fn aim_at(
        &self,
        drag: TabId,
        position: gpui::Point<gpui::Pixels>,
        window: &Window,
        cx: &mut App,
    ) -> bool {
        DropAim {
            ctx: &self.ctx,
            panes: &self.panes,
            area: self.area,
            exposed: self.exposed,
            band: self.band,
            key: &self.window_key,
        }
        .apply(&self.held, drag, position, window, cx)
    }

    fn live_tab(&self, cx: &App) -> Option<TabId> {
        let here = crate::sidebar::drag::live_drag(&self.window_key)
            .or_else(|| strip_drag(&self.window_key))?;
        Some(
            cx.active_drag_value::<TabDrag>()
                .map_or(here, |drag| drag.dragged().clone()),
        )
    }

    fn aim_pointer(&self, window: &Window, cx: &mut App) -> bool {
        if !cx.has_active_drag() {
            return false;
        }
        let Some(drag) = self.live_tab(cx) else {
            return false;
        };
        self.aim_at(drag, window.mouse_position(), window, cx)
    }

    fn note_zone_under_band(&self, window: &Window, cx: &mut App) {
        let (x, y) = crate::scale::logical_point(window.mouse_position());
        if !self.band.is_some_and(|band| band.contains(x, y)) {
            return;
        }
        let serial = crate::sidebar::drag::drag_serial(&self.window_key).or(Some(u64::MAX));
        if self.held.read(cx).counted_under_band == serial {
            return;
        }
        self.held
            .update(cx, |held, _| held.counted_under_band = serial);
        ardia_telemetry::counts::add("pane_zone_under_floating_sidebar", 1);
    }

    fn land_unframed(
        &self,
        event: &MouseUpEvent,
        layer: gpui::HitboxLayer,
        window: &mut Window,
        cx: &mut App,
    ) {
        let at = crate::scale::logical_point(event.position);
        if event.button != MouseButton::Left
            || !self.page.contains(at.0, at.1)
            || !layer.is_hovered_at(event.position, window)
        {
            return;
        }
        let Some(drag) = cx
            .active_drag_value::<TabDrag>()
            .map(|drag| drag.dragged().clone())
        else {
            return;
        };
        self.aim_at(drag.clone(), event.position, window, cx);
        if !self.held.read(cx).on_page {
            return;
        }
        cx.stop_active_drag(window);
        if let Some(bar) = self.bar(cx) {
            crate::bookmarks_bar::end_drag(&bar, cx);
        }
        self.land_on_pane(&drag, window, cx);
        ardia_telemetry::counts::add("pane_drops_landed_by_release", 1);
        window.refresh();
        cx.stop_propagation();
    }

    fn bar(&self, cx: &mut App) -> Option<crate::bookmarks_bar::BarCtx> {
        let bar_window = ardia_state::WindowId::from(self.window_key.as_str());
        crate::bookmarks_bar::BarCtx::for_window(
            &self.bar_host,
            &self.emit,
            &bar_window,
            &self.bar_palette,
            false,
            cx,
        )
    }

    fn land(&self, tab: &TabId, window: &mut Window, cx: &mut App) {
        if let Some(bar) = self
            .bar(cx)
            .filter(|bar| crate::bookmarks_bar::holds_tab_drop(bar, cx))
        {
            self.release_held(cx);
            crate::bookmarks_bar::drop_tab(&bar, tab, cx);
            return;
        }
        self.aim_at(tab.clone(), window.mouse_position(), window, cx);
        self.land_on_pane(tab, window, cx);
    }

    fn release_held(&self, cx: &mut App) -> (Option<PaneDrop>, bool) {
        let released = {
            let held = self.held.read(cx);
            (held.target.clone(), held.on_page)
        };
        self.held.update(cx, |held, _| held.forget());
        released
    }

    fn land_on_pane(&self, tab: &TabId, window: &mut Window, cx: &mut App) {
        if self.held.read(cx).target.is_some() {
            self.note_zone_under_band(window, cx);
        }
        let (target, on_page) = self.release_held(cx);
        let actions = target
            .filter(|_| drop_rules(&self.ctx, &self.panes, tab).is_some())
            .map(|target| {
                note_drop(tab, &target, &self.panes);
                drop_actions(tab, &target)
            })
            .unwrap_or_default();
        crate::primitives::haptics::tick_for_swaps(&actions);
        if !actions.is_empty() {
            self.emit.send(Msg::Stores(actions), window, cx);
        } else if on_page && self.tears_off && self.ctx.recent.len() > 1 && self.panes.len() <= 1 {
            self.emit.send(
                Msg::TearOff {
                    tabs: vec![tab.clone()],
                    at: crate::scale::logical_point(window.mouse_position()),
                },
                window,
                cx,
            );
        }
    }
}

impl RenderOnce for PaneDropTargets {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let held = window.use_keyed_state("pane-drop-held", cx, |_, _| HeldDrop::default());
        let now = motion_clock::now();
        if !cx.has_active_drag() {
            clear_strip_drag(&self.window_key);
        }
        if !cx.has_active_drag()
            && (held.read(cx).dragged.is_some() || held.read(cx).target.is_some())
        {
            held.update(cx, |held, _| held.forget());
        }
        let lander = Rc::new(PaneLanding {
            held: held.clone(),
            ctx: Arc::clone(&self.ctx),
            panes: self.panes.clone(),
            emit: self.emit.clone(),
            tears_off: self.tears_off,
            bar_host: Arc::clone(&self.bar.0),
            bar_palette: self.bar.1,
            window_key: self.window_key.clone(),
            area: self.area,
            exposed: self.exposed,
            page: self.page,
            band: self.band,
        });
        if lander.aim_pointer(window, cx) {
            window.refresh();
        }
        let landing = {
            let now = held.read(cx);
            now.target.clone().and_then(|target| {
                let rules = now
                    .dragged
                    .as_ref()
                    .and_then(|d| drop_rules(&self.ctx, &self.panes, d))?
                    .in_span(self.exposed);
                let pane = rules.candidates.iter().find(|(t, _)| *t == target.tab)?.1;
                let from = now
                    .dragged
                    .as_ref()
                    .filter(|_| self.panes.len() > 1)
                    .and_then(|d| self.panes.iter().find(|(t, _)| t == d))
                    .map(|(_, r)| *r);
                Some((
                    drop_preview_rect(pane, target.side),
                    target.side,
                    from.is_some_and(|from| stacked_panes(from, pane)),
                ))
            })
        };
        if landing.is_some() {
            lander.note_zone_under_band(window, cx);
        }
        let shown = held.update(cx, |held, _| {
            held.landing.aim(landing, now);
            held.landing.visible(now)
        });
        if held.read(cx).landing.moving(now) {
            window.request_animation_frame();
        }
        let dragging = cx.has_active_drag();
        div()
            .id("pane-drop-targets")
            .absolute()
            .inset_0()
            .when(dragging, |this| {
                let mover = Rc::clone(&lander);
                let dropper = Rc::clone(&lander);
                this.on_drag_move(move |event: &DragMoveEvent<TabDrag>, window, cx| {
                    let drag = event.drag(cx).tab.clone();
                    if mover.aim_at(drag, event.event.position, window, cx) {
                        window.refresh();
                    }
                })
                .on_drop(move |drag: &TabDrag, window, cx| dropper.land(drag.dragged(), window, cx))
            })
            .child(
                gpui::canvas(
                    {
                        let held = held.clone();
                        move |_, window, cx| {
                            let layer = window.hitbox_layer();
                            held.update(cx, |held, _| held.layer = Some(layer));
                            layer
                        }
                    },
                    move |_, layer, window, cx| {
                        let press_held = lander.held.clone();
                        window.on_mouse_event(move |_: &MouseDownEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture && !cx.has_active_drag() {
                                press_held.update(cx, |held, _| held.forget());
                            }
                        });
                        if dragging {
                            if lander.live_tab(cx).is_some() {
                                window.on_next_frame(move |window, cx| {
                                    if lander.aim_pointer(window, cx) {
                                        window.refresh();
                                    }
                                });
                            }
                        } else {
                            window.on_mouse_event(
                                move |event: &MouseUpEvent, phase, window, cx| {
                                    if phase == DispatchPhase::Bubble {
                                        lander.land_unframed(event, layer, window, cx);
                                    }
                                },
                            );
                        }
                    },
                )
                .absolute()
                .size_0(),
            )
            .when_some(shown, |this, ((rect, side, stacked), appear)| {
                this.child(drop_preview(rect, side, stacked).opacity(appear))
            })
    }
}

pub fn drop_preview(rect: Rect, side: PaneDropSide, stacked: bool) -> gpui::Stateful<gpui::Div> {
    let short = rect.w < 160.0;
    let labelled = rect.w >= 96.0 && rect.h >= 40.0;
    div()
        .id("pane-drop-preview")
        .debug_selector(|| "pane-drop-preview".into())
        .absolute()
        .left(px(rect.x))
        .top(px(rect.y))
        .w(px(rect.w))
        .h(px(rect.h))
        .rounded(px(DROP_PREVIEW_RADIUS))
        .bg(gpui::Rgba {
            r: 18.0 / 255.0,
            g: 20.0 / 255.0,
            b: 28.0 / 255.0,
            a: 0.58,
        })
        .border(px(1.5))
        .border_color(
            crate::primitives::theme_bridge::hsla(ardia_theme::tokens::SPECULAR).opacity(0.85),
        )
        .shadow(vec![crate::primitives::controls::shadow(
            crate::primitives::theme_bridge::hsla(ardia_theme::tokens::SHADE).opacity(0.3),
            2.,
            12.,
        )])
        .flex()
        .items_center()
        .justify_center()
        .px(px(space::L))
        .child(
            div()
                .w(px(22.))
                .h(px(18.))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(
                    side.glyph(stacked),
                    16.,
                    crate::primitives::theme_bridge::hsla(ardia_theme::tokens::SPECULAR),
                )),
        )
        .when(labelled, |this| {
            this.child(
                div()
                    .ml(px(space::S))
                    .min_w_0()
                    .truncate()
                    .text_size(px(crate::primitives::tokens::type_size::body()))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(crate::primitives::theme_bridge::hsla(
                        ardia_theme::tokens::SPECULAR,
                    ))
                    .child(side.label(short)),
            )
        })
}

pub fn card_panes(panes: Vec<(TabId, Rect)>, toolbar: f32) -> Vec<(TabId, Rect)> {
    panes
        .into_iter()
        .map(|(tab, rect)| {
            let rect = if rect.y <= 0.5 {
                Rect::new(rect.x, 0.0, rect.w, rect.h + rect.y + toolbar)
            } else {
                Rect::new(rect.x, rect.y + toolbar, rect.w, rect.h)
            };
            (tab, rect)
        })
        .collect()
}

pub fn page_drop_targets(c: &Chrome, panes: Vec<(TabId, Rect)>) -> AnyElement {
    let toolbar = c.layout.toolbar.max(0.0);
    let page = c.layout.page();
    div()
        .absolute()
        .left_0()
        .top(px(-toolbar))
        .w(px(page.w))
        .h(px(page.h + toolbar))
        .child(card_drop_targets(c, card_panes(panes, toolbar)))
        .into_any_element()
}

fn card_drop_targets(c: &Chrome, panes: Vec<(TabId, Rect)>) -> AnyElement {
    let ctx = DropContext::new(c.state, c.window);
    let page = c.layout.page();
    let toolbar = c.layout.toolbar.max(0.0);
    let mut exposed = [0.0, page.w];
    if let Some(sidebar) = c.layout.peek {
        if c.layout.trailing {
            exposed[1] = exposed[1].min(sidebar.x - page.x);
        } else {
            exposed[0] = exposed[0].max(sidebar.right() - page.x);
        }
    }
    PaneDropTargets {
        panes,
        ctx: Arc::new(ctx),
        emit: c.emit.clone(),
        window_key: c.window.id.as_str().to_owned(),
        tears_off: c.window.kind != ardia_state::windows::WindowKind::Incognito,
        area: Rect::new(page.x, page.y - toolbar, page.w, page.h + toolbar),
        exposed,
        page,
        band: c.layout.floating_band(),
        bar: (Arc::clone(c.host), *c.p),
    }
    .into_any_element()
}

pub fn focus_ring_corners(
    ring: Rect,
    window: [f32; 2],
    window_edge_radius: f32,
    framed: bool,
    radius: f32,
    outset: f32,
) -> gpui::Corners<f32> {
    if framed {
        let r = if radius > 0.0 { radius + outset } else { 0.0 };
        return gpui::Corners {
            top_left: r,
            top_right: r,
            bottom_left: r,
            bottom_right: r,
        };
    }
    let r = window_edge_radius.max(0.0);
    let touches = |a: f32, b: f32| (a - b).abs() < 0.5;
    let left = touches(ring.x, 0.0);
    let top = touches(ring.y, 0.0);
    let right = touches(ring.x + ring.w, window[0]);
    let bottom = touches(ring.y + ring.h, window[1]);
    let at = |a: bool, b: bool| if a && b { r } else { 0.0 };
    gpui::Corners {
        top_left: at(left, top),
        top_right: at(right, top),
        bottom_left: at(left, bottom),
        bottom_right: at(right, bottom),
    }
}

pub fn focus_ring_metrics(gap: f32, framed: bool) -> (f32, f32) {
    let room = if framed { gap / 2.0 } else { 0.0 };
    let width = if framed {
        FOCUS_RING_WIDTH.min(room)
    } else {
        FOCUS_RING_WIDTH
    };
    let outset = (FOCUS_RING_WIDTH + FOCUS_RING_GAP).min(room);
    (width, outset)
}

pub fn card_fill(
    card: gpui::Stateful<gpui::Div>,
    c: &Chrome,
    rect: Rect,
    fill: Hsla,
) -> gpui::Stateful<gpui::Div> {
    let split = c.active.and_then(|tab| c.state.split_of(tab.id.as_str()));
    let Some(split) = split else {
        return card.bg(fill);
    };
    let radius = c.layout.frame.radius;
    let toolbar = c.layout.toolbar.max(0.0);
    let page_h = (rect.h - toolbar).max(0.0);
    let panes = card_panes(
        visible_pane_rects(
            c,
            split,
            Rect::new(rect.x, rect.y + toolbar, rect.w, page_h),
        ),
        toolbar,
    );
    card.children(panes.into_iter().map(|(tab, pane)| {
        div()
            .id(SharedString::from(format!("pane-card:{tab}")))
            .absolute()
            .left(px(pane.x))
            .top(px(pane.y))
            .w(px(pane.w))
            .h(px(pane.h))
            .rounded(px(radius))
            .bg(fill)
    }))
}

fn handle_drag_start(split: &SplitId, divider: DividerKind, sizes: Vec<f64>, pointer: f32) {
    HANDLE_GRAB.with(|grab| {
        *grab.borrow_mut() = Some(HandleGrab {
            split: split.clone(),
            divider,
            sizes,
            pointer,
        });
    });
}

fn handle_drag_grab(split: &SplitId, divider: DividerKind) -> Option<(Vec<f64>, f32)> {
    HANDLE_GRAB.with(|grab| {
        grab.borrow()
            .as_ref()
            .filter(|g| &g.split == split && g.divider == divider)
            .map(|g| (g.sizes.clone(), g.pointer))
    })
}

pub fn cancel_divider_drag(
    window: &mut gpui::Window,
    cx: &mut gpui::App,
) -> Option<Option<Action>> {
    cx.active_drag_value::<SplitHandleDrag>()?;
    cx.stop_active_drag(window);
    let restore = HANDLE_GRAB
        .with(|grab| grab.borrow_mut().take())
        .and_then(|grab| match grab.divider {
            DividerKind::Root(_) => Some(Action::ResizeSplit {
                split: grab.split,
                sizes: grab.sizes,
            }),
            DividerKind::Stack if grab.sizes.len() == 2 => Some(Action::RestackSplit {
                split: grab.split,
                stack_sizes: [grab.sizes[0], grab.sizes[1]],
            }),
            DividerKind::Stack => None,
        });
    Some(restore)
}

fn divider_handle(
    c: &Chrome,
    split: &SplitView,
    divider: Divider,
    page: Rect,
    mark: Hsla,
) -> gpui::Stateful<gpui::Div> {
    let gap = c.layout.frame.split_gap;
    let rect = handle_rect(&divider);
    let vertical = divider.vertical;
    let kind = divider.kind;
    let key = match kind {
        DividerKind::Root(index) => index,
        DividerKind::Stack => usize::MAX,
    };
    let group = SharedString::from(format!("split-handle-{key}"));
    let drag = SplitHandleDrag {
        split: split.id.clone(),
        divider: kind,
    };
    let start_split = split.id.clone();
    let start_sizes = divider_sizes(split, kind);
    let move_split = split.id.clone();
    let even_split = split.clone();
    let emit = c.emit.clone();
    let even_emit = c.emit.clone();
    let origin = if vertical {
        page.x + rect.x
    } else {
        page.y + rect.y
    };
    let total = if vertical { page.w } else { page.h };
    div()
        .id(("split-handle", key))
        .debug_selector(move || match kind {
            DividerKind::Root(index) => format!("split-handle-{index}"),
            DividerKind::Stack => "split-handle-stack".to_owned(),
        })
        .group(group.clone())
        .absolute()
        .left(px(rect.x))
        .top(px(rect.y))
        .w(px(rect.w))
        .h(px(rect.h))
        .flex()
        .items_center()
        .justify_center()
        .cursor(if vertical {
            CursorStyle::ResizeLeftRight
        } else {
            CursorStyle::ResizeUpDown
        })
        .child(super::slots::divider_mark(
            c, &split.id, divider, key, group, mark,
        ))
        .on_click(move |event, window, cx| {
            let target = format!("split-handle:{}:{key}", even_split.id.as_str());
            if crate::click_chain::click(&target, event, window) != 2 {
                return;
            }
            if let Some(action) = evened(&even_split, kind) {
                ardia_telemetry::counts::count("split_divider_resets");
                even_emit.send(Msg::Store(action), window, cx);
            }
        })
        .on_drag(drag, move |_, offset, _, cx| {
            let (x, y) = crate::scale::logical_point(offset);
            let pointer = origin + if vertical { x } else { y };
            handle_drag_start(&start_split, kind, start_sizes.clone(), pointer);
            cx.new(|_| EmptyDrag)
        })
        .on_drag_move(move |event: &DragMoveEvent<SplitHandleDrag>, window, cx| {
            let drag = event.drag(cx).clone();
            if drag.divider != kind || drag.split != move_split {
                return;
            }
            let Some((sizes, pointer)) = handle_drag_grab(&drag.split, kind) else {
                return;
            };
            let (x, y) = crate::scale::logical_point(event.event.position);
            let delta = if vertical { x } else { y } - pointer;
            if let Some(action) = dragged(&drag.split, kind, &sizes, delta, total, gap) {
                emit.send(Msg::Store(action), window, cx);
            }
        })
}

pub fn split_view(
    c: &Chrome,
    split: &SplitView,
    page: Rect,
    radius: f32,
    panes: Vec<(TabId, Rect, AnyElement)>,
    dividers: Vec<Divider>,
    hovered: Option<&TabId>,
) -> AnyElement {
    let p = c.p;
    let ring: Hsla = crate::primitives::theme_bridge::hsla(c.look.theme.power_up_hue());
    let toolbar = c.layout.toolbar.max(0.0);
    let framed = c.layout.frame.inset > 0.0;
    let window_size = [c.layout.width, c.layout.height];
    let gap = c.layout.frame.split_gap;
    let (ring_width, outset) = focus_ring_metrics(gap, framed);
    let rects: Vec<(TabId, Rect)> = panes.iter().map(|(t, r, _)| (t.clone(), *r)).collect();
    let active_rect = rects.iter().find(|(t, _)| c.is_active(t)).map(|(_, r)| *r);
    let mark = p.mark;
    div()
        .id("split-view")
        .debug_selector(|| "split-view".into())
        .absolute()
        .left(px(page.x))
        .top(px(page.y))
        .w(px(page.w))
        .h(px(page.h))
        .children(panes.into_iter().map(|(tab, rect, content)| {
            let emit = c.emit.clone();
            let focus = tab.clone();
            div()
                .id(SharedString::from(format!("pane:{tab}")))
                .debug_selector({
                    let tab = tab.clone();
                    move || format!("pane:{tab}")
                })
                .group(PANE_GROUP)
                .absolute()
                .left(px(rect.x))
                .top(px(rect.y))
                .w(px(rect.w))
                .h(px(rect.h))
                .rounded_b(px(radius))
                .when(rect.y > 0.5 || toolbar <= 0.0, |this| {
                    this.rounded_t(px(radius))
                })
                .overflow_hidden()
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    emit.send(
                        Msg::Store(Action::ActivateTab { tab: focus.clone() }),
                        window,
                        cx,
                    );
                })
                .child(crate::content::toolbar::lower_pane(c, &tab, rect, content))
        }))
        .children(
            separator_rects(&rects, &dividers, framed, Raster::of(c))
                .into_iter()
                .map(|(kind, rect)| pane_separator(kind, rect, p.hairline)),
        )
        .children(
            dividers
                .into_iter()
                .map(|divider| divider_handle(c, split, divider, page, mark)),
        )
        .when_some(active_rect, |this, rect| {
            let pane = card_panes(vec![(TabId::new(""), rect)], toolbar)[0].1;
            let pane = Rect::new(pane.x, pane.y - toolbar, pane.w, pane.h);
            let ring_box = Rect::new(
                pane.x - outset,
                pane.y - outset,
                pane.w + 2.0 * outset,
                pane.h + 2.0 * outset,
            );
            let corners = focus_ring_corners(
                Rect::new(
                    page.x + ring_box.x,
                    page.y + ring_box.y,
                    ring_box.w,
                    ring_box.h,
                ),
                window_size,
                c.layout.window_edge_radius,
                framed,
                radius,
                outset,
            );
            this.child(
                div()
                    .id("split-focus-ring")
                    .debug_selector(|| "split-focus-ring".into())
                    .absolute()
                    .left(px(ring_box.x))
                    .top(px(ring_box.y))
                    .w(px(ring_box.w))
                    .h(px(ring_box.h))
                    .rounded_tl(px(corners.top_left))
                    .rounded_tr(px(corners.top_right))
                    .rounded_bl(px(corners.bottom_left))
                    .rounded_br(px(corners.bottom_right))
                    .border(px(ring_width))
                    .border_color(ring),
            )
        })
        .children(crate::content::pane_handle::pane_handles(
            c, &rects, page, hovered,
        ))
        .child(page_drop_targets(c, rects.clone()))
        .child(crate::content::pane_drag::pane_drag_layer(
            rects,
            page,
            [c.layout.width, c.layout.height],
            Arc::new(DropContext::new(c.state, c.window)),
            c.emit.clone(),
            c.active
                .map(|tab| crate::content::drag_card::DragCard::new(c, &tab.id)),
        ))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_state::WindowId;
    use ardia_state::splits::even_slots;

    fn two() -> SplitView {
        SplitView::new(
            SplitId::new("s"),
            WindowId::new("w"),
            Orientation::Horizontal,
            even_slots(&[TabId::new("a"), TabId::new("b")]),
        )
    }

    #[test]
    fn panes_share_the_page_with_a_gap_between_them() {
        let rects = pane_rects(&two(), 1000.0, 600.0, 9.0);
        assert_eq!(rects.len(), 2);
        assert_eq!(rects[0].1, Rect::new(0.0, 0.0, 496.0, 600.0));
        assert_eq!(rects[1].1, Rect::new(505.0, 0.0, 495.0, 600.0));
        let handles = handle_rects(&two(), 1000.0, 600.0, 9.0);
        assert_eq!(handles, vec![(0, Rect::new(494.0, 0.0, 13.0, 600.0))]);
    }

    const RASTERS: [(f32, f32); 10] = [
        (0.8, 1.0),
        (1.0, 1.0),
        (1.5, 1.0),
        (0.8, 1.5),
        (1.0, 1.5),
        (1.5, 1.5),
        (0.8, 2.0),
        (1.0, 2.0),
        (1.5, 2.0),
        (1.1, 1.25),
    ];

    fn raster((interface, device): (f32, f32)) -> Raster {
        Raster { interface, device }
    }

    fn laid_out(points: f32, raster: Raster) -> f32 {
        let dots = points * raster.interface * raster.device;
        (dots.abs() - 0.5).ceil().copysign(dots)
    }

    fn dots_of(rect: Rect, raster: Raster) -> [f32; 4] {
        let (x, y) = (laid_out(rect.x, raster), laid_out(rect.y, raster));
        [
            x,
            y,
            x + laid_out(rect.w, raster),
            y + laid_out(rect.h, raster),
        ]
    }

    fn shared(shares: &[f64], orientation: Orientation) -> SplitView {
        let names = ["a", "b", "c"];
        SplitView::new(
            SplitId::new("s"),
            WindowId::new("w"),
            orientation,
            shares
                .iter()
                .zip(names)
                .map(|(size, name)| SplitSlot::Pane {
                    size: *size,
                    tab_id: TabId::new(name),
                })
                .collect(),
        )
    }

    fn stacked(stack_first: bool, orientation: Orientation) -> SplitView {
        let pane = SplitSlot::Pane {
            size: 0.5,
            tab_id: TabId::new("a"),
        };
        let stack = SplitSlot::Stack {
            size: 0.5,
            stack: [TabId::new("b"), TabId::new("c")],
            stack_sizes: [0.5, 0.5],
        };
        let slots = if stack_first {
            vec![stack, pane]
        } else {
            vec![pane, stack]
        };
        SplitView::new(SplitId::new("s"), WindowId::new("w"), orientation, slots)
    }

    fn overlap(a: [f32; 4], b: [f32; 4]) -> bool {
        a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
    }

    fn rows() -> Vec<(f32, Vec<f64>)> {
        let mut rows: Vec<(f32, Vec<f64>)> = (0..=40)
            .map(|step| {
                let share = 0.3 + 0.01 * f64::from(step);
                (1003.0, vec![share, 1.0 - share])
            })
            .collect();
        rows.push((1000.0, vec![330.0 / 996.0, 332.0 / 996.0, 334.0 / 996.0]));
        rows.push((1000.0, vec![1.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0]));
        rows.push((1003.0, vec![0.25, 0.4, 0.35]));
        rows.push((997.0, vec![0.31, 0.29, 0.4]));
        rows.push((1000.0, vec![346.0 / 996.0, 348.0 / 996.0, 302.0 / 996.0]));
        rows
    }

    #[test]
    fn a_frameless_split_centres_a_steady_device_pixel_hairline_in_every_gap() {
        let gap = ardia_theme::layout::PageFrame::default_window(0.0).split_gap;
        for scales in RASTERS {
            let raster = raster(scales);
            let thickness = separator_dots(raster);
            assert!(thickness >= 1.0, "{scales:?}");
            for orientation in [Orientation::Horizontal, Orientation::Vertical] {
                let horizontal = orientation == Orientation::Horizontal;
                for (total, shares) in rows() {
                    let split = shared(&shares, orientation);
                    let (width, height) = if horizontal {
                        (total, 607.0)
                    } else {
                        (1003.0, total)
                    };
                    let (panes, dividers) = split_geometry(&split, width, height, gap);
                    let lines = separator_rects(&panes, &dividers, false, raster);
                    assert_eq!(lines.len(), shares.len() - 1);
                    let laid: Vec<[f32; 4]> = panes
                        .iter()
                        .map(|(_, rect)| dots_of(*rect, raster))
                        .collect();
                    for (index, (_, line)) in lines.iter().enumerate() {
                        let case =
                            format!("{scales:?} {orientation:?} {total} {shares:?} gap {index}");
                        let line = dots_of(*line, raster);
                        let (lead, trail) = (laid[index], laid[index + 1]);
                        let (near, far, lo, hi) = if horizontal {
                            (line[0], line[2], lead[2], trail[0])
                        } else {
                            (line[1], line[3], lead[3], trail[1])
                        };
                        assert_eq!(far - near, thickness, "steady thickness {case}");
                        assert!(near >= lo && far <= hi, "inside the gap {case}");
                        assert!(
                            ((near - lo) - (hi - far)).abs() <= 1.0,
                            "centred in the gap {case}"
                        );
                        for pane in &laid {
                            assert!(!overlap(line, *pane), "clear of every pane {case}");
                        }
                        let (along_from, along_to) = if horizontal {
                            (line[1], line[3])
                        } else {
                            (line[0], line[2])
                        };
                        let length = laid_out(if horizontal { 607.0 } else { 1003.0 }, raster);
                        assert_eq!((along_from, along_to), (0.0, length), "full length {case}");
                    }
                }
            }
            let (panes, dividers) = split_geometry(&two(), 1000.0, 600.0, gap);
            assert!(separator_rects(&panes, &dividers, true, raster).is_empty());
        }
    }

    fn second_gap(widths: [f32; 3], scales: (f32, f32)) -> ([f32; 4], [f32; 4], [f32; 4]) {
        let gap = ardia_theme::layout::PageFrame::default_window(0.0).split_gap;
        let free: f32 = widths.iter().sum();
        let shares: Vec<f64> = widths.iter().map(|w| f64::from(*w / free)).collect();
        let split = shared(&shares, Orientation::Horizontal);
        let (panes, dividers) = split_geometry(&split, free + 2.0 * gap, 600.0, gap);
        let laid: Vec<f32> = panes.iter().map(|(_, rect)| rect.w).collect();
        assert_eq!(laid, widths.to_vec());
        let raster = raster(scales);
        let lines = separator_rects(&panes, &dividers, false, raster);
        (
            dots_of(panes[1].1, raster),
            dots_of(lines[1].1, raster),
            dots_of(panes[2].1, raster),
        )
    }

    #[test]
    fn the_hairline_clears_a_middle_pane_whose_edges_round_apart_at_80_percent() {
        let (middle, line, last) = second_gap([330.0, 332.0, 334.0], (0.8, 1.0));
        assert_eq!((middle[0], middle[2], last[0]), (266.0, 532.0, 533.0));
        assert_eq!((line[0], line[2]), (532.0, 533.0));
    }

    #[test]
    fn the_hairline_scales_points_by_interface_then_display_like_gpui() {
        let (middle, line, last) = second_gap([346.0, 348.0, 302.0], (1.1, 1.25));
        assert_eq!((middle[2], last[0]), (958.0, 960.0));
        assert_eq!((line[0], line[2]), (958.0, 959.0));
    }

    #[test]
    fn a_stacked_hairline_meets_the_root_hairline_at_either_side_of_a_t_junction() {
        let gap = ardia_theme::layout::PageFrame::default_window(0.0).split_gap;
        for scales in RASTERS {
            let raster = raster(scales);
            for orientation in [Orientation::Horizontal, Orientation::Vertical] {
                let horizontal = orientation == Orientation::Horizontal;
                for stack_first in [false, true] {
                    let case = format!("{scales:?} {orientation:?} stack first {stack_first}");
                    let split = stacked(stack_first, orientation);
                    let (panes, dividers) = split_geometry(&split, 1000.0, 640.0, gap);
                    let lines = separator_rects(&panes, &dividers, false, raster);
                    let root = lines
                        .iter()
                        .find(|(kind, _)| *kind == DividerKind::Root(0))
                        .map(|(_, rect)| dots_of(*rect, raster))
                        .expect("a root hairline");
                    let stack = lines
                        .iter()
                        .find(|(kind, _)| *kind == DividerKind::Stack)
                        .map(|(_, rect)| dots_of(*rect, raster))
                        .expect("a stack hairline");
                    let (root_near, root_far, stack_from, stack_to) = if horizontal {
                        (root[0], root[2], stack[0], stack[2])
                    } else {
                        (root[1], root[3], stack[1], stack[3])
                    };
                    if stack_first {
                        assert_eq!(stack_to, root_near, "meets the root line {case}");
                    } else {
                        assert_eq!(stack_from, root_far, "meets the root line {case}");
                    }
                    for (tab, pane) in &panes {
                        let pane = dots_of(*pane, raster);
                        assert!(!overlap(root, pane), "root clear of {tab} {case}");
                        assert!(!overlap(stack, pane), "stack clear of {tab} {case}");
                    }
                    assert!(!overlap(root, stack), "no doubled ink {case}");
                }
            }
        }
    }

    #[test]
    fn panes_never_go_negative_on_a_card_narrower_than_their_gaps_and_shares() {
        let tabs = [TabId::new("a"), TabId::new("b"), TabId::new("c")];
        let three = |shares: [f64; 3]| {
            SplitView::new(
                SplitId::new("s"),
                WindowId::new("w"),
                Orientation::Horizontal,
                tabs.iter()
                    .zip(shares)
                    .map(|(tab, size)| SplitSlot::Pane {
                        size,
                        tab_id: tab.clone(),
                    })
                    .collect(),
            )
        };
        let gap = 9.0;
        for shares in [[1.0 / 3.0; 3], [0.2, 0.3, 0.5], [0.5, 0.3, 0.2]] {
            let split = three(shares);
            for tenth in 0..=600 {
                let width = tenth as f32 / 10.0;
                let rects = pane_rects(&split, width, 400.0, gap);
                let ids: Vec<_> = rects.iter().map(|(tab, _)| tab.clone()).collect();
                assert_eq!(ids, tabs, "width {width}");
                let free = (width - 2.0 * gap).max(0.0);
                let mut total = 0.0;
                for (tab, rect) in &rects {
                    assert!(
                        rect.w.is_finite() && rect.w >= 0.0,
                        "{tab:?} is {} wide at width {width} with {shares:?}",
                        rect.w
                    );
                    total += rect.w;
                }
                assert!(
                    (total - free).abs() < 1e-3,
                    "width {width}: {total} != {free}"
                );
            }
            let rects = pane_rects(&split, 1218.0, 400.0, gap);
            for ((tab, rect), share) in rects.iter().zip(shares) {
                let expected = 1200.0 * share as f32;
                assert!(
                    rect.w > 0.0 && (rect.w - expected).abs() <= 1.0,
                    "{tab:?} lost its share: {} vs {expected}",
                    rect.w
                );
            }
        }
        let equal = pane_rects(&three([1.0 / 3.0; 3]), 19.6, 400.0, gap);
        assert!(equal.iter().all(|(_, rect)| rect.w >= 0.0), "{equal:?}");
    }

    #[test]
    fn panes_snap_to_whole_points_like_the_old_cut() {
        let rects = pane_rects(&two(), 1274.5, 851.0, 4.0);
        assert_eq!(rects[0].1, Rect::new(0.0, 0.0, 635.0, 851.0));
        assert_eq!(rects[1].1, Rect::new(639.0, 0.0, 635.5, 851.0));
    }

    #[test]
    fn held_split_geometry_never_widens_any_pane_past_its_held_bounds() {
        #[derive(Clone, Copy)]
        struct Case<'a>(Rect, &'a [(f32, f32)]);
        let s3 = shared(&[1.0 / 3.0; 3], Orientation::Horizontal);
        let splits = [two(), s3, stacked(false, Orientation::Vertical)];
        let (gap, r) = (9.0, |x, w| Rect::new(x, 83.0, w, 728.0));
        let loc = |rect: Rect| Rect::new(0., 0., rect.w, rect.h);
        let cases = [
            Case(r(9., 1132.), &[(9., 1131.95), (9., 1131.89), (9., 1130.9)]),
            Case(r(9., 1132.), &[(9.5, 1131.), (9., 763.)]),
            Case(r(9., 1133.), &[(9., 1132.89), (9., 764.)]),
            Case(r(9., 1134.), &[(9., 1133.89), (9., 765.)]),
            Case(
                r(490.8, 321.2),
                &[(490.734, 321.156), (460.8, 301.2), (269.4, 173.6)],
            ),
            Case(r(250.315, 400.8), &[(250.25, 400.69), (161.6, 253.2)]),
            Case(r(9., 785.), &[(9., 784.89), (9., 416.)]),
        ];
        for spec in RASTERS {
            let ras = raster(spec);
            for Case(nat, pages) in cases {
                for &(rx, rw) in pages {
                    let raw = r(rx, rw);
                    let s = quantize_held_card(raw, nat, None, gap, ras);
                    let p = place_held_pane(s.x, loc(s), nat.x, loc(nat), ras);
                    let nw_d = ras.snap_pane(0., 0., nat.w).1;
                    assert!(p.vp_width == nw_d && p.vis_right - p.vis_left <= p.vp_width);
                    for split in &splits {
                        let pg = quantize_held_card(raw, nat, Some(split), gap, ras);
                        let held = held_split_geometry(split, pg, Some(nat), gap, ras);
                        assert_eq!(held.panes.len(), held.viewports.len());
                        for ((id, pane), (vid, vp)) in held.panes.iter().zip(&held.viewports) {
                            let p = place_held_pane(pg.x, *pane, nat.x, *vp, ras);
                            let want = ras.snap_pane(0., 0., vp.w).1;
                            let ok = p.vp_width == want && p.vis_right - p.vis_left <= p.vp_width;
                            assert!(id == vid && ok, "{spec:?} {id:?}");
                        }
                    }
                }
            }
        }
        let s = 600.0_f32 / 720.0;
        let st = r(9.0 + 289.0 * s, 1000.0 - 289.0 * s - 431.0 * s);
        let p = place_held_pane(st.x, loc(st), st.x, loc(st), raster((1., 2.)));
        assert!(st.right() - st.w > st.x && !p.clipped && p.placed_left == p.vis_left);
    }

    #[test]
    fn a_stack_gets_its_own_divider() {
        let split = SplitView::new(
            SplitId::new("s"),
            WindowId::new("w"),
            Orientation::Horizontal,
            vec![
                SplitSlot::Pane {
                    size: 0.5,
                    tab_id: TabId::new("a"),
                },
                SplitSlot::Stack {
                    size: 0.5,
                    stack: [TabId::new("b"), TabId::new("c")],
                    stack_sizes: [0.5, 0.5],
                },
            ],
        );
        let (panes, dividers) = split_geometry(&split, 1000.0, 600.0, 4.0);
        assert_eq!(panes[1].1, Rect::new(502.0, 0.0, 498.0, 298.0));
        assert_eq!(panes[2].1, Rect::new(502.0, 302.0, 498.0, 298.0));
        assert_eq!(
            dividers,
            vec![
                Divider {
                    kind: DividerKind::Root(0),
                    rect: Rect::new(498.0, 0.0, 4.0, 600.0),
                    vertical: true,
                },
                Divider {
                    kind: DividerKind::Stack,
                    rect: Rect::new(502.0, 298.0, 498.0, 4.0),
                    vertical: false,
                },
            ]
        );
        assert_eq!(
            evened(&split, DividerKind::Stack),
            Some(Action::RestackSplit {
                split: SplitId::new("s"),
                stack_sizes: [0.5, 0.5],
            })
        );
    }

    #[test]
    fn dragging_a_divider_follows_the_pointer_and_keeps_220_points() {
        let sizes = resize_shares(&[0.5, 0.5], 0, 100.0, 1004.0, 4.0).expect("resizes");
        assert!((sizes[0] - 0.6).abs() < 1e-9, "{sizes:?}");
        let clamped = resize_shares(&[0.5, 0.5], 0, 900.0, 1004.0, 4.0).expect("resizes");
        assert!((clamped[1] - 0.22).abs() < 1e-9, "{clamped:?}");
        assert!(resize_shares(&[0.5, 0.5], 1, 10.0, 1004.0, 4.0).is_none());
        assert!(resize_shares(&[0.5, 0.5], 0, f32::NAN, 1004.0, 4.0).is_none());
    }

    #[test]
    fn the_focus_ring_is_round_all_round_in_a_frame_and_follows_the_window_without_one() {
        let framed = focus_ring_corners(
            Rect::new(10.0, 10.0, 100.0, 100.0),
            [800.0, 600.0],
            16.0,
            true,
            10.0,
            3.0,
        );
        assert_eq!(
            (
                framed.top_left,
                framed.top_right,
                framed.bottom_left,
                framed.bottom_right
            ),
            (13.0, 13.0, 13.0, 13.0)
        );
        for r in [0.0, 16.0, 26.0] {
            let flush = focus_ring_corners(
                Rect::new(400.0, 0.0, 400.0, 600.0),
                [800.0, 600.0],
                r,
                false,
                0.0,
                0.0,
            );
            assert_eq!(
                (
                    flush.top_left,
                    flush.top_right,
                    flush.bottom_left,
                    flush.bottom_right
                ),
                (0.0, r, 0.0, r)
            );
        }
    }

    #[test]
    fn drop_targets_cover_the_card_toolbar_included() {
        let panes = card_panes(
            vec![
                (TabId::new("a"), Rect::new(0.0, 0.0, 400.0, 300.0)),
                (TabId::new("b"), Rect::new(0.0, 309.0, 400.0, 291.0)),
            ],
            40.0,
        );
        assert_eq!(panes[0].1, Rect::new(0.0, 0.0, 400.0, 340.0));
        assert_eq!(panes[1].1, Rect::new(0.0, 349.0, 400.0, 291.0));
    }

    #[test]
    fn a_tab_dragged_over_its_own_page_splits_with_the_last_used_tab() {
        let ctx = DropContext {
            droppable: [TabId::new("a"), TabId::new("b"), TabId::new("c")]
                .into_iter()
                .collect(),
            recent: vec![TabId::new("a"), TabId::new("c"), TabId::new("b")],
        };
        let page = Rect::new(0.0, 0.0, 1000.0, 600.0);
        let rules = drop_rules(&ctx, &[(TabId::new("a"), page)], &TabId::new("a"))
            .expect("a fallback pane");
        assert_eq!(rules.candidates, vec![(TabId::new("c"), page)]);
        assert!(!rules.sides.contains(&PaneDropSide::Center));
        let alone = DropContext {
            droppable: [TabId::new("a")].into_iter().collect(),
            recent: vec![TabId::new("a")],
        };
        assert!(drop_rules(&alone, &[(TabId::new("a"), page)], &TabId::new("a")).is_none());
    }

    #[test]
    fn the_landing_fades_in_fast_and_out_on_its_own_curve() {
        let now = std::time::Instant::now();
        let mut presence = LandingPresence::default();
        let landing = (Rect::new(6.0, 6.0, 100.0, 100.0), PaneDropSide::Left, false);
        presence.aim(Some(landing), now);
        assert_eq!(presence.visible(now).map(|(_, a)| a), Some(0.0));
        let half = now + DROP_PREVIEW_FADE / 2;
        let rising = presence.visible(half).expect("shown").1;
        assert!(rising > 0.8 && rising < 1.0, "{rising}");
        let shown = now + DROP_PREVIEW_FADE;
        presence.aim(None, shown);
        let falling = presence
            .visible(shown + DROP_PREVIEW_FADE / 2)
            .expect("fading")
            .1;
        assert!((falling - 0.75).abs() < 0.01, "{falling}");
        assert!(presence.visible(shown + DROP_PREVIEW_FADE).is_none());
    }

    #[test]
    fn resizing_moves_one_boundary_and_keeps_a_minimum_pane() {
        let sizes = resized(&two(), 0, 0.7).expect("resizes");
        assert!((sizes[0] - 0.7).abs() < 1e-9 && (sizes[1] - 0.3).abs() < 1e-9);
        let clamped = resized(&two(), 0, 0.99).expect("resizes");
        assert!((clamped[1] - MIN_PANE).abs() < 1e-9);
        assert!(resized(&two(), 1, 0.5).is_none());
        assert!(resized(&two(), 0, f64::NAN).is_none());
        assert!(resized(&two(), usize::MAX, 0.5).is_none());
    }
}
