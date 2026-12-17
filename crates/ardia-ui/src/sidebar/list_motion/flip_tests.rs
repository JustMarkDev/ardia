use std::collections::HashMap;
use std::time::Duration;

use ardia_state::{Action, GroupId, TabId};
use gpui::{Bounds, Pixels, TestAppContext, point, px};

use crate::UiHost;
use crate::sidebar::paint_log::{self, Mark, Painted};
use crate::sidebar::{motion_clock, scroll_edge};
use crate::tests::support::{Browser, SteppedClock};

const FRAME: Duration = Duration::from_millis(8);
const FRAMES: usize = 24;

struct Frame {
    rows: HashMap<String, Painted>,
    highlight: Option<f32>,
}

impl std::ops::Index<&str> for Frame {
    type Output = Painted;

    fn index(&self, key: &str) -> &Painted {
        &self.rows[key]
    }
}

impl Frame {
    fn get(&self, key: &str) -> Option<&Painted> {
        self.rows.get(key)
    }
}

fn painted(browser: &Browser, cx: &mut TestAppContext) -> Frame {
    paint_log::take();
    browser.redraw(cx);
    let rows: HashMap<String, Painted> = paint_log::take()
        .into_iter()
        .filter(|row| row.mark == Mark::Row && !row.stand_in)
        .map(|row| (row.key.to_string(), row))
        .collect();
    let highlight = browser
        .bounds(cx, "sidebar-active-indicator")
        .or_else(|| rows.values().find(|row| row.active).map(|row| row.bounds))
        .map(|bounds| f32::from(bounds.origin.y));
    Frame { rows, highlight }
}

fn film(browser: &Browser, cx: &mut TestAppContext) -> Vec<Frame> {
    let mut frames = vec![painted(browser, cx)];
    for _ in 0..FRAMES {
        motion_clock::advance(FRAME);
        cx.executor().advance_clock(FRAME);
        frames.push(painted(browser, cx));
    }
    frames
}

fn steady(browser: &Browser, cx: &mut TestAppContext) -> Frame {
    browser.settle_rows(cx);
    painted(browser, cx)
}

fn origin(frame: &Frame, tab: &TabId) -> gpui::Point<f32> {
    let row = frame
        .get(tab.as_str())
        .unwrap_or_else(|| panic!("{tab} is painted"));
    point(
        f32::from(row.bounds.origin.x),
        f32::from(row.bounds.origin.y),
    )
}

fn shown(row: &Painted) -> Bounds<Pixels> {
    row.bounds.intersect(&row.clip)
}

fn travels_in_one_motion(name: &str, tab: &TabId, before: &Frame, frames: &[Frame], after: &Frame) {
    let from = origin(before, tab);
    let to = origin(after, tab);
    let path: Vec<gpui::Point<f32>> = frames.iter().map(|f| origin(f, tab)).collect();
    let first = path[0];
    assert!(
        (first.x - from.x).abs() < 0.5 && (first.y - from.y).abs() < 0.5,
        "{name}: {tab} starts where it was drawn, {from:?}, not at {first:?}"
    );
    let last = *path.last().expect("frames");
    assert!(
        (last.x - to.x).abs() < 0.5 && (last.y - to.y).abs() < 0.5,
        "{name}: {tab} rests at {to:?}, not {last:?}"
    );
    let progress = |value: f32, from: f32, to: f32| {
        if (to - from).abs() < 0.5 {
            None
        } else {
            Some((value - from) / (to - from))
        }
    };
    let mut was = (0.0_f32, 0.0_f32);
    for (n, at) in path.iter().enumerate() {
        let across = progress(at.x, from.x, to.x);
        let down = progress(at.y, from.y, to.y);
        for (axis, value, previous) in [("x", across, was.0), ("y", down, was.1)] {
            if let Some(value) = value {
                assert!(
                    (-0.01..=1.01).contains(&value) && value >= previous - 0.01,
                    "{name}: {tab} moves on {axis} toward its place without overshoot, frame {n} at {value:.3} after {previous:.3}: {path:?}"
                );
                assert!(
                    value - previous <= 0.35,
                    "{name}: {tab} steps {:.0}% of its {axis} travel in frame {n}: {path:?}",
                    (value - previous) * 100.0
                );
            }
        }
        if let (Some(across), Some(down)) = (across, down) {
            let shorter = (to.x - from.x).abs().min((to.y - from.y).abs());
            assert!(
                (across - down).abs() * shorter < 1.0,
                "{name}: {tab} moves across and down on one eased value, frame {n}: {across:.3} vs {down:.3}"
            );
        }
        was = (across.unwrap_or(was.0), down.unwrap_or(was.1));
    }
}

fn tabs(browser: &Browser, cx: &mut TestAppContext, count: usize) -> Vec<TabId> {
    let tabs: Vec<TabId> = (0..count)
        .map(|i| browser.new_tab(cx, &format!("https://row{i}.test/")))
        .collect();
    browser.activate_tab(cx, &tabs[count - 1]);
    tabs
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
    browser
        .state()
        .groups
        .values()
        .find(|g| g.name == name)
        .map(|g| g.id.clone())
        .expect("the group")
}

#[gpui::test]
fn rows_grouped_and_ungrouped_in_place_travel_there_on_one_eased_value(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    paint_log::record(true);
    let rows = tabs(&browser, cx, 5);
    let before = steady(&browser, cx);
    let made = group(&browser, cx, &rows[1..3], "Made");
    let frames = film(&browser, cx);
    let after = steady(&browser, cx);
    for tab in &rows[1..4] {
        travels_in_one_motion("group", tab, &before, &frames, &after);
    }
    browser.act(cx, Action::Ungroup { group: made });
    let frames = film(&browser, cx);
    let back = steady(&browser, cx);
    for tab in &rows[1..4] {
        travels_in_one_motion("ungroup", tab, &after, &frames, &back);
    }
    paint_log::record(false);
}

#[gpui::test]
fn a_row_moved_into_another_group_travels_from_where_it_was_drawn(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    paint_log::record(true);
    let rows = tabs(&browser, cx, 7);
    group(&browser, cx, &rows[0..3], "First");
    let second = group(&browser, cx, &rows[3..6], "Second");
    let before = steady(&browser, cx);
    browser.act(
        cx,
        Action::AddToGroup {
            group: second,
            tabs: vec![rows[0].clone()],
        },
    );
    let frames = film(&browser, cx);
    let after = steady(&browser, cx);
    for tab in &rows[0..6] {
        travels_in_one_motion("between groups", tab, &before, &frames, &after);
    }
    paint_log::record(false);
}

#[gpui::test]
fn move_tab_up_and_down_slide_both_swapped_rows(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    paint_log::record(true);
    let rows = tabs(&browser, cx, 5);
    browser.activate_tab(cx, &rows[2]);
    for command in ["moveTabUp", "moveTabDown"] {
        let before = steady(&browser, cx);
        browser.run(cx, command);
        let frames = film(&browser, cx);
        let after = steady(&browser, cx);
        for tab in [&rows[2], &rows[1]] {
            travels_in_one_motion(command, tab, &before, &frames, &after);
        }
    }
    paint_log::record(false);
}

#[gpui::test]
fn closing_the_last_row_at_the_bottom_glides_the_rows_above_down(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    paint_log::record(true);
    let rows = tabs(&browser, cx, 40);
    browser.settle_rows(cx);
    let profile = browser.profile();
    let handle = scroll_edge::handle(&format!("{}:{profile}", browser.window.as_str()));
    let bottom = handle.max_offset().y;
    assert!(f32::from(bottom) > 0.0, "forty tabs overflow the sidebar");
    handle.set_offset(point(px(0.), -bottom));
    let before = steady(&browser, cx);
    browser.act(
        cx,
        Action::CloseTabs {
            tabs: vec![rows[39].clone()],
            last_closes_window: false,
        },
    );
    let frames = film(&browser, cx);
    let after = steady(&browser, cx);
    for tab in &rows[35..39] {
        travels_in_one_motion("close at the bottom", tab, &before, &frames, &after);
    }
    paint_log::record(false);
}

#[gpui::test]
fn many_rows_opened_at_once_never_paint_under_the_rows_sliding_past(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    paint_log::record(true);
    let rows = tabs(&browser, cx, 4);
    let before = steady(&browser, cx);
    let had: Vec<TabId> = browser
        .state()
        .view_tabs(browser.window.as_str(), None)
        .iter()
        .map(|tab| tab.id.clone())
        .collect();
    for i in 0..6 {
        browser.host.dispatch(Action::NewTab {
            window: browser.window.clone(),
            tab: ardia_state::actions::NewTab {
                url: Some(format!("https://opened{i}.test/")),
                background: true,
                index: Some(2 + i),
                ..ardia_state::actions::NewTab::default()
            },
        });
    }
    let opened: Vec<TabId> = browser
        .state()
        .view_tabs(browser.window.as_str(), None)
        .iter()
        .map(|tab| tab.id.clone())
        .filter(|tab| !had.contains(tab))
        .collect();
    assert_eq!(opened.len(), 6, "six rows opened at once");
    cx.run_until_parked();
    let frames = film(&browser, cx);
    let after = steady(&browser, cx);
    for tab in &rows[1..] {
        travels_in_one_motion("open six", tab, &before, &frames, &after);
    }
    for (n, frame) in frames.iter().enumerate() {
        for new in &opened {
            let Some(new_row) = frame.get(new.as_str()) else {
                continue;
            };
            let new_shown = shown(new_row);
            for old in &rows {
                let old_shown = shown(&frame[old.as_str()]);
                let overlap = f32::from(new_shown.bottom().min(old_shown.bottom()))
                    - f32::from(new_shown.top().max(old_shown.top()));
                assert!(
                    overlap <= 0.5 || new_shown.size.height <= px(0.5),
                    "frame {n}: opened {new} shows {overlap} pt under {old}"
                );
            }
        }
    }
    paint_log::record(false);
}

fn highlight_top(frame: &Frame) -> f32 {
    frame.highlight.expect("the active highlight is drawn")
}

#[gpui::test]
fn the_sliding_highlight_never_dips_when_closing_the_active_row(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new().set("slidingTabHighlight", true),
    );
    paint_log::record(true);
    let rows = tabs(&browser, cx, 5);
    browser.activate_tab(cx, &rows[2]);
    let before = steady(&browser, cx);
    let from = highlight_top(&before);
    browser.keys(cx, "cmd-w");
    let mut path = Vec::new();
    for frame in film(&browser, cx) {
        path.push(highlight_top(&frame));
    }
    let after = steady(&browser, cx);
    let to = highlight_top(&after);
    let pitch = ardia_theme::layout::sidebar::row_pitch();
    let (low, high) = (from.min(to) - 1.0, from.max(to) + 1.0);
    for (n, pair) in path.windows(2).enumerate() {
        assert!(
            (pair[1] - pair[0]).abs() <= pitch * 0.35,
            "the highlight steps {} pt in frame {}: {path:?}",
            pair[1] - pair[0],
            n + 1
        );
    }
    assert!(
        path.iter().all(|top| (low..=high).contains(top)),
        "the highlight stays between {from} and {to}: {path:?}"
    );
    assert!(
        (path[0] - from).abs() < 0.5 && (path[path.len() - 1] - to).abs() < 0.5,
        "the highlight starts at {from} and rests at {to}: {path:?}"
    );
    paint_log::record(false);
}
