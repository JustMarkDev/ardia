use std::sync::Weak;

use super::coordinator;
use crate::coordinator::AppCoordinator;

pub fn install(coordinator_ref: Weak<AppCoordinator>) {
    let _ = coordinator().set(coordinator_ref);
}
