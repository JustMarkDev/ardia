use super::*;

impl Tx<'_> {
    pub(super) fn create_group(
        &mut self,
        tabs: &[TabId],
        name: &str,
    ) -> Result<GroupId, ActionError> {
        self.create_group_as(tabs, name, false)
    }

    pub(super) fn create_group_as(
        &mut self,
        tabs: &[TabId],
        name: &str,
        pinned: bool,
    ) -> Result<GroupId, ActionError> {
        let tabs = &self.with_split_partners(tabs.to_vec());
        self.require_listed_tab(
            tabs.first()
                .ok_or(ActionError::Invalid("a group needs at least one tab"))?,
        )?;
        let members: Vec<TabId> = tabs
            .iter()
            .filter(|t| {
                self.is_listed(t)
                    && self
                        .s
                        .tabs
                        .get(*t)
                        .is_some_and(|t| t.pin.as_ref().is_none_or(TabPin::is_row))
            })
            .cloned()
            .collect();
        let Some(first) = members.first().and_then(|t| self.s.tabs.get(t)).cloned() else {
            return Err(ActionError::Invalid("pinned tabs can't join a group"));
        };
        if members.iter().any(|t| {
            self.s
                .tabs
                .get(t)
                .is_some_and(|t| t.window_id != first.window_id || t.profile_id != first.profile_id)
        }) {
            return Err(ActionError::Invalid(
                "grouped tabs must share a window and profile",
            ));
        }
        if pinned && first.profile_id.is_incognito() {
            return Err(ActionError::Invalid("incognito groups can't be pinned"));
        }
        let had_rows = self.house_pinned_rows(&members);
        let id = self.ids.group();
        let mut group = TabGroup::new(
            id.clone(),
            first.window_id.clone(),
            first.profile_id.clone(),
            Vec::new(),
            self.now,
        );
        group.name = name.trim().to_owned();
        let order = self
            .s
            .windows
            .get(&first.window_id)
            .map(|w| w.tab_ids.clone())
            .unwrap_or_default();
        let gone: HashSet<TabId> = members.iter().cloned().collect();
        group.tab_ids = order
            .iter()
            .filter(|t| gone.contains(*t))
            .cloned()
            .collect();
        let container = groups::common_group(&self.s.groups, &members);
        let keep: HashSet<GroupId> = container
            .iter()
            .flat_map(|c| {
                let mut chain = groups::ancestors(&self.s.groups, c.as_str());
                chain.push(c.clone());
                chain
            })
            .collect();
        match container.as_ref().and_then(|c| self.s.groups.get(c)) {
            Some(parent) => {
                group.parent_id = Some(parent.id.clone());
                group.pinned = parent.pinned;
            }
            None => group.pinned = had_rows || pinned,
        }
        let left = groups::leave_groups_keeping(&self.s.groups, &gone, &keep);
        if left != *self.s.groups {
            self.set_groups(left);
        }
        if group.pinned {
            self.home_pinned_members(&members);
        }
        let block = group.tab_ids.clone();
        self.s.lookups.reset_groups();
        Arc::make_mut(&mut self.s.groups).insert(id.clone(), Arc::new(group));
        self.out.changes.note(Topics::GROUPS, false);
        push_unique(&mut self.out.changes.groups, &id);
        if let Some(w) = self.window_mut(&first.window_id) {
            w.tab_ids = groups::place_block(&w.tab_ids, &block);
        }
        self.reorder_window(&first.window_id);
        self.out.group = Some(id.clone());
        Ok(id)
    }

    fn house_pinned_rows(&mut self, tabs: &[TabId]) -> bool {
        let rows: Vec<TabId> = tabs
            .iter()
            .filter(|t| {
                self.s
                    .tabs
                    .get(*t)
                    .and_then(|t| t.pin.as_ref())
                    .is_some_and(TabPin::is_row)
            })
            .cloned()
            .collect();
        for id in &rows {
            if let Some(t) = self.tab_mut(id) {
                let home = t.pin_home().to_owned();
                t.pin = None;
                t.pinned_url = Some(home).filter(|h| !h.is_empty());
            }
        }
        !rows.is_empty()
    }

    fn home_pinned_members(&mut self, tabs: &[TabId]) {
        for id in tabs {
            if let Some(t) = self.s.tabs.get(id)
                && t.pin.is_none()
                && t.pinned_url.as_deref().is_none_or(str::is_empty)
                && !t.url.is_empty()
                && let Some(t) = self.tab_mut(id)
            {
                t.pinned_url = Some(t.url.clone());
            }
        }
    }

    pub(super) fn drop_into_group(
        &mut self,
        group: GroupId,
        tabs: Vec<TabId>,
    ) -> Result<(), ActionError> {
        let g = self
            .s
            .groups
            .get(&group)
            .cloned()
            .ok_or_else(|| ActionError::NoGroup(group.to_string()))?;
        let tabs: Vec<TabId> = self
            .with_split_partners(tabs)
            .into_iter()
            .filter(|t| {
                self.is_listed(t)
                    && self.s.tabs.get(t).is_some_and(|tab| {
                        tab.window_id == g.window_id && tab.profile_id == g.profile_id
                    })
            })
            .collect();
        self.unpin_into(&group, &tabs);
        self.add_to_group(group, tabs)
    }

    pub(super) fn unpin_into(&mut self, group: &GroupId, tabs: &[TabId]) {
        let housed = self.s.groups.get(group).is_some_and(|g| g.pinned);
        for id in tabs {
            if let Some(t) = self.tab_mut(id)
                && t.pin.is_some()
            {
                let home = t.pin_home().to_owned();
                t.pin = None;
                t.pinned_url = Some(home).filter(|h| housed && !h.is_empty());
            }
        }
    }

    pub(super) fn close_group(&mut self, group: &GroupId) -> Result<(), ActionError> {
        self.close_or_delete_group(group, false)
    }

    pub(super) fn delete_group(&mut self, group: &GroupId) -> Result<(), ActionError> {
        self.close_or_delete_group(group, true)
    }

    pub(super) fn duplicate_group(&mut self, group: &GroupId) -> Result<GroupId, ActionError> {
        let g = self
            .s
            .groups
            .get(group)
            .cloned()
            .ok_or_else(|| ActionError::NoGroup(group.to_string()))?;
        let window = g.window_id.clone();
        let after = self
            .s
            .windows
            .get(&window)
            .and_then(|w| {
                g.tab_ids
                    .last()
                    .and_then(|last| w.tab_ids.iter().position(|t| t == last))
            })
            .map_or(0, |i| i + 1);
        let originals: Vec<(TabId, TabSnapshot)> = g
            .tab_ids
            .iter()
            .filter_map(|t| self.s.tabs.get(t))
            .map(|t| {
                (
                    t.id.clone(),
                    TabSnapshot {
                        pin: None,
                        last_active_at: None,
                        ..t.snapshot()
                    },
                )
            })
            .collect();
        #[expect(
            clippy::needless_collect,
            reason = "originals is consumed by the loop below before sources is zipped"
        )]
        let sources: Vec<TabId> = originals.iter().map(|(id, _)| id.clone()).collect();
        let mut copies = Vec::with_capacity(originals.len());
        let mut insert_at = Some(after);
        for (_, snapshot) in originals {
            let id = self.new_tab(
                &window,
                NewTab {
                    index: insert_at,
                    background: true,
                    ..NewTab::restoring(snapshot)
                },
            )?;
            insert_at = self
                .s
                .windows
                .get(&window)
                .and_then(|w| w.tab_ids.iter().position(|t| t == &id))
                .map(|i| i + 1);
            copies.push(id);
        }
        if copies.is_empty() {
            return Err(ActionError::Invalid("the group has no tabs"));
        }
        let copy = self.create_group_as(&copies, &g.name, g.pinned)?;
        let parent = g.parent_id.clone().filter(|p| {
            self.s
                .groups
                .get(p)
                .is_some_and(|pg| pg.window_id == window && pg.profile_id == g.profile_id)
        });
        let mut next = (*self.s.groups).clone();
        if let Some(made) = next.get_mut(&copy) {
            let made = Arc::make_mut(made);
            made.icon = g.icon.clone();
            made.color = g.color;
            made.pinned = g.pinned;
            if made.parent_id.is_none() {
                made.parent_id = parent;
            }
        }
        groups::hold_in_ancestors(&mut next, &copy, &copies);
        self.set_groups(next);
        if let Some(last) = g.tab_ids.last()
            && let Some(w) = self.window_mut(&window)
        {
            let copy_set: HashSet<&TabId> = copies.iter().collect();
            let mut rest: Vec<TabId> = w
                .tab_ids
                .iter()
                .filter(|t| !copy_set.contains(t))
                .cloned()
                .collect();
            let pos = rest
                .iter()
                .position(|t| t == last)
                .map_or(rest.len(), |i| i + 1);
            rest.splice(pos..pos, copies.iter().cloned());
            w.tab_ids = rest;
        }
        let copied: HashMap<TabId, TabId> =
            sources.into_iter().zip(copies.iter().cloned()).collect();
        let mut parents: HashMap<GroupId, GroupId> = HashMap::from([(g.id.clone(), copy.clone())]);
        for nested in groups::descendants(&self.s.groups, g.id.as_str()) {
            let Some(original) = self.s.groups.get(&nested).cloned() else {
                continue;
            };
            let members: Vec<TabId> = original
                .tab_ids
                .iter()
                .filter_map(|t| copied.get(t).cloned())
                .collect();
            let Some(parent) = original
                .parent_id
                .as_ref()
                .and_then(|p| parents.get(p).cloned())
            else {
                continue;
            };
            if members.is_empty() {
                continue;
            }
            let id = self.ids.group();
            let mut made = TabGroup::new(
                id.clone(),
                window.clone(),
                original.profile_id.clone(),
                members,
                self.now,
            );
            made.name = original.name.clone();
            made.icon = original.icon.clone();
            made.color = original.color;
            made.collapsed = original.collapsed;
            made.pinned = original.pinned;
            made.parent_id = Some(parent);
            Arc::make_mut(&mut self.s.groups).insert(id.clone(), Arc::new(made));
            push_unique(&mut self.out.changes.groups, &id);
            parents.insert(nested, id);
        }
        self.reorder_window(&window);
        self.out.changes.note(Topics::GROUPS, false);
        push_unique(&mut self.out.changes.groups, &copy);
        self.out.group = Some(copy.clone());
        Ok(copy)
    }

    pub(super) fn move_group_to_window(
        &mut self,
        group: &GroupId,
        window: &WindowId,
    ) -> Result<(), ActionError> {
        let g = self
            .s
            .groups
            .get(group)
            .cloned()
            .ok_or_else(|| ActionError::NoGroup(group.to_string()))?;
        if g.window_id == *window {
            return Ok(());
        }
        self.require_window(window)?;
        let mut family: Vec<Arc<TabGroup>> = vec![Arc::clone(&g)];
        family.extend(
            groups::descendants(&self.s.groups, g.id.as_str())
                .iter()
                .filter_map(|id| self.s.groups.get(id).cloned()),
        );
        let tabs = g.tab_ids.clone();
        for tab in &tabs {
            self.move_tab(tab, window, usize::MAX)?;
        }
        let groups = Arc::make_mut(&mut self.s.groups);
        for member in family {
            let mut moved = (*member).clone();
            moved.window_id = window.clone();
            if moved.id == g.id {
                moved.parent_id = None;
            }
            moved.tab_ids.retain(|t| tabs.contains(t));
            push_unique(&mut self.out.changes.groups, &moved.id);
            groups.insert(moved.id.clone(), Arc::new(moved));
        }
        self.out.changes.note(Topics::GROUPS, false);
        if let Some(w) = self.window_mut(window) {
            w.tab_ids = groups::place_block(&w.tab_ids, &tabs);
        }
        self.reorder_window(window);
        Ok(())
    }

    pub(super) fn new_nested_group(&mut self, parent: &GroupId) -> Result<GroupId, ActionError> {
        let p = self
            .s
            .groups
            .get(parent)
            .cloned()
            .ok_or_else(|| ActionError::NoGroup(parent.to_string()))?;
        let index = self
            .s
            .windows
            .get(&p.window_id)
            .and_then(|w| {
                p.tab_ids
                    .last()
                    .and_then(|last| w.tab_ids.iter().position(|t| t == last))
            })
            .map(|i| i + 1);
        let tab = self.new_tab(
            &p.window_id,
            NewTab {
                profile: Some(p.profile_id.clone()),
                index,
                ..NewTab::default()
            },
        )?;
        self.add_to_group(parent.clone(), vec![tab.clone()])?;
        let child = self.create_group(std::slice::from_ref(&tab), "")?;
        if let Some(made) = Arc::make_mut(&mut self.s.groups).get_mut(&child) {
            let made = Arc::make_mut(made);
            made.parent_id = Some(parent.clone());
            made.pinned = p.pinned;
        }
        if let Some(opened) = Arc::make_mut(&mut self.s.groups).get_mut(parent) {
            Arc::make_mut(opened).collapsed = false;
        }
        self.activate(&tab);
        push_unique(&mut self.out.changes.groups, parent);
        self.out.group = Some(child.clone());
        Ok(child)
    }

    fn close_or_delete_group(&mut self, group: &GroupId, deleted: bool) -> Result<(), ActionError> {
        let mut g = self
            .s
            .groups
            .get(group)
            .cloned()
            .ok_or_else(|| ActionError::NoGroup(group.to_string()))?;
        let mut walked: HashSet<GroupId> = HashSet::from([g.id.clone()]);
        while let Some(parent) = g
            .parent_id
            .as_ref()
            .and_then(|p| self.s.groups.get(p))
            .filter(|p| p.tab_ids.len() == g.tab_ids.len() && walked.insert(p.id.clone()))
        {
            g = Arc::clone(parent);
        }
        let (open_tabs, tabs): (Vec<TabId>, Vec<TabSnapshot>) = g
            .tab_ids
            .iter()
            .filter_map(|t| self.s.tabs.get(t))
            .map(|t| (t.id.clone(), t.snapshot()))
            .unzip();
        let private = self
            .s
            .windows
            .get(&g.window_id)
            .is_some_and(|w| w.kind == WindowKind::Incognito);
        if !private && tabs.iter().any(|t| !t.url.is_empty()) {
            let descendants = groups::descendants(&self.s.groups, g.id.as_str());
            let subtree = std::iter::once(&g.id).chain(&descendants);
            let extra = TabGroup::closed_chromium_ids(&self.s.groups, subtree);
            let nested = descendants
                .iter()
                .filter_map(|id| self.s.groups.get(id))
                .map(|c| crate::closed::NestedGroupSnapshot {
                    id: c.id.clone(),
                    name: c.name.clone(),
                    icon: c.icon.clone(),
                    color: c.color,
                    collapsed: c.collapsed,
                    parent_id: c.parent_id.clone().unwrap_or_default(),
                    tab_indexes: c
                        .tab_ids
                        .iter()
                        .filter_map(|t| g.tab_ids.iter().position(|m| m == t))
                        .collect(),
                })
                .collect();
            let engine_ids = g
                .tab_ids
                .iter()
                .filter_map(|t| self.s.tabs.get(t))
                .map(|t| {
                    t.page
                        .pending_restore()
                        .map_or_else(|| t.id.to_string(), str::to_owned)
                })
                .collect();
            let entry = ClosedGroup {
                kind: crate::closed::ClosedKind::Group,
                id: self.ids.entry("cg"),
                group: ClosedGroup::header_of(&g),
                tabs,
                tab_ids: Some(engine_ids),
                closed_tab_ids: open_tabs,
                nested,
                window_id: g.window_id.clone(),
                index: self
                    .s
                    .windows
                    .get(&g.window_id)
                    .and_then(|w| {
                        g.tab_ids
                            .first()
                            .and_then(|f| w.tab_ids.iter().position(|t| t == f))
                    })
                    .unwrap_or(0),
                profile_index: g
                    .tab_ids
                    .first()
                    .and_then(|f| self.s.profile_index(&g.window_id, &g.profile_id, f)),
                closed_at: self.now,
                extra,
            };
            if deleted {
                self.closed_mut().deleted_groups.push(entry);
            } else {
                self.closed_mut().push_group(entry);
            }
        }
        let members = g.tab_ids.clone();
        let pick = self.above_group_pick(&g);
        if let Some(w) = self.s.windows.get(&g.window_id).cloned() {
            let all_gone = w
                .tab_ids
                .iter()
                .filter(|t| {
                    self.s
                        .tabs
                        .get(*t)
                        .is_some_and(|t| t.profile_id == w.profile_id)
                })
                .all(|t| members.contains(t));
            if all_gone {
                self.new_tab(
                    &w.id,
                    NewTab {
                        background: true,
                        ..NewTab::default()
                    },
                )?;
            }
        }
        self.remove_tabs_after(&members, false, pick);
        Ok(())
    }

    pub(super) fn restore_group(
        &mut self,
        entry: &ClosedGroup,
        requested: Option<&WindowId>,
    ) -> Result<GroupId, ActionError> {
        self.closed_mut().remove(entry.id.as_str());
        let usable = |w: &&Arc<BrowserWindow>| w.kind == WindowKind::Main;
        let window = match self
            .s
            .windows
            .get(&entry.window_id)
            .filter(usable)
            .or_else(|| requested.and_then(|r| self.s.windows.get(r)).filter(usable))
            .map(|w| w.id.clone())
            .or_else(|| self.s.main_window_for(None).cloned())
        {
            Some(w) => w,
            None => self.open_window(
                WindowKind::Main,
                entry.tabs.first().map(|t| t.profile_id.clone()),
                None,
                None,
            )?,
        };
        let shown = self.s.windows[&window].profile_id.clone();
        let profile = entry
            .tabs
            .first()
            .map(|t| t.profile_id.clone())
            .filter(|p| self.s.profiles.contains_key(p))
            .unwrap_or(shown);
        let start = (window == entry.window_id)
            .then(|| {
                entry.profile_index.map_or(Some(entry.index), |pi| {
                    self.index_for_profile_index(&window, &profile, pi)
                })
            })
            .flatten();
        let mut made = Vec::with_capacity(entry.tabs.len());
        let mut insert_at = start;
        for (i, snap) in entry.tabs.iter().enumerate() {
            let id = self.new_tab(
                &window,
                NewTab {
                    background: true,
                    index: insert_at,
                    ..NewTab::restoring(TabSnapshot {
                        pin: None,
                        profile_id: profile.clone(),
                        ..snap.clone()
                    })
                },
            )?;
            let wake = entry
                .tab_ids
                .as_ref()
                .and_then(|ids| ids.get(i))
                .filter(|_| !snap.url.is_empty())
                .map(|key| crate::model::restore_id(&TabId::new(key)));
            if let Some(t) = self.tab_mut(&id) {
                t.page = TabPage {
                    kind: PageKind::Idle,
                    wake,
                    nav: None,
                    nav_seq: 0,
                    made_by: None,
                };
                t.unseen = false;
            }
            insert_at = self
                .s
                .windows
                .get(&window)
                .and_then(|w| w.tab_ids.iter().position(|t| t == &id))
                .map(|p| p + 1);
            made.push(id);
        }
        if made.is_empty() {
            return Err(ActionError::Invalid("the group had no tabs"));
        }
        self.out.reopened_tabs.extend(
            entry
                .closed_tab_ids
                .iter()
                .cloned()
                .zip(made.iter().cloned()),
        );
        let mut groups = (*self.s.groups).clone();
        let mut restore_token = TabGroup::chromium_id_restorer(&groups, &entry.extra);
        let gid = TabGroup::reopened_id(&groups, &entry.group.id, self.ids);
        let parent = entry.group.parent_id.clone().filter(|p| {
            groups
                .get(p)
                .is_some_and(|g| g.window_id == window && g.profile_id == profile)
        });
        let mut root = TabGroup::new(
            gid.clone(),
            window.clone(),
            profile.clone(),
            made.clone(),
            self.now,
        );
        root.name = entry.group.name.clone();
        root.icon = entry.group.icon.clone();
        root.color = entry.group.color;
        restore_token(&mut root, &entry.group.id);
        let pinned = parent
            .as_ref()
            .and_then(|p| groups.get(p))
            .map_or(entry.group.pinned, |g| g.pinned);
        root.pinned = pinned;
        let parent_span: Option<(usize, usize)> = parent.as_ref().and_then(|parent_id| {
            let existing = self.s.groups.get(parent_id)?;
            let w = self.s.windows.get(&window)?;
            let placed: HashSet<&TabId> = made.iter().collect();
            let mut min_pos: Option<usize> = None;
            let mut max_pos: Option<usize> = None;
            let mut rest_idx = 0usize;
            for id in &w.tab_ids {
                if placed.contains(id) {
                    continue;
                }
                if existing.tab_ids.contains(id) {
                    min_pos = Some(min_pos.map_or(rest_idx, |m| m.min(rest_idx)));
                    max_pos = Some(max_pos.map_or(rest_idx, |m| m.max(rest_idx)));
                }
                rest_idx += 1;
            }
            min_pos.zip(max_pos)
        });
        root.parent_id = parent;
        groups.insert(gid.clone(), Arc::new(root));
        let mut renamed: Vec<(GroupId, GroupId)> = vec![(entry.group.id.clone(), gid.clone())];
        for n in &entry.nested {
            let Some(parent) = renamed
                .iter()
                .find(|(old, _)| *old == n.parent_id)
                .map(|(_, new)| new.clone())
            else {
                continue;
            };
            let members: Vec<TabId> = n
                .tab_indexes
                .iter()
                .filter_map(|i| made.get(*i).cloned())
                .collect();
            if members.is_empty() {
                continue;
            }
            let id = TabGroup::reopened_id(&groups, &n.id, self.ids);
            let mut child = TabGroup::new(
                id.clone(),
                window.clone(),
                profile.clone(),
                members,
                self.now,
            );
            child.name = n.name.clone();
            child.icon = n.icon.clone();
            child.color = n.color;
            restore_token(&mut child, &n.id);
            child.collapsed = n.collapsed;
            child.pinned = pinned;
            child.parent_id = Some(parent);
            renamed.push((n.id.clone(), id.clone()));
            groups.insert(id, Arc::new(child));
        }
        groups::hold_in_ancestors(&mut groups, &gid, &made);
        if pinned {
            self.home_pinned_members(&made);
        }
        self.set_groups(groups);
        let splice_at = match (start, parent_span) {
            (Some(at), Some((min_pos, max_pos))) => Some(at.clamp(min_pos, max_pos + 1)),
            (None, Some((_, max_pos))) => Some(max_pos + 1),
            (Some(at), None) => Some(at),
            (None, None) => None,
        };
        if let Some(at) = splice_at
            && let Some(w) = self.window_mut(&window)
        {
            let placed: HashSet<&TabId> = made.iter().collect();
            let mut rest: Vec<TabId> = w
                .tab_ids
                .iter()
                .filter(|t| !placed.contains(t))
                .cloned()
                .collect();
            let pos = at.min(rest.len());
            rest.splice(pos..pos, made.iter().cloned());
            w.tab_ids = rest;
        }
        self.reorder_window(&window);
        self.activate(&made[0]);
        self.reopened_into_emptied(&made[0]);
        self.out.group = Some(gid.clone());
        Ok(gid)
    }

    pub(super) fn update_group(
        &mut self,
        group: GroupId,
        patch: GroupPatch,
    ) -> Result<(), ActionError> {
        if patch.pinned == Some(true)
            && self
                .s
                .groups
                .get(&group)
                .is_some_and(|g| g.profile_id.is_incognito())
        {
            return Err(ActionError::Invalid("incognito groups can't be pinned"));
        }
        let before = patch.pinned.is_some().then(|| self.s.clone());
        let g = self
            .group_mut(&group)
            .ok_or_else(|| ActionError::NoGroup(group.to_string()))?;
        if let Some(id) = patch.chromium_group_id {
            g.set_chromium_group_id(id);
        }
        if let Some(name) = patch.name {
            g.name = name.trim().to_owned();
        }
        if let Some(icon) = patch.icon {
            g.icon = icon;
        }
        if let Some(color) = patch.color {
            g.color = color;
        }
        if let Some(collapsed) = patch.collapsed {
            g.collapsed = collapsed;
        }
        if let Some(auto_ungroup) = patch.auto_ungroup {
            g.auto_ungroup = auto_ungroup;
        }
        let hides_shown = patch.shown_tab_ids.as_ref().is_some_and(Vec::is_empty);
        if let Some(shown) = patch.shown_tab_ids {
            g.shown_tab_ids = (!shown.is_empty()).then_some(shown);
        }
        let window = g.window_id.clone();
        let nested = self
            .s
            .groups
            .get(&group)
            .is_some_and(|g| g.parent_id.is_some());
        let tree: Vec<GroupId> = std::iter::once(group.clone())
            .chain(groups::descendants(&self.s.groups, group.as_str()))
            .collect();
        if hides_shown {
            self.out.counts.push(("group_header_hides", 1));
            for id in tree.iter().skip(1) {
                if self.s.groups[id].shown_tab_ids.is_some()
                    && let Some(child) = self.group_mut(id)
                {
                    child.shown_tab_ids = None;
                }
            }
        }
        if let Some(pinned) = patch.pinned.filter(|_| !nested) {
            for id in &tree {
                if let Some(g) = self.group_mut(id) {
                    g.pinned = pinned;
                }
            }
            self.reorder_window(&window);
        }
        if let Some(before) = before {
            self.with_mirrors_unpinned(&before, &group);
            self.dissolve_lone_groups(&tree);
        }
        Ok(())
    }

    pub(super) fn add_to_group(
        &mut self,
        group: GroupId,
        tabs: Vec<TabId>,
    ) -> Result<(), ActionError> {
        let tabs = self.with_split_partners(tabs);
        let g = self
            .s
            .groups
            .get(&group)
            .cloned()
            .ok_or_else(|| ActionError::NoGroup(group.to_string()))?;
        let joining: Vec<TabId> = tabs
            .into_iter()
            .filter(|t| {
                self.is_listed(t)
                    && self.s.tabs.get(t).is_some_and(|tab| {
                        tab.window_id == g.window_id
                            && tab.profile_id == g.profile_id
                            && tab.pin.is_none()
                    })
                    && !g.tab_ids.contains(t)
            })
            .collect();
        if joining.is_empty() {
            return Ok(());
        }
        if g.pinned {
            self.home_pinned_members(&joining);
        }
        let mut next = groups::leave_groups(&self.s.groups, &joining.iter().cloned().collect());
        let Some(target) = next.get_mut(&group) else {
            return Err(ActionError::NoGroup(group.to_string()));
        };
        Arc::make_mut(target)
            .tab_ids
            .extend(joining.iter().cloned());
        groups::hold_in_ancestors(&mut next, &group, &joining);
        self.set_groups(next);
        let order = self
            .s
            .windows
            .get(&g.window_id)
            .map(|w| w.tab_ids.clone())
            .unwrap_or_default();
        let block: Vec<TabId> = g
            .tab_ids
            .iter()
            .chain(joining.iter())
            .filter(|t| order.contains(t))
            .cloned()
            .collect();
        if let Some(w) = self.window_mut(&g.window_id) {
            w.tab_ids = groups::place_block(&w.tab_ids, &block);
        }
        self.reorder_window(&g.window_id);
        Ok(())
    }

    pub(super) fn remove_from_groups(&mut self, tabs: Vec<TabId>) -> Result<(), ActionError> {
        let mut leaving: IndexMap<GroupId, Vec<TabId>> = IndexMap::new();
        for tab in self.with_split_partners(tabs) {
            if let Some(group) = self.s.group_of(tab.as_str()) {
                leaving.entry(group.id.clone()).or_default().push(tab);
            }
        }
        for (group, out) in leaving {
            let Some(g) = self.s.groups.get(&group).cloned() else {
                continue;
            };
            let kept: Vec<TabId> = g
                .tab_ids
                .iter()
                .filter(|t| !out.contains(t))
                .cloned()
                .collect();
            let mut next = (*self.s.groups).clone();
            match kept.last().cloned() {
                Some(last) => {
                    Arc::make_mut(next.get_mut(&group).expect("group")).tab_ids = kept;
                    if let Some(w) = self.window_mut(&g.window_id) {
                        let moving: Vec<TabId> = w
                            .tab_ids
                            .iter()
                            .filter(|t| out.contains(t))
                            .cloned()
                            .collect();
                        w.tab_ids.retain(|t| !out.contains(t));
                        let at = w
                            .tab_ids
                            .iter()
                            .position(|t| *t == last)
                            .map_or(w.tab_ids.len(), |i| i + 1);
                        w.tab_ids.splice(at..at, moving);
                    }
                }
                None => {
                    let was = next.clone();
                    next.shift_remove(&group);
                    groups::reparent(&mut next, &was);
                }
            }
            self.set_groups(next);
            self.reorder_window(&g.window_id);
        }
        Ok(())
    }
}
