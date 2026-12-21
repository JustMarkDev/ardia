use ardia_browsing_core::tab_lifecycle::{CloseSide, LifecyclePolicy, after_close};

use super::*;

#[cfg(test)]
mod successor_tests;

pub const CLOSE_ACTIVATED_TAB_ABOVE: &str = "close_activated_tab_above";
pub const CLOSE_TAB_ABOVE_FALLBACKS: &str = "close_tab_above_fallbacks";
pub const CLOSE_ACTIVATED_TAB_BELOW: &str = "close_activated_tab_below";
pub const CLOSE_TAB_BELOW_FALLBACKS: &str = "close_tab_below_fallbacks";
const FEW_CLOSED_PER_WINDOW: usize = 8;
const FEW_CANDIDATES: usize = 16;

impl BrowserState {
    pub fn close_successor(
        &self,
        window: &WindowId,
        profile: &ProfileId,
        closed: &TabId,
        gone: &HashSet<TabId>,
    ) -> Option<TabId> {
        let w = self.windows.get(window)?;
        let mut scratch = self.clone();
        let ids = IdGen::new(0);
        let tx = Tx::new(&mut scratch, 0, &ids);
        tx.successor(w, profile, closed, gone)
    }
}

impl Tx<'_> {
    fn close_activation(
        &self,
        w: &BrowserWindow,
        closed: &TabId,
        next: Option<&TabId>,
        gone: &HashSet<TabId>,
    ) -> Option<&'static str> {
        let above = match self.s.settings.after_closing_tab {
            AfterClosingTab::TabAbove => true,
            AfterClosingTab::TabBelow => false,
            AfterClosingTab::PreviouslyActive => return None,
        };
        let split_kept = self.s.split_of(closed.as_str()).is_some_and(|split| {
            split
                .tab_ids()
                .iter()
                .any(|p| !gone.contains(p) && self.s.tabs.contains_key(p))
        });
        if split_kept {
            return None;
        }
        let at = |id: &TabId| w.tab_ids.iter().position(|t| t == id);
        let beside = match (next.and_then(at), at(closed)) {
            (Some(next), Some(closed)) => (next < closed) == above,
            _ => false,
        };
        Some(match (above, beside) {
            (true, true) => CLOSE_ACTIVATED_TAB_ABOVE,
            (true, false) => CLOSE_TAB_ABOVE_FALLBACKS,
            (false, true) => CLOSE_ACTIVATED_TAB_BELOW,
            (false, false) => CLOSE_TAB_BELOW_FALLBACKS,
        })
    }

    pub(super) fn is_asleep(&self, id: &TabId) -> bool {
        self.s
            .tabs
            .get(id)
            .is_some_and(|t| matches!(t.page.kind, PageKind::Asleep | PageKind::Frozen { .. }))
    }

    pub(super) fn successor(
        &self,
        w: &BrowserWindow,
        profile: &ProfileId,
        closed: &TabId,
        gone: &HashSet<TabId>,
    ) -> Option<TabId> {
        if let Some(split) = self.s.split_of(closed.as_str()) {
            let panes = split.tab_ids();
            let eligible: Vec<&TabId> = panes
                .iter()
                .filter(|p| {
                    !gone.contains(*p) && self.s.tabs.get(*p).is_some_and(|t| !t.is_unloaded())
                })
                .collect();
            let other = self.most_recent(self.awake_first(eligible).into_iter());
            if other.is_some() {
                return other;
            }
        }
        if self.s.settings.after_closing_tab == AfterClosingTab::PreviouslyActive
            && let Some(top_app) = self.top_app_left_for(w, profile, closed, gone)
        {
            return Some(top_app);
        }
        let order: Vec<&TabId> = w
            .tab_ids
            .iter()
            .filter(|t| {
                self.s
                    .tabs
                    .get(*t)
                    .is_some_and(|t| &t.profile_id == profile)
            })
            .collect();
        let left: Vec<&TabId> = order
            .iter()
            .copied()
            .filter(|t| !gone.contains(*t))
            .filter(|t| !self.s.hidden_empty_card(&self.s.tabs[*t]))
            .collect();
        let pool = if self.s.settings.after_closing_tab == AfterClosingTab::PreviouslyActive {
            left
        } else {
            let regular: Vec<&TabId> = left
                .iter()
                .copied()
                .filter(|t| !self.s.in_pinned_container(t.as_str()) || self.s.tabs[*t].holds_page())
                .collect();
            if !regular.is_empty() || self.s.in_pinned_container(closed.as_str()) {
                regular
            } else {
                let open: Vec<&TabId> = left
                    .iter()
                    .copied()
                    .filter(|t| !self.s.tabs[*t].is_unloaded())
                    .collect();
                if open.is_empty() { left } else { open }
            }
        };
        let at = order.iter().position(|t| *t == closed).unwrap_or(0);
        let first_at: Option<HashMap<&TabId, usize>> = (pool.len() > FEW_CANDIDATES).then(|| {
            let mut first_at = HashMap::with_capacity(order.len());
            for (place, t) in order.iter().enumerate() {
                first_at.entry(*t).or_insert(place);
            }
            first_at
        });
        let place = |t: &TabId| match &first_at {
            Some(first_at) => first_at.get(t).copied().unwrap_or(0),
            None => order.iter().position(|o| *o == t).unwrap_or(0),
        };
        let side = match self.s.settings.after_closing_tab {
            AfterClosingTab::PreviouslyActive => {
                let below = pool.iter().copied().filter(|t| place(t) > at);
                let above = pool.iter().copied().rev().filter(|t| place(t) < at);
                return self.previously_active(below.chain(above));
            }
            AfterClosingTab::TabAbove => CloseSide::Above,
            AfterClosingTab::TabBelow => CloseSide::Below,
        };
        let mut remaining: Vec<&TabId> = pool.iter().copied().filter(|t| place(t) < at).collect();
        let gap = remaining.len();
        remaining.extend(pool.iter().copied().filter(|t| place(t) > at));
        let groups = &self.s.groups;
        let mut ancestors = HashMap::new();
        let mut group = self.s.sidebar_group_of(closed.as_str()).map(|g| &g.id);
        while let Some(id) = group {
            let rank = ancestors.len();
            if ancestors.contains_key(id) {
                break;
            }
            ancestors.insert(id, rank);
            group = groups.get(id).and_then(|g| g.parent_id.as_ref());
        }
        let index = (!ancestors.is_empty()).then(|| crate::groups::group_index_arc(groups));
        let distance = |tab: &&TabId| {
            let Some(index) = index.as_ref() else {
                return 0;
            };
            let mut at = index.innermost.get(*tab);
            for _ in 0..=groups.len() {
                let Some(id) = at else { break };
                if let Some(&rank) = ancestors.get(id) {
                    return rank;
                }
                at = groups.get(id).and_then(|g| g.parent_id.as_ref());
            }
            ancestors.len()
        };
        after_close(&remaining, gap, side, distance, |tab| {
            !self.hidden_in_collapsed_group(tab)
        })
        .map(|tab| (*tab).clone())
    }

    fn previously_active<'a>(&self, nearest: impl Iterator<Item = &'a TabId>) -> Option<TabId> {
        let mut best = None;
        for id in nearest {
            let tab = &self.s.tabs[id];
            let rank = (
                !self.is_asleep(id),
                !tab.is_unloaded(),
                (!tab.unseen).then_some(tab.last_active_at),
            );
            if best.is_none_or(|(prior, _)| rank > prior || (rank == prior && !tab.unseen)) {
                best = Some((rank, id));
            }
        }
        best.map(|(_, id)| id.clone())
    }

    fn top_app_left_for(
        &self,
        w: &BrowserWindow,
        profile: &ProfileId,
        closed: &TabId,
        gone: &HashSet<TabId>,
    ) -> Option<TabId> {
        let top_app_id = self.s.tabs.get(closed)?.close_return_to.as_ref()?;
        let top_app = self.s.tabs.get(top_app_id)?;
        let still_there = !gone.contains(top_app_id)
            && top_app.window_id == w.id
            && &top_app.profile_id == profile
            && crate::pin_share::is_top_app(top_app)
            && !self.is_asleep(top_app_id);
        let shown_last = || {
            w.tab_ids
                .iter()
                .filter(|id| *id != top_app_id && !gone.contains(*id) && !self.is_asleep(id))
                .filter_map(|id| self.s.tabs.get(id))
                .filter(|tab| {
                    &tab.profile_id == profile && !tab.unseen && !self.s.hidden_empty_card(tab)
                })
                .all(|tab| tab.last_active_at <= top_app.last_active_at)
        };
        (still_there && shown_last()).then(|| top_app_id.clone())
    }

    fn forget_returns_to(&mut self, top_apps: &[TabId]) {
        if top_apps.is_empty() {
            return;
        }
        let returning: Vec<TabId> = self
            .s
            .tabs
            .values()
            .filter(|t| {
                t.close_return_to
                    .as_ref()
                    .is_some_and(|to| top_apps.contains(to))
            })
            .map(|t| t.id.clone())
            .collect();
        for id in returning {
            if let Some(t) = self.tab_mut(&id) {
                t.close_return_to = None;
            }
        }
    }

    fn strip_source(
        &self,
        w: &BrowserWindow,
        profile: &ProfileId,
        active: &TabId,
        gone: &HashSet<TabId>,
    ) -> Option<TabId> {
        let detour = w.chrome.strip_detours.get(profile)?;
        let split_pane_survives = self.s.split_of(active.as_str()).is_some_and(|split| {
            let panes = split.tab_ids();
            gone.iter().all(|t| panes.contains(t))
                && panes
                    .iter()
                    .any(|p| !gone.contains(p) && self.s.tabs.contains_key(p))
        });
        if split_pane_survives
            || detour.tab != *active
            || !gone.contains(active)
            || gone.contains(&detour.opener)
            || !crate::strip_mode::returns_to_source(self.s, w.id.as_str())
        {
            return None;
        }
        let source = self.s.tabs.get(&detour.opener)?;
        (source.window_id == w.id
            && source.profile_id == *profile
            && w.tab_ids.contains(&source.id)
            && !self.s.in_pinned_container(source.id.as_str()))
        .then(|| source.id.clone())
    }

    pub(super) fn closed_entry(&self, tab: &Tab, batch: Option<&str>, small: bool) -> ClosedTab {
        let index = self
            .s
            .windows
            .get(&tab.window_id)
            .and_then(|w| w.tab_ids.iter().position(|t| *t == tab.id))
            .unwrap_or(0);
        let profile_index = self
            .s
            .profile_index(&tab.window_id, &tab.profile_id, &tab.id);
        self.closed_entry_at(tab, batch, small, index, profile_index)
    }

    fn closed_entry_at(
        &self,
        tab: &Tab,
        batch: Option<&str>,
        small: bool,
        index: usize,
        profile_index: Option<usize>,
    ) -> ClosedTab {
        let group = self.s.group_of(tab.id.as_str()).map(|g| g.info());
        let parents = group
            .as_ref()
            .map(|g| {
                groups::ancestors(&self.s.groups, g.id.as_str())
                    .iter()
                    .filter_map(|id| self.s.groups.get(id))
                    .map(|g| g.info())
                    .collect()
            })
            .unwrap_or_default();
        ClosedTab {
            kind: crate::closed::ClosedKind::Tab,
            id: self.ids.entry("ct"),
            tab: tab.snapshot(),
            tab_id: Some(tab.id.clone()),
            restore_from: tab.page.pending_restore().map(str::to_owned),
            close_batch: batch.map(str::to_owned),
            window_id: tab.window_id.clone(),
            index,
            profile_index,
            group,
            parents,
            closed_at: self.now,
            pinned_tile: false,
            pin_key: tab.pin_key.clone(),
            small,
            extra: Default::default(),
        }
    }

    pub(super) fn unload_pinned(
        &mut self,
        id: &TabId,
        mut history_lookup: Option<&mut window_ops::HistoryPageLookup<'_>>,
    ) -> Option<ClosedTab> {
        let tab = self.s.tabs.get(id).cloned()?;
        self.settle_peeks(&HashSet::from([id.clone()]));
        let entry = (tab.page.has_page() && !tab.url.is_empty()).then(|| ClosedTab {
            pinned_tile: true,
            group: None,
            parents: Vec::new(),
            ..self.closed_entry(&tab, None, false)
        });
        let reset = pin_homes::reopens_at_pinned_url(&self.s.settings, &tab);
        let away = pin_homes::away_from_home(&tab);
        if tab.page.has_page() && away {
            self.out.counts.push(if reset {
                (pin_homes::PINNED_CLOSES_BACK_TO_PINNED_URL, 1)
            } else {
                (pin_homes::PINNED_CLOSES_KEPT_LAST_PAGE, 1)
            });
        }
        let home = tab.pinned_url.clone().filter(|_| reset && away);
        let seen = home.as_deref().and_then(|home| {
            match history_lookup.as_mut() {
                Some(lookup) => lookup.find(home),
                None => self
                    .s
                    .history_of(&tab.profile_id)
                    .and_then(|h| window_ops::find_history_page(h, home)),
            }
            .map(|e| (e.title.clone(), e.favicon.clone()))
        });
        if let Some(t) = self.tab_mut(id) {
            let wake = if home.is_none() {
                t.page
                    .pending_restore()
                    .map(|key| crate::model::restore_id(&TabId::new(key)))
            } else {
                None
            };
            if let Some(home) = home {
                t.url = home;
            }
            if let Some((title, favicon)) = seen {
                t.title = title;
                t.favicon = favicon.or(t.favicon.take());
            }
            t.page = TabPage {
                kind: PageKind::Asleep,
                wake,
                nav: None,
                nav_seq: 0,
                made_by: None,
            };
            t.live = Default::default();
        }
        entry
    }

    fn copy_kept_page(&mut self, kept: &TabId, unloading: &HashSet<TabId>) {
        let Some(kept) = self.s.tabs.get(kept).cloned() else {
            return;
        };
        let copies: Vec<TabId> = self
            .s
            .tabs
            .values()
            .filter(|o| {
                o.id != kept.id
                    && !unloading.contains(&o.id)
                    && o.profile_id == kept.profile_id
                    && o.pin_key() == kept.pin_key()
                    && !o.page.has_page()
                    && o.url != kept.url
            })
            .map(|o| o.id.clone())
            .collect();
        for id in copies {
            let _ = self.edit_tab(&id, Topics::TABS, false, |e| {
                e.url = kept.url.clone();
                e.title = kept.title.clone();
                e.favicon = kept.favicon.clone();
                e.pinned_favicon = kept.pinned_favicon.clone();
                if matches!(
                    e.page.kind,
                    PageKind::Idle | PageKind::Asleep | PageKind::Frozen { .. }
                ) {
                    e.page.wake = None;
                }
            });
        }
    }

    pub(crate) fn remove_tabs(&mut self, ids: &[TabId], record: bool) -> Vec<ClosedTab> {
        self.remove_tabs_after(ids, record, None)
    }

    pub(super) fn above_group_pick(&self, g: &TabGroup) -> Option<(WindowId, ProfileId, TabId)> {
        let w = self.s.windows.get(&g.window_id)?;
        let was = w.active_tab_ids.get(&g.profile_id)?;
        if !g.tab_ids.contains(was) {
            return None;
        }
        let order: Vec<&TabId> = w
            .tab_ids
            .iter()
            .filter(|t| {
                self.s
                    .tabs
                    .get(*t)
                    .is_some_and(|t| t.profile_id == g.profile_id)
                    && !self.s.in_pinned_container(t.as_str())
            })
            .collect();
        let at = g
            .tab_ids
            .first()
            .and_then(|f| order.iter().position(|t| *t == f))
            .unwrap_or(0);
        let eligible = |t: &&TabId| {
            !g.tab_ids.contains(t) && self.s.tabs.get(*t).is_some_and(|t| !t.is_unloaded())
        };
        let mut remaining: Vec<&TabId> = order[..at].iter().copied().filter(eligible).collect();
        let gap = remaining.len();
        remaining.extend(order[at..].iter().copied().filter(eligible));
        let pick = after_close(
            &remaining,
            gap,
            LifecyclePolicy::desktop().close_side,
            |t| usize::from(self.is_asleep(t)),
            |_| true,
        )?;
        Some((g.window_id.clone(), g.profile_id.clone(), (*pick).clone()))
    }

    pub(super) fn remove_tabs_after(
        &mut self,
        ids: &[TabId],
        record: bool,
        group_pick: Option<(WindowId, ProfileId, TabId)>,
    ) -> Vec<ClosedTab> {
        let gone: HashSet<TabId> = ids
            .iter()
            .filter(|id| self.s.tabs.contains_key(*id))
            .cloned()
            .collect();
        if gone.is_empty() {
            return Vec::new();
        }
        let batch = (gone.len() > 1).then(|| self.ids.next("batch"));
        let mut closed = Vec::new();
        let windows: Vec<_> = self
            .s
            .windows
            .values()
            .filter_map(|w| {
                let first = w.tab_ids.iter().position(|id| gone.contains(id))?;
                Some((w.clone(), first))
            })
            .collect();
        let bulk = gone.len() > windows.len().max(1).saturating_mul(FEW_CLOSED_PER_WINDOW);
        for (w, first) in &windows {
            let current = record
                && self
                    .s
                    .windows
                    .get(&w.id)
                    .is_some_and(|current| Arc::ptr_eq(current, w));
            let mut later = Vec::new();
            if record {
                later.extend(
                    w.tab_ids[first + 1..]
                        .iter()
                        .enumerate()
                        .filter(|(_, id)| gone.contains(*id))
                        .map(|(at, _)| first + 1 + at),
                );
                let mut positions = (current && later.len() >= FEW_CLOSED_PER_WINDOW)
                    .then(ClosedTabPositions::default);
                for at in std::iter::once(*first).chain(later.iter().copied()) {
                    let id = &w.tab_ids[at];
                    let tab = &self.s.tabs[id];
                    if !tab.url.is_empty() || tab.is_pinned() {
                        let small = w.kind == WindowKind::LittleArdia;
                        let entry = if let Some(positions) = &mut positions
                            && tab.window_id == w.id
                            && &tab.id == id
                        {
                            let (index, profile_index) =
                                positions.record(self.s, &w.tab_ids, at, &tab.profile_id);
                            self.closed_entry_at(
                                tab,
                                batch.as_deref(),
                                small,
                                index,
                                Some(profile_index),
                            )
                        } else {
                            self.closed_entry(tab, batch.as_deref(), small)
                        };
                        closed.push(entry);
                    }
                }
            }
            let successors: Vec<(ProfileId, Option<TabId>)> = w
                .active_tab_ids
                .iter()
                .filter(|(_, active)| gone.contains(*active))
                .map(|(p, active)| {
                    let picked = group_pick
                        .as_ref()
                        .filter(|(window, profile, _)| *window == w.id && profile == p)
                        .map(|(_, _, tab)| tab.clone());
                    let next = self.strip_source(w, p, active, &gone).or(picked);
                    if next.is_some() {
                        return (p.clone(), next);
                    }
                    let next = self.successor(w, p, active, &gone);
                    if *p == w.profile_id
                        && let Some(field) = self.close_activation(w, active, next.as_ref(), &gone)
                    {
                        self.out.counts.push((field, 1));
                    }
                    (p.clone(), next)
                })
                .collect();
            let returned: Vec<(ProfileId, TabId)> = successors
                .iter()
                .filter_map(|(p, next)| {
                    let next = next.as_ref()?;
                    w.chrome
                        .strip_detours
                        .get(p)
                        .filter(|d| d.opener == *next && gone.contains(&d.tab))
                        .map(|_| (p.clone(), next.clone()))
                })
                .collect();
            if returned.iter().any(|(p, _)| *p == w.profile_id) {
                self.out.counts.push(("tab_strip_returns_to_source", 1));
            }
            if let Some(win) = self.window_mut(&w.id) {
                if current {
                    remove_closed_rows(&mut win.tab_ids, *first, &later);
                } else {
                    win.tab_ids.retain(|t| !gone.contains(t));
                }
                for (profile, source) in returned {
                    win.chrome.strip_detours.shift_remove(&profile);
                    win.chrome.strip_returns.insert(profile, source);
                }
                for (profile, next) in successors {
                    match next {
                        Some(next) => {
                            win.active_tab_ids.insert(profile, next);
                        }
                        None => {
                            win.active_tab_ids.shift_remove(&profile);
                        }
                    }
                }
            }
        }
        self.settle_peeks(&gone);
        let tabs = Arc::make_mut(&mut self.s.tabs);
        let mut cleared = Vec::new();
        tabs.retain(|id, tab| {
            if gone.contains(id) {
                return false;
            }
            if tab.opener_id.as_ref().is_some_and(|o| gone.contains(o)) {
                Arc::make_mut(tab).opener_id = None;
                cleared.push(id.clone());
            }
            true
        });
        for id in cleared {
            self.note_tab(&id, Topics::TABS, false);
        }
        if !bulk {
            for id in &gone {
                self.note_tab(id, Topics::TABS, false);
            }
        } else {
            self.out.changes.note(Topics::TABS, false);
            let changed = &mut self.out.changes.tabs;
            let noted: HashSet<&TabId> = changed.iter().filter_map(|id| gone.get(id)).collect();
            changed.reserve(gone.len() - noted.len());
            changed.extend(gone.iter().filter(|id| !noted.contains(id)).cloned());
        }
        let groups = groups::leave_groups(&self.s.groups, &gone);
        if groups != *self.s.groups {
            let mut unpinned_survivors: Vec<WindowId> = Vec::new();
            for g in self.s.groups.values() {
                if g.pinned
                    && !groups.contains_key(&g.id)
                    && g.tab_ids.iter().any(|t| !gone.contains(t))
                    && !unpinned_survivors.contains(&g.window_id)
                {
                    unpinned_survivors.push(g.window_id.clone());
                }
            }
            self.set_groups(groups);
            for window in &unpinned_survivors {
                self.reorder_window(window);
            }
        }
        self.detach_closed_from_splits(&gone);
        for (w, _) in windows {
            if let Some(active) = self
                .s
                .windows
                .get(&w.id)
                .and_then(|w| w.active_tab().cloned())
                && (self.s.tabs.get(&active).is_some_and(|t| t.page.is_asleep())
                    || Some(&active) != w.active_tab())
            {
                self.activate(&active);
            }
        }
        if record && !closed.is_empty() {
            self.closed_mut().push_tabs(closed.iter().cloned());
        }
        closed
    }

    pub(super) fn replacement_tab(
        &mut self,
        window: &WindowId,
        spec: NewTab,
    ) -> Result<TabId, ActionError> {
        let shown = !spec.background;
        let tab = self.new_tab(window, spec)?;
        if shown {
            self.out.replacement_tabs.push(tab.clone());
        }
        Ok(tab)
    }

    pub(super) fn close_tabs(&mut self, ids: &[TabId], last_closes_window: bool) {
        let front_closed = match ids {
            [only] => self
                .s
                .tabs
                .get(only)
                .and_then(|t| self.s.windows.get(&t.window_id))
                .filter(|w| w.active_tab() == Some(only))
                .map(|w| (w.id.clone(), self.s.tabs.clone())),
            _ => None,
        };
        self.close_tabs_recording(ids, last_closes_window, true);
        let Some((window, before)) = front_closed else {
            return;
        };
        let woke = self
            .s
            .windows
            .get(&window)
            .and_then(|w| w.active_tab())
            .filter(|next| !ids.contains(*next))
            .and_then(|next| before.get(next))
            .is_some_and(|next| next.page.is_asleep());
        if woke {
            self.out.counts.push(("closes_woke_sleeping_tab", 1));
        }
    }

    pub(super) fn cancel_fresh_tab(
        &mut self,
        tab: &TabId,
        previous: &TabId,
    ) -> Result<(), ActionError> {
        if !self.s.fresh_tab_returns_to(tab.as_str(), previous.as_str()) {
            return Err(ActionError::Invalid(
                "the new tab is no longer blank or has nowhere to go back to",
            ));
        }
        self.switch_to(previous);
        let window = self.s.tabs.get(previous).map(|t| t.window_id.clone());
        let landed = window
            .and_then(|window| self.s.active_tab(window.as_str()))
            .is_some_and(|active| active.id == *previous);
        if !landed {
            return Err(ActionError::Invalid(
                "the tab to go back to could not be brought forward",
            ));
        }
        self.remove_tabs(std::slice::from_ref(tab), false);
        self.out.tab = Some(previous.clone());
        Ok(())
    }

    pub(super) fn close_tabs_closed_elsewhere(&mut self, ids: &[TabId]) {
        let regular: Vec<TabId> = ids
            .iter()
            .filter(|id| self.s.tabs.contains_key(*id) && !self.s.in_pinned_container(id.as_str()))
            .cloned()
            .collect();
        self.close_tabs_recording(&regular, false, true);
    }

    pub(super) fn close_tabs_recording(
        &mut self,
        ids: &[TabId],
        last_closes_window: bool,
        record: bool,
    ) {
        self.close_tabs_keeping(ids, last_closes_window, record, &HashSet::new());
    }

    pub(super) fn close_tabs_keeping(
        &mut self,
        ids: &[TabId],
        last_closes_window: bool,
        record: bool,
        keep: &HashSet<TabId>,
    ) {
        let peeks: Vec<WindowId> = ids
            .iter()
            .filter_map(|id| self.s.tabs.get(id))
            .filter(|t| t.live.peek)
            .map(|t| t.window_id.clone())
            .collect();
        for window in peeks {
            let _ = self.close_peek(&window);
        }
        let (pinned, regular): (Vec<TabId>, Vec<TabId>) = ids
            .iter()
            .filter(|id| self.s.tabs.contains_key(*id))
            .cloned()
            .partition(|id| record && self.s.in_pinned_container(id.as_str()));
        let left_top_apps = self.pinned_panes(&pinned);
        self.forget_returns_to(&left_top_apps);
        self.close_pinned(&pinned);
        let gone: HashSet<&TabId> = regular.iter().collect();
        let mut emptied = Vec::new();
        for w in self.s.windows.values() {
            let view: Vec<&TabId> = w
                .tab_ids
                .iter()
                .filter(|t| {
                    self.s
                        .tabs
                        .get(*t)
                        .is_some_and(|t| t.profile_id == w.profile_id)
                })
                .collect();
            if view.iter().any(|t| gone.contains(t))
                && view.iter().all(|t| {
                    gone.contains(t)
                        || (!keep.contains(*t)
                            && self
                                .s
                                .tabs
                                .get(*t)
                                .is_some_and(|t| self.s.ignored_on_close(t)))
                })
            {
                let closing_new_tabs = view.iter().filter(|t| gone.contains(*t)).all(|id| {
                    self.s
                        .tabs
                        .get(*id)
                        .is_some_and(|t| self.s.is_untouched_new_tab(t))
                });
                let closes = (last_closes_window && !self.s.last_tab_keeps_window)
                    || w.kind == WindowKind::LittleArdia;
                let shows_next = closes
                    .then(|| {
                        self.s.profile_shown_after_closing(
                            w,
                            |t| gone.contains(t),
                            closing_new_tabs,
                        )
                    })
                    .flatten();
                emptied.push((w.id.clone(), closes, shows_next));
            }
        }
        let mut switched = 0;
        for (window, closes, shows_next) in emptied {
            match (closes, shows_next) {
                (true, Some((profile, landing))) => {
                    if self.show_profile_left_open(&window, &profile, &landing) {
                        switched += 1;
                    } else {
                        self.close_window(&window, false);
                    }
                }
                (true, None) => {
                    self.close_window(&window, false);
                }
                (false, _) => {
                    let _ = self.replacement_tab(&window, NewTab::default());
                }
            }
        }
        self.remove_tabs(&regular, record);
        self.forget_returns_to(&left_top_apps);
        if switched > 0 {
            self.out
                .counts
                .push(("last_profile_tab_closes_show_next_profile", switched));
        }
    }

    fn show_profile_left_open(
        &mut self,
        window: &WindowId,
        profile: &ProfileId,
        landing: &TabId,
    ) -> bool {
        let Some(emptied) = self.s.windows.get(window).map(|w| w.profile_id.clone()) else {
            return false;
        };
        if let Some(w) = self.window_mut(window) {
            w.active_tab_ids.insert(profile.clone(), landing.clone());
        }
        if self.switch_profile(window, profile).is_err() {
            return false;
        }
        if let Some(w) = self.window_mut(window) {
            w.emptied_profiles
                .retain(|e| e.profile_id != emptied && e.profile_id != *profile);
            w.emptied_profiles.push(crate::windows::EmptiedProfile {
                profile_id: emptied,
                window_id: window.clone(),
            });
        }
        true
    }

    pub(super) fn clean_up_tabs(&mut self, ids: &[TabId]) {
        let open = crate::tab_use::KeptOpen::of(self.s);
        let ids: Vec<TabId> = ids
            .iter()
            .filter(|id| self.s.tabs.contains_key(*id) && !open.keeps(id))
            .cloned()
            .collect();
        if ids.is_empty() {
            return;
        }
        let batch = (ids.len() > 1).then(|| self.ids.next("batch"));
        let mut lists: Vec<(Option<WindowId>, Vec<ClosedTab>)> = Vec::new();
        for tab in ids.iter().filter_map(|id| self.s.tabs.get(id)) {
            let kind = self.s.windows.get(&tab.window_id).map(|w| w.kind);
            let entry =
                self.closed_entry(tab, batch.as_deref(), kind == Some(WindowKind::LittleArdia));
            let list = (kind == Some(WindowKind::Incognito)).then(|| tab.window_id.clone());
            match lists.iter_mut().find(|(owner, _)| *owner == list) {
                Some((_, entries)) => entries.push(entry),
                None => lists.push((list, vec![entry])),
            }
        }
        self.remove_tabs(&ids, false);
        let now = self.now;
        for (private_window, entries) in lists {
            self.closed_mut()
                .push_cleaned_batch(private_window.as_ref(), entries, now);
        }
    }

    pub(super) fn restore_index(&self, window: &WindowId, entry: &ClosedTab) -> Option<usize> {
        let earlier = |same_profile: bool, index: usize| {
            entry.close_batch.as_deref().map_or(0, |batch| {
                self.s
                    .closed
                    .tabs
                    .iter()
                    .chain(self.s.closed.cleaned_tabs.iter())
                    .chain(
                        self.s
                            .closed
                            .private_cleaned
                            .get(window)
                            .into_iter()
                            .flatten(),
                    )
                    .filter(|other| {
                        other.id != entry.id
                            && other.close_batch.as_deref() == Some(batch)
                            && other.window_id == entry.window_id
                            && (!same_profile || other.tab.profile_id == entry.tab.profile_id)
                            && if same_profile {
                                other.profile_index.is_some_and(|opi| opi < index)
                            } else {
                                other.index < index
                            }
                    })
                    .count()
            })
        };
        match entry.profile_index {
            Some(pi) => self.index_for_profile_index(
                window,
                &entry.tab.profile_id,
                pi.saturating_sub(earlier(true, pi)),
            ),
            None => Some(entry.index.saturating_sub(earlier(false, entry.index))),
        }
    }

    pub(super) fn is_tile(&self, id: &TabId) -> bool {
        self.s
            .tabs
            .get(id)
            .is_some_and(|t| t.pin.as_ref().is_some_and(TabPin::is_tile))
    }

    pub(super) fn pinned_panes(&self, ids: &[TabId]) -> Vec<TabId> {
        let mut out = ids.to_vec();
        for id in ids {
            for pane in self
                .s
                .split_of(id.as_str())
                .map(|s| s.tab_ids())
                .unwrap_or_default()
            {
                if self.s.in_pinned_container(pane.as_str()) {
                    push_unique(&mut out, &pane);
                }
            }
        }
        out
    }

    pub(super) fn with_top_app(&self, id: &TabId) -> bool {
        self.pinned_panes(std::slice::from_ref(id))
            .iter()
            .any(|p| self.is_tile(p))
    }

    pub(super) fn kept_with_top_app(&self, id: &TabId) -> bool {
        self.s.in_pinned_container(id.as_str()) && self.with_top_app(id)
    }

    pub(super) fn most_recent<'t>(&self, ids: impl Iterator<Item = &'t TabId>) -> Option<TabId> {
        let mut best: Option<&TabId> = None;
        for id in ids {
            let Some(tab) = self.s.tabs.get(id) else {
                continue;
            };
            let better = best
                .and_then(|b| self.s.tabs.get(b))
                .is_none_or(|b| (!tab.unseen, tab.last_active_at) > (!b.unseen, b.last_active_at));
            if better {
                best = Some(id);
            }
        }
        best.cloned()
    }

    pub(super) fn awake_first<'t>(&self, ids: Vec<&'t TabId>) -> Vec<&'t TabId> {
        let awake: Vec<&TabId> = ids.iter().copied().filter(|t| !self.is_asleep(t)).collect();
        if awake.is_empty() { ids } else { awake }
    }

    pub(super) fn other_pane(&self, id: &TabId, closing: &HashSet<TabId>) -> Option<TabId> {
        let panes = self
            .s
            .split_of(id.as_str())
            .map(|s| s.tab_ids())
            .unwrap_or_default();
        let eligible: Vec<&TabId> = panes
            .iter()
            .filter(|p| {
                !closing.contains(*p) && self.s.tabs.get(*p).is_some_and(|t| !t.is_unloaded())
            })
            .collect();
        self.most_recent(self.awake_first(eligible).into_iter())
    }

    pub(super) fn last_regular_tab(
        &self,
        w: &BrowserWindow,
        id: &TabId,
        closing: &HashSet<TabId>,
    ) -> Option<TabId> {
        let profile = self.s.tabs.get(id)?.profile_id.clone();
        let candidates: Vec<&TabId> = w
            .tab_ids
            .iter()
            .filter(|t| !closing.contains(*t) && !self.s.in_pinned_container(t.as_str()))
            .filter(|t| self.s.tabs.get(*t).is_some_and(|t| t.profile_id == profile))
            .collect();
        let panes = self
            .s
            .split_of(id.as_str())
            .map(|s| s.tab_ids())
            .unwrap_or_default();
        let partners: Vec<&TabId> = candidates
            .iter()
            .copied()
            .filter(|t| panes.contains(t))
            .collect();
        let awake_partners: Vec<&TabId> = partners
            .iter()
            .copied()
            .filter(|t| !self.is_asleep(t))
            .collect();
        let awake_candidates: Vec<&TabId> = candidates
            .iter()
            .copied()
            .filter(|t| !self.is_asleep(t))
            .collect();
        let pool = if !awake_partners.is_empty() {
            awake_partners
        } else if !awake_candidates.is_empty() {
            awake_candidates
        } else if !partners.is_empty() {
            partners
        } else {
            candidates
        };
        self.most_recent(pool.into_iter())
    }

    fn hidden_in_collapsed_group(&self, tab: &TabId) -> bool {
        let Some(group) = self
            .s
            .sidebar_group_of(tab.as_str())
            .filter(|g| g.collapsed)
        else {
            return false;
        };
        let shown = group.shown_tab_ids.as_deref().unwrap_or_default();
        if shown.contains(tab) {
            return false;
        }
        let panes = crate::tidy::split_row_panes(self.s, tab);
        !panes.contains(tab) || !panes.iter().any(|pane| shown.contains(pane))
    }

    fn beside_live_pinned_tab(
        &self,
        w: &BrowserWindow,
        id: &TabId,
        closing: &HashSet<TabId>,
    ) -> Option<TabId> {
        let side = match self.s.settings.after_closing_tab {
            AfterClosingTab::TabAbove => CloseSide::Above,
            AfterClosingTab::TabBelow => CloseSide::Below,
            AfterClosingTab::PreviouslyActive => return None,
        };
        let profile = &self.s.tabs.get(id)?.profile_id;
        let same_section_tile = self.is_tile(id);
        let order: Vec<&TabId> = w
            .tab_ids
            .iter()
            .filter(|t| {
                self.s
                    .tabs
                    .get(*t)
                    .is_some_and(|t| &t.profile_id == profile)
                    && self.s.in_pinned_container(t.as_str())
                    && self.is_tile(t) == same_section_tile
            })
            .collect();
        let at = order.iter().position(|t| *t == id)?;
        let eligible = |t: &&TabId| {
            !closing.contains(*t)
                && self.s.tabs.get(*t).is_some_and(|tab| tab.holds_page())
                && !self.hidden_in_collapsed_group(t)
        };
        let mut remaining: Vec<&TabId> = order[..at].iter().copied().filter(eligible).collect();
        let gap = remaining.len();
        remaining.extend(order[at + 1..].iter().copied().filter(eligible));
        after_close(
            &remaining,
            gap,
            side,
            |t| usize::from(self.is_asleep(t)),
            |_| true,
        )
        .map(|t| (*t).clone())
    }

    pub(super) fn last_live_pinned_tab(
        &self,
        w: &BrowserWindow,
        id: &TabId,
        closing: &HashSet<TabId>,
        skip_top_apps: bool,
    ) -> Option<TabId> {
        let profile = self.s.tabs.get(id)?.profile_id.clone();
        let live: Vec<&TabId> = w
            .tab_ids
            .iter()
            .filter(|t| !closing.contains(*t) && self.s.in_pinned_container(t.as_str()))
            .filter(|t| {
                self.s
                    .tabs
                    .get(*t)
                    .is_some_and(|t| t.profile_id == profile && t.holds_page())
            })
            .filter(|t| !(skip_top_apps && self.kept_with_top_app(t)))
            .collect();
        self.most_recent(self.awake_first(live).into_iter())
    }

    pub(super) fn close_pinned(&mut self, asked: &[TabId]) {
        if asked.is_empty() {
            return;
        }
        let unloading: Vec<TabId> =
            crate::pin_share::with_shared_family(self.s, &self.pinned_panes(asked))
                .into_iter()
                .filter(|id| self.s.in_pinned_container(id.as_str()))
                .collect();
        if unloading.is_empty() {
            return;
        }
        let mut closing: HashSet<TabId> = asked.iter().cloned().collect();
        closing.extend(unloading.iter().cloned());
        let gone: HashSet<TabId> = unloading.iter().cloned().collect();
        let windows: Vec<Arc<BrowserWindow>> = self.s.windows.values().cloned().collect();
        let mut unloaded = Vec::new();
        if unloading.len() > 1 {
            let mut histories: HashMap<ProfileId, Arc<History>> = HashMap::new();
            for id in &unloading {
                if let Some(tab) = self.s.tabs.get(id)
                    && !histories.contains_key(&tab.profile_id)
                    && let Some(history) = self.s.history_of(&tab.profile_id)
                {
                    histories.insert(tab.profile_id.clone(), Arc::clone(history));
                }
            }
            let mut lookups: HashMap<ProfileId, window_ops::HistoryPageLookup<'_>> = histories
                .iter()
                .map(|(profile, history)| {
                    (profile.clone(), window_ops::HistoryPageLookup::new(history))
                })
                .collect();
            for id in &unloading {
                let profile = self.s.tabs.get(id).map(|t| t.profile_id.clone());
                let lookup = profile.as_ref().and_then(|p| lookups.get_mut(p));
                if let Some(entry) = self.unload_pinned(id, lookup) {
                    unloaded.push(entry);
                }
            }
        } else {
            for id in &unloading {
                if let Some(entry) = self.unload_pinned(id, None) {
                    unloaded.push(entry);
                }
            }
        }
        let batch: HashSet<TabId> = unloading.iter().cloned().collect();
        for id in &unloading {
            let keeps = self
                .s
                .tabs
                .get(id)
                .is_some_and(|t| !pin_homes::reopens_at_pinned_url(&self.s.settings, t));
            if keeps {
                self.copy_kept_page(id, &batch);
            }
        }
        if !unloaded.is_empty() {
            self.closed_mut().push_tabs(unloaded);
        }
        let mut planned: Vec<(WindowId, ProfileId, bool, Option<TabId>)> = Vec::new();
        for w in &windows {
            for (profile, active) in w.active_tab_ids.iter().filter(|(_, a)| gone.contains(*a)) {
                let shown = *profile == w.profile_id;
                let top_app = self.with_top_app(active);
                let inside_split = self
                    .s
                    .split_of(active.as_str())
                    .is_some_and(|s| s.tab_ids().iter().any(|p| !closing.contains(p)));
                let beside = (!inside_split)
                    .then(|| self.beside_live_pinned_tab(w, active, &closing))
                    .flatten();
                let row = (!top_app)
                    .then(|| {
                        self.other_pane(active, &closing)
                            .or(beside.clone())
                            .or_else(|| self.last_live_pinned_tab(w, active, &closing, true))
                    })
                    .flatten()
                    .or(beside);
                let replacement = row
                    .or_else(|| self.last_regular_tab(w, active, &closing))
                    .or_else(|| self.last_live_pinned_tab(w, active, &closing, false));
                planned.push((w.id.clone(), profile.clone(), shown, replacement));
            }
        }
        let leaving_splits: HashSet<TabId> = gone
            .iter()
            .filter(|id| {
                !self
                    .s
                    .split_of(id.as_str())
                    .is_some_and(|s| s.tab_ids().iter().all(|p| gone.contains(p)))
            })
            .cloned()
            .collect();
        self.detach_unloaded_from_splits(&leaving_splits);
        for (window, profile, shown, replacement) in planned {
            let replacement = match replacement {
                Some(tab) => tab,
                None => match self.replacement_tab(
                    &window,
                    NewTab {
                        profile: Some(profile.clone()),
                        background: !shown,
                        ..NewTab::default()
                    },
                ) {
                    Ok(tab) => tab,
                    Err(_) => continue,
                },
            };
            if shown {
                self.activate(&replacement);
            } else if let Some(win) = self.window_mut(&window) {
                win.active_tab_ids.insert(profile, replacement);
            }
        }
    }
}

fn remove_closed_rows(tabs: &mut Vec<TabId>, first: usize, later: &[usize]) {
    let end = later.last().copied().unwrap_or(first) + 1;
    if end - first == later.len() + 1 {
        tabs.drain(first..end);
        return;
    }
    let mut at = 0;
    let mut removed = std::iter::once(first)
        .chain(later.iter().copied())
        .peekable();
    tabs.retain(|_| {
        let keep = removed.next_if_eq(&at).is_none();
        at += 1;
        keep
    });
}

#[derive(Default)]
struct ClosedTabPositions<'a> {
    next: usize,
    by_profile: HashMap<&'a ProfileId, usize>,
    recorded: HashMap<&'a TabId, (usize, usize)>,
}

impl<'a> ClosedTabPositions<'a> {
    fn record(
        &mut self,
        state: &'a BrowserState,
        order: &'a [TabId],
        at: usize,
        profile: &ProfileId,
    ) -> (usize, usize) {
        *self.recorded.entry(&order[at]).or_insert_with(|| {
            for id in &order[self.next..at] {
                if let Some(tab) = state.tabs.get(id) {
                    *self.by_profile.entry(&tab.profile_id).or_default() += 1;
                }
            }
            self.next = at;
            (at, self.by_profile.get(profile).copied().unwrap_or(0))
        })
    }
}
