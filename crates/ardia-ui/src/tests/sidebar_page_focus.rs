use std::sync::atomic::{AtomicUsize, Ordering};

use ardia_state::TabId;
use gpui::{Focusable as _, Modifiers, MouseButton, TestAppContext, point, px};

use super::support::{
    Browser, CLICK_REACH, FRAME, dot_selector, outlast_page_focus_wait, page_holds_focus,
    row_selector, sleep_frames as frames,
};
use crate::window::browser_window::PAGE_FOCUS_RETRY;

static NEXT_PAGE_VIEW: AtomicUsize = AtomicUsize::new(0x2000);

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

fn focused_page(cx: &mut TestAppContext) -> (Browser, TabId) {
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://focus.test/page");
    browser.host.set_native_views(
        tab.clone(),
        Some(ardia_engine::NativeViewHandle(
            std::ptr::NonNull::<u8>::dangling().as_ptr().cast(),
        )),
        None,
    );
    browser.redraw(cx);
    browser.settle_rows(cx);
    outlast_page_focus_wait(cx);
    let retry = (PAGE_FOCUS_RETRY.as_micros() / FRAME.as_micros()) as usize + 3;
    frames(&browser, cx, retry);
    assert!(
        page_holds_focus(&browser, cx, &tab),
        "the active page has keyboard focus before the sidebar is touched"
    );
    (browser, tab)
}

fn press(
    browser: &Browser,
    cx: &mut TestAppContext,
    selector: &'static str,
    below: f32,
    button: MouseButton,
) {
    cx.executor().advance_clock(CLICK_REACH);
    browser.redraw(cx);
    let bounds = browser
        .bounds(cx, selector)
        .unwrap_or_else(|| panic!("{selector} is on screen"));
    let at = point(bounds.center().x, bounds.origin.y + px(below));
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(at, button, Modifiers::none());
    visual.simulate_mouse_up(at, button, Modifiers::none());
    visual.run_until_parked();
}

#[gpui::test]
fn a_press_on_empty_sidebar_space_leaves_keyboard_focus_on_the_page(cx: &mut TestAppContext) {
    let (browser, tab) = focused_page(cx);
    press(&browser, cx, "sidebar-empty", 12.0, MouseButton::Middle);
    frames(&browser, cx, 4);
    assert!(
        page_holds_focus(&browser, cx, &tab),
        "a press on empty sidebar space keeps page keys and full screen requests working"
    );
    press(&browser, cx, "sidebar-empty", 12.0, MouseButton::Right);
    browser.keys(cx, "escape");
    frames(&browser, cx, 4);
    assert!(
        page_holds_focus(&browser, cx, &tab),
        "a right press there leaves it on the page too"
    );
}

#[gpui::test]
fn a_press_on_the_selected_row_leaves_keyboard_focus_on_the_page(cx: &mut TestAppContext) {
    let (browser, tab) = focused_page(cx);
    press(&browser, cx, row_selector(&tab), 10.0, MouseButton::Left);
    frames(&browser, cx, 4);
    assert!(page_holds_focus(&browser, cx, &tab));
}

#[gpui::test]
fn the_selected_row_or_escape_gives_focus_back_to_the_page(cx: &mut TestAppContext) {
    let (browser, tab) = focused_page(cx);
    browser.update(cx, |view, window, cx| window.focus(&view.focus, cx));
    press(&browser, cx, row_selector(&tab), 10.0, MouseButton::Left);
    frames(&browser, cx, 4);
    assert!(
        page_holds_focus(&browser, cx, &tab),
        "picking the tab that is already selected gives its page the keys again"
    );
    browser.update(cx, |view, window, cx| window.focus(&view.focus, cx));
    browser.keys(cx, "escape");
    frames(&browser, cx, 4);
    assert!(
        page_holds_focus(&browser, cx, &tab),
        "escape with nothing to dismiss gives the page the keys again"
    );
}

#[gpui::test]
fn a_double_click_rename_takes_the_typing(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://rename.test/page");
    browser.redraw(cx);
    browser.settle_rows(cx);
    cx.executor().advance_clock(CLICK_REACH);
    let row = browser.drawn(cx, row_selector(&tab));
    let mut visual = browser.visual(cx);
    for click_count in 1..=2 {
        visual.simulate_event(gpui::MouseDownEvent {
            button: MouseButton::Left,
            position: row.center(),
            modifiers: Modifiers::none(),
            click_count,
            first_mouse: false,
        });
        visual.simulate_event(gpui::MouseUpEvent {
            button: MouseButton::Left,
            position: row.center(),
            modifiers: Modifiers::none(),
            click_count,
        });
        visual.run_until_parked();
    }
    browser.typed(cx, "Reading");
    browser.keys(cx, "enter");
    let title = browser
        .state()
        .tab(tab.as_str())
        .and_then(|t| t.custom_title.clone());
    assert_eq!(
        title.as_deref(),
        Some("Reading"),
        "the rename field keeps the keys after the press that opened it"
    );
}

#[gpui::test]
fn a_press_away_from_a_rename_commits_it(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://rename.test/away");
    browser.redraw(cx);
    browser.settle_rows(cx);
    cx.executor().advance_clock(CLICK_REACH);
    let row = browser.drawn(cx, row_selector(&tab));
    let mut visual = browser.visual(cx);
    for click_count in 1..=2 {
        visual.simulate_event(gpui::MouseDownEvent {
            button: MouseButton::Left,
            position: row.center(),
            modifiers: Modifiers::none(),
            click_count,
            first_mouse: false,
        });
        visual.simulate_event(gpui::MouseUpEvent {
            button: MouseButton::Left,
            position: row.center(),
            modifiers: Modifiers::none(),
            click_count,
        });
        visual.run_until_parked();
    }
    browser.typed(cx, "Away");
    frames(&browser, cx, 2);
    press(&browser, cx, "sidebar-empty", 12.0, MouseButton::Middle);
    frames(&browser, cx, 2);
    let title = browser
        .state()
        .tab(tab.as_str())
        .and_then(|t| t.custom_title.clone());
    assert_eq!(
        title.as_deref(),
        Some("Away"),
        "a press outside the rename field commits it, as the old OutsidePressArea did"
    );
    assert!(browser.bounds(cx, "rename-input").is_none());
}

#[gpui::test]
fn clicking_a_profile_dot_keeps_keyboard_focus_on_the_shown_page(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let home = browser.profile();
    let home_tab = browser.new_tab(cx, "https://home.example/");
    attach_page(&browser, cx, &home_tab);
    browser.create_profile(cx, "Work", Some(ardia_theme::ProfileColor::Green));
    let work = browser
        .state()
        .profile_order
        .iter()
        .find(|p| **p != home)
        .cloned()
        .expect("work profile");
    browser.switch_profile(cx, &work);
    let work_tab = browser.new_tab(cx, "https://work.example/");
    attach_page(&browser, cx, &work_tab);
    browser.switch_profile(cx, &home);
    browser.redraw(cx);
    browser.settle_rows(cx);
    let retry = (PAGE_FOCUS_RETRY.as_micros() / FRAME.as_micros()) as usize + 4;
    frames(&browser, cx, retry);
    assert!(
        page_holds_focus(&browser, cx, &home_tab),
        "the first profile's page has keyboard focus before switching"
    );

    press(&browser, cx, dot_selector(&work), 6.0, MouseButton::Left);
    frames(&browser, cx, retry);
    assert_eq!(browser.active(), work_tab);
    assert!(
        page_holds_focus(&browser, cx, &work_tab),
        "switching profiles via the sidebar footer leaves keyboard focus on the new profile's page"
    );

    drop_keys(&browser, cx);
    press(&browser, cx, dot_selector(&home), 6.0, MouseButton::Left);
    frames(&browser, cx, retry);
    assert_eq!(browser.active(), home_tab);
    assert!(
        page_holds_focus(&browser, cx, &home_tab),
        "switching profiles via the footer moves keyboard focus to the new page when nothing holds it"
    );

    open_tab_rename(&browser, cx, &home_tab);
    browser.typed(cx, "Home Renamed");
    frames(&browser, cx, 2);
    press(&browser, cx, dot_selector(&work), 6.0, MouseButton::Left);
    frames(&browser, cx, retry);
    assert_eq!(browser.active(), work_tab);
    assert_eq!(
        browser
            .state()
            .tab(home_tab.as_str())
            .and_then(|t| t.custom_title.as_deref()),
        Some("Home Renamed"),
        "switching profiles commits an in-progress tab rename"
    );
    assert!(
        page_holds_focus(&browser, cx, &work_tab),
        "switching profiles from an open tab rename hands keyboard focus to the new profile's page"
    );
}

fn open_tab_rename(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) {
    browser.redraw(cx);
    browser.settle_rows(cx);
    cx.executor().advance_clock(CLICK_REACH);
    let row = browser.drawn(cx, row_selector(tab));
    let mut visual = browser.visual(cx);
    for click_count in 1..=2 {
        visual.simulate_event(gpui::MouseDownEvent {
            button: MouseButton::Left,
            position: row.center(),
            modifiers: Modifiers::none(),
            click_count,
            first_mouse: false,
        });
        visual.simulate_event(gpui::MouseUpEvent {
            button: MouseButton::Left,
            position: row.center(),
            modifiers: Modifiers::none(),
            click_count,
        });
        visual.run_until_parked();
    }
    assert!(
        browser.bounds(cx, "rename-input").is_some(),
        "double-clicking a tab row opens its rename field"
    );
}

fn run_command(browser: &Browser, cx: &mut TestAppContext, command: String) {
    browser.update(cx, |view, window, cx| {
        view.handle(
            crate::msg::Msg::Command(gpui::SharedString::from(command)),
            window,
            cx,
        )
    });
    cx.run_until_parked();
}

fn drop_keys(browser: &Browser, cx: &mut TestAppContext) {
    browser.update(cx, |_, window, cx| window.blur(cx));
    cx.run_until_parked();
}

#[gpui::test]
fn profile_commands_and_outside_switches_give_keys_to_the_shown_profiles_page(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let home = browser.profile();
    let home_tab = browser.new_tab(cx, "https://home.example/");
    attach_page(&browser, cx, &home_tab);
    let create = |browser: &Browser, cx: &mut TestAppContext, name: &str| {
        let known = browser.state().profile_order.clone();
        browser.create_profile(cx, name, None);
        browser
            .state()
            .profile_order
            .iter()
            .find(|p| !known.contains(p))
            .cloned()
            .expect("a new profile")
    };
    let work = create(&browser, cx, "Work");
    browser.switch_profile(cx, &work);
    let work_tab = browser.new_tab(cx, "https://work.example/");
    attach_page(&browser, cx, &work_tab);
    let empty = create(&browser, cx, "Empty");
    let retry = (PAGE_FOCUS_RETRY.as_micros() / FRAME.as_micros()) as usize + 4;

    drop_keys(&browser, cx);
    run_command(&browser, cx, format!("switchProfile:{}", home.as_str()));
    frames(&browser, cx, retry);
    assert_eq!(browser.active(), home_tab);
    assert!(
        page_holds_focus(&browser, cx, &home_tab),
        "a profile shortcut or command hands keyboard focus to the new profile's page"
    );

    drop_keys(&browser, cx);
    browser.switch_profile(cx, &work);
    frames(&browser, cx, retry);
    assert_eq!(browser.active(), work_tab);
    assert!(
        page_holds_focus(&browser, cx, &work_tab),
        "a profile switch from the app menu or a script hands keyboard focus to the new profile's page"
    );

    browser.switch_profile(cx, &empty);
    frames(&browser, cx, retry);
    assert!(
        !page_holds_focus(&browser, cx, &work_tab) && !page_holds_focus(&browser, cx, &home_tab),
        "switching to a profile without pages takes keys away from the hidden profile's page"
    );
    let new_tab_has_keys = browser.update(cx, |view, window, cx| {
        view.panel.input.focus_handle(cx).is_focused(window) || view.focus.is_focused(window)
    });
    assert!(
        new_tab_has_keys,
        "the new profile's blank tab or its window takes the keys"
    );

    run_command(&browser, cx, format!("switchProfile:{}", work.as_str()));
    frames(&browser, cx, retry);
    assert_eq!(browser.active(), work_tab);
    assert!(
        page_holds_focus(&browser, cx, &work_tab),
        "switching back from a profile without pages hands keyboard focus to the shown page"
    );

    open_tab_rename(&browser, cx, &work_tab);
    browser.typed(cx, "Work Renamed");
    let renaming = browser.update(cx, |view, window, cx| {
        view.rename_input.focus_handle(cx).is_focused(window)
    });
    assert!(
        renaming,
        "the rename field holds the keys before the shortcut"
    );
    run_command(&browser, cx, format!("switchProfile:{}", work.as_str()));
    frames(&browser, cx, retry);
    let still_renaming = browser.update(cx, |view, window, cx| {
        view.ui().rename.is_some() && view.rename_input.focus_handle(cx).is_focused(window)
    });
    assert!(
        still_renaming,
        "the shortcut for the profile already shown leaves the rename open with the keys"
    );
    assert_eq!(
        browser
            .state()
            .tab(work_tab.as_str())
            .and_then(|t| t.custom_title.as_deref()),
        None,
        "the shortcut for the profile already shown commits nothing"
    );
    run_command(&browser, cx, format!("switchProfile:{}", home.as_str()));
    frames(&browser, cx, retry);
    assert_eq!(browser.active(), home_tab);
    assert_eq!(
        browser
            .state()
            .tab(work_tab.as_str())
            .and_then(|t| t.custom_title.as_deref()),
        Some("Work Renamed"),
        "a profile shortcut commits the rename it interrupts"
    );
    assert!(
        page_holds_focus(&browser, cx, &home_tab),
        "a profile shortcut from an open rename hands keyboard focus to the new profile's page"
    );
}
