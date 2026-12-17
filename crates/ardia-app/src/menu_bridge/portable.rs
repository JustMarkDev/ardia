use super::{AppCoordinator, TabId};

pub(super) fn share_url(_: &AppCoordinator, _: &TabId, _: &str) -> bool {
    false
}
