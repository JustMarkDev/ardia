use std::sync::Weak;

use crate::coordinator::AppCoordinator;
use crate::scroll_zoom::coordinator;

pub fn install(coordinator_ref: Weak<AppCoordinator>) {
    let _ = coordinator().set(coordinator_ref);
}
