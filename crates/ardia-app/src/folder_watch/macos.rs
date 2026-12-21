use super::OnChange;
use super::paths::{
    REANCHOR_FLAGS, Root, hit_paths, hits, path_is_below, reported_paths, stream_paths,
};
use objc2_foundation::{NSArray, NSString};
use parking_lot::Mutex;
use std::ffi::{CStr, c_char, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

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
    fn dispatch_queue_attr_make_with_qos_class(
        attr: *const c_void,
        qos: libc::qos_class_t,
        relative_priority: i32,
    ) -> *const c_void;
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

    pub fn with_changed_paths(latency: std::time::Duration, on_change: OnChange) -> FolderWatcher {
        Self::build(latency, true, on_change)
    }

    fn build(
        latency: std::time::Duration,
        report_changed_paths: bool,
        on_change: OnChange,
    ) -> FolderWatcher {
        let queue = unsafe {
            let attr = dispatch_queue_attr_make_with_qos_class(
                std::ptr::null(),
                libc::qos_class_t::QOS_CLASS_UTILITY,
                0,
            );
            dispatch_queue_create(c"ardia.shared-folders.watch".as_ptr(), attr)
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

#[cfg(test)]
impl FolderWatcher {
    pub(super) fn hold_queue(&self) -> std::sync::mpsc::Sender<()> {
        let (release, held) = std::sync::mpsc::channel::<()>();
        self.post(false, move |_| {
            let _ = held.recv();
        });
        release
    }

    pub(super) fn on_its_queue(&self, job: impl FnOnce() + Send + 'static) {
        self.post(false, move |_| job());
    }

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

    pub(crate) fn refuse_streams(&self, refuse: bool) {
        self.post(true, move |info| {
            info.inner().state.lock().refuse_streams = refuse;
        });
    }

    pub(super) fn live_streams(&self) -> Arc<std::sync::atomic::AtomicUsize> {
        let inner = unsafe { &*self.inner };
        Arc::clone(&inner.state.lock().streams)
    }

    pub(super) fn detach_stream(&self) {
        self.post(true, |info| stop_stream(&mut info.inner().state.lock()));
    }
}
