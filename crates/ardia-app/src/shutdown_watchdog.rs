use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Instant;

const UNARMED: u8 = 0;
const PENDING: u8 = 1;
const DONE: u8 = 2;
const FIRED: u8 = 3;

static STATE: AtomicU8 = AtomicU8::new(UNARMED);
static DEADLINE: parking_lot::Mutex<Option<Instant>> = parking_lot::Mutex::new(None);

pub fn deadline() -> Option<Instant> {
    *DEADLINE.lock()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Armed {
    Now,
    Already,
    Missing,
}

pub fn arm(deadline: Instant, exit_code: i32) -> Armed {
    if STATE
        .compare_exchange(UNARMED, PENDING, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Armed::Already;
    }
    *DEADLINE.lock() = Some(deadline);
    let carried = crate::counted::carried();
    let spawned = std::thread::Builder::new()
        .name("ardia-shutdown-watchdog".into())
        .spawn(move || {
            let _counting = carried.enter();
            loop {
                let now = Instant::now();
                if now >= deadline {
                    break;
                }
                std::thread::sleep(deadline - now);
            }
            fire(exit_code);
        });
    if spawned.is_ok() {
        Armed::Now
    } else {
        Armed::Missing
    }
}

fn fire(exit_code: i32) {
    if STATE
        .compare_exchange(PENDING, FIRED, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        unsafe { libc::_exit(exit_code) }
    }
}

pub fn finished_by(deadline: Instant) -> bool {
    if Instant::now() > deadline {
        return false;
    }
    match STATE.compare_exchange(PENDING, DONE, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => true,
        Err(state) => state == UNARMED || state == DONE,
    }
}

pub fn conclude(exit_code: i32) {
    match STATE.load(Ordering::Acquire) {
        DONE | UNARMED => {}
        FIRED => unsafe { libc::_exit(exit_code) },
        _ => {
            fire(exit_code);
            if STATE.load(Ordering::Acquire) != DONE {
                unsafe { libc::_exit(exit_code) }
            }
        }
    }
}
