use std::cell::Cell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::{Arc, Weak};

use ardia_state::settings::Settings;
use ardia_state::{ProfileId, TabId};
use ardia_theme::layout::sidebar;
use gpui::{Bounds, Pixels, Point};

use super::list_motion::{self, PlaceShot};
use super::{PageSnapKey, paint_log};
use crate::chrome_slots::SlotId;
use crate::window::forget::owns;

pub(super) const KEPT_AT_REST: usize = 2;

#[derive(Clone, Debug)]
pub(super) struct RestMark {
    look: u64,
    settings: Weak<Settings>,
}

impl PartialEq for RestMark {
    fn eq(&self, other: &Self) -> bool {
        self.look == other.look && self.settings.ptr_eq(&other.settings)
    }
}

impl Eq for RestMark {}

impl RestMark {
    pub(super) fn now(settings: &Arc<Settings>, favicons: u64, selection: &[TabId]) -> Self {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        crate::i18n::active().hash(&mut hasher);
        crate::chrome_slots::revision(SlotId::SidebarTabRow).hash(&mut hasher);
        crate::chrome_slots::revision(SlotId::SidebarGroupRow).hash(&mut hasher);
        sidebar::row_height().to_bits().hash(&mut hasher);
        sidebar::row_gap().to_bits().hash(&mut hasher);
        favicons.hash(&mut hasher);
        selection.hash(&mut hasher);
        Self {
            look: hasher.finish(),
            settings: Arc::downgrade(settings),
        }
    }
}

pub(super) struct CachedPageSnapshot {
    pub(super) key: PageSnapKey,
    pub(super) profile: ProfileId,
    pub(super) settled: bool,
    pub(super) scale: u32,
    pub(super) epoch: (u64, u64),
    pub(super) snapshot: Rc<gpui::SceneSnapshot>,
    pub(super) scroll_bounds: Bounds<Pixels>,
    pub(super) scroll_child_bounds: Rc<Vec<Bounds<Pixels>>>,
    pub(super) debug_bounds: Rc<Vec<(String, Bounds<Pixels>)>>,
    pub(super) painted_log: Rc<Vec<paint_log::Painted>>,
    pub(super) origin: Point<Pixels>,
}

struct Stamped<T> {
    stamp: u64,
    places: Rc<Vec<PlaceShot>>,
    entry: T,
}

pub(super) trait Retained {
    fn profile(&self) -> &ProfileId;
    fn settled(&self) -> bool;
}

impl Retained for CachedPageSnapshot {
    fn profile(&self) -> &ProfileId {
        &self.profile
    }

    fn settled(&self) -> bool {
        self.settled
    }
}

crate::window::forget::window_state! {
    static PAGE_SNAPSHOTS: HashMap<String, Stamped<CachedPageSnapshot>>;
    static STAGED_PLACES: HashMap<String, Vec<PlaceShot>>;
}

thread_local! {
    static STAMP: Cell<u64> = const { Cell::new(0) };
}

fn next_stamp() -> u64 {
    STAMP.with(|stamp| {
        stamp.set(stamp.get().wrapping_add(1));
        stamp.get()
    })
}

pub(super) fn stage_places(slot: &str, places: Vec<PlaceShot>) {
    STAGED_PLACES.with_borrow_mut(|staged| staged.insert(slot.to_owned(), places));
}

pub(super) fn keep(slot: String, entry: CachedPageSnapshot) {
    let places = STAGED_PLACES.with_borrow_mut(|staged| staged.remove(&slot));
    PAGE_SNAPSHOTS.with_borrow_mut(|map| insert(map, slot, places.unwrap_or_default(), entry));
}

pub(super) fn replay_places(slot: &str, moved: Point<Pixels>) {
    let window = slot.split(':').next().unwrap_or("");
    let moved = gpui::point(f32::from(moved.x), f32::from(moved.y));
    let places =
        PAGE_SNAPSHOTS.with_borrow(|map| map.get(slot).map(|kept| Rc::clone(&kept.places)));
    if let Some(places) = places {
        list_motion::replay_places(window, &places, moved);
    }
}

pub(super) fn cached<R>(
    slot: &str,
    read: impl FnOnce(&CachedPageSnapshot) -> Option<R>,
) -> Option<R> {
    PAGE_SNAPSHOTS.with_borrow(|map| map.get(slot).and_then(|kept| read(&kept.entry)))
}

pub(super) fn drop_slot(slot: &str) {
    STAGED_PLACES.with_borrow_mut(|staged| staged.remove(slot));
    PAGE_SNAPSHOTS.with_borrow_mut(|map| map.remove(slot));
}

pub(super) fn rest(window: &str, current: &ProfileId, order: &[ProfileId]) {
    PAGE_SNAPSHOTS.with_borrow_mut(|map| keep_at_rest(map, window, current, order));
}

fn insert<T>(
    map: &mut HashMap<String, Stamped<T>>,
    slot: String,
    places: Vec<PlaceShot>,
    entry: T,
) {
    map.insert(
        slot,
        Stamped {
            stamp: next_stamp(),
            places: Rc::new(places),
            entry,
        },
    );
}

fn keep_at_rest<T: Retained>(
    map: &mut HashMap<String, Stamped<T>>,
    window: &str,
    current: &ProfileId,
    order: &[ProfileId],
) {
    map.retain(|slot, kept| {
        !owns(slot, window) || (kept.entry.settled() && order.contains(kept.entry.profile()))
    });
    let mut others: Vec<(u64, String)> = map
        .iter()
        .filter(|(slot, kept)| owns(slot, window) && kept.entry.profile() != current)
        .map(|(slot, kept)| (kept.stamp, slot.clone()))
        .collect();
    let holds_current = map
        .iter()
        .any(|(slot, kept)| owns(slot, window) && kept.entry.profile() == current);
    let room = KEPT_AT_REST.saturating_sub(usize::from(holds_current));
    others.sort_unstable_by_key(|other| std::cmp::Reverse(other.0));
    for (_, slot) in others.into_iter().skip(room) {
        map.remove(&slot);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Page {
        profile: ProfileId,
        settled: bool,
    }

    impl Retained for Page {
        fn profile(&self) -> &ProfileId {
            &self.profile
        }

        fn settled(&self) -> bool {
            self.settled
        }
    }

    fn page(map: &mut HashMap<String, Stamped<Page>>, window: &str, profile: &str, settled: bool) {
        insert(
            map,
            format!("{window}:{profile}"),
            Vec::new(),
            Page {
                profile: ProfileId::new(profile),
                settled,
            },
        );
    }

    fn order(names: &[&str]) -> Vec<ProfileId> {
        names.iter().map(|name| ProfileId::new(*name)).collect()
    }

    fn kept(map: &HashMap<String, Stamped<Page>>) -> Vec<String> {
        let mut slots: Vec<String> = map.keys().cloned().collect();
        slots.sort();
        slots
    }

    #[test]
    fn a_settled_pair_stays_warm_at_rest_for_the_next_swipe() {
        let mut map = HashMap::new();
        page(&mut map, "w", "a", true);
        page(&mut map, "w", "b", true);
        keep_at_rest(
            &mut map,
            "w",
            &ProfileId::new("b"),
            &order(&["a", "b", "c"]),
        );
        assert_eq!(kept(&map), ["w:a", "w:b"]);
    }

    #[test]
    fn rest_keeps_the_current_page_and_the_newest_neighbour_only() {
        let mut map = HashMap::new();
        page(&mut map, "w", "c", true);
        page(&mut map, "w", "a", true);
        page(&mut map, "w", "b", true);
        page(&mut map, "w", "d", true);
        keep_at_rest(
            &mut map,
            "w",
            &ProfileId::new("b"),
            &order(&["a", "b", "c", "d"]),
        );
        assert_eq!(kept(&map), ["w:b", "w:d"]);
    }

    #[test]
    fn rest_without_a_current_page_keeps_the_two_newest() {
        let mut map = HashMap::new();
        page(&mut map, "w", "a", true);
        page(&mut map, "w", "c", true);
        page(&mut map, "w", "d", true);
        keep_at_rest(
            &mut map,
            "w",
            &ProfileId::new("b"),
            &order(&["a", "b", "c", "d"]),
        );
        assert_eq!(kept(&map), ["w:c", "w:d"]);
    }

    #[test]
    fn removed_profiles_and_unsettled_recordings_are_dropped_at_rest() {
        let mut map = HashMap::new();
        page(&mut map, "w", "gone", true);
        page(&mut map, "w", "a", false);
        page(&mut map, "w", "b", true);
        keep_at_rest(&mut map, "w", &ProfileId::new("b"), &order(&["a", "b"]));
        assert_eq!(kept(&map), ["w:b"]);
    }

    #[test]
    fn rest_in_one_window_leaves_other_windows_alone() {
        let mut map = HashMap::new();
        page(&mut map, "w", "a", true);
        page(&mut map, "w1", "a", false);
        page(&mut map, "w1", "b", true);
        page(&mut map, "w1", "c", true);
        keep_at_rest(&mut map, "w", &ProfileId::new("a"), &order(&["a"]));
        assert_eq!(kept(&map), ["w1:a", "w1:b", "w1:c", "w:a"]);
    }

    #[test]
    fn a_rest_mark_changes_with_settings_or_favicons_and_holds_across_frames() {
        let settings = Arc::new(Settings::default());
        let first = RestMark::now(&settings, 0, &[]);
        assert_eq!(first, RestMark::now(&settings, 0, &[]));
        let replaced = Arc::new((*settings).clone());
        assert_ne!(first, RestMark::now(&replaced, 0, &[]));
        assert_ne!(first, RestMark::now(&settings, 1, &[]));
    }

    #[test]
    fn a_rest_mark_changes_when_the_tab_selection_does() {
        let settings = Arc::new(Settings::default());
        let one = [TabId::new("tab-1")];
        let both = [TabId::new("tab-1"), TabId::new("tab-2")];
        let selected = RestMark::now(&settings, 0, &one);
        assert_eq!(selected, RestMark::now(&settings, 0, &one));
        assert_ne!(selected, RestMark::now(&settings, 0, &[]));
        assert_ne!(selected, RestMark::now(&settings, 0, &both));
        assert_ne!(
            selected,
            RestMark::now(&settings, 0, &[TabId::new("tab-2")])
        );
    }
}
