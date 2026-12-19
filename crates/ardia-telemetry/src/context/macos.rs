#[path = "main_queue.rs"]
pub mod main_queue;

pub mod counted {
    pub use super::main_queue;
    pub use crate::counted_shared::*;
}

pub fn engine_clock_ms() -> i64 {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let status = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut time) };
    if status != 0 {
        return i64::MAX;
    }
    time.tv_sec * 1_000 + time.tv_nsec / 1_000_000
}
