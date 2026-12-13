use super::{CommandPanel, IndexCache, IndexKey, IndexedState, sorted_index_hosts};
use ardia_state::history::History;
use ardia_state::{BrowserState, WindowId};
use std::sync::{Arc, OnceLock};

impl IndexCache {
    fn refresh_history(&mut self, current: &Arc<History>) -> bool {
        let Some(changed) = self
            .key
            .history
            .as_ref()
            .and_then(|seen| current.changed_since(seen))
        else {
            return false;
        };
        let Some(data) = Arc::get_mut(&mut self.data).and_then(OnceLock::get_mut) else {
            return false;
        };
        let rows: Vec<_> = changed.into_iter().map(|entry| entry.row()).collect();
        if !Arc::get_mut(&mut data.index).is_some_and(|index| index.refresh_history_rows(&rows)) {
            return false;
        }
        self.key.history = Some(Arc::clone(current));
        true
    }
}

impl IndexedState {
    fn build(state: &BrowserState, profile: &ardia_state::ProfileId) -> Self {
        let index = Arc::new(state.suggestion_index(profile));
        let hosts = sorted_index_hosts(&index);
        Self { index, hosts }
    }
}

impl CommandPanel {
    fn prepare_index(
        &mut self,
        state: &BrowserState,
        window: &WindowId,
    ) -> (&IndexCache, Option<IndexCache>) {
        let profile = Self::profile_of(state, window);
        let data_store = state.engine_profile(&profile);
        let history = state.suggestion_history(&profile);
        let bookmarks = state.suggestion_bookmarks(&profile);
        let redirects =
            (!state.suggestion_redirects(&profile).is_empty()).then_some(&state.typed_redirects);
        let stale = self.index.take_if(|cached| {
            let same_inputs = cached
                .key
                .same_inputs(&profile, &data_store, bookmarks, redirects);
            if same_inputs
                && cached.key.history.as_ref().map(Arc::as_ptr) == history.map(Arc::as_ptr)
            {
                return false;
            }
            self.hosts = None;
            !same_inputs || !history.is_some_and(|current| cached.refresh_history(current))
        });
        let cache = self.index.get_or_insert_with(|| IndexCache {
            key: IndexKey::of(profile, data_store, history, bookmarks, redirects),
            data: Arc::default(),
        });
        (cache, stale)
    }

    pub(crate) fn warm_index(
        &mut self,
        state: &Arc<BrowserState>,
        window: &WindowId,
        cx: &gpui::App,
    ) {
        let (cache, old) = self.prepare_index(state, window);
        if cache.data.get().is_some() || Arc::strong_count(&cache.data) > 1 {
            return;
        }
        let data = Arc::clone(&cache.data);
        let profile = cache.key.profile.clone();
        let source = Arc::clone(state);
        cx.background_executor()
            .spawn(async move {
                data.get_or_init(|| IndexedState::build(&source, &profile));
                drop(old);
            })
            .detach();
    }

    pub(super) fn index(&mut self, state: &BrowserState, window: &WindowId) -> IndexedState {
        let (cache, _) = self.prepare_index(state, window);
        cache
            .data
            .get_or_init(|| IndexedState::build(state, &cache.key.profile))
            .clone()
    }
}
