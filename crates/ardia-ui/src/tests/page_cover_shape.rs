use ardia_state::model::Orientation;
use gpui::TestAppContext;

use super::support::{Browser, page_full_screen};

#[gpui::test]
fn only_the_full_screen_pages_own_cover_keeps_its_shape(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = browser.active();
    let second = browser.new_tab(cx, "https://second.example");
    browser.split_tabs(
        cx,
        vec![first.clone(), second.clone()],
        Orientation::Horizontal,
    );
    browser.activate_tab(cx, &first);
    browser.redraw(cx);
    page_full_screen(&browser, cx, &first, true);
    assert_eq!(
        browser.host.take_cover_asks(),
        vec![(first.clone(), true)],
        "the page going full screen is pictured keeping its shape"
    );
    page_full_screen(&browser, cx, &first, false);
    let mut asks = browser.host.take_cover_asks();
    asks.sort();
    let mut expected = vec![(first, true), (second, false)];
    expected.sort();
    assert_eq!(
        asks, expected,
        "on the way out the page keeps its shape and its split sibling fills its pane"
    );
}
