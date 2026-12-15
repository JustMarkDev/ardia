use std::time::Duration;

use ardia_state::{Action, GroupId, TabId};
use gpui::{AppContext as _, TestAppContext};

use super::motion_check::{self, GROUP_FOLD, Stage, shoot};
use super::support::Browser;
use crate::sidebar::motion_clock;
use crate::sidebar::paint_log;

const FRAME: Duration = Duration::from_micros(8_333);
const SETTLE: usize = 12;
const FOLD_FRAMES: usize = 24;
const FRAME_BUDGET: Duration = Duration::from_millis(8);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Active {
    Inner,
    Outer,
    Outside,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Folds {
    Outer,
    Inner,
}

pub struct Nested {
    pub browser: Browser,
    pub tabs: Vec<TabId>,
    pub outer: GroupId,
    pub inner: GroupId,
}

fn group(browser: &Browser, cx: &mut TestAppContext, tabs: &[TabId], name: &str) -> GroupId {
    browser.act(
        cx,
        Action::GroupTabs {
            tabs: tabs.to_vec(),
            name: name.into(),
            pinned: false,
        },
    );
    browser.redraw(cx);
    browser
        .state()
        .groups
        .values()
        .find(|g| g.name == name)
        .map(|g| g.id.clone())
        .expect("the group")
}

pub fn nested(cx: &mut TestAppContext, total: usize, active: Active) -> Nested {
    let browser = Browser::open(cx);
    let tabs: Vec<TabId> = (0..total)
        .map(|i| browser.new_tab(cx, &format!("https://nest{i}.test/page")))
        .collect();
    browser.redraw(cx);
    browser.settle_rows(cx);
    let outer_len = 8 + total / 10;
    let inner_len = outer_len / 2;
    let outer_tabs = tabs[1..1 + outer_len].to_vec();
    let inner_tabs = outer_tabs[1..1 + inner_len].to_vec();
    let outer = group(&browser, cx, &outer_tabs, "Outer");
    let inner = group(&browser, cx, &inner_tabs, "Inner");
    assert_eq!(
        browser.state().groups[&inner].parent_id.as_ref(),
        Some(&outer),
        "the inner folder nests in the outer one"
    );
    let pick = match active {
        Active::Inner => inner_tabs[inner_len / 2].clone(),
        Active::Outer => outer_tabs[outer_len - 1].clone(),
        Active::Outside => tabs[0].clone(),
    };
    browser.act(cx, Action::ActivateTab { tab: pick });
    browser.redraw(cx);
    browser.settle_rows(cx);
    Nested {
        browser,
        tabs,
        outer,
        inner,
    }
}

pub fn owner_shaped(cx: &mut TestAppContext, active: Active, inner_collapsed: bool) -> Nested {
    let browser = Browser::open(cx);
    let tabs: Vec<TabId> = (0..30)
        .map(|i| browser.new_tab(cx, &format!("https://owner{i}.test/page")))
        .collect();
    browser.redraw(cx);
    browser.settle_rows(cx);
    let outer = group(&browser, cx, &tabs[5..8], "Outer");
    let first = group(&browser, cx, &tabs[5..6], "First");
    let inner = group(&browser, cx, &tabs[6..8], "Inner");
    for nested in [&first, &inner] {
        assert_eq!(
            browser.state().groups[nested].parent_id.as_ref(),
            Some(&outer),
            "both folders nest in the outer one"
        );
    }
    let pick = match active {
        Active::Inner => tabs[7].clone(),
        Active::Outer => tabs[5].clone(),
        Active::Outside => tabs[0].clone(),
    };
    browser.act(cx, Action::ActivateTab { tab: pick });
    browser.redraw(cx);
    if inner_collapsed {
        set_folded(&browser, cx, &first, true);
        set_folded(&browser, cx, &inner, true);
        browser.redraw(cx);
    }
    browser.settle_rows(cx);
    Nested {
        browser,
        tabs,
        outer,
        inner,
    }
}

pub fn set_folded(browser: &Browser, cx: &mut TestAppContext, group: &GroupId, collapsed: bool) {
    browser.act(
        cx,
        Action::UpdateGroup {
            group: group.clone(),
            patch: ardia_state::actions::GroupPatch {
                collapsed: Some(collapsed),
                ..Default::default()
            },
        },
    );
}

fn step(cx: &mut TestAppContext) {
    motion_clock::advance(FRAME);
    cx.executor().advance_clock(FRAME);
    cx.run_until_parked();
}

#[derive(Debug, Default, Clone)]
pub struct FrameCost {
    pub draws: Vec<Duration>,
    pub built: Vec<u64>,
    pub painted: Vec<usize>,
    pub requested: usize,
}

impl FrameCost {
    pub fn worst(&self) -> Duration {
        self.draws.iter().copied().max().unwrap_or_default()
    }

    pub fn most_built(&self) -> u64 {
        self.built.iter().copied().max().unwrap_or_default()
    }
}

fn draw_once(browser: &Browser, cx: &mut TestAppContext) -> (Duration, usize) {
    cx.update_window(browser.handle.into(), |_, window, cx| {
        let at = std::time::Instant::now();
        let requests = window.simulate_next_frame(cx);
        window.draw(cx).clear(cx);
        (at.elapsed(), requests)
    })
    .expect("the window is open")
}

pub fn fold_cost(
    cx: &mut TestAppContext,
    total: usize,
    active: Active,
    folds: Folds,
    collapse: bool,
) -> FrameCost {
    let world = nested(cx, total, active);
    let target = match folds {
        Folds::Outer => world.outer.clone(),
        Folds::Inner => world.inner.clone(),
    };
    if !collapse {
        set_folded(&world.browser, cx, &target, true);
        world.browser.redraw(cx);
        world.browser.settle_rows(cx);
    }
    super::support::outlast_page_focus_wait(cx);
    cx.run_until_parked();
    paint_log::record(true);
    motion_clock::step_by_hand();
    for _ in 0..SETTLE {
        step(cx);
        draw_once(&world.browser, cx);
    }
    set_folded(&world.browser, cx, &target, collapse);
    let mut cost = FrameCost::default();
    for n in 0..FOLD_FRAMES {
        if n > 0 {
            step(cx);
        }
        let built = crate::sidebar::tab_row::rows_built();
        paint_log::take();
        let (draw, requests) = draw_once(&world.browser, cx);
        if requests > 0 || n == 0 {
            cost.requested += 1;
        }
        cost.draws.push(draw);
        cost.built
            .push(crate::sidebar::tab_row::rows_built() - built);
        cost.painted.push(paint_log::take().len());
        cx.run_until_parked();
    }
    paint_log::record(false);
    motion_clock::run_freely();
    close(&world.browser, cx);
    cost
}

fn close(browser: &Browser, cx: &mut TestAppContext) {
    cx.update_window(browser.handle.into(), |_, window, _| window.remove_window())
        .expect("the window is open");
    cx.run_until_parked();
}

const COUNTS: &[usize] = &[20, 100, 400];
const ACTIVES: &[Active] = &[Active::Inner, Active::Outer, Active::Outside];
const FOLDS: &[Folds] = &[Folds::Outer, Folds::Inner];

fn report(total: usize, active: Active, folds: Folds, collapse: bool, cost: &FrameCost) -> String {
    let draws: Vec<String> = cost
        .draws
        .iter()
        .map(|d| format!("{:.2}", d.as_secs_f64() * 1000.0))
        .collect();
    format!(
        "NESTFOLD\t{total}\t{active:?}\t{folds:?}\t{}\tworst {:.2} ms\tmost built {}\tdrawn {}\tbuilt {:?}\tms [{}]",
        if collapse { "fold" } else { "unfold" },
        cost.worst().as_secs_f64() * 1000.0,
        cost.most_built(),
        cost.requested,
        cost.built,
        draws.join(" ")
    )
}

fn assert_nested_folds_stay_inside_the_frame_budget(
    cx: &mut TestAppContext,
    total: usize,
    active: Active,
) {
    let mut over = Vec::new();
    for &folds in FOLDS {
        if folds == Folds::Inner && active == Active::Outer {
            continue;
        }
        for collapse in [true, false] {
            let cost = fold_cost(cx, total, active, folds, collapse);
            let line = report(total, active, folds, collapse, &cost);
            eprintln!("{line}");
            let budget = !cfg!(debug_assertions) && cost.worst() > FRAME_BUDGET;
            if budget || cost.requested < 10 {
                over.push(line);
            }
        }
    }
    assert!(
        over.is_empty(),
        "{} nested fold case(s) over budget:\n{}",
        over.len(),
        over.join("\n")
    );
}

macro_rules! nested_fold_budgets {
    ($($test:ident => ($total:literal, $active:ident),)+) => {
        const BUDGET_CASES: &[(usize, Active)] = &[$(($total, Active::$active)),+];
        $(
            #[gpui::test]
            fn $test(cx: &mut TestAppContext) {
                assert_nested_folds_stay_inside_the_frame_budget(cx, $total, Active::$active);
            }
        )+
    };
}

nested_fold_budgets! {
    nested_folds_of_20_tabs_with_the_active_tab_inner_stay_inside_the_frame_budget => (20, Inner),
    nested_folds_of_20_tabs_with_the_active_tab_outer_stay_inside_the_frame_budget => (20, Outer),
    nested_folds_of_20_tabs_with_the_active_tab_outside_stay_inside_the_frame_budget => (20, Outside),
    nested_folds_of_100_tabs_with_the_active_tab_inner_stay_inside_the_frame_budget => (100, Inner),
    nested_folds_of_100_tabs_with_the_active_tab_outer_stay_inside_the_frame_budget => (100, Outer),
    nested_folds_of_100_tabs_with_the_active_tab_outside_stay_inside_the_frame_budget => (100, Outside),
    nested_folds_of_400_tabs_with_the_active_tab_inner_stay_inside_the_frame_budget => (400, Inner),
    nested_folds_of_400_tabs_with_the_active_tab_outer_stay_inside_the_frame_budget => (400, Outer),
    nested_folds_of_400_tabs_with_the_active_tab_outside_stay_inside_the_frame_budget => (400, Outside),
}

#[test]
fn the_nested_fold_budget_tests_cover_every_count_and_active_tab() {
    let every: Vec<(usize, Active)> = COUNTS
        .iter()
        .flat_map(|&total| ACTIVES.iter().map(move |&active| (total, active)))
        .collect();
    assert_eq!(BUDGET_CASES, every.as_slice());
}

fn nested_film(
    cx: &mut TestAppContext,
    name: &'static str,
    world: Nested,
    folds: Folds,
    collapse: bool,
) -> motion_check::Film {
    nested_film_and_stage(cx, name, world, folds, collapse).0
}

fn nested_film_and_stage(
    cx: &mut TestAppContext,
    name: &'static str,
    world: Nested,
    folds: Folds,
    collapse: bool,
) -> (motion_check::Film, Stage) {
    let target = match folds {
        Folds::Outer => world.outer.clone(),
        Folds::Inner => world.inner.clone(),
    };
    if !collapse {
        set_folded(&world.browser, cx, &target, true);
        world.browser.redraw(cx);
        world.browser.settle_rows(cx);
    }
    let stage = Stage {
        browser: world.browser,
        tabs: world.tabs,
        group: Some(target.clone()),
    };
    let film = shoot(name, &stage, cx, Some(GROUP_FOLD), 16, move |stage, cx| {
        set_folded(&stage.browser, cx, &target, collapse);
    });
    (film, stage)
}

macro_rules! nested_motion {
    ($($test:ident => ($world:expr, $folds:expr, $collapse:expr)),* $(,)?) => {
        $(
            #[gpui::test]
            fn $test(cx: &mut TestAppContext) {
                let world = ($world)(&mut *cx);
                let film = nested_film(cx, stringify!($test), world, $folds, $collapse);
                motion_check::assert_clean(&film);
            }
        )*
    };
}

nested_motion! {
    folding_the_outer_folder_holding_the_active_tab_in_the_inner_one_moves_cleanly => (|cx: &mut TestAppContext| nested(cx, 30, Active::Inner), Folds::Outer, true),
    unfolding_the_outer_folder_holding_the_active_tab_in_the_inner_one_moves_cleanly => (|cx: &mut TestAppContext| nested(cx, 30, Active::Inner), Folds::Outer, false),
    folding_the_inner_folder_holding_the_active_tab_moves_cleanly => (|cx: &mut TestAppContext| nested(cx, 30, Active::Inner), Folds::Inner, true),
    unfolding_the_inner_folder_holding_the_active_tab_moves_cleanly => (|cx: &mut TestAppContext| nested(cx, 30, Active::Inner), Folds::Inner, false),
    folding_the_outer_folder_with_the_active_tab_beside_the_inner_one_moves_cleanly => (|cx: &mut TestAppContext| nested(cx, 30, Active::Outer), Folds::Outer, true),
    unfolding_the_outer_folder_with_the_active_tab_beside_the_inner_one_moves_cleanly => (|cx: &mut TestAppContext| nested(cx, 30, Active::Outer), Folds::Outer, false),
    folding_the_outer_folder_with_the_active_tab_outside_moves_cleanly => (|cx: &mut TestAppContext| nested(cx, 30, Active::Outside), Folds::Outer, true),
    unfolding_the_outer_folder_with_the_active_tab_outside_moves_cleanly => (|cx: &mut TestAppContext| nested(cx, 30, Active::Outside), Folds::Outer, false),
    folding_the_inner_folder_with_the_active_tab_outside_moves_cleanly => (|cx: &mut TestAppContext| nested(cx, 30, Active::Outside), Folds::Inner, true),
    unfolding_the_inner_folder_with_the_active_tab_outside_moves_cleanly => (|cx: &mut TestAppContext| nested(cx, 30, Active::Outside), Folds::Inner, false),
    folding_the_outer_folder_among_a_hundred_tabs_moves_cleanly => (|cx: &mut TestAppContext| nested(cx, 100, Active::Inner), Folds::Outer, true),
    unfolding_the_outer_folder_among_a_hundred_tabs_moves_cleanly => (|cx: &mut TestAppContext| nested(cx, 100, Active::Outside), Folds::Outer, false),
    the_owners_outer_folder_unfolds_its_folded_folders_cleanly => (|cx: &mut TestAppContext| owner_shaped(cx, Active::Outside, true), Folds::Outer, false),
    the_owners_outer_folder_folds_its_folded_folders_cleanly => (|cx: &mut TestAppContext| owner_shaped(cx, Active::Outside, true), Folds::Outer, true),
    the_owners_outer_folder_unfolds_its_open_folders_cleanly => (|cx: &mut TestAppContext| owner_shaped(cx, Active::Outside, false), Folds::Outer, false),
    the_owners_outer_folder_folds_its_open_folders_cleanly => (|cx: &mut TestAppContext| owner_shaped(cx, Active::Outside, false), Folds::Outer, true),
    the_owners_inner_folder_unfolds_cleanly => (|cx: &mut TestAppContext| owner_shaped(cx, Active::Outside, true), Folds::Inner, false),
    the_owners_inner_folder_folds_cleanly => (|cx: &mut TestAppContext| owner_shaped(cx, Active::Outside, false), Folds::Inner, true),
    the_owners_outer_folder_unfolds_around_the_active_tab_cleanly => (|cx: &mut TestAppContext| owner_shaped(cx, Active::Inner, true), Folds::Outer, false),
    the_owners_outer_folder_folds_around_the_active_tab_cleanly => (|cx: &mut TestAppContext| owner_shaped(cx, Active::Inner, true), Folds::Outer, true),
    the_owners_inner_folder_unfolds_around_the_active_tab_cleanly => (|cx: &mut TestAppContext| owner_shaped(cx, Active::Inner, true), Folds::Inner, false),
    the_owners_inner_folder_folds_around_the_active_tab_cleanly => (|cx: &mut TestAppContext| owner_shaped(cx, Active::Inner, false), Folds::Inner, true),
}

fn revealed(frame: &motion_check::Frame, members: &[String]) -> f32 {
    let shown: Vec<_> = frame
        .rows
        .iter()
        .filter(|r| members.iter().any(|m| r.key.as_ref() == m.as_str()))
        .map(|r| r.bounds.intersect(&r.clip))
        .filter(|b| f32::from(b.size.height) > 0.5)
        .collect();
    let top = shown
        .iter()
        .map(|b| f32::from(b.top()))
        .fold(f32::MAX, f32::min);
    let bottom = shown
        .iter()
        .map(|b| f32::from(b.bottom()))
        .fold(0.0, f32::max);
    if shown.is_empty() { 0.0 } else { bottom - top }
}

#[gpui::test]
fn a_folder_taller_than_the_window_unfolds_at_the_old_apps_pace(cx: &mut TestAppContext) {
    let world = nested(cx, 400, Active::Outside);
    let members: Vec<String> = world.browser.state().groups[&world.outer]
        .tab_ids
        .iter()
        .map(|t| t.as_str().to_owned())
        .collect();
    let height = cx
        .update_window(world.browser.handle.into(), |_, window, _| {
            crate::scale::points(window.viewport_size().height)
        })
        .expect("the window is open");
    let travel_now = |t: f32| {
        crate::sidebar::group_list::motion::FOLD_CURVE
            .ease((t / crate::sidebar::group_list::motion::FOLD_MS as f32) as f64) as f32
    };
    let film = nested_film(cx, "big unfold", world, Folds::Outer, false);
    let frame_ms = 1000.0 / 60.0;
    for (n, frame) in film.frames.iter().enumerate().skip(1).take(3) {
        let elapsed = (n as f32 - 1.0) * frame_ms;
        let allowed = height * travel_now(elapsed + frame_ms) + 2.0;
        let shown = revealed(frame, &members);
        assert!(
            shown <= allowed,
            "frame {n}: the folder shows {shown:.1}pt of rows {elapsed:.0} ms in, but a fold capped at the window's {height:.0}pt shows at most {allowed:.1}pt"
        );
    }
}

#[gpui::test]
fn hiding_the_tab_a_folded_group_still_shows_folds_it_away_over_the_fold_time(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let tabs: Vec<TabId> = (0..6)
        .map(|i| browser.new_tab(cx, &format!("https://hide{i}.test/page")))
        .collect();
    browser.redraw(cx);
    browser.settle_rows(cx);
    let group = group(&browser, cx, &tabs[1..4], "Reading");
    browser.act(
        cx,
        Action::ActivateTab {
            tab: tabs[2].clone(),
        },
    );
    browser.redraw(cx);
    set_folded(&browser, cx, &group, true);
    browser.redraw(cx);
    browser.act(
        cx,
        Action::ActivateTab {
            tab: tabs[0].clone(),
        },
    );
    browser.redraw(cx);
    browser.settle_rows(cx);
    let shown = vec![tabs[2].as_str().to_owned()];
    assert_eq!(
        browser.state().groups[&group].shown_tab_ids.as_deref(),
        Some(&tabs[2..3]),
        "the folded group keeps the tab shown after the page moved away"
    );
    let stage = Stage {
        browser,
        tabs,
        group: Some(group.clone()),
    };
    let film = shoot(
        "hide shown tab",
        &stage,
        cx,
        Some(GROUP_FOLD),
        16,
        move |stage, cx| {
            stage.browser.act(
                cx,
                Action::UpdateGroup {
                    group,
                    patch: ardia_state::actions::GroupPatch {
                        shown_tab_ids: Some(Vec::new()),
                        ..Default::default()
                    },
                },
            );
        },
    );
    let heights: Vec<f32> = film.frames.iter().map(|f| revealed(f, &shown)).collect();
    assert!(
        heights[1] > 0.5 && heights[2] > 0.5,
        "the hidden tab's row is still drawn while the fold runs: {heights:?}"
    );
    assert!(
        heights.windows(2).all(|pair| pair[1] <= pair[0] + 0.5),
        "the row only shrinks: {heights:?}"
    );
    assert!(
        heights.last().is_some_and(|h| *h < 0.5),
        "the row is gone once the fold ends: {heights:?}"
    );
}

struct Sharing {
    dir: std::path::PathBuf,
    on: Option<ardia_telemetry::consent::Consent>,
    _scope: ardia_telemetry::scope::Entered,
}

fn sharing_on(tag: &str) -> Sharing {
    let scope = ardia_telemetry::scope::isolated();
    let dir = std::env::temp_dir().join(format!("ardia-ui-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::write(
        dir.join("telemetry.json"),
        serde_json::json!({"version": 2, "sharing": true, "installId": "11111111-2222-4333-8444-555555555557", "decidedAt": 1, "askDoneAt": 1, "epoch": tag}).to_string(),
    )
    .expect("doc");
    let _ = ardia_telemetry::client::start(ardia_telemetry::Config {
        data_dir: dir.clone(),
        info: ardia_telemetry::AppInfo {
            isolated: true,
            ..ardia_telemetry::AppInfo::default()
        },
        url: None,
        poster: None,
        continuing: true,
        launch_props: serde_json::Map::new(),
    });
    let on = ardia_telemetry::consent_now();
    assert!(on.is_some(), "sharing is on for this test");
    Sharing {
        dir,
        on,
        _scope: scope,
    }
}

fn sharing_off(sharing: Sharing) -> serde_json::Map<String, serde_json::Value> {
    let fields = ardia_telemetry::counts::take(sharing.on.as_ref());
    ardia_telemetry::client::stop();
    let _ = std::fs::remove_dir_all(&sharing.dir);
    fields
}

#[gpui::test]
fn nested_capped_and_dock_moving_folds_are_counted(cx: &mut TestAppContext) {
    let sharing = sharing_on("nested-folds");
    let world = nested(cx, 30, Active::Inner);
    nested_film(cx, "nested count", world, Folds::Outer, true);
    let world = nested(cx, 400, Active::Outside);
    nested_film(cx, "capped count", world, Folds::Outer, false);
    let world = nested(cx, 20, Active::Outside);
    nested_film(cx, "dock count", world, Folds::Outer, true);
    let fields = sharing_off(sharing);
    let field = |name: &str| fields.get(name).and_then(|v| v.as_u64()).unwrap_or(0);
    assert!(
        field("sidebar_folds") >= 3,
        "every fold was counted: {fields:?}"
    );
    assert!(
        field("sidebar_folds_nested") >= 2,
        "both folds held a nested folder: {fields:?}"
    );
    assert!(
        field("sidebar_folds_capped") >= 1,
        "the 400-tab folder is taller than the window: {fields:?}"
    );
    assert!(
        field("sidebar_new_tab_undocks") >= 1,
        "the New Tab row went back under the tabs: {fields:?}"
    );
    assert!(
        field("sidebar_new_tab_fold_handoffs") >= 1,
        "it moved while the group folded: {fields:?}"
    );
}

fn new_tab_row_top(frame: &motion_check::Frame) -> Option<f32> {
    frame
        .rows
        .iter()
        .find(|r| r.key.as_ref() == crate::sidebar::tab_row::NEW_TAB_ROW_KEY)
        .map(|r| f32::from(r.bounds.top()))
}

fn new_tab_row_steps(film: &motion_check::Film, name: &str) -> Vec<String> {
    let key = crate::sidebar::tab_row::NEW_TAB_ROW_KEY;
    let tops: Vec<Option<f32>> = film.frames.iter().map(new_tab_row_top).collect();
    let Some(end) = tops.iter().rev().flatten().next().copied() else {
        return vec![format!("[{name}] the New Tab row never showed")];
    };
    let mut found = Vec::new();
    for n in 1..film.frames.len() {
        let (Some(a), Some(b)) = (tops[n - 1], tops[n]) else {
            continue;
        };
        let (before, after) = (&film.frames[n - 1], &film.frames[n]);
        let list_step = after
            .rows
            .iter()
            .filter(|r| r.key.as_ref() != key)
            .filter_map(|r| {
                let was = before.row(r.key.as_ref())?;
                Some((f32::from(r.bounds.top()) - f32::from(was.bounds.top())).abs())
            })
            .fold(0.0, f32::max);
        if (b - a).abs() > list_step + 1.0 {
            found.push(format!(
                "[{name}] frame {n}: the New Tab row moves {:.1}pt ({a:.1} to {b:.1}) while the list's rows move at most {list_step:.1}pt",
                (b - a).abs()
            ));
        }
        if (b - a) * (end - a).signum() < -0.5 || (b - end) * (end - a).signum() > 0.5 {
            found.push(format!(
                "[{name}] frame {n}: the New Tab row moves from {a:.1} to {b:.1}, away from where it ends at {end:.1}"
            ));
        }
    }
    found
}

#[gpui::test]
fn a_fold_that_ends_or_starts_the_overflow_moves_the_new_tab_row_without_a_jump(
    cx: &mut TestAppContext,
) {
    let mut found = Vec::new();
    for (collapse, name) in [
        (true, "fold past the dock"),
        (false, "unfold past the dock"),
    ] {
        let world = nested(cx, 20, Active::Outside);
        let (film, stage) = nested_film_and_stage(cx, name, world, Folds::Outer, collapse);
        let tops: Vec<Option<f32>> = film.frames.iter().map(new_tab_row_top).collect();
        found.extend(new_tab_row_steps(&film, name));
        let filmed = tops.iter().rev().flatten().next().copied();
        stage.browser.redraw(cx);
        stage.browser.settle_rows(cx);
        let rested = stage
            .browser
            .bounds(cx, "new-tab-row")
            .map(|b| f32::from(b.top()));
        if let (Some(filmed), Some(rested)) = (filmed, rested)
            && (filmed - rested).abs() > 0.5
        {
            found.push(format!(
                "[{name}] the New Tab row ended the fold at {filmed:.1} but moved to {rested:.1} once the list rested"
            ));
        }
    }
    assert!(found.is_empty(), "{}", found.join("\n"));
}

fn rebuilds_after_settling(
    cx: &mut TestAppContext,
    active: Active,
    folds: Folds,
) -> (Vec<u64>, Vec<usize>) {
    let world = nested(cx, 400, active);
    let target = match folds {
        Folds::Outer => world.outer.clone(),
        Folds::Inner => world.inner.clone(),
    };
    set_folded(&world.browser, cx, &target, true);
    world.browser.redraw(cx);
    world.browser.settle_rows(cx);
    super::support::outlast_page_focus_wait(cx);
    cx.run_until_parked();
    motion_clock::step_by_hand();
    for _ in 0..SETTLE {
        step(cx);
        draw_once(&world.browser, cx);
    }
    set_folded(&world.browser, cx, &target, false);
    for _ in 0..60 {
        step(cx);
        draw_once(&world.browser, cx);
        cx.run_until_parked();
    }
    let projections = crate::sidebar::group_list::FLAT_LISTS_BUILT.get();
    let mut built = Vec::new();
    let mut requests = Vec::new();
    for _ in 0..30 {
        step(cx);
        let before = crate::sidebar::tab_row::rows_built();
        let (_, asked) = draw_once(&world.browser, cx);
        cx.run_until_parked();
        built.push(crate::sidebar::tab_row::rows_built() - before);
        requests.push(asked);
    }
    assert_eq!(
        crate::sidebar::group_list::FLAT_LISTS_BUILT.get(),
        projections,
        "a settled expanded folder needs no flattened list"
    );
    motion_clock::run_freely();
    close(&world.browser, cx);
    (built, requests)
}

#[gpui::test]
fn a_settled_unfold_among_four_hundred_tabs_rebuilds_no_rows(cx: &mut TestAppContext) {
    let mut found = Vec::new();
    for (active, folds) in [
        (Active::Inner, Folds::Outer),
        (Active::Outer, Folds::Outer),
        (Active::Outside, Folds::Outer),
        (Active::Inner, Folds::Inner),
    ] {
        let (built, requests) = rebuilds_after_settling(cx, active, folds);
        if built.iter().any(|n| *n > 0) {
            found.push(format!(
                "{active:?} {folds:?}: rows rebuilt per frame {built:?}, frame requests {requests:?}"
            ));
        }
    }
    assert!(found.is_empty(), "{}", found.join("\n"));
}

fn rust_sources(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("source dir").flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_sources(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn every_test_that_starts_telemetry_gives_it_its_own_scope() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_sources(&root, &mut files);
    let start = ["ardia_telemetry::client::", "start("].concat();
    let isolated = ["ardia_telemetry::scope::", "isolated()"].concat();
    let mut shared = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).expect("source");
        for (at, _) in text.match_indices(&start) {
            let body_from = text[..at].rfind("fn ").unwrap_or(0);
            if !text[body_from..at].contains(&isolated) {
                let line = text[..at].lines().count();
                shared.push(format!("{}:{line}", file.display()));
            }
        }
    }
    assert!(
        shared.is_empty(),
        "these start a telemetry client in the process-wide scope, so their counts race other tests; enter ardia_telemetry::scope::isolated() first:\n{}",
        shared.join("\n")
    );
}

#[gpui::test]
fn a_folded_outer_lists_only_kept_rows_at_one_indent_and_hides_extras_first(
    cx: &mut TestAppContext,
) {
    use super::support::{SteppedClock, tab_row, tab_row_selector};
    let _clock = SteppedClock::start();
    let Nested {
        browser,
        tabs,
        outer,
        inner,
    } = nested(cx, 20, Active::Inner);
    let deep = group(&browser, cx, &tabs[3..6], "Deep");
    let settle = |cx: &mut TestAppContext| {
        browser.redraw(cx);
        motion_clock::advance(Duration::from_millis(200));
        browser.redraw(cx);
    };
    let indent = tab_row(&browser, cx, &tabs[1]).left();
    set_folded(&browser, cx, &deep, true);
    settle(cx);
    set_folded(&browser, cx, &outer, true);
    settle(cx);
    for i in [6, 1, 4] {
        browser.act(
            cx,
            Action::ActivateTab {
                tab: tabs[i].clone(),
            },
        );
    }
    settle(cx);
    let header = browser.bounds(cx, "group-header").expect("outer header");
    let mut top = header.bottom();
    for i in [1, 4, 6] {
        let row = tab_row(&browser, cx, &tabs[i]);
        assert_eq!(row.left(), indent);
        assert_eq!(row.top(), top);
        top = row.bottom() + crate::scale::px(ardia_theme::layout::sidebar::row_gap());
    }
    assert!(browser.bounds(cx, tab_row_selector(&tabs[2])).is_none());
    browser.click(cx, "group-header");
    settle(cx);
    assert!(browser.state().groups[&outer].collapsed);
    assert!(browser.bounds(cx, tab_row_selector(&tabs[6])).is_none());
    assert_eq!(tab_row(&browser, cx, &tabs[4]).top(), header.bottom());
    browser.click(cx, "group-header");
    settle(cx);
    assert!(!browser.state().groups[&outer].collapsed);
    assert!(browser.state().groups[&deep].collapsed);
    set_folded(&browser, cx, &inner, true);
    settle(cx);
    assert_eq!(
        tab_row(&browser, cx, &tabs[4]).left(),
        indent + crate::scale::px(ardia_theme::layout::sidebar::GROUP_INDENT)
    );
}

#[gpui::test]
fn a_nested_split_takes_one_flat_row_in_the_folder_drag_height(cx: &mut TestAppContext) {
    use super::support::{SteppedClock, id_selector, tab_row};
    use crate::sidebar::drag::with_drag;
    use ardia_theme::layout::sidebar;
    use gpui::{Modifiers, MouseButton, VisualTestContext, point, px};
    let _clock = SteppedClock::start();
    let Nested {
        browser,
        tabs,
        outer,
        ..
    } = nested(cx, 20, Active::Inner);
    browser.act(
        cx,
        Action::SplitTabs {
            tabs: tabs[3..5].to_vec(),
            orientation: ardia_state::model::Orientation::Horizontal,
        },
    );
    browser.act(
        cx,
        Action::ActivateTab {
            tab: tabs[4].clone(),
        },
    );
    set_folded(&browser, cx, &outer, true);
    browser.act(
        cx,
        Action::ActivateTab {
            tab: tabs[1].clone(),
        },
    );
    browser.redraw(cx);
    motion_clock::advance(Duration::from_millis(200));
    browser.redraw(cx);
    let state = browser.state();
    let split = state.split_of(tabs[4].as_str()).expect("split");
    let row = browser
        .bounds(cx, id_selector("split-row", split.id.as_str()))
        .expect("visible split");
    let direct = tab_row(&browser, cx, &tabs[1]);
    assert_eq!(row.left(), direct.left());
    assert_eq!(row.size, direct.size);
    assert_eq!(
        row.top(),
        direct.bottom() + crate::scale::px(sidebar::row_gap())
    );
    let header = browser.bounds(cx, "group-header").expect("outer header");
    let expected = row.bottom() - header.top()
        + crate::scale::px(sidebar::GROUP_BORDER + sidebar::GROUP_INSET);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(header.center(), MouseButton::Left, Modifiers::none());
    let lift = header.center() + point(px(0.), px(12.));
    visual.simulate_mouse_move(lift, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    assert_eq!(
        with_drag(browser.window.as_str(), |drag| drag.subject.group_height()),
        f32::from(expected)
    );
    visual.simulate_mouse_up(lift, MouseButton::Left, Modifiers::none());
}

#[gpui::test]
fn expanding_a_tall_folder_starts_at_the_kept_rows_position(cx: &mut TestAppContext) {
    use super::support::{SteppedClock, tab_row};
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let tabs: Vec<_> = (0..48)
        .map(|i| browser.new_tab(cx, &format!("https://tall{i}.test/")))
        .collect();
    let outer = group(&browser, cx, &tabs, "Outer");
    group(&browser, cx, &tabs[1..], "Inner");
    let active = browser.active();
    set_folded(&browser, cx, &outer, true);
    browser.redraw(cx);
    motion_clock::advance(Duration::from_millis(200));
    browser.redraw(cx);
    let top = tab_row(&browser, cx, &active).top();
    set_folded(&browser, cx, &outer, false);
    browser.redraw(cx);
    assert_eq!(tab_row(&browser, cx, &active).top(), top);
}

#[gpui::test]
fn folding_a_parent_continues_the_inner_fold_in_progress(cx: &mut TestAppContext) {
    use super::support::{SteppedClock, tab_row};
    let _clock = SteppedClock::start();
    let Nested {
        browser,
        inner,
        outer,
        ..
    } = nested(cx, 30, Active::Inner);
    let active = browser.active();
    set_folded(&browser, cx, &inner, true);
    browser.redraw(cx);
    motion_clock::advance(Duration::from_millis(32));
    browser.redraw(cx);
    let top = tab_row(&browser, cx, &active).top();
    set_folded(&browser, cx, &outer, true);
    browser.redraw(cx);
    assert!((tab_row(&browser, cx, &active).top() - top).abs() <= gpui::px(1.));
}

#[gpui::test]
fn hiding_nested_extras_survives_reopening_the_parent(cx: &mut TestAppContext) {
    use super::support::{SteppedClock, tab_row_selector};
    let _clock = SteppedClock::start();
    let Nested {
        browser,
        tabs,
        inner,
        outer,
    } = nested(cx, 20, Active::Inner);
    let row = tab_row_selector(&browser.active());
    let settle = |cx: &mut TestAppContext| {
        browser.redraw(cx);
        motion_clock::advance(Duration::from_millis(200));
        browser.redraw(cx);
    };
    set_folded(&browser, cx, &inner, true);
    settle(cx);
    set_folded(&browser, cx, &outer, true);
    browser.act(
        cx,
        Action::ActivateTab {
            tab: tabs[0].clone(),
        },
    );
    settle(cx);
    assert!(browser.bounds(cx, row).is_some());
    let header = browser.bounds(cx, "group-header").unwrap().center();
    for collapsed in [true, false, true] {
        browser.click_at(cx, header);
        settle(cx);
        assert_eq!(browser.state().groups[&outer].collapsed, collapsed);
        assert!(browser.bounds(cx, row).is_none());
    }
}

#[gpui::test]
fn minus_fades_the_last_nested_row_before_removing_it(cx: &mut TestAppContext) {
    use super::support::{SteppedClock, tab_row_selector};
    use ardia_state::group_unload::{Minus, unload_group};
    let _clock = SteppedClock::start();
    let Nested {
        browser,
        tabs,
        inner,
        outer,
    } = nested(cx, 20, Active::Inner);
    let row = tab_row_selector(&browser.active());
    browser.act(
        cx,
        Action::UpdateGroup {
            group: outer.clone(),
            patch: ardia_state::GroupPatch {
                pinned: Some(true),
                ..Default::default()
            },
        },
    );
    set_folded(&browser, cx, &inner, true);
    set_folded(&browser, cx, &outer, true);
    browser.act(
        cx,
        Action::ActivateTab {
            tab: tabs[0].clone(),
        },
    );
    browser.redraw(cx);
    motion_clock::advance(Duration::from_millis(200));
    browser.redraw(cx);
    assert!(browser.bounds(cx, row).is_some());
    for action in unload_group(&browser.state(), &outer, Minus::ShownWhenFolded) {
        browser.act(cx, action);
    }
    browser.redraw(cx);
    motion_clock::advance(Duration::from_millis(32));
    browser.redraw(cx);
    assert!(browser.bounds(cx, row).is_some());
    motion_clock::advance(Duration::from_millis(200));
    browser.redraw(cx);
    assert!(browser.bounds(cx, row).is_none());
}
