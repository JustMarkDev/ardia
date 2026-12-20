#![allow(missing_docs)]

use std::cell::Cell;
use std::marker::PhantomData;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug)]
pub struct MainLoopObserver {
    pub woke: fn(),
    pub waiting: fn(),
}

static OBSERVER: OnceLock<MainLoopObserver> = OnceLock::new();

pub fn observe_main_loop(observer: MainLoopObserver) -> bool {
    OBSERVER.set(observer).is_ok()
}

pub fn main_loop_observed() -> bool {
    OBSERVER.get().is_some()
}

#[inline]
pub fn main_loop_woke() {
    if let Some(observer) = OBSERVER.get() {
        (observer.woke)();
    }
}

#[inline]
pub fn main_loop_waiting() {
    if let Some(observer) = OBSERVER.get() {
        (observer.waiting)();
    }
}

#[derive(Clone, Copy, Default)]
struct Turns {
    depth: u32,
    modal_loops: u32,
    outside_modal: u32,
}

thread_local! {
    static TURNS: Cell<Turns> = const {
        Cell::new(Turns {
            depth: 0,
            modal_loops: 0,
            outside_modal: 0,
        })
    };
}

#[must_use = "a main-loop turn lasts until it is dropped"]
pub struct MainLoopTurn {
    on_this_thread: PhantomData<*const ()>,
}

pub fn main_loop_turn() -> MainLoopTurn {
    let mut turns = TURNS.get();
    turns.depth = turns.depth.saturating_add(1);
    TURNS.set(turns);
    if turns.depth == 1 {
        main_loop_woke();
    }
    MainLoopTurn {
        on_this_thread: PhantomData,
    }
}

impl Drop for MainLoopTurn {
    fn drop(&mut self) {
        let mut turns = TURNS.get();
        let was = turns.depth;
        turns.depth = was.saturating_sub(1);
        TURNS.set(turns);
        if was == 1 {
            main_loop_waiting();
        }
    }
}

pub fn modal_loop_entered() {
    let mut turns = TURNS.get();
    if turns.modal_loops == 0 {
        let current = u32::from(turns.depth > 0);
        turns.outside_modal = turns.depth - current;
        turns.depth = current;
        main_loop_waiting();
        if current == 1 {
            main_loop_woke();
        }
    }
    turns.modal_loops = turns.modal_loops.saturating_add(1);
    TURNS.set(turns);
}

pub fn modal_loop_exited() {
    let mut turns = TURNS.get();
    match turns.modal_loops {
        0 => return,
        1 => {
            let inside = turns.depth;
            turns.depth = turns.outside_modal.saturating_add(inside);
            turns.outside_modal = 0;
            turns.modal_loops = 0;
            TURNS.set(turns);
            if inside == 0 && turns.depth > 0 {
                main_loop_woke();
            }
        }
        _ => {
            turns.modal_loops -= 1;
            TURNS.set(turns);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    static HEARD: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

    fn heard() -> Vec<&'static str> {
        std::mem::take(&mut *HEARD.lock().unwrap())
    }

    #[test]
    fn turns_nest_and_a_native_modal_loop_measures_each_message_it_runs() {
        main_loop_woke();
        main_loop_waiting();
        assert!(observe_main_loop(MainLoopObserver {
            woke: || HEARD.lock().unwrap().push("woke"),
            waiting: || HEARD.lock().unwrap().push("waiting"),
        }));
        assert!(main_loop_observed());
        assert!(!observe_main_loop(MainLoopObserver {
            woke: || {},
            waiting: || {},
        }));

        {
            let _outer = main_loop_turn();
            let _nested = main_loop_turn();
        }
        assert_eq!(heard(), ["woke", "waiting"]);

        {
            let _dispatch = main_loop_turn();
            let _caption_press = main_loop_turn();
            {
                let _enter = main_loop_turn();
                modal_loop_entered();
            }
            assert_eq!(heard(), ["woke", "waiting", "woke", "waiting"]);
            for _ in 0..2 {
                let _resize = main_loop_turn();
                let _nested_paint = main_loop_turn();
            }
            assert_eq!(heard(), ["woke", "waiting", "woke", "waiting"]);
            {
                let _menu = main_loop_turn();
                modal_loop_entered();
                modal_loop_exited();
            }
            assert_eq!(heard(), ["woke", "waiting"]);
            {
                let _exit = main_loop_turn();
                modal_loop_exited();
            }
            assert_eq!(heard(), ["woke"]);
        }
        assert_eq!(heard(), ["waiting"]);

        modal_loop_entered();
        assert_eq!(heard(), ["waiting"]);
        modal_loop_exited();
        modal_loop_exited();
        assert!(heard().is_empty());
        {
            let _after = main_loop_turn();
        }
        assert_eq!(heard(), ["woke", "waiting"]);
    }
}
