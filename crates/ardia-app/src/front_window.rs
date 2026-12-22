use std::collections::HashMap;
use std::hash::Hash;

use gpui::App;

use crate::coordinator::AppCoordinator;

pub(crate) struct FrontWindows<Id> {
    natives: HashMap<Id, u64>,
    front: Option<Id>,
}

impl<Id> Default for FrontWindows<Id> {
    fn default() -> Self {
        Self {
            natives: HashMap::new(),
            front: None,
        }
    }
}

impl<Id: Copy + Eq + Hash> FrontWindows<Id> {
    fn is_front(&self, window: Id) -> bool {
        self.front == Some(window) && self.natives.contains_key(&window)
    }

    pub(crate) fn came_forward(&mut self, window: Id, native: u64) {
        self.natives.insert(window, native);
        self.front = Some(window);
    }

    fn closed(&mut self, window: Id) -> Option<u64> {
        self.natives.remove(&window)
    }

    pub(crate) fn front(&self) -> Option<u64> {
        self.natives.get(&self.front?).copied()
    }
}

impl AppCoordinator {
    pub(crate) fn follow_front_window(&self, cx: &mut App) {
        let Some(active) = cx.active_window() else {
            return;
        };
        let window = active.window_id();
        if self.front_windows.lock().is_front(window) {
            return;
        }
        let native = active
            .update(cx, |_, window, _| {
                crate::mouse_shortcuts::native_number_of(window)
            })
            .ok()
            .flatten()
            .and_then(|native| u64::try_from(native).ok());
        if let Some(native) = native {
            self.front_windows.lock().came_forward(window, native);
        }
    }

    pub(crate) fn front_window_closed(&self, window: gpui::WindowId) {
        let native = self.front_windows.lock().closed(window);
        if let (Some(native), Some(engine)) = (native, self.engine()) {
            engine.app_window_closed(native);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, Debug)]
    enum Event {
        Forward(u8),
        Closed(u8),
    }

    fn play(events: &[Event]) {
        let mut windows = FrontWindows::default();
        let mut open: Vec<u8> = Vec::new();
        let mut front = None;
        for event in events {
            match *event {
                Event::Forward(window) => {
                    windows.came_forward(window, 100 + u64::from(window));
                    if !open.contains(&window) {
                        open.push(window);
                    }
                    front = Some(window);
                }
                Event::Closed(window) => {
                    let known = open.contains(&window);
                    let native = windows.closed(window);
                    assert_eq!(
                        native,
                        known.then_some(100 + u64::from(window)),
                        "{events:?}"
                    );
                    open.retain(|other| *other != window);
                    front = front.filter(|other| *other != window);
                }
            }
            assert_eq!(
                windows.front(),
                front.map(|window| 100 + u64::from(window)),
                "{events:?}"
            );
        }
    }

    #[test]
    fn a_closed_window_is_never_the_front_one_and_is_reported_closed_once() {
        let events = [
            Event::Forward(1),
            Event::Forward(2),
            Event::Closed(1),
            Event::Closed(2),
        ];
        for length in 0..=6u32 {
            for run in 0..events.len().pow(length) {
                let mut rest = run;
                let trace: Vec<Event> = (0..length)
                    .map(|_| {
                        let event = events[rest % events.len()];
                        rest /= events.len();
                        event
                    })
                    .collect();
                play(&trace);
            }
        }
    }
}
