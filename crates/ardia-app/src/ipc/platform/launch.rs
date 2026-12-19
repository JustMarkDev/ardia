use crate::coordinator::AppCoordinator;

pub(crate) fn refuses_launch_only(_: &AppCoordinator, _: u64, _: &str) -> bool {
    false
}
