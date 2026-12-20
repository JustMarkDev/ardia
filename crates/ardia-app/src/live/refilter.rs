use std::collections::BTreeMap;
use std::sync::atomic::Ordering;

use ardia_state::live::{LiveFilters, LiveFolder, LiveItem, LiveSourceId};

use super::LiveHub;

pub(super) type FetchStamp = (Vec<(LiveSourceId, u64)>, u64, LiveFilters);
pub(super) type Unfiltered = (FetchStamp, Vec<LiveItem>);

impl LiveHub {
    pub(super) fn fetch_stamp(&self, folder: &LiveFolder) -> FetchStamp {
        let source_gens = folder
            .sources
            .iter()
            .map(|src| (*src, self.source_gen(*src)))
            .collect();
        let github_gen = self.github_generation.load(Ordering::Acquire);
        (source_gens, github_gen, folder.filters)
    }

    pub(super) fn keep_unfiltered(
        &self,
        folders: &BTreeMap<String, LiveFolder>,
        folder: &str,
        kept: Option<Unfiltered>,
    ) {
        let mut unfiltered = self.unfiltered.lock();
        unfiltered.retain(|id, _| folders.contains_key(id));
        match kept {
            Some(kept) => unfiltered.insert(folder.to_owned(), kept),
            None => unfiltered.remove(folder),
        };
    }

    pub(super) fn set_query(&self, folder: String, query: &str) {
        let query = query.trim();
        if self
            .snapshot()
            .folders
            .get(&folder)
            .is_none_or(|f| f.query == query)
        {
            return;
        }
        let relisted = self.update(true, |s| {
            s.set_query(&folder, query);
            let unfiltered = self.unfiltered.lock();
            if let Some((stamp, items)) = unfiltered.get(&folder)
                && let Some(f) = s.folders.get(&folder)
                && *stamp == self.fetch_stamp(f)
            {
                s.relist(&folder, items);
                return true;
            }
            false
        });
        if !relisted {
            self.ask_refresh(folder, false);
        }
        self.sync_tabs();
    }
}
