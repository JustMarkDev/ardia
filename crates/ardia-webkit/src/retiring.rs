use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::{self, ThreadId};

use ardia_engine::{EngineTabId, NativeView};
use ardia_state::TabId;
use ardia_state::model::PageEngine;
use parking_lot::Mutex;

use super::page;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Retired {
    Webkit,
    Chromium(EngineTabId),
}

impl Retired {
    pub fn engine(self) -> PageEngine {
        match self {
            Retired::Webkit => PageEngine::Webkit,
            Retired::Chromium(_) => PageEngine::Chromium,
        }
    }

    pub fn shown_above(self) -> bool {
        self.engine() != PageEngine::Chromium
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    Kept(Retired),
    LeftUnpainted,
    NotHeld,
}

pub fn hold_decision(
    swapping: bool,
    on_screen: bool,
    already_retiring: bool,
    live: Option<Retired>,
) -> Hold {
    if already_retiring {
        return Hold::LeftUnpainted;
    }
    match live {
        Some(retired) if swapping && on_screen => Hold::Kept(retired),
        _ => Hold::NotHeld,
    }
}

pub fn hides_until_painted(peek: bool, old_page_held: bool) -> bool {
    !peek || old_page_held
}

pub fn web_view_visible(url: &str, new_tab_shown: bool) -> bool {
    !new_tab_shown && !ardia_state::tabs::is_new_tab_url(url)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct HeldPage {
    owner: u64,
    retired: Retired,
}

static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);

pub fn next_owner() -> u64 {
    NEXT_OWNER.fetch_add(1, Ordering::Relaxed)
}

static RETIRED: Mutex<Option<HashMap<TabId, HeldPage>>> = Mutex::new(None);

thread_local! {
    static CHROMIUM_VIEWS: RefCell<HashMap<TabId, NativeView>> = RefCell::new(HashMap::new());
}

fn with_retired<T>(run: impl FnOnce(&mut HashMap<TabId, HeldPage>) -> T) -> T {
    let mut guard = RETIRED.lock();
    run(guard.get_or_insert_with(HashMap::new))
}

pub fn retired_of(tab: &TabId) -> Option<Retired> {
    with_retired(|retired| retired.get(tab).map(|held| held.retired))
}

pub fn retired_tabs() -> Vec<TabId> {
    with_retired(|retired| retired.keys().cloned().collect())
}

pub fn retired_tabs_of(owner: u64) -> Vec<TabId> {
    with_retired(|retired| {
        retired
            .iter()
            .filter(|(_, held)| held.owner == owner)
            .map(|(tab, _)| tab.clone())
            .collect()
    })
}

pub fn drop_chromium_view(tab: &TabId) {
    let view = CHROMIUM_VIEWS.with(|views| views.borrow_mut().remove(tab));
    drop(view);
}

fn release_views(drained: Vec<(TabId, Retired)>) {
    for (tab, retired) in drained {
        match retired {
            Retired::Webkit => page::release_retiring(&tab),
            Retired::Chromium(_) => drop_chromium_view(&tab),
        }
    }
}

pub fn drain_on_exit() {
    with_retired(|held| held.clear());
    let views: Vec<NativeView> = CHROMIUM_VIEWS
        .try_with(|views| {
            std::mem::take(&mut *views.borrow_mut())
                .into_values()
                .collect()
        })
        .unwrap_or_default();
    drop(views);
}

pub fn release_orphans_here() {
    let held: HashSet<TabId> = with_retired(|held| held.keys().cloned().collect());
    let orphaned = |tab: &TabId| !held.contains(tab);
    let chromium: Vec<TabId> = CHROMIUM_VIEWS.with(|views| {
        views
            .borrow()
            .keys()
            .filter(|tab| orphaned(tab))
            .cloned()
            .collect()
    });
    for tab in chromium {
        drop_chromium_view(&tab);
    }
    for tab in page::retiring_tabs().into_iter().filter(orphaned) {
        page::release_retiring(&tab);
    }
}

#[cfg(any(test, feature = "test-hooks"))]
pub fn holds_view(tab: &TabId) -> bool {
    CHROMIUM_VIEWS.with(|views| views.borrow().contains_key(tab))
}

pub fn drain_owner(owner: u64, owning_thread: ThreadId) {
    let drained: Vec<(TabId, Retired)> = with_retired(|held| {
        let mine: Vec<(TabId, Retired)> = held
            .iter()
            .filter(|(_, page)| page.owner == owner)
            .map(|(tab, page)| (tab.clone(), page.retired))
            .collect();
        for (tab, _) in &mine {
            held.remove(tab);
        }
        mine
    });
    if thread::current().id() == owning_thread {
        release_views(drained);
    } else {
        crate::platform::schedule_orphan_sweep(!drained.is_empty());
    }
}

pub fn retired_webkit_tabs_of(owner: u64) -> Vec<TabId> {
    with_retired(|held| {
        held.iter()
            .filter(|(_, page)| page.owner == owner && page.retired == Retired::Webkit)
            .map(|(tab, _)| tab.clone())
            .collect()
    })
}

pub fn keep_retired(owner: u64, tab: &TabId, retired: Retired) {
    with_retired(|held| held.insert(tab.clone(), HeldPage { owner, retired }));
}

pub fn take_retired(tab: &TabId) -> Option<Retired> {
    with_retired(|held| held.remove(tab).map(|page| page.retired))
}

pub fn hold_chromium_view(tab: &TabId, view: NativeView) {
    CHROMIUM_VIEWS.with(|views| views.borrow_mut().insert(tab.clone(), view));
}

pub fn chromium_view(tab: &TabId) -> Option<ardia_engine::NativeViewHandle> {
    CHROMIUM_VIEWS.with(|views| views.borrow().get(tab).map(NativeView::handle))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hold_ends_where_the_old_app_hid_the_web_view() {
        assert!(web_view_visible("https://example.com/", false));
        assert!(web_view_visible("ardia://history", false));
        assert!(!web_view_visible("https://example.com/", true));
        assert!(!web_view_visible("", false));
        assert!(!web_view_visible("ARDIA://newtab", false));
        assert!(!web_view_visible("chrome://newtab/", false));
        assert!(!web_view_visible("CHROME-NATIVE://newtab", false));
        assert!(web_view_visible("chrome://newtab-page/", false));
    }

    #[test]
    fn a_peek_page_hides_before_its_first_paint_only_behind_a_held_old_page() {
        assert!(hides_until_painted(false, false));
        assert!(hides_until_painted(false, true));
        assert!(hides_until_painted(true, true));
        assert!(!hides_until_painted(true, false));
    }

    #[test]
    fn a_visible_swap_keeps_the_old_page_like_the_old_app() {
        let engine_tab = EngineTabId::from_raw(7).expect("tab id");
        assert_eq!(
            hold_decision(true, true, false, Some(Retired::Webkit)),
            Hold::Kept(Retired::Webkit)
        );
        assert_eq!(
            hold_decision(true, true, false, Some(Retired::Chromium(engine_tab))),
            Hold::Kept(Retired::Chromium(engine_tab))
        );
        assert_eq!(
            hold_decision(true, false, false, Some(Retired::Webkit)),
            Hold::NotHeld
        );
        assert_eq!(
            hold_decision(false, true, false, Some(Retired::Webkit)),
            Hold::NotHeld
        );
        assert_eq!(hold_decision(true, true, false, None), Hold::NotHeld);
        assert_eq!(
            hold_decision(true, true, true, Some(Retired::Webkit)),
            Hold::LeftUnpainted
        );
    }

    #[test]
    fn an_old_webkit_page_sits_above_and_an_old_chromium_page_below() {
        assert!(Retired::Webkit.shown_above());
        assert!(!Retired::Chromium(EngineTabId::from_raw(7).expect("tab id")).shown_above());
        assert_eq!(Retired::Webkit.engine(), PageEngine::Webkit);
    }
}
