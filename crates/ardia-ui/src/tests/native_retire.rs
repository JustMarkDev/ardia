use ardia_state::Action;
use gpui::{Focusable as _, TestAppContext};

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

#[gpui::test]
fn a_new_page_at_a_closed_pages_address_is_attached_as_a_new_page(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    let page = handle_of(0x4000_0330);
    browser.update(cx, |_, window, cx| {
        let mut views = NativeViews::default();
        let attach = |views: &mut NativeViews, window: &mut gpui::Window, cx: &mut gpui::App| {
            views
                .attach(&tab, false, Some(page), gpui::black(), window, cx)
                .expect("the test window attaches pages")
                .focus_handle(cx)
        };
        let first = attach(&mut views, window, cx);
        assert_eq!(attach(&mut views, window, cx), first);
        page_retired(page);
        let second = attach(&mut views, window, cx);
        assert_ne!(second, first);
        assert_eq!(attach(&mut views, window, cx), second);
        let me = window.window_handle().window_id();
        views.release_retired(me, cx);
        let kept = views.focus_handle(&tab, cx);
        assert_eq!(
            kept,
            Some(second),
            "the sweep for the closed page keeps its successor"
        );
    });
}

#[gpui::test]
fn a_window_lets_go_of_a_closed_page_whose_address_another_window_now_shows(
    cx: &mut TestAppContext,
) {
    let closed = Browser::open(cx);
    let reused = Browser::open(cx);
    let tab = closed.active();
    let page = handle_of(0x4000_0430);
    let mut old = NativeViews::default();
    let mut new = NativeViews::default();
    closed.update(cx, |_, window, cx| {
        old.attach(&tab, false, Some(page), gpui::black(), window, cx)
            .expect("the first window attaches the page");
    });
    page_retired(page);
    let shown = reused.update(cx, |_, window, cx| {
        new.attach(&tab, false, Some(page), gpui::black(), window, cx)
            .expect("the second window attaches the new page")
            .focus_handle(cx)
    });
    closed.update(cx, |_, window, cx| {
        old.release_retired(window.window_handle().window_id(), cx);
        assert_eq!(old.focus_handle(&tab, cx), None);
        assert_eq!(new.focus_handle(&tab, cx), Some(shown));
    });
}
