use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Weak};

use ardia_state::windows::BrowserWindow;
use ardia_state::{BrowserState, TabId, WindowId};

use crate::window::chrome::Chrome;

type Verdict = (Weak<BrowserState>, Weak<BrowserState>, WindowId, bool);

thread_local! {
    static ACTIVE_TAB_ONLY: RefCell<Option<Verdict>> = const { RefCell::new(None) };
}

pub(crate) fn active_tab_only(
    before: &Arc<BrowserState>,
    after: &Arc<BrowserState>,
    window: &WindowId,
) -> bool {
    if Arc::ptr_eq(before, after) {
        return false;
    }
    let known = ACTIVE_TAB_ONLY.with_borrow(|verdict| {
        verdict.as_ref().and_then(|(old, new, id, same)| {
            (old.as_ptr() == Arc::as_ptr(before)
                && new.as_ptr() == Arc::as_ptr(after)
                && id == window)
                .then_some(*same)
        })
    });
    if let Some(same) = known {
        return same;
    }
    let same = differs_only_in_active_tab(before, after, window);
    ACTIVE_TAB_ONLY.with_borrow_mut(|verdict| {
        *verdict = Some((
            Arc::downgrade(before),
            Arc::downgrade(after),
            window.clone(),
            same,
        ));
    });
    same
}

fn differs_only_in_active_tab(
    before: &BrowserState,
    after: &BrowserState,
    window: &WindowId,
) -> bool {
    let (Some(old), Some(new)) = (before.windows.get(window), after.windows.get(window)) else {
        return false;
    };
    if old.active_tab_ids == new.active_tab_ids || !same_apart_from_active(old, new) {
        return false;
    }
    let others_kept = before.windows.len() == after.windows.len()
        && after.windows.iter().all(|(id, next)| {
            id == window
                || before
                    .windows
                    .get(id)
                    .is_some_and(|previous| Arc::ptr_eq(previous, next))
        });
    if !others_kept {
        return false;
    }
    let mut probe = after.clone();
    probe.windows = Arc::clone(&before.windows);
    probe.deselected = Arc::clone(&before.deselected);
    before.same_apart_from_library_and_tabs(&probe)
        && before.tabs_differ_only_in_page_details(after)
}

fn same_apart_from_active(old: &BrowserWindow, new: &BrowserWindow) -> bool {
    let mut probe = new.clone();
    probe.active_tab_ids = old.active_tab_ids.clone();
    probe == *old
}

pub(crate) fn sections_keep_across(
    before: &BrowserWindow,
    after: &BrowserWindow,
    state: &BrowserState,
) -> bool {
    before.tab_ids == after.tab_ids
        && !moved_active(before, after)
            .chain(moved_active(after, before))
            .any(|tab| folded_away(state, tab))
}

fn moved_active<'a>(
    from: &'a BrowserWindow,
    to: &'a BrowserWindow,
) -> impl Iterator<Item = &'a TabId> {
    from.active_tab_ids
        .iter()
        .filter(|(profile, tab)| to.active_tab_ids.get(*profile) != Some(*tab))
        .map(|(_, tab)| tab)
}

fn folded_away(state: &BrowserState, tab: &TabId) -> bool {
    state
        .groups
        .values()
        .any(|group| group.collapsed && group.tab_ids.contains(tab))
}

pub(crate) fn row_bits<'a>(c: &Chrome, tabs: impl IntoIterator<Item = &'a TabId>) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for tab in tabs {
        let active = c.is_active(tab);
        let elsewhere = crate::sidebar::tab_row::shows_another_split(c, tab);
        (tab, active, elsewhere).hash(&mut hasher);
    }
    hasher.finish()
}

pub(crate) fn cell_bits(c: &Chrome, cell: &crate::sidebar::folders::TileCell) -> u64 {
    match cell {
        crate::sidebar::folders::TileCell::Tab(tab) => row_bits(c, [&tab.id]),
        crate::sidebar::folders::TileCell::Folder { members, .. } => {
            row_bits(c, members.iter().map(|t| &t.id))
        }
    }
}
