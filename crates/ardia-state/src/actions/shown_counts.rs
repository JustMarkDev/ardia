use crate::state::BrowserState;
use std::sync::Arc;

fn peeks_shown_again(next: &BrowserState, prev: &BrowserState) -> u64 {
    if Arc::ptr_eq(&next.windows, &prev.windows) {
        return 0;
    }
    next.windows
        .keys()
        .filter(|id| {
            let Some(peek) = next.shown_peek(id.as_str()) else {
                return false;
            };
            let held = prev
                .windows
                .get(*id)
                .and_then(|w| w.chrome.peek.as_ref())
                .is_some_and(|was| was.tab_id == peek.tab_id);
            held && prev.shown_peek(id.as_str()).map(|p| &p.tab_id) != Some(&peek.tab_id)
        })
        .count() as u64
}

pub(super) fn shown_change_counts(
    next: &BrowserState,
    prev: &BrowserState,
) -> Vec<(&'static str, u64)> {
    let kept = if Arc::ptr_eq(&next.groups, &prev.groups) {
        0
    } else {
        crate::shown_tabs::kept_tabs_added(&next.groups, &prev.groups)
    };
    [
        ("group_tabs_kept", kept),
        ("peeks_shown_again", peeks_shown_again(next, prev)),
    ]
    .into_iter()
    .filter(|(_, by)| *by > 0)
    .collect()
}
