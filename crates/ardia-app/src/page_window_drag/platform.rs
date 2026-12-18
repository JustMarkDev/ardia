use std::sync::Weak;

use crate::coordinator::AppCoordinator;

pub(crate) fn press_now() -> Option<f64> {
    None
}

pub(crate) fn install(_: Weak<AppCoordinator>) {}
