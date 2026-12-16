use ardia_state::Action;
use gpui::TestAppContext;

use super::support::{Browser, handle_of};
use crate::window::native_views::{NativeViews, page_retired};

fn owner(cx: &mut TestAppContext, raw: usize) -> Option<gpui::WindowId> {
    cx.read(|cx| NativeViews::owner_of(handle_of(raw), cx))
}

#[gpui::test]
fn a_window_lets_go_of_a_page_closed_while_its_tab_is_out_of_sight(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    let raw = 0x4000_0130usize;
    browser
        .host
        .set_native_views(tab.clone(), Some(handle_of(raw)), None);
    browser.redraw(cx);
    let me = browser.update(cx, |_, window, _| window.window_handle().window_id());
    assert_eq!(owner(cx, raw), Some(me));
    let other = browser.new_tab(cx, "https://other.example");
    browser.activate_tab(cx, &other);
    browser.redraw(cx);
    assert_eq!(
        owner(cx, raw),
        Some(me),
        "a tab out of sight keeps its live page attached"
    );
    browser.host.set_native_views(tab.clone(), None, None);
    page_retired(handle_of(raw));
    browser.redraw(cx);
    assert_eq!(
        owner(cx, raw),
        None,
        "a page closed while its tab stays open and out of sight is let go"
    );
    let reopened = raw + 0x40;
    browser
        .host
        .set_native_views(tab.clone(), Some(handle_of(reopened)), None);
    browser.act(cx, Action::ActivateTab { tab });
    browser.redraw(cx);
    assert_eq!(
        owner(cx, reopened),
        Some(me),
        "the tab's reopened page attaches"
    );
}

#[gpui::test]
fn closing_another_page_leaves_this_one_attached(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    let raw = 0x4000_0230usize;
    browser
        .host
        .set_native_views(tab, Some(handle_of(raw)), None);
    browser.redraw(cx);
    let me = browser.update(cx, |_, window, _| window.window_handle().window_id());
    page_retired(handle_of(raw + 0x40));
    browser.redraw(cx);
    assert_eq!(
        owner(cx, raw),
        Some(me),
        "closing a different page leaves this one attached"
    );
}
