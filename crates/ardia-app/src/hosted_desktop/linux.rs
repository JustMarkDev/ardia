use std::any::Any;

use crate::cli::LaunchConfig;
pub(super) use crate::control_peer::remember_own_executable;
pub(super) use crate::updater::relaunch_into_update;

pub(super) const ENGINE_READS_ENV_DATA_DIR: bool = false;

pub(super) fn sync_native_messaging(config: &LaunchConfig) -> Option<Box<dyn Any>> {
    crate::native_messaging::sync_at_launch(&config.chromium_data_dir())
        .map(|watch| Box::new(watch) as Box<dyn Any>)
}
