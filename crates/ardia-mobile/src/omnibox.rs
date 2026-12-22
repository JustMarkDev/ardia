use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, Weak};

use ardia_mobile_store::history::HistoryRow;
use ardia_omnibox::bangs::Bangs;
use ardia_omnibox::engines::{
    CustomSearchEngine, SearchEngine, all_engines, engine_by_id, parse_remote_suggestions,
};
use ardia_omnibox::safety::{LONGEST_QUERY, clamp_text};
use ardia_omnibox::suggest::{
    IncrementalIndex, OpenTabRow, PageRow, SuggestOptions as InnerOptions,
    Suggestion as InnerSuggestion, build_suggestions,
};
use ardia_omnibox::url::{InputKind as InnerKind, classify, resolve_input};
use ardia_omnibox::{Millis, SuggestRequest, TabId};
use parking_lot::{Mutex, RwLock, RwLockReadGuard, RwLockWriteGuard};

use crate::cancel::CancelToken;
use crate::core::Inner;
use crate::error::{CoreError, CoreResult, InvalidReason};

const LONGEST_REMOTE_BODY: usize = 256 * 1024;
const LONGEST_BANGS_DOCUMENT: usize = 8 * 1024 * 1024;
const INDEXED_HISTORY: u32 = 5000;
const MOST_PATCHED_PAGES: usize = 32;
const INDEXED_BOOKMARKS: u32 = 5000;
const MOST_SUGGESTIONS: u32 = 20;
const MOST_REMOTE: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CustomEngine {
    pub id: String,
    pub name: String,
    pub keyword: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SearchConfig {
    pub engine_id: String,
    pub custom_engines: Vec<CustomEngine>,
    pub website_first: bool,
    pub switch_to_open_tab: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineInfo {
    pub id: String,
    pub name: String,
    pub keyword: String,
    pub host: String,
    pub custom: bool,
    pub brand_color: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum InputKind {
    Url { url: String },
    Search { query: String },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RemoteSite {
    pub url: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RemoteSuggestions {
    pub queries: Vec<String>,
    pub sites: Vec<RemoteSite>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SuggestOptions {
    pub limit: u32,
    pub now_ms: i64,
    pub current_tab_id: Option<String>,
    pub current_url: Option<String>,
    pub prevent_inline: bool,
    pub remote: RemoteSuggestions,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum Suggestion {
    Page {
        key: String,
        url: String,
        title: String,
        favicon: Option<String>,
        tab_id: Option<String>,
        bookmarked: bool,
        visited: bool,
    },
    Search {
        key: String,
        query: String,
        url: String,
        engine: String,
        suggested: bool,
        bang: bool,
    },
    Calc {
        key: String,
        expression: String,
        value: String,
        url: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SuggestResult {
    pub items: Vec<Suggestion>,
    pub completion: String,
}

fn suggestion(item: InnerSuggestion) -> Option<Suggestion> {
    let key = item.key();
    Some(match item {
        InnerSuggestion::Page {
            url,
            title,
            favicon,
            tab_id,
            bookmarked,
            visited,
        } => Suggestion::Page {
            key,
            url,
            title,
            favicon,
            tab_id: tab_id.map(|id| id.as_str().to_owned()),
            bookmarked,
            visited,
        },
        InnerSuggestion::Search {
            query,
            url,
            engine,
            suggested,
            bang,
        } => Suggestion::Search {
            key,
            query,
            url,
            engine,
            suggested,
            bang,
        },
        InnerSuggestion::Calc {
            expression,
            value,
            url,
        } => Suggestion::Calc {
            key,
            expression,
            value,
            url,
        },
        InnerSuggestion::Action { .. }
        | InnerSuggestion::Extension { .. }
        | InnerSuggestion::Provider { .. } => return None,
    })
}

struct Config {
    engines: Vec<SearchEngine>,
    engine: SearchEngine,
    custom: Vec<CustomSearchEngine>,
    website_first: bool,
    switch_to_open_tab: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum Pending {
    Rebuild,
    Pages(Vec<String>),
}

impl Default for Pending {
    fn default() -> Self {
        Self::Pages(Vec::new())
    }
}

pub(crate) struct OmniboxState {
    config: RwLock<Config>,
    bangs: RwLock<Option<Arc<Bangs>>>,
    index: RwLock<Option<IncrementalIndex>>,
    build_lock: Mutex<()>,
    pending: Mutex<Pending>,
    scheduled: AtomicBool,
    closed: AtomicBool,
    core: OnceLock<Weak<Inner>>,
}

impl OmniboxState {
    pub(crate) fn new() -> Self {
        let engines = all_engines(&[], &[], "");
        let engine = engine_by_id(&engines, "google");
        Self {
            config: RwLock::new(Config {
                engines,
                engine,
                custom: Vec::new(),
                website_first: true,
                switch_to_open_tab: true,
            }),
            bangs: RwLock::new(None),
            index: RwLock::new(None),
            build_lock: Mutex::new(()),
            pending: Mutex::new(Pending::Rebuild),
            scheduled: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            core: OnceLock::new(),
        }
    }

    pub(crate) fn engines(&self) -> (Vec<SearchEngine>, SearchEngine) {
        let config = self.config.read();
        (config.engines.clone(), config.engine.clone())
    }

    pub(crate) fn attach(&self, core: &Arc<Inner>) {
        if self.core.set(Arc::downgrade(core)).is_ok() {
            self.schedule();
        }
    }

    pub(crate) fn pages_changed<'a>(&self, urls: impl IntoIterator<Item = &'a str>) {
        {
            let mut pending = self.pending.lock();
            if let Pending::Pages(known) = &mut *pending {
                for url in urls {
                    if !known.iter().any(|known| known == url) {
                        known.push(url.to_owned());
                    }
                }
                if known.len() > MOST_PATCHED_PAGES {
                    *pending = Pending::Rebuild;
                }
            }
        }
        self.schedule();
    }

    pub(crate) fn rebuild(&self) {
        *self.pending.lock() = Pending::Rebuild;
        self.schedule();
    }

    pub(crate) fn release(&self) {
        *self.pending.lock() = Pending::Rebuild;
        if let Some(mut slot) = self.index.try_write() {
            *slot = None;
        }
    }

    #[cfg(test)]
    pub(crate) fn lock_build(&self) -> parking_lot::MutexGuard<'_, ()> {
        let build = self.build_lock.lock();
        drop(self.index.write());
        build
    }

    #[cfg(test)]
    pub(crate) fn read_index(&self) -> RwLockReadGuard<'_, Option<IncrementalIndex>> {
        self.index.read()
    }

    #[cfg(test)]
    pub(crate) fn index_is(&self, other: &IncrementalIndex) -> bool {
        self.index.read().as_ref() == Some(other)
    }

    pub(crate) fn close(&self) {
        self.closed.store(true, Ordering::Release);
        let _build = self.build_lock.lock();
        *self.index.write() = None;
    }

    fn schedule(&self) {
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        let Some(core) = self.core.get().and_then(Weak::upgrade) else {
            return;
        };
        if self.scheduled.swap(true, Ordering::AcqRel) {
            return;
        }
        let worker_core = Arc::clone(&core);
        if !core.worker.spawn(move || {
            let _ = refresh_index(&worker_core);
        }) {
            self.scheduled.store(false, Ordering::Release);
        }
    }

    fn bangs(&self) -> Arc<Bangs> {
        if let Some(bangs) = self.bangs.read().as_ref() {
            return Arc::clone(bangs);
        }
        let custom = self.config.read().custom.clone();
        let built = Arc::new(Bangs::bundled().with_custom(&custom));
        *self.bangs.write() = Some(Arc::clone(&built));
        built
    }
}

#[derive(uniffi::Object)]
pub struct Omnibox {
    pub(crate) inner: Arc<Inner>,
}

fn engine_info(engine: &SearchEngine) -> EngineInfo {
    EngineInfo {
        id: engine.id.clone(),
        name: engine.name.clone(),
        keyword: engine.keyword.clone(),
        host: engine.host(),
        custom: engine.custom,
        brand_color: engine.brand_color.clone(),
    }
}

fn page_row(row: &HistoryRow) -> PageRow<'_> {
    PageRow {
        url: &row.url,
        title: &row.title,
        favicon: None,
        visits: row.visits,
        last_visit: row.last_visit_ms,
    }
}

pub(crate) fn build_index(inner: &Inner) -> CoreResult<IncrementalIndex> {
    let history = inner.store.history_summary(INDEXED_HISTORY)?;
    let marks = inner.store.bookmark_urls(INDEXED_BOOKMARKS)?;
    Ok(IncrementalIndex::build(
        history.iter().map(page_row),
        marks.iter().map(|(url, title)| PageRow {
            url,
            title,
            favicon: None,
            visits: 0,
            last_visit: 0,
        }),
    ))
}

type IndexSlot<'a> = RwLockWriteGuard<'a, Option<IncrementalIndex>>;

fn installed(inner: &Inner, index: IncrementalIndex) -> IndexSlot<'_> {
    let mut slot = inner.omnibox.index.write();
    *slot = Some(index);
    slot
}

fn patched<'a>(inner: &'a Inner, urls: &[String]) -> CoreResult<IndexSlot<'a>> {
    let rows = urls
        .iter()
        .map(|url| Ok((url.as_str(), inner.store.history_summary_of(url)?)))
        .collect::<CoreResult<Vec<_>>>()?;
    let limit = usize::try_from(INDEXED_HISTORY).unwrap_or(usize::MAX);
    let mut slot = inner.omnibox.index.write();
    if let Some(index) = slot.as_mut()
        && rows
            .iter()
            .all(|(url, row)| index.update_history(url, row.as_ref().map(page_row), limit))
    {
        return Ok(slot);
    }
    let partial = slot.take();
    drop(slot);
    drop(partial);
    Ok(installed(inner, build_index(inner)?))
}

fn refreshed(inner: &Inner) -> CoreResult<RwLockReadGuard<'_, Option<IncrementalIndex>>> {
    let state = &inner.omnibox;
    let _build = state.build_lock.lock();
    state.scheduled.store(false, Ordering::Release);
    if state.closed.load(Ordering::Acquire) {
        return Err(CoreError::Closed);
    }
    let pending = std::mem::take(&mut *state.pending.lock());
    let slot = state.index.read();
    let warm = slot.is_some();
    if warm && matches!(&pending, Pending::Pages(urls) if urls.is_empty()) {
        if state.closed.load(Ordering::Acquire) {
            return Err(CoreError::Closed);
        }
        return Ok(slot);
    }
    drop(slot);
    let slot = match pending {
        Pending::Pages(urls) if warm => patched(inner, &urls),
        _ => build_index(inner).map(|index| installed(inner, index)),
    };
    let slot = match slot {
        Ok(slot) => slot,
        Err(error) => {
            *state.index.write() = None;
            *state.pending.lock() = Pending::Rebuild;
            return Err(error);
        }
    };
    if state.closed.load(Ordering::Acquire) {
        return Err(CoreError::Closed);
    }
    Ok(RwLockWriteGuard::downgrade(slot))
}

pub(crate) fn refresh_index(inner: &Inner) -> CoreResult<()> {
    refreshed(inner).map(drop)
}

fn with_index<R>(inner: &Inner, read: impl FnOnce(&IncrementalIndex) -> R) -> CoreResult<R> {
    let state = &inner.omnibox;
    if state.closed.load(Ordering::Acquire) {
        return Err(CoreError::Closed);
    }
    {
        let slot = state.index.read();
        if let Some(index) = slot.as_ref() {
            return Ok(read(index));
        }
    }
    let slot = refreshed(inner)?;
    slot.as_ref().map(read).ok_or(CoreError::Closed)
}

#[uniffi::export]
impl Omnibox {
    pub fn configure(&self, config: SearchConfig) -> CoreResult<()> {
        let custom: Vec<CustomSearchEngine> = config
            .custom_engines
            .into_iter()
            .map(|engine| CustomSearchEngine {
                id: engine.id,
                name: engine.name,
                keyword: engine.keyword,
                url: engine.url,
                brand_color: None,
            })
            .collect();
        let engines = all_engines(&custom, &[], "");
        if !engines.iter().any(|engine| engine.id == config.engine_id) {
            return Err(CoreError::invalid("engine", InvalidReason::NotAllowed));
        }
        let engine = engine_by_id(&engines, &config.engine_id);
        *self.inner.omnibox.config.write() = Config {
            engines,
            engine,
            custom,
            website_first: config.website_first,
            switch_to_open_tab: config.switch_to_open_tab,
        };
        *self.inner.omnibox.bangs.write() = None;
        Ok(())
    }

    #[must_use]
    pub fn engines(&self) -> Vec<EngineInfo> {
        self.inner
            .omnibox
            .config
            .read()
            .engines
            .iter()
            .map(engine_info)
            .collect()
    }

    #[must_use]
    pub fn current_engine(&self) -> EngineInfo {
        engine_info(&self.inner.omnibox.config.read().engine)
    }

    #[must_use]
    pub fn classify(&self, text: String) -> InputKind {
        match classify(&clamp_text(&text, LONGEST_QUERY)) {
            InnerKind::Url(url) => InputKind::Url { url },
            InnerKind::Search(query) => InputKind::Search { query },
        }
    }

    #[must_use]
    pub fn resolve(&self, text: String) -> String {
        let template = self.inner.omnibox.config.read().engine.url.clone();
        resolve_input(&clamp_text(&text, LONGEST_QUERY), &template)
    }

    #[must_use]
    pub fn remote_request(&self, query: String) -> Option<String> {
        self.inner
            .omnibox
            .config
            .read()
            .engine
            .suggest_request(&query)
            .map(SuggestRequest::into_url)
    }

    #[must_use]
    pub fn parse_remote(&self, body: Vec<u8>) -> RemoteSuggestions {
        if body.len() > LONGEST_REMOTE_BODY {
            return RemoteSuggestions {
                queries: Vec::new(),
                sites: Vec::new(),
            };
        }
        let text = String::from_utf8_lossy(&body);
        let parsed = parse_remote_suggestions(&text);
        RemoteSuggestions {
            queries: parsed
                .queries
                .into_iter()
                .take(MOST_REMOTE)
                .map(|query| clamp_text(&query, LONGEST_QUERY))
                .collect(),
            sites: parsed
                .sites
                .into_iter()
                .filter(|(url, _)| ardia_omnibox::safety::is_clean_url(url))
                .take(MOST_REMOTE)
                .map(|(url, title)| RemoteSite {
                    url,
                    title: ardia_omnibox::safety::clean_title(&title),
                })
                .collect(),
        }
    }

    pub fn load_bangs(&self, document: Vec<u8>) -> CoreResult<Option<String>> {
        if document.len() > LONGEST_BANGS_DOCUMENT {
            return Err(CoreError::TooLarge {
                field: "bangs".to_owned(),
                limit: u64::try_from(LONGEST_BANGS_DOCUMENT).unwrap_or(u64::MAX),
            });
        }
        let text = std::str::from_utf8(&document)
            .map_err(|_| CoreError::invalid("bangs", InvalidReason::Malformed))?;
        let (etag, bangs) = Bangs::from_document(text)
            .ok_or_else(|| CoreError::invalid("bangs", InvalidReason::Malformed))?;
        let custom = self.inner.omnibox.config.read().custom.clone();
        *self.inner.omnibox.bangs.write() = Some(Arc::new(bangs.with_custom(&custom)));
        Ok(etag)
    }

    #[must_use]
    pub fn suggest_warm(&self, query: String, options: SuggestOptions) -> Option<SuggestResult> {
        let state = &self.inner.omnibox;
        if state.closed.load(Ordering::Acquire) || self.inner.worker.ensure_open().is_err() {
            return None;
        }
        let slot = state.index.try_read()?;
        let Some(index) = slot.as_ref() else {
            drop(slot);
            state.schedule();
            return None;
        };
        Some(suggest_with_index(&self.inner, &query, &options, index))
    }

    pub async fn suggest(
        &self,
        query: String,
        options: SuggestOptions,
        cancel: Option<Arc<CancelToken>>,
    ) -> CoreResult<SuggestResult> {
        let inner = Arc::clone(&self.inner);
        self.inner
            .worker
            .run_cancellable(cancel, move |token| {
                with_index(&inner, |index| {
                    if token.is_cancelled() {
                        return Err(CoreError::Cancelled);
                    }
                    Ok(suggest_with_index(&inner, &query, &options, index))
                })?
            })
            .await
    }
}

fn suggest_with_index(
    inner: &Inner,
    query: &str,
    options: &SuggestOptions,
    index: &IncrementalIndex,
) -> SuggestResult {
    let query = clamp_text(query, LONGEST_QUERY);
    let bangs = inner.omnibox.bangs();
    let config = inner.omnibox.config.read();
    let current_tab = options.current_tab_id.as_deref().map(TabId::new);
    let remote_sites: Vec<(String, String)> = options
        .remote
        .sites
        .iter()
        .take(MOST_REMOTE)
        .map(|site| (site.url.clone(), site.title.clone()))
        .collect();
    let remote = options
        .remote
        .queries
        .get(..MOST_REMOTE)
        .unwrap_or(&options.remote.queries);
    let mut inner_options = InnerOptions::new(&config.engine, Millis::from(options.now_ms));
    inner_options.limit = usize::try_from(options.limit.clamp(1, MOST_SUGGESTIONS)).unwrap_or(8);
    inner_options.website_first = config.website_first;
    inner_options.switch_to_open_tab = config.switch_to_open_tab;
    inner_options.prevent_inline = options.prevent_inline;
    inner_options.current_tab = current_tab.as_ref();
    inner_options.current_url = options.current_url.as_deref();
    inner_options.remote = remote;
    inner_options.remote_sites = &remote_sites;
    inner_options.bangs = Some(&bangs);
    let result = inner.store.with_tabs(|data| {
        let ids: Vec<TabId> = data
            .open
            .iter()
            .chain(data.privates.iter())
            .map(|tab| TabId::new(&tab.id))
            .collect();
        let tabs: Vec<OpenTabRow<'_>> = data
            .open
            .iter()
            .chain(data.privates.iter())
            .zip(ids.iter())
            .map(|(tab, id)| OpenTabRow {
                id,
                url: &tab.url,
                title: &tab.title,
                custom_title: None,
                favicon: tab.favicon_url.as_deref(),
            })
            .collect();
        build_suggestions(&query, &index.ranking, &tabs, &inner_options)
    });
    SuggestResult {
        items: result.items.into_iter().filter_map(suggestion).collect(),
        completion: result.completion,
    }
}

#[cfg(test)]
#[path = "omnibox_tests.rs"]
mod tests;
