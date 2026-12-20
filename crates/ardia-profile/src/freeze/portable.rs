use std::sync::atomic::{AtomicBool, Ordering};

use super::lazy_timer::LazyTimer;
use super::watch::{Unsampled, worker};

static STARTED: AtomicBool = AtomicBool::new(false);

pub(crate) fn start() -> bool {
    if STARTED.swap(true, Ordering::AcqRel) {
        return false;
    }
    worker::spawn(Unsampled, Some(LazyTimer::default()))
}
