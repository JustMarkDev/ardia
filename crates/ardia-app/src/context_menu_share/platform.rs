use std::path::Path;

use crate::context_menu_share::Shared;
use crate::coordinator::AppCoordinator;

#[cfg(unix)]
pub(crate) fn clone_checked(_: &std::fs::File, _: &Path, _: u64) -> Option<bool> {
    None
}

impl AppCoordinator {
    pub(crate) fn show_share_picker(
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
