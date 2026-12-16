use std::collections::HashMap;
use std::time::Duration;

use ardia_state::model::TabPin;
use ardia_state::{Action, GroupId, TabId};
use gpui::{
    Bounds, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, point, px,
};

use super::support::{Browser, tab_row, tab_row_selector};
use crate::sidebar::drag::{DropSpot, with_drag};

const FRAME: Duration = Duration::from_millis(16);
const FOLDERS: [&str; 3] = ["Kyrra", "Github", "trips"];

struct Scene {
    browser: Browser,
    tiles: Vec<TabId>,
    folders: Vec<GroupId>,
    names: HashMap<GroupId, &'static str>,
    dragged: TabId,
    today: Vec<TabId>,
}

fn scene(cx: &mut TestAppContext, tiles: usize, balanced: bool) -> Scene {
    let browser = Browser::open(cx);
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new()
            .set("addressBar", "sidebar")
            .set("balancedTopApps", balanced),
    );
    let tile_ids: Vec<TabId> = (0..tiles)
        .map(|i| browser.new_tab(cx, &format!("https://top-app-{i}.test/")))
        .collect();
    for tab in &tile_ids {
        browser.set_pin(cx, tab, Some(TabPin::TILE));
    }
    let mut folders = Vec::new();
    let mut names = HashMap::new();
    for name in FOLDERS {
        let members: Vec<TabId> = (0..2)
            .map(|i| browser.new_tab(cx, &format!("https://{name}-{i}.test/")))
            .collect();
        browser.group_tabs(cx, members, name, true);
        let group = browser
            .state()
            .groups
            .values()
            .find(|g| g.name == name)
            .map(|g| g.id.clone())
            .expect("the folder exists");
        browser.update_group(
            cx,
            &group,
            ardia_state::actions::GroupPatch {
                collapsed: Some(true),
                ..Default::default()
            },
        );
        names.insert(group.clone(), name);
        folders.push(group);
    }
    let today: Vec<TabId> = (0..4)
        .map(|i| browser.new_tab(cx, &format!("https://today-{i}.test/")))
        .collect();
    browser.activate_tab(cx, &today[3]);
    browser.redraw(cx);
    browser.settle_rows(cx);
    Scene {
        browser,
        tiles: tile_ids,
        folders,
        names,
        dragged: today[1].clone(),
        today,
    }
}

fn header_top(browser: &Browser, group: &GroupId) -> f32 {
    let key = crate::sidebar::drag_motion::group_row_key(group);
    crate::sidebar::list_motion::row_frames(browser.window.as_str())
        .into_iter()
        .find(|(id, ..)| *id == key)
        .map(|(_, top, ..)| top)
        .unwrap_or_else(|| panic!("folder {group:?} is on screen"))
}

#[derive(Clone, Debug, PartialEq)]
enum Aim {
    TopApps,
    Into(&'static str),
    Row(String),
    Nothing,
}

#[derive(Clone, Debug)]
struct Seen {
    y: f32,
    aim: Aim,
    both: bool,
    grid_bottom: f32,
    kyrra_top: f32,
}

fn seen(scene: &Scene, visual: &mut VisualTestContext, y: f32) -> Seen {
    let window = scene.browser.window.as_str();
    let (over, into, spot) = with_drag(window, |s| {
        (s.aim.over_tiles, s.aim.into.clone(), s.aim.spot.clone())
    });
    let aim = match (&into, over, &spot) {
        (Some(group), _, _) => Aim::Into(scene.names.get(group).copied().unwrap_or("other")),
        (None, true, _) => Aim::TopApps,
        (None, false, Some(spot)) => Aim::Row(format!("{spot:?}")),
        (None, false, None) => Aim::Nothing,
    };
    let grid_bottom = visual
        .debug_bounds("pinned-grid")
        .map_or(f32::NAN, |b| f32::from(b.bottom()));
    Seen {
        y,
        aim,
        both: over && into.is_some(),
        grid_bottom,
        kyrra_top: header_top(&scene.browser, &scene.folders[0]),
    }
}

fn frame(visual: &mut VisualTestContext) {
    crate::sidebar::motion_clock::advance(FRAME);
    visual.executor().advance_clock(FRAME);
    visual.update(|window, _| window.refresh());
    visual.run_until_parked();
}

fn move_to(visual: &mut VisualTestContext, at: Point<Pixels>) {
    visual.simulate_mouse_move(at, MouseButton::Left, Modifiers::none());
    frame(visual);
}

fn walk(visual: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
    let steps = (f32::from((to.y - from.y).abs()).max(f32::from((to.x - from.x).abs())) / 3.0)
        .ceil()
        .max(1.0) as usize;
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        move_to(
            visual,
            point(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t),
        );
    }
}

struct Lifted {
    visual: VisualTestContext,
    x: Pixels,
    grid: Bounds<Pixels>,
    kyrra: f32,
    last_folder: f32,
}

fn lift(scene: &Scene, cx: &mut TestAppContext) -> Lifted {
    let grid = scene.browser.drawn(cx, "pinned-grid");
    let kyrra = header_top(&scene.browser, &scene.folders[0]);
    let last_folder = header_top(&scene.browser, &scene.folders[2]);
    let from = tab_row(&scene.browser, cx, &scene.dragged).center();
    let x = grid.center().x;
    let mut visual = scene.browser.visual(cx);
    crate::sidebar::motion_clock::step_by_hand();
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    move_to(&mut visual, from + point(px(0.), px(-12.)));
    walk(
        &mut visual,
        from + point(px(0.), px(-12.)),
        point(x, grid.bottom() - px(20.)),
    );
    for _ in 0..12 {
        frame(&mut visual);
    }
    Lifted {
        visual,
        x,
        grid,
        kyrra,
        last_folder,
    }
}

fn trace(rows: &[Seen]) -> String {
    let mut out = Vec::new();
    let mut last: Option<(&Aim, bool, i32, i32)> = None;
    for s in rows {
        let key = (
            &s.aim,
            s.both,
            s.grid_bottom.round() as i32,
            s.kyrra_top.round() as i32,
        );
        if last != Some(key) {
            out.push(format!(
                "y {:.1} {:?}{} grid_bottom {:.1} kyrra_top {:.1}",
                s.y,
                s.aim,
                if s.both { " BOTH" } else { "" },
                s.grid_bottom,
                s.kyrra_top
            ));
        }
        last = Some(key);
    }
    out.join("\n")
}

fn runs(rows: &[Seen]) -> Vec<(Aim, f32, f32)> {
    let mut out: Vec<(Aim, f32, f32)> = Vec::new();
    for s in rows {
        match out.last_mut() {
            Some((aim, _, to)) if *aim == s.aim => *to = s.y,
            _ => out.push((s.aim.clone(), s.y, s.y)),
        }
    }
    out
}

fn flips_back(rows: &[Seen], only_targets: bool) -> Vec<String> {
    let runs = runs(rows);
    let mut bad = Vec::new();
    for (i, (aim, from, _)) in runs.iter().enumerate() {
        let watched = !only_targets || matches!(aim, Aim::TopApps | Aim::Into(_));
        if watched && runs[..i].iter().any(|(a, ..)| a == aim) {
            bad.push(format!("{aim:?} comes back at y {from:.1}"));
        }
    }
    bad
}

const STEP: f32 = 0.1;

fn leg(scene: &Scene, lifted: &mut Lifted, from: f32, to: f32) -> Vec<Seen> {
    let mut rows = Vec::new();
    let steps = ((to - from).abs() / STEP).round() as usize;
    for i in 0..=steps {
        let y = from + (to - from) * i as f32 / steps.max(1) as f32;
        move_to(&mut lifted.visual, point(lifted.x, px(y)));
        rows.push(seen(scene, &mut lifted.visual, y));
    }
    rows
}

fn release_at_start(lifted: &mut Lifted) {
    let at = point(lifted.x, lifted.grid.bottom() - px(20.));
    lifted
        .visual
        .simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    lifted.visual.run_until_parked();
    crate::sidebar::motion_clock::run_freely();
}

fn lit_span(rows: &[Seen], name: &str) -> f32 {
    runs(rows)
        .iter()
        .filter(|(aim, ..)| matches!(aim, Aim::Into(n) if *n == name))
        .map(|(_, from, to)| (to - from).abs())
        .fold(0.0, f32::max)
}

const STEADY_LIT: f32 = 10.0;

fn assert_steady_sweep(scene: &Scene, cx: &mut TestAppContext, label: &str) {
    let mut lifted = lift(scene, cx);
    let top = f32::from(lifted.grid.bottom()) - 20.0;
    let bottom = lifted.kyrra + 80.0;
    let above_kyrra = lifted.kyrra + 2.0;
    let down = leg(scene, &mut lifted, top, bottom);
    let up = leg(scene, &mut lifted, bottom, above_kyrra);
    let again = leg(scene, &mut lifted, above_kyrra, bottom);
    release_at_start(&mut lifted);
    let traces = format!(
        "down:\n{}\nup:\n{}\ndown again:\n{}",
        trace(&down),
        trace(&up),
        trace(&again)
    );
    let both: Vec<f32> = down
        .iter()
        .chain(&up)
        .chain(&again)
        .filter(|s| s.both)
        .map(|s| s.y)
        .collect();
    assert!(
        both.is_empty(),
        "{label}: the pill turns into a Top App while a folder is lit at {both:?}\n{traces}"
    );
    let flipped: Vec<String> = [&down, &up, &again]
        .iter()
        .flat_map(|rows| flips_back(rows, true))
        .collect();
    assert!(
        flipped.is_empty(),
        "{label}: a steady sweep flips back: {flipped:?}\n{traces}"
    );
    for (name, rows) in [("down", &down), ("up", &up), ("down again", &again)] {
        let last = rows.last().map(|s| s.y);
        let flashes: Vec<String> = runs(rows)
            .into_iter()
            .filter(|(aim, _, to)| matches!(aim, Aim::Into(_)) && Some(*to) != last)
            .filter(|(_, from, to)| (to - from).abs() < STEADY_LIT)
            .map(|(aim, from, to)| format!("{aim:?} from y {from:.1} to {to:.1}"))
            .collect();
        assert!(
            flashes.is_empty(),
            "{label}: sweeping {name}, a folder flashes: {flashes:?}\n{traces}"
        );
    }
    for (name, rows) in [("up", &up), ("down again", &again)] {
        let span = lit_span(rows, "Kyrra");
        assert!(
            span >= STEADY_LIT,
            "{label}: sweeping {name}, Kyrra stays lit for only {span:.1}pt of travel\n{traces}"
        );
    }
}

fn held_flips(scene: &Scene, cx: &mut TestAppContext, from_above: bool) -> Vec<String> {
    let mut lifted = lift(scene, cx);
    let top = f32::from(lifted.grid.bottom()) - 10.0;
    let bottom = lifted.kyrra + 30.0;
    let mut flips = Vec::new();
    let mut y = top;
    while y <= bottom {
        let approach = if from_above {
            f32::from(lifted.grid.bottom()) - 20.0
        } else {
            lifted.kyrra + 60.0
        };
        walk(
            &mut lifted.visual,
            point(lifted.x, px(approach)),
            point(lifted.x, px(y)),
        );
        let mut held = Vec::new();
        for i in 0..16 {
            let jitter = if i % 2 == 0 { 0.25 } else { -0.25 };
            move_to(&mut lifted.visual, point(lifted.x, px(y + jitter)));
            held.push(seen(scene, &mut lifted.visual, y + jitter));
        }
        let settled = &held[2..];
        let bad = flips_back(settled, false);
        if !bad.is_empty() || held.iter().any(|s| s.both) {
            flips.push(format!("held at {y:.1}: {bad:?}\n{}", trace(&held)));
        }
        y += 1.0;
    }
    release_at_start(&mut lifted);
    flips
}

#[gpui::test]
fn a_row_swept_across_six_top_apps_and_collapsed_pinned_folders_never_flips_back(
    cx: &mut TestAppContext,
) {
    let scene = scene(cx, 6, false);
    assert_steady_sweep(&scene, cx, "six Top Apps");
}

#[gpui::test]
fn a_row_held_at_the_edge_of_six_top_apps_settles_from_below(cx: &mut TestAppContext) {
    let scene = scene(cx, 6, false);
    let flips = held_flips(&scene, cx, false);
    assert!(flips.is_empty(), "{}", flips.join("\n\n"));
}

#[gpui::test]
fn a_row_held_at_the_edge_of_six_top_apps_settles_from_above(cx: &mut TestAppContext) {
    let scene = scene(cx, 6, false);
    let flips = held_flips(&scene, cx, true);
    assert!(flips.is_empty(), "{}", flips.join("\n\n"));
}

#[gpui::test]
fn a_row_swept_across_three_top_apps_and_collapsed_pinned_folders_never_flips_back(
    cx: &mut TestAppContext,
) {
    let scene = scene(cx, 3, false);
    assert_steady_sweep(&scene, cx, "three Top Apps");
}

#[gpui::test]
fn a_row_swept_across_nine_top_apps_and_collapsed_pinned_folders_never_flips_back(
    cx: &mut TestAppContext,
) {
    let scene = scene(cx, 9, false);
    assert_steady_sweep(&scene, cx, "nine Top Apps");
}

#[gpui::test]
fn a_row_swept_across_balanced_top_apps_and_collapsed_pinned_folders_never_flips_back(
    cx: &mut TestAppContext,
) {
    let scene = scene(cx, 6, true);
    assert_steady_sweep(&scene, cx, "six balanced Top Apps");
}

#[gpui::test]
fn a_row_dropped_on_six_top_apps_becomes_the_seventh(cx: &mut TestAppContext) {
    let scene = scene(cx, 6, false);
    let mut lifted = lift(&scene, cx);
    let at = point(lifted.grid.right() - px(2.), lifted.grid.bottom() - px(20.));
    for _ in 0..6 {
        move_to(&mut lifted.visual, at);
    }
    lifted
        .visual
        .simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    lifted.visual.run_until_parked();
    crate::sidebar::motion_clock::run_freely();
    let state = scene.browser.state();
    assert_eq!(
        state
            .tab(scene.dragged.as_str())
            .and_then(|t| t.pin.clone()),
        Some(TabPin::TILE),
        "the row lands as a Top App"
    );
    let tiles = state
        .window(scene.browser.window.as_str())
        .map(|w| w.tab_ids.clone())
        .unwrap_or_default()
        .iter()
        .filter(|id| {
            state
                .tab(id.as_str())
                .and_then(|t| t.pin.clone())
                .is_some_and(|p| p.is_tile())
        })
        .count();
    assert_eq!(tiles, scene.tiles.len() + 1);
}

#[gpui::test]
fn a_row_dropped_on_the_first_collapsed_pinned_folder_goes_inside(cx: &mut TestAppContext) {
    let scene = scene(cx, 6, false);
    let mut lifted = lift(&scene, cx);
    let centre = lifted.kyrra
        + (ardia_theme::layout::sidebar::GROUP_BORDER
            + ardia_theme::layout::sidebar::row_height() / 2.0)
            * crate::scale::current();
    let at = point(lifted.x, px(centre));
    walk(
        &mut lifted.visual,
        point(lifted.x, px(lifted.last_folder + 20.0)),
        at,
    );
    for _ in 0..6 {
        move_to(&mut lifted.visual, at);
    }
    let into = crate::sidebar::drag::snapshot_into(scene.browser.window.as_str());
    lifted
        .visual
        .simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    lifted.visual.run_until_parked();
    crate::sidebar::motion_clock::run_freely();
    assert_eq!(into.as_ref(), Some(&scene.folders[0]), "Kyrra is lit");
    let state = scene.browser.state();
    assert_eq!(
        state.group_of(scene.dragged.as_str()).map(|g| g.id.clone()),
        Some(scene.folders[0].clone()),
        "the row drops into Kyrra"
    );
    assert_eq!(
        state
            .tab(scene.dragged.as_str())
            .and_then(|t| t.pin.clone()),
        None
    );
}

fn tile_order(scene: &Scene) -> Vec<TabId> {
    let state = scene.browser.state();
    state
        .window(scene.browser.window.as_str())
        .map(|w| w.tab_ids.clone())
        .unwrap_or_default()
        .into_iter()
        .filter(|id| {
            state
                .tab(id.as_str())
                .and_then(|t| t.pin.clone())
                .is_some_and(|p| p.is_tile())
        })
        .collect()
}

fn seventh_slot(scene: &Scene, cx: &mut TestAppContext) -> Point<Pixels> {
    let tile = |cx: &mut TestAppContext, i: usize| {
        let selector: &'static str =
            Box::leak(format!("tile:{}", scene.tiles[i].as_str()).into_boxed_str());
        scene.browser.drawn(cx, selector)
    };
    let first = tile(cx, 0);
    let below_first = tile(cx, 3);
    let pitch = below_first.top() - first.top();
    point(first.center().x, below_first.center().y + pitch)
}

#[gpui::test]
fn a_row_dropped_on_the_centre_of_the_painted_seventh_slot_becomes_the_last_top_app(
    cx: &mut TestAppContext,
) {
    let scene = scene(cx, 6, false);
    let centre = seventh_slot(&scene, cx);
    let mut lifted = lift(&scene, cx);
    walk(
        &mut lifted.visual,
        point(lifted.x, lifted.grid.bottom() - px(20.)),
        centre,
    );
    for _ in 0..6 {
        move_to(&mut lifted.visual, centre);
    }
    let over = with_drag(scene.browser.window.as_str(), |s| s.aim.over_tiles);
    let grid = lifted.visual.debug_bounds("pinned-grid");
    lifted
        .visual
        .simulate_mouse_up(centre, MouseButton::Left, Modifiers::none());
    lifted.visual.run_until_parked();
    crate::sidebar::motion_clock::run_freely();
    assert!(
        over,
        "the painted seventh slot still targets Top Apps at its centre {centre:?}, grid {grid:?}"
    );
    let order = tile_order(&scene);
    assert_eq!(order.len(), scene.tiles.len() + 1, "{order:?}");
    assert_eq!(
        order.last(),
        Some(&scene.dragged),
        "the row lands in the seventh slot"
    );
}

#[gpui::test]
fn a_row_brought_down_onto_a_collapsed_pinned_folder_from_above_goes_inside(
    cx: &mut TestAppContext,
) {
    let scene = scene(cx, 6, false);
    let mut lifted = lift(&scene, cx);
    let window = scene.browser.window.as_str().to_owned();
    let below = lifted.kyrra + 80.0;
    let above = lifted.kyrra + 2.0;
    walk(
        &mut lifted.visual,
        point(lifted.x, lifted.grid.bottom() - px(20.)),
        point(lifted.x, px(below)),
    );
    walk(
        &mut lifted.visual,
        point(lifted.x, px(below)),
        point(lifted.x, px(above)),
    );
    for _ in 0..12 {
        frame(&mut lifted.visual);
    }
    let shown = header_top(&scene.browser, &scene.folders[0]);
    let centre = shown
        + (ardia_theme::layout::sidebar::GROUP_BORDER
            + ardia_theme::layout::sidebar::row_height() / 2.0)
            * crate::scale::current();
    let descent = leg(&scene, &mut lifted, above, centre);
    let mut held = Vec::new();
    for _ in 0..12 {
        move_to(&mut lifted.visual, point(lifted.x, px(centre)));
        held.push(seen(&scene, &mut lifted.visual, centre));
    }
    let into = crate::sidebar::drag::snapshot_into(&window);
    lifted.visual.simulate_mouse_up(
        point(lifted.x, px(centre)),
        MouseButton::Left,
        Modifiers::none(),
    );
    lifted.visual.run_until_parked();
    crate::sidebar::motion_clock::run_freely();
    let traces = format!(
        "gap above Kyrra moved it to {shown:.1}\ndescent:\n{}\nheld:\n{}",
        trace(&descent),
        trace(&held)
    );
    assert!(
        flips_back(&descent, true).is_empty() && flips_back(&held, false).is_empty(),
        "coming down onto Kyrra flickers\n{traces}"
    );
    assert!(
        held.iter().all(|s| s.aim == Aim::Into("Kyrra")),
        "Kyrra stays lit while held\n{traces}"
    );
    assert_eq!(into.as_ref(), Some(&scene.folders[0]), "{traces}");
    assert_eq!(
        scene
            .browser
            .state()
            .group_of(scene.dragged.as_str())
            .map(|g| g.id.clone()),
        Some(scene.folders[0].clone()),
        "the row drops into Kyrra"
    );
}

#[gpui::test]
fn a_top_app_held_over_a_collapsed_pinned_folder_keeps_its_row_face(cx: &mut TestAppContext) {
    let scene = scene(cx, 6, false);
    let window = scene.browser.window.as_str().to_owned();
    let selector: &'static str =
        Box::leak(format!("tile:{}", scene.tiles[5].as_str()).into_boxed_str());
    let from = scene.browser.drawn(cx, selector).center();
    let trips = header_top(&scene.browser, &scene.folders[2]);
    let x = scene.browser.drawn(cx, "pinned-grid").center().x;
    let centre = trips
        + (ardia_theme::layout::sidebar::GROUP_BORDER
            + ardia_theme::layout::sidebar::row_height() / 2.0)
            * crate::scale::current();
    let mut visual = scene.browser.visual(cx);
    crate::sidebar::motion_clock::step_by_hand();
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    move_to(&mut visual, from + point(px(0.), px(12.)));
    walk(
        &mut visual,
        from + point(px(0.), px(12.)),
        point(x, px(trips + 80.0)),
    );
    walk(
        &mut visual,
        point(x, px(trips + 80.0)),
        point(x, px(centre)),
    );
    let mut faces = Vec::new();
    for _ in 0..8 {
        move_to(&mut visual, point(x, px(centre)));
        faces.push(with_drag(&window, |s| {
            (
                s.aim.into.clone(),
                Some(s.kind),
                crate::sidebar::drag::ghost_tile_face(
                    s.aim.over_tiles,
                    s.aim.into.is_some(),
                    s.kind == crate::sidebar::drag::DragKind::Tile,
                    s.aim.spot.as_ref(),
                ),
            )
        }));
    }
    visual.simulate_mouse_up(point(x, px(centre)), MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    crate::sidebar::motion_clock::run_freely();
    assert!(
        faces
            .iter()
            .all(|(into, kind, _)| into.as_ref() == Some(&scene.folders[2])
                && *kind == Some(crate::sidebar::drag::DragKind::Tile)),
        "the Top App lights trips while held on it: {faces:?}"
    );
    assert!(
        faces.iter().all(|(.., tile_face)| !tile_face),
        "the pill keeps its row face while trips is lit: {faces:?}"
    );
}

fn tile_bounds(scene: &Scene, cx: &mut TestAppContext, index: usize) -> Bounds<Pixels> {
    let selector: &'static str =
        Box::leak(format!("tile:{}", scene.tiles[index].as_str()).into_boxed_str());
    scene.browser.drawn(cx, selector)
}

fn assert_solo_last_row(scene: &Scene, cx: &mut TestAppContext) {
    let row_above = tile_bounds(scene, cx, 3).top();
    assert_eq!(tile_bounds(scene, cx, 5).top(), row_above);
    assert!(
        tile_bounds(scene, cx, 6).top() > row_above,
        "the seventh Top App sits alone in the last row"
    );
}

struct TileDrag {
    visual: VisualTestContext,
    from: Point<Pixels>,
}

fn lift_tile(scene: &Scene, cx: &mut TestAppContext, index: usize) -> TileDrag {
    let from = tile_bounds(scene, cx, index).center();
    let mut visual = scene.browser.visual(cx);
    crate::sidebar::motion_clock::step_by_hand();
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    move_to(&mut visual, from + point(px(0.), px(12.)));
    TileDrag { visual, from }
}

fn hold(visual: &mut VisualTestContext, at: Point<Pixels>) {
    for _ in 0..30 {
        move_to(visual, at);
    }
}

fn drop_at(visual: &mut VisualTestContext, at: Point<Pixels>) {
    visual.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn a_top_app_dragged_out_of_a_solo_last_row_opens_the_row_gap_under_the_pointer(
    cx: &mut TestAppContext,
) {
    let scene = scene(cx, 7, false);
    assert_solo_last_row(&scene, cx);
    let window = scene.browser.window.as_str().to_owned();
    let resting_grid = scene.browser.drawn(cx, "pinned-grid");
    let row = tab_row(&scene.browser, cx, &scene.today[2]);
    let mut drag = lift_tile(&scene, cx, 6);
    let at = point(drag.from.x, row.top() + px(4.));
    walk(&mut drag.visual, drag.from + point(px(0.), px(12.)), at);
    hold(&mut drag.visual, at);
    let spot = with_drag(&window, |s| s.aim.spot.clone());
    let grid = drag.visual.debug_bounds("pinned-grid");
    let Some(DropSpot::BeforeRow(target)) = spot.clone() else {
        panic!("the gap opens between list rows, not {spot:?}");
    };
    let drawn = drag
        .visual
        .debug_bounds(tab_row_selector(&target))
        .expect("the row below the gap while dragging");
    drop_at(&mut drag.visual, at);
    let m = crate::sidebar::drag_motion::Metrics::now();
    let seen = format!(
        "pointer {at:?}, spot {spot:?}, row below the gap drawn at {drawn:?}, grid {grid:?} (resting {resting_grid:?})"
    );
    assert_eq!(
        grid.map(|g| g.size.height),
        Some(resting_grid.size.height),
        "the grid keeps its rows while the Top App is out: {seen}"
    );
    assert!(
        drawn.top() - px(m.pitch) <= at.y && at.y <= drawn.top() + px(m.height / 2.0),
        "the gap is drawn at the pointer, not a Top App row away: {seen}"
    );
    let state = scene.browser.state();
    let order = state
        .window(window.as_str())
        .map(|w| w.tab_ids.clone())
        .unwrap_or_default();
    let landed = order.iter().position(|id| *id == scene.tiles[6]);
    let after = order.iter().position(|id| *id == target);
    assert_eq!(
        state
            .tab(scene.tiles[6].as_str())
            .and_then(|t| t.pin.clone()),
        None,
        "the Top App lands in the list"
    );
    assert_eq!(
        landed.map(|i| i + 1),
        after,
        "the Top App lands right above the row below the gap: {order:?}"
    );
}

#[gpui::test]
fn a_top_app_dragged_out_of_a_solo_last_row_lights_the_folder_under_the_pointer(
    cx: &mut TestAppContext,
) {
    let scene = scene(cx, 7, false);
    assert_solo_last_row(&scene, cx);
    let window = scene.browser.window.as_str().to_owned();
    let github = header_top(&scene.browser, &scene.folders[1]);
    let trips = header_top(&scene.browser, &scene.folders[2]);
    let header = (ardia_theme::layout::sidebar::GROUP_BORDER
        + ardia_theme::layout::sidebar::row_height())
        * crate::scale::current();
    let mut drag = lift_tile(&scene, cx, 6);
    let x = drag.from.x;
    let below = point(x, px(trips + 80.0));
    let centre = point(x, px(github + header / 2.0));
    walk(&mut drag.visual, drag.from + point(px(0.), px(12.)), below);
    walk(&mut drag.visual, below, centre);
    hold(&mut drag.visual, centre);
    let into = crate::sidebar::drag::snapshot_into(&window);
    let drawn = header_top(&scene.browser, &scene.folders[1]);
    let grid = drag.visual.debug_bounds("pinned-grid");
    drop_at(&mut drag.visual, centre);
    let seen = format!(
        "pointer {centre:?}, lit {:?}, Github drawn at {drawn:.1} (resting {github:.1}), grid {grid:?}",
        into.as_ref().and_then(|g| scene.names.get(g))
    );
    assert_eq!(
        into.as_ref(),
        Some(&scene.folders[1]),
        "Github lights: {seen}"
    );
    assert!(
        drawn <= f32::from(centre.y) && f32::from(centre.y) <= drawn + header,
        "the lit folder is drawn under the pointer: {seen}"
    );
    assert_eq!(
        scene
            .browser
            .state()
            .group_of(scene.tiles[6].as_str())
            .map(|g| g.id.clone()),
        Some(scene.folders[1].clone()),
        "the Top App drops into Github: {seen}"
    );
}

#[gpui::test]
fn a_top_app_brought_back_onto_the_spare_slot_lands_there_not_in_the_folder_above(
    cx: &mut TestAppContext,
) {
    let scene = scene(cx, 5, false);
    scene.browser.act(
        cx,
        Action::AddToTileFolder {
            tabs: vec![scene.tiles[4].clone()],
            onto: scene.tiles[3].clone(),
            before: None,
        },
    );
    scene.browser.redraw(cx);
    scene.browser.settle_rows(cx);
    let window = scene.browser.window.as_str().to_owned();
    let first = tile_bounds(&scene, cx, 0);
    let third = tile_bounds(&scene, cx, 2);
    let grid = scene.browser.drawn(cx, "pinned-grid");
    assert!(
        third.top() == first.top() && grid.bottom() > first.bottom() + first.size.height / 2.0,
        "three Top Apps fill the first row and the folder sits alone below: grid {grid:?}"
    );
    let spare = point(first.center().x, grid.bottom() - first.size.height / 2.0);
    let list = tab_row(&scene.browser, cx, &scene.today[2]).center();
    let mut drag = lift_tile(&scene, cx, 0);
    let below = point(spare.x, list.y);
    walk(&mut drag.visual, drag.from + point(px(0.), px(12.)), below);
    hold(&mut drag.visual, below);
    walk(&mut drag.visual, below, spare);
    hold(&mut drag.visual, spare);
    let (spot, over) = with_drag(&window, |s| (s.aim.spot.clone(), s.aim.over_tiles));
    let shown = drag.visual.debug_bounds("pinned-grid");
    drop_at(&mut drag.visual, spare);
    let seen = format!("pointer {spare:?}, spot {spot:?}, over {over}, grid {shown:?}");
    assert!(over, "the spare slot targets Top Apps: {seen}");
    assert_eq!(
        spot,
        Some(DropSpot::Tile(3)),
        "the spare slot is the gap at the end of the grid: {seen}"
    );
    let state = scene.browser.state();
    assert_eq!(
        state
            .tab(scene.tiles[0].as_str())
            .and_then(|t| t.pin.clone()),
        Some(TabPin::TILE),
        "the Top App stays a Top App outside the folder: {seen}"
    );
    let order = tile_order(&scene);
    assert_eq!(
        order.iter().position(|id| *id == scene.tiles[0]),
        Some(order.len() - 1),
        "the Top App lands in the spare slot at the end: {order:?}"
    );
}

fn tremble(scene: &Scene, lifted: &mut Lifted, y: f32) -> Vec<Aim> {
    (0..16)
        .map(|i| {
            let at = y + if i % 2 == 0 { 0.25 } else { -0.25 };
            move_to(&mut lifted.visual, point(lifted.x, px(at)));
            seen(scene, &mut lifted.visual, at).aim
        })
        .collect()
}

#[gpui::test]
fn a_row_held_at_a_collapsed_folders_bottom_edge_keeps_inside_or_after(cx: &mut TestAppContext) {
    let scene = scene(cx, 6, false);
    let mut lifted = lift(&scene, cx);
    let after = Aim::Row(format!(
        "{:?}",
        crate::sidebar::drag::DropSpot::AfterRow(crate::sidebar::drag_motion::group_row_key(
            &scene.folders[0]
        ))
    ));
    let state = scene.browser.state();
    let kyrra_members: Vec<Aim> = state
        .window(scene.browser.window.as_str())
        .map(|w| w.tab_ids.clone())
        .unwrap_or_default()
        .into_iter()
        .filter(|id| state.group_of(id.as_str()).map(|g| &g.id) == Some(&scene.folders[0]))
        .map(|id| {
            Aim::Row(format!(
                "{:?}",
                crate::sidebar::drag::DropSpot::BeforeRow(id)
            ))
        })
        .collect();
    assert_eq!(kyrra_members.len(), 2);
    let inside_of = |aim: &Aim| kyrra_members.contains(aim);
    let header_key = crate::sidebar::drag_motion::group_row_key(&scene.folders[0]);
    let frames = with_drag(scene.browser.window.as_str(), |s| s.aim.frames.clone());
    let header = frames
        .iter()
        .find(|f| f.tab == header_key)
        .expect("Kyrra's header is laid out");
    let first_member = frames
        .iter()
        .filter(|f| f.lane.group.as_ref() == Some(&scene.folders[0]))
        .min_by(|a, b| a.top.total_cmp(&b.top))
        .expect("Kyrra's first member is laid out");
    let height = crate::sidebar::drag_motion::Metrics::now().height;
    let edge = header.top + height / 2.0 + (first_member.top - header.top) / 2.0;
    let past = crate::sidebar::drag_motion::LEVEL_HOLD + 1.0;
    walk(
        &mut lifted.visual,
        point(lifted.x, px(first_member.top + height + 30.0)),
        point(lifted.x, px(edge)),
    );
    let from_below = tremble(&scene, &mut lifted, edge);
    move_to(&mut lifted.visual, point(lifted.x, px(edge - past)));
    let reached_after = seen(&scene, &mut lifted.visual, edge - past).aim;
    let from_above = tremble(&scene, &mut lifted, edge);
    move_to(&mut lifted.visual, point(lifted.x, px(edge + past)));
    let reached_inside = seen(&scene, &mut lifted.visual, edge + past).aim;
    release_at_start(&mut lifted);
    assert!(
        inside_of(&from_below[0]) && from_below.iter().all(|a| *a == from_below[0]),
        "held from below: {from_below:?}"
    );
    assert_eq!(reached_after, after);
    assert!(
        from_above.iter().all(|a| *a == after),
        "held from above: {from_above:?}"
    );
    assert!(inside_of(&reached_inside), "{reached_inside:?}");
}

struct Step {
    seen: Seen,
    tile_face: bool,
    row_face: bool,
}

fn step_to(scene: &Scene, visual: &mut VisualTestContext, at: Point<Pixels>) -> Step {
    move_to(visual, at);
    let seen = seen(scene, visual, f32::from(at.y));
    Step {
        seen,
        tile_face: visual.debug_bounds("drag-ghost-tile-face").is_some(),
        row_face: visual.debug_bounds("drag-ghost-row-face").is_some(),
    }
}

fn hover_the_seventh_slot(scene: &Scene, cx: &mut TestAppContext) -> (Lifted, Point<Pixels>) {
    let slot = seventh_slot(scene, cx);
    let mut lifted = lift(scene, cx);
    walk(
        &mut lifted.visual,
        point(lifted.x, lifted.grid.bottom() - px(20.)),
        slot,
    );
    for _ in 0..12 {
        move_to(&mut lifted.visual, slot);
    }
    (lifted, slot)
}

fn descend_until_lit(
    scene: &Scene,
    visual: &mut VisualTestContext,
    from: Point<Pixels>,
    step: f32,
) -> Vec<Step> {
    let mut steps = Vec::new();
    let mut at = from;
    for _ in 0..40 {
        let next = step_to(scene, visual, at);
        let lit = matches!(next.seen.aim, Aim::Into(_));
        steps.push(next);
        if lit {
            return steps;
        }
        at.y += px(step);
    }
    panic!(
        "no folder lights on the way down\n{}",
        trace(&steps.into_iter().map(|s| s.seen).collect::<Vec<_>>())
    );
}

fn release_here(visual: &mut VisualTestContext, at: Point<Pixels>) {
    visual.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    crate::sidebar::motion_clock::run_freely();
}

fn descend_from_the_seventh_slot(scene: &Scene, cx: &mut TestAppContext, step: f32) -> Vec<Step> {
    let (mut lifted, slot) = hover_the_seventh_slot(scene, cx);
    let bottom = lifted.kyrra + 90.0;
    let mut steps = Vec::new();
    let mut y = f32::from(slot.y);
    while y <= bottom {
        steps.push(step_to(scene, &mut lifted.visual, point(slot.x, px(y))));
        y += step;
    }
    release_at_start(&mut lifted);
    steps
}

fn assert_descent_lands_on_kyrra(scene: &Scene, cx: &mut TestAppContext, step: f32) {
    let steps = descend_from_the_seventh_slot(scene, cx, step);
    let rows: Vec<Seen> = steps.iter().map(|s| s.seen.clone()).collect();
    let traces = trace(&rows);
    let runs = runs(&rows);
    assert_eq!(
        runs.first().map(|(aim, ..)| aim),
        Some(&Aim::TopApps),
        "the descent starts on the seventh slot\n{traces}"
    );
    let handoff = runs.get(1);
    assert_eq!(
        handoff.map(|(aim, ..)| aim),
        Some(&Aim::Into("Kyrra")),
        "leaving the seventh slot at {step}pt a frame hands straight to Kyrra\n{traces}"
    );
    let travel = handoff.map_or(0.0, |(_, from, to)| (to - from).abs() + step);
    assert!(
        travel >= STEADY_LIT,
        "Kyrra stays lit for only {travel:.1}pt of a {step}pt a frame descent\n{traces}"
    );
    assert!(
        rows.iter().all(|s| !s.both) && flips_back(&rows, true).is_empty(),
        "the descent at {step}pt a frame flips back\n{traces}"
    );
    let last_lit = rows
        .iter()
        .rposition(|s| s.aim == Aim::Into("Kyrra"))
        .unwrap_or(0);
    let limit = 12.0 * crate::scale::current();
    let jumps: Vec<String> = rows[..=last_lit]
        .windows(2)
        .filter(|w| (w[1].kyrra_top - w[0].kyrra_top).abs() > limit)
        .map(|w| {
            format!(
                "Kyrra jumps from {:.1} to {:.1} at y {:.1}",
                w[0].kyrra_top, w[1].kyrra_top, w[1].y
            )
        })
        .collect();
    assert!(
        jumps.is_empty(),
        "Kyrra jumps across the seam at {step}pt a frame: {jumps:?}\n{traces}"
    );
}

#[gpui::test]
fn a_slow_straight_descent_from_the_seventh_top_app_slot_lands_on_the_first_folder(
    cx: &mut TestAppContext,
) {
    let scene = scene(cx, 6, false);
    assert_descent_lands_on_kyrra(&scene, cx, 1.0);
}

#[gpui::test]
fn a_brisk_straight_descent_from_the_seventh_top_app_slot_lands_on_the_first_folder(
    cx: &mut TestAppContext,
) {
    let scene = scene(cx, 6, false);
    assert_descent_lands_on_kyrra(&scene, cx, 4.0);
}

#[gpui::test]
fn the_ghost_paints_its_row_face_on_the_first_frame_a_folder_lights(cx: &mut TestAppContext) {
    let scene = scene(cx, 6, false);
    let steps = descend_from_the_seventh_slot(&scene, cx, 4.0);
    let faces = steps
        .iter()
        .map(|s| {
            format!(
                "y {:.1} {:?} tile {} row {}",
                s.seen.y, s.seen.aim, s.tile_face, s.row_face
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let over = steps
        .iter()
        .rposition(|s| s.seen.aim == Aim::TopApps)
        .unwrap_or_else(|| panic!("the descent starts over Top Apps\n{faces}"));
    assert!(
        steps[over].tile_face && !steps[over].row_face,
        "over the seventh slot the ghost shows its Top App face\n{faces}"
    );
    let lit = steps
        .iter()
        .position(|s| matches!(s.seen.aim, Aim::Into(_)))
        .unwrap_or_else(|| panic!("a folder lights on the way down\n{faces}"));
    assert!(
        !steps[lit].tile_face && steps[lit].row_face,
        "the first lit frame paints the row face\n{faces}"
    );
    assert!(
        steps
            .iter()
            .filter(|s| matches!(s.seen.aim, Aim::Into(_)))
            .all(|s| !s.tile_face),
        "no lit frame paints the Top App face\n{faces}"
    );
}

#[gpui::test]
fn a_fast_jump_from_the_seventh_slot_deep_into_the_list_drops_where_the_pointer_is(
    cx: &mut TestAppContext,
) {
    let scene = scene(cx, 6, false);
    let window = scene.browser.window.as_str().to_owned();
    let deep = tab_row(&scene.browser, cx, &scene.today[3]).center();
    let (mut lifted, slot) = hover_the_seventh_slot(&scene, cx);
    let at = point(slot.x, deep.y);
    move_to(&mut lifted.visual, at);
    let spot = with_drag(&window, |s| s.aim.spot.clone());
    release_here(&mut lifted.visual, at);
    let first = crate::sidebar::drag_motion::group_row_key(&scene.folders[0]);
    let target = spot.as_ref().expect("a deep jump keeps a drop target");
    assert_ne!(
        target,
        &crate::sidebar::drag::DropSpot::BeforeRow(first),
        "a jump deep into the list keeps pointer targeting"
    );
    assert!(
        matches!(
            target,
            crate::sidebar::drag::DropSpot::RowsEnd
                | crate::sidebar::drag::DropSpot::BeforeRow(_)
                | crate::sidebar::drag::DropSpot::AfterRow(_)
        ),
        "a deep jump targets the row list under the pointer, got {spot:?}"
    );
    let state = scene.browser.state();
    assert_eq!(
        state
            .tab(scene.dragged.as_str())
            .and_then(|t| t.pin.clone()),
        None,
        "the row stays in the list where it was dropped, aimed at {spot:?}"
    );
    assert_eq!(
        state.group_of(scene.dragged.as_str()).map(|g| g.id.clone()),
        None
    );
    let tabs = &state
        .window(window.as_str())
        .expect("the window exists")
        .tab_ids;
    let dragged_at = tabs
        .iter()
        .position(|id| *id == scene.dragged)
        .expect("the dragged tab stays in the window");
    let before_deep = tabs
        .iter()
        .position(|id| *id == scene.today[2])
        .expect("today[2] stays in the window");
    assert!(
        dragged_at > before_deep,
        "the dragged tab moved down to today[3]: {tabs:?}"
    );
}

#[gpui::test]
fn returning_to_top_apps_while_the_seam_gap_eases_reserves_the_row_once(cx: &mut TestAppContext) {
    let scene = scene(cx, 6, false);
    let (mut lifted, slot) = hover_the_seventh_slot(&scene, cx);
    let resting = step_to(&scene, &mut lifted.visual, slot).seen;
    let reserved = resting.kyrra_top - resting.grid_bottom;
    let down = descend_until_lit(&scene, &mut lifted.visual, slot, 4.0);
    let inside = point(slot.x, lifted.grid.bottom() - px(20.));
    let back: Vec<Seen> = (0..8)
        .map(|_| step_to(&scene, &mut lifted.visual, inside).seen)
        .collect();
    release_at_start(&mut lifted);
    let traces = format!(
        "over the slot Kyrra sits {reserved:.1} below the grid\ndown:\n{}\nback:\n{}",
        trace(&down.into_iter().map(|s| s.seen).collect::<Vec<_>>()),
        trace(&back)
    );
    assert!(
        back.iter().all(|s| s.aim == Aim::TopApps),
        "Top Apps takes the pointer back\n{traces}"
    );
    let doubled: Vec<String> = back
        .iter()
        .filter(|s| s.kyrra_top - s.grid_bottom > reserved + 1.0)
        .map(|s| format!("{:.1}", s.kyrra_top - s.grid_bottom))
        .collect();
    assert!(
        doubled.is_empty(),
        "the grid and the gap above Kyrra both hold the row: {doubled:?}\n{traces}"
    );
}

#[gpui::test]
fn a_row_dropped_on_the_first_lit_frame_below_the_seventh_slot_goes_into_kyrra(
    cx: &mut TestAppContext,
) {
    let scene = scene(cx, 6, false);
    let (mut lifted, slot) = hover_the_seventh_slot(&scene, cx);
    let down = descend_until_lit(&scene, &mut lifted.visual, slot, 4.0);
    let at = point(slot.x, px(down.last().map_or(0.0, |s| s.seen.y)));
    release_here(&mut lifted.visual, at);
    assert_eq!(
        scene
            .browser
            .state()
            .group_of(scene.dragged.as_str())
            .map(|g| g.id.clone()),
        Some(scene.folders[0].clone()),
        "{}",
        trace(&down.into_iter().map(|s| s.seen).collect::<Vec<_>>())
    );
}

#[gpui::test]
fn a_top_app_dragged_down_out_of_a_full_third_row_drops_into_kyrra_on_the_first_lit_frame(
    cx: &mut TestAppContext,
) {
    let scene = scene(cx, 7, false);
    let selector: &'static str =
        Box::leak(format!("tile:{}", scene.tiles[6].as_str()).into_boxed_str());
    let from = scene.browser.drawn(cx, selector).center();
    let mut visual = scene.browser.visual(cx);
    crate::sidebar::motion_clock::step_by_hand();
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    let lifted_at = from + point(px(0.), px(12.));
    move_to(&mut visual, lifted_at);
    for _ in 0..12 {
        move_to(&mut visual, lifted_at);
    }
    let down = descend_until_lit(&scene, &mut visual, lifted_at, 4.0);
    let at = point(from.x, px(down.last().map_or(0.0, |s| s.seen.y)));
    release_here(&mut visual, at);
    let rows: Vec<Seen> = down.into_iter().map(|s| s.seen).collect();
    let traces = trace(&rows);
    let lit = &rows[rows.len() - 1];
    assert_eq!(
        lit.aim,
        Aim::Into("Kyrra"),
        "the descent ends on Kyrra lit\n{traces}"
    );
    assert!(
        rows.iter()
            .all(|s| (s.grid_bottom - rows[0].grid_bottom).abs() < 0.5),
        "the grid keeps its rows the whole way down\n{traces}"
    );
    let snap = 24.0 * crate::scale::current();
    assert!(
        rows.windows(2).all(|w| {
            let step = w[1].kyrra_top - w[0].kyrra_top;
            (-0.5..=snap).contains(&step)
        }),
        "Kyrra eases down into the row gap without a collapse snap\n{traces}"
    );
    assert_eq!(
        scene
            .browser
            .state()
            .group_of(scene.tiles[6].as_str())
            .map(|g| g.id.clone()),
        Some(scene.folders[0].clone()),
        "the Top App drops into Kyrra\n{traces}"
    );
}

fn same_frame_move(visual: &mut VisualTestContext, at: Point<Pixels>) {
    visual.simulate_mouse_move(at, MouseButton::Left, Modifiers::none());
    visual.update(|window, _| window.refresh());
    visual.run_until_parked();
}

#[gpui::test]
fn leaving_kyrra_for_a_row_gap_right_after_it_lights_keeps_the_row_face(cx: &mut TestAppContext) {
    let scene = scene(cx, 6, false);
    let window = scene.browser.window.as_str().to_owned();
    let (mut lifted, slot) = hover_the_seventh_slot(&scene, cx);
    let over = step_to(&scene, &mut lifted.visual, slot);
    let scale = crate::scale::current();
    let lit_at = point(slot.x, px(over.seen.grid_bottom + 16.0 * scale));
    let away = point(slot.x, lit_at.y + px(24.0 * scale));
    same_frame_move(&mut lifted.visual, lit_at);
    let lit = (
        with_drag(&window, |s| s.aim.into.clone()),
        lifted.visual.debug_bounds("drag-ghost-tile-face").is_some(),
    );
    same_frame_move(&mut lifted.visual, away);
    let left = (
        with_drag(&window, |s| s.aim.into.clone()),
        lifted.visual.debug_bounds("drag-ghost-tile-face").is_some(),
        lifted.visual.debug_bounds("drag-ghost-row-face").is_some(),
    );
    release_at_start(&mut lifted);
    assert!(
        over.tile_face,
        "over the seventh slot the ghost shows its Top App face"
    );
    assert_eq!(
        lit,
        (Some(scene.folders[0].clone()), false),
        "Kyrra lights with the row face"
    );
    assert_eq!(
        left,
        (None, false, true),
        "leaving Kyrra within the same frame keeps the row face"
    );
}
