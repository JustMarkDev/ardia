#[cfg(all(not(kani), target_os = "macos"))]
#[path = "acted_full_screen/macos.rs"]
mod platform;
#[cfg(all(not(kani), not(target_os = "macos")))]
#[path = "acted_full_screen/other.rs"]
mod platform;

#[cfg(not(kani))]
pub use platform::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    fn overlap(self, other: Rect) -> f64 {
        let w = (self.x + self.w).min(other.x + other.w) - self.x.max(other.x);
        let h = (self.y + self.h).min(other.y + other.h) - self.y.max(other.y);
        if w > 0.0 && h > 0.0 { w * h } else { 0.0 }
    }
}

pub fn on_screen(frame: Rect, screens: &[Rect], target: usize, visible: Rect) -> Rect {
    let w = frame.w.min(visible.w);
    let h = frame.h.min(visible.h);
    let mine = screens
        .get(target)
        .map_or(0.0, |screen| frame.overlap(*screen));
    let holds_most = mine > 0.0
        && screens
            .iter()
            .enumerate()
            .all(|(index, screen)| index == target || frame.overlap(*screen) <= mine);
    if holds_most {
        Rect {
            x: frame
                .x
                .clamp(visible.x, (visible.x + visible.w - w).max(visible.x)),
            y: frame
                .y
                .clamp(visible.y, (visible.y + visible.h - h).max(visible.y)),
            w,
            h,
        }
    } else {
        Rect {
            x: (visible.x + (visible.w - w) / 2.0).round(),
            y: (visible.y + (visible.h - h) / 2.0).round(),
            w,
            h,
        }
    }
}

#[cfg(not(kani))]
pub use ardia_webkit::media::plausible_object;

#[cfg(not(kani))]
type WindowMap<T> = std::collections::HashMap<usize, T>;
#[cfg(kani)]
use super::WindowMap;

pub struct WindowBook<Frame, Token> {
    restore: WindowMap<Frame>,
    transitions: WindowMap<std::rc::Rc<std::cell::Cell<u64>>>,
    watchers: WindowMap<Vec<Token>>,
    opened: WindowMap<u64>,
    next_ticket: u64,
}

impl<Frame, Token> Default for WindowBook<Frame, Token> {
    fn default() -> Self {
        Self {
            restore: Default::default(),
            transitions: Default::default(),
            watchers: Default::default(),
            opened: Default::default(),
            next_ticket: 0,
        }
    }
}

impl<Frame, Token> WindowBook<Frame, Token> {
    pub fn count_of(&mut self, key: usize) -> std::rc::Rc<std::cell::Cell<u64>> {
        self.transitions.entry(key).or_default().clone()
    }

    pub fn watched(&self, key: usize) -> bool {
        self.watchers.contains_key(&key)
    }

    pub fn watch(&mut self, key: usize, tokens: Vec<Token>) {
        self.watchers.insert(key, tokens);
    }

    pub fn save_restore(&mut self, key: usize, frame: Frame) {
        self.restore.entry(key).or_insert(frame);
    }

    pub fn take_restore(&mut self, key: usize) -> Option<Frame> {
        self.restore.remove(&key)
    }

    pub fn ticket(&mut self, key: usize) -> u64 {
        let next = &mut self.next_ticket;
        *self.opened.entry(key).or_insert_with(|| {
            *next += 1;
            *next
        })
    }

    pub fn still_open(&self, key: usize, ticket: u64) -> bool {
        self.opened.get(&key) == Some(&ticket)
    }

    pub fn forget(&mut self, key: usize) -> Vec<Token> {
        self.opened.remove(&key);
        self.restore.remove(&key);
        self.transitions.remove(&key);
        self.watchers.remove(&key).unwrap_or_default()
    }
}

pub fn joined_behavior(behavior: usize) -> usize {
    const MOVE_TO_ACTIVE_SPACE: usize = 1 << 1;
    const FULL_SCREEN_PRIMARY: usize = 1 << 7;
    const FULL_SCREEN_AUXILIARY: usize = 1 << 8;
    const FULL_SCREEN_NONE: usize = 1 << 9;
    (behavior & !(FULL_SCREEN_PRIMARY | FULL_SCREEN_NONE))
        | MOVE_TO_ACTIVE_SPACE
        | FULL_SCREEN_AUXILIARY
}

#[cfg(any(test, kani))]
fn check_window_lifetime(reenter: bool, closed: bool) {
    let mut book = WindowBook::<u8, u8>::default();
    let first = book.ticket(1);
    book.watch(1, vec![8]);
    book.count_of(1).set(2);
    book.save_restore(1, 7);
    if reenter {
        book.save_restore(1, 9);
    }
    if closed {
        assert_eq!(book.forget(1), [8]);
    }
    assert_eq!(book.watched(1), !closed);
    assert_eq!(book.count_of(1).get(), if closed { 0 } else { 2 });
    let next = book.ticket(1);
    assert_eq!(book.still_open(1, first), !closed);
    assert!(book.still_open(1, next));
    assert_eq!(book.take_restore(1), (!closed).then_some(7));
    assert!(book.take_restore(1).is_none());
}

#[cfg(kani)]
#[kani::proof]
fn window_lifetime() {
    check_window_lifetime(kani::any(), kani::any());
}

#[test]
fn reentry_preserves_only_the_original_live_frame() {
    for reenter in [false, true] {
        for closed in [false, true] {
            check_window_lifetime(reenter, closed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_engine::NativeWindowHandle;

    #[test]
    fn a_window_moved_to_its_saved_display_is_centred_there_like_the_old_app() {
        let left = Rect {
            x: 0.0,
            y: 0.0,
            w: 1512.0,
            h: 982.0,
        };
        let right = Rect {
            x: 1512.0,
            y: 0.0,
            w: 2560.0,
            h: 1440.0,
        };
        let visible = Rect {
            x: 1512.0,
            y: 0.0,
            w: 2560.0,
            h: 1415.0,
        };
        let window = Rect {
            x: 100.0,
            y: 50.0,
            w: 1200.0,
            h: 800.0,
        };
        let placed = on_screen(window, &[left, right], 1, visible);
        assert_eq!(
            placed,
            Rect {
                x: 2192.0,
                y: 308.0,
                w: 1200.0,
                h: 800.0
            }
        );
        let mostly_there = Rect {
            x: 1400.0,
            y: 900.0,
            w: 1200.0,
            h: 800.0,
        };
        let kept = on_screen(mostly_there, &[left, right], 1, visible);
        assert_eq!(
            kept,
            Rect {
                x: 1512.0,
                y: 615.0,
                w: 1200.0,
                h: 800.0
            }
        );
    }

    #[test]
    fn handles_that_cant_be_windows_are_never_messaged() {
        let fake = |address: usize| NativeWindowHandle(address as *mut std::ffi::c_void);
        assert!(!plausible_object(fake(0)));
        assert!(!plausible_object(fake((5 << 4) | 0x2)));
        assert!(!plausible_object(fake(0x1008)));
        assert!(plausible_object(fake(0x6000_1234_5670)));
        for address in [0, (1 << 4) | 0x2, (9 << 4) | 0x2] {
            join_full_screen_spaces(fake(address));
            act(fake(address), true);
            move_to_display(fake(address), "UUID".into());
            assert_eq!(transitions(fake(address)), 0);
        }
    }

    #[test]
    fn a_closed_windows_address_starts_fresh_for_the_next_window() {
        let mut book: WindowBook<u8, &'static str> = WindowBook::default();
        let count = book.count_of(0x6000);
        count.set(3);
        book.watch(0x6000, vec!["enter", "exit", "close"]);
        book.save_restore(0x6000, 7);
        assert!(book.watched(0x6000));
        assert_eq!(book.forget(0x6000), vec!["enter", "exit", "close"]);
        assert!(!book.watched(0x6000));
        assert_eq!(book.count_of(0x6000).get(), 0);
        assert_eq!(book.take_restore(0x6000), None);
    }

    #[test]
    fn an_action_queued_before_its_window_closed_is_dropped() {
        let mut book: WindowBook<u8, &'static str> = WindowBook::default();
        book.watch(0x6000, vec!["close"]);
        let ticket = book.ticket(0x6000);
        assert!(book.still_open(0x6000, ticket));
        book.forget(0x6000);
        assert!(!book.still_open(0x6000, ticket));
        let next = book.ticket(0x6000);
        assert!(book.still_open(0x6000, next));
    }

    #[test]
    fn closed_windows_leave_no_ticket_behind() {
        let mut book: WindowBook<u8, &'static str> = WindowBook::default();
        let mut stale = Vec::new();
        for window in 0..1_000usize {
            let key = 0x6000 + (window % 4) * 0x10;
            book.watch(key, vec!["close"]);
            stale.push((key, book.ticket(key)));
            book.forget(key);
        }
        assert!(
            book.opened.is_empty(),
            "every closed window's ticket is gone"
        );
        let reused = book.ticket(0x6000);
        assert!(
            stale
                .iter()
                .all(|(key, ticket)| !book.still_open(*key, *ticket)),
            "no earlier window's queued action runs on the window now at its address"
        );
        assert!(book.still_open(0x6000, reused));
    }

    #[test]
    fn a_frame_wider_than_a_fractional_screen_is_placed_without_panicking() {
        let visible = Rect {
            x: 0.1,
            y: 0.1,
            w: 0.7,
            h: 0.7,
        };
        let frame = Rect {
            x: 0.1,
            y: 0.1,
            w: 5.0,
            h: 5.0,
        };
        let placed = on_screen(frame, &[visible], 0, visible);
        assert!((placed.w - 0.7).abs() < 1e-9 && (placed.h - 0.7).abs() < 1e-9);
        assert!((placed.x - 0.1).abs() < 1e-9 && (placed.y - 0.1).abs() < 1e-9);
    }

    #[test]
    fn little_ardia_joins_full_screen_spaces_and_never_leads_one() {
        assert_eq!(
            joined_behavior((1 << 7) | (1 << 9) | 1),
            1 | (1 << 1) | (1 << 8)
        );
    }
}
