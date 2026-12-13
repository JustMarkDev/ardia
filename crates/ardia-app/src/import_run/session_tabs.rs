use super::*;

impl AppCoordinator {
    pub(super) fn import_chromium_windows(
        &self,
        profile: &ProfileId,
        tabs: &[ImportedTab],
    ) -> usize {
        use ardia_state::{Action, model::TabPin, windows::WindowKind};

        let state = self.store.snapshot();
        if state.settings.share_tabs_across_windows
            || tabs
                .windows(2)
                .all(|pair| pair[0].window_index == pair[1].window_index)
        {
            return self.import_tabs(profile, tabs);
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
            windows.entry(tab.window_index).or_default().push(tab);
        }

        let mut total = 0;
        let mut first = main_window_for(&state, profile);
        for (index, source) in windows {
            let (window, blank) = if let Some(window) = first.take() {
                (window, None)
            } else {
                let Some(outcome) = self.dispatch_quietly(Action::OpenWindow {
                    kind: WindowKind::Main,
                    profile: Some(profile.clone()),
                    url: None,
                    frame: None,
                }) else {
                    continue;
                };
                let Some(window) = outcome.window else {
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
                incoming.iter().map(|tab| (tab, false)).collect(),
                Some("Imported"),
                false,
                None,
            );
            total += made.len();
            if let Some(blank) = blank {
                let selected = source.iter().position(|t| t.active).unwrap_or(0);
                if let Some(tab) = mirrored_pin
                    .as_ref()
                    .or_else(|| made.get(selected))
                    .or_else(|| made.first())
                {
                    self.dispatch_quietly(Action::ActivateTab { tab: tab.clone() });
                    self.dispatch_quietly(Action::ForgetTabs { tabs: vec![blank] });
                }
            }
        }
        total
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
