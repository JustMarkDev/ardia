use ardia_state::Action;
use ardia_state::settings::SettingsPatch;
use gpui::{Bounds, Pixels, Rgba, ScaledPixels, TestAppContext};

use super::support::MacGlass;
use super::support::{Browser, FRAME, InWindow, settle};
use crate::host::UiHost as _;

#[derive(Debug)]
struct Glass {
    native: usize,
    frost: usize,
}

fn open(cx: &mut TestAppContext, settings: SettingsPatch) -> Browser {
    let browser = Browser::open(cx);
    browser.visual(cx).set_composites_visual_effects(true);
    browser.visual(cx).composite_mac_glass(true);
    crate::look::note_liquid_glass_available(true);
    browser.patch(cx, settings.set("glassTintAmount", 0.5));
    browser.redraw(cx);
    browser
}

#[gpui::test]
fn the_empty_split_picker_uses_one_command_glass_panel(cx: &mut TestAppContext) {
    let browser = open(cx, SettingsPatch::new());
    browser.act(
        cx,
        Action::OpenSplitPane {
            window: browser.window.clone(),
            side: ardia_state::splits::SplitSide::Right,
            url: None,
        },
    );
    settle(&browser, cx);
    let panel = browser.drawn(cx, "split-empty-panel");
    assert_eq!(glass_in(&browser, cx, panel).native, 1);
    cx.in_window(browser.handle.into(), |_, window, _| {
        let panel = panel.scale(window.scale_factor());
        let scene = window.rendered_scene().flatten_groups();
        let rims = scene
            .paths
            .iter()
            .filter(|path| {
                let edge = path.painted_bounds();
                (edge.left() - panel.left()).0.abs() <= 2.
                    && (edge.top() - panel.top()).0.abs() <= 2.
                    && (edge.right() - panel.right()).0.abs() <= 2.
                    && (edge.bottom() - panel.bottom()).0.abs() <= 2.
            })
            .count();
        assert_eq!(rims, 1, "one highlight follows the entire picker");
    });
}

fn pin_two_tiles(browser: &Browser, cx: &mut TestAppContext) {
    let a = browser.new_tab(cx, "https://a.example/");
    let b = browser.new_tab(cx, "https://b.example/");
    browser.pin_tabs(cx, vec![a, b], Some(ardia_state::model::TabPin::TILE));
    browser.redraw(cx);
    browser.settle_rows(cx);
}

fn inside(scaled: Bounds<ScaledPixels>, scale: f32, area: Bounds<Pixels>) -> bool {
    let (x, y) = (scaled.origin.x.0 / scale, scaled.origin.y.0 / scale);
    let (w, h) = (scaled.size.width.0 / scale, scaled.size.height.0 / scale);
    x >= f32::from(area.origin.x) - 1.0
        && y >= f32::from(area.origin.y) - 1.0
        && x + w <= f32::from(area.origin.x + area.size.width) + 1.0
        && y + h <= f32::from(area.origin.y + area.size.height) + 1.0
}

fn glass_in(browser: &Browser, cx: &mut TestAppContext, area: Bounds<Pixels>) -> Glass {
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let scene = window.rendered_scene();
        Glass {
            native: scene
                .liquid_glass_regions
                .iter()
                .filter(|region| inside(region.bounds, scale, area))
                .count(),
            frost: scene
                .paths
                .iter()
                .filter(|path| {
                    inside(
                        *gpui::Primitive::from((*path).clone()).bounds(),
                        scale,
                        area,
                    )
                })
                .count(),
        }
    })
}

fn tiles(browser: &Browser, cx: &mut TestAppContext, panel: &'static str) -> Glass {
    let area = browser.drawn(cx, panel);
    let tiles = Bounds {
        size: gpui::size(area.size.width, Pixels::from(140.0)),
        ..area
    };
    glass_in(browser, cx, tiles)
}

#[gpui::test]
fn pinned_tiles_on_the_hover_sidebar_are_the_same_native_glass_as_when_docked(
    cx: &mut TestAppContext,
) {
    let browser = open(cx, SettingsPatch::new());
    pin_two_tiles(&browser, cx);
    let docked = tiles(&browser, cx, "sidebar");
    assert_eq!(docked.native, 2, "{docked:?}");
    assert_eq!(docked.frost, 0, "{docked:?}");

    browser.keys(cx, "cmd-s");
    browser.update(cx, |view, _, _| view.snap_dock(0.0));
    browser.redraw(cx);
    browser.update(cx, |view, window, cx| {
        view.handle(crate::msg::Msg::EdgeHover(true), window, cx);
        view.peek.snap(1.0);
    });
    browser.redraw(cx);
    let peek = tiles(&browser, cx, "peek-sidebar");
    assert_eq!(
        peek.native, 2,
        "the hover sidebar's tiles stay native glass over its material: {peek:?}"
    );
    assert_eq!(
        peek.frost, 0,
        "no painted frost stands in for them: {peek:?}"
    );
}

fn chips_rest_on_the_card(
    browser: &Browser,
    cx: &mut TestAppContext,
    card: &'static str,
    label: &str,
) {
    let panel = browser
        .bounds(cx, card)
        .unwrap_or_else(|| panic!("{label}: the {card} is shown"));
    let chip = browser.drawn(cx, "command-add");
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let scene = window.rendered_scene();
        let spans_the_card = |bounds: Bounds<ScaledPixels>| {
            inside(bounds, scale, panel)
                && (bounds.size.width.0 / scale - f32::from(panel.size.width)).abs() <= 1.0
        };
        let opaque = scene
            .quads
            .iter()
            .filter(|quad| spans_the_card(quad.bounds))
            .find_map(|quad| quad.background.as_solid().filter(|fill| fill.a >= 1.0))
            .map(Rgba::from);
        let glass = scene
            .liquid_glass_regions
            .iter()
            .any(|region| spans_the_card(region.bounds));
        assert!(
            opaque.is_some() || glass,
            "{label}: the card is an opaque fill or its own command glass"
        );
        let card = opaque;
        let has_native_chip = scene
            .liquid_glass_regions
            .iter()
            .any(|region| inside(region.bounds, scale, chip));
        assert!(
            !has_native_chip,
            "{label}: command bar chips stay on the card ({card:?}) so they never detach during motion"
        );
    });
}

fn horizontal(browser: &Browser, cx: &mut TestAppContext) {
    browser.set_tab_layout(cx, ardia_state::model::TabLayout::Top);
    browser.redraw(cx);
}

#[gpui::test]
fn command_glass_keeps_one_plate_and_the_same_body_width_across_the_morph(cx: &mut TestAppContext) {
    let _clock = super::support::SteppedClock::start();
    let browser = open(cx, SettingsPatch::new().set("addressBar", "sidebar"));
    browser.new_tab(cx, "https://news.example/story");
    browser.keys(cx, "cmd-l");
    let mut samples = Vec::new();
    for _ in 0..12 {
        crate::sidebar::motion_clock::advance(FRAME);
        cx.executor().advance_clock(FRAME);
        cx.run_until_parked();
        browser.redraw(cx);
        let panel = browser.drawn(cx, "command-panel");
        let body = browser.drawn(cx, "command-body");
        let id = cx.in_window(browser.handle.into(), |_, window, _| {
            let mut plates = window
                .rendered_scene()
                .liquid_glass_regions
                .iter()
                .filter(|region| {
                    region.style == gpui::LiquidGlassStyle::Regular
                        && same_box(region.bounds, window.scale_factor(), panel)
                });
            let id = plates.next().expect("command glass").id;
            assert!(plates.next().is_none());
            id
        });
        samples.push((id, body.size.width, panel.size.width));
    }
    let (plate, width, settled) = *samples.last().unwrap();
    assert!(samples[0].2 < settled);
    assert_eq!(width, settled);
    assert!(
        samples
            .iter()
            .all(|(id, body, _)| *id == plate && *body == width),
        "{samples:?}"
    );
}

#[gpui::test]
fn the_command_bar_chips_rest_on_the_card_in_every_layout(cx: &mut TestAppContext) {
    for (minimal, top, keys) in [
        (false, false, "cmd-t"),
        (false, false, "cmd-l"),
        (true, false, "cmd-l"),
        (true, true, "cmd-l"),
        (true, true, "cmd-t"),
        (false, true, "cmd-t"),
    ] {
        let label = format!("minimal {minimal} horizontal {top} {keys}");
        let browser = open(cx, SettingsPatch::new().set("minimalismMode", minimal));
        if top {
            horizontal(&browser, cx);
        }
        browser.new_tab(cx, "https://news.example/story");
        browser.keys(cx, keys);
        settle(&browser, cx);
        chips_rest_on_the_card(&browser, cx, "command-panel", &label);
    }
}

#[gpui::test]
fn the_new_tab_hero_chips_rest_on_its_card(cx: &mut TestAppContext) {
    for top in [false, true] {
        let browser = open(cx, SettingsPatch::new());
        if top {
            horizontal(&browser, cx);
        }
        let outcome = browser
            .host
            .store()
            .dispatch(Action::NewTab {
                window: browser.window.clone(),
                tab: ardia_state::NewTab::default(),
            })
            .expect("a blank tab");
        cx.run_until_parked();
        let tab = outcome.tab.expect("a tab id");
        browser.act(cx, Action::ActivateTab { tab });
        settle(&browser, cx);
        chips_rest_on_the_card(&browser, cx, "ntp-bar", &format!("hero horizontal {top}"));
    }
}

#[gpui::test]
fn command_t_on_a_new_tab_page_draws_one_search_box_without_nested_glass(cx: &mut TestAppContext) {
    for top in [false, true] {
        let label = format!("horizontal {top}");
        let browser = open(cx, SettingsPatch::new());
        if top {
            horizontal(&browser, cx);
        }
        browser.keys(cx, "cmd-t");
        settle(&browser, cx);
        assert!(
            browser.view(cx, |view| view.panel.is_hero()),
            "{label}: the hero box takes the typing"
        );
        let hero = browser.drawn(cx, "ntp-bar");
        let glass = glass_in(&browser, cx, hero);
        assert!(
            glass.native <= 1,
            "{label}: the only native glass on the hero box is the box's own, never one per chip: {glass:?}"
        );
        chips_rest_on_the_card(&browser, cx, "command-panel", &label);
    }
}

type Frame = (Vec<Bounds<ScaledPixels>>, Vec<Bounds<ScaledPixels>>);

fn drawn_frame(browser: &Browser, cx: &mut TestAppContext, draw: bool) -> (f32, Frame) {
    cx.in_window(browser.handle.into(), |_, window, cx| {
        if draw {
            window.refresh();
            window.draw(cx).clear(cx);
        }
        let scene = window.rendered_scene();
        let knockouts = scene
            .shadows
            .iter()
            .filter_map(|shadow| {
                let shown = shadow
                    .knocked_out_box()?
                    .intersect(&shadow.content_mask.bounds);
                (!shown.is_empty()).then_some(shown)
            })
            .collect();
        let glass = scene
            .liquid_glass_regions
            .iter()
            .map(|region| region.bounds.intersect(&region.content_mask))
            .filter(|shown| !shown.is_empty())
            .collect();
        (window.scale_factor(), (knockouts, glass))
    })
}

fn same_box(a: Bounds<ScaledPixels>, scale: f32, b: Bounds<Pixels>) -> bool {
    let near = |x: f32, y: Pixels| (x / scale - f32::from(y)).abs() <= 1.0;
    near(a.origin.x.0, b.origin.x)
        && near(a.origin.y.0, b.origin.y)
        && near(a.size.width.0, b.size.width)
        && near(a.size.height.0, b.size.height)
}

fn meets(a: Bounds<ScaledPixels>, scale: f32, chip: Bounds<Pixels>) -> bool {
    let (l, t) = (a.origin.x.0 / scale, a.origin.y.0 / scale);
    let (r, b) = (l + a.size.width.0 / scale, t + a.size.height.0 / scale);
    l < f32::from(chip.origin.x + chip.size.width)
        && r > f32::from(chip.origin.x)
        && t < f32::from(chip.origin.y + chip.size.height)
        && b > f32::from(chip.origin.y)
}

fn new_tab_page_reported(browser: &Browser, cx: &mut TestAppContext) {
    let tab = browser
        .host
        .store()
        .dispatch(Action::NewTab {
            window: browser.window.clone(),
            tab: ardia_state::NewTab::default(),
        })
        .expect("a blank tab")
        .tab
        .expect("a tab id");
    cx.run_until_parked();
    browser.activate_tab(cx, &tab);
    let url = browser
        .state()
        .tab(tab.as_str())
        .map(|tab| tab.url.clone())
        .unwrap_or_default();
    browser.act(
        cx,
        Action::UpdatePage {
            tab,
            update: ardia_state::PageUpdate {
                url: Some(url),
                loading: Some(false),
                ..ardia_state::PageUpdate::default()
            },
        },
    );
    browser.redraw(cx);
}

#[gpui::test]
fn chip_glass_and_its_shadow_cut_out_follow_the_chip_on_every_frame_of_a_sidebar_toggle(
    cx: &mut TestAppContext,
) {
    for (minimal, floating, fresh, key) in [
        (true, false, false, true),
        (false, false, false, true),
        (true, true, true, false),
        (false, true, false, true),
    ] {
        let label = format!("minimal {minimal} floating {floating} new-tab {fresh} key {key}");
        let browser = open(
            cx,
            SettingsPatch::new()
                .set("minimalismMode", minimal)
                .set("autoHideTabs", floating),
        );
        if fresh {
            new_tab_page_reported(&browser, cx);
        } else {
            browser.new_tab(cx, "https://news.example/story");
        }
        browser.keys(cx, "cmd-l");
        if !key {
            browser.visual(cx).deactivate_window();
        }
        settle(&browser, cx);
        browser.keys(cx, "cmd-s");
        let mut checked = 0;
        let mut moved = 0;
        let mut last = None;
        for step in 0..40 {
            crate::sidebar::motion_clock::advance(FRAME);
            std::thread::sleep(FRAME);
            cx.executor().advance_clock(FRAME);
            cx.run_until_parked();
            let (scale, frame) = drawn_frame(&browser, cx, true);
            let chips = ["command-add", "command-go"].map(|chip| {
                let mut visual = browser.visual(cx);
                (chip, visual.debug_bounds(chip))
            });
            let bar = browser.visual(cx).debug_bounds("command-panel");
            let (_, again) = drawn_frame(&browser, cx, false);
            assert_eq!(frame, again, "{label}: no frame is drawn between the reads");
            for (chip, bounds) in chips {
                let Some(bounds) = bounds else { continue };
                if chip == "command-add" {
                    if last.is_some_and(|was: Bounds<Pixels>| was != bounds) {
                        moved += 1;
                    }
                    last = Some(bounds);
                }
                if let Some(cut) = frame
                    .0
                    .iter()
                    .chain(&frame.1)
                    .filter(|b| meets(**b, scale, bounds))
                    .find(|b| !bar.is_some_and(|bar| same_box(**b, scale, bar)))
                {
                    panic!(
                        "{label} step {step}: {chip} at {bounds:?} should not have a detached native glass cut-out at {cut:?}"
                    );
                }
                checked += 1;
            }
        }
        assert!(checked > 0, "{label}: the chips were checked");
        eprintln!("{label}: {checked} boxes checked, the chip moved on {moved} frames");
    }
}
