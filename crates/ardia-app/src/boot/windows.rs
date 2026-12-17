use crate::cli::LaunchConfig;
use crate::instance::{Claim, InstanceLock, claim};

pub(super) fn retry_after_handoff(
    config: &LaunchConfig,
    exit: i32,
) -> std::io::Result<Option<InstanceLock>> {
    if exit != 0
        && let Claim::Ours(lock) = claim(&config.data_dir)?
    {
        return Ok(Some(lock));
    }
    Ok(None)
}
