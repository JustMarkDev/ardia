use std::sync::Weak;

use crate::coordinator::AppCoordinator;
use crate::mouse_shortcuts::coordinator;

pub fn window_number_of(_window: &gpui::Window) -> Option<isize> {
    None
}

pub fn native_number_of(window: &gpui::Window) -> Option<isize> {
    crate::host_window::backend::page_surface(window).map(|surface| surface.raw() as isize)
}

pub fn install(coordinator_ref: Weak<AppCoordinator>) {
    let _ = coordinator().set(coordinator_ref);
}
