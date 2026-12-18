use ardia_webkit::host::{Host, PageHost};

use super::{Adapter, capture};
use crate::coordinator::AppCoordinator;
use crate::webkit::notifications;

impl Host for Adapter {
    fn coordinator(&self) -> Option<std::sync::Arc<dyn PageHost>> {
        Some(notifications::coordinator()?)
    }
}

impl PageHost for AppCoordinator {
    fn capture(&self, profile: String, origin: String, id: u64) {
        capture(self, profile, origin, id);
    }
}
