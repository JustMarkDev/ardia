use std::any::Any;

use crate::cli::LaunchConfig;

pub(super) const ENGINE_READS_ENV_DATA_DIR: bool = cfg!(windows);

pub(super) fn remember_own_executable() {}

pub(super) fn sync_native_messaging(_: &LaunchConfig) -> Option<Box<dyn Any>> {
    None
}
