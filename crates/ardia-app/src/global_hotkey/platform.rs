use crate::coordinator::AppCoordinator;

pub const WORKS_FROM_OTHER_APPS: bool = false;

pub(super) fn app_in_front() -> bool {
    true
}

pub(super) fn sync(_: &AppCoordinator) {}
