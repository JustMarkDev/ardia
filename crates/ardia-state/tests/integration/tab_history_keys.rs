use crate::common::{World, check_invariants, reloaded};
use ardia_state::actions::{Action, PageUpdate};
use ardia_state::ids::{IdGen, TabId, WindowId};
use ardia_state::model::TabPin;
use ardia_state::settings::SettingsPatch;
use std::collections::BTreeMap;

const PAGES: [&str; 3] = ["https://a.test/", "https://b.test/", "https://pin.test/"];

fn launch(world: &World, n: u32, unloaded: bool) -> World {
    let mut next = World::from_state(reloaded(&world.state, world.now + 60_000));
    next.ids = IdGen::with_launch(format!("launch{n}"));
    next.now = world.now + 60_000;
    next.act(Action::UpdateSettings {
        patch: SettingsPatch::new().set("restoreTabsUnloaded", unloaded),
        from_sync: false,
    });
    next
}

fn load(world: &mut World, tab: &TabId) {
    let url = world.state.tabs[tab].url.clone();
    let update = PageUpdate {
        engine_tab_id: Some(Some(format!("{tab}-page"))),
        url: Some(url),
        ..PageUpdate::default()
    };
    world.act(Action::UpdatePage {
        tab: tab.clone(),
        update,
    });
}

fn tabs(world: &World, window: &WindowId) -> Vec<TabId> {
    let listed = &world.state.windows[window].tab_ids;
    let ours = |id: &&TabId| PAGES.contains(&world.state.tabs[*id].url.as_str());
    listed.iter().filter(ours).cloned().collect()
}

fn keys(world: &World, window: &WindowId, pins: bool) -> BTreeMap<String, TabId> {
    let tab = |id: &TabId| &world.state.tabs[id];
    let kept = |id: &&TabId| pins || !tab(id).is_pinned();
    let listed = tabs(world, window);
    listed
        .iter()
        .filter(kept)
        .map(|id| (tab(id).url.clone(), tab(id).history_key()))
        .collect()
}

fn close_and_reopen(mut world: World, window: &WindowId, last: bool, n: u32) -> (World, WindowId) {
    let other = (!last).then(|| world.open());
    world.act(Action::CloseWindow {
        window: window.clone(),
    });
    let Some(other) = other else {
        let unloaded = world.state.settings.restore_tabs_unloaded;
        let mut world = launch(&world, n, unloaded);
        let reopened = world.act(Action::OpenLastWindowOrNew).window.unwrap();
        return (world, reopened);
    };
    world.act(Action::ReopenClosed {
        window: Some(other.clone()),
    });
    let reopened = world
        .state
        .window_order
        .iter()
        .find(|w| **w != other)
        .cloned()
        .unwrap();
    world.act(Action::CloseWindow { window: other });
    (world, reopened)
}

fn walk(unloaded: bool, steps: [usize; 3]) {
    let mut world = World::new();
    world.set_setting("restoreSession", true);
    let window = world.open();
    for url in PAGES {
        let tab = world.open_tab(&window, url);
        load(&mut world, &tab);
    }
    let pin = tabs(&world, &window)[2].clone();
    world.set_pin(&pin, Some(TabPin::Row));
    let mut world = launch(&world, 1, unloaded);
    let mut window = world.state.window_order[0].clone();
    for (n, step) in (2..).zip(steps) {
        let pins = step != 4;
        let before = keys(&world, &window, pins);
        if step < 3 {
            let mut listed = tabs(&world, &window).into_iter();
            let tab = listed.find(|t| world.state.tabs[t].url == PAGES[step]);
            load(&mut world, &tab.unwrap());
            continue;
        }
        (world, window) = match step {
            3 | 4 => close_and_reopen(world, &window, step == 3, n),
            _ => {
                let next = launch(&world, n, unloaded);
                let window = next.state.window_order[0].clone();
                (next, window)
            }
        };
        check_invariants(&world.state);
        assert_eq!(keys(&world, &window, pins), before, "{unloaded} {steps:?}");
    }
}

#[test]
fn every_tab_keeps_its_history_key_through_any_close_reopen_and_relaunch() {
    for unloaded in [true, false] {
        for seq in 0..216 {
            walk(unloaded, [seq % 6, seq / 6 % 6, seq / 36]);
        }
    }
}
