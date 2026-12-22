use super::{ClosedTab, MAX_CLOSED_TABS};

pub(super) fn trim(tabs: &mut Vec<ClosedTab>) {
    let mut over = tabs.len().saturating_sub(MAX_CLOSED_TABS);
    while over > 0
        && tabs[over].close_batch.is_some()
        && tabs[over - 1].close_batch == tabs[over].close_batch
    {
        over -= 1;
    }
    tabs.drain(..over);
}
