use super::{AppCoordinator, ControlError};

use crate::platform::ipc_launch as launch;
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
