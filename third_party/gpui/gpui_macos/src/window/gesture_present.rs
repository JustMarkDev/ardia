//! Presents a window synchronously while a trackpad gesture moves it.
//!
//! A `CAMetalDisplayLink` frame reaches the display several refreshes after
//! the link asks for it. While a scroll or pinch gesture is moving the window,
//! the window instead draws right after each event that dirties it and
//! presents with the Core Animation transaction, so its native views move in
//! the same transaction as its GPUI content. The display link comes back once
//! the gesture and its momentum end. `ARDIA_GPUI_GESTURE_PRESENT=0` turns this
//! off.

use super::{
    FrameSource, MacWindowState, frame_drawable, layout_writes, native_views, record_latency_input,
};
use crate::{GesturePhase, GestureTransition, MetalFrames};
use gpui::{
    DispatchEventResult, FrameRequestSource, PlatformFrameSignal, PlatformInput,
    RequestFrameOptions,
};
use objc2::runtime::AnyObject;
use parking_lot::{Mutex, MutexGuard};
use std::{rc::Rc, sync::atomic::Ordering};

fn metal_frames(state: &MacWindowState) -> Option<Rc<MetalFrames>> {
    match &state.frame_source {
        FrameSource::Metal(metal_frames) => Some(metal_frames.clone()),
        FrameSource::DisplayLink(_) => None,
    }
}

pub(super) fn dispatch_event(
    window_state: &Rc<Mutex<MacWindowState>>,
    mut lock: MutexGuard<'_, MacWindowState>,
    native_event: *mut AnyObject,
    event: PlatformInput,
    gesture_phase: Option<GesturePhase>,
) -> Option<DispatchEventResult> {
    let mut callback = lock.event_callback.take()?;
    let metal_frames = metal_frames(&lock);
    if let Some(metal_frames) = &metal_frames {
        lock.dispatching_movement =
            gesture_phase == Some(GesturePhase::Moving) && metal_frames.supports_gesture_present();
        metal_frames.begin_dispatch();
        record_latency_input(metal_frames, native_event, Some(&event));
    }
    drop(lock);
    let result = callback(event);
    crate::fast::composition::complete_event(window_state, native_event, callback, result.clone());
    if let Some(metal_frames) = &metal_frames {
        if gesture_phase == Some(GesturePhase::Moving) {
            window_state.lock().dispatching_movement = false;
        }
        metal_frames.end_dispatch(result.invalidated);
    }
    if let Some(phase) = gesture_phase {
        after_dispatch(window_state, phase);
    }
    Some(result)
}

fn after_dispatch(window_state: &Rc<Mutex<MacWindowState>>, phase: GesturePhase) {
    let Some(metal_frames) = metal_frames(&window_state.lock()) else {
        return;
    };
    if metal_frames.gesture_after_event(phase) == GestureTransition::Enter {
        let mut lock = window_state.lock();
        if lock.closed.load(Ordering::Acquire)
            || lock.in_frame_callback
            || lock.in_commit_frame
            || lock.keeps_drawables_parked()
        {
            metal_frames.abandon_gesture_mode();
            return;
        }
        lock.stop_display_link();
        let refresh_interval = refresh_interval(&lock);
        metal_frames.enter_gesture_mode(&mut lock.renderer, refresh_interval);
    }
    present_if_due(window_state, &metal_frames);
}

pub(super) fn present_resize(
    window_state: &Rc<Mutex<MacWindowState>>,
    mut lock: MutexGuard<'_, MacWindowState>,
) {
    if lock.request_frame_callback.is_none()
        || lock.closed.load(Ordering::Acquire)
        || lock.keeps_drawables_parked()
    {
        return;
    }
    lock.commit_request.require_next_frame();
    let Some(frames) = metal_frames(&lock).filter(|frames| frames.supports_gesture_present())
    else {
        drop(lock);
        super::present_commit_frame(window_state);
        return;
    };
    let interval = refresh_interval(&lock);
    lock.pending_material_motion = false;
    frames.enter_material_motion_mode(&mut lock.renderer, interval);
    frames.mark_gesture_wanted();
    drop(lock);
    draw(window_state, &frames);
    schedule_tick(window_state, &frames);
}

pub(super) fn present_if_due(
    window_state: &Rc<Mutex<MacWindowState>>,
    metal_frames: &Rc<MetalFrames>,
) {
    if !metal_frames.is_in_gesture_mode() {
        return;
    }
    {
        let mut lock = window_state.lock();
        if lock.closed.load(Ordering::Acquire) || lock.keeps_drawables_parked() {
            lock.exit_gesture_mode();
            return;
        }
    }
    if !layout_writes::in_layout_or_display_callback() && metal_frames.gesture_frame_due() {
        draw(window_state, metal_frames);
    }
    schedule_tick(window_state, metal_frames);
}

pub(super) fn schedule_immediate(
    window_state: &Rc<Mutex<MacWindowState>>,
    metal_frames: &Rc<MetalFrames>,
) {
    let lock = window_state.lock();
    let foreground_executor = lock.foreground_executor.clone();
    drop(lock);
    let window_state = Rc::downgrade(window_state);
    let metal_frames = Rc::clone(metal_frames);
    foreground_executor
        .spawn(async move {
            if let Some(window_state) = window_state.upgrade() {
                present_if_due(&window_state, &metal_frames);
            }
        })
        .detach();
}

pub(super) fn refresh_interval(state: &MacWindowState) -> f64 {
    state.cached_refresh_interval()
}

fn draw(window_state: &Rc<Mutex<MacWindowState>>, metal_frames: &MetalFrames) {
    let signal_at = PlatformFrameSignal::capture(scheduler::Instant::now);
    let Some(drawable) = frame_drawable::immediate(window_state, |state| {
        !state.closed.load(Ordering::Acquire)
            && !state.keeps_drawables_parked()
            && state.deferred_presents.len() < 2
    }) else {
        return;
    };
    let mut lock = window_state.lock();
    if lock.closed.load(Ordering::Acquire) || lock.keeps_drawables_parked() {
        lock.exit_gesture_mode();
        return;
    }
    if !lock.can_draw_acquired(&drawable) {
        return;
    }
    let Some(mut callback) = lock.request_frame_callback.take() else {
        return;
    };
    if metal_frames.is_attached() {
        lock.request_frame_callback = Some(callback);
        return;
    }
    let requested = lock.commit_request.take();
    metal_frames.begin_gesture_frame(&drawable);
    lock.frame_drawable_discarded = false;
    lock.in_frame_callback = true;
    lock.last_present_deferred = false;
    lock.renderer.set_display_link_attached(true);
    lock.renderer.set_frame_drawable(Some(drawable));
    drop(lock);
    callback(RequestFrameOptions {
        signal_at,
        require_presentation: requested,
        signal_source: FrameRequestSource::NativeCallback,
        ..Default::default()
    });
    let mut lock = window_state.lock();
    lock.in_frame_callback = false;
    if lock.deferred_presents.is_empty() {
        lock.flush_pending_traffic_light();
    }
    lock.request_frame_callback = Some(callback);
    let deferred = lock.last_present_deferred;
    let discarded = std::mem::take(&mut lock.frame_drawable_discarded);
    let used_drawable = if metal_frames.is_attached() {
        true
    } else {
        let unused = lock.renderer.set_frame_drawable(None);
        lock.renderer.set_display_link_attached(false);
        !discarded && unused.is_none()
    };
    if discarded && !lock.closed.load(Ordering::Acquire) {
        lock.commit_request.require_next_frame();
        metal_frames.mark_gesture_wanted();
    }
    drop(lock);
    metal_frames.end_gesture_frame(used_drawable, deferred);
    native_views::check_pointer_after_frame(window_state);
}

pub(super) fn schedule_tick(window_state: &Rc<Mutex<MacWindowState>>, metal_frames: &MetalFrames) {
    let Some(delay) = metal_frames.schedule_gesture_tick() else {
        return;
    };
    let lock = window_state.lock();
    let foreground_executor = lock.foreground_executor.clone();
    let wait = wait_for_tick(
        &lock.background_executor,
        delay,
        metal_frames.arm_gesture_frame(delay),
    );
    drop(lock);
    let window_state = Rc::downgrade(window_state);
    let timer = foreground_executor.spawn(async move {
        if wait.await
            && let Some(window_state) = window_state.upgrade()
        {
            tick(&window_state);
        }
    });
    metal_frames.set_gesture_timer(timer);
}

fn wait_for_tick(
    executor: &gpui::BackgroundExecutor,
    delay: std::time::Duration,
    frame: Option<futures::channel::oneshot::Receiver<()>>,
) -> impl Future<Output = bool> + use<> {
    let timer = frame
        .is_none()
        .then(|| executor.scheduler_executor().scheduler().timer(delay));
    async move {
        if let Some(frame) = frame {
            if frame.await.is_err() {
                return false;
            }
        } else if let Some(timer) = timer {
            timer.await;
        }
        layout_writes::after_callbacks().await;
        true
    }
}

fn tick(window_state: &Rc<Mutex<MacWindowState>>) {
    let metal_frames = {
        let mut lock = window_state.lock();
        let Some(metal_frames) = metal_frames(&lock) else {
            return;
        };
        if lock.closed.load(Ordering::Acquire) || lock.keeps_drawables_parked() {
            metal_frames.gesture_tick_fired();
            lock.exit_gesture_mode();
            return;
        }
        metal_frames
    };
    metal_frames.gesture_tick_fired();
    if metal_frames.gesture_tick() == GestureTransition::Exit {
        let mut lock = window_state.lock();
        metal_frames.exit_gesture_mode(&mut lock.renderer);
        let has_work = lock.frame_demand.pending()
            || lock.commit_request.is_pending()
            || lock.commit_request.requested()
            || lock.unpresented_frames > 0
            || lock.pending_material_motion
            || lock.drawable_acquisition.is_pending()
            || !lock.deferred_presents.is_empty()
            || lock.native_window().inLiveResize();
        if lock.present_mode.finish_gesture(has_work) {
            lock.start_display_link(window_state);
        } else {
            lock.link_detach_task.take();
        }
        return;
    }
    present_if_due(window_state, &metal_frames);
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::FutureExt;
    use std::time::Duration;

    #[gpui::test]
    fn a_busy_main_turn_does_not_delay_the_next_refresh(cx: &mut gpui::TestAppContext) {
        let refresh = Duration::from_secs_f64(1. / 120.);
        let wait = wait_for_tick(&cx.background_executor, refresh, None);
        cx.background_executor.advance_clock(refresh);
        cx.run_until_parked();
        assert_eq!(wait.now_or_never(), Some(true));
    }

    #[gpui::test]
    fn a_superseded_frame_does_not_fire_the_new_tick(cx: &mut gpui::TestAppContext) {
        let (sender, receiver) = futures::channel::oneshot::channel();
        let wait = wait_for_tick(&cx.background_executor, Duration::ZERO, Some(receiver));
        drop(sender);
        assert_eq!(wait.now_or_never(), Some(false));
    }
}
