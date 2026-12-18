//! Drawables for frames drawn outside a display link's update.
//!
//! `nextDrawable` blocks while every drawable is in flight, so it runs with
//! the window's lock released: AppKit hit testing and other callbacks only try
//! the lock and would otherwise fail for as long as it blocks.

use super::{MacWindowState, renderer::Renderer};
use dispatch2::{DispatchQoS, DispatchQueue, GlobalQueueIdentifier};
use gpui_apple::display_link::is_bound_to_retiring_link;
use objc2::{Message, rc::Retained};
use objc2_quartz_core::CAMetalLayer;
use parking_lot::Mutex;
use std::{
    panic::AssertUnwindSafe,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

pub(super) use gpui_apple::drawable::Drawable;

/// What a frame drawn outside a display link's update draws into.
pub(super) enum FrameDrawable {
    /// A display link supplies the drawable, or the renderer has no layer.
    Supplied,
    /// A drawable taken from the layer with the lock released.
    Acquired(Drawable),
    /// The layer had no drawable to give.
    Unavailable,
}

/// Runs `prepare` with `state` locked and then `acquire` with it unlocked.
/// Returns `None` when `prepare` does.
fn with_unlocked<S, L, R>(
    state: &Mutex<S>,
    prepare: impl FnOnce(&mut S) -> Option<L>,
    acquire: impl FnOnce(L) -> Option<R>,
) -> Option<R> {
    let prepared = prepare(&mut state.lock())?;
    acquire(prepared)
}

pub(super) const IMMEDIATE_DRAWABLE_WAIT: Duration = Duration::from_millis(17);
pub(super) const FRAME_DRAWABLE_WAIT: Duration = Duration::from_millis(4);

fn frame_drawable_wait(in_live_resize: bool, has_frame_driver: bool) -> Duration {
    if in_live_resize || !has_frame_driver {
        IMMEDIATE_DRAWABLE_WAIT
    } else {
        FRAME_DRAWABLE_WAIT
    }
}

#[derive(Clone, Default)]
pub(super) struct Acquisition {
    pending: Arc<AtomicBool>,
}

struct LayerRequest(Retained<CAMetalLayer>);
struct Acquired(Option<Drawable>);

unsafe impl Send for LayerRequest {}
unsafe impl Send for Acquired {}

impl LayerRequest {
    fn acquire(self) -> Acquired {
        objc2::rc::autoreleasepool(|_| Acquired(gpui_apple::drawable::next_drawable(&self.0)))
    }
}

struct ClearsPending(Arc<AtomicBool>);

impl Drop for ClearsPending {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl Acquisition {
    pub(super) fn is_pending(&self) -> bool {
        self.pending.load(Ordering::Acquire)
    }

    pub(super) fn acquire(
        &self,
        layer: Retained<CAMetalLayer>,
        wait: Duration,
    ) -> Option<Drawable> {
        let request = LayerRequest(layer);
        self.run(wait, move || request.acquire())?.0
    }

    fn run<T: Send + 'static>(
        &self,
        wait: Duration,
        acquire: impl FnOnce() -> T + Send + 'static,
    ) -> Option<T> {
        if self.pending.swap(true, Ordering::AcqRel) {
            return None;
        }
        let pending = ClearsPending(self.pending.clone());
        let (sender, receiver) = mpsc::sync_channel(1);
        let queue = DispatchQueue::global_queue(GlobalQueueIdentifier::QualityOfService(
            DispatchQoS::UserInteractive,
        ));
        queue.exec_async(move || {
            let result = std::panic::catch_unwind(AssertUnwindSafe(acquire));
            drop(pending);
            if let Ok(result) = result {
                let _ = sender.send(result);
            }
        });
        receiver.recv_timeout(wait).ok()
    }
}

pub(super) fn immediate(
    window_state: &Mutex<MacWindowState>,
    prepare: impl FnOnce(&mut MacWindowState) -> bool,
) -> Option<Drawable> {
    with_unlocked(
        window_state,
        |state| {
            state.request_frame_callback.as_ref()?;
            if !prepare(state) || state.deferred_presents.len() >= MAX_DEFERRED_DRAWABLES {
                return None;
            }
            let layer = state.renderer.layer()?;
            if is_bound_to_retiring_link(layer) {
                return None;
            }
            Some((state.drawable_acquisition.clone(), layer.retain()))
        },
        |(acquisition, layer)| acquisition.acquire(layer, IMMEDIATE_DRAWABLE_WAIT),
    )
}

const MAX_DEFERRED_DRAWABLES: usize = 3;

enum DrawableNeed {
    Supplied,
    Unavailable,
    Acquire(Acquisition, Retained<CAMetalLayer>, Duration),
}

pub(super) fn next_drawable(window_state: &Mutex<MacWindowState>) -> FrameDrawable {
    let need = {
        let state = window_state.lock();
        if state.renderer.is_display_link_attached() {
            DrawableNeed::Supplied
        } else if state.drawable_acquisition.is_pending()
            || state.deferred_presents.len() >= MAX_DEFERRED_DRAWABLES
            || (state.in_frame_callback && !state.deferred_presents.is_empty())
        {
            DrawableNeed::Unavailable
        } else {
            match state.renderer.layer() {
                Some(layer) if is_bound_to_retiring_link(layer) => DrawableNeed::Unavailable,
                Some(layer) => DrawableNeed::Acquire(
                    state.drawable_acquisition.clone(),
                    layer.retain(),
                    frame_drawable_wait(
                        state.native_window().inLiveResize(),
                        state.request_frame_callback.is_some()
                            || state.in_frame_callback
                            || state.in_commit_frame,
                    ),
                ),
                None => DrawableNeed::Supplied,
            }
        }
    };
    resolve(need)
}

fn resolve(need: DrawableNeed) -> FrameDrawable {
    match need {
        DrawableNeed::Supplied => FrameDrawable::Supplied,
        DrawableNeed::Unavailable => FrameDrawable::Unavailable,
        DrawableNeed::Acquire(acquisition, layer, wait) => match acquisition.acquire(layer, wait) {
            Some(drawable) => FrameDrawable::Acquired(drawable),
            None => FrameDrawable::Unavailable,
        },
    }
}

/// Draws `scene` into `drawable` the way a display link's frame would, then
/// leaves the renderer detached again.
pub(super) fn draw_into(renderer: &mut Renderer, drawable: Drawable, scene: &gpui::Scene) -> bool {
    renderer.set_display_link_attached(true);
    renderer.set_frame_drawable(Some(drawable));
    let drew = renderer.draw(scene).is_some();
    renderer.set_frame_drawable(None);
    renderer.set_display_link_attached(false);
    drew
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stalled_layer_returns_unavailable_while_the_worker_is_still_waiting() {
        use objc2::{
            class, msg_send,
            runtime::{AnyObject, ClassBuilder, Sel},
            sel,
        };

        static STALL: Mutex<()> = Mutex::new(());

        extern "C" fn stalled(_: &AnyObject, _: Sel) -> *mut AnyObject {
            let _release = STALL.try_lock_for(Duration::from_secs(2));
            std::ptr::null_mut()
        }

        let layer: Retained<CAMetalLayer> = unsafe {
            let mut class =
                ClassBuilder::new(c"GPUIStalledMetalLayer", class!(CAMetalLayer)).unwrap();
            class.add_method(
                sel!(nextDrawable),
                stalled as extern "C" fn(_, Sel) -> *mut AnyObject,
            );
            msg_send![class.register(), new]
        };
        let held = STALL.lock();
        let acquisition = Acquisition::default();
        let started = std::time::Instant::now();
        let frame = resolve(DrawableNeed::Acquire(
            acquisition.clone(),
            layer,
            FRAME_DRAWABLE_WAIT,
        ));
        let elapsed = started.elapsed();
        assert!(matches!(frame, FrameDrawable::Unavailable));
        assert!(
            acquisition.is_pending(),
            "waited for the layer: {elapsed:?}"
        );
        assert!(elapsed >= FRAME_DRAWABLE_WAIT);
        eprintln!("stalled drawable returned in {elapsed:?}");
        drop(held);
    }

    #[test]
    fn only_frames_with_a_retry_driver_outside_live_resize_use_the_short_wait() {
        assert_eq!(frame_drawable_wait(false, true), Duration::from_millis(4));
        assert!(frame_drawable_wait(false, true) < Duration::from_secs_f64(1.0 / 120.0));
        assert_eq!(frame_drawable_wait(true, true), IMMEDIATE_DRAWABLE_WAIT);
        assert_eq!(frame_drawable_wait(false, false), IMMEDIATE_DRAWABLE_WAIT);
    }

    #[test]
    fn acquisition_never_runs_on_the_calling_thread() {
        let caller = std::thread::current().id();
        let (sender, receiver) = mpsc::channel();
        Acquisition::default().run(Duration::ZERO, move || {
            sender.send(std::thread::current().id()).unwrap();
        });
        assert_ne!(receiver.recv().unwrap(), caller);
    }

    fn pending_acquisition(acquisition: &Acquisition) -> (mpsc::Sender<()>, mpsc::Receiver<()>) {
        let (release, wait) = mpsc::channel();
        let (late, dropped) = mpsc::channel::<()>();
        let result = acquisition.run(Duration::ZERO, move || {
            wait.recv().unwrap();
            late
        });
        assert!(result.is_none());
        (release, dropped)
    }

    #[test]
    fn a_missed_deadline_does_not_queue_more_acquisitions_or_reuse_a_late_drawable() {
        let acquisition = Acquisition::default();
        let (release, dropped) = pending_acquisition(&acquisition);
        assert!(acquisition.run(Duration::from_secs(5), || 1).is_none());
        release.send(()).unwrap();
        assert!(dropped.recv().is_err());
        assert_eq!(acquisition.run(Duration::from_secs(5), || 2), Some(2));
    }

    #[test]
    fn a_sixth_draw_blocked_past_the_retry_budget_presents_once_when_free() {
        use super::super::{PRESENT_RETRIES, commit_request::CommitRequest};

        let mut commit = CommitRequest::default();
        let acquisition = Acquisition::default();
        let draw = |frame| acquisition.run(Duration::from_secs(5), move || frame);
        for frame in 1..=5 {
            assert!(commit.request());
            assert!(commit.take_for_layer(acquisition.is_pending()));
            assert_eq!(draw(frame), Some(frame));
        }
        assert!(commit.request());
        assert!(commit.take_for_layer(acquisition.is_pending()));
        let (release, dropped) = pending_acquisition(&acquisition);
        commit.retry_after_acquisition(acquisition.is_pending(), 0);
        for _ in 0..PRESENT_RETRIES + 3 {
            assert!(!commit.take_for_layer(acquisition.is_pending()));
        }
        release.send(()).unwrap();
        assert!(dropped.recv().is_err());
        assert!(commit.take_for_layer(acquisition.is_pending()));
        assert_eq!(draw(6), Some(6));
        assert!(!commit.take_for_layer(false));
        commit.retry_after_acquisition(true, PRESENT_RETRIES);
        commit.retry_after_acquisition(false, 0);
        assert!(!commit.requested());
    }

    #[test]
    fn an_idle_display_link_presents_after_a_restore_outlasts_all_retries() {
        use super::super::{PRESENT_RETRIES, commit_request::CommitRequest};

        let acquisition = Acquisition::default();
        let (release, dropped) = pending_acquisition(&acquisition);

        let mut commit = CommitRequest::default();
        commit.require_next_frame();
        let mut needs_present = false;
        let mut failures = 0;
        let mut tick = || {
            let pending = acquisition.is_pending();
            if !commit.take_for_layer(pending) && !needs_present {
                return false;
            }
            if pending {
                failures += 1;
            }
            needs_present = pending && failures <= PRESENT_RETRIES;
            !pending
        };
        for _ in 0..PRESENT_RETRIES + 3 {
            assert!(!tick());
        }
        release.send(()).unwrap();
        assert!(dropped.recv().is_err());
        assert!(tick(), "the first free tick must present without new input");
        assert!(!tick(), "the restore is satisfied once");
        assert_eq!(failures, 0);
    }

    #[test]
    fn a_layer_that_raises_in_next_drawable_leaves_the_acquisition_free() {
        use objc2::AnyThread;
        use objc2_quartz_core::CAMetalDisplayLink;

        if !gpui_apple::display_link::MetalFrameSource::is_available() {
            return;
        }
        let Some(device) = objc2_metal::MTLCreateSystemDefaultDevice() else {
            return;
        };
        let layer = CAMetalLayer::new();
        layer.setDevice(Some(&device));
        layer.setDrawableSize(objc2_core_foundation::CGSize::new(16.0, 16.0));
        let link = CAMetalDisplayLink::initWithMetalLayer(CAMetalDisplayLink::alloc(), &layer);
        let acquisition = Acquisition::default();
        let request = LayerRequest(layer.retain());
        let raised = acquisition.run(Duration::from_secs(5), move || request.acquire());
        assert!(
            matches!(raised, Some(Acquired(None))),
            "the worker must finish and return no drawable instead of timing out"
        );
        assert!(!acquisition.is_pending());
        link.invalidate();
        assert!(
            acquisition
                .acquire(layer.retain(), Duration::from_secs(5))
                .is_some()
        );
    }

    #[test]
    fn a_panicking_acquisition_returns_nothing_and_frees_the_next_one() {
        let acquisition = Acquisition::default();
        let panicked = acquisition.run(Duration::from_secs(5), || -> i32 {
            panic!("the acquisition failed");
        });
        assert_eq!(panicked, None);
        assert!(!acquisition.is_pending());
        assert_eq!(acquisition.run(Duration::from_secs(5), || 2), Some(2));
    }

    #[test]
    fn the_drawable_is_acquired_with_the_lock_released() {
        let state = Mutex::new(1);
        let acquired = with_unlocked(
            &state,
            |value| {
                *value += 1;
                Some(*value)
            },
            |prepared| {
                assert!(
                    state.try_lock().is_some(),
                    "acquiring must not hold the lock"
                );
                Some(prepared * 10)
            },
        );
        assert_eq!(acquired, Some(20));
    }

    #[test]
    fn nothing_is_acquired_when_preparation_declines() {
        let state = Mutex::new(());
        let acquired: Option<()> = with_unlocked(&state, |_| None::<()>, |_| unreachable!());
        assert_eq!(acquired, None);
    }
}
