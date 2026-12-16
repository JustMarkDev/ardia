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
    let ys = corners.map(|[_, v]| y + h * v);
    let tip_at = (0..3)
        .find(|&index| {
            let (a, b) = ((index + 1) % 3, (index + 2) % 3);
            (ys[a] - ys[b]).abs() < 0.01 && (ys[index] - ys[a]).abs() >= 0.01
        })
        .unwrap_or_else(|| panic!("an arrow has a flat base and a tip: {corners:?}"));
    let (tip, base) = (ys[tip_at], ys[(tip_at + 1) % 3]);
    let edge = if above { top } else { top + height };
    let depth =
        crate::popovers::downloads::ARROW_HEIGHT + crate::popovers::downloads::ARROW_OVERLAP;
    assert!(
        (base - edge).abs() <= crate::popovers::downloads::ARROW_OVERLAP + 0.01,
        "the arrow's base sits on the panel's edge: base {base}, edge {edge}"
    );
    assert!(
        (tip - base).abs() > depth * 0.9 && (tip - base).abs() <= depth + 0.01,
        "the tip points {depth} away from the base, toward the button: {tip} {base}"
    );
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
