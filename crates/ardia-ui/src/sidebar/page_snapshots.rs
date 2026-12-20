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
    pub(super) key: super::SnapshotKey<PageSnapKey, crate::host::PipTabs>,
    pub(super) snapshot: Rc<gpui::SceneSnapshot>,
    pub(super) scroll_bounds: Bounds<Pixels>,
    pub(super) scroll_child_bounds: Rc<Vec<Bounds<Pixels>>>,
    pub(super) debug_bounds: Rc<Vec<(String, Bounds<Pixels>)>>,
    pub(super) painted_log: Rc<Vec<paint_log::Painted>>,
    pub(super) origin: Point<Pixels>,
}

struct Stamped<T> {
    profile: ProfileId,
    stamp: u64,
    places: Rc<Vec<PlaceShot>>,
    entry: T,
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

pub(super) fn keep(slot: String, profile: ProfileId, entry: CachedPageSnapshot) {
    let places = STAGED_PLACES.with_borrow_mut(|staged| staged.remove(&slot));
    PAGE_SNAPSHOTS
        .with_borrow_mut(|map| insert(map, slot, profile, places.unwrap_or_default(), entry));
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

pub(crate) fn trim_inactive(active_profiles: &std::collections::HashSet<ProfileId>) -> usize {
    PAGE_SNAPSHOTS.with_borrow_mut(|map| {
        let before = map.len();
        map.retain(|_, kept| active_profiles.contains(&kept.profile));
        before.saturating_sub(map.len())
    })
}

fn insert<T>(
    map: &mut HashMap<String, Stamped<T>>,
    slot: String,
    profile: ProfileId,
    places: Vec<PlaceShot>,
    entry: T,
) {
    map.insert(
        slot,
        Stamped {
            profile,
            stamp: next_stamp(),
            places: Rc::new(places),
            entry,
        },
    );
}

fn keep_at_rest<T>(
    map: &mut HashMap<String, Stamped<T>>,
    window: &str,
    current: &ProfileId,
    order: &[ProfileId],
) {
    map.retain(|slot, kept| !owns(slot, window) || order.contains(&kept.profile));
    let mut others: Vec<(u64, String)> = map
        .iter()
        .filter(|(slot, kept)| owns(slot, window) && &kept.profile != current)
        .map(|(slot, kept)| (kept.stamp, slot.clone()))
        .collect();
    let holds_current = map
        .iter()
        .any(|(slot, kept)| owns(slot, window) && &kept.profile == current);
    let room = KEPT_AT_REST.saturating_sub(usize::from(holds_current));
    others.sort_unstable_by_key(|other| std::cmp::Reverse(other.0));
    for (_, slot) in others.into_iter().skip(room) {
        map.remove(&slot);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(map: &mut HashMap<String, Stamped<()>>, window: &str, profile: &str) {
        insert(
            map,
            format!("{window}:{profile}"),
            ProfileId::new(profile),
            Vec::new(),
            (),
        );
    }

    fn order(names: &[&str]) -> Vec<ProfileId> {
        names.iter().map(|name| ProfileId::new(*name)).collect()
    }

    fn kept(map: &HashMap<String, Stamped<()>>) -> Vec<String> {
        let mut slots: Vec<String> = map.keys().cloned().collect();
        slots.sort();
        slots
    }

    #[gpui::test]
    fn a_sliding_page_waits_for_its_icon_then_stays_warm_at_rest(cx: &mut gpui::TestAppContext) {
        use crate::primitives::site_icons::SiteIcon;
        use crate::tests::support::{Browser, MacGlass, SteppedClock, row_selector, swipe_event};
        use gpui::{PlatformInput, ScrollPhase};

        let _clock = SteppedClock::start();
        let browser = Browser::open(cx);
        let mut visual = browser.visual(cx);
        visual.composite_mac_glass(true);
        browser.create_profile(cx, "Work", None);
        let work = browser.state().profile_order[1].clone();
        browser.act(
            cx,
            ardia_state::Action::NewTab {
                window: browser.window.clone(),
                tab: ardia_state::NewTab {
                    profile: Some(work.clone()),
                    background: true,
                    url: Some("https://app.slack.com/".into()),
                    ..Default::default()
                },
            },
        );
        browser.settle_rows(cx);
        let window = browser.window.as_str();
        let tab = browser.state().view_tabs(window, Some(&work))[0].id.clone();
        let slot = format!("{window}:{work}");
        let icon = gpui::ImageSource::Image(SiteIcon::Slack.image(false));
        let sidebar = browser.drawn(cx, "sidebar");
        let at = sidebar.center();
        let dx = -f32::from(sidebar.size.width) * 0.8;
        visual.simulate_mouse_move(at, None, gpui::Modifiers::none());
        visual.simulate_event(swipe_event(at, 0.0, ScrollPhase::Began));
        visual.update(|window, cx| {
            icon.remove_asset(cx);
            let before = window.pending_asset_loads();
            window.dispatch_event(
                PlatformInput::Scroll(swipe_event(at, dx, ScrollPhase::Changed)),
                cx,
            );
            window.refresh();
            window.draw(cx).clear(cx);
            assert!(window.pending_asset_loads() > before && icon.is_asset_cached(cx));
            assert!(
                cached(&slot, |_| Some(())).is_none(),
                "the first layout is missing its icon"
            );
        });
        cx.run_until_parked();
        browser.redraw(cx);
        let row = browser.drawn(cx, row_selector(&tab));
        visual.update(|window, _| {
            let row = row.scale(window.scale_factor());
            assert!(
                window
                    .rendered_scene()
                    .flatten_groups()
                    .polychrome_sprites
                    .iter()
                    .any(|sprite| row.contains(&sprite.bounds.center())),
                "the decoded site icon is visible on the incoming page"
            );
        });
        let warm = cached(&slot, |entry| Some(Rc::clone(&entry.snapshot))).expect("settled page");
        visual.simulate_event(swipe_event(at, 0.0, ScrollPhase::Cancelled));
        browser.settle_rows(cx);
        assert_eq!(
            cached(&slot, |entry| Some(Rc::ptr_eq(&entry.snapshot, &warm))),
            Some(true)
        );
    }

    #[gpui::test]
    fn the_sliding_rows_stay_cached_beside_live_per_profile_media(cx: &mut gpui::TestAppContext) {
        swipe_with_media(cx, false);
    }

    #[gpui::test]
    fn the_sliding_rows_stay_cached_beside_the_shared_player(cx: &mut gpui::TestAppContext) {
        swipe_with_media(cx, true);
    }

    fn swipe_with_media(cx: &mut gpui::TestAppContext, shared: bool) {
        use crate::media::mini_player::now_ms;
        use crate::media::session::NowPlaying;
        use crate::tests::support::{Browser, MacGlass, SteppedClock, swipe_event};
        use gpui::ScrollPhase;

        let _clock = SteppedClock::start();
        let browser = Browser::open(cx);
        let mut visual = browser.visual(cx);
        visual.composite_mac_glass(true);
        browser.patch(
            cx,
            ardia_state::settings::SettingsPatch::new()
                .set("playingNowAcrossProfiles", shared)
                .set("showTopAppBadges", true),
        );
        let first = browser.active();
        let slot = format!("{}:{}", browser.window, browser.profile());
        let music = browser.new_tab(cx, "https://music.example.com/play");
        let song = NowPlaying::sanitized(&serde_json::json!({
            "title": "Song",
            "playbackState": "playing",
            "actions": ["pause"],
            "controllable": true
        }))
        .expect("a report");
        browser
            .host
            .set_now_playing(&music, Some(song.clone()), now_ms());
        let pip = if shared {
            let video = browser.new_tab(cx, "https://video.example.com/watch");
            browser.set_pin(cx, &video, Some(ardia_state::model::TabPin::TILE));
            video
        } else {
            music.clone()
        };
        browser.activate_tab(cx, &first);
        browser.create_profile(cx, "Work", None);
        browser.settle_rows(cx);
        let resting = browser.drawn(cx, "sidebar-player");
        let sidebar = browser.drawn(cx, "sidebar");
        let at = sidebar.center();
        visual.simulate_mouse_move(at, None, gpui::Modifiers::none());
        visual.simulate_event(swipe_event(at, 0.0, ScrollPhase::Began));
        visual.simulate_event(swipe_event(
            at,
            -f32::from(sidebar.size.width) * 0.32,
            ScrollPhase::Changed,
        ));
        cx.run_until_parked();
        browser.redraw(cx);
        browser.redraw(cx);
        let expected_height = cached(&slot, |entry| {
            assert!(!entry.key.content.docked);
            Some(entry.key.content.player_height)
        })
        .expect("undocked player");
        super::super::DOCKED.with_borrow_mut(|slots| slots.insert(slot.clone(), true));
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let rows = cached(&slot, |entry| {
            assert!(!entry.key.content.docked);
            assert_eq!(entry.key.content.player_height, expected_height);
            (entry.key.content.player_height != 0).then(|| Rc::clone(&entry.snapshot))
        })
        .expect("cached rows beside live media");
        browser.host.set_now_playing(&music, Some(song), now_ms());
        visual.simulate_event(swipe_event(at, -5.0, ScrollPhase::Changed));
        browser.redraw(cx);
        let moving = browser.drawn(cx, "sidebar-player");
        assert!((f32::from(moving.top() - resting.top())).abs() < 0.5);
        assert_eq!(
            f32::from(moving.left() - resting.left()).abs() < 0.5,
            shared
        );
        assert_eq!(
            cached(&slot, |entry| Some(Rc::ptr_eq(&entry.snapshot, &rows))),
            Some(true)
        );
        let badge =
            std::time::Duration::from_millis(crate::sidebar::tab_badge_motion::BADGE_MS + 1);
        browser.host.set_media_pip_open(&pip, true);
        browser.redraw(cx);
        assert!(cached(&slot, |_| Some(())).is_none());
        crate::sidebar::motion_clock::advance(badge);
        browser.redraw(cx);
        let settled = cached(&slot, |entry| Some(Rc::clone(&entry.snapshot)))
            .expect("settled PiP badge should allow row reuse");
        assert!(!Rc::ptr_eq(&settled, &rows));
        let built = crate::sidebar::tab_row::rows_built();
        visual.simulate_event(swipe_event(at, -5.0, ScrollPhase::Changed));
        browser.redraw(cx);
        assert_eq!(crate::sidebar::tab_row::rows_built(), built);
        assert_eq!(
            cached(&slot, |entry| Some(Rc::ptr_eq(&entry.snapshot, &settled))),
            Some(true)
        );
        browser.host.set_media_pip_open(&first, true);
        browser.host.set_media_pip_open(&pip, false);
        browser.redraw(cx);
        assert!(cached(&slot, |_| Some(())).is_none());
        crate::sidebar::motion_clock::advance(badge);
        browser.redraw(cx);
        let moved = cached(&slot, |entry| Some(Rc::clone(&entry.snapshot)))
            .expect("the badge moved to a different tab");
        assert!(!Rc::ptr_eq(&moved, &settled));
        browser.host.set_media_pip_open(&first, false);
        browser.redraw(cx);
        crate::sidebar::motion_clock::advance(badge);
        browser.redraw(cx);
        let resumed = cached(&slot, |entry| Some(Rc::clone(&entry.snapshot)))
            .expect("rows recached after PiP closes");
        assert!(!Rc::ptr_eq(&resumed, &rows));
        browser.host.set_now_playing(&music, None, now_ms());
        browser.redraw(cx);
        assert!(browser.bounds(cx, "sidebar-player").is_none());
        assert_ne!(
            cached(&slot, |entry| Some(Rc::ptr_eq(&entry.snapshot, &resumed))),
            Some(true)
        );
    }

    #[test]
    fn a_settled_pair_stays_warm_at_rest_for_the_next_swipe() {
        let mut map = HashMap::new();
        page(&mut map, "w", "a");
        page(&mut map, "w", "b");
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
        page(&mut map, "w", "c");
        page(&mut map, "w", "a");
        page(&mut map, "w", "b");
        page(&mut map, "w", "d");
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
        page(&mut map, "w", "a");
        page(&mut map, "w", "c");
        page(&mut map, "w", "d");
        keep_at_rest(
            &mut map,
            "w",
            &ProfileId::new("b"),
            &order(&["a", "b", "c", "d"]),
        );
        assert_eq!(kept(&map), ["w:c", "w:d"]);
    }

    #[test]
    fn removed_profiles_are_dropped_at_rest() {
        let mut map = HashMap::new();
        page(&mut map, "w", "gone");
        page(&mut map, "w", "b");
        keep_at_rest(&mut map, "w", &ProfileId::new("b"), &order(&["a", "b"]));
        assert_eq!(kept(&map), ["w:b"]);
    }

    #[test]
    fn rest_in_one_window_leaves_other_windows_alone() {
        let mut map = HashMap::new();
        page(&mut map, "w", "a");
        page(&mut map, "w1", "a");
        page(&mut map, "w1", "b");
        page(&mut map, "w1", "c");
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
