use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::primitives::favicon::Favicon;
use crate::scale::px;
use ardia_state::state::TabMap;
use ardia_state::tabs::Tab;
use ardia_state::{TabId, WindowId};
use ardia_theme::motion::CubicBezier;
use gpui::{AnyElement, IntoElement, Styled, canvas};

use crate::sidebar::strip_layout::TabWidths;

pub const SLIDE: Duration = Duration::from_millis(200);
pub const APPEAR: Duration = Duration::from_millis(170);
pub const GHOST_FADE: Duration = Duration::from_millis(140);
pub const TOGGLE: Duration = Duration::from_millis(180);
pub const EDGE_FADE_ONSET: f32 = 24.0;

pub fn slide_ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t) * (1.0 - t)
}

pub fn appear_ease(t: f32) -> f32 {
    CubicBezier::EMIL_EASE_OUT.ease(f64::from(t.clamp(0.0, 1.0))) as f32
}

pub fn toggle_ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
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
    pub start: Instant,
}

impl Slide {
    pub fn offset(&self, now: Instant) -> f32 {
        self.from * (1.0 - slide_ease(progress(self.start, now, SLIDE)))
    }

    pub fn done(&self, now: Instant) -> bool {
        progress(self.start, now, SLIDE) >= 1.0
    }
}

#[derive(Clone, Debug)]
pub struct Ghost {
    pub key: String,
    pub x: f32,
    pub width: f32,
    pub title: String,
    pub favicon: crate::primitives::favicon::Favicon,
    pub start: Instant,
}

impl Ghost {
    pub fn opacity(&self, now: Instant) -> f32 {
        1.0 - appear_ease(progress(self.start, now, GHOST_FADE))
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
    pub slid_at: Option<Instant>,
    pub drawn_bounds: Vec<(f32, f32)>,
    pub slides: HashMap<String, Slide>,
    pub appears: HashMap<String, Instant>,
    pub ghosts: Vec<Ghost>,
    pub groups: HashMap<String, (bool, Toggle, Toggle)>,
    pub held: Option<Held>,
    pub last_widths: Option<Held>,
    pub hovered: bool,
    pub count: usize,
    pub page_width: f32,
    pub seeded: bool,
    pub layout: Option<LayoutKey>,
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
    closed: Vec<(String, f32, f32)>,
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
                    (x - s.x).abs() >= 0.5 && (seen(s.x, s.width) || seen(*x, *w))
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
    let closed = closed
        .into_iter()
        .filter_map(|key| {
            let (x, width) = before.shown_bounds(&key, now);
            seen(x, width).then_some((key, x, width))
        })
        .collect();
    Plan {
        moved,
        appeared,
        closed,
        stepped: member_changed,
    }
}

impl StripMotion {
    fn shown_bounds(&self, key: &str, now: Instant) -> (f32, f32) {
        let (x, width) = self
            .drawn_bounds
            .get(self.was[key].index)
            .copied()
            .unwrap_or(self.xs[key]);
        (x + self.offset(key, now), width)
    }

    pub fn land(&mut self, key: &str, delta: f32, now: Instant) -> Option<f32> {
        let index = self.was.get(key)?.index;
        let x = if let Some(bounds) = self.drawn_bounds.get_mut(index) {
            bounds.0 += delta;
            bounds.0
        } else {
            self.xs[key].0 + delta
        };
        Some(x + self.offset(key, now))
    }

    pub fn advance(
        &mut self,
        shots: Vec<Shot>,
        tabs: &std::sync::Arc<TabMap>,
        viewport: (f32, f32),
        now: Instant,
        still: bool,
        favicon: impl Fn(&Tab) -> Favicon,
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
            self.ghosts.clear();
        } else {
            let plan = plan(self, &shots, &xs, tabs, viewport, now);
            if plan != Plan::default() && self.slides.values().any(|s| !s.done(now)) {
                ardia_telemetry::counts::count("tab_strip_motion_interrupts");
            }
            if plan.stepped {
                self.slides.clear();
            }
            if !plan.moved.is_empty() {
                self.slid_at = Some(now);
            }
            for key in plan.moved {
                let new_x = xs[&key].0;
                let (shown, _) = self.shown_bounds(&key, now);
                self.slides.insert(
                    key,
                    Slide {
                        from: shown - new_x,
                        start: now,
                    },
                );
            }
            for key in plan.appeared.into_iter().filter(|k| !k.starts_with('~')) {
                ardia_telemetry::counts::count("tab_strip_open_motions");
                self.appears.insert(key, now);
            }
            ardia_telemetry::counts::add("tab_strip_close_motions", plan.closed.len() as u64);
            for (key, x, width) in plan.closed {
                let was = &self.was[&key];
                if !was.group
                    && let [id] = was.tabs.as_slice()
                    && let Some(tab) = self.tabs.get(id)
                {
                    self.ghosts.push(Ghost {
                        key,
                        x,
                        width,
                        title: crate::window::chrome::tab_title(tab).to_string(),
                        favicon: favicon(tab),
                        start: now,
                    });
                }
            }
        }
        self.slides.retain(|_, s| !s.done(now));
        self.appears
            .retain(|_, at| progress(*at, now, APPEAR) < 1.0);
        self.ghosts
            .retain(|g| progress(g.start, now, GHOST_FADE) < 1.0);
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

    pub fn offset(&self, key: &str, now: Instant) -> f32 {
        self.slides.get(key).map_or(0.0, |s| s.offset(now))
    }

    pub fn shown(&self, key: &str, now: Instant) -> f32 {
        self.appears
            .get(key)
            .map_or(1.0, |at| appear_ease(progress(*at, now, APPEAR)))
    }

    pub fn structural_running(&self, now: Instant) -> bool {
        !self.slides.is_empty()
            || !self.appears.is_empty()
            || !self.ghosts.is_empty()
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

pub fn edge_strength(scroll: f32, viewport: f32, content: f32) -> (f32, f32) {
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
            start: now,
        };
        assert_eq!(slide.offset(now), -177.0);
        let mid = slide.offset(now + SLIDE / 2);
        assert!(mid > -177.0 && mid < 0.0);
        assert_eq!(slide.offset(now + SLIDE), 0.0);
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
        }
    }

    #[test]
    fn closing_a_tab_slides_the_rest_and_leaves_a_ghost() {
        let now = Instant::now();
        let mut m = StripMotion::default();
        m.advance(
            vec![shot("a", 0.0), shot("b", 177.0), shot("c", 354.0)],
            &tabs(&["a", "b", "c"]),
            (0.0, 900.0),
            now,
            false,
            crate::primitives::favicon::tab_favicon_of,
        );
        assert!(!m.running(now));
        m.advance(
            vec![shot("a", 0.0), shot("c", 177.0)],
            &tabs(&["a", "c"]),
            (0.0, 900.0),
            now,
            false,
            crate::primitives::favicon::tab_favicon_of,
        );
        assert_eq!(m.offset("c", now), 177.0);
        assert_eq!(m.ghosts.len(), 1);
        assert!(m.running(now));
        m.advance(
            vec![shot("a", 0.0), shot("c", 177.0), shot("d", 354.0)],
            &tabs(&["a", "c", "d"]),
            (0.0, 900.0),
            now + SLIDE,
            false,
            crate::primitives::favicon::tab_favicon_of,
        );
        assert!(m.shown("d", now + SLIDE) < 0.01);
        assert!((m.shown("d", now + SLIDE + APPEAR) - 1.0).abs() < 1e-4);
    }

    #[test]
    fn only_a_visible_closed_tab_resolves_its_previous_face() {
        let now = Instant::now();
        let mut m = StripMotion::default();
        let mut before = tabs(&["a", "b", "c", "d"]);
        let b = std::sync::Arc::make_mut(
            std::sync::Arc::make_mut(&mut before)
                .get_mut(&TabId::new("b"))
                .unwrap(),
        );
        b.url = "https://bravo.example/".into();
        b.title = "Bravo".into();
        m.advance(
            shots(&["a", "b", "c", "d"]),
            &before,
            (0.0, 330.0),
            now,
            false,
            |_| panic!("no close"),
        );
        m.drawn_bounds = vec![(0., 173.), (177.5, 172.5), (354., 173.), (531., 173.)];
        m.advance(
            shots(&["a", "c"]),
            &tabs(&["a", "c"]),
            (0.0, 330.0),
            now,
            false,
            |tab| {
                assert_eq!(tab.id.as_str(), "b");
                crate::primitives::favicon::tab_favicon_of(tab)
            },
        );
        assert_eq!(m.ghosts.len(), 1);
        let ghost = &m.ghosts[0];
        assert_eq!(ghost.title, "Bravo");
        assert_eq!(ghost.favicon, Favicon::Letter('B'));
        assert_eq!((ghost.x, ghost.width), (177.5, 172.5));
        assert_eq!(m.offset("c", now + SLIDE / 2), 44.25);
        assert_eq!(m.offset("c", now + SLIDE), 0.);
    }

    #[test]
    fn a_group_fold_moves_the_strip_by_its_width_and_slides_nothing() {
        let now = Instant::now();
        let mut m = StripMotion::default();
        let all = tabs(&["a", "b", "c", "d"]);
        let open = group_shot("group:g", 0.0, 600.0, &["a", "b", "c"], &["a", "b", "c"]);
        m.advance(
            vec![open, shot("d", 607.0)],
            &all,
            (0.0, 900.0),
            now,
            false,
            crate::primitives::favicon::tab_favicon_of,
        );
        let folded = group_shot("group:g", 0.0, 80.0, &["a", "b", "c"], &[]);
        m.advance(
            vec![folded, shot("d", 87.0)],
            &all,
            (0.0, 900.0),
            now,
            false,
            crate::primitives::favicon::tab_favicon_of,
        );
        assert_eq!(
            m.offset("d", now),
            0.0,
            "the group's own width glide carries d"
        );
        assert!(m.slides.is_empty() && m.ghosts.is_empty() && m.appears.is_empty());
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
            crate::primitives::favicon::tab_favicon_of,
        );
        m.advance(
            vec![shot("b", 0.0), shot("a", 177.0), shot("c", 354.0)],
            &all,
            (0.0, 900.0),
            now,
            false,
            crate::primitives::favicon::tab_favicon_of,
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
            crate::primitives::favicon::tab_favicon_of,
        );
        m.advance(
            vec![shot("a", 0.0), shot("b", 233.0), shot("c", 410.0)],
            &all,
            (0.0, 900.0),
            now,
            false,
            crate::primitives::favicon::tab_favicon_of,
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
            crate::primitives::favicon::tab_favicon_of,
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
            crate::primitives::favicon::tab_favicon_of,
        );
        assert!(m.slides.is_empty() && m.appears.is_empty() && m.ghosts.is_empty());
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
            crate::primitives::favicon::tab_favicon_of,
        );
        m.advance(
            vec![g(230.0, &["a"]), shot("d", 237.0)],
            &tabs(&["a", "d"]),
            (0.0, 900.0),
            now,
            false,
            crate::primitives::favicon::tab_favicon_of,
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
        assert_eq!(edge_strength(0.0, 500.0, 500.0), (0.0, 0.0));
        let s = edge_strength(100.0, 500.0, 1000.0);
        assert_eq!(s, (1.0, 1.0));
    }

    fn shots(ids: &[&str]) -> Vec<Shot> {
        ids.iter()
            .enumerate()
            .map(|(i, k)| shot(k, i as f32 * 177.0))
            .collect()
    }

    #[test]
    fn interrupted_close_clips_the_fade_at_the_sliding_position() {
        let start = Instant::now();
        for (elapsed, left, expected) in [
            (SLIDE / 4, 0.0, None),
            (SLIDE / 4, 410.0, Some(276.5625)),
            (SLIDE / 2, 0.0, Some(221.25)),
            (SLIDE, 0.0, Some(177.0)),
        ] {
            let mut m = StripMotion::default();
            let viewport = (left, left + 220.0);
            let mut step = |ids: &[&str], at| {
                m.advance(
                    shots(ids),
                    &tabs(ids),
                    viewport,
                    at,
                    false,
                    crate::primitives::favicon::tab_favicon_of,
                );
            };
            step(&["a", "b", "c", "d", "e", "f"], start);
            step(&["a", "c", "d", "e", "f"], start);
            step(&["a", "d", "e", "f"], start + elapsed);
            let fade = m.ghosts.iter().find(|g| g.key == "c");
            assert_eq!(fade.map(|g| g.x), expected, "{elapsed:?} at {left}");
        }
    }

    #[test]
    fn a_close_landing_mid_slide_and_a_close_into_held_widths_are_counted() {
        let sharing = crate::tests::sharing::on("strip-motion-counts");
        let now = Instant::now();
        let mut m = StripMotion::default();
        let step = |m: &mut StripMotion, ids: &[&str], at: Instant| {
            m.advance(
                shots(ids),
                &tabs(ids),
                (0.0, 900.0),
                at,
                false,
                crate::primitives::favicon::tab_favicon_of,
            );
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
        assert_eq!(field("tab_strip_close_motions"), 3, "{counts:?}");
    }
}
