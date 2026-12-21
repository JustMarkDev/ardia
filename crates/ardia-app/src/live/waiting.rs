use std::collections::HashSet;

use ardia_state::tab_use::KeptOpen;
use ardia_state::{BrowserStore, Interest, Subscription, TabId, Topics, Update};
use parking_lot::Mutex;

use super::LiveHub;

#[derive(Default)]
pub(super) struct WaitingTabs {
    tabs: Mutex<HashSet<TabId>>,
    watch: Mutex<Option<Subscription>>,
}

impl LiveHub {
    pub(super) fn watch_waiting_tabs(&self) {
        let Some(store) = &self.store else {
            return;
        };
        let hub = self.me.clone();
        let topics =
            Topics::WINDOWS | Topics::TABS | Topics::SPLITS | Topics::LIVE | Topics::CHROME;
        let watch = store.subscribe(Interest::Topics(topics), move |update| {
            if let Some(hub) = hub.upgrade() {
                hub.close_tabs_done_waiting(update);
            }
        });
        *self.waiting.watch.lock() = Some(watch);
    }

    fn close_tabs_done_waiting(&self, update: &Update) {
        let done = {
            let waiting = self.waiting.tabs.lock();
            !waiting.is_empty() && {
                let open = KeptOpen::of(&update.state);
                waiting.iter().any(|tab| !open.keeps(tab))
            }
        };
        if done {
            self.on_main(Box::new(LiveHub::close_all_completed_tabs));
        }
    }

    pub(super) fn close_all_completed_tabs(&self) {
        self.close_completed_tabs_with(&self.snapshot(), None, |_| true);
    }

    pub(super) fn close_finished_tabs(
        &self,
        store: &BrowserStore,
        finished: &[TabId],
        every_folder: bool,
    ) {
        {
            let mut waiting = self.waiting.tabs.lock();
            if every_folder {
                waiting.clear();
            }
            waiting.extend(finished.iter().cloned());
        }
        if finished.is_empty() {
            return;
        }
        let closed = store.close_unless_in_use(finished).unwrap_or_default();
        if !closed.is_empty() {
            self.waiting.tabs.lock().retain(|tab| !closed.contains(tab));
            ardia_telemetry::counts::add("live_completed_tabs_closed", closed.len() as u64);
        }
    }
}

#[cfg(test)]
mod tests;
