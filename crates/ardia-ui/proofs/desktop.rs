use super::WindowId;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Instant(Duration);

impl Instant {
    fn saturating_duration_since(self, earlier: Self) -> Duration {
        self.0.saturating_sub(earlier.0)
    }
}

impl std::ops::Add<Duration> for Instant {
    type Output = Self;
    fn add(self, delta: Duration) -> Self {
        Self(self.0 + delta)
    }
}

#[path = "../../ardia-app/src/close_warnings/membership.rs"]
mod membership;

#[path = "../src/window/full_screen_restore.rs"]
mod full_screen_restore;

#[path = "../src/window/viewport_focus.rs"]
mod viewport_focus;

#[path = "../src/sidebar/drag/pane_order.rs"]
mod pane_order;

#[path = "../src/sidebar/drag/window_tables.rs"]
mod window_tables;

#[path = "../../ardia-app/src/acted_full_screen.rs"]
mod acted_full_screen;

struct WindowMap<T>(Option<T>);

impl<T> Default for WindowMap<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<T> WindowMap<T> {
    fn entry(&mut self, key: usize) -> &mut Self {
        assert_eq!(key, 1);
        self
    }

    fn get(&self, key: &usize) -> Option<&T> {
        assert_eq!(*key, 1);
        self.0.as_ref()
    }

    fn remove(&mut self, key: &usize) -> Option<T> {
        self.entry(*key).0.take()
    }

    fn contains_key(&self, key: &usize) -> bool {
        self.get(key).is_some()
    }

    fn insert(&mut self, key: usize, value: T) -> Option<T> {
        self.entry(key).0.replace(value)
    }

    fn or_insert(&mut self, value: T) -> &mut T {
        self.0.get_or_insert(value)
    }

    fn or_insert_with(&mut self, f: impl FnOnce() -> T) -> &mut T {
        self.0.get_or_insert_with(f)
    }

    fn or_default(&mut self) -> &mut T
    where
        T: Default,
    {
        self.0.get_or_insert_default()
    }
}

#[path = "../../ardia-engine/src/events/loss.rs"]
mod loss;

#[path = "../../ardia-app/src/plugins/v3/bridge_pending.rs"]
mod bridge_pending;
