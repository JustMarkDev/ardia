use std::collections::HashSet;

use ardia_state::model::Millis;
use ardia_state::tabs::Tab;
use ardia_state::{BrowserState, TabId};

use crate::coordinator::AppCoordinator;

use super::{TabSleepFacts, is_web_page};

impl AppCoordinator {
    pub(super) fn sleep_facts_locked(
        bridge: &crate::coordinator::Bridge,
        state: &BrowserState,
        tab: &Tab,
        shown: &HashSet<TabId>,
        now: Millis,
    ) -> TabSleepFacts {
        let book = &bridge.lifecycle;
        let capturing = bridge.runtime(&tab.id).capturing();
        let playing = book.audible.contains(&tab.id);
        TabSleepFacts {
            id: tab.id.clone(),
            sleepable: is_web_page(&tab.url) && state.tab(tab.id.as_str()).is_some(),
            shown: shown.contains(&tab.id),
            cli_session: crate::control_tabs::held_by_cli(&tab.id),
            last_seen_at: tab
                .last_active_at
                .max(book.seen_at.get(&tab.id).copied().unwrap_or(0)),
            switches: book.switches.get(&tab.id).copied().unwrap_or(0),
            audible: playing || tab.live.audible,
            last_audible_at: book.last_audible_at.get(&tab.id).copied().unwrap_or(0),
            call: capturing,
            picture_in_picture: bridge.media.book.pip_open.contains(&tab.id),
            loading: tab.live.loading,
            ask_again_at: book.ask_again_at.get(&tab.id).copied().unwrap_or(0),
            reopened_soon: book.reopened_soon_active(&tab.id, now),
        }
    }

    pub(super) fn sleep_facts(
        &self,
        state: &BrowserState,
        tab: &Tab,
        shown: &HashSet<TabId>,
        now: Millis,
    ) -> TabSleepFacts {
        let bridge = self.bridge.lock();
        Self::sleep_facts_locked(&bridge, state, tab, shown, now)
    }

    pub(super) fn sleep_facts_batch(
        &self,
        state: &BrowserState,
        awake: &[&Tab],
        shown: &HashSet<TabId>,
        now: Millis,
    ) -> Vec<TabSleepFacts> {
        let bridge = self.bridge.lock();
        awake
            .iter()
            .map(|tab| Self::sleep_facts_locked(&bridge, state, tab, shown, now))
            .collect()
    }

    pub(super) fn unused_facts(
        &self,
        state: &BrowserState,
        tab: &Tab,
        shown: &HashSet<TabId>,
        now: Millis,
    ) -> TabSleepFacts {
        let bridge = self.bridge.lock();
        let mut facts = Self::sleep_facts_locked(&bridge, state, tab, shown, now);
        facts.ask_again_at = bridge
            .lifecycle
            .unused_ask_again_at
            .get(&tab.id)
            .copied()
            .unwrap_or(0);
        facts
    }

    pub(super) fn unused_facts_batch(
        &self,
        state: &BrowserState,
        awake: &[&Tab],
        shown: &HashSet<TabId>,
        now: Millis,
    ) -> Vec<TabSleepFacts> {
        let bridge = self.bridge.lock();
        awake
            .iter()
            .filter(|tab| tab.page.has_page())
            .map(|tab| {
                let mut facts = Self::sleep_facts_locked(&bridge, state, tab, shown, now);
                facts.ask_again_at = bridge
                    .lifecycle
                    .unused_ask_again_at
                    .get(&tab.id)
                    .copied()
                    .unwrap_or(0);
                facts
            })
            .collect()
    }
}
