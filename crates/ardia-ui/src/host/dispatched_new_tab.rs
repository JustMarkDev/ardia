use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ardia_state::TabId;

#[derive(Clone, Debug)]
pub struct DispatchedNewTab {
    pub tab: TabId,
    pending: Option<Arc<AtomicBool>>,
}

impl DispatchedNewTab {
    pub fn new(tab: TabId, pending: Option<Arc<AtomicBool>>) -> Self {
        Self { tab, pending }
    }

    pub fn is_pending(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|pending| pending.load(Ordering::Acquire))
    }
}
