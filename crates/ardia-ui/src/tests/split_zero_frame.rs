use ardia_state::model::Orientation;
use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, TabId};
use gpui::{Bounds, Hsla, Modifiers, MouseButton, Pixels, Point, TestAppContext, point};

use super::support::{Browser, SteppedClock, leak, page_full_screen};
use crate::content::split_view::HANDLE_SLOP;

const SEPARATOR: &str = "split-separator-0";

fn setting(browser: &Browser, cx: &mut TestAppContext, key: &str, value: serde_json::Value) {
    browser.patch(cx, SettingsPatch::new().set(key, value));
    browser.redraw(cx);
}

fn frameless(cx: &mut TestAppContext) -> Browser {
    let browser = Browser::open(cx);
    setting(&browser, cx, "appearance", serde_json::json!("light"));
    setting(&browser, cx, "pageFrame", serde_json::json!(0));
    browser
}

fn split(browser: &Browser, cx: &mut TestAppContext, orientation: Orientation) -> TabId {
    let first = browser.active();
    let second = browser.new_tab(cx, "https://second.example");
    browser.act(
        cx,
        Action::SplitTabs {
            tabs: vec![first.clone(), second],
            orientation,
        },
    );
    browser.activate_tab(cx, &first);
    browser.redraw(cx);
    first
}

fn window_size(browser: &Browser, cx: &mut TestAppContext) -> (f32, f32) {
    browser.update(cx, |_, window, _| {
        let size = window.viewport_size();
        (f32::from(size.width), f32::from(size.height))
    })
}

fn edges(bounds: Bounds<Pixels>) -> [f32; 4] {
    [
        f32::from(bounds.origin.x),
        f32::from(bounds.origin.y),
        f32::from(bounds.origin.x + bounds.size.width),
        f32::from(bounds.origin.y + bounds.size.height),
    ]
}

fn assert_flush_right_and_bottom(
    browser: &Browser,
    cx: &mut TestAppContext,
    selector: &'static str,
) {
    let (width, height) = window_size(browser, cx);
    let [_, _, right, bottom] = edges(browser.drawn(cx, selector));
    assert_eq!(
        (right, bottom),
        (width, height),
        "{selector} stays flush with the window edge"
    );
}

struct Painted {
    fill: Hsla,
    thickness: f32,
    device: f32,
}

fn painted_quad(
    browser: &Browser,
    cx: &mut TestAppContext,
    selector: &'static str,
) -> (gpui::Quad, f32) {
    let bounds = browser
        .bounds(cx, selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    let (quads, device) = browser.update(cx, |_, window, _| {
        (window.painted_quads(), window.scale_factor())
    });
    let near = |a: gpui::ScaledPixels, b: Pixels| (a.0 - f32::from(b) * device).abs() < 0.5;
    let quad = quads
        .into_iter()
        .find(|quad| {
            near(quad.bounds.origin.x, bounds.origin.x)
                && near(quad.bounds.origin.y, bounds.origin.y)
                && near(quad.bounds.size.width, bounds.size.width)
                && near(quad.bounds.size.height, bounds.size.height)
                && quad.background.as_solid().is_some_and(|fill| fill.a > 0.0)
        })
        .unwrap_or_else(|| panic!("{selector} at {bounds:?} paints a visible fill"));
    (quad, device)
}

fn painted_separator(browser: &Browser, cx: &mut TestAppContext, vertical: bool) -> Painted {
    let (quad, device) = painted_quad(browser, cx, SEPARATOR);
    let thickness = if vertical {
        quad.bounds.size.width.0
    } else {
        quad.bounds.size.height.0
    };
    Painted {
        fill: quad.background.as_solid().expect("a solid fill"),
        thickness,
        device,
    }
}

const EXPECTED_DOTS: [(f32, [f32; 5]); 2] = [
    (1.0, [1.0, 1.0, 1.0, 1.0, 1.0]),
    (2.0, [2.0, 2.0, 2.0, 2.0, 3.0]),
];

const INTERFACE_SIZES: [f64; 5] = [0.8, 0.9, 1.0, 1.25, 1.5];

fn expected_dots(interface: f64, device: f32) -> f32 {
    let size = INTERFACE_SIZES
        .iter()
        .position(|known| (known - interface).abs() < 1e-4)
        .unwrap_or_else(|| panic!("no expected width at interface size {interface}"));
    EXPECTED_DOTS
        .iter()
        .find(|(known, _)| (known - device).abs() < 1e-4)
        .map(|(_, widths)| widths[size])
        .unwrap_or_else(|| panic!("no expected width at display scale {device}"))
}

fn assert_light_hairline(painted: &Painted) {
    assert!(
        painted.fill.l < 0.2 && painted.fill.a > 0.0 && painted.fill.a < 0.3,
        "a light theme paints a faint dark hairline: {:?}",
        painted.fill
    );
}

fn the_separator_sits_in_the_gap(cx: &mut TestAppContext, orientation: Orientation) {
    let _clock = SteppedClock::start();
    let browser = frameless(cx);
    split(&browser, cx, orientation);
    browser.settle_split_motion(cx);
    let vertical = orientation == Orientation::Horizontal;
    let line = browser.drawn(cx, SEPARATOR);
    let handle = browser.drawn(cx, "split-handle-0");
    let [lx, ly, lr, lb] = edges(line);
    let [hx, hy, hr, hb] = edges(handle);
    let [gx, gy, gr, gb] = [
        hx + HANDLE_SLOP,
        hy + HANDLE_SLOP,
        hr - HANDLE_SLOP,
        hb - HANDLE_SLOP,
    ];
    let [sx, sy, sr, sb] = edges(browser.drawn(cx, "split-view"));
    if vertical {
        assert_eq!((ly, lb), (sy, sb), "the hairline runs the full height");
        assert!(lx >= gx && lr <= gr, "the hairline sits in the gap");
        assert!(
            ((lx - gx) - (gr - lr)).abs() <= 1.0,
            "the hairline is centred in the gap"
        );
    } else {
        assert_eq!((lx, lr), (sx, sr), "the hairline runs the full width");
        assert!(ly >= gy && lb <= gb, "the hairline sits in the gap");
        assert!(
            ((ly - gy) - (gb - lb)).abs() <= 1.0,
            "the hairline is centred in the gap"
        );
    }
    let painted = painted_separator(&browser, cx, vertical);
    assert_light_hairline(&painted);
    assert_eq!(painted.thickness, expected_dots(1.0, painted.device));
    assert_flush_right_and_bottom(&browser, cx, "split-view");
}

#[gpui::test]
fn a_frameless_side_by_side_split_shows_a_hairline_between_its_panes(cx: &mut TestAppContext) {
    the_separator_sits_in_the_gap(cx, Orientation::Horizontal);
}

#[gpui::test]
fn a_frameless_stacked_split_shows_a_hairline_between_its_panes(cx: &mut TestAppContext) {
    the_separator_sits_in_the_gap(cx, Orientation::Vertical);
}

#[gpui::test]
fn a_dark_frameless_split_paints_a_faint_light_hairline(cx: &mut TestAppContext) {
    let browser = frameless(cx);
    setting(&browser, cx, "appearance", serde_json::json!("dark"));
    split(&browser, cx, Orientation::Horizontal);
    let painted = painted_separator(&browser, cx, true);
    assert!(
        painted.fill.l > 0.8 && painted.fill.a > 0.0 && painted.fill.a < 0.3,
        "a dark theme paints a faint light hairline: {:?}",
        painted.fill
    );
}

#[gpui::test]
fn the_hairline_keeps_one_steady_device_width_at_every_interface_size(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = frameless(cx);
    split(&browser, cx, Orientation::Horizontal);
    browser.settle_split_motion(cx);
    for interface in INTERFACE_SIZES {
        setting(&browser, cx, "interfaceScale", serde_json::json!(interface));
        assert!(
            (f64::from(crate::scale::current()) - interface).abs() < 1e-4,
            "the interface size {interface} took effect, found {}",
            crate::scale::current()
        );
        let painted = painted_separator(&browser, cx, true);
        let expected = expected_dots(interface, painted.device);
        assert_eq!(
            painted.thickness, expected,
            "the hairline paints {expected} device pixels at {interface} on a {}x display",
            painted.device
        );
        assert_light_hairline(&painted);
    }
}

#[gpui::test]
fn three_panes_keep_their_hairlines_clear_at_110_percent_on_a_125_display(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = frameless(cx);
    let first = browser.active();
    let tabs = [
        first.clone(),
        browser.new_tab(cx, "https://second.example"),
        browser.new_tab(cx, "https://third.example"),
    ];
    browser.split_tabs(cx, tabs.to_vec(), Orientation::Horizontal);
    browser.activate_tab(cx, &first);
    browser.visual(cx).simulate_scale_factor_change(1.25);
    setting(&browser, cx, "interfaceScale", serde_json::json!(1.1));
    assert!((f64::from(crate::scale::current()) - 1.1).abs() < 1e-4);
    let split = browser
        .state()
        .split_of(first.as_str())
        .expect("the split")
        .id
        .clone();
    for step in 0..24 {
        let lead = 0.30 + 0.004 * f64::from(step);
        let middle = 0.36 - 0.002 * f64::from(step);
        browser.act(
            cx,
            Action::ResizeSplit {
                split: split.clone(),
                sizes: vec![lead, middle, 1.0 - lead - middle],
            },
        );
        browser.settle_split_motion(cx);
        let mut panes: Vec<[f32; 4]> = tabs
            .iter()
            .map(|tab| {
                let bounds = browser.drawn(cx, leak(format!("pane:{tab}")));
                edges(bounds).map(|edge| (edge * 1.25).round())
            })
            .collect();
        panes.sort_by(|a, b| a[0].total_cmp(&b[0]));
        for index in 0..2 {
            let (quad, device) =
                painted_quad(&browser, cx, leak(format!("split-separator-{index}")));
            assert_eq!(device, 1.25);
            let line = [
                quad.bounds.origin.x.0,
                quad.bounds.origin.x.0 + quad.bounds.size.width.0,
            ];
            let case = format!("step {step} gap {index}: line {line:?} panes {panes:?}");
            assert!(line[1] - line[0] >= 1.0, "{case}");
            assert!(
                line[0] >= panes[index][2] && line[1] <= panes[index + 1][0],
                "the hairline stays between its panes {case}"
            );
        }
    }
}

#[gpui::test]
fn a_frameless_split_in_minimalism_mode_keeps_its_hairline(cx: &mut TestAppContext) {
    let browser = frameless(cx);
    setting(&browser, cx, "minimalismMode", serde_json::json!(true));
    split(&browser, cx, Orientation::Horizontal);
    let painted = painted_separator(&browser, cx, true);
    assert_light_hairline(&painted);
    assert!(browser.bounds(cx, "split-handle-0").is_some());
}

#[gpui::test]
fn a_full_screen_page_hides_the_hairline_until_it_leaves(cx: &mut TestAppContext) {
    let browser = frameless(cx);
    let first = split(&browser, cx, Orientation::Horizontal);
    assert!(browser.bounds(cx, SEPARATOR).is_some());
    page_full_screen(&browser, cx, &first, true);
    assert!(
        browser.bounds(cx, SEPARATOR).is_none(),
        "a page in full screen covers the split and its hairline"
    );
    page_full_screen(&browser, cx, &first, false);
    assert!(
        browser.bounds(cx, SEPARATOR).is_some(),
        "the hairline comes back with the split"
    );
}

fn first_share(browser: &Browser, tab: &TabId) -> f64 {
    browser
        .state()
        .split_of(tab.as_str())
        .expect("the split")
        .slots[0]
        .size()
}

#[gpui::test]
fn dragging_the_divider_over_the_hairline_resizes_the_split_and_moves_the_hairline(
    cx: &mut TestAppContext,
) {
    let _clock = SteppedClock::start();
    let browser = frameless(cx);
    let first = split(&browser, cx, Orientation::Horizontal);
    browser.settle_split_motion(cx);
    let before = first_share(&browser, &first);
    let line = browser.drawn(cx, SEPARATOR);
    let handle = browser.drawn(cx, "split-handle-0");
    let start: Point<Pixels> = line.center();
    let end = point(start.x + gpui::px(90.0), start.y);
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(start, None, Modifiers::none());
    visual.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(
        point(start.x + gpui::px(30.0), start.y),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    visual.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::none());
    visual.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
    assert!(
        first_share(&browser, &first) > before,
        "a press on the hairline grabs the divider under it"
    );
    let moved = browser.drawn(cx, SEPARATOR);
    let moved_handle = browser.drawn(cx, "split-handle-0");
    let travel = f32::from(moved.center().x - line.center().x);
    let handle_travel = f32::from(moved_handle.center().x - handle.center().x);
    assert!(travel > 0.0, "the hairline moves with the drag: {travel}");
    assert!(
        (travel - handle_travel).abs() <= 1.0,
        "the hairline follows the divider: moved {travel}, divider {handle_travel}"
    );
    let painted = painted_separator(&browser, cx, true);
    assert_eq!(painted.thickness, expected_dots(1.0, painted.device));
}

#[gpui::test]
fn a_framed_split_keeps_its_gap_without_a_hairline(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    setting(&browser, cx, "pageFrame", serde_json::json!(9));
    split(&browser, cx, Orientation::Horizontal);
    assert!(browser.bounds(cx, "split-view").is_some());
    assert!(browser.bounds(cx, SEPARATOR).is_none());
}

#[gpui::test]
fn a_frameless_single_page_stays_flush_without_a_separator(cx: &mut TestAppContext) {
    let browser = frameless(cx);
    assert!(browser.bounds(cx, "split-view").is_none());
    assert!(browser.bounds(cx, SEPARATOR).is_none());
    assert_flush_right_and_bottom(&browser, cx, "content-card");
}
