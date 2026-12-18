use super::{Captured, Stack, app_active};

pub(crate) fn stop_watching() {}

pub(crate) fn take(_at_ns: u64) -> Captured {
    Captured {
        app_active: app_active(),
        samples: None,
        stack: Stack::EMPTY,
    }
}
