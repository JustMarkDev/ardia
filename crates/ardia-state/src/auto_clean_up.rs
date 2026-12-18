use std::collections::{HashMap, HashSet};

use crate::duplicate_tabs::{PageKey, same_page_key};
use crate::groups::pinned_group_members;
use crate::model::Millis;
use crate::state::BrowserState;
use crate::tab_share::{family_key, shares_tabs};
use crate::tabs::Tab;
use crate::windows::WindowKind;
use crate::{ProfileId, TabId, WindowId};

pub const RECHECK_MS: Millis = 30 * 60 * 1000;
pub const RETRY_FLOOR_MS: Millis = 1000;
pub const MAX_CLEANED: usize = crate::closed::MAX_CLEANED;
const HIDDEN_REPLACES_CLEANED_AFTER_MS: Millis = 24 * 60 * 60 * 1000;

#[derive(Clone, Debug, Default)]
#[cfg_attr(test, derive(PartialEq))]
pub struct Deselected {
    at: HashMap<std::sync::Arc<str>, Millis>,
}

fn family_of(t: &Tab) -> (&str, &str) {
    (t.profile_id.as_str(), t.pin_key())
}

impl Deselected {
    pub fn note(&mut self, s: &BrowserState, ids: &[TabId], at: Millis) {
        if s.tabs
            .values()
            .any(|t| t.profile_id.as_str().contains('\u{1}'))
        {
            self.note_by_encoded_keys(s, ids, at);
            return;
        }
        let open_families: HashSet<(&str, &str)> = s.tabs.values().map(|t| family_of(t)).collect();
        self.at.retain(|key, _| {
            s.tabs.contains_key(&**key)
                || key
                    .split_once('\u{1}')
                    .is_some_and(|family| open_families.contains(&family))
        });
        let left: Vec<&Tab> = ids
            .iter()
            .filter_map(|id| s.tabs.get(id))
            .map(|t| &**t)
            .collect();
        if left.is_empty() {
            return;
        }
        let left_families: HashSet<(&str, &str)> = left.iter().map(|t| family_of(t)).collect();
        for t in &left {
            self.at.insert(std::sync::Arc::from(family_key(t)), at);
        }
        for t in s.tabs.values() {
            if left_families.contains(&family_of(t)) {
                self.at.insert(std::sync::Arc::from(t.id.as_str()), at);
            }
        }
    }

    fn note_by_encoded_keys(&mut self, s: &BrowserState, ids: &[TabId], at: Millis) {
        let open: HashSet<String> = s
            .tabs
            .values()
            .flat_map(|t| [t.id.as_str().to_owned(), family_key(t)])
            .collect();
        self.at.retain(|key, _| open.contains(&**key));
        let left: HashSet<String> = ids
            .iter()
            .filter_map(|id| s.tabs.get(id))
            .map(|t| family_key(t))
            .collect();
        if left.is_empty() {
            return;
        }
        for key in &left {
            self.at.insert(std::sync::Arc::from(key.as_str()), at);
        }
        for t in s.tabs.values() {
            if left.contains(&family_key(t)) {
                self.at.insert(std::sync::Arc::from(t.id.as_str()), at);
            }
        }
    }

    fn of(&self, key: &str) -> Millis {
        self.at.get(key).copied().unwrap_or(0)
    }
}

pub fn active_tab_in(
    s: &BrowserState,
    window: &WindowId,
    profile: Option<&ProfileId>,
) -> Option<TabId> {
    let w = s.windows.get(window)?;
    let id = w.active_tab_ids.get(profile.unwrap_or(&w.profile_id))?;
    s.tabs
        .get(id)
        .is_some_and(|t| t.window_id == *window)
        .then(|| id.clone())
}

pub fn deselected_tabs(s: &BrowserState, prev: &BrowserState) -> Vec<TabId> {
    let mut left = Vec::new();
    for (id, w) in s.windows.iter() {
        if prev
            .windows
            .get(id)
            .is_some_and(|was| std::sync::Arc::ptr_eq(was, w))
        {
            continue;
        }
        let was = active_tab_in(prev, id, None);
        if let Some(was) = was
            && Some(&was) != active_tab_in(s, id, None).as_ref()
        {
            left.push(was);
        }
    }
    left
}

pub fn settle(next: &mut BrowserState, prev: &BrowserState, now: Millis) -> bool {
    settle_changes(next, prev, now, false)
}

pub(crate) fn settle_changes(
    next: &mut BrowserState,
    prev: &BrowserState,
    now: Millis,
    plain: bool,
) -> bool {
    if !plain {
        next.lookups.independent_tab_families = false;
    }
    if std::sync::Arc::ptr_eq(&next.windows, &prev.windows) {
        return false;
    }
    let left = deselected_tabs(next, prev);
    if !left.is_empty() {
        if next.lookups.independent_tab_families {
            let deselected = std::sync::Arc::make_mut(&mut next.deselected);
            for id in &left {
                if let Some(tab) = next.tabs.get(id) {
                    deselected
                        .at
                        .insert(std::sync::Arc::from(family_key(tab)), now);
                    deselected.at.insert(std::sync::Arc::from(id.as_str()), now);
                }
            }
        } else {
            let mut deselected = (*next.deselected).clone();
            deselected.note(next, &left, now);
            next.deselected = std::sync::Arc::new(deselected);
            next.lookups.independent_tab_families = plain
                && next
                    .tabs
                    .values()
                    .all(|t| t.pin_key.is_none() && !t.profile_id.as_str().contains('\u{1}'));
        }
    }
    let gone = next
        .closed
        .private_cleaned
        .keys()
        .any(|window| !next.windows.contains_key(window));
    if gone {
        let windows = std::sync::Arc::clone(&next.windows);
        std::sync::Arc::make_mut(&mut next.closed)
            .private_cleaned
            .retain(|window, _| windows.contains_key(window));
    }
    gone
}

fn regular(s: &BrowserState, window: &WindowId) -> bool {
    s.windows
        .get(window)
        .is_some_and(|w| w.kind == WindowKind::Main)
}

fn shared_latest(s: &BrowserState, at: impl Fn(&Tab) -> Millis) -> Option<HashMap<String, Millis>> {
    if !shares_tabs(s) {
        return None;
    }
    let pinned_members = pinned_group_members(&s.groups);
    let in_split: HashSet<TabId> = s.splits.values().flat_map(|v| v.tab_ids()).collect();
    let member = |t: &Tab| {
        t.pin.is_none()
            && !t.url.is_empty()
            && t.live_item.is_none()
            && !t.live.peek
            && !pinned_members.contains(&t.id)
            && !in_split.contains(&t.id)
    };
    let mut out = HashMap::new();
    for t in s.tabs.values() {
        if !regular(s, &t.window_id) || !member(t) {
            continue;
        }
        let latest = out.entry(family_key(t)).or_insert(0);
        *latest = (*latest).max(at(t));
    }
    Some(out)
}

struct LastUse<'a> {
    used: Option<HashMap<String, Millis>>,
    restored: Option<HashMap<String, Millis>>,
    deselected: &'a Deselected,
}

impl LastUse<'_> {
    fn of(s: &BrowserState) -> LastUse<'_> {
        LastUse {
            used: shared_latest(s, |t| t.last_active_at),
            restored: shared_latest(s, |t| t.restored_at.unwrap_or(0)),
            deselected: &s.deselected,
        }
    }

    fn used(&self, t: &Tab) -> Millis {
        self.used
            .as_ref()
            .and_then(|m| m.get(&family_key(t)).copied())
            .unwrap_or(t.last_active_at)
    }

    fn restored(&self, t: &Tab) -> Millis {
        self.restored
            .as_ref()
            .and_then(|m| m.get(&family_key(t)).copied())
            .unwrap_or_else(|| t.restored_at.unwrap_or(0))
    }

    fn recency(&self, t: &Tab) -> Millis {
        self.used(t).max(self.restored(t))
    }

    fn last_used(&self, t: &Tab) -> Millis {
        self.used(t)
            .max(self.deselected.of(t.id.as_str()))
            .max(self.deselected.of(&family_key(t)))
            .max(self.restored(t))
    }
}

fn protected_families(s: &BrowserState) -> HashSet<String> {
    let showing: HashSet<&ProfileId> = s.windows.values().map(|w| &w.profile_id).collect();
    let mut out = HashSet::new();
    for w in s.windows.values() {
        for (profile, id) in &w.active_tab_ids {
            if *profile != w.profile_id && showing.contains(profile) {
                continue;
            }
            if let Some(t) = s.tabs.get(id).filter(|t| t.window_id == w.id) {
                out.insert(family_key(t));
            }
        }
    }
    out
}

struct Inactivity<'a> {
    last: LastUse<'a>,
    active: Option<TabId>,
    grouped: HashSet<TabId>,
    in_split: HashSet<TabId>,
    kept: HashSet<String>,
}

impl<'a> Inactivity<'a> {
    fn of(s: &'a BrowserState, window: &WindowId, profile: Option<&ProfileId>) -> Inactivity<'a> {
        Inactivity {
            last: LastUse::of(s),
            active: active_tab_in(s, window, profile),
            grouped: s
                .groups
                .values()
                .flat_map(|g| g.tab_ids.iter().cloned())
                .collect(),
            in_split: s.splits.values().flat_map(|v| v.tab_ids()).collect(),
            kept: protected_families(s),
        }
    }

    fn keep(&self, s: &BrowserState, t: &Tab) -> bool {
        Some(&t.id) == self.active.as_ref()
            || self.kept.contains(&family_key(t))
            || s.in_pinned_container(t.id.as_str())
            || t.live.audible
    }

    fn expires(&self, s: &BrowserState, t: &Tab) -> bool {
        !self.keep(s, t) && !self.grouped.contains(&t.id) && !self.in_split.contains(&t.id)
    }
}

fn swept_view(s: &BrowserState, window: &WindowId, profile: Option<&ProfileId>) -> Vec<TabId> {
    let view: Vec<TabId> = s
        .view_tabs(window.as_str(), profile)
        .into_iter()
        .map(|t| t.id.clone())
        .collect();
    let shown = s.windows.get(window).map(|w| &w.profile_id);
    if profile.is_none() || profile == shown {
        return view;
    }
    let on_screen: HashSet<String> = s
        .windows
        .values()
        .flat_map(|w| s.view_tabs(w.id.as_str(), None))
        .map(|t| family_key(t))
        .collect();
    view.into_iter()
        .filter(|id| {
            s.tabs
                .get(id)
                .is_some_and(|t| !on_screen.contains(&family_key(t)))
        })
        .collect()
}

pub fn candidates(
    s: &BrowserState,
    window: &WindowId,
    inactive_for: Millis,
    now: Millis,
    profile: Option<&ProfileId>,
) -> Vec<TabId> {
    candidates_with(s, window, inactive_for, now, profile, true)
}

fn candidates_with(
    s: &BrowserState,
    window: &WindowId,
    inactive_for: Millis,
    now: Millis,
    profile: Option<&ProfileId>,
    include_duplicates: bool,
) -> Vec<TabId> {
    let view = swept_view(s, window, profile);
    let why = Inactivity::of(s, window, profile);
    let tabs: Vec<&Tab> = view
        .iter()
        .filter_map(|id| s.tabs.get(id).map(|t| t.as_ref()))
        .collect();
    let mut out: HashSet<TabId> = HashSet::new();
    if include_duplicates {
        let mut by_page: Vec<(PageKey<'_>, Vec<&Tab>)> = Vec::new();
        for t in &tabs {
            if t.url.is_empty() {
                continue;
            }
            let key = same_page_key(&t.url);
            match by_page.iter_mut().find(|(k, _)| *k == key) {
                Some((_, same)) => same.push(t),
                None => by_page.push((key, vec![t])),
            }
        }
        for (_, same) in &by_page {
            if same.len() < 2 {
                continue;
            }
            let keeper = same
                .iter()
                .find(|t| t.pin.is_some())
                .or_else(|| same.iter().find(|t| Some(&t.id) == why.active.as_ref()))
                .or_else(|| {
                    let mut newest: Option<&&Tab> = None;
                    for t in same {
                        if newest.is_none_or(|n| why.last.recency(t) > why.last.recency(n)) {
                            newest = Some(t);
                        }
                    }
                    newest
                })
                .map(|t| t.id.clone());
            for t in same {
                if Some(&t.id) != keeper.as_ref()
                    && !why.keep(s, t)
                    && !why.in_split.contains(&t.id)
                {
                    out.insert(t.id.clone());
                }
            }
        }
    }
    for t in &tabs {
        if why.expires(s, t) && now - why.last.last_used(t) >= inactive_for {
            out.insert(t.id.clone());
        }
    }
    view.into_iter().filter(|id| out.contains(id)).collect()
}

pub fn hidden_profile_ids_in(s: &BrowserState, window: &WindowId) -> Vec<ProfileId> {
    let Some(w) = s.windows.get(window) else {
        return Vec::new();
    };
    let mut out: Vec<ProfileId> = Vec::new();
    for id in &w.tab_ids {
        if let Some(t) = s.tabs.get(id)
            && t.profile_id != w.profile_id
            && !out.contains(&t.profile_id)
        {
            out.push(t.profile_id.clone());
        }
    }
    out
}

fn hidden_cleaned_room(s: &BrowserState, window: &WindowId, now: Millis) -> usize {
    let list = s.cleaned_tabs_for(window.as_str());
    let young = list
        .iter()
        .position(|c| now - c.closed_at < HIDDEN_REPLACES_CLEANED_AFTER_MS)
        .unwrap_or(list.len());
    (MAX_CLEANED + young).saturating_sub(list.len())
}

fn hidden_candidates(
    s: &BrowserState,
    window: &WindowId,
    inactive_for: Millis,
    now: Millis,
) -> Vec<TabId> {
    let last = LastUse::of(s);
    let mut ids: Vec<TabId> = hidden_profile_ids_in(s, window)
        .iter()
        .flat_map(|profile| candidates_with(s, window, inactive_for, now, Some(profile), false))
        .collect();
    ids.sort_by_key(|id| s.tabs.get(id).map_or(0, |t| last.last_used(t)));
    ids
}

pub fn hidden_sweep_limits(
    s: &BrowserState,
    inactive_for: Millis,
    now: Millis,
) -> Vec<(WindowId, usize)> {
    let last = LastUse::of(s);
    let mut queue: Vec<(WindowId, &Tab)> = s
        .window_order
        .iter()
        .flat_map(|window| {
            hidden_candidates(s, window, inactive_for, now)
                .into_iter()
                .filter_map(|id| s.tabs.get(&id).map(|t| (window.clone(), t.as_ref())))
        })
        .collect();
    queue.sort_by_key(|(_, t)| last.last_used(t));
    let mut room: HashMap<String, usize> = HashMap::new();
    let mut limits: Vec<(WindowId, usize)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for (window, tab) in queue {
        if !seen.insert(family_key(tab)) {
            continue;
        }
        let list = if s
            .windows
            .get(&window)
            .is_some_and(|w| w.kind == WindowKind::Incognito)
        {
            window.as_str().to_owned()
        } else {
            String::new()
        };
        let left = *room
            .entry(list.clone())
            .or_insert_with(|| hidden_cleaned_room(s, &window, now));
        if left == 0 {
            continue;
        }
        room.insert(list, left - 1);
        match limits.iter_mut().find(|(w, _)| *w == window) {
            Some((_, n)) => *n += 1,
            None => limits.push((window, 1)),
        }
    }
    limits
}

pub fn next_clean_up_at(
    s: &BrowserState,
    window: &WindowId,
    inactive_for: Millis,
    profile: Option<&ProfileId>,
    after: Option<Millis>,
) -> Option<Millis> {
    let why = Inactivity::of(s, window, profile);
    swept_view(s, window, profile)
        .iter()
        .filter_map(|id| s.tabs.get(id))
        .filter(|t| why.expires(s, t))
        .map(|t| why.last.last_used(t) + inactive_for)
        .filter(|at| after.is_none_or(|after| *at > after))
        .min()
}

pub fn inactive_for(s: &BrowserState) -> Option<Millis> {
    s.settings
        .clean_up_inactive_tabs_after_minutes
        .map(|minutes| (minutes * 60_000.0) as Millis)
}

pub fn next_auto_clean_up_at(
    s: &BrowserState,
    now: Millis,
    swept_at: Option<Millis>,
) -> Option<Millis> {
    let after = inactive_for(s)?;
    let mut next = now + after.min(RECHECK_MS);
    for window in s.window_order.iter() {
        let hidden = hidden_profile_ids_in(s, window);
        for profile in std::iter::once(None).chain(hidden.iter().map(Some)) {
            if let Some(at) = next_clean_up_at(s, window, after, profile, swept_at) {
                next = next.min(at);
            }
        }
    }
    Some(next)
}

pub fn timer_delay(at: Millis, now: Millis, swept: bool) -> Millis {
    at.saturating_sub(now)
        .max(if swept { RETRY_FLOOR_MS } else { 0 })
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sweep {
    pub tabs: Vec<TabId>,
    pub hidden_profile_tabs: usize,
}

pub fn window_sweep(
    s: &BrowserState,
    window: &WindowId,
    inactive_for: Millis,
    hidden_up_to: Option<usize>,
    now: Millis,
) -> Sweep {
    let shown = match hidden_up_to {
        Some(_) => Vec::new(),
        None => candidates_with(s, window, inactive_for, now, None, false),
    };
    let hidden = match hidden_up_to {
        Some(limit) => {
            let mut ids = hidden_candidates(s, window, inactive_for, now);
            ids.truncate(limit);
            ids
        }
        None => Vec::new(),
    };
    let showing = s.windows.get(window).map(|w| w.profile_id.clone());
    let tabs: Vec<TabId> = shown.into_iter().chain(hidden).collect();
    let hidden_profile_tabs = tabs
        .iter()
        .filter(|id| {
            s.tabs
                .get(*id)
                .is_some_and(|t| Some(&t.profile_id) != showing.as_ref())
        })
        .count();
    Sweep {
        tabs,
        hidden_profile_tabs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::{Action, NewTab};
    use crate::clean_up::clean_up_candidates;
    use crate::ids::IdGen;
    use crate::store::BrowserStore;

    const HOUR: Millis = 60 * 60 * 1000;
    const T0: Millis = 1_700_000_000_000;

    fn window_with(
        store: &BrowserStore,
        kind: WindowKind,
        urls: &[&str],
    ) -> (WindowId, Vec<TabId>) {
        let before: HashSet<WindowId> = store.read(|s| s.windows.keys().cloned().collect());
        store
            .dispatch_at(
                Action::OpenWindow {
                    kind,
                    profile: None,
                    url: None,
                    frame: None,
                },
                T0,
            )
            .expect("window");
        let window = store
            .read(|s| s.windows.keys().find(|w| !before.contains(*w)).cloned())
            .expect("a new window");
        let mut tabs = Vec::new();
        for url in urls {
            let had: HashSet<TabId> = store.read(|s| s.tabs.keys().cloned().collect());
            store
                .dispatch_at(
                    Action::NewTab {
                        window: window.clone(),
                        tab: NewTab {
                            url: Some((*url).to_owned()),
                            ..NewTab::default()
                        },
                    },
                    T0,
                )
                .expect("tab");
            tabs.extend(store.read(|s| {
                s.tabs
                    .keys()
                    .filter(|id| !had.contains(*id))
                    .cloned()
                    .collect::<Vec<_>>()
            }));
        }
        (window, tabs)
    }

    #[test]
    fn timer_delay_saturates_before_applying_the_retry_floor() {
        assert_eq!(timer_delay(i64::MIN, 2, true), RETRY_FLOOR_MS);
        assert_eq!(timer_delay(i64::MIN, 2, false), 0);
        assert_eq!(timer_delay(i64::MAX, -1, false), i64::MAX);
    }

    #[test]
    fn manual_clean_up_counts_a_tab_as_used_until_you_leave_it() {
        let store = BrowserStore::in_memory(BrowserState::default(), IdGen::with_launch("leave"));
        let (window, tabs) = window_with(
            &store,
            WindowKind::Main,
            &["https://a.test/", "https://b.test/", "https://c.test/"],
        );
        let [a, b, c] = [&tabs[0], &tabs[1], &tabs[2]];
        store
            .dispatch_at(Action::ActivateTab { tab: a.clone() }, T0)
            .expect("on a");
        store
            .dispatch_at(Action::ActivateTab { tab: b.clone() }, T0 + 3 * HOUR)
            .expect("left a for b");
        let due = store.read(|s| clean_up_candidates(s, window.as_str(), 2 * HOUR, T0 + 4 * HOUR));
        assert!(
            !due.contains(a),
            "a was left an hour ago, so it is not two hours stale"
        );
        assert!(!due.contains(b), "b is the active tab");
        assert!(
            due.contains(c),
            "c was opened four hours ago and never used"
        );
        assert_eq!(
            store.read(|s| next_clean_up_at(s, &window, 2 * HOUR, None, None)),
            Some(T0 + 2 * HOUR),
            "c is due first"
        );
    }

    #[test]
    fn a_private_window_keeps_its_own_recently_cleaned_list_until_it_closes() {
        let store = BrowserStore::in_memory(BrowserState::default(), IdGen::with_launch("private"));
        let (main, _) = window_with(
            &store,
            WindowKind::Main,
            &["https://a.test/", "https://b.test/"],
        );
        let (private, _) = window_with(
            &store,
            WindowKind::Incognito,
            &["https://secret.test/", "https://other.test/"],
        );
        let in_window = |window: &WindowId| store.read(|s| s.windows[window].tab_ids.clone());
        let (main_tabs, private_tabs) = (in_window(&main), in_window(&private));
        let stale = |window: &WindowId| {
            store.read(|s| clean_up_candidates(s, window.as_str(), HOUR, T0 + 10 * HOUR))
        };
        let from_private = stale(&private);
        assert!(!from_private.is_empty());
        assert!(from_private.iter().all(|id| private_tabs.contains(id)));
        store
            .dispatch_at(
                Action::CleanUpTabs {
                    tabs: from_private.clone(),
                },
                T0 + 10 * HOUR,
            )
            .expect("clean up");
        let from_main = stale(&main);
        assert!(from_main.iter().all(|id| main_tabs.contains(id)));
        store
            .dispatch_at(
                Action::CleanUpTabs {
                    tabs: from_main.clone(),
                },
                T0 + 10 * HOUR,
            )
            .expect("clean up");
        let state = store.snapshot();
        assert_eq!(
            state.cleaned_tabs_for(private.as_str()).len(),
            from_private.len()
        );
        assert_eq!(state.cleaned_tabs_for(main.as_str()).len(), from_main.len());
        assert!(
            state
                .closed
                .cleaned_tabs
                .iter()
                .all(|c| !c.tab.profile_id.is_incognito()),
            "private tabs never reach the shared list"
        );

        let entry = state.cleaned_tabs_for(private.as_str())[0].id.clone();
        store
            .dispatch_at(
                Action::RestoreClosed {
                    id: entry,
                    window: Some(main.clone()),
                },
                T0 + 11 * HOUR,
            )
            .expect("restore");
        let restored = store.snapshot();
        assert_eq!(
            restored.cleaned_tabs_for(private.as_str()).len(),
            from_private.len() - 1
        );
        assert!(
            restored.windows[&main].tab_ids.iter().all(|id| {
                restored
                    .tabs
                    .get(id)
                    .is_none_or(|t| !t.profile_id.is_incognito())
            }),
            "a private tab comes back in its own window, never the main one"
        );

        store
            .dispatch_at(Action::CloseWindow { window: private }, T0 + 12 * HOUR)
            .expect("close");
        let closed = store.snapshot();
        assert!(
            closed.closed.private_cleaned.is_empty(),
            "the list goes with its window"
        );
        assert_eq!(
            closed.cleaned_tabs_for(main.as_str()).len(),
            from_main.len()
        );
    }

    #[test]
    fn manual_clean_up_keeps_distinct_query_slashes() {
        let store = BrowserStore::in_memory(BrowserState::default(), IdGen::with_launch("queries"));
        let (window, tabs) = window_with(
            &store,
            WindowKind::Main,
            &[
                "https://app.test/x?q=/",
                "https://app.test/x?q=",
                "https://app.test/#/search?q=/",
                "https://app.test/#/search?q=",
                "https://app.test/x/?q=1",
                "https://app.test/x?q=1",
            ],
        );
        let manual = store.read(|s| clean_up_candidates(s, window.as_str(), 24 * HOUR, T0 + HOUR));
        assert_eq!(manual, vec![tabs[4].clone()]);
    }

    #[test]
    fn auto_clean_up_does_not_close_recent_duplicate_or_hash_route_tabs() {
        let store = BrowserStore::in_memory(BrowserState::default(), IdGen::with_launch("recent"));
        let (window, tabs) = window_with(
            &store,
            WindowKind::Main,
            &[
                "https://app.test/#/inbox",
                "https://app.test/#/settings",
                "https://app.test/doc",
                "https://app.test/doc/#",
            ],
        );
        let thirty_days = 30 * 24 * HOUR;
        let half_hour_later = T0 + 30 * 60 * 1000;
        let sweep = store.read(|s| window_sweep(s, &window, thirty_days, None, half_hour_later));
        assert!(
            sweep.tabs.is_empty(),
            "recent duplicate and hash-route tabs must not auto-close before the inactivity window"
        );

        let manual =
            store.read(|s| clean_up_candidates(s, window.as_str(), thirty_days, half_hour_later));
        assert!(!manual.contains(&tabs[0]));
        assert!(!manual.contains(&tabs[1]));
        assert!(manual.contains(&tabs[2]));

        let after_thirty_days = T0 + thirty_days + HOUR;
        let expired =
            store.read(|s| window_sweep(s, &window, thirty_days, None, after_thirty_days));
        assert!(expired.tabs.contains(&tabs[0]));
        assert!(expired.tabs.contains(&tabs[1]));
        assert!(expired.tabs.contains(&tabs[2]));
        assert!(!expired.tabs.contains(&tabs[3]));
    }

    #[test]
    fn family_keys_that_encode_alike_still_share_a_deselection() {
        let mut s = BrowserState::default();
        let mut first = Tab::new(
            TabId::new("t1"),
            WindowId::new("w"),
            ProfileId::new("a\u{1}b"),
            "https://x.example/",
            0,
        );
        first.pin_key = Some("c".into());
        let mut second = Tab::new(
            TabId::new("t2"),
            WindowId::new("w"),
            ProfileId::new("a"),
            "https://y.example/",
            0,
        );
        second.pin_key = Some("b\u{1}c".into());
        let tabs = std::sync::Arc::make_mut(&mut s.tabs);
        tabs.insert(first.id.clone(), std::sync::Arc::new(first));
        tabs.insert(second.id.clone(), std::sync::Arc::new(second));
        let mut deselected = Deselected::default();
        deselected.note(&s, &[TabId::new("t2")], 5);
        assert_eq!(deselected.of("t1"), 5, "both tabs share the encoded family");
        std::sync::Arc::make_mut(&mut s.tabs).shift_remove("t2");
        deselected.note(&s, &[], 9);
        assert_eq!(
            deselected.of("a\u{1}b\u{1}c"),
            5,
            "the family stays while t1 holds it"
        );
    }
}
