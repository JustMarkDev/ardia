use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, Hash};

use ardia_state::WindowId;
use gpui::App;

pub(crate) fn owns(key: &str, window: &str) -> bool {
    key.strip_prefix(window)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(':'))
}

pub(crate) fn owns_after(key: &str, prefix: &str, window: &str) -> bool {
    key.strip_prefix(prefix)
        .is_some_and(|rest| owns(rest, window))
}

pub(crate) trait WindowKey {
    fn owned_by(&self, window: &str) -> bool;
}

impl WindowKey for String {
    fn owned_by(&self, window: &str) -> bool {
        owns(self, window)
    }
}

impl WindowKey for WindowId {
    fn owned_by(&self, window: &str) -> bool {
        self.as_str() == window
    }
}

impl<A: WindowKey, B> WindowKey for (A, B) {
    fn owned_by(&self, window: &str) -> bool {
        self.0.owned_by(window)
    }
}

impl<A: WindowKey, B, C> WindowKey for (A, B, C) {
    fn owned_by(&self, window: &str) -> bool {
        self.0.owned_by(window)
    }
}

pub(crate) trait WindowOwned {
    type Item;
    fn drop_owned(&mut self, owned: impl Fn(&Self::Item) -> bool);
    #[cfg(test)]
    fn count_owned(&self, owned: impl Fn(&Self::Item) -> bool) -> usize;
}

impl<K: Eq + Hash, V, S: BuildHasher> WindowOwned for HashMap<K, V, S> {
    type Item = K;
    fn drop_owned(&mut self, owned: impl Fn(&K) -> bool) {
        self.retain(|key, _| !owned(key));
    }
    #[cfg(test)]
    fn count_owned(&self, owned: impl Fn(&K) -> bool) -> usize {
        self.keys().filter(|key| owned(key)).count()
    }
}

impl<K: Eq + Hash, S: BuildHasher> WindowOwned for HashSet<K, S> {
    type Item = K;
    fn drop_owned(&mut self, owned: impl Fn(&K) -> bool) {
        self.retain(|key| !owned(key));
    }
    #[cfg(test)]
    fn count_owned(&self, owned: impl Fn(&K) -> bool) -> usize {
        self.iter().filter(|key| owned(key)).count()
    }
}

impl<T> WindowOwned for Vec<T> {
    type Item = T;
    fn drop_owned(&mut self, owned: impl Fn(&T) -> bool) {
        self.retain(|item| !owned(item));
    }
    #[cfg(test)]
    fn count_owned(&self, owned: impl Fn(&T) -> bool) -> usize {
        self.iter().filter(|item| owned(item)).count()
    }
}

pub(crate) fn forget_in<T: WindowOwned<Item: WindowKey>>(state: &mut T, window: &str) {
    state.drop_owned(|item| item.owned_by(window));
}

#[cfg(test)]
pub(crate) fn kept_in<T: WindowOwned<Item: WindowKey>>(state: &T, window: &str) -> usize {
    state.count_owned(|item| item.owned_by(window))
}

#[derive(Clone, Copy)]
pub(crate) struct Registered {
    pub(crate) forget: fn(&str),
    #[cfg(test)]
    pub(crate) name: &'static str,
    #[cfg(test)]
    pub(crate) kept: fn(&str) -> usize,
}

thread_local! {
    static REGISTERED: RefCell<Vec<Registered>> = const { RefCell::new(Vec::new()) };
}

pub(crate) fn register(state: Registered) {
    let _ = REGISTERED.try_with(|all| all.borrow_mut().push(state));
}

fn registered() -> Vec<Registered> {
    REGISTERED
        .try_with(|all| all.borrow().clone())
        .unwrap_or_default()
}

pub(crate) fn forget_registered(window: &str) {
    for state in registered() {
        (state.forget)(window);
    }
}

#[cfg(test)]
pub(crate) fn kept_registered(window: &str) -> Vec<(&'static str, usize)> {
    registered()
        .into_iter()
        .map(|state| (state.name, (state.kept)(window)))
        .collect()
}

#[cfg(test)]
pub(crate) fn kept_named(window: &str, name: &str) -> usize {
    kept_registered(window)
        .into_iter()
        .filter(|(registered, _)| registered.ends_with(name))
        .map(|(_, count)| count)
        .sum()
}

macro_rules! window_state {
    (@owned $item:ident, $window:ident) => {
        $crate::window::forget::WindowKey::owned_by($item, $window)
    };
    (@owned $item:ident, $window:ident, $owned:expr) => {
        ($owned)($item, $window)
    };
    ($($(#[$attr:meta])* $vis:vis static $name:ident: $ty:ty $(where $owned:expr)?;)+) => {
        thread_local! {
            $($(#[$attr])* $vis static $name: std::cell::RefCell<$ty> = {
                $crate::window::forget::register($crate::window::forget::Registered {
                    forget: |window| {
                        $name.with_borrow_mut(|state| {
                            $crate::window::forget::WindowOwned::drop_owned(state, |item| {
                                $crate::window::forget::window_state!(@owned item, window $(, $owned)?)
                            })
                        })
                    },
                    #[cfg(test)]
                    name: concat!(module_path!(), "::", stringify!($name)),
                    #[cfg(test)]
                    kept: |window| {
                        $name.with_borrow(|state| {
                            $crate::window::forget::WindowOwned::count_owned(state, |item| {
                                $crate::window::forget::window_state!(@owned item, window $(, $owned)?)
                            })
                        })
                    },
                });
                std::cell::RefCell::new(Default::default())
            };)+
        }
    };
}

pub(crate) use window_state;

pub(crate) fn forget_closed_tabs(window: &str, state: &ardia_state::BrowserState) {
    crate::sidebar::tab_badge_motion::retain_tabs(window, |id| state.tab(id.as_str()).is_some());
    crate::primitives::virtual_list::forget_closed_tab_lists(window, |tab| {
        state.tab(tab).is_some()
    });
}

pub fn forget_window(window: &WindowId, cx: &mut App) {
    let key = window.as_str();
    if let Some(handle) = crate::window::WindowRegistry::get(window, cx) {
        let gpui_window = gpui::AnyWindowHandle::from(handle).window_id();
        crate::sidebar::group_list::motion::forget_window(gpui_window, cx);
        crate::primitives::hover_fill::forget_window(gpui_window);
        crate::content::pane_drag::forget_window(gpui_window, cx);
        crate::popovers::context_menu::forget_focus_back(gpui_window);
    }
    forget_registered(key);
    crate::sidebar::tab_strip::forget_window(window);
    crate::sidebar::tab_switcher::forget_window(key);
    crate::sidebar::search_tabs::close(key);
    crate::sidebar::dock_drag::forget_window(key);
    crate::sidebar::strip_drag::forget_window(window);
    crate::sidebar::folders::forget_window(window);
    crate::primitives::virtual_list::forget_window(key);
    crate::onboarding::tour::window_closed(window, cx);
    crate::bookmarks_bar::forget_window(window, cx);
    crate::chrome_slots::forget_window_views(key);
    if cx.has_global::<crate::omnibox::key_loss::BarKeyLoss>() {
        cx.global_mut::<crate::omnibox::key_loss::BarKeyLoss>()
            .forget(window);
    }
}

#[cfg(test)]
pub(crate) fn kept_for(window: &WindowId, cx: &App) -> Vec<(&'static str, usize)> {
    let key = window.as_str();
    [
        kept_registered(key),
        crate::sidebar::tab_switcher::kept_for(key),
        crate::sidebar::dock_drag::kept_for(key),
        crate::sidebar::strip_drag::kept_for(window),
        crate::sidebar::folders::kept_for(window),
        crate::primitives::virtual_list::kept_for(key),
        crate::bookmarks_bar::kept_for(window, cx),
        crate::chrome_slots::kept_window_views(key),
    ]
    .into_iter()
    .flatten()
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_owns_its_own_keys_and_no_one_elses() {
        assert!(owns("w1", "w1"));
        assert!(owns("w1:profile", "w1"));
        assert!(!owns("w10", "w1"));
        assert!(!owns("w10:profile", "w1"));
        assert!(!owns("x:w1", "w1"));
        assert!(owns_after("edge-top:w1:p", "edge-top:", "w1"));
        assert!(!owns_after("edge-top:w12:p", "edge-top:", "w1"));
        let mut map: HashMap<String, u8> = [("w1", 1), ("w1:a", 2), ("w10", 3), ("w2:w1", 4)]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect();
        map.drop_owned(|key| key.owned_by("w1"));
        assert_eq!(map.count_owned(|key| key.owned_by("w1")), 0);
        assert_eq!(map.len(), 2);
        let mut pairs: HashMap<(String, u8), u8> =
            [(("w1:a".to_owned(), 1), 1), (("w10".to_owned(), 2), 2)]
                .into_iter()
                .collect();
        pairs.drop_owned(|key| key.owned_by("w1"));
        assert_eq!(pairs.len(), 1);
    }

    crate::window::forget::window_state! {
        static KEYED: HashMap<String, u8>;
        static PAIRS: HashSet<(String, u8)>;
        static PREFIXED: Vec<String> where |key: &String, window: &str| owns_after(key, "side:", window);
    }

    #[test]
    fn the_registry_forgets_only_the_closed_window_in_every_declared_map() {
        KEYED.with_borrow_mut(|map| {
            map.extend([
                ("w1".to_owned(), 1),
                ("w1:a".to_owned(), 2),
                ("w10".to_owned(), 3),
            ])
        });
        PAIRS.with_borrow_mut(|set| set.extend([("w1".to_owned(), 1), ("w2".to_owned(), 2)]));
        PREFIXED.with_borrow_mut(|list| {
            list.extend(["side:w1".to_owned(), "side:w2".to_owned(), "w1".to_owned()])
        });
        assert_eq!(kept_named("w1", "::KEYED"), 2);
        assert_eq!(kept_named("w1", "::PAIRS"), 1);
        assert_eq!(kept_named("w1", "::PREFIXED"), 1);
        forget_registered("w1");
        assert_eq!(kept_named("w1", "::KEYED"), 0);
        assert_eq!(kept_named("w1", "::PAIRS"), 0);
        assert_eq!(kept_named("w1", "::PREFIXED"), 0);
        assert_eq!(KEYED.with_borrow(HashMap::len), 1);
        assert_eq!(kept_named("w2", "::PAIRS"), 1);
        assert_eq!(
            PREFIXED.with_borrow(Clone::clone),
            vec!["side:w2".to_owned(), "w1".to_owned()]
        );
    }
}
