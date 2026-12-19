use super::{AppCoordinator, ControlError};

#[cfg_attr(target_os = "linux", path = "platform/linux.rs")]
mod launch;
#[cfg(windows)]
mod windows;

pub(super) use launch::refuses_launch_only;
#[cfg(windows)]
pub(super) use windows::read_devtools_endpoint;

#[cfg(not(windows))]
pub(super) fn read_devtools_endpoint(
    app: &AppCoordinator,
    connection: u64,
    done: impl FnOnce(Result<serde_json::Value, ControlError>) + Send + 'static,
) {
    app.read_devtools_endpoint_for_connection(connection, crate::request_ticket::current(), done);
}
