use std::sync::Arc;

use ardia_state::model::PageKind;
use ardia_state::{BrowserState, TabId, WindowId};

pub(super) fn same_page_tabs(before: &BrowserState, after: &BrowserState, shown: &[TabId]) -> bool {
    shown.iter().all(|id| {
        before
            .tabs
            .get(id)
            .zip(after.tabs.get(id))
            .is_some_and(|(old, new)| {
                Arc::ptr_eq(old, new)
                    && match &old.page.kind {
                        PageKind::Frozen { holder } => before
                            .tabs
                            .get(holder)
                            .zip(after.tabs.get(holder))
                            .is_some_and(|(a, b)| Arc::ptr_eq(a, b)),
                        _ => true,
                    }
            })
    })
}

pub(super) fn shown_pages_unchanged(
    before: &BrowserState,
    after: &BrowserState,
    window: &WindowId,
) -> bool {
    same_page_tabs(before, after, &shown_page_ids_in(before, window))
}

pub(super) fn shown_page_ids_in(state: &BrowserState, window_id: &WindowId) -> Vec<TabId> {
    if let Some(full) = state.fullscreen_tab(window_id.as_str()) {
        return vec![full.id.clone()];
    }
    let Some(active) = state.active_tab(window_id.as_str()) else {
        return Vec::new();
    };
    match state.split_of(active.id.as_str()) {
        Some(split) => split
            .tab_ids()
            .iter()
            .filter_map(|id| state.tab(id.as_str()).map(|tab| tab.id.clone()))
            .collect(),
        None => vec![active.id.clone()],
    }
}

#[cfg(test)]
mod card_tests {
    use super::*;
    use ardia_state::Action;
    use ardia_state::actions::PageUpdate;
    use ardia_state::model::Orientation;

    #[gpui::test]
    fn detail_updates_only_affect_the_card_for_shown_pages(cx: &mut gpui::TestAppContext) {
        let browser = crate::tests::support::Browser::open(cx);
        let first = browser.active();
        let second = browser.new_tab(cx, "https://second.test");
        let changed = |cx: &mut gpui::TestAppContext, tab: &TabId, title: &str| {
            let before = browser.state();
            browser.act(
                cx,
                Action::UpdatePage {
                    tab: tab.clone(),
                    update: PageUpdate {
                        title: Some(title.into()),
                        ..Default::default()
                    },
                },
            );
            !shown_pages_unchanged(&before, &browser.state(), &browser.window)
        };
        assert!(!changed(cx, &first, "Background"));
        assert!(changed(cx, &second, "Foreground"));
        browser.act(
            cx,
            Action::SplitTabs {
                tabs: vec![first.clone(), second.clone()],
                orientation: Orientation::Horizontal,
            },
        );
        assert!(changed(cx, &first, "Left"));
        assert!(changed(cx, &second, "Right"));
    }
}
