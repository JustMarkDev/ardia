use std::sync::Arc;
use std::time::Duration;

use ardia_state::{Action, NewTab, PageUpdate, TabId, WindowId};
use gpui::{Focusable as _, TestAppContext, WindowHandle, point, px};

use super::little_ardia_counts::little_ardia;
use super::support::{InWindow, OpenWindow};
use crate::host::UiHost as _;
use crate::little_ardia::LittleArdiaWindowView;
use crate::mock::MockUiHost;
use crate::msg::{MenuTarget, Msg};

const FRAME: Duration = Duration::from_micros(16_667);

type Little = WindowHandle<LittleArdiaWindowView>;

fn frames(handle: Little, cx: &mut TestAppContext, count: usize) {
    for _ in 0..count {
        cx.executor().advance_clock(FRAME);
        cx.in_window(handle.into(), |_, window, cx| {
            window.simulate_next_frame(cx)
        });
        cx.run_until_parked();
    }
}

fn page_holds_focus(handle: Little, cx: &mut TestAppContext, tab: &TabId) -> bool {
    handle.with_view(cx, |view, window, cx| {
        view.page_focus_handle(tab, cx)
            .is_some_and(|page| page.is_focused(window))
    })
}

fn window_holds_focus(handle: Little, cx: &mut TestAppContext) -> bool {
    handle.with_view(cx, |view, window, cx| {
        view.focus_handle(cx).is_focused(window)
    })
}

fn window_id(handle: Little, cx: &mut TestAppContext) -> WindowId {
    handle.read_view(cx, |view, _| view.window_id().clone())
}

fn give_page_view(host: &Arc<MockUiHost>, tab: &TabId) {
    host.set_native_views(
        tab.clone(),
        Some(ardia_engine::NativeViewHandle(
            0x2000 as *mut std::ffi::c_void,
        )),
        None,
    );
}

fn second_tab(
    host: &Arc<MockUiHost>,
    handle: Little,
    cx: &mut TestAppContext,
    first: &TabId,
) -> TabId {
    let second = host
        .store()
        .dispatch(Action::NewTab {
            window: window_id(handle, cx),
            tab: NewTab {
                url: Some("https://second.example/".to_owned()),
                ..NewTab::default()
            },
        })
        .expect("a second tab")
        .tab
        .expect("a tab id");
    host.store()
        .dispatch(Action::ActivateTab { tab: first.clone() })
        .expect("the first tab shows again");
    frames(handle, cx, 3);
    second
}

fn second_page(
    host: &Arc<MockUiHost>,
    handle: Little,
    cx: &mut TestAppContext,
    first: &TabId,
) -> TabId {
    let second = second_tab(host, handle, cx, first);
    give_page_view(host, &second);
    second
}

fn page_takes_the_keys(handle: Little, cx: &mut TestAppContext, tab: &TabId) {
    cx.simulate_keystrokes(handle.into(), &crate::tests::support::chord("cmd-l"));
    cx.run_until_parked();
    cx.simulate_keystrokes(handle.into(), "escape");
    frames(handle, cx, 3);
    assert!(
        page_holds_focus(handle, cx, tab),
        "the page holds the keys before the test acts"
    );
}

fn close(host: &Arc<MockUiHost>, cx: &mut TestAppContext, tab: &TabId) {
    host.store()
        .dispatch(Action::CloseTabs {
            tabs: vec![tab.clone()],
            last_closes_window: false,
        })
        .expect("the tab closes");
    cx.run_until_parked();
}

#[gpui::test]
fn closing_the_focused_little_ardia_tab_hands_the_keys_to_the_page_left(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    let (handle, first) = little_ardia(cx, &host, true);
    let second = second_page(&host, handle, cx, &first);
    page_takes_the_keys(handle, cx, &first);

    close(&host, cx, &first);
    let window = window_id(handle, cx);
    let state = host.store().snapshot();
    assert!(
        state.window(window.as_str()).is_some(),
        "the window stays open"
    );
    assert_eq!(
        state.active_tab(window.as_str()).map(|tab| tab.id.clone()),
        Some(second.clone())
    );
    assert!(
        window_holds_focus(handle, cx) || page_holds_focus(handle, cx, &second),
        "the window does not keep the closed page's focus handle"
    );

    let before = host.page_focus_asks().len();
    frames(handle, cx, 4);
    assert!(
        page_holds_focus(handle, cx, &second),
        "the page left open takes the keys after the focused page closes"
    );
    assert_eq!(host.page_focus_asks().split_off(before), vec![second]);
}

#[gpui::test]
fn closing_the_focused_little_ardia_tab_hands_the_keys_to_a_page_whose_view_comes_later(
    cx: &mut TestAppContext,
) {
    let host = MockUiHost::fresh();
    let (handle, first) = little_ardia(cx, &host, true);
    let second = second_tab(&host, handle, cx, &first);
    page_takes_the_keys(handle, cx, &first);

    close(&host, cx, &first);
    frames(handle, cx, 2);
    assert!(
        window_holds_focus(handle, cx),
        "the window holds the keys while the page left open has no view yet"
    );

    let before = host.page_focus_asks().len();
    give_page_view(&host, &second);
    handle.with_view(cx, |_, _, cx| cx.notify());
    frames(handle, cx, 4);
    assert!(
        page_holds_focus(handle, cx, &second),
        "the page left open takes the keys once its view arrives"
    );
    assert_eq!(host.page_focus_asks().split_off(before), vec![second]);
}

#[gpui::test]
fn closing_a_background_little_ardia_tab_leaves_the_keys_on_the_page(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    let (handle, first) = little_ardia(cx, &host, true);
    let second = second_page(&host, handle, cx, &first);
    page_takes_the_keys(handle, cx, &first);

    close(&host, cx, &second);
    frames(handle, cx, 4);
    assert!(
        page_holds_focus(handle, cx, &first),
        "closing a tab behind the page keeps the keys on the page"
    );
}

fn send(handle: Little, cx: &mut TestAppContext, msg: Msg) {
    let emit = handle.read_view(cx, |view, _| view.emit.clone());
    cx.in_window(handle.into(), |_, window, cx| emit.send(msg, window, cx));
    cx.run_until_parked();
}

fn focus_the_window(handle: Little, cx: &mut TestAppContext) {
    handle.with_view(cx, |view, window, cx| {
        window.focus(&view.focus_handle(cx), cx)
    });
    cx.run_until_parked();
}

fn page_update_under_the_menu(host: &Arc<MockUiHost>, handle: Little, cx: &mut TestAppContext) {
    assert!(
        window_holds_focus(handle, cx),
        "the menu keeps the keys on the window"
    );
    let tab = host
        .store()
        .snapshot()
        .active_tab(window_id(handle, cx).as_str())
        .map(|tab| tab.id.clone())
        .expect("a tab");
    host.store()
        .dispatch(Action::UpdatePage {
            tab,
            update: PageUpdate {
                title: Some("Story".to_owned()),
                ..Default::default()
            },
        })
        .expect("the page title changes");
    frames(handle, cx, 4);
}

#[gpui::test]
fn an_open_little_ardia_menu_keeps_the_keys_until_it_closes(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    let (handle, tab) = little_ardia(cx, &host, true);
    send(
        handle,
        cx,
        Msg::Menu(Some((MenuTarget::LittleProfile, point(px(40.), px(20.))))),
    );
    focus_the_window(handle, cx);
    let before = host.page_focus_asks().len();
    page_update_under_the_menu(&host, handle, cx);
    assert!(
        !page_holds_focus(handle, cx, &tab),
        "the open menu keeps the keys from the page"
    );
    assert!(host.page_focus_asks().split_off(before).is_empty());

    cx.simulate_keystrokes(handle.into(), "escape");
    frames(handle, cx, 4);
    assert!(
        host.store()
            .snapshot()
            .window(window_id(handle, cx).as_str())
            .is_some(),
        "escape closed the menu, not the window"
    );
    assert!(
        page_holds_focus(handle, cx, &tab),
        "closing the menu hands the keys to the page"
    );
    assert_eq!(host.page_focus_asks().split_off(before), vec![tab]);
}

#[gpui::test]
fn leaving_little_ardia_closes_its_open_menu_like_the_browser_window(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    let (handle, _) = little_ardia(cx, &host, true);
    send(
        handle,
        cx,
        Msg::Menu(Some((MenuTarget::LittleProfile, point(px(40.), px(20.))))),
    );
    assert!(handle.read_view(cx, |view, _| view.menu_open()));

    gpui::VisualTestContext::from_window(handle.into(), cx).deactivate_window();
    cx.run_until_parked();
    assert!(
        !handle.read_view(cx, |view, _| view.menu_open()),
        "a menu left open over another app's window never dismisses on its own"
    );
}

#[gpui::test]
fn a_native_menu_keeps_little_ardia_keys_until_menu_tracking_ends(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    let (handle, tab) = little_ardia(cx, &host, true);
    host.set_native_menu_open(true);
    focus_the_window(handle, cx);
    let before = host.page_focus_asks().len();
    page_update_under_the_menu(&host, handle, cx);
    assert!(
        !page_holds_focus(handle, cx, &tab),
        "a tracking native menu keeps the keys from the page"
    );

    host.close_menu(false);
    frames(handle, cx, 4);
    assert!(
        page_holds_focus(handle, cx, &tab),
        "the end of menu tracking hands the keys to the page"
    );
    assert_eq!(host.page_focus_asks().split_off(before), vec![tab]);
}

#[gpui::test]
fn a_little_ardia_extension_menu_closes_when_its_extension_is_removed(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    let (handle, _) = little_ardia(cx, &host, false);
    host.set_extensions(vec![crate::host_data::ExtensionItem {
        id: "a".into(),
        name: "Alpha".into(),
        enabled: true,
        ..Default::default()
    }]);
    send(
        handle,
        cx,
        Msg::Menu(Some((
            MenuTarget::Extension("a".into()),
            point(px(40.), px(20.)),
        ))),
    );
    frames(handle, cx, 2);
    let mut visual = gpui::VisualTestContext::from_window(handle.into(), cx);
    assert!(
        visual.debug_bounds("context-menu").is_some(),
        "the extension's menu is drawn"
    );
    host.set_extensions(Vec::new());
    visual.run_until_parked();
    visual.update(|window, _| window.refresh());
    visual.run_until_parked();
    assert!(
        visual.debug_bounds("context-menu").is_none(),
        "the extension's menu closes with its extension"
    );
}

#[gpui::test]
fn a_little_ardia_reload_menu_closes_when_its_tab_closes(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    let (handle, first) = little_ardia(cx, &host, false);
    let second = second_tab(&host, handle, cx, &first);
    send(
        handle,
        cx,
        Msg::Menu(Some((
            MenuTarget::Reload(second.clone()),
            point(px(40.), px(20.)),
        ))),
    );
    frames(handle, cx, 2);
    let mut visual = gpui::VisualTestContext::from_window(handle.into(), cx);
    assert!(
        visual.debug_bounds("context-menu").is_some(),
        "the reload menu is drawn"
    );
    close(&host, cx, &second);
    let mut visual = gpui::VisualTestContext::from_window(handle.into(), cx);
    visual.update(|window, _| window.refresh());
    visual.run_until_parked();
    assert!(
        visual.debug_bounds("context-menu").is_none(),
        "the reload menu closes with its tab"
    );
}
