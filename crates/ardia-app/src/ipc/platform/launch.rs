use super::AppCoordinator;

pub(in crate::ipc) fn refuses_launch_only(_: &AppCoordinator, _: u64, _: &str) -> bool {
    false
}
