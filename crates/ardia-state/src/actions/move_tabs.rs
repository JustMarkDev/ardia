use super::pin_mirror::is_regular;
use super::*;
use crate::group_carry::{Carry, carry_plan, held_by};

mod pins;

impl Tx<'_> {
    pub(super) fn move_tabs(
        &mut self,
        ids: &[TabId],
        window: &WindowId,
        before: Option<&TabId>,
    ) -> Result<(), ActionError> {
        self.require_window(window)?;
        if let Some(first) = ids.first()
            && self.require_listed_tab(first)?.window_id != *window
        {
            return self.move_tabs_in_from(ids, window, before);
        }
        let mut moving = Vec::with_capacity(ids.len());
        let mut seen = (ids.len() > 8).then(|| HashSet::with_capacity(ids.len()));
        for id in ids {
            let duplicate = match &mut seen {
                Some(set) => !set.insert(id),
                None => moving.contains(id),
            };
            if duplicate {
                continue;
            }
            if self.require_listed_tab(id)?.window_id != *window {
                return Err(ActionError::Invalid(
                    "tabs only move together inside their own window",
                ));
            }
            moving.push(id.clone());
        }
        if let Some(w) = self.window_mut(window) {
            if let Some(seen) = seen {
                w.tab_ids.retain(|t| !seen.contains(t));
            } else {
                w.tab_ids.retain(|t| !moving.contains(t));
            }
            let at = before
                .and_then(|b| w.tab_ids.iter().position(|t| t == b))
                .unwrap_or(w.tab_ids.len());
            w.tab_ids.splice(at..at, moving.iter().cloned());
        }
        self.sidebar_moves.extend(moving);
        self.reorder_window(window);
        Ok(())
    }

    fn move_tabs_in_from(
        &mut self,
        ids: &[TabId],
        window: &WindowId,
        before: Option<&TabId>,
    ) -> Result<(), ActionError> {
        let mut seen = HashSet::with_capacity(ids.len());
        let moving: Vec<TabId> = ids.iter().filter(|t| seen.insert(*t)).cloned().collect();
        let source = self.require_listed_tab(&moving[0])?.window_id.clone();
        for id in &moving {
            if self.require_listed_tab(id)?.window_id != source {
                return Err(ActionError::Invalid(
                    "tabs only move together from one window",
                ));
            }
        }
        let index = before
            .and_then(|b| {
                self.s
                    .windows
                    .get(window)?
                    .tab_ids
                    .iter()
                    .position(|t| t == b)
            })
            .unwrap_or(usize::MAX);
        self.move_tabs_across(&moving, window, index)
    }
}

impl Tx<'_> {
    pub(super) fn groups_held_by(&self, tabs: &[TabId]) -> Vec<Arc<TabGroup>> {
        let moving: HashSet<&TabId> = tabs.iter().collect();
        self.s
            .groups
            .values()
            .filter(|g| !g.pinned && held_by(&g.tab_ids, &moving))
            .cloned()
            .collect()
    }

    pub(super) fn move_tabs_across(
        &mut self,
        tabs: &[TabId],
        window: &WindowId,
        index: usize,
    ) -> Result<(), ActionError> {
        let carried = self.groups_held_by(tabs);
        let before = self.landing_before(tabs, window, index);
        let emptied = self.moves_whole_window(tabs);
        let mut pins = Vec::new();
        for tab in tabs {
            if let Some(landed) = self.move_pin(tab, window)? {
                pins.push(landed);
                continue;
            }
            let at = before.as_ref().and_then(|b| {
                let w = self.s.windows.get(window)?;
                w.tab_ids.iter().position(|t| t == b)
            });
            self.move_tab(tab, window, at.unwrap_or(usize::MAX))?;
        }
        self.place_pins(&pins, window, before.as_ref())?;
        self.land_carried_groups(window, &carried);
        self.close_emptied(emptied);
        Ok(())
    }

    fn landed_as(&self, group: &TabGroup, window: &WindowId, id: &TabId) -> TabId {
        let swapped =
            self.s.tabs.get(id).filter(|t| {
                !group.pinned && t.window_id != group.window_id && t.window_id != *window
            });
        swapped
            .and_then(|copy| {
                let landed = self.s.windows.get(window)?.tab_ids.iter();
                landed.filter_map(|t| self.s.tabs.get(t)).find(|t| {
                    t.page.has_page()
                        && t.profile_id == copy.profile_id
                        && t.pin_key() == copy.pin_key()
                })
            })
            .map_or_else(|| id.clone(), |t| t.id.clone())
    }

    pub(super) fn land_carried_groups(&mut self, window: &WindowId, carried: &[Arc<TabGroup>]) {
        let mirrored = is_regular(self.s.windows.get(window));
        let carried: Vec<Arc<TabGroup>> = carried
            .iter()
            .filter(|g| !(g.pinned && mirrored))
            .cloned()
            .collect();
        if carried.is_empty() {
            return;
        }
        let members: Vec<Vec<TabId>> = carried
            .iter()
            .map(|g| {
                g.tab_ids
                    .iter()
                    .map(|t| self.landed_as(g, window, t))
                    .filter(|t| self.s.tabs.get(t).is_some_and(|t| t.pin.is_none()))
                    .collect()
            })
            .collect();
        let covered: Vec<bool> = {
            let arrived: HashSet<&TabId> = self
                .s
                .windows
                .get(window)
                .map(|w| w.tab_ids.iter().collect())
                .unwrap_or_default();
            members.iter().map(|m| held_by(m, &arrived)).collect()
        };
        let parents: Vec<Option<usize>> = carried
            .iter()
            .map(|g| {
                g.parent_id
                    .as_ref()
                    .and_then(|p| carried.iter().position(|c| c.id == *p))
            })
            .collect();
        let mut blocks: Vec<Vec<TabId>> = Vec::new();
        let mut landed: Vec<TabGroup> = Vec::new();
        let plans = carry_plan(&covered, &parents);
        for ((group, plan), kept) in carried.iter().zip(plans).zip(members) {
            let Carry::Lands { parent } = plan else {
                continue;
            };
            let mut moved = (**group).clone();
            moved.tab_ids = kept;
            moved.window_id = window.clone();
            moved.parent_id = parent.map(|p| carried[p].id.clone());
            if moved.parent_id.is_none() {
                blocks.push(moved.tab_ids.clone());
            }
            landed.push(moved);
        }
        if landed.is_empty() {
            return;
        }
        let all = Arc::make_mut(&mut self.s.groups);
        for moved in landed {
            push_unique(&mut self.out.changes.groups, &moved.id);
            all.insert(moved.id.clone(), Arc::new(moved));
        }
        self.out.changes.note(Topics::GROUPS, false);
        if let Some(w) = self.window_mut(window) {
            for block in &blocks {
                w.tab_ids = groups::place_block(&w.tab_ids, block);
            }
        }
        self.reorder_window(window);
    }
}
