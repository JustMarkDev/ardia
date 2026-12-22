use std::time::Duration;

use ardia_state::model::TabLayout;
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::Popover;
use ardia_state::{Action, TabId};
use ardia_theme::layout::panel;
use gpui::{
    AppContext as _, Bounds, Corners, Hsla, NativeViewId, Pixels, Rgba, ScaledPixels,
    TestAppContext, point, px, size,
};

use super::support::{Browser, InWindow, MacGlass, OpenWindow, SteppedClock, handle_of};
use crate::host::UiHost as _;
use crate::host_data::{ExtensionPopupView, SidePanelView};
use crate::mock::HostCall;
use crate::sidebar::motion_clock;

fn settle(browser: &Browser, cx: &mut TestAppContext) {
    for _ in 0..4 {
        motion_clock::advance(Duration::from_millis(400));
        cx.executor().advance_clock(Duration::from_millis(400));
        browser.redraw(cx);
    }
}

fn popup(size: (f32, f32)) -> ExtensionPopupView {
    ExtensionPopupView {
        extension_id: "a".into(),
        anchor: None,
        name: "Alpha".into(),
        view: Some(handle_of(0x5000)),
        size,
        content_scale: None,
        sized: true,
    }
}

fn hosted(browser: &Browser, cx: &mut TestAppContext, slot: &str) -> NativeViewId {
    let slot = TabId::new(slot);
    let owner = browser.handle.window_id();
    browser
        .handle
        .read_view(cx, |view, cx| {
            view.popup_natives
                .view_of(&slot, owner, cx)
                .map(|native| native.id())
        })
        .expect("the extension view is attached")
}

fn reaches(
    browser: &Browser,
    cx: &mut TestAppContext,
    at: gpui::Point<Pixels>,
) -> Option<NativeViewId> {
    cx.hit_test_native_view(browser.handle.into(), at)
}

fn assert_clipped_to(
    browser: &Browser,
    cx: &mut TestAppContext,
    slot: &str,
    body: Bounds<Pixels>,
    corners: Corners<Pixels>,
    case: &str,
) {
    let view = hosted(browser, cx, slot);
    assert_eq!(
        reaches(browser, cx, body.center()),
        Some(view),
        "{case}: the view still takes input in its middle"
    );
    let slot = TabId::new(slot);
    assert_eq!(
        browser
            .handle
            .read_with(cx, |view, cx| view.popup_natives.corners(&slot, cx))
            .expect("open"),
        Some(corners),
        "{case}: the platform clips the view to the card's corners"
    );
    let (rounds_visible_clip, hole, scale) = painted_hole(browser, cx, view);
    assert!(
        rounds_visible_clip,
        "{case}: GPUI rounds the hole it cuts for the view"
    );
    assert_eq!(
        hole,
        corners.scale(scale),
        "{case}: the hole GPUI cuts follows the card's corners"
    );
}

fn painted_hole(
    browser: &Browser,
    cx: &mut TestAppContext,
    view: NativeViewId,
) -> (bool, Corners<ScaledPixels>, f32) {
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let painted = window
            .rendered_scene()
            .attached_native_views()
            .find(|painted| painted.id == view)
            .map(|painted| (painted.round_visible_clip, painted.hole_corner_radii))
            .expect("the extension view is painted");
        (painted.0, painted.1, window.scale_factor())
    })
}

fn popup_body(browser: &Browser, cx: &mut TestAppContext) -> Bounds<Pixels> {
    let card = browser.drawn(cx, "extension-popup");
    let border = px(0.5);
    Bounds::from_corners(
        point(card.left() + border, card.top() + border),
        point(card.right() - border, card.bottom() - border),
    )
}

#[gpui::test]
fn split_site_extension_uses_the_clicked_tile_and_its_tab(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open_with(cx, |host| {
        host.set_extensions(vec![crate::host_data::ExtensionItem {
            id: "a".into(),
            name: "Alpha".into(),
            enabled: true,
            pinned: true,
            ..Default::default()
        }]);
        host.dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("addressBar", "toolbar")
                .set("addressBarButtons", "always"),
            from_sync: false,
        });
    });
    let left = browser.new_tab(cx, "https://left.test/");
    let right = browser.new_tab(cx, "https://right.test/");
    browser.split_tabs(
        cx,
        vec![left.clone(), right],
        ardia_state::model::Orientation::Horizontal,
    );
    browser.act(cx, Action::ActivateTab { tab: left.clone() });
    browser.redraw(cx);
    crate::popovers::extensions::record_anchor(
        &browser.window,
        "a",
        Bounds::new(point(px(900.0), px(4.0)), size(px(24.0), px(24.0))),
    );
    browser.set_popover(cx, Some(Popover::SiteControls));
    settle(&browser, cx);
    let tile = browser.drawn(cx, "site-extension:a");
    browser.click_at(cx, tile.center());
    assert!(browser.host.calls().contains(&HostCall::Extension {
        tab: left,
        extension: "a".into(),
    }));
    browser.host.set_extension_popup(
        browser.window.clone(),
        Some(ExtensionPopupView {
            anchor: Some(browser.host.take_extension_anchor().expect("tile anchor")),
            ..popup((150.0, 100.0))
        }),
    );
    settle(&browser, cx);
    let popup = browser.drawn(cx, "extension-popup");
    assert!(popup.top() > tile.center().y);
    assert!(popup.right() <= tile.right());
}

#[gpui::test]
fn native_site_extension_uses_the_native_tile_bounds(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open_with(cx, |host| {
        host.set_extensions(vec![crate::host_data::ExtensionItem {
            id: "a".into(),
            name: "Alpha".into(),
            enabled: true,
            ..Default::default()
        }]);
        host.set_native_popovers(true);
    });
    let tab = browser.new_tab(cx, "https://left.test/");
    browser.set_popover(cx, Some(Popover::SiteControls));
    browser.redraw(cx);
    let event =
        crate::native_popover::PopoverEvent::parse("press-at:[200,80,30,20]:site-extension:a")
            .expect("native extension event");
    browser.host.popover_event(event);
    cx.run_until_parked();
    assert!(browser.host.calls().contains(&HostCall::Extension {
        tab,
        extension: "a".into(),
    }));
    browser.host.set_extension_popup(
        browser.window.clone(),
        Some(ExtensionPopupView {
            anchor: Some(
                browser
                    .host
                    .take_extension_anchor()
                    .expect("native tile anchor"),
            ),
            ..popup((150.0, 100.0))
        }),
    );
    settle(&browser, cx);
    let anchored = browser.drawn(cx, "extension-popup");
    assert!((f32::from(anchored.right()) - 230.0).abs() <= 1.0);
    assert!(
        (f32::from(anchored.top()) - 100.0 - crate::popovers::extensions::POPUP_GAP).abs() <= 1.0
    );
    browser
        .host
        .set_extension_popup(browser.window.clone(), None);
    browser
        .host
        .set_extension_popup(browser.window.clone(), Some(popup((150.0, 100.0))));
    settle(&browser, cx);
    assert_ne!(browser.drawn(cx, "extension-popup"), anchored);
}

#[gpui::test]
fn the_extension_popup_receives_clicks_over_the_new_tab_search_box(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    for layout in [TabLayout::Sidebar, TabLayout::Top] {
        let browser = Browser::open(cx);
        browser.act(
            cx,
            Action::SetTabLayout {
                window: Some(browser.window.clone()),
                layout,
            },
        );
        browser.keys(cx, "cmd-t");
        browser
            .host
            .set_extension_popup(browser.window.clone(), Some(popup((480.0, 500.0))));
        settle(&browser, cx);
        assert!(browser.view(cx, |view| view.panel.is_hero()));
        let search = browser.drawn(cx, "command-panel");
        let body = popup_body(&browser, cx);
        assert!(body.intersects(&search));
        let overlap = body.intersect(&search).center();
        let view = hosted(&browser, cx, "extension-popup");
        assert_eq!(reaches(&browser, cx, overlap), Some(view));
        let exposed = point(search.left() + px(24.0), search.center().y);
        assert!(!body.contains(&exposed));
        browser.click_at(cx, exposed);
        settle(&browser, cx);
        assert!(browser.bounds(cx, "extension-popup").is_none());
        assert!(browser.bounds(cx, "command-panel").is_some());
    }
}

#[gpui::test]
fn the_extension_popup_stays_above_liquid_glass_new_tab_search(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    for layout in [TabLayout::Sidebar, TabLayout::Top] {
        let browser = Browser::open(cx);
        let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
        visual.composite_mac_glass(true);
        browser.act(
            &mut visual,
            Action::SetTabLayout {
                window: Some(browser.window.clone()),
                layout,
            },
        );
        browser.keys(&mut visual, "cmd-t");
        browser
            .host
            .set_extension_popup(browser.window.clone(), Some(popup((480.0, 500.0))));
        for _ in 0..4 {
            motion_clock::advance(Duration::from_millis(400));
            visual.executor().advance_clock(Duration::from_millis(400));
            browser.redraw(&mut visual);
        }
        assert!(browser.view(&mut visual, |view| view.panel.is_hero()));
        let search = browser.drawn(&mut visual, "command-panel");
        let body = popup_body(&browser, &mut visual);
        assert!(body.intersects(&search));
        let overlap = body.intersect(&search).center();
        let view = hosted(&browser, &mut visual, "extension-popup");
        assert_eq!(reaches(&browser, &mut visual, overlap), Some(view));
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let scene = window.rendered_scene();
            let scale = window.scale_factor();
            let view_order = scene
                .attached_native_views()
                .find(|painted| painted.id == view)
                .map(|painted| painted.order)
                .expect("extension popup native view painted");
            let overlap_scaled = Bounds {
                origin: point(
                    ScaledPixels(f32::from(overlap.x) * scale),
                    ScaledPixels(f32::from(overlap.y) * scale),
                ),
                size: size(ScaledPixels(1.0), ScaledPixels(1.0)),
            };
            assert!(
                !scene.paints_above(view_order, overlap_scaled),
                "no GPUI layer paints above the extension popup"
            );
            assert!(
                scene
                    .liquid_glass_regions
                    .iter()
                    .filter(|region| region.bounds.intersects(&overlap_scaled))
                    .all(|region| region.order < view_order),
                "command-panel liquid glass stays below the extension popup"
            );
        });
    }
}

#[gpui::test]
fn browser_popovers_render_above_new_tab_search_and_dismiss_on_search_click(
    cx: &mut TestAppContext,
) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_resize(size(px(860.0), px(320.0)));
    browser.act(
        &mut visual,
        Action::SetTabLayout {
            window: Some(browser.window.clone()),
            layout: TabLayout::Top,
        },
    );
    browser.keys(&mut visual, "cmd-t");
    browser.set_popover(&mut visual, Some(Popover::Downloads));
    for _ in 0..4 {
        motion_clock::advance(Duration::from_millis(400));
        visual.executor().advance_clock(Duration::from_millis(400));
        browser.redraw(&mut visual);
    }
    assert!(browser.view(&mut visual, |view| view.panel.is_hero()));
    let search = browser.drawn(&mut visual, "command-panel");
    let downloads = browser.drawn(&mut visual, "downloads-popover");
    assert!(downloads.intersects(&search));
    let overlap = downloads.intersect(&search);
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let probe = point(
            ScaledPixels(f32::from(overlap.center().x) * scale),
            ScaledPixels(f32::from(overlap.center().y) * scale),
        );
        let quads = window.painted_quads();
        let search_max = quads
            .iter()
            .filter(|q| {
                q.bounds.contains(&probe)
                    && q.content_mask.bounds.contains(&probe)
                    && (q.bounds.origin.x.0 / scale - f32::from(search.origin.x)).abs() <= 4.0
                    && (q.bounds.size.width.0 / scale - f32::from(search.size.width)).abs() <= 4.0
            })
            .map(|q| q.order)
            .max()
            .expect("search bar painted in overlap");
        let downloads_min = quads
            .iter()
            .filter(|q| {
                q.bounds.contains(&probe)
                    && q.content_mask.bounds.contains(&probe)
                    && (q.bounds.origin.x.0 / scale - f32::from(downloads.origin.x)).abs() <= 4.0
                    && (q.bounds.size.width.0 / scale - f32::from(downloads.size.width)).abs()
                        <= 4.0
            })
            .map(|q| q.order)
            .min()
            .expect("downloads popover painted in overlap");
        assert!(
            downloads_min > search_max,
            "downloads popover ({downloads_min}) must paint above New Tab search ({search_max})"
        );
    });
    let exposed = point(search.left() + px(24.0), search.center().y);
    assert!(!downloads.contains(&exposed));
    browser.click_at(&mut visual, exposed);
    for _ in 0..4 {
        motion_clock::advance(Duration::from_millis(400));
        visual.executor().advance_clock(Duration::from_millis(400));
        browser.redraw(&mut visual);
    }
    let popover = browser.host.store().read(|state| {
        state
            .window(browser.window.as_str())
            .and_then(|w| w.chrome.popover.clone())
    });
    assert_eq!(
        popover, None,
        "clicking exposed New Tab search dismisses Downloads"
    );
}

#[gpui::test]
fn cmd_l_on_new_tab_closes_an_open_extension_popup(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    browser.keys(cx, "cmd-t");
    browser
        .host
        .set_extension_popup(browser.window.clone(), Some(popup((480.0, 500.0))));
    settle(&browser, cx);
    assert!(browser.view(cx, |view| view.panel.is_hero()));
    assert!(
        !browser
            .host
            .calls()
            .contains(&HostCall::CloseExtensionPopup(browser.window.clone()))
    );
    browser.keys(cx, "cmd-l");
    settle(&browser, cx);
    assert!(
        browser
            .host
            .calls()
            .contains(&HostCall::CloseExtensionPopup(browser.window.clone()))
    );
}

#[gpui::test]
fn closing_command_bar_ghost_stays_below_extension_popup(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    browser.act(
        cx,
        Action::SetTabLayout {
            window: Some(browser.window.clone()),
            layout: TabLayout::Top,
        },
    );
    browser.keys(cx, "cmd-l");
    motion_clock::advance(Duration::from_millis(200));
    cx.executor().advance_clock(Duration::from_millis(200));
    browser.redraw(cx);
    assert!(browser.view(cx, |view| view.panel.is_open() && !view.panel.is_hero()));
    browser.keys(cx, "escape");
    browser
        .host
        .set_extension_popup(browser.window.clone(), Some(popup((480.0, 500.0))));
    motion_clock::advance(Duration::from_millis(30));
    cx.executor().advance_clock(Duration::from_millis(30));
    browser.redraw(cx);
    let body = popup_body(&browser, cx);
    let view = hosted(&browser, cx, "extension-popup");
    if let Some(ghost) = browser.bounds(cx, "command-panel")
        && body.intersects(&ghost)
    {
        let overlap = body.intersect(&ghost).center();
        assert_eq!(reaches(&browser, cx, overlap), Some(view));
    }
    assert_eq!(reaches(&browser, cx, body.center()), Some(view));
}

#[gpui::test]
fn an_extension_popup_clips_its_page_to_the_card_corners_as_it_resizes(cx: &mut TestAppContext) {
    motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    let corners = Corners::all(crate::scale::px(panel::RADIUS));
    for size in [(320.0, 480.0), (520.0, 220.0), (180.0, 600.0)] {
        browser
            .host
            .set_extension_popup(browser.window.clone(), Some(popup(size)));
        settle(&browser, cx);
        let body = popup_body(&browser, cx);
        assert_clipped_to(
            &browser,
            cx,
            "extension-popup",
            body,
            corners,
            &format!("popup {size:?}"),
        );
    }
    motion_clock::run_freely();
}

#[gpui::test]
fn an_extension_side_panel_clips_its_page_to_the_card_bottom_corners(cx: &mut TestAppContext) {
    motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    browser.host.set_side_panel(
        browser.window.clone(),
        Some(SidePanelView {
            extension_id: "a".into(),
            title: "Alpha".into(),
            icon: None,
            view: Some(handle_of(0x6000)),
            opened: 0,
        }),
    );
    settle(&browser, cx);
    let radius = browser.view(cx, |view| {
        view.chrome_layout().expect("laid out").frame.radius
    });
    assert!(radius > 2.0, "the default page frame rounds its card");
    let card = browser.drawn(cx, "extension-side-panel");
    let header = px(crate::popovers::side_panel::HEADER + 0.5);
    let body = Bounds::from_corners(
        point(card.left(), card.top() + header),
        point(card.right(), card.bottom()),
    );
    let corners = Corners {
        bottom_right: crate::scale::px(radius),
        bottom_left: crate::scale::px(radius),
        ..Default::default()
    };
    assert_clipped_to(
        &browser,
        cx,
        "extension-side-panel",
        body,
        corners,
        "side panel",
    );
    motion_clock::run_freely();
}

fn same_colour_whatever_the_fade(painted: Hsla, wanted: Hsla) -> bool {
    let (painted, wanted) = (Rgba::from(painted), Rgba::from(wanted));
    [
        (painted.r, wanted.r),
        (painted.g, wanted.g),
        (painted.b, wanted.b),
    ]
    .iter()
    .all(|(a, b)| (a - b).abs() < 0.01)
}

struct SidePanelLayers {
    header: Vec<Hsla>,
    body: Vec<Hsla>,
}

fn side_panel_layers(browser: &Browser, cx: &mut TestAppContext) -> Option<SidePanelLayers> {
    let card = browser.bounds(cx, "extension-side-panel")?;
    let header = crate::popovers::side_panel::HEADER;
    let x = f32::from(card.right()) - f32::from(card.size.width) / 4.0;
    let header_y = f32::from(card.top()) + header / 2.0;
    let body_top = f32::from(card.top()) + header + 0.5;
    let body_y = (body_top + f32::from(card.bottom())) / 2.0;
    cx.update_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let quads = window.painted_quads();
        let covering = |y: f32| -> Vec<Hsla> {
            let at = point(ScaledPixels(x * scale), ScaledPixels(y * scale));
            let mut layers: Vec<_> = quads
                .iter()
                .filter(|quad| quad.bounds.contains(&at) && quad.content_mask.bounds.contains(&at))
                .filter_map(|quad| Some((quad.order, quad.background.as_solid()?)))
                .filter(|(_, fill)| fill.a > 0.0)
                .collect();
            layers.sort_by_key(|(order, _)| *order);
            layers.into_iter().map(|(_, fill)| fill).collect()
        };
        SidePanelLayers {
            header: covering(header_y),
            body: covering(body_y),
        }
    })
    .ok()
}

fn set_appearance(browser: &Browser, cx: &mut TestAppContext, appearance: &str) -> Hsla {
    browser.patch(cx, SettingsPatch::new().set("appearance", appearance));
    settle(browser, cx);
    browser.view(cx, |view| view.look.p.card)
}

fn open_side_panel(browser: &Browser, raw: usize) {
    browser.host.set_side_panel(
        browser.window.clone(),
        Some(SidePanelView {
            extension_id: "a".into(),
            title: "Alpha".into(),
            icon: None,
            view: Some(handle_of(raw)),
            opened: 0,
        }),
    );
}

fn assert_page_background(browser: &Browser, cx: &mut TestAppContext, slot: &str) {
    let page = hosted(browser, cx, slot);
    let painted = cx
        .update_window(browser.handle.into(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            window
                .rendered_scene()
                .attached_native_views()
                .find(|painted| painted.id == page)
                .map(|painted| painted.background)
        })
        .expect("open")
        .expect("the extension's page is painted");
    assert_eq!(painted.a, 1.0);
    let (expected, dark) = browser.view(cx, |view| (view.look.page_background(), view.look.p.dark));
    assert_eq!(painted, expected);
    assert_eq!(painted.l < 0.5, dark);
}

#[gpui::test]
fn a_dark_side_panel_never_shows_white_behind_its_page_as_it_slides(cx: &mut TestAppContext) {
    motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    let card = set_appearance(&browser, cx, "dark");
    assert!(
        !same_colour_whatever_the_fade(card, gpui::white()),
        "the dark palette's card isn't white"
    );
    open_side_panel(&browser, 0x7000);
    browser.redraw(cx);
    motion_clock::advance(Duration::from_millis(75));
    cx.executor().advance_clock(Duration::from_millis(75));
    browser.redraw(cx);
    let sliding = side_panel_layers(&browser, cx).expect("the panel paints while it slides");
    let panel_layer = sliding
        .header
        .last()
        .copied()
        .expect("the card paints behind its header");
    assert!(
        same_colour_whatever_the_fade(panel_layer, card),
        "the card behind the header is the card colour, not {panel_layer:?}"
    );
    assert!(
        !same_colour_whatever_the_fade(panel_layer, gpui::white()),
        "the card is never white in dark mode"
    );
    assert_eq!(
        sliding.body, sliding.header,
        "the body has the same single card layer as the header, so it is never darker or white"
    );
    settle(&browser, cx);
    assert_page_background(&browser, cx, "extension-side-panel");
    motion_clock::run_freely();
}

#[gpui::test]
fn an_open_side_panel_follows_the_appearance_behind_its_page(cx: &mut TestAppContext) {
    motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    let dark = set_appearance(&browser, cx, "dark");
    open_side_panel(&browser, 0x8000);
    settle(&browser, cx);
    let light = set_appearance(&browser, cx, "light");
    assert!(
        !same_colour_whatever_the_fade(light, dark),
        "the light and dark cards differ"
    );
    assert_page_background(&browser, cx, "extension-side-panel");
    motion_clock::run_freely();
}

fn popup_body_fills(
    browser: &Browser,
    cx: &mut TestAppContext,
) -> Vec<(Hsla, Bounds<ScaledPixels>)> {
    let card = browser.drawn(cx, "extension-popup");
    let body = popup_body(browser, cx);
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let within = |a: ScaledPixels, inner: Pixels, outer: Pixels| {
            let a = a.0 / scale;
            let (low, high) = (
                f32::from(inner).min(f32::from(outer)),
                f32::from(inner).max(f32::from(outer)),
            );
            low - 1.0 <= a && a <= high + 1.0
        };
        window
            .painted_quads()
            .iter()
            .filter(|quad| {
                within(quad.bounds.origin.x, body.left(), card.left())
                    && within(quad.bounds.origin.y, body.top(), card.top())
                    && within(quad.bounds.size.width, body.size.width, card.size.width)
                    && within(quad.bounds.size.height, body.size.height, card.size.height)
            })
            .filter_map(|quad| {
                let fill = quad.background.as_solid().filter(|fill| fill.a > 0.0)?;
                Some((fill, quad.bounds.intersect(&quad.content_mask.bounds)))
            })
            .collect()
    })
}

fn open_popup(browser: &Browser, raw: usize) {
    browser.host.set_extension_popup(
        browser.window.clone(),
        Some(ExtensionPopupView {
            view: Some(handle_of(raw)),
            ..popup((320.0, 480.0))
        }),
    );
}

fn assert_one_card_layer(fills: &[(Hsla, Bounds<ScaledPixels>)], card: Hsla, case: &str) {
    assert!(!fills.is_empty(), "{case}: the popup fills behind its page");
    for (fill, _) in fills {
        assert!(
            same_colour_whatever_the_fade(*fill, card),
            "{case}: the popup behind its page is the card colour, not {fill:?}"
        );
    }
    for (at, (_, tile)) in fills.iter().enumerate() {
        for (_, other) in &fills[at + 1..] {
            let shared = tile.intersect(other).size;
            assert!(
                shared.width.0 * shared.height.0 < 1.0,
                "{case}: no pixel behind the popup's page is filled twice, so a translucent card isn't stacked: {tile:?} overlaps {other:?}"
            );
        }
    }
}

#[gpui::test]
fn a_dark_extension_popup_never_shows_white_behind_its_page(cx: &mut TestAppContext) {
    motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    let card = set_appearance(&browser, cx, "dark");
    assert!(
        !same_colour_whatever_the_fade(card, gpui::white()),
        "the dark palette's card isn't white"
    );
    open_popup(&browser, 0x9000);
    browser.redraw(cx);
    motion_clock::advance(Duration::from_millis(60));
    cx.executor().advance_clock(Duration::from_millis(60));
    browser.redraw(cx);
    assert_one_card_layer(&popup_body_fills(&browser, cx), card, "rising");
    settle(&browser, cx);
    let fills = popup_body_fills(&browser, cx);
    assert_one_card_layer(&fills, card, "settled");
    assert!(
        fills.iter().all(|(fill, _)| *fill == card),
        "once shown, the popup paints the card itself, not {fills:?}"
    );
    assert_page_background(&browser, cx, "extension-popup");
    motion_clock::run_freely();
}

#[gpui::test]
fn an_open_extension_popup_follows_the_appearance_behind_its_page(cx: &mut TestAppContext) {
    motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    let dark = set_appearance(&browser, cx, "dark");
    open_popup(&browser, 0xa000);
    settle(&browser, cx);
    assert_page_background(&browser, cx, "extension-popup");
    let light = set_appearance(&browser, cx, "light");
    assert!(
        !same_colour_whatever_the_fade(light, dark),
        "the light and dark cards differ"
    );
    assert_one_card_layer(&popup_body_fills(&browser, cx), light, "light");
    assert_page_background(&browser, cx, "extension-popup");
    let dark_again = set_appearance(&browser, cx, "dark");
    assert_eq!(dark_again, dark);
    assert_one_card_layer(&popup_body_fills(&browser, cx), dark, "dark again");
    assert_page_background(&browser, cx, "extension-popup");
    motion_clock::run_freely();
}

#[gpui::test]
fn a_popup_the_engine_draws_at_a_larger_scale_gets_a_card_that_holds_all_of_it(
    cx: &mut TestAppContext,
) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let window_scale = cx.in_window(browser.handle.into(), |_, window, _| window.scale_factor());
    for (content_scale, grows) in [
        (None, 1.0),
        (Some(window_scale), 1.0),
        (Some(window_scale * 1.25), 1.25),
    ] {
        browser.host.set_extension_popup(
            browser.window.clone(),
            Some(ExtensionPopupView {
                content_scale,
                ..popup((240.0, 300.0))
            }),
        );
        assert_eq!(
            browser
                .host
                .extension_popup(&browser.window)
                .and_then(|popup| popup.content_scale),
            content_scale,
            "the host hands back the scale the engine reported"
        );
        settle(&browser, cx);
        let body = popup_body(&browser, cx);
        for (drawn, page) in [(body.size.width, 240.0), (body.size.height, 300.0)] {
            let drawn = f32::from(drawn);
            let needed = page * grows;
            assert!(
                drawn >= needed - 1e-3,
                "{content_scale:?}: card body {drawn} is smaller than the page's {needed} points"
            );
            assert!(
                drawn <= needed + 1.0,
                "{content_scale:?}: card body {drawn} is more than a point larger than the page's {needed}"
            );
        }
    }
}
