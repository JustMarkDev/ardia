use std::time::Duration;

use ardia_state::TabId;
use ardia_state::model::TabPin;
use gpui::{
    Bounds, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, point,
};

use super::support::{Browser, SteppedClock, release};
use crate::sidebar::drag_motion;

fn sel(prefix: &str, tab: &TabId) -> &'static str {
    Box::leak(format!("{prefix}:{}", tab.as_str()).into_boxed_str())
}

fn frame(browser: &Browser, cx: &mut TestAppContext, ms: u64) {
    crate::sidebar::motion_clock::advance(Duration::from_millis(ms));
    cx.executor().advance_clock(Duration::from_millis(ms));
    browser.redraw(cx);
}

fn mv(v: &mut VisualTestContext, at: Point<Pixels>) {
    v.simulate_mouse_move(at, Some(MouseButton::Left), Modifiers::none());
    v.run_until_parked();
}

fn row(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) -> Bounds<Pixels> {
    browser
        .bounds(cx, sel("tab-row", tab))
        .unwrap_or_else(|| panic!("the row of {tab:?} is drawn"))
}

#[derive(Clone, Copy, Debug)]
struct Face {
    bounds: Bounds<Pixels>,
    shadow: f32,
}

fn landing_face(browser: &Browser, cx: &mut TestAppContext) -> Option<Face> {
    let bounds = browser
        .bounds(cx, "drag-ghost-row-face")
        .or_else(|| browser.bounds(cx, "drag-ghost-tile-face"))?;
    let shadow = browser
        .handle
        .update(cx, |_, window, _| {
            let scale = window.scale_factor();
            let scene = window.rendered_scene().flatten_groups();
            let dropped_below = |b: Bounds<gpui::ScaledPixels>| {
                (b.origin.x.0 / scale - f32::from(bounds.origin.x)).abs() < 1.0
                    && (b.size.width.0 / scale - f32::from(bounds.size.width)).abs() < 1.0
                    && b.origin.y.0 / scale - f32::from(bounds.origin.y) > 2.0
                    && b.origin.y.0 / scale - f32::from(bounds.origin.y) < 8.0
            };
            scene
                .shadows
                .iter()
                .filter(|s| !s.inset.as_bool() && dropped_below(s.shape_bounds))
                .map(|s| s.color.a)
                .fold(0.0, f32::max)
        })
        .expect("the window is open");
    Some(Face { bounds, shadow })
}

fn landing_faces(browser: &Browser, cx: &mut TestAppContext) -> Vec<Face> {
    let mut faces = Vec::new();
    while let Some(face) = landing_face(browser, cx) {
        faces.push(face);
        assert!(faces.len() < 80, "the landing ends");
        frame(browser, cx, 8);
    }
    faces
}

#[gpui::test]
fn a_dropped_row_sheds_its_lift_as_it_lands(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let tabs: Vec<TabId> = ["a", "b", "c", "d", "e"]
        .iter()
        .map(|h| browser.new_tab(cx, &format!("https://{h}.test/")))
        .collect();
    browser.settle_rows(cx);
    let (from, onto) = (row(&browser, cx, &tabs[3]), row(&browser, cx, &tabs[1]));
    let target = point(from.center().x, onto.bottom());
    let mut v = browser.visual(cx);
    v.simulate_mouse_down(from.center(), MouseButton::Left, Modifiers::none());
    for k in 1..=8 {
        let t = k as f32 / 8.0;
        mv(&mut v, from.center() + (target - from.center()) * t);
        frame(&browser, cx, 16);
    }
    release(&mut v, target);
    frame(&browser, cx, 8);
    let faces = landing_faces(&browser, cx);
    assert!(faces.len() >= 3, "the ghost lands over frames: {faces:?}");
    let shadows: Vec<f32> = faces.iter().map(|f| f.shadow).collect();
    assert!(shadows[0] > 0.05, "the drop starts lifted: {shadows:?}");
    assert!(
        shadows.windows(2).all(|pair| pair[1] <= pair[0] + 1e-4),
        "the lift only eases down: {shadows:?}"
    );
    assert!(
        *shadows.last().unwrap() < shadows[0] * 0.15,
        "the last landing frame is almost the resting row: {shadows:?}"
    );
    assert!(
        !drag_motion::row_room(browser.window.as_str(), &tabs[3]).is_some_and(|r| r.hidden),
        "the row shows once the ghost is gone"
    );
}

#[gpui::test]
fn a_drop_mid_morph_lands_from_the_shape_the_ghost_shows(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let tabs: Vec<TabId> = ["a", "b", "c", "d", "e", "f"]
        .iter()
        .map(|h| browser.new_tab(cx, &format!("https://{h}.test/")))
        .collect();
    browser.pin_tabs(cx, tabs[..2].to_vec(), Some(TabPin::TILE));
    browser.settle_rows(cx);
    let grid = browser.bounds(cx, "pinned-grid").expect("the grid");
    let (from, onto) = (row(&browser, cx, &tabs[4]), row(&browser, cx, &tabs[2]));
    let over_tiles = point(from.center().x, grid.center().y);
    let mut v = browser.visual(cx);
    v.simulate_mouse_down(from.center(), MouseButton::Left, Modifiers::none());
    for k in 1..=6 {
        let t = k as f32 / 6.0;
        mv(&mut v, from.center() + (over_tiles - from.center()) * t);
        frame(&browser, cx, 16);
    }
    for _ in 0..12 {
        mv(&mut v, over_tiles);
        frame(&browser, cx, 16);
    }
    let tile_face = landing_face(&browser, cx).expect("the ghost over the tiles");
    let target = point(from.center().x, onto.center().y);
    mv(&mut v, target);
    frame(&browser, cx, 8);
    let held = landing_face(&browser, cx).expect("the ghost mid-morph");
    release(&mut v, target);
    let faces = landing_faces(&browser, cx);
    let row_width = f32::from(onto.size.width);
    let widths: Vec<f32> = faces
        .iter()
        .map(|f| f32::from(f.bounds.size.width))
        .collect();
    let held_width = f32::from(held.bounds.size.width);
    assert!(
        held_width < row_width - 20.0,
        "the drop happens mid-morph: tile {:?}, held {held_width}, row {row_width}",
        tile_face.bounds.size.width
    );
    let first = widths[0];
    assert!(
        (first - held_width).abs() < (row_width - held_width) * 0.5,
        "the landing starts from the shown width {held_width}, not the row's: {widths:?}"
    );
    assert!(
        widths.windows(2).all(|pair| pair[1] >= pair[0] - 0.01),
        "the width only grows toward the row: {widths:?}"
    );
    let lefts: Vec<f32> = faces.iter().map(|f| f32::from(f.bounds.origin.x)).collect();
    let held_left = f32::from(held.bounds.origin.x);
    assert!(
        (lefts[0] - held_left).abs() < (held_left - f32::from(onto.origin.x)).abs().max(8.0),
        "the landing starts where the face was: held {held_left}, landing {lefts:?}"
    );
}

fn grid_frames(
    browser: &Browser,
    cx: &mut TestAppContext,
    first_tile: &TabId,
    below: &TabId,
) -> Vec<(f32, f32, f32, f32)> {
    let mut frames = Vec::new();
    for _ in 0..40 {
        let tile = browser
            .bounds(cx, sel("tile", first_tile))
            .expect("the first tile");
        let row = row(browser, cx, below);
        let grid = browser.bounds(cx, "pinned-grid").expect("the grid");
        frames.push((
            f32::from(tile.origin.x),
            f32::from(tile.size.width),
            f32::from(row.origin.y),
            f32::from(grid.size.height),
        ));
        frame(browser, cx, 8);
    }
    frames
}

fn glides(values: &[f32], label: &str) {
    let (from, to) = (values[0], *values.last().unwrap());
    let span = (to - from).abs();
    let largest = values
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).abs())
        .fold(0.0, f32::max);
    assert!(
        span < 0.5 || largest < span * 0.45,
        "{label} moves over frames, not in one step: {values:?}"
    );
    let toward = (to - from).signum();
    assert!(
        values
            .windows(2)
            .all(|pair| (pair[1] - pair[0]) * toward >= -0.01),
        "{label} never overshoots or turns back: {values:?}"
    );
}

#[gpui::test]
fn pinning_and_unpinning_from_a_command_glides_the_tiles_and_the_list(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let tabs: Vec<TabId> = ["a", "b", "c", "d", "e", "f"]
        .iter()
        .map(|h| browser.new_tab(cx, &format!("https://{h}.test/")))
        .collect();
    browser.pin_tabs(cx, vec![tabs[0].clone()], Some(TabPin::TILE));
    browser.settle_rows(cx);
    let inner = f32::from(
        browser
            .bounds(cx, "pinned-grid")
            .expect("the grid")
            .size
            .width,
    );
    let balanced = browser.state().settings.balanced_top_apps;
    let full = (1..5)
        .find(|n| crate::sidebar::pinned_grid::pin_grid(n + 1, inner, balanced).0 <= *n)
        .expect("a row fills before five tiles");
    let alone = browser
        .bounds(cx, sel("tile", &tabs[0]))
        .expect("the first tile");
    browser.pin_tabs(cx, vec![tabs[1].clone()], Some(TabPin::TILE));
    let shared: Vec<f32> = std::iter::once(f32::from(alone.size.width))
        .chain(
            grid_frames(&browser, cx, &tabs[0], &tabs[5])
                .iter()
                .map(|f| f.1),
        )
        .collect();
    assert!(
        shared[0] - shared.last().unwrap() > 20.0,
        "a second tile narrows the first: {shared:?}"
    );
    glides(
        &shared,
        "the first tile's width as a second tile joins its row",
    );
    browser.pin_tabs(cx, tabs[2..full].to_vec(), Some(TabPin::TILE));
    browser.settle_rows(cx);
    for _ in 0..30 {
        frame(&browser, cx, 16);
    }
    let (below, pinning) = (tabs[full].clone(), tabs[5].clone());
    let tile = browser
        .bounds(cx, sel("tile", &tabs[0]))
        .expect("the first tile");
    let rest = (
        f32::from(tile.origin.x),
        f32::from(tile.size.width),
        f32::from(row(&browser, cx, &below).origin.y),
        f32::from(
            browser
                .bounds(cx, "pinned-grid")
                .expect("the grid")
                .size
                .height,
        ),
    );

    browser.pin_tabs(cx, vec![pinning.clone()], Some(TabPin::TILE));
    let pinned: Vec<_> = std::iter::once(rest)
        .chain(grid_frames(&browser, cx, &tabs[0], &below))
        .collect();
    let ys: Vec<f32> = pinned.iter().map(|f| f.2).collect();
    assert!(
        ys.last().unwrap() - ys[0] > 20.0,
        "the grid gains a row and the list moves down: {ys:?}"
    );
    glides(&ys, "the row below the grid");
    glides(
        &pinned.iter().map(|f| f.3).collect::<Vec<_>>(),
        "the grid's height",
    );
    glides(
        &pinned.iter().map(|f| f.1).collect::<Vec<_>>(),
        "the first tile's width",
    );
    glides(
        &pinned.iter().map(|f| f.0).collect::<Vec<_>>(),
        "the first tile's left edge",
    );

    browser.pin_tabs(cx, vec![pinning], None);
    let unpinned: Vec<_> = std::iter::once(*pinned.last().unwrap())
        .chain(grid_frames(&browser, cx, &tabs[0], &below))
        .collect();
    let heights: Vec<f32> = unpinned.iter().map(|f| f.3).collect();
    assert!(
        heights[0] - heights.last().unwrap() > 20.0,
        "the grid loses a row: {heights:?}"
    );
    glides(&heights, "the grid's height");
    glides(
        &unpinned.iter().map(|f| f.2).collect::<Vec<_>>(),
        "the row below as the grid shrinks and the unpinned row joins the list",
    );
    glides(
        &unpinned.iter().map(|f| f.1).collect::<Vec<_>>(),
        "the first tile's width",
    );
    let last = unpinned.last().unwrap();
    let settled = grid_frames(&browser, cx, &tabs[0], &below)[0];
    assert!(
        (last.3 - settled.3).abs() < 0.5 && (last.1 - settled.1).abs() < 0.5,
        "the last frame is the resting layout: {last:?} vs {settled:?}"
    );
}
