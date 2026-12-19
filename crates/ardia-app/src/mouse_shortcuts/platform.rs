use std::sync::Weak;

use crate::coordinator::AppCoordinator;
use crate::mouse_shortcuts::coordinator;

pub fn window_number_of(_window: &gpui::Window) -> Option<isize> {
    None
}

pub fn install(coordinator_ref: Weak<AppCoordinator>) {
    let _ = coordinator().set(coordinator_ref);
}
