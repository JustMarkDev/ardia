use ardia_state::TabId;
use ardia_state::model::TabPin;
use ardia_state::settings::SettingsPatch;
use ardia_theme::layout::{SIDEBAR_MAX_WIDTH, SIDEBAR_MIN_WIDTH, sidebar};
use gpui::{
    Bounds, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, point, px,
    size,
};

use super::support::{Browser, SteppedClock, tab_selector as selector};
use crate::msg::Msg;
use crate::sidebar::drag::{TilePart, tile_part, tile_slot, with_drag};
use crate::sidebar::pinned_grid::{DeviceScale, fitted_grid, pin_grid};

struct ScaleReset;

impl Drop for ScaleReset {
    fn drop(&mut self) {
        crate::scale::set(1.0);
    }
}

fn top_apps_at(
    cx: &mut TestAppContext,
    scale: f64,
    backing: f32,
    count: usize,
) -> (Browser, Vec<TabId>) {
    let browser = Browser::open(cx);
    cx.simulate_window_resize(browser.handle.into(), size(px(1600.0), px(1000.0)));
    cx.run_until_parked();
    browser.visual(cx).simulate_scale_factor_change(backing);
    cx.run_until_parked();
    browser.patch(
        cx,
        SettingsPatch::new()
            .set("interfaceScale", serde_json::json!(scale))
            .set("addressBar", "sidebar"),
    );
    let tiles: Vec<TabId> = (0..count)
        .map(|i| browser.new_tab(cx, &format!("https://top-app-{i}.test/")))
        .collect();
    for tab in &tiles {
        browser.set_pin(cx, tab, Some(TabPin::Tile { folder: None }));
    }
    browser.settle_rows(cx);
    (browser, tiles)
}

fn resize_sidebar(browser: &Browser, cx: &mut TestAppContext, width: f32) {
    browser.update(cx, |view, window, cx| {
        view.handle(Msg::SidebarWidth(width), window, cx);
        view.handle(Msg::SidebarResized, window, cx)
    });
    cx.run_until_parked();
}

fn misplaced_widths(
    browser: &Browser,
    cx: &mut TestAppContext,
    tiles: &[TabId],
    widths: impl Iterator<Item = f32>,
) -> Vec<String> {
    let mut misplaced = Vec::new();
    let selectors: Vec<_> = tiles.iter().map(|tab| selector("tile", tab)).collect();
    for width in widths {
        resize_sidebar(browser, cx, width);
        let settings = &browser.state().settings;
        assert_eq!(
            settings.sidebar_width as f32, width,
            "the sidebar takes {width}pt"
        );
        let inner = width - 2.0 * sidebar::INSET;
        let (columns, _) = pin_grid(tiles.len(), inner, settings.balanced_top_apps);
        let (grid, bounds) = browser.update(cx, |_, window, _| {
            let grid = window.debug_bounds("pinned-grid").expect("grid is drawn");
            let bounds: Vec<_> = selectors
                .iter()
                .map(|key| window.debug_bounds(key).expect("tile is drawn"))
                .collect();
            (grid, bounds)
        });
        let rows_match = bounds.iter().enumerate().all(|(i, a)| {
            bounds
                .iter()
                .enumerate()
                .all(|(j, b)| (i / columns == j / columns) == (a.origin.y == b.origin.y))
        });
        let inside = bounds
            .iter()
            .all(|b| b.left() >= grid.left() && b.right() <= grid.right() + px(0.01));
        if !(rows_match && inside) {
            misplaced.push(format!(
                "{width}pt, {columns} columns: grid {grid:?}, tiles {:?}",
                bounds
                    .iter()
                    .map(|b| (b.origin.x, b.origin.y, b.size.width))
                    .collect::<Vec<_>>()
            ));
        }
    }
    misplaced
}

fn every_sidebar_width(step: usize) -> impl Iterator<Item = f32> {
    (SIDEBAR_MIN_WIDTH as usize..=SIDEBAR_MAX_WIDTH as usize)
        .step_by(step)
        .map(|w| w as f32)
}

#[gpui::test]
fn three_top_apps_keep_their_columns_at_105_percent_for_every_sidebar_width(
    cx: &mut TestAppContext,
) {
    let _reset = ScaleReset;
    let (browser, tiles) = top_apps_at(cx, 1.05, 2.0, 3);
    let misplaced = misplaced_widths(&browser, cx, &tiles, every_sidebar_width(1));
    assert!(
        misplaced.is_empty(),
        "at 105% three Top Apps wrap or overflow at {} sidebar widths:\n{}",
        misplaced.len(),
        misplaced.join("\n")
    );
}

#[gpui::test]
fn top_apps_keep_their_columns_at_every_fractional_scale(cx: &mut TestAppContext) {
    let _reset = ScaleReset;
    let _clock = SteppedClock::start();
    let mut misplaced = Vec::new();
    for percent in (80..=150).step_by(5).filter(|p| *p != 100 && *p != 105) {
        for count in [3, 5] {
            let (browser, tiles) = top_apps_at(cx, f64::from(percent) / 100.0, 2.0, count);
            for row in misplaced_widths(&browser, cx, &tiles, every_sidebar_width(3)) {
                misplaced.push(format!("{percent}% with {count}: {row}"));
            }
            browser.remove_window(cx);
        }
    }
    assert!(
        misplaced.is_empty(),
        "Top Apps wrap or overflow at {} scale and width pairs:\n{}",
        misplaced.len(),
        misplaced.join("\n")
    );
}

#[gpui::test]
fn top_apps_keep_their_columns_on_1x_and_3x_displays(cx: &mut TestAppContext) {
    let _reset = ScaleReset;
    let _clock = SteppedClock::start();
    let mut misplaced = Vec::new();
    for backing in [1.0_f32, 3.0] {
        for percent in (80..=150).step_by(5).filter(|p| *p != 100) {
            let (browser, tiles) = top_apps_at(cx, f64::from(percent) / 100.0, backing, 3);
            for row in misplaced_widths(&browser, cx, &tiles, every_sidebar_width(3)) {
                misplaced.push(format!("{backing}x {percent}%: {row}"));
            }
            browser.remove_window(cx);
        }
    }
    assert!(
        misplaced.is_empty(),
        "Top Apps wrap or overflow at {} display, scale and width triples:\n{}",
        misplaced.len(),
        misplaced.join("\n")
    );
}

#[gpui::test]
fn two_top_apps_fit_a_168pt_sidebar_at_85_percent_on_a_3x_display(cx: &mut TestAppContext) {
    let _reset = ScaleReset;
    let (browser, tiles) = top_apps_at(cx, 0.85, 3.0, 2);
    let misplaced = misplaced_widths(&browser, cx, &tiles, [168.0].into_iter());
    assert!(misplaced.is_empty(), "{}", misplaced.join("\n"));
}

fn drawn_scale(backing: f32) -> DeviceScale {
    DeviceScale {
        interface: crate::scale::current(),
        backing,
    }
}

fn tile_bounds(browser: &Browser, cx: &mut TestAppContext, tiles: &[TabId]) -> Vec<Bounds<Pixels>> {
    tiles
        .iter()
        .map(|tab| browser.drawn(cx, selector("tile", tab)))
        .collect()
}

#[gpui::test]
fn tile_hit_testing_splits_each_drawn_tile_at_its_drawn_middle(cx: &mut TestAppContext) {
    let _reset = ScaleReset;
    let (browser, tiles) = top_apps_at(cx, 0.8, 1.0, 6);
    resize_sidebar(&browser, cx, 348.0);
    let balanced = browser.state().settings.balanced_top_apps;
    let fit = fitted_grid(
        tiles.len(),
        348.0 - 2.0 * sidebar::INSET,
        balanced,
        drawn_scale(1.0),
    );
    let grid = browser.drawn(cx, "pinned-grid");
    let mut wrong = Vec::new();
    for (i, tile) in tile_bounds(&browser, cx, &tiles).iter().enumerate() {
        let centre = tile.center();
        let nudge = |dx: f32| point(centre.x + px(dx), centre.y);
        let slot = tile_slot(grid, tiles.len(), fit, centre);
        let before = tile_part(grid, i, Some(tiles.len()), fit, nudge(-1.0), false, false).1;
        let after = tile_part(grid, i, Some(tiles.len()), fit, nudge(1.0), false, false).1;
        if slot != i || before != TilePart::Before || after != TilePart::After {
            wrong.push(format!(
                "tile {i} at {tile:?}: slot {slot}, {before:?} | {after:?}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{fit:?}\n{}", wrong.join("\n"));
}

fn drag_through(visual: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
    for i in 1..=24 {
        let t = i as f32 / 24.0;
        let at = point(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
        visual.simulate_mouse_move(at, MouseButton::Left, Modifiers::none());
        visual.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(8));
    }
}

#[gpui::test]
fn a_tab_dragged_over_top_apps_previews_at_the_drawn_tile_width(cx: &mut TestAppContext) {
    let _reset = ScaleReset;
    let (browser, tiles) = top_apps_at(cx, 0.8, 1.0, 6);
    resize_sidebar(&browser, cx, 348.0);
    let row = browser.new_tab(cx, "https://dragged-row.test/");
    browser.settle_rows(cx);
    let from = browser.drawn(cx, selector("tab-row", &row)).center();
    let over = tile_bounds(&browser, cx, &tiles)[2].center();
    let window = browser.window.as_str().to_owned();
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    drag_through(&mut visual, from, over);
    let (over_tiles, target) = with_drag(&window, |s| (s.aim.over_tiles, s.tile_target));
    let drawn: Vec<f32> = tile_bounds(&browser, cx, &tiles)
        .iter()
        .map(|b| f32::from(b.size.width) / crate::scale::current())
        .collect();
    drag_through(&mut visual, over, from);
    visual.simulate_mouse_up(from, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    assert!(over_tiles, "the drag reached the Top Apps");
    let target = target.expect("the drag aimed at the Top Apps");
    assert!(
        drawn.iter().all(|w| (w - target).abs() < 0.01),
        "the drag previews {target}pt tiles while the grid draws {drawn:?}"
    );
}
