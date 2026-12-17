use std::time::Duration;

use super::model::{CaptureLookup, CaptureRect};

pub const LOOKUP_TIMEOUT: Duration = Duration::from_secs(1);
pub const SWIPE_STEP: f32 = 32.0;
pub const SWIPE_QUIET: Duration = Duration::from_millis(300);

pub type Viewport = (f32, f32, f32, f32);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ask {
    pub ask: u64,
    pub point: (f32, f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Asked {
    ask: u64,
    point: (f32, f32),
    generation: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Outcome {
    pub ask: Option<Ask>,
    pub copy: Option<CaptureRect>,
}

impl Outcome {
    fn asking(ask: Option<Ask>) -> Outcome {
        Outcome { ask, copy: None }
    }

    fn copying(copy: Option<CaptureRect>) -> Outcome {
        Outcome { ask: None, copy }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wheel {
    Precise(f32),
    Notch(f32),
}

#[derive(Clone, Debug)]
pub struct Blocks {
    asks: u64,
    generation: u64,
    viewport: Option<Viewport>,
    frame: Option<u64>,
    ready: bool,
    asked: Option<Asked>,
    hover: Option<(f32, f32)>,
    last_pointer: Option<(f32, f32)>,
    click: Option<(f32, f32)>,
    answered: Option<(f32, f32)>,
    gave_up: Option<(f32, f32)>,
    candidates: Vec<CaptureRect>,
    level: Option<usize>,
    pinned: Option<CaptureRect>,
    lens: Option<CaptureRect>,
    wheel: f32,
    wheel_at: Option<Duration>,
}

impl Default for Blocks {
    fn default() -> Blocks {
        Blocks {
            asks: 0,
            generation: 0,
            viewport: None,
            frame: None,
            ready: true,
            asked: None,
            hover: None,
            last_pointer: None,
            click: None,
            answered: None,
            gave_up: None,
            candidates: Vec::new(),
            level: None,
            pinned: None,
            lens: None,
            wheel: 0.0,
            wheel_at: None,
        }
    }
}

impl Blocks {
    pub fn fresh(&self) -> Blocks {
        Blocks {
            asks: self.asks,
            ..Blocks::default()
        }
    }

    pub fn lens(&self) -> Option<CaptureRect> {
        self.lens
    }

    pub fn pointer(&self) -> Option<(f32, f32)> {
        self.hover.or(self.last_pointer)
    }

    pub fn outlines_blocks(&self) -> bool {
        !(self.candidates.is_empty() && self.lens.is_none() && self.hover.is_some())
    }

    pub fn sync(
        &mut self,
        viewport: Viewport,
        frame: u64,
        ready: bool,
        pointer: Option<(f32, f32)>,
    ) -> Outcome {
        let moved = self.viewport.is_some_and(|before| before != viewport);
        let replaced = self.ready && ready && self.frame.is_some_and(|old| old != frame);
        if moved || replaced || (self.ready && !ready) {
            self.invalidate();
        }
        let opened = ready && (moved || replaced || !self.ready || self.viewport.is_none());
        self.viewport = Some(viewport);
        self.frame = Some(frame);
        self.ready = ready;
        if !opened {
            return Outcome::default();
        }
        self.hover = pointer;
        if let Some(point) = pointer {
            self.last_pointer = Some(point);
        } else {
            self.left(None);
        }
        Outcome::asking(self.pump())
    }

    pub fn scrolled(&mut self) {
        self.invalidate();
        self.ready = false;
    }

    pub fn hover_at(&mut self, point: (f32, f32)) -> Outcome {
        self.hover = Some(point);
        self.last_pointer = Some(point);
        Outcome::asking(self.pump())
    }

    pub fn left(&mut self, point: Option<(f32, f32)>) {
        if point.is_some() {
            self.last_pointer = point;
        }
        self.hover = None;
        self.pinned = None;
        self.candidates.clear();
        self.level = None;
        self.lens = None;
    }

    pub fn drop_lens(&mut self) {
        self.lens = None;
    }

    pub fn click(&mut self, point: (f32, f32)) -> Outcome {
        if let Some(lens) = self.settled().filter(|lens| lens.contains(point)) {
            return Outcome::copying(Some(lens));
        }
        self.click = Some(point);
        self.hover = Some(point);
        Outcome::asking(self.pump())
    }

    pub fn confirm(&mut self) -> Outcome {
        let Some(point) = self.hover else {
            return Outcome::default();
        };
        if let Some(lens) = self.settled() {
            return Outcome::copying(Some(lens));
        }
        self.click = Some(point);
        Outcome::asking(self.pump())
    }

    pub fn step(&mut self, outward: bool) -> bool {
        let Some(last) = self.candidates.len().checked_sub(1) else {
            return false;
        };
        let next = match (self.level, outward) {
            (None, true) => 0,
            (None, false) => last,
            (Some(level), true) => (level + 1).min(last),
            (Some(level), false) => level.saturating_sub(1),
        };
        self.level = Some(next);
        self.pinned = Some(self.candidates[next]);
        self.lens = self.pinned;
        true
    }

    pub fn wheel(&mut self, wheel: Wheel, began: bool, at: Duration) -> bool {
        if self.candidates.is_empty() {
            return false;
        }
        if began
            || self
                .wheel_at
                .is_none_or(|then| at.saturating_sub(then) > SWIPE_QUIET)
        {
            self.wheel = 0.0;
        }
        self.wheel_at = Some(at);
        match wheel {
            Wheel::Precise(delta) => {
                self.wheel += delta;
                if self.wheel.abs() < SWIPE_STEP {
                    return false;
                }
                let outward = self.wheel > 0.0;
                self.wheel = 0.0;
                self.step(outward)
            }
            Wheel::Notch(delta) if delta != 0.0 => self.step(delta > 0.0),
            Wheel::Notch(_) => false,
        }
    }

    pub fn answer(&mut self, lookup: &CaptureLookup, pressing: bool) -> Outcome {
        let Some(asked) = self.asked.filter(|asked| asked.ask == lookup.ask) else {
            return Outcome::default();
        };
        if lookup.timed_out {
            return self.timed_out(asked.ask, pressing);
        }
        self.asked = None;
        if asked.generation == self.generation {
            let copy = self.answered(lookup, asked.point);
            if pressing {
                self.click = None;
            } else if copy.is_some() {
                return Outcome::copying(copy);
            }
        }
        Outcome::asking(self.pump())
    }

    pub fn timed_out(&mut self, ask: u64, pressing: bool) -> Outcome {
        let Some(asked) = self.asked.filter(|asked| asked.ask == ask) else {
            return Outcome::default();
        };
        self.asked = None;
        if asked.generation == self.generation {
            self.gave_up = Some(asked.point);
        }
        if let Some(point) = self.click {
            let held = self.lens.filter(|lens| lens.contains(point));
            if held.is_some() && !pressing {
                self.click = None;
                return Outcome::copying(held);
            }
            if pressing || self.gave_up == Some(point) {
                self.click = None;
            }
        }
        Outcome::asking(self.pump())
    }

    fn invalidate(&mut self) {
        self.generation += 1;
        self.candidates.clear();
        self.level = None;
        self.pinned = None;
        self.lens = None;
        self.answered = None;
        self.gave_up = None;
        self.click = None;
    }

    fn settled(&self) -> Option<CaptureRect> {
        let answered =
            self.asked.is_none() && self.answered.is_some() && self.answered == self.hover;
        self.lens
            .filter(|_| self.ready && (self.pinned.is_some() || answered))
    }

    fn pump(&mut self) -> Option<Ask> {
        if !self.ready || self.asked.is_some() {
            return None;
        }
        let point = self.click.or(self.hover)?;
        let done = self.answered == Some(point) || self.gave_up == Some(point);
        if done && self.click.is_none() {
            return None;
        }
        self.asks += 1;
        self.asked = Some(Asked {
            ask: self.asks,
            point,
            generation: self.generation,
        });
        Some(Ask {
            ask: self.asks,
            point,
        })
    }

    fn answered(&mut self, lookup: &CaptureLookup, point: (f32, f32)) -> Option<CaptureRect> {
        let clicked = self.click == Some(point);
        self.answered = Some(point);
        self.gave_up = None;
        if clicked {
            self.click = None;
        }
        if !clicked && self.hover.is_none() {
            return None;
        }
        self.candidates = lookup.blocks.clone();
        self.level = lookup.best.filter(|best| *best < self.candidates.len());
        match self.pinned.filter(|held| held.contains(point)) {
            Some(held) => match self
                .candidates
                .iter()
                .position(|block| block.matches(&held))
            {
                Some(kept) => self.level = Some(kept),
                None => {
                    self.lens = Some(held);
                    return clicked.then_some(held);
                }
            },
            None => self.pinned = None,
        }
        self.lens = self.level.map(|level| self.candidates[level]);
        if clicked { self.lens } else { None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEW: Viewport = (0.0, 0.0, 800.0, 600.0);
    const WIDER: Viewport = (0.0, 0.0, 1000.0, 600.0);
    const MOVED: Viewport = (40.0, 0.0, 800.0, 600.0);

    fn ready() -> Blocks {
        let mut blocks = Blocks::default();
        blocks.sync(VIEW, 1, true, None);
        blocks
    }

    fn block(x: f32, y: f32, w: f32, h: f32) -> CaptureRect {
        CaptureRect { x, y, w, h }
    }

    fn answer(ask: Ask, blocks: Vec<CaptureRect>, best: Option<usize>) -> CaptureLookup {
        CaptureLookup {
            ask: ask.ask,
            point: ask.point,
            blocks,
            best,
            timed_out: false,
        }
    }

    fn nested() -> Vec<CaptureRect> {
        vec![
            block(100.0, 100.0, 50.0, 40.0),
            block(80.0, 80.0, 200.0, 150.0),
            block(0.0, 0.0, 600.0, 400.0),
        ]
    }

    #[test]
    fn one_lookup_goes_out_at_a_time_and_the_latest_spot_follows() {
        let mut blocks = ready();
        let first = blocks.hover_at((110.0, 110.0)).ask.expect("asks");
        assert_eq!(blocks.hover_at((120.0, 120.0)).ask, None);
        assert_eq!(blocks.hover_at((130.0, 120.0)).ask, None);
        let next = blocks.answer(&answer(first, nested(), Some(1)), false);
        assert_eq!(
            next.ask,
            Some(Ask {
                ask: 2,
                point: (130.0, 120.0)
            })
        );
        assert_eq!(blocks.lens(), Some(nested()[1]));
    }

    #[test]
    fn an_old_answer_is_dropped() {
        let mut blocks = ready();
        let first = blocks.hover_at((110.0, 110.0)).ask.expect("asks");
        blocks.timed_out(first.ask, false);
        let second = blocks.hover_at((120.0, 110.0)).ask.expect("asks again");
        assert_eq!(
            blocks.answer(&answer(first, nested(), Some(0)), false),
            Outcome::default()
        );
        assert_eq!(blocks.lens(), None);
        blocks.answer(&answer(second, nested(), Some(0)), false);
        assert_eq!(blocks.lens(), Some(nested()[0]));
    }

    #[test]
    fn a_chosen_depth_holds_while_the_pointer_stays_inside_it() {
        let mut blocks = ready();
        let first = blocks.hover_at((110.0, 110.0)).ask.expect("asks");
        blocks.answer(&answer(first, nested(), Some(0)), false);
        assert!(blocks.step(true));
        let inside = blocks.hover_at((200.0, 200.0)).ask.expect("asks");
        blocks.answer(&answer(inside, nested()[1..].to_vec(), Some(1)), false);
        assert_eq!(blocks.lens(), Some(nested()[1]));
        let outside = blocks.hover_at((500.0, 300.0)).ask.expect("asks");
        blocks.answer(&answer(outside, nested()[2..].to_vec(), Some(0)), false);
        assert_eq!(blocks.lens(), Some(nested()[2]));
    }

    #[test]
    fn a_precise_swipe_steps_once_per_thirty_two_points() {
        let mut blocks = ready();
        let first = blocks.hover_at((110.0, 110.0)).ask.expect("asks");
        blocks.answer(&answer(first, nested(), Some(0)), false);
        let at = Duration::from_secs(5);
        assert!(!blocks.wheel(Wheel::Precise(20.0), false, at));
        assert!(blocks.wheel(Wheel::Precise(20.0), false, at));
        assert_eq!(blocks.lens(), Some(nested()[1]));
        assert!(!blocks.wheel(Wheel::Precise(20.0), false, at));
        let later = at + SWIPE_QUIET + Duration::from_millis(1);
        assert!(!blocks.wheel(Wheel::Precise(20.0), false, later));
        assert!(blocks.wheel(Wheel::Notch(-1.0), false, later));
        assert_eq!(blocks.lens(), Some(nested()[0]));
    }

    #[test]
    fn a_scroll_waits_for_the_new_frame_before_asking_again() {
        let mut blocks = ready();
        let first = blocks.hover_at((110.0, 110.0)).ask.expect("asks");
        blocks.scrolled();
        assert_eq!(
            blocks.answer(&answer(first, nested(), Some(0)), false),
            Outcome::default()
        );
        assert!(!blocks.step(true));
        assert_eq!(blocks.hover_at((115.0, 110.0)).ask, None);
        assert_eq!(
            blocks.sync(VIEW, 1, true, Some((115.0, 110.0))).ask,
            Some(Ask {
                ask: 2,
                point: (115.0, 110.0)
            })
        );
    }

    #[test]
    fn a_waiting_click_takes_the_outline_it_is_inside_when_the_lookup_times_out() {
        let mut blocks = ready();
        let first = blocks.hover_at((110.0, 110.0)).ask.expect("asks");
        blocks.answer(&answer(first, nested(), Some(1)), false);
        let moved = blocks.hover_at((150.0, 150.0)).ask.expect("asks");
        assert_eq!(blocks.click((150.0, 150.0)).copy, None);
        assert_eq!(blocks.timed_out(moved.ask, false).copy, Some(nested()[1]));
    }

    #[test]
    fn a_resize_drops_the_answer_and_asks_again_once_the_new_frame_is_in() {
        let mut blocks = ready();
        let first = blocks.hover_at((110.0, 110.0)).ask.expect("asks");
        blocks.answer(&answer(first, nested(), Some(1)), false);
        blocks.sync(WIDER, 1, false, None);
        assert_eq!(blocks.confirm(), Outcome::default());
        assert_eq!(
            blocks.sync(WIDER, 1, true, Some((110.0, 110.0))).ask,
            Some(Ask {
                ask: 2,
                point: (110.0, 110.0)
            })
        );
    }

    #[test]
    fn a_lookup_that_times_out_after_a_scroll_copies_nothing_from_before_it() {
        let mut blocks = ready();
        let first = blocks.hover_at((110.0, 110.0)).ask.expect("asks");
        blocks.answer(&answer(first, nested(), Some(1)), false);
        let moving = blocks.hover_at((150.0, 150.0)).ask.expect("asks");
        assert_eq!(blocks.click((150.0, 150.0)).copy, None);
        blocks.scrolled();
        assert_eq!(blocks.timed_out(moving.ask, false), Outcome::default());
    }

    #[test]
    fn a_timed_out_lookup_asks_for_where_the_pointer_went() {
        let mut blocks = ready();
        let first = blocks.hover_at((110.0, 110.0)).ask.expect("asks");
        assert_eq!(blocks.hover_at((500.0, 300.0)).ask, None);
        assert_eq!(
            blocks.timed_out(first.ask, false).ask,
            Some(Ask {
                ask: 2,
                point: (500.0, 300.0)
            })
        );
    }

    #[test]
    fn a_moved_page_area_drops_the_outline_and_asks_where_the_pointer_is() {
        let mut blocks = ready();
        let first = blocks.hover_at((110.0, 110.0)).ask.expect("asks");
        blocks.answer(&answer(first, nested(), Some(0)), false);
        assert_eq!(blocks.lens(), Some(nested()[0]));
        assert_eq!(
            blocks.sync(MOVED, 1, true, Some((70.0, 110.0))).ask,
            Some(Ask {
                ask: 2,
                point: (70.0, 110.0)
            })
        );
        assert_eq!(blocks.lens(), None);
    }

    #[test]
    fn a_timeout_during_a_press_copies_nothing() {
        let mut blocks = ready();
        let first = blocks.hover_at((110.0, 110.0)).ask.expect("asks");
        blocks.answer(&answer(first, nested(), Some(1)), false);
        let moved = blocks.hover_at((150.0, 150.0)).ask.expect("asks");
        assert_eq!(blocks.click((150.0, 150.0)).copy, None);
        assert_eq!(blocks.timed_out(moved.ask, true), Outcome::default());
    }

    #[test]
    fn a_click_whose_lookup_gives_up_lets_the_pointer_be_asked() {
        let mut blocks = ready();
        let first = blocks.hover_at((110.0, 110.0)).ask.expect("asks");
        assert_eq!(blocks.click((110.0, 110.0)).ask, None);
        assert_eq!(blocks.hover_at((400.0, 300.0)).ask, None);
        assert_eq!(
            blocks.timed_out(first.ask, false),
            Outcome {
                ask: Some(Ask {
                    ask: 2,
                    point: (400.0, 300.0)
                }),
                copy: None
            }
        );
    }

    #[test]
    fn return_copies_nothing_when_the_page_moves_away_from_the_pointer() {
        let mut blocks = ready();
        let first = blocks.hover_at((110.0, 110.0)).ask.expect("asks");
        blocks.answer(&answer(first, nested(), Some(0)), false);
        assert!(blocks.step(true));
        assert_eq!(blocks.sync(MOVED, 1, true, None), Outcome::default());
        assert_eq!(blocks.confirm(), Outcome::default());
    }
}
