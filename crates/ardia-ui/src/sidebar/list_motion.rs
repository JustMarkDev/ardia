use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use ardia_state::TabId;
use ardia_theme::motion::{CubicBezier, duration};
use gpui::{
    AnyElement, App, Bounds, Element, GlobalElementId, InspectorElementId, IntoElement, LayoutId,
    Pixels, Point, Styled, Window, canvas, point,
};

use crate::sidebar::motion_clock;

mod close_gap;
#[cfg(test)]
mod flip_tests;
mod reveal;

pub use close_gap::{close_gap, closing_gap};
pub use reveal::{REVEAL_MASK_REACH, Revealing, emerging, revealing};

pub const SLIDE_MS: u64 = duration::BASE.as_millis() as u64;
pub const APPEAR_MS: u64 = duration::BASE.as_millis() as u64;
pub const MAX_APPEARING: usize = 4;

#[derive(Clone, Copy, Debug, Default)]
struct RowPlace {
    frame: u64,
    origin: u64,
    rel: Point<f32>,
    top: f32,
    left: f32,
    root: Point<f32>,
    width: f32,
    height: f32,
    slide_from: Point<f32>,
    since: Option<Instant>,
    pass: u64,
}

impl RowPlace {
    fn drawn_top(&self) -> f32 {
        self.top + offset_of(self).unwrap_or(0.0)
    }

    fn drawn_left(&self) -> f32 {
        self.left + shift_of(self).map_or(0.0, |shift| shift.x)
    }

    fn in_root(&self) -> Point<f32> {
        point(self.left - self.root.x, self.top - self.root.y)
    }
}

type OriginMark = (f32, f32, u64);

crate::window::forget::window_state! {
    static PLACES: HashMap<(String, TabId), RowPlace>;
    static ORIGINS: HashMap<(String, String), OriginMark>;
    static PASSES: HashMap<String, u64>;
    static SECTION_EDGES: HashMap<(String, String, SectionEdge), f32>;
    static APPEARS: HashMap<(String, TabId), Instant>;
    static LIST_CHANGES: HashMap<String, ListChange>;
    static OPENING: HashMap<(String, TabId), Instant>;
    static JUMPS: HashMap<(String, TabId), Instant>;
    static ROOTS: HashMap<String, Point<f32>>;
}

pub fn note_jumps(window: &str, jumped: &[TabId]) {
    let now = motion_clock::now();
    let reach = Duration::from_millis(SLIDE_MS + EMERGE_SLACK_GUARD_MS);
    JUMPS.with(|j| {
        let mut j = j.borrow_mut();
        j.retain(|(w, _), at| w != window && motion_clock::since(*at) < reach);
        for id in jumped {
            j.insert((window.to_owned(), id.clone()), now);
        }
    });
}

pub(super) fn jumping(key: &(String, TabId)) -> bool {
    let reach = Duration::from_millis(SLIDE_MS + EMERGE_SLACK_GUARD_MS);
    JUMPS.with(|j| {
        j.borrow()
            .get(key)
            .is_some_and(|at| motion_clock::since(*at) < reach)
    })
}

pub(super) fn opening(key: &(String, TabId)) -> bool {
    let reach = Duration::from_millis(SLIDE_MS + EMERGE_SLACK_GUARD_MS);
    OPENING.with(|o| {
        o.borrow()
            .get(key)
            .is_some_and(|at| motion_clock::since(*at) < reach)
    })
}

pub fn pass_probe(window: &str) -> AnyElement {
    let window = window.to_owned();
    canvas(
        move |_, _, _| {
            PASSES.with(|passes| *passes.borrow_mut().entry(window.clone()).or_insert(0) += 1);
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_0()
    .into_any_element()
}

pub fn pass(window: &str) -> u64 {
    PASSES.with(|passes| passes.borrow().get(window).copied().unwrap_or(0))
}

pub fn origin_probe(window: &str, profile: &str) -> AnyElement {
    origin_probe_marking(window, profile, false)
}

pub fn root_probe(window: &str, profile: &str) -> AnyElement {
    origin_probe_marking(window, profile, true)
}

fn origin_probe_marking(window: &str, profile: &str, root: bool) -> AnyElement {
    let key = (window.to_owned(), profile.to_owned());
    canvas(
        move |bounds, _, _| {
            let left = f32::from(bounds.origin.x);
            let top = f32::from(bounds.origin.y);
            ORIGINS.with(|o| {
                let mut o = o.borrow_mut();
                let entry = o.entry(key.clone()).or_insert((left, top, 0));
                *entry = (left, top, entry.2 + 1);
            });
            if root {
                ROOTS.with(|r| r.borrow_mut().insert(key.0.clone(), point(left, top)));
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_0()
    .into_any_element()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SectionEdge {
    PinnedTail,
    ListTop,
}

pub fn section_edge_probe(window: &str, profile: &str, edge: SectionEdge) -> AnyElement {
    let key = (window.to_owned(), profile.to_owned(), edge);
    canvas(
        move |bounds, _, _| {
            let top = f32::from(bounds.origin.y);
            SECTION_EDGES.with(|e| e.borrow_mut().insert(key.clone(), top));
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_0()
    .into_any_element()
}

pub fn section_edge(window: &str, profile: &str, edge: SectionEdge) -> Option<f32> {
    SECTION_EDGES.with(|e| {
        e.borrow()
            .get(&(window.to_owned(), profile.to_owned(), edge))
            .copied()
    })
}

fn origin(window: &str, profile: &str) -> Option<OriginMark> {
    ORIGINS.with(|o| {
        o.borrow()
            .get(&(window.to_owned(), profile.to_owned()))
            .copied()
    })
}

fn root(window: &str) -> Point<f32> {
    ROOTS.with(|r| r.borrow().get(window).copied().unwrap_or_default())
}

fn origin_id(origin: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    origin.hash(&mut hasher);
    hasher.finish()
}

pub fn origin_point(window: &str, profile: &str) -> Option<(f32, f32)> {
    ORIGINS.with(|o| {
        o.borrow()
            .get(&(window.to_owned(), profile.to_owned()))
            .map(|&(left, top, _)| (left, top))
    })
}

pub fn origin_key(profile: &str, group: Option<&str>) -> String {
    match group {
        Some(group) => format!("group:{group}"),
        None => profile.to_owned(),
    }
}

pub fn painted_last_frame(place_frame: u64, frame: u64) -> bool {
    place_frame != 0 && place_frame + 1 == frame
}

pub fn jumped_rows(before: &[TabId], after: &[TabId]) -> Vec<TabId> {
    let at: HashMap<&TabId, usize> = before.iter().enumerate().map(|(i, id)| (id, i)).collect();
    let kept: Vec<(&TabId, usize)> = after
        .iter()
        .filter_map(|id| at.get(id).map(|i| (id, *i)))
        .collect();
    let mut tails: Vec<usize> = Vec::new();
    let mut back: Vec<Option<usize>> = vec![None; kept.len()];
    for (k, (_, i)) in kept.iter().enumerate() {
        let slot = tails.partition_point(|t| kept[*t].1 < *i);
        back[k] = slot.checked_sub(1).map(|s| tails[s]);
        if slot == tails.len() {
            tails.push(k);
        } else {
            tails[slot] = k;
        }
    }
    let mut stays = vec![false; kept.len()];
    let mut walk = tails.last().copied();
    while let Some(k) = walk {
        stays[k] = true;
        walk = back[k];
    }
    let mut was: Vec<usize> = kept.iter().map(|(_, i)| *i).collect();
    was.sort_unstable();
    let jumped: Vec<TabId> = kept
        .iter()
        .enumerate()
        .zip(stays)
        .filter(|((now, (_, i)), stay)| {
            let then = was.partition_point(|w| w < i);
            !stay && now.abs_diff(then) > 1
        })
        .map(|((_, (id, _)), _)| (*id).clone())
        .collect();
    if jumped.len() > MAX_APPEARING {
        return Vec::new();
    }
    jumped
}

pub fn opened_rows(before: &[TabId], after: &[TabId]) -> Vec<TabId> {
    if before.is_empty() {
        return Vec::new();
    }
    let had: std::collections::HashSet<&TabId> = before.iter().collect();
    let opened: Vec<TabId> = after
        .iter()
        .filter(|id| !had.contains(id))
        .cloned()
        .collect();
    let kept = after.iter().any(|id| had.contains(id));
    if !kept {
        return Vec::new();
    }
    opened
}

pub const LIST_CHANGE_REACH_WINDOW_MS: u64 = 150;

pub const LIST_CHANGE_REACH_PASSES: u64 = 2;

#[derive(Clone, Copy, Debug)]
struct ListChange {
    at: Instant,
    pass: u64,
}

pub fn note_list_change(window: &str) {
    if in_slide(window) {
        ardia_telemetry::counts::count("sidebar_tab_motion_interrupts");
    }
    let noted_in = pass(window);
    LIST_CHANGES.with(|c| {
        c.borrow_mut().insert(
            window.to_owned(),
            ListChange {
                at: motion_clock::now(),
                pass: noted_in,
            },
        )
    });
}

pub fn list_changed(window: &str) -> bool {
    let now_in = pass(window);
    LIST_CHANGES.with(|c| {
        c.borrow().get(window).is_some_and(|change| {
            motion_clock::since(change.at) < Duration::from_millis(LIST_CHANGE_REACH_WINDOW_MS)
                && now_in <= change.pass + LIST_CHANGE_REACH_PASSES
        })
    })
}

pub fn order_changed<T: PartialEq>(before: (&[TabId], &T), after: (&[TabId], &T)) -> bool {
    before.0 != after.0 || before.1 != after.1
}

pub fn note_opens(window: &str, opened: &[TabId]) {
    if opened.is_empty() {
        return;
    }
    ardia_telemetry::counts::add("sidebar_tab_open_motions", opened.len() as u64);
    let now = motion_clock::now();
    let fades = opened.len() <= MAX_APPEARING;
    APPEARS.with(|a| {
        let mut a = a.borrow_mut();
        a.retain(|_, at| motion_clock::since(*at) < Duration::from_millis(APPEAR_MS));
        for id in opened.iter().filter(|_| fades) {
            a.insert((window.to_owned(), id.clone()), now);
        }
    });
    let reach = Duration::from_millis(SLIDE_MS + EMERGE_SLACK_GUARD_MS);
    OPENING.with(|o| {
        let mut o = o.borrow_mut();
        o.retain(|_, at| motion_clock::since(*at) < reach);
        for id in opened {
            o.insert((window.to_owned(), id.clone()), now);
        }
    });
}

pub const EMERGE_SLACK_GUARD_MS: u64 = 50;

pub fn appear_progress(elapsed: Duration) -> f32 {
    let t = elapsed.as_secs_f64() / Duration::from_millis(APPEAR_MS).as_secs_f64();
    CubicBezier::EASE_OUT.ease(t.clamp(0.0, 1.0)) as f32
}

pub fn appearing(window: &str, tab: &TabId) -> Option<f32> {
    APPEARS.with(|a| {
        let at = *a.borrow().get(&(window.to_owned(), tab.clone()))?;
        let elapsed = motion_clock::since(at);
        (elapsed < Duration::from_millis(APPEAR_MS)).then(|| appear_progress(elapsed))
    })
}

pub fn slide_from(current: f32, delta: f32) -> f32 {
    current + delta
}

pub fn slide_progress(elapsed: Duration) -> f32 {
    let t = elapsed.as_secs_f64() / Duration::from_millis(SLIDE_MS).as_secs_f64();
    CubicBezier::CORE_ANIMATION_DEFAULT.ease(t.clamp(0.0, 1.0)) as f32
}

fn fresh(window: &str, place: &RowPlace) -> bool {
    place.pass != 0 && place.pass == pass(window)
}

pub fn row_top(window: &str, tab: &TabId) -> Option<f32> {
    PLACES.with(|places| {
        let places = places.borrow();
        let place = places.get(&(window.to_owned(), tab.clone()))?;
        if !fresh(window, place) {
            return None;
        }
        Some(place.top)
    })
}

pub fn row_rect(window: &str, tab: &TabId) -> Option<(f32, f32, f32)> {
    let now_pass = pass(window);
    PLACES.with(|places| {
        let places = places.borrow();
        let place = places.get(&(window.to_owned(), tab.clone()))?;
        if place.pass == 0 || place.pass + 1 < now_pass {
            return None;
        }
        Some((place.drawn_top(), place.drawn_left(), place.width))
    })
}

pub fn row_rest(window: &str, tab: &TabId) -> Option<(f32, f32, f32)> {
    let now_pass = pass(window);
    PLACES.with(|places| {
        let places = places.borrow();
        let place = places.get(&(window.to_owned(), tab.clone()))?;
        if place.pass == 0 || place.pass + 1 < now_pass {
            return None;
        }
        Some((place.top, place.left, place.width))
    })
}

pub fn row_origin_since(window: &str, tab: &TabId, pass: u64) -> Option<Point<f32>> {
    PLACES.with(|places| {
        let places = places.borrow();
        let place = places.get(&(window.to_owned(), tab.clone()))?;
        (fresh(window, place) && place.pass > pass).then(|| point(place.left, place.top))
    })
}

pub fn row_frames(window: &str) -> Vec<(TabId, f32, f32, f32)> {
    PLACES.with(|places| {
        places
            .borrow()
            .iter()
            .filter(|((w, _), p)| w == window && fresh(window, p))
            .map(|((_, id), p)| (id.clone(), p.top, p.left, p.width))
            .collect()
    })
}

fn rows_below(window: &str, left: f32, right: f32, bottom: f32) -> Option<(f32, f32)> {
    PLACES.with(|places| {
        let places = places.borrow();
        let below = places
            .iter()
            .filter(|((w, _), p)| {
                w == window
                    && fresh(window, p)
                    && p.left >= left - 0.5
                    && p.left < right
                    && p.top >= bottom - 0.5
            })
            .map(|(_, p)| (p.top, p.top + offset_of(p).unwrap_or(0.0).min(0.0)));
        let (nearest, highest) = below.fold(
            (f32::INFINITY, f32::INFINITY),
            |(nearest, highest), (top, drawn)| (nearest.min(top), highest.min(drawn)),
        );
        nearest.is_finite().then_some((nearest, highest))
    })
}

pub fn push_above(window: &str, left: f32, right: f32, bottom: f32) -> f32 {
    rows_below(window, left, right, bottom)
        .map_or(0.0, |(nearest, highest)| (highest - nearest).min(0.0))
}

pub fn drawn_over(window: &str, left: f32, right: f32, bottom: f32) -> f32 {
    rows_below(window, left, right, bottom).map_or(0.0, |(_, highest)| (highest - bottom).min(0.0))
}

fn shift_of(place: &RowPlace) -> Option<Point<f32>> {
    let since = place.since?;
    let elapsed = motion_clock::since(since);
    if elapsed >= Duration::from_millis(SLIDE_MS) {
        return None;
    }
    let left = 1.0 - slide_progress(elapsed);
    Some(point(place.slide_from.x * left, place.slide_from.y * left))
}

fn offset_of(place: &RowPlace) -> Option<f32> {
    shift_of(place).map(|shift| shift.y)
}

fn in_slide(window: &str) -> bool {
    PLACES.with(|places| {
        places.borrow().iter().any(|((w, _), p)| {
            w == window
                && p.since
                    .is_some_and(|at| motion_clock::since(at) < Duration::from_millis(SLIDE_MS))
        })
    })
}

pub fn in_motion(window: &str) -> bool {
    let within = |since: Instant, ms: u64| motion_clock::since(since) < Duration::from_millis(ms);
    let sliding = PLACES.with(|places| {
        places
            .borrow()
            .iter()
            .any(|((w, _), p)| w == window && p.since.is_some_and(|at| within(at, SLIDE_MS)))
    });
    let appearing = APPEARS.with(|appears| {
        appears
            .borrow()
            .iter()
            .any(|((w, _), at)| w == window && within(*at, APPEAR_MS))
    });
    sliding || appearing
}

pub fn offset(window: &str, tab: &TabId) -> Option<f32> {
    PLACES.with(|places| {
        let places = places.borrow();
        offset_of(places.get(&(window.to_owned(), tab.clone()))?)
    })
}

pub fn shift(window: &str, tab: &TabId) -> Option<Point<f32>> {
    PLACES.with(|places| {
        let places = places.borrow();
        shift_of(places.get(&(window.to_owned(), tab.clone()))?)
    })
}

fn observe(
    key: &(String, TabId),
    profile: &str,
    bounds: Bounds<Pixels>,
    animate: bool,
    still: bool,
) -> Option<Point<f32>> {
    let top = f32::from(bounds.origin.y);
    let left = f32::from(bounds.origin.x);
    let (base_left, base_top, frame) = origin(&key.0, profile).unwrap_or((0.0, 0.0, 0));
    let rel = point(left - base_left, top - base_top);
    let origin = origin_id(profile);
    let root = root(&key.0);
    let now_pass = pass(&key.0);
    let busy = crate::sidebar::drag_motion::busy(&key.0);
    PLACES.with(|places| {
        let mut places = places.borrow_mut();
        let fresh_place = places.get(key).is_some_and(|p| {
            if p.origin == origin {
                painted_last_frame(p.frame, frame)
            } else {
                p.pass != 0 && p.pass + 1 == now_pass
            }
        });
        let place = places.entry(key.clone()).or_insert(RowPlace {
            origin,
            rel,
            top,
            left,
            root,
            ..RowPlace::default()
        });
        let delta = if place.origin == origin {
            point(place.rel.x - rel.x, place.rel.y - rel.y)
        } else {
            let was = place.in_root();
            point(was.x - (left - root.x), was.y - (top - root.y))
        };
        let moved = (delta.x.abs() > 0.5 || delta.y.abs() > 0.5) && fresh_place;
        let current = shift_of(place).unwrap_or_default();
        place.origin = origin;
        place.rel = rel;
        place.top = top;
        place.left = left;
        place.root = root;
        place.width = f32::from(bounds.size.width);
        place.height = f32::from(bounds.size.height);
        place.pass = now_pass;
        place.frame = frame;
        PLACE_LOG.with_borrow_mut(|log| {
            if let Some(log) = log {
                log.push(PlaceShot {
                    key: key.clone(),
                    top,
                    left,
                    width: place.width,
                });
            }
        });
        if busy || still {
            place.since = None;
        }
        if !busy && animate && moved && list_changed(&key.0) && !jumping(key) {
            if still {
                ardia_telemetry::counts::count("reduced_motion_still_rows");
            } else {
                place.slide_from = point(
                    slide_from(current.x, delta.x),
                    slide_from(current.y, delta.y),
                );
                place.since = Some(motion_clock::now());
            }
        }
        shift_of(place)
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlaceShot {
    key: (String, TabId),
    top: f32,
    left: f32,
    width: f32,
}

thread_local! {
    static PLACE_LOG: RefCell<Option<Vec<PlaceShot>>> = const { RefCell::new(None) };
}

pub fn capture_places<R>(run: impl FnOnce() -> R) -> (R, Vec<PlaceShot>) {
    let outer = PLACE_LOG.with(|log| log.replace(Some(Vec::new())));
    let result = run();
    let shots = PLACE_LOG.with(|log| log.replace(outer)).unwrap_or_default();
    (result, shots)
}

pub fn replay_places(window: &str, shots: &[PlaceShot], moved: Point<f32>) {
    let now_pass = pass(window);
    PLACES.with(|places| {
        let mut places = places.borrow_mut();
        for shot in shots {
            if shot.key.0 == window
                && let Some(place) = places.get_mut(&shot.key)
            {
                place.top = shot.top + moved.y;
                place.left = shot.left + moved.x;
                place.width = shot.width;
                place.pass = now_pass;
            }
        }
    });
}

fn touch(key: &(String, TabId), profile: &str) {
    let frame = origin(&key.0, profile).map_or(0, |(_, _, frame)| frame);
    PLACES.with(|places| {
        if let Some(place) = places.borrow_mut().get_mut(key) {
            place.pass = pass(&key.0);
            place.frame = frame;
        }
    });
}

pub struct Sliding {
    key: (String, TabId),
    profile: String,
    animate: bool,
    child: AnyElement,
}

pub fn sliding(
    window: &str,
    tab: &TabId,
    profile: &str,
    animate: bool,
    child: AnyElement,
) -> Sliding {
    Sliding {
        key: (window.to_owned(), tab.clone()),
        profile: profile.to_owned(),
        animate,
        child,
    }
}

impl Element for Sliding {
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
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let still = cx.reduce_motion();
        let shift = observe(&self.key, &self.profile, bounds, self.animate, still);
        crate::window::parts::on_reuse(|| {
            let key = self.key.clone();
            let profile = self.profile.clone();
            std::rc::Rc::new(move |_, _| touch(&key, &profile))
        });
        match shift {
            Some(shift) => {
                window.request_animation_frame();
                window.with_element_offset(
                    point(Pixels::from(shift.x), Pixels::from(shift.y)),
                    |window| self.child.prepaint(window, cx),
                );
            }
            None => {
                self.child.prepaint(window, cx);
            }
        }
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

pub fn closed_rows(
    before: &[TabId],
    after: &[TabId],
    still_open: impl Fn(&TabId) -> bool,
) -> Vec<TabId> {
    let kept: std::collections::HashSet<&TabId> = after.iter().collect();
    before
        .iter()
        .filter(|id| !kept.contains(id) && !still_open(id))
        .cloned()
        .collect()
}

pub fn note_closes(window: &str, closed: &[TabId]) {
    if closed.is_empty() {
        return;
    }
    crate::sidebar::tab_badge_motion::forget_tabs(window, closed);
    let gap = ardia_theme::layout::sidebar::row_gap();
    let removed: f32 = PLACES.with(|places| {
        let mut places = places.borrow_mut();
        closed
            .iter()
            .filter_map(|tab| places.remove(&(window.to_owned(), tab.clone())))
            .filter(|place| fresh(window, place))
            .map(|place| place.height + gap)
            .sum()
    });
    close_gap::hold(window, removed);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scale::px;

    #[test]
    fn only_the_row_that_jumps_past_the_others_counts_as_jumped() {
        let ids = |v: &[&str]| v.iter().map(|s| TabId::from(*s)).collect::<Vec<_>>();
        assert_eq!(
            jumped_rows(
                &ids(&["a", "b", "c", "d", "e"]),
                &ids(&["d", "a", "b", "c", "e"])
            ),
            ids(&["d"])
        );
        assert!(jumped_rows(&ids(&["a", "b", "c"]), &ids(&["a", "b", "c"])).is_empty());
        assert!(jumped_rows(&ids(&["a", "b", "c"]), &ids(&["b", "a", "c"])).is_empty());
        assert!(jumped_rows(&ids(&["a", "b", "c"]), &ids(&["a", "c", "b"])).is_empty());
        assert_eq!(
            jumped_rows(&ids(&["a", "b", "c"]), &ids(&["a", "c"])),
            Vec::<TabId>::new()
        );
    }

    #[test]
    fn only_rows_painted_in_the_frame_before_slide() {
        assert!(painted_last_frame(4, 5));
        assert!(!painted_last_frame(3, 5));
        assert!(!painted_last_frame(0, 1));
    }

    #[test]
    fn only_a_reorder_or_regroup_counts_as_a_list_change() {
        let id = |s: &str| TabId::from(s);
        let a = vec![id("a"), id("b")];
        let b = vec![id("b"), id("a")];
        assert!(!order_changed((&a, &1), (&a, &1)));
        assert!(order_changed((&a, &1), (&b, &1)));
        assert!(order_changed((&a, &1), (&a, &2)));
        assert!(!list_changed("nobody"));
        note_list_change("w");
        assert!(list_changed("w"));
    }

    #[test]
    fn a_slide_restarts_from_where_the_row_is_drawn() {
        assert_eq!(slide_from(0.0, 74.0), 74.0);
        assert_eq!(slide_from(-12.0, 37.0), 25.0);
    }

    #[gpui::test]
    fn interrupted_close_drops_the_sliding_sidebar_row_at_once(cx: &mut gpui::TestAppContext) {
        use crate::tests::support::{Browser, SteppedClock, row_selector};

        let _clock = SteppedClock::start();
        let browser = Browser::open(cx);
        let b = browser.new_tab(cx, "https://b.test/");
        let c = browser.new_tab(cx, "https://c.test/");
        browser.settle_rows(cx);
        browser.act(
            cx,
            ardia_state::Action::CloseTabs {
                tabs: vec![b],
                last_closes_window: false,
            },
        );
        browser.redraw(cx);
        motion_clock::advance(Duration::from_millis(SLIDE_MS / 2));
        browser.redraw(cx);
        let window = browser.window.as_str();
        assert!(browser.bounds(cx, row_selector(&c)).is_some());
        assert!(offset(window, &c).is_some_and(|dy| dy > 1.0));
        browser.keys(cx, "cmd-w");
        browser.redraw(cx);
        assert!(browser.bounds(cx, row_selector(&c)).is_none());
        assert!(row_frames(window).iter().all(|(id, ..)| id != &c));
    }

    #[test]
    fn new_rows_fade_in_only_for_a_few_fresh_tabs() {
        let id = |s: &str| TabId::from(s);
        assert!(opened_rows(&[], &[id("a")]).is_empty());
        assert_eq!(opened_rows(&[id("a")], &[id("a"), id("b")]), vec![id("b")]);
        assert!(opened_rows(&[id("a")], &[id("x"), id("y")]).is_empty());
        let many: Vec<TabId> = (0..6)
            .map(|i| id(&format!("n{i}")))
            .chain([id("a")])
            .collect();
        let opened = opened_rows(&[id("a")], &many);
        assert_eq!(opened.len(), 6, "every opened row is revealed");
        note_opens("many-opened", &opened);
        assert!(opened.iter().all(|tab| {
            appearing("many-opened", tab).is_none()
                && opening(&("many-opened".to_owned(), tab.clone()))
        }));
        assert_eq!(appear_progress(Duration::ZERO), 0.0);
        assert!((appear_progress(Duration::from_millis(APPEAR_MS)) - 1.0).abs() < 1e-4);
    }

    #[test]
    fn rows_placed_in_one_slow_paint_pass_all_stay_in_the_snapshot() {
        let window = "slow-pass";
        let bounds = |y: f32| Bounds::new(point(px(0.), px(y)), gpui::size(px(200.), px(30.)));
        PASSES.with(|passes| passes.borrow_mut().insert(window.to_owned(), 7));
        observe(
            &(window.to_owned(), TabId::from("first")),
            "p",
            bounds(0.),
            false,
            false,
        );
        std::thread::sleep(Duration::from_millis(80));
        observe(
            &(window.to_owned(), TabId::from("last")),
            "p",
            bounds(30.),
            false,
            false,
        );
        let mut rows: Vec<TabId> = row_frames(window).into_iter().map(|r| r.0).collect();
        rows.sort();
        assert_eq!(rows, vec![TabId::from("first"), TabId::from("last")]);
        PASSES.with(|passes| passes.borrow_mut().insert(window.to_owned(), 8));
        observe(
            &(window.to_owned(), TabId::from("last")),
            "p",
            bounds(30.),
            false,
            false,
        );
        let rows: Vec<TabId> = row_frames(window).into_iter().map(|r| r.0).collect();
        assert_eq!(
            rows,
            vec![TabId::from("last")],
            "a row left unpainted drops out"
        );
        assert_eq!(row_top(window, &TabId::from("first")), None);
    }

    #[test]
    fn opened_rows_and_a_list_change_landing_mid_slide_are_counted() {
        let sharing = crate::tests::sharing::on("list-motion-counts");
        let window = "list-motion-counts";
        let id = |s: &str| TabId::from(s);
        note_opens(window, &[id("a"), id("b")]);
        note_opens(window, &[]);
        note_list_change(window);
        PLACES.with(|places| {
            places.borrow_mut().insert(
                (window.to_owned(), id("c")),
                RowPlace {
                    since: Some(motion_clock::now()),
                    ..RowPlace::default()
                },
            )
        });
        note_list_change(window);
        PLACES.with(|places| places.borrow_mut().retain(|(w, _), _| w != window));
        note_list_change(window);
        let counts = ardia_telemetry::counts::take(sharing.on.as_ref());
        let field = |name: &str| {
            counts
                .get(name)
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0)
        };
        assert_eq!(field("sidebar_tab_open_motions"), 2, "{counts:?}");
        assert_eq!(field("sidebar_tab_motion_interrupts"), 1, "{counts:?}");
    }

    struct FrozenRows(&'static str);

    impl FrozenRows {
        fn at_pass(window: &'static str, pass: u64) -> Self {
            motion_clock::step_by_hand();
            PASSES.with(|passes| passes.borrow_mut().insert(window.to_owned(), pass));
            Self(window)
        }
    }

    impl Drop for FrozenRows {
        fn drop(&mut self) {
            motion_clock::run_freely();
            PLACES.with(|places| places.borrow_mut().retain(|(w, _), _| w != self.0));
            PASSES.with(|passes| passes.borrow_mut().remove(self.0));
        }
    }

    #[test]
    fn a_replayed_page_puts_its_recorded_rows_into_this_pass_where_it_is_drawn() {
        let window = "replayed-rows";
        let _frozen = FrozenRows::at_pass(window, 5);
        let row = TabId::from("row");
        PLACES.with(|places| {
            places.borrow_mut().insert(
                (window.to_owned(), row.clone()),
                RowPlace {
                    pass: 2,
                    top: 10.0,
                    ..RowPlace::default()
                },
            )
        });
        assert_eq!(row_top(window, &row), None);
        let ((), empty) = capture_places(|| ());
        assert!(empty.is_empty());
        let shot = |tab: &str| PlaceShot {
            key: (window.to_owned(), TabId::from(tab)),
            top: 40.0,
            left: 8.0,
            width: 200.0,
        };
        replay_places(window, &[shot("row"), shot("closed")], point(-50.0, 2.0));
        assert_eq!(row_top(window, &row), Some(42.0));
        assert_eq!(row_rect(window, &row), Some((42.0, -42.0, 200.0)));
        assert_eq!(row_top(window, &TabId::from("closed")), None);
    }

    #[test]
    fn rows_opened_together_are_revealed_above_the_highest_row_sliding_under_them() {
        let window = "reveal-under";
        let _frozen = FrozenRows::at_pass(window, 3);
        let place = |top: f32, left: f32, slide_from: f32| RowPlace {
            pass: 3,
            top,
            left,
            width: 200.0,
            slide_from: point(0.0, slide_from),
            since: (slide_from != 0.0).then(motion_clock::now),
            ..RowPlace::default()
        };
        PLACES.with(|places| {
            let mut places = places.borrow_mut();
            places.insert(
                (window.to_owned(), TabId::from("second")),
                place(34.0, 0.0, 0.0),
            );
            places.insert((window.to_owned(), tail()), place(68.0, 0.0, -68.0));
            places.insert(
                (window.to_owned(), TabId::from("aside")),
                place(34.0, 300.0, -200.0),
            );
        });
        assert_eq!(push_above(window, 0.0, 200.0, 30.0), -34.0);
        assert_eq!(push_above(window, 0.0, 200.0, 64.0), -68.0);
        assert_eq!(push_above(window, 0.0, 200.0, 98.0), 0.0);
        assert_eq!(drawn_over(window, 0.0, 200.0, 30.0), -30.0);
        assert_eq!(drawn_over(window, 0.0, 200.0, 64.0), -64.0);
        assert_eq!(drawn_over(window, 0.0, 200.0, 98.0), 0.0);
        motion_clock::advance(Duration::from_millis(SLIDE_MS));
        assert_eq!(push_above(window, 0.0, 200.0, 30.0), 0.0);
    }

    fn tail() -> TabId {
        TabId::from(crate::sidebar::tab_row::NEW_TAB_ROW_KEY)
    }

    #[test]
    fn the_slide_eases_to_rest_in_150_ms() {
        assert_eq!(slide_progress(Duration::ZERO), 0.0);
        assert!((slide_progress(Duration::from_millis(150)) - 1.0).abs() < 1e-4);
        assert!(slide_progress(Duration::from_millis(75)) > 0.5);
    }
}
