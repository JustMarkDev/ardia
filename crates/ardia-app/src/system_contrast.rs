#[cfg(target_os = "macos")]
#[path = "system_contrast/macos.rs"]
mod platform;
#[cfg(not(target_os = "macos"))]
#[path = "system_contrast/other.rs"]
mod platform;

#[cfg(any(test, target_os = "linux"))]
mod desktop;

use std::sync::Arc;

use gpui::App;

use crate::coordinator::AppCoordinator;

pub fn install(cx: &mut App, coordinator: &Arc<AppCoordinator>) {
    platform::observe(Arc::downgrade(coordinator));
    platform::display_options().apply(cx);
    cx.set_reduce_motion(platform::reduce_motion());
}
