use std::sync::Arc;

use crate::cli::{EngineChoice, LaunchConfig};
use crate::coordinator::AppCoordinator;

#[path = "../held_keys.rs"]
pub mod held_keys;

pub fn enter_pty_if_requested() {}

pub(super) fn configure_prewarm() {}

pub(super) fn start_gpu_access(_: &Arc<AppCoordinator>) {}

pub(super) fn install_background_guard(_: &LaunchConfig) -> anyhow::Result<()> {
    Ok(())
}

pub(super) fn launch(config: LaunchConfig, adopts: bool) -> anyhow::Result<i32> {
    if config.engine == EngineChoice::Auto {
        log::warn!(
            "on Linux and Windows the engine loads this app as a library; the ardia binary runs only on the mock engine"
        );
    }
    super::launch_standalone(config, adopts)
}

pub(crate) fn watch_appkit() {}
