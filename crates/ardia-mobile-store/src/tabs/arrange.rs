use std::collections::HashSet;

use ardia_browsing_core::tab_lifecycle::{OpenTab, TabCommand, TabScope};

use super::{
    Delta, IncomingTab, OpenRequest, Received, SharedTab, Tab, TabOrigin, TabPatch, TabSpaces,
    TabsData, by_position, insert_sorted, is_syncable_url, most_recent, recency_order,
};

impl TabsData {
    #[must_use]
    pub fn launch(mut open: Vec<Tab>, archived_count: u64) -> Self {
        open.sort_by(by_position);
        let selected_id = most_recent(open.iter()).map(|t| t.id.clone());
        let received_keys = open
            .iter()
            .filter(|t| t.origin == TabOrigin::Sent)
            .filter_map(|t| t.received_key.clone())
            .collect();
        Self {
            open,
            selected_id,
            archived_count,
            received_keys,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn find(&self, id: &str) -> Option<&Tab> {
        self.open
            .iter()
            .chain(self.privates.iter())
            .chain(self.archive.iter().flatten())
            .find(|t| t.id == id)
    }

    #[must_use]
    pub fn selected(&self) -> Option<&Tab> {
        let id = self.selected_id.as_deref()?;
        self.open
            .iter()
            .chain(self.privates.iter())
            .find(|t| t.id == id)
    }

    #[must_use]
    pub fn is_private_tab(&self, id: &str) -> bool {
        self.privates.iter().any(|t| t.id == id)
    }

    pub fn space_tabs(&self) -> impl Iterator<Item = &Tab> {
        self.open
            .iter()
            .filter(|t| self.spaces.belongs(t.space_id.as_ref()))
    }

    #[must_use]
    pub fn deck_order(&self) -> Vec<Tab> {
        self.space_tabs()
            .chain(self.privates.iter())
            .cloned()
            .collect()
    }

    #[must_use]
    pub fn stack_order(&self) -> Vec<Tab> {
        let all: Vec<&Tab> = self.space_tabs().chain(self.privates.iter()).collect();
        recency_order(&all, self.selected_id.as_deref())
    }

    #[must_use]
    pub fn tab_before(&self, id: &str) -> Option<Tab> {
        let closing_private = self.find(id).is_some_and(|t| t.is_private);
        let others: Vec<Tab> = self
            .stack_order()
            .into_iter()
            .filter(|t| t.id != id)
            .collect();
        others
            .iter()
            .rev()
            .find(|t| t.is_private == closing_private)
            .or_else(|| others.last())
            .cloned()
    }

    pub fn set_spaces(&mut self, spaces: TabSpaces) -> bool {
        let mut scratch = Delta::default();
        self.run_lifecycle(TabCommand::SetSpaceFilter { filter: spaces }, &mut scratch)
            .changed
    }

    pub(super) fn touch(&mut self, id: &str, now: i64, delta: &mut Delta) {
        if let Some(tab) = self.open.iter_mut().find(|t| t.id == id) {
            tab.last_active_ms = now;
            let copy = tab.clone();
            delta.put(&copy);
        } else if let Some(tab) = self.privates.iter_mut().find(|t| t.id == id) {
            tab.last_active_ms = now;
        }
    }

    pub fn select(&mut self, id: Option<&str>, now: i64, delta: &mut Delta) {
        self.run_lifecycle(
            TabCommand::Select {
                id: id.map(str::to_owned),
                now,
            },
            delta,
        );
    }

    pub fn move_to_space(&mut self, id: &str, space: Option<String>, delta: &mut Delta) {
        self.run_lifecycle(
            TabCommand::MoveToSpace {
                ids: vec![id.to_owned()],
                space_id: space,
            },
            delta,
        );
    }

    pub fn move_tabs_to_space(
        &mut self,
        ids: &[String],
        space: Option<&String>,
        delta: &mut Delta,
    ) {
        self.run_lifecycle(
            TabCommand::MoveToSpace {
                ids: ids.to_vec(),
                space_id: space.cloned(),
            },
            delta,
        );
    }

    #[must_use]
    pub fn recently_closed(&self, limit: usize) -> Vec<Tab> {
        let mut seen = HashSet::new();
        self.undo
            .iter()
            .rev()
            .flat_map(|group| group.iter())
            .filter(|closed| !self.open.iter().any(|t| t.id == closed.tab.id))
            .filter(|closed| seen.insert(closed.tab.id.clone()))
            .take(limit)
            .map(|closed| {
                self.archive
                    .iter()
                    .flatten()
                    .find(|t| t.id == closed.tab.id)
                    .cloned()
                    .unwrap_or_else(|| closed.tab.clone())
            })
            .collect()
    }

    pub fn move_tab(&mut self, id: &str, before: Option<&str>, delta: &mut Delta) {
        self.run_lifecycle(
            TabCommand::MoveBefore {
                id: id.to_owned(),
                before: before.map(str::to_owned),
            },
            delta,
        );
    }

    pub fn open_tab(
        &mut self,
        request: &OpenRequest,
        now: i64,
        id: String,
        delta: &mut Delta,
    ) -> Tab {
        let inherited_space = request
            .after
            .as_deref()
            .and_then(|after| self.find(after))
            .filter(|opener| !opener.is_private)
            .map_or_else(
                || request.space_id.clone(),
                |opener| opener.space_id.clone(),
            );
        let mut lifecycle = self.to_lifecycle();
        let transition = lifecycle.apply(TabCommand::Open(OpenTab {
            id: id.clone(),
            scope: if request.is_private {
                TabScope::Private
            } else {
                TabScope::Regular
            },
            after: request.after.clone(),
            space_id: inherited_space,
            selecting: request.selecting,
            now,
        }));
        let opened = transition.opened.as_ref();
        let is_private = opened.is_some_and(|entry| entry.scope == TabScope::Private);
        let position = opened.map_or(0.0, |entry| entry.position);
        let space_id = opened.and_then(|entry| entry.space_id.clone());

        self.apply_repositioned(&transition.repositioned, delta);

        let tab = Tab {
            id,
            url: request.url.clone(),
            title: request.title.clone().unwrap_or_default(),
            created_ms: now,
            last_active_ms: now,
            archived_at_ms: None,
            position,
            space_id,
            favicon_url: None,
            theme_color: None,
            snapshot_file: None,
            origin: request.origin,
            received_key: if is_private {
                None
            } else {
                request.received.as_ref().map(|r| r.key.clone())
            },
            received_from_device: if is_private {
                None
            } else {
                request
                    .received
                    .as_ref()
                    .and_then(|r| r.from_device.clone())
            },
            pinned_key: if is_private {
                None
            } else {
                request.pinned_key.clone()
            },
            is_private,
        };

        let tab_id = tab.id.clone();
        if is_private {
            insert_sorted(&mut self.privates, tab.clone());
        } else {
            insert_sorted(&mut self.open, tab.clone());
            if tab.origin == TabOrigin::Sent
                && let Some(key) = &tab.received_key
            {
                self.received_keys.insert(key.clone());
            }
            delta.put(&tab);
        }

        for (touched_id, ts) in &transition.touched {
            self.touch(touched_id, *ts, delta);
        }
        self.selected_id = transition.selected_id;
        self.find(&tab_id).cloned().unwrap_or(tab)
    }

    pub fn update(&mut self, id: &str, patch: &TabPatch, delta: &mut Delta) -> bool {
        self.open
            .iter_mut()
            .chain(self.privates.iter_mut())
            .chain(self.archive.iter_mut().flatten())
            .find(|t| t.id == id)
            .is_some_and(|tab| patch_tab(tab, patch, delta))
    }

    pub fn update_live(
        &mut self,
        id: &str,
        patch: &TabPatch,
        delta: &mut Delta,
    ) -> Option<(bool, &Tab)> {
        let tab = self
            .open
            .iter_mut()
            .chain(self.privates.iter_mut())
            .find(|t| t.id == id)?;
        Some((patch_tab(tab, patch, delta), tab))
    }

    pub fn receive_tabs(
        &mut self,
        incoming: &[IncomingTab],
        known: &HashSet<String>,
        now: i64,
        new_id: &mut dyn FnMut() -> String,
        delta: &mut Delta,
    ) -> Vec<Tab> {
        let mut held: HashSet<String> = known.clone();
        held.extend(
            self.open
                .iter()
                .chain(self.archive.iter().flatten())
                .filter_map(|t| t.received_key.clone()),
        );
        let mut sorted: Vec<&IncomingTab> = incoming.iter().collect();
        sorted.sort_by_key(|t| t.sent_ms);
        let mut opened = Vec::new();
        for tab in sorted {
            if held.contains(&tab.key) || !is_syncable_url(&tab.url) {
                continue;
            }
            held.insert(tab.key.clone());
            let request = OpenRequest {
                title: Some(tab.title.clone()),
                selecting: false,
                space_id: tab.space_id.clone(),
                received: Some(Received {
                    key: tab.key.clone(),
                    from_device: tab.from_device.clone(),
                }),
                ..OpenRequest::new(tab.url.clone(), TabOrigin::Sent)
            };
            opened.push(self.open_tab(&request, now, new_id(), delta));
        }
        opened
    }

    pub fn add_shared_tab(
        &mut self,
        shared: &SharedTab,
        known: &HashSet<String>,
        now: i64,
        id: String,
        delta: &mut Delta,
    ) -> Option<Tab> {
        if known.contains(&shared.key) || !is_syncable_url(&shared.url) {
            return None;
        }
        if self
            .open
            .iter()
            .chain(self.archive.iter().flatten())
            .any(|t| t.received_key.as_deref() == Some(shared.key.as_str()))
        {
            return None;
        }
        let request = OpenRequest {
            title: Some(shared.title.clone()),
            selecting: shared.selecting,
            space_id: shared.space_id.clone(),
            received: Some(Received {
                key: shared.key.clone(),
                from_device: None,
            }),
            ..OpenRequest::new(shared.url.clone(), TabOrigin::Share)
        };
        Some(self.open_tab(&request, now, id, delta))
    }
}

fn patch_tab(tab: &mut Tab, patch: &TabPatch, delta: &mut Delta) -> bool {
    let mut changed = false;
    let set = |field: &mut String, value: &Option<String>| -> bool {
        if let Some(value) = value
            && field != value
        {
            field.clone_from(value);
            return true;
        }
        false
    };
    changed |= set(&mut tab.url, &patch.url);
    changed |= set(&mut tab.title, &patch.title);
    let set_optional = |field: &mut Option<String>, value: &Option<String>| -> bool {
        if value.is_some() && field != value {
            field.clone_from(value);
            return true;
        }
        false
    };
    changed |= set_optional(&mut tab.favicon_url, &patch.favicon_url);
    changed |= set_optional(&mut tab.theme_color, &patch.theme_color);
    changed |= set_optional(&mut tab.snapshot_file, &patch.snapshot_file);
    if !tab.is_private {
        changed |= set_optional(&mut tab.pinned_key, &patch.pinned_key);
    }
    if !changed {
        return false;
    }
    delta.put(tab);
    true
}
