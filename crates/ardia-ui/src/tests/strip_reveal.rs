use ardia_state::model::TabLayout;
use ardia_state::{Action, GroupId, GroupPatch, TabId};
use gpui::{Bounds, Pixels, TestAppContext};

use super::support::{Browser, InWindow, id_selector};
use crate::sidebar::motion_clock;

const FRAME: std::time::Duration = std::time::Duration::from_micros(8_333);

fn settle(browser: &Browser, cx: &mut TestAppContext) {
    if !motion_clock::stepped() {
        motion_clock::step_by_hand();
    }
    for _ in 0..60 {
        motion_clock::advance(FRAME);
        browser.redraw(cx);
    }
}

fn fold(browser: &Browser, cx: &mut TestAppContext, group: &GroupId, collapsed: bool) {
    browser.update_group(
        cx,
        group,
        GroupPatch {
            collapsed: Some(collapsed),
            ..GroupPatch::default()
        },
    );
    settle(browser, cx);
}

fn right(b: Bounds<Pixels>) -> f32 {
    f32::from(b.origin.x) + f32::from(b.size.width)
}

fn in_view(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) -> Result<(), String> {
    let chip = browser
        .bounds(cx, id_selector("strip-tab", tab.as_str()))
        .ok_or("the selected tab is drawn")?;
    let clip = browser
        .bounds(cx, "tab-strip-clip")
        .ok_or("the strip is drawn")?;
    let end = browser
        .bounds(cx, "strip-new-tab")
        .map(|b| f32::from(b.origin.x))
        .filter(|x| *x < right(clip))
        .unwrap_or(right(clip));
    let (left, right_edge) = (f32::from(chip.origin.x), right(chip));
    if left + 0.5 < f32::from(clip.origin.x) || right_edge > end + 0.5 {
        return Err(format!(
            "the selected tab spans {left}..{right_edge}, the strip shows {}..{end}",
            f32::from(clip.origin.x)
        ));
    }
    Ok(())
}

fn crowded(cx: &mut TestAppContext, nested: bool) -> (Browser, Vec<TabId>, GroupId) {
    let browser = Browser::open(cx);
    browser.set_tab_layout(cx, TabLayout::Top);
    let tabs: Vec<TabId> = (0..40)
        .map(|i| browser.new_tab(cx, &format!("https://crowd{i}.test/")))
        .collect();
    browser.group_tabs(cx, tabs[..8].to_vec(), "Work", false);
    let work = browser
        .state()
        .groups
        .values()
        .find(|g| g.name == "Work")
        .map(|g| g.id.clone())
        .expect("the group");
    if nested {
        browser.group_tabs(cx, tabs[2..5].to_vec(), "Inner", false);
    }
    fold(&browser, cx, &work, true);
    browser.activate_tab(cx, &tabs[39]);
    settle(&browser, cx);
    (browser, tabs, work)
}

#[gpui::test]
fn opening_and_closing_a_group_keeps_the_selected_tab_in_view_on_a_crowded_top_strip(
    cx: &mut TestAppContext,
) {
    for nested in [false, true] {
        let (browser, tabs, work) = crowded(cx, nested);
        let active = &tabs[39];
        in_view(&browser, cx, active).unwrap_or_else(|e| panic!("nested={nested} before: {e}"));
        fold(&browser, cx, &work, false);
        in_view(&browser, cx, active)
            .unwrap_or_else(|e| panic!("nested={nested} after the group opens: {e}"));
        fold(&browser, cx, &work, true);
        in_view(&browser, cx, active)
            .unwrap_or_else(|e| panic!("nested={nested} after the group closes: {e}"));
    }
}

#[gpui::test]
fn opening_a_wide_group_reveals_the_selected_member_not_the_group_start(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.set_tab_layout(cx, TabLayout::Top);
    let tabs: Vec<TabId> = (0..40)
        .map(|i| browser.new_tab(cx, &format!("https://wide{i}.test/")))
        .collect();
    browser.group_tabs(cx, tabs[10..34].to_vec(), "Wide", false);
    let wide = browser
        .state()
        .groups
        .values()
        .find(|g| g.name == "Wide")
        .map(|g| g.id.clone())
        .expect("the group");
    fold(&browser, cx, &wide, true);
    browser.activate_tab(cx, &tabs[33]);
    settle(&browser, cx);
    fold(&browser, cx, &wide, false);
    in_view(&browser, cx, &tabs[33]).unwrap_or_else(|e| panic!("after the wide group opens: {e}"));
}

#[gpui::test]
fn auto_hidden_top_strip_reveals_above_toolbar_and_sidebar_location_moves_tabs(
    cx: &mut TestAppContext,
) {
    use ardia_state::model::SidebarSide;
    use ardia_state::settings::SettingsPatch;
    use gpui::{Modifiers, point, px};
    use std::time::Instant;

    let browser = Browser::open(cx);
    let tab = browser.active();
    browser.host.set_native_views(
        tab,
        Some(ardia_engine::NativeViewHandle(
            0x4200_0200 as *mut std::ffi::c_void,
        )),
        None,
    );
    browser.set_tab_layout(cx, TabLayout::Top);
    browser.patch(
        cx,
        SettingsPatch::new()
            .set("autoHideTabs", true)
            .set("pageFrameZeroWhenTabsHidden", true),
    );
    land_the_hidden_strip(&browser, cx);
    assert!(browser.bounds(cx, "strip-peek-edge").is_some());
    assert!(browser.bounds(cx, "strip-peek").is_none());
    let toolbar = browser.drawn(cx, "toolbar");
    let page = browser.drawn(cx, "page");

    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(point(px(200.0), px(2.0)), None, Modifiers::none());
    crate::sidebar::tab_strip::with_peek(&browser.window, |peek| {
        assert!(
            peek.out,
            "hovering the top edge opens the auto-hidden strip"
        );
        peek.moved_at = Some(Instant::now() - crate::sidebar::tab_strip::PEEK_IN);
    });
    browser.redraw(cx);

    let card_top = px(ardia_theme::layout::tab_strip::CARD_TOP);
    let peek = browser.drawn(cx, "strip-peek");
    assert_eq!(
        (peek.top(), peek.bottom()),
        (px(0.0), card_top),
        "the peek uncovers the whole strip band above the card"
    );
    assert_eq!(browser.drawn(cx, "tab-strip").origin.y, px(0.0));
    let slid = browser.drawn(cx, "toolbar");
    assert_eq!(
        (slid.top(), slid.size),
        (card_top, toolbar.size),
        "the toolbar slides down to uncover the strip, as when the strip is shown"
    );
    assert_eq!(
        browser.drawn(cx, "page"),
        page,
        "the page holds still under the peeked toolbar instead of resizing"
    );
    let over_page = point(page.left() + px(40.0), slid.bottom() - px(2.0));
    assert!(over_page.y > page.top());
    cx.in_window(browser.handle.into(), |_, window, _| {
        let scene = window.rendered_scene().flatten_groups();
        let at = over_page.scale(window.scale_factor());
        let slid_scaled = slid.scale(window.scale_factor());
        let top_quad = scene
            .quads
            .iter()
            .filter(|q| q.bounds.contains(&at) && q.content_mask.bounds.contains(&at))
            .max_by_key(|q| q.order)
            .expect("a quad where the toolbar covers the page");
        assert!(
            top_quad.bounds.origin.y >= slid_scaled.origin.y - gpui::ScaledPixels(1.0),
            "the slid toolbar paints over the top of the page, found {top_quad:?}"
        );
    });
    assert!(
        cx.hit_test_native_view(browser.handle.into(), over_page)
            .is_none(),
        "the page under the peeked toolbar does not take the click"
    );
    let card_fill = browser.view(cx, |view| view.look().p.card);
    let under_page = point(page.left() + px(40.0), slid.bottom() + px(40.0));
    cx.in_window(browser.handle.into(), |_, window, _| {
        let scene = window.rendered_scene().flatten_groups();
        let at = under_page.scale(window.scale_factor());
        assert!(
            scene.quads.iter().any(|q| {
                q.bounds.contains(&at)
                    && q.content_mask.bounds.contains(&at)
                    && q.background.as_solid() == Some(card_fill)
            }),
            "the page keeps its card fill beneath it while the toolbar is peeked over it"
        );
    });
    crate::sidebar::tab_strip::reset_peek(&browser.window);
    browser
        .visual(cx)
        .simulate_mouse_move(point(px(400.0), px(300.0)), None, Modifiers::none());
    browser.redraw(cx);
    assert!(browser.bounds(cx, "strip-peek").is_none());
    assert_eq!(browser.drawn(cx, "toolbar"), toolbar);
    assert!(
        cx.hit_test_native_view(browser.handle.into(), over_page)
            .is_some(),
        "with the strip closed the page takes the click there"
    );

    browser.patch(
        cx,
        SettingsPatch::new()
            .set("autoHideTabs", false)
            .set("tabLayout", TabLayout::Sidebar)
            .set("sidebarSide", SidebarSide::Right),
    );
    let state = browser.state();
    assert_eq!(
        state.tab_layout(browser.window.as_str()),
        TabLayout::Sidebar
    );
    assert_eq!(
        state.sidebar_side(browser.window.as_str()),
        SidebarSide::Right
    );
    assert!(browser.bounds(cx, "strip-peek").is_none());
}

fn land_the_hidden_strip(browser: &Browser, cx: &mut TestAppContext) {
    browser.update(cx, |view, _, _| view.snap_dock(0.0));
    browser.redraw(cx);
}

#[gpui::test]
fn hovering_the_top_left_corner_reveals_the_hidden_strip_beside_no_traffic_lights(
    cx: &mut TestAppContext,
) {
    use ardia_state::settings::SettingsPatch;
    use ardia_state::shortcuts::Platform;
    use gpui::Modifiers;

    for platform in [Platform::Mac, Platform::Windows, Platform::Linux] {
        let _drawn = super::support::DrawnPlatform::on(cx, platform);
        let browser = Browser::open(cx);
        browser.set_tab_layout(cx, TabLayout::Top);
        browser.patch(cx, SettingsPatch::new().set("autoHideTabs", true));
        land_the_hidden_strip(&browser, cx);
        assert!(browser.bounds(cx, "strip-peek").is_none());
        let band = browser.drawn(cx, "strip-peek-edge");
        let band_left = crate::scale::points(band.left());
        browser.visual(cx).simulate_mouse_move(
            gpui::point(crate::scale::px(20.0), crate::scale::px(1.0)),
            None,
            Modifiers::none(),
        );
        let out = crate::sidebar::tab_strip::with_peek(&browser.window, |peek| peek.out);
        if platform == Platform::Mac {
            assert!(
                band_left >= crate::sidebar::strip_layout::TRAFFIC_LIGHTS_WIDTH,
                "the band clears the native traffic lights, starts at {band_left}"
            );
            assert!(!out, "the traffic-light corner leaves the strip hidden");
        } else {
            assert_eq!(band_left, 0.0, "{platform:?}: the band spans the top left");
            assert!(
                out,
                "{platform:?}: hovering the top-left corner opens the peek"
            );
        }
        crate::sidebar::tab_strip::reset_peek(&browser.window);
    }
}

fn auto_hidden_top_strip_with_open_peek(cx: &mut TestAppContext) -> Browser {
    use ardia_state::settings::SettingsPatch;
    use gpui::{Modifiers, point, px};

    let browser = Browser::open(cx);
    browser.set_tab_layout(cx, TabLayout::Top);
    browser.patch(cx, SettingsPatch::new().set("autoHideTabs", true));
    land_the_hidden_strip(&browser, cx);
    browser
        .visual(cx)
        .simulate_mouse_move(point(px(200.0), px(2.0)), None, Modifiers::none());
    crate::sidebar::tab_strip::with_peek(&browser.window, |peek| {
        assert!(
            peek.out,
            "hovering the top edge opens the auto-hidden strip"
        );
        peek.moved_at = Some(std::time::Instant::now() - crate::sidebar::tab_strip::PEEK_IN);
    });
    browser.redraw(cx);
    assert!(browser.bounds(cx, "strip-peek").is_some());
    browser
}

#[gpui::test]
fn leaving_the_window_through_the_top_edge_starts_closing_the_peeked_strip(
    cx: &mut TestAppContext,
) {
    use gpui::{point, px};

    let browser = auto_hidden_top_strip_with_open_peek(cx);
    browser.visual(cx).simulate_event(gpui::MouseExitEvent {
        position: point(px(200.0), px(-4.0)),
        ..Default::default()
    });
    crate::sidebar::tab_strip::with_peek(&browser.window, |peek| {
        assert!(
            peek.leave_at.is_some(),
            "leaving the window through the top edge starts the strip's close delay"
        );
        peek.leave_at =
            Some(std::time::Instant::now() - crate::sidebar::tab_strip::PEEK_CLOSE_DEBOUNCE);
    });
    browser.redraw(cx);
    crate::sidebar::tab_strip::with_peek(&browser.window, |peek| {
        assert!(!peek.out, "the strip closes once the delay passes");
    });
}

#[gpui::test]
fn page_full_screen_closes_a_peeked_strip_instead_of_bringing_it_back(cx: &mut TestAppContext) {
    use ardia_state::PageUpdate;
    use gpui::{Modifiers, point, px};

    let browser = auto_hidden_top_strip_with_open_peek(cx);
    let tab = browser.active();
    let full = |on: bool| Action::UpdatePage {
        tab: tab.clone(),
        update: PageUpdate {
            fullscreen: Some(on),
            ..PageUpdate::default()
        },
    };
    browser.act(cx, full(true));
    browser.redraw(cx);
    assert!(browser.bounds(cx, "strip-peek").is_none());
    browser
        .visual(cx)
        .simulate_mouse_move(point(px(400.0), px(300.0)), None, Modifiers::none());
    browser.act(cx, full(false));
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "strip-peek").is_none(),
        "leaving page full screen brings back a strip the pointer is nowhere near"
    );
    crate::sidebar::tab_strip::with_peek(&browser.window, |peek| assert!(!peek.out));
}

#[gpui::test]
fn showing_tabs_from_a_peeked_strip_lands_the_strip_at_once_instead_of_popping_the_card(
    cx: &mut TestAppContext,
) {
    use ardia_state::settings::SettingsPatch;

    let browser = auto_hidden_top_strip_with_open_peek(cx);
    browser.patch(cx, SettingsPatch::new().set("autoHideTabs", false));
    let (dock, running) = browser.update(cx, |view, _, _| {
        let now = crate::sidebar::motion_clock::now();
        (view.dock.value(now), view.dock.running(now))
    });
    assert_eq!((dock, running), (1.0, false));
    browser.redraw(cx);
    assert!(browser.bounds(cx, "strip-peek").is_none());
    let strip = browser.drawn(cx, "tab-strip");
    assert_eq!(strip.origin.y, gpui::px(0.0));
}

#[gpui::test]
fn reduce_motion_shows_the_peeked_strip_in_place_without_sliding(cx: &mut TestAppContext) {
    use ardia_state::settings::SettingsPatch;
    use gpui::{Modifiers, point, px};

    cx.update(|cx| cx.set_reduce_motion(true));
    let browser = Browser::open(cx);
    browser.set_tab_layout(cx, TabLayout::Top);
    browser.patch(cx, SettingsPatch::new().set("autoHideTabs", true));
    land_the_hidden_strip(&browser, cx);
    browser
        .visual(cx)
        .simulate_mouse_move(point(px(200.0), px(2.0)), None, Modifiers::none());
    browser.redraw(cx);
    let peek = browser.drawn(cx, "strip-peek");
    assert_eq!(
        (peek.top(), peek.bottom()),
        (px(0.0), px(ardia_theme::layout::tab_strip::CARD_TOP))
    );
}

#[gpui::test]
fn a_drag_moving_over_a_closing_strip_does_not_reopen_it(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton};

    let browser = auto_hidden_top_strip_with_open_peek(cx);
    let panel = browser.drawn(cx, "strip-peek");
    let leaving = std::time::Instant::now();
    crate::sidebar::tab_strip::with_peek(&browser.window, |peek| peek.leave(leaving));
    browser.visual(cx).simulate_mouse_move(
        panel.center(),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    crate::sidebar::tab_strip::with_peek(&browser.window, |peek| {
        assert_eq!(
            peek.leave_at,
            Some(leaving),
            "a move with a button held over the strip keeps its close delay running"
        );
    });
}

#[gpui::test]
fn the_window_controls_and_the_toolbar_keep_the_peeked_strip_open_until_the_page(
    cx: &mut TestAppContext,
) {
    use gpui::{Modifiers, point, px};

    let browser = auto_hidden_top_strip_with_open_peek(cx);
    let toolbar = browser.drawn(cx, "toolbar");
    let width = browser.update(cx, |_, window, _| window.viewport_size().width);
    let mut visual = browser.visual(cx);
    for (spot, at) in [
        ("the window controls", point(px(20.0), px(20.0))),
        (
            "the margin beside the tabs",
            point(width - px(2.0), px(20.0)),
        ),
        ("the slid toolbar", toolbar.center()),
    ] {
        visual.simulate_mouse_move(at, None, Modifiers::none());
        crate::sidebar::tab_strip::with_peek(&browser.window, |peek| {
            assert!(
                peek.out && peek.leave_at.is_none(),
                "the pointer on {spot} keeps the strip open"
            );
        });
    }
    visual.simulate_mouse_move(
        point(toolbar.center().x, toolbar.bottom() + px(24.0)),
        None,
        Modifiers::none(),
    );
    crate::sidebar::tab_strip::with_peek(&browser.window, |peek| {
        assert!(
            peek.leave_at.is_some(),
            "moving down onto the page starts the strip's close delay"
        );
    });
}

#[gpui::test]
fn a_pointer_resting_on_the_top_edge_keeps_the_strip_open_after_it_slides_over(
    cx: &mut TestAppContext,
) {
    let browser = auto_hidden_top_strip_with_open_peek(cx);
    let half = crate::sidebar::tab_strip::PEEK_IN / 2;
    crate::sidebar::tab_strip::with_peek(&browser.window, |peek| {
        peek.leave_at = None;
        peek.moved_at = Some(std::time::Instant::now() - half);
    });
    browser.redraw(cx);
    browser.redraw(cx);
    crate::sidebar::tab_strip::with_peek(&browser.window, |peek| {
        peek.moved_at = Some(std::time::Instant::now() - crate::sidebar::tab_strip::PEEK_IN);
    });
    browser.redraw(cx);
    browser.redraw(cx);
    crate::sidebar::tab_strip::with_peek(&browser.window, |peek| {
        assert!(peek.out);
        assert!(
            peek.leave_at.is_none(),
            "a pointer still on the top edge keeps the strip open once it has slid over"
        );
    });
}

#[gpui::test]
fn a_drag_inside_the_open_strip_keeps_it_open_until_the_drag_leaves_it(cx: &mut TestAppContext) {
    use gpui::{InputEvent as _, Modifiers, MouseButton, point, px};

    let browser = auto_hidden_top_strip_with_open_peek(cx);
    let tab = browser.active();
    let start = browser
        .drawn(cx, id_selector("strip-tab", tab.as_str()))
        .center();
    cx.executor().advance_clock(super::support::CLICK_REACH);
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(start, None, Modifiers::none());
    visual.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    let dragging = cx.in_window(browser.handle.into(), |_, window, cx| {
        for step in 1..=6 {
            window.dispatch_event(
                gpui::MouseMoveEvent {
                    position: start + point(px(6.0 * step as f32), px(0.0)),
                    pressed_button: Some(MouseButton::Left),
                    modifiers: Modifiers::none(),
                }
                .to_platform_input(),
                cx,
            );
        }
        cx.has_active_drag()
    });
    assert!(dragging, "pulling a strip tab starts a drag");
    browser.redraw(cx);
    browser.redraw(cx);
    crate::sidebar::tab_strip::with_peek(&browser.window, |peek| {
        assert!(peek.out);
        assert!(
            peek.leave_at.is_none(),
            "a drag inside the open strip keeps it open"
        );
    });
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.dispatch_event(
            gpui::MouseMoveEvent {
                position: point(px(400.0), px(300.0)),
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::none(),
            }
            .to_platform_input(),
            cx,
        );
    });
    crate::sidebar::tab_strip::with_peek(&browser.window, |peek| {
        assert!(
            peek.leave_at.is_some(),
            "a drag that leaves the strip starts its close delay"
        );
    });
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.dispatch_event(
            gpui::MouseMoveEvent {
                position: start,
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::none(),
            }
            .to_platform_input(),
            cx,
        );
    });
    crate::sidebar::tab_strip::with_peek(&browser.window, |peek| {
        assert!(
            peek.leave_at.is_none(),
            "a drag that comes back before the delay ends keeps the strip open"
        );
        peek.tick(std::time::Instant::now() + crate::sidebar::tab_strip::PEEK_CLOSE_DEBOUNCE * 2);
        assert!(peek.out, "the strip stays open under the returned drag");
    });
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.dispatch_event(
            gpui::MouseUpEvent {
                position: point(px(400.0), px(300.0)),
                button: MouseButton::Left,
                modifiers: Modifiers::none(),
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
    });
    crate::sidebar::tab_strip::with_peek(&browser.window, |peek| {
        assert!(
            peek.leave_at.is_some(),
            "releasing the drag outside the strip starts its close delay"
        );
        peek.tick(std::time::Instant::now() + crate::sidebar::tab_strip::PEEK_CLOSE_DEBOUNCE * 2);
        assert!(
            !peek.out,
            "the strip closes once the delay after the release passes"
        );
    });
}

#[gpui::test]
fn a_drag_out_of_the_window_past_the_top_right_edge_starts_closing_the_strip(
    cx: &mut TestAppContext,
) {
    use gpui::{InputEvent as _, Modifiers, MouseButton, point, px};

    let browser = auto_hidden_top_strip_with_open_peek(cx);
    let width = browser.update(cx, |_, window, _| window.viewport_size().width);
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.dispatch_event(
            gpui::MouseMoveEvent {
                position: point(width + px(20.0), px(2.0)),
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::none(),
            }
            .to_platform_input(),
            cx,
        );
    });
    crate::sidebar::tab_strip::with_peek(&browser.window, |peek| {
        assert!(
            peek.leave_at.is_some(),
            "a drag past the window's top-right corner is off the top edge and starts the close delay"
        );
    });
}

#[gpui::test]
fn typing_over_the_strip_then_moving_onto_the_page_starts_closing_it(cx: &mut TestAppContext) {
    use gpui::{Modifiers, point, px};

    let browser = auto_hidden_top_strip_with_open_peek(cx);
    let panel = browser.drawn(cx, "strip-peek");
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(panel.center(), None, Modifiers::none());
    visual.simulate_keystrokes("x");
    browser.redraw(cx);
    crate::sidebar::tab_strip::with_peek(&browser.window, |peek| {
        assert!(peek.out);
        assert!(
            peek.leave_at.is_none(),
            "typing over the strip keeps it open"
        );
    });
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(point(px(400.0), px(300.0)), None, Modifiers::none());
    crate::sidebar::tab_strip::with_peek(&browser.window, |peek| {
        assert!(
            peek.leave_at.is_some(),
            "moving from the strip onto the page after typing starts its close delay"
        );
    });
}
