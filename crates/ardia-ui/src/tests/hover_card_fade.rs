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
    native: Vec<f32>,
    on_material: usize,
    plate: Option<gpui::Rgba>,
    on_tiles: usize,
    group_alpha: Option<f32>,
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
        let group = scene
            .groups
            .iter()
            .find(|group| encloses(group.bounds, scale, card));
        let plate = match group {
            Some(group) => plate_color(&group.content.borrow(), scale, card),
            None => plate_color(scene, scale, card),
        };
        let tiles = scene
            .liquid_glass_regions
            .iter()
            .filter(|region| on_card(region.bounds))
            .collect::<Vec<_>>();
        let card_material = scene
            .visual_effect_regions
            .iter()
            .filter(|effect| same_frame(effect.bounds, scale, card))
            .map(|effect| effect.order)
            .min();
        CardGlass {
            group_alpha: group.map(|group| group.alpha),
            native: tiles.iter().map(|region| region.alpha).collect(),
            on_material: tiles
                .iter()
                .filter(|region| card_material.is_some_and(|order| order < region.order))
                .count(),
            plate,
            on_tiles: {
                let content = group.map(|group| group.content.borrow());
                let quads = content
                    .as_ref()
                    .map_or(&scene.quads, |content| &content.quads);
                quads
                    .iter()
                    .filter(|quad| quad.background.as_solid().is_some_and(|fill| fill.a > 0.0))
                    .filter(|quad| {
                        tiles
                            .iter()
                            .any(|tile| encloses(tile.bounds, 1.0, pixel_bounds(quad.bounds)))
                    })
                    .count()
            },
        }
    })
}

fn plate_color(scene: &gpui::Scene, scale: f32, card: Bounds<Pixels>) -> Option<gpui::Rgba> {
    scene
        .quads
        .iter()
        .filter(|quad| same_frame(quad.bounds, scale, card))
        .filter_map(|quad| quad.background.as_solid())
        .find(|fill| fill.a >= 1.0)
        .map(gpui::Rgba::from)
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

fn assert_native_tiles_on_the_card_material(glass: &CardGlass, rest: &CardGlass, phase: &str) {
    let tiles = rest.native.len();
    assert_eq!(
        glass.native.len(),
        tiles,
        "{phase}: every action tile stays native glass: {glass:?}"
    );
    assert!(
        glass.plate.is_some(),
        "{phase}: the card keeps its plate under its material: {glass:?}"
    );
    assert_eq!(
        glass.on_material, tiles,
        "{phase}: each tile refracts the card's own material, never the page: {glass:?}"
    );
    assert_eq!(
        glass.on_tiles, rest.on_tiles,
        "{phase}: no frost stands in for a tile inside the card: {glass:?}"
    );
}

#[gpui::test]
fn the_hover_cards_tiles_stay_native_glass_on_the_card_through_the_whole_fade(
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
            patch: ardia_state::settings::SettingsPatch::new().set("glassTintAmount", 0.5),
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
        match glass.group_alpha {
            None => break,
            Some(alpha) if alpha > 0.0 => fading_in.push(glass),
            Some(_) => {}
        }
        step(cx, &browser, 15);
        waited += 15;
        assert!(waited < 1000, "the card settles: {fading_in:?}");
    }
    step(cx, &browser, 400);
    let rest = card_glass(&browser, cx, card);
    let strength = crate::primitives::glass::CONTROL_GLASS_STRENGTH;
    let tiles = rest.native.len();
    assert_eq!(
        tiles, 3,
        "each of the three action tiles is native glass: {rest:?}"
    );
    assert!(
        rest.native
            .iter()
            .all(|alpha| (alpha - strength).abs() < 1e-5),
        "{rest:?}"
    );
    assert_native_tiles_on_the_card_material(&rest, &rest, "rest");
    assert!(
        fading_in.len() >= 3,
        "the fade in spans several frames: {fading_in:?}"
    );
    let mut last_shown = vec![0.0; tiles];
    for glass in &fading_in {
        assert_native_tiles_on_the_card_material(glass, &rest, "fade in");
        for (shown, last) in glass.native.iter().zip(&last_shown) {
            assert!(
                *shown > 0.0 && *shown < strength && shown > last,
                "fade in: every native tile brightens with the card on every frame: {fading_in:?}"
            );
        }
        last_shown = glass.native.clone();
    }

    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(
        point(card.right() + px(40.), card.bottom() + px(120.)),
        None,
        Modifiers::none(),
    );
    visual.run_until_parked();
    let mut fading_out = Vec::new();
    let mut leaving = false;
    let mut waited = 0;
    loop {
        let glass = card_glass(&browser, cx, card);
        match glass.group_alpha {
            Some(alpha) => {
                leaving = true;
                if alpha > 0.0 {
                    fading_out.push(glass);
                }
            }
            None if leaving => break,
            None => {}
        }
        step(cx, &browser, 15);
        waited += 15;
        assert!(waited < 1500, "the card leaves once the pointer is gone");
    }
    let mut last_shown = vec![strength; tiles];
    for glass in &fading_out {
        assert_native_tiles_on_the_card_material(glass, &rest, "fade out");
        for (shown, last) in glass.native.iter().zip(&last_shown) {
            assert!(
                *shown > 0.0 && shown < last,
                "fade out: every native tile dims with the card on every frame: {fading_out:?}"
            );
        }
        last_shown = glass.native.clone();
    }
    assert!(
        fading_out.len() >= 2,
        "fade out: the tiles leave as native glass over several frames: {fading_out:?}"
    );
}
