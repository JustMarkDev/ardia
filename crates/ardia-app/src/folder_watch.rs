use std::path::{Path, PathBuf};
use std::sync::Arc;

mod paths;

#[cfg(all(test, unix))]
use paths::MUST_SCAN_SUB_DIRS;
#[cfg(target_os = "macos")]
use paths::REANCHOR_FLAGS;
#[cfg(any(not(target_os = "macos"), all(test, unix)))]
use paths::ROOT_CHANGED;
#[cfg(not(target_os = "macos"))]
use paths::paths_touch;
#[cfg(all(test, windows))]
use paths::trimmed;
use paths::{Root, hit_paths, hits, path_is_below, reported_paths, stream_paths};
pub use paths::{resolved, touches};

pub type OnChange = Box<dyn Fn(Vec<String>) + Send + Sync>;

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use objc2_foundation::{NSArray, NSString};
    use parking_lot::Mutex;
    use std::ffi::{CStr, c_char, c_void};
    use std::os::unix::ffi::OsStrExt;

    type Stream = *mut c_void;
    type Queue = *mut c_void;
    type Callback = extern "C" fn(Stream, *mut c_void, usize, *mut c_void, *const u32, *const u64);
    type Work = extern "C" fn(*mut c_void);

    #[repr(C)]
    struct DispatchQueue {
        _opaque: [u8; 0],
    }

    #[repr(C)]
    struct Context {
        version: isize,
        info: *mut c_void,
        retain: Option<extern "C" fn(*const c_void) -> *const c_void>,
        release: Option<extern "C" fn(*const c_void)>,
        copy_description: *const c_void,
    }

    const SINCE_NOW: u64 = u64::MAX;
    const NO_DEFER: u32 = 0x02;
    const WATCH_ROOT: u32 = 0x04;
    const FILE_EVENTS: u32 = 0x10;
    const HISTORY_DONE: u32 = 0x10;
    const LATENCY: f64 = 0.2;

    #[link(name = "CoreServices", kind = "framework")]
    unsafe extern "C" {
        fn FSEventStreamCreate(
            allocator: *const c_void,
            callback: Callback,
            context: *mut Context,
            paths: *const c_void,
            since: u64,
            latency: f64,
            flags: u32,
        ) -> Stream;
        fn FSEventStreamSetDispatchQueue(stream: Stream, queue: Queue);
        fn FSEventStreamStart(stream: Stream) -> u8;
        fn FSEventStreamStop(stream: Stream);
        fn FSEventStreamInvalidate(stream: Stream);
        fn FSEventStreamRelease(stream: Stream);
        fn FSEventStreamGetLatestEventId(stream: Stream) -> u64;
        fn FSEventsGetCurrentEventId() -> u64;
        fn FSEventsCopyUUIDForDevice(dev: i32) -> *const c_void;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(object: *const c_void);
    }

    unsafe extern "C" {
        fn dispatch_queue_create(label: *const c_char, attr: *const c_void) -> Queue;
        fn dispatch_async_f(queue: *const DispatchQueue, context: *mut c_void, work: Work);
        fn dispatch_sync_f(queue: *const DispatchQueue, context: *mut c_void, work: Work);
        fn dispatch_release(object: *mut c_void);
    }

    struct Inner {
        queue: usize,
        latency: f64,
        report_changed_paths: bool,
        on_change: OnChange,
        state: Mutex<State>,
    }

    struct State {
        stream: usize,
        last_event: u64,
        roots: Vec<Root>,
        closed: bool,
        #[cfg(test)]
        streams: Arc<std::sync::atomic::AtomicUsize>,
        #[cfg(test)]
        refuse_streams: bool,
    }

    pub struct FolderWatcher {
        inner: *const Inner,
    }

    unsafe impl Send for FolderWatcher {}
    unsafe impl Sync for FolderWatcher {}

    #[derive(Clone, Copy)]
    struct Info(*const Inner);

    impl Info {
        fn inner<'a>(self) -> &'a Inner {
            unsafe { &*self.0 }
        }
    }

    type Job = Box<dyn FnOnce(Info) + Send>;

    struct Posted {
        inner: *const Inner,
        job: Job,
    }

    thread_local! {
        static ON_QUEUE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    fn on_queue<T>(run: impl FnOnce() -> T) -> T {
        let was = ON_QUEUE.with(|q| q.replace(true));
        let out = run();
        ON_QUEUE.with(|q| q.set(was));
        out
    }

    extern "C" fn run_posted(context: *mut c_void) {
        let posted = unsafe { Box::from_raw(context as *mut Posted) };
        let info = Info(posted.inner);
        on_queue(|| (posted.job)(info));
    }

    extern "C" fn release_inner(context: *mut c_void) {
        drop(unsafe { Arc::from_raw(context as *const Inner) });
    }

    extern "C" fn retain_info(info: *const c_void) -> *const c_void {
        unsafe { Arc::increment_strong_count(info as *const Inner) };
        info
    }

    extern "C" fn release_info(info: *const c_void) {
        unsafe { Arc::decrement_strong_count(info as *const Inner) };
    }

    extern "C" fn changed(
        _stream: Stream,
        info: *mut c_void,
        count: usize,
        paths: *mut c_void,
        flags: *const u32,
        _ids: *const u64,
    ) {
        if info.is_null() || paths.is_null() {
            return;
        }
        let info = Info(info as *const Inner);
        let inner = info.inner();
        let paths = paths as *const *const c_char;
        let changed: Vec<_> = (0..count)
            .filter_map(|i| {
                let path = unsafe { *paths.add(i) };
                let flag = if flags.is_null() {
                    0
                } else {
                    unsafe { *flags.add(i) }
                };
                (!path.is_null() && flag & HISTORY_DONE == 0).then(|| {
                    (
                        PathBuf::from(std::ffi::OsStr::from_bytes(unsafe {
                            CStr::from_ptr(path).to_bytes()
                        })),
                        flag,
                    )
                })
            })
            .collect();
        let needs_reanchor = changed
            .iter()
            .any(|(_, flag)| (*flag & REANCHOR_FLAGS) != 0);
        let hit = {
            let mut state = inner.state.lock();
            let ancestor_moved = state.roots.iter().any(|root| {
                root.stream != root.real
                    && changed
                        .iter()
                        .any(|(path, _)| path_is_below(&root.real, path))
            });
            let mut hit = if inner.report_changed_paths {
                hit_paths(&state.roots, &changed)
            } else {
                hits(&state.roots, &changed)
            };
            if (needs_reanchor || ancestor_moved) && !state.roots.is_empty() {
                let next: Vec<Root> = state
                    .roots
                    .iter()
                    .map(|r| Root::new(r.watched.clone()))
                    .collect();
                let reanchored = reanchored_roots(&state.roots, &next);
                let asked_at = unsafe { FSEventsGetCurrentEventId() };
                if !reanchored.is_empty() && restart(info, &mut state, &next, asked_at) {
                    state.roots = next;
                }
                for watched in reanchored {
                    if !hit.contains(&watched) {
                        hit.push(watched);
                    }
                }
            }
            hit
        };
        if !hit.is_empty() {
            on_queue(|| (inner.on_change)(reported_paths(hit)));
        }
    }

    fn reanchored_roots(roots: &[Root], next: &[Root]) -> Vec<PathBuf> {
        roots
            .iter()
            .zip(next)
            .filter(|(was, now)| was.real != now.real || was.stream != now.stream)
            .map(|(_, now)| now.watched.clone())
            .collect()
    }

    fn stop_stream(state: &mut State) {
        if state.stream == 0 {
            return;
        }
        let stream = state.stream as Stream;
        unsafe {
            let latest = FSEventStreamGetLatestEventId(stream);
            if latest != 0 {
                state.last_event = latest;
            }
            FSEventStreamStop(stream);
            FSEventStreamInvalidate(stream);
            FSEventStreamRelease(stream);
        }
        state.stream = 0;
        #[cfg(test)]
        state
            .streams
            .fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }

    fn keeps_history(path: &Path) -> bool {
        use std::os::unix::fs::MetadataExt;
        let Ok(meta) = std::fs::metadata(path) else {
            return false;
        };
        let uuid = unsafe { FSEventsCopyUUIDForDevice(meta.dev() as i32) };
        if uuid.is_null() {
            return false;
        }
        unsafe { CFRelease(uuid) };
        true
    }

    fn close(state: &mut State) {
        state.closed = true;
        state.roots.clear();
        stop_stream(state);
    }

    fn restart(info: Info, state: &mut State, roots: &[Root], asked_at: u64) -> bool {
        let inner = info.inner();
        if state.closed {
            return false;
        }
        if roots.is_empty() {
            stop_stream(state);
            return true;
        }
        #[cfg(test)]
        if state.refuse_streams {
            return false;
        }
        let paths = stream_paths(roots);
        let carried = if state.stream != 0 {
            let latest = unsafe { FSEventStreamGetLatestEventId(state.stream as Stream) };
            if latest != 0 {
                latest
            } else {
                state.last_event
            }
        } else {
            state.last_event
        };
        let since = if paths.iter().any(|path| keeps_history(path)) {
            carried.min(asked_at)
        } else {
            SINCE_NOW
        };
        let names: Vec<_> = paths
            .iter()
            .filter_map(|path| path.to_str().map(NSString::from_str))
            .collect();
        let array = NSArray::from_retained_slice(&names);
        let mut context = Context {
            version: 0,
            info: info.0 as *mut c_void,
            retain: Some(retain_info),
            release: Some(release_info),
            copy_description: std::ptr::null(),
        };
        let stream = unsafe {
            FSEventStreamCreate(
                std::ptr::null(),
                changed,
                &mut context,
                &*array as *const NSArray<NSString> as *const c_void,
                since,
                inner.latency,
                FILE_EVENTS | WATCH_ROOT | NO_DEFER,
            )
        };
        if stream.is_null() {
            return false;
        }
        unsafe {
            FSEventStreamSetDispatchQueue(stream, inner.queue as Queue);
            if FSEventStreamStart(stream) == 0 {
                FSEventStreamInvalidate(stream);
                FSEventStreamRelease(stream);
                return false;
            }
        }
        stop_stream(state);
        state.stream = stream as usize;
        #[cfg(test)]
        state
            .streams
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        true
    }

    impl FolderWatcher {
        pub fn new(on_change: OnChange) -> FolderWatcher {
            Self::with_latency(std::time::Duration::from_secs_f64(LATENCY), on_change)
        }

        pub fn with_latency(latency: std::time::Duration, on_change: OnChange) -> FolderWatcher {
            Self::build(latency, false, on_change)
        }

        pub fn with_changed_paths(
            latency: std::time::Duration,
            on_change: OnChange,
        ) -> FolderWatcher {
            Self::build(latency, true, on_change)
        }

        fn build(
            latency: std::time::Duration,
            report_changed_paths: bool,
            on_change: OnChange,
        ) -> FolderWatcher {
            let queue = unsafe {
                dispatch_queue_create(c"ardia.shared-folders.watch".as_ptr(), std::ptr::null())
            };
            let inner = Arc::new(Inner {
                queue: queue as usize,
                latency: latency.as_secs_f64().clamp(0.0, LATENCY),
                report_changed_paths,
                on_change,
                state: Mutex::new(State {
                    stream: 0,
                    last_event: SINCE_NOW,
                    roots: Vec::new(),
                    closed: false,
                    #[cfg(test)]
                    streams: Arc::default(),
                    #[cfg(test)]
                    refuse_streams: false,
                }),
            });
            FolderWatcher {
                inner: Arc::into_raw(inner),
            }
        }

        fn post(&self, wait: bool, job: impl FnOnce(Info) + Send + 'static) {
            let inner = unsafe { &*self.inner };
            if inner.queue == 0 {
                return;
            }
            let posted = Box::into_raw(Box::new(Posted {
                inner: self.inner,
                job: Box::new(job),
            })) as *mut c_void;
            unsafe {
                if wait {
                    dispatch_sync_f(inner.queue as *const DispatchQueue, posted, run_posted);
                } else {
                    dispatch_async_f(inner.queue as *const DispatchQueue, posted, run_posted);
                }
            }
        }

        #[cfg(test)]
        pub(super) fn hold_queue(&self) -> std::sync::mpsc::Sender<()> {
            let (release, held) = std::sync::mpsc::channel::<()>();
            self.post(false, move |_| {
                let _ = held.recv();
            });
            release
        }

        #[cfg(test)]
        pub(super) fn on_its_queue(&self, job: impl FnOnce() + Send + 'static) {
            self.post(false, move |_| job());
        }

        #[cfg(test)]
        pub(super) fn deliver_on_its_queue(
            &self,
            events: Vec<(PathBuf, u32)>,
            then: impl FnOnce() + Send + 'static,
        ) {
            self.post(false, move |info| {
                let names: Vec<std::ffi::CString> = events
                    .iter()
                    .map(|(path, _)| std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap())
                    .collect();
                let paths: Vec<*const c_char> = names.iter().map(|name| name.as_ptr()).collect();
                let flags: Vec<u32> = events.iter().map(|(_, flag)| *flag).collect();
                let ids: Vec<u64> = vec![1; events.len()];
                changed(
                    std::ptr::null_mut(),
                    info.0 as *mut c_void,
                    events.len(),
                    paths.as_ptr() as *mut c_void,
                    flags.as_ptr(),
                    ids.as_ptr(),
                );
                then();
            });
        }

        #[cfg(test)]
        pub(crate) fn refuse_streams(&self, refuse: bool) {
            self.post(true, move |info| {
                info.inner().state.lock().refuse_streams = refuse;
            });
        }

        #[cfg(test)]
        pub(super) fn live_streams(&self) -> Arc<std::sync::atomic::AtomicUsize> {
            let inner = unsafe { &*self.inner };
            Arc::clone(&inner.state.lock().streams)
        }

        pub fn watch(&self, paths: Vec<String>) {
            let asked_at = unsafe { FSEventsGetCurrentEventId() };
            self.post(false, move |info| {
                let next: Vec<Root> = paths.into_iter().map(Root::new).collect();
                let mut state = info.inner().state.lock();
                let same = next
                    .iter()
                    .map(|r| (&r.real, &r.stream))
                    .eq(state.roots.iter().map(|r| (&r.real, &r.stream)));
                let missing = state.stream == 0 && !next.is_empty();
                if (same && !missing) || restart(info, &mut state, &next, asked_at) {
                    state.roots = next;
                }
            });
        }

        pub fn rearm(&self) {
            let asked_at = unsafe { FSEventsGetCurrentEventId() };
            self.post(false, move |info| {
                let mut state = info.inner().state.lock();
                if state.roots.is_empty() {
                    return;
                }
                let next: Vec<Root> = state
                    .roots
                    .iter()
                    .map(|r| Root::new(r.watched.clone()))
                    .collect();
                if restart(info, &mut state, &next, asked_at) {
                    state.roots = next;
                } else {
                    stop_stream(&mut state);
                }
            });
        }

        pub fn stop(&self) {
            self.post(true, |info| {
                let mut state = info.inner().state.lock();
                state.roots.clear();
                stop_stream(&mut state);
            });
        }

        pub fn flush(&self) {
            self.post(true, |_| {});
        }

        pub fn watching(&self) -> bool {
            let seen = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let out = seen.clone();
            self.post(true, move |info| {
                out.store(
                    info.inner().state.lock().stream != 0,
                    std::sync::atomic::Ordering::Release,
                )
            });
            seen.load(std::sync::atomic::Ordering::Acquire)
        }
    }

    impl Drop for FolderWatcher {
        fn drop(&mut self) {
            let queue = unsafe { &*self.inner }.queue;
            if queue == 0 {
                drop(unsafe { Arc::from_raw(self.inner) });
                return;
            }
            if ON_QUEUE.with(|q| q.get()) {
                let inner = unsafe { &*self.inner };
                close(&mut inner.state.lock());
                unsafe {
                    dispatch_async_f(
                        queue as *const DispatchQueue,
                        self.inner as *mut c_void,
                        release_inner,
                    )
                };
            } else {
                self.post(true, |info| close(&mut info.inner().state.lock()));
                drop(unsafe { Arc::from_raw(self.inner) });
            }
            unsafe { dispatch_release(queue as *mut c_void) };
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use std::sync::mpsc;

    use super::*;
    use notify::event::{AccessKind, AccessMode, ModifyKind};
    use notify::{EventKind, RecursiveMode, Watcher};
    use parking_lot::Mutex;
    use std::sync::Weak;

    const FLUSH_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

    struct State {
        watcher: Option<notify::RecommendedWatcher>,
        streams: Vec<PathBuf>,
        root_streams: usize,
        roots: Vec<Root>,
    }

    enum Delivery {
        Changes {
            hits: Vec<PathBuf>,
            refresh: bool,
            reopen: bool,
        },
        Flush(mpsc::SyncSender<()>),
    }

    type Deliveries = mpsc::Sender<crate::counted::Counted<Delivery>>;

    struct Shared {
        roots: Mutex<Vec<Root>>,
        state: Mutex<State>,
        deliveries: Mutex<Option<Deliveries>>,
        delivery_alive: Arc<std::sync::atomic::AtomicBool>,
        report_changed_paths: bool,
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
        let flags = if moved { ROOT_CHANGED } else { 0 };
        let changed: Vec<_> = event.paths.into_iter().map(|path| (path, flags)).collect();
        let roots = shared.roots.lock();
        let hit = if rescan {
            roots.iter().map(|root| root.watched.clone()).collect()
        } else if shared.report_changed_paths {
            hit_paths(&roots, &changed)
        } else {
            hits(&roots, &changed)
        };
        let reopen = rescan
            || (moved
                && changed.iter().any(|(path, _)| {
                    roots
                        .iter()
                        .any(|root| root.stream == *path || path_is_below(&root.stream, path))
                }));
        let refresh = rescan
            || ((moved || matches!(event.kind, EventKind::Create(_)))
                && changed.iter().any(|(path, _)| {
                    roots.iter().any(|root| {
                        paths_touch(path, &root.real)
                            || (cfg!(windows)
                                && root.real != root.stream
                                && path.parent() == Some(root.stream.as_path()))
                    })
                }));
        drop(roots);
        if hit.is_empty() && !refresh {
            return;
        }
        if let Some(deliveries) = shared.deliveries.lock().as_ref() {
            let _ = deliveries.send(crate::counted::Counted::new(Delivery::Changes {
                hits: hit,
                refresh,
                reopen,
            }));
        }
    }

    fn deliver_each(
        on_change: OnChange,
        shared: Weak<Shared>,
        deliveries: mpsc::Receiver<crate::counted::Counted<Delivery>>,
    ) {
        for delivery in deliveries {
            delivery.run(|delivery| match delivery {
                Delivery::Changes {
                    mut hits,
                    refresh,
                    reopen,
                } => {
                    if refresh && let Some(shared) = shared.upgrade() {
                        for appeared in FolderWatcher::refresh(&shared, reopen) {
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
                Delivery::Flush(done) => {
                    let _ = done.send(());
                }
            });
        }
    }

    fn ancestor_paths(streams: &[PathBuf]) -> std::collections::BTreeSet<PathBuf> {
        streams
            .iter()
            .flat_map(|stream| stream.ancestors().skip(1))
            .filter(|parent| {
                !parent.as_os_str().is_empty()
                    && !streams.iter().any(|stream| parent.starts_with(stream))
            })
            .map(Path::to_path_buf)
            .collect()
    }

    impl FolderWatcher {
        pub fn with_latency(_latency: std::time::Duration, on_change: OnChange) -> FolderWatcher {
            Self::build(false, on_change)
        }

        pub fn with_changed_paths(
            _latency: std::time::Duration,
            on_change: OnChange,
        ) -> FolderWatcher {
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
                state: Mutex::new(State {
                    watcher: None,
                    streams: Vec::new(),
                    root_streams: 0,
                    roots: Vec::new(),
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

        fn refresh(shared: &Arc<Shared>, reopen: bool) -> Vec<PathBuf> {
            let mut state = shared.state.lock();
            let next = state
                .roots
                .iter()
                .map(|root| Root::new(root.watched.clone()))
                .collect();
            Self::set_roots(shared, &mut state, next, reopen)
                .into_iter()
                .filter(|root| {
                    root.stream != root.real && std::fs::symlink_metadata(&root.watched).is_ok()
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
            state.root_streams = 0;
            state.watcher = None;
        }

        fn restart(shared: &Arc<Shared>, state: &mut State) {
            Self::stop_streams(state);
            if state.roots.is_empty() {
                return;
            }
            let shared = Arc::downgrade(shared);
            let made = notify::recommended_watcher(move |event| {
                if let Some(shared) = shared.upgrade() {
                    noticed(&shared, event);
                }
            });
            let mut watcher = match made {
                Ok(watcher) => watcher,
                Err(problem) => {
                    log::warn!("[watch] folders can't be watched: {problem}");
                    return;
                }
            };
            let paths = stream_paths(&state.roots);
            let watches = paths
                .iter()
                .cloned()
                .map(|stream| (stream, RecursiveMode::Recursive));
            let watches = watches.chain(
                ancestor_paths(&paths)
                    .into_iter()
                    .map(|path| (path, RecursiveMode::NonRecursive)),
            );
            for (stream, mode) in watches {
                match watcher.watch(&stream, mode) {
                    Ok(()) => {
                        state.streams.push(stream);
                        state.root_streams += usize::from(mode == RecursiveMode::Recursive);
                    }
                    Err(problem) => log::warn!("[watch] a folder can't be watched: {problem}"),
                }
            }
            if !state.streams.is_empty() {
                state.watcher = Some(watcher);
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
            let missing = same && state.root_streams < stream_paths(&next).len();
            *shared.roots.lock() = next.clone();
            let previous = std::mem::replace(&mut state.roots, next);
            if reopen || !same || missing {
                Self::restart(shared, state);
            }
            previous
        }

        pub fn watch(&self, paths: Vec<String>) {
            self.watch_paths(paths.into_iter().map(PathBuf::from).collect());
        }

        pub fn rearm(&self) {
            let _ = Self::refresh(&self.shared, true);
        }

        pub(crate) fn watch_paths(&self, paths: Vec<PathBuf>) {
            let next = paths.into_iter().map(Root::new).collect();
            Self::set_roots(&self.shared, &mut self.shared.state.lock(), next, false);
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
            delivering
                && state.root_streams != 0
                && state.root_streams >= stream_paths(&state.roots).len()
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
    mod platform_tests {
        use super::*;
        use std::fs;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::time::{Duration, Instant};

        fn mkdir(path: impl AsRef<Path>) {
            fs::create_dir_all(path).unwrap();
        }

        fn tmp_sub(rel: &str) -> (tempfile::TempDir, PathBuf) {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(rel);
            mkdir(&path);
            (dir, path)
        }

        fn to_s(path: &Path) -> String {
            path.to_str().unwrap().to_owned()
        }

        fn rescan_event() -> notify::Event {
            notify::Event::new(EventKind::Other).set_flag(notify::event::Flag::Rescan)
        }

        fn watch_channel(
            paths: &[PathBuf],
        ) -> (FolderWatcher, mpsc::Receiver<Vec<String>>, Vec<String>) {
            let roots: Vec<String> = paths.iter().map(|p| to_s(p)).collect();
            let (tx, rx) = mpsc::channel();
            let watcher = FolderWatcher::new(Box::new(move |hits| {
                let _ = tx.send(hits);
            }));
            watcher.watch(roots.clone());
            assert!(watcher.watching());
            (watcher, rx, roots)
        }

        fn expect_hit(rx: &mpsc::Receiver<Vec<String>>, roots: &[String], what: &str) {
            assert_eq!(rx.recv_timeout(Duration::from_secs(5)).expect(what), roots);
        }

        #[cfg(any(target_os = "linux", windows))]
        fn verify_live_write(
            watcher: &FolderWatcher,
            rx: &mpsc::Receiver<Vec<String>>,
            roots: &[String],
            folder: &Path,
            what: &str,
        ) {
            watcher.flush();
            while rx.try_recv().is_ok() {}
            fs::write(folder.join("plugin.json"), "{}").unwrap();
            expect_hit(rx, roots, what);
        }

        #[test]
        fn a_watcher_whose_delivery_thread_died_is_not_live() {
            let (_dir, root) = tmp_sub("plugins");
            let armed = Arc::new(AtomicBool::new(false));
            let watcher = FolderWatcher::new(Box::new({
                let armed = Arc::clone(&armed);
                move |_| {
                    if armed.load(Ordering::Acquire) {
                        panic!("a delivery that never returns");
                    }
                }
            }));
            watcher.watch(vec![to_s(&root)]);
            assert!(watcher.watching());
            armed.store(true, Ordering::Release);
            noticed(&watcher.shared, Ok(rescan_event()));
            let deadline = Instant::now() + Duration::from_secs(10);
            while watcher.watching() {
                assert!(Instant::now() < deadline, "dead thread still reported live");
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        #[test]
        fn rescan_and_partial_registration_retry() {
            let (dir, first) = tmp_sub("plugins");
            let second = dir.path().join("themes");
            mkdir(&second);
            let (watcher, rx, roots) = watch_channel(&[first.clone(), second.clone()]);
            noticed(&watcher.shared, Ok(rescan_event()));
            expect_hit(&rx, &roots, "rescan");

            let roots = [first, second.clone()].map(|p| Root::new(to_s(&p)));
            fs::remove_dir(&second).unwrap();
            let watcher = FolderWatcher::new(Box::new(|_| {}));
            let mut state = watcher.shared.state.lock();
            FolderWatcher::set_roots(&watcher.shared, &mut state, roots.to_vec(), false);
            assert!(
                state.streams.contains(&roots[0].stream)
                    && !state.streams.contains(&roots[1].stream)
            );

            mkdir(&second);
            FolderWatcher::set_roots(&watcher.shared, &mut state, roots.to_vec(), false);
            assert!(
                state.streams.contains(&roots[0].stream)
                    && state.streams.contains(&roots[1].stream)
            );
        }

        #[test]
        fn a_watcher_callback_flushes_other_watchers_after_their_delivery() {
            let wait = Duration::from_secs(5);
            let deliver = |w: &FolderWatcher| {
                let change = Delivery::Changes {
                    hits: vec!["changed".into()],
                    refresh: false,
                    reopen: false,
                };
                w.shared
                    .deliveries
                    .lock()
                    .as_ref()
                    .unwrap()
                    .send(crate::counted::Counted::new(change))
                    .unwrap();
            };
            let (in_second, second_started) = mpsc::channel();
            let (resume_second, resume) = mpsc::channel();
            let resume = Mutex::new(resume);
            let second = Arc::new(FolderWatcher::new(Box::new(move |_| {
                in_second.send(()).unwrap();
                resume.lock().recv_timeout(wait).unwrap();
            })));
            deliver(&second);
            second_started.recv_timeout(wait).unwrap();

            let (in_first, first_started) = mpsc::channel();
            let (flushed, finished) = mpsc::channel();
            let first = FolderWatcher::new(Box::new(move |_| {
                in_first.send(()).unwrap();
                second.flush();
                flushed.send(()).unwrap();
            }));
            deliver(&first);
            first_started.recv_timeout(wait).unwrap();
            let early = finished.recv_timeout(Duration::from_millis(250));
            resume_second.send(()).unwrap();
            assert_eq!(early, Err(mpsc::RecvTimeoutError::Timeout));
            finished.recv_timeout(wait).unwrap();
        }

        #[cfg(windows)]
        #[test]
        fn windows_missing_casing_and_directory_replacement_keep_watch_live() {
            let dir = tempfile::tempdir().unwrap();
            let requested = dir.path().join("configuration").join("plugins");
            let ancestor = dir.path().join("Configuration");
            let actual = ancestor.join("Plugins");
            let (watcher, rx, roots) = watch_channel(&[requested]);
            let created = |path: &Path| {
                notify::Event::new(EventKind::Create(notify::event::CreateKind::Folder))
                    .add_path(fs::canonicalize(path).unwrap())
            };
            let unrelated = dir.path().join("Configuration-Old");
            mkdir(&unrelated);
            noticed(&watcher.shared, Ok(created(&unrelated)));
            watcher.flush();
            assert!(rx.try_recv().is_err());

            mkdir(&actual);
            noticed(&watcher.shared, Ok(created(&ancestor)));
            expect_hit(&rx, &roots, "the missing folder appeared");
            verify_live_write(&watcher, &rx, &roots, &actual, "reanchored folder write");

            let (dir, folder) = tmp_sub("plugins");
            let (watcher, rx, roots) = watch_channel(std::slice::from_ref(&folder));
            fs::rename(&folder, dir.path().join("plugins-old")).unwrap();
            mkdir(&folder);
            expect_hit(&rx, &roots, "replacement event");
            verify_live_write(&watcher, &rx, &roots, &folder, "replacement folder write");
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn linux_non_utf8_rescan_failed_root_and_reanchoring() {
            use std::ffi::OsStr;
            use std::os::unix::ffi::OsStrExt;

            let dir = tempfile::tempdir().unwrap();
            let folder = dir
                .path()
                .join(OsStr::from_bytes(b"config-\xff"))
                .join("chromium/NativeMessagingHosts");
            mkdir(&folder);
            let (tx, rx) = mpsc::channel();
            let watcher = FolderWatcher::new(Box::new(move |_| {
                let _ = tx.send(());
            }));
            watcher.watch_paths(vec![folder.clone()]);
            assert!(watcher.watching());
            write_until_seen(
                |touch| fs::write(folder.join("host.json"), touch.to_string()).unwrap(),
                || rx.try_recv().is_ok(),
                "manifest change under non-UTF-8 folder",
            );

            let (dir, child) = tmp_sub("plugins/nested");
            let (watcher, rx, roots) = watch_channel(&[dir.path().join("plugins")]);
            {
                let mut state = watcher.shared.state.lock();
                let stream = state.roots[0].stream.clone();
                state.watcher.as_mut().unwrap().unwatch(&stream).unwrap();
            }
            noticed(&watcher.shared, Ok(rescan_event()));
            expect_hit(&rx, &roots, "rescan");
            fs::write(child.join("plugin.json"), "{}").unwrap();
            expect_hit(&rx, &roots, "write under rearmed root");

            let (_dir, folder) = tmp_sub("plugins");
            let watched = to_s(&folder);
            let root = Root::new(watched.clone());
            fs::remove_dir(&folder).unwrap();
            let watcher = FolderWatcher::new(Box::new(|_| {}));
            FolderWatcher::set_roots(
                &watcher.shared,
                &mut watcher.shared.state.lock(),
                vec![root],
                false,
            );
            assert!(watcher.shared.state.lock().watcher.is_some());
            assert!(!watcher.watching());
            mkdir(&folder);
            watcher.watch(vec![watched]);
            assert!(watcher.watching());

            let (dir, folder) = tmp_sub("config/addons/plugins");
            let (watcher, rx, roots) = watch_channel(std::slice::from_ref(&folder));
            fs::write(dir.path().join("unrelated.json"), "{}").unwrap();
            assert!(rx.recv_timeout(Duration::from_millis(250)).is_err());
            fs::rename(dir.path().join("config"), dir.path().join("config-old")).unwrap();
            expect_hit(&rx, &roots, "ancestor removal");
            mkdir(&folder);
            expect_hit(&rx, &roots, "leaf replacement");
            verify_live_write(&watcher, &rx, &roots, &folder, "replacement leaf write");

            let (_dir, folder) = tmp_sub("plugins");
            let roots = vec![to_s(&folder)];
            let (changes, rx) = mpsc::channel();
            let (resume, paused) = mpsc::channel();
            let paused = Mutex::new(paused);
            let first = AtomicBool::new(true);
            let watcher = FolderWatcher::new(Box::new(move |paths| {
                let _ = changes.send(paths);
                if first.swap(false, Ordering::Relaxed) {
                    let _ = paused.lock().recv_timeout(Duration::from_secs(10));
                }
            }));
            watcher.watch(roots.clone());
            assert!(watcher.watching());
            noticed(&watcher.shared, Ok(rescan_event()));
            expect_hit(&rx, &roots, "rescan");
            fs::remove_dir(&folder).unwrap();
            mkdir(&folder);
            resume.send(()).unwrap();
            expect_hit(&rx, &roots, "folder removal");
            verify_live_write(&watcher, &rx, &roots, &folder, "replacement folder write");
        }
    }
}

pub use platform::FolderWatcher;

#[cfg(test)]
pub(crate) const EVENT_CEILING: std::time::Duration = std::time::Duration::from_secs(90);

#[cfg(test)]
pub(crate) fn write_until_seen(
    mut write: impl FnMut(u64),
    mut seen: impl FnMut() -> bool,
    what: &str,
) {
    let started = std::time::Instant::now();
    let mut next_write = started;
    for touch in 0u64.. {
        if seen() {
            return;
        }
        assert!(
            started.elapsed() < EVENT_CEILING,
            "{what} within {EVENT_CEILING:?}"
        );
        if std::time::Instant::now() >= next_write {
            write(touch);
            next_write = std::time::Instant::now() + std::time::Duration::from_millis(250);
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::mpsc;
    use std::time::Duration;

    fn mkdir(path: impl AsRef<Path>) {
        fs::create_dir_all(path).unwrap();
    }

    fn tmp_sub(rel: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(rel);
        mkdir(&path);
        (dir, path)
    }

    fn drain(rx: &mpsc::Receiver<Vec<String>>) {
        while rx.try_recv().is_ok() {}
    }

    fn channel_watcher(watched: &Path) -> (FolderWatcher, mpsc::Receiver<Vec<String>>, String) {
        let (tx, rx) = mpsc::channel();
        let tx = parking_lot::Mutex::new(tx);
        let watcher = FolderWatcher::new(Box::new(move |paths| {
            let _ = tx.lock().send(paths);
        }));
        (watcher, rx, watched.to_str().unwrap().to_owned())
    }

    fn watch_single(watched: &Path) -> (FolderWatcher, mpsc::Receiver<Vec<String>>, String) {
        let (watcher, rx, path) = channel_watcher(watched);
        watcher.watch(vec![path.clone()]);
        assert!(watcher.watching());
        (watcher, rx, path)
    }

    fn expect_watched(rx: &mpsc::Receiver<Vec<String>>, watched: &str, what: &str) {
        assert_eq!(
            rx.recv_timeout(EVENT_CEILING).expect(what),
            vec![watched.to_owned()]
        );
    }

    #[cfg(not(target_os = "macos"))]
    fn write_and_recv(file: &Path, rx: &mpsc::Receiver<Vec<String>>, what: &str) -> Vec<String> {
        let mut got = None;
        write_until_seen(
            |touch| fs::write(file, touch.to_string()).unwrap(),
            || {
                got = rx.try_recv().ok();
                got.is_some()
            },
            what,
        );
        got.unwrap()
    }

    #[cfg(windows)]
    #[test]
    fn trailing_separators_preserve_windows_drive_roots() {
        for (path, expected) in [
            (r"C:\", r"C:\"),
            (r"C:\\", r"C:\"),
            ("C:/", "C:/"),
            (r"\\?\C:\", r"\\?\C:\"),
            (r"C:\plugins\\", r"C:\plugins"),
            ("C:", "C:"),
        ] {
            assert_eq!(trimmed(path), expected);
        }
        assert!(touches(r"C:\plugins\idea.json", trimmed(r"C:\")));
        assert!(touches(trimmed(r"\\?\C:\"), r"\\?\C:\plugins"));
        assert!(!touches(r"D:\plugins", trimmed(r"C:\")));
    }

    #[test]
    fn path_matching_and_non_utf8_and_missing_roots() {
        for (changed, root, expected) in [
            ("/a/b", "/a/b", true),
            ("/a/b/c.webloc", "/a/b", true),
            ("/a", "/a/b", true),
            ("/a/bc", "/a/b", false),
            ("/a/b", "/a/bc", false),
        ] {
            assert_eq!(touches(changed, root), expected);
        }
        let roots = vec![Root {
            watched: "/w/x".into(),
            real: "/r/x".into(),
            stream: "/r/x".into(),
        }];
        assert_eq!(
            hits(&roots, &[("/r/x/one".into(), 0)]),
            vec![PathBuf::from("/w/x")]
        );
        assert!(hits(&roots, &[("/r/y".into(), 0)]).is_empty());

        #[cfg(unix)]
        {
            use std::ffi::OsStr;
            use std::os::unix::ffi::OsStrExt;

            let dir = tempfile::tempdir().unwrap();
            let root = Root::new(dir.path().join(OsStr::from_bytes(b"config-\xff")));
            let beside = root.stream.join(OsStr::from_bytes(b"config-\xfe"));
            let single = std::slice::from_ref(&root);
            assert!(hits(single, &[(beside, 0)]).is_empty());
            assert_eq!(
                hits(single, &[(root.real.join("host.json"), 0)]),
                vec![root.watched.clone()]
            );

            let missing = dir.path().join("config/plugins");
            let root = Root::new(missing.to_str().unwrap().to_owned());
            let single = std::slice::from_ref(&root);
            let hit = |ev: &[(PathBuf, u32)]| hits(single, ev);
            assert_eq!(root.stream, dir.path().canonicalize().unwrap());
            assert_eq!(root.real, root.stream.join("config/plugins"));
            assert_eq!(stream_paths(&[root.clone(), root.clone()]).len(), 1);
            assert!(hit(&[(root.stream.join("session.json"), 0)]).is_empty());
            assert!(hit(&[(root.stream.clone(), 0), (root.stream.join("config"), 0)]).is_empty());
            for event in [
                (root.stream.clone(), MUST_SCAN_SUB_DIRS),
                (root.stream.clone(), ROOT_CHANGED),
                (root.real.join("agent-inbox/plugin.json"), 0),
            ] {
                assert_eq!(hit(&[event]), vec![missing.clone()]);
            }
            mkdir(&missing);
            assert_eq!(hit(&[(root.stream.clone(), 0)]), vec![missing]);
        }
    }

    #[test]
    fn writing_into_a_watched_folder_reports_that_folder() {
        let (_dir, folder) = tmp_sub("Shared");
        let (watcher, rx, watched) = channel_watcher(&folder);
        #[cfg(target_os = "macos")]
        let got = {
            let release = watcher.hold_queue();
            watcher.watch(vec![watched.clone()]);
            fs::write(folder.join("a.webloc"), "x").unwrap();
            std::thread::sleep(Duration::from_secs(1));
            release.send(()).unwrap();
            assert!(watcher.watching());
            rx.recv_timeout(EVENT_CEILING).expect("no event")
        };
        #[cfg(not(target_os = "macos"))]
        let got = {
            watcher.watch(vec![watched.clone()]);
            assert!(watcher.watching());
            write_and_recv(&folder.join("a.webloc"), &rx, "watched folder event")
        };
        assert_eq!(got, vec![watched.clone()]);
        watcher.watch(vec![watched]);
        assert!(watcher.watching());
        watcher.stop();
        assert!(!watcher.watching());
        drain(&rx);
        fs::write(folder.join("b.webloc"), "y").unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(800)).is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_watch_queued_before_the_last_handle_drops_on_its_queue_starts_no_stream() {
        let (_dir, folder) = tmp_sub("Shared");
        let (watcher, rx, watched) = channel_watcher(&folder);
        let watcher = Arc::new(watcher);
        let streams = watcher.live_streams();
        let release = watcher.hold_queue();
        let last = Arc::clone(&watcher);
        watcher.on_its_queue(move || {
            last.watch(vec![watched]);
            drop(last);
        });
        drop(watcher);
        release.send(()).unwrap();
        assert_eq!(
            rx.recv_timeout(EVENT_CEILING),
            Err(mpsc::RecvTimeoutError::Disconnected),
            "the change handler outlived its watcher"
        );
        assert_eq!(
            streams.load(std::sync::atomic::Ordering::Acquire),
            0,
            "a stream outlived its watcher and points at freed memory"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn dropping_watchers_on_and_off_their_queue_under_writes_leaves_no_stream() {
        let (_dir, folder) = tmp_sub("Shared");
        let watched = folder.to_str().unwrap().to_owned();
        let writer_stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let writer = std::thread::spawn({
            let folder = folder.clone();
            let writer_stop = Arc::clone(&writer_stop);
            move || {
                for touch in 0u64.. {
                    if writer_stop.load(std::sync::atomic::Ordering::Acquire) {
                        break;
                    }
                    let _ = fs::write(folder.join(format!("{}.webloc", touch % 8)), "x");
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
        });
        struct WriterGuard {
            stop: Arc<std::sync::atomic::AtomicBool>,
            thread: Option<std::thread::JoinHandle<()>>,
        }
        impl Drop for WriterGuard {
            fn drop(&mut self) {
                self.stop.store(true, std::sync::atomic::Ordering::Release);
                if let Some(thread) = self.thread.take() {
                    let _ = thread.join();
                }
            }
        }
        let mut writer = WriterGuard {
            stop: writer_stop,
            thread: Some(writer),
        };
        let mut torn_down = Vec::new();
        for round in 0..64u32 {
            let (watcher, rx, _) = channel_watcher(&folder);
            let watcher = Arc::new(watcher);
            let streams = watcher.live_streams();
            watcher.watch(vec![watched.clone()]);
            assert!(watcher.watching(), "round {round} never started a stream");
            if round.is_multiple_of(2) {
                let release = watcher.hold_queue();
                let last = Arc::clone(&watcher);
                let again = watched.clone();
                watcher.on_its_queue(move || {
                    last.watch(vec![again]);
                    last.rearm();
                    drop(last);
                });
                drop(watcher);
                release.send(()).unwrap();
            } else {
                watcher.rearm();
                drop(watcher);
            }
            torn_down.push((round, rx, streams));
        }
        for (round, rx, streams) in torn_down {
            let deadline = std::time::Instant::now() + EVENT_CEILING;
            loop {
                let left = deadline.saturating_duration_since(std::time::Instant::now());
                match rx.recv_timeout(left) {
                    Ok(_) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        panic!("round {round}'s change handler outlived its watcher")
                    }
                }
            }
            assert_eq!(
                streams.load(std::sync::atomic::Ordering::Acquire),
                0,
                "round {round}'s stream outlived its watcher"
            );
        }
        writer
            .stop
            .store(true, std::sync::atomic::Ordering::Release);
        writer.thread.take().unwrap().join().unwrap();
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_change_handler_can_rewatch_and_flush_without_waiting_on_itself() {
        let (dir, folder) = tmp_sub("plugins");
        let other = dir.path().join("themes");
        mkdir(&other);
        let (tx, rx) = mpsc::channel();
        let tx = parking_lot::Mutex::new(tx);
        let slot: Arc<parking_lot::Mutex<Option<Arc<FolderWatcher>>>> = Arc::default();
        let inner = slot.clone();
        let other_path = other.to_str().unwrap().to_owned();
        let watcher = Arc::new(FolderWatcher::new(Box::new(move |paths| {
            if let Some(watcher) = inner.lock().clone() {
                watcher.watch(vec![other_path.clone()]);
                watcher.flush();
            }
            let _ = tx.lock().send(paths);
        })));
        *slot.lock() = Some(watcher.clone());
        watcher.watch(vec![folder.to_str().unwrap().to_owned()]);
        write_and_recv(&folder.join("p.json"), &rx, "handler rewatch");
        assert!(watcher.watching());
        write_and_recv(&other.join("t.json"), &rx, "switched folder");
        slot.lock().take();
        watcher.stop();
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn renaming_or_symlinking_a_watched_ancestor_reanchors_before_the_leaf_appears() {
        let (dir, parent) = tmp_sub("config");
        let missing = parent.join("plugins");
        let (_watcher, rx, watched) = watch_single(&missing);
        fs::rename(&parent, dir.path().join("config-old")).unwrap();
        expect_watched(&rx, &watched, "root event");
        drain(&rx);
        mkdir(missing.join("demo"));
        expect_watched(&rx, &watched, "leaf event");

        let (dir, base) = tmp_sub("base");
        let elsewhere = dir.path().join("elsewhere");
        mkdir(&elsewhere);
        let (_watcher, rx, watched) = watch_single(&base.join("config/plugins"));
        std::os::unix::fs::symlink(&elsewhere, base.join("config")).unwrap();
        #[cfg(target_os = "macos")]
        expect_watched(&rx, &watched, "root event through symlink");
        #[cfg(not(target_os = "macos"))]
        std::thread::sleep(Duration::from_millis(800));
        drain(&rx);
        mkdir(elsewhere.join("plugins/demo"));
        expect_watched(&rx, &watched, "leaf event through symlink");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_ancestor_rename_seen_before_root_changed_still_reports_the_watched_folder() {
        const RENAMED_DIRECTORY: u32 = 0x0002_0800;
        let (dir, parent) = tmp_sub("config");
        let (watcher, rx, watched) = watch_single(&parent.join("plugins"));
        let real_parent = fs::canonicalize(&parent).unwrap();
        let (batch_done, batches) = mpsc::channel();
        let release = watcher.hold_queue();
        watcher.deliver_on_its_queue(
            vec![
                (real_parent.clone(), RENAMED_DIRECTORY),
                (real_parent.with_file_name("config-old"), RENAMED_DIRECTORY),
            ],
            move || {
                let _ = batch_done.send(());
            },
        );
        fs::rename(&parent, dir.path().join("config-old")).unwrap();
        release.send(()).unwrap();
        batches
            .recv_timeout(EVENT_CEILING)
            .expect("the rename batch never ran");
        assert_eq!(
            rx.try_recv(),
            Ok(vec![watched]),
            "a rename batch that reanchors the stream before ROOT_CHANGED arrives must still report the folder"
        );
    }

    #[test]
    fn writes_beside_a_missing_folder_are_ignored_until_it_appears() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("plugins");
        let (_watcher, rx, watched) = watch_single(&missing);
        std::thread::sleep(Duration::from_millis(300));
        for n in 0..5 {
            fs::write(dir.path().join(format!("session-{n}.json")), "{}").unwrap();
        }
        assert!(rx.recv_timeout(Duration::from_millis(1200)).is_err());
        mkdir(missing.join("demo"));
        expect_watched(&rx, &watched, "no event");
    }
}
