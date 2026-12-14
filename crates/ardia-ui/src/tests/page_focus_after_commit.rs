use std::sync::atomic::{AtomicUsize, Ordering};

use ardia_state::model::Orientation;
use ardia_state::windows::Popover;
use ardia_state::{Action, NewTab, TabId};
use gpui::{Focusable as _, TestAppContext, VisualTestContext, point, px};

use super::support::{
    Browser, activate, advance_frames as frames, outlast_page_focus_wait, page_holds_focus,
    send_and_park as send,
};
use crate::host::UiHost as _;
use crate::msg::{FindMsg, MenuTarget, Msg, RenameTarget};

const EXTENSION_NEW_TAB: &str = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/newtab.html";

static NEXT_PAGE_VIEW: AtomicUsize = AtomicUsize::new(0x1000);

fn attach_page(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) {
    let raw = NEXT_PAGE_VIEW.fetch_add(0x10, Ordering::Relaxed);
    browser.host.set_native_views(
        tab.clone(),
        Some(ardia_engine::NativeViewHandle(raw as *mut std::ffi::c_void)),
        None,
    );
    browser.redraw(cx);
    browser.settle_rows(cx);
}

fn open_active(cx: &mut TestAppContext) -> Browser {
    let browser = Browser::open(cx);
    activate(cx, browser.handle.into());
    assert!(window_active(&browser, cx), "the browser window is key");
    browser
}

fn window_active(browser: &Browser, cx: &mut TestAppContext) -> bool {
    browser
        .handle
        .update(cx, |_, window, _| window.is_window_active())
        .expect("the window is open")
}

fn deactivate(browser: &Browser, cx: &mut TestAppContext) {
    VisualTestContext::from_window(browser.handle.into(), cx).deactivate_window();
    assert!(
        !window_active(browser, cx),
        "the browser window resigned key"
    );
}

fn give_page_focus(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) {
    let focused = browser
        .handle
        .update(cx, |view, window, cx| view.natives.focus(tab, window, cx))
        .expect("the window is open");
    assert!(focused, "the page's view takes GPUI focus");
    frames(browser, cx, 2);
    assert!(page_holds_focus(browser, cx, tab));
}

fn shown_page(cx: &mut TestAppContext) -> (Browser, TabId) {
    let browser = open_active(cx);
    let tab = browser.new_tab(cx, "https://first.example/");
    attach_page(&browser, cx, &tab);
    outlast_page_focus_wait(cx);
    frames(&browser, cx, 12);
    assert!(
        page_holds_focus(&browser, cx, &tab),
        "the shown page starts with keyboard focus"
    );
    (browser, tab)
}

fn asks_after_commit(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) -> Vec<TabId> {
    asks_after_commit_while(browser, cx, tab, |_, _| {})
}

fn asks_after_commit_while(
    browser: &Browser,
    cx: &mut TestAppContext,
    tab: &TabId,
    during_the_delay: impl FnOnce(&Browser, &mut TestAppContext),
) -> Vec<TabId> {
    let before = browser.host.page_focus_asks().len();
    browser
        .host
        .commit_document(browser.window.clone(), tab.clone());
    cx.run_until_parked();
    during_the_delay(browser, cx);
    frames(browser, cx, 4);
    browser.host.page_focus_asks().split_off(before)
}

#[gpui::test]
fn hosted_page_without_a_native_view_only_regains_keys_while_active(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| host.enable_page_slots());
    activate(cx, browser.handle.into());
    let first = browser.new_tab(cx, "https://first.example/");
    let second = browser.new_tab(cx, "https://second.example/");
    frames(&browser, cx, 4);
    assert!(asks_after_commit(&browser, cx, &first).is_empty());
    assert_eq!(
        asks_after_commit(&browser, cx, &second),
        vec![second.clone()]
    );
    assert!(asks_after_commit_while(&browser, cx, &second, deactivate).is_empty());
}

#[gpui::test]
fn a_committed_document_hands_the_engine_page_focus_again(cx: &mut TestAppContext) {
    let (browser, tab) = shown_page(cx);
    let asks = asks_after_commit(&browser, cx, &tab);
    assert_eq!(
        asks,
        vec![tab.clone()],
        "a cross-origin commit swaps Chromium's page view, so the page is focused again"
    );
    assert!(page_holds_focus(&browser, cx, &tab));
}

#[gpui::test]
fn only_the_focused_page_is_handed_focus_again_after_a_commit(cx: &mut TestAppContext) {
    let (browser, first) = shown_page(cx);
    let second = browser.new_tab(cx, "https://second.example/");
    attach_page(&browser, cx, &second);
    give_page_focus(&browser, cx, &second);
    let asks = asks_after_commit(&browser, cx, &second);
    assert_eq!(asks, vec![second.clone()]);
    let asks = asks_after_commit(&browser, cx, &first);
    assert!(
        !asks.contains(&first),
        "a tab in the background never takes focus when its document commits: {asks:?}"
    );
    assert!(page_holds_focus(&browser, cx, &second));
    assert!(!page_holds_focus(&browser, cx, &first));
}

#[gpui::test]
fn a_commit_leaves_the_command_bar_focused(cx: &mut TestAppContext) {
    let (browser, tab) = shown_page(cx);
    browser.keys(cx, "cmd-l");
    assert!(browser.view(cx, |view| view.panel().is_open()));
    let asks = asks_after_commit(&browser, cx, &tab);
    assert!(asks.is_empty(), "the command bar keeps the keyboard");
    let bar_focused = browser
        .handle
        .update(cx, |view, window, cx| {
            view.panel.input.focus_handle(cx).is_focused(window)
        })
        .expect("the window is open");
    assert!(bar_focused);
    assert!(!page_holds_focus(&browser, cx, &tab));
}

#[gpui::test]
fn a_commit_leaves_the_find_bar_focused(cx: &mut TestAppContext) {
    let (browser, tab) = shown_page(cx);
    send(&browser, cx, Msg::Find(FindMsg::Open));
    frames(&browser, cx, 2);
    let asks = asks_after_commit(&browser, cx, &tab);
    assert!(asks.is_empty(), "the find bar keeps the keyboard");
    let find_focused = browser
        .handle
        .update(cx, |view, window, cx| {
            view.find_input.focus_handle(cx).is_focused(window)
        })
        .expect("the window is open");
    assert!(find_focused);
}

#[gpui::test]
fn a_commit_leaves_a_tab_rename_focused(cx: &mut TestAppContext) {
    let (browser, tab) = shown_page(cx);
    send(
        &browser,
        cx,
        Msg::Rename(Some(RenameTarget::Tab(tab.clone()))),
    );
    frames(&browser, cx, 2);
    let asks = asks_after_commit(&browser, cx, &tab);
    assert!(asks.is_empty(), "the rename field keeps the keyboard");
    assert!(browser.view(cx, |view| view.ui().rename.is_some()));
    assert!(!page_holds_focus(&browser, cx, &tab));
}

#[gpui::test]
fn a_commit_on_an_extensions_new_tab_page_leaves_the_omnibar_alone(cx: &mut TestAppContext) {
    let browser = open_active(cx);
    browser
        .host
        .set_extension_new_tab_page(Some(EXTENSION_NEW_TAB.to_owned()));
    let tab = browser
        .host
        .store()
        .dispatch(Action::NewTab {
            window: browser.window.clone(),
            tab: NewTab {
                url: Some(EXTENSION_NEW_TAB.to_owned()),
                ..NewTab::default()
            },
        })
        .expect("a new tab")
        .tab
        .expect("a tab id");
    browser.host.open_extension_new_tab_page_in(tab.clone());
    cx.run_until_parked();
    attach_page(&browser, cx, &tab);
    frames(&browser, cx, 6);
    let asks = asks_after_commit(&browser, cx, &tab);
    assert!(asks.is_empty());
    let forced = browser
        .handle
        .update(cx, |view, window, cx| view.natives.focus(&tab, window, cx))
        .expect("the window is open");
    assert!(forced, "the extension's page view can hold GPUI focus");
    let asks = asks_after_commit(&browser, cx, &tab);
    assert!(
        asks.is_empty(),
        "an extension's New Tab page never pulls the keyboard back on a commit"
    );
}

#[gpui::test]
fn a_popover_opened_during_the_delay_keeps_the_page_from_being_refocused(cx: &mut TestAppContext) {
    let (browser, tab) = shown_page(cx);
    let asks = asks_after_commit_while(&browser, cx, &tab, |browser, cx| {
        browser.act(
            cx,
            Action::SetPopover {
                window: browser.window.clone(),
                popover: Some(Popover::SiteControls),
            },
        );
    });
    assert!(
        asks.is_empty(),
        "the deferred request is checked again and an open popover keeps the keyboard"
    );
}

#[gpui::test]
fn a_context_menu_opened_during_the_delay_keeps_the_page_from_being_refocused(
    cx: &mut TestAppContext,
) {
    let (browser, tab) = shown_page(cx);
    let asks = asks_after_commit_while(&browser, cx, &tab, |browser, cx| {
        send(
            browser,
            cx,
            Msg::Menu(Some((
                MenuTarget::Tab(tab.clone()),
                point(px(60.), px(80.)),
            ))),
        );
    });
    assert!(
        browser.view(cx, |view| view.ui().menu.is_some()),
        "the tab menu is open"
    );
    assert!(
        page_holds_focus(&browser, cx, &tab),
        "a tab menu leaves GPUI focus on the page"
    );
    assert!(
        asks.is_empty(),
        "the open menu still keeps the page from taking the keyboard"
    );
}

#[gpui::test]
fn a_tab_context_menu_dismissed_with_escape_retries_commit_focus(cx: &mut TestAppContext) {
    let (browser, tab) = shown_page(cx);
    send(
        &browser,
        cx,
        Msg::Menu(Some((
            MenuTarget::Tab(tab.clone()),
            point(px(60.), px(80.)),
        ))),
    );
    browser.redraw(cx);
    assert!(browser.view(cx, |view| view.ui().menu.is_some()));

    let asks = asks_after_commit(&browser, cx, &tab);
    assert!(asks.is_empty(), "an open menu blocks focus during commit");

    let before = browser.host.page_focus_asks().len();
    cx.simulate_keystrokes(browser.handle.into(), "escape");
    frames(&browser, cx, 4);
    assert!(browser.view(cx, |view| view.ui().menu.is_none()));
    assert!(page_holds_focus(&browser, cx, &tab));
    assert_eq!(
        browser.host.page_focus_asks().split_off(before),
        vec![tab.clone()],
        "dismissing the tab menu with Escape retries the deferred commit focus"
    );
}

#[gpui::test]
fn a_context_menu_opened_during_the_delay_retries_when_closed(cx: &mut TestAppContext) {
    let (browser, tab) = shown_page(cx);
    let asks = asks_after_commit_while(&browser, cx, &tab, |browser, cx| {
        send(
            browser,
            cx,
            Msg::Menu(Some((
                MenuTarget::Tab(tab.clone()),
                point(px(60.), px(80.)),
            ))),
        );
        browser.redraw(cx);
    });
    assert!(asks.is_empty());

    let before = browser.host.page_focus_asks().len();
    cx.simulate_keystrokes(browser.handle.into(), "escape");
    frames(&browser, cx, 4);
    assert!(browser.view(cx, |view| view.ui().menu.is_none()));
    assert_eq!(
        browser.host.page_focus_asks().split_off(before),
        vec![tab],
        "closing a menu that interrupted the two-frame delay still restores page focus"
    );
}

#[gpui::test]
fn an_app_menu_dismissed_with_escape_retries_commit_focus(cx: &mut TestAppContext) {
    let (browser, tab) = shown_page(cx);
    send(
        &browser,
        cx,
        Msg::Menu(Some((MenuTarget::App, point(px(20.), px(20.))))),
    );
    browser.redraw(cx);
    assert!(browser.view(cx, |view| view.ui().menu.is_some()));
    assert!(
        !page_holds_focus(&browser, cx, &tab),
        "the app menu holds keyboard focus while open"
    );

    let asks = asks_after_commit(&browser, cx, &tab);
    assert!(asks.is_empty());

    let before = browser.host.page_focus_asks().len();
    cx.simulate_keystrokes(browser.handle.into(), "escape");
    frames(&browser, cx, 4);
    assert!(browser.view(cx, |view| view.ui().menu.is_none()));
    assert!(page_holds_focus(&browser, cx, &tab));
    assert_eq!(
        browser.host.page_focus_asks().split_off(before),
        vec![tab],
        "closing the app menu restores GPUI focus to the page and retries commit focus"
    );
}

#[gpui::test]
fn a_native_context_menu_retries_commit_focus_when_dismissed_and_yields_to_rename(
    cx: &mut TestAppContext,
) {
    let (browser, tab) = shown_page(cx);
    browser.host.hold_menus();
    send(
        &browser,
        cx,
        Msg::Menu(Some((
            MenuTarget::Tab(tab.clone()),
            point(px(60.), px(80.)),
        ))),
    );
    browser.redraw(cx);

    let asks = asks_after_commit(&browser, cx, &tab);
    assert!(
        asks.is_empty(),
        "an open native context menu keeps the page from taking focus on commit"
    );

    let before = browser.host.page_focus_asks().len();
    assert!(browser.host.resolve_menu(None));
    frames(&browser, cx, 4);
    assert_eq!(
        browser.host.page_focus_asks().split_off(before),
        vec![tab.clone()],
        "dismissing the native menu retries the deferred commit focus"
    );

    send(
        &browser,
        cx,
        Msg::Menu(Some((
            MenuTarget::Tab(tab.clone()),
            point(px(60.), px(80.)),
        ))),
    );
    browser.redraw(cx);
    let asks = asks_after_commit(&browser, cx, &tab);
    assert!(asks.is_empty());

    let before = browser.host.page_focus_asks().len();
    assert!(browser.host.resolve_menu(Some("rename".into())));
    frames(&browser, cx, 4);
    assert!(browser.view(cx, |view| view.ui().rename.is_some()));
    assert!(
        browser.host.page_focus_asks().split_off(before).is_empty(),
        "picking Rename from the native menu keeps focus on the rename field"
    );
}

#[gpui::test]
fn a_menu_closed_topic_retries_commit_focus_after_a_native_menu(cx: &mut TestAppContext) {
    let (browser, tab) = shown_page(cx);
    browser.host.set_native_menu_open(true);
    let asks = asks_after_commit(&browser, cx, &tab);
    assert!(asks.is_empty());

    let before = browser.host.page_focus_asks().len();
    browser.host.close_menu(false);
    frames(&browser, cx, 4);
    assert_eq!(
        browser.host.page_focus_asks().split_off(before),
        vec![tab],
        "HostTopics::MENU_CLOSED retries commit focus after a native page or bar menu closes"
    );
}

#[gpui::test]
fn a_tab_context_menu_closed_by_close_overlays_retries_commit_focus(cx: &mut TestAppContext) {
    let (browser, tab) = shown_page(cx);
    send(
        &browser,
        cx,
        Msg::Menu(Some((
            MenuTarget::Tab(tab.clone()),
            point(px(60.), px(80.)),
        ))),
    );
    browser.redraw(cx);
    let asks = asks_after_commit(&browser, cx, &tab);
    assert!(asks.is_empty());

    let before = browser.host.page_focus_asks().len();
    send(&browser, cx, Msg::CloseOverlays);
    frames(&browser, cx, 4);
    assert!(browser.view(cx, |view| view.ui().menu.is_none()));
    assert_eq!(
        browser.host.page_focus_asks().split_off(before),
        vec![tab],
        "Msg::CloseOverlays retries the deferred commit focus"
    );
}

#[gpui::test]
fn a_native_menu_in_another_window_does_not_strand_commit_focus_on_menu_closed(
    cx: &mut TestAppContext,
) {
    let (browser, tab) = shown_page(cx);
    let other = Browser::open(cx);
    activate(cx, browser.handle.into());
    frames(&browser, cx, 4);
    let other_hold = crate::window::hover_hold::native_menu_hold(other.handle.window_id());
    browser.host.set_native_menu_open(true);
    let asks = asks_after_commit(&browser, cx, &tab);
    assert!(asks.is_empty());

    let before = browser.host.page_focus_asks().len();
    browser.host.close_menu(false);
    frames(&browser, cx, 4);
    drop(other_hold);
    assert_eq!(
        browser.host.page_focus_asks().split_off(before),
        vec![tab],
        "another window's native menu hold must not block HostTopics::MENU_CLOSED from retrying"
    );
}

#[gpui::test]
fn a_pop_up_menu_closed_before_its_answer_arrives_retries_commit_focus(cx: &mut TestAppContext) {
    let (browser, tab) = shown_page(cx);
    browser.host.hold_menus();
    let shown = browser
        .handle
        .update(cx, |view, window, cx| {
            crate::primitives::pop_up_menu::show_choices(
                &view.host,
                &view.emit,
                &[
                    crate::primitives::pop_up_menu::PopUpChoice::new("Full", true, Vec::new()),
                    crate::primitives::pop_up_menu::PopUpChoice::new("Soft", false, Vec::new()),
                ],
                window,
                cx,
            )
        })
        .expect("the window is open");
    assert!(shown, "the mock host shows the pop-up menu natively");
    cx.run_until_parked();

    let asks = asks_after_commit(&browser, cx, &tab);
    assert!(
        asks.is_empty(),
        "an open native pop-up menu keeps the page from taking focus on commit"
    );

    let before = browser.host.page_focus_asks().len();
    browser.host.close_menu(false);
    frames(&browser, cx, 4);
    assert_eq!(
        browser.host.page_focus_asks().split_off(before),
        vec![tab.clone()],
        "AppKit's menu-closed signal retries commit focus before the pop-up's answer arrives"
    );

    let before = browser.host.page_focus_asks().len();
    assert!(browser.host.resolve_menu(None));
    frames(&browser, cx, 4);
    assert!(
        browser.host.page_focus_asks().split_off(before).is_empty(),
        "the late answer asks for nothing more"
    );
    assert!(page_holds_focus(&browser, cx, &tab));
    assert!(!crate::window::hover_hold::native_menu_shown());
}

#[gpui::test]
fn a_native_context_menu_keeps_commit_focus_deferred_until_its_answer_arrives(
    cx: &mut TestAppContext,
) {
    let sharing = super::page_chrome_counts::sharing_on("commit-focus-menu-hold");
    let (browser, tab) = shown_page(cx);
    browser.host.hold_menus();
    send(
        &browser,
        cx,
        Msg::Menu(Some((
            MenuTarget::Tab(tab.clone()),
            point(px(60.), px(80.)),
        ))),
    );
    browser.redraw(cx);
    let _ = super::page_chrome_counts::taken(&sharing);
    let asks = asks_after_commit(&browser, cx, &tab);
    assert!(asks.is_empty());

    let before = browser.host.page_focus_asks().len();
    browser.host.close_menu(false);
    frames(&browser, cx, 4);
    assert!(
        browser.host.page_focus_asks().split_off(before).is_empty(),
        "AppKit's menu-closed signal lands before the answer, so the window's menu hold keeps the commit deferred"
    );

    assert!(browser.host.resolve_menu(None));
    frames(&browser, cx, 4);
    assert_eq!(
        browser.host.page_focus_asks().split_off(before),
        vec![tab],
        "the answer drops the hold and retries the deferred commit focus once"
    );
    let counted = super::page_chrome_counts::taken(&sharing);
    assert_eq!(counted("page_focus_restored_after_commit"), 1);
    assert_eq!(counted("page_focus_after_commit_left_to_chrome"), 0);
}

#[gpui::test]
fn a_native_context_menu_answered_while_menu_tracking_continues_retries_on_menu_closed(
    cx: &mut TestAppContext,
) {
    let (browser, tab) = shown_page(cx);
    browser.host.hold_menus();
    send(
        &browser,
        cx,
        Msg::Menu(Some((
            MenuTarget::Tab(tab.clone()),
            point(px(60.), px(80.)),
        ))),
    );
    browser.redraw(cx);
    let asks = asks_after_commit(&browser, cx, &tab);
    assert!(asks.is_empty());

    let before = browser.host.page_focus_asks().len();
    assert!(browser.host.resolve_menu(None));
    browser.host.set_native_menu_open(true);
    frames(&browser, cx, 4);
    assert!(
        browser.host.page_focus_asks().split_off(before).is_empty(),
        "an answer that arrives while AppKit still tracks a menu keeps the commit deferred"
    );

    browser.host.close_menu(false);
    frames(&browser, cx, 4);
    assert_eq!(
        browser.host.page_focus_asks().split_off(before),
        vec![tab],
        "the later menu-closed signal retries the deferred commit focus"
    );
}

#[gpui::test]
fn a_window_closed_with_deferred_commit_focus_counts_it_left_to_chrome_once(
    cx: &mut TestAppContext,
) {
    let sharing = super::page_chrome_counts::sharing_on("commit-focus-menu-closed-window");
    let (browser, tab) = shown_page(cx);
    send(
        &browser,
        cx,
        Msg::Menu(Some((
            MenuTarget::Tab(tab.clone()),
            point(px(60.), px(80.)),
        ))),
    );
    browser.redraw(cx);
    let _ = super::page_chrome_counts::taken(&sharing);
    let asks = asks_after_commit(&browser, cx, &tab);
    assert!(asks.is_empty());
    let asks = asks_after_commit(&browser, cx, &tab);
    assert!(asks.is_empty());
    let counted = super::page_chrome_counts::taken(&sharing);
    assert_eq!(
        counted("page_focus_after_commit_left_to_chrome"),
        0,
        "the open menu defers the commits instead of dropping them"
    );

    browser.act(
        cx,
        Action::CloseWindow {
            window: browser.window.clone(),
        },
    );
    assert!(browser.handle.read_with(cx, |_, _| ()).is_err());
    let counted = super::page_chrome_counts::taken(&sharing);
    assert_eq!(
        counted("page_focus_after_commit_left_to_chrome"),
        1,
        "closing the window counts the tab's deferred commit focus as left to chrome once"
    );
    assert_eq!(counted("page_focus_restored_after_commit"), 0);
}

#[gpui::test]
fn a_window_closed_while_a_menu_retry_waits_for_frames_counts_it_left_to_chrome_once(
    cx: &mut TestAppContext,
) {
    let sharing = super::page_chrome_counts::sharing_on("commit-focus-menu-retry-closed-window");
    let (browser, tab) = shown_page(cx);
    send(
        &browser,
        cx,
        Msg::Menu(Some((
            MenuTarget::Tab(tab.clone()),
            point(px(60.), px(80.)),
        ))),
    );
    browser.redraw(cx);
    let _ = super::page_chrome_counts::taken(&sharing);
    let asks = asks_after_commit(&browser, cx, &tab);
    assert!(asks.is_empty());

    let before = browser.host.page_focus_asks().len();
    send(&browser, cx, Msg::CloseOverlays);
    browser.redraw(cx);
    assert!(browser.view(cx, |view| view.ui().menu.is_none()));
    assert!(
        browser.host.page_focus_asks().split_off(before).is_empty(),
        "the retried commit focus still waits out its two frames"
    );

    browser.act(
        cx,
        Action::CloseWindow {
            window: browser.window.clone(),
        },
    );
    assert!(browser.handle.read_with(cx, |_, _| ()).is_err());
    let counted = super::page_chrome_counts::taken(&sharing);
    assert_eq!(
        counted("page_focus_after_commit_left_to_chrome"),
        1,
        "closing the window mid-retry counts the retried tab as left to chrome once"
    );
    assert_eq!(counted("page_focus_restored_after_commit"), 0);
}

#[gpui::test]
fn peek_keeps_its_source_page_out_and_refocuses_its_own_page(cx: &mut TestAppContext) {
    let (browser, source) = shown_page(cx);
    browser.act(
        cx,
        Action::OpenPeek {
            window: browser.window.clone(),
            url: "https://peek.example/".into(),
            source: Some(source.clone()),
        },
    );
    let asks = asks_after_commit(&browser, cx, &source);
    assert!(
        !asks.contains(&source),
        "the source page never takes focus while Peek opens: {asks:?}"
    );
    let peek = browser
        .state()
        .window(browser.window.as_str())
        .and_then(|window| window.chrome.peek.as_ref())
        .map(|peek| peek.tab_id.clone())
        .expect("a Peek card");
    attach_page(&browser, cx, &peek);
    browser.open_peek_fully(cx);
    let asks = asks_after_commit(&browser, cx, &source);
    assert!(
        !asks.contains(&source),
        "the source page never takes focus under an open Peek: {asks:?}"
    );
    give_page_focus(&browser, cx, &peek);
    let asks = asks_after_commit(&browser, cx, &peek);
    assert_eq!(
        asks,
        vec![peek.clone()],
        "the focused Peek page is refocused after its own commit"
    );
}

#[gpui::test]
fn an_inactive_split_pane_never_takes_the_keyboard_from_the_focused_one(cx: &mut TestAppContext) {
    let (browser, left) = shown_page(cx);
    let right = browser.new_tab(cx, "https://right.example/");
    browser.act(
        cx,
        Action::SplitTabs {
            tabs: vec![left.clone(), right.clone()],
            orientation: Orientation::Horizontal,
        },
    );
    attach_page(&browser, cx, &right);
    give_page_focus(&browser, cx, &left);
    let asks = asks_after_commit(&browser, cx, &right);
    assert!(
        asks.is_empty(),
        "the pane without focus stays out after its commit: {asks:?}"
    );
    assert!(page_holds_focus(&browser, cx, &left));
    let asks = asks_after_commit(&browser, cx, &left);
    assert_eq!(asks, vec![left.clone()], "the focused pane is refocused");
}

#[gpui::test]
fn a_window_that_is_not_key_never_asks_the_renderer_for_focus(cx: &mut TestAppContext) {
    let (browser, tab) = shown_page(cx);
    deactivate(&browser, cx);
    assert!(
        page_holds_focus(&browser, cx, &tab),
        "GPUI keeps the page's focus handle selected in a window that resigned key"
    );
    let asks = asks_after_commit(&browser, cx, &tab);
    assert!(asks.is_empty(), "a background window stays quiet: {asks:?}");

    activate(cx, browser.handle.into());
    frames(&browser, cx, 4);
    assert!(page_holds_focus(&browser, cx, &tab));
    let asks = asks_after_commit_while(&browser, cx, &tab, deactivate);
    assert!(
        asks.is_empty(),
        "a window that resigns key during the delay drops the request: {asks:?}"
    );
}

fn two_shown_pages(cx: &mut TestAppContext) -> (Browser, TabId, TabId) {
    let (browser, first) = shown_page(cx);
    let second = browser.new_tab(cx, "https://second.example/");
    attach_page(&browser, cx, &second);
    browser.act(cx, Action::ActivateTab { tab: first.clone() });
    frames(&browser, cx, 4);
    give_page_focus(&browser, cx, &first);
    (browser, first, second)
}

fn activate_from_outside(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) -> Vec<TabId> {
    let before = browser.host.page_focus_asks().len();
    browser.act(cx, Action::ActivateTab { tab: tab.clone() });
    frames(browser, cx, 4);
    browser.host.page_focus_asks().split_off(before)
}

#[gpui::test]
fn activating_a_tab_under_an_open_tab_menu_waits_for_the_menu_to_close(cx: &mut TestAppContext) {
    let (browser, first, second) = two_shown_pages(cx);
    send(
        &browser,
        cx,
        Msg::Menu(Some((MenuTarget::Tab(first), point(px(60.), px(80.))))),
    );
    browser.redraw(cx);
    let asks = activate_from_outside(&browser, cx, &second);
    assert!(browser.view(cx, |view| view.ui().menu.is_some()));
    assert!(
        !page_holds_focus(&browser, cx, &second),
        "the open tab menu keeps the keys from the activated page"
    );
    assert!(
        asks.is_empty(),
        "the engine is not asked to focus a page under an open menu: {asks:?}"
    );

    let before = browser.host.page_focus_asks().len();
    cx.simulate_keystrokes(browser.handle.into(), "escape");
    frames(&browser, cx, 4);
    assert!(browser.view(cx, |view| view.ui().menu.is_none()));
    assert!(
        page_holds_focus(&browser, cx, &second),
        "closing the menu hands the keys to the page activated under it"
    );
    assert_eq!(
        browser.host.page_focus_asks().split_off(before),
        vec![second]
    );
}

#[gpui::test]
fn activating_a_tab_under_the_close_prompt_waits_for_the_prompt_to_close(cx: &mut TestAppContext) {
    let (browser, _first, second) = two_shown_pages(cx);
    browser
        .handle
        .update(cx, |view, _, cx| {
            view.confirm_close = true;
            cx.notify();
        })
        .expect("the window is open");
    browser.redraw(cx);
    let asks = activate_from_outside(&browser, cx, &second);
    assert!(
        !page_holds_focus(&browser, cx, &second),
        "the close prompt keeps the keys from the activated page"
    );
    assert!(
        asks.is_empty(),
        "the engine is not asked to focus a page under the close prompt: {asks:?}"
    );

    let before = browser.host.page_focus_asks().len();
    send(&browser, cx, Msg::ConfirmClose(false));
    frames(&browser, cx, 4);
    assert!(
        page_holds_focus(&browser, cx, &second),
        "keeping the window hands the keys to the page activated under the prompt"
    );
    assert_eq!(
        browser.host.page_focus_asks().split_off(before),
        vec![second]
    );
}

#[gpui::test]
fn a_command_bar_closed_under_an_open_tab_menu_waits_for_the_menu_to_close(
    cx: &mut TestAppContext,
) {
    let (browser, tab) = shown_page(cx);
    browser.keys(cx, "cmd-l");
    assert!(browser.view(cx, |view| view.panel().is_open()));
    send(
        &browser,
        cx,
        Msg::Menu(Some((
            MenuTarget::Tab(tab.clone()),
            point(px(60.), px(80.)),
        ))),
    );
    browser.redraw(cx);
    assert!(browser.view(cx, |view| view.panel().is_open()));
    let before = browser.host.page_focus_asks().len();
    browser.act(
        cx,
        Action::SetCommandBar {
            window: browser.window.clone(),
            state: Default::default(),
        },
    );
    frames(&browser, cx, 4);
    assert!(browser.view(cx, |view| view.ui().menu.is_some()));
    assert!(
        !page_holds_focus(&browser, cx, &tab),
        "the open tab menu keeps the keys from the page when the bar closes"
    );
    assert!(browser.host.page_focus_asks().split_off(before).is_empty());

    cx.simulate_keystrokes(browser.handle.into(), "escape");
    frames(&browser, cx, 4);
    assert!(browser.view(cx, |view| view.ui().menu.is_none()));
    assert!(
        page_holds_focus(&browser, cx, &tab),
        "closing the menu hands the keys back to the page"
    );
    assert_eq!(browser.host.page_focus_asks().split_off(before), vec![tab]);
}

#[gpui::test]
fn reactivating_the_original_tab_under_a_native_menu_restores_focus_once(cx: &mut TestAppContext) {
    let (browser, first, second) = two_shown_pages(cx);
    browser.host.set_native_menu_open(true);
    assert!(activate_from_outside(&browser, cx, &second).is_empty());
    assert!(activate_from_outside(&browser, cx, &first).is_empty());
    assert!(!page_holds_focus(&browser, cx, &first));

    let before = browser.host.page_focus_asks().len();
    browser.host.close_menu(false);
    frames(&browser, cx, 4);
    assert!(page_holds_focus(&browser, cx, &first));
    assert_eq!(
        browser.host.page_focus_asks().split_off(before),
        vec![first]
    );
}
