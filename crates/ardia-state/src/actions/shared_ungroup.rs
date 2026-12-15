use super::pin_mirror::{is_regular, key_field};
use super::*;
use crate::pin_share::holder_of_page;
use crate::tab_share::shares_tabs;

pub const SHARED_GROUPS_UNGROUPED: &str = "shared_groups_ungrouped";
pub const SHARED_GROUPS_UNPINNED: &str = "shared_groups_unpinned";

fn owns_page(t: &Tab) -> bool {
    t.page.has_page() || t.page.wake.is_some()
}

fn rank(home: &WindowId, t: &Tab) -> u8 {
    let page = if t.page.has_page() { 4 } else { 0 };
    let restore = if t.page.wake.is_some() || t.page.kind == PageKind::Adopted {
        2
    } else {
        0
    };
    page + restore + u8::from(&t.window_id == home)
}

fn best<'t>(home: &WindowId, tabs: impl IntoIterator<Item = &'t Arc<Tab>>) -> Option<&'t Arc<Tab>> {
    tabs.into_iter()
        .fold(None, |best: Option<&Arc<Tab>>, t| match best {
            Some(b) if (rank(home, b), b.last_active_at) >= (rank(home, t), t.last_active_at) => {
                Some(b)
            }
            _ => Some(t),
        })
}

fn paired_ids(s: &BrowserState) -> HashSet<TabId> {
    s.splits.values().flat_map(|v| v.tab_ids()).collect()
}

struct Pinned(HashSet<TabId>);

impl Pinned {
    fn of(s: &BrowserState) -> Self {
        Pinned(groups::pinned_group_members(&s.groups))
    }

    fn holds(&self, t: &Tab) -> bool {
        t.pin.is_some() || self.0.contains(&t.id)
    }
}

fn shared_row(s: &BrowserState, t: &Tab, paired: &HashSet<TabId>, pinned: &Pinned) -> bool {
    t.pin.is_none()
        && !paired.contains(&t.id)
        && !pinned.holds(t)
        && is_regular(s.windows.get(&t.window_id))
}

fn family_of(t: &Tab) -> (ProfileId, String) {
    (t.profile_id.clone(), t.pin_key().to_owned())
}

fn unique(ids: impl IntoIterator<Item = TabId>) -> Vec<TabId> {
    let mut seen = HashSet::new();
    ids.into_iter()
        .filter(|id| seen.insert(id.clone()))
        .collect()
}

fn unpinned_mirrors(
    before: &BrowserState,
    after: &BrowserState,
    group: &GroupId,
) -> Vec<Arc<TabGroup>> {
    let Some(g) = before.groups.get(group) else {
        return Vec::new();
    };
    let unpinned = after.groups.get(group).is_some_and(|x| !x.pinned);
    if !g.pinned
        || !unpinned
        || !shares_tabs(before)
        || !is_regular(before.windows.get(&g.window_id))
    {
        return Vec::new();
    }
    before
        .groups
        .values()
        .filter(|x| {
            x.id != *group
                && x.pinned
                && x.profile_id == g.profile_id
                && x.pin_key() == g.pin_key()
                && is_regular(before.windows.get(&x.window_id))
        })
        .cloned()
        .collect()
}

impl Tx<'_> {
    pub(super) fn ungroup(&mut self, group: GroupId) -> Result<(), ActionError> {
        let g = self
            .s
            .groups
            .get(&group)
            .cloned()
            .ok_or_else(|| ActionError::NoGroup(group.to_string()))?;
        let shared =
            g.pinned && shares_tabs(self.s) && is_regular(self.s.windows.get(&g.window_id));
        let removing: Vec<Arc<TabGroup>> = if shared {
            self.s
                .groups
                .values()
                .filter(|x| {
                    x.pinned
                        && x.profile_id == g.profile_id
                        && x.pin_key() == g.pin_key()
                        && is_regular(self.s.windows.get(&x.window_id))
                })
                .cloned()
                .collect()
        } else {
            vec![Arc::clone(&g)]
        };
        let snapshot = Arc::clone(&self.s.groups);
        let mut groups = (*snapshot).clone();
        for x in &removing {
            groups.shift_remove(&x.id);
        }
        groups::reparent(&mut groups, &snapshot);
        self.set_groups(groups);
        let mut windows: Vec<WindowId> = Vec::new();
        for x in &removing {
            if !windows.contains(&x.window_id) {
                windows.push(x.window_id.clone());
            }
        }
        for w in &windows {
            self.reorder_window(w);
        }
        if !shared {
            return Ok(());
        }
        if windows.len() > 1 {
            self.out.counts.push((SHARED_GROUPS_UNGROUPED, 1));
        }
        let members = unique(removing.iter().flat_map(|x| x.tab_ids.iter().cloned()));
        self.keep_ungrouped_tabs(&g.window_id, &members);
        Ok(())
    }

    pub(super) fn dissolve_lone_groups(&mut self, candidates: &[GroupId]) {
        let snapshot = Arc::clone(&self.s.groups);
        let lone: Vec<&GroupId> = candidates
            .iter()
            .filter(|id| {
                snapshot
                    .get(*id)
                    .is_some_and(|g| g.dissolves_when_alone() && g.tab_ids.len() < 2)
            })
            .collect();
        if lone.is_empty() {
            return;
        }
        let mut next = (*snapshot).clone();
        for id in lone {
            next.shift_remove(id);
        }
        groups::reparent(&mut next, &snapshot);
        self.set_groups(next);
    }

    pub(super) fn with_mirrors_unpinned(&mut self, before: &BrowserState, group: &GroupId) {
        let mirrors = unpinned_mirrors(before, self.s, group);
        if mirrors.is_empty() {
            return;
        }
        self.out.counts.push((SHARED_GROUPS_UNPINNED, 1));
        let after_groups = Arc::clone(&self.s.groups);
        let Some(g) = after_groups.get(group).cloned() else {
            return;
        };
        let block: HashSet<&TabId> = g.tab_ids.iter().collect();
        let ids = self
            .s
            .windows
            .get(&g.window_id)
            .map(|w| w.tab_ids.clone())
            .unwrap_or_default();
        let end = ids.iter().rposition(|id| block.contains(id));
        let pinned = Pinned::of(self.s);
        let followers: Vec<String> = ids
            .iter()
            .skip(end.map_or(0, |i| i + 1))
            .filter_map(|id| self.s.tabs.get(id))
            .filter(|t| t.profile_id == g.profile_id && t.pin.is_none() && !pinned.holds(t))
            .map(|t| t.pin_key().to_owned())
            .collect();
        let parent = g
            .parent_id
            .as_ref()
            .and_then(|p| after_groups.get(p))
            .cloned();
        for m in &mirrors {
            let Some(own) = self.s.groups.get(&m.id).cloned() else {
                continue;
            };
            let parent_id = parent
                .as_ref()
                .and_then(|p| self.counterpart(p, &m.window_id));
            let there: Vec<&Arc<Tab>> = self
                .s
                .windows
                .get(&m.window_id)
                .map(|w| {
                    w.tab_ids
                        .iter()
                        .filter(|id| !own.tab_ids.contains(id))
                        .filter_map(|id| self.s.tabs.get(id))
                        .filter(|t| t.profile_id == m.profile_id)
                        .collect()
                })
                .unwrap_or_default();
            let before_id = followers
                .iter()
                .find_map(|key| there.iter().find(|t| t.pin_key() == key))
                .map(|t| t.id.clone());
            let tries = [
                (parent_id.clone(), before_id),
                (parent_id, None),
                (None, None),
            ];
            let moved = tries.into_iter().any(|(parent, before)| {
                self.move_group_here(&m.id, before.as_ref(), false, parent.as_ref())
                    .is_ok()
            });
            if !moved {
                self.unpin_in_place(&m.id);
            }
        }
        let unused: Vec<GroupId> = self
            .s
            .groups
            .values()
            .filter(|x| !after_groups.contains_key(&x.id) && x.tab_ids.is_empty())
            .map(|x| x.id.clone())
            .collect();
        if !unused.is_empty() {
            let mut groups = (*self.s.groups).clone();
            for id in &unused {
                groups.shift_remove(id);
            }
            self.set_groups(groups);
        }
        let members = unique(
            before
                .groups
                .get(group)
                .into_iter()
                .chain(mirrors.iter())
                .flat_map(|x| x.tab_ids.iter().cloned()),
        );
        self.keep_ungrouped_tabs(&g.window_id, &members);
    }

    fn counterpart(&mut self, group: &TabGroup, window: &WindowId) -> Option<GroupId> {
        if let Some(found) = self.s.groups.values().find(|x| {
            x.window_id == *window
                && x.profile_id == group.profile_id
                && !x.pinned
                && x.pin_key() == group.pin_key()
        }) {
            return Some(found.id.clone());
        }
        if group.pinned || !self.s.windows.contains_key(window) {
            return None;
        }
        let outer = group
            .parent_id
            .as_ref()
            .and_then(|p| self.s.groups.get(p))
            .cloned();
        let outer_id = outer.and_then(|o| self.counterpart(&o, window));
        let id = self.ids.group();
        let mut created = TabGroup::new(
            id.clone(),
            window.clone(),
            group.profile_id.clone(),
            Vec::new(),
            self.now,
        );
        created.pin_key = key_field(id.as_str(), group.pin_key());
        created.name = group.name.clone();
        created.icon = group.icon.clone();
        created.color = group.color;
        created.collapsed = group.collapsed;
        created.pinned = false;
        created.parent_id = outer_id;
        let mut groups = (*self.s.groups).clone();
        groups.insert(id.clone(), Arc::new(created));
        self.set_groups(groups);
        Some(id)
    }

    fn unpin_in_place(&mut self, group: &GroupId) {
        let Some(m) = self.s.groups.get(group).cloned() else {
            return;
        };
        let mut groups = (*self.s.groups).clone();
        let mut edited = (*m).clone();
        edited.pinned = false;
        edited.parent_id = None;
        groups.insert(group.clone(), Arc::new(edited));
        self.set_groups(groups::nest_groups(&groups));
        self.reorder_window(&m.window_id);
    }

    fn keep_ungrouped_tabs(&mut self, home: &WindowId, members: &[TabId]) {
        self.keep_splits_home(home, members);
        self.keep_own_addresses(home, members);
        self.keep_same_tab_rows(members);
    }

    pub(super) fn with_own_keys(&mut self, ids: &[TabId]) {
        for id in ids {
            let Some(t) = self.s.tabs.get(id).cloned() else {
                continue;
            };
            let was = t.pin_key().to_owned();
            let key = self.ids.tab().as_str().to_owned();
            let followers: Vec<TabId> = self
                .s
                .tabs
                .values()
                .filter(|f| {
                    f.id != *id && holder_of_page(Some(f)) == Some(id) && f.pin_key() == was
                })
                .map(|f| f.id.clone())
                .collect();
            for f in std::iter::once(id).chain(followers.iter()) {
                let _ = self.edit_tab(f, Topics::TABS, false, |e| e.pin_key = Some(key.clone()));
            }
        }
    }

    fn keep_own_addresses(&mut self, home: &WindowId, members: &[TabId]) {
        let paired = paired_ids(self.s);
        let pinned = Pinned::of(self.s);
        let keys: HashSet<&str> = members
            .iter()
            .filter_map(|id| self.s.tabs.get(id))
            .map(|t| t.pin_key())
            .collect();
        let mut families: IndexMap<(ProfileId, String), Vec<Arc<Tab>>> = IndexMap::new();
        for t in self.s.tabs.values() {
            if keys.contains(t.pin_key()) && shared_row(self.s, t, &paired, &pinned) {
                families
                    .entry(family_of(t))
                    .or_default()
                    .push(Arc::clone(t));
            }
        }
        let mut apart: Vec<TabId> = Vec::new();
        let mut follow: Vec<(TabId, Arc<Tab>)> = Vec::new();
        for family in families.values() {
            let Some(primary) = best(home, family) else {
                continue;
            };
            for t in family {
                if t.id == primary.id || t.url == primary.url {
                    continue;
                }
                if owns_page(t) {
                    apart.push(t.id.clone());
                } else if holder_of_page(Some(t)).is_none() {
                    follow.push((t.id.clone(), Arc::clone(primary)));
                }
            }
        }
        for (id, primary) in follow {
            let _ = self.edit_tab(&id, Topics::TABS, false, |e| {
                e.url = primary.url.clone();
                e.title = primary.title.clone();
                e.favicon = primary.favicon.clone();
            });
        }
        self.with_own_keys(&apart);
    }

    fn keep_same_tab_rows(&mut self, members: &[TabId]) {
        let holders: HashSet<TabId> = self
            .s
            .tabs
            .values()
            .filter_map(|t| holder_of_page(Some(t)).cloned())
            .collect();
        let pinned = Pinned::of(self.s);
        let member_set: HashSet<&TabId> = members.iter().collect();
        let mut apart: Vec<TabId> = Vec::new();
        for id in members {
            let Some(m) = self.s.tabs.get(id) else {
                continue;
            };
            if apart.contains(id) || !owns_page(m) || pinned.holds(m) {
                continue;
            }
            let rows = self
                .s
                .windows
                .get(&m.window_id)
                .map(|w| w.tab_ids.clone())
                .unwrap_or_default();
            for row in &rows {
                let Some(t) = self.s.tabs.get(row) else {
                    continue;
                };
                if apart.contains(row)
                    || member_set.contains(row)
                    || t.pin.is_some()
                    || t.profile_id != m.profile_id
                    || t.pin_key() != m.pin_key()
                    || !owns_page(t)
                    || pinned.holds(t)
                {
                    continue;
                }
                if holders.contains(&t.id) && !holders.contains(&m.id) {
                    apart.push(m.id.clone());
                    break;
                }
                apart.push(t.id.clone());
            }
        }
        self.with_own_keys(&apart);
    }

    fn keep_splits_home(&mut self, home: &WindowId, members: &[TabId]) {
        if self.s.splits.is_empty() {
            return;
        }
        let member_set: HashSet<&TabId> = members.iter().collect();
        let pinned = Pinned::of(self.s);
        let s = &*self.s;
        let released = |id: &TabId| {
            member_set.contains(id) && s.tabs.get(id).is_some_and(|t| !pinned.holds(t))
        };
        let affected: Vec<Arc<SplitView>> = s
            .splits
            .values()
            .filter(|v| {
                let ids = v.tab_ids();
                ids.iter().any(released) && ids.iter().all(|id| s.tabs.contains_key(id))
            })
            .cloned()
            .collect();
        if affected.is_empty() {
            return;
        }
        let focus_rank = |w: &WindowId| -> i64 {
            if w == home {
                return -1;
            }
            s.focus_order
                .iter()
                .position(|x| x == w)
                .map_or(i64::MAX, |i| i as i64)
        };
        let mirrored = |v: &SplitView| {
            v.tab_ids().iter().all(|id| {
                released(id)
                    || s.tabs.get(id).is_some_and(|t| {
                        pinned.holds(t) && !t.pin.as_ref().is_some_and(TabPin::is_tile)
                    })
            })
        };
        let mut home_splits: Vec<Arc<SplitView>> = Vec::new();
        let mut same_tabs: IndexMap<String, Vec<Arc<SplitView>>> = IndexMap::new();
        for v in &affected {
            if !mirrored(v) {
                home_splits.push(Arc::clone(v));
                continue;
            }
            let mut keys: Vec<String> = v
                .tab_ids()
                .iter()
                .map(|id| s.tabs[id].pin_key().to_owned())
                .collect();
            keys.sort();
            same_tabs
                .entry(keys.join(" "))
                .or_default()
                .push(Arc::clone(v));
        }
        for copies in same_tabs.values() {
            let pick = copies[1..].iter().fold(&copies[0], |x, y| {
                if focus_rank(&y.window_id) < focus_rank(&x.window_id) {
                    y
                } else {
                    x
                }
            });
            home_splits.push(Arc::clone(pick));
        }
        home_splits.sort_by_key(|v| focus_rank(&v.window_id));
        let away: Vec<SplitId> = affected
            .iter()
            .filter(|v| !home_splits.iter().any(|h| h.id == v.id))
            .map(|v| v.id.clone())
            .collect();
        let mut claimed: HashSet<(ProfileId, String)> = HashSet::new();
        let mut apart: Vec<TabId> = Vec::new();
        let home_released: Vec<TabId> = home_splits
            .iter()
            .flat_map(|v| v.tab_ids())
            .filter(|id| released(id))
            .collect();
        for id in &home_released {
            if !claimed.insert(family_of(&s.tabs[id])) {
                apart.push(id.clone());
            }
        }
        let home_panes: Vec<TabId> = home_released
            .iter()
            .filter(|id| !apart.contains(id))
            .cloned()
            .collect();
        let profile_of: HashMap<String, ProfileId> = home_panes
            .iter()
            .map(|id| {
                let t = &s.tabs[id];
                (t.pin_key().to_owned(), t.profile_id.clone())
            })
            .collect();
        if !away.is_empty() {
            let splits = self.splits_mut();
            for id in &away {
                splits.shift_remove(id);
            }
        }
        self.with_own_keys(&apart);
        for id in &home_panes {
            let Some(pane) = self.s.tabs.get(id).cloned() else {
                continue;
            };
            if owns_page(&pane) {
                continue;
            }
            let paired = paired_ids(self.s);
            let pinned = Pinned::of(self.s);
            let owners: Vec<&Arc<Tab>> = self
                .s
                .tabs
                .values()
                .filter(|t| {
                    owns_page(t)
                        && t.pin_key() == pane.pin_key()
                        && t.profile_id == pane.profile_id
                        && shared_row(self.s, t, &paired, &pinned)
                })
                .collect();
            let holder = holder_of_page(Some(&pane));
            let heir = owners
                .iter()
                .find(|t| Some(&t.id) == holder)
                .copied()
                .or_else(|| best(home, owners.iter().copied()))
                .map(|t| t.id.clone());
            if let Some(heir) = heir {
                self.swap_places(&heir, id);
            }
        }
        let paired = paired_ids(self.s);
        let pinned = Pinned::of(self.s);
        let copies: Vec<Arc<Tab>> = self
            .s
            .tabs
            .values()
            .filter(|t| {
                profile_of.get(t.pin_key()) == Some(&t.profile_id)
                    && shared_row(self.s, t, &paired, &pinned)
            })
            .cloned()
            .collect();
        let owning: Vec<TabId> = copies
            .iter()
            .filter(|t| owns_page(t))
            .map(|t| t.id.clone())
            .collect();
        self.with_own_keys(&owning);
        let gone: Vec<TabId> = copies
            .iter()
            .filter(|t| {
                !owns_page(t)
                    && self
                        .s
                        .tabs
                        .get(&t.id)
                        .is_some_and(|now| now.pin_key() == t.pin_key())
            })
            .map(|t| t.id.clone())
            .collect();
        if gone.is_empty() {
            return;
        }
        let mut windows: Vec<WindowId> = Vec::new();
        for id in &gone {
            if let Some(t) = self.s.tabs.get(id)
                && !windows.contains(&t.window_id)
            {
                windows.push(t.window_id.clone());
            }
        }
        for w in &windows {
            self.keep_shown_profile(w, &gone);
        }
        self.remove_tabs(&gone, false);
    }
}
