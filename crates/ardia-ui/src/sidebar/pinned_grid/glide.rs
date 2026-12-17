use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use crate::sidebar::folders::TileCell;
use crate::sidebar::list_motion::{SLIDE_MS, slide_progress};
use crate::sidebar::motion_clock;
use crate::sidebar::tile_transition::cell_key;
use ardia_theme::layout::sidebar;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub x: f32,
    pub y: f32,
    pub w: f32,
}

impl Place {
    fn toward(self, to: Place, p: f32) -> Place {
        Place {
            x: self.x + (to.x - self.x) * p,
            y: self.y + (to.y - self.y) * p,
            w: self.w + (to.w - self.w) * p,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shown {
    pub dx: f32,
    pub dy: f32,
    pub w: f32,
    pub alpha: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    pub tiles: HashMap<String, Shown>,
    pub height: Option<f32>,
}

impl Frame {
    pub fn moving(&self) -> bool {
        self.height.is_some()
    }

    pub fn tile(&self, key: &str) -> Option<Shown> {
        self.tiles.get(key).copied()
    }
}

#[derive(Clone, Debug)]
struct Glide {
    from: HashMap<String, Place>,
    from_height: f32,
    since: Instant,
}

#[derive(Clone, Debug, Default)]
struct Grid {
    order: Vec<String>,
    laid: HashMap<String, Place>,
    height: f32,
    glide: Option<Glide>,
}

impl Grid {
    fn progress(&self, now: Instant) -> Option<f32> {
        let glide = self.glide.as_ref()?;
        let ran = now.saturating_duration_since(glide.since);
        (ran < Duration::from_millis(SLIDE_MS)).then(|| slide_progress(ran))
    }

    fn shown(&self, key: &str, p: Option<f32>) -> Option<Place> {
        let to = *self.laid.get(key)?;
        Some(match (p, &self.glide) {
            (Some(p), Some(glide)) => glide.from.get(key).map_or(to, |from| from.toward(to, p)),
            _ => to,
        })
    }

    fn shown_height(&self, p: Option<f32>) -> f32 {
        match (p, &self.glide) {
            (Some(p), Some(glide)) => glide.from_height + (self.height - glide.from_height) * p,
            _ => self.height,
        }
    }
}

crate::window::forget::window_state! {
    static GRIDS: HashMap<(String, String), Grid>;
}

pub fn step(
    window: &str,
    profile: &str,
    laid: Vec<(String, Place)>,
    height: f32,
    glide: bool,
) -> Frame {
    let now = motion_clock::now();
    let glide = glide && !motion_clock::still();
    let order: Vec<String> = laid.iter().map(|(key, _)| key.clone()).collect();
    let laid: HashMap<String, Place> = laid.into_iter().collect();
    GRIDS.with_borrow_mut(|grids| {
        let grid = grids
            .entry((window.to_owned(), profile.to_owned()))
            .or_insert_with(|| Grid {
                order: order.clone(),
                laid: laid.clone(),
                height,
                glide: None,
            });
        if grid.order != order {
            let p = grid.progress(now);
            let seeded = glide && !grid.order.is_empty();
            grid.glide = seeded.then(|| Glide {
                from: laid
                    .keys()
                    .filter_map(|key| Some((key.clone(), grid.shown(key, p)?)))
                    .collect(),
                from_height: grid.shown_height(p),
                since: now,
            });
        }
        if !glide {
            grid.glide = None;
        }
        grid.order = order;
        grid.laid = laid;
        grid.height = height;
        let Some(p) = grid.progress(now) else {
            grid.glide = None;
            return Frame::default();
        };
        let fresh: HashSet<&String> = grid
            .glide
            .as_ref()
            .map(|glide| {
                grid.laid
                    .keys()
                    .filter(|k| !glide.from.contains_key(*k))
                    .collect()
            })
            .unwrap_or_default();
        let tiles = grid
            .laid
            .iter()
            .filter_map(|(key, to)| {
                let at = grid.shown(key, Some(p))?;
                Some((
                    key.clone(),
                    Shown {
                        dx: at.x - to.x,
                        dy: at.y - to.y,
                        w: at.w,
                        alpha: if fresh.contains(key) { p } else { 1.0 },
                    },
                ))
            })
            .collect();
        Frame {
            tiles,
            height: Some(grid.shown_height(Some(p))),
        }
    })
}

pub fn in_motion(window: &str) -> bool {
    let now = motion_clock::now();
    GRIDS.with_borrow(|grids| {
        grids
            .iter()
            .any(|((w, _), grid)| w == window && grid.progress(now).is_some())
    })
}

pub(super) fn lay(
    window: &str,
    profile: &str,
    laid: &[Option<&TileCell>],
    columns: usize,
    width: f32,
    glide: bool,
) -> Frame {
    let columns = columns.max(1);
    let (tile, gap) = (sidebar::pinned_tile_height(), sidebar::PINNED_TILE_GAP);
    let places = laid
        .iter()
        .enumerate()
        .filter_map(|(index, cell)| {
            let place = Place {
                x: (index % columns) as f32 * (width + gap),
                y: (index / columns) as f32 * (tile + gap),
                w: width,
            };
            cell.map(|cell| (cell_key(cell), place))
        })
        .collect();
    let rows = laid.len().div_ceil(columns) as f32;
    let height = (rows * tile + (rows - 1.0) * gap).max(0.0);
    let frame = step(window, profile, places, height, glide);
    if frame.moving() {
        crate::window::parts::note_building_activity();
    }
    frame
}

#[cfg(test)]
mod tests {
    use super::*;

    fn laid(places: &[(&str, f32, f32, f32)]) -> Vec<(String, Place)> {
        places
            .iter()
            .map(|(k, x, y, w)| {
                (
                    (*k).to_owned(),
                    Place {
                        x: *x,
                        y: *y,
                        w: *w,
                    },
                )
            })
            .collect()
    }

    #[test]
    fn a_change_glides_from_where_the_tiles_show_and_ends_on_the_layout() {
        motion_clock::step_by_hand();
        let win = "reflow-test-glide";
        crate::window::forget::forget_registered(win);
        let three = laid(&[("a", 0.0, 0.0, 54.0), ("b", 60.0, 0.0, 54.0)]);
        assert!(!step(win, "p", three, 41.0, true).moving());
        let four = laid(&[
            ("a", 0.0, 0.0, 40.0),
            ("b", 46.0, 0.0, 40.0),
            ("c", 0.0, 47.0, 40.0),
        ]);
        let first = step(win, "p", four.clone(), 88.0, true);
        assert!(first.moving());
        assert_eq!(first.tile("b").map(|s| s.dx), Some(14.0));
        assert_eq!(first.tile("c").map(|s| s.alpha), Some(0.0));
        assert_eq!(first.height, Some(41.0));
        let mut heights = vec![41.0];
        let mut frame = first;
        while frame.moving() {
            motion_clock::advance(Duration::from_millis(8));
            frame = step(win, "p", four.clone(), 88.0, true);
            heights.push(frame.height.unwrap_or(88.0));
        }
        assert!(
            heights.windows(2).all(|pair| pair[1] >= pair[0]),
            "{heights:?}"
        );
        assert!(
            heights
                .windows(2)
                .all(|pair| pair[1] - pair[0] < 47.0 * 0.4),
            "no single frame carries the row: {heights:?}"
        );
        assert_eq!(*heights.last().unwrap(), 88.0);
        crate::window::forget::forget_registered(win);
        motion_clock::run_freely();
    }

    #[test]
    fn a_reversal_continues_from_the_shown_place() {
        motion_clock::step_by_hand();
        let win = "reflow-test-reverse";
        crate::window::forget::forget_registered(win);
        let one = laid(&[("a", 0.0, 0.0, 54.0)]);
        let two = laid(&[("a", 0.0, 0.0, 40.0), ("b", 46.0, 0.0, 40.0)]);
        step(win, "p", one.clone(), 41.0, true);
        step(win, "p", two, 41.0, true);
        motion_clock::advance(Duration::from_millis(SLIDE_MS / 2));
        let mid = step(
            win,
            "p",
            laid(&[("a", 0.0, 0.0, 40.0), ("b", 46.0, 0.0, 40.0)]),
            41.0,
            true,
        );
        let shown = mid.tile("a").map(|s| s.w).expect("a glides");
        assert!(shown > 40.0 && shown < 54.0);
        let back = step(win, "p", one, 41.0, true);
        assert_eq!(back.tile("a").map(|s| s.w), Some(shown));
        crate::window::forget::forget_registered(win);
        motion_clock::run_freely();
    }

    #[test]
    fn a_resize_that_keeps_the_tiles_follows_the_width_at_once() {
        motion_clock::step_by_hand();
        let win = "reflow-test-resize";
        crate::window::forget::forget_registered(win);
        step(
            win,
            "p",
            laid(&[("a", 0.0, 0.0, 54.0), ("b", 60.0, 0.0, 54.0)]),
            41.0,
            true,
        );
        let wider = step(
            win,
            "p",
            laid(&[("a", 0.0, 0.0, 70.0), ("b", 76.0, 0.0, 70.0)]),
            41.0,
            true,
        );
        assert!(!wider.moving());
        crate::window::forget::forget_registered(win);
        motion_clock::run_freely();
    }

    #[test]
    fn reduce_motion_and_drags_land_in_one_frame() {
        motion_clock::step_by_hand();
        let win = "reflow-test-still";
        crate::window::forget::forget_registered(win);
        step(win, "p", laid(&[("a", 0.0, 0.0, 54.0)]), 41.0, true);
        let held = step(
            win,
            "p",
            laid(&[("a", 0.0, 0.0, 40.0), ("b", 46.0, 0.0, 40.0)]),
            88.0,
            false,
        );
        assert!(!held.moving());
        crate::window::forget::forget_registered(win);
        motion_clock::run_freely();
    }
}
