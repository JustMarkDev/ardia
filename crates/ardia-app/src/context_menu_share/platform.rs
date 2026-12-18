use std::path::Path;

use super::Shared;
use crate::coordinator::AppCoordinator;

#[cfg(unix)]
pub(super) fn clone_checked(_: &std::fs::File, _: &Path, _: u64) -> Option<bool> {
    None
}

impl AppCoordinator {
    pub(super) fn show_share_picker(
        &self,
        tab: &ardia_state::TabId,
        item: Shared,
        point: Option<(f64, f64)>,
        file: Option<&Path>,
    ) -> bool {
        let _ = (tab, item, point, file);
        false
    }
}
