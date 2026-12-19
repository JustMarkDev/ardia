use std::time::Duration;

use crate::counts::counting_under;

use crate::counted::Token;

type Later = Box<dyn FnOnce() + Send>;

#[repr(C)]
struct DispatchQueue {
    _opaque: [u8; 0],
}

unsafe extern "C" {
    static _dispatch_main_q: DispatchQueue;
    fn dispatch_after_f(
        when: u64,
        queue: *const DispatchQueue,
        context: *mut std::ffi::c_void,
        work: extern "C" fn(*mut std::ffi::c_void),
    );
    fn dispatch_time(when: u64, delta: i64) -> u64;
}

extern "C" fn run_later(context: *mut std::ffi::c_void) {
    let job = unsafe { Box::from_raw(context.cast::<Later>()) };
    job();
}

type OnMain = Box<dyn FnOnce()>;

unsafe extern "C" {
    fn dispatch_async_f(
        queue: *const DispatchQueue,
        context: *mut std::ffi::c_void,
        work: extern "C" fn(*mut std::ffi::c_void),
    );
}

extern "C" fn run_on_main(context: *mut std::ffi::c_void) {
    let job = unsafe { Box::from_raw(context.cast::<OnMain>()) };
    job();
}

pub fn soon_on_main(token: Token, job: impl FnOnce() + 'static) -> bool {
    on_main(token, None, job)
}

pub fn later_on_main(token: Token, delay: Duration, job: impl FnOnce() + 'static) -> bool {
    on_main(token, Some(delay), job)
}

fn on_main(token: Token, delay: Option<Duration>, job: impl FnOnce() + 'static) -> bool {
    if objc2::MainThreadMarker::new().is_none() {
        log::warn!("a main-thread job was scheduled from another thread and is dropped");
        return false;
    }
    let boxed: Box<OnMain> = Box::new(Box::new(move || counting_under(token, job)));
    let context = Box::into_raw(boxed).cast();
    unsafe {
        match delay {
            Some(delay) => dispatch_after_f(
                dispatch_time(0, i64::try_from(delay.as_nanos()).unwrap_or(i64::MAX)),
                &raw const _dispatch_main_q,
                context,
                run_on_main,
            ),
            None => dispatch_async_f(&raw const _dispatch_main_q, context, run_on_main),
        }
    }
    true
}

pub fn later_under(token: Token, delay: Duration, job: impl FnOnce() + Send + 'static) {
    let boxed: Box<Later> = Box::new(Box::new(move || counting_under(token, job)));
    unsafe {
        dispatch_after_f(
            dispatch_time(0, delay.as_nanos() as i64),
            &raw const _dispatch_main_q,
            Box::into_raw(boxed).cast(),
            run_later,
        );
    }
}
