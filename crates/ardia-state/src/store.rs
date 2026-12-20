use crate::actions::{Action, ActionError, ChangeSet, Outcome, Topics};
use crate::ids::{IdGen, TabId, WindowId};
use crate::model::Millis;
use crate::persistence::DataDir;
use crate::persistence::documents;
use crate::persistence::pin_guard::{PinBackupOutcome, PinBackupStats, PinGuard};
use crate::persistence::session::{self, LoadOptions, LoadReport, SessionFiles};
use crate::state::BrowserState;
use parking_lot::{Condvar, Mutex, RwLock};
use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const SAVE_DELAY: Duration = Duration::from_millis(800);
pub const COSMETIC_SAVE_DELAY: Duration = Duration::from_secs(10);
pub const RETRY_DELAY: Duration = Duration::from_secs(5);

pub use ardia_sync_merge::now_ms;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Interest {
    Topics(Topics),
    Tab(TabId),
    Window(WindowId),
}

impl Interest {
    pub fn wants(&self, changes: &ChangeSet) -> bool {
        match self {
            Interest::Topics(topics) => changes.topics.intersects(*topics),
            Interest::Tab(id) => changes.touches_tab(id.as_str()),
            Interest::Window(id) => changes.touches_window(id.as_str()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mismatch;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplaceLibraryOutcome {
    Applied,
    Stale,
    MissingProfile,
    Shutdown,
}

pub use ReplaceLibraryOutcome as ReplaceBookmarksOutcome;

#[derive(Clone, Debug)]
pub struct Update {
    pub revision: u64,
    pub changes: Arc<ChangeSet>,
    pub state: Arc<BrowserState>,
    pub stamp: UpdateStamp,
}

pub type UpdateStamp = Option<Arc<str>>;
type StampHook = Arc<dyn Fn() -> UpdateStamp + Send + Sync>;
type DeliverHook = Arc<dyn Fn(&UpdateStamp, &mut dyn FnMut()) + Send + Sync>;

type Listener = Arc<dyn Fn(&Update) + Send + Sync>;

#[derive(Default)]
struct Listeners {
    next: u64,
    entries: Vec<(u64, Interest, Listener)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Dirty {
    session: bool,
    downloads: bool,
    bookmarks: bool,
    air_traffic: bool,
    typed_redirects: bool,
}

impl Dirty {
    fn of(changes: &ChangeSet) -> Dirty {
        Dirty {
            session: changes.persists_session(),
            downloads: changes.persists_downloads(),
            bookmarks: changes.topics.intersects(Topics::BOOKMARKS),
            air_traffic: changes.topics.intersects(Topics::AIR_TRAFFIC),
            typed_redirects: changes.topics.intersects(Topics::TYPED_REDIRECTS),
        }
    }

    fn any(self) -> bool {
        self.session || self.downloads || self.bookmarks || self.air_traffic || self.typed_redirects
    }

    fn union(self, other: Dirty) -> Dirty {
        Dirty {
            session: self.session || other.session,
            downloads: self.downloads || other.downloads,
            bookmarks: self.bookmarks || other.bookmarks,
            air_traffic: self.air_traffic || other.air_traffic,
            typed_redirects: self.typed_redirects || other.typed_redirects,
        }
    }
}

#[derive(Default)]
struct SaveQueue {
    dirty: Dirty,
    saving: bool,
    stopped: bool,
    due: Option<Instant>,
    flush_requested: u64,
    flush_done: u64,
    flush_succeeded: u64,
    shutdown: bool,
    abandoned: bool,
    closed: bool,
    held: bool,
    saves: u64,
    session_writes: u64,
    download_progress_saved: u64,
    download_history: DownloadHistoryWrites,
    pin_backups: PinBackupStats,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DownloadHistoryWrites {
    pub writes: u64,
    pub bytes: u64,
}

type CommitHook = Arc<dyn Fn(&BrowserState) + Send + Sync>;

struct Shared {
    state: arc_swap::ArcSwap<BrowserState>,
    committing: ardia_profile::strict::RwLock<()>,
    revision: AtomicU64,
    pin_revision: AtomicU64,
    download_progress: AtomicU64,
    ids: IdGen,
    listeners: RwLock<Listeners>,
    pending: Mutex<VecDeque<Update>>,
    commit_hooks: RwLock<Vec<CommitHook>>,
    carry: RwLock<Option<(StampHook, DeliverHook)>>,
    delivering: Mutex<()>,
    queue: Mutex<SaveQueue>,
    wake: Condvar,
    saved: Condvar,
    last_error: Mutex<Option<String>>,
    persists: bool,
    fence: Option<Arc<crate::persistence::WriteFence>>,
}

pub struct BrowserStore {
    shared: Arc<Shared>,
    persister: Option<JoinHandle<()>>,
    clock: Box<dyn Fn() -> Millis + Send + Sync>,
}

#[must_use = "the listener is removed when the subscription is dropped"]
pub struct Subscription {
    shared: Weak<Shared>,
    id: u64,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        let Some(shared) = self.shared.upgrade() else {
            return;
        };
        let removed = {
            let mut listeners = shared.listeners.write();
            listeners
                .entries
                .iter()
                .position(|(id, _, _)| *id == self.id)
                .map(|idx| listeners.entries.remove(idx))
        };
        drop(removed);
    }
}

pub fn load_state(
    dir: &DataDir,
    options: LoadOptions,
    now: Millis,
) -> (BrowserState, LoadReport, SessionFiles) {
    let (loaded, (downloads, refused), air_traffic, typed_redirects, bookmarks) =
        std::thread::scope(|scope| {
            let downloads = std::thread::Builder::new()
                .name("ardia-load-downloads".into())
                .spawn_scoped(scope, || documents::load_downloads(dir))
                .ok();
            let air_traffic = std::thread::Builder::new()
                .name("ardia-load-air-traffic".into())
                .spawn_scoped(scope, || documents::load_air_traffic(dir))
                .ok();
            let typed_redirects = std::thread::Builder::new()
                .name("ardia-load-redirects".into())
                .spawn_scoped(scope, || documents::load_typed_redirects(dir))
                .ok();
            let bookmarks = std::thread::Builder::new()
                .name("ardia-load-bookmarks".into())
                .spawn_scoped(scope, || {
                    documents::load_bookmarks(dir, now)
                        .into_iter()
                        .map(|(k, t)| (k, Arc::new(t)))
                        .collect()
                })
                .ok();
            let loaded = session::load(dir, options, now, |data| BrowserState::hydrate(data, now));
            let downloads = match downloads {
                Some(handle) => handle
                    .join()
                    .unwrap_or_else(|e| std::panic::resume_unwind(e)),
                None => documents::load_downloads(dir),
            };
            let air_traffic = match air_traffic {
                Some(handle) => handle
                    .join()
                    .unwrap_or_else(|e| std::panic::resume_unwind(e)),
                None => documents::load_air_traffic(dir),
            };
            let typed_redirects = match typed_redirects {
                Some(handle) => handle
                    .join()
                    .unwrap_or_else(|e| std::panic::resume_unwind(e)),
                None => documents::load_typed_redirects(dir),
            };
            let bookmarks = match bookmarks {
                Some(handle) => handle
                    .join()
                    .unwrap_or_else(|e| std::panic::resume_unwind(e)),
                None => documents::load_bookmarks(dir, now)
                    .into_iter()
                    .map(|(k, t)| (k, Arc::new(t)))
                    .collect(),
            };
            (loaded, downloads, air_traffic, typed_redirects, bookmarks)
        });
    let mut state = loaded.value;
    state.downloads = Arc::new(downloads);
    state.air_traffic = Arc::new(air_traffic);
    state.typed_redirects = Arc::new(typed_redirects);
    state.bookmarks = Arc::new(bookmarks);
    let mut files = loaded.files;
    files.downloads_aside = refused;
    (state, loaded.report, files)
}

impl BrowserStore {
    fn with_shared(
        state: BrowserState,
        ids: IdGen,
        persists: bool,
        fence: Option<Arc<crate::persistence::WriteFence>>,
    ) -> Arc<Shared> {
        Arc::new(Shared {
            state: arc_swap::ArcSwap::from_pointee(state),
            committing: ardia_profile::strict::RwLock::new(()),
            revision: AtomicU64::new(0),
            pin_revision: AtomicU64::new(0),
            download_progress: AtomicU64::new(0),
            ids,
            listeners: RwLock::new(Listeners::default()),
            commit_hooks: RwLock::new(Vec::new()),
            carry: RwLock::new(None),
            pending: Mutex::new(VecDeque::new()),
            delivering: Mutex::new(()),
            queue: Mutex::new(SaveQueue::default()),
            wake: Condvar::new(),
            saved: Condvar::new(),
            last_error: Mutex::new(None),
            persists,
            fence,
        })
    }

    pub fn in_memory(state: BrowserState, ids: IdGen) -> Self {
        Self::in_memory_with_clock(state, ids, now_ms)
    }

    pub fn in_memory_with_clock(
        state: BrowserState,
        ids: IdGen,
        clock: impl Fn() -> Millis + Send + Sync + 'static,
    ) -> Self {
        BrowserStore {
            shared: Self::with_shared(state, ids, false, None),
            persister: None,
            clock: Box::new(clock),
        }
    }

    pub fn open(dir: DataDir, options: LoadOptions) -> std::io::Result<(BrowserStore, LoadReport)> {
        let now = now_ms();
        let (state, report, files) = load_state(&dir, options, now);
        let shared = Self::with_shared(
            state,
            IdGen::new(now),
            true,
            Some(Arc::clone(files.dir().fence())),
        );
        let pin_guard = PinGuard::new(shared.state.load_full());
        let worker = Arc::clone(&shared);
        let persister = std::thread::Builder::new()
            .name("ardia-state-save".into())
            .spawn(ardia_platform::scheduling::background(move || {
                persist_loop(&worker, files, pin_guard)
            }))?;
        Ok((
            BrowserStore {
                shared,
                persister: Some(persister),
                clock: Box::new(now_ms),
            },
            report,
        ))
    }

    pub fn ids(&self) -> &IdGen {
        &self.shared.ids
    }

    pub fn snapshot(&self) -> Arc<BrowserState> {
        self.shared.state.load_full()
    }

    pub fn try_snapshot_for(&self, wait: Duration) -> Option<Arc<BrowserState>> {
        self.shared
            .committing
            .try_read_for(wait)
            .map(|_commit| self.snapshot())
    }

    pub fn current(&self) -> (u64, Arc<BrowserState>) {
        let _commit = self.shared.committing.read();
        (
            self.shared.revision.load(Ordering::Acquire),
            self.snapshot(),
        )
    }

    pub fn read<R>(&self, f: impl FnOnce(&BrowserState) -> R) -> R {
        f(&self.snapshot())
    }

    pub fn revision(&self) -> u64 {
        self.shared.revision.load(Ordering::Acquire)
    }

    pub fn subscribe(
        &self,
        interest: Interest,
        listener: impl Fn(&Update) + Send + Sync + 'static,
    ) -> Subscription {
        let mut listeners = self.shared.listeners.write();
        listeners.next += 1;
        let id = listeners.next;
        listeners.entries.push((id, interest, Arc::new(listener)));
        Subscription {
            shared: Arc::downgrade(&self.shared),
            id,
        }
    }

    pub fn on_commit(&self, hook: impl Fn(&BrowserState) + Send + Sync + 'static) {
        let hook: CommitHook = Arc::new(hook);
        let _commit = self.shared.committing.write();
        hook(&self.snapshot());
        self.shared.commit_hooks.write().push(hook);
    }

    pub fn carry_with_each_update(
        &self,
        stamp: impl Fn() -> UpdateStamp + Send + Sync + 'static,
        deliver: impl Fn(&UpdateStamp, &mut dyn FnMut()) + Send + Sync + 'static,
    ) {
        *self.shared.carry.write() = Some((Arc::new(stamp), Arc::new(deliver)));
    }

    fn stamp_now(&self) -> UpdateStamp {
        let hook = self
            .shared
            .carry
            .read()
            .as_ref()
            .map(|(stamp, _)| Arc::clone(stamp));
        hook.and_then(|stamp| stamp())
    }

    fn note_pin_inputs(&self, before: &BrowserState, next: &BrowserState) {
        if !Arc::ptr_eq(&before.windows, &next.windows)
            || !Arc::ptr_eq(&before.tabs, &next.tabs)
            || !Arc::ptr_eq(&before.groups, &next.groups)
            || !Arc::ptr_eq(&before.splits, &next.splits)
            || !Arc::ptr_eq(&before.profiles, &next.profiles)
            || !Arc::ptr_eq(&before.persisted, &next.persisted)
            || !Arc::ptr_eq(&before.settings, &next.settings)
            || !Arc::ptr_eq(&before.history, &next.history)
        {
            self.shared.pin_revision.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn publish(&self, next: &Arc<BrowserState>) {
        for hook in self.shared.commit_hooks.read().iter() {
            hook(next);
        }
        self.shared.state.store(Arc::clone(next));
    }

    pub fn dispatch(&self, action: Action) -> Result<Outcome, ActionError> {
        self.dispatch_at(action, (self.clock)())
    }

    pub fn dispatch_at(&self, action: Action, now: Millis) -> Result<Outcome, ActionError> {
        self.dispatch_at_if(action, now, |_| true)
            .map(|outcome| outcome.unwrap_or_default())
    }

    pub fn dispatch_if(
        &self,
        action: Action,
        commits: impl FnOnce(&BrowserState) -> bool,
    ) -> Result<Option<Outcome>, ActionError> {
        self.dispatch_at_if(action, (self.clock)(), commits)
    }

    fn dispatch_at_if(
        &self,
        action: Action,
        now: Millis,
        commits: impl FnOnce(&BrowserState) -> bool,
    ) -> Result<Option<Outcome>, ActionError> {
        self.commit_if(commits, |state, ids| state.reduce(action, now, ids))
    }

    pub fn dispatch_batch(&self, actions: Vec<Action>) -> Result<Outcome, ActionError> {
        self.dispatch_batch_with(|tx| {
            for action in actions {
                tx.run_batch_action(action)?;
            }
            Ok(())
        })
    }

    pub fn dispatch_batch_with(
        &self,
        build: impl FnOnce(&mut crate::actions::Tx<'_>) -> Result<(), ActionError>,
    ) -> Result<Outcome, ActionError> {
        let now = (self.clock)();
        self.commit_if(|_| true, |state, ids| state.reduce_batch(build, now, ids))
            .map(|outcome| outcome.expect("unconditional batch"))
    }

    fn commit_if(
        &self,
        commits: impl FnOnce(&BrowserState) -> bool,
        reduce: impl FnOnce(&BrowserState, &IdGen) -> Result<(BrowserState, Outcome), ActionError>,
    ) -> Result<Option<Outcome>, ActionError> {
        let stamp = self.stamp_now();
        let outcome = {
            let _commit = self.shared.committing.write();
            let state = self.snapshot();
            if !self.admits() {
                return Err(ActionError::Invalid(
                    "the session is closed: the app is quitting",
                ));
            }
            if !commits(&state) {
                return Ok(None);
            }
            let (next, outcome) = reduce(&state, &self.shared.ids)?;
            if outcome.changes.is_empty() {
                return Ok(Some(outcome));
            }
            let next = Arc::new(next);
            self.note_pin_inputs(&state, &next);
            self.publish(&next);
            self.schedule_save(&outcome.changes);
            let revision = self.shared.revision.fetch_add(1, Ordering::AcqRel) + 1;
            self.shared.pending.lock().push_back(Update {
                revision,
                changes: Arc::new(outcome.changes.clone()),
                state: next,
                stamp,
            });
            outcome
        };
        self.deliver();
        Ok(Some(outcome))
    }

    pub fn replace_settled(&self, state: BrowserState) {
        let stamp = self.stamp_now();
        let now = (self.clock)();
        {
            let _commit = self.shared.committing.write();
            let current = self.snapshot();
            if !self.admits() {
                return;
            }
            let next = state.settled_after(&current, now, &self.shared.ids);
            self.install(&current, next, stamp);
        }
        self.deliver();
    }

    pub fn replace_settled_if_current(
        &self,
        base: &Arc<BrowserState>,
        state: BrowserState,
    ) -> Result<(), Mismatch> {
        let stamp = self.stamp_now();
        let now = (self.clock)();
        {
            let _commit = self.shared.committing.write();
            let current = self.snapshot();
            if !Arc::ptr_eq(&current, base) || !self.admits() {
                return Err(Mismatch);
            }
            let next = state.settled_after(base, now, &self.shared.ids);
            self.install(&current, next, stamp);
        }
        self.deliver();
        Ok(())
    }

    pub fn replace(&self, state: BrowserState) {
        let stamp = self.stamp_now();
        {
            let _commit = self.shared.committing.write();
            let current = self.snapshot();
            if !self.admits() {
                return;
            }
            self.install(&current, state, stamp);
        }
        self.deliver();
    }

    pub fn replace_bookmarks_if_current(
        &self,
        engine: &str,
        expected: Option<&Arc<crate::bookmarks::BookmarkTree>>,
        tree: Arc<crate::bookmarks::BookmarkTree>,
    ) -> ReplaceBookmarksOutcome {
        let stamp = self.stamp_now();
        {
            let _commit = self.shared.committing.write();
            let current = self.snapshot();
            if !self.admits() {
                return ReplaceBookmarksOutcome::Shutdown;
            }
            let has_profile = current
                .profile_order
                .iter()
                .any(|p| !p.is_incognito() && current.engine_profile(p) == engine);
            if !has_profile {
                return ReplaceBookmarksOutcome::MissingProfile;
            }
            let same = match (current.bookmarks.get(engine), expected) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            };
            if !same {
                return ReplaceBookmarksOutcome::Stale;
            }
            let mut next = (*current).clone();
            Arc::make_mut(&mut next.bookmarks).insert(engine.to_owned(), tree);
            self.publish_library(&current, next, Topics::BOOKMARKS, stamp);
        }
        self.deliver();
        ReplaceBookmarksOutcome::Applied
    }

    pub fn replace_history_if_current(
        &self,
        profile: &crate::ProfileId,
        engine: &str,
        expected: Option<&Arc<crate::history::History>>,
        history: Arc<crate::history::History>,
    ) -> ReplaceLibraryOutcome {
        let stamp = self.stamp_now();
        {
            let _commit = self.shared.committing.write();
            let current = self.snapshot();
            if !self.admits() {
                return ReplaceLibraryOutcome::Shutdown;
            }
            if profile.is_incognito()
                || !current.profiles.contains_key(profile)
                || current.engine_profile(profile) != engine
            {
                return ReplaceLibraryOutcome::MissingProfile;
            }
            match (current.history.get(engine), expected) {
                (Some(a), Some(b)) if Arc::ptr_eq(a, b) => {}
                (None, None) => {}
                _ => return ReplaceLibraryOutcome::Stale,
            }
            let mut next = (*current).clone();
            Arc::make_mut(&mut next.history).insert(engine.to_owned(), history);
            self.publish_library(&current, next, Topics::HISTORY, stamp);
        }
        self.deliver();
        ReplaceLibraryOutcome::Applied
    }

    fn publish_library(
        &self,
        current: &BrowserState,
        next: BrowserState,
        topics: Topics,
        stamp: UpdateStamp,
    ) {
        self.note_pin_inputs(current, &next);
        let next = Arc::new(next);
        self.publish(&next);
        let changes = ChangeSet {
            topics,
            cosmetic_only: topics == Topics::HISTORY,
            ..ChangeSet::default()
        };
        self.schedule_save(&changes);
        let revision = self.shared.revision.fetch_add(1, Ordering::AcqRel) + 1;
        self.shared.pending.lock().push_back(Update {
            revision,
            changes: Arc::new(changes),
            state: next,
            stamp,
        });
    }

    fn install(&self, current: &BrowserState, mut state: BrowserState, stamp: UpdateStamp) {
        let cast_windows: std::collections::HashSet<_> = current
            .windows
            .iter()
            .chain(state.windows.iter())
            .filter(|(_, window)| {
                matches!(
                    window.chrome.popover,
                    Some(crate::windows::Popover::Cast(..))
                )
            })
            .map(|(id, _)| id.clone())
            .collect();
        let mut changes = ChangeSet {
            topics: Topics::ALL,
            cosmetic_only: false,
            ..ChangeSet::default()
        };
        crate::actions::settle_cast_popovers(
            current,
            &mut state,
            &cast_windows,
            &mut changes.closed_cast_dialogs,
        );
        self.note_pin_inputs(current, &state);
        let next = Arc::new(state);
        self.publish(&next);
        self.mark_dirty(
            Dirty {
                session: true,
                downloads: true,
                bookmarks: true,
                air_traffic: true,
                typed_redirects: true,
            },
            SAVE_DELAY,
        );
        let revision = self.shared.revision.fetch_add(1, Ordering::AcqRel) + 1;
        self.shared.pending.lock().push_back(Update {
            revision,
            changes: Arc::new(changes),
            state: next,
            stamp,
        });
    }

    fn schedule_save(&self, changes: &ChangeSet) {
        let dirty = Dirty::of(changes);
        self.shared.count_download_progress(changes);
        let delay = if dirty.session
            && changes.cosmetic_only
            && !dirty.downloads
            && !dirty.bookmarks
            && !dirty.air_traffic
            && !dirty.typed_redirects
        {
            COSMETIC_SAVE_DELAY
        } else {
            SAVE_DELAY
        };
        self.mark_dirty(dirty, delay);
    }

    fn admits(&self) -> bool {
        !self.shared.persists || !self.shared.queue.lock().closed
    }

    fn mark_dirty(&self, dirty: Dirty, delay: Duration) {
        if !self.shared.persists || !dirty.any() {
            return;
        }
        let mut queue = self.shared.queue.lock();
        if queue.closed {
            return;
        }
        queue.dirty = queue.dirty.union(dirty);
        let due = Instant::now() + delay;
        queue.due = Some(queue.due.map_or(due, |d| d.min(due)));
        drop(queue);
        self.shared.wake.notify_one();
    }

    fn deliver(&self) {
        let shared = &self.shared;
        loop {
            let Some(guard) = shared.delivering.try_lock() else {
                return;
            };
            loop {
                let next = shared.pending.lock().pop_front();
                let Some(update) = next else { break };
                let listeners: Vec<Listener> = shared
                    .listeners
                    .read()
                    .entries
                    .iter()
                    .filter(|(_, interest, _)| interest.wants(&update.changes))
                    .map(|(_, _, l)| Arc::clone(l))
                    .collect();
                let deliver = shared
                    .carry
                    .read()
                    .as_ref()
                    .map(|(_, deliver)| Arc::clone(deliver));
                for listener in listeners {
                    let mut run = || {
                        let _ = catch_unwind(AssertUnwindSafe(|| listener(&update)));
                    };
                    match &deliver {
                        Some(deliver) => deliver(&update.stamp, &mut run),
                        None => run(),
                    }
                }
            }
            drop(guard);
            if shared.pending.lock().is_empty() {
                return;
            }
        }
    }

    pub fn has_unsaved_changes(&self) -> bool {
        let queue = self.shared.queue.lock();
        self.shared.persists && (queue.dirty.any() || queue.saving)
    }

    pub fn saves(&self) -> u64 {
        self.shared.queue.lock().saves
    }

    pub fn session_writes(&self) -> u64 {
        self.shared.queue.lock().session_writes
    }

    pub fn download_history_writes(&self) -> DownloadHistoryWrites {
        self.shared.queue.lock().download_history
    }

    pub fn pin_backup_stats(&self) -> PinBackupStats {
        self.shared.queue.lock().pin_backups
    }

    pub fn last_save_error(&self) -> Option<String> {
        self.shared.last_error.lock().clone()
    }

    pub fn hold_saves(&self) {
        self.shared.queue.lock().held = true;
    }

    pub fn release_saves(&self) {
        let mut queue = self.shared.queue.lock();
        queue.held = false;
        drop(queue);
        self.shared.wake.notify_all();
    }

    pub fn abandon_unsaved(&self, wait: Duration) -> bool {
        let deadline = Instant::now() + wait;
        let mut queue = self.shared.queue.lock();
        queue.abandoned = true;
        queue.dirty = Dirty::default();
        queue.due = None;
        self.shared.wake.notify_all();
        let mut settled = true;
        while queue.saving {
            if self
                .shared
                .saved
                .wait_until(&mut queue, deadline)
                .timed_out()
            {
                settled = false;
                break;
            }
        }
        drop(queue);
        let fenced =
            self.shared.fence.as_ref().is_none_or(|fence| {
                fence.close(deadline.saturating_duration_since(Instant::now()))
            });
        settled && fenced
    }

    pub fn shutdown_by(&self, deadline: Instant) -> bool {
        let saved = self.save_and_close_by(deadline);
        self.close_files_by(deadline) && saved.succeeded
    }

    pub fn save_and_close_by(&self, deadline: Instant) -> crate::settled::Settled {
        let commit = self.shared.committing.write();
        let mut queue = self.shared.queue.lock();
        queue.closed = true;
        drop(commit);
        if self.persister.is_none() {
            return crate::settled::Settled::DONE;
        }
        self.shared.begin_shutdown(&mut queue);
        self.shared.wake.notify_all();
        while !queue.stopped {
            if self
                .shared
                .saved
                .wait_until(&mut queue, deadline)
                .timed_out()
            {
                break;
            }
        }
        let finished = queue.stopped && !queue.saving;
        let saved = !queue.abandoned && !queue.dirty.any();
        drop(queue);
        crate::settled::Settled::of(finished, saved && self.shared.last_error.lock().is_none())
    }

    pub fn close_files_by(&self, deadline: Instant) -> bool {
        self.shared
            .fence
            .as_ref()
            .is_none_or(|fence| fence.close(deadline.saturating_duration_since(Instant::now())))
    }

    pub fn is_shut_down(&self) -> bool {
        self.shared.queue.lock().closed
    }

    pub fn flush_soon(&self) {
        let mut queue = self.shared.queue.lock();
        if queue.closed || queue.stopped || !queue.dirty.any() {
            return;
        }
        queue.flush_requested += 1;
        drop(queue);
        self.shared.wake.notify_one();
    }

    pub fn write_fenced<T>(
        &self,
        write: impl FnOnce() -> std::io::Result<T>,
    ) -> std::io::Result<T> {
        match &self.shared.fence {
            Some(fence) => fence.commit(write).map_err(|problem| match problem {
                crate::persistence::PersistError::Io(problem) => problem,
                other => {
                    std::io::Error::new(std::io::ErrorKind::PermissionDenied, other.to_string())
                }
            }),
            None => write(),
        }
    }

    pub fn files_fenced(&self) -> bool {
        self.shared
            .fence
            .as_ref()
            .is_some_and(|fence| fence.is_closed())
    }
}

impl Drop for BrowserStore {
    fn drop(&mut self) {
        let Some(persister) = self.persister.take() else {
            return;
        };
        self.shared.begin_shutdown(&mut self.shared.queue.lock());
        self.shared.wake.notify_one();
        let _ = persister.join();
    }
}

struct SaveOutcome {
    failed: Dirty,
    error: Option<String>,
    downloads_written: Option<usize>,
    pin_backup: PinBackupOutcome,
    pin_backup_failed: bool,
    session_written: bool,
}

mod download_progress;
mod flush;
mod save;
use save::save_dirty;

fn persist_loop(shared: &Shared, files: SessionFiles, pin_guard: PinGuard) {
    let ended = catch_unwind(AssertUnwindSafe(|| {
        save_until_shutdown(shared, files, pin_guard)
    }));
    let mut queue = shared.queue.lock();
    queue.stopped = true;
    queue.saving = false;
    queue.flush_done = queue.flush_requested;
    drop(queue);
    if ended.is_err() {
        *shared.last_error.lock() = Some("the save thread stopped".to_owned());
    }
    shared.saved.notify_all();
}

fn save_until_shutdown(shared: &Shared, mut files: SessionFiles, mut pin_guard: PinGuard) {
    let dir = files.dir().clone();
    loop {
        let (dirty, ticket, stopping) = {
            let mut queue = shared.queue.lock();
            loop {
                if queue.abandoned || (queue.held && queue.shutdown) {
                    return;
                }
                if queue.held {
                    shared.wake.wait(&mut queue);
                    continue;
                }
                let flushing = queue.flush_requested > queue.flush_done;
                if queue.shutdown || flushing {
                    break;
                }
                match queue.due {
                    Some(due) if Instant::now() >= due => break,
                    Some(due) => {
                        shared.wake.wait_until(&mut queue, due);
                    }
                    None => shared.wake.wait(&mut queue),
                }
            }
            queue.due = None;
            queue.saving = queue.dirty.any();
            (
                std::mem::take(&mut queue.dirty),
                queue.flush_requested,
                queue.shutdown,
            )
        };
        let (outcome, progress) = if dirty.any() {
            let (state, revision, progress) = {
                let _commit = shared.committing.read();
                (
                    shared.state.load_full(),
                    shared.pin_revision.load(Ordering::Relaxed),
                    shared.download_progress(),
                )
            };
            let saved = catch_unwind(AssertUnwindSafe(|| {
                let _span = ardia_profile::span(ardia_profile::Span::SessionSave);
                save_dirty(
                    &dir,
                    &mut files,
                    &mut pin_guard,
                    Some(revision),
                    &state,
                    dirty,
                    now_ms(),
                )
            }));
            let outcome = saved.unwrap_or_else(|_| SaveOutcome {
                failed: dirty,
                error: Some("saving panicked".to_owned()),
                downloads_written: None,
                pin_backup: PinBackupOutcome::None,
                pin_backup_failed: false,
                session_written: false,
            });
            *shared.last_error.lock() = outcome.error.clone();
            (outcome, progress)
        } else {
            let outcome = SaveOutcome {
                failed: Dirty::default(),
                error: None,
                downloads_written: None,
                pin_backup: PinBackupOutcome::None,
                pin_backup_failed: false,
                session_written: false,
            };
            (outcome, 0)
        };
        let mut queue = shared.queue.lock();
        queue.saving = false;
        if dirty.downloads && !outcome.failed.downloads {
            queue.download_progress_saved = progress;
        }
        if let Some(bytes) = outcome.downloads_written {
            queue.download_history.writes += 1;
            queue.download_history.bytes += bytes as u64;
        }
        match outcome.pin_backup {
            PinBackupOutcome::None => {}
            PinBackupOutcome::BackedUp { pins, beside } => {
                queue.pin_backups.backups += 1;
                queue.pin_backups.pins_backed_up =
                    queue.pin_backups.pins_backed_up.saturating_add(pins);
                if beside {
                    queue.pin_backups.beside += 1;
                }
            }
        }
        if outcome.pin_backup_failed {
            queue.pin_backups.failures += 1;
        }
        if dirty.any() {
            queue.saves += 1;
        }
        if outcome.session_written {
            queue.session_writes += 1;
        }
        queue.flush_done = queue.flush_done.max(ticket);
        if outcome.failed.any() {
            queue.dirty = queue.dirty.union(outcome.failed);
            if !stopping {
                let retry = Instant::now() + RETRY_DELAY;
                queue.due = Some(queue.due.map_or(retry, |d| d.min(retry)));
            }
        } else {
            queue.flush_succeeded = queue.flush_succeeded.max(ticket);
        }
        let finished = stopping && (!queue.dirty.any() || outcome.failed.any());
        drop(queue);
        shared.saved.notify_all();
        if finished {
            return;
        }
    }
}

#[cfg(test)]
mod fence_tests {
    use super::*;
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::{OnceLock, mpsc};

    use crate::actions::{Action, NewTab};
    use crate::persistence::session::{LoadOptions, SESSION};
    use crate::windows::WindowKind;

    type PauseGate = (mpsc::Sender<()>, mpsc::Receiver<()>);

    fn daily_backup_pauses() -> &'static Mutex<HashMap<PathBuf, PauseGate>> {
        static PAUSES: OnceLock<Mutex<HashMap<PathBuf, PauseGate>>> = OnceLock::new();
        PAUSES.get_or_init(|| Mutex::new(HashMap::new()))
    }

    pub(super) fn pause_before_daily_backup(dir: &Path) {
        let key = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        let gate = daily_backup_pauses().lock().remove(&key);
        if let Some((reached_tx, resume_rx)) = gate {
            let _ = reached_tx.send(());
            let _ = resume_rx.recv_timeout(Duration::from_secs(10));
        }
    }

    fn pause_next_daily_backup_in(dir: &Path) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
        let key = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        let (reached_tx, reached_rx) = mpsc::channel();
        let (resume_tx, resume_rx) = mpsc::channel();
        daily_backup_pauses()
            .lock()
            .insert(key, (reached_tx, resume_rx));
        (reached_rx, resume_tx)
    }

    #[test]
    fn only_published_history_invalidates_pin_recovery() {
        let state =
            BrowserState::from_session(session::SessionData::fresh(LoadOptions::default()), 1);
        let profile = state.profile_order[0].clone();
        let engine = state.engine_profile(&profile);
        let store = BrowserStore::in_memory(state, IdGen::with_launch("history-pins"));
        let revision = || store.shared.pin_revision.load(Ordering::Relaxed);
        let before = revision();
        let mut history = crate::history::History::default();
        history.record_visit("https://pin.example/", "Home", None, 42);
        let replace =
            || store.replace_history_if_current(&profile, &engine, None, Arc::new(history.clone()));
        assert_eq!(replace(), ReplaceLibraryOutcome::Applied);
        assert_eq!(revision(), before + 1);
        assert_eq!(replace(), ReplaceLibraryOutcome::Stale);
        assert_eq!(revision(), before + 1);
    }

    #[test]
    fn a_save_still_writing_when_the_store_is_abandoned_never_lands() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) =
            BrowserStore::open(DataDir::new(dir.path()), LoadOptions::default()).unwrap();
        let window = store
            .dispatch(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: None,
                frame: None,
            })
            .unwrap()
            .window
            .unwrap();
        assert!(store.flush(Duration::from_secs(5)));
        let saved = std::fs::read(dir.path().join(SESSION)).unwrap();
        let (reached_rx, resume_tx) = crate::persistence::pause_next_rename_in(dir.path());
        store
            .dispatch(Action::NewTab {
                window,
                tab: NewTab {
                    url: Some("https://written-too-late.example/".into()),
                    ..NewTab::default()
                },
            })
            .unwrap();
        let store = Arc::new(store);
        let flusher = Arc::clone(&store);
        let flushing = std::thread::spawn(move || flusher.flush(Duration::from_secs(10)));
        reached_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the save reached its rename");
        assert!(
            !store.abandon_unsaved(Duration::from_millis(100)),
            "the save is still running at the deadline"
        );
        assert!(
            store.files_fenced(),
            "the folder is closed to writes even so"
        );
        resume_tx.send(()).unwrap();
        let _ = flushing.join();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(
            std::fs::read(dir.path().join(SESSION)).unwrap(),
            saved,
            "the slow save's write landed after the store was abandoned"
        );
    }

    #[test]
    fn daily_backup_failure_after_session_rename_still_commits_pin_guard_baseline() {
        let dir = tempfile::tempdir().unwrap();
        let data = DataDir::new(dir.path());
        let now = 1_795_000_000_000;
        let ids = IdGen::with_launch("dg");
        let initial = BrowserState::from_session(
            crate::persistence::session::SessionData::fresh(LoadOptions::default()),
            now,
        );
        let (initial, out) = initial
            .reduce(
                Action::OpenWindow {
                    kind: WindowKind::Main,
                    profile: None,
                    url: Some("https://first.example/".into()),
                    frame: None,
                },
                now,
                &ids,
            )
            .unwrap();
        let win = out.window.unwrap();
        let tab = initial.windows[&win].tab_ids[0].clone();
        let initial = Arc::new(initial);
        let mut files = SessionFiles::new(data.clone(), SESSION.to_owned());
        let mut guard = PinGuard::new(Arc::clone(&initial));
        files.write_session(&initial.session_json(), now).unwrap();

        let (pinned, _) = initial
            .reduce(
                Action::SetPin {
                    tab: tab.clone(),
                    pin: Some(crate::model::TabPin::TILE),
                },
                now + 1,
                &ids,
            )
            .unwrap();
        let pinned = Arc::new(pinned);
        let dirty = Dirty {
            session: true,
            ..Dirty::default()
        };
        let (reached_rx, resume_tx) = pause_next_daily_backup_in(dir.path());
        let fence = Arc::clone(data.fence());
        let pinned_for_first = Arc::clone(&pinned);
        let handle = std::thread::spawn(move || {
            let first = save_dirty(
                &data,
                &mut files,
                &mut guard,
                None,
                &pinned_for_first,
                dirty,
                now + 1,
            );
            (first, guard)
        });
        reached_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("write_session completed before daily backup");
        assert!(fence.close(Duration::from_secs(5)));
        resume_tx.send(()).unwrap();
        let (first, mut guard) = handle.join().unwrap();
        assert!(
            first.failed.session,
            "daily backup fails when the write fence closes right after session.json renames"
        );
        let fresh_data = DataDir::new(dir.path());
        let mut fresh_files = SessionFiles::new(fresh_data.clone(), SESSION.to_owned());
        let (unpinned, _) = pinned
            .reduce(Action::SetPin { tab, pin: None }, now + 2, &ids)
            .unwrap();
        let second = save_dirty(
            &fresh_data,
            &mut fresh_files,
            &mut guard,
            None,
            &Arc::new(unpinned),
            dirty,
            now + 2,
        );
        assert!(!second.failed.session);
        assert!(matches!(
            second.pin_backup,
            PinBackupOutcome::BackedUp { pins: 1, .. }
        ));
        assert_eq!(documents::load_pin_backups(&fresh_data).len(), 1);
    }

    #[test]
    fn pin_backup_failure_holds_a_writable_session_file() {
        let dir = tempfile::tempdir().unwrap();
        let data = DataDir::new(dir.path());
        let now = 1_795_000_000_000;
        let ids = IdGen::with_launch("pb");
        let state = BrowserState::from_session(
            crate::persistence::session::SessionData::fresh(LoadOptions::default()),
            now,
        );
        let (state, out) = state
            .reduce(
                Action::OpenWindow {
                    kind: WindowKind::Main,
                    profile: None,
                    url: Some("https://keep.example/".into()),
                    frame: None,
                },
                now,
                &ids,
            )
            .unwrap();
        let win = out.window.unwrap();
        let tab = state.windows[&win].tab_ids[0].clone();
        let (pinned, _) = state
            .reduce(
                Action::SetPin {
                    tab: tab.clone(),
                    pin: Some(crate::model::TabPin::TILE),
                },
                now,
                &ids,
            )
            .unwrap();
        let pinned = Arc::new(pinned);
        let mut files = SessionFiles::new(data.clone(), SESSION.to_owned());
        files.write_session(&pinned.session_json(), now).unwrap();
        let before = std::fs::read(dir.path().join(SESSION)).unwrap();

        data.write_atomic(documents::PINS_BACKUP, b"{ corrupt")
            .unwrap();
        let fail_now = 1_795_000_099_999;
        for seq in 1..=256 {
            let _ = std::fs::write(
                dir.path()
                    .join(format!("pins-backup-{fail_now}-{seq}.json")),
                b"occupied",
            );
        }
        let mut guard = PinGuard::new(Arc::clone(&pinned));
        let (dropped, _) = pinned
            .reduce(Action::SetPin { tab, pin: None }, fail_now, &ids)
            .unwrap();
        let outcome = save_dirty(
            &data,
            &mut files,
            &mut guard,
            None,
            &Arc::new(dropped),
            Dirty {
                session: true,
                ..Dirty::default()
            },
            fail_now,
        );
        assert!(outcome.pin_backup_failed);
        assert!(outcome.failed.session);
        assert_eq!(
            std::fs::read(dir.path().join(SESSION)).unwrap(),
            before,
            "session.json is never overwritten when the pin backup fails even though session.json is writable"
        );
    }

    #[test]
    fn parallel_load_state_matches_sequential_loads_and_preserves_refusals() {
        let dir = tempfile::tempdir().unwrap();
        let data = DataDir::new(dir.path());
        let now = 1_795_000_000_000;
        let ids = IdGen::with_launch("pl");
        let state = BrowserState::from_session(
            crate::persistence::session::SessionData::fresh(LoadOptions::default()),
            now,
        );
        let (state, _) = state
            .reduce(
                Action::OpenWindow {
                    kind: WindowKind::Main,
                    profile: None,
                    url: Some("https://parallel.example/".into()),
                    frame: None,
                },
                now,
                &ids,
            )
            .unwrap();
        let mut files = SessionFiles::new(data.clone(), SESSION.to_owned());
        files.write_session(&state.session_json(), now).unwrap();

        data.write_atomic(
            documents::DOWNLOADS,
            serde_json::to_vec(&serde_json::json!({
                "version": documents::DOWNLOADS_VERSION,
                "downloads": [
                    {
                        "id": "d1",
                        "url": "https://dl.example/ok.bin",
                        "filename": "ok.bin",
                        "path": "/tmp/ok.bin",
                        "state": "finished",
                        "received": 128,
                        "total": 128
                    },
                    { "id": "", "url": 42 }
                ]
            }))
            .unwrap()
            .as_slice(),
        )
        .unwrap();
        data.write_atomic(
            crate::air_traffic::DOCUMENT,
            serde_json::to_vec(&serde_json::json!({
                "version": crate::air_traffic::VERSION,
                "rules": [
                    {
                        "id": "r1",
                        "match": { "host": "work.example" },
                        "target": { "profileId": "default" }
                    }
                ]
            }))
            .unwrap()
            .as_slice(),
        )
        .unwrap();
        data.write_atomic(
            crate::omnibox::typed_redirects::DOCUMENT,
            serde_json::to_vec(&serde_json::json!({
                "version": crate::omnibox::typed_redirects::VERSION,
                "entries": [
                    {
                        "typed": "gh",
                        "url": "https://github.com/",
                        "count": 3,
                        "lastUsedAt": now
                    }
                ]
            }))
            .unwrap()
            .as_slice(),
        )
        .unwrap();
        data.write_atomic(
            documents::BOOKMARKS_CACHE,
            serde_json::to_vec(&serde_json::json!({
                "version": documents::BOOKMARKS_CACHE_VERSION,
                "trees": {
                    "default": [
                        {
                            "id": "bm-1",
                            "parentId": "root",
                            "title": "Docs",
                            "url": "https://docs.example/",
                            "order": 0
                        }
                    ]
                }
            }))
            .unwrap()
            .as_slice(),
        )
        .unwrap();

        let (loaded, report, loaded_files) = load_state(&data, LoadOptions::default(), now);
        let seq = session::load(&data, LoadOptions::default(), now, |d| {
            BrowserState::hydrate(d, now)
        });
        let (seq_downloads, seq_refused) = documents::load_downloads(&data);
        let seq_air_traffic = documents::load_air_traffic(&data);
        let seq_redirects = documents::load_typed_redirects(&data);
        let seq_bookmarks: indexmap::IndexMap<_, _> = documents::load_bookmarks(&data, now)
            .into_iter()
            .map(|(k, t)| (k, Arc::new(t)))
            .collect();

        assert_eq!(report, seq.report);
        assert_eq!(loaded.windows, seq.value.windows);
        assert_eq!(loaded.tabs, seq.value.tabs);
        assert_eq!(*loaded.downloads, seq_downloads);
        assert_eq!(*loaded.air_traffic, seq_air_traffic);
        assert_eq!(*loaded.typed_redirects, seq_redirects);
        assert_eq!(*loaded.bookmarks, seq_bookmarks);
        assert!(seq_refused);
        assert_eq!(loaded_files.downloads_aside, seq_refused);
    }

    #[test]
    fn flush_returns_false_after_abandon_and_closed_fence_blocks_aside_and_remove() {
        let dir = tempfile::tempdir().unwrap();
        let data = DataDir::new(dir.path());
        data.write_atomic(SESSION, b"{\"version\":11}").unwrap();
        let (store, _) =
            BrowserStore::open(DataDir::new(dir.path()), LoadOptions::default()).unwrap();
        let window = store
            .dispatch(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: None,
                frame: None,
            })
            .unwrap()
            .window
            .unwrap();
        store
            .dispatch(Action::NewTab {
                window,
                tab: NewTab {
                    url: Some("https://example.com".into()),
                    ..NewTab::default()
                },
            })
            .unwrap();
        assert!(store.abandon_unsaved(Duration::from_secs(2)));
        assert!(!store.flush(Duration::from_secs(1)));
        let settled = store.save_and_close_by(Instant::now() + Duration::from_secs(1));
        assert!(settled.finished);
        assert!(!settled.succeeded);

        let fenced = DataDir::new(dir.path());
        assert!(fenced.fence().close(Duration::from_secs(1)));
        assert!(fenced.keep_aside(SESSION, 1_795_656_501_578).is_err());
        assert!(fenced.remove(SESSION).is_err());
    }

    #[test]
    fn failed_save_leaves_flush_false_and_joins_multiple_errors() {
        let dir = tempfile::tempdir().unwrap();
        let data = DataDir::new(dir.path());
        data.write_atomic(SESSION, b"{\"version\":11}").unwrap();
        let (store, _) =
            BrowserStore::open(DataDir::new(dir.path()), LoadOptions::default()).unwrap();
        let window = store
            .dispatch(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: None,
                frame: None,
            })
            .unwrap()
            .window
            .unwrap();
        store
            .dispatch(Action::NewTab {
                window,
                tab: NewTab {
                    url: Some("https://example.com".into()),
                    ..NewTab::default()
                },
            })
            .unwrap();
        assert!(store.close_files_by(Instant::now() + Duration::from_secs(1)));
        assert!(!store.flush(Duration::from_secs(1)));
        let settled = store.save_and_close_by(Instant::now() + Duration::from_secs(1));
        assert!(settled.finished);
        assert!(!settled.succeeded);

        let state = store.snapshot();
        let mut files = SessionFiles::new(data.clone(), SESSION.to_owned());
        let mut pin_guard = PinGuard::new(Arc::clone(&state));
        assert!(data.fence().close(Duration::from_secs(1)));
        let outcome = save_dirty(
            &data,
            &mut files,
            &mut pin_guard,
            None,
            &state,
            Dirty {
                session: true,
                downloads: true,
                bookmarks: false,
                air_traffic: false,
                typed_redirects: false,
            },
            1_795_656_501_578,
        );
        let message = outcome.error.expect("joined error");
        assert!(message.contains("session:"), "{message}");
        assert!(message.contains("downloads:"), "{message}");
        assert!(message.contains("; "), "{message}");
    }
}

#[cfg(test)]
mod try_snapshot_tests {
    use super::*;
    use crate::persistence::session::{LoadOptions, SessionData};

    #[test]
    fn a_held_writer_makes_try_snapshot_for_give_up_after_its_wait() {
        let store = BrowserStore::in_memory(
            BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 1),
            IdGen::with_launch("try-snapshot"),
        );
        let wait = Duration::ZERO;
        assert!(store.try_snapshot_for(wait).is_some());
        let writing = store.shared.committing.write();
        assert!(store.try_snapshot_for(wait).is_none());
        drop(writing);
        assert!(store.try_snapshot_for(wait).is_some());
    }
}
