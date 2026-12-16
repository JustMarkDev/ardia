use ardia_state::Action;
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::Popover;
use gpui::TestAppContext;

use super::support::MacGlass;
use super::support::{Browser, FRAME, InWindow};
use crate::msg::Msg;

const FRAMES: usize = 24;

#[derive(Clone, Debug)]
struct Frame {
    glass: Vec<(u64, f32, f32)>,
    paths: usize,
}

fn capture(browser: &Browser, cx: &mut TestAppContext) -> Frame {
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scene = window.rendered_scene();
        Frame {
            glass: scene
                .liquid_glass_regions
                .iter()
                .map(|region| {
                    let size = region.bounds.size;
                    (region.id, region.alpha, size.width.0 * size.height.0)
                })
                .collect(),
            paths: scene.paths.len(),
        }
    })
}

fn open_the_site_panel(cx: &mut TestAppContext, composites: bool) -> (Frame, Vec<Frame>) {
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://news.example/story");
    browser.visual(cx).composite_mac_glass(composites);
    crate::look::note_liquid_glass_available(true);
    browser.patch(cx, SettingsPatch::new().set("glassTintAmount", 0.5));
    browser.redraw(cx);
    let before = capture(&browser, cx);
    browser.update(cx, |view, window, cx| {
        view.handle(Msg::TogglePopover(Popover::SiteControls), window, cx)
    });
    let mut frames = Vec::with_capacity(FRAMES);
    for _ in 0..FRAMES {
        frames.push(capture(&browser, cx));
        std::thread::sleep(FRAME);
        cx.executor().advance_clock(FRAME);
        cx.run_until_parked();
    }
    (before, frames)
}

fn opened_glass(before: &Frame, frame: &Frame) -> Vec<(u64, f32, f32)> {
    frame
        .glass
        .iter()
        .filter(|(id, _, _)| before.glass.iter().all(|(was, _, _)| was != id))
        .copied()
        .collect()
}

#[gpui::test]
fn a_fading_panel_stays_native_glass_on_every_frame(cx: &mut TestAppContext) {
    let (before, frames) = open_the_site_panel(cx, true);
    let rest = frames.last().expect("frames");
    let (panel, rest_alpha, _) = opened_glass(&before, rest)
        .into_iter()
        .max_by(|a, b| a.2.total_cmp(&b.2))
        .expect("the open panel is glass");
    assert!((rest_alpha - 1.0).abs() < 1e-4, "{rest_alpha}");

    let panel_alpha = |frame: &Frame| {
        frame
            .glass
            .iter()
            .find(|(id, _, _)| *id == panel)
            .map(|(_, alpha, _)| *alpha)
    };
    let first = frames
        .iter()
        .position(|frame| panel_alpha(frame).is_some())
        .expect("the panel shows");
    let alphas = frames[first..]
        .iter()
        .map(|frame| panel_alpha(frame).expect("the panel stays native glass once shown"))
        .collect::<Vec<_>>();
    assert!(
        alphas.iter().filter(|alpha| **alpha < 1.0 - 1e-4).count() >= 2,
        "the panel fades in as native glass over several frames: {alphas:?}"
    );
    assert!(
        alphas.windows(2).all(|pair| pair[1] >= pair[0] - 1e-4),
        "its alpha follows the fade: {alphas:?}"
    );
    assert!(
        frames.iter().all(|frame| frame.paths <= rest.paths),
        "no frame paints the panel as frost: {frames:?}"
    );
}

#[gpui::test]
fn a_fading_panel_is_frost_where_the_window_cannot_composite_glass(cx: &mut TestAppContext) {
    let (before, frames) = open_the_site_panel(cx, false);
    assert!(frames.iter().all(|frame| frame.glass.is_empty()));
    let rest = frames.last().expect("frames");
    assert!(
        rest.paths > before.paths,
        "the open panel paints its frost rim: {} before, {} open",
        before.paths,
        rest.paths
    );
}

#[gpui::test]
fn an_open_glass_panel_casts_a_soft_shadow_around_its_glass(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://news.example/story");
    browser.visual(cx).composite_mac_glass(true);
    crate::look::note_liquid_glass_available(true);
    browser.patch(cx, SettingsPatch::new().set("glassTintAmount", 0.5));
    browser.redraw(cx);
    let before = capture(&browser, cx);
    browser.update(cx, |view, window, cx| {
        view.handle(Msg::TogglePopover(Popover::SiteControls), window, cx)
    });
    for _ in 0..FRAMES {
        std::thread::sleep(FRAME);
        cx.executor().advance_clock(FRAME);
        cx.run_until_parked();
    }
    let rest = capture(&browser, cx);
    let (panel, _, _) = opened_glass(&before, &rest)
        .into_iter()
        .max_by(|a, b| a.2.total_cmp(&b.2))
        .expect("the open panel is glass");
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let scene = window.rendered_scene();
        let region = scene
            .liquid_glass_regions
            .iter()
            .find(|region| region.id == panel)
            .expect("the panel's glass region");
        let around: Vec<(f32, f32)> = scene
            .shadows
            .iter()
            .filter(|shadow| {
                !shadow.inset.as_bool()
                    && shadow.shape_bounds.size.width == region.bounds.size.width
                    && (shadow.shape_bounds.size.height.0 - region.bounds.size.height.0).abs() <= 1.
                    && shadow.shape_bounds.origin.x == region.bounds.origin.x
                    && shadow.shape_bounds.origin.y > region.bounds.origin.y
            })
            .map(|shadow| (shadow.blur_radius.0 / scale, shadow.color.a))
            .collect();
        let expected: Vec<(f32, f32)> = crate::primitives::glass::GLASS_SHADOW_LAYERS
            .iter()
            .map(|&(_, blur, alpha)| {
                (
                    blur * crate::primitives::glass::GLASS_SHADOW_PANEL_SCALE,
                    alpha,
                )
            })
            .collect();
        assert_eq!(around.len(), expected.len(), "{around:?}");
        for ((blur, alpha), (want_blur, want_alpha)) in around.iter().zip(&expected) {
            assert!((blur - want_blur).abs() < 0.01, "{around:?}");
            assert!((alpha - want_alpha).abs() < 0.01, "{around:?}");
        }
    });
}

fn pinned_tiles(cx: &mut TestAppContext, count: usize) -> Browser {
    let browser = Browser::open(cx);
    browser.visual(cx).composite_mac_glass(true);
    crate::look::note_liquid_glass_available(true);
    for index in 0..count {
        let tab = browser.new_tab(cx, &format!("https://tile{index}.example/"));
        browser.act(
            cx,
            Action::SetPin {
                tab,
                pin: Some(ardia_state::model::TabPin::TILE),
            },
        );
    }
    browser.new_tab(cx, "https://page.example/");
    browser.patch(cx, SettingsPatch::new().set("glassTintAmount", 0.5));
    browser.settle_rows(cx);
    browser.redraw(cx);
    browser
}

#[gpui::test]
fn toolbar_address_stays_painted_over_the_opaque_page_toolbar(cx: &mut TestAppContext) {
    let browser = pinned_tiles(cx, 1);
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set("addressBar", "toolbar"),
            from_sync: false,
        },
    );
    browser.redraw(cx);
    let field = browser.bounds(cx, "url-field").expect("address");
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let rect = field.scale(window.scale_factor());
        let region = window
            .rendered_scene()
            .liquid_glass_regions
            .iter()
            .find(|region| region.bounds == rect);
        assert!(
            region.is_none(),
            "horizontal toolbar URL pill must not punch a native glass hole through the opaque toolbar"
        );
    });
}

#[gpui::test]
fn pinned_tiles_are_one_native_glass_group_at_the_old_apps_strength(cx: &mut TestAppContext) {
    let browser = pinned_tiles(cx, 4);
    let profile = browser.profile();
    let expected_group = crate::primitives::glass::pinned_grid_glass_group(profile.as_str());
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scene = window.rendered_scene();
        let tiles: Vec<_> = scene
            .liquid_glass_regions
            .iter()
            .filter(|region| region.group_id == Some(expected_group))
            .collect();
        assert_eq!(tiles.len(), 4, "every tile is native glass");
        for tile in &tiles {
            assert!((tile.alpha - 0.5).abs() < 1e-6, "{}", tile.alpha);
            assert_eq!(tile.style, gpui::LiquidGlassStyle::InteractiveClear);
            assert!(tile.tint.is_some_and(|tint| tint.a > 0.0));
            let around: Vec<_> = scene
                .shadows
                .iter()
                .filter(|shadow| {
                    shadow
                        .knocked_out_box()
                        .is_some_and(|hole| hole == tile.bounds)
                })
                .collect();
            assert_eq!(
                around.len(),
                crate::primitives::glass::GLASS_SHADOW_LAYERS.len(),
                "each soft shadow layer is knocked out under its tile"
            );
            for shadow in around {
                let hole = shadow.knocked_out_box().expect("knocked out");
                assert!(shadow.bounds.size.width.0 > hole.size.width.0);
            }
        }
        assert!(
            scene.paths.iter().all(|path| {
                let bounds = *gpui::Primitive::from(path.clone()).bounds();
                tiles
                    .iter()
                    .all(|tile| bounds.intersect(&tile.bounds).is_empty())
            }),
            "no tile paints frost"
        );
    });
}

#[gpui::test]
fn sliding_profiles_keep_distinct_glass_groups_and_stationary_viewport_clips(
    cx: &mut TestAppContext,
) {
    let browser = pinned_tiles(cx, 1);
    let home = browser.profile();
    browser.create_profile(cx, "Work", Some(ardia_theme::ProfileColor::Green));
    let work = browser
        .state()
        .profile_order
        .iter()
        .find(|p| **p != home)
        .cloned()
        .expect("the work profile");
    browser.switch_profile(cx, &work);
    for index in 0..2 {
        let tab = browser.new_tab(cx, &format!("https://work{index}.example/"));
        browser.act(
            cx,
            Action::SetPin {
                tab,
                pin: Some(ardia_state::model::TabPin::TILE),
            },
        );
    }
    browser.switch_profile(cx, &home);
    browser.settle_rows(cx);
    browser.redraw(cx);

    let pages_bounds = browser.drawn(cx, "sidebar-pages");
    let home_group = crate::primitives::glass::pinned_grid_glass_group(home.as_str());
    let work_group = crate::primitives::glass::pinned_grid_glass_group(work.as_str());
    assert_ne!(home_group, work_group);

    let sidebar = browser.drawn(cx, "sidebar");
    let at = sidebar.center();
    let swipe_event = |dx: f32, gesture_phase: gpui::ScrollPhase| gpui::ScrollEvent {
        position: at,
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(dx), gpui::px(0.0))),
        gesture_phase,
        ..gpui::ScrollEvent::default()
    };
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(at, None, gpui::Modifiers::none());
    visual.simulate_event(swipe_event(0.0, gpui::ScrollPhase::Began));
    for _ in 0..6 {
        visual.simulate_event(swipe_event(-25.0, gpui::ScrollPhase::Changed));
    }
    visual.run_until_parked();
    browser.redraw(cx);

    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let expected_mask = pages_bounds.scale(scale);
        let scene = window.rendered_scene();
        let home_tiles: Vec<_> = scene
            .liquid_glass_regions
            .iter()
            .filter(|r| r.group_id == Some(home_group))
            .collect();
        let work_tiles: Vec<_> = scene
            .liquid_glass_regions
            .iter()
            .filter(|r| r.group_id == Some(work_group))
            .collect();
        assert_eq!(home_tiles.len(), 1, "home tile visible mid-swipe");
        assert!(!work_tiles.is_empty(), "work tile visible mid-swipe");
        for tile in home_tiles.into_iter().chain(work_tiles) {
            assert_eq!(tile.content_mask, expected_mask);
        }
    });
}
