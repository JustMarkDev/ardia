use std::time::Duration;

use ardia_state::{Action, TabId};
use gpui::{Modifiers, TestAppContext, point, px};

use super::support::{Browser, leak};
use crate::sidebar::scroll_edge;

#[gpui::test]
fn an_overflowing_tab_list_scrolls_by_wheel_and_draws_no_scroll_bar(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tabs: Vec<TabId> = (0..40)
        .map(|i| browser.new_tab(cx, &format!("https://long{i}.test/page")))
        .collect();
    browser.activate_tab(cx, &tabs[0]);
    browser.redraw(cx);
    browser.settle_rows(cx);
    browser.redraw(cx);
    let profile = browser.profile();
    let key = format!("{}:{profile}", browser.window.as_str());
    let handle = scroll_edge::handle(&key);
    assert!(
        f32::from(handle.max_offset().y) > 0.0,
        "forty tabs overflow the sidebar"
    );
    let list = browser.drawn(cx, "sidebar-list");
    let mut visual = browser.visual(cx);
    visual.simulate_event(gpui::ScrollEvent {
        position: list.center(),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-120.))),
        ..Default::default()
    });
    visual.run_until_parked();
    browser.redraw(cx);
    assert!(
        -f32::from(handle.offset().y) > 0.0,
        "the wheel scrolls the list"
    );
    for part in ["strip", "thumb"] {
        let selector = leak(format!("scroll-bar-{part}:sidebar-scroller:{key}"));
        assert!(
            browser.bounds(cx, selector).is_none(),
            "the sidebar draws no scroll bar {part}"
        );
    }
}

#[gpui::test]
fn a_folder_panel_follows_the_live_window_and_scrolls_its_members_by_wheel(
    cx: &mut TestAppContext,
) {
    use crate::sidebar::folders;
    use ardia_state::model::{TabPin, TileFolder};

    let browser = Browser::open(cx);
    let active = browser.active();
    let tabs: Vec<TabId> = (0..30)
        .map(|i| browser.new_tab(cx, &format!("https://folder{i}.test/")))
        .collect();
    let last_member = leak(format!(
        "folder-member:{}",
        tabs.last().expect("a member").as_str()
    ));
    browser.act(
        cx,
        Action::PinTabs {
            tabs,
            pin: Some(TabPin::Tile {
                folder: Some(TileFolder {
                    id: "resize-folder".into(),
                    name: "Resize folder".into(),
                    renamed_at: None,
                }),
            }),
        },
    );
    for i in 0..40 {
        browser.new_tab(cx, &format!("https://behind{i}.test/"));
    }
    browser.activate_tab(cx, &active);
    cx.simulate_window_resize(browser.handle.into(), gpui::size(px(1000.0), px(600.0)));
    cx.run_until_parked();
    folders::toggle_folder_panel(
        browser.window.clone(),
        "resize-folder".into(),
        Some(active.clone()),
    );
    browser.redraw(cx);
    let before = browser.drawn(cx, "folder-panel-members");
    let handle = scroll_edge::handle(&folders::panel_scroll_key(&browser.window));
    let room_before = f32::from(handle.max_offset().y);
    let profile = browser.profile();
    let sidebar = scroll_edge::handle(&format!("{}:{profile}", browser.window.as_str()));
    browser.update(cx, |_, window, _| {
        window.resize(gpui::size(px(1000.0), px(460.0)));
        assert_eq!(window.bounds().size.height, px(460.0));
        assert_eq!(window.viewport_size().height, px(600.0));
    });
    browser.redraw(cx);
    assert_eq!(
        browser.view(cx, |view| view.layout.expect("the saved layout").height),
        600.0
    );
    for reopened in [false, true] {
        if reopened {
            folders::close_folder_panel();
            browser.redraw(cx);
            folders::toggle_folder_panel(
                browser.window.clone(),
                "resize-folder".into(),
                Some(active.clone()),
            );
            browser.redraw(cx);
            assert_eq!(
                f32::from(handle.offset().y),
                0.0,
                "a reopened folder panel starts at the top"
            );
        }
        let list = browser.drawn(cx, "folder-panel-members");
        assert!(
            f32::from(list.bottom()) <= 460.0 - folders::PANEL_GAP,
            "the folder list stays inside the live window (reopened={reopened}): {list:?}"
        );
        assert!(list.size.height < before.size.height);
        assert!(f32::from(handle.max_offset().y) > room_before);
        if !reopened {
            let hidden = browser.drawn(cx, last_member);
            assert!(
                hidden.top() >= list.bottom(),
                "the last member starts below the shortened list: {hidden:?} {list:?}"
            );
            assert!(
                sidebar.max_offset().y > px(0.),
                "the sidebar's tab list behind the panel overflows"
            );
            let sidebar_before = sidebar.offset().y;
            let mut visual = browser.visual(cx);
            visual.simulate_mouse_move(list.center(), None, Modifiers::none());
            visual.run_until_parked();
            visual.simulate_event(gpui::ScrollEvent {
                position: list.center(),
                delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-4000.))),
                ..Default::default()
            });
            visual.run_until_parked();
            browser.redraw(cx);
            let shown = browser.drawn(cx, last_member);
            assert!(
                shown.top() >= list.top() - px(0.5) && shown.bottom() <= list.bottom() + px(0.5),
                "the wheel scrolls the panel to its last member: {shown:?} in {list:?}"
            );
            assert!(f32::from(handle.offset().y) < 0.0);
            assert_eq!(
                sidebar.offset().y,
                sidebar_before,
                "the wheel scrolls the panel, not the sidebar behind it"
            );
        }
    }
    browser.update(cx, |_, window, _| {
        window.resize(gpui::size(px(1000.0), px(600.0)));
    });
    browser.redraw(cx);
    let expanded = browser.drawn(cx, "folder-panel-members");
    assert!((f32::from(expanded.size.height - before.size.height)).abs() < 0.5);
    folders::close_folder_panel();
}

fn open_collapsed_group_panel(
    cx: &mut TestAppContext,
    count: usize,
    scale: f64,
    window_size: Option<(f32, f32)>,
) -> (Browser, ardia_state::GroupId, Vec<TabId>) {
    use ardia_state::GroupPatch;
    use ardia_state::settings::SettingsPatch;

    let browser = Browser::open(cx);
    if (scale - 1.0).abs() > f64::EPSILON {
        browser.patch(
            cx,
            SettingsPatch::new().set("interfaceScale", serde_json::json!(scale)),
        );
    }
    if let Some((w, h)) = window_size {
        cx.simulate_window_resize(browser.handle.into(), gpui::size(px(w), px(h)));
        cx.run_until_parked();
    }
    let tabs: Vec<TabId> = (0..count)
        .map(|i| browser.new_tab(cx, &format!("https://group-tab-{i}.test/")))
        .collect();
    browser.act(
        cx,
        Action::CreateGroup {
            tabs,
            name: "Many".into(),
        },
    );
    let group = browser
        .state()
        .groups
        .keys()
        .next()
        .cloned()
        .expect("a group");
    let other = browser.new_tab(cx, "https://outside.test/");
    browser.activate_tab(cx, &other);
    browser.update_group(
        cx,
        &group,
        GroupPatch {
            collapsed: Some(true),
            ..GroupPatch::default()
        },
    );
    let mut visual = browser.visual(cx);
    std::thread::sleep(Duration::from_millis(
        crate::sidebar::list_motion::SLIDE_MS + 60,
    ));
    visual.update(|window, _| window.refresh());
    visual.run_until_parked();
    let header = browser.drawn(cx, "group-header");
    visual.simulate_mouse_move(header.center(), None, Modifiers::none());
    visual.executor().advance_clock(Duration::from_millis(
        ardia_theme::motion::HOVER_CARD_DELAY_MS + 100,
    ));
    visual.run_until_parked();
    assert!(
        visual.debug_bounds("group-panel").is_some(),
        "the group panel opened"
    );
    let ordered = crate::sidebar::group_list::panel::panel_rows(&browser.state(), group.as_str())
        .into_iter()
        .map(|row| row.id)
        .collect();
    (browser, group, ordered)
}

struct ScaleReset;

impl Drop for ScaleReset {
    fn drop(&mut self) {
        crate::scale::set(1.0);
    }
}

#[gpui::test]
fn group_panel_at_150_percent_scale_in_400pt_window_reaches_the_last_row(cx: &mut TestAppContext) {
    use ardia_state::settings::SettingsPatch;

    let _reset = ScaleReset;
    let (browser, _, ordered) = open_collapsed_group_panel(cx, 7, 1.5, Some((1000.0, 400.0)));
    let mut visual = browser.visual(cx);
    let panel = visual
        .debug_bounds("group-panel")
        .expect("the scaled group panel");
    let list = visual
        .debug_bounds("group-panel-list")
        .expect("the scaled group list");
    assert!(
        f32::from(panel.top()) >= 0.0 && f32::from(panel.bottom()) <= 400.0 + 0.5,
        "the 150%-scaled group panel fits within a 400pt window: {panel:?}"
    );
    assert!(
        f32::from(list.bottom()) <= 400.0 + 0.5,
        "the group list fits within the 400pt window: {list:?}"
    );
    visual.simulate_mouse_move(list.center(), None, Modifiers::none());
    visual.run_until_parked();
    visual.simulate_event(gpui::ScrollEvent {
        position: list.center(),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-2000.))),
        ..Default::default()
    });
    visual.run_until_parked();
    let last_selector = leak(format!(
        "group-panel-row:{}",
        ordered.last().expect("last row")
    ));
    let last = visual
        .debug_bounds(last_selector)
        .expect("the last row has layout bounds");
    browser.patch(
        cx,
        SettingsPatch::new().set("interfaceScale", serde_json::json!(1.0)),
    );
    assert!(
        f32::from(last.top()) >= f32::from(list.top()) - 0.5
            && f32::from(last.bottom()) <= f32::from(list.bottom()) + 0.5,
        "scrolling to the end exposes the entire last row inside the list viewport: {last:?} in {list:?}"
    );
    assert!(
        f32::from(last.bottom()) <= 400.0 + 0.5,
        "the last row sits inside the 400pt window: {last:?}"
    );
}

#[gpui::test]
fn scrolling_down_and_back_leaves_new_tab_in_a_list_that_barely_overflows(cx: &mut TestAppContext) {
    use ardia_state::model::TabPin;

    let browser = Browser::open(cx);
    let tile = browser.new_tab(cx, "https://tile.test/");
    browser.pin_tabs(cx, vec![tile], Some(TabPin::Tile { folder: None }));
    for i in 0..8 {
        browser.new_tab(cx, &format!("https://barely{i}.test/"));
    }
    let profile = browser.profile();
    let handle = scroll_edge::handle(&format!("{}:{profile}", browser.window.as_str()));
    let resize = |cx: &mut TestAppContext, height: f32| {
        cx.simulate_window_resize(browser.handle.into(), gpui::size(px(1000.0), px(height)));
        cx.run_until_parked();
        browser.redraw(cx);
        browser.settle_rows(cx);
        browser.redraw(cx);
    };
    let height = 900.0;
    resize(cx, height);
    let list = browser.drawn(cx, "sidebar-list");
    let rows = handle.bounds_for_item(0).expect("the rows");
    let spare = f32::from(list.bottom() - rows.bottom());
    resize(cx, height - spare + 18.0);
    let overflow = f32::from(handle.max_offset().y);
    assert!(
        overflow > 0.0 && overflow <= 12.0,
        "the list barely overflows, by {overflow}"
    );
    let undocked = browser.drawn(cx, "sidebar-list");
    for delta in [-50.0, 50.0] {
        let mut visual = browser.visual(cx);
        visual.simulate_event(gpui::ScrollEvent {
            position: undocked.center(),
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(delta))),
            ..Default::default()
        });
        visual.run_until_parked();
        browser.redraw(cx);
        browser.redraw(cx);
    }
    let after = browser.drawn(cx, "sidebar-list");
    assert_eq!(after.size.height, undocked.size.height, "New Tab docked");
}
