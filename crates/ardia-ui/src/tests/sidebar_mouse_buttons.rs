use std::time::Duration;

use ardia_state::model::TabLayout;
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, ProfileId};
use gpui::InputEvent;
use gpui::{
    Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, NavigationDirection, Pixels, Point,
    TestAppContext,
};

use super::page_chrome_counts::{sharing_on, taken};
use super::support::{Browser, FRAME, SteppedClock, profile_of};
use crate::UiHost;
use crate::mock::MockUiHost;
use crate::sidebar::mouse_buttons::STEP_COUNT;
use crate::sidebar::{motion_clock, pager};

const BACK: MouseButton = MouseButton::Navigate(NavigationDirection::Back);
const FORWARD: MouseButton = MouseButton::Navigate(NavigationDirection::Forward);

fn add_profiles(host: &MockUiHost) {
    for name in ["Work", "Play"] {
        host.dispatch(Action::CreateProfile {
            name: name.into(),
            color: Some(ardia_theme::ProfileColor::Green),
            icon: None,
        });
    }
}

fn three_profiles(cx: &mut TestAppContext) -> (Browser, Vec<ProfileId>) {
    let browser = Browser::open_with(cx, add_profiles);
    browser.redraw(cx);
    let order = browser.state().profile_order.clone();
    assert_eq!(order.len(), 3);
    assert_eq!(profile_of(&browser), order[0]);
    (browser, order.to_vec())
}

fn press_over(
    browser: &Browser,
    cx: &mut TestAppContext,
    button: MouseButton,
    at: Point<Pixels>,
    modifiers: Modifiers,
) {
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(at, None, modifiers);
    visual.simulate_mouse_down(at, button, modifiers);
    visual.simulate_mouse_up(at, button, modifiers);
    visual.run_until_parked();
    browser.redraw(cx);
}

fn press(browser: &Browser, cx: &mut TestAppContext, button: MouseButton) {
    let at = browser.drawn(cx, "sidebar").center();
    press_over(browser, cx, button, at, Modifiers::none());
}

#[gpui::test]
fn the_side_buttons_over_the_sidebar_page_through_profiles_without_wrapping(
    cx: &mut TestAppContext,
) {
    let sharing = sharing_on("mouse-button-profiles");
    let (browser, order) = three_profiles(cx);
    let _ = taken(&sharing);
    press(&browser, cx, FORWARD);
    assert_eq!(
        profile_of(&browser),
        order[1],
        "forward goes to the next profile"
    );
    press(&browser, cx, FORWARD);
    assert_eq!(profile_of(&browser), order[2]);
    press(&browser, cx, FORWARD);
    assert_eq!(
        profile_of(&browser),
        order[2],
        "the last profile doesn't wrap to the first"
    );
    press(&browser, cx, BACK);
    assert_eq!(
        profile_of(&browser),
        order[1],
        "back goes to the previous profile"
    );
    press(&browser, cx, BACK);
    press(&browser, cx, BACK);
    assert_eq!(
        profile_of(&browser),
        order[0],
        "the first profile doesn't wrap to the last"
    );
    assert_eq!(
        taken(&sharing)(STEP_COUNT),
        4,
        "only the presses that moved count"
    );
}

#[gpui::test]
fn the_side_buttons_slide_the_pages_like_a_swipe(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, order) = three_profiles(cx);
    let window = browser.window.as_str();
    let sidebar = browser.drawn(cx, "sidebar");
    let at = sidebar.center();
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(at, None, Modifiers::none());
    visual.simulate_mouse_down(at, FORWARD, Modifiers::none());
    assert!(
        pager::settling(window),
        "the pages slide to the next profile"
    );
    assert_eq!(
        pager::pager_position(window, motion_clock::now()),
        Some(0.0)
    );
    visual.simulate_mouse_up(at, FORWARD, Modifiers::none());
    visual.run_until_parked();
    motion_clock::advance(FRAME);
    browser.redraw(cx);
    let position = pager::pager_position(window, motion_clock::now()).expect("still sliding");
    assert!(
        position > 0.0 && position < 1.0,
        "first frame at {position}"
    );
    assert_eq!(profile_of(&browser), order[1]);
}

#[gpui::test]
fn presses_away_from_the_sidebar_or_with_the_setting_off_leave_the_profile_alone(
    cx: &mut TestAppContext,
) {
    let (browser, order) = three_profiles(cx);
    browser.switch_profile(cx, &order[1]);
    browser.redraw(cx);
    browser.new_tab(cx, "https://example.com/other-space");
    browser.redraw(cx);
    let page = browser.drawn(cx, "page").center();
    for button in [BACK, FORWARD] {
        press_over(&browser, cx, button, page, Modifiers::none());
        assert_eq!(profile_of(&browser), order[1], "over the page: {button:?}");
    }
    for button in [MouseButton::Middle, MouseButton::Right] {
        press(&browser, cx, button);
        assert_eq!(profile_of(&browser), order[1], "{button:?}");
    }
    browser.patch(
        cx,
        SettingsPatch::new().set("mouseButtonsSwitchProfiles", false),
    );
    browser.redraw(cx);
    press(&browser, cx, FORWARD);
    assert_eq!(profile_of(&browser), order[1], "the setting turns it off");
}

#[gpui::test]
fn presses_faster_than_a_frame_each_take_one_step(cx: &mut TestAppContext) {
    let sharing = sharing_on("mouse-button-burst");
    let (browser, order) = three_profiles(cx);
    let _ = taken(&sharing);
    let at = browser.drawn(cx, "sidebar").center();
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(at, None, Modifiers::none());
    let down = MouseDownEvent {
        button: FORWARD,
        position: at,
        modifiers: Modifiers::none(),
        click_count: 1,
        first_mouse: false,
    };
    let up = MouseUpEvent {
        button: FORWARD,
        position: at,
        modifiers: Modifiers::none(),
        click_count: 1,
    };
    visual.update(|window, cx| {
        for _ in 0..3 {
            window.dispatch_event(down.clone().to_platform_input(), cx);
            window.dispatch_event(up.clone().to_platform_input(), cx);
        }
    });
    visual.run_until_parked();
    assert_eq!(
        profile_of(&browser),
        order[2],
        "two steps, then the last profile holds"
    );
    assert_eq!(taken(&sharing)(STEP_COUNT), 2);
}

#[gpui::test]
fn a_button_bound_to_a_mouse_shortcut_is_left_to_the_shortcut(cx: &mut TestAppContext) {
    let (browser, order) = three_profiles(cx);
    browser.switch_profile(cx, &order[1]);
    browser.patch(
        cx,
        SettingsPatch::new().set(
            "mouseShortcuts",
            serde_json::json!({ "newTab": ["mouse:5"], "closeTab": ["mouse:4"] }),
        ),
    );
    browser.redraw(cx);
    for button in [BACK, FORWARD] {
        press(&browser, cx, button);
        assert_eq!(profile_of(&browser), order[1], "{button:?} is bound");
    }
}

#[gpui::test]
fn modified_side_buttons_do_not_page_the_sidebar(cx: &mut TestAppContext) {
    let (browser, order) = three_profiles(cx);
    let at = browser.drawn(cx, "sidebar").center();
    for modifiers in [
        Modifiers::shift(),
        Modifiers {
            control: true,
            ..Modifiers::none()
        },
        Modifiers {
            alt: true,
            ..Modifiers::none()
        },
        Modifiers {
            platform: true,
            ..Modifiers::none()
        },
    ] {
        press_over(&browser, cx, FORWARD, at, modifiers);
        assert_eq!(profile_of(&browser), order[0], "{modifiers:?}");
    }
    press(&browser, cx, FORWARD);
    assert_eq!(profile_of(&browser), order[1], "plain forward still pages");
}

#[gpui::test]
fn side_buttons_page_a_hovered_floating_sidebar_without_closing_it(cx: &mut TestAppContext) {
    let (browser, order) = three_profiles(cx);
    let page = browser.drawn(cx, "page").center();
    browser.keys(cx, "cmd-s");
    browser.update(cx, |view, _, _| view.snap_dock(0.0));
    browser.redraw(cx);
    assert!(browser.bounds(cx, "sidebar").is_none());
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(page, None, Modifiers::none());
    visual.simulate_mouse_move(gpui::point(gpui::px(1.), page.y), None, Modifiers::none());
    visual.run_until_parked();
    let peeking = || {
        browser
            .state()
            .window(browser.window.as_str())
            .expect("the window")
            .chrome
            .sidebar_peeking
    };
    assert!(peeking(), "moving to the edge opened the sidebar");
    browser.update(cx, |view, window, cx| {
        view.peek.snap(1.0);
        window.refresh();
        cx.notify();
    });
    browser.redraw(cx);
    let at = browser.drawn(cx, "peek-sidebar").center();
    for (button, expected) in [(FORWARD, &order[1]), (BACK, &order[0])] {
        press_over(&browser, cx, button, at, Modifiers::none());
        cx.executor().advance_clock(Duration::from_millis(400));
        cx.run_until_parked();
        assert_eq!(&profile_of(&browser), expected);
        assert!(peeking(), "{button:?} left the sidebar open");
        assert!(browser.bounds(cx, "peek-sidebar").is_some());
    }
}

#[gpui::test]
fn a_private_window_and_a_single_profile_window_do_not_page(cx: &mut TestAppContext) {
    let sharing = sharing_on("mouse-button-one-profile");
    let single = Browser::open(cx);
    assert_eq!(single.state().profile_order.len(), 1);
    let private = Browser::open_kind(cx, WindowKind::Incognito, add_profiles);
    assert!(private.state().profile_order.len() > 1);
    let _ = taken(&sharing);
    for browser in [&single, &private] {
        let profile = profile_of(browser);
        for button in [BACK, FORWARD] {
            press(browser, cx, button);
            assert_eq!(profile_of(browser), profile);
        }
    }
    assert_eq!(taken(&sharing)(STEP_COUNT), 0);
}

#[gpui::test]
fn the_horizontal_tab_strip_leaves_side_buttons_alone(cx: &mut TestAppContext) {
    let (browser, order) = three_profiles(cx);
    browser.set_tab_layout(cx, TabLayout::Top);
    browser.redraw(cx);
    let at = browser.drawn(cx, "tab-strip").center();
    press_over(&browser, cx, FORWARD, at, Modifiers::none());
    assert_eq!(profile_of(&browser), order[0]);
}

#[gpui::test]
fn middle_click_closes_a_tab_only_when_released_on_the_same_tab(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let t1 = browser.new_tab(cx, "https://one.test/");
    let t2 = browser.new_tab(cx, "https://two.test/");
    let t3 = browser.new_tab(cx, "https://three.test/");
    browser.redraw(cx);
    let mut visual = browser.visual(cx);
    visual.run_until_parked();
    let r2 = visual
        .update(|window, _| window.debug_bounds(&format!("tab-row:{}", t2.as_str())))
        .expect("second tab row")
        .center();
    let r3 = visual
        .update(|window, _| window.debug_bounds(&format!("tab-row:{}", t3.as_str())))
        .expect("third tab row")
        .center();
    let outside = visual
        .update(|window, _| window.debug_bounds("sidebar"))
        .expect("sidebar")
        .origin;

    visual.simulate_mouse_move(r2, None, Modifiers::none());
    visual.simulate_mouse_down(r2, MouseButton::Middle, Modifiers::none());
    visual.simulate_mouse_move(r3, Some(MouseButton::Middle), Modifiers::none());
    visual.simulate_mouse_up(r3, MouseButton::Middle, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
    assert!(
        browser.state().tabs.contains_key(&t2) && browser.state().tabs.contains_key(&t3),
        "releasing middle button on a different tab closes neither"
    );

    visual.simulate_mouse_move(r2, None, Modifiers::none());
    visual.simulate_mouse_down(r2, MouseButton::Middle, Modifiers::none());
    visual.simulate_mouse_move(outside, Some(MouseButton::Middle), Modifiers::none());
    visual.simulate_mouse_up(outside, MouseButton::Middle, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
    assert!(
        browser.state().tabs.contains_key(&t2),
        "releasing middle button outside the tab closes nothing"
    );

    visual.simulate_mouse_move(r2, None, Modifiers::none());
    visual.simulate_mouse_down(r2, MouseButton::Middle, Modifiers::none());
    visual.simulate_mouse_up(r2, MouseButton::Middle, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
    assert!(
        !browser.state().tabs.contains_key(&t2),
        "releasing middle button on the pressed tab closes it even with siblings rendered"
    );
    assert!(browser.state().tabs.contains_key(&t1));
    assert!(browser.state().tabs.contains_key(&t3));
}

#[gpui::test]
fn escape_cancels_sidebar_resize_and_cross_window_strip_drag(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://a.test/");
    browser.redraw(cx);
    let original_width = browser.state().settings.sidebar_width;
    let handle = browser.drawn(cx, "sidebar-resize");
    let mut visual = browser.visual(cx);
    let start = handle.center();
    let mid = gpui::point(start.x + gpui::px(20.0), start.y);
    let dragged = gpui::point(start.x + gpui::px(60.0), start.y);
    visual.simulate_mouse_move(start, None, Modifiers::none());
    visual.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(mid, Some(MouseButton::Left), Modifiers::none());
    visual.simulate_mouse_move(dragged, Some(MouseButton::Left), Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
    let resized_handle = browser.drawn(cx, "sidebar-resize");
    assert!(
        resized_handle.origin.x > handle.origin.x,
        "drag must visibly widen the sidebar before Escape cancels it"
    );
    browser.keys(cx, "escape");
    visual.simulate_mouse_up(dragged, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
    assert_eq!(
        browser.state().settings.sidebar_width,
        original_width,
        "Escape cancels sidebar resize drag and restores original width"
    );
    let restored_handle = browser.drawn(cx, "sidebar-resize");
    assert_eq!(restored_handle.origin.x, handle.origin.x);

    let _clock = super::support::SteppedClock::start();
    let second = browser.new_tab(cx, "https://b.test/");
    browser.split_tabs(
        cx,
        vec![tab.clone(), second],
        ardia_state::model::Orientation::Horizontal,
    );
    browser.settle_split_motion(cx);
    let initial_split_slots = browser
        .state()
        .split_of(tab.as_str())
        .expect("split")
        .slots
        .clone();
    let split_handle = browser.drawn(cx, "split-handle-0");
    let split_start = split_handle.center();
    let split_mid = gpui::point(split_start.x + gpui::px(24.0), split_start.y);
    let split_far = gpui::point(split_start.x + gpui::px(90.0), split_start.y);
    visual.simulate_mouse_move(split_start, None, Modifiers::none());
    visual.simulate_mouse_down(split_start, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(split_mid, Some(MouseButton::Left), Modifiers::none());
    visual.simulate_mouse_move(split_far, Some(MouseButton::Left), Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
    assert!(
        cx.update(|cx| cx.has_active_drag()),
        "split divider drag must be active before Escape"
    );
    assert_ne!(
        browser.state().split_of(tab.as_str()).expect("split").slots,
        initial_split_slots,
        "dragging the split divider must resize the split before Escape cancels it"
    );
    browser.keys(cx, "escape");
    assert!(
        !cx.update(|cx| cx.has_active_drag()),
        "Escape must cancel the active split divider drag"
    );
    visual.simulate_mouse_up(split_far, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
    assert_eq!(
        browser.state().split_of(tab.as_str()).expect("split").slots,
        initial_split_slots,
        "Escape must restore the original split sizes and suppress mouse-up commit"
    );

    let split_id = browser
        .state()
        .split_of(tab.as_str())
        .expect("split")
        .id
        .clone();
    browser.act(cx, Action::Unsplit { split: split_id });
    browser.set_tab_layout(cx, ardia_state::model::TabLayout::Top);
    browser.redraw(cx);
    let order_before = browser
        .state()
        .window(browser.window.as_str())
        .expect("window")
        .tab_ids
        .clone();
    let windows_before = browser.state().windows.len();
    let tab_selector: &'static str = Box::leak(format!("strip-tab:{tab}").into_boxed_str());
    let second_selector: &'static str =
        Box::leak(format!("strip-tab:{}", order_before[1]).into_boxed_str());
    let chip = browser.drawn(cx, tab_selector);
    let other_chip = browser.drawn(cx, second_selector);
    let chip_start = chip.center();
    let chip_drag_1 = gpui::point(chip_start.x + gpui::px(24.0), chip_start.y);
    let chip_drag_2 = gpui::point(other_chip.right() + gpui::px(24.0), other_chip.center().y);
    visual.simulate_mouse_move(chip_start, None, Modifiers::none());
    visual.simulate_mouse_down(chip_start, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(chip_drag_1, Some(MouseButton::Left), Modifiers::none());
    visual.simulate_mouse_move(chip_drag_2, Some(MouseButton::Left), Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
    assert!(
        cx.update(|cx| cx.has_active_drag()),
        "dragging a tab across the top strip must start an active GPUI drag"
    );
    assert!(
        crate::sidebar::strip_drag::has_cross_for(&browser.window),
        "dragging across the top strip must arm cross-window drag state before Escape"
    );
    browser.keys(cx, "escape");
    assert!(
        !cx.update(|cx| cx.has_active_drag()),
        "Escape must stop the active strip tab drag"
    );
    assert!(
        !crate::sidebar::strip_drag::has_cross_for(&browser.window),
        "Escape must clear cross-window drag state without consuming it in the test"
    );
    visual.simulate_mouse_up(chip_drag_2, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
    assert_eq!(
        browser.state().windows.len(),
        windows_before,
        "releasing the mouse after Escape must not tear off a new window"
    );
    assert_eq!(
        browser
            .state()
            .window(browser.window.as_str())
            .expect("window")
            .tab_ids,
        order_before,
        "releasing the mouse after Escape must leave tab order unchanged"
    );
}
