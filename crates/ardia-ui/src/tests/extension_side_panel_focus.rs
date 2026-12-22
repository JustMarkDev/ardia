use std::time::Duration;

use ardia_state::TabId;
use gpui::{Focusable as _, TestAppContext, VisualTestContext};

use super::support::{
    Browser, activate, advance_frames as frames, handle_of, outlast_page_focus_wait,
    page_holds_focus,
};
use crate::host_data::SidePanelView;
use crate::mock::HostCall;
use crate::sidebar::motion_clock;

const PANEL_VIEW: usize = 0x6100;
const OTHER_PANEL_VIEW: usize = 0x6200;

fn panel(view: usize, opened: u64) -> SidePanelView {
    SidePanelView {
        extension_id: format!("ext-{view:x}"),
        title: "Bitwarden".into(),
        icon: None,
        view: Some(handle_of(view)),
        opened,
    }
}

fn set_panel(browser: &Browser, cx: &mut TestAppContext, panel: Option<SidePanelView>) {
    browser.host.set_side_panel(browser.window.clone(), panel);
    cx.run_until_parked();
    browser.redraw(cx);
}

fn settle(browser: &Browser, cx: &mut TestAppContext) {
    for _ in 0..4 {
        motion_clock::advance(Duration::from_millis(400));
        cx.executor().advance_clock(Duration::from_millis(400));
        browser.redraw(cx);
    }
    frames(browser, cx, 4);
}

fn shown_page(cx: &mut TestAppContext) -> (Browser, TabId) {
    motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    activate(cx, browser.handle.into());
    let tab = browser.new_tab(cx, "https://first.example/");
    browser
        .host
        .set_native_views(tab.clone(), Some(handle_of(0x4100)), None);
    browser.redraw(cx);
    browser.settle_rows(cx);
    outlast_page_focus_wait(cx);
    frames(&browser, cx, 12);
    assert!(
        page_holds_focus(&browser, cx, &tab),
        "the shown page starts with keyboard focus"
    );
    (browser, tab)
}

fn panel_holds_focus(browser: &Browser, cx: &mut TestAppContext) -> bool {
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.popup_natives
                .focused_slot(window, cx)
                .is_some_and(|(slot, _)| slot.as_str() == "extension-side-panel")
        })
        .expect("the window is open")
}

fn engine_focus_asks_for(browser: &Browser, view: usize) -> usize {
    browser
        .host
        .calls()
        .iter()
        .filter(|call| {
            matches!(
                call,
                HostCall::FocusExtensionView(window, asked)
                    if *window == browser.window && *asked == handle_of(view).token()
            )
        })
        .count()
}

fn bar_focused(browser: &Browser, cx: &mut TestAppContext) -> bool {
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.panel.input.focus_handle(cx).is_focused(window)
        })
        .expect("the window is open")
}

#[gpui::test]
fn opening_a_side_panel_gives_its_page_the_keyboard_once_it_settles(cx: &mut TestAppContext) {
    let (browser, tab) = shown_page(cx);

    set_panel(&browser, cx, Some(panel(PANEL_VIEW, 1)));
    assert!(
        !panel_holds_focus(&browser, cx),
        "a side panel still sliding in leaves the keyboard on the page"
    );
    assert_eq!(engine_focus_asks_for(&browser, PANEL_VIEW), 0);

    settle(&browser, cx);

    assert!(
        panel_holds_focus(&browser, cx),
        "the settled side panel's hosted view takes the keyboard, so its autofocus field gets keys"
    );
    assert!(!page_holds_focus(&browser, cx, &tab));
    assert_eq!(
        engine_focus_asks_for(&browser, PANEL_VIEW),
        1,
        "the engine is asked to focus the side panel's web contents once"
    );
}

#[gpui::test]
fn closing_a_focused_side_panel_hands_the_keyboard_back_to_the_page(cx: &mut TestAppContext) {
    let (browser, tab) = shown_page(cx);
    set_panel(&browser, cx, Some(panel(PANEL_VIEW, 1)));
    settle(&browser, cx);
    assert!(panel_holds_focus(&browser, cx));

    set_panel(&browser, cx, None);
    settle(&browser, cx);

    assert!(
        page_holds_focus(&browser, cx, &tab),
        "the page gets the keyboard back when the side panel closes"
    );
}

#[gpui::test]
fn switching_from_a_focused_side_panel_keeps_the_keyboard_in_the_panel(cx: &mut TestAppContext) {
    let (browser, _) = shown_page(cx);
    set_panel(&browser, cx, Some(panel(PANEL_VIEW, 1)));
    settle(&browser, cx);
    assert!(panel_holds_focus(&browser, cx));

    set_panel(&browser, cx, Some(panel(OTHER_PANEL_VIEW, 2)));
    settle(&browser, cx);

    assert!(panel_holds_focus(&browser, cx));
    assert_eq!(engine_focus_asks_for(&browser, OTHER_PANEL_VIEW), 1);
}

#[gpui::test]
fn switching_side_panels_leaves_the_page_the_user_is_typing_in(cx: &mut TestAppContext) {
    let (browser, tab) = shown_page(cx);
    set_panel(&browser, cx, Some(panel(PANEL_VIEW, 1)));
    settle(&browser, cx);
    browser
        .handle
        .update(cx, |view, window, cx| view.refocus_page(window, cx))
        .expect("the window is open");
    frames(&browser, cx, 6);
    assert!(
        page_holds_focus(&browser, cx, &tab),
        "the user clicked back into the page"
    );

    set_panel(&browser, cx, Some(panel(OTHER_PANEL_VIEW, 2)));
    settle(&browser, cx);

    assert!(
        page_holds_focus(&browser, cx, &tab),
        "switching to another extension's panel doesn't pull the keyboard out of the page"
    );
    assert_eq!(engine_focus_asks_for(&browser, OTHER_PANEL_VIEW), 0);
}

#[gpui::test]
fn a_side_panel_coming_back_with_its_tab_leaves_the_page_the_keyboard(cx: &mut TestAppContext) {
    let (browser, first) = shown_page(cx);
    set_panel(&browser, cx, Some(panel(PANEL_VIEW, 1)));
    settle(&browser, cx);
    assert!(panel_holds_focus(&browser, cx));
    let second = browser.new_tab(cx, "https://second.example/");
    browser
        .host
        .set_native_views(second.clone(), Some(handle_of(0x4200)), None);
    set_panel(&browser, cx, None);
    settle(&browser, cx);
    outlast_page_focus_wait(cx);
    frames(&browser, cx, 6);
    assert!(page_holds_focus(&browser, cx, &second));

    browser.activate_tab(cx, &first);
    set_panel(&browser, cx, Some(panel(PANEL_VIEW, 1)));
    settle(&browser, cx);
    outlast_page_focus_wait(cx);
    frames(&browser, cx, 6);

    assert!(
        !panel_holds_focus(&browser, cx),
        "a tab switch that shows the tab's side panel again doesn't move the keyboard into it"
    );
    assert!(page_holds_focus(&browser, cx, &first));
    assert_eq!(engine_focus_asks_for(&browser, PANEL_VIEW), 1);
}

#[gpui::test]
fn reopening_a_closed_side_panel_gives_it_the_keyboard_again(cx: &mut TestAppContext) {
    let (browser, tab) = shown_page(cx);
    set_panel(&browser, cx, Some(panel(PANEL_VIEW, 1)));
    settle(&browser, cx);
    set_panel(&browser, cx, None);
    settle(&browser, cx);
    assert!(page_holds_focus(&browser, cx, &tab));

    set_panel(&browser, cx, Some(panel(PANEL_VIEW, 2)));
    settle(&browser, cx);

    assert!(panel_holds_focus(&browser, cx));
    assert_eq!(engine_focus_asks_for(&browser, PANEL_VIEW), 2);
}

#[gpui::test]
fn a_side_panel_sliding_in_leaves_the_command_bar_the_user_opened_meanwhile(
    cx: &mut TestAppContext,
) {
    let (browser, _) = shown_page(cx);
    set_panel(&browser, cx, Some(panel(PANEL_VIEW, 1)));
    browser.keys(cx, "cmd-l");
    assert!(bar_focused(&browser, cx));

    settle(&browser, cx);

    assert!(
        bar_focused(&browser, cx),
        "typing keeps reaching the command bar"
    );
    assert!(!panel_holds_focus(&browser, cx));
    assert_eq!(engine_focus_asks_for(&browser, PANEL_VIEW), 0);
}

#[gpui::test]
fn a_side_panel_opened_while_ardia_is_in_the_background_leaves_the_keyboard_alone(
    cx: &mut TestAppContext,
) {
    let (browser, tab) = shown_page(cx);
    VisualTestContext::from_window(browser.handle.into(), cx).deactivate_window();
    cx.run_until_parked();

    set_panel(&browser, cx, Some(panel(PANEL_VIEW, 1)));
    settle(&browser, cx);

    assert!(!panel_holds_focus(&browser, cx));
    assert!(page_holds_focus(&browser, cx, &tab));
    assert_eq!(engine_focus_asks_for(&browser, PANEL_VIEW), 0);
}

#[gpui::test]
fn a_side_panel_sliding_in_leaves_the_keyboard_with_a_close_confirmation(cx: &mut TestAppContext) {
    let (browser, tab) = shown_page(cx);
    set_panel(&browser, cx, Some(panel(PANEL_VIEW, 1)));
    browser
        .handle
        .update(cx, |view, _, cx| {
            view.confirm_close = true;
            cx.notify();
        })
        .expect("the window is open");

    settle(&browser, cx);

    assert!(!panel_holds_focus(&browser, cx));
    assert!(page_holds_focus(&browser, cx, &tab));
    assert_eq!(engine_focus_asks_for(&browser, PANEL_VIEW), 0);
}

#[gpui::test]
fn closing_a_focused_side_panel_under_a_close_confirmation_leaves_the_keyboard_alone(
    cx: &mut TestAppContext,
) {
    let (browser, tab) = shown_page(cx);
    set_panel(&browser, cx, Some(panel(PANEL_VIEW, 1)));
    settle(&browser, cx);
    assert!(panel_holds_focus(&browser, cx));
    browser
        .handle
        .update(cx, |view, _, cx| {
            view.confirm_close = true;
            cx.notify();
        })
        .expect("the window is open");

    set_panel(&browser, cx, None);
    settle(&browser, cx);

    assert!(!page_holds_focus(&browser, cx, &tab));
}

fn focused_slot_is(browser: &Browser, cx: &mut TestAppContext, wanted: &str) -> bool {
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.popup_natives
                .focused_slot(window, cx)
                .is_some_and(|(slot, _)| slot.as_str() == wanted)
        })
        .expect("the window is open")
}

#[gpui::test]
fn a_side_panel_sliding_in_leaves_the_keys_typed_into_the_new_tab_box(cx: &mut TestAppContext) {
    motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    activate(cx, browser.handle.into());
    browser.keys(cx, "cmd-t");
    assert!(browser.view(cx, |view| view.panel.is_hero()));
    assert!(bar_focused(&browser, cx));

    set_panel(&browser, cx, Some(panel(PANEL_VIEW, 1)));
    browser.typed(cx, "weather");
    settle(&browser, cx);

    assert!(
        bar_focused(&browser, cx),
        "keys typed into the New Tab box while the panel slides in keep landing there"
    );
    assert!(!panel_holds_focus(&browser, cx));
    assert_eq!(engine_focus_asks_for(&browser, PANEL_VIEW), 0);
}

#[gpui::test]
fn reopening_a_side_panel_while_it_slides_closed_gives_it_the_keyboard(cx: &mut TestAppContext) {
    let (browser, _) = shown_page(cx);
    set_panel(&browser, cx, Some(panel(PANEL_VIEW, 1)));
    settle(&browser, cx);
    assert!(panel_holds_focus(&browser, cx));

    set_panel(&browser, cx, None);
    frames(&browser, cx, 2);
    set_panel(&browser, cx, Some(panel(PANEL_VIEW, 2)));
    settle(&browser, cx);

    assert!(
        panel_holds_focus(&browser, cx),
        "a reopen caught during the closing slide is still a fresh open"
    );
    assert_eq!(engine_focus_asks_for(&browser, PANEL_VIEW), 2);
}

#[gpui::test]
fn a_side_panel_hidden_before_it_settles_drops_its_pending_handoff(cx: &mut TestAppContext) {
    let (browser, tab) = shown_page(cx);
    set_panel(&browser, cx, Some(panel(PANEL_VIEW, 1)));
    set_panel(&browser, cx, None);
    settle(&browser, cx);

    set_panel(&browser, cx, Some(panel(PANEL_VIEW, 1)));
    settle(&browser, cx);

    assert!(
        !panel_holds_focus(&browser, cx),
        "a panel that comes back without a new open doesn't replay an abandoned handoff"
    );
    assert!(page_holds_focus(&browser, cx, &tab));
    assert_eq!(engine_focus_asks_for(&browser, PANEL_VIEW), 0);
}

#[gpui::test]
fn a_popup_opened_over_a_focused_side_panel_takes_the_keyboard(cx: &mut TestAppContext) {
    let (browser, _) = shown_page(cx);
    set_panel(&browser, cx, Some(panel(PANEL_VIEW, 1)));
    settle(&browser, cx);
    assert!(panel_holds_focus(&browser, cx));

    browser.host.set_extension_popup(
        browser.window.clone(),
        Some(crate::host_data::ExtensionPopupView {
            extension_id: "icloud-passwords".into(),
            anchor: None,
            name: "iCloud Passwords".into(),
            view: Some(handle_of(0x5100)),
            size: (320.0, 180.0),
            content_scale: None,
            sized: true,
        }),
    );
    cx.run_until_parked();
    browser.redraw(cx);
    frames(&browser, cx, 4);

    assert!(
        focused_slot_is(&browser, cx, "extension-popup"),
        "the popup takes the keyboard from the side panel it opened over"
    );
    assert_eq!(engine_focus_asks_for(&browser, 0x5100), 1);
}
