use super::*;
use crate::tabs::pins::pin_address;

impl NewTab {
    pub const PROFILE_MOVED: &'static str = "the window shows another profile now";

    pub fn restoring(snapshot: TabSnapshot) -> Self {
        NewTab {
            profile: Some(snapshot.profile_id.clone()),
            snapshot: Some(Box::new(snapshot)),
            ..NewTab::default()
        }
    }
}

impl Tx<'_> {
    pub(crate) fn new_tab(
        &mut self,
        window: &WindowId,
        mut spec: NewTab,
    ) -> Result<TabId, ActionError> {
        let w = self.require_window(window)?;
        spec.opener = spec.opener.and_then(|o| self.page_under_peek(o));
        if !w.kind.has_tabs() {
            return Err(ActionError::Invalid("this window doesn't hold tabs"));
        }
        if spec
            .require_profile
            .as_ref()
            .is_some_and(|p| *p != w.profile_id)
        {
            return Err(ActionError::Invalid(NewTab::PROFILE_MOVED));
        }
        let profile = if w.kind == WindowKind::Incognito {
            w.profile_id.clone()
        } else {
            spec.profile
                .filter(|p| self.s.profiles.contains_key(p))
                .unwrap_or_else(|| w.profile_id.clone())
        };
        spec.background |= spec.by_page && profile != w.profile_id;
        if spec.opener.is_some() && !spec.background {
            self.forget_openers(window, &profile);
        }
        let shown_before = w.active_tab_ids.get(&profile).cloned();
        let shown_top_app = shown_before
            .as_ref()
            .filter(|_| !spec.background)
            .and_then(|id| self.shown_top_app(id));
        let id = self.ids.tab();
        let opener = spec
            .opener
            .clone()
            .filter(|_| w.kind != WindowKind::LittleArdia);
        let inherited_container = spec.container.clone().or_else(|| {
            spec.opener
                .as_ref()
                .and_then(|opener| self.s.tabs.get(opener))
                .filter(|opener| opener.profile_id == profile)
                .and_then(|opener| opener.container_id.clone())
        });
        let mut tab = Tab::new(id.clone(), window.clone(), profile.clone(), "", self.now);
        tab.zoom = self.s.settings.page_zoom();
        match spec.snapshot {
            Some(snapshot) => {
                tab.apply_snapshot(*snapshot, self.now);
                tab.profile_id = profile.clone();
                tab.page = TabPage::IDLE;
            }
            None => {
                if let Some(url) = spec.url.as_deref().map(|u| self.resolve_url(u))
                    && !url.is_empty()
                {
                    tab.url = url;
                    tab.page = TabPage::loaded_at(&tab.url);
                    tab.live.opening_started_at = Some(self.now);
                }
            }
        }
        let container = inherited_container.or_else(|| tab.container_id.take());
        tab.container_id = self.owned_container(&profile, container);
        if spec.pin.is_some() {
            tab.pin = spec.pin;
        }
        if profile.is_incognito() {
            tab.pin = None;
        }
        if tab.pin.is_some() {
            if let Some(home) = spec
                .pinned_url
                .as_deref()
                .and_then(|u| pin_address(&self.resolve_url(u)))
            {
                tab.pinned_url = Some(home);
            } else if tab.pinned_url.is_none() {
                tab.pinned_url = crate::tabs::pins::pin_address(&tab.url);
            }
        }
        tab.opener_id = spec.opener.clone();
        tab.link_opener_id = spec.opener.clone();
        tab.live.opened_by_page = spec.by_page;
        tab.close_return_to = shown_top_app.filter(|_| tab.pin.is_none());
        tab.unseen = spec.background;
        let adjacent = self.batch_tail.take().filter(|(tail, index)| {
            spec.index.is_none()
                && spec.after.as_ref() == Some(tail)
                && w.tab_ids.get(*index) == Some(tail)
                && !tab.pin.as_ref().is_some_and(TabPin::is_tile)
                && self
                    .s
                    .tabs
                    .get(tail)
                    .is_some_and(|prev| prev.profile_id == profile && prev.pin == tab.pin)
        });
        if let Some((_, index)) = adjacent {
            spec.index = Some(index + 1);
        }
        let index =
            spec.index.unwrap_or_else(|| {
                let same_profile =
                    |id: &TabId| self.s.tabs.get(id).is_some_and(|t| t.profile_id == profile);
                if tab.pin.is_some() {
                    let row_after = tab
                        .pin
                        .as_ref()
                        .is_some_and(TabPin::is_row)
                        .then_some(spec.after.as_ref())
                        .flatten()
                        .filter(|id| {
                            w.tab_ids.contains(id) && same_profile(id) && self.lane_of(id) == 1
                        });
                    if let Some(after) = row_after {
                        self.outside_split(&w, self.after_panes_in_section(&w, after))
                    } else {
                        w.tab_ids
                            .iter()
                            .rposition(|t| self.s.tabs.get(t).is_some_and(|t| t.is_pinned()))
                            .map_or(0, |i| i + 1)
                    }
                } else if let Some(after) = spec.after.as_ref().filter(|id| {
                    w.tab_ids.contains(id) && same_profile(id) && self.lane_of(id) == 2
                }) {
                    self.outside_split(&w, self.after_panes_in_section(&w, after))
                } else {
                    self.insertion_index(&w, &tab, spec.background)
                }
            });
        drop(w);
        Arc::make_mut(&mut self.s.tabs).insert(id.clone(), Arc::new(tab));
        self.note_tab(&id, Topics::TABS, false);
        if let Some(w) = self.window_mut(window) {
            let at = index.min(w.tab_ids.len());
            w.tab_ids.insert(at, id.clone());
            w.active_tab_ids
                .entry(profile.clone())
                .or_insert_with(|| id.clone());
        }
        if let Some(opener) = opener {
            self.group_with_opener(&id, &opener, spec.background && !spec.opens_split);
        }
        if let Some(group) = spec.group.filter(|g| self.s.groups.contains_key(g)) {
            self.drop_into_group(group, vec![id.clone()])?;
            if spec.index.is_some()
                && let Some(w) = self.window_mut(window)
            {
                w.tab_ids.retain(|t| *t != id);
                w.tab_ids.insert(index.min(w.tab_ids.len()), id.clone());
            }
            self.reorder_window(window);
        } else if adjacent.is_some() {
            self.batch_tail = Some((id.clone(), index));
        } else {
            self.reorder_window(window);
        }
        if !spec.background {
            self.activate(&id);
            self.note_strip_detour(window, &profile, &id, spec.opener, shown_before);
        }
        self.out.tab = Some(id.clone());
        Ok(id)
    }

    fn page_under_peek(&self, opener: TabId) -> Option<TabId> {
        if self.s.tabs.get(&opener).is_some_and(|t| t.live.peek) {
            self.s.peek_source_of(&opener).cloned()
        } else {
            Some(opener)
        }
    }

    fn group_with_opener(&mut self, id: &TabId, opener: &TabId, background: bool) {
        let (Some(tab), Some(source)) = (self.s.tabs.get(id), self.s.tabs.get(opener)) else {
            return;
        };
        if source.window_id != tab.window_id
            || source.profile_id != tab.profile_id
            || tab.pin.is_some()
        {
            return;
        }
        let profile = tab.profile_id.clone();
        let creates = background && self.s.settings.cmd_click_creates_tab_group;
        if self.s.in_pinned_container(opener.as_str()) {
            let gathered = self
                .s
                .groups
                .values()
                .find(|g| {
                    g.pinned_opener_id.as_ref() == Some(opener)
                        && g.profile_id == profile
                        && !g.tab_ids.is_empty()
                })
                .map(|g| g.id.clone());
            if let Some(group) = gathered {
                self.join_group(&group, id);
            } else if creates && let Ok(group) = self.create_group(std::slice::from_ref(id), "") {
                self.mark_opener_group(&group, Some(opener.clone()));
            }
            return;
        }
        if let Some(existing) = self.s.group_of(opener.as_str()).map(|g| g.id.clone()) {
            self.join_group(&existing, id);
        } else if creates && let Ok(group) = self.create_group(&[opener.clone(), id.clone()], "") {
            self.mark_opener_group(&group, None);
        }
    }

    fn join_group(&mut self, group: &GroupId, id: &TabId) {
        let Some(window) = self.s.groups.get(group).map(|g| g.window_id.clone()) else {
            return;
        };
        let mut next = groups::leave_groups(&self.s.groups, &HashSet::from([id.clone()]));
        let Some(target) = next.get_mut(group) else {
            return;
        };
        Arc::make_mut(target).tab_ids.push(id.clone());
        groups::hold_in_ancestors(&mut next, group, std::slice::from_ref(id));
        self.set_groups(next);
        let members = self.s.groups[group].tab_ids.clone();
        if let Some(w) = self.window_mut(&window) {
            let block: Vec<TabId> = w
                .tab_ids
                .iter()
                .filter(|t| members.contains(t))
                .cloned()
                .collect();
            w.tab_ids = groups::place_block(&w.tab_ids, &block);
        }
    }

    fn mark_opener_group(&mut self, group: &GroupId, pinned_opener: Option<TabId>) {
        if let Some(g) = Arc::make_mut(&mut self.s.groups).get_mut(group) {
            let g = Arc::make_mut(g);
            g.auto_ungroup = true;
            g.pinned_opener_id = pinned_opener;
        }
    }

    pub(crate) fn activate(&mut self, id: &TabId) {
        let Some(tab) = self.s.tabs.get(id).cloned() else {
            return;
        };
        if tab.live.peek {
            return;
        }
        if let Some((next, holder)) = crate::pin_share::handed_off(self.s, id) {
            self.out.changes.note_settled(self.s, &next);
            *self.s = next;
            return self.activate(&holder);
        }
        self.activate_in_place(id);
    }

    pub(crate) fn activate_in_place(&mut self, id: &TabId) {
        let Some(tab) = self.s.tabs.get(id).cloned() else {
            return;
        };
        if tab.live.peek {
            return;
        }
        let holder = (!tab.url.is_empty() && !tab.page.has_page())
            .then(|| crate::pin_share::holder_of(self.s, id).cloned())
            .flatten();
        let now = self.now;
        if let Some(t) = self.tab_mut_as(id, Topics::TABS, true) {
            t.unseen = false;
            t.last_active_at = now;
            if let Some(holder) = &holder {
                crate::pin_share::freeze_onto(t, holder);
            } else if t.page.kind == PageKind::Asleep {
                t.page = TabPage {
                    kind: PageKind::Idle,
                    wake: t.page.wake.clone(),
                    nav: None,
                    nav_seq: 0,
                    made_by: None,
                };
            }
            t.live.discarded = false;
        }
        let kind = self.s.windows.get(&tab.window_id).map(|w| w.kind);
        let leaving = self
            .s
            .windows
            .get(&tab.window_id)
            .is_some_and(|w| w.kind != WindowKind::Incognito && w.profile_id != tab.profile_id);
        if leaving {
            self.leave_profile_chrome(&tab.window_id, &tab.profile_id);
        }
        if kind == Some(WindowKind::Main)
            && self.s.persisted.parked_pins.contains_key(&tab.profile_id)
        {
            self.adopt_parked_pins(&tab.window_id, &tab.profile_id);
        }
        if leaving
            && kind == Some(WindowKind::Main)
            && self.s.focus_order.first() == Some(&tab.window_id)
        {
            self.s.last_profile_id = Some(tab.profile_id.clone());
            self.out.changes.note(Topics::FOCUS, false);
            self.out
                .counts
                .push(("focused_tab_activation_profile_updates", 1));
        }
        if let Some(w) = self.window_mut_with(&tab.window_id, Topics::WINDOWS, !leaving) {
            if kind != Some(WindowKind::Incognito) {
                w.profile_id = tab.profile_id.clone();
            }
            w.active_tab_ids.insert(tab.profile_id.clone(), id.clone());
            w.chrome.command_bar.open = false;
            if w.chrome
                .strip_detours
                .get(&tab.profile_id)
                .is_some_and(|d| d.tab != *id)
            {
                w.chrome.strip_detours.shift_remove(&tab.profile_id);
            }
            if w.chrome.strip_returns.get(&tab.profile_id) != Some(id) {
                w.chrome.strip_returns.shift_remove(&tab.profile_id);
            }
        }
    }

    fn note_strip_detour(
        &mut self,
        window: &WindowId,
        profile: &ProfileId,
        id: &TabId,
        opener: Option<TabId>,
        shown_before: Option<TabId>,
    ) {
        let Some(opener) = opener.filter(|o| Some(o) == shown_before.as_ref()) else {
            return;
        };
        if !crate::strip_mode::genius_strip(self.s, window.as_str())
            || self.s.tabs.get(id).is_none_or(|t| t.window_id != *window)
        {
            return;
        }
        if let Some(w) = self.window_mut(window) {
            w.chrome.strip_detours.insert(
                profile.clone(),
                crate::strip_mode::StripDetour {
                    tab: id.clone(),
                    opener,
                },
            );
        }
    }

    pub(super) fn move_tab(
        &mut self,
        id: &TabId,
        window: &WindowId,
        index: usize,
    ) -> Result<(), ActionError> {
        let tab = self.require_listed_tab(id)?;
        let target = self.require_window(window)?;
        if !target.kind.has_tabs() {
            return Err(ActionError::Invalid("this window doesn't hold tabs"));
        }
        if target.kind == WindowKind::Incognito && !tab.profile_id.is_incognito()
            || (tab.profile_id.is_incognito() && target.id != tab.window_id)
        {
            return Err(ActionError::Invalid(
                "tabs can't move in or out of incognito windows",
            ));
        }
        let from = tab.window_id.clone();
        if from == *window {
            self.sidebar_moves.insert(id.clone());
        }
        if from != *window {
            self.settle_peeks(&HashSet::from([id.clone()]));
            let gone = HashSet::from([id.clone()]);
            let (mut carried, dissolved) = self.detach_from_splits(&gone);
            if let Some(origin) = carried.shift_remove(id) {
                self.restore_origin_pin(id, &origin);
            }
            self.restore_dissolved_origins(dissolved);
            let left = groups::leave_groups(&self.s.groups, &gone);
            self.set_groups(left);
            let source = self.require_window(&from)?;
            let successor = (source.active_tab_ids.get(&tab.profile_id) == Some(id))
                .then(|| self.successor(&source, &tab.profile_id, id, &gone))
                .flatten();
            if let Some(w) = self.window_mut(&from) {
                w.tab_ids.retain(|t| t != id);
                match successor {
                    Some(next) => {
                        w.active_tab_ids.insert(tab.profile_id.clone(), next);
                    }
                    None => {
                        if w.active_tab_ids.get(&tab.profile_id) == Some(id) {
                            w.active_tab_ids.shift_remove(&tab.profile_id);
                        }
                    }
                }
            }
            if let Some(t) = self.tab_mut(id) {
                t.move_to_window(window);
                t.opener_id = None;
            }
        }
        if let Some(w) = self.window_mut(window) {
            w.tab_ids.retain(|t| t != id);
            let at = index.min(w.tab_ids.len());
            w.tab_ids.insert(at, id.clone());
        }
        self.reorder_window(window);
        if from != *window {
            self.reorder_window(&from);
            if self
                .s
                .windows
                .get(&from)
                .is_some_and(|w| w.tab_ids.is_empty())
            {
                self.close_window(&from, false);
            }
            self.activate(id);
        }
        Ok(())
    }

    pub(super) fn set_pin(&mut self, id: &TabId, pin: Option<TabPin>) -> Result<(), ActionError> {
        let tab = self.require_listed_tab(id)?;
        if tab.profile_id.is_incognito() && pin.is_some() {
            return Err(ActionError::Invalid("incognito tabs can't be pinned"));
        }
        let home = pin.as_ref().map(|_| tab.pin_home().to_owned());
        if pin.is_some() {
            let gone = HashSet::from([id.clone()]);
            let left = groups::leave_groups(&self.s.groups, &gone);
            if left != *self.s.groups {
                self.set_groups(left);
            }
        }
        let becomes_row = pin.as_ref().is_some_and(TabPin::is_row)
            && !tab.pin.as_ref().is_some_and(TabPin::is_row);
        if let Some(t) = self.tab_mut(id) {
            t.pin = pin;
            t.pinned_url = home.filter(|h| !crate::tabs::is_blank_address(h));
        }
        if becomes_row {
            self.place_after_pinned_tabs(&tab.window_id, id);
        }
        self.reorder_window(&tab.window_id);
        Ok(())
    }

    pub(super) fn drop_pinned_rows(
        &mut self,
        ids: &[TabId],
        before: Option<&TabId>,
    ) -> Result<(), ActionError> {
        let Some(first) = ids.first() else {
            return Ok(());
        };
        let lead = self.require_listed_tab(first)?;
        let window = self.require_window(&lead.window_id)?;
        let wanted: HashSet<_> = crate::tidy::with_split_rows(self.s, ids)
            .into_iter()
            .collect();
        let moving: Vec<_> = window
            .tab_ids
            .iter()
            .filter(|id| {
                wanted.contains(*id)
                    && self
                        .s
                        .tabs
                        .get(*id)
                        .is_some_and(|t| t.profile_id == lead.profile_id)
            })
            .cloned()
            .collect();
        if before.is_some_and(|id| moving.contains(id)) {
            return Ok(());
        }
        self.pin_tabs(&moving, Some(TabPin::Row))?;
        self.move_tabs(&moving, &window.id, before)
    }

    pub(super) fn pin_tabs(
        &mut self,
        ids: &[TabId],
        pin: Option<TabPin>,
    ) -> Result<(), ActionError> {
        let Some(first) = ids.first() else {
            return Ok(());
        };
        let lead = self.require_listed_tab(first)?;
        let window = lead.window_id.clone();
        let order: Vec<TabId> = self
            .s
            .windows
            .get(&window)
            .map(|w| w.tab_ids.clone())
            .unwrap_or_default();
        let wanted: HashSet<TabId> = crate::tidy::with_split_rows(self.s, ids)
            .into_iter()
            .filter(|id| {
                self.is_listed(id)
                    && self.s.tabs.get(id).is_some_and(|t| {
                        t.window_id == lead.window_id && t.profile_id == lead.profile_id
                    })
            })
            .collect();
        let moving: Vec<TabId> = order
            .iter()
            .filter(|t| wanted.contains(*t))
            .cloned()
            .collect();
        if moving.is_empty() {
            return Ok(());
        }
        let paired: HashSet<TabId> = moving
            .iter()
            .filter(|id| crate::tidy::split_row_panes(self.s, id).contains(id))
            .cloned()
            .collect();
        for id in &moving {
            let current = self.s.tabs.get(id).and_then(|t| t.pin.clone());
            let target = match &pin {
                None => None,
                Some(_) if paired.contains(id) => Some(TabPin::Row),
                Some(p) if p.is_tile() && current.as_ref().is_some_and(TabPin::is_tile) => current,
                Some(p) => Some(p.clone()),
            };
            if self.s.tabs.get(id).map(|t| &t.pin) != Some(&target) {
                self.set_pin(id, target)?;
            }
        }
        if pin.is_none() {
            let leaving: HashSet<TabId> = moving.iter().cloned().collect();
            let left = groups::leave_groups(&self.s.groups, &leaving);
            if left != *self.s.groups {
                self.set_groups(left);
            }
        }
        let Some(w) = self.s.windows.get(&window) else {
            return Ok(());
        };
        let mut rest: Vec<TabId> = w
            .tab_ids
            .iter()
            .filter(|t| !wanted.contains(*t))
            .cloned()
            .collect();
        let at = if pin.is_some() {
            let to_row = self
                .s
                .tabs
                .get(&moving[0])
                .is_some_and(|t| t.pin.as_ref().is_some_and(TabPin::is_row));
            rest.iter()
                .rposition(|t| {
                    self.s
                        .tabs
                        .get(t)
                        .is_some_and(|t| t.pin.as_ref().is_some_and(|p| to_row || !p.is_row()))
                })
                .map_or(0, |i| i + 1)
        } else {
            let group_index = groups::group_index_arc(&self.s.groups);
            let before = rest.iter().find(|t| {
                self.s
                    .tabs
                    .get(*t)
                    .is_some_and(|t| t.pin.is_none() && !group_index.pinned.contains(&t.id))
            });
            match before {
                Some(before) => {
                    let panes = crate::tidy::split_row_panes(self.s, before);
                    let head = if panes.contains(before) {
                        rest.iter().find(|t| panes.contains(t)).unwrap_or(before)
                    } else {
                        before
                    };
                    rest.iter().position(|t| t == head).unwrap_or(rest.len())
                }
                None => rest.len(),
            }
        };
        rest.splice(at..at, moving.iter().cloned());
        if let Some(w) = self.window_mut(&window) {
            w.tab_ids = rest;
        }
        self.sidebar_moves.extend(moving);
        self.reorder_window(&window);
        Ok(())
    }

    fn place_after_pinned_tabs(&mut self, window: &WindowId, id: &TabId) {
        let Some(w) = self.s.windows.get(window) else {
            return;
        };
        let mut rest: Vec<TabId> = w.tab_ids.iter().filter(|t| *t != id).cloned().collect();
        let at = rest
            .iter()
            .rposition(|t| self.s.tabs.get(t).is_some_and(|t| t.pin.is_some()))
            .map_or(0, |i| i + 1);
        rest.insert(at, id.clone());
        if rest != w.tab_ids
            && let Some(w) = self.window_mut(window)
        {
            w.tab_ids = rest;
        }
    }

    pub(super) fn navigate(&mut self, id: &TabId, input: &str) -> Result<(), ActionError> {
        let tab = self.require_tab(id)?;
        if !tab.page.has_page()
            && let Some(holder) = crate::pin_share::holder_of(self.s, id).map(|h| h.id.clone())
        {
            let shown = self
                .s
                .windows
                .get(&tab.window_id)
                .and_then(|w| w.active_tab())
                == Some(id);
            if !shown {
                return self.navigate(&holder, input);
            }
            self.activate(id);
            let here = self
                .s
                .tabs
                .get(&holder)
                .is_some_and(|h| h.window_id == tab.window_id && h.page.has_page());
            return if here {
                self.navigate(&holder, input)
            } else {
                Ok(())
            };
        }
        let url = self.resolve_url(input);
        if url.is_empty() {
            return Err(ActionError::Invalid("there is nothing to open"));
        }
        if !tab.url.is_empty() && !tab.same_link_page(&url) {
            self.forget_openers(&tab.window_id, &tab.profile_id);
        }
        let switching = crate::engines::typed_navigation_engine(self.s, &tab, &url)
            != crate::engines::tab_engine(self.s, id.as_str());
        let now = self.now;
        if let Some(t) = self.tab_mut(id) {
            t.start_link_navigation(&url, now);
            let made_by = t.page.adopted_from().filter(|_| !switching);
            if t.page.kind != PageKind::Adopted {
                t.page = TabPage::LOADED;
            }
            t.page.made_by = made_by;
            t.page.request(&url);
            t.chrome_opened = false;
            t.live.new_tab_home = None;
            t.live.navigation = Some(url);
            t.live.progress = 0.0;
        }
        self.out.tab = Some(id.clone());
        Ok(())
    }

    pub(super) fn shown_top_app(&self, shown: &TabId) -> Option<TabId> {
        self.s
            .tabs
            .get(shown)
            .filter(|t| crate::pin_share::is_top_app(t))
            .map(|t| t.id.clone())
    }

    pub(super) fn switch_keeps_openers(&self, from: &TabId, to: &TabId) -> bool {
        let opener = |id: &TabId| self.s.tabs.get(id).and_then(|t| t.opener_id.as_ref());
        let (a, b) = (opener(from), opener(to));
        a == b || b == Some(from) || a == Some(to)
    }

    pub(super) fn forget_openers(&mut self, window: &WindowId, profile: &ProfileId) {
        let Some(w) = self.s.windows.get(window).cloned() else {
            return;
        };
        for id in &w.tab_ids {
            if self
                .s
                .tabs
                .get(id)
                .is_some_and(|t| t.opener_id.is_some() && &t.profile_id == profile)
                && let Some(t) = self.tab_mut_as(id, Topics::TABS, true)
            {
                t.opener_id = None;
            }
        }
    }

    pub(super) fn switch_to(&mut self, id: &TabId) {
        let Some(tab) = self.s.tabs.get(id).cloned() else {
            return;
        };
        let shown = self
            .s
            .windows
            .get(&tab.window_id)
            .and_then(|w| w.active_tab().cloned());
        self.activate(id);
        if shown.is_some_and(|shown| shown != *id && !self.switch_keeps_openers(&shown, id)) {
            self.forget_openers(&tab.window_id, &tab.profile_id);
        }
    }

    pub(super) fn update_page(
        &mut self,
        id: &TabId,
        mut update: PageUpdate,
    ) -> Result<(), ActionError> {
        update.url = update.url.map(crate::tabs::app_new_tab_address);
        if update.new_tab_home.flatten().is_some() && !self.s.can_mark_new_tab_home(id) {
            update.new_tab_home = None;
        }
        let tab = self.require_tab(id)?;
        let filled_blank_little = tab.url.is_empty()
            && update.url.as_deref().is_some_and(|u| !u.is_empty())
            && self.s.windows.get(&tab.window_id).is_some_and(|w| {
                w.kind == WindowKind::LittleArdia
                    && w.chrome.command_bar.open
                    && w.chrome.command_bar.initial_text.is_empty()
            });
        let window_id = tab.window_id.clone();
        if !tab.live.peek && update.url.as_ref().is_some_and(|u| !same_page(u, &tab.url)) {
            self.settle_peeks(&HashSet::from([id.clone()]));
        }
        let persisted = update.url.as_ref().is_some_and(|u| *u != tab.url);
        let tile_icon = update.favicon.is_some() && crate::pin_share::is_top_app(&tab);
        let cosmetic = update.title.as_ref().is_some_and(|t| *t != tab.title)
            || update.favicon.as_ref().is_some_and(|f| *f != tab.favicon)
            || tile_icon;
        let restore_taken =
            matches!(update.engine_tab_id, Some(Some(_))) && tab.page.pending_restore().is_some();
        let gains_page = update.url.is_some() && !tab.page.has_page();
        let topics = if persisted || cosmetic || restore_taken || gains_page {
            Topics::TABS | Topics::LIVE
        } else {
            Topics::LIVE
        };
        let now = self.now;
        self.edit_tab(id, topics, !persisted && !restore_taken, |t| {
            t.note_link_navigation(&update, now);
            t.update_new_tab_home(&update);
            if restore_taken || persisted {
                t.page.wake = None;
            }
            if let Some(url) = update.url {
                if !t.page.has_page() {
                    t.page.kind = PageKind::Loaded;
                    t.page.request(&url);
                }
                if let Some(requested) = update.requested.as_deref() {
                    t.page.request(requested);
                }
                t.url = url;
                t.live.navigation = None;
            }
            if let Some(title) = update.title {
                t.title = title;
            }
            if let Some(favicon) = update.favicon {
                t.favicon = favicon;
                t.live.favicon_navigation = update.favicon_navigation;
                t.remember_pinned_favicon();
            }
            let live = &mut t.live;
            if let Some(v) = update.loading {
                live.loading = v;
            }
            if let Some(v) = update.progress.filter(|p| p.is_finite()) {
                live.progress = v.clamp(0.0, 1.0);
            }
            if let Some(v) = update.can_go_back {
                live.can_go_back = v;
            }
            if let Some(v) = update.can_go_forward {
                live.can_go_forward = v;
            }
            live.audible = update.audible.unwrap_or(live.audible);
            live.in_use = update.in_use.unwrap_or(live.in_use);
            if let Some(v) = update.discarded {
                live.discarded = v;
            }
            if let Some(v) = update.theme_color {
                live.theme_color = v;
            }
            if let Some(v) = update.icon_theme {
                live.icon_theme = v;
            }
            if let Some(v) = update.security {
                live.security = v;
            }
            if let Some(v) = update.unread_count {
                live.unread_count = v;
            }
            if let Some(v) = update.blocked_requests {
                live.blocked_requests = v;
            }
            if let Some(v) = update.engine_tab_id {
                live.engine_tab_id = v;
            }
            if let Some(v) = update.fullscreen {
                live.fullscreen = v;
            }
        })?;
        if tile_icon && tab.pinned_favicon != self.s.tabs[id].pinned_favicon {
            self.update_shared_tile_icons(id);
        }
        if filled_blank_little {
            self.edit_window(&window_id, Topics::CHROME, |w| {
                w.chrome.command_bar.open = false;
            })?;
        }
        if self.out.changes.tabs.len() <= 1 && self.out.changes.windows.is_empty() {
            let after = self.require_tab(id)?;
            self.out.changes.page_details_only = only_page_details_changed(&tab, &after);
            self.out.changes.progress_only = only_progress_changed(&tab, &after);
        }
        Ok(())
    }

    pub(super) fn sleep_tabs(&mut self, ids: &[TabId]) {
        let listed: Vec<&TabId> = ids.iter().filter(|id| self.is_listed(id)).collect();
        for id in listed {
            let active = self
                .s
                .tabs
                .get(id)
                .and_then(|t| self.s.windows.get(&t.window_id))
                .and_then(|w| w.active_tab());
            let shown = active.is_some_and(|a| {
                a == id
                    || self
                        .s
                        .split_of(a.as_str())
                        .is_some_and(|s| s.tab_ids().contains(id))
            });
            if shown {
                continue;
            }
            let discarded = !self.s.in_pinned_container(id.as_str());
            if let Some(t) = self.tab_mut(id) {
                t.page = TabPage {
                    kind: PageKind::Asleep,
                    wake: t.page.wake.clone(),
                    nav: None,
                    nav_seq: 0,
                    made_by: None,
                };
                t.live.loading = false;
                t.live.discarded = discarded;
            }
        }
    }

    pub(super) fn unload_top_app(&mut self, id: &TabId) {
        if !self.is_listed(id) {
            return;
        }
        let pages = crate::pin_share::open_pages(self.s, id);
        let ids = if pages.is_empty() {
            vec![id.clone()]
        } else {
            pages
        };
        self.close_tabs(&ids, false);
    }

    pub(super) fn forget_pages(&mut self, ids: &[TabId]) {
        let listed: Vec<&TabId> = ids.iter().filter(|id| self.is_listed(id)).collect();
        for id in listed {
            let loaded = self.s.tabs.get(id).is_some_and(|t| t.page.has_page());
            if !loaded {
                continue;
            }
            if let Some(t) = self.tab_mut(id) {
                t.page = TabPage {
                    kind: PageKind::Idle,
                    wake: t.page.wake.clone(),
                    nav: None,
                    nav_seq: 0,
                    made_by: None,
                };
                t.live.loading = false;
            }
        }
    }

    pub(super) fn duplicate(&mut self, id: &TabId, background: bool) -> Result<TabId, ActionError> {
        self.duplicate_at(id, background, true)
    }

    pub(super) fn duplicate_at(
        &mut self,
        id: &TabId,
        background: bool,
        beside_source: bool,
    ) -> Result<TabId, ActionError> {
        let tab = self.require_listed_tab(id)?;
        let window = tab.window_id.clone();
        let index = self
            .s
            .windows
            .get(&window)
            .filter(|_| beside_source)
            .and_then(|w| w.tab_ids.iter().position(|t| t == id))
            .map(|i| i + 1);
        let page_holder = crate::pin_share::holder_of_page(Some(&*tab))
            .and_then(|holder| self.s.tabs.get(holder))
            .cloned()
            .unwrap_or_else(|| tab.clone());
        let snapshot = TabSnapshot {
            pin: None,
            engine: page_holder.engine,
            ..tab.live_snapshot()
        };
        let new = self.new_tab(
            &window,
            NewTab {
                index,
                background,
                ..NewTab::restoring(snapshot)
            },
        )?;
        let requested = tab.page.navigation().unwrap_or(&tab.url).to_owned();
        if let Some(t) = self.tab_mut(&new) {
            t.page = if t.url.is_empty() {
                TabPage::LOADED
            } else {
                let mut copied = TabPage::ADOPTED;
                copied.request(&requested);
                copied.made_by = page_holder.page.adopted_from();
                copied
            };
        }
        self.keep_beside_in_group(&window, id, &new);
        if !background {
            self.activate(&new);
        }
        Ok(new)
    }

    fn keep_beside_in_group(&mut self, window: &WindowId, source: &TabId, copy: &TabId) {
        if self.s.split_of(source.as_str()).is_some() {
            return;
        }
        let Some(group) = self
            .s
            .group_of(source.as_str())
            .filter(|g| !g.pinned)
            .map(|g| g.id.clone())
        else {
            return;
        };
        self.join_group(&group, copy);
        if let Some(w) = self.window_mut(window) {
            w.tab_ids.retain(|t| t != copy);
            let at = w
                .tab_ids
                .iter()
                .position(|t| t == source)
                .map_or(w.tab_ids.len(), |i| i + 1);
            w.tab_ids.insert(at, copy.clone());
        }
        self.reorder_window(window);
    }

    pub(super) fn return_to_pinned(&mut self, id: &TabId) -> Result<(), ActionError> {
        let tab = self.require_tab(id)?;
        let Some(home) = tab.pinned_url.as_deref().and_then(pin_address) else {
            return Err(ActionError::Invalid("this tab has no pinned address"));
        };
        if let Some(t) = self.tab_mut(id) {
            t.page = TabPage::loaded_at(&home);
            t.url = home;
        }
        Ok(())
    }

    pub(super) fn set_pinned_url(
        &mut self,
        id: &TabId,
        url: Option<String>,
    ) -> Result<(), ActionError> {
        let tab = self.require_tab(id)?;
        let next = url
            .clone()
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| tab.url.clone());
        if next.is_empty() || !self.s.in_pinned_container(id.as_str()) {
            return Err(ActionError::Invalid(
                "only a pinned tab has a pinned address",
            ));
        }
        let moves = url.is_some() && !pin_homes::same_address(&tab.url, &next);
        if let Some(t) = self.tab_mut(id) {
            t.pinned_url = Some(next.clone());
        }
        self.update_pane_origin_url(id, &next);
        if moves {
            self.navigate(id, &next)?;
        }
        Ok(())
    }

    fn collapsed_owners(&self, window: &WindowId) -> HashMap<TabId, GroupId> {
        let collapsed_above = |group: &TabGroup| {
            let mut seen: HashSet<&GroupId> = HashSet::new();
            let mut at = group.parent_id.as_ref();
            while let Some(parent) = at.filter(|p| seen.insert(*p)) {
                let Some(parent) = self.s.groups.get(parent) else {
                    return false;
                };
                if parent.collapsed {
                    return true;
                }
                at = parent.parent_id.as_ref();
            }
            false
        };
        let mut owners = HashMap::new();
        for group in self.s.groups.values() {
            if &group.window_id != window || !group.collapsed || collapsed_above(group) {
                continue;
            }
            for id in &group.tab_ids {
                owners.insert(id.clone(), group.id.clone());
            }
        }
        owners
    }

    fn row_entry_with(&self, id: &TabId, split_of_tab: &HashMap<TabId, SplitId>) -> NumberedEntry {
        match split_of_tab
            .get(id)
            .and_then(|split| self.s.splits.get(split))
        {
            Some(split) if crate::tidy::split_row_panes_of(self.s, split).contains(id) => {
                NumberedEntry::Split(split.id.clone())
            }
            _ => NumberedEntry::Tab(id.clone()),
        }
    }

    fn group_entries(
        &self,
        group: &GroupId,
        children_of: &HashMap<&GroupId, Vec<&TabGroup>>,
        split_of_tab: &HashMap<TabId, SplitId>,
    ) -> Vec<NumberedEntry> {
        let Some(g) = self.s.groups.get(group) else {
            return Vec::new();
        };
        let mut child_of: HashMap<&TabId, &GroupId> = HashMap::new();
        if !g.collapsed
            && let Some(children) = children_of.get(group)
        {
            for child in children {
                for id in &child.tab_ids {
                    child_of.insert(id, &child.id);
                }
            }
        }
        let mut out: Vec<NumberedEntry> = Vec::new();
        let mut seen: HashSet<NumberedEntry> = HashSet::with_capacity(g.tab_ids.len());
        for id in &g.tab_ids {
            let entry = match child_of.get(id) {
                Some(child) => NumberedEntry::Group((*child).clone()),
                None => self.row_entry_with(id, split_of_tab),
            };
            if seen.insert(entry.clone()) {
                out.push(entry);
            }
        }
        out
    }

    fn entry_tabs(&self, entry: &NumberedEntry) -> Vec<TabId> {
        match entry {
            NumberedEntry::Group(g) => self
                .s
                .groups
                .get(g)
                .map(|g| g.tab_ids.clone())
                .unwrap_or_default(),
            NumberedEntry::Split(split) => self
                .s
                .splits
                .get(split)
                .map(|s| crate::tidy::split_row_panes_of(self.s, s))
                .unwrap_or_default(),
            NumberedEntry::Tab(id) => vec![id.clone()],
        }
    }

    fn numbered_tabs(&self, window: &WindowId, eligible: &dyn Fn(&Tab) -> bool) -> Vec<TabId> {
        let Some(w) = self.s.windows.get(window) else {
            return Vec::new();
        };
        let active = w.active_tab().cloned();
        let group_index = groups::group_index_arc(&self.s.groups);
        let mut split_of_tab: HashMap<TabId, SplitId> = HashMap::new();
        for split in self.s.splits.values() {
            if &split.window_id == window {
                for pane in split.tab_ids() {
                    split_of_tab.entry(pane).or_insert_with(|| split.id.clone());
                }
            }
        }
        let mut children_of: HashMap<&GroupId, Vec<&TabGroup>> = HashMap::new();
        for group in self.s.groups.values() {
            if let Some(parent) = &group.parent_id {
                children_of.entry(parent).or_default().push(group);
            }
        }
        let mut tiles: Vec<TabId> = Vec::new();
        let mut pinned: Vec<NumberedEntry> = Vec::new();
        let mut list: Vec<NumberedEntry> = Vec::new();
        let mut seen: HashSet<NumberedEntry> = HashSet::with_capacity(w.tab_ids.len());
        for tab in self.s.view_tabs(window.as_str(), None) {
            if (tab.live_item.is_some() && tab.pin.is_none()) || self.s.hidden_empty_card(tab) {
                continue;
            }
            if let Some(pin) = &tab.pin {
                if pin.is_tile() {
                    tiles.push(tab.id.clone());
                } else {
                    let entry = self.row_entry_with(&tab.id, &split_of_tab);
                    if seen.insert(entry.clone()) {
                        pinned.push(entry);
                    }
                }
                continue;
            }
            let root = group_index.innermost.get(tab.id.as_str()).and_then(|g| {
                match self.s.groups.get(g) {
                    Some(group) if group.parent_id.is_none() => Some(g.clone()),
                    Some(_) => groups::root(&self.s.groups, g.as_str()),
                    None => None,
                }
            });
            let entry = match &root {
                Some(g) => NumberedEntry::Group(g.clone()),
                None => self.row_entry_with(&tab.id, &split_of_tab),
            };
            if !seen.insert(entry.clone()) {
                continue;
            }
            if root
                .as_ref()
                .and_then(|g| self.s.groups.get(g))
                .is_some_and(|g| g.pinned)
            {
                pinned.push(entry);
            } else {
                list.push(entry);
            }
        }
        let mut out = tiles;
        for entry in pinned.iter().chain(list.iter()) {
            self.numbered_row(
                entry,
                active.as_ref(),
                eligible,
                &children_of,
                &split_of_tab,
                &mut out,
            );
        }
        out
    }

    fn latest_of(&self, ids: &[TabId], eligible: &dyn Fn(&Tab) -> bool) -> Option<TabId> {
        ids.iter()
            .filter_map(|t| self.s.tabs.get(t))
            .filter(|t| eligible(t))
            .fold(None::<&Arc<Tab>>, |best, t| match best {
                Some(b) if t.last_active_at <= b.last_active_at => Some(b),
                _ => Some(t),
            })
            .map(|t| t.id.clone())
    }

    fn numbered_row(
        &self,
        entry: &NumberedEntry,
        active: Option<&TabId>,
        eligible: &dyn Fn(&Tab) -> bool,
        children_of: &HashMap<&GroupId, Vec<&TabGroup>>,
        split_of_tab: &HashMap<TabId, SplitId>,
        out: &mut Vec<TabId>,
    ) {
        match entry {
            NumberedEntry::Tab(id) => out.push(id.clone()),
            NumberedEntry::Split(split) => {
                let panes = self
                    .s
                    .splits
                    .get(split)
                    .map(|split| crate::tidy::split_row_panes_of(self.s, split))
                    .unwrap_or_default();
                if let Some(active) = active.filter(|a| panes.contains(a)) {
                    out.push(active.clone());
                } else if let Some(last) = self.latest_of(&panes, eligible) {
                    out.push(last);
                }
            }
            NumberedEntry::Group(g) => {
                let Some(group) = self.s.groups.get(g) else {
                    return;
                };
                let entries = self.group_entries(g, children_of, split_of_tab);
                if !group.collapsed {
                    for e in &entries {
                        self.numbered_row(e, active, eligible, children_of, split_of_tab, out);
                    }
                    return;
                }
                let held: HashSet<&TabId> = active
                    .into_iter()
                    .chain(group.shown_tab_ids.iter().flatten())
                    .collect();
                let mut on_screen = HashSet::new();
                let mut kept = Vec::new();
                for entry in &entries {
                    let tabs = self.entry_tabs(entry);
                    if tabs.iter().any(|tab| held.contains(tab)) {
                        on_screen.extend(tabs);
                        kept.push(entry);
                    }
                }
                let members: Vec<TabId> = group
                    .tab_ids
                    .iter()
                    .filter(|t| self.s.tabs.contains_key(*t))
                    .cloned()
                    .collect();
                let hidden: Vec<TabId> = members
                    .iter()
                    .filter(|t| !on_screen.contains(*t))
                    .cloned()
                    .collect();
                let header = if hidden.is_empty() {
                    self.latest_of(&members, eligible)
                } else {
                    self.latest_of(&hidden, eligible)
                };
                out.extend(header);
                for e in kept {
                    self.numbered_row(e, active, eligible, children_of, split_of_tab, out);
                }
            }
        }
    }

    pub(super) fn cycle(&mut self, window: &WindowId, delta: i32) -> Result<(), ActionError> {
        let w = self.require_window(window)?;
        let active = w.active_tab().cloned();
        let eligible = |_: &Tab| true;
        let rows: Vec<TabId> = self
            .numbered_tabs(window, &eligible)
            .into_iter()
            .filter(|t| self.s.tabs.contains_key(t))
            .collect();
        let owners = self.collapsed_owners(window);
        let newest = |group: &GroupId| {
            self.s.groups.get(group).and_then(|g| {
                g.tab_ids
                    .iter()
                    .filter(|t| owners.get(*t) == Some(group))
                    .filter_map(|t| self.s.tabs.get(t))
                    .filter(|t| eligible(t))
                    .fold(None::<&Arc<Tab>>, |best, t| match best {
                        Some(b) if t.last_active_at <= b.last_active_at => Some(b),
                        _ => Some(t),
                    })
                    .map(|t| t.id.clone())
            })
        };
        let mut stops: Vec<TabId> = Vec::with_capacity(rows.len());
        let mut stops_seen: HashSet<TabId> = HashSet::with_capacity(rows.len());
        let mut groups_seen: HashSet<&GroupId> = HashSet::new();
        for id in &rows {
            let Some(owner) = owners.get(id) else {
                if stops_seen.insert(id.clone()) {
                    stops.push(id.clone());
                }
                continue;
            };
            if !groups_seen.insert(owner) {
                continue;
            }
            let stop = active
                .clone()
                .filter(|a| owners.get(a) == Some(owner))
                .or_else(|| newest(owner));
            if let Some(stop) = stop
                && stops_seen.insert(stop.clone())
            {
                stops.push(stop);
            }
        }
        if stops.is_empty() {
            return Ok(());
        }
        let len = stops.len() as i64;
        let next = match active
            .as_ref()
            .and_then(|a| stops.iter().position(|t| t == a))
        {
            Some(at) => (at as i64 + i64::from(delta)).rem_euclid(len),
            None if delta > 0 => 0,
            None => len - 1,
        } as usize;
        let next = stops[next].clone();
        if Some(&next) != active.as_ref() {
            if self.s.tabs.get(&next).is_some_and(|t| {
                t.page.is_asleep() || crate::pin_share::is_page_unloaded(self.s, &t.id)
            }) {
                self.out.counts.push(("tab_steps_to_unloaded", 1));
            }
            self.switch_to(&next);
        }
        Ok(())
    }

    pub(super) fn select_at(
        &mut self,
        window: &WindowId,
        index: Option<usize>,
    ) -> Result<(), ActionError> {
        self.require_window(window)?;
        if let Some(id) = self.numbered_pick(window, index) {
            self.switch_to(&id);
        }
        Ok(())
    }

    fn numbered_pick(&self, window: &WindowId, index: Option<usize>) -> Option<TabId> {
        let view = self.numbered_tabs(window, &|_| true);
        match index {
            Some(i) => view.get(i).cloned(),
            None => view.last().cloned(),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum NumberedEntry {
    Tab(TabId),
    Split(SplitId),
    Group(GroupId),
}

fn only_page_details_changed(before: &Tab, after: &Tab) -> bool {
    before.url == after.url
        && before.page == after.page
        && before.live.navigation == after.live.navigation
}

fn only_progress_changed(before: &Tab, after: &Tab) -> bool {
    let mut settled = after.clone();
    settled.live.progress = before.live.progress;
    settled == *before
}
