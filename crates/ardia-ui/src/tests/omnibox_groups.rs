use ardia_state::actions::GroupPatch;
use ardia_state::omnibox::suggest::Suggestion;
use ardia_state::{Action, GroupId, TabId};
use gpui::{TestAppContext, px, size};

use super::support::Browser;

fn group(
    browser: &Browser,
    cx: &mut TestAppContext,
    tab: &TabId,
    name: &str,
    pinned: bool,
) -> GroupId {
    browser.act(
        cx,
        Action::GroupTabs {
            tabs: vec![tab.clone()],
            name: name.into(),
            pinned,
        },
    );
    let id = browser.state().group_of(tab.as_str()).unwrap().id.clone();
    browser.update_group(
        cx,
        &id,
        GroupPatch {
            collapsed: Some(true),
            ..Default::default()
        },
    );
    id
}

fn rows(browser: &Browser, cx: &mut TestAppContext) -> Vec<String> {
    browser.view(cx, |view| {
        view.panel
            .result
            .items
            .iter()
            .map(|item| crate::omnibox::labels::suggestion_labels(item).0)
            .collect()
    })
}

#[gpui::test]
fn command_bar_opens_each_short_named_folder_by_its_parent(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    super::support::apply_settings(
        &browser,
        cx,
        ardia_state::settings::SettingsPatch::new().set("newTabOpens", "commandBar"),
    );
    let [projects, reference] = ["Projects", "Reference"].map(|parent| {
        let tab = browser.new_tab(cx, &format!("https://{parent}.test/"));
        let outer = group(&browser, cx, &tab, parent, true);
        let inner = group(&browser, cx, &tab, "API", true);
        (tab, outer, inner)
    });
    let current = browser.new_tab(cx, "https://example.org/");
    for (query, hints, pick, target) in [
        ("API", &["Projects", "Reference"][..], 0, &projects),
        ("API", &["Projects", "Reference"][..], 1, &reference),
        ("Reference API", &["Reference"][..], 0, &reference),
    ] {
        browser.activate_tab(cx, &current);
        browser.keys(cx, "cmd-t");
        browser.typed(cx, query);
        let opens = browser.view(cx, |view| {
            view.panel
                .result
                .items
                .iter()
                .enumerate()
                .filter(|(_, item)| crate::omnibox::labels::suggestion_labels(item).0 == "Open API")
                .map(|(index, item)| (index, crate::omnibox::labels::row_hint(item).unwrap()))
                .collect::<Vec<_>>()
        });
        assert_eq!(
            opens
                .iter()
                .map(|(_, hint)| hint.as_str())
                .collect::<Vec<_>>(),
            hints
        );
        for _ in 0..opens[pick].0 {
            browser.keys(cx, "down");
        }
        browser.keys(cx, "enter");
        assert_eq!(browser.active(), target.0);
        let state = browser.state();
        assert!(!state.groups[&target.1].collapsed);
        assert!(!state.groups[&target.2].collapsed);
    }
}

#[gpui::test]
fn omnibox_groups_pin_to_a_nested_folder_then_open_it_from_the_address_bar(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let member = browser.new_tab(cx, "https://example.com/");
    super::support::apply_settings(
        &browser,
        cx,
        ardia_state::settings::SettingsPatch::new().set("newTabOpens", "commandBar"),
    );
    let outer = group(&browser, cx, &member, "Projects", true);
    let inner = group(&browser, cx, &member, "Orchards", true);
    let current = browser.new_tab(cx, "https://example.org/");
    cx.simulate_window_resize(browser.handle.into(), size(px(800.), px(400.)));
    cx.run_until_parked();
    browser.keys(cx, "cmd-t");
    browser.typed(cx, "cHaRd");
    let titles = rows(&browser, cx);
    assert_eq!(titles.get(1).map(String::as_str), Some("Open Orchards"));
    assert_eq!(titles.get(2).map(String::as_str), Some("Pin to Orchards"));
    assert_eq!(
        browser
            .view(cx, |view| crate::omnibox::labels::row_hint(
                &view.panel.result.items[2]
            ))
            .as_deref(),
        Some("Projects")
    );
    browser.keys(cx, "down down up down");
    assert_eq!(browser.view(cx, |view| view.panel.selected_index()), 2);
    browser.keys(cx, "enter");
    let state = browser.state();
    for id in [&outer, &inner] {
        assert!(state.groups[id].tab_ids.contains(&current));
        assert!(!state.groups[id].collapsed);
    }
    assert!(state.in_pinned_container(current.as_str()));
    assert_eq!(browser.active(), current);
    browser.keys(cx, "cmd-l");
    browser.typed(cx, "Orchards");
    let titles = rows(&browser, cx);
    assert!(titles.iter().any(|t| t == "Open Orchards"));
    assert!(!titles.iter().any(|t| t == "Pin to Orchards"));
    browser.keys(cx, "down enter");
    assert_eq!(browser.active(), current);
}

#[gpui::test]
fn omnibox_groups_open_and_join_a_regular_group_by_name(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let member = browser.new_tab(cx, "https://example.com/");
    let id = group(&browser, cx, &member, "Orchards", false);
    let current = browser.new_tab(cx, "https://example.org/");
    browser.keys(cx, "cmd-l");
    browser.typed(cx, "orchards");
    assert!(browser.view(cx, |view| matches!(
        view.panel.result.items[0],
        Suggestion::Search { .. }
    )));
    assert_eq!(
        &rows(&browser, cx)[1..3],
        ["Open Orchards", "Add to Orchards"]
    );
    browser.keys(cx, "down enter");
    assert_eq!(browser.active(), member);
    assert!(!browser.state().groups[&id].collapsed);
    browser.activate_tab(cx, &current);
    browser.keys(cx, "cmd-l");
    browser.typed(cx, "orchards");
    browser.keys(cx, "down down enter");
    assert!(browser.state().groups[&id].tab_ids.contains(&current));
    assert!(!browser.state().in_pinned_container(current.as_str()));
}

#[gpui::test]
fn omnibox_groups_reveal_an_offscreen_header(cx: &mut TestAppContext) {
    let _clock = super::support::SteppedClock::start();
    let browser = Browser::open(cx);
    cx.simulate_window_resize(browser.handle.into(), size(px(800.), px(400.)));
    for i in 0..16 {
        browser.new_tab(cx, &format!("https://page{i}.test/"));
    }
    let member = browser.new_tab(cx, "https://example.com/");
    let id = group(&browser, cx, &member, "Orchards", false);
    browser.new_tab(cx, "https://example.org/");
    browser.settle_rows(cx);
    let profile = super::support::active_profile(&browser);
    let scroll = crate::sidebar::scroll_edge::handle(&format!("{}:{profile}", browser.window));
    let row = crate::sidebar::drag_motion::group_row_key(&id);
    let top = || crate::sidebar::list_motion::row_top(browser.window.as_str(), &row).unwrap();
    assert!(top() > f32::from(scroll.bounds().bottom()));
    browser.keys(cx, "cmd-l");
    browser.typed(cx, "orchards");
    browser.keys(cx, "down enter");
    super::support::advance_frames(&browser, cx, 3);
    browser.settle_rows(cx);
    assert!(top() < f32::from(scroll.bounds().bottom()));
}
