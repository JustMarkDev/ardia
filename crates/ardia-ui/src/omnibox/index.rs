use super::PanelKey;
use super::{CommandPanel, HostsCache, IndexCache, IndexKey, IndexedState};
use ardia_state::history::History;
use ardia_state::{BrowserState, WindowId};
use std::sync::{Arc, OnceLock};

pub(crate) struct IndexReady;

impl gpui::EventEmitter<IndexReady> for super::TextInput {}

#[derive(Default)]
pub(super) struct PendingIndex {
    keys: Vec<PanelKey>,
    pub selection: Option<usize>,
    pub keyword: Option<ardia_state::omnibox::site_search::KeywordBySpace>,
}

const BACKGROUND_ROWS: usize = 256;

impl IndexCache {
    fn refresh_history(&mut self, current: &Arc<History>) -> bool {
        let Some(delta) = self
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
        let Some(index) = Arc::get_mut(&mut data.index) else {
            return false;
        };
        for url in delta.removed {
            let Some(removed) = index.evict_history_row(url) else {
                return false;
            };
            if let Some(host) = removed
                && let Ok(at) = data.hosts.binary_search(&host)
            {
                Arc::make_mut(&mut data.hosts).remove(at);
            }
        }
        let rows: Vec<_> = delta.changed.into_iter().map(|entry| entry.row()).collect();
        let Some(new_hosts) = index.refresh_history_rows(&rows) else {
            return false;
        };
        for host in new_hosts {
            if let Err(at) = data.hosts.binary_search(&host) {
                Arc::make_mut(&mut data.hosts).insert(at, host);
            }
        }
        self.key.history = Some(Arc::clone(current));
        true
    }
}

impl IndexedState {
    fn build(state: &BrowserState, profile: &ardia_state::ProfileId) -> Self {
        let index = Arc::new(state.suggestion_index(profile));
        let mut hosts: Vec<_> = index.unique_hosts().map(str::to_owned).collect();
        hosts.sort_unstable();
        Self {
            index,
            hosts: Arc::new(hosts),
        }
    }
}

impl CommandPanel {
    pub(super) fn profile_of(state: &BrowserState, window: &WindowId) -> ardia_state::ProfileId {
        state
            .window(window.as_str())
            .map(|w| w.profile_id.clone())
            .unwrap_or_else(|| state.last_active_profile())
    }

    pub(super) fn known_hosts(
        &mut self,
        state: &BrowserState,
        window: &WindowId,
        indexed: &IndexedState,
    ) -> Arc<Vec<String>> {
        let profile = Self::profile_of(state, window);
        if let Some(cached) = &self.hosts
            && cached.profile == profile
            && std::ptr::eq(cached.index.as_ptr(), Arc::as_ptr(&indexed.index))
            && std::ptr::eq(cached.tabs.as_ptr(), Arc::as_ptr(&state.tabs))
        {
            return Arc::clone(&cached.hosts);
        }
        let mut extra: Vec<String> = Vec::new();
        for tab in state.tabs.values() {
            if tab.profile_id == profile && !tab.url.is_empty() {
                let host = ardia_state::omnibox::url::host_of(&tab.url);
                if !host.is_empty() && indexed.hosts.binary_search(&host).is_err() {
                    extra.push(host);
                }
            }
        }
        let hosts: Arc<Vec<String>> = if extra.is_empty() {
            Arc::clone(&indexed.hosts)
        } else {
            let mut merged = Vec::with_capacity(indexed.hosts.len() + extra.len());
            merged.extend(indexed.hosts.iter().cloned());
            merged.extend(extra);
            merged.sort_unstable();
            merged.dedup();
            Arc::new(merged)
        };
        self.hosts = Some(HostsCache {
            index: Arc::downgrade(&indexed.index),
            tabs: Arc::downgrade(&state.tabs),
            profile,
            hosts: Arc::clone(&hosts),
        });
        hosts
    }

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
            if cached.key.profile != profile || cached.key.data_store != data_store {
                self.pending_index = None;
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

    pub(crate) fn warm_active_index(
        &mut self,
        state: &BrowserState,
        window: &WindowId,
        cx: &gpui::App,
    ) {
        if self.open || state.focus_order.first() == Some(window) {
            self.warm_index(state, window, cx);
        }
    }

    pub(crate) fn warm_index(&mut self, state: &BrowserState, window: &WindowId, cx: &gpui::App) {
        static PREWARM: std::sync::Once = std::sync::Once::new();
        PREWARM.call_once(|| {
            cx.background_executor()
                .spawn(async {
                    let _ = super::Bangs::bundled();
                })
                .detach();
        });
        self.indexed(state, window, false, cx);
    }

    pub(super) fn prepare_suggestions(
        &mut self,
        state: &BrowserState,
        window: &WindowId,
        cx: &gpui::App,
    ) -> Option<IndexedState> {
        self.indexed(state, window, true, cx)
    }

    fn indexed(
        &mut self,
        state: &BrowserState,
        window: &WindowId,
        small_now: bool,
        cx: &gpui::App,
    ) -> Option<IndexedState> {
        let input = self.input.downgrade();
        let (cache, old) = self.prepare_index(state, window);
        if let Some(old) = old {
            cx.background_executor()
                .spawn(async move { drop(old) })
                .detach();
        }
        if let Some(data) = cache.data.get() {
            return Some(data.clone());
        }
        if Arc::strong_count(&cache.data) > 1 {
            return None;
        }
        let profile = cache.key.profile.clone();
        let rows = cache.key.history.as_ref().map_or(0, |h| h.len())
            + state.suggestion_bookmarks(&profile).map_or(0, |b| b.len());
        if small_now && rows < BACKGROUND_ROWS {
            return Some(
                cache
                    .data
                    .get_or_init(|| IndexedState::build(state, &profile))
                    .clone(),
            );
        }
        if let Some(data) = cache.data.get() {
            return Some(data.clone());
        }
        let data = Arc::clone(&cache.data);
        let source = state.clone();
        let build = cx.background_executor().spawn(async move {
            if Arc::strong_count(&data) > 1 {
                let _ = data.set(IndexedState::build(&source, &profile));
            }
        });
        cx.spawn(async move |cx| {
            build.await;
            let _ = input.update(cx, |_, cx| cx.emit(IndexReady));
        })
        .detach();
        None
    }

    pub(super) fn defer_rows(&mut self) {
        self.pending_index.get_or_insert_default();
        if self.shown_rows_key.is_none() {
            self.result = Default::default();
            self.set_selection(None);
            self.waiting_rows = None;
            self.completion.clear();
            self.offered = None;
        }
    }

    pub(crate) fn queue_key(&mut self, key: PanelKey) -> bool {
        let Some(pending) = &mut self.pending_index else {
            return false;
        };
        pending.keys.push(key);
        true
    }

    pub(crate) fn resume_index(
        &mut self,
        state: &BrowserState,
        window: &WindowId,
        cx: &mut gpui::App,
    ) -> Option<Vec<PanelKey>> {
        if !self.open || self.pending_index.is_none() {
            return None;
        }
        self.prepare_suggestions(state, window, cx)?;
        let pending = self.pending_index.as_mut()?;
        let keys = std::mem::take(&mut pending.keys);
        let selection = pending.selection;
        let now = ardia_state::store::now_ms();
        if pending.keyword.is_some() {
            self.refresh(state, window, self.prevent_inline, now, cx);
        } else {
            let _span = ardia_profile::span(ardia_profile::Span::OmniboxQuery);
            self.pending_index = None;
            self.rebuild_for_remote(state, window, now, cx);
        }
        if let Some(selection) = selection {
            self.select(selection, cx);
        }
        Some(keys)
    }

    pub(crate) fn waiting_for_keyword(&self) -> bool {
        self.pending_index
            .as_ref()
            .is_some_and(|p| p.keyword.is_some())
    }
}
