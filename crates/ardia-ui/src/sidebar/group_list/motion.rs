use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use ardia_state::GroupId;
use ardia_theme::motion::{CubicBezier, HOVER_CARD_FADE_MS, duration, millis};
use gpui::{App, Global, SharedString, Window, WindowId};

pub const FOLD: Duration = duration::BASE;
pub const FOLD_CURVE: CubicBezier = CubicBezier::EASE_OUT_STRONG;
pub const FOLD_STUTTER_GAP: Duration = Duration::from_millis(34);
pub const FOLD_OVERRUN_GUARD: Duration = Duration::from_millis(50);
pub const FOLD_TIMED_FOR: Duration = Duration::from_millis(1000);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transition {
    pub on: bool,
    pub at: Instant,
}

impl Transition {
    fn settled(on: bool) -> Self {
        Transition {
            on,
            at: crate::sidebar::motion_clock::now() - Duration::from_secs(1),
        }
    }

    pub fn progress(&mut self, span: Duration, curve: CubicBezier) -> (f32, bool) {
        if crate::sidebar::motion_clock::still() {
            self.at = crate::sidebar::motion_clock::now() - span;
            return (if self.on { 1.0 } else { 0.0 }, false);
        }
        let t = crate::sidebar::motion_clock::since(self.at).as_secs_f64() / span.as_secs_f64();
        let moving = t < 1.0;
        let eased = curve.ease(t.clamp(0.0, 1.0)) as f32;
        (if self.on { eased } else { 1.0 - eased }, moving)
    }
}

#[derive(Clone, Debug)]
struct Hovered {
    group: GroupId,
    ancestors: Vec<GroupId>,
}

#[derive(Clone, Debug)]
struct FoldTiming {
    consent: Option<ardia_telemetry::consent::Consent>,
    started: Instant,
    last: Instant,
    worst: Duration,
    kept: bool,
    nested: bool,
    capped: bool,
}

impl FoldTiming {
    fn start() -> Self {
        let now = crate::sidebar::motion_clock::now();
        FoldTiming {
            consent: ardia_telemetry::consent::consent_now(),
            started: now,
            last: now,
            worst: Duration::ZERO,
            kept: false,
            nested: false,
            capped: false,
        }
    }

    fn frame(&mut self) {
        let now = crate::sidebar::motion_clock::now();
        self.worst = self.worst.max(now.saturating_duration_since(self.last));
        self.last = now;
    }

    fn finish(mut self) {
        self.frame();
        let consent = self.consent.as_ref();
        let took = self.last.saturating_duration_since(self.started);
        let timed = took <= FOLD_TIMED_FOR;
        ardia_telemetry::counts::add_for(consent, "sidebar_folds", 1);
        if timed && self.worst > FOLD_STUTTER_GAP {
            ardia_telemetry::counts::add_for(consent, "sidebar_fold_stutters", 1);
        }
        if timed && took > FOLD + FOLD_OVERRUN_GUARD {
            ardia_telemetry::counts::add_for(consent, "sidebar_fold_overruns", 1);
        }
        if self.kept {
            ardia_telemetry::counts::add_for(consent, "sidebar_folds_kept", 1);
        }
        if self.nested {
            ardia_telemetry::counts::add_for(consent, "sidebar_folds_nested", 1);
        }
        if self.capped {
            ardia_telemetry::counts::add_for(consent, "sidebar_folds_capped", 1);
        }
    }
}

#[derive(Clone, Debug)]
struct KeptRows {
    flags: Vec<bool>,
    fade: Transition,
}

#[derive(Default)]
pub struct GroupUi {
    hovered: Vec<Hovered>,
    folds: Folds,
    kept_rows: HashMap<GroupId, KeptRows>,
    boxes: HashMap<GroupId, Transition>,
    timings: HashMap<GroupId, FoldTiming>,
}

#[derive(Default)]
struct GroupUis(HashMap<WindowId, GroupUi>);

impl Global for GroupUis {}

impl GroupUi {
    pub fn set_hovered(&mut self, group: &GroupId, ancestors: Vec<GroupId>, hovered: bool) {
        self.hovered.retain(|h| &h.group != group);
        if hovered {
            self.hovered.push(Hovered {
                group: group.clone(),
                ancestors,
            });
        }
    }

    pub fn innermost(&self, group: &GroupId) -> bool {
        self.hovered.iter().any(|h| &h.group == group)
            && !self
                .hovered
                .iter()
                .any(|h| &h.group != group && h.ancestors.contains(group))
    }

    pub fn open(&mut self, group: &GroupId, open: bool) -> (f32, bool) {
        let entry = Rc::make_mut(&mut self.folds)
            .entry(group.clone())
            .or_insert_with(|| Transition::settled(open));
        if entry.on != open {
            let (now, moving) = entry.progress(FOLD, FOLD_CURVE);
            let elapsed = if moving {
                let target = if open { now } else { 1.0 - now };
                FOLD.mul_f32(FOLD_CURVE.invert(f64::from(target)) as f32)
            } else {
                Duration::ZERO
            };
            *entry = Transition {
                on: open,
                at: crate::sidebar::motion_clock::now() - elapsed,
            };
            self.timings.insert(group.clone(), FoldTiming::start());
        }
        let (now, moving) = entry.progress(FOLD, FOLD_CURVE);
        if moving {
            if let Some(timing) = self.timings.get_mut(group) {
                timing.frame();
            }
        } else if let Some(timing) = self.timings.remove(group) {
            timing.finish();
        }
        (now, moving)
    }

    pub fn leaving_rows(
        &mut self,
        group: &GroupId,
        collapsed: bool,
        kept: &[bool],
    ) -> Option<(Vec<bool>, f32)> {
        if !collapsed {
            self.kept_rows.remove(group);
            return None;
        }
        if kept.iter().any(|k| *k) {
            let unchanged = self
                .kept_rows
                .get(group)
                .is_some_and(|rows| rows.fade.on && rows.flags == kept);
            if !unchanged {
                self.kept_rows.insert(
                    group.clone(),
                    KeptRows {
                        flags: kept.to_vec(),
                        fade: Transition::settled(true),
                    },
                );
            }
            return None;
        }
        let rows = self.kept_rows.get_mut(group)?;
        if rows.flags.len() != kept.len() {
            self.kept_rows.remove(group);
            return None;
        }
        if rows.fade.on {
            rows.fade = Transition {
                on: false,
                at: crate::sidebar::motion_clock::now(),
            };
        }
        let (share, moving) = rows.fade.progress(FOLD, FOLD_CURVE);
        if moving {
            Some((rows.flags.clone(), share))
        } else {
            self.kept_rows.remove(group);
            None
        }
    }

    pub fn keeps_rows(&mut self, group: &GroupId) {
        if let Some(timing) = self.timings.get_mut(group) {
            timing.kept = true;
        }
    }

    pub fn nests(&mut self, group: &GroupId, ancestors: &[GroupId]) {
        for id in std::iter::once(group).chain(ancestors) {
            if let Some(timing) = self.timings.get_mut(id) {
                timing.nested = true;
            }
        }
    }

    pub fn caps(&mut self, group: &GroupId) {
        if let Some(timing) = self.timings.get_mut(group) {
            timing.capped = true;
        }
    }

    pub fn box_opacity(&mut self, group: &GroupId, shown: bool) -> (f32, bool) {
        let entry = self
            .boxes
            .entry(group.clone())
            .or_insert_with(|| Transition::settled(shown));
        if entry.on != shown {
            let (now, moving) = entry.progress(millis(HOVER_CARD_FADE_MS), CubicBezier::HOVER_CARD);
            let elapsed = if moving {
                let target = if shown { now } else { 1.0 - now };
                millis(HOVER_CARD_FADE_MS)
                    .mul_f32(CubicBezier::HOVER_CARD.invert(f64::from(target)) as f32)
            } else {
                Duration::ZERO
            };
            *entry = Transition {
                on: shown,
                at: crate::sidebar::motion_clock::now() - elapsed,
            };
        }
        entry.progress(millis(HOVER_CARD_FADE_MS), CubicBezier::HOVER_CARD)
    }
}

impl GroupUis {
    fn scope(&mut self, window: WindowId) -> &mut GroupUi {
        self.0.entry(window).or_default()
    }
}

pub fn group_ui<'a>(window: &Window, cx: &'a mut App) -> &'a mut GroupUi {
    cx.default_global::<GroupUis>()
        .scope(window.window_handle().window_id())
}

type Folds = Rc<HashMap<GroupId, Transition>>;

thread_local! {
    static DRAWING_FOLDS: std::cell::RefCell<Option<Folds>> = const { std::cell::RefCell::new(None) };
}

pub(crate) fn with_folds<R>(window: &Window, cx: &mut App, draw: impl FnOnce(&Window) -> R) -> R {
    let folds = Rc::clone(&group_ui(window, cx).folds);
    let previous = DRAWING_FOLDS.replace(Some(folds));
    let result = draw(window);
    DRAWING_FOLDS.replace(previous);
    result
}

pub(super) fn expanding(group: &GroupId) -> bool {
    DRAWING_FOLDS.with_borrow(|folds| {
        folds.as_ref().is_none_or(|folds| {
            folds
                .get(group)
                .is_some_and(|fold| !fold.on || crate::sidebar::motion_clock::since(fold.at) < FOLD)
        })
    })
}

pub(crate) fn fold_in_motion() -> bool {
    DRAWING_FOLDS.with_borrow(|folds| {
        folds.as_ref().is_some_and(|folds| {
            folds
                .values()
                .any(|fold| crate::sidebar::motion_clock::since(fold.at) < FOLD)
        })
    })
}

pub(crate) fn forget_window(window: WindowId, cx: &mut App) {
    if cx.has_global::<GroupUis>() {
        cx.global_mut::<GroupUis>().0.remove(&window);
    }
}

#[cfg(test)]
pub(crate) fn kept_for(window: WindowId, cx: &App) -> usize {
    cx.try_global::<GroupUis>()
        .map_or(0, |uis| usize::from(uis.0.contains_key(&window)))
}

pub fn unhover_on_mount(key: &GroupId, window: &mut Window, cx: &mut App) {
    let id = SharedString::from(format!("hover-mount:{}", key.as_str()));
    let key = key.clone();
    window.use_keyed_state(id, cx, move |window, cx| {
        group_ui(window, cx).set_hovered(&key, Vec::new(), false);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_innermost_hovered_group_lights_its_box() {
        let mut ui = GroupUi::default();
        let outer = GroupId::new("outer");
        let inner = GroupId::new("inner");
        ui.set_hovered(&outer, Vec::new(), true);
        assert!(ui.innermost(&outer));
        ui.set_hovered(&inner, vec![outer.clone()], true);
        assert!(!ui.innermost(&outer));
        assert!(ui.innermost(&inner));
        ui.set_hovered(&inner, vec![outer.clone()], false);
        assert!(ui.innermost(&outer));
    }

    #[test]
    fn the_same_folder_in_another_window_keeps_its_own_fold_and_hover() {
        let mut uis = GroupUis::default();
        let (a, b) = (WindowId::from(1u64), WindowId::from(2u64));
        let g = GroupId::new("g");
        assert_eq!(uis.scope(a).open(&g, true), (1.0, false));
        assert_eq!(uis.scope(b).open(&g, false), (0.0, false));
        assert_eq!(uis.scope(a).open(&g, true), (1.0, false));
        uis.scope(b).set_hovered(&g, Vec::new(), true);
        assert!(uis.scope(b).innermost(&g));
        assert!(!uis.scope(a).innermost(&g));
    }

    #[test]
    fn a_fold_starts_settled_and_moves_on_change() {
        let mut ui = GroupUi::default();
        let g = GroupId::new("g");
        assert_eq!(ui.open(&g, false), (0.0, false));
        let (open, moving) = ui.open(&g, true);
        assert!(moving);
        assert!(open < 0.5);
        assert_eq!(ui.box_opacity(&g, true), (1.0, false));
        let (shown, moving) = ui.box_opacity(&g, false);
        assert!(moving && shown > 0.9);
    }
}
