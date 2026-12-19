use std::sync::Arc;

use crate::cli::{EngineChoice, LaunchConfig};
use crate::coordinator::AppCoordinator;

#[path = "../held_keys.rs"]
pub mod held_keys;

pub fn enter_pty_if_requested() {}

pub(crate) fn configure_prewarm() {}

pub(crate) fn start_gpu_access(_: &Arc<AppCoordinator>) {}

pub(crate) fn install_background_guard(_: &LaunchConfig) -> anyhow::Result<()> {
    Ok(())
}

pub(crate) fn launch(config: LaunchConfig, adopts: bool) -> anyhow::Result<i32> {
    if config.engine == EngineChoice::Auto {
        log::warn!(
            "on Linux and Windows the engine loads this app as a library; the ardia binary runs only on the mock engine"
        );
    }
    crate::boot::launch_standalone(config, adopts)
}

pub(crate) fn watch_appkit() {}
