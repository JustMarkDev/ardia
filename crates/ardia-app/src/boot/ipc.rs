use std::sync::Arc;

use crate::cli::LaunchConfig;
use crate::coordinator::AppCoordinator;

pub(super) fn start_ipc(config: &LaunchConfig, coordinator: &Arc<AppCoordinator>) {
    let socket = config.startup.ipc.then(|| config.socket_path());
    coordinator.configure_control_socket(config.data_dir.clone(), socket);
}
