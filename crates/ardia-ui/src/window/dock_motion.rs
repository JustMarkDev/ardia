use std::time::{Duration, Instant};

use ardia_theme::motion::Spring;

use crate::window::browser_window::BrowserWindowView;
use crate::window::motion::{Curve, DOCK_SLIDE_MS, DockMove, PEEK_MOVE};

impl BrowserWindowView {
    pub(super) fn move_dock(
        &mut self,
        movement: DockMove,
        target: f32,
        peek_out: f32,
        now: Instant,
    ) {
        let floating = self.float_morph.value(now) > 0.0;
        match movement {
            DockMove::Jump => {
                self.dock.snap(target);
                self.float_morph.snap(0.0);
                self.float_peek.snap(0.0);
            }
            DockMove::Slide => {
                self.dock.go(
                    target,
                    Duration::from_millis(DOCK_SLIDE_MS),
                    Curve::DockSlide,
                    now,
                );
            }
            DockMove::HoverToDock if !floating => {
                self.float_peek.snap(peek_out);
                self.float_morph.snap(1.0);
                self.float_morph.go_spring(0.0, Spring::SIDEBAR_DOCK, now);
                self.dock.go_spring(target, Spring::SIDEBAR_DOCK, now);
            }
            DockMove::HoverToDock | DockMove::Spring if floating => {
                if target > 0.5 {
                    self.float_peek.snap(self.float_peek.value(now));
                    self.float_morph.go_spring(0.0, Spring::SIDEBAR_DOCK, now);
                } else {
                    let (duration, curve) = PEEK_MOVE;
                    self.float_peek.go(0.0, duration, curve, now);
                    self.float_morph.go_spring(1.0, Spring::SIDEBAR_DOCK, now);
                }
                self.dock.go_spring(target, Spring::SIDEBAR_DOCK, now);
            }
            DockMove::HoverToDock | DockMove::Spring => {
                self.dock.go_spring(target, Spring::SIDEBAR_DOCK, now);
            }
        }
        if target > 0.5 {
            self.peek.snap(0.0);
        }
    }

    pub(super) fn settle_float_morph(&mut self, now: Instant) {
        let floating = self.float_morph.value(now) > 0.0 || self.float_peek.value(now) > 0.0;
        if floating && !self.float_morph.running(now) && !self.float_peek.running(now) {
            self.float_morph.snap(0.0);
            self.float_peek.snap(0.0);
        }
    }

    #[cfg(test)]
    pub(crate) fn snap_dock(&mut self, value: f32) {
        self.dock.snap(value);
        self.float_morph.snap(0.0);
        self.float_peek.snap(0.0);
    }

    pub(crate) fn dock_moving(&self, now: Instant) -> bool {
        self.dock.running(now) || self.float_morph.running(now) || self.float_peek.running(now)
    }
}
