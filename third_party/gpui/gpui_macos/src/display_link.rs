//! Frame pacing for macOS windows.
//!
//! CVDisplayLink has no safe teardown: `CVDisplayLinkStop` merely flags the
//! link's io thread to exit "soon" and returns immediately, and there is no
//! way to learn when (or whether) a final output callback has finished. Two
//! crash classes came from ignoring this:
//!
//! * releasing the link after `stop` let the still-running io thread read the
//!   freed link's internals (segfault in `CVHWTime::reset`, fixed by leaking
//!   the link in #32116);
//! * releasing the dispatch source that the output callback dereferenced via
//!   its context pointer let a straggler callback read freed memory (segfault
//!   in `dispatch_source_merge_data`, Sentry issue ZED-7XR).
//!
//! Instead of leaking one link and one source per teardown (and teardown
//! happens on every resize tick, activation, and occlusion change), we keep a
//! single immortal `CVDisplayLink` per display in a static registry and have
//! windows subscribe to it:
//!
//! * Links are created lazily and never released, so the release race cannot
//!   occur. The output callback's context is the display id (an integer, not
//!   a pointer), and the only memory the callback dereferences is the static
//!   registry, so a straggler callback after `stop` is a harmless no-op.
//! * Each window owns one dispatch source for the life of the window. On
//!   window close it is removed from the registry under the lock (making it
//!   unreachable from the callback), cancelled, and genuinely released.
//! * A display's link runs iff it has subscribers; windows never start or
//!   stop links directly, so interleaved starts/stops of windows sharing a
//!   display cannot conflict.
//!
//! One tradeoff of immortal entries: a link created for a given
//! `CGDirectDisplayID` is reused forever, including after the display is
//! unplugged and one reappears with the same id, or after mode/refresh-rate
//! changes. `CVDisplayLink` looks up display timing dynamically, so a cached
//! link keeps pacing correctly; if that ever proves untrue the fix is to
//! also refresh entries from a display-reconfiguration callback, not to
//! release links (which would reintroduce the teardown race).
//!
//! Lock ordering: the output callback runs on the link's io thread and takes
//! the registry lock, possibly while holding CVDisplayLink-internal locks. To
//! avoid a lock cycle through those (undocumented) internals, we never call a
//! CoreVideo function while holding the registry lock. Registry mutations and
//! link start/stop happen on the main thread only, which keeps the `running`
//! flag and the link's actual state consistent without holding the lock
//! across the calls.
//!
//! `std::sync::Mutex` rather than `parking_lot` is deliberate: on macOS it is
//! currently backed by `os_unfair_lock`, whose priority donation resolves
//! inversions between the high-priority io thread and the main thread. (That
//! is a std implementation detail, not a guarantee; if it changes, the cost
//! is added latency under contention, not incorrectness.)

mod gesture_mode;
mod gesture_timer;
mod input_latency;
mod metal_frame_source;
mod vsync_clock;

pub use gesture_mode::{GesturePhase, GesturePresenter, GestureTransition};
pub use input_latency::{
    DeferredInput, FrameTimes, InputKind, InputLatencyLog, LatencySink, PendingInput,
};
pub use metal_frame_source::MetalFrameSource;

use crate::main_thread_marker;
use anyhow::Result;
use block2::RcBlock;
use core_graphics::display::CGDirectDisplayID;
use dispatch2::{
    _dispatch_source_type_data_add, DispatchObject, DispatchQueue, DispatchRetained, DispatchSource,
};
use gpui::{FrameRequestSource, PlatformFrameSignal};
use gpui_util::ResultExt;
use objc2::{
    msg_send,
    runtime::{AnyObject, ProtocolObject},
};
use objc2_quartz_core::{CACurrentMediaTime, CAMetalDisplayLinkUpdate, CAMetalDrawable};
use scheduler::Instant;
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, btree_map},
    ffi::c_void,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

static REGISTRY: Mutex<Registry> = Mutex::new(Registry::new());

struct Registry {
    displays: BTreeMap<CGDirectDisplayID, DisplayEntry>,
    next_subscriber_id: u64,
}

impl Registry {
    const fn new() -> Self {
        Registry {
            displays: BTreeMap::new(),
            next_subscriber_id: 0,
        }
    }
}

struct DisplayEntry {
    link: sys::DisplayLink,
    running: bool,
    subscribers: Vec<DisplayLinkSubscriber>,
}

struct DisplayLinkSubscriber {
    id: SubscriberId,
    frame_requests: DispatchRetained<DispatchSource>,
    signal: Arc<PlatformFrameSignal>,
}

// SAFETY: Both fields wrapping raw pointers are refcounted handles to
// thread-safe objects that are valid on any thread: `sys::DisplayLink` to a
// CoreVideo object, and each subscriber's `DispatchRetained<DispatchSource>`
// to a GCD object (which the display's io thread really does use, calling
// `merge_data` from the output callback). All mutation of the entry itself
// is serialized by the registry lock.
unsafe impl Send for DisplayEntry {}

#[derive(Copy, Clone, PartialEq, Eq)]
struct SubscriberId(u64);

fn lock_registry() -> MutexGuard<'static, Registry> {
    // Proceeding past poison is safe here (the map's invariants hold after
    // any partial mutation), and panicking instead would abort the process
    // when this is reached from the extern "C" output callback.
    REGISTRY.lock().unwrap_or_else(PoisonError::into_inner)
}

fn debug_assert_main_thread() {
    debug_assert!(
        main_thread_marker().is_some(),
        "display link registry mutations must happen on the main thread; \
         the registry's lock ordering and state consistency depend on it"
    );
}

unsafe extern "C" fn display_link_output_callback(
    _display_link_out: *mut sys::CVDisplayLink,
    current_time: *const sys::CVTimeStamp,
    _output_time: *const sys::CVTimeStamp,
    _flags_in: i64,
    _flags_out: *mut i64,
    display_id: *mut c_void,
) -> i32 {
    let signal_at = PlatformFrameSignal::capture(|| {
        // Instant cannot be constructed from Mach ticks, so sample both clock domains.
        let current_host_time = objc2_core_video::CVGetCurrentHostTime();
        let received_at = Instant::now();
        let host_clock_frequency = objc2_core_video::CVGetHostClockFrequency();
        // SAFETY: CoreVideo owns this timestamp for the lifetime of the callback.
        let current_time = unsafe { current_time.as_ref() };
        frame_request_instant(
            current_time,
            current_host_time,
            host_clock_frequency,
            received_at,
        )
    });
    let display_id = display_id as usize as CGDirectDisplayID;
    let registry = lock_registry();
    if let Some(entry) = registry.displays.get(&display_id) {
        for subscriber in &entry.subscribers {
            if let Some(signal_at) = signal_at {
                subscriber
                    .signal
                    .record(signal_at, FrameRequestSource::NativeCallback);
            }
            subscriber.frame_requests.merge_data(1);
        }
    }
    0
}

/// Maps a CoreVideo host timestamp using a paired clock sample.
///
/// Invalid timestamps or clock conversions fall back to callback receipt time.
fn frame_request_instant(
    timestamp: Option<&sys::CVTimeStamp>,
    current_host_time: u64,
    host_clock_frequency: f64,
    received_at: Instant,
) -> Instant {
    let Some(timestamp) = timestamp.filter(|timestamp| {
        timestamp.version == 0 && timestamp.flags & sys::kCVTimeStampHostTimeValid != 0
    }) else {
        return received_at;
    };
    if !host_clock_frequency.is_finite() || host_clock_frequency <= 0.0 {
        return received_at;
    }
    current_host_time
        .checked_sub(timestamp.host_time)
        .and_then(|elapsed_ticks| {
            Duration::try_from_secs_f64(elapsed_ticks as f64 / host_clock_frequency).ok()
        })
        .and_then(|elapsed| received_at.checked_sub(elapsed))
        .unwrap_or(received_at)
}

fn subscribe(
    display_id: CGDirectDisplayID,
    frame_requests: DispatchRetained<DispatchSource>,
    signal: Arc<PlatformFrameSignal>,
) -> Result<SubscriberId> {
    debug_assert_main_thread();

    let needs_link = !lock_registry().displays.contains_key(&display_id);
    let new_link = if needs_link {
        // Created outside the registry lock; see the lock ordering note above.
        Some(unsafe {
            sys::DisplayLink::new(
                display_id,
                display_link_output_callback,
                display_id as usize as *mut c_void,
            )?
        })
    } else {
        None
    };

    let (subscriber_id, link_to_start) = {
        let mut registry = lock_registry();
        let registry = &mut *registry;
        let subscriber_id = SubscriberId(registry.next_subscriber_id);
        registry.next_subscriber_id += 1;
        let entry = match (registry.displays.entry(display_id), new_link) {
            // If an entry appeared since the check above, dropping `new_link`
            // is safe: a never-started link has no io thread, so releasing it
            // doesn't race.
            (btree_map::Entry::Occupied(entry), _) => entry.into_mut(),
            (btree_map::Entry::Vacant(vacant), Some(link)) => vacant.insert(DisplayEntry {
                link,
                running: false,
                subscribers: Vec::new(),
            }),
            (btree_map::Entry::Vacant(_), None) => {
                // Entries are never removed, so an entry observed above cannot
                // have disappeared while subscriptions stay on the main thread.
                anyhow::bail!("display link registry entry vanished for display {display_id}");
            }
        };
        entry.subscribers.push(DisplayLinkSubscriber {
            id: subscriber_id,
            frame_requests,
            signal,
        });
        let link_to_start = if entry.running {
            None
        } else {
            entry.running = true;
            // Clone the refcounted handle so the CVDisplayLinkStart call can
            // happen after the lock is released.
            Some(entry.link.clone())
        };
        (subscriber_id, link_to_start)
    };

    if let Some(mut link) = link_to_start {
        if let Err(error) = unsafe { link.start() } {
            let mut registry = lock_registry();
            if let Some(entry) = registry.displays.get_mut(&display_id) {
                entry.running = false;
                entry.subscribers.retain(|subscriber| {
                    if subscriber.id == subscriber_id {
                        subscriber.signal.take();
                        false
                    } else {
                        true
                    }
                });
            }
            return Err(error);
        }
    }

    Ok(subscriber_id)
}

fn unsubscribe(display_id: CGDirectDisplayID, subscriber_id: SubscriberId) {
    debug_assert_main_thread();

    let link_to_stop = {
        let mut registry = lock_registry();
        let Some(entry) = registry.displays.get_mut(&display_id) else {
            return;
        };
        entry
            .subscribers
            .retain(|subscriber| subscriber.id != subscriber_id);
        if entry.subscribers.is_empty() && entry.running {
            entry.running = false;
            Some(entry.link.clone())
        } else {
            None
        }
    };

    if let Some(mut link) = link_to_stop {
        // A final output callback can still fire after this returns; it finds
        // no subscribers for this display and does nothing.
        unsafe { link.stop().log_err() };
    }
}

mod demand;
pub(crate) use demand::FrameDemand;

#[derive(Default)]
pub struct MetalFrames {
    source: RefCell<Option<MetalFrameSource>>,
    pub(crate) demand: std::rc::Rc<FrameDemand>,
    /// Whether the last event dispatch invalidated the window.
    dispatch_invalidated: Cell<bool>,
    latency_log: RefCell<Option<InputLatencyLog>>,
    gesture: Option<GestureFrames>,
}

pub struct DeferredGesture {
    started: f64,
    committed: Arc<AtomicU64>,
}

const GESTURE_PRESENT_ENV: &str = "ARDIA_GPUI_GESTURE_PRESENT";
const FALLBACK_REFRESH_INTERVAL: f64 = 1.0 / 60.0;
const GESTURE_RETRY_DELAY: f64 = 0.001;

fn tick_delay(until: f64, interval: f64) -> f64 {
    if until < Duration::from_nanos(1).as_secs_f64() {
        return GESTURE_RETRY_DELAY;
    }
    until.min(interval.max(GESTURE_RETRY_DELAY))
}

/// Synchronous presentation during trackpad gestures. See [`GesturePresenter`].
#[derive(Default)]
struct GestureFrames {
    presenter: RefCell<GesturePresenter>,
    wanted: Cell<bool>,
    tick_at: Cell<Option<f64>>,
    timer: RefCell<Option<gpui::Task<()>>>,
    frame_timer: RefCell<Option<gesture_timer::GestureTimer>>,
    refresh_interval: Cell<f64>,
    frame_started: Cell<f64>,
    frame_committed: RefCell<Arc<AtomicU64>>,
    displayed: Arc<Mutex<Vec<(f64, f64)>>>,
    has_displayed: Arc<AtomicBool>,
}

impl GestureFrames {
    fn observe_displayed_frames(&self) {
        if !self.has_displayed.load(Ordering::Acquire) {
            return;
        }
        let displayed = {
            let mut guard = self
                .displayed
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            self.has_displayed.store(false, Ordering::Release);
            std::mem::take(&mut *guard)
        };
        if displayed.is_empty() {
            return;
        }
        let mut presenter = self.presenter.borrow_mut();
        for (committed, presented) in displayed {
            presenter.observe_display(committed, presented);
        }
    }

    fn watch_display(&self, drawable: &ProtocolObject<dyn CAMetalDrawable>) {
        let committed = self.frame_committed.borrow().clone();
        let displayed = self.displayed.clone();
        let has_displayed = self.has_displayed.clone();
        let handler = RcBlock::new(move |presented: *mut AnyObject| {
            let committed = f64::from_bits(committed.load(Ordering::Relaxed));
            if presented.is_null() || committed <= 0.0 {
                return;
            }
            let presented_time: f64 = unsafe { msg_send![presented, presentedTime] };
            if presented_time > 0.0 {
                let mut guard = displayed.lock().unwrap_or_else(PoisonError::into_inner);
                guard.push((committed, presented_time));
                has_displayed.store(true, Ordering::Release);
            }
        });
        let _: () = unsafe { msg_send![drawable, addPresentedHandler: &*handler] };
    }
}

fn gesture_present_enabled(value: Option<&str>) -> bool {
    value.is_none_or(|value| value.trim() != "0")
}

fn gesture_frames_for(value: Option<&str>) -> Option<GestureFrames> {
    if !gesture_present_enabled(value) {
        return None;
    }
    let presenter = if value.is_none_or(|value| value.trim() == "eager") {
        GesturePresenter::default()
    } else {
        GesturePresenter::deferring_to_material_motion()
    };
    Some(GestureFrames {
        presenter: RefCell::new(presenter),
        ..GestureFrames::default()
    })
}

impl MetalFrames {
    /// Frames for a new window, logging input latency when the environment
    /// names a log.
    pub fn from_env() -> Self {
        let gesture_present = std::env::var(GESTURE_PRESENT_ENV).ok();
        Self {
            latency_log: RefCell::new(InputLatencyLog::from_env()),
            gesture: gesture_frames_for(gesture_present.as_deref()),
            ..Self::default()
        }
    }

    pub fn supports_gesture_present(&self) -> bool {
        self.gesture.is_some()
    }

    /// Whether gesture mode is on for this window.
    pub fn is_in_gesture_mode(&self) -> bool {
        self.gesture
            .as_ref()
            .is_some_and(|gesture| gesture.presenter.borrow().is_active())
    }

    pub fn note_material_motion(&self) {
        if let Some(gesture) = &self.gesture {
            gesture
                .presenter
                .borrow_mut()
                .note_material_motion(host_time_seconds());
        }
    }

    pub(crate) fn continue_gesture_motion(&self) {
        if let Some(gesture) = &self.gesture {
            gesture
                .presenter
                .borrow_mut()
                .continue_motion(host_time_seconds());
        }
    }

    pub fn enter_material_motion_mode(
        &self,
        renderer: &mut crate::renderer::Renderer,
        refresh_interval: f64,
    ) -> bool {
        let Some(gesture) = &self.gesture else {
            return false;
        };
        if self.is_attached() && gesture.presenter.borrow().is_active() {
            gesture.presenter.borrow_mut().abandon();
        }
        let transition = gesture
            .presenter
            .borrow_mut()
            .enter_for_material_motion(host_time_seconds());
        if transition == GestureTransition::Enter {
            self.enter_gesture_mode(renderer, refresh_interval);
            true
        } else {
            false
        }
    }

    pub fn mark_gesture_wanted(&self) {
        if let Some(gesture) = &self.gesture {
            gesture.wanted.set(true);
        }
    }

    pub fn set_refresh_interval(&self, refresh_interval: f64) {
        if let Some(source) = self.source.borrow().as_ref() {
            source.set_refresh_interval(refresh_interval);
        }
        if let Some(gesture) = &self.gesture {
            let interval = if refresh_interval.is_finite() && refresh_interval > 0.0 {
                refresh_interval
            } else {
                FALLBACK_REFRESH_INTERVAL
            };
            gesture.refresh_interval.set(interval);
        }
    }

    pub fn abandon_gesture_mode(&self) {
        if let Some(gesture) = &self.gesture {
            gesture.presenter.borrow_mut().abandon();
            gesture.wanted.set(false);
            gesture.timer.take();
            gesture.frame_timer.take();
            gesture.tick_at.set(None);
        }
    }

    pub fn deferred_gesture(&self) -> Option<DeferredGesture> {
        let gesture = self.gesture.as_ref()?;
        gesture
            .presenter
            .borrow()
            .is_active()
            .then(|| DeferredGesture {
                started: gesture.frame_started.get(),
                committed: gesture.frame_committed.borrow().clone(),
            })
    }

    pub fn record_deferred_gesture_present(&self, frame: DeferredGesture) {
        if let Some(gesture) = &self.gesture {
            let committed = host_time_seconds();
            frame
                .committed
                .store(committed.to_bits(), Ordering::Relaxed);
            gesture
                .presenter
                .borrow_mut()
                .presented_after_handoff(frame.started, committed);
        }
    }

    /// Starts an event's dispatch, which [`Self::end_dispatch`] ends with
    /// whether the event itself invalidated the window. A frame GPUI asked for
    /// earlier stays wanted.
    pub fn begin_dispatch(&self) {
        self.dispatch_invalidated.set(false);
        if let Some(log) = &*self.latency_log.borrow() {
            log.begin_dispatch();
        }
    }

    /// Ends an event's dispatch that `invalidated` the window or not. An
    /// input recorded for a dispatch that changed nothing stops waiting for a
    /// frame.
    pub fn end_dispatch(&self, invalidated: bool) {
        self.dispatch_invalidated.set(invalidated);
        if invalidated && let Some(gesture) = &self.gesture {
            gesture.wanted.set(true);
        }
        if let Some(log) = &*self.latency_log.borrow() {
            log.end_dispatch(invalidated);
        }
    }

    /// Records a dispatched event of `phase`, returning how presentation changes.
    pub fn gesture_after_event(&self, phase: GesturePhase) -> GestureTransition {
        let Some(gesture) = &self.gesture else {
            return GestureTransition::Stay;
        };
        if self.is_attached() && gesture.presenter.borrow().is_active() {
            gesture.presenter.borrow_mut().abandon();
        }
        gesture.presenter.borrow_mut().after_event(
            host_time_seconds(),
            phase,
            self.dispatch_invalidated.get(),
        )
    }

    /// Detaches the display link and presents with the Core Animation
    /// transaction, pacing frames at `refresh_interval` seconds.
    pub fn enter_gesture_mode(
        &self,
        renderer: &mut crate::renderer::Renderer,
        refresh_interval: f64,
    ) {
        self.replace(None);
        renderer.set_display_link_attached(false);
        renderer.set_presents_with_transaction(true);
        if let Some(gesture) = &self.gesture {
            let interval = if refresh_interval.is_finite() && refresh_interval > 0.0 {
                refresh_interval
            } else {
                FALLBACK_REFRESH_INTERVAL
            };
            gesture.refresh_interval.set(interval);
        }
    }

    /// Stops presenting with the Core Animation transaction. The caller then
    /// starts the display link again.
    pub fn exit_gesture_mode(&self, renderer: &mut crate::renderer::Renderer) {
        renderer.set_presents_with_transaction(false);
    }

    /// Whether a gesture frame may present now: GPUI wants one, the window is
    /// in gesture mode with its link detached, and none presented this refresh.
    pub fn gesture_frame_due(&self) -> bool {
        self.gesture_frame_due_at(host_time_seconds())
    }

    fn gesture_frame_due_at(&self, now: f64) -> bool {
        let Some(gesture) = &self.gesture else {
            return false;
        };
        gesture.observe_displayed_frames();
        !self.is_attached()
            && gesture.wanted.get()
            && gesture
                .presenter
                .borrow()
                .may_present(now, gesture.refresh_interval.get())
    }

    pub(crate) fn watch_gesture_display(&self, drawable: &ProtocolObject<dyn CAMetalDrawable>) {
        if let Some(gesture) = &self.gesture
            && gesture.presenter.borrow().is_active()
        {
            gesture.watch_display(drawable);
        }
    }

    pub(crate) fn begin_gesture_frame(&self) {
        let now = host_time_seconds();
        self.begin_frame();
        if let Some(gesture) = &self.gesture {
            gesture.wanted.set(false);
            gesture.frame_started.set(now);
            gesture.frame_committed.replace(Arc::default());
        }
        if let Some(log) = &*self.latency_log.borrow() {
            let frame = FrameTimes {
                update_start: now,
                target: None,
            };
            log.begin_frame(frame);
        }
    }

    pub fn end_gesture_frame(&self, used_drawable: bool, deferred: bool) {
        let Some(gesture) = &self.gesture else {
            return;
        };
        if used_drawable && !deferred {
            let committed = host_time_seconds();
            gesture
                .frame_committed
                .borrow()
                .store(committed.to_bits(), Ordering::Relaxed);
            gesture
                .presenter
                .borrow_mut()
                .presented(gesture.frame_started.get(), committed);
        } else if deferred {
            gesture
                .presenter
                .borrow_mut()
                .claimed(gesture.frame_started.get());
        }
        if let Some(log) = &*self.latency_log.borrow() {
            log.end_frame(used_drawable, !used_drawable && !gesture.wanted.get());
        }
    }

    /// Checks whether the gesture is over, returning [`GestureTransition::Exit`]
    /// when the window should present with its display link again.
    pub fn gesture_tick(&self) -> GestureTransition {
        let Some(gesture) = &self.gesture else {
            return GestureTransition::Stay;
        };
        if self.is_attached() {
            gesture.presenter.borrow_mut().abandon();
            return GestureTransition::Stay;
        }
        let transition = gesture.presenter.borrow_mut().tick(host_time_seconds());
        if transition == GestureTransition::Exit && gesture.wanted.get() {
            self.demand.request();
        }
        transition
    }

    pub fn schedule_gesture_tick(&self) -> Option<Duration> {
        self.schedule_gesture_tick_at(host_time_seconds())
    }

    fn schedule_gesture_tick_at(&self, now: f64) -> Option<Duration> {
        let gesture = self.gesture.as_ref()?;
        gesture.observe_displayed_frames();
        let presenter = gesture.presenter.borrow();
        if !presenter.is_active() {
            return None;
        }
        let interval = gesture.refresh_interval.get();
        let deadline = presenter.deadline();
        let (at, delay) = if gesture.wanted.get() {
            let next = presenter.next_present_at(now, interval).min(deadline);
            let delay = tick_delay(next - now, interval);
            (now + delay, delay)
        } else {
            (deadline, (deadline - now).max(GESTURE_RETRY_DELAY))
        };
        if gesture
            .tick_at
            .get()
            .is_some_and(|scheduled| scheduled == at || (gesture.wanted.get() && scheduled < at))
        {
            return None;
        }
        gesture.tick_at.set(Some(at));
        Some(Duration::from_secs_f64(delay))
    }

    pub(crate) fn arm_gesture_frame(
        &self,
        delay: Duration,
    ) -> Option<futures::channel::oneshot::Receiver<()>> {
        let gesture = self.gesture.as_ref()?;
        if !gesture.wanted.get() {
            return None;
        }
        let mut timer = gesture.frame_timer.borrow_mut();
        Some(
            timer
                .get_or_insert_with(gesture_timer::GestureTimer::new)
                .arm(delay),
        )
    }

    pub fn set_gesture_timer(&self, timer: gpui::Task<()>) {
        if let Some(gesture) = &self.gesture {
            gesture.timer.replace(Some(timer));
        }
    }

    pub fn gesture_tick_fired(&self) {
        if let Some(gesture) = &self.gesture {
            gesture.tick_at.set(None);
        }
    }

    /// Sends presentations of inputs to `sink` as well as the latency log
    /// file, or stops with `None`. Inputs are only tracked while one of them
    /// is open.
    pub fn set_latency_sink(&self, sink: Option<Arc<LatencySink>>) {
        let mut log = self.latency_log.borrow_mut();
        *log = InputLatencyLog::with_sink(log.take(), sink);
    }

    /// Records an input for the latency log, if one is open.
    pub fn record_input(&self, kind: InputKind, timestamp: f64) {
        if let Some(log) = &*self.latency_log.borrow() {
            log.record_input(PendingInput {
                kind,
                timestamp,
                received: host_time_seconds(),
            });
        }
    }

    pub(crate) fn has_follow_up(&self) -> bool {
        self.demand.has_follow_up(
            self.source
                .borrow()
                .as_ref()
                .is_some_and(MetalFrameSource::is_paused),
        )
    }

    pub(crate) fn retry_update(&self) {
        self.demand.reset_link();
        self.wake();
    }

    pub fn replace(&self, source: Option<MetalFrameSource>) {
        self.demand.reset_link();
        let previous = std::mem::replace(&mut *self.source.borrow_mut(), source);
        drop(previous);
        if self.demand.pending()
            && let Some(source) = self.source.borrow().as_ref()
        {
            source.set_paused(false);
        }
    }

    pub fn is_attached(&self) -> bool {
        self.source.borrow().is_some()
    }

    pub fn is_paused(&self) -> bool {
        self.source
            .try_borrow()
            .is_ok_and(|source| source.as_ref().is_some_and(MetalFrameSource::is_paused))
    }

    pub fn wake(&self) {
        let resume = self.demand.request();
        if let Some(gesture) = &self.gesture {
            gesture.wanted.set(true);
        }
        if resume
            && let Ok(source) = self.source.try_borrow()
            && let Some(source) = source.as_ref()
        {
            source.set_paused(false);
        }
    }

    pub fn begin_frame(&self) {
        self.demand.take();
    }

    /// Logs when this update's drawable presents, if the latency log is open
    /// and an input is waiting for it.
    pub fn watch_presentation(&self, update: &CAMetalDisplayLinkUpdate) {
        if let Some(log) = &*self.latency_log.borrow() {
            let frame = FrameTimes {
                update_start: host_time_seconds(),
                target: Some(update.targetPresentationTimestamp()),
            };
            log.begin_frame(frame);
        }
    }

    pub(crate) fn begin_commit_frame(&self) {
        if let Some(log) = &*self.latency_log.borrow() {
            log.begin_frame(FrameTimes {
                update_start: host_time_seconds(),
                target: None,
            });
        }
    }

    pub(crate) fn end_commit_frame(&self, drew: bool, idle: bool) {
        if let Some(log) = &*self.latency_log.borrow() {
            log.end_frame(drew, idle);
        }
    }

    pub(crate) fn latency_log(&self) -> std::cell::Ref<'_, Option<InputLatencyLog>> {
        self.latency_log.borrow()
    }

    pub fn debug_state(&self) -> serde_json::Value {
        let paused = self
            .source
            .try_borrow()
            .ok()
            .and_then(|source| source.as_ref().map(MetalFrameSource::is_paused));
        let frame_latency = self
            .source
            .try_borrow()
            .ok()
            .and_then(|source| source.as_ref().map(MetalFrameSource::frame_latency));
        serde_json::json!({
            "kind": "CAMetalDisplayLink",
            "attached": self.is_attached(),
            "paused": paused,
            "frame_latency": frame_latency,
            "latency_log": self
                .latency_log
                .try_borrow()
                .is_ok_and(|log| log.as_ref().is_some_and(InputLatencyLog::writes_file)),
            "gesture_present": self.gesture.is_some(),
            "gesture_mode": self.is_in_gesture_mode(),
            "woken": self.demand.pending(),
        })
    }

    pub fn end_frame(&self, used_drawable: bool) -> bool {
        self.end_update(used_drawable, false)
    }

    pub fn end_update(&self, used_drawable: bool, retry: bool) -> bool {
        let pause = self.demand.end_update(used_drawable);
        if pause && let Some(source) = self.source.borrow().as_ref() {
            source.set_paused(true);
        }
        if let Some(log) = &*self.latency_log.borrow() {
            log.end_frame(used_drawable, pause && !retry);
        }
        pause
    }
}

fn host_time_seconds() -> f64 {
    CACurrentMediaTime()
}

/// The host time `seconds`, as from an event timestamp or a display link, as
/// an [`Instant`].
pub fn host_time_instant(seconds: f64) -> Option<Instant> {
    input_latency::instant_at(seconds, host_time_seconds(), Instant::now())
}

/// The current host time and [`Instant`], for converting a batch of host times.
pub fn host_time_now() -> (f64, Instant) {
    (host_time_seconds(), Instant::now())
}

/// A per-window source of frame requests, paced by the display the window is
/// on. The wrapped dispatch source coalesces vsync ticks from the display's
/// io thread and invokes `callback(data)` on the main queue.
pub struct WindowFrameSource {
    frame_requests: DispatchRetained<DispatchSource>,
    display_id: Option<CGDirectDisplayID>,
    registration: Option<SubscriberId>,
    signal: Arc<PlatformFrameSignal>,
}

impl WindowFrameSource {
    pub fn new(data: *mut c_void, callback: extern "C" fn(*mut c_void)) -> Self {
        let frame_requests = unsafe {
            let frame_requests = DispatchSource::new(
                &raw const _dispatch_source_type_data_add as *mut _,
                0,
                0,
                Some(DispatchQueue::main()),
            );
            frame_requests.set_context(data);
            frame_requests.set_event_handler_f(callback);
            // Resume before this source can ever be dropped: destroying a
            // suspended dispatch source is undefined behavior (#50875).
            frame_requests.resume();
            frame_requests
        };
        Self {
            frame_requests,
            display_id: None,
            registration: None,
            signal: Arc::new(PlatformFrameSignal::new()),
        }
    }

    pub fn is_attached(&self) -> bool {
        self.display_id.is_some()
    }

    pub fn start(&mut self, display_id: CGDirectDisplayID, requested: bool) -> Result<()> {
        self.stop();
        self.display_id = Some(display_id);
        if requested {
            self.wake()?;
        }
        Ok(())
    }

    pub fn wake(&mut self) -> Result<()> {
        if self.registration.is_none()
            && let Some(display_id) = self.display_id
        {
            self.registration = Some(subscribe(
                display_id,
                self.frame_requests.clone(),
                self.signal.clone(),
            )?);
        }
        Ok(())
    }

    pub fn debug_state(&self) -> serde_json::Value {
        serde_json::json!({
            "kind": "CVDisplayLink",
            "attached": self.is_attached(),
            "paused": self.registration.is_none(),
            "display_id": self.display_id,
        })
    }

    pub fn is_running(&self) -> bool {
        self.registration.is_some()
    }

    pub fn take_signal(&self) -> Option<(Instant, FrameRequestSource)> {
        self.signal.take()
    }

    pub fn stop(&mut self) {
        self.pause();
        self.display_id = None;
    }

    pub fn pause(&mut self) {
        if let (Some(display_id), Some(subscriber_id)) = (self.display_id, self.registration.take())
        {
            unsubscribe(display_id, subscriber_id);
        }
        self.signal.take();
    }
}

impl Drop for WindowFrameSource {
    fn drop(&mut self) {
        self.stop();
        // Unsubscribing makes this source unreachable from the output
        // callback, so unlike before (ZED-7XR) it is safe to actually release
        // it. Cancelling first guarantees the event handler never runs again;
        // its context points at the window's native view, which may be
        // deallocated after this.
        self.frame_requests.cancel();
    }
}

mod sys {
    //! Derived from display-link crate under the following license:
    //! <https://github.com/BrainiumLLC/display-link/blob/master/LICENSE-MIT>
    //! Apple docs: [CVDisplayLink](https://developer.apple.com/documentation/corevideo/cvdisplaylinkoutputcallback?language=objc)
    #![allow(dead_code, non_upper_case_globals)]

    use anyhow::Result;
    use core_graphics::display::CGDirectDisplayID;
    use foreign_types::{ForeignType, foreign_type};
    use std::{
        ffi::c_void,
        fmt::{self, Debug, Formatter},
    };

    #[derive(Debug)]
    pub enum CVDisplayLink {}

    foreign_type! {
        pub unsafe type DisplayLink {
            type CType = CVDisplayLink;
            fn drop = CVDisplayLinkRelease;
            fn clone = CVDisplayLinkRetain;
        }
    }

    impl Debug for DisplayLink {
        fn fmt(&self, formatter: &mut Formatter) -> fmt::Result {
            formatter
                .debug_tuple("DisplayLink")
                .field(&self.as_ptr())
                .finish()
        }
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub(crate) struct CVTimeStamp {
        pub version: u32,
        pub video_time_scale: i32,
        pub video_time: i64,
        pub host_time: u64,
        pub rate_scalar: f64,
        pub video_refresh_period: i64,
        pub smpte_time: CVSMPTETime,
        pub flags: u64,
        pub reserved: u64,
    }

    pub type CVTimeStampFlags = u64;

    pub const kCVTimeStampVideoTimeValid: CVTimeStampFlags = 1 << 0;
    pub const kCVTimeStampHostTimeValid: CVTimeStampFlags = 1 << 1;
    pub const kCVTimeStampSMPTETimeValid: CVTimeStampFlags = 1 << 2;
    pub const kCVTimeStampVideoRefreshPeriodValid: CVTimeStampFlags = 1 << 3;
    pub const kCVTimeStampRateScalarValid: CVTimeStampFlags = 1 << 4;
    pub const kCVTimeStampTopField: CVTimeStampFlags = 1 << 16;
    pub const kCVTimeStampBottomField: CVTimeStampFlags = 1 << 17;
    pub const kCVTimeStampVideoHostTimeValid: CVTimeStampFlags =
        kCVTimeStampVideoTimeValid | kCVTimeStampHostTimeValid;
    pub const kCVTimeStampIsInterlaced: CVTimeStampFlags =
        kCVTimeStampTopField | kCVTimeStampBottomField;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub(crate) struct CVSMPTETime {
        pub subframes: i16,
        pub subframe_divisor: i16,
        pub counter: u32,
        pub time_type: u32,
        pub flags: u32,
        pub hours: i16,
        pub minutes: i16,
        pub seconds: i16,
        pub frames: i16,
    }

    pub type CVSMPTETimeType = u32;

    pub const kCVSMPTETimeType24: CVSMPTETimeType = 0;
    pub const kCVSMPTETimeType25: CVSMPTETimeType = 1;
    pub const kCVSMPTETimeType30Drop: CVSMPTETimeType = 2;
    pub const kCVSMPTETimeType30: CVSMPTETimeType = 3;
    pub const kCVSMPTETimeType2997: CVSMPTETimeType = 4;
    pub const kCVSMPTETimeType2997Drop: CVSMPTETimeType = 5;
    pub const kCVSMPTETimeType60: CVSMPTETimeType = 6;
    pub const kCVSMPTETimeType5994: CVSMPTETimeType = 7;

    pub type CVSMPTETimeFlags = u32;

    pub const kCVSMPTETimeValid: CVSMPTETimeFlags = 1 << 0;
    pub const kCVSMPTETimeRunning: CVSMPTETimeFlags = 1 << 1;

    pub type CVDisplayLinkOutputCallback = unsafe extern "C" fn(
        display_link_out: *mut CVDisplayLink,
        // A pointer to the current timestamp. This represents the timestamp when the callback is called.
        current_time: *const CVTimeStamp,
        // A pointer to the output timestamp. This represents the timestamp for when the frame will be displayed.
        output_time: *const CVTimeStamp,
        // Unused
        flags_in: i64,
        // Unused
        flags_out: *mut i64,
        // A pointer to app-defined data.
        display_link_context: *mut c_void,
    ) -> i32;

    #[link(name = "CoreFoundation", kind = "framework")]
    #[link(name = "CoreVideo", kind = "framework")]
    #[allow(improper_ctypes, unknown_lints, clippy::duplicated_attributes)]
    unsafe extern "C" {
        pub fn CVDisplayLinkCreateWithActiveCGDisplays(
            display_link_out: *mut *mut CVDisplayLink,
        ) -> i32;
        pub fn CVDisplayLinkSetCurrentCGDisplay(
            display_link: &mut DisplayLinkRef,
            display_id: u32,
        ) -> i32;
        pub fn CVDisplayLinkSetOutputCallback(
            display_link: &mut DisplayLinkRef,
            callback: CVDisplayLinkOutputCallback,
            user_info: *mut c_void,
        ) -> i32;
        pub fn CVDisplayLinkStart(display_link: &mut DisplayLinkRef) -> i32;
        pub fn CVDisplayLinkStop(display_link: &mut DisplayLinkRef) -> i32;
        pub fn CVDisplayLinkRelease(display_link: *mut CVDisplayLink);
        pub fn CVDisplayLinkRetain(display_link: *mut CVDisplayLink) -> *mut CVDisplayLink;
    }

    impl DisplayLink {
        /// Apple docs: [CVDisplayLinkCreateWithCGDisplay](https://developer.apple.com/documentation/corevideo/1456981-cvdisplaylinkcreatewithcgdisplay?language=objc)
        pub unsafe fn new(
            display_id: CGDirectDisplayID,
            callback: CVDisplayLinkOutputCallback,
            user_info: *mut c_void,
        ) -> Result<Self> {
            unsafe {
                let mut display_link: *mut CVDisplayLink = 0 as _;

                let code = CVDisplayLinkCreateWithActiveCGDisplays(&mut display_link);
                anyhow::ensure!(code == 0, "could not create display link, code: {}", code);

                let mut display_link = DisplayLink::from_ptr(display_link);

                let code = CVDisplayLinkSetOutputCallback(&mut display_link, callback, user_info);
                anyhow::ensure!(code == 0, "could not set output callback, code: {}", code);

                let code = CVDisplayLinkSetCurrentCGDisplay(&mut display_link, display_id);
                anyhow::ensure!(
                    code == 0,
                    "could not assign display to display link, code: {}",
                    code
                );

                Ok(display_link)
            }
        }
    }

    impl DisplayLinkRef {
        /// Apple docs: [CVDisplayLinkStart](https://developer.apple.com/documentation/corevideo/1457193-cvdisplaylinkstart?language=objc)
        pub unsafe fn start(&mut self) -> Result<()> {
            unsafe {
                let code = CVDisplayLinkStart(self);
                anyhow::ensure!(code == 0, "could not start display link, code: {}", code);
                Ok(())
            }
        }

        /// Apple docs: [CVDisplayLinkStop](https://developer.apple.com/documentation/corevideo/1457281-cvdisplaylinkstop?language=objc)
        pub unsafe fn stop(&mut self) -> Result<()> {
            unsafe {
                let code = CVDisplayLinkStop(self);
                anyhow::ensure!(code == 0, "could not stop display link, code: {}", code);
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2::AnyThread;
    use objc2_quartz_core::CAMetalDisplayLink;

    #[test]
    fn metal_frames_pause_after_the_last_draw_and_keep_animation_and_retry_wakes() {
        let frames = MetalFrames::default();

        frames.begin_frame();
        assert!(frames.end_frame(true));

        frames.begin_frame();
        frames.wake();
        assert!(!frames.end_frame(true));

        frames.begin_frame();
        frames.wake();
        assert!(
            !frames.end_frame(false),
            "a wake during the update, like a throttled frame's retry, keeps it running"
        );

        frames.wake();
        frames.begin_frame();
        assert!(
            frames.end_frame(false),
            "a wake before the update was served by it"
        );

        frames.begin_frame();
        assert!(frames.end_frame(false), "an idle update pauses the link");
    }

    #[test]
    fn a_gesture_tick_delay_never_panics_on_an_unusable_interval() {
        assert_eq!(tick_delay(0.004, 1.0 / 60.0), 0.004);
        assert_eq!(tick_delay(-1.0, 1.0 / 60.0), 0.001);
        assert_eq!(tick_delay(0.4e-9, 1.0 / 120.0), 0.001);
        assert_eq!(tick_delay(0.0003, 1.0 / 120.0), 0.0003);
        assert_eq!(tick_delay(1.0, 1.0 / 60.0), 1.0 / 60.0);
        assert_eq!(tick_delay(0.004, 0.0), 0.001);
        assert_eq!(tick_delay(f64::NAN, 1.0 / 60.0), 1.0 / 60.0);
        assert!(tick_delay(0.004, f64::NAN).is_finite());
    }

    #[test]
    fn only_a_successful_link_frame_with_continuing_demand_can_take_a_commit() {
        let frames = MetalFrames::default();
        frames.wake();
        assert!(!frames.has_follow_up());
        for _ in 0..120 {
            frames.begin_frame();
            frames.wake();
            frames.end_frame(true);
            assert!(frames.has_follow_up());
        }
        frames.retry_update();
        assert!(!frames.has_follow_up());
        assert!(frames.demand.pending());
        frames.begin_frame();
        frames.wake();
        frames.end_frame(true);
        frames.begin_frame();
        frames.wake();
        frames.end_update(false, true);
        assert!(!frames.has_follow_up());
        frames.begin_frame();
        frames.end_frame(true);
        frames.wake();
        assert!(!frames.has_follow_up());
        frames.begin_frame();
        frames.wake();
        frames.end_frame(true);
        frames.replace(None);
        assert!(!frames.has_follow_up());
    }

    fn gesture_frames() -> MetalFrames {
        MetalFrames {
            gesture: Some(GestureFrames::default()),
            ..MetalFrames::default()
        }
    }

    #[test]
    fn a_submillisecond_gesture_deadline_keeps_the_full_draw_budget_at_120_hz() {
        let frames = gesture_frames();
        let gesture = frames.gesture.as_ref().unwrap();
        let interval = 1.0 / 120.0;
        let display_latency = 0.003;
        let now = 1.005;
        gesture.refresh_interval.set(interval);
        {
            let mut presenter = gesture.presenter.borrow_mut();
            presenter.after_event(0.999, GesturePhase::Moving, true);
            presenter.observe_display(1.0 - display_latency, 1.0);
            presenter.presented(0.999, now);
        }
        frames.wake();
        assert!(!frames.gesture_frame_due_at(now));
        let wait = frames.schedule_gesture_tick_at(now).unwrap();
        let start = now + wait.as_secs_f64();
        assert!(frames.gesture_frame_due_at(start));
        let draw_time = 0.0079;
        assert!(start + draw_time + display_latency <= 1.0 + 2.0 * interval);
        frames.gesture_tick_fired();
        assert_eq!(
            frames.schedule_gesture_tick_at(start),
            Some(Duration::from_millis(1))
        );
    }

    #[test]
    fn idle_gesture_sleeps_to_its_deadline_and_a_wake_preempts_it() {
        let frames = gesture_frames();
        let gesture = frames.gesture.as_ref().unwrap();
        gesture.refresh_interval.set(1.0 / 120.);
        gesture
            .presenter
            .borrow_mut()
            .after_event(1., GesturePhase::Moving, true);
        assert_eq!(
            frames.schedule_gesture_tick_at(1.),
            Some(Duration::from_millis(100))
        );
        gesture
            .presenter
            .borrow_mut()
            .after_event(1.01, GesturePhase::Finished, false);
        assert_eq!(
            frames.schedule_gesture_tick_at(1.01),
            Some(Duration::from_millis(50))
        );
        assert_eq!(frames.schedule_gesture_tick_at(1.02), None);
        frames.wake();
        assert_eq!(
            frames.schedule_gesture_tick_at(1.02),
            Some(Duration::from_millis(1))
        );
    }

    #[test]
    fn idle_core_video_source_does_not_subscribe_and_detached_wakes_do_nothing() {
        extern "C" fn callback(_: *mut c_void) {}
        let mut source = WindowFrameSource::new(std::ptr::null_mut(), callback);
        source.start(42, false).unwrap();
        assert!(!source.is_running());
        assert_eq!(source.display_id, Some(42));
        source.stop();
        source.wake().unwrap();
        assert!(!source.is_running());
        assert!(source.display_id.is_none());
    }

    #[test]
    fn direct_capture_ticks_continuously_but_a_gpui_window_can_sleep_and_resume() {
        let demand = FrameDemand::for_capture(true);
        for _ in 0..30 {
            assert!(demand.take());
        }
        demand.use_frame_waker();
        assert!(!demand.pending());
        assert!(demand.request());
        assert!(demand.take());
        assert!(!demand.pending());
        assert!(!FrameDemand::for_capture(false).pending());
    }

    #[test]
    fn frame_source_switches_preserve_pending_work_and_coalesce_wakes() {
        let frames = MetalFrames::default();
        let demand = frames.demand.clone();
        frames.wake();
        frames.replace(None);
        assert!(demand.take());
        assert!(!demand.pending());
        assert!(demand.request());
        assert!(!demand.request());
        assert!(!frames.end_frame(true));
        frames.begin_frame();
        assert!(frames.end_frame(true));
        assert!(!demand.take());
    }

    #[test]
    fn gesture_present_is_on_unless_turned_off() {
        assert!(gesture_present_enabled(None));
        assert!(gesture_present_enabled(Some("1")));
        assert!(!gesture_present_enabled(Some("0")));
        assert!(!gesture_present_enabled(Some(" 0 ")));
        let frames = MetalFrames::default();
        frames.begin_dispatch();
        frames.end_dispatch(true);
        assert_eq!(
            frames.gesture_after_event(GesturePhase::Moving),
            GestureTransition::Stay,
            "frames without gesture present never enter"
        );
    }

    #[test]
    fn phased_gestures_enter_eagerly_by_default_and_can_defer_to_material_motion() {
        let dirty_scroll = |value: Option<&str>| {
            let frames = MetalFrames {
                gesture: gesture_frames_for(value),
                ..MetalFrames::default()
            };
            frames.begin_dispatch();
            frames.end_dispatch(true);
            frames.gesture_after_event(GesturePhase::Moving)
        };
        assert_eq!(dirty_scroll(None), GestureTransition::Enter);
        assert_eq!(dirty_scroll(Some("1")), GestureTransition::Stay);
        assert_eq!(dirty_scroll(Some(" eager ")), GestureTransition::Enter);
        assert_eq!(dirty_scroll(Some("0")), GestureTransition::Stay);
        assert!(gesture_frames_for(Some("0")).is_none());
    }

    #[test]
    fn overlapping_gestures_commit_only_the_drawable_that_was_presented() {
        let frames = gesture_frames();
        frames.begin_dispatch();
        frames.end_dispatch(true);
        frames.gesture_after_event(GesturePhase::Moving);
        let gesture = frames.gesture.as_ref().unwrap();
        let first = frames.deferred_gesture().unwrap();
        let committed = first.committed.clone();
        gesture.frame_committed.replace(Arc::new(AtomicU64::new(0)));
        frames.record_deferred_gesture_present(first);
        assert_ne!(committed.load(Ordering::Relaxed), 0);
        assert_eq!(gesture.frame_committed.borrow().load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_frame_presented_after_its_gpu_handoff_keeps_its_refresh_slot() {
        let interval = 1.0 / 120.0;
        for handoff in [0.0015, 0.004, 0.007] {
            let frames = gesture_frames();
            frames.begin_dispatch();
            frames.end_dispatch(true);
            frames.gesture_after_event(GesturePhase::Moving);
            let gesture = frames.gesture.as_ref().unwrap();
            let started = host_time_seconds() - handoff;
            gesture.frame_started.set(started);
            frames.record_deferred_gesture_present(frames.deferred_gesture().unwrap());
            let presenter = gesture.presenter.borrow();
            assert!(
                presenter.may_present(started + interval, interval),
                "{handoff}"
            );
            assert!(!presenter.may_present(started + interval - 0.002, interval));
            assert!(
                (presenter.next_present_at(started + 0.0001, interval) - (started + interval))
                    .abs()
                    < 1e-9,
                "a {handoff} s handoff pushed the next refresh slot"
            );
        }
    }

    #[test]
    fn a_frame_still_with_the_gpu_holds_its_refresh_slot() {
        let interval = 1.0 / 120.0;
        let frames = gesture_frames();
        frames.begin_dispatch();
        frames.end_dispatch(true);
        frames.gesture_after_event(GesturePhase::Moving);
        let gesture = frames.gesture.as_ref().unwrap();
        frames.begin_gesture_frame();
        let started = gesture.frame_started.get();
        frames.end_gesture_frame(false, true);
        let presenter = gesture.presenter.borrow();
        for elapsed in [0.0, 0.002, 0.005, interval - 0.0015] {
            assert!(
                !presenter.may_present(started + elapsed, interval),
                "a second frame {elapsed} s into the refresh would replace one the GPU hasn't shown"
            );
        }
        assert!(presenter.may_present(started + interval, interval));
    }

    #[test]
    fn a_scroll_that_invalidates_the_window_enters_gesture_mode() {
        let frames = gesture_frames();
        frames.wake();
        frames.begin_dispatch();
        frames.end_dispatch(false);
        assert_eq!(
            frames.gesture_after_event(GesturePhase::Moving),
            GestureTransition::Stay,
            "a wake outside the dispatch doesn't count"
        );
        frames.begin_dispatch();
        frames.end_dispatch(true);
        assert_eq!(
            frames.gesture_after_event(GesturePhase::Moving),
            GestureTransition::Enter
        );
        assert!(frames.is_in_gesture_mode());
    }

    #[test]
    fn a_scroll_that_changes_an_already_dirty_window_enters_gesture_mode() {
        let frames = gesture_frames();
        frames.wake();
        frames.begin_dispatch();
        frames.end_dispatch(true);
        assert_eq!(
            frames.gesture_after_event(GesturePhase::Moving),
            GestureTransition::Enter,
            "the invalidator wakes only on a clean-to-dirty change, so the event's own invalidation decides"
        );
    }

    #[test]
    fn gesture_frames_present_once_per_refresh_and_only_when_wanted() {
        let frames = gesture_frames();
        frames.begin_dispatch();
        frames.end_dispatch(true);
        frames.gesture_after_event(GesturePhase::Moving);
        let mut renderer =
            crate::renderer::MetalRenderer::new(Default::default(), false, false).unwrap();
        frames.enter_gesture_mode(&mut renderer, 10.0);
        assert!(frames.gesture_frame_due());
        frames
            .gesture
            .as_ref()
            .unwrap()
            .presenter
            .borrow_mut()
            .presented(host_time_seconds(), host_time_seconds());
        frames.gesture.as_ref().unwrap().wanted.set(false);
        frames.wake();
        assert!(
            !frames.gesture_frame_due(),
            "a frame already presented this refresh, so the next one waits"
        );
        assert!(frames.schedule_gesture_tick().is_some());
        assert_eq!(frames.schedule_gesture_tick(), None, "one timer at a time");
        frames.gesture_tick_fired();
        assert!(frames.schedule_gesture_tick().is_some());
    }

    #[test]
    fn a_throttled_gesture_frame_survives_the_gesture_ending() {
        let frames = gesture_frames();
        frames.begin_dispatch();
        frames.end_dispatch(true);
        frames.gesture_after_event(GesturePhase::Moving);
        let mut renderer =
            crate::renderer::MetalRenderer::new(Default::default(), false, false).unwrap();
        let refresh = 0.004;
        frames.enter_gesture_mode(&mut renderer, refresh);
        let gesture = frames.gesture.as_ref().unwrap();
        gesture.presenter.borrow_mut().presented(1.0, 1.0);
        gesture.wanted.set(false);

        frames.begin_dispatch();
        frames.end_dispatch(true);
        frames.gesture_after_event(GesturePhase::Moving);
        assert!(
            !frames.gesture_frame_due_at(1.0),
            "the frame waits for the next refresh"
        );

        frames.begin_dispatch();
        assert_eq!(
            frames.gesture_after_event(GesturePhase::Finished),
            GestureTransition::Stay
        );
        assert!(
            frames.gesture_frame_due_at(1.0 + refresh),
            "an end event that dirties nothing keeps the frame GPUI still wants"
        );
    }

    #[test]
    fn a_gesture_frame_that_draws_nothing_is_not_a_present() {
        let frames = gesture_frames();
        frames.begin_dispatch();
        frames.end_dispatch(true);
        frames.gesture_after_event(GesturePhase::Moving);
        let mut renderer =
            crate::renderer::MetalRenderer::new(Default::default(), false, false).unwrap();
        frames.enter_gesture_mode(&mut renderer, 10.0);
        frames.end_gesture_frame(false, false);
        frames.wake();
        assert!(frames.gesture_frame_due());
        let gesture = frames.gesture.as_ref().unwrap();
        gesture.frame_started.set(host_time_seconds());
        frames.end_gesture_frame(true, false);
        assert!(
            !frames.gesture_frame_due(),
            "the frame counts from when it started drawing"
        );
    }

    #[test]
    fn gesture_mode_detaches_the_link_and_presents_with_the_transaction() {
        let frames = gesture_frames();
        let mut renderer =
            crate::renderer::MetalRenderer::new(Default::default(), false, false).unwrap();
        renderer.set_display_link_attached(true);
        frames.enter_gesture_mode(&mut renderer, 1.0 / 120.0);
        assert!(!frames.is_attached());
        assert!(!renderer.is_display_link_attached());
        assert!(renderer.presents_with_transaction());
        assert!(
            renderer.layer().unwrap().presentsWithTransaction(),
            "the layer presents with the transaction too"
        );
        frames.exit_gesture_mode(&mut renderer);
        assert!(!renderer.presents_with_transaction());
        assert!(!renderer.layer().unwrap().presentsWithTransaction());
    }

    #[test]
    fn a_renderer_draws_normally_after_its_display_link_is_invalidated() {
        if !MetalFrameSource::is_available() {
            return;
        }
        let mut renderer =
            crate::renderer::MetalRenderer::new(Default::default(), false, false).unwrap();
        renderer.update_drawable_size(gpui::size(gpui::DevicePixels(64), gpui::DevicePixels(64)));
        let layer = renderer.layer().expect("window renderer has a layer");
        // The link is never added to a run loop: attaching it to the layer is
        // the state under test.
        let link = CAMetalDisplayLink::initWithMetalLayer(CAMetalDisplayLink::alloc(), layer);
        renderer.set_display_link_attached(true);
        assert!(
            renderer.draw(&gpui::Scene::default()).is_none(),
            "an attached renderer waits for the link's drawable"
        );

        link.invalidate();
        renderer.set_display_link_attached(false);
        let frame = renderer
            .draw(&gpui::Scene::default())
            .expect("the detached renderer draws");
        crate::renderer::wait_until_rendered(&frame).expect("the detached frame renders");
    }

    #[test]
    fn host_timestamp_preserves_request_age_at_different_clock_rates() {
        let received_at = Instant::now();
        for (host_time, current_host_time, frequency, age) in [
            (4_000_000, 10_000_000, 1e9, Duration::from_millis(6)),
            (1_760_000, 2_000_000, 24e6, Duration::from_millis(10)),
        ] {
            let timestamp = timestamp(host_time);
            assert_eq!(
                frame_request_instant(Some(&timestamp), current_host_time, frequency, received_at),
                received_at - age,
            );
        }
    }

    #[test]
    fn invalid_host_timestamps_fall_back_to_receipt_time() {
        let received_at = Instant::now();
        let valid = timestamp(1_000);
        let mut missing_host_time = valid;
        missing_host_time.flags = 0;
        let mut unknown_version = valid;
        unknown_version.version = 1;
        for timestamp in [None, Some(&missing_host_time), Some(&unknown_version)] {
            assert_eq!(
                frame_request_instant(timestamp, 2_000, 1e9, received_at),
                received_at,
            );
        }
        assert_eq!(
            frame_request_instant(Some(&valid), 999, 1e9, received_at),
            received_at,
        );
        for frequency in [0.0, -1.0, f64::NAN, f64::INFINITY, f64::MIN_POSITIVE] {
            assert_eq!(
                frame_request_instant(Some(&valid), 2_000, frequency, received_at),
                received_at,
            );
        }
    }

    #[test]
    fn host_time_matches_system_uptime() {
        let media = host_time_seconds();
        let uptime = objc2_foundation::NSProcessInfo::processInfo().systemUptime();
        assert!(
            (media - uptime).abs() < 0.05,
            "CACurrentMediaTime ({media}) diverged from systemUptime ({uptime})"
        );
    }

    fn timestamp(host_time: u64) -> sys::CVTimeStamp {
        sys::CVTimeStamp {
            host_time,
            flags: sys::kCVTimeStampHostTimeValid,
            ..Default::default()
        }
    }
}
