use super::*;

impl Tx<'_> {
    fn run_with_split_origins(&mut self, action: Action) -> Result<(), ActionError> {
        if let Action::SetPin { tab, pin: None } = &action
            && self.require_listed_tab(tab)?.pin.is_none()
        {
            return Ok(());
        }
        let clear_origins = self.affected_origin_tabs(&action);
        if matches!(
            action,
            Action::MoveGroupToProfile { .. } | Action::MoveGroupToWindow { .. }
        ) {
            self.clear_split_origins_for(&clear_origins);
            return self.run(action);
        }
        self.run(action)?;
        self.clear_split_origins_for(&clear_origins);
        Ok(())
    }

    pub fn run_batch_action(&mut self, action: Action) -> Result<&Outcome, ActionError> {
        if matches!(action, Action::TearOffTabs { .. }) {
            return Err(ActionError::Invalid(
                "tear-off requires a separate transaction",
            ));
        }
        let inserted = match &action {
            Action::NewTab { window, tab }
                if tab.background && tab.opener.is_none() && tab.group.is_none() =>
            {
                Some(window.clone())
            }
            _ => None,
        };
        if inserted.is_none() {
            self.batch_tail = None;
        }
        let changes = &mut self.out.changes;
        let first = changes.is_empty();
        let progress_only = std::mem::take(&mut changes.progress_only);
        let page_details_only = std::mem::take(&mut changes.page_details_only);
        self.run_with_split_origins(action)?;
        self.out.changes.progress_only &= first || progress_only;
        self.out.changes.page_details_only &= first || page_details_only;
        if let Some(window) = inserted
            && self.batch_tail.is_none()
            && let Some(id) = &self.out.tab
            && let Some(index) = self.s.windows[&window].tab_ids.iter().position(|t| t == id)
        {
            self.batch_tail = Some((id.clone(), index));
        }
        Ok(&self.out)
    }
}

impl BrowserState {
    pub fn reduce(
        &self,
        action: Action,
        now: Millis,
        ids: &IdGen,
    ) -> Result<(BrowserState, Outcome), ActionError> {
        if let Action::TearOffTabs { tabs, frame } = &action {
            return self.tear_off(tabs, *frame, now, ids);
        }
        let activation = self.is_fast_activate(&action);
        let mut next = self.clone();
        let mut tx = Tx::new(&mut next, now, ids);
        if self.is_fast_live_update(&action) {
            let out = tx.run_live_update(action)?;
            return Ok((next, out));
        }
        tx.run_with_split_origins(action)?;
        let out = std::mem::take(&mut tx.out);
        if activation && out.changes.tabs.len() == 1 && out.changes.cosmetic_only {
            let out = next.finish_settling(self, now, out, true);
            return Ok((next, out));
        }
        let moved = std::mem::take(&mut tx.sidebar_moves);
        let restore = tx.window_restore;
        Ok(next.settled_with(self, now, ids, Some(out), &moved, restore))
    }

    pub(crate) fn reduce_batch(
        &self,
        build: impl FnOnce(&mut Tx<'_>) -> Result<(), ActionError>,
        now: Millis,
        ids: &IdGen,
    ) -> Result<(BrowserState, Outcome), ActionError> {
        let mut next = self.clone();
        let mut tx = Tx::new(&mut next, now, ids);
        build(&mut tx)?;
        let Tx {
            out,
            sidebar_moves,
            window_restore,
            ..
        } = tx;
        if out.changes.is_empty() {
            return Ok((next, out));
        }
        validate_batch_sidebars(&next, self)?;
        Ok(next.settled_with(self, now, ids, Some(out), &sidebar_moves, window_restore))
    }
}

fn validate_batch_sidebars(next: &BrowserState, prev: &BrowserState) -> Result<(), ActionError> {
    if next.windows.len() < 2 || !pin_mirror::pins_may_differ(next, prev) {
        return Ok(());
    }
    let mut edited = HashSet::new();
    for window in next.windows.values().filter(|w| w.kind == WindowKind::Main) {
        let before = prev.windows.get(&window.id);
        let current = window.tab_ids.iter().filter_map(|id| next.tabs.get(id));
        let prior = before
            .into_iter()
            .flat_map(|w| w.tab_ids.iter())
            .filter_map(|id| prev.tabs.get(id));
        let mut seen = HashSet::new();
        for tab in current.chain(prior) {
            let profile = &tab.profile_id;
            if profile.is_incognito() || !seen.insert(profile) {
                continue;
            }
            let was = before
                .map(|w| pin_mirror::sidebar_signature(prev, w, profile))
                .unwrap_or_default();
            if was != pin_mirror::sidebar_signature(next, window, profile)
                && !edited.insert(profile)
            {
                return Err(ActionError::Invalid(
                    "a batch can edit a profile's sidebar in only one window",
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BrowserStore;

    fn open_window(store: &BrowserStore) -> WindowId {
        store
            .dispatch(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: None,
                frame: None,
            })
            .unwrap()
            .window
            .unwrap()
    }

    #[test]
    fn mixed_batches_never_hide_a_rename_behind_page_progress() {
        let store = BrowserStore::in_memory(BrowserState::default(), IdGen::with_launch("batch"));
        let window = open_window(&store);
        let tab = store.snapshot().windows[&window]
            .active_tab()
            .unwrap()
            .clone();
        let progress = |value| Action::UpdatePage {
            tab: tab.clone(),
            update: PageUpdate {
                progress: Some(value),
                ..Default::default()
            },
        };
        let rename = |name: &str| Action::RenameTab {
            tab: tab.clone(),
            title: Some(name.into()),
        };
        for actions in [
            vec![rename("First"), progress(0.1)],
            vec![progress(0.2), rename("Second")],
        ] {
            let changes = store.dispatch_batch(actions).unwrap().changes;
            assert!(!changes.progress_only);
            assert!(!changes.page_details_only);
        }
        let changes = store
            .dispatch_batch(vec![progress(0.3), progress(0.4)])
            .unwrap()
            .changes;
        assert!(changes.progress_only);
        assert!(changes.page_details_only);
    }

    #[test]
    fn conflicting_sidebar_edits_across_windows_reject_the_whole_batch() {
        let store = BrowserStore::in_memory(BrowserState::default(), IdGen::with_launch("batch"));
        let first = open_window(&store);
        let second = open_window(&store);
        let snapshot = store.snapshot();
        let row = |window, url: &str| Action::NewTab {
            window,
            tab: NewTab {
                url: Some(url.into()),
                background: true,
                pin: Some(TabPin::Row),
                ..Default::default()
            },
        };
        let result = store.dispatch_batch(vec![
            row(first.clone(), "https://one.example/"),
            row(second, "https://two.example/"),
        ]);
        assert!(matches!(result, Err(ActionError::Invalid(_))));
        assert!(Arc::ptr_eq(&snapshot, &store.snapshot()));
        store
            .dispatch_batch(vec![
                row(first.clone(), "https://one.example/"),
                row(first, "https://two.example/"),
            ])
            .unwrap();
        let state = store.snapshot();
        for window in state.windows.values() {
            assert_eq!(
                window
                    .tab_ids
                    .iter()
                    .filter(|id| state.tabs[*id].pin == Some(TabPin::Row))
                    .count(),
                2
            );
        }
    }

    #[test]
    fn a_failed_batch_never_publishes_partial_state() {
        let store = BrowserStore::in_memory(BrowserState::default(), IdGen::with_launch("batch"));
        let snapshot = store.snapshot();
        let result = store.dispatch_batch(vec![
            Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: None,
                frame: None,
            },
            Action::CreateGroup {
                tabs: Vec::new(),
                name: "empty".into(),
            },
        ]);
        assert!(result.is_err());
        assert!(Arc::ptr_eq(&snapshot, &store.snapshot()));
    }
}
