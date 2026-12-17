use std::collections::HashMap;
use std::time::{Duration, Instant};

use ardia_state::ProfileId;
use ardia_theme::layout::sidebar;
use gpui::SharedString;

use crate::sidebar::drag_motion::{self, ROOM_OMEGA, SETTLE_TIMEOUT_MS, Slide};
use crate::sidebar::motion_clock;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub x: f32,
    pub y: f32,
    pub w: f32,
}

impl Place {
    pub fn slot(index: usize, columns: usize, width: f32) -> Self {
        let columns = columns.max(1);
        Place {
            x: (index % columns) as f32 * (width + sidebar::PINNED_TILE_GAP),
            y: (index / columns) as f32
                * (sidebar::pinned_tile_height() + sidebar::PINNED_TILE_GAP),
            w: width,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Glide {
    seen: u64,
    x: Slide,
    y: Slide,
    w: Slide,
}

impl Glide {
    fn from(at: Place, seen: u64) -> Self {
        Glide {
            seen,
            x: Slide::resting(at.x, ROOM_OMEGA),
            y: Slide::resting(at.y, ROOM_OMEGA),
            w: Slide::resting(at.w, ROOM_OMEGA),
        }
    }

    fn aim(&mut self, to: Place, now: Instant) {
        self.x.aim(to.x, now);
        self.y.aim(to.y, now);
        self.w.aim(to.w, now);
    }

    fn shown(&self, now: Instant) -> Place {
        Place {
            x: self.x.value(now),
            y: self.y.value(now),
            w: self.w.value(now),
        }
    }

    fn moving(&self, now: Instant) -> bool {
        self.x.moving(now) || self.y.moving(now) || self.w.moving(now)
    }
}

#[derive(Default)]
struct Grid {
    pass: u64,
    moving: bool,
    cells: HashMap<SharedString, Glide>,
}

#[derive(Default)]
struct WindowGrids {
    grids: Vec<(ProfileId, Grid)>,
    landing: Option<(SharedString, Place, Instant)>,
}

crate::window::forget::window_state! {
    static GRIDS: HashMap<String, WindowGrids>;
}

pub struct Reflow<'a> {
    window: &'a str,
    profile: &'a ProfileId,
    now: Instant,
    pass: Option<u64>,
    moving: bool,
}

pub fn land(window: &str, key: SharedString, from: Place) {
    if motion_clock::still() {
        return;
    }
    let now = motion_clock::now();
    GRIDS.with_borrow_mut(|grids| {
        grids.entry(window.to_owned()).or_default().landing = Some((key, from, now));
    });
}

fn wanted(window: &str, now: Instant) -> bool {
    if motion_clock::still() {
        return false;
    }
    crate::sidebar::drag::with_drag(window, |_| true)
        || drag_motion::busy(window)
        || GRIDS.with_borrow_mut(|grids| {
            let Some(shown) = grids.get_mut(window) else {
                return false;
            };
            let limit = Duration::from_millis(SETTLE_TIMEOUT_MS);
            shown.landing = shown
                .landing
                .take()
                .filter(|(_, _, since)| now.saturating_duration_since(*since) < limit);
            shown.landing.is_some() || shown.grids.iter().any(|(_, grid)| grid.moving)
        })
}

pub fn start<'a>(window: &'a str, profile: &'a ProfileId) -> Reflow<'a> {
    let now = motion_clock::now();
    let pass = if wanted(window, now) {
        GRIDS.with_borrow_mut(|grids| {
            if !grids.contains_key(window) {
                grids.insert(window.to_owned(), WindowGrids::default());
            }
            let shown = grids.get_mut(window)?;
            if !shown.grids.iter().any(|(p, _)| p == profile) {
                shown.grids.push((profile.clone(), Grid::default()));
            }
            let (_, grid) = shown.grids.iter_mut().find(|(p, _)| p == profile)?;
            grid.pass += 1;
            grid.moving = false;
            Some(grid.pass)
        })
    } else {
        GRIDS.with_borrow_mut(|grids| grids.remove(window));
        None
    };
    Reflow {
        window,
        profile,
        now,
        pass,
        moving: false,
    }
}

impl Reflow<'_> {
    pub fn place(&mut self, key: &SharedString, to: Place) -> Place {
        let Some(pass) = self.pass else {
            return to;
        };
        let now = self.now;
        let shown = GRIDS.with_borrow_mut(|grids| {
            let shown = grids.get_mut(self.window)?;
            let landed = shown
                .landing
                .take_if(|(landing, _, _)| landing == key)
                .map(|(_, from, _)| from);
            let (_, grid) = shown.grids.iter_mut().find(|(p, _)| p == self.profile)?;
            let glide = match (grid.cells.get_mut(key), landed) {
                (Some(glide), None) if glide.seen + 1 >= pass => glide,
                (_, from) => {
                    grid.cells
                        .insert(key.clone(), Glide::from(from.unwrap_or(to), pass));
                    grid.cells.get_mut(key)?
                }
            };
            glide.seen = pass;
            glide.aim(to, now);
            let moving = glide.moving(now);
            grid.moving |= moving;
            Some((glide.shown(now), moving))
        });
        let Some((place, moving)) = shown else {
            return to;
        };
        self.moving |= moving;
        place
    }

    pub fn moving(&self) -> bool {
        self.moving
    }
}
