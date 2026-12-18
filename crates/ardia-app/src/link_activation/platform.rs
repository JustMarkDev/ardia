use std::sync::Arc;

use crate::coordinator::AppCoordinator;

pub fn install(_coordinator: &Arc<AppCoordinator>) {}

pub fn link_arrived(_urls: &[String]) {}

pub fn reopened() {}

pub fn little_opened(
    _coordinator: &AppCoordinator,
    _window: &ardia_state::WindowId,
    _summoned: bool,
) {
}
