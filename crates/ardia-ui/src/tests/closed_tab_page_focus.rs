use ardia_state::model::Orientation;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, TabId};
use gpui::{Focusable as _, TestAppContext};

use super::support::{
    Browser, advance_frames, outlast_page_focus_wait, page_holds_focus, retry_frames,
    send_and_park, sleep_frames as frames,
};
use crate::host::UiHost as _;

fn any_page_holds_focus(browser: &Browser, cx: &mut TestAppContext) -> bool {
    browser
        .handle
        .update(cx, |view, window, cx| view.natives.holds_focus(window, cx))
        .expect("the window is open")
}

fn page_view_of(index: usize) -> ardia_engine::NativeViewHandle {
    ardia_engine::NativeViewHandle((0x1000 * (index + 1)) as *mut std::ffi::c_void)
}

fn pages_with_views(cx: &mut TestAppContext, count: usize) -> (Browser, Vec<TabId>) {
    let browser = Browser::open(cx);
    let tabs: Vec<TabId> = (0..count)
        .map(|i| {
            let tab = browser.new_tab(cx, &format!("https://closed{i}.test/page"));
            browser
                .host
                .set_native_views(tab.clone(), Some(page_view_of(i)), None);
            tab
        })
        .collect();
    browser.redraw(cx);
    browser.settle_rows(cx);
    outlast_page_focus_wait(cx);
    frames(&browser, cx, retry_frames());
    (browser, tabs)
}

fn focused_on(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) {
    browser.act(cx, Action::ActivateTab { tab: tab.clone() });
    frames(browser, cx, retry_frames());
    assert!(
        page_holds_focus(browser, cx, tab),
        "the active page has keyboard focus before it is closed"
    );
}

#[gpui::test]
fn closing_the_focused_tab_hands_keyboard_focus_to_the_next_page(cx: &mut TestAppContext) {
    let (browser, tabs) = pages_with_views(cx, 3);
    focused_on(&browser, cx, &tabs[1]);
    browser.keys(cx, "cmd-w");
    assert!(
        browser.state().tab(tabs[1].as_str()).is_none(),
        "the shortcut closed the focused tab"
    );
    let next = browser.active();
    assert_ne!(next, tabs[1]);
    frames(&browser, cx, retry_frames());
    assert!(
        page_holds_focus(&browser, cx, &next),
        "the page that became active after its focused neighbour closed takes keyboard focus"
    );
}

#[gpui::test]
fn closing_the_focused_tab_from_the_store_hands_keyboard_focus_to_the_next_page(
    cx: &mut TestAppContext,
) {
    let (browser, tabs) = pages_with_views(cx, 3);
    focused_on(&browser, cx, &tabs[2]);
    browser.act(
        cx,
        Action::CloseTabs {
            tabs: vec![tabs[2].clone()],
            last_closes_window: false,
        },
    );
    let next = browser.active();
    assert_ne!(next, tabs[2]);
    frames(&browser, cx, retry_frames());
    assert!(
        page_holds_focus(&browser, cx, &next),
        "a tab closed from elsewhere while focused leaves keyboard focus on the page that replaced it"
    );
}

#[gpui::test]
fn moving_the_focused_tab_to_another_window_hands_keyboard_focus_to_the_next_page(
    cx: &mut TestAppContext,
) {
    let (browser, tabs) = pages_with_views(cx, 3);
    let other = browser
        .host
        .open_window(WindowKind::Main, Some("https://elsewhere.test/page"))
        .expect("a second window");
    cx.update(|cx| {
        crate::open_browser_window(
            browser.host.clone(),
            crate::OpenWindowTarget {
                window_id: other.clone(),
                ..crate::OpenWindowTarget::default()
            },
            cx,
        )
    })
    .expect("the second window opens");
    cx.run_until_parked();
    browser
        .handle
        .update(cx, |_, window, _| window.activate_window())
        .expect("the window is open");
    focused_on(&browser, cx, &tabs[1]);
    browser.act(
        cx,
        Action::MoveTab {
            tab: tabs[1].clone(),
            window: other.clone(),
            index: 0,
        },
    );
    assert_eq!(
        browser.state().tab(tabs[1].as_str()).map(|t| &t.window_id),
        Some(&other),
        "the focused tab moved to the other window"
    );
    let next = browser.active();
    assert_ne!(next, tabs[1]);
    frames(&browser, cx, retry_frames());
    assert!(
        page_holds_focus(&browser, cx, &next),
        "the window the focused tab left hands keyboard focus to its next page"
    );
}

#[gpui::test]
fn closing_a_tab_behind_an_open_command_bar_keeps_the_bar_focused(cx: &mut TestAppContext) {
    let (browser, tabs) = pages_with_views(cx, 3);
    focused_on(&browser, cx, &tabs[1]);
    browser.keys(cx, "cmd-l");
    frames(&browser, cx, 2);
    let bar_focused = |browser: &Browser, cx: &mut TestAppContext| {
        browser
            .handle
            .update(cx, |view, window, cx| {
                view.panel.is_open() && view.panel.input.focus_handle(cx).is_focused(window)
            })
            .expect("the window is open")
    };
    assert!(
        bar_focused(&browser, cx),
        "the command bar holds focus before the tab closes"
    );
    browser.act(
        cx,
        Action::CloseTabs {
            tabs: vec![tabs[0].clone()],
            last_closes_window: false,
        },
    );
    frames(&browser, cx, retry_frames());
    assert_eq!(browser.active(), tabs[1]);
    assert!(
        bar_focused(&browser, cx),
        "the command bar the person is typing in keeps focus when a tab closes behind it"
    );
    assert!(
        !any_page_holds_focus(&browser, cx),
        "no page steals focus from the open command bar"
    );
}

fn split_with_focus_on_the_inactive_pane(
    cx: &mut TestAppContext,
    before_focus: impl FnOnce(&Browser, &mut TestAppContext),
) -> (Browser, TabId, TabId) {
    let (browser, tabs) = pages_with_views(cx, 3);
    focused_on(&browser, cx, &tabs[1]);
    browser.act(
        cx,
        Action::SplitTabs {
            tabs: vec![tabs[0].clone(), tabs[1].clone()],
            orientation: Orientation::Horizontal,
        },
    );
    frames(&browser, cx, retry_frames());
    let active = browser.active();
    let other = if active == tabs[0] {
        tabs[1].clone()
    } else {
        tabs[0].clone()
    };
    before_focus(&browser, cx);
    browser
        .handle
        .update(cx, |view, window, cx| {
            assert!(
                view.natives.focus(&other, window, cx),
                "the inactive pane's view takes keyboard focus"
            );
            browser.host.dispatch(Action::CloseTabs {
                tabs: vec![other.clone()],
                last_closes_window: false,
            });
        })
        .expect("the window is open");
    cx.run_until_parked();
    assert!(
        browser.state().tab(other.as_str()).is_none(),
        "the page that held focus closed"
    );
    assert_eq!(
        browser.active(),
        active,
        "the active tab stays the same while the focused page closes"
    );
    (browser, active, other)
}

#[gpui::test]
fn a_page_view_at_a_freed_views_address_still_activates_its_pane_on_focus(cx: &mut TestAppContext) {
    let (browser, tabs) = pages_with_views(cx, 3);
    focused_on(&browser, cx, &tabs[1]);
    browser.act(
        cx,
        Action::SplitTabs {
            tabs: vec![tabs[0].clone(), tabs[1].clone()],
            orientation: Orientation::Horizontal,
        },
    );
    frames(&browser, cx, retry_frames());
    let active = browser.active();
    let (other_index, other) = tabs
        .iter()
        .enumerate()
        .take(2)
        .find(|(_, tab)| **tab != active)
        .map(|(index, tab)| (index, tab.clone()))
        .expect("the split has an inactive pane");
    let freed_address = page_view_of(other_index);
    browser.host.set_native_views(other.clone(), None, None);
    browser.redraw(cx);
    browser
        .host
        .set_native_views(other.clone(), Some(freed_address), None);
    browser.redraw(cx);
    browser
        .handle
        .update(cx, |view, window, cx| {
            assert!(
                view.natives.focus(&other, window, cx),
                "the pane's new page view takes keyboard focus"
            );
        })
        .expect("the window is open");
    frames(&browser, cx, retry_frames());
    assert_eq!(
        browser.active(),
        other,
        "focusing the pane's new page view activates its tab"
    );
}

#[gpui::test]
fn a_closed_page_that_held_focus_without_becoming_active_returns_focus_to_the_active_page(
    cx: &mut TestAppContext,
) {
    let (browser, active, _) = split_with_focus_on_the_inactive_pane(cx, |_, _| {});
    frames(&browser, cx, retry_frames());
    assert!(
        page_holds_focus(&browser, cx, &active),
        "focus released with the closed page returns to the active page even though the active tab did not change"
    );
}

#[gpui::test]
fn a_closed_page_that_held_focus_under_a_peek_leaves_the_keyboard_on_the_browser_window(
    cx: &mut TestAppContext,
) {
    let (browser, _, _) = split_with_focus_on_the_inactive_pane(cx, |browser, cx| {
        browser.act(
            cx,
            Action::OpenPeek {
                window: browser.window.clone(),
                url: "https://peek.test/page".into(),
                source: None,
            },
        );
    });
    assert!(
        browser
            .state()
            .shown_peek(browser.window.as_str())
            .is_some(),
        "the peek stays open, so no page takes focus back"
    );
    let window_holds_focus = browser
        .handle
        .update(cx, |view, window, _| view.focus.is_focused(window))
        .expect("the window is open");
    assert!(
        window_holds_focus,
        "the browser window keeps keyboard focus so its shortcuts still reach it after the focused page closed"
    );
    browser.keys(cx, "escape");
    assert!(
        browser
            .state()
            .shown_peek(browser.window.as_str())
            .is_none(),
        "escape still reaches the browser window and dismisses the peek"
    );
}

#[gpui::test]
fn search_tabs_releases_the_keyboard_when_the_field_disappears(cx: &mut TestAppContext) {
    let (browser, tabs) = pages_with_views(cx, 2);
    focused_on(&browser, cx, &tabs[0]);
    let window = browser.window.as_str();
    for (query, key, expected) in [
        ("", "escape", &tabs[0]),
        ("nothingmatches", "enter", &tabs[0]),
        ("closed0", "enter", &tabs[0]),
        ("closed1", "enter", &tabs[1]),
    ] {
        browser.keys(cx, "cmd-shift-a");
        assert!(crate::sidebar::search_tabs::is_open(window));
        assert!(!any_page_holds_focus(&browser, cx));
        if !query.is_empty() {
            browser.typed(cx, query);
        }
        let asks = browser.host.page_focus_asks().len();
        browser.keys(cx, key);
        assert!(!crate::sidebar::search_tabs::is_open(window));
        assert_eq!(&browser.active(), expected);
        assert!(page_holds_focus(&browser, cx, expected), "{query} {key}");
        advance_frames(&browser, cx, 4);
        assert_eq!(
            browser.host.page_focus_asks()[asks..].last(),
            Some(expected)
        );
    }
}

#[gpui::test]
fn search_tabs_leaves_a_newly_focused_command_bar_alone(cx: &mut TestAppContext) {
    let (browser, tabs) = pages_with_views(cx, 2);
    focused_on(&browser, cx, &tabs[0]);
    browser.keys(cx, "cmd-shift-a");
    browser.keys(cx, "cmd-l");
    assert!(!crate::sidebar::search_tabs::is_open(
        browser.window.as_str()
    ));
    browser.keys(cx, "cmd-shift-a");
    assert!(crate::sidebar::search_tabs::is_open(
        browser.window.as_str()
    ));
    browser.keys(cx, "escape");
    browser.typed(cx, "stilltyping");
    assert!(
        browser
            .handle
            .update(cx, |view, window, cx| {
                view.panel.input.focus_handle(cx).is_focused(window)
                    && view.panel.input.read(cx).text() == "stilltyping"
            })
            .unwrap()
    );
}

#[gpui::test]
fn search_tabs_returns_typing_to_the_new_tab_field(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.new_tab(cx, "");
    assert!(browser.view(cx, |view| view.panel.is_hero()));
    browser.keys(cx, "cmd-shift-a");
    assert!(crate::sidebar::search_tabs::is_open(
        browser.window.as_str()
    ));
    browser.keys(cx, "escape");
    browser.typed(cx, "typing");
    browser
        .handle
        .update(cx, |view, _, cx| {
            assert_eq!(view.panel.input.read(cx).text(), "typing");
        })
        .unwrap();
}

#[gpui::test]
fn closing_sidebar_editors_returns_the_keyboard_to_the_page(cx: &mut TestAppContext) {
    let (browser, tabs) = pages_with_views(cx, 2);
    focused_on(&browser, cx, &tabs[0]);
    let key = browser.window.as_str();
    send_and_park(&browser, cx, crate::msg::Msg::command("changeTabIcon"));
    assert!(crate::sidebar::icon_picker::is_open(key));
    browser.keys(cx, "escape");
    assert!(!crate::sidebar::icon_picker::is_open(key));
    assert!(page_holds_focus(&browser, cx, &tabs[0]));
    crate::sidebar::tile_letters::open(key, Some(tabs[0].clone()));
    browser.redraw(cx);
    assert!(browser.bounds(cx, "tile-letters").is_some());
    browser.keys(cx, "escape");
    assert!(crate::sidebar::tile_letters::open_tab(key).is_none());
    assert!(page_holds_focus(&browser, cx, &tabs[0]));
}
