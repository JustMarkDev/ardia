use ardia_state::TabId;
use gpui::{
    AppContext as _, Context, Entity, Focusable as _, IntoElement, ParentElement as _, Render,
    Styled as _, TestAppContext, Window, div, px,
};

use super::support::{
    Browser, advance_frames as frames, outlast_page_focus_wait, page_holds_focus, retry_frames,
};
use crate::chrome_slots::{self, Composition, Contribution, SlotId, view_contribution};
use crate::window::viewports::tab_viewport;

fn window_holds_focus(browser: &Browser, cx: &mut TestAppContext) -> bool {
    browser.update(cx, |view, window, cx| {
        view.focus_handle(cx).is_focused(window)
    })
}

fn two_pages(cx: &mut TestAppContext) -> (Browser, TabId, TabId) {
    let browser = Browser::open(cx);
    let first = browser.new_tab(cx, "https://viewport.test/first");
    let second = browser.new_tab(cx, "https://viewport.test/second");
    for (i, tab) in [&first, &second].into_iter().enumerate() {
        browser.host.set_native_views(
            tab.clone(),
            Some(ardia_engine::NativeViewHandle(
                (0x1000 * (i + 1)) as *mut std::ffi::c_void,
            )),
            None,
        );
    }
    browser.redraw(cx);
    browser.settle_rows(cx);
    outlast_page_focus_wait(cx);
    frames(&browser, cx, retry_frames());
    browser.activate_tab(cx, &first);
    frames(&browser, cx, retry_frames());
    assert!(
        page_holds_focus(&browser, cx, &first),
        "the active page has keyboard focus to begin with"
    );
    (browser, first, second)
}

struct Shown {
    tab: TabId,
    show: bool,
}

impl Render for Shown {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .absolute()
            .top_0()
            .right_0()
            .w(px(200.0))
            .h(px(200.0))
            .children(self.show.then(|| tab_viewport(self.tab.clone())))
    }
}

fn hide(shown: &Entity<Shown>, cx: &mut TestAppContext) {
    cx.update(|cx| {
        shown.update(cx, |shown, cx| {
            shown.show = false;
            cx.notify();
        })
    });
    cx.run_until_parked();
}

fn focused_side_page(
    cx: &mut TestAppContext,
) -> (
    Browser,
    TabId,
    TabId,
    Entity<Shown>,
    chrome_slots::SlotHandle,
) {
    let (browser, first, second) = two_pages(cx);
    let shown = cx.update(|cx| {
        cx.new(|_| Shown {
            tab: second.clone(),
            show: true,
        })
    });
    let slot = cx.update(|cx| {
        chrome_slots::register(
            view_contribution(
                "side",
                SlotId::WindowRoot,
                Composition::Append,
                shown.clone().into(),
            ),
            cx,
        )
    });
    browser.redraw(cx);
    frames(&browser, cx, 2);
    browser.update(cx, |view, window, cx| {
        assert!(
            view.natives.focus(&second, window, cx),
            "the background viewport's page takes keyboard focus"
        );
    });
    cx.run_until_parked();
    assert!(page_holds_focus(&browser, cx, &second));
    assert_eq!(
        browser.active(),
        first,
        "focusing a viewport never activates its tab"
    );
    assert_eq!(
        browser.view(cx, |view| view.focused_viewport()),
        Some(second.clone())
    );

    (browser, first, second, shown, slot)
}

#[gpui::test]
fn windows_find_takes_the_keyboard_from_the_page_before_typing(cx: &mut TestAppContext) {
    cx.update(|cx| crate::platform::set(crate::platform::Platform::Windows, cx));
    let (browser, tab, _) = two_pages(cx);
    browser.host.take_calls();
    browser.keys(cx, "ctrl-f");
    assert!(browser.state().tab(tab.as_str()).unwrap().live.find.open);
    let handoff = crate::mock::HostCall::TakeKeyboardFromPage(browser.handle.window_id());
    assert!(browser.host.take_calls().contains(&handoff));
    browser.typed(cx, "needle");
    assert_eq!(
        browser.state().tab(tab.as_str()).unwrap().live.find.query,
        "needle"
    );
}

#[gpui::test]
fn find_searches_the_focused_side_page_without_activating_it(cx: &mut TestAppContext) {
    let (browser, first, second, shown, slot) = focused_side_page(cx);
    let find = |tab: &TabId| browser.state().tab(tab.as_str()).unwrap().live.find.clone();
    browser.run(cx, "findInPage");
    assert!(find(&second).open, "Find belongs to the focused viewport");
    assert!(!find(&first).open);
    let bar = browser.drawn(cx, "find-bar");
    let viewport = browser.update(cx, |_, window, _| {
        window
            .debug_bounds(&format!("tab-viewport:{second}"))
            .unwrap()
    });
    assert!(viewport.contains(&bar.center()));
    browser.typed(cx, "needle");
    assert_eq!(find(&second).query, "needle");
    assert!(!find(&first).open);
    assert_eq!(browser.active(), first);
    browser.keys(cx, "escape");
    assert!(!find(&second).open);
    assert!(page_holds_focus(&browser, cx, &second));
    browser.run(cx, "findInPage");
    assert!(find(&second).open);
    hide(&shown, cx);
    frames(&browser, cx, retry_frames());
    assert!(page_holds_focus(&browser, cx, &first));
    browser.run(cx, "findInPage");
    browser.typed(cx, "active");
    assert_eq!(find(&first).query, "active");
    assert_eq!(find(&second).query, "needle");
    cx.update(|cx| assert!(slot.dispose(cx)));
}

#[gpui::test]
fn unmounting_a_focused_background_viewport_returns_keyboard_focus_to_the_active_page(
    cx: &mut TestAppContext,
) {
    let (browser, first, _, shown, slot) = focused_side_page(cx);
    hide(&shown, cx);
    frames(&browser, cx, retry_frames());
    assert!(
        browser.view(cx, |view| view.focused_viewport().is_none()),
        "unmounting clears the focused viewport"
    );
    assert!(
        page_holds_focus(&browser, cx, &first),
        "the active page takes keyboard focus back when the focused viewport unmounts"
    );
    cx.update(|cx| assert!(slot.dispose(cx)));
}

#[gpui::test]
fn replacing_the_root_under_the_focused_page_hands_focus_to_the_next_page_shown(
    cx: &mut TestAppContext,
) {
    let (browser, first, second) = two_pages(cx);
    let shown = second.clone();
    let root = cx.update(|cx| {
        chrome_slots::register(
            Contribution::new(
                "tiles",
                SlotId::WindowRoot,
                Composition::Replace,
                move |_, _| {
                    div()
                        .size_full()
                        .child(tab_viewport(shown.clone()))
                        .into_any_element()
                },
            ),
            cx,
        )
    });
    browser.redraw(cx);
    frames(&browser, cx, 2);
    assert!(
        browser.update(cx, |view, _, cx| view
            .natives
            .focus_handle(&first, cx)
            .is_none()),
        "the replaced root released the focused page"
    );
    assert!(
        window_holds_focus(&browser, cx),
        "keyboard focus stays on the browser window so its shortcuts keep working"
    );

    browser.activate_tab(cx, &second);
    frames(&browser, cx, retry_frames());
    assert!(
        page_holds_focus(&browser, cx, &second),
        "the page the replaced root shows takes keyboard focus once it is active"
    );
    cx.update(|cx| assert!(root.dispose(cx)));
}
