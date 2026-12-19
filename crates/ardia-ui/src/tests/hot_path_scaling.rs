use std::time::{Duration, Instant};

use ardia_state::{Action, TabId};
use gpui::{Modifiers, MouseButton, TestAppContext, point, px};

use super::support::{Browser, hover, tab_selector};
use crate::UiHost;
use crate::sidebar::drag::{DropSpot, drop_context_builds, selection_copies};
use crate::sidebar::drag_motion::{Lane, Metrics, RowFrame, aim_rows, split_hit};

const ROW_ROOM: f32 = 40.0;

fn browser_with(cx: &mut TestAppContext, tabs: usize) -> Browser {
    let browser = Browser::open(cx);
    cx.simulate_window_resize(
        browser.handle.into(),
        gpui::size(px(1200.), px(tabs as f32 * ROW_ROOM + 600.)),
    );
    for i in 1..tabs {
        browser.host.dispatch(Action::NewTab {
            window: browser.window.clone(),
            tab: ardia_state::NewTab {
                url: Some(format!("https://row{i}.example.org/")),
                background: true,
                ..Default::default()
            },
        });
    }
    cx.run_until_parked();
    browser.redraw(cx);
    browser.settle_rows(cx);
    browser
}

fn counted_per_draw(cx: &mut TestAppContext, browser: &Browser, count: fn() -> u64) -> u64 {
    let before = count();
    browser.redraw(cx);
    count() - before
}

fn tab_order(browser: &Browser) -> Vec<TabId> {
    browser
        .state()
        .windows
        .get(&browser.window)
        .map(|w| w.tab_ids.clone())
        .unwrap_or_default()
}

fn drawn_rows(cx: &mut TestAppContext, browser: &Browser) -> usize {
    tab_order(browser)
        .iter()
        .filter(|tab| browser.bounds(cx, tab_selector("tab-row", tab)).is_some())
        .count()
}

fn builds_per_draw(cx: &mut TestAppContext, tabs: usize) -> u64 {
    let browser = browser_with(cx, tabs);
    assert_eq!(drawn_rows(cx, &browser), tabs, "every row is drawn");
    counted_per_draw(cx, &browser, drop_context_builds)
}

#[gpui::test]
fn each_drawn_tab_row_builds_one_drop_context(cx: &mut TestAppContext) {
    let ten = builds_per_draw(cx, 10);
    let two_hundred = builds_per_draw(cx, 200);
    assert!(ten >= 10, "every row drew: {ten}");
    assert_eq!(
        two_hundred - ten,
        190,
        "{ten} at 10 tabs, {two_hundred} at 200"
    );
}

fn selection_copies_on_reselect(cx: &mut TestAppContext, tabs: usize) -> u64 {
    let browser = browser_with(cx, tabs);
    let order = tab_order(&browser);
    browser.select_tabs(cx, order.clone());
    browser.redraw(cx);
    let before = selection_copies();
    browser.select_tabs(cx, order[1..].to_vec());
    browser.redraw(cx);
    selection_copies() - before
}

#[gpui::test]
fn reselecting_copies_the_selection_once_at_ten_and_at_two_hundred_tabs(cx: &mut TestAppContext) {
    assert_eq!(selection_copies_on_reselect(cx, 10), 1);
    assert_eq!(selection_copies_on_reselect(cx, 200), 1);
}

const MOVES: usize = 40;

fn median(mut samples: Vec<Duration>) -> Duration {
    samples.sort();
    samples[samples.len() / 2]
}

fn report(name: &str, n: usize, cost: Duration) {
    println!("PERF\t{name}\t{n}\t{:.1}", cost.as_secs_f64() * 1e6);
}

fn drag_move_cost(cx: &mut TestAppContext, tabs: usize) -> Duration {
    let browser = browser_with(cx, tabs);
    let lead = tab_order(&browser).first().expect("a tab").clone();
    let from = browser.drawn(cx, tab_selector("tab-row", &lead)).center();
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    hover(&mut visual, from + point(px(0.), px(14.)));
    let mut samples = Vec::with_capacity(MOVES);
    for step in 0..MOVES {
        let at = from + point(px(0.), px(20. + step as f32 * 3.));
        let started = Instant::now();
        hover(&mut visual, at);
        samples.push(started.elapsed());
    }
    let last = from + point(px(0.), px(20. + MOVES as f32 * 3.));
    visual.simulate_mouse_up(last, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    median(samples)
}

fn redraw_cost(cx: &mut TestAppContext, tabs: usize) -> Duration {
    let browser = browser_with(cx, tabs);
    let mut samples = Vec::with_capacity(MOVES);
    for _ in 0..MOVES {
        let started = Instant::now();
        browser.redraw(cx);
        samples.push(started.elapsed());
    }
    median(samples)
}

const AIMS_PER_SAMPLE: u32 = 50;

fn aim_frames(n: usize) -> Vec<RowFrame> {
    (0..n)
        .map(|i| RowFrame {
            hidden_folder: None,
            tab: TabId::new(format!("tab-{i}")),
            top: i as f32 * 37.,
            left: 9.,
            width: 200.,
            lane: Lane {
                pinned: false,
                group: None,
            },
            pinned_section: false,
            splits: true,
            panes: 1,
            open_group: false,
        })
        .collect()
}

fn drag_aim_cost(n: usize) -> Duration {
    let frames = aim_frames(n);
    let m = Metrics {
        pitch: 37.,
        height: 34.,
    };
    let gap = DropSpot::BeforeRow(frames[n / 2].tab.clone());
    let mut samples = Vec::with_capacity(MOVES);
    for step in 0..MOVES {
        let y = step as f32 / MOVES as f32 * n as f32 * 37.;
        let started = Instant::now();
        for _ in 0..AIMS_PER_SAMPLE {
            std::hint::black_box(aim_rows(&frames, None, Some(&gap), y, m));
            std::hint::black_box(split_hit(&frames, None, Some(&gap), point(50., y), m));
        }
        samples.push(started.elapsed() / AIMS_PER_SAMPLE);
    }
    median(samples)
}

#[gpui::test]
#[ignore = "@mantrakp04 until 2027-02-28: opt-in sidebar hot path timing, cargo test --release -p ardia-ui hot_path_scaling -- --ignored --nocapture, #11895"]
fn hot_path_scaling_timings(cx: &mut TestAppContext) {
    for n in [10, 200] {
        report("drag-aim", n, drag_aim_cost(n));
        report("sidebar-redraw", n, redraw_cost(cx, n));
        report("sidebar-drag-move", n, drag_move_cost(cx, n));
    }
}
