use crate::coordinator::AppCoordinator;
use ardia_state::TabId;

pub(crate) fn share_url(_: &AppCoordinator, _: &TabId, _: &str) -> bool {
    false
}
