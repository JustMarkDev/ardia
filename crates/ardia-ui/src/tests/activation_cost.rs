use ardia_state::TabId;
use gpui::TestAppContext;

use super::support::{Browser, outlast_page_focus_wait, rebuilds_per_frame};

const AFTER_FRAMES: usize = 30;
const MAX_REBUILDING_FRAMES: usize = 2;

fn opened(cx: &mut TestAppContext, count: usize) -> (Browser, Vec<TabId>) {
    let browser = Browser::open(cx);
    let tabs: Vec<TabId> = (0..count)
        .map(|i| browser.new_tab(cx, &format!("https://cost{i}.test/page")))
        .collect();
    browser.redraw(cx);
    browser.settle_rows(cx);
    outlast_page_focus_wait(cx);
    rebuilds_per_frame(&browser, cx, 6);
    (browser, tabs)
}

#[gpui::test]
fn activating_a_tab_rebuilds_the_list_only_for_the_change_itself(cx: &mut TestAppContext) {
    let (browser, tabs) = opened(cx, 8);
    let before = crate::sidebar::tab_row::rows_built();
    browser.activate_tab(cx, &tabs[2]);
    let on_change = crate::sidebar::tab_row::rows_built() - before;
    let after = rebuilds_per_frame(&browser, cx, AFTER_FRAMES);
    let rebuilding = after.iter().filter(|built| **built > 0).count();
    eprintln!("rows built: {on_change} for the activation, then per frame {after:?}");
    assert!(
        rebuilding <= MAX_REBUILDING_FRAMES,
        "{rebuilding} of {AFTER_FRAMES} frames after an activation rebuilt rows ({after:?}); only the activation itself should"
    );
}
