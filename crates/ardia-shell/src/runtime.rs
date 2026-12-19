use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender, channel, sync_channel};
use std::time::{Duration, Instant};

use futures::channel::mpsc::UnboundedSender;
use parking_lot::{Condvar, Mutex, RwLock};
use serde_json::Value as JsonValue;

use crate::diagnostics::Diagnostics;
use crate::engine::{
    CallId, EngineEnv, EngineFactory, EngineLimits, Epoch, ErrorKind, HandlerId, ScriptEngine,
    ScriptError, ViewId,
};
use crate::host_module::{HostEmitter, HostExportKind, HostModule, HostRegistry};
use crate::loader::{MemorySource, ModuleSource, with_revision};
use crate::quickjs::QuickJsFactory;
use crate::snapshot::Snapshot;
use crate::style::{StyleCache, ThemePalette};
use crate::widgets::NativeWidgetRegistry;

pub const WORKER_STACK_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_BATCH: usize = 64;
pub const MAX_CASCADE_RENDERS: usize = 8;
pub const MAX_RETIRED_REVISIONS: usize = 8;
pub const MAX_PENDING_EVENTS: usize = 1024;
pub const DISCRETE_EVENT_HEADROOM: usize = 256;
pub const MAX_QUEUED_EMIT_BYTES: usize = 8 * 1024 * 1024;
pub const WAIT_SLICE: Duration = Duration::from_millis(25);

pub type DispatchStamp = Option<Arc<str>>;
type StampHook = Arc<dyn Fn() -> DispatchStamp + Send + Sync>;
type DeliverHook = Arc<dyn Fn(&DispatchStamp, &mut dyn FnMut()) + Send + Sync>;

#[derive(Clone)]
struct Carry {
    stamp: StampHook,
    deliver: DeliverHook,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Emitted {
    Sent,
    Full,
    TooLarge,
    Gone,
}

#[derive(Default)]
pub(crate) struct EmitBudget {
    queued: Mutex<usize>,
    freed: Condvar,
    closed: AtomicBool,
}

impl EmitBudget {
    fn fits(queued: usize, bytes: usize) -> bool {
        queued.saturating_add(bytes) <= MAX_QUEUED_EMIT_BYTES
    }

    fn take(self: &Arc<Self>, bytes: usize) -> Result<Held, Emitted> {
        if self.closed.load(Ordering::Acquire) {
            return Err(Emitted::Gone);
        }
        if bytes > MAX_QUEUED_EMIT_BYTES {
            return Err(Emitted::TooLarge);
        }
        let mut queued = self.queued.lock();
        if !Self::fits(*queued, bytes) {
            return Err(Emitted::Full);
        }
        *queued += bytes;
        Ok(Held {
            budget: Arc::clone(self),
            bytes,
        })
    }

    fn take_waiting(
        self: &Arc<Self>,
        bytes: usize,
        give_up: Instant,
        keep_waiting: &dyn Fn() -> bool,
    ) -> Result<Held, Emitted> {
        if bytes > MAX_QUEUED_EMIT_BYTES {
            return Err(Emitted::TooLarge);
        }
        let mut queued = self.queued.lock();
        loop {
            if self.closed.load(Ordering::Acquire) {
                return Err(Emitted::Gone);
            }
            if Self::fits(*queued, bytes) {
                *queued += bytes;
                return Ok(Held {
                    budget: Arc::clone(self),
                    bytes,
                });
            }
            if !keep_waiting() {
                return Err(Emitted::Gone);
            }
            let now = Instant::now();
            if now >= give_up {
                return Err(Emitted::Full);
            }
            self.freed
                .wait_for(&mut queued, (give_up - now).min(WAIT_SLICE));
        }
    }

    fn release(&self, bytes: usize) {
        let mut queued = self.queued.lock();
        *queued = queued.saturating_sub(bytes);
        drop(queued);
        self.freed.notify_all();
    }

    fn close(&self) {
        self.closed.store(true, Ordering::Release);
        let _queued = self.queued.lock();
        self.freed.notify_all();
    }

    fn queued(&self) -> usize {
        *self.queued.lock()
    }
}

pub(crate) struct Held {
    budget: Arc<EmitBudget>,
    bytes: usize,
}

impl Drop for Held {
    fn drop(&mut self) {
        self.budget.release(self.bytes);
    }
}

struct ClosesBudget(Arc<EmitBudget>);

impl Drop for ClosesBudget {
    fn drop(&mut self) {
        self.0.close();
    }
}

pub(crate) struct Queued {
    stamp: DispatchStamp,
    held: Option<Held>,
    message: WorkerMsg,
}

trait Carried {
    fn message(&self) -> &WorkerMsg;
    fn message_mut(&mut self) -> &mut WorkerMsg;
    fn same_consent(&self, other: &Self) -> bool;
}

impl Carried for WorkerMsg {
    fn message(&self) -> &WorkerMsg {
        self
    }

    fn message_mut(&mut self) -> &mut WorkerMsg {
        self
    }

    fn same_consent(&self, _other: &Self) -> bool {
        true
    }
}

impl Carried for Queued {
    fn message(&self) -> &WorkerMsg {
        &self.message
    }

    fn message_mut(&mut self) -> &mut WorkerMsg {
        &mut self.message
    }

    fn same_consent(&self, other: &Self) -> bool {
        self.stamp == other.stamp
    }
}

#[derive(Clone)]
pub(crate) struct Queue {
    tx: Sender<Queued>,
    stamp: Option<StampHook>,
    budget: Arc<EmitBudget>,
}

impl Queue {
    fn new(tx: Sender<Queued>, stamp: Option<StampHook>) -> Self {
        Self {
            tx,
            stamp,
            budget: Arc::default(),
        }
    }

    fn send(&self, message: WorkerMsg) -> bool {
        self.send_held(message, None)
    }

    fn send_held(&self, message: WorkerMsg, held: Option<Held>) -> bool {
        let stamp = self.stamp.as_ref().and_then(|stamp| stamp());
        self.tx
            .send(Queued {
                stamp,
                held,
                message,
            })
            .is_ok()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Coalesce {
    Never,
    Latest,
    SumScroll,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MountSpec {
    pub specifier: String,
    pub export: String,
    pub props: JsonValue,
}

impl MountSpec {
    pub fn new(specifier: impl Into<String>) -> Self {
        Self {
            specifier: specifier.into(),
            export: "default".to_owned(),
            props: JsonValue::Object(Default::default()),
        }
    }

    pub fn export(mut self, export: impl Into<String>) -> Self {
        self.export = export.into();
        self
    }

    pub fn props(mut self, props: JsonValue) -> Self {
        self.props = props;
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewFailure {
    pub view: ViewId,
    pub error: ScriptError,
}

#[derive(Clone, Debug)]
pub enum ViewUpdate {
    Live(Arc<Snapshot>),
    Failed(Arc<ViewFailure>),
}

pub struct Mailbox {
    slot: Mutex<Option<ViewUpdate>>,
    waker: Mutex<Option<UnboundedSender<()>>>,
    posts: AtomicU64,
}

impl Mailbox {
    pub fn new(waker: Option<UnboundedSender<()>>) -> Self {
        Self {
            slot: Mutex::new(None),
            waker: Mutex::new(waker),
            posts: AtomicU64::new(0),
        }
    }

    pub fn post(&self, update: ViewUpdate) {
        *self.slot.lock() = Some(update);
        self.posts.fetch_add(1, Ordering::Release);
        if let Some(waker) = self.waker.lock().as_ref() {
            let _ = waker.unbounded_send(());
        }
    }

    pub fn take(&self) -> Option<ViewUpdate> {
        self.slot.lock().take()
    }

    pub fn posts(&self) -> u64 {
        self.posts.load(Ordering::Acquire)
    }
}

#[derive(Default, Debug)]
pub struct RuntimeStats {
    pub js_renders: AtomicU64,
    pub commits: AtomicU64,
    pub events: AtomicU64,
    pub failures: AtomicU64,
    pub engine_starts: AtomicU64,
    pub last_js_render_ns: AtomicU64,
    pub last_snapshot_ns: AtomicU64,
    pub last_invalidation_ns: AtomicU64,
}

impl RuntimeStats {
    pub fn js_renders(&self) -> u64 {
        self.js_renders.load(Ordering::Acquire)
    }

    pub fn commits(&self) -> u64 {
        self.commits.load(Ordering::Acquire)
    }
}

pub(crate) enum WorkerMsg {
    Load {
        specifier: String,
        reply: SyncSender<Result<(), ScriptError>>,
    },
    Mount {
        view: ViewId,
        spec: MountSpec,
        mailbox: Arc<Mailbox>,
    },
    Unmount {
        view: ViewId,
    },
    Reload {
        view: ViewId,
    },
    Event {
        view: ViewId,
        generation: u64,
        handler: HandlerId,
        payload: String,
        coalesce: Coalesce,
        seq: u64,
    },
    Settle {
        epoch: Epoch,
        call: CallId,
        outcome: Result<String, String>,
    },
    Emit {
        module: Arc<str>,
        event: Arc<str>,
        payload: String,
    },
    ScheduleTimer {
        epoch: Epoch,
        id: u64,
        delay_ms: u64,
        repeat: bool,
    },
    CancelTimer {
        epoch: Epoch,
        id: u64,
    },
    SetPalette(Arc<ThemePalette>),
    Barrier(SyncSender<()>),
    Shutdown,
}

#[derive(Clone)]
pub struct HostLink {
    queue: Queue,
}

impl HostLink {
    pub fn settle(&self, epoch: Epoch, call: CallId, outcome: Result<String, String>) -> bool {
        self.queue.send(WorkerMsg::Settle {
            epoch,
            call,
            outcome,
        })
    }

    pub fn schedule_timer(&self, epoch: Epoch, id: u64, delay_ms: u64, repeat: bool) -> bool {
        self.queue.send(WorkerMsg::ScheduleTimer {
            epoch,
            id,
            delay_ms,
            repeat,
        })
    }

    pub fn cancel_timer(&self, epoch: Epoch, id: u64) -> bool {
        self.queue.send(WorkerMsg::CancelTimer { epoch, id })
    }

    pub fn emit(&self, module: &Arc<str>, event: &Arc<str>, payload: String) -> bool {
        match self.queue.budget.take(payload.len()) {
            Ok(held) => self.send_emit(module, event, payload, held) == Emitted::Sent,
            Err(_) => false,
        }
    }

    pub fn emit_waiting(
        &self,
        module: &Arc<str>,
        event: &Arc<str>,
        payload: String,
        give_up: Instant,
        keep_waiting: &dyn Fn() -> bool,
    ) -> Emitted {
        match self
            .queue
            .budget
            .take_waiting(payload.len(), give_up, keep_waiting)
        {
            Ok(held) => self.send_emit(module, event, payload, held),
            Err(outcome) => outcome,
        }
    }

    fn send_emit(
        &self,
        module: &Arc<str>,
        event: &Arc<str>,
        payload: String,
        held: Held,
    ) -> Emitted {
        let sent = self.queue.send_held(
            WorkerMsg::Emit {
                module: module.clone(),
                event: event.clone(),
                payload,
            },
            Some(held),
        );
        if sent { Emitted::Sent } else { Emitted::Gone }
    }
}

#[derive(Clone)]
pub struct EventSink {
    queue: Queue,
    pending_events: Arc<AtomicUsize>,
    next_seq: Arc<AtomicU64>,
    view: ViewId,
}

impl EventSink {
    pub fn view(&self) -> ViewId {
        self.view
    }

    pub fn send(&self, generation: u64, handler: HandlerId, payload: &JsonValue) -> bool {
        self.send_coalesced(generation, handler, payload, Coalesce::Never)
    }

    pub fn send_coalesced(
        &self,
        generation: u64,
        handler: HandlerId,
        payload: &JsonValue,
        coalesce: Coalesce,
    ) -> bool {
        self.post(generation, handler, payload, coalesce).is_some()
    }

    pub fn post(
        &self,
        generation: u64,
        handler: HandlerId,
        payload: &JsonValue,
        coalesce: Coalesce,
    ) -> Option<u64> {
        let cap = match coalesce {
            Coalesce::Never => MAX_PENDING_EVENTS,
            Coalesce::Latest | Coalesce::SumScroll => MAX_PENDING_EVENTS - DISCRETE_EVENT_HEADROOM,
        };
        if self
            .pending_events
            .try_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                (count < cap).then_some(count + 1)
            })
            .is_err()
        {
            return None;
        }
        let payload = serde_json::to_string(payload).unwrap_or_else(|_| "null".to_owned());
        let seq = self.next_seq.fetch_add(1, Ordering::AcqRel) + 1;
        if self.queue.send(WorkerMsg::Event {
            view: self.view,
            generation,
            handler,
            payload,
            coalesce,
            seq,
        }) {
            Some(seq)
        } else {
            self.pending_events.fetch_sub(1, Ordering::AcqRel);
            None
        }
    }
}

struct OnExit(Option<Box<dyn FnOnce() + Send>>);

impl Drop for OnExit {
    fn drop(&mut self) {
        if let Some(callback) = self.0.take() {
            callback();
        }
    }
}

pub struct RuntimeConfig {
    pub limits: EngineLimits,
    pub palette: Arc<ThemePalette>,
    pub sources: Arc<dyn ModuleSource>,
    pub host_modules: Vec<HostModule>,
    pub widgets: Arc<NativeWidgetRegistry>,
    pub image_loader: Option<crate::materialize::ImageLoader>,
    pub thread_name: String,
    pub diagnostics: Arc<Diagnostics>,
    carry: Option<Carry>,
    on_exit: Option<Box<dyn FnOnce() + Send>>,
}

impl RuntimeConfig {
    pub fn new(sources: Arc<dyn ModuleSource>) -> Self {
        Self {
            limits: EngineLimits::default(),
            palette: Arc::new(ThemePalette::default()),
            sources,
            host_modules: Vec::new(),
            widgets: Arc::new(NativeWidgetRegistry::new()),
            image_loader: None,
            thread_name: "ardia-shell".to_owned(),
            diagnostics: Arc::new(Diagnostics::new()),
            carry: None,
            on_exit: None,
        }
    }

    pub fn carry(
        mut self,
        stamp: impl Fn() -> DispatchStamp + Send + Sync + 'static,
        deliver: impl Fn(&DispatchStamp, &mut dyn FnMut()) + Send + Sync + 'static,
    ) -> Self {
        self.carry = Some(Carry {
            stamp: Arc::new(stamp),
            deliver: Arc::new(deliver),
        });
        self
    }

    pub fn memory(source: MemorySource) -> Self {
        Self::new(Arc::new(source))
    }

    pub fn host_module(mut self, module: HostModule) -> Self {
        self.host_modules.push(module);
        self
    }

    pub fn widgets(mut self, widgets: Arc<NativeWidgetRegistry>) -> Self {
        self.widgets = widgets;
        self
    }

    pub fn limits(mut self, limits: EngineLimits) -> Self {
        self.limits = limits;
        self
    }

    pub fn palette(mut self, palette: ThemePalette) -> Self {
        self.palette = Arc::new(palette);
        self
    }

    pub fn image_loader(mut self, loader: crate::materialize::ImageLoader) -> Self {
        self.image_loader = Some(loader);
        self
    }

    pub fn on_exit(mut self, callback: impl FnOnce() + Send + 'static) -> Self {
        self.on_exit = Some(Box::new(callback));
        self
    }
}

struct Inner {
    queue: Queue,
    cancelled: Arc<AtomicBool>,
    pending_events: Arc<AtomicUsize>,
    next_seq: Arc<AtomicU64>,
    stats: Arc<RuntimeStats>,
    widgets: Arc<NativeWidgetRegistry>,
    image_loader: Option<crate::materialize::ImageLoader>,
    host: Arc<HostRegistry>,
    palette: RwLock<Arc<ThemePalette>>,
    next_view: AtomicU64,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
    diagnostics: Arc<Diagnostics>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
        let _ = self.queue.send(WorkerMsg::Shutdown);
    }
}

#[derive(Clone)]
pub struct ShellRuntime {
    inner: Arc<Inner>,
}

impl ShellRuntime {
    pub fn spawn(config: RuntimeConfig) -> Result<Self, ScriptError> {
        Self::spawn_with(config, Arc::new(QuickJsFactory))
    }

    pub fn spawn_with(
        config: RuntimeConfig,
        factory: Arc<dyn EngineFactory>,
    ) -> Result<Self, ScriptError> {
        let host = Arc::new(HostRegistry::new(config.host_modules)?);
        let (tx, rx) = channel();
        let queue = Queue::new(
            tx,
            config.carry.as_ref().map(|carry| Arc::clone(&carry.stamp)),
        );
        let carry = config.carry.clone();
        let on_exit = config.on_exit;
        let cancelled = Arc::new(AtomicBool::new(false));
        let timer_origin = Instant::now();
        let env = EngineEnv {
            limits: config.limits,
            host: host.clone(),
            sources: config.sources,
            widget_names: config
                .widgets
                .names()
                .map(str::to_owned)
                .collect::<Vec<_>>()
                .into(),
            link: HostLink {
                queue: queue.clone(),
            },
            epoch: 0,
            diagnostics: config.diagnostics.clone(),
            timer_origin,
            cancelled: Arc::clone(&cancelled),
        };
        let stats = Arc::new(RuntimeStats::default());
        let pending_events = Arc::new(AtomicUsize::new(0));
        let palette = config.palette.clone();
        let worker_stats = stats.clone();
        let worker_pending = pending_events.clone();
        let worker_budget = Arc::clone(&queue.budget);
        let thread = std::thread::Builder::new()
            .name(config.thread_name)
            .stack_size(WORKER_STACK_BYTES)
            .spawn(move || {
                let _on_exit = OnExit(on_exit);
                Worker {
                    env,
                    carry,
                    budget: worker_budget,
                    factory,
                    engine: None,
                    loaded: HashSet::new(),
                    views: HashMap::new(),
                    cache: StyleCache::new(palette),
                    stats: worker_stats,
                    pending_events: worker_pending,
                    pending_render: BTreeMap::new(),
                    turn_stamp: None,
                    barriers: Vec::new(),
                    epoch: 0,
                    generation_floor: 0,
                    event_seq: 0,
                    next_revision: 0,
                    retired_revisions: 0,
                    timers: BTreeMap::new(),
                    timer_origin,
                }
                .run(rx)
            })
            .map_err(|error| {
                ScriptError::internal(format!("could not start the shell worker thread: {error}"))
            })?;
        Ok(Self {
            inner: Arc::new(Inner {
                queue,
                cancelled,
                pending_events,
                next_seq: Arc::new(AtomicU64::new(0)),
                stats,
                widgets: config.widgets,
                image_loader: config.image_loader,
                host,
                palette: RwLock::new(config.palette),
                next_view: AtomicU64::new(1),
                thread: Mutex::new(Some(thread)),
                diagnostics: config.diagnostics,
            }),
        })
    }

    fn send(&self, message: WorkerMsg) -> bool {
        self.inner.queue.send(message)
    }

    pub fn queued_emit_bytes(&self) -> usize {
        self.inner.queue.budget.queued()
    }

    pub fn diagnostics(&self) -> &Arc<Diagnostics> {
        &self.inner.diagnostics
    }

    pub fn stats(&self) -> &RuntimeStats {
        &self.inner.stats
    }

    pub fn widgets(&self) -> &Arc<NativeWidgetRegistry> {
        &self.inner.widgets
    }

    pub fn image_loader(&self) -> Option<&crate::materialize::ImageLoader> {
        self.inner.image_loader.as_ref()
    }

    pub fn host(&self) -> &Arc<HostRegistry> {
        &self.inner.host
    }

    pub fn palette(&self) -> Arc<ThemePalette> {
        self.inner.palette.read().clone()
    }

    pub fn set_palette(&self, palette: ThemePalette) {
        let palette = Arc::new(palette);
        *self.inner.palette.write() = palette.clone();
        self.send(WorkerMsg::SetPalette(palette));
    }

    pub fn load_blocking(&self, specifier: &str, timeout: Duration) -> Result<(), ScriptError> {
        self.load_while(specifier, timeout, || true)
    }

    pub fn load_while(
        &self,
        specifier: &str,
        timeout: Duration,
        keep_waiting: impl Fn() -> bool,
    ) -> Result<(), ScriptError> {
        let (reply, answer) = sync_channel(1);
        if !self.send(WorkerMsg::Load {
            specifier: specifier.to_owned(),
            reply,
        }) {
            return Err(ScriptError::internal("the shell worker has stopped"));
        }
        let deadline = Instant::now() + timeout;
        loop {
            let now = Instant::now();
            if now >= deadline {
                return Err(ScriptError::internal(
                    "the shell worker did not answer in time",
                ));
            }
            match answer.recv_timeout((deadline - now).min(WAIT_SLICE)) {
                Ok(outcome) => return outcome,
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(ScriptError::internal("the shell worker has stopped"));
                }
                Err(RecvTimeoutError::Timeout) if !keep_waiting() => {
                    return Err(ScriptError::internal("the load was called off"));
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    pub fn mount(&self, spec: MountSpec, mailbox: Arc<Mailbox>) -> ViewId {
        let view = self.inner.next_view.fetch_add(1, Ordering::Relaxed);
        self.send(WorkerMsg::Mount {
            view,
            spec,
            mailbox,
        });
        view
    }

    pub fn unmount(&self, view: ViewId) {
        self.send(WorkerMsg::Unmount { view });
    }

    pub fn reload(&self, view: ViewId) {
        self.send(WorkerMsg::Reload { view });
    }

    pub fn dispatch(
        &self,
        view: ViewId,
        generation: u64,
        handler: HandlerId,
        payload: &JsonValue,
    ) -> bool {
        self.event_sink(view).send(generation, handler, payload)
    }

    pub fn event_sink(&self, view: ViewId) -> EventSink {
        EventSink {
            queue: self.inner.queue.clone(),
            pending_events: self.inner.pending_events.clone(),
            next_seq: self.inner.next_seq.clone(),
            view,
        }
    }

    pub fn emitter(&self, module: &str, event: &str) -> Option<HostEmitter> {
        let declared = self
            .inner
            .host
            .get(module)?
            .exports
            .iter()
            .any(|export| export.name == event && matches!(export.kind, HostExportKind::Event));
        declared.then(|| {
            HostEmitter::new(
                module,
                event,
                HostLink {
                    queue: self.inner.queue.clone(),
                },
            )
        })
    }

    pub fn barrier(&self, timeout: Duration) -> bool {
        let (reply, answer) = sync_channel(1);
        self.send(WorkerMsg::Barrier(reply)) && answer.recv_timeout(timeout).is_ok()
    }

    pub fn shutdown(&self, timeout: Duration) -> bool {
        self.inner.cancelled.store(true, Ordering::Release);
        self.send(WorkerMsg::Shutdown);
        let Some(thread) = self.inner.thread.lock().take() else {
            return true;
        };
        let deadline = Instant::now() + timeout;
        while !thread.is_finished() {
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        thread.join().is_ok()
    }
}

struct ViewRecord {
    spec: MountSpec,
    mailbox: Arc<Mailbox>,
    mounted: bool,
    failed: bool,
    revision: u64,
}

struct Worker {
    env: EngineEnv,
    carry: Option<Carry>,
    budget: Arc<EmitBudget>,
    factory: Arc<dyn EngineFactory>,
    engine: Option<Box<dyn ScriptEngine>>,
    loaded: HashSet<String>,
    views: HashMap<ViewId, ViewRecord>,
    cache: StyleCache,
    stats: Arc<RuntimeStats>,
    pending_events: Arc<AtomicUsize>,
    pending_render: BTreeMap<ViewId, DispatchStamp>,
    turn_stamp: DispatchStamp,
    barriers: Vec<SyncSender<()>>,
    epoch: Epoch,
    generation_floor: u64,
    event_seq: u64,
    next_revision: u64,
    retired_revisions: usize,
    timers: BTreeMap<u64, TimerEntry>,
    timer_origin: Instant,
}

const MAX_TIMERS: usize = 4096;
const MIN_INTERVAL_MS: u64 = 4;

struct TimerEntry {
    deadline: Instant,
    interval: Option<Duration>,
}

fn coalesce<T: Carried>(batch: Vec<T>) -> Vec<T> {
    let mut latest: HashMap<(ViewId, u64, HandlerId, Coalesce), usize> = HashMap::new();
    let mut kept: Vec<Option<T>> = Vec::with_capacity(batch.len());
    for mut item in batch {
        let key = match item.message() {
            WorkerMsg::Event {
                view,
                generation,
                handler,
                coalesce,
                ..
            } if *coalesce != Coalesce::Never => (*view, *generation, *handler, *coalesce),
            _ => {
                latest.clear();
                kept.push(Some(item));
                continue;
            }
        };
        if let Some(&at) = latest.get(&key) {
            let merged = match (key.3, kept.get(at)) {
                (Coalesce::Latest, Some(Some(_))) => true,
                (Coalesce::SumScroll, Some(Some(earlier))) if earlier.same_consent(&item) => {
                    let total = match (earlier.message(), item.message()) {
                        (
                            WorkerMsg::Event {
                                payload: earlier, ..
                            },
                            WorkerMsg::Event { payload: later, .. },
                        ) => sum_scroll(earlier, later),
                        _ => None,
                    };
                    match total {
                        Some(total) => {
                            if let WorkerMsg::Event { payload, .. } = item.message_mut() {
                                *payload = total;
                            }
                            true
                        }
                        None => false,
                    }
                }
                _ => false,
            };
            if merged && let Some(slot) = kept.get_mut(at) {
                *slot = None;
            }
        }
        latest.insert(key, kept.len());
        kept.push(Some(item));
    }
    kept.into_iter().flatten().collect()
}

fn scroll_delta(text: &str) -> Option<(f64, f64, serde_json::Map<String, JsonValue>)> {
    let JsonValue::Object(fields) = serde_json::from_str::<JsonValue>(text).ok()? else {
        return None;
    };
    let dx = fields.get("dx")?.as_f64()?;
    let dy = fields.get("dy")?.as_f64()?;
    Some((dx, dy, fields))
}

fn sum_scroll(earlier: &str, later: &str) -> Option<String> {
    let (earlier_dx, earlier_dy, earlier_fields) = scroll_delta(earlier)?;
    let (later_dx, later_dy, mut later_fields) = scroll_delta(later)?;
    if !matches!(earlier_fields.get("unit")?.as_str()?, "pixels" | "lines")
        || earlier_fields.get("modifiers") != later_fields.get("modifiers")
        || earlier_fields.get("unit") != later_fields.get("unit")
    {
        return None;
    }
    let total = |left: f64, right: f64| {
        let sum = left + right;
        sum.is_finite().then(|| sum.clamp(-1.0e6, 1.0e6))
    };
    later_fields.insert(
        "dx".to_owned(),
        serde_json::json!(total(earlier_dx, later_dx)?),
    );
    later_fields.insert(
        "dy".to_owned(),
        serde_json::json!(total(earlier_dy, later_dy)?),
    );
    serde_json::to_string(&JsonValue::Object(later_fields)).ok()
}

impl Worker {
    fn deliver(&mut self, stamp: &DispatchStamp, work: impl FnOnce(&mut Self) -> bool) -> bool {
        let outer = std::mem::replace(&mut self.turn_stamp, stamp.clone());
        let outcome = match self.carry.clone() {
            None => work(self),
            Some(carry) => {
                let mut work = Some(work);
                let mut outcome = true;
                (carry.deliver)(stamp, &mut || {
                    if let Some(work) = work.take() {
                        outcome = work(&mut *self);
                    }
                });
                outcome
            }
        };
        self.turn_stamp = outer;
        outcome
    }

    fn mark_dirty(&mut self, view: ViewId) {
        let stamp = self.turn_stamp.clone();
        self.pending_render.entry(view).or_insert(stamp);
    }

    fn next_timer_deadline(&self) -> Option<Instant> {
        self.timers.values().map(|entry| entry.deadline).min()
    }

    fn fire_due_timers(&mut self) {
        const MAX_TIMERS_PER_TICK: usize = 16;
        const MAX_TIMER_BATCH_TIME: Duration = Duration::from_millis(50);

        let now = Instant::now();
        let mut due: Vec<(Instant, u64)> = self
            .timers
            .iter()
            .filter_map(|(&id, entry)| (entry.deadline <= now).then_some((entry.deadline, id)))
            .collect();
        if due.is_empty() {
            return;
        }
        due.sort_by_key(|&(deadline, id)| (deadline, id));
        let batch_started = Instant::now();
        for (_, id) in due.into_iter().take(MAX_TIMERS_PER_TICK) {
            if self.env.cancelled.load(Ordering::Acquire)
                || batch_started.elapsed() >= MAX_TIMER_BATCH_TIME
            {
                break;
            }
            let Some(entry) = self.timers.remove(&id) else {
                continue;
            };
            let now_ms = self.timer_origin.elapsed().as_secs_f64() * 1000.0;
            let outcome = self
                .engine
                .as_mut()
                .map(|engine| engine.fire_timer(id, now_ms));
            let mut failed = false;
            if let Some(outcome) = outcome {
                match outcome {
                    Ok(failures) => {
                        failed = !failures.is_empty();
                        for (owner, error) in failures {
                            match owner {
                                Some(view) => self.fail_view(view, error),
                                None => self.fail_all(error),
                            }
                        }
                    }
                    Err(error) => {
                        failed = true;
                        self.fail_all(error);
                    }
                }
            }
            if !failed && let Some(interval) = entry.interval {
                self.timers.insert(
                    id,
                    TimerEntry {
                        deadline: Instant::now() + interval,
                        interval: Some(interval),
                    },
                );
            }
        }
        self.after_turn(&None);
    }

    fn run(mut self, rx: Receiver<Queued>) {
        let _closes = ClosesBudget(Arc::clone(&self.budget));
        let mut batch = Vec::with_capacity(MAX_BATCH);
        loop {
            if self.env.cancelled.load(Ordering::Acquire) {
                break;
            }
            let received = match self.next_timer_deadline() {
                Some(deadline) => {
                    let wait = deadline.saturating_duration_since(Instant::now());
                    match rx.recv_timeout(wait) {
                        Ok(first) => Some(first),
                        Err(RecvTimeoutError::Timeout) => None,
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
                None => match rx.recv() {
                    Ok(first) => Some(first),
                    Err(_) => break,
                },
            };
            let mut running = true;
            if let Some(first) = received {
                if matches!(first.message, WorkerMsg::Event { .. }) {
                    self.pending_events.fetch_sub(1, Ordering::AcqRel);
                }
                batch.push(first);
                while batch.len() < MAX_BATCH
                    && let Ok(next) = rx.try_recv()
                {
                    if matches!(next.message, WorkerMsg::Event { .. }) {
                        self.pending_events.fetch_sub(1, Ordering::AcqRel);
                    }
                    batch.push(next);
                }
                let mut last: Option<DispatchStamp> = None;
                for queued in coalesce(std::mem::take(&mut batch)) {
                    let Queued {
                        stamp,
                        held,
                        message,
                    } = queued;
                    if let Some(previous) = last.take()
                        && previous != stamp
                    {
                        self.after_turn(&previous);
                    }
                    running = self.deliver(&stamp, |worker| worker.handle(message));
                    drop(held);
                    last = Some(stamp);
                    if !running || self.env.cancelled.load(Ordering::Acquire) {
                        running = false;
                        break;
                    }
                }
                if running {
                    self.after_turn(&last.flatten());
                }
            }
            if running && !self.env.cancelled.load(Ordering::Acquire) {
                self.fire_due_timers();
            }
            for barrier in self.barriers.drain(..) {
                let _ = barrier.send(());
            }
            if !running {
                break;
            }
        }
    }

    fn engine(&mut self) -> Result<&mut Box<dyn ScriptEngine>, ScriptError> {
        if self.engine.is_none() {
            self.epoch += 1;
            let mut env = self.env.clone();
            env.epoch = self.epoch;
            let engine = self.factory.create(env)?;
            self.stats.engine_starts.fetch_add(1, Ordering::Relaxed);
            self.loaded.clear();
            self.timers.clear();
            self.retired_revisions = 0;
            for record in self.views.values_mut() {
                record.mounted = false;
            }
            self.engine = Some(engine);
        }
        self.engine
            .as_mut()
            .ok_or_else(|| ScriptError::internal("the script engine is unavailable"))
    }

    fn ensure_loaded(&mut self, specifier: &str) -> Result<(), ScriptError> {
        if self.loaded.contains(specifier) {
            return Ok(());
        }
        self.engine()?.load(specifier)?;
        self.loaded.insert(specifier.to_owned());
        Ok(())
    }

    fn handle(&mut self, message: WorkerMsg) -> bool {
        match message {
            WorkerMsg::Load { specifier, reply } => {
                let outcome = self.ensure_loaded(&specifier);
                self.check_poison(outcome.as_ref().err());
                let _ = reply.send(outcome);
            }
            WorkerMsg::Mount {
                view,
                spec,
                mailbox,
            } => {
                self.views.insert(
                    view,
                    ViewRecord {
                        spec,
                        mailbox,
                        mounted: false,
                        failed: false,
                        revision: 0,
                    },
                );
                self.mount_view(view);
            }
            WorkerMsg::Unmount { view } => {
                if self
                    .views
                    .remove(&view)
                    .is_some_and(|record| record.mounted)
                    && let Some(engine) = self.engine.as_mut()
                {
                    engine.unmount(view);
                }
                self.pending_render.remove(&view);
            }
            WorkerMsg::Reload { view } => {
                if self
                    .engine
                    .as_ref()
                    .is_some_and(|engine| engine.is_poisoned())
                {
                    self.engine = None;
                }
                self.next_revision += 1;
                self.retired_revisions += 1;
                if let Some(record) = self.views.get_mut(&view) {
                    record.failed = false;
                    record.revision = self.next_revision;
                }
                let recycled = if self.retired_revisions >= MAX_RETIRED_REVISIONS {
                    self.recycle_engine(view);
                    true
                } else {
                    false
                };
                let failed = self.mount_view(view);
                if !recycled && failed == Some(ErrorKind::OutOfMemory) {
                    self.recycle_engine(view);
                    let _ = self.mount_view(view);
                }
            }
            WorkerMsg::Event {
                view,
                generation,
                handler,
                payload,
                seq,
                ..
            } => {
                self.event_seq = self.event_seq.max(seq);
                self.stats.events.fetch_add(1, Ordering::Relaxed);
                let live = self
                    .views
                    .get(&view)
                    .is_some_and(|record| record.mounted && !record.failed);
                if live && let Some(engine) = self.engine.as_mut() {
                    let outcome = engine.dispatch(view, generation, handler, &payload);
                    if let Err(error) = outcome {
                        self.fail_view(view, error);
                    }
                }
            }
            WorkerMsg::Settle {
                epoch,
                call,
                outcome,
            } => {
                if epoch == self.epoch
                    && let Some(engine) = self.engine.as_mut()
                    && let Err(error) = engine.settle(call, outcome)
                {
                    self.fail_all(error);
                }
            }
            WorkerMsg::Emit {
                module,
                event,
                payload,
            } => {
                if let Some(engine) = self.engine.as_mut() {
                    match engine.emit(&module, &event, &payload) {
                        Ok(failures) => {
                            for (owner, error) in failures {
                                match owner {
                                    Some(view) => self.fail_view(view, error),
                                    None => self.fail_all(error),
                                }
                            }
                        }
                        Err(error) => self.fail_all(error),
                    }
                }
            }
            WorkerMsg::ScheduleTimer {
                epoch,
                id,
                delay_ms,
                repeat,
            } => {
                if epoch == self.epoch
                    && (self.timers.contains_key(&id) || self.timers.len() < MAX_TIMERS)
                {
                    let effective_ms = if repeat {
                        delay_ms.max(MIN_INTERVAL_MS)
                    } else {
                        delay_ms
                    };
                    let delay = Duration::from_millis(effective_ms);
                    self.timers.insert(
                        id,
                        TimerEntry {
                            deadline: Instant::now() + delay,
                            interval: repeat.then_some(delay),
                        },
                    );
                }
            }
            WorkerMsg::CancelTimer { epoch, id } => {
                if epoch == self.epoch {
                    self.timers.remove(&id);
                }
            }
            WorkerMsg::SetPalette(palette) => {
                self.cache.set_palette(palette);
                let live: Vec<ViewId> = self
                    .views
                    .iter()
                    .filter(|(_, record)| record.mounted && !record.failed)
                    .map(|(view, _)| *view)
                    .collect();
                for view in live {
                    self.mark_dirty(view);
                }
            }
            WorkerMsg::Barrier(reply) => self.barriers.push(reply),
            WorkerMsg::Shutdown => return false,
        }
        true
    }

    fn mount_view(&mut self, view: ViewId) -> Option<ErrorKind> {
        let record = self.views.get_mut(&view)?;
        let spec = record.spec.clone();
        let specifier = with_revision(&spec.specifier, record.revision);
        if std::mem::take(&mut record.mounted)
            && let Some(engine) = self.engine.as_mut()
        {
            engine.unmount(view);
        }
        self.pending_render.remove(&view);
        let generation_base = self.generation_floor;
        let outcome = (|| {
            self.ensure_loaded(&specifier)?;
            let engine = self.engine()?;
            let props = serde_json::to_string(&spec.props).unwrap_or_else(|_| "{}".to_owned());
            engine.mount(view, &specifier, &spec.export, &props, generation_base)
        })();
        match outcome {
            Ok(()) => {
                if let Some(record) = self.views.get_mut(&view) {
                    record.mounted = true;
                    record.failed = false;
                }
                self.mark_dirty(view);
                None
            }
            Err(error) => {
                let kind = error.kind;
                self.fail_view(view, error);
                Some(kind)
            }
        }
    }

    fn recycle_engine(&mut self, reloading: ViewId) {
        let live: Vec<ViewId> = self
            .views
            .iter()
            .filter(|(view, record)| **view != reloading && record.mounted && !record.failed)
            .map(|(view, _)| *view)
            .collect();
        self.engine = None;
        self.loaded.clear();
        self.timers.clear();
        self.retired_revisions = 0;
        self.pending_render.clear();
        for record in self.views.values_mut() {
            record.mounted = false;
        }
        for view in live {
            self.mount_view(view);
        }
    }

    fn after_turn(&mut self, turn: &DispatchStamp) {
        self.deliver(turn, |worker| {
            worker.collect_dirty();
            true
        });
        for _ in 0..MAX_CASCADE_RENDERS {
            if self.pending_render.is_empty() {
                return;
            }
            let mut groups: Vec<(DispatchStamp, Vec<ViewId>)> = Vec::new();
            for (view, stamp) in std::mem::take(&mut self.pending_render) {
                match groups.iter_mut().find(|(known, _)| *known == stamp) {
                    Some((_, views)) => views.push(view),
                    None => groups.push((stamp, vec![view])),
                }
            }
            for (stamp, views) in groups {
                self.deliver(&stamp, |worker| {
                    for view in views {
                        worker.render_commit(view);
                    }
                    worker.collect_dirty();
                    true
                });
            }
        }
        if !self.pending_render.is_empty() {
            log::warn!(
                target: "ardia_shell",
                "{} view(s) kept invalidating themselves for {MAX_CASCADE_RENDERS} renders; the rest waits for the next turn",
                self.pending_render.len()
            );
        }
    }

    fn collect_dirty(&mut self) {
        let Some(engine) = self.engine.as_mut() else {
            return;
        };
        match engine.take_dirty() {
            Ok(dirty) => {
                for view in dirty {
                    if self.views.contains_key(&view) {
                        self.mark_dirty(view);
                    }
                }
            }
            Err(error) => self.fail_all(error),
        }
    }

    fn render_commit(&mut self, view: ViewId) {
        let Some(record) = self.views.get(&view) else {
            return;
        };
        if !record.mounted || record.failed {
            return;
        }
        let max_nodes = self.env.limits.max_nodes;
        let Some(engine) = self.engine.as_mut() else {
            return;
        };
        let started = Instant::now();
        let rendered = engine.render(view);
        self.stats
            .js_renders
            .store(engine.render_calls(), Ordering::Release);
        let js_done = started.elapsed();
        let output = match rendered {
            Ok(output) => output,
            Err(error) => {
                self.fail_view(view, error);
                return;
            }
        };
        let mut snapshot = match Snapshot::from_wire(&output.wire, &mut self.cache, max_nodes) {
            Ok(snapshot) => snapshot,
            Err(message) => {
                self.fail_view(view, ScriptError::new(ErrorKind::Internal, message));
                return;
            }
        };
        snapshot.event_seq = self.event_seq;
        let total = started.elapsed();
        self.generation_floor = self.generation_floor.max(snapshot.generation);
        store_duration(&self.stats.last_js_render_ns, js_done);
        store_duration(&self.stats.last_snapshot_ns, total.saturating_sub(js_done));
        store_duration(&self.stats.last_invalidation_ns, total);
        self.stats.commits.fetch_add(1, Ordering::Release);
        if let Some(record) = self.views.get(&view) {
            record.mailbox.post(ViewUpdate::Live(Arc::new(snapshot)));
        }
    }

    fn fail_view(&mut self, view: ViewId, error: ScriptError) {
        self.stats.failures.fetch_add(1, Ordering::Relaxed);
        let poisoned = self
            .engine
            .as_ref()
            .is_some_and(|engine| engine.is_poisoned());
        if let Some(record) = self.views.get_mut(&view) {
            record.failed = true;
            record
                .mailbox
                .post(ViewUpdate::Failed(Arc::new(ViewFailure {
                    view,
                    error: error.clone(),
                })));
        }
        if poisoned {
            self.restart_after(error);
        }
    }

    fn fail_all(&mut self, error: ScriptError) {
        let views: Vec<ViewId> = self.views.keys().copied().collect();
        for view in views {
            if self.views.get(&view).is_some_and(|record| !record.failed) {
                self.fail_view(view, error.clone());
            }
        }
        self.check_poison(Some(&error));
    }

    fn check_poison(&mut self, error: Option<&ScriptError>) {
        if let Some(error) = error
            && self
                .engine
                .as_ref()
                .is_some_and(|engine| engine.is_poisoned())
        {
            self.restart_after(error.clone());
        }
    }

    fn restart_after(&mut self, error: ScriptError) {
        self.engine = None;
        self.loaded.clear();
        self.pending_render.clear();
        self.timers.clear();
        for (view, record) in self.views.iter_mut() {
            record.mounted = false;
            if !record.failed {
                record.failed = true;
                record
                    .mailbox
                    .post(ViewUpdate::Failed(Arc::new(ViewFailure {
                        view: *view,
                        error: ScriptError {
                            kind: error.kind,
                            message: format!("the shell runtime restarted: {}", error.message),
                            stack: None,
                        },
                    })));
            }
        }
    }
}

fn store_duration(slot: &AtomicU64, duration: Duration) {
    slot.store(
        u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX),
        Ordering::Release,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::StreamExt;

    #[test]
    fn a_flood_of_coalesced_pointer_events_leaves_room_for_clicks_and_keys() {
        let (tx, rx) = channel();
        let sink = EventSink {
            queue: Queue::new(tx, None),
            pending_events: Arc::new(AtomicUsize::new(0)),
            next_seq: Arc::new(AtomicU64::new(0)),
            view: 1,
        };
        let moved = serde_json::json!({ "x": 1.0, "y": 2.0 });
        let mut accepted = 0;
        while sink.send_coalesced(1, 1, &moved, Coalesce::Latest) {
            accepted += 1;
            assert!(accepted <= MAX_PENDING_EVENTS, "the flood never stops");
        }
        assert_eq!(accepted, MAX_PENDING_EVENTS - DISCRETE_EVENT_HEADROOM);
        assert!(!sink.send_coalesced(1, 1, &moved, Coalesce::SumScroll));
        assert!(
            sink.send(1, 1, &serde_json::json!({ "click": 1 })),
            "a click still lands after pointer moves hit their cap"
        );
        let mut discrete = 1;
        while sink.send(1, 1, &serde_json::json!({ "key": "a" })) {
            discrete += 1;
        }
        assert_eq!(discrete, DISCRETE_EVENT_HEADROOM);
        assert_eq!(rx.try_iter().count(), MAX_PENDING_EVENTS);
    }

    #[test]
    fn mailbox_keeps_the_latest_update_and_wakes_the_ui_pump() {
        let (waker, mut wakes) = futures::channel::mpsc::unbounded();
        let mailbox = Mailbox::new(Some(waker));
        mailbox.post(ViewUpdate::Live(Arc::new(Snapshot::empty(1))));
        mailbox.post(ViewUpdate::Live(Arc::new(Snapshot::empty(2))));
        assert_eq!(mailbox.posts(), 2);
        assert!(futures::executor::block_on(wakes.next()).is_some());
        match mailbox.take() {
            Some(ViewUpdate::Live(snapshot)) => assert_eq!(snapshot.generation, 2),
            _ => panic!("the latest snapshot is kept"),
        }
        assert!(mailbox.take().is_none());
    }

    fn event(view: ViewId, handler: HandlerId, payload: &str, coalesce: Coalesce) -> WorkerMsg {
        event_at(view, 1, handler, payload, coalesce)
    }

    fn event_at(
        view: ViewId,
        generation: u64,
        handler: HandlerId,
        payload: &str,
        coalesce: Coalesce,
    ) -> WorkerMsg {
        WorkerMsg::Event {
            view,
            generation,
            handler,
            payload: payload.to_owned(),
            coalesce,
            seq: 0,
        }
    }

    fn summary(messages: &[WorkerMsg]) -> Vec<(ViewId, u64, HandlerId, String)> {
        messages
            .iter()
            .filter_map(|message| match message {
                WorkerMsg::Event {
                    view,
                    generation,
                    handler,
                    payload,
                    ..
                } => Some((*view, *generation, *handler, payload.clone())),
                _ => None,
            })
            .collect()
    }

    fn scroll(dx: f64, dy: f64, unit: &str) -> String {
        serde_json::json!({ "dx": dx, "dy": dy, "unit": unit }).to_string()
    }

    fn delta(payload: &str) -> (f64, f64) {
        let value: JsonValue = serde_json::from_str(payload).unwrap();
        (value["dx"].as_f64().unwrap(), value["dy"].as_f64().unwrap())
    }

    #[test]
    fn coalescing_keeps_the_latest_move_and_sums_scrolls_between_discrete_events() {
        let kept = summary(&coalesce(vec![
            event(1, 0, r#"{"x":1}"#, Coalesce::Latest),
            event(1, 0, r#"{"x":2}"#, Coalesce::Latest),
            event(2, 0, r#"{"x":7}"#, Coalesce::Latest),
            event(1, 3, &scroll(1.0, 2.0, "pixels"), Coalesce::SumScroll),
            event(1, 3, &scroll(4.0, -1.0, "pixels"), Coalesce::SumScroll),
        ]));
        assert_eq!(kept.len(), 3, "{kept:?}");
        assert_eq!(kept[0], (1, 1, 0, r#"{"x":2}"#.to_owned()));
        assert_eq!(kept[1], (2, 1, 0, r#"{"x":7}"#.to_owned()));
        assert_eq!(delta(&kept[2].3), (5.0, 1.0));
    }

    #[test]
    fn discrete_events_and_other_messages_are_coalescing_boundaries() {
        let kept = summary(&coalesce(vec![
            event(1, 0, r#"{"x":1}"#, Coalesce::Latest),
            event(1, 9, "{}", Coalesce::Never),
            event(1, 0, r#"{"x":2}"#, Coalesce::Latest),
            event(1, 3, &scroll(1.0, 1.0, "pixels"), Coalesce::SumScroll),
            WorkerMsg::Emit {
                module: Arc::from("ardia/feed"),
                event: Arc::from("tick"),
                payload: "1".to_owned(),
            },
            event(1, 3, &scroll(2.0, 2.0, "pixels"), Coalesce::SumScroll),
            event(2, 5, "{}", Coalesce::Never),
            event(1, 3, &scroll(4.0, 4.0, "pixels"), Coalesce::SumScroll),
        ]));
        let order: Vec<(ViewId, HandlerId)> = kept
            .iter()
            .map(|(view, _, handler, _)| (*view, *handler))
            .collect();
        assert_eq!(
            order,
            vec![(1, 0), (1, 9), (1, 0), (1, 3), (1, 3), (2, 5), (1, 3)]
        );
        assert_eq!(kept[0].3, r#"{"x":1}"#);
        assert_eq!(kept[2].3, r#"{"x":2}"#);
        assert_eq!(delta(&kept[3].3), (1.0, 1.0));
        assert_eq!(delta(&kept[4].3), (2.0, 2.0));
        assert_eq!(delta(&kept[6].3), (4.0, 4.0));
    }

    #[test]
    fn coalescing_never_merges_across_generations_modes_or_scroll_units() {
        let kept = summary(&coalesce(vec![
            event_at(1, 1, 3, &scroll(1.0, 0.0, "pixels"), Coalesce::SumScroll),
            event_at(1, 2, 3, &scroll(2.0, 0.0, "pixels"), Coalesce::SumScroll),
            event_at(1, 2, 3, &scroll(3.0, 0.0, "lines"), Coalesce::SumScroll),
            event_at(1, 2, 3, r#"{"x":1}"#, Coalesce::Latest),
            event_at(1, 1, 0, r#"{"x":1}"#, Coalesce::Latest),
            event_at(1, 2, 0, r#"{"x":2}"#, Coalesce::Latest),
        ]));
        assert_eq!(kept.len(), 6, "{kept:?}");
        assert_eq!((kept[0].1, delta(&kept[0].3)), (1, (1.0, 0.0)));
        assert_eq!((kept[1].1, delta(&kept[1].3)), (2, (2.0, 0.0)));
        assert_eq!((kept[2].1, delta(&kept[2].3)), (2, (3.0, 0.0)));
        assert_eq!(kept[3].3, r#"{"x":1}"#);
        assert_eq!((kept[4].1, kept[5].1), (1, 2));
    }

    #[test]
    fn a_modifier_change_starts_a_new_scroll_batch() {
        let delta = |control| {
            serde_json::json!({
                "dx": 0.0, "dy": 2.0, "unit": "lines", "modifiers": { "control": control }
            })
            .to_string()
        };
        assert!(sum_scroll(&delta(false), &delta(true)).is_none());
        assert!(sum_scroll(&delta(true), &delta(true)).is_some());
    }

    #[test]
    fn scrolls_queued_under_different_consent_are_never_summed() {
        let stamped = |stamp: Option<&str>, dx: f64| Queued {
            stamp: stamp.map(Arc::from),
            held: None,
            message: event(1, 3, &scroll(dx, 0.0, "pixels"), Coalesce::SumScroll),
        };
        let kept: Vec<WorkerMsg> = coalesce(vec![
            stamped(None, 1.0),
            stamped(None, 2.0),
            stamped(Some("opted in"), 4.0),
            stamped(Some("opted in"), 8.0),
        ])
        .into_iter()
        .map(|queued| queued.message)
        .collect();
        let kept = summary(&kept);
        assert_eq!(kept.len(), 2, "{kept:?}");
        assert_eq!(delta(&kept[0].3), (3.0, 0.0));
        assert_eq!(delta(&kept[1].3), (12.0, 0.0));
    }

    #[test]
    fn hostile_scroll_payloads_are_kept_apart_and_never_panic() {
        let hostile = [
            "[1,2]",
            "5",
            "null",
            "\"text\"",
            "not json",
            r#"{"dx":"1","dy":2}"#,
            r#"{"dy":2}"#,
            r#"{"dx":1e308,"dy":0}"#,
        ];
        for payload in hostile {
            let batch = vec![
                event(1, 3, payload, Coalesce::SumScroll),
                event(1, 3, &scroll(1.0, 1.0, "pixels"), Coalesce::SumScroll),
                event(1, 3, payload, Coalesce::SumScroll),
            ];
            let kept = summary(&coalesce(batch));
            assert_eq!(kept.len(), 3, "{payload}: {kept:?}");
            assert_eq!(kept[0].3, payload);
            assert_eq!(kept[2].3, payload);
        }
        assert_eq!(
            sum_scroll(r#"{"dx":1e308,"dy":0}"#, r#"{"dx":1e308,"dy":0}"#),
            None
        );
        let clamped = sum_scroll(
            r#"{"dx":9e5,"dy":0,"unit":"pixels","x":4}"#,
            r#"{"dx":9e5,"dy":0,"unit":"pixels","x":5}"#,
        )
        .unwrap();
        let value: JsonValue = serde_json::from_str(&clamped).unwrap();
        assert_eq!(value["dx"].as_f64(), Some(1.0e6));
        assert_eq!(value["x"].as_u64(), Some(5));
    }

    #[test]
    fn a_worker_without_views_answers_barriers_and_shuts_down() {
        let runtime = ShellRuntime::spawn(RuntimeConfig::memory(MemorySource::new())).unwrap();
        assert!(runtime.barrier(Duration::from_secs(30)));
        let error = runtime
            .load_blocking("missing.js", Duration::from_secs(30))
            .unwrap_err();
        assert_eq!(error.kind, ErrorKind::Link, "{}", error.message);
        assert!(runtime.shutdown(Duration::from_secs(30)));
        assert!(!runtime.barrier(Duration::from_millis(50)));
    }

    #[test]
    fn shutdown_interrupts_a_long_turn_and_runs_on_exit() {
        let exited = Arc::new(AtomicBool::new(false));
        let exited_flag = Arc::clone(&exited);
        let (entered_tx, entered_rx) = sync_channel(1);
        let source = MemorySource::new();
        source.insert(
            "spin.js",
            r#"import { entered } from "test/probe"; entered(); while (true) {}"#,
        );
        let probe =
            HostModule::new("test/probe").sync_fn("entered", crate::Signature::new(), move |_| {
                let _ = entered_tx.send(());
                Ok(JsonValue::Null)
            });
        let config = RuntimeConfig::memory(source)
            .host_module(probe)
            .limits(EngineLimits {
                turn_budget: Duration::from_secs(10),
                ..EngineLimits::default()
            })
            .on_exit(move || {
                exited_flag.store(true, Ordering::Release);
            });
        let runtime = ShellRuntime::spawn(config).unwrap();
        let loader = runtime.clone();
        let handle =
            std::thread::spawn(move || loader.load_blocking("spin.js", Duration::from_secs(10)));
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let started = Instant::now();
        assert!(runtime.shutdown(Duration::from_secs(2)));
        assert!(started.elapsed() < Duration::from_secs(2));
        assert!(exited.load(Ordering::Acquire));
        let _ = handle.join();
    }
}
