use ardia_state::TabId;
use gpui::TestAppContext;

use super::support::{
    Browser, outlast_page_focus_wait, page_holds_focus, retry_frames, sleep_frames as frames,
};

fn focused_page(cx: &mut TestAppContext) -> (Browser, TabId) {
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://other.test/");
    let tab = browser.new_tab(cx, "https://focus.test/page");
    browser.host.set_native_views(
        tab.clone(),
        Some(ardia_engine::NativeViewHandle(
            std::ptr::NonNull::<u8>::dangling().as_ptr().cast(),
        )),
        None,
    );
    browser.redraw(cx);
    browser.settle_rows(cx);
    outlast_page_focus_wait(cx);
    frames(&browser, cx, retry_frames());
    assert!(
        page_holds_focus(&browser, cx, &tab),
        "the page has the keyboard"
    );
    (browser, tab)
}

#[gpui::test]
fn cancelling_the_switcher_gives_the_page_its_keyboard_back(cx: &mut TestAppContext) {
    let (browser, tab) = focused_page(cx);
    browser.keys(cx, "ctrl-tab");
    std::thread::sleep(
        crate::sidebar::tab_switcher::SHOW_AFTER + std::time::Duration::from_millis(20),
    );
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "tab-switcher").is_some(),
        "the switcher shows"
    );
    assert!(
        !page_holds_focus(&browser, cx, &tab),
        "the switcher holds the keyboard while it's open"
    );
    browser.keys(cx, "ctrl-escape");
    frames(&browser, cx, 4);
    assert!(browser.bounds(cx, "tab-switcher").is_none(), "⌃Esc cancels");
    assert_eq!(browser.active(), tab, "no switch");
    assert!(
        page_holds_focus(&browser, cx, &tab),
        "the page that had the keyboard gets it back"
    );
}

#[gpui::test]
fn a_page_that_gets_its_view_during_the_switcher_takes_the_keyboard_after_it(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://other.test/");
    let tab = browser.new_tab(cx, "https://focus.test/page");
    browser.redraw(cx);
    browser.settle_rows(cx);
    assert!(
        browser.view(cx, |view| view.waits_for_page_focus()),
        "the page has no view yet, so focus waits for it"
    );
    browser.keys(cx, "ctrl-tab");
    browser.host.set_native_views(
        tab.clone(),
        Some(ardia_engine::NativeViewHandle(
            std::ptr::NonNull::<u8>::dangling().as_ptr().cast(),
        )),
        None,
    );
    outlast_page_focus_wait(cx);
    frames(&browser, cx, retry_frames());
    let attached = browser.update(cx, |view, _, cx| {
        view.natives.focus_handle(&tab, cx).is_some()
    });
    assert!(
        attached,
        "the page's view attached while the switcher was open"
    );
    assert!(
        !page_holds_focus(&browser, cx, &tab),
        "the switcher holds the keyboard while it's open"
    );
    browser.keys(cx, "ctrl-escape");
    frames(&browser, cx, retry_frames());
    assert_eq!(browser.active(), tab, "no switch");
    assert!(
        page_holds_focus(&browser, cx, &tab),
        "the page whose view arrived while the switcher waited gets the keyboard"
    );
}
