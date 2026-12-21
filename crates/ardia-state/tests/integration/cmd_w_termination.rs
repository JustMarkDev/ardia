use std::collections::HashSet;
use std::sync::Arc;

use crate::common::{World, check_invariants};
use ardia_state::actions::{Action, NewTab, PageUpdate};
use ardia_state::ids::{GroupId, TabId, WindowId};
use ardia_state::model::{LiveItem, Orientation, PageKind, TabLayout, TabPage, TabPin, TileFolder};
use ardia_state::new_tab_home::NewTabHome;
use ardia_state::settings::{AfterClosingTab, SettingsPatch, TabStripMode};
use ardia_state::windows::WindowKind;

#[derive(Clone, Copy)]
enum Extra {
    None,
    TileFolder,
    KeepBlank,
    SplitTileRow,
    SplitTileReg,
    Collapsed,
    Nested,
}

type ShapeRow = (&'static str, usize, usize, usize, usize, Extra);

const SHAPES: [ShapeRow; 11] = [
    ("TilesOnly", 2, 0, 0, 0, Extra::None),
    ("TilesAndRows", 2, 2, 0, 0, Extra::None),
    ("TilesAndPinnedGroup", 2, 0, 2, 0, Extra::None),
    ("RowsAndPinnedGroup", 0, 2, 2, 0, Extra::None),
    ("TileFolderAndPinnedGroup", 2, 0, 2, 0, Extra::TileFolder),
    ("TilesRowsAndReg", 2, 1, 0, 1, Extra::None),
    ("TilesPinnedGroupAndEmpty", 2, 0, 2, 0, Extra::KeepBlank),
    (
        "TileSplitRowAndPinnedGroup",
        1,
        1,
        2,
        0,
        Extra::SplitTileRow,
    ),
    (
        "TileSplitRegAndPinnedGroup",
        1,
        0,
        2,
        1,
        Extra::SplitTileReg,
    ),
    ("CollapsedPinnedGroup", 2, 0, 2, 1, Extra::Collapsed),
    ("NestedPinnedGroups", 1, 0, 3, 0, Extra::Nested),
];

const PAGE_MODES: [&str; 8] = [
    "AllLoaded",
    "IdleTiles",
    "IdlePinned",
    "IdleAll",
    "MixedAsleep",
    "DiscardedPins",
    "TwoWindowShared",
    "TwoWindowSharedIdleTiles",
];

const AFTER_MODES: [AfterClosingTab; 3] = [
    AfterClosingTab::PreviouslyActive,
    AfterClosingTab::TabAbove,
    AfterClosingTab::TabBelow,
];

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn chance(&mut self, n: u64) -> bool {
        self.next().is_multiple_of(n)
    }
    fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[(self.next() as usize) % items.len()]
    }
}

fn base_patch(after: AfterClosingTab, new_tab_opens: &str, share: bool) -> SettingsPatch {
    SettingsPatch::new()
        .set("afterClosingTab", after)
        .set("newTabOpens", new_tab_opens)
        .set("shareTabsAcrossWindows", share)
        .set("closedTopAppTiles", true)
        .set("topAppFolders", true)
}

fn world_with(patch: Option<SettingsPatch>) -> (World, WindowId, TabId) {
    let mut w = World::new();
    if let Some(patch) = patch {
        w.act(Action::UpdateSettings {
            patch,
            from_sync: false,
        });
    }
    let win = w.open();
    let blank = w.order(&win)[0].clone();
    (w, win, blank)
}

fn open_series(w: &mut World, win: &WindowId, p: &str, n: usize, start: usize) -> Vec<TabId> {
    (start..start + n)
        .map(|i| w.open_tab(win, &format!("https://{p}{i}.example/")))
        .collect()
}

fn open_named(w: &mut World, win: &WindowId, names: &[&str]) -> Vec<TabId> {
    names
        .iter()
        .map(|n| w.open_tab(win, &format!("https://{n}.example/")))
        .collect()
}

fn load_tabs(w: &mut World, ids: &[TabId]) {
    for id in ids {
        let url = w.state.tabs[id].url.clone();
        if !url.is_empty() {
            w.act(Action::UpdatePage {
                tab: id.clone(),
                update: PageUpdate {
                    url: Some(url),
                    ..PageUpdate::default()
                },
            });
        }
    }
}

fn pin_tabs(w: &mut World, tabs: &[TabId], pin: TabPin) {
    w.act(Action::PinTabs {
        tabs: tabs.to_vec(),
        pin: Some(pin),
    });
}

fn tile_folder(id: &str, name: &str) -> TabPin {
    TabPin::Tile {
        folder: Some(TileFolder {
            id: id.into(),
            name: name.into(),
            renamed_at: None,
        }),
    }
}

fn group_pinned(w: &mut World, tabs: &[TabId], name: &str, collapsed: bool) -> GroupId {
    let gid = w
        .act(Action::GroupTabs {
            tabs: tabs.to_vec(),
            name: name.into(),
            pinned: true,
        })
        .group
        .unwrap();
    if collapsed {
        Arc::make_mut(Arc::make_mut(&mut w.state.groups).get_mut(&gid).unwrap()).collapsed = true;
    }
    gid
}

fn split_h(w: &mut World, tabs: &[TabId]) {
    w.act(Action::SplitTabs {
        tabs: tabs.to_vec(),
        orientation: Orientation::Horizontal,
    });
}

fn activate_seq(w: &mut World, tabs: &[&TabId]) {
    for tab in tabs {
        w.act(Action::ActivateTab {
            tab: (*tab).clone(),
        });
    }
}

fn close_tab(w: &mut World, tab: &TabId, last_closes_window: bool) {
    w.act(Action::CloseTabs {
        tabs: vec![tab.clone()],
        last_closes_window,
    });
}

fn is_pinned(w: &World, id: &TabId) -> bool {
    w.state.in_pinned_container(id.as_str())
}

fn is_tile(w: &World, id: &TabId) -> bool {
    w.state
        .tabs
        .get(id)
        .is_some_and(|t| t.pin.as_ref().is_some_and(TabPin::is_tile))
}

fn order_where(w: &World, win: &WindowId, pred: impl Fn(&TabId) -> bool) -> Vec<TabId> {
    w.order(win).into_iter().filter(pred).collect()
}

fn set_page_kind(w: &mut World, ids: &[TabId], kind: PageKind, discarded: bool) {
    let tabs = Arc::make_mut(&mut w.state.tabs);
    for id in ids {
        if let Some(tab) = tabs.get_mut(id) {
            let tab = Arc::make_mut(tab);
            if !tab.url.is_empty() {
                tab.page = TabPage {
                    kind: kind.clone(),
                    ..TabPage::ASLEEP
                };
                tab.live.discarded = discarded;
            }
        }
    }
}

fn describe_tab(w: &World, id: &TabId) -> String {
    w.state.tabs.get(id).map_or_else(
        || format!("gone({id})"),
        |t| format!("{id}:{:?}:{:?}:{}", t.pin, t.page.kind, t.live.discarded),
    )
}

fn build_scenario(
    after: AfterClosingTab,
    new_tab_opens: &str,
    share: bool,
    (_, n_tiles, n_rows, n_gpins, n_regs, extra): ShapeRow,
    page_mode: &str,
) -> (World, WindowId) {
    let (mut w, win, initial_blank) = world_with(Some(
        base_patch(after, new_tab_opens, share).set("pinnedTabsReopenAtPinnedUrl", true),
    ));
    let tiles = open_series(&mut w, &win, "t", n_tiles, 1);
    let rows = open_series(&mut w, &win, "r", n_rows, 1);
    let split_reg = matches!(extra, Extra::SplitTileReg);
    let mut regs = if split_reg {
        open_series(&mut w, &win, "u", n_regs, 1)
    } else {
        Vec::new()
    };
    let gpins = open_series(&mut w, &win, "g", n_gpins, 1);
    if !split_reg {
        regs = open_series(&mut w, &win, "u", n_regs, 1);
    }

    if !tiles.is_empty() {
        let pin = if matches!(extra, Extra::TileFolder) {
            tile_folder("f-apps", "Apps")
        } else {
            TabPin::TILE
        };
        pin_tabs(&mut w, &tiles, pin);
    }
    if !rows.is_empty() {
        pin_tabs(&mut w, &rows, TabPin::Row);
    }
    match extra {
        Extra::SplitTileRow => split_h(&mut w, &[tiles[0].clone(), rows[0].clone()]),
        Extra::SplitTileReg => split_h(&mut w, &[tiles[0].clone(), regs[0].clone()]),
        _ => {}
    }
    if matches!(extra, Extra::Nested) {
        let parent = group_pinned(&mut w, &gpins, "Root", false);
        let child = group_pinned(&mut w, &gpins[1..], "Sub", false);
        Arc::make_mut(Arc::make_mut(&mut w.state.groups).get_mut(&child).unwrap()).parent_id =
            Some(parent);
    } else if !gpins.is_empty() {
        group_pinned(
            &mut w,
            &gpins,
            "Bookmarks",
            matches!(extra, Extra::Collapsed),
        );
    }
    if matches!(extra, Extra::KeepBlank) {
        activate_seq(&mut w, &[&initial_blank]);
        regs.push(initial_blank);
    } else {
        w.close(&[&initial_blank]);
    }
    if split_reg {
        activate_seq(&mut w, &[&tiles[0]]);
    }

    let all_pins: Vec<TabId> = tiles.iter().chain(&rows).chain(&gpins).cloned().collect();
    load_tabs(&mut w, &all_pins);
    load_tabs(&mut w, &regs);

    match page_mode {
        "AllLoaded" => {}
        "IdleTiles" => set_page_kind(&mut w, &tiles, PageKind::Idle, false),
        "IdlePinned" => {
            let non_tiles: Vec<TabId> = rows.iter().chain(&gpins).cloned().collect();
            set_page_kind(&mut w, &non_tiles, PageKind::Idle, false);
        }
        "IdleAll" => {
            let all = w.order(&win);
            set_page_kind(&mut w, &all, PageKind::Idle, false);
        }
        "MixedAsleep" if all_pins.len() > 1 => {
            set_page_kind(&mut w, &all_pins[1..], PageKind::Asleep, false);
        }
        "MixedAsleep" => {}
        "DiscardedPins" => set_page_kind(&mut w, &all_pins, PageKind::Asleep, true),
        "TwoWindowShared" | "TwoWindowSharedIdleTiles" => {
            let win2 = w.open();
            for p in order_where(&w, &win2, |t| is_pinned(&w, t))
                .into_iter()
                .take(2)
            {
                activate_seq(&mut w, &[&p]);
                load_tabs(&mut w, &[p]);
            }
            if page_mode == "TwoWindowSharedIdleTiles" {
                let w1_tiles = order_where(&w, &win, |t| is_tile(&w, t));
                set_page_kind(&mut w, &w1_tiles, PageKind::Idle, false);
            }
        }
        _ => unreachable!(),
    }

    (w, win)
}

#[derive(Clone, Copy, Debug)]
enum Route {
    CommandW,
    Pointer,
}

fn last_closes_window(w: &World, tab: &TabId, route: Route) -> bool {
    match route {
        Route::CommandW => !w.state.leaves_empty_window(tab),
        Route::Pointer => w
            .state
            .pointer_close_closes_window(std::slice::from_ref(tab)),
    }
}

fn verify_cmd_w_terminates(w: &mut World, win: &WindowId, label: &str) -> Result<(), String> {
    verify_close_terminates(w, win, label, Route::CommandW)
}

fn verify_close_terminates(
    w: &mut World,
    win: &WindowId,
    label: &str,
    route: Route,
) -> Result<(), String> {
    let mut trace = Vec::new();
    let initial = w.state.active_tab(win.as_str()).map(|t| t.id.clone());
    let mut unloaded: HashSet<TabId> = w
        .state
        .view_tabs(win.as_str(), None)
        .into_iter()
        .filter(|t| initial.as_ref() != Some(&t.id) && is_pinned(w, &t.id) && t.is_unloaded())
        .map(|t| t.id.clone())
        .collect();

    for step in 0..32 {
        if !w.state.windows.contains_key(win) {
            return Ok(());
        }
        let fail = |msg: String, tr: &[String]| Err(format!("{label}: {msg} | trace={tr:?}"));
        let Some(active) = w.state.active_tab(win.as_str()).map(|t| t.id.clone()) else {
            return fail(format!("lost active at {step}"), &trace);
        };
        trace.push(describe_tab(w, &active));
        if unloaded.contains(&active) {
            return fail(format!("woke unloaded {active} at {step}"), &trace);
        }

        let was_pinned = is_pinned(w, &active);
        let was_empty = w
            .state
            .tabs
            .get(&active)
            .is_some_and(|t| w.state.is_empty_card_tab(t));
        let has_pinned = w
            .state
            .view_tabs(win.as_str(), None)
            .iter()
            .any(|t| t.id != active && is_pinned(w, &t.id));
        let closes = last_closes_window(w, &active, route);
        close_tab(w, &active, closes);
        check_invariants(&w.state);

        if !was_pinned && !was_empty && has_pinned && !w.state.windows.contains_key(win) {
            return fail(format!("closed window early on {active} at {step}"), &trace);
        }
        if w.state.windows.contains_key(win) {
            for t in w.state.view_tabs(win.as_str(), None) {
                if is_pinned(w, &t.id) && t.is_unloaded() {
                    unloaded.insert(t.id.clone());
                }
            }
        }
    }

    Err(format!(
        "{label}: did not terminate in 32 steps | trace={trace:?}"
    ))
}

fn check_config(
    after: AfterClosingTab,
    new_tab: &str,
    share: bool,
    shape: ShapeRow,
    mode: &str,
) -> Result<(), String> {
    for route in [Route::CommandW, Route::Pointer] {
        let (mut w, win) = build_scenario(after, new_tab, share, shape, mode);
        let label = format!(
            "route={route:?} after={after:?} newTab={new_tab} share={share} shape={} pages={mode}",
            shape.0
        );
        verify_close_terminates(&mut w, &win, &label, route)?;
    }
    Ok(())
}

#[test]
fn cmd_w_always_terminates_without_looping_across_all_configurations() {
    let mut failures = Vec::new();
    let mut total = 0usize;
    for after in AFTER_MODES {
        for new_tab in ["page", "commandBar"] {
            for share in [true, false] {
                for shape in SHAPES {
                    for mode in PAGE_MODES {
                        if !share && mode.starts_with("TwoWindow") {
                            continue;
                        }
                        total += 1;
                        if let Err(e) = check_config(after, new_tab, share, shape, mode) {
                            failures.push(e);
                        }
                    }
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} / {total} failed:\n{}",
        failures.len(),
        failures
            .iter()
            .take(25)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

fn run_random_trial(r: &mut Rng, trial: usize) {
    let after = r.pick(&AFTER_MODES);
    let layout = r.pick(&[TabLayout::Sidebar, TabLayout::Top]);
    let strip_mode = r.pick(&[
        TabStripMode::Classic,
        TabStripMode::Simple,
        TabStripMode::Genius,
    ]);
    let new_tab_opens = r.pick(&["page", "commandBar"]);
    let share = r.chance(2);
    let two_windows = share && r.chance(3);

    let (mut w, win, initial) = world_with(Some(
        base_patch(after, new_tab_opens, share)
            .set("tabLayout", layout)
            .set("tabStripMode", strip_mode),
    ));
    let (mut tiles, mut rows, mut gpins, mut regs) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());

    for i in 0..(2 + (r.next() % 6) as usize) {
        if r.chance(6) {
            let tab = w
                .act(Action::NewTab {
                    window: win.clone(),
                    tab: NewTab::default(),
                })
                .tab
                .unwrap();
            regs.push(tab);
            continue;
        }
        let tab = w.open_tab(&win, &format!("https://site-{trial}-{i}.example/"));
        load_tabs(&mut w, std::slice::from_ref(&tab));
        match r.next() % 4 {
            0 => {
                pin_tabs(&mut w, std::slice::from_ref(&tab), TabPin::TILE);
                tiles.push(tab);
            }
            1 => {
                pin_tabs(&mut w, std::slice::from_ref(&tab), TabPin::Row);
                rows.push(tab);
            }
            2 => gpins.push(tab),
            _ => {
                if r.chance(4) {
                    Arc::make_mut(Arc::make_mut(&mut w.state.tabs).get_mut(&tab).unwrap())
                        .live_item = Some(LiveItem {
                        folder_id: "live-1".into(),
                        item_id: format!("item-{i}"),
                        completed: false,
                    });
                }
                regs.push(tab);
            }
        }
    }
    if r.chance(2) {
        w.close(&[&initial]);
    }
    if !gpins.is_empty() {
        group_pinned(&mut w, &gpins, "Bookmarks", r.chance(2));
    }
    if tiles.len() >= 2 && r.chance(3) {
        pin_tabs(&mut w, &tiles[..2], tile_folder("tf-1", "Folder"));
    }
    let partner = if !tiles.is_empty() && !rows.is_empty() && r.chance(3) {
        Some(rows[0].clone())
    } else if !tiles.is_empty() && !regs.is_empty() && r.chance(4) {
        Some(regs[0].clone())
    } else {
        None
    };
    if let Some(partner) = partner {
        let _ = w.try_act(Action::SplitTabs {
            tabs: vec![tiles[0].clone(), partner],
            orientation: Orientation::Horizontal,
        });
    }
    if two_windows {
        let win2 = w.open();
        for p in order_where(&w, &win2, |t| is_pinned(&w, t)) {
            if r.chance(2) {
                activate_seq(&mut w, &[&p]);
                load_tabs(&mut w, &[p]);
            }
        }
    }
    for id in w.order(&win) {
        if w.state
            .tabs
            .get(&id)
            .is_some_and(|t| matches!(t.page.kind, PageKind::Frozen { .. }))
        {
            continue;
        }
        let pinned = is_pinned(&w, &id);
        let next_kind = match r.next() % 5 {
            0 => Some((PageKind::Idle, false)),
            1 if pinned => Some((PageKind::Asleep, false)),
            2 => Some((PageKind::Asleep, true)),
            _ => None,
        };
        if let Some((kind, discarded)) = next_kind {
            set_page_kind(&mut w, &[id], kind, discarded);
        }
    }
    let candidates = order_where(&w, &win, |id| {
        w.state.tabs.get(id).is_some_and(|t| !t.is_unloaded())
    });
    if !candidates.is_empty() {
        let pick = candidates[(r.next() as usize) % candidates.len()].clone();
        let win_mut = Arc::make_mut(Arc::make_mut(&mut w.state.windows).get_mut(&win).unwrap());
        let profile = win_mut.profile_id.clone();
        win_mut.active_tab_ids.insert(profile, pick);
    }
    let label = format!(
        "trial={trial} after={after:?} layout={layout:?} strip={strip_mode:?} newTab={new_tab_opens} twoWin={two_windows}"
    );
    verify_cmd_w_terminates(&mut w, &win, &label).unwrap();
}

#[test]
fn cmd_w_never_loops_across_randomized_browser_states() {
    let mut r = Rng(0x005E_EDC0_DE42);
    for trial in 0..1000 {
        run_random_trial(&mut r, trial);
    }
}

#[test]
fn cmd_w_with_cold_top_apps_and_bookmarked_folder_never_wakes_unloaded_bookmarks() {
    let (mut w, win, blank) = world_with(Some(
        base_patch(AfterClosingTab::PreviouslyActive, "page", true)
            .set("pinnedTabsReopenAtPinnedUrl", true),
    ));
    let tiles = open_series(&mut w, &win, "app", 5, 0);
    let rows = open_series(&mut w, &win, "row", 2, 0);
    let bookmarks = open_series(&mut w, &win, "bookmark", 10, 0);
    pin_tabs(&mut w, &tiles, TabPin::TILE);
    pin_tabs(&mut w, &rows, TabPin::Row);
    group_pinned(&mut w, &bookmarks, "Bookmarks", true);
    set_page_kind(&mut w, &tiles, PageKind::Idle, false);
    set_page_kind(&mut w, &rows, PageKind::Asleep, false);
    set_page_kind(&mut w, &bookmarks[..1], PageKind::Idle, false);
    set_page_kind(&mut w, &bookmarks[1..], PageKind::Asleep, false);
    activate_seq(&mut w, &[&blank]);
    verify_cmd_w_terminates(&mut w, &win, "owner_profile_shape").unwrap();
}

#[test]
fn cmd_w_split_selection_prefers_awake_partner_and_unloads_the_top_app() {
    let check = |cfg: Option<Option<AfterClosingTab>>,
                 names: &[&str],
                 tile_n: usize,
                 split_i: &[usize],
                 act_i: &[usize],
                 disc: Option<usize>,
                 expect: usize| {
        let patch = cfg.map(|after| {
            let p = SettingsPatch::new();
            after.map_or(p.clone(), |a| p.set("afterClosingTab", a))
        });
        let (mut w, win, blank) = world_with(patch);
        let t = open_named(&mut w, &win, names);
        if tile_n > 0 {
            pin_tabs(&mut w, &t[..tile_n], TabPin::TILE);
        }
        load_tabs(&mut w, &t);
        w.close(&[&blank]);
        let split_tabs: Vec<TabId> = split_i.iter().map(|&i| t[i].clone()).collect();
        split_h(&mut w, &split_tabs);
        let seq: Vec<&TabId> = act_i.iter().map(|&i| &t[i]).collect();
        activate_seq(&mut w, &seq);
        if let Some(d) = disc {
            set_page_kind(&mut w, std::slice::from_ref(&t[d]), PageKind::Asleep, true);
        }
        close_tab(&mut w, &t[0], tile_n > 0);
        assert_eq!(w.active(&win), t[expect]);
        if tile_n > 0 {
            assert!(w.state.splits.is_empty());
        }
        if let Some(d) = disc {
            assert_eq!(w.state.tabs[&t[d]].page.kind, PageKind::Asleep);
        }
        check_invariants(&w.state);
        (w, t)
    };

    let (w, t) = check(Some(None), &["app", "page"], 1, &[0, 1], &[0], None, 1);
    assert!(w.state.tabs[&t[0]].is_unloaded());
    for after in AFTER_MODES {
        check(
            Some(Some(after)),
            &["app", "app2", "partner", "recent"],
            2,
            &[0, 2],
            &[2, 3, 0],
            None,
            2,
        );
    }
    check(
        Some(None),
        &["app", "partner", "awake"],
        1,
        &[0, 1],
        &[2, 1, 0],
        Some(1),
        2,
    );
    check(
        None,
        &["a", "discarded", "loaded"],
        0,
        &[0, 1, 2],
        &[2, 1, 0],
        Some(1),
        2,
    );
}

#[test]
fn cmd_w_with_command_bar_hidden_blank_card_never_wakes_unloaded_pin() {
    for after in AFTER_MODES {
        let (mut w, win, blank) = world_with(Some(
            SettingsPatch::new()
                .set("newTabOpens", "commandBar")
                .set("afterClosingTab", after),
        ));
        let t = open_named(&mut w, &win, &["row", "page"]);
        pin_tabs(&mut w, &t[..1], TabPin::Row);
        load_tabs(&mut w, &t[1..]);
        set_page_kind(&mut w, &t[..1], PageKind::Asleep, false);
        activate_seq(&mut w, &[&t[1]]);
        assert!(w.state.tabs.contains_key(&blank) && w.state.leaves_empty_window(&t[1]));
        verify_cmd_w_terminates(&mut w, &win, &format!("commandBar_hidden_blank_{after:?}"))
            .unwrap();
    }
}

#[test]
fn cmd_w_directional_close_on_pinned_rows_skips_collapsed_groups_and_discarded_rows() {
    for (after, expected_above) in [
        (AfterClosingTab::TabAbove, true),
        (AfterClosingTab::TabBelow, false),
    ] {
        let (mut w, win, blank) =
            world_with(Some(SettingsPatch::new().set("afterClosingTab", after)));
        let t = open_named(&mut w, &win, &["r1", "r2", "r3", "g1", "g2"]);
        pin_tabs(&mut w, &t[..3], TabPin::Row);
        group_pinned(&mut w, &t[3..], "Bookmarks", true);
        load_tabs(&mut w, &t);
        w.close(&[&blank]);
        let (first, second) = if expected_above {
            (&t[0], &t[2])
        } else {
            (&t[2], &t[0])
        };
        activate_seq(&mut w, &[first, second, &t[1]]);
        close_tab(&mut w, &t[1], false);
        assert_eq!(w.active(&win), *first);
        check_invariants(&w.state);
    }

    for mode in [0, 1, 2] {
        let (mut w, win, blank) = world_with(Some(
            SettingsPatch::new().set("afterClosingTab", AfterClosingTab::TabBelow),
        ));
        let t = open_named(&mut w, &win, &["a", "b", "c"]);
        if mode == 0 {
            pin_tabs(&mut w, &t[..1], TabPin::Row);
            group_pinned(&mut w, &t[1..2], "Hidden", true);
            pin_tabs(&mut w, &t[2..], TabPin::Row);
        } else {
            pin_tabs(&mut w, &t, TabPin::Row);
        }
        load_tabs(&mut w, &t);
        w.close(&[&blank]);
        activate_seq(&mut w, &[&t[0]]);
        if mode == 1 {
            set_page_kind(&mut w, &t[1..2], PageKind::Asleep, true);
        }
        close_tab(&mut w, &t[0], false);
        assert_eq!(w.active(&win), t[if mode == 2 { 1 } else { 2 }]);
        check_invariants(&w.state);
    }
}

#[test]
fn leaves_empty_window_matches_reducer_for_cold_top_app() {
    let (mut w, win, blank) = world_with(None);
    let t = open_named(&mut w, &win, &["app", "page"]);
    pin_tabs(&mut w, &t[..1], TabPin::TILE);
    load_tabs(&mut w, &t[1..]);
    set_page_kind(&mut w, &t[..1], PageKind::Idle, false);
    w.close(&[&blank]);
    activate_seq(&mut w, &[&t[1]]);
    let leaves = w.state.leaves_empty_window(&t[1]);
    close_tab(&mut w, &t[1], !leaves);
    assert!(w.state.windows.contains_key(&win));
    let landed = w.active(&win);
    assert_eq!(leaves, w.state.is_empty_card_tab(&w.state.tabs[&landed]));
    check_invariants(&w.state);
}

#[test]
fn a_private_window_follows_the_normal_window_rule_for_its_last_tab() {
    for bar in [true, false] {
        let mut w = World::new();
        if bar {
            w.set_setting("newTabOpens", "commandBar");
        }
        let win = w
            .act(Action::OpenWindow {
                kind: WindowKind::Incognito,
                profile: None,
                url: Some("https://private.example/".into()),
                frame: None,
            })
            .window
            .expect("a private window");
        let page = w.active(&win);
        let leaves = w.state.leaves_empty_window(&page);
        assert_eq!(leaves, bar);
        close_tab(&mut w, &page, !leaves);
        assert_eq!(w.state.windows.contains_key(&win), bar);
        if bar {
            let landed = w.active(&win);
            assert!(w.state.is_empty_card_tab(&w.state.tabs[&landed]));
            assert!(!w.state.leaves_empty_window(&landed));
        }
        check_invariants(&w.state);
    }
}

#[test]
fn the_last_tab_keeps_its_window_when_the_engine_says_so() {
    for (bar, keeps) in [(false, false), (false, true), (true, false), (true, true)] {
        let patch =
            SettingsPatch::new().set("newTabOpens", if bar { "commandBar" } else { "page" });
        let (mut w, win, blank) = world_with(Some(patch));
        w.act(Action::SetLastTabKeepsWindow { keeps });
        let page = open_named(&mut w, &win, &["page"]).remove(0);
        load_tabs(&mut w, std::slice::from_ref(&page));
        w.close(&[&blank]);
        let leaves = w.state.leaves_empty_window(&page);
        assert_eq!(leaves, bar || keeps);
        close_tab(&mut w, &page, !leaves);
        assert_eq!(w.state.windows.contains_key(&win), bar || keeps);
        if keeps {
            let landed = w.active(&win);
            assert!(w.state.is_empty_card_tab(&w.state.tabs[&landed]));
            assert!(w.state.leaves_empty_window(&landed));
            close_tab(&mut w, &landed, false);
            assert!(w.state.windows.contains_key(&win));
        }
        check_invariants(&w.state);
    }
}

const HOME: &str = "https://home.example/";

#[test]
fn closing_across_windows_reports_each_new_replacement_but_no_existing_tab() {
    let (mut w, first, blank) = world_with(None);
    let second = w.open();
    let third = w.open();
    let page = w.open_tab(&third, "https://page.example/");
    let existing = w.order(&third)[0].clone();
    let closed = w.act(Action::CloseTabs {
        tabs: vec![blank, w.active(&second), page],
        last_closes_window: false,
    });
    assert_eq!(w.active(&third), existing);
    assert_eq!(
        closed.replacement_tabs.into_iter().collect::<HashSet<_>>(),
        HashSet::from([w.active(&first), w.active(&second)])
    );
}

fn replacement_home() -> (World, WindowId, TabId) {
    let (mut w, win, blank) = world_with(Some(
        SettingsPatch::new()
            .set("newTabOpens", "page")
            .set("newTabUrl", HOME),
    ));
    let pin = w.open_tab(&win, "https://app.example/");
    pin_tabs(&mut w, std::slice::from_ref(&pin), TabPin::TILE);
    let page = w.open_tab(&win, HOME);
    w.close(&[&blank, &pin]);
    assert!(w.state.leaves_empty_window(&page));
    close_tab(&mut w, &page, false);
    let tab = w.active(&win);
    assert!(w.state.is_empty_card_tab(&w.state.tabs[&tab]));
    w.act(Action::Navigate {
        tab: tab.clone(),
        input: HOME.into(),
    });
    w.act(NewTabHome::opening(tab.clone()));
    assert!(!w.state.leaves_empty_window(&tab));
    w.act(Action::UpdatePage {
        tab: tab.clone(),
        update: PageUpdate {
            url: Some("https://www.home.example/?start".into()),
            loading: Some(false),
            ..Default::default()
        },
    });
    (w, win, tab)
}

#[test]
fn a_redirected_home_is_visible_and_closes_the_window_unless_never_is_set() {
    for keeps in [false, true] {
        for mode in ["page", "commandBar"] {
            let (mut w, win, tab) = replacement_home();
            w.act(Action::SetLastTabKeepsWindow { keeps });
            w.act(Action::UpdateSettings {
                patch: SettingsPatch::new().set("newTabOpens", mode),
                from_sync: false,
            });
            let listed = &w.state.tabs[&tab];
            assert!(!w.state.is_empty_card_tab(listed));
            assert!(!w.state.hidden_empty_card(listed));
            let saved = serde_json::to_value(listed.as_ref()).unwrap();
            let restored: ardia_state::tabs::Tab = serde_json::from_value(saved).unwrap();
            assert!(restored.live.new_tab_home.is_none());
            let leaves = w.state.leaves_empty_window(&tab);
            assert_eq!(leaves, keeps);
            close_tab(&mut w, &tab, !leaves);
            assert_eq!(w.state.windows.contains_key(&win), keeps);
            check_invariants(&w.state);
        }
    }
}

#[test]
fn an_empty_document_cannot_commit_a_home() {
    let (mut w, _, blank) = world_with(None);
    w.act(NewTabHome::opening(blank.clone()));
    for new_tab_home in [None, Some(Some(NewTabHome::Committed))] {
        w.act(Action::UpdatePage {
            tab: blank.clone(),
            update: PageUpdate {
                new_tab_home,
                loading: Some(false),
                ..Default::default()
            },
        });
        assert_eq!(
            w.state.tabs[&blank].live.new_tab_home,
            Some(NewTabHome::Opening)
        );
    }
}

#[test]
fn home_history_changes_win_before_during_and_after_completion() {
    for (initial_back, back, forward, changed) in [
        (false, None, Some(true), true),
        (true, None, Some(true), true),
        (true, Some(false), None, true),
        (true, Some(true), Some(false), false),
    ] {
        for history_at in 0..=2 {
            let (mut w, win, _) = world_with(None);
            let home = w.open_tab(&win, HOME);
            w.act(Action::UpdatePage {
                tab: home.clone(),
                update: PageUpdate {
                    can_go_back: Some(initial_back),
                    ..Default::default()
                },
            });
            w.act(NewTabHome::opening(home.clone()));
            for step in 0..=2 {
                let history = step == history_at;
                w.act(Action::UpdatePage {
                    tab: home.clone(),
                    update: PageUpdate {
                        can_go_back: back.filter(|_| history),
                        can_go_forward: forward.filter(|_| history),
                        loading: (step == 1).then_some(false),
                        ..Default::default()
                    },
                });
                let expected = if changed && step >= history_at {
                    None
                } else if step == 0 {
                    Some(NewTabHome::Opening)
                } else {
                    Some(NewTabHome::Committed)
                };
                assert_eq!(w.state.tabs[&home].live.new_tab_home, expected);
            }
        }
    }
}

#[test]
fn history_already_present_at_the_home_commit_is_not_a_link_click() {
    let (mut w, win, blank) = world_with(None);
    let pin = w.open_tab(&win, "https://pin.example/");
    group_pinned(&mut w, std::slice::from_ref(&pin), "Pinned", false);
    let home = w.open_tab(&win, HOME);
    w.close(&[&blank, &pin]);
    assert!(w.state.leaves_empty_window(&home));
    w.act(NewTabHome::opening(home.clone()));
    for stage in [Some(NewTabHome::Committed), None] {
        w.act(Action::UpdatePage {
            tab: home.clone(),
            update: PageUpdate {
                new_tab_home: stage.map(Some),
                url: Some(HOME.into()),
                can_go_back: Some(true),
                loading: Some(stage.is_some()),
                ..Default::default()
            },
        });
        assert!(!w.state.leaves_empty_window(&home));
    }
    w.act(Action::Navigate {
        tab: home.clone(),
        input: HOME.into(),
    });
    assert!(w.state.leaves_empty_window(&home));
}

#[test]
fn a_home_loses_its_status_only_when_moved_to_a_different_window() {
    for stage in [NewTabHome::Opening, NewTabHome::Committed] {
        let (mut w, destination, old) = replacement_home();
        w.act(Action::UpdateSettings {
            patch: SettingsPatch::new().set("shareTabsAcrossWindows", false),
            from_sync: false,
        });
        let source = w.open();
        let tab = w.open_tab(&source, HOME);
        w.act(Action::UpdatePage {
            tab: tab.clone(),
            update: PageUpdate {
                new_tab_home: Some(Some(stage)),
                ..Default::default()
            },
        });
        for window in [&source, &destination] {
            w.act(Action::MoveTab {
                tab: tab.clone(),
                window: window.clone(),
                index: 0,
            });
            let expected = (window == &source).then_some(stage);
            assert_eq!(w.state.tabs[&tab].live.new_tab_home, expected);
        }
        close_tab(&mut w, &old, false);
        w.act(Action::UpdatePage {
            tab: tab.clone(),
            update: PageUpdate {
                url: Some(HOME.into()),
                loading: Some(false),
                ..Default::default()
            },
        });
        assert!(w.state.leaves_empty_window(&tab));
        close_tab(&mut w, &tab, false);
        assert!(
            w.state
                .is_empty_card_tab(&w.state.tabs[&w.active(&destination)])
        );
        check_invariants(&w.state);
    }
}

#[test]
fn navigating_pinning_or_splitting_permanently_turns_a_home_into_a_regular_tab() {
    for change in [
        "typed",
        "back",
        "forward",
        "link",
        "pin",
        "split",
        "container",
    ] {
        let (mut w, win, tab) = replacement_home();
        match change {
            "typed" => {
                w.act(Action::Navigate {
                    tab: tab.clone(),
                    input: HOME.into(),
                });
            }
            "back" | "forward" | "link" => {
                w.act(Action::UpdatePage {
                    tab: tab.clone(),
                    update: PageUpdate {
                        url: (change == "link").then(|| "https://other.example/".into()),
                        can_go_back: Some(change != "forward"),
                        can_go_forward: Some(change == "forward"),
                        ..Default::default()
                    },
                });
            }
            "container" => {
                let profile = &w.state.tabs[&tab].profile_id;
                let container = w.state.profiles[profile].containers[0].id.clone();
                w.act(Action::MoveTabToContainer {
                    tab: tab.clone(),
                    container: Some(container),
                });
                assert_eq!(w.state.tabs[&tab].live.new_tab_home, None);
            }
            "pin" => {
                pin_tabs(&mut w, std::slice::from_ref(&tab), TabPin::Row);
                w.act(Action::SetPin {
                    tab: tab.clone(),
                    pin: None,
                });
            }
            "split" => {
                let other = w.open_tab(&win, "https://other.example/");
                split_h(&mut w, &[tab.clone(), other.clone()]);
                w.close(&[&other]);
            }
            _ => unreachable!(),
        }
        assert!(w.state.leaves_empty_window(&tab), "{change}");
        close_tab(&mut w, &tab, false);
        assert!(w.state.is_empty_card_tab(&w.state.tabs[&w.active(&win)]));
    }
}

#[test]
fn a_close_started_before_the_other_tab_left_still_keeps_the_window_when_the_engine_says_so() {
    let (mut w, win, blank) = world_with(None);
    w.act(Action::SetLastTabKeepsWindow { keeps: true });
    let pages = open_named(&mut w, &win, &["draft", "other"]);
    load_tabs(&mut w, &pages);
    w.close(&[&blank]);
    let (draft, other) = (&pages[0], &pages[1]);
    let leaves = w.state.leaves_empty_window(draft);
    assert!(!leaves);
    close_tab(&mut w, other, false);
    close_tab(&mut w, draft, !leaves);
    assert!(w.state.windows.contains_key(&win));
    let landed = w.active(&win);
    assert!(w.state.is_empty_card_tab(&w.state.tabs[&landed]));
    check_invariants(&w.state);
}

#[test]
fn deleting_a_container_clears_new_tab_home() {
    let (mut w, _, tab) = replacement_home();
    let profile = w.state.tabs[&tab].profile_id.clone();
    let container = w.state.profiles[&profile].containers[0].id.clone();
    w.act(Action::MoveTabToContainer {
        tab: tab.clone(),
        container: Some(container.clone()),
    });
    w.act(Action::UpdatePage {
        tab: tab.clone(),
        update: PageUpdate {
            new_tab_home: Some(Some(NewTabHome::Committed)),
            ..Default::default()
        },
    });
    assert_eq!(
        w.state.tabs[&tab].live.new_tab_home,
        Some(NewTabHome::Committed)
    );
    w.act(Action::DeleteContainer { profile, container });
    assert_eq!(w.state.tabs[&tab].container_id, None);
    assert_eq!(w.state.tabs[&tab].live.new_tab_home, None);
}

#[test]
fn the_close_button_on_an_untouched_home_beside_sleeping_top_apps_closes_the_window() {
    for keeps in [false, true] {
        for committed in [false, true] {
            let (mut w, win, blank) = world_with(Some(
                SettingsPatch::new()
                    .set("newTabOpens", "page")
                    .set("newTabUrl", HOME),
            ));
            w.act(Action::SetLastTabKeepsWindow { keeps });
            let pin = w.open_tab(&win, "https://app.example/");
            pin_tabs(&mut w, std::slice::from_ref(&pin), TabPin::TILE);
            let page = w.open_tab(&win, "https://page.example/");
            w.close(&[&blank, &pin]);
            assert!(
                !w.state
                    .pointer_close_closes_window(std::slice::from_ref(&page))
            );
            let closes = last_closes_window(&w, &page, Route::Pointer);
            close_tab(&mut w, &page, closes);
            assert!(w.state.windows.contains_key(&win), "keeps={keeps}");
            let home = w.active(&win);
            w.act(Action::Navigate {
                tab: home.clone(),
                input: HOME.into(),
            });
            w.act(NewTabHome::opening(home.clone()));
            if committed {
                w.act(Action::UpdatePage {
                    tab: home.clone(),
                    update: PageUpdate {
                        url: Some(HOME.into()),
                        loading: Some(false),
                        ..Default::default()
                    },
                });
            }
            let pointer = last_closes_window(&w, &home, Route::Pointer);
            let command_w = last_closes_window(&w, &home, Route::CommandW);
            assert_eq!(pointer, !keeps, "keeps={keeps} committed={committed}");
            assert_eq!(pointer, command_w, "keeps={keeps} committed={committed}");
            close_tab(&mut w, &home, pointer);
            assert_eq!(
                w.state.windows.contains_key(&win),
                keeps,
                "keeps={keeps} committed={committed}"
            );
            check_invariants(&w.state);
        }
    }
}

#[test]
fn the_close_button_agrees_with_command_w_on_every_untouched_last_tab() {
    for keeps in [false, true] {
        for mode in ["page", "commandBar"] {
            for pinned in [false, true] {
                let patch = SettingsPatch::new().set("newTabOpens", mode);
                let (mut w, win, blank) = world_with(Some(patch));
                w.act(Action::SetLastTabKeepsWindow { keeps });
                if pinned {
                    let pin = w.open_tab(&win, "https://app.example/");
                    pin_tabs(&mut w, std::slice::from_ref(&pin), TabPin::TILE);
                    w.close(&[&pin]);
                }
                let label = format!("keeps={keeps} mode={mode} pinned={pinned}");
                assert!(w.state.is_empty_card_tab(&w.state.tabs[&blank]), "{label}");
                assert_eq!(
                    last_closes_window(&w, &blank, Route::Pointer),
                    last_closes_window(&w, &blank, Route::CommandW) && !keeps,
                    "{label}"
                );
                let closes = last_closes_window(&w, &blank, Route::Pointer);
                close_tab(&mut w, &blank, closes);
                assert_eq!(w.state.windows.contains_key(&win), keeps, "{label}");
                check_invariants(&w.state);
            }
        }
    }
}
