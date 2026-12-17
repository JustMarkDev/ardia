use std::collections::HashMap;
use std::hash::Hash;

use crate::{HostCapabilities, OsKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageAirspace {
    Embedded,
    Shaped,
    ShapedWithPressHook,
}

impl PageAirspace {
    pub const fn for_os(os: OsKind) -> Self {
        if !HostCapabilities::for_os(os).needs_page_holes() {
            Self::Embedded
        } else if os.is_windows() {
            Self::ShapedWithPressHook
        } else {
            Self::Shaped
        }
    }

    pub const fn needs_holes(self) -> bool {
        !matches!(self, Self::Embedded)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PopupState {
    pub command_bar: bool,
    pub extension: bool,
    pub popover: bool,
    pub overlay: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dismissal {
    CommandBar,
    Extension,
    Popover,
    Overlay(u64),
    Pass,
}

pub trait PopupPolicy: Send + Sync {
    fn os(&self) -> OsKind;

    fn native_menus(&self) -> bool {
        HostCapabilities::for_os(self.os()).native_popup_menus()
    }

    fn native_popovers(&self) -> bool;

    fn airspace(&self) -> PageAirspace {
        PageAirspace::for_os(self.os())
    }

    fn escape(&self, state: PopupState) -> Dismissal {
        if state.command_bar {
            Dismissal::CommandBar
        } else if state.extension {
            Dismissal::Extension
        } else if state.popover {
            Dismissal::Popover
        } else if let Some(generation) = state.overlay {
            Dismissal::Overlay(generation)
        } else {
            Dismissal::Pass
        }
    }
}

#[derive(Default)]
pub struct MenuTracking {
    roots: Vec<usize>,
}

impl MenuTracking {
    pub fn active(&self) -> bool {
        !self.roots.is_empty()
    }

    pub fn begin(&mut self, root: usize) {
        self.roots.push(root);
    }

    pub fn end(&mut self, root: usize) -> bool {
        let Some(index) = self.roots.iter().rposition(|open| *open == root) else {
            return false;
        };
        self.roots.remove(index);
        !self.active()
    }
}

pub struct PressClaims<K, W>(HashMap<K, (isize, W)>);

impl<K: Eq + Hash, W: Eq> Default for PressClaims<K, W> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

impl<K: Eq + Hash, W: Eq> PressClaims<K, W> {
    pub fn begin(&mut self, key: K, held: Option<(isize, W)>) -> Option<isize> {
        let Some((owner, window)) = held else {
            self.0.remove(&key);
            return None;
        };
        self.0.insert(key, (owner, window));
        Some(owner)
    }

    pub fn held(&self, key: K, owner: Option<isize>) -> Option<isize> {
        owner.filter(|owner| self.0.get(&key).is_some_and(|(held, _)| held == owner))
    }

    pub fn end(&mut self, key: K, owner: Option<isize>) -> Option<isize> {
        let (held, _) = self.0.remove(&key)?;
        owner.filter(|owner| *owner == held)
    }

    pub fn cancel(&mut self, key: K) -> bool {
        self.0.remove(&key).is_some()
    }

    pub fn forget(&mut self, window: &W) {
        self.0.retain(|_, (_, held)| held != window);
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}
