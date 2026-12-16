use std::time::{Duration, Instant};

use ardia_state::{Action, GroupId, NewTab, TabId};
use gpui::{Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, point, px};

use super::support::{Browser, creep, order, release, tab_selector as selector};
use crate::UiHost;
use crate::sidebar::drag::{DropSpot, with_drag};
use crate::sidebar::drag_motion::group_row_key;
use crate::sidebar::tab_row::rows_built;

const DRAG_FRAMES: usize = 20;

fn with_tabs(cx: &mut TestAppContext, n: usize) -> (Browser, Vec<TabId>) {
    let browser = Browser::open(cx);
    for i in 1..n {
        browser
            .host
            .store()
            .dispatch(Action::NewTab {
                window: browser.window.clone(),
                tab: NewTab {
                    url: Some(format!("https://site{i}.example/")),
                    background: true,
                    ..NewTab::default()
                },
            })
            .expect("a new tab");
    }
    cx.run_until_parked();
    let tabs = order(&browser);
    assert_eq!(tabs.len(), n);
    browser.activate_tab(cx, &tabs[0]);
    browser.redraw(cx);
    browser.settle_rows(cx);
    (browser, tabs)
}

struct DragFrames {
    rows: Vec<u64>,
    times: Vec<Duration>,
}

impl DragFrames {
    fn most_rows(&self) -> u64 {
        self.rows.iter().copied().max().unwrap_or(0)
    }

    fn median_rows(&self) -> u64 {
        let mut rows = self.rows.clone();
        rows.sort_unstable();
        rows[rows.len() / 2]
    }

    fn median_time(&self) -> Duration {
        let mut times = self.times.clone();
        times.sort();
        times[times.len() / 2]
    }
}

fn drag_frame(visual: &mut VisualTestContext, at: Point<Pixels>) -> (u64, Duration) {
    visual.simulate_mouse_move(at, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    let before = rows_built();
    let started = Instant::now();
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    (rows_built() - before, started.elapsed())
}

fn drag_down(browser: &Browser, cx: &mut TestAppContext, tab: &TabId, step: f32) -> DragFrames {
    let from = browser.drawn(cx, selector("tab-row", tab)).center();
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(
        from + point(px(0.), px(12.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    let mut frames = DragFrames {
        rows: Vec::new(),
        times: Vec::new(),
    };
    for i in 0..DRAG_FRAMES {
        let at = from + point(px(0.), px(12. + step * (i as f32 + 1.)));
        let (rows, time) = drag_frame(&mut visual, at);
        frames.rows.push(rows);
        frames.times.push(time);
    }
    let end = from + point(px(0.), px(12. + step * DRAG_FRAMES as f32));
    visual.simulate_mouse_move(end, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    visual.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    frames
}

fn report(n: usize, frames: &DragFrames) {
    println!(
        "DRAG\t{n}\trows_median={}\trows_max={}\tframe_us={:.0}",
        frames.median_rows(),
        frames.most_rows(),
        frames.median_time().as_secs_f64() * 1e6
    );
}

#[gpui::test]
fn a_drag_in_a_long_list_builds_only_the_rows_on_screen(cx: &mut TestAppContext) {
    let (browser, tabs) = with_tabs(cx, 800);
    let frames = drag_down(&browser, cx, &tabs[1], 4.0);
    report(800, &frames);
    assert!(
        frames.most_rows() < 120,
        "a drag frame built {} rows",
        frames.most_rows()
    );
}

#[gpui::test]
fn a_drag_builds_about_as_many_rows_at_800_tabs_as_at_100(cx: &mut TestAppContext) {
    let (small, small_tabs) = with_tabs(cx, 100);
    let few = drag_down(&small, cx, &small_tabs[1], 4.0);
    report(100, &few);
    let (large, large_tabs) = with_tabs(cx, 800);
    let many = drag_down(&large, cx, &large_tabs[1], 4.0);
    report(800, &many);
    assert!(
        many.most_rows() <= few.most_rows() + 8,
        "800 tabs built {} rows a frame, 100 tabs {}",
        many.most_rows(),
        few.most_rows()
    );
}

#[gpui::test]
fn a_dragged_row_still_lands_where_it_was_let_go_in_a_long_list(cx: &mut TestAppContext) {
    let (browser, tabs) = with_tabs(cx, 800);
    let pitch = {
        let a = browser.drawn(cx, selector("tab-row", &tabs[1]));
        let b = browser.drawn(cx, selector("tab-row", &tabs[2]));
        f32::from(b.origin.y - a.origin.y)
    };
    drag_down(&browser, cx, &tabs[1], pitch * 3.0 / DRAG_FRAMES as f32);
    let order = order(&browser);
    let at = |t: &TabId| order.iter().position(|x| x == t).expect("listed");
    assert!(at(&tabs[2]) < at(&tabs[1]), "{:?}", &order[..6]);
    assert!(at(&tabs[3]) < at(&tabs[1]), "{:?}", &order[..6]);
    assert!(at(&tabs[1]) < at(&tabs[6]), "{:?}", &order[..8]);
}

fn group_of_tabs(
    browser: &Browser,
    cx: &mut TestAppContext,
    tabs: &[TabId],
    name: &str,
) -> GroupId {
    browser.group_tabs(cx, tabs.to_vec(), name, false);
    browser.redraw(cx);
    browser.settle_rows(cx);
    browser
        .state()
        .group_of(tabs[0].as_str())
        .map(|g| g.id.clone())
        .expect("the group")
}

#[gpui::test]
fn a_row_let_go_on_the_upper_half_of_the_second_groups_header_lands_between_the_groups(
    cx: &mut TestAppContext,
) {
    let (browser, tabs) = with_tabs(cx, 6);
    group_of_tabs(&browser, cx, &tabs[1..3], "One");
    let two = group_of_tabs(&browser, cx, &tabs[3..5], "Two");
    let row = |cx: &mut TestAppContext, tab: &TabId| browser.drawn(cx, selector("tab-row", tab));
    let from = row(cx, &tabs[5]).center();
    let one_ends = row(cx, &tabs[2]).bottom();
    let two_starts = row(cx, &tabs[3]).top();
    let header = point(from.x, two_starts - (two_starts - one_ends) * 0.6);
    let window = browser.window.as_str().to_owned();
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    creep(&mut visual, from, header);
    let aimed = with_drag(&window, |s| s.aim.spot.clone());
    release(&mut visual, header);
    assert_eq!(
        aimed,
        Some(DropSpot::BeforeRow(group_row_key(&two))),
        "the upper half of Two's header aims a slot outside both groups"
    );
    let state = browser.state();
    assert!(
        state.group_of(tabs[5].as_str()).is_none(),
        "the row joined a group"
    );
    let order = order(&browser);
    let at = |t: &TabId| order.iter().position(|x| x == t).expect("listed");
    assert_eq!(at(&tabs[5]), at(&tabs[2]) + 1, "{order:?}");
    assert_eq!(at(&tabs[3]), at(&tabs[5]) + 1, "{order:?}");
}
