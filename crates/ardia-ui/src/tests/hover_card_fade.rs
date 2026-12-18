use std::time::Duration;

use gpui::{Bounds, Modifiers, Pixels, ScaledPixels, TestAppContext, point, px};

use super::support::MacGlass;
use super::support::{Browser, InWindow, near};

#[derive(Debug)]
struct CardPaint {
    group_alpha: Option<f32>,
    plate_fill: Option<f32>,
    groups: usize,
}

fn same_frame(scaled: Bounds<ScaledPixels>, scale: f32, card: Bounds<Pixels>) -> bool {
    near(scaled.origin.x.0 / scale, f32::from(card.origin.x))
        && near(scaled.origin.y.0 / scale, f32::from(card.origin.y))
        && near(scaled.size.width.0 / scale, f32::from(card.size.width))
        && near(scaled.size.height.0 / scale, f32::from(card.size.height))
}

fn encloses(scaled: Bounds<ScaledPixels>, scale: f32, card: Bounds<Pixels>) -> bool {
    scaled.left().0 / scale <= f32::from(card.left()) + 1.0
        && scaled.top().0 / scale <= f32::from(card.top()) + 1.0
        && scaled.right().0 / scale >= f32::from(card.right()) - 1.0
        && scaled.bottom().0 / scale >= f32::from(card.bottom()) - 1.0
}

fn plate_fill(scene: &gpui::Scene, scale: f32, card: Bounds<Pixels>) -> Option<f32> {
    scene
        .quads
        .iter()
        .filter(|quad| same_frame(quad.bounds, scale, card))
        .filter_map(|quad| quad.background.as_solid().map(|fill| fill.a))
        .filter(|alpha| *alpha > 0.0)
        .reduce(f32::max)
}

fn card_paint(browser: &Browser, cx: &mut TestAppContext, card: Bounds<Pixels>) -> CardPaint {
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let scene = window.rendered_scene();
        let groups = scene.groups.len();
        match scene
            .groups
            .iter()
            .find(|group| encloses(group.bounds, scale, card))
        {
            Some(group) => CardPaint {
                group_alpha: Some(group.alpha),
                plate_fill: plate_fill(&group.content.borrow(), scale, card),
                groups,
            },
            None => CardPaint {
                group_alpha: None,
                plate_fill: plate_fill(scene, scale, card),
                groups,
            },
        }
    })
}

fn step(cx: &mut TestAppContext, browser: &Browser, millis: u64) {
    cx.executor().advance_clock(Duration::from_millis(millis));
    cx.run_until_parked();
    browser.redraw(cx);
}

fn assert_one_faded_layer(paint: &CardPaint, rest_fill: f32, phase: &str) {
    let alpha = paint
        .group_alpha
        .unwrap_or_else(|| panic!("{phase}: the card fades as one group, got {paint:?}"));
    assert!(
        alpha > 0.02 && alpha < 0.98,
        "{phase}: caught mid-fade, got {paint:?}"
    );
    assert_eq!(
        paint.plate_fill,
        Some(rest_fill),
        "{phase}: the plate inside the group keeps its resting fill"
    );
    assert_eq!(
        paint.groups, 1,
        "{phase}: nothing else in the window is a group"
    );
}

#[gpui::test]
fn the_hover_card_fades_in_and_out_as_one_layer(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = browser.new_tab(cx, "https://example.org/");
    browser.new_tab(cx, "https://example.net/");
    browser.settle_rows(cx);
    let row_selector: &'static str =
        Box::leak(format!("tab-row:{}", first.as_str()).into_boxed_str());
    let row = browser.drawn(cx, row_selector);
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(row.center(), None, Modifiers::none());
    visual.run_until_parked();
    visual.simulate_mouse_move(
        row.center() + point(px(2.), px(0.)),
        None,
        Modifiers::none(),
    );
    let mut waited = 0;
    let card = loop {
        visual.executor().advance_clock(Duration::from_millis(10));
        visual.run_until_parked();
        waited += 10;
        if let Some(card) = visual.debug_bounds("tab-hover-card") {
            break card;
        }
        assert!(waited < 2000, "the card shows once the pointer rests");
    };

    step(cx, &browser, 30);
    let fading_in = card_paint(&browser, cx, card);
    step(cx, &browser, 400);
    let rest = card_paint(&browser, cx, card);
    assert_eq!(rest.group_alpha, None, "a resting card costs no group");
    assert_eq!(rest.groups, 0);
    let rest_fill = rest.plate_fill.expect("the resting plate");
    assert_one_faded_layer(&fading_in, rest_fill, "fade in");

    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(
        point(card.right() + px(40.), card.bottom() + px(120.)),
        None,
        Modifiers::none(),
    );
    visual.run_until_parked();
    let mut waited = 0;
    let fading_out = loop {
        step(cx, &browser, 10);
        waited += 10;
        let paint = card_paint(&browser, cx, card);
        if paint.group_alpha.is_some() {
            break paint;
        }
        assert!(waited < 1000, "the card leaves once the pointer is gone");
    };
    assert_one_faded_layer(&fading_out, rest_fill, "fade out");
}

#[derive(Debug)]
struct CardGlass {
    surface_alpha: Option<f32>,
    tiles: Vec<f32>,
    outlined_tiles: usize,
    under_metal: usize,
    on_tiles: usize,
}

fn card_glass(browser: &Browser, cx: &mut TestAppContext, card: Bounds<Pixels>) -> CardGlass {
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let scene = window.rendered_scene();
        let on_card = |bounds: Bounds<ScaledPixels>| {
            encloses(card_scaled(card, scale), 1.0, pixel_bounds(bounds))
        };
        let surface = scene
            .groups
            .iter()
            .find(|group| group.surface.is_some() && same_frame(group.bounds, scale, card));
        let tiles = surface.map_or_else(Vec::new, |group| {
            group
                .surface_glass
                .iter()
                .filter(|region| {
                    on_card(region.bounds)
                        && region.style == gpui::LiquidGlassStyle::InteractiveClear
                })
                .copied()
                .collect::<Vec<_>>()
        });
        CardGlass {
            surface_alpha: surface.map(|group| group.alpha),
            tiles: tiles.iter().map(|region| region.alpha).collect(),
            outlined_tiles: surface.map_or(0, |group| {
                let content = group.content.borrow();
                tiles
                    .iter()
                    .filter(|tile| {
                        content.quads.iter().any(|quad| {
                            quad.bounds == tile.bounds
                                && quad.border_widths.left.0 >= scale
                                && quad.border_color.l < 0.5
                                && quad.border_color.a >= 0.1
                        })
                    })
                    .count()
            }),
            under_metal: scene
                .liquid_glass_regions
                .iter()
                .filter(|region| on_card(region.bounds))
                .count(),
            on_tiles: surface.map_or(0, |group| {
                group
                    .content
                    .borrow()
                    .quads
                    .iter()
                    .filter(|quad| quad.background.as_solid().is_some_and(|fill| fill.a > 0.0))
                    .filter(|quad| {
                        tiles
                            .iter()
                            .any(|tile| encloses(tile.bounds, 1.0, pixel_bounds(quad.bounds)))
                    })
                    .count()
            }),
        }
    })
}

fn card_scaled(card: Bounds<Pixels>, scale: f32) -> Bounds<ScaledPixels> {
    card.scale(scale)
}

fn pixel_bounds(bounds: Bounds<ScaledPixels>) -> Bounds<Pixels> {
    Bounds {
        origin: point(px(bounds.origin.x.0), px(bounds.origin.y.0)),
        size: gpui::size(px(bounds.size.width.0), px(bounds.size.height.0)),
    }
}

fn assert_tiles_ride_on_the_card_glass(glass: &CardGlass, rest: &CardGlass, phase: &str) {
    assert_eq!(
        glass.tiles, rest.tiles,
        "{phase}: every action tile stays native glass on the card's own glass, at its resting alpha, since the card's layer fades it: {glass:?}"
    );
    assert_eq!(
        glass.under_metal, 0,
        "{phase}: no glass on the card sits under GPUI's Metal layer: {glass:?}"
    );
    assert_eq!(
        glass.on_tiles, rest.on_tiles,
        "{phase}: no frost stands in for a tile inside the card: {glass:?}"
    );
}

#[gpui::test]
fn the_hover_card_is_one_native_glass_surface_above_the_page_through_the_whole_fade(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    browser.visual(cx).composite_mac_glass(true);
    crate::look::note_liquid_glass_available(true);
    let first = browser.new_tab(cx, "https://example.org/");
    browser.new_tab(cx, "https://example.net/");
    browser.act(
        cx,
        ardia_state::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new()
                .set("appearance", "light")
                .set("glassTintAmount", 0.5),
            from_sync: false,
        },
    );
    browser.settle_rows(cx);
    let row_selector: &'static str =
        Box::leak(format!("tab-row:{}", first.as_str()).into_boxed_str());
    let row = browser.drawn(cx, row_selector);
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(row.center(), None, Modifiers::none());
    visual.run_until_parked();
    visual.simulate_mouse_move(
        row.center() + point(px(2.), px(0.)),
        None,
        Modifiers::none(),
    );
    let mut waited = 0;
    let card = loop {
        visual.executor().advance_clock(Duration::from_millis(10));
        visual.run_until_parked();
        waited += 10;
        if let Some(card) = visual.debug_bounds("tab-hover-card") {
            break card;
        }
        assert!(waited < 2000, "the card shows once the pointer rests");
    };
    let mut fading_in = Vec::new();
    let mut waited = 0;
    loop {
        let glass = card_glass(&browser, cx, card);
        match glass.surface_alpha {
            Some(alpha) if alpha >= 1.0 => break,
            Some(_) => fading_in.push(glass),
            None => {}
        }
        step(cx, &browser, 15);
        waited += 15;
        assert!(waited < 1000, "the card settles: {fading_in:?}");
    }
    step(cx, &browser, 400);
    let rest = card_glass(&browser, cx, card);
    let strength = crate::primitives::glass::CONTROL_GLASS_STRENGTH;
    assert_eq!(rest.surface_alpha, Some(1.0), "{rest:?}");
    assert_eq!(
        rest.tiles.len(),
        3,
        "each of the three action tiles is native glass on the card: {rest:?}"
    );
    assert!(
        rest.tiles
            .iter()
            .all(|alpha| (alpha - strength).abs() < 1e-5),
        "{rest:?}"
    );
    assert_eq!(
        rest.outlined_tiles,
        rest.tiles.len(),
        "each light glass action needs a dark edge even over white: {rest:?}"
    );
    assert_tiles_ride_on_the_card_glass(&rest, &rest, "rest");
    assert!(
        fading_in.len() >= 3,
        "the fade in spans several frames: {fading_in:?}"
    );
    let mut last_alpha = 0.0;
    for glass in &fading_in {
        assert_tiles_ride_on_the_card_glass(glass, &rest, "fade in");
        let alpha = glass.surface_alpha.expect("the card is a glass surface");
        assert!(
            alpha > last_alpha && alpha < 1.0,
            "fade in: the card's glass brightens on every frame: {fading_in:?}"
        );
        last_alpha = alpha;
    }

    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(
        point(card.right() + px(40.), card.bottom() + px(120.)),
        None,
        Modifiers::none(),
    );
    visual.run_until_parked();
    let mut fading_out = Vec::new();
    let mut waited = 0;
    loop {
        let glass = card_glass(&browser, cx, card);
        match glass.surface_alpha {
            Some(alpha) if alpha < 1.0 => fading_out.push(glass),
            None if !fading_out.is_empty() => break,
            _ => {}
        }
        step(cx, &browser, 15);
        waited += 15;
        assert!(waited < 1500, "the card leaves once the pointer is gone");
    }
    let mut last_alpha = 1.0;
    for glass in &fading_out {
        assert_tiles_ride_on_the_card_glass(glass, &rest, "fade out");
        let alpha = glass.surface_alpha.expect("the card is a glass surface");
        assert!(
            alpha > 0.0 && alpha < last_alpha,
            "fade out: the card's glass dims on every frame: {fading_out:?}"
        );
        last_alpha = alpha;
    }
    assert!(
        fading_out.len() >= 2,
        "fade out: the card leaves as native glass over several frames: {fading_out:?}"
    );
}
