use std::sync::Arc;

use crate::cli::{EngineChoice, LaunchConfig};
use crate::coordinator::AppCoordinator;

pub(super) fn configure_prewarm() {}

pub(super) fn start_gpu_access(_: &Arc<AppCoordinator>, _: &LaunchConfig) {}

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
