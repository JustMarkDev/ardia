use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::scale::px;
use ardia_state::state::TabMap;
use ardia_state::{TabId, WindowId};
use gpui::{AnyElement, IntoElement, ScrollHandle, Styled, canvas, point};

use crate::sidebar::strip_layout::TabWidths;

pub const SLIDE: Duration = ardia_theme::motion::STRIP_REFLOW;
pub const APPEAR: Duration = ardia_theme::motion::STRIP_REFLOW;
pub const TOGGLE: Duration = ardia_theme::motion::STRIP_TOGGLE;
pub const EDGE_FADE_ONSET: f32 = 24.0;

pub fn slide_ease(t: f32) -> f32 {
    ardia_theme::motion::strip_ease(f64::from(t)) as f32
}

pub fn appear_ease(t: f32) -> f32 {
    slide_ease(t)
}

pub fn toggle_ease(t: f32) -> f32 {
    ardia_theme::motion::ease_out_cubic(f64::from(t)) as f32
}

fn progress(start: Instant, now: Instant, length: Duration) -> f32 {
    if length.is_zero() {
        return 1.0;
    }
    now.saturating_duration_since(start).as_secs_f32() / length.as_secs_f32()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slide {
    pub from: f32,
    pub from_width: f32,
    pub start: Instant,
}

impl Slide {
    pub fn at(&self, to: (f32, f32), now: Instant) -> (f32, f32) {
        let eased = slide_ease(progress(self.start, now, SLIDE));
        (
            self.from + (to.0 - self.from) * eased,
            self.from_width + (to.1 - self.from_width) * eased,
        )
    }

    pub fn done(&self, now: Instant) -> bool {
        progress(self.start, now, SLIDE) >= 1.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Toggle {
    pub from: f32,
    pub to: f32,
    pub start: Instant,
}

impl Toggle {
    pub fn value(&self, now: Instant) -> f32 {
        self.from + (self.to - self.from) * toggle_ease(progress(self.start, now, TOGGLE))
    }

    pub fn running(&self, now: Instant) -> bool {
        self.from != self.to && progress(self.start, now, TOGGLE) < 1.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Held {
    pub widths: TabWidths,
    pub end: f32,
}

#[derive(PartialEq)]
pub struct LayoutKey {
    pub generation: u64,
    pub widths: TabWidths,
    pub page_width: u32,
    pub active: TabId,
    pub new_tab: Option<f32>,
    pub end: f32,
    pub folded: std::collections::HashSet<TabId>,
}

#[derive(Default)]
pub struct StripMotion {
    pub xs: HashMap<String, (f32, f32)>,
    pub was: HashMap<String, Was>,
    pub tabs: std::sync::Arc<TabMap>,
    pub placed: HashMap<String, HashMap<String, (f32, f32)>>,
    pub chip_widths: HashMap<String, Toggle>,
    pub drawn_bounds: Vec<(f32, f32)>,
    pub slides: HashMap<String, Slide>,
    pub appears: HashMap<String, Instant>,
    pub groups: HashMap<String, (bool, Toggle, Toggle)>,
    pub held: Option<Held>,
    pub last_widths: Option<Held>,
    pub hovered: bool,
    pub count: usize,
    pub page_width: f32,
    pub seeded: bool,
    pub layout: Option<LayoutKey>,
    pub scroll: Option<ScrollGlide>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollGlide {
    pub from: f32,
    pub to: f32,
    pub start: Instant,
}

impl ScrollGlide {
    pub fn at(&self, now: Instant) -> f32 {
        let t = progress(self.start, now, ardia_theme::motion::STRIP_SCROLL);
        self.from + (self.to - self.from) * slide_ease(t)
    }

    pub fn done(&self, now: Instant) -> bool {
        progress(self.start, now, ardia_theme::motion::STRIP_SCROLL) >= 1.0
    }
}

fn scrolled(scroll: &ScrollHandle) -> f32 {
    -crate::scale::points(scroll.offset().x)
}

fn scroll_to(scroll: &ScrollHandle, x: f32) {
    let x = x.clamp(0.0, crate::sidebar::strip_modes::max_scroll(scroll));
    scroll.set_offset(point(px(-x), px(0.)));
}

pub fn glide_scroll(window: &WindowId, scroll: &ScrollHandle, to: f32, now: Instant, still: bool) {
    with(window, |m| {
        if still {
            m.scroll = None;
            scroll_to(scroll, to);
        } else if m.scroll.is_none_or(|g| (g.to - to).abs() >= 0.5) {
            let from = m.scroll.map_or_else(|| scrolled(scroll), |g| g.at(now));
            m.scroll = Some(ScrollGlide {
                from,
                to,
                start: now,
            });
        }
    });
}

pub fn step_scroll(window: &WindowId, scroll: &ScrollHandle, now: Instant) -> bool {
    with(window, |m| {
        let Some(glide) = m.scroll else {
            return false;
        };
        scroll_to(scroll, glide.at(now));
        if glide.done(now) {
            m.scroll = None;
        }
        m.scroll.is_some()
    })
}

pub fn stop_scroll(window: &WindowId) {
    with(window, |m| m.scroll = None);
}

thread_local! {
    static MOTION: RefCell<HashMap<WindowId, StripMotion>> = RefCell::new(HashMap::new());
}

pub fn with<R>(window: &WindowId, f: impl FnOnce(&mut StripMotion) -> R) -> R {
    MOTION.with(|m| f(m.borrow_mut().entry(window.clone()).or_default()))
}

pub fn forget(window: &WindowId) {
    MOTION.with(|m| m.borrow_mut().remove(window));
}

pub struct Shot {
    pub key: String,
    pub x: f32,
    pub width: f32,
    pub tabs: Vec<TabId>,
    pub shown: Vec<TabId>,
    pub group: bool,
    pub sized: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Was {
    index: usize,
    pub tabs: Vec<TabId>,
    pub shown: Vec<TabId>,
    pub group: bool,
}

#[derive(Debug, Default, PartialEq)]
struct Plan {
    moved: Vec<String>,
    appeared: Vec<String>,
    closed: bool,
    stepped: bool,
}

fn plan(
    before: &StripMotion,
    after: &[Shot],
    xs: &HashMap<String, (f32, f32)>,
    tabs: &TabMap,
    viewport: (f32, f32),
    now: Instant,
) -> Plan {
    let seen = |x: f32, w: f32| x + w > viewport.0 - 48.0 && x < viewport.1 + 48.0;
    let gone = |t: &TabId| !tabs.contains_key(t);
    let new = |t: &TabId| !before.tabs.contains_key(t);
    let member_changed = after.iter().any(|s| {
        before
            .was
            .get(&s.key)
            .is_some_and(|was| was.shown.iter().any(gone) || s.shown.iter().any(new))
    });
    let closed: Vec<String> = before
        .xs
        .iter()
        .filter(|(k, _)| !k.starts_with('~') && !xs.contains_key(*k))
        .filter(|(k, _)| {
            before
                .was
                .get(*k)
                .is_none_or(|was| was.tabs.iter().all(gone))
        })
        .map(|(k, _)| k.clone())
        .collect();
    let opened: Vec<&Shot> = after
        .iter()
        .filter(|s| {
            !s.key.starts_with('~') && !before.xs.contains_key(&s.key) && s.tabs.iter().all(new)
        })
        .collect();
    let rearranged = before.was.len() == after.len()
        && after.iter().all(|s| before.was.contains_key(&s.key))
        && after
            .iter()
            .enumerate()
            .any(|(i, s)| before.was[&s.key].index != i);
    if closed.is_empty() && opened.is_empty() && !member_changed && !rearranged {
        return Plan::default();
    }
    let moved = if member_changed {
        Vec::new()
    } else {
        after
            .iter()
            .filter(|s| !s.group)
            .filter(|s| {
                before.xs.get(&s.key).is_some_and(|(x, w)| {
                    let resized = s.sized && (w - s.width).abs() >= 0.5;
                    ((x - s.x).abs() >= 0.5 || resized) && (seen(s.x, s.width) || seen(*x, *w))
                })
            })
            .map(|s| s.key.clone())
            .collect()
    };
    let appeared = opened
        .into_iter()
        .filter(|s| !s.group && seen(s.x, s.width))
        .map(|s| s.key.clone())
        .collect();
    let closed = closed.iter().any(|key| {
        let (x, width) = before.shown_bounds(key, now);
        seen(x, width)
    });
    Plan {
        moved,
        appeared,
        closed,
        stepped: member_changed,
    }
}

impl StripMotion {
    fn shown_bounds(&self, key: &str, now: Instant) -> (f32, f32) {
        self.drawn_bounds
            .get(self.was[key].index)
            .copied()
            .unwrap_or_else(|| self.reflow(key, now).unwrap_or(self.xs[key]))
    }

    pub fn land(&mut self, key: &str, delta: f32, now: Instant) -> Option<f32> {
        let index = self.was.get(key)?.index;
        if let Some(bounds) = self.drawn_bounds.get_mut(index) {
            bounds.0 += delta;
            return Some(bounds.0);
        }
        Some(self.shown_bounds(key, now).0 + delta)
    }

    pub fn settle_landed(&mut self, landed: Vec<(String, f32)>, now: Instant) {
        for (key, shown_x) in landed {
            if self.slides.contains_key(&key) {
                continue;
            }
            if let Some(&(x, width)) = self.xs.get(&key)
                && (shown_x - x).abs() >= 0.5
            {
                let from = Slide {
                    from: shown_x,
                    from_width: width,
                    start: now,
                };
                self.slides.insert(key, from);
            }
        }
    }

    pub fn advance(
        &mut self,
        shots: Vec<Shot>,
        tabs: &std::sync::Arc<TabMap>,
        viewport: (f32, f32),
        now: Instant,
        still: bool,
    ) {
        let xs: HashMap<_, _> = shots
            .iter()
            .map(|s| (s.key.clone(), (s.x, s.width)))
            .collect();
        let page_width = viewport.1 - viewport.0;
        let resized = (self.page_width - page_width).abs() > 0.5;
        self.page_width = page_width;
        if !self.seeded || resized || still {
            self.seeded = true;
            self.slides.clear();
            self.appears.clear();
        } else {
            let plan = plan(self, &shots, &xs, tabs, viewport, now);
            if plan != Plan::default() && self.slides.values().any(|s| !s.done(now)) {
                ardia_telemetry::counts::count("tab_strip_motion_interrupts");
            }
            if plan.stepped {
                self.slides.clear();
            }
            let mut starts = HashMap::new();
            for key in &plan.moved {
                let (shown, shown_width) = self.shown_bounds(key, now);
                let sized = shots.iter().any(|s| &s.key == key && s.sized);
                let from_width = if sized { shown_width } else { xs[key].1 };
                starts.insert(key.clone(), (shown, from_width));
            }
            for key in plan.appeared.iter().filter(|k| !k.starts_with('~')) {
                ardia_telemetry::counts::count("tab_strip_open_motions");
                self.appears.insert(key.clone(), now);
            }
            let mut edge: Option<(f32, f32)> = None;
            let mut upstream_reflows = false;
            for (index, shot) in shots.iter().enumerate() {
                if shot.sized && plan.appeared.contains(&shot.key) {
                    let after = shots
                        .get(index + 1)
                        .map_or(0.0, |n| n.x - shot.x - shot.width);
                    let from = edge.map_or(shot.x, |(drawn, laid)| drawn + shot.x - laid);
                    starts.insert(shot.key.clone(), (from, -after));
                }
                let seen = shot.x + shot.width > viewport.0 - 48.0 && shot.x < viewport.1 + 48.0;
                if upstream_reflows && seen && !shot.group {
                    starts
                        .entry(shot.key.clone())
                        .or_insert((shot.x, shot.width));
                }
                upstream_reflows |= starts.contains_key(&shot.key);
                let drawn = match starts.get(&shot.key) {
                    Some(&(x, width)) => x + width,
                    None => shot.x + shot.width,
                };
                edge = Some((drawn, shot.x + shot.width));
            }
            for (key, (from, from_width)) in starts {
                let slide = Slide {
                    from,
                    from_width,
                    start: now,
                };
                self.slides.insert(key, slide);
            }
        }
        self.slides.retain(|_, s| !s.done(now));
        self.appears
            .retain(|_, at| progress(*at, now, APPEAR) < 1.0);
        self.xs = xs;
        self.chip_widths.retain(|key, _| self.xs.contains_key(key));
        self.tabs = std::sync::Arc::clone(tabs);
        self.was.clear();
        self.was
            .extend(shots.into_iter().enumerate().map(|(index, s)| {
                (
                    s.key,
                    Was {
                        index,
                        tabs: s.tabs,
                        shown: s.shown,
                        group: s.group,
                    },
                )
            }));
    }

    pub fn reflow(&self, key: &str, now: Instant) -> Option<(f32, f32)> {
        let slide = self.slides.get(key)?;
        Some(slide.at(*self.xs.get(key)?, now))
    }

    pub fn place(
        &mut self,
        drawn: Vec<(f32, f32)>,
        keys: &[Option<String>],
        now: Instant,
    ) -> HashMap<String, f32> {
        let mut offsets = HashMap::new();
        let placed = drawn
            .into_iter()
            .zip(keys)
            .map(|((at, width), key)| {
                let Some((key, (x, _))) =
                    key.as_deref().and_then(|k| Some((k, self.reflow(k, now)?)))
                else {
                    return (at, width);
                };
                offsets.insert(key.to_owned(), x - at);
                (x, width)
            })
            .collect();
        self.drawn_bounds = placed;
        offsets
    }

    pub fn offset(&self, key: &str, now: Instant) -> f32 {
        self.reflow(key, now)
            .map_or(0.0, |(x, _)| x - self.xs[key].0)
    }

    pub fn shown(&self, key: &str, now: Instant) -> f32 {
        self.appears
            .get(key)
            .map_or(1.0, |at| appear_ease(progress(*at, now, APPEAR)))
    }

    pub fn structural_running(&self, now: Instant) -> bool {
        !self.slides.is_empty()
            || !self.appears.is_empty()
            || self.groups.values().any(|(_, a, _)| a.running(now))
    }

    pub fn running(&self, now: Instant) -> bool {
        self.structural_running(now) || self.resizing(now)
    }

    pub fn resizing(&self, now: Instant) -> bool {
        self.groups.values().any(|(_, _, b)| b.running(now))
            || self.chip_widths.values().any(|w| w.running(now))
    }

    pub fn chip_width(&mut self, key: &str, width: f32, now: Instant, glide: bool) -> f32 {
        let entry = if let Some(entry) = self.chip_widths.get_mut(key) {
            entry
        } else {
            self.chip_widths.entry(key.to_owned()).or_insert(Toggle {
                from: width,
                to: width,
                start: now,
            })
        };
        if !glide || (entry.to - width).abs() > 0.25 {
            if glide {
                ardia_telemetry::counts::count("tab_strip_chip_width_glides");
            }
            *entry = Toggle {
                from: if glide { entry.value(now) } else { width },
                to: width,
                start: now,
            };
        }
        entry.value(now)
    }

    pub fn group(
        &mut self,
        key: &str,
        expanded: bool,
        width: f32,
        now: Instant,
        still: bool,
    ) -> (f32, f32) {
        let open = if expanded { 1.0 } else { 0.0 };
        let entry = self.groups.entry(key.to_owned()).or_insert((
            expanded,
            Toggle {
                from: open,
                to: open,
                start: now,
            },
            Toggle {
                from: width,
                to: width,
                start: now,
            },
        ));
        if still {
            *entry = (
                expanded,
                Toggle {
                    from: open,
                    to: open,
                    start: now,
                },
                Toggle {
                    from: width,
                    to: width,
                    start: now,
                },
            );
        } else {
            if entry.0 != expanded || (entry.1.to - open).abs() > f32::EPSILON {
                entry.1 = Toggle {
                    from: entry.1.value(now),
                    to: open,
                    start: now,
                };
                entry.0 = expanded;
            }
            if (entry.2.to - width).abs() > 0.25 {
                entry.2 = Toggle {
                    from: entry.2.value(now),
                    to: width,
                    start: now,
                };
            }
        }
        (entry.1.value(now), entry.2.value(now))
    }

    pub fn hold(&mut self, count: usize) -> Option<Held> {
        let closed_while_in = self.hovered && count < self.count;
        if closed_while_in && self.held.is_some() {
            ardia_telemetry::counts::count("tab_strip_held_closes");
        }
        if closed_while_in && self.held.is_none() {
            self.held = self.last_widths;
        }
        if count > self.count {
            self.held = None;
        }
        self.count = count;
        self.held
    }

    pub fn remember(&mut self, widths: TabWidths, end: f32) {
        self.last_widths = Some(Held { widths, end });
    }
}

pub fn edge_strength(
    scroll: f32,
    viewport: f32,
    tabs_end: f32,
    inline_buttons: Option<f32>,
) -> (f32, f32) {
    let content =
        tabs_end + inline_buttons.map_or(0.0, |room| crate::sidebar::strip_layout::GAP + room);
    let last = (content - viewport).max(0.0);
    (
        (scroll / EDGE_FADE_ONSET).clamp(0.0, 1.0),
        ((last - scroll) / EDGE_FADE_ONSET).clamp(0.0, 1.0),
    )
}

pub fn frame_driver(running: bool) -> AnyElement {
    canvas(
        move |_, window, _| {
            if running {
                window.request_animation_frame();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size(px(0.))
    .into_any_element()
}

pub fn interactive_frame_driver(running: bool) -> AnyElement {
    canvas(
        move |_, window, _| {
            if running {
                window.request_interactive_frame();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size(px(0.))
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slides_start_where_the_chip_was_and_settle_without_overshoot() {
        let now = Instant::now();
        let slide = Slide {
            from: -177.0,
            from_width: 120.0,
            start: now,
        };
        assert_eq!(slide.at((0.0, 173.0), now), (-177.0, 120.0));
        let (x, width) = slide.at((0.0, 173.0), now + SLIDE / 2);
        assert!(x > -177.0 && x < 0.0 && width > 120.0 && width < 173.0);
        assert!(((x + 177.0) / 177.0 - (width - 120.0) / 53.0).abs() < 1e-5);
        assert_eq!(slide.at((0.0, 173.0), now + SLIDE), (0.0, 173.0));
        assert!(slide.done(now + SLIDE));
    }

    fn tabs(ids: &[&str]) -> std::sync::Arc<TabMap> {
        std::sync::Arc::new(
            ids.iter()
                .map(|id| {
                    let tab = ardia_state::tabs::Tab::new(
                        TabId::new(*id),
                        ardia_state::WindowId::new("w"),
                        ardia_state::ProfileId::new("p"),
                        "",
                        0,
                    );
                    (TabId::new(*id), std::sync::Arc::new(tab))
                })
                .collect(),
        )
    }

    fn shot(k: &str, x: f32) -> Shot {
        Shot {
            key: k.into(),
            x,
            width: 173.0,
            tabs: vec![TabId::new(k)],
            shown: vec![TabId::new(k)],
            group: false,
            sized: true,
        }
    }

    fn group_shot(k: &str, x: f32, width: f32, members: &[&str], shown: &[&str]) -> Shot {
        Shot {
            key: k.into(),
            x,
            width,
            tabs: members.iter().map(|t| TabId::new(*t)).collect(),
            shown: shown.iter().map(|t| TabId::new(*t)).collect(),
            group: true,
            sized: false,
        }
    }

    #[test]
    fn closing_a_tab_slides_the_rest_and_leaves_no_ghost() {
        let now = Instant::now();
        let mut m = StripMotion::default();
        m.advance(
            vec![shot("a", 0.0), shot("b", 177.0), shot("c", 354.0)],
            &tabs(&["a", "b", "c"]),
            (0.0, 900.0),
            now,
            false,
        );
        assert!(!m.running(now));
        m.advance(
            vec![shot("a", 0.0), shot("c", 177.0)],
            &tabs(&["a", "c"]),
            (0.0, 900.0),
            now,
            false,
        );
        assert_eq!(m.offset("c", now), 177.0);
        assert!(m.running(now));
        m.advance(
            vec![shot("a", 0.0), shot("c", 177.0), shot("d", 354.0)],
            &tabs(&["a", "c", "d"]),
            (0.0, 900.0),
            now + SLIDE,
            false,
        );
        assert!(m.shown("d", now + SLIDE) < 0.01);
        assert!((m.shown("d", now + SLIDE + APPEAR) - 1.0).abs() < 1e-4);
        let rest = now + SLIDE + APPEAR;
        m.advance(
            vec![shot("a", 0.0), shot("c", 177.0), shot("d", 354.0)],
            &tabs(&["a", "c", "d"]),
            (0.0, 900.0),
            rest,
            false,
        );
        assert!(!m.running(rest));
        m.advance(
            vec![shot("a", 0.0), shot("c", 177.0)],
            &tabs(&["a", "c"]),
            (0.0, 900.0),
            rest,
            false,
        );
        assert!(
            !m.running(rest),
            "closing the last chip leaves nothing fading where it was"
        );
    }

    #[test]
    fn a_close_slides_the_neighbour_from_where_it_was_drawn() {
        let now = Instant::now();
        let mut m = StripMotion::default();
        m.advance(
            shots(&["a", "b", "c", "d"]),
            &tabs(&["a", "b", "c", "d"]),
            (0.0, 330.0),
            now,
            false,
        );
        m.drawn_bounds = vec![(0., 173.), (177.5, 172.5), (354., 173.), (531., 173.)];
        m.advance(
            shots(&["a", "c"]),
            &tabs(&["a", "c"]),
            (0.0, 330.0),
            now,
            false,
        );
        assert_eq!(m.offset("c", now + SLIDE / 2), 22.125);
        assert_eq!(m.offset("c", now + SLIDE), 0.);
    }

    #[test]
    fn a_group_fold_moves_the_strip_by_its_width_and_slides_nothing() {
        let now = Instant::now();
        let mut m = StripMotion::default();
        let all = tabs(&["a", "b", "c", "d"]);
        let open = group_shot("group:g", 0.0, 600.0, &["a", "b", "c"], &["a", "b", "c"]);
        m.advance(vec![open, shot("d", 607.0)], &all, (0.0, 900.0), now, false);
        let folded = group_shot("group:g", 0.0, 80.0, &["a", "b", "c"], &[]);
        m.advance(
            vec![folded, shot("d", 87.0)],
            &all,
            (0.0, 900.0),
            now,
            false,
        );
        assert_eq!(
            m.offset("d", now),
            0.0,
            "the group's own width glide carries d"
        );
        assert!(m.slides.is_empty() && m.appears.is_empty());
    }

    #[test]
    fn a_reorder_slides_into_place_but_a_wider_selected_tab_never_slides() {
        let now = Instant::now();
        let mut m = StripMotion::default();
        let all = tabs(&["a", "b", "c"]);
        m.advance(
            vec![shot("a", 0.0), shot("b", 177.0), shot("c", 354.0)],
            &all,
            (0.0, 900.0),
            now,
            false,
        );
        m.advance(
            vec![shot("b", 0.0), shot("a", 177.0), shot("c", 354.0)],
            &all,
            (0.0, 900.0),
            now,
            false,
        );
        assert!(
            m.slides.contains_key("a") && m.slides.contains_key("b"),
            "the old strip made room during the drag; without that, chips slide from where they were"
        );
        let mut m = StripMotion::default();
        m.advance(
            vec![shot("a", 0.0), shot("b", 177.0), shot("c", 354.0)],
            &all,
            (0.0, 900.0),
            now,
            false,
        );
        m.advance(
            vec![shot("a", 0.0), shot("b", 233.0), shot("c", 410.0)],
            &all,
            (0.0, 900.0),
            now,
            false,
        );
        assert!(
            m.slides.is_empty(),
            "a width change glides the widths instead"
        );
    }

    #[test]
    fn a_split_or_unsplit_without_a_tab_opening_snaps_like_the_old_strip() {
        let now = Instant::now();
        let mut m = StripMotion::default();
        let all = tabs(&["a", "b", "c"]);
        m.advance(
            vec![shot("a", 0.0), shot("b", 177.0), shot("c", 354.0)],
            &all,
            (0.0, 900.0),
            now,
            false,
        );
        let mut split = shot("a", 0.0);
        split.tabs = vec![TabId::new("a"), TabId::new("b")];
        split.shown = split.tabs.clone();
        split.width = 300.0;
        m.advance(
            vec![split, shot("c", 304.0)],
            &all,
            (0.0, 900.0),
            now,
            false,
        );
        assert!(m.slides.is_empty() && m.appears.is_empty());
    }

    #[test]
    fn closing_a_member_inside_a_group_lands_slides_instead_of_starting_them() {
        let now = Instant::now();
        let mut m = StripMotion::default();
        let g = |w: f32, members: &[&str]| group_shot("group:g", 0.0, w, members, members);
        m.advance(
            vec![g(400.0, &["a", "b"]), shot("d", 407.0)],
            &tabs(&["a", "b", "d"]),
            (0.0, 900.0),
            now,
            false,
        );
        m.advance(
            vec![g(230.0, &["a"]), shot("d", 237.0)],
            &tabs(&["a", "d"]),
            (0.0, 900.0),
            now,
            false,
        );
        assert!(m.slides.is_empty());
    }

    #[test]
    fn chip_widths_glide_like_the_old_use_chip_width_or_snap_when_told() {
        let now = Instant::now();
        let mut m = StripMotion::default();
        assert_eq!(m.chip_width("a", 92.0, now, true), 92.0);
        assert_eq!(m.chip_width("a", 173.0, now, true), 92.0);
        let mid = m.chip_width("a", 173.0, now + TOGGLE / 2, true);
        assert!(mid > 92.0 && mid < 173.0);
        assert_eq!(m.chip_width("a", 173.0, now + TOGGLE / 2, false), 173.0);
        assert_eq!(m.chip_width("a", 173.0, now + TOGGLE, true), 173.0);
        assert_eq!(m.chip_width("a", 120.0, now + TOGGLE, false), 120.0);
    }

    #[test]
    fn group_toggles_glide_in_180ms() {
        let now = Instant::now();
        let mut m = StripMotion::default();
        assert_eq!(m.group("g", false, 50.0, now, false), (0.0, 50.0));
        let (open, width) = m.group("g", true, 400.0, now, false);
        assert_eq!((open, width), (0.0, 50.0));
        let (open, width) = m.group("g", true, 400.0, now + TOGGLE, false);
        assert_eq!((open, width), (1.0, 400.0));
        assert_eq!(m.group("g", false, 50.0, now + TOGGLE, true), (0.0, 50.0));
        assert!(!m.running(now + TOGGLE));
    }

    #[test]
    fn widths_hold_after_a_close_while_the_pointer_is_in() {
        let mut m = StripMotion::default();
        let w = TabWidths {
            chip: 100.0,
            titled: 100.0,
            selected: 173.0,
        };
        assert_eq!(m.hold(5), None);
        m.remember(w, 600.0);
        m.hovered = true;
        assert_eq!(
            m.hold(4),
            Some(Held {
                widths: w,
                end: 600.0
            })
        );
        m.hovered = false;
        m.held = None;
        assert_eq!(m.hold(4), None);
    }

    #[test]
    fn edges_fade_to_the_floor_only_where_more_tabs_hide() {
        assert_eq!(edge_strength(0.0, 500.0, 500.0, None), (0.0, 0.0));
        assert!(edge_strength(0.0, 500.0, 500.0, Some(32.0)).1 > 0.0);
        let s = edge_strength(100.0, 500.0, 1000.0, None);
        assert_eq!(s, (1.0, 1.0));
    }

    fn shots(ids: &[&str]) -> Vec<Shot> {
        ids.iter()
            .enumerate()
            .map(|(i, k)| shot(k, i as f32 * 177.0))
            .collect()
    }

    #[test]
    fn a_close_landing_mid_slide_and_a_close_into_held_widths_are_counted() {
        let sharing = crate::tests::sharing::on("strip-motion-counts");
        let now = Instant::now();
        let mut m = StripMotion::default();
        let step = |m: &mut StripMotion, ids: &[&str], at: Instant| {
            m.advance(shots(ids), &tabs(ids), (0.0, 900.0), at, false);
        };
        step(&mut m, &["a", "b", "c", "d"], now);
        step(&mut m, &["a", "c", "d"], now);
        step(&mut m, &["a", "d"], now + SLIDE / 2);
        step(&mut m, &["d"], now + SLIDE * 3);
        m.hovered = true;
        m.remember(
            TabWidths {
                chip: 177.0,
                titled: 177.0,
                selected: 177.0,
            },
            531.0,
        );
        assert!(m.hold(3).is_none());
        assert!(
            m.hold(2).is_some(),
            "the first close in the strip holds the widths"
        );
        assert!(m.hold(1).is_some());
        assert!(m.hold(2).is_none(), "an open lets the widths go");
        let counts = ardia_telemetry::counts::take(sharing.on.as_ref());
        let field = |name: &str| {
            counts
                .get(name)
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0)
        };
        assert_eq!(field("tab_strip_motion_interrupts"), 1, "{counts:?}");
        assert_eq!(field("tab_strip_held_closes"), 1, "{counts:?}");
    }
}
