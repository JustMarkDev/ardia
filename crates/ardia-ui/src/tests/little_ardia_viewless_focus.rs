use std::sync::Arc;
use std::time::Duration;

use ardia_state::{Action, NewTab, TabId};
use gpui::{TestAppContext, WindowHandle};

use super::little_ardia_counts::little_ardia;
use super::support::{InWindow, OpenWindow};
use crate::host::UiHost as _;
use crate::little_ardia::LittleArdiaWindowView;
use crate::mock::MockUiHost;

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

fn viewless_little_ardia(cx: &mut TestAppContext) -> (Arc<MockUiHost>, Little, TabId) {
    let host = MockUiHost::fresh();
    host.enable_viewless_page_slots();
    let (handle, tab) = little_ardia(cx, &host, false);
    frames(handle, cx, 4);
    (host, handle, tab)
}

fn asks_after(
    host: &Arc<MockUiHost>,
    handle: Little,
    cx: &mut TestAppContext,
    act: impl FnOnce(&mut TestAppContext),
) -> Vec<TabId> {
    let before = host.page_focus_asks().len();
    act(cx);
    frames(handle, cx, 4);
    host.page_focus_asks().split_off(before)
}

fn open_address_bar(handle: Little, cx: &mut TestAppContext) {
    cx.simulate_keystrokes(handle.into(), &crate::tests::support::chord("cmd-l"));
    cx.run_until_parked();
}

#[gpui::test]
fn a_viewless_little_ardia_hands_its_page_the_keyboard_when_it_opens(cx: &mut TestAppContext) {
    let (host, _, tab) = viewless_little_ardia(cx);
    assert_eq!(
        host.page_focus_asks(),
        vec![tab],
        "an engine that serves no page views never attaches one, so Little Ardia asks it for page focus once"
    );
}

#[gpui::test]
fn closing_the_address_bar_hands_a_viewless_page_the_keyboard_again(cx: &mut TestAppContext) {
    let (host, handle, tab) = viewless_little_ardia(cx);
    let while_open = asks_after(&host, handle, cx, |cx| open_address_bar(handle, cx));
    assert!(
        while_open.is_empty(),
        "the open address bar keeps the keys: {while_open:?}"
    );
    let asks = asks_after(&host, handle, cx, |cx| {
        cx.simulate_keystrokes(handle.into(), "escape")
    });
    assert_eq!(asks, vec![tab]);
}

#[gpui::test]
fn switching_little_ardia_to_another_viewless_page_hands_it_the_keyboard(cx: &mut TestAppContext) {
    let (host, handle, first) = viewless_little_ardia(cx);
    let window = handle.read_view(cx, |view, _| view.window_id().clone());
    let second = host
        .store()
        .dispatch(Action::NewTab {
            window,
            tab: NewTab {
                url: Some("https://second.example/".to_owned()),
                ..NewTab::default()
            },
        })
        .unwrap()
        .tab
        .unwrap();
    frames(handle, cx, 4);
    assert_eq!(host.page_focus_asks(), vec![first.clone(), second]);
    let asks = asks_after(&host, handle, cx, |_| {
        host.store()
            .dispatch(Action::ActivateTab { tab: first.clone() })
            .unwrap();
    });
    assert_eq!(asks, vec![first]);
    let idle = asks_after(&host, handle, cx, |_| {});
    assert!(
        idle.is_empty(),
        "a page already handed the keyboard is not asked again on every sync: {idle:?}"
    );
}

#[gpui::test]
fn a_little_ardia_page_on_an_engine_that_serves_views_waits_for_its_view(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    host.enable_page_slots();
    let (handle, _) = little_ardia(cx, &host, false);
    frames(handle, cx, 4);
    assert!(
        host.page_focus_asks().is_empty(),
        "macOS and Linux pages are focused once their native view attaches: {:?}",
        host.page_focus_asks()
    );
}

#[gpui::test]
fn a_little_ardia_page_with_a_native_view_is_focused_through_it(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    let (handle, tab) = little_ardia(cx, &host, true);
    frames(handle, cx, 4);
    assert!(handle.with_view(cx, |view, window, cx| {
        view.page_focus_handle(&tab, cx)
            .is_some_and(|page| page.is_focused(window))
    }));
    assert_eq!(host.page_focus_asks(), vec![tab]);
}

#[gpui::test]
fn opening_find_takes_the_keyboard_from_a_viewless_page(cx: &mut TestAppContext) {
    let (host, handle, _) = viewless_little_ardia(cx);
    let gpui_window = handle.window_id();
    let took = |host: &Arc<MockUiHost>| {
        host.calls()
            .iter()
            .filter(|call| **call == crate::mock::HostCall::TakeKeyboardFromPage(gpui_window))
            .count()
    };
    let before = took(&host);
    cx.simulate_keystrokes(handle.into(), &crate::tests::support::chord("cmd-f"));
    frames(handle, cx, 2);
    assert_eq!(
        took(&host),
        before + 1,
        "the find bar takes the keyboard from a page that holds it, as the browser window's does"
    );
}
