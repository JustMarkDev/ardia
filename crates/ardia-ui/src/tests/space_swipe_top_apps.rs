use std::time::Duration;

use ardia_state::model::TabPin;
use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, ProfileId, TabId};
use gpui::TestAppContext;

use super::support::{Browser, row_selector};
use crate::sidebar::motion_clock;

#[derive(Clone, Copy, Debug)]
struct Space {
    top_apps: usize,
    pinned_rows: usize,
}

struct Spaces {
    browser: Browser,
    home: ProfileId,
    work: ProfileId,
    home_rows: Vec<TabId>,
    work_rows: Vec<TabId>,
}

impl Spaces {
    fn rows(&self) -> impl Iterator<Item = &TabId> {
        self.home_rows.iter().chain(&self.work_rows)
    }
}

fn fill(browser: &Browser, cx: &mut TestAppContext, name: &str, space: Space) -> Vec<TabId> {
    let mut rows = Vec::new();
    for i in 0..space.top_apps {
        let tab = browser.new_tab(cx, &format!("https://{name}-app-{i}.test/"));
        browser.act(
            cx,
            Action::SetPin {
                tab,
                pin: Some(TabPin::TILE),
            },
        );
    }
    for i in 0..space.pinned_rows {
        let tab = browser.new_tab(cx, &format!("https://{name}-pin-{i}.test/"));
        browser.set_pin(cx, &tab, Some(TabPin::Row));
        rows.push(tab);
    }
    rows.push(browser.new_tab(cx, &format!("https://{name}-row.test/")));
    browser.activate_tab(cx, &rows[0]);
    rows
}

fn switch(browser: &Browser, cx: &mut TestAppContext, profile: &ProfileId) {
    browser.switch_profile(cx, profile);
}

fn spaces(
    cx: &mut TestAppContext,
    look: &[(&str, serde_json::Value)],
    home: Space,
    work: Space,
) -> Spaces {
    let browser = Browser::open(cx);
    let patch = look
        .iter()
        .fold(SettingsPatch::new(), |patch, (key, value)| {
            patch.set(key, value.clone())
        });
    browser.act(
        cx,
        Action::UpdateSettings {
            patch,
            from_sync: false,
        },
    );
    let home_id = browser.profile();
    let home_rows = fill(&browser, cx, "home", home);
    browser.create_profile(cx, "Work", Some(ardia_theme::ProfileColor::Green));
    let work_id = browser
        .state()
        .profile_order
        .iter()
        .find(|p| **p != home_id)
        .cloned()
        .expect("the work space");
    switch(&browser, cx, &work_id);
    let work_rows = fill(&browser, cx, "work", work);
    switch(&browser, cx, &home_id);
    motion_clock::step_by_hand();
    browser.redraw(cx);
    browser.settle_rows(cx);
    Spaces {
        browser,
        home: home_id,
        work: work_id,
        home_rows,
        work_rows,
    }
}

struct Checked {
    compared: Vec<TabId>,
    misplaced: Vec<String>,
}

fn check_rows(s: &Spaces, cx: &mut TestAppContext, frame: &str) -> Checked {
    let window = s.browser.window.as_str().to_owned();
    let mut checked = Checked {
        compared: Vec::new(),
        misplaced: Vec::new(),
    };
    let recorded: Vec<(TabId, f32)> = s
        .rows()
        .filter_map(|tab| {
            crate::sidebar::list_motion::row_top(&window, tab).map(|top| (tab.clone(), top))
        })
        .collect();
    for (tab, recorded) in recorded {
        let Some(drawn) = s.browser.bounds(cx, row_selector(&tab)) else {
            continue;
        };
        let drawn = f32::from(drawn.origin.y);
        checked.compared.push(tab.clone());
        if (recorded - drawn).abs() > 0.5 {
            checked.misplaced.push(format!(
                "{frame}: {tab:?} recorded at y={recorded:.1} but drawn at y={drawn:.1}"
            ));
        }
    }
    checked
}

fn paging(s: &Spaces) -> bool {
    crate::sidebar::pager::paging(s.browser.window.as_str())
}

fn unchecked_spaces(s: &Spaces, leg: &str, compared: &[TabId]) -> Vec<String> {
    [("home", &s.home_rows), ("work", &s.work_rows)]
        .into_iter()
        .filter(|(_, rows)| !compared.contains(&rows[0]))
        .map(|(space, rows)| {
            format!(
                "{leg}: the {space} space's selected row {:?} was never compared while the pager slid, so its rows and the pill went unchecked",
                rows[0]
            )
        })
        .collect()
}

fn film(
    cx: &mut TestAppContext,
    look: &[(&str, serde_json::Value)],
    home: Space,
    work: Space,
) -> Vec<String> {
    let s = spaces(cx, look, home, work);
    let case = format!("{look:?} {home:?} -> {work:?}");
    let pill = |s: &Spaces, cx: &mut TestAppContext, frame: &str| {
        s.browser.bounds(cx, "selected-row-pill").map(|bounds| {
            format!(
                "{case} {frame}: the selected-row pill shows at {bounds:?} with every row on screen"
            )
        })
    };
    let mut wrong: Vec<String> = pill(&s, cx, "at rest").into_iter().collect();
    for (leg, target) in [("to work", s.work.clone()), ("back home", s.home.clone())] {
        switch(&s.browser, cx, &target);
        let mut compared_while_paging = Vec::new();
        for f in 0..=36 {
            if f > 0 {
                motion_clock::advance(Duration::from_millis(16));
                s.browser.redraw(cx);
            }
            let frame = format!("{leg} frame {f}");
            let checked = check_rows(&s, cx, &frame);
            if paging(&s) {
                compared_while_paging.extend(checked.compared);
            }
            wrong.extend(checked.misplaced.into_iter().map(|m| format!("{case} {m}")));
            wrong.extend(pill(&s, cx, &frame));
        }
        wrong.extend(
            unchecked_spaces(&s, leg, &compared_while_paging)
                .into_iter()
                .map(|m| format!("{case} {m}")),
        );
    }
    motion_clock::run_freely();
    wrong
}

const LOOKS: &[&[(&str, &str)]] = &[
    &[("addressBar", "sidebar")],
    &[("addressBar", "toolbar")],
    &[("addressBar", "sidebar"), ("appearance", "dark")],
    &[("addressBar", "sidebar"), ("interfaceStyle", "glass")],
    &[("addressBar", "sidebar"), ("sidebarSide", "right")],
    &[("addressBar", "sidebar"), ("minimalismMode", "true")],
];

fn look(pairs: &[(&'static str, &'static str)]) -> Vec<(&'static str, serde_json::Value)> {
    pairs
        .iter()
        .map(|(key, value)| {
            let value = match *value {
                "true" => serde_json::Value::Bool(true),
                text => serde_json::Value::from(text),
            };
            (*key, value)
        })
        .collect()
}

fn assert_clean(wrong: Vec<String>) {
    assert!(
        wrong.is_empty(),
        "a space switch misplaced sidebar rows or left them unchecked:\n{}",
        wrong.join("\n")
    );
}

#[gpui::test]
fn a_space_switch_from_two_top_apps_to_none_keeps_every_row_where_it_is_drawn(
    cx: &mut TestAppContext,
) {
    let mut wrong = Vec::new();
    for pairs in LOOKS {
        wrong.extend(film(
            cx,
            &look(pairs),
            Space {
                top_apps: 2,
                pinned_rows: 0,
            },
            Space {
                top_apps: 0,
                pinned_rows: 0,
            },
        ));
    }
    assert_clean(wrong);
}

#[gpui::test]
fn a_space_switch_between_top_app_counts_and_pinned_rows_keeps_every_row_where_it_is_drawn(
    cx: &mut TestAppContext,
) {
    let look = look(LOOKS[0]);
    let mut wrong = Vec::new();
    for (home, work) in [
        ((0, 2), (2, 0)),
        ((4, 0), (1, 2)),
        ((1, 2), (4, 0)),
        ((2, 2), (0, 0)),
    ] {
        wrong.extend(film(
            cx,
            &look,
            Space {
                top_apps: home.0,
                pinned_rows: home.1,
            },
            Space {
                top_apps: work.0,
                pinned_rows: work.1,
            },
        ));
    }
    assert_clean(wrong);
}
