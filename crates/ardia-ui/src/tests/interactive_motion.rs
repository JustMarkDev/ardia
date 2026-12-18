use ardia_engine::{DevToolsLayout, Rect as EngineRect};
use ardia_state::docks::{DockEdge, DockOp};
use ardia_state::model::TabLayout;
use ardia_state::{Action, ProfileId, TabId};
use gpui::{AppContext as _, Modifiers, TestAppContext, point, px};
use serde_json::json;

use super::support::{Browser, SteppedClock, handle_of};

type Patch = ardia_state::settings::SettingsPatch;

fn with_work_profile(cx: &mut TestAppContext) -> (Browser, ProfileId, ProfileId) {
    let browser = Browser::open(cx);
    let home = browser.profile();
    browser.new_tab(cx, "https://home.test/");
    browser.create_profile(cx, "Work", Some(ardia_theme::ProfileColor::Green));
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
    browser.update(cx, |_, window, _| window.end_interactive_motion());
}

fn holds_interactive_motion(browser: &Browser, cx: &mut TestAppContext) -> bool {
    browser.update(cx, |_, window, _| window.holds_interactive_motion())
}

#[gpui::test]
fn a_profile_switch_from_the_keyboard_slides_on_interactive_frames(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, _, work) = with_work_profile(cx);
    end_input_hold(&browser, cx);
    browser.switch_profile(cx, &work);
    browser.redraw(cx);
    assert!(
        holds_interactive_motion(&browser, cx),
        "the profile slide and the sidebar page it follows draw past the power caps"
    );
}

#[gpui::test]
fn a_released_partial_sidebar_swipe_settles_on_interactive_frames(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, home, _) = with_work_profile(cx);
    let at = browser.drawn(cx, "sidebar").center();
    let mut visual = browser.visual(cx);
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
    assert!(
        crate::sidebar::pager::settling(browser.window.as_str()),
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
fn five_profiles_with_121_tabs_follow_every_120hz_swipe_frame(cx: &mut TestAppContext) {
    assert_swipe_frames(cx, true);
}

#[gpui::test]
fn five_profiles_with_121_tabs_follow_every_120hz_swipe_frame_with_fallback_backdrop(
    cx: &mut TestAppContext,
) {
    assert_swipe_frames(cx, false);
}

fn assert_swipe_frames(cx: &mut TestAppContext, native_backdrop: bool) {
    use super::support::{MacGlass, row_selector, swipe_event};
    use crate::UiHost;
    use crate::sidebar::{motion_clock, tab_row::rows_built};
    use std::time::Duration;

    let _clock = SteppedClock::start();
    let browser = Browser::open_with(cx, |host| {
        let store = host.store();
        for name in ["Work", "Travel", "Projects", "School"] {
            store
                .dispatch(Action::CreateProfile {
                    name: name.into(),
                    color: None,
                    icon: None,
                })
                .unwrap();
        }
        let state = store.snapshot();
        let window = &state.window_order[0];
        for profile in state.profile_order.iter() {
            for index in 0..24 {
                store
                    .dispatch(Action::NewTab {
                        window: window.clone(),
                        tab: ardia_state::NewTab {
                            profile: Some(profile.clone()),
                            url: Some(format!("https://site{index}.test/")),
                            background: true,
                            ..Default::default()
                        },
                    })
                    .unwrap();
            }
        }
        for profile in state.profile_order[..2].iter().rev() {
            let tab = store.snapshot().view_tabs(window.as_str(), Some(profile))[0]
                .id
                .clone();
            store.dispatch(Action::ActivateTab { tab }).unwrap();
        }
    });
    let mut visual = browser.visual(cx);
    if native_backdrop {
        visual.composite_mac_glass(true);
    } else {
        visual.set_composites_visual_effects(false);
    }
    browser.settle_rows(cx);
    let state = browser.state();
    assert_eq!(state.tabs.len(), 121);
    let work = &state.profile_order[1];
    let row = row_selector(&state.windows[&browser.window].active_tab_ids[work]);
    let sidebar = browser.drawn(cx, "sidebar");
    let at = sidebar.center();
    let dx = -f32::from(sidebar.size.width) / 10.0;
    let tick = Duration::from_secs_f64(1.0 / 120.0);
    visual.simulate_mouse_move(at, None, Modifiers::none());
    visual.simulate_event(swipe_event(at, 0.0, gpui::ScrollPhase::Began));
    let first_raster = browser.view(cx, |view| view.backdrop().fallback_image().cloned());
    assert_eq!(first_raster.is_some(), !native_backdrop);
    let mut last_x = f32::INFINITY;
    let mut built = Vec::new();
    let mut epochs = Vec::new();
    for frame in 0..20 {
        let before = rows_built();
        if frame == 12 {
            visual.simulate_event(swipe_event(at, 0.0, gpui::ScrollPhase::Ended));
        }
        motion_clock::advance(tick);
        cx.executor().advance_clock(tick);
        if frame < 12 {
            visual.simulate_event(swipe_event(at, dx, gpui::ScrollPhase::Changed));
        }
        cx.simulate_display_frame(browser.handle.into());
        cx.run_until_parked();
        let x = f32::from(browser.drawn(cx, row).left());
        built.push(rows_built() - before);
        epochs.push(visual.update(|window, _| window.scene_snapshot_epoch()));
        assert!(
            x < last_x,
            "frame {frame} stalled at {x} after {last_x}, rows rebuilt: {built:?}"
        );
        last_x = x;
    }
    assert_eq!(&browser.profile(), work);
    if std::env::var_os("ARDIA_MOTION_DUMP").is_some() {
        eprintln!(
            "120Hz swipe native_backdrop={native_backdrop} rows rebuilt per frame: {built:?}, snapshot epochs: {epochs:?}"
        );
    }
    assert!(
        built[3..12]
            .iter()
            .chain(&built[15..])
            .all(|&rows| rows == 0),
        "steady tracking and spring frames should reuse both pages: {built:?}, epochs: {epochs:?}"
    );
    if let Some(first) = first_raster {
        browser.update(cx, |view, window, _| {
            assert!(window.has_image_atlas_entry(&first));
            let latest = view.backdrop().fallback_image().expect("sliding raster");
            assert!(first.as_bytes(0) != latest.as_bytes(0), "the tint changed");
            assert!(window.has_image_atlas_entry(latest));
        });
        browser.settle_rows(cx);
        cx.simulate_display_frame(browser.handle.into());
        browser.update(cx, |view, window, _| {
            assert!(!window.has_image_atlas_entry(&first));
            let current = view.backdrop().fallback_image().expect("settled raster");
            assert!(window.has_image_atlas_entry(current));
        });
    }
}

#[gpui::test]
fn long_swipes_retire_rasters_in_batches_and_release_the_last_batch_on_exit(
    cx: &mut TestAppContext,
) {
    use super::support::swipe_event;
    use gpui::ScrollPhase;
    use std::sync::Arc;

    let _clock = SteppedClock::start();
    for native in [false, true] {
        let (browser, _, _) = with_work_profile(cx);
        let mut visual = browser.visual(cx);
        visual.set_composites_visual_effects(false);
        let at = browser.drawn(cx, "sidebar").center();
        let raster = |cx: &mut TestAppContext| {
            browser.view(cx, |view| {
                Arc::downgrade(view.backdrop().fallback_image().expect("fallback raster"))
            })
        };
        let first = raster(cx);
        visual.simulate_mouse_move(at, None, Modifiers::none());
        visual.simulate_event(swipe_event(at, 0.0, ScrollPhase::Began));
        let mut step = |cx: &mut TestAppContext| {
            let tick = std::time::Duration::from_secs_f64(1.0 / 120.0);
            crate::sidebar::motion_clock::advance(tick);
            cx.executor().advance_clock(tick);
            visual.simulate_event(swipe_event(at, -7.0, ScrollPhase::Changed));
            cx.simulate_display_frame(browser.handle.into());
            cx.run_until_parked();
        };
        for _ in 0..36 {
            step(cx);
        }
        assert!(first.upgrade().is_none(), "the first batch was released");
        let recent = raster(cx);
        step(cx);
        assert!(recent.upgrade().is_some());
        assert!(!recent.ptr_eq(&raster(cx)), "the previous tint was retired");
        if native {
            visual.set_composites_visual_effects(true);
            browser.redraw(cx);
            cx.simulate_display_frame(browser.handle.into());
            assert!(recent.upgrade().is_none(), "native effects took over");
        }
        browser.remove_window(cx);
        assert!(recent.upgrade().is_none(), "closed mid-swipe");
    }
}

#[gpui::test]
fn dock_slide_holds_the_native_page_width_and_glues_it_to_the_card(cx: &mut TestAppContext) {
    use crate::sidebar::motion_clock;
    use ardia_state::model::SidebarSide;
    use std::time::Duration;

    let _clock = SteppedClock::start();
    for (side, frame) in [
        (SidebarSide::Left, None),
        (SidebarSide::Right, None),
        (SidebarSide::Left, Some(0)),
        (SidebarSide::Left, Some(8)),
    ] {
        let _linux = frame
            .map(|_| super::support::DrawnPlatform::on(cx, ardia_state::platform::Platform::Linux));
        let browser = Browser::open(cx);
        browser.patch(
            cx,
            ardia_state::settings::SettingsPatch::new().set("sidebarSide", side),
        );
        if let Some(frame) = frame {
            browser.patch(cx, Patch::new().set("pageFrame", frame));
            cx.simulate_window_scale_factor_change(browser.handle.into(), 1.5);
            cx.simulate_window_decorations_change(
                browser.handle.into(),
                gpui::Decorations::Client {
                    tiling: gpui::Tiling::default(),
                },
            );
        }
        browser.host.set_native_views(
            browser.active(),
            Some(ardia_engine::NativeViewHandle(
                0x4400_0100 as *mut std::ffi::c_void,
            )),
            None,
        );
        let render = |cx: &mut TestAppContext| {
            browser.redraw(cx);
            browser.update(cx, |_, window, _| {
                let scene = window.rendered_scene().flatten_groups();
                let page = scene.attached_native_views().next().expect("native page");
                let visible = page.bounds.intersect(&page.content_mask.bounds);
                assert_eq!(
                    page.bounds.left(),
                    visible.left(),
                    "the page must follow the card edge"
                );
                if frame.is_some() {
                    let area = window.native_view_area().expect("rounded client frame");
                    let card = window.debug_bounds("page").expect("drawn page card");
                    let scale = window.scale_factor();
                    assert_eq!(
                        page.bounds.left().0,
                        snap_dev(card.left().max(area.left()), scale),
                        "the native page must track the drawn card inside the client frame"
                    );
                    assert!(visible.right() <= window.pixel_snap(area.right()).scale(scale));
                }
                (page.layout_size.width.0, visible.size.width.0)
            })
        };
        let docked = render(cx);
        assert_eq!(docked.0, docked.1);
        browser.toggle_sidebar(cx);
        let first = render(cx);
        let held = first.0;
        assert!(held > docked.0, "{first:?} {docked:?}");
        let mut last_visible = first.1;
        for _ in 0..6 {
            motion_clock::advance(Duration::from_millis(16));
            let (width, visible) = render(cx);
            assert_eq!(width, held, "the undocking page is resized mid-slide");
            assert!(visible >= last_visible, "the card shrank while undocking");
            last_visible = visible;
        }
        assert!(last_visible > docked.1);
        let page = browser.drawn(cx, "page");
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
        browser.toggle_sidebar(cx);
        let turned = render(cx);
        assert_eq!(turned.0, held, "a reversal resizes the held page");
        assert!(
            (turned.1 - last_visible).abs() < 1.0,
            "{turned:?} {last_visible}"
        );
        for _ in 0..6 {
            motion_clock::advance(Duration::from_millis(16));
            let (width, _) = render(cx);
            assert_eq!(width, held, "the docking page is resized mid-slide");
        }
        motion_clock::advance(Duration::from_millis(500));
        let settled = render(cx);
        assert_eq!(settled, docked);
        browser.toggle_sidebar(cx);
        motion_clock::advance(Duration::from_millis(500));
        let expanded = render(cx);
        assert_eq!(expanded, (held, held));
        browser.toggle_sidebar(cx);
        for _ in 0..8 {
            motion_clock::advance(Duration::from_millis(16));
            assert_eq!(render(cx).0, held);
        }
        browser.update(cx, |_, window, _| window.remove_window());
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
        browser.update(cx, |_, window, _| {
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
    };
    let slide = |cx: &mut TestAppContext| {
        browser.toggle_sidebar(cx);
        let mut frames = vec![render(cx)];
        for _ in 0..12 {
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

    let docked = render(cx);
    assert_eq!(docked.0, docked.1);
    let mut expanded = None;
    for ack in [40_u64, 450] {
        browser
            .host
            .set_resize_ack_latency(browser.active(), Some(Duration::from_millis(ack)));
        let out = slide(cx);
        let full = out[0].0;
        assert!(full > docked.0, "{out:?}");
        assert_eq!(
            widths(&out),
            vec![full],
            "a page that lays out in {ack}ms is resized more than once as the sidebar leaves"
        );
        assert!(
            out[..4].iter().all(|(width, visible)| visible < width),
            "the held page isn't clipped to the card: {out:?}"
        );
        assert_eq!(*out.last().expect("frames"), (full, full));
        expanded.get_or_insert(full);
        let back = slide(cx);
        assert_eq!(
            widths(&back),
            vec![full, docked.0],
            "a page that lays out in {ack}ms isn't held until the sidebar lands"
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
            ack
        );
    }
    assert!(expanded.is_some());
    browser.update(cx, |_, window, _| window.remove_window());
}

#[gpui::test]
fn dock_slide_holds_split_viewports_and_follows_live_window_resize(cx: &mut TestAppContext) {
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
    browser.split_tabs(cx, vec![first, second], Orientation::Horizontal);
    browser.settle_split_motion(cx);
    let visual = browser.visual(cx);
    visual.simulate_resize(gpui::size(px(1150.0), px(820.0)));
    visual.simulate_scale_factor_change(1.5);
    let widths = |cx: &mut TestAppContext| {
        browser.redraw(cx);
        let pages = browser.update(cx, |_, window, _| {
            let scene = window.rendered_scene().flatten_groups();
            scene
                .attached_native_views()
                .map(|page| page.layout_size.width.0)
                .collect::<Vec<_>>()
        });
        assert_eq!(pages.len(), 2, "a split pane went missing");
        assert!(
            pages.iter().all(|width| width.is_finite() && *width > 0.0),
            "a split pane lost its width: {pages:?}"
        );
        pages
    };
    let toggle = |cx: &mut TestAppContext| {
        browser.toggle_sidebar(cx);
    };
    let docked = widths(cx);
    let all =
        |a: &[f32], b: &[f32], f: fn(f32, f32) -> bool| a.iter().zip(b).all(|(x, y)| f(*x, *y));
    toggle(cx);
    motion_clock::advance(Duration::from_millis(55));
    let held = widths(cx);
    assert!(
        all(&held, &docked, |x, y| x > y),
        "undocking split panes aren't held at their undocked widths"
    );
    visual.simulate_resize(gpui::size(px(1030.0), px(730.0)));
    let resized = widths(cx);
    assert!(all(&resized, &held, |x, y| x < y));
    motion_clock::advance(Duration::from_millis(55));
    assert_eq!(widths(cx), resized, "held split panes resized mid-slide");
    motion_clock::advance(Duration::from_millis(400));
    let expanded = widths(cx);
    assert_eq!(expanded, resized);
    toggle(cx);
    motion_clock::advance(Duration::from_millis(55));
    assert_eq!(
        widths(cx),
        expanded,
        "docking split panes are resized before the sidebar lands"
    );
    motion_clock::advance(Duration::from_millis(400));
    assert!(all(&widths(cx), &expanded, |x, y| x < y));
}

#[gpui::test]
fn dock_slide_holds_the_page_across_tab_switches_and_turns(cx: &mut TestAppContext) {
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
        browser.activate_tab(cx, tab);
    };
    let width = |cx: &mut TestAppContext| {
        browser.redraw(cx);
        browser.update(cx, |_, window, _| {
            let scene = window.rendered_scene().flatten_groups();
            scene
                .attached_native_views()
                .next()
                .expect("native page")
                .layout_size
                .width
                .0
        })
    };
    let toggle = |cx: &mut TestAppContext| {
        browser.toggle_sidebar(cx);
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
    let mut frames = vec![width(cx), step(cx), step(cx)];
    show(cx, &slow);
    frames.push(width(cx));
    for _ in 0..3 {
        frames.push(step(cx));
    }
    assert!(
        frames.iter().all(|w| *w == undocked),
        "a page was resized mid-slide across a tab switch: {frames:?}"
    );
    motion_clock::advance(Duration::from_millis(300));
    assert_eq!(width(cx), undocked);

    toggle(cx);
    let mut frames = vec![width(cx), step(cx)];
    show(cx, &fast);
    frames.push(width(cx));
    frames.push(step(cx));
    toggle(cx);
    frames.push(width(cx));
    for _ in 0..2 {
        frames.push(step(cx));
    }
    toggle(cx);
    frames.push(width(cx));
    frames.push(step(cx));
    assert!(
        frames.iter().all(|w| *w == undocked),
        "a slide turned back mid-way resized the page before it landed: {frames:?}"
    );
    motion_clock::advance(Duration::from_millis(400));
    assert_eq!(
        width(cx),
        docked,
        "the turned-back slide didn't resize the page once it landed"
    );
    let counts = sharing.taken();
    assert_eq!(Sharing::count_of(&counts, "sidebar_slides"), 4);
    assert_eq!(
        Sharing::count_of(&counts, "sidebar_slides_held_page_width"),
        4
    );
    browser.update(cx, |_, window, _| window.remove_window());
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
    browser.split_tabs(cx, vec![first, second], Orientation::Horizontal);
    browser.settle_split_motion(cx);
    let widths = |cx: &mut TestAppContext| {
        browser.redraw(cx);
        let pages = browser.update(cx, |_, window, _| {
            let scene = window.rendered_scene().flatten_groups();
            scene
                .attached_native_views()
                .map(|page| page.layout_size.width.0)
                .collect::<Vec<_>>()
        });
        assert_eq!(pages.len(), 2, "a split pane went missing");
        assert!(
            pages.iter().all(|width| width.is_finite() && *width > 0.0),
            "a split pane lost its width: {pages:?}"
        );
        pages
    };
    let toggle = |cx: &mut TestAppContext| {
        browser.toggle_sidebar(cx);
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
    motion_clock::advance(Duration::from_millis(300));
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
    motion_clock::advance(Duration::from_millis(300));
    assert_eq!(widths(cx), docked);
}

#[gpui::test]
fn every_vertical_sidebar_shows_as_fast_as_it_hides_and_turns_back_mid_slide(
    cx: &mut TestAppContext,
) {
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
        let width = |cx: &mut TestAppContext| {
            browser.redraw(cx);
            browser.view(cx, |view| view.chrome_layout().expect("laid out").card.w)
        };
        let toggle = |cx: &mut TestAppContext| {
            browser.toggle_sidebar(cx);
        };
        let at = |cx: &mut TestAppContext, ms: u64| {
            motion_clock::advance(Duration::from_millis(ms));
            width(cx)
        };
        let docked = width(cx);
        toggle(cx);
        motion_clock::advance(Duration::from_millis(400));
        let hidden = width(cx);
        assert!(hidden > docked, "{layout:?}: hiding didn't widen the card");
        toggle(cx);
        motion_clock::advance(Duration::from_millis(400));
        assert_eq!(
            width(cx),
            docked,
            "{layout:?}: the sidebar didn't come back"
        );

        toggle(cx);
        let hide_mid = at(cx, 50);
        let hide_late = at(cx, 100);
        motion_clock::advance(Duration::from_millis(400));
        toggle(cx);
        let show_mid = at(cx, 50);
        let show_late = at(cx, 100);
        let span = hidden - docked;
        let hide_progress = [(hide_mid - docked) / span, (hide_late - docked) / span];
        let show_progress = [(hidden - show_mid) / span, (hidden - show_late) / span];
        for (hide, show) in hide_progress.iter().zip(&show_progress) {
            assert!(
                (hide - show).abs() < 0.01,
                "{layout:?}: the show doesn't mirror the hide: {hide_progress:?} vs {show_progress:?}"
            );
        }
        assert!(
            (0.35..0.65).contains(&hide_progress[0]) && hide_progress[1] > 0.9,
            "{layout:?}: the dock spring is off its curve: {hide_progress:?}"
        );
        motion_clock::advance(Duration::from_millis(400));
        assert_eq!(width(cx), docked);

        toggle(cx);
        let before_turn = at(cx, 22);
        let turned_at = at(cx, 8);
        assert!(
            turned_at > before_turn && turned_at < hidden,
            "{layout:?}: {turned_at}"
        );
        toggle(cx);
        assert_eq!(
            width(cx),
            turned_at,
            "{layout:?}: turning back mid-slide jumped"
        );
        let carried = at(cx, 8);
        assert!(
            carried >= turned_at,
            "{layout:?}: turning back stopped dead instead of easing round: {carried} {turned_at}"
        );
        let mut last = carried;
        let mut turned = false;
        for _ in 0..60 {
            let next = at(cx, 8);
            assert!(
                next >= docked - 0.01,
                "{layout:?}: turning back overshot the dock"
            );
            if next < last {
                turned = true;
            } else if next > last {
                assert!(!turned, "{layout:?}: turning back wobbled");
            }
            last = next;
        }
        assert!(turned, "{layout:?}");
        assert_eq!(last, docked, "{layout:?}: turning back overran its slide");
        browser.update(cx, |_, window, _| window.remove_window());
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
    b.settle_split_motion(cx);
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
        let b = self.0.drawn(cx, "page");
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
        assert!(
            f0.4 && f0.5[3] == 0. && f0.5[2] > 0. && f1.4 && f1.5 == f0.5,
            "{f0:?} {f1:?}"
        );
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
