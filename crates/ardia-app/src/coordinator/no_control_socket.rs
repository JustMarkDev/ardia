use std::sync::Arc;

use super::AppCoordinator;

#[derive(Default)]
pub(super) struct ControlSocket {}

impl AppCoordinator {
    pub fn configure_control_socket(
        self: &Arc<Self>,
        _data_dir: std::path::PathBuf,
        _path: Option<std::path::PathBuf>,
    ) {
    }

    pub fn ensure_control_socket(self: &Arc<Self>) -> bool {
        false
    }

    pub fn control_socket_healthy(&self) -> bool {
        false
    }

    pub fn stop_control_socket(&self) {}

    pub(crate) fn control_socket_scope(&self) -> crate::control_scope::ControlScope {
        crate::control_scope::ControlScope::current()
    }
}
