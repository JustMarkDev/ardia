use ardia_engine::{DevToolsLayout, Rect as EngineRect};
use ardia_state::docks::{DockEdge, DockOp};
use ardia_state::model::TabLayout;
use ardia_state::{Action, ProfileId, TabId};
use gpui::{AppContext as _, Modifiers, TestAppContext, VisualTestContext, point, px};
use serde_json::json;

use super::support::{Browser, SteppedClock, handle_of};

type Patch = ardia_state::settings::SettingsPatch;

fn with_work_profile(cx: &mut TestAppContext) -> (Browser, ProfileId, ProfileId) {
    let browser = Browser::open(cx);
    let home = browser
        .state()
        .window(browser.window.as_str())
        .expect("window")
        .profile_id
        .clone();
    browser.new_tab(cx, "https://home.test/");
    browser.act(
        cx,
        Action::CreateProfile {
            name: "Work".into(),
            color: Some(ardia_theme::ProfileColor::Green),
            icon: None,
        },
    );
    let work = browser
        .state()
        .profile_order
        .iter()
        .find(|p| **p != home)
        .cloned()
        .expect("the work profile");
    browser.redraw(cx);
    browser.settle_rows(cx);
    (browser, home, work)
}

fn end_input_hold(browser: &Browser, cx: &mut TestAppContext) {
    browser
        .handle
        .update(cx, |_, window, _| window.end_interactive_motion())
        .expect("open");
}

fn holds_interactive_motion(browser: &Browser, cx: &mut TestAppContext) -> bool {
    browser
        .handle
        .update(cx, |_, window, _| window.holds_interactive_motion())
        .expect("open")
}

#[gpui::test]
fn a_profile_switch_from_the_keyboard_slides_on_interactive_frames(cx: &mut TestAppContext) {
    let (browser, _, work) = with_work_profile(cx);
    end_input_hold(&browser, cx);
    browser.act(
        cx,
        Action::SwitchProfile {
            window: browser.window.clone(),
            profile: work,
        },
    );
    browser.redraw(cx);
    assert!(
        holds_interactive_motion(&browser, cx),
        "the profile slide and the sidebar page it follows draw past the power caps"
    );
}

#[gpui::test]
fn a_released_partial_sidebar_swipe_settles_on_interactive_frames(cx: &mut TestAppContext) {
    let (browser, home, _) = with_work_profile(cx);
    let at = browser.bounds(cx, "sidebar").expect("the sidebar").center();
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    let swipe = |dx: f32, phase, step: u64| gpui::ScrollEvent {
        position: at,
        delta: gpui::ScrollDelta::Pixels(point(px(dx), px(0.))),
        gesture_phase: phase,
        modifiers: Modifiers::none(),
        timestamp: Some(std::time::Duration::from_millis(200 * step)),
        ..gpui::ScrollEvent::default()
    };
    visual.simulate_mouse_move(at, None, Modifiers::none());
    visual.simulate_event(swipe(0.0, gpui::ScrollPhase::Began, 1));
    for step in 2..5 {
        visual.simulate_event(swipe(-20.0, gpui::ScrollPhase::Changed, step));
    }
    visual.simulate_event(swipe(0.0, gpui::ScrollPhase::Ended, 5));
    visual.run_until_parked();
    assert_eq!(
        browser
            .state()
            .window(browser.window.as_str())
            .expect("window")
            .profile_id,
        home,
        "a slow partial swipe springs back to the page it started on"
    );
    let window = browser.window.as_str().to_owned();
    assert!(
        crate::sidebar::pager::with_pager(&window, |pager| pager.animating()),
        "the released swipe springs back"
    );
    end_input_hold(&browser, cx);
    browser.redraw(cx);
    assert!(
        holds_interactive_motion(&browser, cx),
        "the pager's spring after a released swipe draws past the power caps"
    );
}

#[gpui::test]
fn dock_slide_resizes_the_native_page_with_the_card(cx: &mut TestAppContext) {
    use crate::sidebar::motion_clock;
    use ardia_state::model::SidebarSide;
    use std::time::Duration;

    let _clock = SteppedClock::start();
    for side in [SidebarSide::Left, SidebarSide::Right] {
        let browser = Browser::open(cx);
        browser.act(
            cx,
            Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new().set("sidebarSide", side),
                from_sync: false,
            },
        );
        browser.host.set_native_views(
            browser.active(),
            Some(ardia_engine::NativeViewHandle(
                0x4400_0100 as *mut std::ffi::c_void,
            )),
            None,
        );
        let render = |cx: &mut TestAppContext| {
            browser.redraw(cx);
            browser
                .handle
                .update(cx, |_, window, _| {
                    let scene = window.rendered_scene().flatten_groups();
                    let page = scene.attached_native_views().next().expect("native page");
                    (
                        page.layout_size.width.0,
                        page.bounds
                            .intersect(&page.content_mask.bounds)
                            .size
                            .width
                            .0,
                    )
                })
                .expect("open")
        };
        let toggle = |cx: &mut TestAppContext| {
            browser.act(
                cx,
                Action::ToggleSidebar {
                    window: browser.window.clone(),
                },
            );
        };
        let docked = render(cx);
        assert_eq!(docked.0, docked.1);
        toggle(cx);
        assert_eq!(render(cx), docked);
        let mut last_width = docked.0;
        for _ in 0..3 {
            motion_clock::advance(Duration::from_millis(28));
            let (width, visible) = render(cx);
            assert_eq!(
                width, visible,
                "the undocking page isn't resized with the card"
            );
            assert!(
                width > last_width,
                "the undocking page didn't grow with the card"
            );
            last_width = width;
        }
        let page = browser.bounds(cx, "page").expect("page clip");
        let (covered, exposed) = if side == SidebarSide::Left {
            (page.left() - px(5.0), page.left() + px(5.0))
        } else {
            (page.right() + px(5.0), page.right() - px(5.0))
        };
        assert!(
            cx.hit_test_native_view(browser.handle.into(), point(covered, page.center().y))
                .is_none()
        );
        assert!(
            cx.hit_test_native_view(browser.handle.into(), point(exposed, page.center().y))
                .is_some()
        );
        let corner = if side == SidebarSide::Left {
            page.left() + px(1.0)
        } else {
            page.right() - px(1.0)
        };
        assert!(
            cx.hit_test_native_view(
                browser.handle.into(),
                point(corner, page.bottom() - px(1.0))
            )
            .is_none()
        );
        toggle(cx);
        assert_eq!(render(cx), (last_width, last_width));
        for _ in 0..3 {
            motion_clock::advance(Duration::from_millis(30));
            let (width, visible) = render(cx);
            assert_eq!(
                width, visible,
                "the docking page isn't resized with the card"
            );
            assert!(
                width < last_width,
                "the docking page didn't shrink with the sidebar"
            );
            last_width = width;
        }
        motion_clock::advance(Duration::from_millis(200));
        assert_eq!(render(cx), docked);
        toggle(cx);
        motion_clock::advance(Duration::from_millis(200));
        let expanded = render(cx);
        assert_eq!(expanded.0, expanded.1);
        assert!(expanded.0 > last_width);
        browser
            .handle
            .update(cx, |_, window, _| window.remove_window())
            .expect("open");
    }
}

#[gpui::test]
fn dock_slide_holds_a_slow_page_at_one_width_and_resizes_it_once_at_the_end(
    cx: &mut TestAppContext,
) {
    use super::usage_sharing::{Sharing, sharing_on};
    use crate::sidebar::motion_clock;
    use std::time::Duration;

    let sharing = sharing_on("dock-slide-held-page");
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    browser.host.set_native_views(
        browser.active(),
        Some(ardia_engine::NativeViewHandle(
            0x4400_0200 as *mut std::ffi::c_void,
        )),
        None,
    );
    let render = |cx: &mut TestAppContext| {
        browser.redraw(cx);
        browser
            .handle
            .update(cx, |_, window, _| {
                let scene = window.rendered_scene().flatten_groups();
                let page = scene.attached_native_views().next().expect("native page");
                (
                    page.layout_size.width.0,
                    page.bounds
                        .intersect(&page.content_mask.bounds)
                        .size
                        .width
                        .0,
                )
            })
            .expect("open")
    };
    let slide = |cx: &mut TestAppContext| {
        browser.act(
            cx,
            Action::ToggleSidebar {
                window: browser.window.clone(),
            },
        );
        let mut frames = vec![render(cx)];
        for _ in 0..8 {
            motion_clock::advance(Duration::from_millis(30));
            frames.push(render(cx));
        }
        frames
    };
    let widths = |frames: &[(f32, f32)]| {
        let mut widths: Vec<f32> = frames.iter().map(|frame| frame.0).collect();
        widths.dedup();
        widths
    };

    browser
        .host
        .set_resize_ack_latency(browser.active(), Some(Duration::from_millis(40)));
    let docked = render(cx);
    assert_eq!(docked.0, docked.1);
    let out = slide(cx);
    assert!(
        widths(&out).len() >= 5,
        "a page that lays out fast isn't resized on every frame: {out:?}"
    );
    assert!(
        out.iter().all(|(width, visible)| width == visible),
        "{out:?}"
    );
    let expanded = *out.last().expect("frames");
    assert!(expanded.0 > docked.0);
    let back = slide(cx);
    assert!(
        widths(&back).len() >= 5,
        "a page that lays out fast isn't resized on every frame: {back:?}"
    );
    assert_eq!(*back.last().expect("frames"), docked);
    let counts = sharing.taken();
    assert_eq!(Sharing::count_of(&counts, "sidebar_slides"), 2);
    assert_eq!(
        Sharing::count_of(&counts, "sidebar_slides_held_page_width"),
        0
    );
    let timings = sharing.timings_taken();
    assert_eq!(
        Sharing::count_of(&timings, "sidebar_slide_page_resize_ack_n"),
        2
    );
    assert_eq!(
        Sharing::count_of(&timings, "sidebar_slide_page_resize_ack_max"),
        40
    );

    browser
        .host
        .set_resize_ack_latency(browser.active(), Some(Duration::from_millis(450)));
    let out = slide(cx);
    assert_eq!(
        widths(&out),
        vec![expanded.0],
        "a page that lays out slowly is resized more than once as the sidebar leaves"
    );
    assert!(
        out[..6].iter().all(|(width, visible)| visible < width),
        "the held page isn't clipped to the card: {out:?}"
    );
    assert_eq!(*out.last().expect("frames"), expanded);
    let back = slide(cx);
    assert_eq!(
        widths(&back),
        vec![expanded.0, docked.0],
        "a page that lays out slowly isn't held until the sidebar lands"
    );
    assert!(
        back[..7].iter().all(|(width, _)| *width == expanded.0),
        "{back:?}"
    );
    assert_eq!(*back.last().expect("frames"), docked);
    let counts = sharing.taken();
    assert_eq!(Sharing::count_of(&counts, "sidebar_slides"), 2);
    assert_eq!(
        Sharing::count_of(&counts, "sidebar_slides_held_page_width"),
        2
    );
    let timings = sharing.timings_taken();
    assert_eq!(
        Sharing::count_of(&timings, "sidebar_slide_page_resize_ack_n"),
        2
    );
    assert_eq!(
        Sharing::count_of(&timings, "sidebar_slide_page_resize_ack_max"),
        450
    );
    browser
        .handle
        .update(cx, |_, window, _| window.remove_window())
        .expect("open");
}

#[gpui::test]
fn dock_slide_resizes_split_viewports_with_the_card_and_follows_live_window_resize(
    cx: &mut TestAppContext,
) {
    use crate::sidebar::motion_clock;
    use ardia_state::model::Orientation;
    use std::time::Duration;

    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let first = browser.active();
    let second = browser.new_tab(cx, "https://second.test/");
    for (i, tab) in [first.clone(), second.clone()].into_iter().enumerate() {
        browser.host.set_native_views(
            tab,
            Some(ardia_engine::NativeViewHandle(
                (0x4400_0300 + i * 32) as *mut std::ffi::c_void,
            )),
            None,
        );
    }
    browser.act(
        cx,
        Action::SplitTabs {
            tabs: vec![first, second],
            orientation: Orientation::Horizontal,
        },
    );
    let visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_resize(gpui::size(px(1150.0), px(820.0)));
    visual.simulate_scale_factor_change(1.5);
    let widths = |cx: &mut TestAppContext| {
        browser.redraw(cx);
        let pages = browser
            .handle
            .update(cx, |_, window, _| {
                let scene = window.rendered_scene().flatten_groups();
                scene
                    .attached_native_views()
                    .map(|page| page.layout_size.width.0)
                    .collect::<Vec<_>>()
            })
            .expect("open");
        assert_eq!(pages.len(), 2, "a split pane went missing");
        assert!(
            pages.iter().all(|width| width.is_finite() && *width > 0.0),
            "a split pane lost its width: {pages:?}"
        );
        pages
    };
    let toggle = |cx: &mut TestAppContext| {
        browser.act(
            cx,
            Action::ToggleSidebar {
                window: browser.window.clone(),
            },
        );
    };
    let docked = widths(cx);
    let all =
        |a: &[f32], b: &[f32], f: fn(f32, f32) -> bool| a.iter().zip(b).all(|(x, y)| f(*x, *y));
    toggle(cx);
    motion_clock::advance(Duration::from_millis(55));
    let growing = widths(cx);
    assert!(
        all(&growing, &docked, |x, y| x > y),
        "undocking split panes aren't resized with the card"
    );
    visual.simulate_resize(gpui::size(px(1030.0), px(730.0)));
    let resized = widths(cx);
    assert!(all(&resized, &growing, |x, y| x < y));
    motion_clock::advance(Duration::from_millis(55));
    let later = widths(cx);
    assert!(all(&later, &resized, |x, y| x > y));
    motion_clock::advance(Duration::from_millis(150));
    let expanded = widths(cx);
    motion_clock::advance(Duration::from_millis(50));
    assert_eq!(widths(cx), expanded);
    toggle(cx);
    motion_clock::advance(Duration::from_millis(55));
    let docking = widths(cx);
    assert!(
        all(&docking, &expanded, |x, y| x < y),
        "docking split panes aren't resized with the card"
    );
    motion_clock::advance(Duration::from_millis(200));
    assert!(all(&widths(cx), &docking, |x, y| x < y));
}

#[gpui::test]
fn dock_slide_rechecks_the_hold_when_the_shown_tab_changes_or_the_slide_turns_back(
    cx: &mut TestAppContext,
) {
    use super::usage_sharing::{Sharing, sharing_on};
    use crate::sidebar::motion_clock;
    use std::time::Duration;

    let sharing = sharing_on("dock-slide-held-switch");
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let fast = browser.active();
    let slow = browser.new_tab(cx, "https://slow-layout.test/");
    for (i, tab) in [fast.clone(), slow.clone()].into_iter().enumerate() {
        browser.host.set_native_views(
            tab,
            Some(ardia_engine::NativeViewHandle(
                (0x4400_0500 + i * 32) as *mut std::ffi::c_void,
            )),
            None,
        );
    }
    browser
        .host
        .set_resize_ack_latency(fast.clone(), Some(Duration::from_millis(40)));
    browser
        .host
        .set_resize_ack_latency(slow.clone(), Some(Duration::from_millis(450)));
    let show = |cx: &mut TestAppContext, tab: &ardia_state::TabId| {
        browser.act(cx, Action::ActivateTab { tab: tab.clone() });
    };
    let width = |cx: &mut TestAppContext| {
        browser.redraw(cx);
        browser
            .handle
            .update(cx, |_, window, _| {
                let scene = window.rendered_scene().flatten_groups();
                scene
                    .attached_native_views()
                    .next()
                    .expect("native page")
                    .layout_size
                    .width
                    .0
            })
            .expect("open")
    };
    let toggle = |cx: &mut TestAppContext| {
        browser.act(
            cx,
            Action::ToggleSidebar {
                window: browser.window.clone(),
            },
        );
    };
    let step = |cx: &mut TestAppContext| {
        motion_clock::advance(Duration::from_millis(30));
        width(cx)
    };

    show(cx, &fast);
    let docked = width(cx);
    toggle(cx);
    motion_clock::advance(Duration::from_millis(400));
    let undocked = width(cx);
    toggle(cx);
    motion_clock::advance(Duration::from_millis(400));
    assert_eq!(width(cx), docked);
    assert!(undocked > docked);
    let _ = sharing.taken();
    let _ = sharing.timings_taken();

    toggle(cx);
    let mut fast_widths = vec![width(cx), step(cx), step(cx)];
    fast_widths.dedup();
    assert_eq!(
        fast_widths.len(),
        3,
        "the fast page isn't resized every frame before the switch: {fast_widths:?}"
    );
    show(cx, &slow);
    let mut after_switch = vec![width(cx)];
    for _ in 0..4 {
        after_switch.push(step(cx));
    }
    assert!(
        after_switch.iter().all(|w| *w == undocked),
        "switching to a slow page mid-slide didn't hold it at the undocked width: {after_switch:?}"
    );
    motion_clock::advance(Duration::from_millis(200));
    assert_eq!(width(cx), undocked);

    toggle(cx);
    let held = [width(cx), step(cx)];
    assert_eq!(
        held,
        [undocked, undocked],
        "the slow page isn't held as the sidebar docks"
    );
    show(cx, &fast);
    let mut after_switch = vec![width(cx)];
    for _ in 0..3 {
        after_switch.push(step(cx));
    }
    assert!(
        after_switch.windows(2).all(|pair| pair[1] < pair[0]),
        "switching to a fast page mid-slide didn't let it resize every frame: {after_switch:?}"
    );
    assert!(after_switch[0] < undocked);
    motion_clock::advance(Duration::from_millis(200));
    assert_eq!(width(cx), docked);

    let counts = sharing.taken();
    assert_eq!(Sharing::count_of(&counts, "sidebar_slides"), 2);
    assert_eq!(
        Sharing::count_of(&counts, "sidebar_slides_held_page_width"),
        2,
        "a slide that turns held mid-way counts once, and so does one held from its start"
    );

    show(cx, &slow);
    assert_eq!(width(cx), docked);
    toggle(cx);
    let mut outgoing = vec![width(cx), step(cx), step(cx)];
    toggle(cx);
    outgoing.push(width(cx));
    for _ in 0..2 {
        outgoing.push(step(cx));
    }
    assert!(
        outgoing.iter().all(|w| *w == undocked),
        "a slide turned back mid-way changed the slow page's width before it landed: {outgoing:?}"
    );
    motion_clock::advance(Duration::from_millis(300));
    assert_eq!(
        width(cx),
        docked,
        "the turned-back slide didn't resize the page once it landed"
    );
    let counts = sharing.taken();
    assert_eq!(Sharing::count_of(&counts, "sidebar_slides"), 2);
    assert_eq!(
        Sharing::count_of(&counts, "sidebar_slides_held_page_width"),
        2
    );

    toggle(cx);
    let mut held_through = vec![width(cx), step(cx)];
    browser
        .host
        .set_resize_ack_latency(slow, Some(Duration::from_millis(20)));
    for _ in 0..4 {
        held_through.push(step(cx));
    }
    assert!(
        held_through.iter().all(|w| *w == undocked),
        "a fast ack for the same page mid-slide released its hold: {held_through:?}"
    );
    motion_clock::advance(Duration::from_millis(200));
    assert_eq!(width(cx), undocked);
    toggle(cx);
    let next_slide = [width(cx), step(cx), step(cx)];
    assert!(
        next_slide[1] < next_slide[0] && next_slide[2] < next_slide[1],
        "the next slide didn't use the page's new fast ack: {next_slide:?}"
    );
    motion_clock::advance(Duration::from_millis(300));
    assert_eq!(width(cx), docked);
    let counts = sharing.taken();
    assert_eq!(Sharing::count_of(&counts, "sidebar_slides"), 2);
    assert_eq!(
        Sharing::count_of(&counts, "sidebar_slides_held_page_width"),
        1
    );
    browser
        .handle
        .update(cx, |_, window, _| window.remove_window())
        .expect("open");
}

#[gpui::test]
fn dock_slide_holds_slow_split_panes_at_their_undocked_widths(cx: &mut TestAppContext) {
    use crate::sidebar::motion_clock;
    use ardia_state::model::Orientation;
    use std::time::Duration;

    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let first = browser.active();
    let second = browser.new_tab(cx, "https://second-slow.test/");
    for (i, tab) in [first.clone(), second.clone()].into_iter().enumerate() {
        browser.host.set_native_views(
            tab,
            Some(ardia_engine::NativeViewHandle(
                (0x4400_0700 + i * 32) as *mut std::ffi::c_void,
            )),
            None,
        );
    }
    browser
        .host
        .set_resize_ack_latency(first.clone(), Some(Duration::from_millis(30)));
    browser
        .host
        .set_resize_ack_latency(second.clone(), Some(Duration::from_millis(600)));
    browser.act(
        cx,
        Action::SplitTabs {
            tabs: vec![first, second],
            orientation: Orientation::Horizontal,
        },
    );
    let widths = |cx: &mut TestAppContext| {
        browser.redraw(cx);
        let pages = browser
            .handle
            .update(cx, |_, window, _| {
                let scene = window.rendered_scene().flatten_groups();
                scene
                    .attached_native_views()
                    .map(|page| page.layout_size.width.0)
                    .collect::<Vec<_>>()
            })
            .expect("open");
        assert_eq!(pages.len(), 2, "a split pane went missing");
        assert!(
            pages.iter().all(|width| width.is_finite() && *width > 0.0),
            "a split pane lost its width: {pages:?}"
        );
        pages
    };
    let toggle = |cx: &mut TestAppContext| {
        browser.act(
            cx,
            Action::ToggleSidebar {
                window: browser.window.clone(),
            },
        );
    };
    let docked = widths(cx);
    toggle(cx);
    motion_clock::advance(Duration::from_millis(400));
    let undocked = widths(cx);
    assert!(undocked.iter().zip(&docked).all(|(u, d)| u > d));
    toggle(cx);
    motion_clock::advance(Duration::from_millis(400));
    assert_eq!(widths(cx), docked);

    toggle(cx);
    let mut frames = vec![widths(cx)];
    for _ in 0..6 {
        motion_clock::advance(Duration::from_millis(30));
        frames.push(widths(cx));
    }
    assert!(
        frames.iter().all(|panes| *panes == undocked),
        "split panes with a slow page aren't held at their undocked widths: {frames:?}"
    );
    motion_clock::advance(Duration::from_millis(100));
    assert_eq!(widths(cx), undocked);

    toggle(cx);
    let mut frames = vec![widths(cx)];
    for _ in 0..6 {
        motion_clock::advance(Duration::from_millis(30));
        frames.push(widths(cx));
    }
    assert!(
        frames.iter().all(|panes| *panes == undocked),
        "split panes with a slow page resized before the sidebar landed: {frames:?}"
    );
    motion_clock::advance(Duration::from_millis(100));
    assert_eq!(widths(cx), docked);
}

#[gpui::test]
fn the_arc_sidebar_shows_as_fast_as_it_hides_and_turns_back_mid_slide(cx: &mut TestAppContext) {
    use crate::sidebar::motion_clock;
    use ardia_state::model::EffectiveLayout;
    use ardia_state::settings::SettingsPatch;
    use std::time::Duration;

    let _clock = SteppedClock::start();
    let layouts = [
        (
            SettingsPatch::new().set("addressBar", "sidebar"),
            EffectiveLayout::ArcSidebar,
        ),
        (
            SettingsPatch::new().set("minimalismMode", true),
            EffectiveLayout::ArcSidebar,
        ),
        (
            SettingsPatch::new()
                .set("minimalismMode", true)
                .set("sidebarSide", "right"),
            EffectiveLayout::ArcSidebar,
        ),
        (
            SettingsPatch::new().set("addressBar", "toolbar"),
            EffectiveLayout::Sidebar,
        ),
    ];
    for (patch, layout) in layouts {
        let browser = Browser::open(cx);
        browser.act(
            cx,
            Action::UpdateSettings {
                patch,
                from_sync: false,
            },
        );
        assert_eq!(
            browser.state().effective_layout(browser.window.as_str()),
            layout
        );
        browser.host.set_native_views(
            browser.active(),
            Some(ardia_engine::NativeViewHandle(
                0x4400_0500 as *mut std::ffi::c_void,
            )),
            None,
        );
        let width = |cx: &mut TestAppContext| {
            browser.redraw(cx);
            browser
                .handle
                .update(cx, |_, window, _| {
                    let scene = window.rendered_scene().flatten_groups();
                    let page = scene.attached_native_views().next().expect("native page");
                    page.layout_size.width.0
                })
                .expect("open")
        };
        let toggle = |cx: &mut TestAppContext| {
            browser.act(
                cx,
                Action::ToggleSidebar {
                    window: browser.window.clone(),
                },
            );
        };
        let at = |cx: &mut TestAppContext, ms: u64| {
            motion_clock::advance(Duration::from_millis(ms));
            width(cx)
        };
        let docked = width(cx);
        toggle(cx);
        motion_clock::advance(Duration::from_millis(400));
        let hidden = width(cx);
        assert!(hidden > docked, "{layout:?}: hiding didn't widen the page");
        toggle(cx);
        motion_clock::advance(Duration::from_millis(400));
        assert_eq!(
            width(cx),
            docked,
            "{layout:?}: the sidebar didn't come back"
        );

        toggle(cx);
        let hide_mid = at(cx, 50);
        assert!(
            hide_mid > docked && hide_mid < hidden,
            "{layout:?}: {hide_mid}"
        );
        let hide_done = at(cx, 50);
        toggle(cx);
        let show_mid = at(cx, 50);
        assert!(
            show_mid > docked && show_mid < hidden,
            "{layout:?}: {show_mid}"
        );
        let show_done = at(cx, 50);
        if layout == EffectiveLayout::ArcSidebar {
            assert_eq!(
                hide_done, hidden,
                "{layout:?}: the hide isn't over at 100 ms"
            );
            assert_eq!(
                show_done, docked,
                "{layout:?}: the show isn't over at 100 ms"
            );
            let hide_progress = (hide_mid - docked) / (hidden - docked);
            let show_progress = (hidden - show_mid) / (hidden - docked);
            assert!(
                (hide_progress - 0.875).abs() < 0.01 && (show_progress - 0.875).abs() < 0.01,
                "{layout:?}: the show doesn't mirror the hide's ease-out: {hide_progress} vs {show_progress}"
            );
        } else {
            assert!(hide_done < hidden && show_done > docked, "{layout:?}");
        }
        motion_clock::advance(Duration::from_millis(400));
        assert_eq!(width(cx), docked);

        toggle(cx);
        let turned_at = at(cx, 30);
        assert!(
            turned_at > docked && turned_at < hidden,
            "{layout:?}: {turned_at}"
        );
        toggle(cx);
        assert_eq!(
            width(cx),
            turned_at,
            "{layout:?}: turning back mid-slide jumped"
        );
        let returning = at(cx, 20);
        let arc = layout == EffectiveLayout::ArcSidebar;
        assert!(
            returning >= docked && (returning < turned_at || !arc && returning <= turned_at),
            "{layout:?}: turning back didn't head straight home: {returning}"
        );
        let settle = if arc { 80 } else { 180 };
        assert_eq!(
            at(cx, settle),
            docked,
            "{layout:?}: turning back overran its slide"
        );
        browser
            .handle
            .update(cx, |_, window, _| window.remove_window())
            .expect("open");
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct PageFrame(f32, [f32; 2], [f32; 2], [f32; 2], bool, [f32; 4]);

struct BlankDock;
impl gpui::Render for BlankDock {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        gpui::div()
    }
}

struct ResetScale;
impl Drop for ResetScale {
    fn drop(&mut self) {
        crate::scale::set(1.0);
    }
}

fn snap_dev(v: gpui::Pixels, s: f32) -> f32 {
    let x = f32::from(v) * s;
    (x.abs() - 0.5).ceil().copysign(x)
}

fn radii(r: gpui::Corners<gpui::ScaledPixels>) -> [f32; 4] {
    let (a, b) = (r.top_left.0, r.top_right.0);
    [a, b, r.bottom_right.0, r.bottom_left.0]
}

fn tick(ms: u64) {
    crate::sidebar::motion_clock::advance(std::time::Duration::from_millis(ms));
}

fn apply_patch(b: &Browser, patch: Patch, cx: &mut TestAppContext) {
    let from_sync = false;
    b.act(cx, Action::UpdateSettings { patch, from_sync });
}

fn set_win(b: &Browser, w: Option<f32>, sc: Option<f32>, cx: &mut TestAppContext) {
    if let Some(w) = w {
        cx.simulate_window_resize(b.handle.into(), gpui::size(px(w), px(820.0)));
    }
    if let Some(s) = sc {
        cx.simulate_window_scale_factor_change(b.handle.into(), s);
    }
}

pub(crate) fn set_side_panel_open(b: &Browser, open: bool) {
    let view = open.then(|| crate::host_data::SidePanelView {
        extension_id: "reading-notes".into(),
        title: "Reading Notes".into(),
        icon: None,
        view: Some(handle_of(0x4500_0200)),
    });
    b.host.set_side_panel(b.window.clone(), view);
}

pub(crate) fn with_split_browser(
    (win_w, sc, ui, ratios, rail): (f32, f32, f64, Option<[f64; 2]>, Option<f32>),
    cx: &mut TestAppContext,
    body: impl FnOnce(&Browser, &TabId, &TabId, &mut TestAppContext),
) {
    let (_reset, b) = (ResetScale, Browser::open(cx));
    let (t0, t1) = (b.active(), b.new_tab(cx, "https://second-side-panel.test/"));
    let (window, layout) = (Some(b.window.clone()), TabLayout::Top);
    b.act(cx, Action::SetTabLayout { window, layout });
    apply_patch(&b, Patch::new().set("interfaceScale", json!(ui)), cx);
    let (h0, h1) = (Some(handle_of(0x4500_0300)), Some(handle_of(0x4500_0320)));
    b.host.set_native_views(t0.clone(), h0, None);
    b.host.set_native_views(t1.clone(), h1, None);
    let orientation = ardia_state::model::Orientation::Horizontal;
    let tabs = vec![t0.clone(), t1.clone()];
    b.act(cx, Action::SplitTabs { tabs, orientation });
    if let Some(r) = ratios {
        let split = b.state().split_of(t0.as_str()).unwrap().id.clone();
        let sizes = r.to_vec();
        b.act(cx, Action::ResizeSplit { split, sizes });
    }
    let dock = rail.map(|s| open_dock(&b, DockEdge::Left, "t.split", s, cx));
    set_win(&b, Some(win_w), Some(sc), cx);
    body(&b, &t0, &t1, cx);
    if let Some(h) = dock {
        cx.update(|cx| h.dispose(cx));
    }
    let close = b.handle.update(cx, |_, w, _| w.remove_window());
    close.expect("open");
}

fn set_dt(b: &Browser, tab: &TabId, kind: u8, span: f64, (w, h): (f64, f64)) {
    let r = EngineRect::new;
    let (page, devtools) = match kind {
        0 => (r(0., 0., w, h - span), r(0., h - span, w, span)),
        1 => (r(0., 0., w - span, h), r(w - span, 0., span, h)),
        _ => (r(span, 0., w - span, h), r(0., 0., span, h)),
    };
    let dt = DevToolsLayout { page, devtools };
    b.host.set_devtools_layout(tab.clone(), Some(dt));
}

fn open_dock(
    b: &Browser,
    e: DockEdge,
    id: &str,
    sz: f32,
    cx: &mut TestAppContext,
) -> crate::chrome_slots::SlotHandle {
    let h = cx.update(|cx| {
        let view = cx.new(|_| BlankDock).into();
        let p = crate::chrome_slots::DockPanel {
            id: id.into(),
            title: id.into(),
            owner: "plugin:test".into(),
            view,
        };
        crate::chrome_slots::register_dock_panel(e, p, cx)
    });
    let (window, op) = (b.window.clone(), DockOp::Resize { edge: e, size: sz });
    b.act(cx, Action::Dock { window, op });
    h
}

type Targets<'a> = &'a [(&'a TabId, String)];
struct PanelProbe<'a>(&'a Browser, Targets<'a>, Option<(usize, usize)>);

impl<'a> PanelProbe<'a> {
    fn read(&mut self, cx: &mut TestAppContext) -> Vec<PageFrame> {
        self.0.redraw(cx);
        let (wid, watch, mut hit) = (self.0.handle.window_id(), self.2.map(|(i, _)| i), 0usize);
        let out = self.0.handle.update(cx, |v, w, cx| {
            let (sc, scene) = (w.scale_factor(), w.rendered_scene().flatten_groups());
            let mut frames = Vec::with_capacity(self.1.len());
            for (i, (t, sel)) in self.1.iter().enumerate() {
                let id = v.natives.view_of(t, wid, cx).unwrap().id();
                let vis = w.debug_bounds(sel.as_str()).expect(sel);
                let vb = [snap_dev(vis.left(), sc), snap_dev(vis.right(), sc)];
                let nv = scene.attached_native_views().find(|n| n.id == id).unwrap();
                if watch == Some(i) && nv.round_visible_clip {
                    let e = w.debug_bounds("agent-edge").expect("agent-edge");
                    let eb = [snap_dev(e.left(), sc), snap_dev(e.right(), sc)];
                    assert_eq!(eb, vb, "{sel}");
                    hit += 1;
                }
                let s = nv.bounds.intersect(&nv.content_mask.bounds);
                let (l, sl) = (nv.bounds.origin.x.0, s.origin.x.0);
                let (b, sh) = ([l, l + nv.bounds.size.width.0], [sl, sl + s.size.width.0]);
                let c = radii(nv.hole_corner_radii);
                let f = PageFrame(nv.layout_size.width.0, b, sh, vb, nv.round_visible_clip, c);
                frames.push(f);
            }
            frames
        });
        if let Some((_, n)) = &mut self.2 {
            *n += hit;
        }
        out.expect("open")
    }

    fn pair(&self, tab: &TabId, cx: &mut TestAppContext) -> ((bool, [f32; 4]), (bool, [f32; 4])) {
        self.0.redraw(cx);
        let wid = self.0.handle.window_id();
        let out = self.0.handle.update(cx, |v, w, cx| {
            let pid = v.natives.view_of(tab, wid, cx).unwrap().id();
            let sc = w.rendered_scene().flatten_groups();
            let vs: Vec<_> = sc.attached_native_views().collect();
            assert_eq!(vs.len(), 2);
            let pick = |pg| {
                let nv = vs.iter().find(|n| (n.id == pid) == pg).unwrap();
                (nv.round_visible_clip, radii(nv.hole_corner_radii))
            };
            (pick(true), pick(false))
        });
        out.expect("open")
    }

    fn step(&mut self, ms: u64, cx: &mut TestAppContext) -> Vec<PageFrame> {
        tick(ms);
        self.read(cx)
    }

    fn slide(&mut self, open: bool, steps: &[u64], cx: &mut TestAppContext) -> Vec<Vec<PageFrame>> {
        set_side_panel_open(self.0, open);
        let mut out = vec![self.read(cx)];
        for &ms in steps {
            out.push(self.step(ms, cx));
        }
        out
    }

    fn set_agent(&mut self, idx: Option<usize>) {
        self.2 = idx.map(|i| (i, 0));
        if self.1.len() > 1 {
            for (i, (t, _)) in self.1.iter().enumerate() {
                let ov = crate::window::page_overlays::PageOverlay {
                    agent: idx == Some(i),
                    ..Default::default()
                };
                self.0.host.set_page_overlay((*t).clone(), ov);
            }
        }
    }

    fn hit_edge(&self, cx: &mut TestAppContext, right: bool, top: bool, case: &str) {
        let b = self.0.bounds(cx, "page").expect("page");
        let w = self.0.handle.into();
        let h = |x, y| cx.hit_test_native_view(w, point(x, y)).is_some();
        let d = if right { 1.0 } else { -1.0 };
        let e = if right { b.right() } else { b.left() };
        let ok = !h(e + px(5. * d), b.center().y) && h(e - px(5. * d), b.center().y);
        let c = !h(e - px(d), b.bottom() - px(1.)) && (!top || !h(e - px(d), b.top() + px(1.)));
        assert!(ok && c, "{case}");
    }

    fn cycle(&mut self, s: &[u64], fx: bool, fl: Option<bool>, cs: &str, cx: &mut TestAppContext) {
        let (split, sw) = (self.1.len() > 1, |f: PageFrame| f.2[1] - f.2[0]);
        self.set_agent(split.then_some(0));
        let closed = self.read(cx);
        assert!(closed.iter().all(|f| !f.4 && sw(*f) == f.0), "{cs}");
        assert!(fl.is_none() || closed[0].1[0] == closed[0].2[0], "{cs}");
        let open_r = self.slide(true, s, cx);
        let open = open_r.last().unwrap().clone();
        for (c, o) in closed.iter().zip(&open) {
            assert!(o.0 < c.0 && !o.4 && sw(*o) == o.0, "{cs}");
        }
        let mut all = Vec::new();
        let mut chk =
            |h: Option<&[PageFrame]>, rs: Vec<Vec<PageFrame>>, q: &[usize], e: &[PageFrame]| {
                for (i, (&c, &o)) in closed.iter().zip(&open).enumerate() {
                    let (p, mut g) = ([c.0, o.0], Vec::new());
                    for r in h.into_iter().chain(rs.iter().map(Vec::as_slice)) {
                        g.push(r[i].0);
                    }
                    g.dedup();
                    let want: Vec<f32> = q.iter().map(|&k| p[k]).collect();
                    assert_eq!(g, want, "{cs} p{i}");
                }
                assert_eq!(rs.last().unwrap().as_slice(), e, "{cs}");
                all.extend(rs);
            };
        if fl.is_some() {
            let (o, c) = (open[0], closed[0]);
            let clipped = open_r.iter().any(|r| sw(r[0]) < r[0].0 - 1.);
            assert!(o.0 == sw(o) && o.1[0] == c.1[0] && clipped, "{cs}");
            let wid = self.0.handle.window_id();
            let sp = TabId::new("extension-side-panel");
            let bh = self.0.handle;
            let has = bh.read_with(cx, |v, c| v.popup_natives.view_of(&sp, wid, c).is_some());
            assert!(has.unwrap(), "{cs}");
            for (w, narrow) in [(440.0, true), (360.0, false)] {
                let p = Patch::new().set("extensionSidePanelWidth", json!(w));
                apply_patch(self.0, p, cx);
                let f = self.read(cx);
                let ok = (narrow && f[0].0 == sw(f[0]) && f[0].0 < o.0) || (!narrow && f == open);
                assert!(ok, "{cs}");
            }
        }
        chk(Some(&closed), open_r, &[0, 1], &open);
        if fl.is_some() || split {
            let mut rs = self.slide(false, &[25, 25], cx);
            for (m, c) in rs.last().unwrap().iter().zip(&closed) {
                assert!(m.0 == c.0 && sw(*m) < c.0 - 1. && m.4, "{cs}");
            }
            if let Some(top) = fl {
                self.hit_edge(cx, true, top, cs);
            }
            rs.extend(self.slide(true, s, cx));
            chk(Some(&open), rs, &[1, 0, 1], &open);
        }
        assert!(self.2.is_none_or(|(_, n)| n > 0), "{cs}: first overlay");
        self.set_agent(split.then_some(1));
        let close_r = self.slide(false, s, cx);
        chk(Some(&open), close_r, &[1, 0], &closed);
        let mut ro = self.slide(true, &[25, 25], cx);
        let ok = fl.is_none() || sw(ro.last().unwrap()[0]) < closed[0].0 - 1.0;
        assert!(ok, "{cs}");
        ro.extend(self.slide(false, s, cx));
        chk(None, ro, &[0], &closed);
        assert!(self.2.is_none_or(|(_, n)| n > 0), "{cs}: second overlay");
        for row in &all {
            for (&f, &c) in row.iter().zip(&closed) {
                let ok = (!fx || f.1[0] == c.1[0]) && f.1[0] <= f.3[0] && f.1[1] >= f.3[1];
                let shown = f.2 == f.3 && (sw(f) >= f.0 - 0.5 || f.4);
                assert!(ok && shown, "{cs}: {f:?}");
            }
        }
    }
}

fn check_devtools_docking(p: &mut PanelProbe<'_>, t: &TabId, bar: &str, cx: &mut TestAppContext) {
    let b = p.0;
    let toggle = |cx: &mut TestAppContext| {
        let window = b.window.clone();
        b.act(cx, Action::ToggleSidebar { window });
        b.redraw(cx);
    };
    let psize = |cx: &mut TestAppContext| {
        let s = b.bounds(cx, "page").unwrap().size;
        (f32::from(s.width).into(), f32::from(s.height).into())
    };
    let (ph, dh) = (Some(handle_of(0x4500_0100)), Some(handle_of(0x4500_0101)));
    b.host.set_native_views(t.clone(), ph, dh);
    let lat = Some(std::time::Duration::from_millis(450));
    b.host.set_resize_ack_latency(t.clone(), lat);
    if bar == "toolbar" {
        let held_size = psize(cx);
        set_dt(b, t, 1, 200.0, held_size);
        let check_size = |(width, height): (f64, f64)| {
            let requests = b.host.take_devtools_sizes();
            assert!(requests.len() >= 2);
            for size in requests {
                assert_eq!(size, [width as f32, height as f32]);
            }
        };
        let _ = b.host.take_devtools_sizes();
        let f0 = p.slide(true, &[10], cx).pop().unwrap()[0];
        check_size(held_size);
        let f1 = p.step(65, cx)[0];
        check_size(held_size);
        assert!(f0.4 && f0.5[2] == 0. && f0.5[3] > 0. && f1.4 && f1.5[2] > 0.);
        p.hit_edge(cx, true, false, "right-dt");
        let _ = p.step(100, cx);
        let open_size = psize(cx);
        assert!(open_size.0 < held_size.0);
        check_size(open_size);
        let _ = p.slide(false, &[65], cx);
        check_size(held_size);
        let _ = p.step(95, cx);
        check_size(held_size);
        toggle(cx);
        let _ = p.step(300, cx);
        set_dt(b, t, 2, 120.0, psize(cx));
        toggle(cx);
        let (f0, f1) = (p.step(40, cx)[0], p.step(110, cx)[0]);
        assert!(f0.4 && f0.5[3] == 0. && f0.5[2] > 0. && f1.4 && f1.5[3] > 0.);
        p.hit_edge(cx, false, false, "left-dt");
        let _ = p.step(150, cx);
    }
    let pt = Patch::new().set("sidebarWidth", json!(190.0));
    apply_patch(b, pt.set("interfaceScale", json!(0.9)), cx);
    set_win(b, Some(1280.0), Some(2.0), cx);
    let (steps, modes): (&[u64], &[(u8, f64)]) = if bar == "toolbar" {
        (&[8, 40, 48, 4, 4, 48], &[(0, 240.0), (1, 200.0)])
    } else {
        (&[8, 12, 1, 29, 30, 12], &[(0, 240.0), (2, 260.0)])
    };
    for &(mode, span) in modes {
        toggle(cx);
        tick(300);
        let _ = p.pair(t, cx);
        let bh = b.handle;
        let pg_r = bh.read_with(cx, |v, _| v.layout.unwrap().page()).unwrap();
        let sz = |v: f32| f64::from((v * crate::scale::current()).max(0.0).trunc());
        set_dt(b, t, mode, span, (sz(pg_r.w), sz(pg_r.h)));
        toggle(cx);
        for &ms in steps {
            tick(ms);
            let ((pc, pg), (dc, dt)) = p.pair(t, cx);
            let top = bar != "sidebar" || (pg[0] > 0. && pg[1] > 0.);
            let ok = match mode {
                0 => dt[..2] == [0., 0.] && dt[2] > 0. && dt[3] > 0. && pg[2..] == [0., 0.] && top,
                1 => dt[2] > 0. && dt[3] == 0. && pg[2] == 0. && pg[3] > 0.,
                _ => pg[1] > 0. && pg[2] > 0. && pg[0] == 0. && pg[3] == 0.,
            };
            assert!(pc && dc && ok, "{bar} m={mode} ms={ms}: {pg:?} {dt:?}");
        }
        tick(300);
        let ((pc, _), (dc, _)) = p.pair(t, cx);
        assert!(!pc && !dc, "{bar} m={mode} settled");
    }
    crate::scale::set(1.0);
}

#[gpui::test]
fn side_panel_slide_holds_page_width_and_clips_from_left_across_layouts(cx: &mut TestAppContext) {
    use ardia_state::model::SidebarSide;
    let (_clock, _reset) = (SteppedClock::start(), ResetScale);
    let full_steps = [25, 25, 25, 25, 25, 15, 10, 15];
    let (page_h, dt_h) = (Some(handle_of(0x4500_0100)), Some(handle_of(0x4500_0101)));
    for (layout, side, bar) in [
        (TabLayout::Sidebar, SidebarSide::Left, "toolbar"),
        (TabLayout::Sidebar, SidebarSide::Left, "sidebar"),
        (TabLayout::Sidebar, SidebarSide::Right, "toolbar"),
        (TabLayout::Top, SidebarSide::Left, "toolbar"),
    ] {
        let (case, b) = (format!("{layout:?} {side:?} {bar}"), Browser::open(cx));
        let (tab, window) = (b.active(), Some(b.window.clone()));
        b.act(cx, Action::SetTabLayout { window, layout });
        let patch = Patch::new().set("sidebarSide", side).set("addressBar", bar);
        apply_patch(&b, patch, cx);
        b.host.set_native_views(tab.clone(), page_h, None);
        let targets = [(&tab, "page".to_owned())];
        let mut probe = PanelProbe(&b, &targets, None);
        probe.cycle(&full_steps, true, Some(bar == "sidebar"), &case, cx);
        if layout == TabLayout::Sidebar && side == SidebarSide::Left {
            check_devtools_docking(&mut probe, &tab, bar, cx);
        }
        if layout == TabLayout::Top {
            let ld = open_dock(&b, DockEdge::Left, "t.left", 280.0, cx);
            let rd = open_dock(&b, DockEdge::Right, "t.right", 422.0, cx);
            set_win(&b, Some(1018.0), Some(2.0), cx);
            b.host.set_native_views(tab.clone(), page_h, dt_h);
            set_dt(&b, &tab, 1, 200.0, (400.0, 728.0));
            assert!(!probe.read(cx)[0].4);
            b.host.set_native_views(tab.clone(), page_h, None);
            b.host.set_devtools_layout(tab.clone(), None);
            set_win(&b, Some(1020.0), None, cx);
            probe.cycle(&full_steps, false, None, "top 1020 rails 280/422 @2x", cx);
            cx.update(|cx| {
                ld.dispose(cx);
                rd.dispose(cx);
            });
            set_win(&b, Some(1151.0), Some(1.5), cx);
            probe.cycle(&full_steps, true, None, "top 1151 @1.5x", cx);
        }
        let close = b.handle.update(cx, |_, w, _| w.remove_window());
        close.expect("open");
    }
}

#[gpui::test]
fn side_panel_slide_holds_split_panes_at_their_closed_widths(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let steps = [5, 12, 16, 17, 17, 16, 17, 17, 16, 17, 16];
    for (w, sc, ui, rail) in [
        (1150.0_f32, 2.0_f32, 1.0_f64, None),
        (1152.0, 1.5, 1.0, None),
        (1366.0, 1.5, 1.0, None),
        (821.0, 2.0, 1.0, Some(480.0)),
        (803.0 * 1.1, 2.0, 1.1, None),
        (1280.0, 2.0, 0.9, None),
        (1127.0 * 1.1, 1.5, 1.1, None),
    ] {
        let case = format!("w={w} scale={sc} ui={ui} rail={rail:?}");
        with_split_browser((w, sc, ui, None, rail), cx, |b, t0, t1, cx| {
            let targets = [(t0, format!("pane:{t0}")), (t1, format!("pane:{t1}"))];
            PanelProbe(b, &targets, None).cycle(&steps, false, None, &case, cx);
        });
    }
}
