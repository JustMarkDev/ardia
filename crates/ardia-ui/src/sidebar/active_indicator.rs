use std::collections::HashMap;
use std::time::{Duration, Instant};

use ardia_state::{GroupId, TabId};
use ardia_theme::motion::CubicBezier;

use crate::sidebar::motion_clock;

pub const GLIDE_MS: u64 = ardia_theme::motion::duration::BASE.as_millis() as u64;
pub const GLIDE_CURVE: CubicBezier = CubicBezier::EMIL_EASE_OUT;

#[derive(Clone, Debug)]
struct VerticalState {
    active: TabId,
    group: Option<GroupId>,
    same_group: bool,
    from_top: f32,
    from_left: f32,
    from_width: f32,
    to_top: f32,
    to_left: f32,
    to_width: f32,
    started: Option<Instant>,
    owned: bool,
    settled_tab: Option<TabId>,
    last_frame: Option<VerticalGlide>,
}

impl VerticalState {
    fn resting(active: &TabId, group: Option<GroupId>, top: f32, left: f32, width: f32) -> Self {
        Self {
            active: active.clone(),
            group,
            same_group: false,
            from_top: top,
            from_left: left,
            from_width: width,
            to_top: top,
            to_left: left,
            to_width: width,
            started: None,
            owned: false,
            settled_tab: None,
            last_frame: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VerticalGlide {
    pub top: f32,
    pub left: f32,
    pub width: f32,
    pub moving: bool,
    pub in_group: bool,
}

#[derive(Clone, Debug)]
struct StripState {
    active: TabId,
    group: Option<GroupId>,
    same_group: bool,
    from_x: f32,
    from_w: f32,
    to_x: f32,
    to_w: f32,
    started: Option<Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StripGlide {
    pub x: f32,
    pub width: f32,
    pub in_group: bool,
}

crate::window::forget::window_state! {
    static VERTICAL: HashMap<String, HashMap<String, VerticalState>>;
    static STRIP: HashMap<String, StripState>;
}

fn progress(started: Instant, now: Instant) -> Option<f32> {
    let dur = Duration::from_millis(GLIDE_MS);
    let elapsed = now.saturating_duration_since(started);
    if elapsed >= dur {
        None
    } else {
        let t = elapsed.as_secs_f64() / dur.as_secs_f64();
        Some(GLIDE_CURVE.ease(t.clamp(0.0, 1.0)) as f32)
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[derive(Clone, Copy, Debug, Default)]
pub struct VerticalTarget {
    pub drawn: Option<(f32, f32, f32)>,
    pub rest: Option<(f32, f32, f32)>,
    pub row_moving: bool,
    pub list_changing: bool,
}

impl VerticalTarget {
    pub fn of_row(window: &str, row: &TabId) -> Self {
        use crate::sidebar::list_motion;
        Self {
            drawn: list_motion::row_rect(window, row),
            rest: list_motion::row_rest(window, row),
            row_moving: list_motion::shift(window, row).is_some()
                || list_motion::appearing(window, row).is_some()
                || crate::sidebar::group_list::motion::fold_in_motion(),
            list_changing: list_motion::list_changed(window),
        }
    }

    pub fn resting(rect: Option<(f32, f32, f32)>) -> Self {
        Self {
            drawn: rect,
            rest: rect,
            ..Self::default()
        }
    }
}

pub fn update_vertical(
    window: &str,
    profile: &str,
    active: &TabId,
    group: Option<GroupId>,
    rect: Option<(f32, f32, f32)>,
    allow_start: bool,
    allow_paint: bool,
) -> Option<VerticalGlide> {
    update_vertical_to(
        window,
        profile,
        active,
        group,
        VerticalTarget::resting(rect),
        allow_start,
        allow_paint,
    )
}

fn glide_state(window: &str, profile: &str, active: &TabId, now: Instant) -> (bool, bool) {
    VERTICAL.with(|cell| {
        cell.borrow()
            .get(window)
            .and_then(|profiles| profiles.get(profile))
            .map_or((false, false), |state| {
                (
                    &state.active != active,
                    state.started.and_then(|at| progress(at, now)).is_some(),
                )
            })
    })
}

fn glide_at(state: &VerticalState, t: f32) -> (f32, f32, f32) {
    (
        lerp(state.from_top, state.to_top, t),
        lerp(state.from_left, state.to_left, t),
        lerp(state.from_width, state.to_width, t),
    )
}

pub fn update_vertical_to(
    window: &str,
    profile: &str,
    active: &TabId,
    group: Option<GroupId>,
    target: VerticalTarget,
    allow_start: bool,
    allow_paint: bool,
) -> Option<VerticalGlide> {
    let now = motion_clock::now();
    let rect = target.drawn;
    let (changing, gliding) = glide_state(window, profile, active, now);
    let rides_with_row = target.row_moving && !changing && !gliding;
    let cant_paint = motion_clock::still() || !allow_paint || rides_with_row;
    let cant_start = cant_paint || !allow_start;
    VERTICAL.with(|cell| {
        let mut windows = cell.borrow_mut();
        if cant_paint {
            if let Some((top, left, width)) = rect {
                let profiles = windows.entry(window.to_owned()).or_default();
                let resting = VerticalState::resting(active, group, top, left, width);
                match profiles.get_mut(profile) {
                    Some(state) => {
                        let settled_tab = if state.owned && &state.active == active {
                            Some(active.clone())
                        } else if &state.active != active {
                            None
                        } else {
                            state.settled_tab.take()
                        };
                        *state = VerticalState {
                            settled_tab,
                            ..resting
                        };
                    }
                    None => {
                        profiles.insert(profile.to_owned(), resting);
                    }
                }
            } else if let Some(profiles) = windows.get_mut(window) {
                profiles.remove(profile);
            }
            return None;
        }
        if windows.get(window).is_none_or(|p| !p.contains_key(profile)) {
            let (top, left, width) = rect?;
            windows.entry(window.to_owned()).or_default().insert(
                profile.to_owned(),
                VerticalState::resting(active, group, top, left, width),
            );
            return None;
        }
        let profiles = windows.get_mut(window)?;
        let state = profiles.get_mut(profile)?;
        if &state.active != active {
            let Some((top, left, width)) = target.rest.or(rect) else {
                profiles.remove(profile);
                return None;
            };
            let was_moving = state.started.and_then(|at| progress(at, now));
            let (cur_top, cur_left, cur_width) = was_moving
                .map_or((state.to_top, state.to_left, state.to_width), |t| {
                    glide_at(state, t)
                });
            let was_cross = was_moving.is_some() && !state.same_group;
            let same_group = !was_cross && group.is_some() && state.group == group;
            *state = VerticalState::resting(active, group, top, left, width);
            let moved = (cur_top - top).abs() > 1.0 || (cur_left - left).abs() > 1.0;
            if cant_start || !moved {
                return None;
            }
            state.same_group = same_group;
            state.from_top = cur_top;
            state.from_left = cur_left;
            state.from_width = cur_width;
            state.started = Some(now);
            state.owned = true;
        } else if let Some((top, left, width)) = if gliding { target.rest.or(rect) } else { rect } {
            if state.group != group {
                state.group = group;
                state.same_group = false;
                if state.owned {
                    state.started = None;
                    state.owned = false;
                    state.settled_tab = Some(active.clone());
                }
            }
            let scroll_shift = top - state.to_top;
            let retarget = gliding
                && target.list_changing
                && (scroll_shift.abs() > 0.1 || (left - state.to_left).abs() > 0.1);
            if let Some(t) = state
                .started
                .and_then(|at| progress(at, now))
                .filter(|_| retarget)
            {
                let (cur_top, cur_left, cur_width) = glide_at(state, t);
                state.from_top = cur_top;
                state.from_left = cur_left;
                state.from_width = cur_width;
                state.to_top = top;
                state.to_left = left;
                state.started = Some(now);
            } else if scroll_shift.abs() > 0.1 {
                state.from_top += scroll_shift;
                state.to_top = top;
            }
            let x_shift = left - state.to_left;
            if x_shift.abs() > 0.1 {
                state.from_left += x_shift;
                state.to_left = left;
            }
            state.to_width = width;
        } else {
            let was_owned = state.owned;
            state.started = None;
            state.owned = false;
            state.same_group = false;
            state.last_frame = None;
            if was_owned {
                state.settled_tab = Some(state.active.clone());
            }
            return None;
        }
        if !state.owned {
            state.last_frame = None;
            return None;
        }
        let frame = if let Some(t) = state.started.and_then(|at| progress(at, now)) {
            VerticalGlide {
                top: lerp(state.from_top, state.to_top, t),
                left: lerp(state.from_left, state.to_left, t),
                width: lerp(state.from_width, state.to_width, t),
                moving: true,
                in_group: state.same_group,
            }
        } else {
            state.started = None;
            state.same_group = state.group.is_some();
            VerticalGlide {
                top: state.to_top,
                left: state.to_left,
                width: state.to_width,
                moving: false,
                in_group: state.group.is_some(),
            }
        };
        state.last_frame = Some(frame);
        Some(frame)
    })
}

pub fn current_vertical_glide(window: &str, profile: &str) -> Option<VerticalGlide> {
    if motion_clock::still() {
        return None;
    }
    VERTICAL.with(|cell| cell.borrow().get(window)?.get(profile)?.last_frame)
}

pub(crate) fn glide_deadline(window: &str) -> Option<Instant> {
    let vertical = VERTICAL.with_borrow(|windows| {
        windows
            .get(window)?
            .values()
            .filter_map(|state| state.started)
            .max()
    });
    let strip = STRIP.with_borrow(|windows| windows.get(window)?.started);
    vertical
        .max(strip)
        .map(|start| start + Duration::from_millis(GLIDE_MS))
}

pub fn take_vertical_settled(window: &str, profile: &str, tab: &TabId) -> bool {
    VERTICAL.with(|cell| {
        let mut windows = cell.borrow_mut();
        let Some(state) = windows.get_mut(window).and_then(|p| p.get_mut(profile)) else {
            return false;
        };
        if state.settled_tab.as_ref() == Some(tab) {
            state.settled_tab = None;
            true
        } else {
            false
        }
    })
}

pub fn vertical_in_motion(window: &str) -> bool {
    if motion_clock::still() {
        return false;
    }
    let now = motion_clock::now();
    VERTICAL.with(|cell| {
        cell.borrow().get(window).is_some_and(|profiles| {
            profiles
                .values()
                .any(|state| state.started.and_then(|at| progress(at, now)).is_some())
        })
    })
}

pub fn vertical_gliding_to(window: &str, profile: &str, tab: &TabId) -> bool {
    if motion_clock::still() {
        return false;
    }
    VERTICAL.with(|cell| {
        cell.borrow()
            .get(window)
            .and_then(|profiles| profiles.get(profile))
            .is_some_and(|state| &state.active == tab && state.owned)
    })
}

pub fn update_strip(
    window: &str,
    active: &TabId,
    group: Option<GroupId>,
    span: Option<(f32, f32)>,
    allow_glide: bool,
) -> Option<StripGlide> {
    let now = motion_clock::now();
    let still = motion_clock::still() || !allow_glide;
    STRIP.with(|cell| {
        let mut map = cell.borrow_mut();
        let Some((x, width)) = span else {
            map.remove(window);
            return None;
        };
        let resting = StripState {
            active: active.clone(),
            group: group.clone(),
            same_group: false,
            from_x: x,
            from_w: width,
            to_x: x,
            to_w: width,
            started: None,
        };
        let Some(state) = map.get_mut(window) else {
            map.insert(window.to_owned(), resting);
            return None;
        };
        if &state.active != active {
            let was_moving = state.started.and_then(|at| progress(at, now));
            let (cur_x, cur_w) = was_moving.map_or((state.to_x, state.to_w), |t| {
                (
                    lerp(state.from_x, state.to_x, t),
                    lerp(state.from_w, state.to_w, t),
                )
            });
            let was_cross = was_moving.is_some() && !state.same_group;
            let same_group = !was_cross && group.is_some() && state.group == group;
            *state = resting;
            let moved = (cur_x - x).abs() > 1.0 || (cur_w - width).abs() > 1.0;
            if still || !moved {
                return None;
            }
            state.same_group = same_group;
            state.from_x = cur_x;
            state.from_w = cur_w;
            state.started = Some(now);
        } else {
            if state.group != group {
                state.group = group;
                state.same_group = false;
            }
            state.to_x = x;
            state.to_w = width;
        }
        if still {
            state.started = None;
            state.same_group = false;
            return None;
        }
        let Some(t) = state.started.and_then(|at| progress(at, now)) else {
            state.started = None;
            state.same_group = false;
            return None;
        };
        Some(StripGlide {
            x: lerp(state.from_x, state.to_x, t),
            width: lerp(state.from_w, state.to_w, t),
            in_group: state.same_group,
        })
    })
}

pub fn strip_gliding_to(window: &str, tab: &TabId) -> bool {
    if motion_clock::still() {
        return false;
    }
    let now = motion_clock::now();
    STRIP.with(|cell| {
        cell.borrow().get(window).is_some_and(|state| {
            &state.active == tab && state.started.and_then(|at| progress(at, now)).is_some()
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vertical_indicator_glides_and_retargets_mid_flight() {
        motion_clock::step_by_hand();
        let win = "glide-test-v";
        let prof = "default";
        let a = TabId::from("a");
        let b = TabId::from("b");
        let c = TabId::from("c");
        crate::window::forget::forget_registered(win);

        assert_eq!(
            update_vertical(win, prof, &a, None, Some((100.0, 10.0, 200.0)), true, true),
            None
        );
        let group = GroupId::new("g1");
        let started = update_vertical(
            win,
            prof,
            &b,
            Some(group.clone()),
            Some((168.0, 10.0, 200.0)),
            true,
            true,
        )
        .expect("glide starts");
        assert!(started.moving);
        assert!(!started.in_group);
        assert!((started.top - 100.0).abs() < 1.0);
        assert!(vertical_gliding_to(win, prof, &b));
        assert!(current_vertical_glide(win, prof).is_some());

        motion_clock::advance(Duration::from_millis(60));
        let mid = update_vertical(
            win,
            prof,
            &b,
            Some(group.clone()),
            Some((168.0, 10.0, 200.0)),
            true,
            true,
        )
        .expect("mid glide");
        assert!(mid.top > 100.0 && mid.top < 168.0);
        assert!(!mid.in_group);

        let retargeted = update_vertical(
            win,
            prof,
            &c,
            Some(group.clone()),
            Some((236.0, 10.0, 200.0)),
            true,
            true,
        )
        .expect("retargeted");
        assert!((retargeted.top - mid.top).abs() < 0.5);
        assert!(!retargeted.in_group);

        motion_clock::advance(Duration::from_millis(GLIDE_MS));
        assert_eq!(current_vertical_glide(win, prof), Some(retargeted));
        let settled = update_vertical(
            win,
            prof,
            &c,
            Some(group.clone()),
            Some((236.0, 10.0, 200.0)),
            true,
            true,
        )
        .expect("settled");
        assert!(!settled.moving);
        assert!(settled.in_group);
        assert!((settled.top - 236.0).abs() < 0.1);
        assert!(!vertical_in_motion(win));
        assert!(vertical_gliding_to(win, prof, &c));
        assert!(current_vertical_glide(win, prof).is_some());
        assert!(!take_vertical_settled(win, prof, &c));

        let intra = update_vertical(
            win,
            prof,
            &b,
            Some(group.clone()),
            Some((168.0, 10.0, 200.0)),
            true,
            true,
        )
        .expect("intra-group glide");
        assert!(intra.moving);
        assert!(intra.in_group);

        assert_eq!(
            update_vertical(win, prof, &b, Some(group), None, true, true),
            None
        );
        assert!(!vertical_gliding_to(win, prof, &b));
        assert!(take_vertical_settled(win, prof, &b));
        assert!(!take_vertical_settled(win, prof, &b));

        crate::window::forget::forget_registered(win);
        motion_clock::run_freely();
    }

    #[test]
    fn folding_an_ancestor_returns_the_highlight_to_the_moving_row() {
        let win = "fold-glide";
        let row = TabId::from("row");
        let rect = Some((120.0, 24.0, 180.0));
        let update = |tab, group| {
            update_vertical(
                win,
                "default",
                tab,
                Some(GroupId::new(group)),
                rect,
                true,
                true,
            )
        };
        update_vertical(
            win,
            "default",
            &TabId::from("prev"),
            None,
            Some((40.0, 0.0, 204.0)),
            true,
            true,
        );
        assert!(update(&row, "inner").is_some());
        assert!(update(&row, "outer").is_none());
        assert!(!vertical_gliding_to(win, "default", &row));
        assert!(take_vertical_settled(win, "default", &row));
        crate::window::forget::forget_registered(win);
    }

    #[test]
    fn strip_indicator_glides_x_and_width_without_overshoot() {
        motion_clock::step_by_hand();
        let win = "glide-test-h";
        let a = TabId::from("a");
        let b = TabId::from("b");
        let c = TabId::from("c");
        let g = GroupId::new("g1");
        crate::window::forget::forget_registered(win);

        assert_eq!(update_strip(win, &a, None, Some((20.0, 140.0)), true), None);
        let started =
            update_strip(win, &b, Some(g.clone()), Some((180.0, 200.0)), true).expect("starts");
        assert!(!started.in_group);
        assert!((started.x - 20.0).abs() < 1.0);
        assert!((started.width - 140.0).abs() < 1.0);

        motion_clock::advance(Duration::from_millis(GLIDE_MS / 2));
        let mid = update_strip(win, &b, Some(g.clone()), Some((180.0, 200.0)), true).expect("mid");
        assert!(mid.x > 20.0 && mid.x < 180.0);
        assert!(mid.width > 140.0 && mid.width < 200.0);

        motion_clock::advance(Duration::from_millis(GLIDE_MS));
        assert_eq!(
            update_strip(win, &b, Some(g.clone()), Some((180.0, 200.0)), true),
            None
        );

        let intra =
            update_strip(win, &c, Some(g.clone()), Some((390.0, 160.0)), true).expect("intra");
        assert!(intra.in_group);
        assert!((intra.x - 180.0).abs() < 1.0);

        assert_eq!(update_strip(win, &c, Some(g), None, false), None);
        assert_eq!(update_strip(win, &a, None, Some((20.0, 140.0)), true), None);

        crate::window::forget::forget_registered(win);
        motion_clock::run_freely();
    }
}
