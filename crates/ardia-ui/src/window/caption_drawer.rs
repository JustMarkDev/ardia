use std::time::{Duration, Instant};

use crate::window::caption_buttons::{WINDOWS_BUTTON_HEIGHT, WINDOWS_STRIP_WIDTH};
use crate::window::motion::{Curve, Motion};

pub const EDGE_BAND: f32 = 8.0;
pub const LEAVE_DELAY: Duration = Duration::from_millis(320);
pub const OPEN_DURATION: Duration = Duration::from_millis(140);
pub const CLOSE_DURATION: Duration = Duration::from_millis(110);

#[derive(Clone, Debug)]
pub struct CaptionDrawer {
    motion: Motion,
    over: bool,
    hide_at: Option<Instant>,
    wanted: bool,
}

impl Default for CaptionDrawer {
    fn default() -> Self {
        CaptionDrawer {
            motion: Motion::rest(0.0),
            over: false,
            hide_at: None,
            wanted: false,
        }
    }
}

impl CaptionDrawer {
    pub fn in_zone(
        &self,
        x: f32,
        y: f32,
        window_width: f32,
        window_height: f32,
        left: f32,
        right: f32,
        band: f32,
    ) -> bool {
        if x < 0.0 || y < 0.0 || x > window_width || y > window_height {
            return false;
        }
        let band = band.max(0.0);
        let left = left.clamp(0.0, window_width);
        let right = right.clamp(left, window_width);
        y <= band && x >= left && x <= right
    }

    pub fn in_drawer(
        &self,
        x: f32,
        y: f32,
        window_width: f32,
        window_height: f32,
        right: f32,
    ) -> bool {
        if x < 0.0 || y < 0.0 || x > window_width || y > window_height {
            return false;
        }
        let right = right.clamp(0.0, window_width);
        let left = (right - WINDOWS_STRIP_WIDTH).max(0.0);
        x >= left && x <= right && y <= WINDOWS_BUTTON_HEIGHT
    }

    pub fn showing(&self, now: Instant) -> bool {
        self.over || self.hide_at.is_some() || self.motion.value(now) > 0.0
    }

    pub fn note_pointer(&mut self, over: bool, now: Instant) -> bool {
        if over {
            let changed = !self.over || self.hide_at.is_some();
            self.over = true;
            self.hide_at = None;
            changed
        } else if self.over {
            self.over = false;
            self.hide_at = Some(now + LEAVE_DELAY);
            true
        } else {
            false
        }
    }

    pub fn active(&mut self, now: Instant) -> bool {
        if self.over {
            return true;
        }
        match self.hide_at {
            Some(at) if now < at => true,
            Some(_) => {
                self.hide_at = None;
                false
            }
            None => false,
        }
    }

    pub fn sync(&mut self, wanted: bool, reduced: bool, now: Instant) -> (f32, bool) {
        if wanted != self.wanted {
            self.wanted = wanted;
            if reduced {
                self.motion.snap(if wanted { 1.0 } else { 0.0 });
            } else {
                self.motion.go(
                    if wanted { 1.0 } else { 0.0 },
                    if wanted {
                        OPEN_DURATION
                    } else {
                        CLOSE_DURATION
                    },
                    if wanted {
                        Curve::EaseOut
                    } else {
                        Curve::EaseInOut
                    },
                    now,
                );
            }
        }
        let progress = self.motion.value(now);
        let waiting = !self.over && self.hide_at.is_some();
        (progress, self.motion.running(now) || waiting)
    }

    pub fn reset(&mut self) {
        self.over = false;
        self.hide_at = None;
        self.wanted = false;
        self.motion.snap(0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::caption_buttons::WINDOWS_BUTTON_WIDTH;

    const WINDOW: (f32, f32) = (1200.0, 800.0);

    #[test]
    fn approaching_the_top_edge_over_the_reveal_span_brings_the_drawer_out() {
        let mut drawer = CaptionDrawer::default();
        let now = Instant::now();
        let left = 236.0;
        let right = WINDOW.0;
        assert!(!drawer.in_zone(600.0, 300.0, WINDOW.0, WINDOW.1, left, right, EDGE_BAND));
        assert!(!drawer.in_zone(-1.0, 4.0, WINDOW.0, WINDOW.1, left, right, EDGE_BAND));
        assert!(!drawer.in_zone(
            left - 1.0,
            EDGE_BAND,
            WINDOW.0,
            WINDOW.1,
            left,
            right,
            EDGE_BAND
        ));
        assert!(!drawer.in_zone(
            WINDOW.0 - 2.0,
            300.0,
            WINDOW.0,
            WINDOW.1,
            left,
            right,
            EDGE_BAND
        ));
        assert!(drawer.in_zone(600.0, EDGE_BAND, WINDOW.0, WINDOW.1, left, right, EDGE_BAND));
        assert!(drawer.in_zone(left, 0.0, WINDOW.0, WINDOW.1, left, right, EDGE_BAND));
        assert!(drawer.in_zone(right, 0.0, WINDOW.0, WINDOW.1, left, right, EDGE_BAND));
        assert!(!drawer.in_zone(
            WINDOW.0 - WINDOWS_BUTTON_WIDTH,
            16.0,
            WINDOW.0,
            WINDOW.1,
            left,
            right,
            EDGE_BAND
        ));
        assert!(!drawer.in_zone(
            WINDOW.0 - WINDOWS_STRIP_WIDTH - 1.0,
            16.0,
            WINDOW.0,
            WINDOW.1,
            left,
            right,
            EDGE_BAND
        ));
        assert!(drawer.in_drawer(
            WINDOW.0 - WINDOWS_BUTTON_WIDTH,
            16.0,
            WINDOW.0,
            WINDOW.1,
            WINDOW.0
        ));
        assert!(!drawer.in_drawer(
            WINDOW.0 - WINDOWS_STRIP_WIDTH - 1.0,
            16.0,
            WINDOW.0,
            WINDOW.1,
            WINDOW.0
        ));
        let trailing_right = WINDOW.0 - 190.0;
        assert!(drawer.in_drawer(
            trailing_right - WINDOWS_BUTTON_WIDTH,
            16.0,
            WINDOW.0,
            WINDOW.1,
            trailing_right
        ));
        assert!(!drawer.in_drawer(
            trailing_right + 1.0,
            16.0,
            WINDOW.0,
            WINDOW.1,
            trailing_right
        ));
        assert!(!drawer.showing(now));
        assert!(drawer.note_pointer(true, now));
        assert!(drawer.showing(now));
        assert!(drawer.active(now));
        let (progress, animating) = drawer.sync(true, false, now);
        assert_eq!(progress, 0.0);
        assert!(animating);
        let (progress, _) = drawer.sync(true, false, now + OPEN_DURATION);
        assert_eq!(progress, 1.0);
    }

    #[test]
    fn leaving_the_drawer_waits_before_hiding_and_coming_back_cancels_it() {
        let mut drawer = CaptionDrawer::default();
        let now = Instant::now();
        drawer.note_pointer(true, now);
        drawer.sync(true, false, now + OPEN_DURATION);
        let left = now + OPEN_DURATION;
        assert!(drawer.note_pointer(false, left));
        assert!(drawer.active(left + LEAVE_DELAY - Duration::from_millis(1)));
        let still = left + LEAVE_DELAY - Duration::from_millis(10);
        let (progress, animating) = drawer.sync(true, false, still);
        assert_eq!(progress, 1.0);
        assert!(animating);
        drawer.note_pointer(true, still);
        let (progress, _) = drawer.sync(true, false, still + LEAVE_DELAY * 2);
        assert_eq!(progress, 1.0);
        assert!(drawer.note_pointer(false, left + LEAVE_DELAY * 2));
        let closing = left + LEAVE_DELAY * 2;
        assert!(!drawer.active(closing + LEAVE_DELAY));
        let (progress, animating) = drawer.sync(false, false, closing + LEAVE_DELAY);
        assert_eq!(progress, 1.0);
        assert!(animating);
        let (progress, animating) =
            drawer.sync(false, false, closing + LEAVE_DELAY + CLOSE_DURATION);
        assert_eq!(progress, 0.0);
        assert!(!animating);
    }

    #[test]
    fn reduced_motion_snaps_the_drawer_open_and_closed() {
        let mut drawer = CaptionDrawer::default();
        let now = Instant::now();
        drawer.note_pointer(true, now);
        let (progress, animating) = drawer.sync(true, true, now);
        assert_eq!(progress, 1.0);
        assert!(!animating);
        drawer.note_pointer(false, now);
        assert!(!drawer.active(now + LEAVE_DELAY));
        let (progress, animating) = drawer.sync(false, true, now + LEAVE_DELAY);
        assert_eq!(progress, 0.0);
        assert!(!animating);
    }
}
