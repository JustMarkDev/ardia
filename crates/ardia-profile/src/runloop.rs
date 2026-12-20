use std::sync::atomic::{AtomicBool, Ordering};

static HOST_LOOP: AtomicBool = AtomicBool::new(false);

pub fn attach_host() -> bool {
    HOST_LOOP.store(true, Ordering::Release);
    true
}

pub fn install() -> bool {
    HOST_LOOP.load(Ordering::Acquire)
}
