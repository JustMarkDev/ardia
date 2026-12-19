use std::any::Any;

use crate::cli::LaunchConfig;

pub(crate) const ENGINE_READS_ENV_DATA_DIR: bool = cfg!(windows);

pub(crate) fn remember_own_executable() {}

pub(crate) fn sync_native_messaging(_: &LaunchConfig) -> Option<Box<dyn Any>> {
    None
}
