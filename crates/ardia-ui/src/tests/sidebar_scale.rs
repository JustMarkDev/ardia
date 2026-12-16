use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use ardia_state::actions::PageUpdate;
use ardia_state::group_panel::PanelTab;
use ardia_state::model::TabLayout;
use ardia_state::{Action, BrowserState, NewTab, TabId};
use gpui::AppContext;
use gpui::{
    AnyView, AnyWindowHandle, IntoElement, Render, SharedString, TestAppContext, WindowAppearance,
};

use super::support::{Browser, SteppedClock, id_selector as selector};
use crate::host::UiHost;
use crate::look::Look;
use crate::msg::Emit;
use crate::primitives::favicon::Favicon;
use crate::sidebar::group_list::panel::{GroupPanel, PanelFavicons};
use crate::sidebar::motion_clock;
use crate::sidebar::strip_layout::{
    Entry, GAP, Measures, Member, NEW_TAB_ROOM, drop_lane, layout_strip, strip_entries, strip_fit,
    title_needs,
};
use crate::sidebar::tab_switcher;

const WARMUP: usize = 3;
const FRAMES: usize = 15;

struct PanelHost(AnyView);

impl Render for PanelHost {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        self.0.clone()
    }
}

fn median_frame(cx: &mut TestAppContext, window: AnyWindowHandle) -> Duration {
    for _ in 0..WARMUP {
        cx.update_window(window, |_, w, cx| {
            w.refresh();
            w.draw(cx).clear(cx);
        })
        .unwrap();
    }
    let mut samples = Vec::with_capacity(FRAMES);
    for _ in 0..FRAMES {
        let spent = cx
            .update_window(window, |_, w, cx| {
                w.refresh();
                let at = Instant::now();
                w.draw(cx).clear(cx);
                at.elapsed()
            })
            .unwrap();
        samples.push(spent);
    }
    samples.sort();
    samples[samples.len() / 2]
}

fn settle_strip(browser: &Browser, cx: &mut TestAppContext) {
    for _ in 0..40 {
        motion_clock::advance(Duration::from_millis(16));
        browser.redraw(cx);
    }
}

fn entry_selector(entry: &Entry) -> Option<String> {
    match entry {
        Entry::Member(Member::Tab(id)) => Some(format!("strip-tab:{id}")),
        Entry::Group { id, .. } => Some(format!("strip-group:{id}")),
        _ => None,
    }
}

struct StripRenderSummary {
    drawn: usize,
    hidden_runs: Vec<std::ops::Range<usize>>,
    spacers: Vec<gpui::Bounds<gpui::Pixels>>,
    entry_bounds: Vec<Option<gpui::Bounds<gpui::Pixels>>>,
}

fn strip_render_summary(
    browser: &Browser,
    cx: &mut TestAppContext,
    entries: &[Entry],
) -> StripRenderSummary {
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.run_until_parked();
    visual.update(|window, _| {
        let mut drawn = 0usize;
        let mut hidden_runs = Vec::new();
        let mut run_start: Option<usize> = None;
        let mut entry_bounds = Vec::new();
        let mut slot = 0usize;
        for entry in entries {
            if matches!(entry, Entry::Dock(_)) {
                continue;
            }
            let bounds = entry_selector(entry).and_then(|sel| window.debug_bounds(&sel));
            entry_bounds.push(bounds);
            if bounds.is_some() {
                drawn += 1;
                if let Some(start) = run_start.take() {
                    hidden_runs.push(start..slot);
                }
            } else if run_start.is_none() {
                run_start = Some(slot);
            }
            slot += 1;
        }
        if let Some(start) = run_start.take() {
            hidden_runs.push(start..slot);
        }
        let mut spacers = Vec::new();
        let mut index = 0usize;
        while let Some(bounds) = window.debug_bounds(&format!("strip-culled-spacer:{index}")) {
            spacers.push(bounds);
            index += 1;
        }
        StripRenderSummary {
            drawn,
            hidden_runs,
            spacers,
            entry_bounds,
        }
    })
}

pub(super) fn open_400_tabs(
    cx: &mut TestAppContext,
    top_strip: bool,
    with_groups: bool,
) -> (Browser, Vec<TabId>) {
    let tabs = std::cell::RefCell::new(Vec::new());
    let browser = Browser::open_with(cx, |host| {
        let window = host
            .store()
            .snapshot()
            .windows
            .keys()
            .next()
            .cloned()
            .unwrap();
        if top_strip {
            host.dispatch(Action::SetTabLayout {
                window: Some(window.clone()),
                layout: TabLayout::Top,
            });
        }
        let mut created = Vec::with_capacity(400);
        for i in 0..399 {
            let icon = format!("https://shared{}.example/favicon.ico", i % 50);
            let out = host
                .store()
                .dispatch(Action::NewTab {
                    window: window.clone(),
                    tab: NewTab {
                        url: Some(format!("https://tab{i}.example/page")),
                        background: true,
                        ..NewTab::default()
                    },
                })
                .expect("new tab");
            if let Some(tab) = out.tab {
                host.dispatch(Action::UpdatePage {
                    tab: tab.clone(),
                    update: PageUpdate {
                        title: Some(format!("Tab Number {i}")),
                        favicon: Some(Some(icon)),
                        ..PageUpdate::default()
                    },
                });
                created.push(tab);
            }
        }
        if with_groups {
            for g in 0..10 {
                let start = g * 20;
                let end = start + 20;
                host.dispatch(Action::GroupTabs {
                    tabs: created[start..end].to_vec(),
                    name: format!("Group {g}"),
                    pinned: false,
                });
            }
        }
        *tabs.borrow_mut() = created;
    });
    let created = tabs.into_inner();
    browser.redraw(cx);
    (browser, created)
}

#[gpui::test]
fn top_strip_400_tabs_keeps_distant_chips_culled_during_a_close(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, tabs) = open_400_tabs(cx, true, false);
    browser.settle_strip(cx);
    let next = selector("strip-tab", tabs[2].as_str());
    let before = browser.bounds(cx, next).unwrap();
    browser.act(
        cx,
        Action::CloseTabs {
            tabs: vec![tabs[1].clone()],
            last_closes_window: false,
        },
    );
    browser.redraw(cx);
    assert_eq!(browser.bounds(cx, next).unwrap().left(), before.left());
    assert!(
        browser
            .bounds(cx, selector("strip-tab", tabs[1].as_str()))
            .is_none()
    );
    crate::sidebar::strip_motion::with(&browser.window, |m| {
        assert!(m.offset(tabs[2].as_str(), motion_clock::now()) > 0.);
    });
    assert!(
        browser
            .bounds(cx, selector("strip-tab", tabs[350].as_str()))
            .is_none()
    );
    browser.settle_strip(cx);
    assert!(browser.bounds(cx, next).unwrap().left() < before.left());
}

#[gpui::test]
fn top_strip_400_tabs_culls_with_merged_spacers_and_matches_exact_layout(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, tabs) = open_400_tabs(cx, true, false);
    settle_strip(&browser, cx);

    let state = browser.state();
    let window_id = browser.window.as_str();
    let entries = strip_entries(&state, window_id);
    let active = browser.active();

    let needs_vec = title_needs(&state, window_id);
    let needs_set: HashSet<&TabId> = needs_vec.iter().collect();
    let chip = |_: &ardia_state::GroupId| 64.0;
    let folder = |_: &ardia_state::GroupId| 64.0;
    let needs_linear = |t: &TabId| needs_vec.contains(t);
    let needs_hash = |t: &TabId| needs_set.contains(t);
    let measures_linear = Measures {
        group_chip: &chip,
        folder_chip: &folder,
        needs_title: &needs_linear,
        new_tab_room: NEW_TAB_ROOM,
    };
    let measures_hash = Measures {
        group_chip: &chip,
        folder_chip: &folder,
        needs_title: &needs_hash,
        new_tab_room: NEW_TAB_ROOM,
    };
    let at_linear = Instant::now();
    let fit_linear = strip_fit(&entries, &active, 1400.0, &measures_linear);
    let layout_linear = layout_strip(
        &entries,
        &active,
        1400.0,
        &measures_linear,
        fit_linear,
        None,
    );
    let linear_us = at_linear.elapsed().as_secs_f64() * 1e6;

    let at_hash = Instant::now();
    let fit_hash = strip_fit(&entries, &active, 1400.0, &measures_hash);
    let layout_hash = layout_strip(&entries, &active, 1400.0, &measures_hash, fit_hash, None);
    let hash_us = at_hash.elapsed().as_secs_f64() * 1e6;

    assert_eq!(fit_linear, fit_hash);
    assert_eq!(layout_linear.widths, layout_hash.widths);
    assert_eq!(layout_linear.tabs_end, layout_hash.tabs_end);
    assert_eq!(layout_linear.slots.len(), layout_hash.slots.len());
    for (a, b) in layout_linear.slots.iter().zip(layout_hash.slots.iter()) {
        assert_eq!(a.left, b.left);
        assert_eq!(a.width, b.width);
    }

    let start_summary = strip_render_summary(&browser, cx, &entries);
    assert!(
        start_summary.drawn < 80,
        "expected culled 400-tab strip at start to draw only visible+overscan tabs, drew {}",
        start_summary.drawn
    );
    assert_eq!(
        start_summary.hidden_runs.len(),
        1,
        "expected one trailing contiguous hidden run at strip start, got {:?}",
        start_summary.hidden_runs
    );
    assert!(
        start_summary.hidden_runs[0].len() > 300,
        "expected trailing hidden run to cover most of 400 tabs, got {:?}",
        start_summary.hidden_runs[0]
    );
    assert_eq!(
        start_summary.spacers.len(),
        start_summary.hidden_runs.len(),
        "expected one rendered culled spacer per contiguous hidden run at strip start, got {} spacers for {} runs",
        start_summary.spacers.len(),
        start_summary.hidden_runs.len()
    );
    let start_last_drawn = start_summary.entry_bounds[start_summary.hidden_runs[0].start - 1]
        .expect("last visible tab before trailing spacer is rendered");
    let start_trailing_gap = f32::from(start_summary.spacers[0].origin.x)
        - (f32::from(start_last_drawn.origin.x) + f32::from(start_last_drawn.size.width));
    assert!(
        (start_trailing_gap - GAP).abs() < 0.75,
        "trailing merged spacer kept exact gap at strip start: gap={start_trailing_gap}"
    );

    let mid_tab = tabs[200].clone();
    browser.act(
        cx,
        Action::ActivateTab {
            tab: mid_tab.clone(),
        },
    );
    settle_strip(&browser, cx);

    let mid_summary = strip_render_summary(&browser, cx, &entries);
    let drawn_tabs = mid_summary.drawn;
    assert!(
        drawn_tabs < 80,
        "expected culled 400-tab strip to draw only visible+overscan tabs, drew {drawn_tabs}"
    );
    assert_eq!(
        mid_summary.hidden_runs.len(),
        2,
        "expected leading and trailing contiguous hidden runs around middle tab, got {:?}",
        mid_summary.hidden_runs
    );
    assert!(
        mid_summary.hidden_runs[0].len() > 100 && mid_summary.hidden_runs[1].len() > 100,
        "expected both hidden runs to merge >100 off-screen slots, got {:?}",
        mid_summary.hidden_runs
    );
    assert_eq!(
        mid_summary.spacers.len(),
        mid_summary.hidden_runs.len(),
        "expected one rendered culled spacer per contiguous hidden run around middle tab, got {} spacers for {} runs",
        mid_summary.spacers.len(),
        mid_summary.hidden_runs.len()
    );
    let first_drawn = mid_summary.entry_bounds[mid_summary.hidden_runs[0].end]
        .expect("first visible tab after leading spacer is rendered");
    let last_drawn = mid_summary.entry_bounds[mid_summary.hidden_runs[1].start - 1]
        .expect("last visible tab before trailing spacer is rendered");
    let leading_gap = f32::from(first_drawn.origin.x)
        - (f32::from(mid_summary.spacers[0].origin.x)
            + f32::from(mid_summary.spacers[0].size.width));
    let trailing_gap = f32::from(mid_summary.spacers[1].origin.x)
        - (f32::from(last_drawn.origin.x) + f32::from(last_drawn.size.width));
    assert!(
        (leading_gap - GAP).abs() < 0.75,
        "leading merged spacer kept exact gap: gap={leading_gap}"
    );
    assert!(
        (trailing_gap - GAP).abs() < 0.75,
        "trailing merged spacer kept exact gap: gap={trailing_gap}"
    );
    assert!(
        f32::from(mid_summary.spacers[0].size.width) > 1000.0
            && f32::from(mid_summary.spacers[1].size.width) > 1000.0,
        "expected merged spacers to span full hidden runs, got widths ({}, {})",
        f32::from(mid_summary.spacers[0].size.width),
        f32::from(mid_summary.spacers[1].size.width)
    );
    let mid_bounds = browser
        .bounds(cx, selector("strip-tab", mid_tab.as_str()))
        .expect("active middle tab is rendered");
    let next_bounds = browser
        .bounds(cx, selector("strip-tab", tabs[201].as_str()))
        .expect("neighbour tab is rendered");
    let gap = f32::from(next_bounds.origin.x)
        - (f32::from(mid_bounds.origin.x) + f32::from(mid_bounds.size.width));
    assert!(
        (gap - GAP).abs() < 0.75,
        "merged spacer kept exact tab spacing: gap={gap}"
    );

    let flat_frame = median_frame(cx, browser.handle.into());

    let (grouped_browser, grouped_tabs) = open_400_tabs(cx, true, true);
    settle_strip(&grouped_browser, cx);
    let grouped_state = grouped_browser.state();
    let grouped_window = grouped_browser.window.as_str();
    let grouped_entries = strip_entries(&grouped_state, grouped_window);
    let grouped_summary = strip_render_summary(&grouped_browser, cx, &grouped_entries);
    assert!(
        grouped_summary.drawn < 80,
        "expected culled grouped 400-tab strip to draw only visible+overscan slots, drew {}",
        grouped_summary.drawn
    );
    assert!(
        !grouped_summary.hidden_runs.is_empty(),
        "expected grouped 400-tab strip to have hidden runs"
    );
    assert_eq!(
        grouped_summary.spacers.len(),
        grouped_summary.hidden_runs.len(),
        "expected one rendered culled spacer per contiguous hidden run in grouped strip, got {} spacers for {} runs",
        grouped_summary.spacers.len(),
        grouped_summary.hidden_runs.len()
    );
    let at_drop = Instant::now();
    for tab in &grouped_tabs[..200] {
        assert!(drop_lane(&grouped_state, grouped_window, tab).is_some());
    }
    let drop_200 = at_drop.elapsed();
    let grouped_frame = median_frame(cx, grouped_browser.handle.into());

    println!(
        "SCALE\ttop_strip_flat_400\t{:.1}us\ttop_strip_grouped_400\t{:.1}us\tstrip_fit_linear\t{:.1}us\tstrip_fit_hash\t{:.1}us\tdrop_lane_200\t{:.1}us\tdrawn_tabs\t{drawn_tabs}",
        flat_frame.as_secs_f64() * 1e6,
        grouped_frame.as_secs_f64() * 1e6,
        linear_us,
        hash_us,
        drop_200.as_secs_f64() * 1e6
    );
}

#[gpui::test]
fn tab_switcher_400_tabs_virtualizes_cards_and_rows_and_commits_scrolled_pick(
    cx: &mut TestAppContext,
) {
    let (browser, _) = open_400_tabs(cx, false, false);
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new()
                .set("tabSwitcherOrder", "inOrder")
                .set("tabSwitcherView", "thumbnails"),
            from_sync: false,
        },
    );
    browser.keys(cx, "ctrl-tab");
    std::thread::sleep(tab_switcher::SHOW_AFTER + Duration::from_millis(20));
    browser.redraw(cx);
    assert!(browser.bounds(cx, "tab-switcher").is_some());
    let open = tab_switcher::peek(browser.window.as_str()).expect("switcher open");
    assert_eq!(open.ids.len(), 400);

    let drawn_cards = open
        .ids
        .iter()
        .filter(|id| {
            browser
                .bounds(cx, selector("switcher-card", id.as_str()))
                .is_some()
        })
        .count();
    assert!(
        drawn_cards <= tab_switcher::MAX_CARDS + 2 * tab_switcher::PICTURE_LOOK_AHEAD + 2,
        "expected virtualized cards, drew {drawn_cards}"
    );
    assert!(
        browser
            .bounds(cx, selector("switcher-card", open.ids[200].as_str()))
            .is_none(),
        "far off-screen card should not be mounted"
    );
    let thumbs_frame = median_frame(cx, browser.handle.into());

    for _ in 0..199 {
        tab_switcher::move_focus(browser.window.as_str(), 1);
    }
    browser.redraw(cx);
    let moved = tab_switcher::peek(browser.window.as_str()).expect("switcher still open");
    assert_eq!(moved.index, 200);
    let target_id = moved.ids[200].clone();
    let target_bounds = browser
        .bounds(cx, selector("switcher-card", target_id.as_str()))
        .expect("scrolled target card is mounted");
    let prev_bounds = browser
        .bounds(cx, selector("switcher-card", moved.ids[199].as_str()))
        .expect("previous card is mounted");
    let target_center = f32::from(target_bounds.center().x);
    let prev_center = f32::from(prev_bounds.center().x);
    assert!(
        target_center > prev_center,
        "focused deck card sits to the right of its predecessor: {prev_center} -> {target_center}"
    );
    assert!(
        f32::from(target_bounds.origin.y) < f32::from(prev_bounds.origin.y),
        "focused deck card sits elevated above its receded neighbor"
    );
    assert!(
        browser
            .bounds(cx, selector("switcher-card", moved.ids[0].as_str()))
            .is_none(),
        "initial card unmounted after scrolling to index 200"
    );
    browser.click(cx, selector("switcher-card", target_id.as_str()));
    assert!(!tab_switcher::is_open(browser.window.as_str()));
    assert_eq!(
        browser.active(),
        target_id,
        "clicking virtualized card at index 200 activates the exact tab"
    );

    browser.act(
        cx,
        Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new()
                .set("tabSwitcherOrder", "inOrder")
                .set("tabSwitcherView", "compactList"),
            from_sync: false,
        },
    );
    browser.keys(cx, "ctrl-tab");
    std::thread::sleep(tab_switcher::SHOW_AFTER + Duration::from_millis(20));
    browser.redraw(cx);
    assert!(browser.bounds(cx, "tab-switcher").is_some());
    let list_open = tab_switcher::peek(browser.window.as_str()).expect("list switcher open");
    let drawn_rows = list_open
        .ids
        .iter()
        .filter(|id| {
            browser
                .bounds(cx, selector("switcher-row", id.as_str()))
                .is_some()
        })
        .count();
    assert!(
        drawn_rows <= tab_switcher::LIST_MAX_ROWS + 2 * tab_switcher::PICTURE_LOOK_AHEAD + 2,
        "expected virtualized list rows, drew {drawn_rows}"
    );
    let list_frame = median_frame(cx, browser.handle.into());
    let list_target = list_open.ids[list_open.index].clone();
    let _row_bounds = browser
        .bounds(cx, selector("switcher-row", list_target.as_str()))
        .expect("focused row is mounted");
    browser.click(cx, selector("switcher-row", list_target.as_str()));
    assert!(!tab_switcher::is_open(browser.window.as_str()));
    assert_eq!(browser.active(), list_target);

    println!(
        "SCALE\tswitcher_thumbs_400\t{:.1}us\tswitcher_list_400\t{:.1}us\tdrawn_cards\t{drawn_cards}\tdrawn_rows\t{drawn_rows}",
        thumbs_frame.as_secs_f64() * 1e6,
        list_frame.as_secs_f64() * 1e6
    );
}

#[gpui::test]
fn group_panel_400_tabs_uses_constant_time_favicon_lookup(cx: &mut TestAppContext) {
    let rows: Vec<PanelTab> = (0..400)
        .map(|i| PanelTab {
            id: TabId::new(format!("gp-tab-{i}")),
            title: format!("Group Tab {i}"),
            url: format!("https://group{i}.example/"),
            used_at: 1_000_000 - i as i64 * 1_000,
        })
        .collect();
    let favicon_vec: Vec<(TabId, Favicon)> = rows
        .iter()
        .map(|r| (r.id.clone(), Favicon::Emoji(SharedString::new_static("G"))))
        .collect();
    let favicon_map: HashMap<TabId, Favicon> = favicon_vec.iter().cloned().collect();

    let at_vec = Instant::now();
    let mut found_vec = 0usize;
    for _ in 0..20 {
        for r in &rows {
            if favicon_vec.iter().find(|(id, _)| id == &r.id).is_some() {
                found_vec += 1;
            }
        }
    }
    let vec_us = at_vec.elapsed().as_secs_f64() * 1e6;

    let at_map = Instant::now();
    let mut found_map = 0usize;
    for _ in 0..20 {
        for r in &rows {
            if favicon_map.contains_key(&r.id) {
                found_map += 1;
            }
        }
    }
    let map_us = at_map.elapsed().as_secs_f64() * 1e6;
    assert_eq!(found_vec, 400 * 20);
    assert_eq!(found_map, 400 * 20);

    let look = Look::new(&BrowserState::default(), "", WindowAppearance::Light);
    let palette = look.p;
    let emit = Emit::inert();
    let rows_for_check = rows.clone();
    let panel_entity = std::cell::RefCell::new(None);
    let handle = cx.add_window(|window, cx| {
        let view = GroupPanel::build(
            rows,
            PanelFavicons {
                shown: favicon_map,
                ..Default::default()
            },
            emit,
            (palette, None),
            ("bench-win".to_owned(), TabId::new("gp-key")),
            window,
            cx,
        );
        let entity = view
            .clone()
            .downcast::<GroupPanel>()
            .expect("group panel entity");
        *panel_entity.borrow_mut() = Some(entity);
        PanelHost(view)
    });
    let entity = panel_entity.into_inner().expect("entity");
    cx.read(|cx| {
        let panel = entity.read(cx);
        for row in &rows_for_check {
            assert!(panel.favicon_of(&row.id).is_some());
        }
        assert!(panel.favicon_of(&TabId::new("missing")).is_none());
    });
    let frame = median_frame(cx, handle.into());
    println!(
        "SCALE\tgroup_panel_400\t{:.1}us\tfavicon_vec_400x20\t{:.1}us\tfavicon_map_400x20\t{:.1}us",
        frame.as_secs_f64() * 1e6,
        vec_us,
        map_us
    );
}
