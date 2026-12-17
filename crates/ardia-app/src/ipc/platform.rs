use super::{AppCoordinator, ControlError};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub(super) use linux::refuses_launch_only;
#[cfg(windows)]
pub(super) use windows::read_devtools_endpoint;

#[cfg(not(target_os = "linux"))]
pub(super) fn refuses_launch_only(_: &AppCoordinator, _: u64, _: &str) -> bool {
    false
}

#[cfg(not(windows))]
pub(super) fn read_devtools_endpoint(
    app: &AppCoordinator,
    connection: u64,
    done: impl FnOnce(Result<serde_json::Value, ControlError>) + Send + 'static,
) {
    app.read_devtools_endpoint_for_connection(connection, crate::request_ticket::current(), done);
}
