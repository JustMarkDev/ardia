use std::path::PathBuf;
use std::sync::Arc;

use crate::flight::{FlightSample, Timeline};
use ardia_browsing_core::exit_clear::ExitClear;
use ardia_flight_recorder::{ActionKind, EventKind};

use ardia_mobile_store::bookmarks::Bookmark;
use ardia_mobile_store::downloads::DownloadRecord;
use ardia_mobile_store::history::{HistoryChange, HistoryRow, Visit, VisitCursor, VisitInput};
use ardia_mobile_store::legacy::ImportOutcome;
use ardia_mobile_store::navigation::{NavigationCommit, NavigationOutcome, TabNavigation};
use ardia_mobile_store::rows::ArchiveCursor;
use ardia_mobile_store::{
    Store, StoreEvent, Tab, TabAction, TabSpaces, TabsDeck, TabsOutcome, TabsSnapshot, now_ms,
};

use parking_lot::Mutex;

use crate::cancel::CancelToken;
use crate::delivery::Desk;
use crate::error::{CoreError, CoreResult, InvalidReason};
use crate::events::{CoreEvent, EventHub, EventStream};
use crate::library::{Settings, SpaceBook};
use crate::logging::{LogLevel, log};
use crate::omnibox::{Omnibox, OmniboxState};
use crate::sync::{LocalStore, SyncFolder, SyncSession, SyncStart, SyncStarted};
use crate::worker::Worker;

const LONGEST_PATH: usize = 1024;
pub(crate) const MOST_PAGE: u32 = 1000;

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CoreConfig {
    pub data_dir: String,
    pub app_group_dir: Option<String>,
    pub legacy_expo_db: Option<String>,
    pub worker_threads: u8,
    pub check_integrity: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct TabsChange {
    pub revision: u64,
    pub opened: Option<Tab>,
    pub reopened_ids: Vec<String>,
    pub ended_page_ids: Vec<String>,
    pub selected_id: Option<String>,
    pub upserted: Vec<Tab>,
    pub removed_ids: Vec<String>,
    pub clear_archived: bool,
    pub archived_count: u64,
    pub can_reopen: bool,
    pub spaces: Option<TabSpaces>,
}

impl From<TabsOutcome> for TabsChange {
    fn from(outcome: TabsOutcome) -> Self {
        Self {
            revision: outcome.revision,
            opened: outcome.opened,
            reopened_ids: outcome.reopened,
            ended_page_ids: outcome.delta.ended_pages,
            selected_id: outcome.selected_id,
            upserted: outcome.delta.put,
            removed_ids: outcome.delta.remove,
            clear_archived: outcome.delta.clear_archived,
            archived_count: outcome.archived_count,
            can_reopen: outcome.can_reopen,
            spaces: outcome.spaces,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum HistoryScope {
    Everywhere,
    NoSpace,
    Space { id: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct ImportCounts {
    pub tabs: u32,
    pub archived: u32,
    pub states: u32,
    pub visits: u32,
    pub settings: u32,
    pub skipped: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum LegacyImport {
    Imported { counts: ImportCounts },
    AlreadyImported,
    NothingToImport,
    Unreadable,
    Newer,
}

impl From<ImportOutcome> for LegacyImport {
    fn from(outcome: ImportOutcome) -> Self {
        match outcome {
            ImportOutcome::Imported(report) => Self::Imported {
                counts: ImportCounts {
                    tabs: report.tabs,
                    archived: report.archived,
                    states: report.states,
                    visits: report.visits,
                    settings: report.settings,
                    skipped: report.skipped,
                },
            },
            ImportOutcome::AlreadyImported => Self::AlreadyImported,
            ImportOutcome::NothingToImport => Self::NothingToImport,
            ImportOutcome::Unreadable => Self::Unreadable,
            ImportOutcome::Newer { .. } => Self::Newer,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, uniffi::Record)]
pub struct OutboxReport {
    pub applied: u32,
    pub delivered: u32,
    pub waiting: u32,
    pub refused: u32,
    pub set_aside: u32,
    pub expired: u32,
}

pub(crate) struct Inner {
    flight: Timeline,
    pub(crate) spaces: SpaceBook,
    pub(crate) worker: Worker,
    pub(crate) store: Arc<Store>,
    pub(crate) hub: Arc<EventHub>,
    pub(crate) omnibox: Arc<OmniboxState>,
    pub(crate) desk: Desk,
    pub(crate) exit_clear: Mutex<ExitClear>,
    legacy_expo_db: Option<PathBuf>,
}

pub(crate) fn checked_dir(text: &str, field: &str) -> CoreResult<PathBuf> {
    if text.is_empty() || text.len() > LONGEST_PATH || text.contains('\0') {
        return Err(CoreError::invalid(field, InvalidReason::Malformed));
    }
    let path = PathBuf::from(text);
    if !path.is_absolute()
        || path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(CoreError::invalid(field, InvalidReason::NotAllowed));
    }
    Ok(path)
}

impl Core {
    pub(crate) async fn run<T, F>(&self, work: F) -> CoreResult<T>
    where
        T: Send + 'static,
        F: FnOnce() -> CoreResult<T> + Send + 'static,
    {
        self.inner.worker.run(work).await
    }
}

fn listener(hub: &Arc<EventHub>, omnibox: &Arc<OmniboxState>) -> ardia_mobile_store::Listener {
    let hub = Arc::clone(hub);
    let omnibox = Arc::clone(omnibox);
    Arc::new(move |event: StoreEvent| {
        match &event {
            StoreEvent::HistoryChanged {
                change: HistoryChange::Added { visit },
            } => omnibox.pages_changed([visit.url.as_str()]),
            StoreEvent::HistoryChanged {
                change:
                    HistoryChange::Amended {
                        visit,
                        previous_url,
                    },
            } => omnibox.pages_changed([visit.url.as_str(), previous_url.as_str()]),
            StoreEvent::HistoryChanged {
                change: HistoryChange::RemovedUrls { urls },
            } => omnibox.pages_changed(urls.iter().map(String::as_str)),
            StoreEvent::HistoryChanged { .. } | StoreEvent::BookmarksChanged => omnibox.rebuild(),
            _ => {}
        }
        if let StoreEvent::Problem { .. } = &event {
            log(LogLevel::Error, "store.problem", None);
        }
        if let Some(event) = CoreEvent::from_store(event) {
            hub.send(event);
        }
    })
}

#[derive(uniffi::Object)]
pub struct Core {
    pub(crate) inner: Arc<Inner>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Damaged {
    Report,
    SetAside,
}

impl Core {
    async fn start(config: CoreConfig, damaged: Damaged) -> CoreResult<Arc<Self>> {
        let data_dir = checked_dir(&config.data_dir, "data dir")?;
        let app_group_dir = config
            .app_group_dir
            .as_deref()
            .map(|dir| checked_dir(dir, "app group dir"))
            .transpose()?;
        let legacy_expo_db = config
            .legacy_expo_db
            .as_deref()
            .map(|path| checked_dir(path, "legacy database"))
            .transpose()?;
        let worker = Worker::new(config.worker_threads)?;
        let hub = Arc::new(EventHub::new());
        let omnibox = Arc::new(OmniboxState::new());
        let on_event = listener(&hub, &omnibox);
        let check = config.check_integrity;
        let store = worker
            .run(move || {
                std::fs::create_dir_all(&data_dir).map_err(|error| {
                    CoreError::from(ardia_mobile_store::StoreError::from(error))
                })?;
                match Store::open(&data_dir, check, Arc::clone(&on_event)) {
                    Err(ardia_mobile_store::StoreError::Corrupt)
                        if damaged == Damaged::SetAside =>
                    {
                        ardia_mobile_store::set_aside_damaged(
                            &data_dir.join(ardia_mobile_store::DATABASE_FILE),
                            now_ms(),
                        )?;
                        log(LogLevel::Error, "core.set_aside", None);
                        Ok(Arc::new(Store::open(&data_dir, check, on_event)?))
                    }
                    opened => Ok(Arc::new(opened?)),
                }
            })
            .await?;
        log(LogLevel::Info, "core.open", None);
        let desk = Desk::new(Arc::clone(&store), Arc::clone(&hub), app_group_dir);
        let inner = Arc::new(Inner {
            flight: Timeline::new(),
            spaces: SpaceBook::default(),
            worker,
            store,
            hub,
            omnibox: Arc::clone(&omnibox),
            desk,
            exit_clear: Mutex::default(),
            legacy_expo_db,
        });
        omnibox.attach(&inner);
        Ok(Arc::new(Self { inner }))
    }
}

#[uniffi::export]
impl Core {
    #[uniffi::constructor]
    pub async fn open(config: CoreConfig) -> CoreResult<Arc<Self>> {
        Self::start(config, Damaged::Report).await
    }
    #[uniffi::constructor]
    pub async fn set_aside_and_reopen(config: CoreConfig) -> CoreResult<Arc<Self>> {
        Self::start(config, Damaged::SetAside).await
    }

    #[must_use]
    pub fn tabs(&self) -> Arc<Tabs> {
        Arc::new(Tabs {
            inner: Arc::clone(&self.inner),
        })
    }

    #[must_use]
    pub fn history(&self) -> Arc<History> {
        Arc::new(History {
            inner: Arc::clone(&self.inner),
        })
    }

    #[must_use]
    pub fn bookmarks(&self) -> Arc<Bookmarks> {
        Arc::new(Bookmarks {
            inner: Arc::clone(&self.inner),
        })
    }

    #[must_use]
    pub fn downloads(&self) -> Arc<Downloads> {
        Arc::new(Downloads {
            inner: Arc::clone(&self.inner),
        })
    }

    #[must_use]
    pub fn settings(&self) -> Arc<Settings> {
        Arc::new(Settings {
            inner: Arc::clone(&self.inner),
        })
    }

    #[must_use]
    pub fn omnibox(&self) -> Arc<Omnibox> {
        Arc::new(Omnibox {
            inner: Arc::clone(&self.inner),
        })
    }

    pub async fn start_sync(
        &self,
        start: SyncStart,
        folder: Arc<dyn SyncFolder>,
        store: Arc<dyn LocalStore>,
    ) -> CoreResult<SyncStarted> {
        SyncSession::start(Arc::clone(&self.inner), start, folder, store).await
    }

    #[must_use]
    pub fn events(&self) -> Arc<EventStream> {
        Arc::new(self.inner.hub.subscribe())
    }

    pub async fn import_legacy(&self) -> CoreResult<LegacyImport> {
        let Some(source) = self.inner.legacy_expo_db.clone() else {
            return Ok(LegacyImport::NothingToImport);
        };
        let store = Arc::clone(&self.inner.store);
        let outcome = self
            .inner
            .worker
            .run(move || Ok(store.import_legacy(&source, now_ms())?))
            .await?;
        log(LogLevel::Info, "core.legacy_import", None);
        Ok(outcome.into())
    }

    pub async fn ingest_outbox(&self) -> CoreResult<OutboxReport> {
        let desk = self.inner.desk.clone();
        let report = self.inner.worker.run(move || desk.ingest(now_ms())).await?;
        log(
            LogLevel::Info,
            "core.outbox",
            Some(i64::from(report.applied.saturating_add(report.delivered))),
        );
        Ok(report)
    }

    pub async fn prune(&self) -> CoreResult<()> {
        let store = Arc::clone(&self.inner.store);
        self.inner
            .worker
            .run(move || {
                let now = now_ms();
                store.prune_archive(now)?;
                store.prune_history(now)?;
                Ok(())
            })
            .await
    }

    pub async fn checkpoint(&self) -> CoreResult<()> {
        let store = Arc::clone(&self.inner.store);
        self.inner.worker.run(move || Ok(store.checkpoint()?)).await
    }

    #[must_use]
    pub fn recent_flight_events(&self) -> Vec<FlightSample> {
        self.inner.flight.recent()
    }

    pub fn trim_memory(&self) {
        self.inner.flight.note(EventKind::MemoryPressure, 1);
        self.inner.store.trim_memory();
        self.inner.omnibox.release();
    }

    pub async fn close(&self) -> CoreResult<()> {
        let store = Arc::clone(&self.inner.store);
        let omnibox = Arc::clone(&self.inner.omnibox);
        let closed = self
            .inner
            .worker
            .run(move || {
                omnibox.close();
                Ok(store.close()?)
            })
            .await;
        self.inner.hub.close();
        self.inner.worker.shut_down();
        match closed {
            Err(CoreError::Closed) | Ok(()) => Ok(()),
            Err(error) => Err(error),
        }
    }
}

#[derive(uniffi::Object)]
pub struct Tabs {
    pub(crate) inner: Arc<Inner>,
}

#[uniffi::export]
impl Tabs {
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.inner.store.revision()
    }

    #[must_use]
    pub fn snapshot(&self) -> TabsSnapshot {
        self.inner.store.snapshot()
    }

    #[must_use]
    pub fn deck_order(&self) -> Vec<Tab> {
        self.inner.store.deck_order()
    }

    #[must_use]
    pub fn stack_order(&self) -> Vec<Tab> {
        self.inner.store.stack_order()
    }

    #[must_use]
    pub fn deck_snapshot(&self) -> TabsDeck {
        self.inner.store.deck()
    }

    pub fn apply(&self, action: TabAction, now_ms: i64) -> CoreResult<TabsChange> {
        self.inner.flight.tab(&action);
        Ok(self.inner.store.apply(action, now_ms)?.into())
    }

    #[allow(clippy::unused_async, clippy::unused_async_trait_impl)]
    pub async fn commit_navigation(
        &self,
        commit: NavigationCommit,
    ) -> CoreResult<NavigationOutcome> {
        self.inner.worker.ensure_open()?;
        self.inner
            .flight
            .note(EventKind::Action, ActionKind::Navigate as u16);
        Ok(self.inner.store.commit_navigation(commit)?)
    }

    #[must_use]
    pub fn navigation(&self, tab_id: String) -> Option<TabNavigation> {
        self.inner.store.navigation_of(&tab_id)
    }

    pub fn set_spaces(&self, spaces: TabSpaces) -> CoreResult<u64> {
        Ok(self.inner.store.set_spaces(spaces)?)
    }

    pub async fn archive_page(
        &self,
        before: Option<ArchiveCursor>,
        query: String,
        space_id: Option<String>,
        limit: u32,
    ) -> CoreResult<Vec<Tab>> {
        let store = Arc::clone(&self.inner.store);
        self.inner
            .worker
            .run(move || {
                Ok(store.archive_page(
                    before.as_ref(),
                    &query,
                    space_id.as_deref(),
                    limit.min(MOST_PAGE),
                )?)
            })
            .await
    }

    pub async fn save_state(&self, id: String, state: Vec<u8>) -> CoreResult<()> {
        let store = Arc::clone(&self.inner.store);
        self.inner
            .worker
            .run(move || Ok(store.save_tab_state(&id, state)?))
            .await
    }

    pub async fn load_state(&self, id: String) -> CoreResult<Option<Vec<u8>>> {
        let store = Arc::clone(&self.inner.store);
        self.inner
            .worker
            .run(move || Ok(store.load_tab_state(&id)?))
            .await
    }
}

#[derive(uniffi::Object)]
pub struct History {
    pub(crate) inner: Arc<Inner>,
}

#[uniffi::export]
impl History {
    pub async fn record_visit(&self, visit: VisitInput) -> CoreResult<Option<Visit>> {
        let store = Arc::clone(&self.inner.store);
        self.inner
            .worker
            .run(move || Ok(store.record_visit(&visit)?))
            .await
    }

    pub async fn amend_visit(
        &self,
        id: i64,
        url: Option<String>,
        title: Option<String>,
    ) -> CoreResult<bool> {
        let store = Arc::clone(&self.inner.store);
        self.inner
            .worker
            .run(move || Ok(store.amend_visit(id, url, title)?))
            .await
    }

    pub async fn page(
        &self,
        before: Option<VisitCursor>,
        query: String,
        limit: u32,
        cancel: Option<Arc<CancelToken>>,
    ) -> CoreResult<Vec<Visit>> {
        let store = Arc::clone(&self.inner.store);
        self.inner
            .worker
            .run_cancellable(cancel, move |_| {
                Ok(store.history_page(before, &query, limit.min(MOST_PAGE))?)
            })
            .await
    }

    pub async fn summary(
        &self,
        limit: u32,
        cancel: Option<Arc<CancelToken>>,
    ) -> CoreResult<Vec<HistoryRow>> {
        let store = Arc::clone(&self.inner.store);
        self.inner
            .worker
            .run_cancellable(cancel, move |_| Ok(store.history_summary(limit)?))
            .await
    }

    pub async fn delete_urls(&self, urls: Vec<String>, scope: HistoryScope) -> CoreResult<u64> {
        let store = Arc::clone(&self.inner.store);
        let space = match scope {
            HistoryScope::Everywhere => None,
            HistoryScope::NoSpace => Some(None),
            HistoryScope::Space { id } => Some(Some(id)),
        };
        self.inner
            .worker
            .run(move || Ok(store.delete_history_urls(urls, space)?))
            .await
    }

    pub async fn delete_range(&self, from_ms: i64, to_ms: i64) -> CoreResult<u64> {
        let store = Arc::clone(&self.inner.store);
        self.inner
            .worker
            .run(move || Ok(store.delete_history_range(from_ms, to_ms)?))
            .await
    }

    pub async fn clear(&self) -> CoreResult<u64> {
        let store = Arc::clone(&self.inner.store);
        self.inner
            .worker
            .run(move || Ok(store.clear_history()?))
            .await
    }
}

#[derive(uniffi::Object)]
pub struct Bookmarks {
    pub(crate) inner: Arc<Inner>,
}

#[uniffi::export]
impl Bookmarks {
    pub async fn replace_space(
        &self,
        space_id: Option<String>,
        items: Vec<Bookmark>,
    ) -> CoreResult<u64> {
        let store = Arc::clone(&self.inner.store);
        self.inner
            .worker
            .run(move || Ok(store.replace_bookmarks(space_id, items)?))
            .await
    }

    pub async fn children(
        &self,
        space_id: Option<String>,
        parent_id: Option<String>,
    ) -> CoreResult<Vec<Bookmark>> {
        let store = Arc::clone(&self.inner.store);
        self.inner
            .worker
            .run(move || Ok(store.bookmark_children(space_id.as_deref(), parent_id.as_deref())?))
            .await
    }

    pub async fn search(
        &self,
        query: String,
        limit: u32,
        cancel: Option<Arc<CancelToken>>,
    ) -> CoreResult<Vec<Bookmark>> {
        let store = Arc::clone(&self.inner.store);
        self.inner
            .worker
            .run_cancellable(cancel, move |_| Ok(store.search_bookmarks(&query, limit)?))
            .await
    }
}

#[derive(uniffi::Object)]
pub struct Downloads {
    pub(crate) inner: Arc<Inner>,
}

#[uniffi::export]
impl Downloads {
    pub async fn put(&self, record: DownloadRecord) -> CoreResult<DownloadRecord> {
        let store = Arc::clone(&self.inner.store);
        self.inner
            .worker
            .run(move || Ok(store.put_download(&record)?))
            .await
    }

    pub async fn list(&self, limit: u32) -> CoreResult<Vec<DownloadRecord>> {
        let store = Arc::clone(&self.inner.store);
        self.inner
            .worker
            .run(move || Ok(store.downloads(limit)?))
            .await
    }

    pub async fn remove(&self, ids: Vec<String>) -> CoreResult<u64> {
        let store = Arc::clone(&self.inner.store);
        self.inner
            .worker
            .run(move || Ok(store.remove_downloads(ids)?))
            .await
    }
}
