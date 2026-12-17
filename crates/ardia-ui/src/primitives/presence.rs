use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Pixels, Styled, Window, canvas, point,
};

use crate::primitives::appear::{Rise, posed};
use crate::primitives::tokens::{Curve, Tween, duration};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Showing {
    pub shown: f32,
    pub leaving: bool,
}

impl Showing {
    pub const SETTLED: Showing = Showing {
        shown: 1.0,
        leaving: false,
    };
}

#[derive(Clone, Debug, PartialEq)]
pub struct Present<T> {
    pub item: T,
    pub showing: Showing,
}

#[derive(Clone, Debug)]
pub struct Presence<T> {
    item: Option<T>,
    tween: Tween,
}

impl<T> Default for Presence<T> {
    fn default() -> Self {
        Presence {
            item: None,
            tween: Tween::at(0.0),
        }
    }
}

fn span(full: Duration, distance: f32) -> Duration {
    full.mul_f32(distance.clamp(0.0, 1.0))
}

impl<T: Clone + PartialEq> Presence<T> {
    pub fn update(&mut self, wanted: Option<&T>, now: Instant, still: bool) -> Option<Present<T>> {
        match wanted {
            Some(item) => {
                self.item = Some(item.clone());
                let at = self.tween.value(now);
                if still {
                    self.tween.jump(1.0);
                } else if self.tween.to < 1.0 {
                    self.tween
                        .retarget(1.0, span(duration::base(), 1.0 - at), Curve::Enter, now);
                }
            }
            None if self.item.is_none() => return None,
            None if still => {
                *self = Presence::default();
                return None;
            }
            None => {
                if self.tween.to > 0.0 {
                    let at = self.tween.value(now);
                    self.tween
                        .retarget(0.0, span(duration::fast(), at), Curve::Exit, now);
                }
                if !self.tween.running(now) {
                    *self = Presence::default();
                    return None;
                }
            }
        }
        self.item.clone().map(|item| Present {
            item,
            showing: Showing {
                shown: self.tween.value(now),
                leaving: self.tween.to < 1.0,
            },
        })
    }

    pub fn running(&self, now: Instant) -> bool {
        self.item.is_some() && self.tween.running(now)
    }
}

impl Presence<()> {
    pub fn amount(&mut self, shown: bool, now: Instant, still: bool) -> f32 {
        self.update(shown.then_some(&()), now, still)
            .map_or(0.0, |present| present.showing.shown)
    }
}

#[derive(Clone, Debug)]
pub struct Presences<K, T> {
    entries: Vec<(K, Presence<T>)>,
}

impl<K, T> Default for Presences<K, T> {
    fn default() -> Self {
        Presences {
            entries: Vec::new(),
        }
    }
}

impl<K: Clone + PartialEq, T: Clone + PartialEq> Presences<K, T> {
    pub fn update(
        &mut self,
        wanted: impl IntoIterator<Item = (K, T)>,
        now: Instant,
        still: bool,
    ) -> Vec<(K, Present<T>)> {
        let wanted: Vec<(K, T)> = wanted.into_iter().collect();
        for (key, _) in &wanted {
            if !self.entries.iter().any(|(known, _)| known == key) {
                self.entries.push((key.clone(), Presence::default()));
            }
        }
        let mut shown = Vec::new();
        self.entries.retain_mut(|(key, presence)| {
            let item = wanted
                .iter()
                .find(|(want, _)| want == key)
                .map(|(_, item)| item);
            match presence.update(item, now, still) {
                Some(present) => {
                    shown.push((key.clone(), present));
                    true
                }
                None => false,
            }
        });
        shown
    }

    pub fn running(&self, now: Instant) -> bool {
        self.entries
            .iter()
            .any(|(_, presence)| presence.running(now))
    }
}

pub fn present(
    id: impl Into<ElementId>,
    element: impl IntoElement,
    rise: Rise,
    showing: Showing,
) -> AnyElement {
    let posed = posed(id, element, rise, showing.shown);
    if showing.leaving { inert(posed) } else { posed }
}

pub fn ticking(running: bool) -> AnyElement {
    canvas(
        move |_, window, _| {
            if running {
                window.request_animation_frame();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_0()
    .into_any_element()
}

pub struct Inert {
    child: AnyElement,
}

pub fn inert(child: impl IntoElement) -> AnyElement {
    Inert {
        child: child.into_any_element(),
    }
    .into_any_element()
}

impl Element for Inert {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let viewport = Bounds::new(point(Pixels::ZERO, Pixels::ZERO), window.viewport_size());
        let child = &mut self.child;
        window.prepaint_inert_for_snapshot(viewport, |window| child.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(at: Instant, ms: u64) -> Instant {
        at + Duration::from_millis(ms)
    }

    fn shown<T>(present: Option<Present<T>>) -> f32 {
        present.map_or(0.0, |p| p.showing.shown)
    }

    #[test]
    fn an_element_enters_on_the_base_curve_and_leaves_faster_on_the_exit_curve() {
        let start = Instant::now();
        let mut presence = Presence::default();
        assert_eq!(shown(presence.update(Some(&1), start, false)), 0.0);
        let half_in = shown(presence.update(Some(&1), ms(start, 75), false));
        assert!((half_in - Curve::Enter.ease(0.5)).abs() < 1e-4, "{half_in}");
        assert_eq!(shown(presence.update(Some(&1), ms(start, 150), false)), 1.0);
        let leaving = presence.update(None, ms(start, 200), false).unwrap();
        assert_eq!(
            (leaving.item, leaving.showing),
            (
                1,
                Showing {
                    shown: 1.0,
                    leaving: true
                }
            )
        );
        let half_out = shown(presence.update(None, ms(start, 250), false));
        assert!(
            (half_out - (1.0 - Curve::Exit.ease(0.5))).abs() < 1e-4,
            "{half_out}"
        );
        assert!(presence.update(None, ms(start, 300), false).is_none());
        assert!(!presence.running(ms(start, 300)));
    }

    #[test]
    fn reopening_while_leaving_carries_on_from_the_current_value() {
        let start = Instant::now();
        let mut presence = Presence::default();
        presence.update(Some(&"menu"), start, false);
        presence.update(Some(&"menu"), ms(start, 150), false);
        presence.update(None, ms(start, 200), false);
        let before = shown(presence.update(None, ms(start, 250), false));
        let after = presence
            .update(Some(&"menu"), ms(start, 250), false)
            .unwrap();
        assert!((after.showing.shown - before).abs() < 1e-6);
        assert!(!after.showing.leaving);
        let next = shown(presence.update(Some(&"menu"), ms(start, 258), false));
        assert!(next > before && next < 1.0, "{before} -> {next}");
    }

    #[test]
    fn closing_mid_entrance_leaves_from_where_it_got_to() {
        let start = Instant::now();
        let mut presence = Presence::default();
        presence.update(Some(&1), start, false);
        let at = shown(presence.update(Some(&1), ms(start, 40), false));
        let first = presence.update(None, ms(start, 40), false).unwrap();
        assert!((first.showing.shown - at).abs() < 1e-6);
        let next = shown(presence.update(None, ms(start, 48), false));
        assert!(next < at);
        assert!(presence.update(None, ms(start, 40 + 100), false).is_none());
    }

    #[test]
    fn reduce_motion_jumps_both_ways() {
        let start = Instant::now();
        let mut presence = Presence::default();
        assert_eq!(shown(presence.update(Some(&1), start, true)), 1.0);
        assert!(presence.update(None, ms(start, 8), true).is_none());
    }

    #[test]
    fn an_element_left_alone_on_screen_still_eases_out() {
        let start = Instant::now();
        let mut presence = Presence::default();
        presence.update(Some(&1), start, false);
        presence.update(Some(&1), ms(start, 150), false);
        let idle = ms(start, 4000);
        let closing = presence.update(None, idle, false).expect("still drawn");
        assert_eq!(closing.showing.shown, 1.0);
        assert!(closing.showing.leaving);
        assert!(presence.running(idle));
        assert!(shown(presence.update(None, ms(start, 4050), false)) < 1.0);
        assert!(presence.update(None, ms(start, 4100), false).is_none());
    }

    #[test]
    fn a_changed_item_updates_in_place() {
        let start = Instant::now();
        let mut presence = Presence::default();
        presence.update(Some(&1), start, false);
        presence.update(Some(&1), ms(start, 150), false);
        let swapped = presence.update(Some(&2), ms(start, 158), false).unwrap();
        assert_eq!((swapped.item, swapped.showing), (2, Showing::SETTLED));
    }

    #[test]
    fn keyed_entries_leave_one_by_one_and_keep_their_order() {
        let start = Instant::now();
        let mut all = Presences::default();
        all.update([("a", 1), ("b", 2)], start, false);
        all.update([("a", 1), ("b", 2)], ms(start, 150), false);
        let frame = all.update([("b", 2)], ms(start, 158), false);
        let keys: Vec<_> = frame.iter().map(|(k, p)| (*k, p.showing.leaving)).collect();
        assert_eq!(keys, vec![("a", true), ("b", false)]);
        assert!(all.running(ms(start, 158)));
        let frame = all.update([("b", 2)], ms(start, 300), false);
        assert_eq!(frame.len(), 1);
        assert!(!all.running(ms(start, 300)));
    }
}
