use std::time::Instant;

use ardia_state::TabId;
use ardia_state::model::TabPin;
use gpui::{Bounds, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, point, px};

use super::support::{Browser, FRAME, SteppedClock, tab_selector as selector};
use crate::sidebar::drag::{self, DropSpot};

const TILE_FACE: &str = "drag-ghost-tile-face";
const ROW_FACE: &str = "drag-ghost-row-face";
const SETTLE_FRAMES: usize = 40;

fn pinned(browser: &Browser, cx: &mut TestAppContext, count: usize) -> Vec<TabId> {
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new().set("addressBar", "sidebar"),
    );
    let made: Vec<TabId> = (0..count)
        .map(|n| browser.new_tab(cx, &format!("https://app{n}.test/")))
        .collect();
    for tab in &made {
        browser.set_pin(cx, tab, Some(TabPin::TILE));
    }
    browser.redraw(cx);
    browser.settle_rows(cx);
    made
}

fn tile(visual: &mut VisualTestContext, tab: &TabId) -> Option<Bounds<Pixels>> {
    visual.debug_bounds(selector("tile", tab))
}

fn shown_tile(visual: &mut VisualTestContext, tab: &TabId) -> Bounds<Pixels> {
    tile(visual, tab).unwrap_or_else(|| panic!("the tile for {tab:?} is drawn"))
}

fn frame(visual: &mut VisualTestContext) {
    crate::sidebar::motion_clock::advance(FRAME);
    visual.update(|window, _| window.refresh());
    visual.run_until_parked();
}

fn move_to(visual: &mut VisualTestContext, at: Point<Pixels>) {
    visual.simulate_mouse_move(at, MouseButton::Left, gpui::Modifiers::none());
    visual.run_until_parked();
}

fn press_and_lift(visual: &mut VisualTestContext, from: Point<Pixels>) {
    visual.simulate_mouse_down(from, MouseButton::Left, gpui::Modifiers::none());
    move_to(visual, from + point(px(0.), px(-12.)));
    move_to(visual, from + point(px(0.), px(-14.)));
}

fn release(visual: &mut VisualTestContext, at: Point<Pixels>) {
    visual.simulate_mouse_up(at, MouseButton::Left, gpui::Modifiers::none());
    visual.run_until_parked();
}

fn spot(browser: &Browser) -> Option<DropSpot> {
    drag::with_drag(browser.window.as_str(), |s| s.aim.spot.clone())
}

fn settle(visual: &mut VisualTestContext) {
    for _ in 0..SETTLE_FRAMES {
        frame(visual);
    }
}

fn path_of<T: Copy>(
    frames: usize,
    visual: &mut VisualTestContext,
    read: impl Fn(&mut VisualTestContext) -> T,
) -> Vec<T> {
    let mut seen = vec![read(visual)];
    for _ in 0..frames {
        frame(visual);
        seen.push(read(visual));
    }
    seen
}

fn assert_eases_without_overshoot(name: &str, seen: &[f32], from: f32, to: f32) {
    let span = to - from;
    assert!(
        span.abs() > 4.0,
        "{name}: the test needs a real move, {from} -> {to}"
    );
    let progress: Vec<f32> = seen.iter().map(|v| (v - from) / span).collect();
    assert!(
        progress[0] < 0.05,
        "{name} starts where it was instead of jumping: {seen:?}"
    );
    assert!(
        progress.iter().any(|p| *p > 0.1 && *p < 0.9),
        "{name} passes through the middle of its move: {seen:?}"
    );
    for pair in progress.windows(2) {
        assert!(pair[1] >= pair[0] - 0.01, "{name} never backs up: {seen:?}");
    }
    assert!(
        progress.iter().all(|p| *p <= 1.0 + 0.5 / span.abs()),
        "{name} never overshoots its slot: {seen:?}"
    );
    let last = *seen.last().unwrap();
    assert!(
        (last - to).abs() <= 0.5,
        "{name} comes to rest in its slot: {seen:?} -> {to}"
    );
}

#[gpui::test]
fn a_tile_carried_beside_the_grid_stays_a_full_tile_and_the_grid_never_empties(
    cx: &mut TestAppContext,
) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let tabs = pinned(&browser, cx, 3);
    let mut visual = browser.visual(cx);
    let first = shown_tile(&mut visual, &tabs[0]);
    let last = shown_tile(&mut visual, &tabs[2]);
    let lifted = shown_tile(&mut visual, &tabs[1]);
    press_and_lift(&mut visual, lifted.center());
    let y = first.center().y;
    let stops = [
        point(first.left() - px(4.), y),
        point(first.left() + px(2.), first.top() - px(6.)),
        point(first.center().x, y),
        point(last.center().x, y),
        point(last.right() + px(4.), y),
        point(last.right() + px(4.), first.top() - px(6.)),
    ];
    for at in stops {
        move_to(&mut visual, at);
        for step in 0..12 {
            assert!(
                matches!(spot(&browser), Some(DropSpot::Tile(_))),
                "at {at:?} frame {step} the tile still aims at a grid slot: {:?}",
                spot(&browser)
            );
            assert!(
                visual.debug_bounds(ROW_FACE).is_none(),
                "at {at:?} frame {step} the lifted tile never turns into a row over the grid"
            );
            let face = visual
                .debug_bounds(TILE_FACE)
                .unwrap_or_else(|| panic!("at {at:?} frame {step} the lifted tile is drawn"));
            assert!(
                (face.size.width - lifted.size.width).abs() <= px(1.)
                    && (face.size.height - lifted.size.height).abs() <= px(1.),
                "at {at:?} frame {step} the lifted tile keeps its tile size: {face:?} vs {lifted:?}"
            );
            for tab in [&tabs[0], &tabs[2]] {
                let shown = tile(&mut visual, tab);
                assert!(
                    shown.is_some_and(|b| b.size.height >= lifted.size.height - px(1.)),
                    "at {at:?} frame {step} the resting tile {tab:?} is still drawn: {shown:?}"
                );
            }
            frame(&mut visual);
        }
    }
    release(&mut visual, point(last.center().x, y));
}

#[gpui::test]
fn the_lifted_tile_wears_its_own_tile_face(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let tabs = pinned(&browser, cx, 3);
    browser.activate_tab(cx, &tabs[1]);
    browser.redraw(cx);
    let mut visual = browser.visual(cx);
    let lifted = shown_tile(&mut visual, &tabs[1]);
    press_and_lift(&mut visual, lifted.center());
    move_to(&mut visual, lifted.center());
    settle(&mut visual);
    let face = visual
        .debug_bounds("drag-ghost-tile-look")
        .expect("the lifted tile draws the tile's own face");
    assert!((face.size.width - lifted.size.width).abs() <= px(1.));
    release(&mut visual, lifted.center());
}

#[gpui::test]
fn neighbours_slide_into_their_new_slots_instead_of_jumping(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let tabs = pinned(&browser, cx, 3);
    let mut visual = browser.visual(cx);
    let slots: Vec<Bounds<Pixels>> = tabs.iter().map(|t| shown_tile(&mut visual, t)).collect();
    assert!(
        slots
            .iter()
            .all(|b| (b.top() - slots[0].top()).abs() < px(1.)),
        "the three tiles share a row: {slots:?}"
    );
    press_and_lift(&mut visual, slots[0].center());
    move_to(
        &mut visual,
        point(slots[0].left() + px(3.), slots[0].center().y),
    );
    settle(&mut visual);
    let before = shown_tile(&mut visual, &tabs[1]);
    assert!(
        (before.left() - slots[1].left()).abs() < px(1.),
        "the second tile holds its slot while the gap sits at home: {before:?} vs {:?}, spot {:?}, over {:?}",
        slots[1],
        spot(&browser),
        drag::with_drag(browser.window.as_str(), |s| (
            s.aim.over_tiles,
            s.grip.lift.is_lifted()
        ))
    );
    move_to(
        &mut visual,
        point(slots[2].right() - px(3.), slots[2].center().y),
    );
    let moved_spot = spot(&browser);
    assert!(
        matches!(moved_spot, Some(DropSpot::Tile(index)) if index >= 2),
        "the gap moved to the end of the grid: {moved_spot:?}"
    );
    let seen = path_of(SETTLE_FRAMES, &mut visual, |v| {
        f32::from(shown_tile(v, &tabs[1]).left())
    });
    assert_eases_without_overshoot(
        "the second tile",
        &seen,
        f32::from(slots[1].left()),
        f32::from(slots[0].left()),
    );
    release(
        &mut visual,
        point(slots[2].right() - px(3.), slots[2].center().y),
    );
}

#[gpui::test]
fn a_tile_carried_into_the_list_morphs_into_a_row_and_back_while_the_grid_reflows(
    cx: &mut TestAppContext,
) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let tabs = pinned(&browser, cx, 3);
    let row = browser.new_tab(cx, "https://row.test/");
    browser.settle_rows(cx);
    let mut visual = browser.visual(cx);
    let lifted = shown_tile(&mut visual, &tabs[2]);
    let rest = shown_tile(&mut visual, &tabs[0]);
    let list_row = visual
        .debug_bounds(selector("tab-row", &row))
        .expect("the regular row");
    press_and_lift(&mut visual, lifted.center());
    move_to(&mut visual, lifted.center());
    settle(&mut visual);
    move_to(&mut visual, point(list_row.center().x, list_row.center().y));
    let mut both_faces = false;
    let mut widths = Vec::new();
    let mut grid = Vec::new();
    for _ in 0..SETTLE_FRAMES {
        let tile_face = visual.debug_bounds(TILE_FACE);
        let row_face = visual.debug_bounds(ROW_FACE);
        both_faces |= tile_face.is_some() && row_face.is_some();
        if let Some(face) = row_face.or(tile_face) {
            widths.push(f32::from(face.size.width));
        }
        grid.push(f32::from(shown_tile(&mut visual, &tabs[0]).size.width));
        frame(&mut visual);
    }
    assert!(
        both_faces,
        "the tile cross-fades into the row instead of swapping faces"
    );
    let (tile_w, row_w) = (f32::from(lifted.size.width), *widths.last().unwrap());
    assert!(row_w > tile_w + 20.0, "the ghost ends as a row: {widths:?}");
    assert!(
        widths.iter().any(|w| *w > tile_w + 2.0 && *w < row_w - 2.0),
        "the ghost widens through the frames between: {widths:?}"
    );
    let wider = *grid.last().unwrap();
    assert!(
        wider > f32::from(rest.size.width) + 4.0,
        "the grid reflows to fewer, wider columns: {grid:?}"
    );
    assert_eases_without_overshoot(
        "the first tile's width",
        &grid,
        f32::from(rest.size.width),
        wider,
    );
    move_to(&mut visual, lifted.center());
    let mut back_both = false;
    for _ in 0..SETTLE_FRAMES {
        back_both |=
            visual.debug_bounds(TILE_FACE).is_some() && visual.debug_bounds(ROW_FACE).is_some();
        frame(&mut visual);
    }
    assert!(back_both, "the row cross-fades back into a tile");
    let face = visual
        .debug_bounds(TILE_FACE)
        .expect("a tile again over the grid");
    assert!((face.size.width - lifted.size.width).abs() <= px(1.));
    release(&mut visual, lifted.center());
}

#[gpui::test]
fn a_dropped_tile_eases_from_the_ghost_into_its_slot_without_overshoot(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let tabs = pinned(&browser, cx, 3);
    let mut visual = browser.visual(cx);
    let slots: Vec<Bounds<Pixels>> = tabs.iter().map(|t| shown_tile(&mut visual, t)).collect();
    press_and_lift(&mut visual, slots[0].center());
    let at = point(slots[2].right() - px(3.), slots[2].bottom() - px(4.));
    move_to(&mut visual, at);
    settle(&mut visual);
    let ghost = visual.debug_bounds(TILE_FACE).expect("the lifted tile");
    release(&mut visual, at);
    let seen = path_of(SETTLE_FRAMES, &mut visual, |v| {
        let b = shown_tile(v, &tabs[0]);
        (f32::from(b.left()), f32::from(b.top()))
    });
    let rest = *seen.last().unwrap();
    assert!(
        (rest.0 - f32::from(slots[2].left())).abs() <= 0.5,
        "the tile lands in the last slot: {seen:?}"
    );
    assert!(
        (seen[0].0 - f32::from(ghost.left())).abs() <= 1.0
            && (seen[0].1 - f32::from(ghost.top())).abs() <= 1.0,
        "the tile starts where the ghost was let go: {:?} vs {ghost:?}",
        seen[0]
    );
    let xs: Vec<f32> = seen.iter().map(|p| p.0).collect();
    let ys: Vec<f32> = seen.iter().map(|p| p.1).collect();
    assert_eases_without_overshoot(
        "the dropped tile's top",
        &ys,
        f32::from(ghost.top()),
        rest.1,
    );
    for pair in xs.windows(2) {
        assert!(
            (pair[1] - rest.0).abs() <= (pair[0] - rest.0).abs() + 0.01,
            "the dropped tile never swings past its slot: {xs:?}"
        );
    }
}

#[gpui::test]
fn dragging_a_tile_within_one_slot_renders_each_part_at_most_once_per_move(
    cx: &mut TestAppContext,
) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let tabs = pinned(&browser, cx, 4);
    let mut visual = browser.visual(cx);
    let slots: Vec<Bounds<Pixels>> = tabs.iter().map(|t| shown_tile(&mut visual, t)).collect();
    press_and_lift(&mut visual, slots[0].center());
    move_to(&mut visual, slots[2].center());
    settle(&mut visual);
    let root = browser.handle.entity(&visual).expect("the window");
    let counts =
        |v: &mut VisualTestContext| v.update(|_, cx| root.read(cx).pane_render_counts(cx)[0]);
    let rows = crate::sidebar::tab_row::rows_built();
    let (panes, parts) = counts(&mut visual);
    let moves = 24;
    let mut spent = Vec::new();
    for n in 0..moves {
        let at = slots[2].center() + point(px((n % 6) as f32 - 3.0), px((n % 4) as f32 - 2.0));
        let started = Instant::now();
        move_to(&mut visual, at);
        spent.push(started.elapsed());
    }
    let (panes_after, parts_after) = counts(&mut visual);
    let rows_after = crate::sidebar::tab_row::rows_built();
    spent.sort();
    println!(
        "PIN_DRAG_PERF moves={moves} sidebar_renders={} part_renders={} rows_built={} median_move_us={:.0}",
        panes_after - panes,
        parts_after - parts,
        rows_after - rows,
        spent[spent.len() / 2].as_secs_f64() * 1e6
    );
    assert!(
        parts_after - parts <= (moves * tabs.len()) as u64,
        "holding a slot renders each part at most once per move, the reflow adds none"
    );
    assert!(
        rows_after - rows <= moves as u64,
        "holding a slot builds at most one row per move"
    );
    release(&mut visual, slots[2].center());
}
