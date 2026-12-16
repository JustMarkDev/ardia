use ardia_state::model::TabPin;
use ardia_state::{Action, GroupId, TabId};
use gpui::{Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, point, px};

use super::support::{Browser, id_selector as selector};
use crate::sidebar::drag::{DropSpot, snapshot_into, with_drag};

struct Scene {
    browser: Browser,
    tile: TabId,
    group: GroupId,
}

fn scene(cx: &mut TestAppContext) -> Scene {
    let browser = Browser::open(cx);
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new().set("addressBar", "sidebar"),
    );
    let tiles: Vec<TabId> = ["https://a.test/", "https://b.test/", "https://c.test/"]
        .iter()
        .map(|url| browser.new_tab(cx, url))
        .collect();
    for tab in &tiles {
        browser.set_pin(cx, tab, Some(TabPin::TILE));
    }
    let inside = browser.new_tab(cx, "https://in1.test/");
    let inside_too = browser.new_tab(cx, "https://in2.test/");
    for i in 0..4 {
        browser.new_tab(cx, &format!("https://p{i}.test/"));
    }
    browser.create_group(cx, vec![inside.clone(), inside_too], "Alpha");
    let group = browser
        .state()
        .group_of(inside.as_str())
        .map(|g| g.id.clone())
        .expect("a group");
    browser.act(
        cx,
        Action::MoveTabs {
            tabs: browser
                .state()
                .groups
                .get(&group)
                .map(|g| g.tab_ids.clone())
                .unwrap_or_default(),
            window: browser.window.clone(),
            before: browser
                .state()
                .window(browser.window.as_str())
                .and_then(|w| w.tab_ids.iter().find(|t| !tiles.contains(t)).cloned()),
        },
    );
    browser.update_group(
        cx,
        &group,
        ardia_state::actions::GroupPatch {
            collapsed: Some(true),
            ..Default::default()
        },
    );
    let active = browser.new_tab(cx, "https://active.test/");
    browser.activate_tab(cx, &active);
    browser.redraw(cx);
    browser.settle_rows(cx);
    Scene {
        browser,
        tile: tiles[2].clone(),
        group,
    }
}

fn frame(visual: &mut VisualTestContext) {
    crate::sidebar::motion_clock::advance(FRAME);
    visual.executor().advance_clock(FRAME);
    visual.update(|window, _| window.refresh());
    visual.run_until_parked();
}

const FRAME: std::time::Duration = std::time::Duration::from_millis(16);

fn walk(visual: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>, steps: usize) {
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        let at = point(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
        visual.simulate_mouse_move(at, MouseButton::Left, Modifiers::none());
        frame(visual);
    }
}

#[gpui::test]
fn a_tile_carried_down_onto_a_folder_header_opens_a_row_gap_and_turns_into_a_row(
    cx: &mut TestAppContext,
) {
    let Scene {
        browser,
        tile,
        group,
    } = scene(cx);
    let window = browser.window.as_str().to_owned();
    let header = browser.drawn(cx, "group-header");
    let from = browser.drawn(cx, selector("tile", tile.as_str())).center();
    let mut visual = browser.visual(cx);
    crate::sidebar::motion_clock::step_by_hand();
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    let aim = point(header.center().x, header.center().y);
    walk(&mut visual, from, aim, 24);
    for _ in 0..30 {
        visual.simulate_mouse_move(aim, MouseButton::Left, Modifiers::none());
        frame(&mut visual);
    }
    let (spot, gap) = with_drag(&window, |s| (s.aim.spot.clone(), s.aim.gap.clone()));
    let into = snapshot_into(&window);
    let moved = visual
        .debug_bounds("group-header")
        .expect("the folder header");
    visual.simulate_mouse_up(aim, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    crate::sidebar::motion_clock::run_freely();
    assert_eq!(
        into, None,
        "the old app never offers a folder to a tile carried down onto its header: the gap opens in front of the folder first"
    );
    assert!(
        matches!(
            spot,
            Some(
                DropSpot::BeforeRow(_)
                    | DropSpot::AfterRow(_)
                    | DropSpot::PinnedEnd
                    | DropSpot::RowsEnd
            )
        ),
        "the tile aims at a row slot, which turns its ghost into a full-width row: {spot:?}"
    );
    assert!(gap.is_some(), "a row gap opens");
    assert!(
        moved.origin.y > header.origin.y + px(8.),
        "the folder header makes room below the gap: {:?} -> {:?}",
        header.origin.y,
        moved.origin.y
    );
    let state = browser.state();
    assert_eq!(
        state.group_of(tile.as_str()).map(|g| g.id.clone()),
        None,
        "the tile isn't dropped into the folder"
    );
    assert_eq!(
        state.tab(tile.as_str()).and_then(|t| t.pin.clone()),
        None,
        "it lands as a plain row"
    );
    let order = state
        .window(browser.window.as_str())
        .map(|w| w.tab_ids.clone())
        .unwrap_or_default();
    let first_member = state
        .groups
        .get(&group)
        .and_then(|g| g.tab_ids.first().cloned())
        .expect("the folder keeps its tabs");
    let at = |id: &TabId| order.iter().position(|t| t == id);
    assert_eq!(
        at(&tile).map(|i| i + 1),
        at(&first_member),
        "it lands in the gap, right in front of the folder: {order:?}"
    );
}
