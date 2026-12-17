use ardia_state::tabs::FindState;
use ardia_state::{Action, TabId};

use super::{HostCall, MockUiHost};
use crate::host::ReplaceNote;
use crate::host_data::HostTopics;

impl MockUiHost {
    pub(super) fn find_in_page(&self, tab: TabId, query: String, forward: bool) {
        self.record(HostCall::Find {
            tab: tab.clone(),
            query: query.clone(),
            forward,
        });
        let count = self.recorded.lock().find_matches;
        let find = self
            .store
            .read(|state| state.tab(tab.as_str()).map(|t| t.live.find.clone()));
        if let Some(find) = find {
            let active = if count == 0 {
                0
            } else if find.query == query && find.count.is_some() {
                if forward {
                    find.active % count + 1
                } else if find.active <= 1 {
                    count
                } else {
                    find.active - 1
                }
            } else {
                1
            };
            self.act(Action::SetFind {
                tab,
                find: FindState {
                    open: true,
                    query,
                    count: Some(count),
                    active,
                    replace: find.replace,
                },
            });
        }
    }

    pub fn set_replace_note(&self, tab: TabId, note: ReplaceNote) {
        self.recorded.lock().replace_notes.insert(tab, note);
        self.signal.emit(HostTopics::PAGE);
    }

    pub(super) fn selection_for_find_impl(
        &self,
        tab_id: TabId,
    ) -> futures::channel::oneshot::Receiver<Option<String>> {
        let (answer, reply) = futures::channel::oneshot::channel();
        let recorded = self.recorded.lock();
        let text = recorded.live_selections.get(&tab_id).cloned().or_else(|| {
            recorded
                .selections
                .get(&tab_id)
                .map(|selection| selection.text.clone())
        });
        let _ = answer.send(text);
        reply
    }
}
