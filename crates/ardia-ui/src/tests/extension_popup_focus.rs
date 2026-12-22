use ardia_state::TabId;
use gpui::{AppContext as _, Focusable as _, TestAppContext, VisualTestContext};

use super::support::{
    Browser, activate, advance_frames as frames, handle_of, outlast_page_focus_wait,
    page_holds_focus,
};
use crate::host_data::ExtensionPopupView;
use crate::mock::HostCall;

const POPUP_VIEW: usize = 0x5100;
const REPLACEMENT_VIEW: usize = 0x5200;

fn popup(sized: bool) -> ExtensionPopupView {
    popup_of(POPUP_VIEW, sized)
}

fn popup_of(view: usize, sized: bool) -> ExtensionPopupView {
    ExtensionPopupView {
        extension_id: "icloud-passwords".into(),
        anchor: None,
        name: "iCloud Passwords".into(),
        view: Some(handle_of(view)),
        size: (320.0, 180.0),
        content_scale: None,
        sized,
    }
}

fn shown_page(cx: &mut TestAppContext) -> (Browser, TabId) {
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

fn show_popup(browser: &Browser, cx: &mut TestAppContext, popup: Option<ExtensionPopupView>) {
    browser
        .host
        .set_extension_popup(browser.window.clone(), popup);
    cx.run_until_parked();
    browser.redraw(cx);
    frames(browser, cx, 4);
}

fn popup_holds_focus(browser: &Browser, cx: &mut TestAppContext) -> bool {
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.popup_natives
                .focused_slot(window, cx)
                .is_some_and(|(slot, _)| slot.as_str() == "extension-popup")
        })
        .expect("the window is open")
}

fn engine_focus_asks(browser: &Browser) -> usize {
    browser
        .host
        .calls()
        .iter()
        .filter(|call| matches!(call, HostCall::FocusExtensionView(window, _) if *window == browser.window))
        .count()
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

fn one_frame(browser: &Browser, cx: &mut TestAppContext) {
    cx.update_window(browser.handle.into(), |_, window, cx| {
        window.simulate_next_frame(cx);
    })
    .expect("the window is open");
}

fn window_active(browser: &Browser, cx: &mut TestAppContext) -> bool {
    browser
        .handle
        .update(cx, |_, window, _| window.is_window_active())
        .expect("the window is open")
}

fn leave_ardia(browser: &Browser, cx: &mut TestAppContext) {
    VisualTestContext::from_window(browser.handle.into(), cx).deactivate_window();
    cx.run_until_parked();
    assert!(!window_active(browser, cx), "another app took key");
}

fn hand_off_to_popup(browser: &Browser, cx: &mut TestAppContext) {
    browser
        .host
        .set_extension_popup(browser.window.clone(), Some(popup(true)));
    cx.run_until_parked();
    browser.redraw(cx);
    assert!(
        popup_holds_focus(browser, cx),
        "the shown popup took GPUI focus"
    );
    assert_eq!(
        engine_focus_asks(browser),
        0,
        "the engine focus waits for later frames"
    );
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
fn an_opened_extension_popup_takes_the_keyboard_from_the_page(cx: &mut TestAppContext) {
    let (browser, tab) = shown_page(cx);

    show_popup(&browser, cx, Some(popup(true)));

    assert!(
        popup_holds_focus(&browser, cx),
        "the popup's hosted view becomes the focused native view, so its autofocus field gets keys"
    );
    assert!(
        !page_holds_focus(&browser, cx, &tab),
        "the page underneath gives up the keyboard"
    );
    assert_eq!(
        engine_focus_asks(&browser),
        1,
        "the engine is asked to focus the popup's web contents once"
    );
}

#[gpui::test]
fn a_popup_takes_the_keyboard_once_it_has_measured_itself(cx: &mut TestAppContext) {
    let (browser, tab) = shown_page(cx);

    show_popup(&browser, cx, Some(popup(false)));
    assert!(
        !popup_holds_focus(&browser, cx) && page_holds_focus(&browser, cx, &tab),
        "an invisible popup still measuring itself leaves the keyboard on the page"
    );
    assert_eq!(engine_focus_asks(&browser), 0);

    show_popup(&browser, cx, Some(popup(true)));
    frames(&browser, cx, 8);
    assert!(popup_holds_focus(&browser, cx));
    assert_eq!(
        engine_focus_asks(&browser),
        1,
        "later frames of the same popup don't ask again"
    );
}

#[gpui::test]
fn closing_a_focused_popup_hands_the_keyboard_back_to_the_page(cx: &mut TestAppContext) {
    let (browser, tab) = shown_page(cx);
    show_popup(&browser, cx, Some(popup(true)));
    assert!(popup_holds_focus(&browser, cx));

    show_popup(&browser, cx, None);
    frames(&browser, cx, 4);

    assert!(
        page_holds_focus(&browser, cx, &tab),
        "the page gets the keyboard back when the popup closes"
    );
}

#[gpui::test]
fn a_popup_measuring_itself_leaves_the_command_bar_the_user_opened_meanwhile(
    cx: &mut TestAppContext,
) {
    let (browser, _) = shown_page(cx);
    show_popup(&browser, cx, Some(popup(false)));
    browser.keys(cx, "cmd-l");
    assert!(browser.view(cx, |view| view.panel().is_open()));

    show_popup(&browser, cx, Some(popup(true)));

    let bar_focused = browser
        .handle
        .update(cx, |view, window, cx| {
            view.panel.input.focus_handle(cx).is_focused(window)
        })
        .expect("the window is open");
    assert!(bar_focused, "typing keeps reaching the command bar");
    assert!(!popup_holds_focus(&browser, cx));
    assert_eq!(engine_focus_asks(&browser), 0);

    browser.keys(cx, "escape");
    frames(&browser, cx, 6);
    assert!(
        !popup_holds_focus(&browser, cx) && engine_focus_asks(&browser) == 0,
        "the popup doesn't grab the keyboard later, once the bar closes"
    );
}

#[gpui::test]
fn a_popup_shown_while_ardia_is_in_the_background_leaves_the_keyboard_alone(
    cx: &mut TestAppContext,
) {
    let (browser, tab) = shown_page(cx);
    leave_ardia(&browser, cx);

    show_popup(&browser, cx, Some(popup(true)));

    assert!(
        !popup_holds_focus(&browser, cx),
        "a popup that measured while another app was key doesn't take GPUI focus"
    );
    assert!(page_holds_focus(&browser, cx, &tab));
    assert_eq!(engine_focus_asks(&browser), 0);

    activate(cx, browser.handle.into());
    frames(&browser, cx, 8);
    assert!(
        !popup_holds_focus(&browser, cx) && engine_focus_asks(&browser) == 0,
        "coming back doesn't replay a focus handoff left pending while inactive"
    );
}

#[gpui::test]
fn leaving_ardia_before_the_engine_focus_lands_drops_it(cx: &mut TestAppContext) {
    let (browser, _) = shown_page(cx);
    hand_off_to_popup(&browser, cx);

    leave_ardia(&browser, cx);
    frames(&browser, cx, 6);

    assert_eq!(
        engine_focus_asks(&browser),
        0,
        "the popup's web contents don't take the keyboard from the app the user switched to"
    );
}

#[gpui::test]
fn a_popup_measuring_itself_leaves_the_keys_typed_into_the_new_tab_box(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    activate(cx, browser.handle.into());
    browser.keys(cx, "cmd-t");
    assert!(browser.view(cx, |view| view.panel.is_hero()));
    assert!(
        bar_focused(&browser, cx),
        "the New Tab box has the keyboard"
    );

    show_popup(&browser, cx, Some(popup(false)));
    browser.typed(cx, "weather");
    show_popup(&browser, cx, Some(popup(true)));
    frames(&browser, cx, 6);

    assert!(
        bar_focused(&browser, cx),
        "keys typed into the New Tab box keep landing there"
    );
    assert_eq!(
        browser.view(cx, |view| view.panel.typed().to_owned()),
        "weather"
    );
    assert!(!popup_holds_focus(&browser, cx));
    assert_eq!(engine_focus_asks(&browser), 0);
}

#[gpui::test]
fn a_popup_opened_from_an_untouched_new_tab_box_takes_the_keyboard(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    activate(cx, browser.handle.into());
    browser.keys(cx, "cmd-t");
    assert!(bar_focused(&browser, cx));

    show_popup(&browser, cx, Some(popup(false)));
    show_popup(&browser, cx, Some(popup(true)));

    assert!(
        popup_holds_focus(&browser, cx),
        "clicking an extension button on the New Tab page still focuses its popup"
    );
    assert_eq!(engine_focus_asks(&browser), 1);
}

#[gpui::test]
fn a_replacement_popup_ignores_the_engine_focus_meant_for_the_one_it_replaced(
    cx: &mut TestAppContext,
) {
    let (browser, _) = shown_page(cx);
    hand_off_to_popup(&browser, cx);
    one_frame(&browser, cx);
    assert_eq!(engine_focus_asks(&browser), 0);

    browser.host.set_extension_popup(
        browser.window.clone(),
        Some(popup_of(REPLACEMENT_VIEW, false)),
    );
    one_frame(&browser, cx);
    cx.run_until_parked();
    frames(&browser, cx, 6);

    assert_eq!(
        engine_focus_asks(&browser),
        0,
        "the engine is never asked to focus a popup still invisible while it measures"
    );
    assert_eq!(engine_focus_asks_for(&browser, REPLACEMENT_VIEW), 0);
}

#[gpui::test]
fn a_popup_measuring_itself_leaves_the_new_tab_box_after_typing_and_deleting(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    activate(cx, browser.handle.into());
    browser.keys(cx, "cmd-t");
    assert!(bar_focused(&browser, cx));

    show_popup(&browser, cx, Some(popup(false)));
    browser.typed(cx, "a");
    browser.keys(cx, "backspace");
    assert_eq!(browser.view(cx, |view| view.panel.typed().to_owned()), "");
    show_popup(&browser, cx, Some(popup(true)));
    frames(&browser, cx, 6);

    assert!(
        bar_focused(&browser, cx),
        "a New Tab box the user edited keeps the keyboard even when its text ends up unchanged"
    );
    assert!(!popup_holds_focus(&browser, cx));
    assert_eq!(engine_focus_asks(&browser), 0);
}

#[gpui::test]
fn a_shown_popup_replacing_a_focused_one_takes_the_keyboard(cx: &mut TestAppContext) {
    let (browser, tab) = shown_page(cx);
    show_popup(&browser, cx, Some(popup(true)));
    assert!(popup_holds_focus(&browser, cx));
    assert_eq!(engine_focus_asks_for(&browser, POPUP_VIEW), 1);

    show_popup(&browser, cx, Some(popup_of(REPLACEMENT_VIEW, true)));
    frames(&browser, cx, 6);

    assert!(
        popup_holds_focus(&browser, cx),
        "the replacement popup takes the keyboard its predecessor held"
    );
    assert!(!page_holds_focus(&browser, cx, &tab));
    assert_eq!(
        engine_focus_asks_for(&browser, REPLACEMENT_VIEW),
        1,
        "the engine focuses the replacement's web contents once"
    );
}

fn ask_to_confirm_close(browser: &Browser, cx: &mut TestAppContext) {
    browser
        .handle
        .update(cx, |view, _, cx| {
            view.confirm_close = true;
            cx.notify();
        })
        .expect("the window is open");
}

#[gpui::test]
fn a_popup_measuring_itself_leaves_the_keyboard_with_a_close_confirmation(cx: &mut TestAppContext) {
    let (browser, tab) = shown_page(cx);
    show_popup(&browser, cx, Some(popup(false)));
    ask_to_confirm_close(&browser, cx);

    show_popup(&browser, cx, Some(popup(true)));
    frames(&browser, cx, 6);

    assert!(
        !popup_holds_focus(&browser, cx),
        "a popup behind the close confirmation doesn't take the keyboard from it"
    );
    assert!(page_holds_focus(&browser, cx, &tab));
    assert_eq!(engine_focus_asks(&browser), 0);
}

#[gpui::test]
fn a_close_confirmation_opened_before_the_engine_focus_lands_drops_it(cx: &mut TestAppContext) {
    let (browser, _) = shown_page(cx);
    hand_off_to_popup(&browser, cx);

    ask_to_confirm_close(&browser, cx);
    frames(&browser, cx, 6);

    assert_eq!(
        engine_focus_asks(&browser),
        0,
        "the popup's web contents don't take the keyboard from a confirmation that opened meanwhile"
    );
}

#[gpui::test]
fn closing_a_focused_popup_under_a_close_confirmation_leaves_the_keyboard_alone(
    cx: &mut TestAppContext,
) {
    let (browser, tab) = shown_page(cx);
    show_popup(&browser, cx, Some(popup(true)));
    assert!(popup_holds_focus(&browser, cx));
    ask_to_confirm_close(&browser, cx);

    show_popup(&browser, cx, None);
    frames(&browser, cx, 4);

    assert!(
        !page_holds_focus(&browser, cx, &tab),
        "closing the popup doesn't move the keyboard behind the close confirmation"
    );
}
