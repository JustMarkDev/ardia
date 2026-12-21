use std::collections::HashMap;

use ardia_state::tab_use::{TabUse, page_in_use};
use ardia_state::tabs::Tab;
use ardia_state::{Action, PageUpdate, TabId};
use ardia_ui::host_data::HostTopics;

use crate::coordinator::{AppCoordinator, Bridge};

impl Bridge {
    fn tab_uses(&self) -> HashMap<TabId, TabUse> {
        let mut uses: HashMap<TabId, TabUse> = HashMap::new();
        for tab in &self.media.book.pip_open {
            *uses.entry(tab.clone()).or_default() |= TabUse::PICTURE_IN_PICTURE;
        }
        for (tab, session) in &self.media.book.sessions {
            if session.now.is_playing() {
                *uses.entry(tab.clone()).or_default() |= TabUse::PLAYING;
            }
        }
        for (tab, runtime) in &self.tab_runtime {
            if runtime.capturing() {
                *uses.entry(tab.clone()).or_default() |= TabUse::CAPTURING;
            }
        }
        for tab in self
            .share
            .sharing_tabs(|page| self.tabs.by_right(&page).cloned())
        {
            *uses.entry(tab).or_default() |= TabUse::SHARING;
        }
        uses
    }
}

impl AppCoordinator {
    fn tab_uses_to_publish(&self) -> Vec<(TabId, TabUse)> {
        let uses = self.bridge.lock().tab_uses();
        self.store()
            .snapshot()
            .tabs
            .values()
            .filter_map(|tab| {
                let now = uses.get(&tab.id).copied().unwrap_or_default();
                (tab.live.in_use != now).then(|| (tab.id.clone(), now))
            })
            .collect()
    }

    pub(crate) fn publish_tab_uses(&self) {
        loop {
            let changed = self.tab_uses_to_publish();
            if changed.is_empty() {
                return;
            }
            for (tab, in_use) in changed {
                let published = self.dispatch_quietly(Action::UpdatePage {
                    tab,
                    update: PageUpdate {
                        in_use: Some(in_use),
                        ..PageUpdate::default()
                    },
                });
                if published.is_none() {
                    return;
                }
            }
        }
    }

    pub(crate) fn show_tab_uses(&self) {
        self.publish_tab_uses();
        self.signal.emit(HostTopics::PAGE);
    }

    pub(crate) fn tab_in_use(&self, tab: &Tab) -> bool {
        let state = self.store().snapshot();
        page_in_use(&state, state.tab(tab.id.as_str()).map_or(tab, |now| now))
    }
}

#[cfg(test)]
mod tests;
