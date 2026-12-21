use super::OnChange;
use super::paths::{
    ITEM_XATTR_MOD, ROOT_CHANGED, Root, hit_paths, hits, path_is_below, reported_paths,
};
use super::streams::WatchMode;
use notify::event::{AccessKind, AccessMode, ModifyKind};
use notify::{EventKind, RecursiveMode, Watcher};
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::{Arc, Weak, mpsc};

#[path = "backoff.rs"]
mod backoff;
#[path = "content.rs"]
mod content;
#[cfg_attr(windows, path = "windows.rs")]
#[cfg_attr(not(windows), path = "linux.rs")]
mod platform;

const FLUSH_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

struct State {
    watcher: Option<notify::RecommendedWatcher>,
    #[cfg(not(windows))]
    ancestors: Option<platform::Ancestors>,
    streams: Vec<PathBuf>,
    gaps: usize,
    roots: Vec<Root>,
    backoff: backoff::Backoff,
}

impl State {
    fn covered(&self) -> bool {
        #[cfg(not(windows))]
        {
            if self.ancestors.as_ref().is_some_and(|relay| !relay.live()) {
                return false;
            }
        }
        self.gaps == 0
    }
}

enum Delivery {
    Changes {
        hits: Vec<PathBuf>,
        refresh: bool,
        reopen: bool,
        rescan: bool,
    },
    DeadlineChanged,
    Flush(mpsc::SyncSender<()>),
}

fn recheck() -> crate::counted::Counted<Delivery> {
    crate::counted::Counted::new(Delivery::Changes {
        hits: Vec::new(),
        refresh: true,
        reopen: false,
        rescan: false,
    })
}

type Deliveries = mpsc::Sender<crate::counted::Counted<Delivery>>;

struct Shared {
    roots: Mutex<Vec<Root>>,
    state: Mutex<State>,
    deliveries: Mutex<Option<Deliveries>>,
    delivery_alive: Arc<std::sync::atomic::AtomicBool>,
    report_changed_paths: bool,
    seen_content: Mutex<content::SeenContent>,
    clock: crate::clock::Clock,
}

fn deliver(shared: &Shared, delivery: crate::counted::Counted<Delivery>) {
    if let Some(deliveries) = shared.deliveries.lock().as_ref() {
        let _ = deliveries.send(delivery);
    }
}

struct DeliveryAlive(Arc<std::sync::atomic::AtomicBool>);

impl Drop for DeliveryAlive {
    fn drop(&mut self) {
        self.0.store(false, std::sync::atomic::Ordering::Release);
    }
}

pub struct FolderWatcher {
    shared: Arc<Shared>,
}

thread_local! {
    static DELIVERING: std::cell::Cell<*const Shared> =
        const { std::cell::Cell::new(std::ptr::null()) };
}

fn counts(kind: EventKind) -> bool {
    match kind {
        EventKind::Access(AccessKind::Close(AccessMode::Write)) => true,
        EventKind::Access(_) => false,
        _ => true,
    }
}

fn noticed(shared: &Shared, event: notify::Result<notify::Event>) {
    let event = match event {
        Ok(event) => event,
        Err(problem) => {
            log::warn!("[watch] a watched folder reported a problem: {problem}");
            return;
        }
    };
    let rescan = event.need_rescan();
    if !rescan && !counts(event.kind) {
        return;
    }
    let moved = matches!(
        event.kind,
        EventKind::Modify(ModifyKind::Name(_)) | EventKind::Remove(_)
    );
    let flags = match event.kind {
        _ if moved => ROOT_CHANGED,
        EventKind::Modify(ModifyKind::Metadata(_)) => ITEM_XATTR_MOD,
        _ => 0,
    };
    let changed: Vec<_> = event
        .paths
        .into_iter()
        .map(|path| {
            let flags = content_flags(shared, &path, event.kind, flags);
            (path, flags)
        })
        .collect();
    let roots = shared.roots.lock();
    let hit = if rescan {
        roots.iter().map(|root| root.watched.clone()).collect()
    } else if shared.report_changed_paths {
        hit_paths(&roots, &changed)
    } else {
        hits(&roots, &changed)
    };
    let reopen = moved
        && changed.iter().any(|(path, _)| {
            roots
                .iter()
                .any(|root| root.stream == *path || path_is_below(&root.stream, path))
        });
    let refresh = rescan
        || ((moved || matches!(event.kind, EventKind::Create(_)))
            && changed
                .iter()
                .any(|(path, _)| roots.iter().any(|root| root.needs_refresh(path))));
    drop(roots);
    if hit.is_empty() && !refresh {
        return;
    }
    deliver(
        shared,
        crate::counted::Counted::new(Delivery::Changes {
            hits: hit,
            refresh,
            reopen,
            rescan,
        }),
    );
}

fn content_flags(shared: &Shared, path: &std::path::Path, kind: EventKind, flags: u32) -> u32 {
    if !shared.report_changed_paths {
        return flags;
    }
    let mut seen = shared.seen_content.lock();
    if flags & ROOT_CHANGED != 0 {
        seen.forget(path);
        return flags;
    }
    let unchanged = seen.unchanged(path, content::ContentIdentity::of(path));
    match kind {
        EventKind::Modify(ModifyKind::Any) if unchanged => ITEM_XATTR_MOD,
        _ => flags,
    }
}

fn deliver_each(
    on_change: OnChange,
    shared: Weak<Shared>,
    deliveries: mpsc::Receiver<crate::counted::Counted<Delivery>>,
) {
    loop {
        let repair = shared.upgrade().and_then(|shared| {
            let due = shared.state.lock().backoff.repair?;
            Some(due.saturating_duration_since(shared.clock.now()))
        });
        let next = match repair {
            Some(left) if left.is_zero() => Ok(recheck()),
            Some(left) => match deliveries.recv_timeout(left) {
                Err(mpsc::RecvTimeoutError::Timeout) => Ok(recheck()),
                next => next.map_err(drop),
            },
            None => deliveries.recv().map_err(drop),
        };
        let Ok(delivery) = next else { return };
        delivery.run(|delivery| match delivery {
            Delivery::Changes {
                mut hits,
                refresh,
                reopen,
                rescan,
            } => {
                if refresh && let Some(shared) = shared.upgrade() {
                    for appeared in FolderWatcher::refresh(&shared, reopen, rescan) {
                        if !hits.contains(&appeared) {
                            hits.push(appeared);
                        }
                    }
                }
                if !hits.is_empty() {
                    DELIVERING.with(|delivering| {
                        let previous = delivering.replace(shared.as_ptr());
                        on_change(reported_paths(hits));
                        delivering.set(previous);
                    });
                }
            }
            Delivery::DeadlineChanged => {}
            Delivery::Flush(done) => {
                let _ = done.send(());
            }
        });
    }
}

fn recursive_mode(mode: WatchMode) -> RecursiveMode {
    match mode {
        WatchMode::Recursive => RecursiveMode::Recursive,
        WatchMode::NonRecursive => RecursiveMode::NonRecursive,
    }
}

impl FolderWatcher {
    pub fn with_latency(_latency: std::time::Duration, on_change: OnChange) -> FolderWatcher {
        Self::build(false, on_change)
    }

    pub fn with_changed_paths(_latency: std::time::Duration, on_change: OnChange) -> FolderWatcher {
        Self::build(true, on_change)
    }

    pub fn new(on_change: OnChange) -> FolderWatcher {
        Self::build(false, on_change)
    }

    fn build(report_changed_paths: bool, on_change: OnChange) -> FolderWatcher {
        let (sender, receiver) = mpsc::channel();
        let alive = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let shared = Arc::new(Shared {
            roots: Mutex::new(Vec::new()),
            deliveries: Mutex::new(None),
            delivery_alive: Arc::clone(&alive),
            report_changed_paths,
            seen_content: Mutex::new(content::SeenContent::default()),
            clock: crate::clock::Clock::default(),
            state: Mutex::new(State {
                watcher: None,
                #[cfg(not(windows))]
                ancestors: None,
                streams: Vec::new(),
                gaps: 0,
                roots: Vec::new(),
                backoff: Default::default(),
            }),
        });
        let weak = Arc::downgrade(&shared);
        let guard_alive = Arc::clone(&alive);
        let started = crate::counted::thread_under(
            "ardia-folder-watch",
            crate::counted::token(),
            move || {
                let _alive = DeliveryAlive(guard_alive);
                deliver_each(on_change, weak, receiver);
            },
        );
        if let Err(problem) = &started {
            alive.store(false, std::sync::atomic::Ordering::Release);
            log::warn!("[watch] folder changes can't be delivered: {problem}");
        }
        *shared.deliveries.lock() = started.ok().map(|()| sender);
        FolderWatcher { shared }
    }

    fn refresh(shared: &Arc<Shared>, reopen: bool, rescan: bool) -> Vec<PathBuf> {
        let mut state = shared.state.lock();
        let now = shared.clock.now();
        let rebuild = if rescan {
            state.backoff.overflow(now)
        } else {
            state.backoff.repair_due(now)
        };
        let next = state
            .roots
            .iter()
            .map(|root| Root::new(root.watched.clone()))
            .collect();
        if rebuild {
            state.backoff.rebuilt(now);
        }
        let previous = Self::set_roots(shared, &mut state, next, reopen || rebuild);
        previous
            .into_iter()
            .filter(|root| {
                rebuild
                    || (root.stream != root.real
                        && std::fs::symlink_metadata(&root.watched).is_ok())
            })
            .map(|root| root.watched)
            .collect()
    }

    fn stop_streams(state: &mut State) {
        if let Some(watcher) = state.watcher.as_mut() {
            for stream in state.streams.drain(..) {
                let _ = watcher.unwatch(&stream);
            }
        }
        state.streams.clear();
        state.gaps = 0;
        state.watcher = None;
        #[cfg(not(windows))]
        {
            state.ancestors = None;
        }
        state.backoff.repair = None;
    }

    fn restart(shared: &Arc<Shared>, state: &mut State) {
        Self::stop_streams(state);
        if state.roots.is_empty() {
            return;
        }
        let plan = super::streams::watches(&state.roots);
        let weak = Arc::downgrade(shared);
        let noticing = move |event: notify::Result<notify::Event>| {
            if let Some(shared) = weak.upgrade() {
                noticed(&shared, event);
            }
        };
        let start = || notify::recommended_watcher(noticing.clone());
        let mut primary = plan
            .iter()
            .any(|watch| watch.mode == WatchMode::Recursive)
            .then(start);
        #[cfg(not(windows))]
        let plan = {
            let (relay, plan) = platform::Ancestors::watch(plan, noticing.clone());
            state.ancestors = relay;
            plan
        };
        state.gaps = plan.len();
        for watch in plan {
            let watcher = match primary.get_or_insert_with(start) {
                Ok(watcher) => watcher,
                Err(problem) => {
                    log::warn!("[watch] folders can't be watched: {problem}");
                    return;
                }
            };
            match watcher.watch(&watch.path, recursive_mode(watch.mode)) {
                Ok(()) => {
                    state.gaps -= 1;
                    state.streams.push(watch.path);
                }
                Err(problem) => {
                    let denied = matches!(
                        &problem.kind,
                        notify::ErrorKind::Io(e) if e.kind() == std::io::ErrorKind::PermissionDenied
                    );
                    if !watch.is_root && (cfg!(windows) || denied) {
                        state.gaps -= 1;
                    }
                    log::warn!("[watch] a folder can't be watched: {problem}");
                }
            }
        }
        if !state.streams.is_empty() {
            state.watcher = primary.and_then(Result::ok);
        }
        let moved_on = state
            .roots
            .iter()
            .any(|root| root.stream != root.real && Root::new(root.watched.clone()) != *root);
        if moved_on {
            deliver(shared, recheck());
        }
    }

    fn set_roots(
        shared: &Arc<Shared>,
        state: &mut State,
        next: Vec<Root>,
        reopen: bool,
    ) -> Vec<Root> {
        let same = next
            .iter()
            .map(|r| (&r.real, &r.stream))
            .eq(state.roots.iter().map(|r| (&r.real, &r.stream)));
        let missing = same && !state.covered();
        *shared.roots.lock() = next.clone();
        let previous = std::mem::replace(&mut state.roots, next);
        let now = shared.clock.now();
        let scheduled = state.backoff.repair;
        let retry_missing = !reopen && missing && state.backoff.allows(now);
        if reopen || !same || retry_missing {
            Self::restart(shared, state);
            if retry_missing {
                state.backoff.rebuilt(now);
            }
            if !state.covered() {
                state.backoff.schedule_repair(now);
            }
        }
        if state.backoff.repair.is_some() && scheduled != state.backoff.repair {
            deliver(
                shared,
                crate::counted::Counted::new(Delivery::DeadlineChanged),
            );
        }
        previous
    }

    pub fn watch(&self, paths: Vec<String>) {
        self.watch_paths(paths.into_iter().map(PathBuf::from).collect());
    }

    pub fn rearm(&self) {
        let _ = Self::refresh(&self.shared, true, false);
    }

    pub(crate) fn watch_paths(&self, paths: Vec<PathBuf>) {
        let next = paths.into_iter().map(Root::new).collect();
        let mut state = self.shared.state.lock();
        Self::set_roots(&self.shared, &mut state, next, false);
    }

    pub fn stop(&self) {
        let mut state = self.shared.state.lock();
        state.roots.clear();
        self.shared.roots.lock().clear();
        Self::stop_streams(&mut state);
        drop(state);
        self.flush();
    }

    pub fn flush(&self) {
        if DELIVERING.with(|delivering| delivering.get() == Arc::as_ptr(&self.shared)) {
            return;
        }
        let (done, flushed) = mpsc::sync_channel(1);
        let sent = self
            .shared
            .deliveries
            .lock()
            .as_ref()
            .is_some_and(|deliveries| {
                deliveries
                    .send(crate::counted::Counted::new(Delivery::Flush(done)))
                    .is_ok()
            });
        if sent {
            let _ = flushed.recv_timeout(FLUSH_WAIT);
        }
    }

    pub fn watching(&self) -> bool {
        let delivering = self.shared.deliveries.lock().is_some()
            && self
                .shared
                .delivery_alive
                .load(std::sync::atomic::Ordering::Acquire);
        let state = self.shared.state.lock();
        delivering && !state.roots.is_empty() && state.covered()
    }
}

impl Drop for FolderWatcher {
    fn drop(&mut self) {
        let mut state = self.shared.state.lock();
        state.roots.clear();
        self.shared.roots.lock().clear();
        Self::stop_streams(&mut state);
        self.shared.deliveries.lock().take();
    }
}

#[cfg(test)]
#[path = "notify_backend/tests.rs"]
mod tests;
