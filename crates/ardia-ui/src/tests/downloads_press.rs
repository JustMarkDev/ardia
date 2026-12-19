use ardia_state::TabId;
use ardia_state::windows::Popover;
use gpui::{Modifiers, MouseButton, TestAppContext};

use super::support::{InWindow, MacGlass, SteppedClock};
use super::support::{page_holds_focus, popover};
use crate::mock::HostCall;
use crate::msg::{MenuTarget, Msg};
use crate::site::SitePage;
use crate::site::model::PermissionAsk;
use crate::tests::support::Browser;
use crate::tests::usage_sharing::sharing_on;

fn open_downloads_as_a_download_does(browser: &Browser, cx: &mut TestAppContext) {
    browser.upsert_download(
        cx,
        ardia_state::downloads::Download {
            id: ardia_state::DownloadId::new("image-1"),
            url: "https://images.example/1.png".into(),
            filename: "1.png".into(),
            path: "/tmp/1.png".into(),
            state: ardia_state::downloads::DownloadState::Finished,
            failure_reason: None,
            paused: false,
            dangerous: None,
            received: 25.0,
            total: 25.0,
            speed: 0.0,
            mime_type: "image/png".into(),
            profile: None,
            off_the_record: None,
            staging: None,
            start_time: None,
            file: None,
            extra: Default::default(),
        },
    );
    browser.set_popover(cx, Some(Popover::Downloads));
    browser.redraw(cx);
    assert!(browser.bounds(cx, "downloads-popover").is_some());
}

fn press(browser: &Browser, cx: &mut TestAppContext, at: gpui::Point<gpui::Pixels>) {
    let mut visual = browser.visual(cx);
    visual.simulate_click(at, Modifiers::none());
    visual.run_until_parked();
}

#[gpui::test]
fn a_press_on_the_page_goes_through_the_downloads_panel_and_closes_it(cx: &mut TestAppContext) {
    let sharing = sharing_on("downloads-press-page");
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://images.example/");
    let raw = std::ptr::NonNull::<u32>::dangling().as_ptr() as usize;
    browser.host.set_native_views(
        tab,
        Some(ardia_engine::NativeViewHandle(raw as *mut std::ffi::c_void)),
        None,
    );
    open_downloads_as_a_download_does(&browser, cx);
    let page = browser.drawn(cx, "page");
    assert!(
        cx.hit_test_native_view(browser.handle.into(), page.center())
            .is_some(),
        "the next download button on the page takes the press"
    );
    let _ = sharing.taken();
    press(&browser, cx, page.center());
    assert_eq!(popover(&browser), None);
    assert_eq!(sharing.take_one("downloads_panel_press_closes"), 1);
}

#[gpui::test]
fn a_permission_prompt_answers_on_the_first_press_while_the_downloads_panel_shows(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://images.example/");
    open_downloads_as_a_download_does(&browser, cx);
    browser.host.set_site_page(
        tab,
        Some(SitePage {
            permission: Some(PermissionAsk {
                id: "p1".into(),
                origin: "https://images.example".into(),
                permissions: vec!["multipleDownloads".into()],
            }),
            ..SitePage::default()
        }),
    );
    browser.redraw(cx);
    browser.click(cx, "prompt-allow");
    assert!(browser.host.calls().iter().any(|call| matches!(
        call,
        HostCall::Permission { request, result: ardia_engine::PermissionResult::Accept, .. }
            if request == "p1"
    )));
    assert_eq!(popover(&browser), None);
}

#[gpui::test]
fn the_press_on_the_downloads_button_that_closes_the_panel_does_not_reopen_it(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    open_downloads_as_a_download_does(&browser, cx);
    browser.click(cx, "downloads-button");
    assert_eq!(popover(&browser), None);
    browser.click(cx, "downloads-button");
    assert_eq!(popover(&browser), Some(Popover::Downloads));
    browser.click(cx, "downloads-button");
    assert_eq!(popover(&browser), None);
}

#[gpui::test]
fn a_right_press_that_closed_the_panel_does_not_swallow_the_next_click_on_the_button(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    open_downloads_as_a_download_does(&browser, cx);
    let button = browser.drawn(cx, "downloads-button");
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(button.center(), MouseButton::Right, Modifiers::none());
    visual.simulate_mouse_up(button.center(), MouseButton::Right, Modifiers::none());
    visual.run_until_parked();
    assert_eq!(popover(&browser), None);
    browser.keys(cx, "escape");
    browser.click(cx, "downloads-button");
    assert_eq!(popover(&browser), Some(Popover::Downloads));
}

#[gpui::test]
fn a_press_on_the_button_that_slid_off_does_not_swallow_the_next_click(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    open_downloads_as_a_download_does(&browser, cx);
    let button = browser.drawn(cx, "downloads-button");
    let page = browser.drawn(cx, "page");
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(button.center(), MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_up(page.center(), MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    assert_eq!(popover(&browser), None);
    browser.click(cx, "downloads-button");
    assert_eq!(popover(&browser), Some(Popover::Downloads));
}

fn attach_and_focus_page(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) {
    let raw = std::ptr::NonNull::<u32>::dangling().as_ptr() as usize;
    browser.host.set_native_views(
        tab.clone(),
        Some(ardia_engine::NativeViewHandle(raw as *mut std::ffi::c_void)),
        None,
    );
    browser.redraw(cx);
    let focused = browser.update(cx, |view, window, cx| view.natives.focus(tab, window, cx));
    assert!(focused, "the page's native view takes focus");
    assert!(page_holds_focus(browser, cx, tab));
}

#[gpui::test]
fn opening_downloads_in_arc_sidebar_keeps_page_focus_and_passes_clicks_through(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new().set("addressBar", "sidebar"),
    );
    let tab = browser.new_tab(cx, "https://images.example/");
    attach_and_focus_page(&browser, cx, &tab);
    open_downloads_as_a_download_does(&browser, cx);
    let panel = browser.drawn(cx, "downloads-popover");
    assert!(
        f32::from(panel.origin.y) > 300.0,
        "in ArcSidebar the Downloads panel opens in the bottom-left corner"
    );
    assert!(
        page_holds_focus(&browser, cx, &tab),
        "auto-opening Downloads must not steal focus from the page"
    );
    let page = browser.drawn(cx, "page");
    assert!(
        cx.hit_test_native_view(browser.handle.into(), page.center())
            .is_some(),
        "a click on the page outside the panel reaches the native view in one click"
    );
    press(&browser, cx, page.center());
    assert_eq!(popover(&browser), None);
    assert!(
        page_holds_focus(&browser, cx, &tab),
        "dismissing Downloads by clicking the page keeps focus on the page"
    );
}

#[gpui::test]
fn clicking_inside_downloads_keeps_it_open_and_escape_closes_it_when_window_focused(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://images.example/");
    attach_and_focus_page(&browser, cx, &tab);
    open_downloads_as_a_download_does(&browser, cx);
    let panel = browser.drawn(cx, "downloads-popover");
    let header_point = gpui::point(
        panel.origin.x + gpui::px(24.0),
        panel.origin.y + gpui::px(14.0),
    );
    press(&browser, cx, header_point);
    assert_eq!(
        popover(&browser),
        Some(Popover::Downloads),
        "clicking inside the Downloads panel keeps it open"
    );
    assert!(
        page_holds_focus(&browser, cx, &tab),
        "clicking inside the Downloads panel does not steal keyboard focus from the page"
    );
    let plain = Browser::open(cx);
    open_downloads_as_a_download_does(&plain, cx);
    plain.keys(cx, "escape");
    assert_eq!(
        popover(&plain),
        None,
        "Escape closes the Downloads panel when the window has focus"
    );
}

#[gpui::test]
fn a_press_outside_a_download_row_menu_closes_only_the_menu(cx: &mut TestAppContext) {
    let sharing = sharing_on("downloads-row-menu");
    let browser = Browser::open(cx);
    let _tab = browser.new_tab(cx, "https://images.example/");
    open_downloads_as_a_download_does(&browser, cx);
    let panel = browser.drawn(cx, "downloads-popover");
    let menu_at = gpui::point(
        panel.origin.x + panel.size.width - gpui::px(8.0),
        panel.origin.y + gpui::px(40.0),
    );
    browser.update(cx, |view, window, cx| {
        view.handle(
            Msg::Menu(Some((MenuTarget::Download("image-1".into()), menu_at))),
            window,
            cx,
        );
    });
    browser.redraw(cx);
    let page = browser.drawn(cx, "page");
    let _ = sharing.taken();
    press(&browser, cx, page.center());
    let menu_open = browser.update(cx, |view, _, _| view.ui.menu.is_some());
    assert!(
        !menu_open,
        "the outside press closes the row's context menu"
    );
    assert_eq!(
        popover(&browser),
        Some(Popover::Downloads),
        "while a row's context menu is open, an outside press belongs to the menu"
    );
    assert_eq!(
        sharing.take_one("downloads_panel_press_closes"),
        0,
        "closing the row's context menu is not a press-through close of the Downloads panel"
    );
    press(&browser, cx, page.center());
    assert_eq!(popover(&browser), None);
    assert_eq!(sharing.take_one("downloads_panel_press_closes"), 1);
}

#[gpui::test]
fn a_press_on_the_close_confirmation_dialog_keeps_the_downloads_panel_open(
    cx: &mut TestAppContext,
) {
    let sharing = sharing_on("downloads-confirm-close");
    let browser = Browser::open(cx);
    let _tab = browser.new_tab(cx, "https://images.example/");
    open_downloads_as_a_download_does(&browser, cx);
    browser.update(cx, |view, _, cx| {
        view.confirm_close = true;
        cx.notify();
    });
    browser.redraw(cx);
    let _ = sharing.taken();
    browser.click(cx, "close-downloads-cancel");
    let confirming = browser.update(cx, |view, _, _| view.confirm_close);
    assert!(!confirming, "Keep Window closes the confirmation dialog");
    assert_eq!(
        popover(&browser),
        Some(Popover::Downloads),
        "pressing the close-confirmation dialog does not dismiss the Downloads panel"
    );
    assert_eq!(
        sharing.take_one("downloads_panel_press_closes"),
        0,
        "pressing the close-confirmation dialog is not a press-through close of Downloads"
    );
    let page = browser.drawn(cx, "page");
    press(&browser, cx, page.center());
    assert_eq!(popover(&browser), None);
    assert_eq!(sharing.take_one("downloads_panel_press_closes"), 1);
}

type Surface = (String, Option<[[f32; 2]; 3]>, [f32; 4]);

fn downloads_surfaces(cx: &mut TestAppContext, glass: bool) -> Vec<Surface> {
    let browser = Browser::open(cx);
    let mut visual = browser.visual(cx);
    visual.set_composites_visual_effects(true);
    visual.composite_mac_glass(glass);
    crate::look::note_liquid_glass_available(glass);
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new().set("glassTintAmount", 0.5),
    );
    let _clock = SteppedClock::start();
    open_downloads_as_a_download_does(&browser, cx);
    crate::sidebar::motion_clock::advance(std::time::Duration::from_millis(150));
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let scene = window.rendered_scene().flatten_groups();
        let frame = |bounds: gpui::Bounds<gpui::ScaledPixels>| {
            [
                bounds.origin.x.0 / scale,
                bounds.origin.y.0 / scale,
                bounds.size.width.0 / scale,
                bounds.size.height.0 / scale,
            ]
        };
        let width = crate::popovers::downloads::WIDTH;
        let body = scene
            .visual_effect_regions
            .iter()
            .filter(|region| region.triangle.is_none())
            .map(|region| frame(region.bounds))
            .chain(
                scene
                    .liquid_glass_regions
                    .iter()
                    .filter(|region| region.triangle.is_none())
                    .map(|region| frame(region.bounds)),
            )
            .find(|rect| (rect[2] - width).abs() <= 1.)
            .expect("panel backdrop");
        let rims = scene
            .paths
            .iter()
            .map(|path| frame(path.painted_bounds()))
            .filter(|r| {
                (r[2] - body[2]).abs() <= 4.
                    && r[3] >= body[3] + crate::popovers::downloads::ARROW_HEIGHT - 1.
            })
            .count();
        assert_eq!(
            rims, 1,
            "one outline must enclose both the panel and the pointer"
        );
        if !glass {
            let pointer = scene
                .visual_effect_regions
                .iter()
                .find(|layer| layer.triangle.is_some())
                .expect("pointer backdrop");
            let panel = scene
                .visual_effect_regions
                .iter()
                .find(|layer| frame(layer.bounds) == body)
                .unwrap();
            let [x, y, w, h] = frame(pointer.bounds);
            let panel = &panel.layers.as_ref().expect("panel layers").gradients;
            let arrow = &pointer.layers.as_ref().expect("pointer layers").gradients;
            assert!(!panel.is_empty());
            let progress = |g: &gpui::BackdropGradient, x: f32, y: f32| {
                let [sx, sy] = g.start_point();
                let [ex, ey] = g.end_point();
                let (dx, dy) = (ex - sx, ey - sy);
                ((x - sx) * dx + (1. - y - sy) * dy) / (dx * dx + dy * dy)
            };
            for (a, b) in [(arrow.base, panel.base), (arrow.overlay, panel.overlay)] {
                assert_eq!(a.is_some(), b.is_some());
                if let (Some(a), Some(b)) = (a, b) {
                    assert_eq!(a.colors(), b.colors());
                    assert_eq!(a.locations(), b.locations());
                    for [u, v] in pointer.triangle.unwrap() {
                        let x = (x + u * w - body[0]) / body[2];
                        let y = (y + v * h - body[1]) / body[3];
                        assert!(
                            (progress(&a, u, v) - progress(&b, x, y)).abs() < 0.01,
                            "the gradient continues through the pointer at {u}, {v}"
                        );
                    }
                }
            }
        }
        let materials = scene.visual_effect_regions.iter().map(|region| {
            (
                format!(
                    "material {:?} {:?} {:?} {:?}",
                    region.material, region.state, region.blending, region.appearance
                ),
                region.triangle,
                frame(region.bounds),
            )
        });
        let glasses = scene.liquid_glass_regions.iter().map(|region| {
            (
                format!("glass {:?} {:?}", region.style, region.tint),
                region.triangle,
                frame(region.bounds),
            )
        });
        materials.chain(glasses).collect()
    })
}

fn assert_the_arrow_matches_the_panel(surfaces: &[Surface], kind: &str) {
    let arrow = surfaces
        .iter()
        .find(|(_, triangle, _)| triangle.is_some())
        .unwrap_or_else(|| panic!("the arrow is a {kind} triangle, not a flat fill: {surfaces:?}"));
    let [x, y, w, h] = arrow.2;
    let body = surfaces
        .iter()
        .find(|(look, triangle, [left, _, width, _])| {
            triangle.is_none() && look.starts_with(kind) && *left <= x && x + w <= left + width
        })
        .unwrap_or_else(|| panic!("the panel shows the {kind}: {surfaces:?}"));
    assert_eq!(
        arrow.0, body.0,
        "the arrow and the panel show the same {kind} in every window state"
    );
    let [_, top, _, height] = body.2;
    let above = y + h / 2.0 < top;
    assert!(
        above || y + h / 2.0 > top + height,
        "the arrow sits outside the panel: {arrow:?} {body:?}"
    );
    let corners = arrow.1.expect("a triangle");
    let xs = corners.map(|[u, _]| x + w * u);
    let inset = ardia_theme::tokens::radius::card();
    let [left, _, width, _] = body.2;
    let ys = corners.map(|[_, v]| y + h * v);
    let tip_at = (0..3)
        .find(|&index| {
            let (a, b) = ((index + 1) % 3, (index + 2) % 3);
            (ys[a] - ys[b]).abs() < 0.01 && (ys[index] - ys[a]).abs() >= 0.01
        })
        .unwrap_or_else(|| panic!("an arrow has a flat base and a tip: {corners:?}"));
    let (tip, base) = (ys[tip_at], ys[(tip_at + 1) % 3]);
    let edge = if above { top } else { top + height };
    let depth = crate::popovers::downloads::ARROW_HEIGHT;
    let tolerance = if kind == "glass" { 0.001 } else { 0.51 };
    assert!(
        (base - edge).abs() <= tolerance,
        "the pointer meets the panel without overlapping: base {base}, edge {edge}"
    );
    assert!(
        ((tip - edge).abs() - depth).abs() <= 0.51,
        "the tip points {depth} away from the edge, toward the button: {tip} {edge}"
    );
    let fraction = (edge - tip) / (base - tip);
    for x in xs {
        let crossing = xs[tip_at] + (x - xs[tip_at]) * fraction;
        assert!(
            (left + inset - 0.51..=left + width - inset + 0.51).contains(&crossing),
            "pointer meets the straight edge at {crossing}: {xs:?} {body:?}"
        );
    }
    assert_eq!(
        (tip < base),
        above,
        "the arrow's tip points at the Downloads button"
    );
}

#[gpui::test]
fn the_downloads_arrow_shows_the_panel_material_inside_its_triangle(cx: &mut TestAppContext) {
    let surfaces = downloads_surfaces(cx, false);
    assert_the_arrow_matches_the_panel(&surfaces, "material");
}

#[gpui::test]
fn the_downloads_arrow_shows_the_panel_glass_inside_its_triangle(cx: &mut TestAppContext) {
    let surfaces = downloads_surfaces(cx, true);
    assert_the_arrow_matches_the_panel(&surfaces, "glass");
}

const ARROW_TIP_INSET: f32 = 6.0;

type ArrowTriangle = ([f32; 4], [[f32; 2]; 3]);

fn arrow_triangle(browser: &Browser, cx: &mut TestAppContext) -> Option<ArrowTriangle> {
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let scene = window.rendered_scene().flatten_groups();
        let frame = |bounds: gpui::Bounds<gpui::ScaledPixels>| {
            [
                bounds.origin.x.0 / scale,
                bounds.origin.y.0 / scale,
                bounds.size.width.0 / scale,
                bounds.size.height.0 / scale,
            ]
        };
        scene
            .visual_effect_regions
            .iter()
            .filter_map(|region| Some((frame(region.bounds), region.triangle?)))
            .chain(
                scene
                    .liquid_glass_regions
                    .iter()
                    .filter_map(|region| Some((frame(region.bounds), region.triangle?))),
            )
            .next()
    })
}

fn assert_the_arrow_points_at_the_button_clear_of_the_corners(
    browser: &Browser,
    cx: &mut TestAppContext,
) {
    let button = browser.drawn(cx, "downloads-button");
    let panel = browser.drawn(cx, "downloads-popover");
    let ([frame_x, _, frame_w, _], corners) =
        arrow_triangle(browser, cx).expect("centered pointer");
    let xs = corners.map(|[u, _]| frame_x + frame_w * u);
    let tip = xs[1];
    let (x, w) = (xs[0], xs[2] - xs[0]);
    assert!(
        (tip - (x + w / 2.0)).abs() <= 0.5,
        "the arrow is symmetric: tip {tip}, base {x}..{}",
        x + w
    );
    let (inner_left, inner_right) = (
        f32::from(button.left()) + ARROW_TIP_INSET,
        f32::from(button.right()) - ARROW_TIP_INSET,
    );
    assert!(
        (inner_left..=inner_right).contains(&tip),
        "the arrow's tip at {tip} points into the Downloads button {inner_left}..{inner_right}"
    );
    let corner = ardia_theme::tokens::radius::card();
    let (left, right) = (f32::from(panel.left()), f32::from(panel.right()));
    assert!(
        x >= left + corner - 0.5 && x + w <= right - corner + 0.5,
        "the arrow's base {x}..{} sits on the panel's straight edge {}..{}, clear of its rounded corners",
        x + w,
        left + corner,
        right - corner
    );
}

#[gpui::test]
fn downloads_at_the_window_corner_keep_their_rounded_edge(cx: &mut TestAppContext) {
    use crate::host::UiHost;
    for native in [false, true] {
        let browser = Browser::open_with(cx, |host| {
            let window = host
                .store()
                .snapshot()
                .windows
                .keys()
                .next()
                .unwrap()
                .clone();
            host.dispatch(ardia_state::Action::SetWindowFrame {
                window,
                frame: Some(ardia_state::model::Frame::new(0.0, 0.0, 1280.0, 800.0)),
                maximized: false,
                fitted: false,
            });
        });
        browser.host.set_native_popovers(native);
        browser.patch(
            cx,
            ardia_state::settings::SettingsPatch::new().set("addressBar", "sidebar"),
        );
        browser.redraw(cx);
        let mut visual = browser.visual(cx);
        visual.set_composites_visual_effects(true);
        crate::look::note_liquid_glass_available(false);
        let _clock = SteppedClock::start();
        open_downloads_as_a_download_does(&browser, cx);
        crate::sidebar::motion_clock::advance(std::time::Duration::from_millis(150));
        browser.redraw(cx);
        let button = browser.drawn(cx, "downloads-button");
        let panel = browser.drawn(cx, "downloads-popover");
        let footer = browser.drawn(cx, "downloads-view-all");
        for inset in [
            footer.left() - panel.left(),
            panel.right() - footer.right(),
            panel.bottom() - footer.bottom(),
        ] {
            assert!(
                (f32::from(inset) - ardia_theme::layout::panel::ROW_INSET).abs() <= 0.5,
                "unexpected footer inset {inset:?}"
            );
        }
        assert!(arrow_triangle(&browser, cx).is_none());
        assert!(panel.left() <= button.center().x && panel.right() >= button.center().x);
        assert!(
            (f32::from(button.top() - panel.bottom()) - ardia_theme::layout::panel::ROW_INSET)
                .abs()
                <= 0.5
        );
        assert!(
            !browser
                .host
                .calls()
                .iter()
                .any(|call| matches!(call, HostCall::ShowPopover(_)))
        );
        if native {
            for (address_bar, fallback) in [("toolbar", false), ("sidebar", true)] {
                browser.patch(
                    cx,
                    ardia_state::settings::SettingsPatch::new().set("addressBar", address_bar),
                );
                browser.redraw(cx);
                assert_eq!(popover(&browser), Some(Popover::Downloads));
                assert_eq!(browser.bounds(cx, "downloads-popover").is_some(), fallback);
                assert_eq!(
                    browser.view(cx, |view| view.native_popovers.is_open()),
                    !fallback
                );
            }
        }
    }
}

#[gpui::test]
fn the_header_downloads_arrow_points_at_its_button_clear_of_the_corner(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let mut visual = browser.visual(cx);
    visual.set_composites_visual_effects(true);
    crate::look::note_liquid_glass_available(false);
    let _clock = SteppedClock::start();
    open_downloads_as_a_download_does(&browser, cx);
    crate::sidebar::motion_clock::advance(std::time::Duration::from_millis(150));
    browser.redraw(cx);
    assert_the_arrow_points_at_the_button_clear_of_the_corners(&browser, cx);
}

#[gpui::test]
fn the_right_sidebar_downloads_panel_preserves_the_corner_near_the_button(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new().set("sidebarSide", "right"),
    );
    browser.redraw(cx);
    let mut visual = browser.visual(cx);
    visual.set_composites_visual_effects(true);
    crate::look::note_liquid_glass_available(false);
    let _clock = SteppedClock::start();
    open_downloads_as_a_download_does(&browser, cx);
    crate::sidebar::motion_clock::advance(std::time::Duration::from_millis(150));
    browser.redraw(cx);
    let button = browser.drawn(cx, "downloads-button");
    let panel = browser.drawn(cx, "downloads-popover");
    assert!(arrow_triangle(&browser, cx).is_none());
    assert!(panel.left() <= button.center().x && panel.right() >= button.center().x);
    assert!(
        (f32::from(panel.top() - button.bottom()) - ardia_theme::layout::panel::ROW_INSET).abs()
            <= 0.5
    );
}

struct DrawnAsLinux;

impl DrawnAsLinux {
    fn on() -> DrawnAsLinux {
        crate::window::caption_buttons::draw_as(Some(ardia_state::shortcuts::Platform::Linux));
        DrawnAsLinux
    }
}

impl Drop for DrawnAsLinux {
    fn drop(&mut self) {
        crate::window::caption_buttons::draw_as(None);
    }
}

fn assert_the_arrow_touches_the_button(browser: &Browser, cx: &mut TestAppContext, case: &str) {
    let button = browser.drawn(cx, "downloads-button");
    let ([frame_x, frame_y, frame_w, frame_h], corners) =
        arrow_triangle(browser, cx).expect("centered pointer");
    let [u, v] = corners[1];
    let (tip_x, tip_y) = (frame_x + frame_w * u, frame_y + frame_h * v);
    let centre = f32::from(button.center().x);
    assert!(
        (tip_x - centre).abs() <= 0.5,
        "{case}: the arrow's tip at x {tip_x} sits over the Downloads button's centre {centre}"
    );
    let gap = crate::popovers::downloads::ARROW_GAP * crate::scale::current();
    let edge = if v < 0.5 {
        f32::from(button.bottom()) + gap
    } else {
        f32::from(button.top()) - gap
    };
    assert!(
        (tip_y - edge).abs() <= 1.0,
        "{case}: the arrow's tip at y {tip_y} meets the Downloads button's edge {edge}"
    );
}

fn open_downloads_in(
    cx: &mut TestAppContext,
    settings: &[(&'static str, &'static str)],
    case: &str,
) {
    let mut patch = ardia_state::settings::SettingsPatch::new();
    for (key, value) in settings {
        patch = patch.set(key, *value);
    }
    open_downloads_with(cx, patch, None, case);
}

fn open_downloads_with(
    cx: &mut TestAppContext,
    patch: ardia_state::settings::SettingsPatch,
    size: Option<gpui::Size<gpui::Pixels>>,
    case: &str,
) {
    let browser = Browser::open(cx);
    browser.patch(cx, patch);
    if let Some(size) = size {
        cx.simulate_window_resize(browser.handle.into(), size);
    }
    browser.redraw(cx);
    let mut visual = browser.visual(cx);
    visual.set_composites_visual_effects(true);
    crate::look::note_liquid_glass_available(false);
    let _clock = SteppedClock::start();
    open_downloads_as_a_download_does(&browser, cx);
    crate::sidebar::motion_clock::advance(std::time::Duration::from_millis(150));
    browser.redraw(cx);
    assert_the_arrow_touches_the_button(&browser, cx, case);
}

#[gpui::test]
fn the_tab_strip_downloads_arrow_points_at_its_button_beside_the_window_controls(
    cx: &mut TestAppContext,
) {
    let _linux = DrawnAsLinux::on();
    for style in ["native", "hidden"] {
        open_downloads_in(
            cx,
            &[("tabLayout", "top"), ("windowButtons", style)],
            &format!("top tabs, {style} window buttons"),
        );
    }
}

#[gpui::test]
fn the_header_downloads_arrow_points_at_its_button_beside_the_header_menu(cx: &mut TestAppContext) {
    let _linux = DrawnAsLinux::on();
    for style in ["hidden", "trafficLights"] {
        for side in ["left", "right"] {
            open_downloads_in(
                cx,
                &[
                    ("addressBar", "toolbar"),
                    ("windowButtons", style),
                    ("sidebarSide", side),
                ],
                &format!("{side} sidebar, {style} window buttons"),
            );
        }
    }
}

#[gpui::test]
fn the_downloads_arrow_stays_on_its_button_in_a_narrow_window_beside_the_corner_plate(
    cx: &mut TestAppContext,
) {
    let _linux = DrawnAsLinux::on();
    open_downloads_with(
        cx,
        ardia_state::settings::SettingsPatch::new()
            .set("addressBar", "toolbar")
            .set("compactToolbar", true)
            .set("interfaceScale", 1.5),
        Some(gpui::size(gpui::px(520.0), gpui::px(700.0))),
        "a 520 px window at 150% with the compact toolbar",
    );
}
