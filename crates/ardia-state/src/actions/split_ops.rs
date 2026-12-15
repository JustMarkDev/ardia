use super::*;

impl Tx<'_> {
    pub(super) fn split_tabs(
        &mut self,
        tabs: &[TabId],
        orientation: Orientation,
    ) -> Result<SplitId, ActionError> {
        let unique: Vec<TabId> = tabs.iter().fold(Vec::new(), |mut acc, t| {
            push_unique(&mut acc, t);
            acc
        });
        if unique.len() < 2 || unique.len() > MAX_SPLIT_PANES {
            return Err(ActionError::Invalid("a split holds two to four tabs"));
        }
        let first = self.require_listed_tab(&unique[0])?;
        for t in &unique {
            let tab = self.require_listed_tab(t)?;
            if tab.window_id != first.window_id || tab.profile_id != first.profile_id {
                return Err(ActionError::Invalid(
                    "split tabs must share a window and profile",
                ));
            }
        }
        let gone: HashSet<TabId> = unique.iter().cloned().collect();
        let (carried, dissolved) = self.detach_from_splits(&gone);
        let pin_of = |t: &TabId| self.s.tabs.get(t).and_then(|t| t.pin.clone());
        let tile = |pin: &Option<TabPin>| pin.as_ref().is_some_and(TabPin::is_tile);
        let row = |pin: &Option<TabPin>| pin.as_ref().is_some_and(TabPin::is_row);
        let lead = pin_of(&unique[0]);
        let joining: Vec<TabId> = unique
            .iter()
            .filter(|t| !tile(&pin_of(t)))
            .cloned()
            .collect();
        let crossing: Vec<TabId> = if tile(&lead) {
            Vec::new()
        } else {
            unique[1..]
                .iter()
                .filter(|t| {
                    let pin = pin_of(t);
                    !tile(&pin) && row(&pin) != row(&lead)
                })
                .cloned()
                .collect()
        };
        let moved: Vec<TabId> = if tile(&lead) {
            Vec::new()
        } else if row(&lead) {
            crossing
        } else {
            let staying: Vec<TabId> = unique[1..]
                .iter()
                .filter(|t| pin_of(t).is_none() && !crossing.contains(t))
                .cloned()
                .collect();
            crossing.iter().chain(staying.iter()).cloned().collect()
        };
        let mut origins = crate::split_origins::PaneOrigins::new();
        if !tile(&lead)
            && let Some(origin) = carried.get(&unique[0])
        {
            origins.insert(unique[0].clone(), origin.clone());
        }
        for t in joining.iter().filter(|t| *t != &unique[0]) {
            let origin = self
                .resolve_pane_origin(t, &unique[0], carried.get(t).cloned())
                .or_else(|| {
                    moved
                        .contains(t)
                        .then(|| self.pane_origin_snapshot(t))
                        .flatten()
                });
            if let Some(origin) = origin {
                origins.insert(t.clone(), origin);
            }
        }
        self.join_lane(&unique[0], &joining);
        if !moved.is_empty()
            && let Some(w) = self.window_mut(&first.window_id)
        {
            w.tab_ids.retain(|t| !moved.contains(t));
            let at = w
                .tab_ids
                .iter()
                .position(|t| *t == unique[0])
                .map_or(w.tab_ids.len(), |i| i + 1);
            w.tab_ids.splice(at..at, moved.iter().cloned());
        }
        let id = self.ids.split();
        let mut view = SplitView::new(
            id.clone(),
            first.window_id.clone(),
            orientation,
            even_slots(&unique),
        );
        view.origins = origins;
        self.splits_mut().insert(id.clone(), Arc::new(view));
        push_unique(&mut self.out.changes.splits, &id);
        self.restore_dissolved_origins(dissolved);
        self.reorder_window(&first.window_id);
        self.out.split = Some(id.clone());
        Ok(id)
    }

    pub(super) fn open_split_pane(
        &mut self,
        window: &WindowId,
        side: SplitSide,
        url: Option<String>,
    ) -> Result<TabId, ActionError> {
        let w = self.require_window(window)?;
        let anchor = w
            .active_tab()
            .cloned()
            .ok_or(ActionError::Invalid("there is no tab to split"))?;
        let existing = self.s.split_of(anchor.as_str()).cloned();
        if !SplitView::can_insert(existing.as_deref(), anchor.as_str(), side) {
            return Err(ActionError::Invalid("this split is full"));
        }
        let lead = self.require_tab(&anchor)?;
        let tile = lead.pin.as_ref().is_some_and(TabPin::is_tile);
        let row = lead.pin.as_ref().is_some_and(TabPin::is_row);
        let joins_lane = self.fresh_pane_joins_lane(&lead, existing.as_deref());
        let index = (!tile && joins_lane).then(|| self.after_panes(&w, &anchor));
        let pin = (row && joins_lane).then_some(TabPin::Row);
        let tab = self.new_tab(
            window,
            NewTab {
                url,
                profile: Some(lead.profile_id.clone()),
                opener: Some(anchor.clone()),
                background: true,
                index,
                pin,
                ..NewTab::default()
            },
        )?;
        if joins_lane {
            self.join_lane(&anchor, std::slice::from_ref(&tab));
        }
        let view = match &existing {
            Some(split) => split
                .inserted(&anchor, &tab, side)
                .ok_or(ActionError::Invalid("this split is full"))?,
            None => SplitView::paired(self.ids.split(), window.clone(), &anchor, &tab, side),
        };
        self.out.split = Some(view.id.clone());
        self.splits_mut().insert(view.id.clone(), Arc::new(view));
        self.reorder_window(window);
        self.activate(&tab);
        Ok(tab)
    }

    fn fresh_pane_joins_lane(&self, lead: &Tab, existing: Option<&SplitView>) -> bool {
        let row_pinned = |id: &TabId| {
            self.s
                .tabs
                .get(id)
                .is_some_and(|t| t.pin.as_ref().is_some_and(TabPin::is_row))
        };
        let settled_rows = existing.map_or(0, |v| {
            v.tab_ids().iter().filter(|id| row_pinned(id)).count()
        });
        !lead.pin.as_ref().is_some_and(TabPin::is_row) || settled_rows >= 2
    }

    pub(super) fn split_link_tab(&mut self, tab: &TabId, page: &TabId) -> Result<(), ActionError> {
        let anchor = self.s.peek_source_of(page).unwrap_or(page).clone();
        self.require_listed_tab(tab)?;
        let split = self.split_beside_page(tab, &anchor);
        if split.is_ok()
            && anchor != *page
            && let Some(window) = self.s.tabs.get(&anchor).map(|t| t.window_id.clone())
        {
            self.close_peek(&window)?;
        }
        Ok(())
    }

    fn split_beside_page(&mut self, tab: &TabId, anchor: &TabId) -> Result<(), ActionError> {
        let anchor = anchor.clone();
        if *tab == anchor {
            return Err(ActionError::Invalid("a tab can't split with itself"));
        }
        let link = self.require_listed_tab(tab)?;
        let lead = self.require_listed_tab(&anchor)?;
        let window = lead.window_id.clone();
        if link.window_id != window || link.profile_id != lead.profile_id {
            return Err(ActionError::Invalid(
                "split tabs must share a window and profile",
            ));
        }
        if self
            .s
            .window(window.as_str())
            .is_none_or(|w| w.kind == WindowKind::LittleArdia)
        {
            return Err(ActionError::Invalid("Little Ardia shows no split"));
        }
        if self.s.split_of(tab.as_str()).is_some() {
            return Err(ActionError::Invalid("the link is already split"));
        }
        let existing = self.s.split_of(anchor.as_str()).cloned();
        let displaced = existing.as_ref().and_then(|split| {
            let panes = split.tab_ids();
            let at = panes.iter().position(|p| *p == anchor)?;
            let full =
                !SplitView::can_insert(Some(split.as_ref()), anchor.as_str(), SplitSide::Right);
            let next = panes
                .get(at + 1)
                .or_else(|| panes.last().filter(|_| full))?;
            (*next != anchor).then(|| next.clone())
        });
        let view = match (&existing, &displaced) {
            (Some(split), Some(pane)) => {
                let ids: Vec<TabId> = split
                    .tab_ids()
                    .into_iter()
                    .map(|id| if id == *pane { tab.clone() } else { id })
                    .collect();
                split.with_pane_ids(&ids)
            }
            (Some(split), None) => split
                .inserted(&anchor, tab, SplitSide::Right)
                .ok_or(ActionError::Invalid("this split is full"))?,
            (None, _) => SplitView::paired(
                self.ids.split(),
                window.clone(),
                &anchor,
                tab,
                SplitSide::Right,
            ),
        };
        let ejected_origin = displaced
            .as_ref()
            .and_then(|p| existing.as_ref().and_then(|s| s.origins.get(p).cloned()));
        let joins_lane = self.fresh_pane_joins_lane(&lead, existing.as_deref());
        let tab_origin = joins_lane
            .then(|| self.capture_pane_origin(tab, &anchor))
            .flatten();
        if link.opener_id.as_ref() != Some(&anchor)
            && let Some(link) = self.tab_mut(tab)
        {
            link.opener_id = Some(anchor.clone());
            link.link_opener_id = Some(anchor.clone());
        }
        if joins_lane {
            self.join_lane(&anchor, std::slice::from_ref(tab));
        }
        let id = view.id.clone();
        self.replace_split(&id, Some(view));
        self.set_pane_origin(
            &id,
            displaced.as_ref(),
            tab_origin.map(|o| (tab.clone(), o)),
        );
        if joins_lane && !lead.pin.as_ref().is_some_and(TabPin::is_tile) {
            self.place_beside_panes(&window, tab, &anchor);
        }
        if let Some((pane, origin)) = displaced.as_ref().zip(ejected_origin) {
            self.restore_pane_origins(&window, vec![(pane.clone(), origin)]);
        } else if let Some(pane) =
            displaced.filter(|p| self.s.tabs.get(p).is_some_and(|t| t.pin.is_none()))
        {
            self.place_beside_panes(&window, &pane, &anchor);
        }
        self.reorder_window(&window);
        if self.order_tabs_as_panes(&window, &id) {
            self.reorder_window(&window);
        }
        self.out.split = Some(id);
        Ok(())
    }

    pub(super) fn drop_into_split(
        &mut self,
        tab: &TabId,
        anchor: &TabId,
        side: SplitSide,
    ) -> Result<(), ActionError> {
        if tab == anchor {
            return Err(ActionError::Invalid("a tab can't split with itself"));
        }
        let moving = self.require_listed_tab(tab)?;
        let target = self.require_listed_tab(anchor)?;
        if moving.window_id != target.window_id || moving.profile_id != target.profile_id {
            return Err(ActionError::Invalid(
                "split tabs must share a window and profile",
            ));
        }
        let window = target.window_id.clone();
        let existing = self.s.split_of(anchor.as_str()).cloned();
        if let Some(split) = existing
            .as_ref()
            .filter(|split| split.contains(tab.as_str()))
        {
            let moved = split
                .moved_pane(tab, anchor, side)
                .ok_or(ActionError::Invalid("that pane can't move"))?;
            self.replace_split(&split.id, Some(moved));
            self.reorder_window(&window);
            self.activate(tab);
            return Ok(());
        }
        if !SplitView::can_insert(existing.as_deref(), anchor.as_str(), side) {
            return Err(ActionError::Invalid("this split is full"));
        }
        if leaves_top_apps(&moving, &target) {
            let joins_lane = self.fresh_pane_joins_lane(&target, existing.as_deref());
            let copy = self.split_copy_of_top_app(tab, joins_lane)?;
            return self.dock_in_split(&copy, &target, existing.as_deref(), side, joins_lane, None);
        }
        let (carried, dissolved) = self.detach_from_splits(&HashSet::from([tab.clone()]));
        let result = self.dock_in_split(
            tab,
            &target,
            existing.as_deref(),
            side,
            true,
            carried.get(tab).cloned(),
        );
        self.restore_dissolved_origins(dissolved);
        result
    }

    fn dock_in_split(
        &mut self,
        tab: &TabId,
        target: &Tab,
        existing: Option<&SplitView>,
        side: SplitSide,
        joins_lane: bool,
        carried: Option<crate::split_origins::PaneOrigin>,
    ) -> Result<(), ActionError> {
        let anchor = &target.id;
        let window = target.window_id.clone();
        let tab_origin = joins_lane
            .then(|| self.resolve_pane_origin(tab, anchor, carried))
            .flatten();
        if joins_lane {
            if !target.pin.as_ref().is_some_and(TabPin::is_tile) {
                self.place_beside_panes(&window, tab, anchor);
            }
            self.join_lane(anchor, std::slice::from_ref(tab));
        }
        let mut view = match existing {
            Some(split) => split
                .inserted(anchor, tab, side)
                .ok_or(ActionError::Invalid("this split is full"))?,
            None => SplitView::paired(self.ids.split(), window.clone(), anchor, tab, side),
        };
        if let Some(origin) = tab_origin {
            view.origins.insert(tab.clone(), origin);
        }
        let id = view.id.clone();
        self.replace_split(&id, Some(view));
        self.reorder_window(&window);
        if self.order_tabs_as_panes(&window, &id) {
            self.reorder_window(&window);
        }
        self.out.split = Some(id);
        self.activate(tab);
        Ok(())
    }

    fn split_copy_of_top_app(
        &mut self,
        top_app: &TabId,
        beside_top_app: bool,
    ) -> Result<TabId, ActionError> {
        let copy = self.duplicate_at(top_app, true, beside_top_app)?;
        self.out.counts.push(("split_top_app_copies", 1));
        Ok(copy)
    }

    fn place_beside_panes(&mut self, window: &WindowId, tab: &TabId, anchor: &TabId) {
        let panes = self
            .s
            .split_of(anchor.as_str())
            .map_or_else(|| vec![anchor.clone()], |s| s.tab_ids());
        let Some(w) = self.s.windows.get(window) else {
            return;
        };
        let mut order: Vec<TabId> = w.tab_ids.iter().filter(|t| *t != tab).cloned().collect();
        let at = panes
            .iter()
            .filter_map(|p| order.iter().position(|t| t == p))
            .max()
            .map_or(order.len(), |i| i + 1);
        order.insert(at, tab.clone());
        if order != w.tab_ids
            && let Some(w) = self.window_mut(window)
        {
            w.tab_ids = order;
        }
    }

    fn order_tabs_as_panes(&mut self, window: &WindowId, split: &SplitId) -> bool {
        let Some(view) = self.s.splits.get(split).cloned() else {
            return false;
        };
        let panes = view.tab_ids();
        let members = groups::pinned_group_members(&self.s.groups);
        let ranks: HashSet<u8> = panes
            .iter()
            .filter_map(|p| self.s.tabs.get(p))
            .map(|t| section_rank(t, &members))
            .collect();
        let Some(w) = self.s.windows.get(window) else {
            return false;
        };
        let mut slots: Vec<usize> = panes
            .iter()
            .filter_map(|p| w.tab_ids.iter().position(|t| t == p))
            .collect();
        if ranks.len() != 1 || slots.len() != panes.len() {
            return false;
        }
        slots.sort_unstable();
        let mut order = w.tab_ids.clone();
        for (slot, pane) in slots.into_iter().zip(panes) {
            order[slot] = pane;
        }
        if order == w.tab_ids {
            return false;
        }
        if let Some(w) = self.window_mut(window) {
            w.tab_ids = order;
        }
        true
    }

    pub(super) fn replace_split_pane(
        &mut self,
        pane: &TabId,
        tab: &TabId,
    ) -> Result<(), ActionError> {
        let (split, held) = self.pane_taker(pane, tab)?;
        let incoming = self.require_listed_tab(tab)?;
        if leaves_top_apps(&incoming, &held) {
            let copy = self.split_copy_of_top_app(tab, false)?;
            self.place_beside_panes(&held.window_id, &copy, pane);
            return self.finish_replace_split_pane(&split, &held, pane, &copy, false);
        }
        self.finish_replace_split_pane(&split, &held, pane, tab, true)
    }

    pub(super) fn put_tab_in_pane(&mut self, pane: &TabId, tab: &TabId) -> Result<(), ActionError> {
        let (split, held) = self.pane_taker(pane, tab)?;
        let ejected_origin = self
            .s
            .splits
            .get(&split)
            .and_then(|s| s.origins.get(pane).cloned());
        let top_app = self
            .s
            .tabs
            .get(tab)
            .is_some_and(|t| t.pin.as_ref().is_some_and(TabPin::is_tile));
        let (incoming, incoming_origin, dissolved) = if top_app {
            (self.duplicate(tab, true)?, None, Vec::new())
        } else {
            let (carried, dissolved) = self.detach_from_splits(&HashSet::from([tab.clone()]));
            let origin = self.resolve_pane_origin(tab, pane, carried.get(tab).cloned());
            (tab.clone(), origin, dissolved)
        };
        self.join_lane(pane, std::slice::from_ref(&incoming));
        self.fill_pane(&split, pane, &incoming)?;
        self.set_pane_origin(
            &split,
            Some(pane),
            incoming_origin.map(|o| (incoming.clone(), o)),
        );
        let window = held.window_id.clone();
        if !held.pin.as_ref().is_some_and(TabPin::is_tile) {
            self.take_pane_slot(&window, &incoming, pane);
        }
        if let Some(origin) = ejected_origin {
            self.restore_pane_origins(&window, vec![(pane.clone(), origin)]);
        }
        self.restore_dissolved_origins(dissolved);
        self.reorder_window(&window);
        if self.order_tabs_as_panes(&window, &split) {
            self.reorder_window(&window);
        }
        self.out.split = Some(split);
        self.activate(&incoming);
        Ok(())
    }

    fn take_pane_slot(&mut self, window: &WindowId, tab: &TabId, pane: &TabId) {
        let Some(w) = self.s.windows.get(window) else {
            return;
        };
        let mut order: Vec<TabId> = w.tab_ids.iter().filter(|t| *t != tab).cloned().collect();
        let Some(at) = order.iter().position(|t| t == pane) else {
            return;
        };
        order.insert(at, tab.clone());
        if order != w.tab_ids
            && let Some(w) = self.window_mut(window)
        {
            w.tab_ids = order;
        }
    }

    fn pane_taker(&self, pane: &TabId, tab: &TabId) -> Result<(SplitId, Arc<Tab>), ActionError> {
        let split = self
            .s
            .split_of(pane.as_str())
            .ok_or(ActionError::Invalid("the pane isn't split"))?;
        let held = self.require_tab(pane)?;
        let incoming = self.require_listed_tab(tab)?;
        if split.contains(tab.as_str())
            || incoming.window_id != held.window_id
            || incoming.profile_id != held.profile_id
        {
            return Err(ActionError::Invalid("that tab can't take this pane"));
        }
        Ok((split.id.clone(), held))
    }

    pub(super) fn remove_empty_split_pane(&mut self, tab: &TabId) -> Result<(), ActionError> {
        let held = self.require_tab(tab)?;
        let empty = crate::tabs::is_new_tab_url(&held.url);
        if !empty || self.s.split_of(tab.as_str()).is_none() {
            return Err(ActionError::Invalid(
                "only an empty split pane closes this way",
            ));
        }
        self.close_tabs_recording(std::slice::from_ref(tab), false, false);
        Ok(())
    }

    pub(super) fn replace_split(&mut self, split: &SplitId, view: Option<SplitView>) {
        push_unique(&mut self.out.changes.splits, split);
        let splits = self.splits_mut();
        match view {
            Some(view) if view.pane_count() >= 2 => {
                splits.insert(split.clone(), Arc::new(view));
            }
            _ => {
                splits.shift_remove(split);
            }
        }
    }

    pub(super) fn require_split(&self, split: &SplitId) -> Result<Arc<SplitView>, ActionError> {
        self.s
            .splits
            .get(split)
            .cloned()
            .ok_or_else(|| ActionError::NoSplit(split.to_string()))
    }

    pub(super) fn focus_pane(&mut self, window: &WindowId, delta: i32) -> Result<(), ActionError> {
        let w = self.require_window(window)?;
        let active = w
            .active_tab()
            .cloned()
            .ok_or(ActionError::Invalid("there is no active tab"))?;
        let split = self
            .s
            .split_of(active.as_str())
            .cloned()
            .ok_or(ActionError::Invalid("the active tab isn't split"))?;
        let panes = split.tab_ids();
        let at = panes.iter().position(|p| *p == active).unwrap_or(0) as i64;
        let next = (at + i64::from(delta)).rem_euclid(panes.len() as i64) as usize;
        self.switch_to(&panes[next]);
        Ok(())
    }

    pub(super) fn move_pane(
        &mut self,
        tab: &TabId,
        direction: PaneDirection,
    ) -> Result<(), ActionError> {
        let split = self
            .s
            .split_of(tab.as_str())
            .cloned()
            .ok_or(ActionError::Invalid("the tab isn't split"))?;
        let neighbor = split
            .neighbor(tab.as_str(), direction)
            .ok_or(ActionError::Invalid("there is no pane that way"))?;
        let side = match direction {
            PaneDirection::Left => SplitSide::Left,
            PaneDirection::Right => SplitSide::Right,
            PaneDirection::Up => SplitSide::Top,
            PaneDirection::Down => SplitSide::Bottom,
        };
        let moved = split
            .moved_pane(tab, &neighbor, side)
            .ok_or(ActionError::Invalid("that pane can't move"))?;
        let id = split.id.clone();
        self.replace_split(&id, Some(moved));
        let window = split.window_id.clone();
        self.reorder_window(&window);
        Ok(())
    }

    pub(super) fn swap_panes(&mut self, a: TabId, b: TabId) -> Result<(), ActionError> {
        let split = self
            .s
            .split_of(a.as_str())
            .cloned()
            .ok_or(ActionError::Invalid("the tab isn't split"))?;
        let swapped = split
            .swapped(a.as_str(), b.as_str())
            .ok_or(ActionError::Invalid("both tabs must be panes of one split"))?;
        let window = split.window_id.clone();
        self.replace_split(&split.id, Some(swapped));
        self.reorder_window(&window);
        Ok(())
    }

    pub(super) fn resize_split(
        &mut self,
        split: SplitId,
        sizes: Vec<f64>,
    ) -> Result<(), ActionError> {
        let view = self.require_split(&split)?;
        let resized = view
            .resized(&sizes)
            .ok_or(ActionError::Invalid("sizes must be positive, one per slot"))?;
        self.replace_split(&split, Some(resized));
        Ok(())
    }

    pub(super) fn restack_split(
        &mut self,
        split: SplitId,
        stack_sizes: [f64; 2],
    ) -> Result<(), ActionError> {
        let view = self.require_split(&split)?;
        let restacked = view.restacked(stack_sizes).ok_or(ActionError::Invalid(
            "stack sizes must be positive and the split must hold a stack",
        ))?;
        self.replace_split(&split, Some(restacked));
        Ok(())
    }

    pub(super) fn reverse_split(&mut self, split: SplitId) -> Result<(), ActionError> {
        let view = self.require_split(&split)?;
        let mut reversed = (*view).clone();
        reversed.slots.reverse();
        self.replace_split(&split, Some(reversed));
        Ok(())
    }

    pub(super) fn flip_split(&mut self, split: SplitId) -> Result<(), ActionError> {
        let view = self.require_split(&split)?;
        self.replace_split(&split, Some(view.flipped()));
        Ok(())
    }
}

fn leaves_top_apps(moving: &Tab, target: &Tab) -> bool {
    moving.pin.as_ref().is_some_and(TabPin::is_tile)
        && !target.pin.as_ref().is_some_and(TabPin::is_tile)
}
