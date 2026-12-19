use ardia_state::actions::{Action, PageUpdate};
use ardia_state::settings::SettingsPatch;
use ardia_theme::layout::panel;
use ardia_theme::tokens::space;
use gpui::{Modifiers, MouseButton, TestAppContext};

use super::sharing::on as sharing_on;
use super::support::{Browser, float_the_sidebar};
use crate::content::nav_buttons::{HANDOFF, LONG_PRESS_TIMEOUT, STATE_IN, STATE_OUT};
use crate::window::page_overlays::{HISTORY_MENU_WIDTH, NavigationStep, fit_left, under_button};

fn with_history(cx: &mut TestAppContext, layout: &[(&str, &str)]) -> Browser {
    let browser = Browser::open(cx);
    let tab = browser.active();
    browser.host.stage(|staged| {
        staged.navigation.insert(
            tab.clone(),
            [
                "https://a.example/",
                "https://b.example/",
                "https://c.example/",
            ]
            .iter()
            .enumerate()
            .map(|(index, url)| NavigationStep {
                url: (*url).into(),
                title: format!("Page {index}"),
                current: index == 2,
            })
            .collect(),
        );
    });
    browser.act(
        cx,
        Action::UpdatePage {
            tab,
            update: PageUpdate {
                can_go_back: Some(true),
                ..PageUpdate::default()
            },
        },
    );
    let mut patch = SettingsPatch::new().set("sidebarWidth", 236);
    for (key, value) in layout {
        patch = patch.set(key, *value);
    }
    browser.act(
        cx,
        Action::UpdateSettings {
            patch,
            from_sync: false,
        },
    );
    browser.redraw(cx);
    browser
}

fn right_click(browser: &Browser, cx: &mut TestAppContext, selector: &'static str) {
    let at = browser
        .bounds(cx, selector)
        .unwrap_or_else(|| panic!("{selector} is on screen"))
        .center();
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    visual.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
}

fn long_press(browser: &Browser, cx: &mut TestAppContext, selector: &'static str) {
    let at = browser
        .bounds(cx, selector)
        .unwrap_or_else(|| panic!("{selector} is on screen"))
        .center();
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    cx.executor().advance_clock(LONG_PRESS_TIMEOUT);
    cx.run_until_parked();
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "history-menu").is_some(),
        "{selector}: holding the button opens the history menu"
    );
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
}

type Layout = (
    &'static str,
    &'static [(&'static str, &'static str)],
    &'static str,
);

const LAYOUTS: &[Layout] = &[
    ("toolbar", &[], "toolbar-back"),
    (
        "address in the sidebar",
        &[("addressBar", "sidebar")],
        "arc-back",
    ),
];

#[gpui::test]
fn right_clicking_back_opens_its_history_menu_in_every_layout(cx: &mut TestAppContext) {
    for (name, layout, back) in LAYOUTS {
        let browser = with_history(cx, layout);
        assert!(browser.bounds(cx, "history-menu").is_none(), "{name}");
        right_click(&browser, cx, back);
        assert!(
            browser.bounds(cx, "history-menu").is_some(),
            "{name}: right-clicking {back} opens the history menu"
        );
        assert!(
            browser.bounds(cx, "history-item-0").is_some(),
            "{name}: the menu lists the pages behind"
        );
    }
}

#[gpui::test]
fn holding_back_opens_its_history_menu_and_does_not_go_back(cx: &mut TestAppContext) {
    for (name, layout, back) in LAYOUTS {
        let browser = with_history(cx, layout);
        browser.host.take_calls();
        long_press(&browser, cx, back);
        assert!(
            browser.bounds(cx, "history-menu").is_some(),
            "{name}: the menu stays open after the press ends"
        );
        assert!(
            !browser
                .host
                .take_calls()
                .iter()
                .any(|call| matches!(call, crate::mock::HostCall::Back(_))),
            "{name}: a long press doesn't also go back"
        );
    }
}

#[gpui::test]
fn a_short_click_on_back_still_goes_back_in_every_layout(cx: &mut TestAppContext) {
    for (name, layout, back) in LAYOUTS {
        let browser = with_history(cx, layout);
        browser.host.take_calls();
        browser.click(cx, back);
        let backs = browser
            .host
            .take_calls()
            .iter()
            .filter(|call| matches!(call, crate::mock::HostCall::Back(_)))
            .count();
        assert_eq!(backs, 1, "{name}: clicking {back} goes back once");
        cx.executor().advance_clock(LONG_PRESS_TIMEOUT);
        browser.redraw(cx);
        assert!(
            browser.bounds(cx, "history-menu").is_none(),
            "{name}: a short click doesn't open the menu"
        );
    }
}

#[gpui::test]
fn a_history_click_paints_then_retires_the_handoff_in_both_layouts(cx: &mut TestAppContext) {
    for (name, layout, back) in LAYOUTS {
        let browser = with_history(cx, layout);
        let incoming = "history-handoff-incoming";
        assert!(browser.bounds(cx, incoming).is_none(), "{name}: at rest");
        browser.click(cx, back);
        cx.executor().advance_clock(HANDOFF / 4);
        browser.redraw(cx);
        let in_flight = browser.drawn(cx, incoming);
        assert!(
            in_flight.center().x > browser.bounds(cx, back).expect("Back").center().x,
            "{name}: the incoming chevron starts to the right of centre"
        );
        cx.executor().advance_clock(HANDOFF);
        browser.redraw(cx);
        assert!(browser.bounds(cx, incoming).is_none(), "{name}: settled");
    }
}

#[gpui::test]
fn stop_uses_a_larger_centered_glyph_without_resizing_reload(cx: &mut TestAppContext) {
    for reduced in [false, true] {
        cx.update(|cx| cx.set_reduce_motion(reduced));
        for (name, layout, back) in LAYOUTS {
            let browser = with_history(cx, layout);
            let button = if *back == "arc-back" {
                "arc-reload"
            } else {
                "toolbar-reload"
            };
            let before = browser.drawn(cx, button);
            browser.update_page(
                cx,
                &browser.active(),
                PageUpdate {
                    loading: Some(true),
                    ..PageUpdate::default()
                },
            );
            browser.redraw(cx);
            cx.executor().advance_clock(STATE_IN);
            browser.redraw(cx);
            let stop = browser.drawn(cx, "nav-stop-glyph");
            assert_eq!(browser.drawn(cx, button), before, "{name}");
            assert_eq!(stop.center(), before.center(), "{name}");
            assert_eq!(
                stop.size,
                gpui::size(gpui::px(20.), gpui::px(20.)),
                "{name}"
            );
        }
    }
}

#[gpui::test]
fn reload_and_stop_cross_fade_in_both_layouts(cx: &mut TestAppContext) {
    for (name, layout, _) in LAYOUTS {
        let browser = with_history(cx, layout);
        let reload = "nav-reload-glyph";
        let stop = "nav-stop-glyph";
        let set_loading = |cx: &mut TestAppContext, loading| {
            browser.update_page(
                cx,
                &browser.active(),
                PageUpdate {
                    loading: Some(loading),
                    ..PageUpdate::default()
                },
            );
            browser.redraw(cx);
        };
        assert!(
            browser.bounds(cx, reload).is_some(),
            "{name}: Reload at rest"
        );
        assert!(
            browser.bounds(cx, stop).is_none(),
            "{name}: no Stop at rest"
        );
        for (loading, duration, settled, hidden) in [
            (true, STATE_IN, stop, reload),
            (false, STATE_OUT, reload, stop),
        ] {
            set_loading(cx, loading);
            cx.executor().advance_clock(duration / 2);
            browser.redraw(cx);
            assert!(browser.bounds(cx, reload).is_some(), "{name}: Reload fades");
            assert!(browser.bounds(cx, stop).is_some(), "{name}: Stop fades");
            cx.executor().advance_clock(duration);
            browser.redraw(cx);
            assert!(
                browser.bounds(cx, settled).is_some(),
                "{name}: glyph settles"
            );
            assert!(
                browser.bounds(cx, hidden).is_none(),
                "{name}: other glyph leaves"
            );
        }
    }
}

#[gpui::test]
fn disabled_sidebar_history_buttons_do_not_open_the_header_menu(cx: &mut TestAppContext) {
    for button in ["arc-back", "arc-forward"] {
        let browser = with_history(cx, &[("addressBar", "sidebar")]);
        browser.update_page(
            cx,
            &browser.active(),
            PageUpdate {
                can_go_back: Some(false),
                can_go_forward: Some(false),
                ..PageUpdate::default()
            },
        );
        browser.redraw(cx);
        right_click(&browser, cx, button);
        assert!(
            browser.bounds(cx, "context-menu").is_none(),
            "{button}: the sidebar header menu must stay closed"
        );
        assert!(browser.bounds(cx, "history-menu").is_none());
    }
}

fn click_sequence_zooms(
    browser: &Browser,
    cx: &mut TestAppContext,
    selector: &'static str,
    counts: &[usize],
) -> usize {
    let at = browser
        .bounds(cx, selector)
        .unwrap_or_else(|| panic!("{selector} is on screen"))
        .center();
    cx.executor().advance_clock(super::support::CLICK_REACH);
    let mut visual = browser.visual(cx);
    let before = visual.titlebar_double_clicks();
    for &click_count in counts {
        visual.simulate_event(gpui::MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::none(),
            click_count,
            first_mouse: false,
        });
        visual.simulate_event(gpui::MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::none(),
            click_count,
        });
        visual.run_until_parked();
    }
    let zooms = visual.titlebar_double_clicks() - before;
    browser.redraw(cx);
    zooms
}

fn double_click_zooms(browser: &Browser, cx: &mut TestAppContext, selector: &'static str) -> usize {
    click_sequence_zooms(browser, cx, selector, &[1, 2])
}

fn triple_click_zooms(browser: &Browser, cx: &mut TestAppContext, selector: &'static str) -> usize {
    click_sequence_zooms(browser, cx, selector, &[1, 2, 3])
}

fn single_click_zooms(browser: &Browser, cx: &mut TestAppContext, selector: &'static str) -> usize {
    click_sequence_zooms(browser, cx, selector, &[1])
}

type NavButtonSet = (
    &'static str,
    &'static [(&'static str, &'static str)],
    &'static str,
    &'static str,
    &'static str,
);

const NAV_BUTTON_SETS: &[NavButtonSet] = &[
    (
        "toolbar",
        &[],
        "toolbar-back",
        "toolbar-forward",
        "toolbar-reload",
    ),
    (
        "address in the sidebar",
        &[("addressBar", "sidebar")],
        "arc-back",
        "arc-forward",
        "arc-reload",
    ),
];

#[gpui::test]
fn navigation_focus_skips_disabled_forward_and_tracks_reload_to_stop(cx: &mut TestAppContext) {
    use crate::mock::HostCall;

    cx.update(|cx| crate::platform::set(ardia_state::platform::Platform::Linux, cx));
    for &(name, layout, back, forward, reload) in NAV_BUTTON_SETS {
        let browser = with_history(cx, layout);
        let tab = browser.active();
        browser.update_page(
            cx,
            &tab,
            PageUpdate {
                url: Some("https://c.example/".into()),
                can_go_back: Some(true),
                can_go_forward: Some(false),
                ..PageUpdate::default()
            },
        );
        browser.update(cx, |view, window, cx| window.focus(&view.focus, cx));
        browser.redraw(cx);
        let focused = |cx: &mut TestAppContext, selector| {
            let button = browser.drawn(cx, selector);
            browser
                .bounds(cx, "focus-ring")
                .is_some_and(|ring| button.contains(&ring.center()))
        };
        assert!(
            (0..40).any(|_| {
                browser.keys(cx, "tab");
                browser.redraw(cx);
                focused(cx, back)
            }),
            "{name}: Focus reaches Back"
        );
        browser.keys(cx, "tab");
        browser.redraw(cx);
        assert!(!focused(cx, forward), "{name}: disabled Forward");
        assert!(focused(cx, reload), "{name}: Focus reaches Reload");
        browser.update_page(
            cx,
            &tab,
            PageUpdate {
                loading: Some(true),
                ..PageUpdate::default()
            },
        );
        browser.redraw(cx);
        assert!(focused(cx, reload), "{name}: Stop retains focus");
        browser.host.take_calls();
        browser.press_and_release(cx, "space");
        assert_eq!(
            browser
                .host
                .take_calls()
                .iter()
                .filter(|call| matches!(call, HostCall::Stop(id) if id == &tab))
                .count(),
            1,
            "{name}: Space stops loading once"
        );
    }
}

#[gpui::test]
fn double_clicking_disabled_nav_buttons_zooms_once_without_dragging(cx: &mut TestAppContext) {
    let sharing = sharing_on("disabled-nav-buttons-zoom");
    for (name, layout, back, forward, reload) in NAV_BUTTON_SETS {
        let browser = with_history(cx, layout);
        browser.update_page(
            cx,
            &browser.active(),
            PageUpdate {
                url: Some(String::new()),
                can_go_back: Some(false),
                can_go_forward: Some(false),
                ..PageUpdate::default()
            },
        );
        browser.redraw(cx);
        browser.host.take_calls();
        let _ = sharing.taken("window_drags_native");
        for button in [*back, *forward, *reload] {
            assert_eq!(
                single_click_zooms(&browser, cx, button),
                0,
                "{name}: a single click on disabled {button} does not zoom"
            );
            assert_eq!(
                sharing.taken("window_drags_native"),
                0,
                "{name}: a single click on disabled {button} does not start a window drag"
            );
            assert_eq!(
                double_click_zooms(&browser, cx, button),
                1,
                "{name}: double-clicking disabled {button} zooms the window like the titlebar"
            );
            assert_eq!(
                triple_click_zooms(&browser, cx, button),
                1,
                "{name}: triple-clicking disabled {button} zooms once without toggling back"
            );
        }
        assert!(
            !browser.host.take_calls().iter().any(|call| matches!(
                call,
                crate::mock::HostCall::Back(_)
                    | crate::mock::HostCall::Forward(_)
                    | crate::mock::HostCall::Reload { .. }
            )),
            "{name}: disabled buttons never navigate or reload"
        );
        assert!(browser.bounds(cx, "history-menu").is_none(), "{name}");
    }
}

#[gpui::test]
fn double_clicking_an_enabled_back_button_navigates_without_zooming(cx: &mut TestAppContext) {
    for (name, layout, back, forward, _) in NAV_BUTTON_SETS {
        let browser = with_history(cx, layout);
        browser.host.take_calls();
        assert_eq!(
            double_click_zooms(&browser, cx, back),
            0,
            "{name}: enabled {back} keeps its double-click"
        );
        let backs = browser
            .host
            .take_calls()
            .iter()
            .filter(|call| matches!(call, crate::mock::HostCall::Back(_)))
            .count();
        assert!(
            backs >= 1,
            "{name}: double-clicking enabled {back} goes back"
        );
        assert_eq!(
            double_click_zooms(&browser, cx, forward),
            1,
            "{name}: Forward beside an enabled Back still zooms while disabled"
        );
    }
}

#[gpui::test]
fn rapid_second_click_after_back_disables_itself_does_not_zoom(cx: &mut TestAppContext) {
    for (name, layout, back, _, _) in NAV_BUTTON_SETS {
        let browser = with_history(cx, layout);
        browser.host.take_calls();
        assert_eq!(
            click_sequence_zooms(&browser, cx, back, &[1]),
            0,
            "{name}: first click on enabled {back} does not zoom"
        );
        browser.update_page(
            cx,
            &browser.active(),
            PageUpdate {
                can_go_back: Some(false),
                ..PageUpdate::default()
            },
        );
        browser.redraw(cx);
        assert_eq!(
            click_sequence_zooms(&browser, cx, back, &[2]),
            0,
            "{name}: second click of an enabled-to-disabled Back sequence never zooms"
        );
        assert_eq!(
            double_click_zooms(&browser, cx, back),
            1,
            "{name}: a fresh double-click once Back is disabled still zooms"
        );
    }
}

fn with_history_both_ways(cx: &mut TestAppContext, layout: &[(&str, &str)]) -> Browser {
    let browser = with_history(cx, layout);
    let tab = browser.active();
    browser.host.stage(|staged| {
        staged.navigation.insert(
            tab.clone(),
            [
                "https://a.example/",
                "https://b.example/",
                "https://c.example/",
            ]
            .iter()
            .enumerate()
            .map(|(index, url)| NavigationStep {
                url: (*url).into(),
                title: format!("Page {index}"),
                current: index == 1,
            })
            .collect(),
        );
    });
    browser.act(
        cx,
        Action::UpdatePage {
            tab,
            update: PageUpdate {
                can_go_back: Some(true),
                can_go_forward: Some(true),
                ..PageUpdate::default()
            },
        },
    );
    browser.redraw(cx);
    browser
}

const MENU_SETTLES: std::time::Duration = std::time::Duration::from_secs(2);

fn window_width(browser: &Browser, cx: &mut TestAppContext) -> f32 {
    browser.update(cx, |_, window, _| {
        crate::scale::points(window.viewport_size().width)
    })
}

fn expected_menu_left(button_center: f32, width: f32) -> f32 {
    fit_left(under_button(button_center), width, HISTORY_MENU_WIDTH)
}

fn assert_menu_hangs_under(
    browser: &Browser,
    cx: &mut TestAppContext,
    name: &str,
    button: &'static str,
) {
    cx.executor().advance_clock(MENU_SETTLES);
    browser.redraw(cx);
    let anchor = browser
        .bounds(cx, button)
        .unwrap_or_else(|| panic!("{name}: {button} is on screen"));
    let menu = browser
        .bounds(cx, "history-menu")
        .unwrap_or_else(|| panic!("{name}: {button} opens the history menu"));
    let points = crate::scale::points;
    let under = points(anchor.origin.y + anchor.size.height);
    let top = points(menu.origin.y);
    assert!(
        (top - (under + panel::POPOVER_MARGIN)).abs() < 0.5,
        "{name}: the menu opened by {button} starts just below it, button {anchor:?}, menu {menu:?}"
    );
    let width = window_width(browser, cx);
    let left = points(menu.origin.x);
    let expected = expected_menu_left(points(anchor.center().x), width);
    assert!(
        (left - expected).abs() < 0.5,
        "{name}: the menu opened by {button} lines up under it at {expected}, button {anchor:?}, menu {menu:?}"
    );
    assert!(
        left + points(menu.size.width) <= width - space::M + 0.5,
        "{name}: the menu opened by {button} stays inside the window, menu {menu:?}"
    );
}

type AnchorLayout = (
    &'static str,
    &'static [(&'static str, &'static str)],
    bool,
    [&'static str; 2],
);

const ANCHOR_LAYOUTS: &[AnchorLayout] = &[
    ("toolbar", &[], false, ["toolbar-back", "toolbar-forward"]),
    (
        "address in a docked left sidebar",
        &[("addressBar", "sidebar")],
        false,
        ["arc-back", "arc-forward"],
    ),
    (
        "address in a docked right sidebar",
        &[("addressBar", "sidebar"), ("sidebarSide", "right")],
        false,
        ["arc-back", "arc-forward"],
    ),
    (
        "address in a floating sidebar",
        &[("addressBar", "sidebar")],
        true,
        ["arc-back", "arc-forward"],
    ),
    (
        "address in a sidebar with the bookmarks bar",
        &[("addressBar", "sidebar"), ("bookmarksBar", "always")],
        false,
        ["arc-back", "arc-forward"],
    ),
    (
        "toolbar with the bookmarks bar",
        &[("bookmarksBar", "always")],
        false,
        ["toolbar-back", "toolbar-forward"],
    ),
];

#[gpui::test]
fn the_history_menu_hangs_under_the_button_that_opened_it_in_every_layout(cx: &mut TestAppContext) {
    for (name, layout, floating, buttons) in ANCHOR_LAYOUTS {
        for &button in buttons {
            let browser = with_history_both_ways(cx, layout);
            if *floating {
                float_the_sidebar(&browser, cx);
            }
            if layout.contains(&("bookmarksBar", "always")) {
                let toolbar = browser.view(cx, |view| view.layout.map(|layout| layout.toolbar));
                assert!(
                    toolbar.is_some_and(|toolbar| toolbar > 0.0),
                    "{name}: the bookmarks bar gives the window a toolbar row, toolbar {toolbar:?}"
                );
            }
            right_click(&browser, cx, button);
            assert_menu_hangs_under(&browser, cx, name, button);
        }
    }
}

#[gpui::test]
fn the_history_menu_moves_in_to_stay_inside_the_window(cx: &mut TestAppContext) {
    for button in ["arc-back", "arc-forward"] {
        let browser =
            with_history_both_ways(cx, &[("addressBar", "sidebar"), ("sidebarSide", "right")]);
        let visual = browser.visual(cx);
        visual.simulate_resize(gpui::size(gpui::px(900.0), gpui::px(600.0)));
        visual.run_until_parked();
        browser.redraw(cx);
        let width = window_width(&browser, cx);
        let at = browser.drawn(cx, button);
        let want = under_button(crate::scale::points(at.center().x));
        assert!(
            want > width - HISTORY_MENU_WIDTH - space::M,
            "{button} sits close enough to the edge that its menu has to move in, want {want}, width {width}"
        );
        right_click(&browser, cx, button);
        assert_menu_hangs_under(&browser, cx, "near the window's edge", button);
        let menu = browser.drawn(cx, "history-menu");
        let right = crate::scale::points(menu.origin.x + menu.size.width);
        assert!(
            (right - (width - space::M)).abs() < 0.5,
            "{button}: the menu's right edge sits a margin inside the window, menu {menu:?}, width {width}"
        );
    }
}

#[gpui::test]
fn the_history_menu_holds_a_floating_sidebar_and_closes_when_it_moves(cx: &mut TestAppContext) {
    let browser = with_history_both_ways(cx, &[("addressBar", "sidebar")]);
    float_the_sidebar(&browser, cx);
    right_click(&browser, cx, "arc-back");
    assert!(browser.bounds(cx, "history-menu").is_some());
    assert!(
        browser.view(cx, |view| view.peek_holders().history_menu),
        "the open menu holds the floating sidebar out"
    );
    browser.keys(cx, "cmd-s");
    browser.update(cx, |view, _, _| view.snap_dock(1.0));
    browser.redraw(cx);
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "history-menu").is_none(),
        "docking the sidebar moves Back, so its menu closes"
    );
}

#[gpui::test]
fn holding_a_sidebar_history_button_opens_the_menu_under_it(cx: &mut TestAppContext) {
    for button in ["arc-back", "arc-forward"] {
        let browser = with_history_both_ways(cx, &[("addressBar", "sidebar")]);
        long_press(&browser, cx, button);
        assert_menu_hangs_under(&browser, cx, "hold", button);
    }
}

#[gpui::test]
fn a_toolbar_history_menu_stays_open_while_a_floating_sidebar_slides_out(cx: &mut TestAppContext) {
    let browser = with_history_both_ways(cx, &[]);
    browser.keys(cx, "cmd-s");
    browser.update(cx, |view, _, _| view.snap_dock(0.0));
    browser.redraw(cx);
    right_click(&browser, cx, "toolbar-back");
    assert!(browser.bounds(cx, "history-menu").is_some());
    browser.update(cx, |view, window, cx| {
        view.handle(crate::msg::Msg::EdgeHover(true), window, cx);
        view.peek.snap(1.0);
    });
    browser.redraw(cx);
    assert_menu_hangs_under(
        &browser,
        cx,
        "toolbar under a floating sidebar",
        "toolbar-back",
    );
}

#[gpui::test]
fn a_history_menu_opened_mid_slide_follows_the_floating_sidebar_in(cx: &mut TestAppContext) {
    let browser = with_history_both_ways(cx, &[("addressBar", "sidebar")]);
    float_the_sidebar(&browser, cx);
    browser.update(cx, |view, _, _| view.peek.snap(0.6));
    browser.redraw(cx);
    right_click(&browser, cx, "arc-back");
    assert!(browser.bounds(cx, "history-menu").is_some());
    browser.update(cx, |view, _, _| view.peek.snap(1.0));
    browser.redraw(cx);
    assert_menu_hangs_under(&browser, cx, "opened mid-slide", "arc-back");
}

#[gpui::test]
fn a_history_menu_closes_when_the_window_resizes_before_it_draws(cx: &mut TestAppContext) {
    let browser = with_history_both_ways(cx, &[("addressBar", "sidebar")]);
    let back = browser.drawn(cx, "arc-back");
    let points = crate::scale::points;
    let anchor = crate::window::layout::Rect::new(
        points(back.origin.x),
        points(back.origin.y),
        points(back.size.width),
        points(back.size.height),
    );
    let tab = browser.active();
    browser.update(cx, |view, window, cx| {
        view.handle(
            crate::msg::Msg::PaneOverlay(
                crate::window::page_overlays::PaneOverlayMsg::ToggleHistory {
                    tab,
                    direction: crate::window::page_overlays::HistoryDirection::Back,
                    anchor: Some(anchor),
                },
            ),
            window,
            cx,
        )
    });
    let visual = browser.visual(cx);
    visual.simulate_resize(gpui::size(gpui::px(1000.0), gpui::px(640.0)));
    visual.run_until_parked();
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "history-menu").is_none(),
        "the window changed under the menu before it drew, so it closes"
    );
}

fn click_with(browser: &Browser, cx: &mut TestAppContext, selector: &'static str, mods: Modifiers) {
    let at = browser
        .bounds(cx, selector)
        .unwrap_or_else(|| panic!("{selector} is on screen"))
        .center();
    let mut visual = browser.visual(cx);
    visual.simulate_click(at, mods);
    visual.run_until_parked();
}

#[gpui::test]
fn the_primary_modifier_click_on_back_opens_the_page_in_a_new_tab(cx: &mut TestAppContext) {
    for (name, layout, back) in LAYOUTS {
        let browser = with_history(cx, layout);
        let before = browser.state().tabs.len();
        browser.host.take_calls();
        click_with(&browser, cx, back, crate::keybindings::primary_modifiers());
        let backs = browser
            .host
            .take_calls()
            .iter()
            .filter(|call| matches!(call, crate::mock::HostCall::Back(_)))
            .count();
        assert_eq!(backs, 0, "{name}: the current tab stays put");
        assert_eq!(
            browser.state().tabs.len(),
            before + 1,
            "{name}: a new tab opens"
        );
        if !ardia_state::shortcuts::Platform::current().is_mac() {
            click_with(&browser, cx, back, Modifiers::command());
            let backs = browser
                .host
                .take_calls()
                .iter()
                .filter(|call| matches!(call, crate::mock::HostCall::Back(_)))
                .count();
            assert_eq!(backs, 1, "{name}: Super+click is a plain click off the Mac");
            assert_eq!(browser.state().tabs.len(), before + 1, "{name}");
        }
    }
}
