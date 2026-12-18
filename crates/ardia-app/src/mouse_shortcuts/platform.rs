use std::sync::Weak;

use super::coordinator;
use crate::coordinator::AppCoordinator;

pub fn window_number_of(_window: &gpui::Window) -> Option<isize> {
    None
}

pub fn install(coordinator_ref: Weak<AppCoordinator>) {
    let _ = coordinator().set(coordinator_ref);
}
