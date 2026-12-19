#[cfg(kani)]
use super::{Instant, WindowId};
use std::collections::VecDeque;
use std::time::Duration;
#[cfg(not(kani))]
use std::time::Instant;

#[cfg(not(kani))]
use ardia_state::{BrowserState, WindowId};

pub const OPEN_TIMEOUT: Duration = Duration::from_secs(5);
pub const ENTER_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Turn {
    Record,
    Hold,
    Enter,
    GiveUp(WindowId),
    Refocus,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FullScreenRestore {
    armed: bool,
    queue: VecDeque<WindowId>,
    entering: Option<Instant>,
    turn_since: Option<Instant>,
    focus: Option<WindowId>,
    toggled: bool,
}

#[cfg(not(kani))]
impl gpui::Global for FullScreenRestore {}

#[cfg(not(kani))]
pub fn settle_turn(
    state: &BrowserState,
    me: &WindowId,
    full: bool,
    now: Instant,
    cx: &mut gpui::App,
) -> (Turn, bool) {
    let unarmed = FullScreenRestore::default();
    let restore = cx.try_global::<FullScreenRestore>().unwrap_or(&unarmed);
    let (turn, settled) = restore.settle(
        || (saved_order(state), state.focus_order.first().cloned()),
        |id| state.window(id.as_str()).is_some(),
        me,
        full,
        now,
    );
    let busy = settled.as_ref().unwrap_or(restore).busy();
    if let Some(settled) = settled {
        cx.set_global(settled);
    }
    (turn, busy)
}

#[cfg(not(kani))]
fn saved_order(state: &BrowserState) -> Vec<WindowId> {
    let mut saved: Vec<_> = state
        .window_order
        .iter()
        .filter_map(|id| state.window(id.as_str()))
        .filter(|w| w.kind == ardia_state::windows::WindowKind::Main)
        .filter_map(|w| w.full_screen.map(|stamp| (stamp, w.id.clone())))
        .collect();
    saved.sort_by_key(|(stamp, _)| *stamp);
    saved.into_iter().map(|(_, id)| id).collect()
}

impl FullScreenRestore {
    pub fn armed(&self) -> bool {
        self.armed
    }

    pub fn busy(&self) -> bool {
        !self.queue.is_empty() || self.toggled
    }

    pub fn settle(
        &self,
        saved: impl FnOnce() -> (Vec<WindowId>, Option<WindowId>),
        alive: impl Fn(&WindowId) -> bool,
        me: &WindowId,
        full: bool,
        now: Instant,
    ) -> (Turn, Option<Self>) {
        let mut next = self.clone();
        if !next.armed {
            let (queue, focus) = saved();
            next.arm(queue, focus, now);
        }
        next.retain(alive, now);
        let turn = next.step(me, full, now);
        let changed = next != *self;
        (turn, changed.then_some(next))
    }

    pub fn arm(&mut self, queue: Vec<WindowId>, focus: Option<WindowId>, now: Instant) {
        self.armed = true;
        self.queue = queue.into();
        self.entering = None;
        self.turn_since = Some(now);
        self.focus = focus;
        self.toggled = false;
    }

    pub fn retain(&mut self, alive: impl Fn(&WindowId) -> bool, now: Instant) {
        if self.queue.front().is_some_and(|front| !alive(front)) {
            self.next_turn(now);
        }
        self.queue.retain(|id| alive(id));
        if self.focus.as_ref().is_some_and(|focus| !alive(focus)) {
            self.focus = None;
        }
    }

    fn next_turn(&mut self, now: Instant) {
        self.queue.pop_front();
        self.entering = None;
        self.turn_since = Some(now);
    }

    pub fn step(&mut self, me: &WindowId, full: bool, now: Instant) -> Turn {
        let waited = self
            .turn_since
            .is_some_and(|since| now.saturating_duration_since(since) >= OPEN_TIMEOUT);
        let Some(front) = self.queue.front().cloned() else {
            match &self.focus {
                _ if !self.toggled => {}
                None => self.toggled = false,
                Some(focus) if focus == me => {
                    self.toggled = false;
                    return Turn::Refocus;
                }
                Some(_) if waited => self.toggled = false,
                Some(_) => {}
            }
            return Turn::Record;
        };
        if front == *me && full {
            self.next_turn(now);
            return Turn::Record;
        }
        if self
            .entering
            .is_some_and(|at| now.saturating_duration_since(at) >= ENTER_TIMEOUT)
        {
            self.next_turn(now);
            return Turn::GiveUp(front);
        }
        if front == *me {
            return match self.entering {
                None => {
                    self.entering = Some(now);
                    self.toggled = true;
                    Turn::Enter
                }
                Some(_) => Turn::Hold,
            };
        }
        if self.entering.is_none() && waited {
            self.next_turn(now);
            return Turn::GiveUp(front);
        }
        if self.queue.contains(me) {
            Turn::Hold
        } else {
            Turn::Record
        }
    }
}

#[cfg(any(test, kani))]
fn check_restore(now: Instant, front: WindowId, other: WindowId, flags: u8) {
    let mut restore = FullScreenRestore::default();
    let focus = if flags & 1 == 0 { &front } else { &other };
    restore.arm(vec![front.clone(), other.clone()], Some(focus.clone()), now);
    assert!(restore.armed());
    assert_eq!(restore.step(&front, false, now), Turn::Enter);
    let closed = flags & 2 != 0;
    let observer = if flags & 4 == 0 && !closed {
        &front
    } else {
        &other
    };
    let full = flags & 8 != 0;
    restore.retain(|id| !closed || *id != front, now);
    let result = restore.step(observer, full, now + ENTER_TIMEOUT);
    if !closed {
        if *observer == front && full {
            assert_eq!(result, Turn::Record);
        } else {
            assert_eq!(result, Turn::GiveUp(front.clone()));
        }
    }
    let later = now + ENTER_TIMEOUT + OPEN_TIMEOUT;
    restore.step(&other, true, later);
    let tick = if flags & 16 != 0 && !closed {
        &front
    } else {
        &other
    };
    restore.step(tick, true, later + OPEN_TIMEOUT);
    assert!(!restore.busy());
    let shape = |r: &FullScreenRestore| {
        (
            r.armed,
            r.queue.len(),
            r.entering,
            r.turn_since,
            r.focus.clone(),
            r.toggled,
        )
    };
    let before = shape(&restore);
    let steady = restore.step(tick, true, later + OPEN_TIMEOUT + OPEN_TIMEOUT);
    assert_eq!(steady, Turn::Record);
    assert!(shape(&restore) == before);
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(5)]
fn restore_progress() {
    check_restore(Instant(Duration::ZERO), 1, 2, kani::any::<u8>() & 31);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(name: &str) -> WindowId {
        WindowId::new(name)
    }

    #[test]
    fn other_windows_can_finish_restore_when_the_owner_stops_drawing() {
        for flags in 0..32 {
            check_restore(Instant::now(), id("front"), id("other"), flags);
        }
    }

    #[test]
    fn settling_writes_the_restore_only_when_a_turn_moves() {
        let now = Instant::now();
        let saved = || (vec![id("old"), id("new")], Some(id("new")));
        let alive = |_: &WindowId| true;
        let unarmed = FullScreenRestore::default();
        let (turn, armed) = unarmed.settle(saved, alive, &id("new"), false, now);
        assert_eq!(turn, Turn::Hold);
        let armed = armed.expect("arming is a change");
        let (turn, held) = armed.settle(saved, alive, &id("new"), false, now);
        assert_eq!((turn, held), (Turn::Hold, None));
        let (turn, entering) = armed.settle(saved, alive, &id("old"), false, now);
        assert_eq!(turn, Turn::Enter);
        let entering = entering.expect("entering is a change");
        let (turn, waiting) = entering.settle(saved, alive, &id("old"), false, now);
        assert_eq!((turn, waiting), (Turn::Hold, None));
        let mut done = entering;
        for (me, full) in [("old", true), ("new", false), ("new", true), ("new", true)] {
            if let (_, Some(next)) = done.settle(saved, alive, &id(me), full, now) {
                done = next;
            }
        }
        assert!(!done.busy());
        for me in ["old", "new"] {
            assert_eq!(
                done.settle(saved, alive, &id(me), true, now),
                (Turn::Record, None),
                "a settled restore is left unwritten on every later render"
            );
        }
    }

    #[test]
    fn windows_go_full_screen_one_at_a_time_oldest_first_then_focus_returns() {
        let now = Instant::now();
        let mut restore = FullScreenRestore::default();
        restore.arm(vec![id("old"), id("new")], Some(id("new")), now);
        assert_eq!(restore.step(&id("new"), false, now), Turn::Hold);
        assert_eq!(restore.step(&id("old"), false, now), Turn::Enter);
        assert_eq!(restore.step(&id("old"), false, now), Turn::Hold);
        assert_eq!(restore.step(&id("new"), false, now), Turn::Hold);
        assert_eq!(restore.step(&id("old"), true, now), Turn::Record);
        assert_eq!(restore.step(&id("new"), false, now), Turn::Enter);
        assert_eq!(restore.step(&id("new"), true, now), Turn::Record);
        assert_eq!(restore.step(&id("old"), true, now), Turn::Record);
        assert_eq!(restore.step(&id("new"), true, now), Turn::Refocus);
        assert_eq!(restore.step(&id("new"), true, now), Turn::Record);
    }

    #[test]
    fn closing_the_window_mid_turn_hands_the_turn_on_and_lets_go() {
        let now = Instant::now();
        let mut restore = FullScreenRestore::default();
        restore.arm(vec![id("old"), id("new")], Some(id("old")), now);
        assert_eq!(restore.step(&id("old"), false, now), Turn::Enter);
        restore.retain(|w| *w != id("old"), now);
        assert_eq!(restore.step(&id("new"), false, now), Turn::Enter);
        assert_eq!(restore.step(&id("new"), true, now), Turn::Record);
        assert_eq!(restore.step(&id("new"), true, now), Turn::Record);
        assert!(!restore.busy());
    }

    #[test]
    fn a_window_that_never_enters_or_never_opens_is_given_up() {
        let now = Instant::now();
        let mut restore = FullScreenRestore::default();
        restore.arm(vec![id("stuck"), id("gone"), id("other")], None, now);
        assert_eq!(restore.step(&id("stuck"), false, now), Turn::Enter);
        let later = now + ENTER_TIMEOUT;
        assert_eq!(
            restore.step(&id("stuck"), false, later),
            Turn::GiveUp(id("stuck"))
        );
        let much_later = later + OPEN_TIMEOUT;
        assert_eq!(
            restore.step(&id("other"), false, much_later),
            Turn::GiveUp(id("gone"))
        );
        assert_eq!(restore.step(&id("other"), false, much_later), Turn::Enter);
    }
}
