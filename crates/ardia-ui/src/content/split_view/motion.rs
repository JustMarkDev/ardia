use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Instant;

use ardia_state::model::Orientation;
use ardia_state::splits::{SplitSlot, SplitView};
use ardia_state::{Action, SplitId, TabId, WindowId};
use ardia_theme::motion::{SPLIT_MOVE, split_move};
use gpui::{IntoElement, Styled, canvas};

use super::{Divider, DividerKind, Landing};
use crate::content::held_viewport::HeldSplit;
use crate::primitives::tokens::Curve;
use crate::sidebar::motion_clock;
use crate::window::layout::Rect;

type Panes = Vec<(TabId, Rect)>;

const EDGE: f32 = 1e-3;
pub const DROP_PREVIEW_FADE: std::time::Duration =
    ardia_theme::motion::millis(ardia_theme::motion::FAST_MS);

enum Shown {
    Whole(TabId),
    Split(Settling),
}

struct Settling {
    split: SplitId,
    orientation: Orientation,
    slots: Vec<SplitSlot>,
    rest: Panes,
    from: Option<Panes>,
    since: Instant,
}

struct Flight {
    from: Panes,
    t: f32,
}

crate::window::forget::window_state! {
    static SHOWN: HashMap<WindowId, Shown>;
}

thread_local! {
    static FOLLOWING: RefCell<Option<(SplitId, Vec<f64>)>> = const { RefCell::new(None) };
}

pub(crate) fn animates() -> bool {
    !motion_clock::still()
}

fn eased(since: Instant, now: Instant) -> Option<f32> {
    let total = split_move().as_secs_f32();
    if !animates() || total <= 0.0 {
        return None;
    }
    let progress = now.saturating_duration_since(since).as_secs_f32() / total;
    (progress < 1.0).then(|| SPLIT_MOVE.ease(f64::from(progress)) as f32)
}

fn lerp(a: Rect, b: Rect, t: f32) -> Rect {
    let mix = |from: f32, to: f32| from + (to - from) * t;
    Rect::new(mix(a.x, b.x), mix(a.y, b.y), mix(a.w, b.w), mix(a.h, b.h))
}

fn scaled(panes: &[(TabId, Rect)], sx: f32, sy: f32) -> Panes {
    panes
        .iter()
        .map(|(tab, r)| {
            (
                tab.clone(),
                Rect::new(r.x * sx, r.y * sy, r.w * sx, r.h * sy),
            )
        })
        .collect()
}

fn find(panes: &[(TabId, Rect)], tab: &TabId) -> Option<Rect> {
    panes
        .iter()
        .find_map(|(id, rect)| (id == tab).then_some(*rect))
}

fn sliver(to: Rect) -> Rect {
    let (starts, ends) = (to.x <= EDGE, to.right() >= 1.0 - EDGE);
    if starts && ends {
        let y = match (to.y <= EDGE, to.bottom() >= 1.0 - EDGE) {
            (false, true) => 1.0,
            (true, false) => 0.0,
            _ => to.y + to.h / 2.0,
        };
        return Rect::new(to.x, y, to.w, 0.0);
    }
    let x = match (starts, ends) {
        (false, true) => 1.0,
        (true, false) => 0.0,
        _ => to.x + to.w / 2.0,
    };
    Rect::new(x, to.y, 0.0, to.h)
}

fn start_of(from: &[(TabId, Rect)], tab: &TabId, to: Rect) -> Rect {
    find(from, tab).unwrap_or_else(|| sliver(to))
}

fn blend(from: &[(TabId, Rect)], rest: &[(TabId, Rect)], t: f32) -> Panes {
    rest.iter()
        .map(|(tab, to)| (tab.clone(), lerp(start_of(from, tab, *to), *to, t)))
        .collect()
}

impl Settling {
    fn new(split: &SplitView, rest: Panes, from: Option<Panes>, now: Instant) -> Self {
        Settling {
            split: split.id.clone(),
            orientation: split.orientation,
            slots: split.slots.clone(),
            rest,
            from,
            since: now,
        }
    }

    fn flight(&self, now: Instant) -> Option<Flight> {
        let t = eased(self.since, now)?;
        let from = self.from.clone()?;
        Some(Flight { from, t })
    }

    fn shown(&self, now: Instant) -> Panes {
        match self.flight(now) {
            Some(flight) => blend(&flight.from, &self.rest, flight.t),
            None => self.rest.clone(),
        }
    }
}

fn close(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6)
}

fn follows(split: &SplitView) -> bool {
    FOLLOWING.with_borrow(|following| {
        following.as_ref().is_some_and(|(id, sizes)| {
            let root: Vec<f64> = split.slots.iter().map(SplitSlot::size).collect();
            let stacked = split.slots.iter().any(|slot| match slot {
                SplitSlot::Stack { stack_sizes, .. } => close(sizes, stack_sizes),
                SplitSlot::Pane { .. } => false,
            });
            id == &split.id && (close(sizes, &root) || stacked)
        })
    })
}

pub(crate) fn follow_pointer(action: &Action) {
    let mark = match action {
        Action::ResizeSplit { split, sizes } => Some((split.clone(), sizes.clone())),
        Action::RestackSplit { split, stack_sizes } => Some((split.clone(), stack_sizes.to_vec())),
        _ => None,
    };
    FOLLOWING.set(mark);
}

pub(crate) fn note_whole(window: &WindowId, tab: &TabId) {
    SHOWN.with_borrow_mut(|shown| {
        if !matches!(shown.get(window), Some(Shown::Whole(known)) if known == tab) {
            shown.insert(window.clone(), Shown::Whole(tab.clone()));
        }
    });
}

fn observe(split: &SplitView, rest: Panes, now: Instant) -> Option<Flight> {
    SHOWN.with_borrow_mut(|shown| {
        let next = match shown.get_mut(&split.window_id) {
            Some(Shown::Split(known)) if known.split == split.id => {
                if known.orientation == split.orientation && known.slots == split.slots {
                    known.rest = rest;
                    return known.flight(now);
                }
                let from = (!follows(split)).then(|| known.shown(now));
                Settling::new(split, rest, from, now)
            }
            Some(Shown::Whole(tab)) if split.contains(tab.as_str()) => {
                let whole = vec![(tab.clone(), Rect::new(0.0, 0.0, 1.0, 1.0))];
                Settling::new(split, rest, Some(whole), now)
            }
            _ => Settling::new(split, rest, None, now),
        };
        let flight = next.flight(now);
        shown.insert(split.window_id.clone(), Shown::Split(next));
        flight
    })
}

fn anchors_trailing(to: Rect, born: bool) -> bool {
    let (starts, ends) = (to.x <= EDGE, to.right() >= 1.0 - EDGE);
    if born {
        starts && !ends
    } else {
        ends && !starts
    }
}

pub(crate) fn settle(split: &SplitView, page: Rect, held_x: f32, rest: HeldSplit) -> HeldSplit {
    let (w, h) = (page.w, page.h);
    if !(w > 0.0 && h > 0.0) {
        return rest;
    }
    let normal = scaled(&rest.panes, 1.0 / w, 1.0 / h);
    let Some(flight) = observe(split, normal.clone(), motion_clock::now()) else {
        return rest;
    };
    let panes = scaled(&blend(&flight.from, &normal, flight.t), w, h);
    let viewports = normal
        .iter()
        .zip(&panes)
        .zip(&rest.panes)
        .map(|(((tab, to), (_, now)), (_, rest_pane))| {
            let born = find(&flight.from, tab).is_none();
            let start = start_of(&flight.from, tab, *to);
            let held = find(&rest.viewports, tab).unwrap_or(*rest_pane);
            let (width, height) = ((start.w * w).max(held.w), (start.h * h).max(held.h));
            let x = if anchors_trailing(*to, born) {
                now.right() - width
            } else {
                now.x
            };
            (
                tab.clone(),
                Rect::new(page.x + x - held_x, now.y, width, height),
            )
        })
        .collect();
    HeldSplit {
        dividers: dividers_between(split, &panes, w, h),
        panes,
        viewports,
    }
}

fn dividers_between(
    split: &SplitView,
    panes: &[(TabId, Rect)],
    width: f32,
    height: f32,
) -> Vec<Divider> {
    let horizontal = split.orientation == Orientation::Horizontal;
    let span = |slot: &SplitSlot| {
        slot.tab_ids()
            .into_iter()
            .filter_map(|tab| find(panes, tab))
            .map(|r| {
                if horizontal {
                    (r.x, r.right())
                } else {
                    (r.y, r.bottom())
                }
            })
            .reduce(|(a, b), (c, d)| (a.min(c), b.max(d)))
    };
    let mut out = Vec::new();
    for (index, slot) in split.slots.iter().enumerate() {
        if let SplitSlot::Stack { stack, .. } = slot
            && let (Some(a), Some(b)) = (find(panes, &stack[0]), find(panes, &stack[1]))
        {
            let (near, far) = if horizontal {
                (a.bottom(), b.y)
            } else {
                (a.right(), b.x)
            };
            if far >= near {
                out.push(Divider {
                    kind: DividerKind::Stack,
                    vertical: !horizontal,
                    rect: if horizontal {
                        Rect::new(a.x, near, a.w, far - near)
                    } else {
                        Rect::new(near, a.y, far - near, a.h)
                    },
                });
            }
        }
        let next = split.slots.get(index + 1).and_then(span);
        if let (Some((_, near)), Some((far, _))) = (span(slot), next)
            && far >= near
        {
            out.push(Divider {
                kind: DividerKind::Root(index),
                vertical: horizontal,
                rect: if horizontal {
                    Rect::new(near, 0.0, far - near, height)
                } else {
                    Rect::new(0.0, near, width, far - near)
                },
            });
        }
    }
    out
}

pub(crate) fn moving(window: &WindowId) -> bool {
    let now = motion_clock::now();
    SHOWN.with_borrow(|shown| match shown.get(window) {
        Some(Shown::Split(known)) => known.flight(now).is_some(),
        _ => false,
    })
}

pub(crate) fn frames(window: &WindowId) -> impl IntoElement {
    let window = window.clone();
    canvas(
        move |_, w, _| {
            if moving(&window) {
                w.request_animation_frame();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_0()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LandingPresence {
    shown: Option<Landing>,
    glide: Option<Rect>,
    showing: bool,
    from: f32,
    since: Option<Instant>,
}

impl LandingPresence {
    pub fn aim(&mut self, landing: Option<Landing>, now: Instant) {
        let showing = landing.is_some();
        let moved = self.showing
            && landing.is_some_and(|(rect, ..)| self.shown.is_none_or(|(at, ..)| at != rect));
        if showing != self.showing || self.since.is_none() && showing || moved {
            let appear = self.appear(now);
            self.glide = self.rect(now).filter(|_| appear > 0.0);
            self.from = appear;
            self.since = Some(now);
            self.showing = showing;
        }
        if let Some(landing) = landing {
            self.shown = Some(landing);
        }
    }

    fn progress(&self, now: Instant) -> f32 {
        let total = ardia_theme::plugin_style::transition(ardia_theme::motion::live::fast());
        match self.since {
            Some(since) if !motion_clock::still() && !total.is_zero() => {
                (now.saturating_duration_since(since).as_secs_f32() / total.as_secs_f32()).min(1.0)
            }
            _ => 1.0,
        }
    }

    pub fn appear(&self, now: Instant) -> f32 {
        if self.since.is_none() {
            return 0.0;
        }
        let (to, curve) = if self.showing {
            (1.0, Curve::Enter)
        } else {
            (0.0, Curve::Exit)
        };
        self.from + (to - self.from) * curve.ease(self.progress(now))
    }

    fn rect(&self, now: Instant) -> Option<Rect> {
        let (target, ..) = self.shown?;
        Some(match self.glide {
            Some(from) if self.showing => lerp(from, target, Curve::Enter.ease(self.progress(now))),
            Some(from) => from,
            None => target,
        })
    }

    pub fn visible(&self, now: Instant) -> Option<(Landing, f32)> {
        let appear = self.appear(now);
        if !self.showing && appear <= 0.0 {
            return None;
        }
        let (_, side, stacked) = self.shown?;
        Some(((self.rect(now)?, side, stacked), appear))
    }

    pub fn moving(&self, now: Instant) -> bool {
        self.since.is_some() && self.progress(now) < 1.0
    }
}
