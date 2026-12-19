use crate::coordinator::AppCoordinator;
use ardia_state::TabId;

pub(crate) const SUPPORTED: bool = false;

pub(crate) fn forward_current_scroll(_: &AppCoordinator, _: &TabId) {}
