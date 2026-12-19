use crate::platform::system_contrast as platform;

use std::sync::Arc;

use gpui::App;

use crate::coordinator::AppCoordinator;

pub fn install(cx: &mut App, coordinator: &Arc<AppCoordinator>) {
    platform::observe(Arc::downgrade(coordinator));
    platform::display_options().apply(cx);
    cx.set_reduce_motion(platform::reduce_motion());
}
