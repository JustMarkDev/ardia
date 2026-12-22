use super::{MacWindowState, fetch_service::Landing, schedule_commit_display};
use dispatch2::{
    _dispatch_source_type_data_add, DispatchObject, DispatchQueue, DispatchRetained, DispatchSource,
};
use objc2::{msg_send, runtime::AnyObject};
use parking_lot::Mutex;
use std::{
    ffi::c_void,
    mem::ManuallyDrop,
    rc::{Rc, Weak},
    sync::{Arc, atomic::Ordering},
};

pub(super) struct FetchLanded {
    source: DispatchRetained<DispatchSource>,
    window_state: *const Mutex<MacWindowState>,
}

impl FetchLanded {
    pub(super) fn new(window_state: Weak<Mutex<MacWindowState>>) -> Self {
        let window_state = Weak::into_raw(window_state);
        let source = unsafe {
            let source = DispatchSource::new(
                &raw const _dispatch_source_type_data_add as *mut _,
                0,
                0,
                Some(DispatchQueue::main()),
            );
            source.set_context(window_state as *mut c_void);
            source.set_event_handler_f(serve_landed_fetch);
            source.resume();
            source
        };
        Self {
            source,
            window_state,
        }
    }

    pub(super) fn notifier(&self) -> Arc<dyn Fn() + Send + Sync> {
        let source = self.source.clone();
        Arc::new(move || source.merge_data(1))
    }
}

impl Drop for FetchLanded {
    fn drop(&mut self) {
        self.source.cancel();
        drop(unsafe { Weak::from_raw(self.window_state) });
    }
}

fn owes_a_frame(state: &MacWindowState) -> bool {
    state.unpresented_frames > 0 || state.commit_request.requested()
}

fn can_show_frames(state: &MacWindowState) -> bool {
    let screen: *mut AnyObject = unsafe { msg_send![state.native_window, screen] };
    !screen.is_null() && state.is_occlusion_visible() && !state.drawable_parking.is_parked()
}

#[cfg(feature = "test-support")]
fn switched_off(state: &MacWindowState) -> bool {
    state.frame_fallback_off
}

#[cfg(not(feature = "test-support"))]
fn switched_off(_: &MacWindowState) -> bool {
    false
}

#[cfg(feature = "test-support")]
fn count_served(state: &mut MacWindowState) {
    state.frame_fallback_served += 1;
}

#[cfg(not(feature = "test-support"))]
fn count_served(_: &mut MacWindowState) {}

pub(super) fn arm_without_link(state: &mut MacWindowState) {
    if switched_off(state) || state.frame_source_running() || !owes_a_frame(state) {
        return;
    }
    state.fetch_service.arm();
    if state.fetch_service.is_armed() {
        state.drawable_acquisition.want_landing();
    }
}

pub(super) fn shown_without_link(window_state: &Rc<Mutex<MacWindowState>>) {
    let scheduled = {
        let mut lock = window_state.lock();
        if lock.closed.load(Ordering::Acquire)
            || switched_off(&lock)
            || lock.frame_source_running()
            || !owes_a_frame(&lock)
            || !can_show_frames(&lock)
        {
            return;
        }
        lock.fetch_service.shown();
        if lock.drawable_acquisition.is_pending() {
            arm_without_link(&mut lock);
            false
        } else {
            let scheduled = lock.commit_request.request();
            if scheduled {
                count_served(&mut lock);
            }
            scheduled
        }
    };
    if scheduled {
        schedule_commit_display(window_state);
    }
}

extern "C" fn serve_landed_fetch(context: *mut c_void) {
    let window_state =
        ManuallyDrop::new(unsafe { Weak::from_raw(context as *const Mutex<MacWindowState>) });
    let Some(window_state) = window_state.upgrade() else {
        return;
    };
    let scheduled = {
        let mut lock = window_state.lock();
        if lock.closed.load(Ordering::Acquire) {
            return;
        }
        let owed = owes_a_frame(&lock);
        let can_see = can_show_frames(&lock);
        let scheduled = lock.fetch_service.landed(owed, can_see) == Landing::Serve
            && lock.commit_request.request();
        if scheduled {
            count_served(&mut lock);
        }
        scheduled
    };
    if scheduled {
        schedule_commit_display(&window_state);
    }
}
