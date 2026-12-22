use super::*;

impl AppCoordinator {
    pub(crate) fn import_window(&self, profile: &ProfileId) -> Option<ardia_state::WindowId> {
        let state = self.store.snapshot();
        main_window_for(&state, profile).or_else(|| {
            self.dispatch_quietly(ardia_state::Action::OpenWindow {
                kind: ardia_state::windows::WindowKind::Main,
                profile: Some(profile.clone()),
                url: None,
                frame: None,
            })
            .and_then(|outcome| outcome.window)
        })
    }

    pub(super) fn import_chromium_windows(
        &self,
        profile: &ProfileId,
        tabs: &[ImportedTab],
        groups: &[ImportedTabGroup],
    ) -> usize {
        use ardia_state::{Action, model::TabPin, windows::WindowKind};

        let state = self.store.snapshot();
        let shared = state.settings.share_tabs_across_windows;
        if groups.is_empty()
            && (shared
                || tabs
                    .windows(2)
                    .all(|pair| pair[0].window_index == pair[1].window_index))
        {
            return self.import_tabs(profile, tabs);
        }
        let metadata: std::collections::HashMap<_, _> = groups
            .iter()
            .map(|group| (group.id.as_str(), group))
            .collect();

        let imported = state
            .groups
            .values()
            .filter(|group| {
                &group.profile_id == profile
                    && !group.pinned
                    && state.windows.contains_key(&group.window_id)
            })
            .filter_map(|group| Some((group.chromium_group_id()?, group)))
            .collect::<std::collections::HashMap<_, _>>();
        let source_window = |tab: &ImportedTab| if shared { 0 } else { tab.window_index };
        let destination = |tab: &ImportedTab| {
            let group = imported.get(tab.group_id.as_deref()?)?;
            (!tab.pinned).then_some(&group.window_id)
        };
        let mut targets = std::collections::HashMap::new();
        for tab in tabs {
            if let Some(window) = destination(tab) {
                targets.entry(source_window(tab)).or_insert(window);
            }
        }
        let mut existing = std::collections::HashMap::<_, usize>::new();
        let mut pins = HashSet::new();
        let pinned = ardia_state::groups::pinned_group_members(&state.groups);
        for tab in state.tabs.values().filter(|t| &t.profile_id == profile) {
            if tab.pin.is_some() || pinned.contains(&tab.id) {
                pins.insert(tab.url.as_str());
            } else {
                *existing.entry(tab.url.as_str()).or_default() += 1;
            }
        }
        let mut selected_pins = std::collections::HashMap::new();
        let mut windows = std::collections::BTreeMap::<_, Vec<_>>::new();
        for tab in tabs {
            if !crate::import_readers::is_web_url(&tab.url) {
                continue;
            }
            if tab.pinned {
                if !pins.insert(tab.url.as_str()) {
                    if tab.active {
                        selected_pins.insert(tab.window_index, tab.url.as_str());
                    }
                    continue;
                }
            } else if let Some(count) = existing.get_mut(tab.url.as_str())
                && *count > 0
            {
                *count -= 1;
                continue;
            }
            let index = source_window(tab);
            let target = destination(tab).or_else(|| targets.get(&index).copied());
            windows.entry((index, target)).or_default().push(tab);
        }

        let mut total = 0;
        let mut first = main_window_for(&state, profile)
            .filter(|window| !windows.keys().any(|(_, target)| *target == Some(window)));
        for ((index, target), source) in windows {
            let (window, blank) = if let Some(window) = target.cloned().or_else(|| first.take()) {
                (window, None)
            } else {
                let Some(outcome) = self.dispatch_quietly(Action::OpenWindow {
                    kind: WindowKind::Main,
                    profile: Some(profile.clone()),
                    url: None,
                    frame: None,
                }) else {
                    self.count_lost_tabs(source.len());
                    continue;
                };
                let Some(window) = outcome.window else {
                    self.count_lost_tabs(source.len());
                    continue;
                };
                (window, outcome.tab)
            };
            let mirrored_pin = selected_pins.get(&index).and_then(|url| {
                let snapshot = self.store.snapshot();
                snapshot
                    .windows
                    .get(&window)?
                    .tab_ids
                    .iter()
                    .find(|id| {
                        snapshot.tabs.get(*id).is_some_and(|tab| {
                            &tab.profile_id == profile && tab.is_pinned() && tab.url == *url
                        })
                    })
                    .cloned()
            });
            let incoming: Vec<_> = source
                .iter()
                .map(|t| IncomingTab::from_tab(t, t.pinned.then_some(TabPin::TILE)))
                .collect();
            let made = self.insert_import_tabs(
                profile,
                window,
                incoming
                    .iter()
                    .enumerate()
                    .map(|(index, tab)| (index, tab, false))
                    .collect(),
                groups.is_empty().then_some(("Imported", false)),
                None,
                |_, _| Ok(()),
            );
            total += made.len();
            let mut members = std::collections::BTreeMap::<_, Vec<_>>::new();
            for (index, tab) in &made {
                let original = source[*index];
                if !original.pinned
                    && let Some(id) = original.group_id.as_deref()
                {
                    members
                        .entry((original.window_index, id))
                        .or_default()
                        .push(tab.clone());
                }
            }
            for ((_, id), tabs) in members {
                if let Some(group) = imported.get(id) {
                    self.dispatch_quietly(Action::AddToGroup {
                        group: group.id.clone(),
                        tabs,
                    });
                } else if let Some(group) = metadata.get(id) {
                    self.restore_chromium_group(group, tabs);
                }
            }
            if let Some(blank) = blank {
                let selected = made.iter().find(|(index, _)| source[*index].active);
                if let Some(tab) = mirrored_pin
                    .as_ref()
                    .or_else(|| selected.or_else(|| made.first()).map(|(_, tab)| tab))
                {
                    self.dispatch_quietly(Action::ActivateTab { tab: tab.clone() });
                    self.dispatch_quietly(Action::ForgetTabs { tabs: vec![blank] });
                }
            }
        }
        total
    }

    fn restore_chromium_group(&self, source: &ImportedTabGroup, tabs: Vec<ardia_state::TabId>) {
        if let Some(group) = self
            .dispatch_quietly(ardia_state::Action::GroupTabs {
                tabs,
                name: source.title.clone(),
                pinned: false,
            })
            .and_then(|outcome| outcome.group)
        {
            self.dispatch_quietly(ardia_state::Action::UpdateGroup {
                group,
                patch: ardia_state::GroupPatch {
                    chromium_group_id: Some(source.id.clone()),
                    color: ardia_state::groups::GroupColor::from_key(&source.color).map(Some),
                    collapsed: Some(source.collapsed),
                    ..ardia_state::GroupPatch::default()
                },
            });
        }
    }

    pub(super) fn import_tabs(&self, profile: &ProfileId, tabs: &[ImportedTab]) -> usize {
        let (pinned, open): (Vec<&ImportedTab>, Vec<&ImportedTab>) =
            tabs.iter().partition(|t| t.pinned);
        let incoming = |list: Vec<&ImportedTab>, pin: Option<ardia_state::model::TabPin>| {
            list.into_iter()
                .map(|t| IncomingTab::from_tab(t, pin.clone()))
                .collect::<Vec<_>>()
        };
        let mut count = self
            .import_tab_list(
                profile,
                &incoming(pinned, Some(ardia_state::model::TabPin::TILE)),
                None,
                false,
            )
            .len();
        count += self
            .import_tab_list(profile, &incoming(open, None), Some("Imported"), false)
            .len();
        count
    }
}
