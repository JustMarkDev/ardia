use super::{CommandPanel, HostsCache, IndexCache, IndexKey, IndexedState};
use super::{OpenTabRow, PanelKey};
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

pub(super) fn tab_rows<'a>(
    state: &'a BrowserState,
    profile: &'a ardia_state::ProfileId,
) -> impl Iterator<Item = OpenTabRow<'a>> {
    state
        .tabs
        .values()
        .filter(move |tab| &tab.profile_id == profile && !tab.live.peek)
        .map(|tab| OpenTabRow {
            id: &tab.id,
            url: &tab.url,
            title: &tab.title,
            custom_title: tab.custom_title.as_deref(),
            favicon: tab.favicon.as_deref(),
        })
}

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
            if index.evict_history_row(url).is_none() {
                return false;
            }
        }
        let rows: Vec<_> = delta.changed.into_iter().map(|entry| entry.row()).collect();
        if index.refresh_history_rows(&rows).is_none() {
            return false;
        }
        self.key.history = Some(Arc::clone(current));
        true
    }
}

impl IndexedState {
    fn build(state: &BrowserState, profile: &ardia_state::ProfileId) -> Self {
        Self {
            index: Arc::new(state.suggestion_index(profile)),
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

    pub(super) fn tab_hosts(
        &mut self,
        state: &BrowserState,
        window: &WindowId,
    ) -> Arc<std::collections::HashSet<String>> {
        let profile = Self::profile_of(state, window);
        if let Some(cached) = &self.hosts
            && cached.profile == profile
            && std::ptr::eq(cached.tabs.as_ptr(), Arc::as_ptr(&state.tabs))
        {
            return Arc::clone(&cached.hosts);
        }
        let hosts = Arc::new(
            state
                .tabs
                .values()
                .filter(|tab| tab.profile_id == profile && !tab.url.is_empty())
                .map(|tab| ardia_state::omnibox::url::host_of(&tab.url))
                .filter(|host| !host.is_empty())
                .collect(),
        );
        self.hosts = Some(HostsCache {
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
            self.session.invalidate();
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
        if let Some(indexed) = self.indexed(state, window, false, cx)
            && self.open
        {
            let profile = Self::profile_of(state, window);
            let current = state
                .shown_page(window.as_str())
                .map(|t| &t.id)
                .filter(|_| self.new_tab.is_none());
            self.session.prepare(
                &indexed.index,
                &state.tabs,
                tab_rows(state, &profile),
                current,
            );
        }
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
