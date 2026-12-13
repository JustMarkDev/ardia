use std::sync::atomic::{AtomicBool, Ordering};

use objc2::rc::autoreleasepool;
use objc2_quartz_core::CATransaction;

use crate::renderer;

const KILL_SWITCH: &str = "ARDIA_GPUI_PREWARM";

static STARTED: AtomicBool = AtomicBool::new(false);

fn allowed_by(value: Option<&str>) -> bool {
    !matches!(value.map(str::trim), Some("0" | "false" | "off" | "no"))
}

fn claim(started: &AtomicBool) -> bool {
    !started.swap(true, Ordering::AcqRel)
}

pub fn start() {
    if !allowed_by(std::env::var(KILL_SWITCH).ok().as_deref()) || !claim(&STARTED) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("gpui-metal-prewarm".into())
        .spawn(warm);
    if let Err(problem) = spawned {
        log::warn!("couldn't start the Metal prewarm thread: {problem}");
    }
}

fn warm() {
    autoreleasepool(|_| {
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        let renderer = renderer::new_renderer(renderer::Context::default(), false, true, false);
        if let Err(problem) = &renderer {
            log::warn!("Metal prewarm failed: {problem:#}");
        }
        drop(renderer);
        CATransaction::commit();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prewarm_is_on_unless_switched_off() {
        assert!(allowed_by(None));
        assert!(allowed_by(Some("1")));
        assert!(allowed_by(Some("")));
        for off in ["0", "false", "off", "no", " 0 "] {
            assert!(!allowed_by(Some(off)), "{off:?} should switch prewarm off");
        }
    }

    #[test]
    fn prewarm_starts_once() {
        let started = AtomicBool::new(false);
        assert!(claim(&started));
        assert!(!claim(&started));
        assert!(!claim(&started));
    }
}
