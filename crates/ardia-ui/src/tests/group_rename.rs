use ardia_state::{Action, GroupId, TabId};
use gpui::{Bounds, Modifiers, MouseButton, Pixels, TestAppContext, VisualTestContext, point, px};

use super::support::{Browser, tab_row};
use crate::host::NativeMenuItem;
use crate::mock::HostCall;
use crate::msg::RenameTarget;

fn group(
    browser: &Browser,
    cx: &mut TestAppContext,
    tabs: &[&TabId],
    name: &str,
    pinned: bool,
) -> GroupId {
    browser.act(
        cx,
        Action::GroupTabs {
            tabs: tabs.iter().map(|t| (*t).clone()).collect(),
            name: name.into(),
            pinned,
        },
    );
    browser.redraw(cx);
    browser.settle_rows(cx);
    browser
        .state()
        .groups
        .values()
        .find(|g| g.name == name)
        .map(|g| g.id.clone())
        .expect("the group")
}

fn header_over(browser: &Browser, cx: &mut TestAppContext, first: &TabId) -> Bounds<Pixels> {
    let row = tab_row(browser, cx, first);
    let height = px(ardia_theme::layout::sidebar::row_height());
    Bounds::new(
        point(row.origin.x, row.origin.y - height),
        gpui::size(row.size.width, height),
    )
}

fn right_click_rename(browser: &Browser, cx: &mut TestAppContext, header: Bounds<Pixels>) {
    browser.host.set_menu_pick(Some(Some("rename".into())));
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(header.center(), MouseButton::Right, Modifiers::none());
    visual.simulate_mouse_up(header.center(), MouseButton::Right, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
    assert!(
        shown_menu(browser)
            .iter()
            .any(|item| item.id == "rename" && item.title == "Rename…"),
        "Rename is on the group menu itself"
    );
}

fn shown_menu(browser: &Browser) -> Vec<NativeMenuItem> {
    browser
        .host
        .calls()
        .into_iter()
        .find_map(|call| match call {
            HostCall::ShowMenu(items) => Some(items),
            _ => None,
        })
        .expect("a native group menu")
}

fn renaming(browser: &Browser, cx: &mut TestAppContext) -> Option<RenameTarget> {
    browser.view(cx, |view| view.ui.rename.clone())
}

fn name(browser: &Browser, group: &GroupId) -> String {
    browser
        .state()
        .group(group.as_str())
        .map(|g| g.name.clone())
        .expect("the group")
}

fn rename_in_place(browser: &Browser, cx: &mut TestAppContext, group: &GroupId, to: &str) {
    assert_eq!(
        renaming(browser, cx),
        Some(RenameTarget::Group(group.clone())),
        "Rename opens the field on the group's row"
    );
    assert!(
        browser.bounds(cx, "rename-input").is_some(),
        "the field is drawn in the sidebar"
    );
    browser.typed(cx, to);
    browser.keys(cx, "enter");
    assert_eq!(renaming(browser, cx), None);
    assert_eq!(name(browser, group), to);
}

#[gpui::test]
fn the_group_menu_renames_the_group_in_place(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let a = browser.new_tab(cx, "https://a.example/");
    let trip = group(&browser, cx, &[&a], "Trip", false);
    let header = header_over(&browser, cx, &a);
    right_click_rename(&browser, cx, header);
    let menu = shown_menu(&browser);
    let customize = menu
        .iter()
        .find(|item| item.title == "Customize")
        .expect("Customize stays");
    assert!(
        customize
            .children
            .iter()
            .all(|item| item.title != "Rename…"),
        "Rename moved out of Customize"
    );
    assert!(customize.children.iter().any(|item| item.title == "Color"));
    rename_in_place(&browser, cx, &trip, "Holiday");
}

#[gpui::test]
fn a_pinned_group_renames_in_place_from_its_menu(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let a = browser.new_tab(cx, "https://a.example/");
    let docs = group(&browser, cx, &[&a], "Docs", true);
    assert!(browser.state().group(docs.as_str()).unwrap().pinned);
    let header = header_over(&browser, cx, &a);
    right_click_rename(&browser, cx, header);
    rename_in_place(&browser, cx, &docs, "Reading");
}

#[gpui::test]
fn a_nested_group_renames_in_place_and_leaves_its_parent(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let t: Vec<TabId> = (0..3)
        .map(|i| browser.new_tab(cx, &format!("https://n{i}.test/")))
        .collect();
    browser.settle_rows(cx);
    let work = group(&browser, cx, &[&t[0], &t[1], &t[2]], "Work", false);
    let inner = group(&browser, cx, &[&t[0], &t[1]], "Inner", false);
    assert_eq!(
        browser.state().group(inner.as_str()).unwrap().parent_id,
        Some(work.clone())
    );
    let header = header_over(&browser, cx, &t[0]);
    right_click_rename(&browser, cx, header);
    rename_in_place(&browser, cx, &inner, "Drafts");
    assert_eq!(name(&browser, &work), "Work");
}

#[gpui::test]
fn escape_keeps_the_group_name(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let a = browser.new_tab(cx, "https://a.example/");
    let trip = group(&browser, cx, &[&a], "Trip", false);
    let header = header_over(&browser, cx, &a);
    right_click_rename(&browser, cx, header);
    assert_eq!(
        renaming(&browser, cx),
        Some(RenameTarget::Group(trip.clone()))
    );
    browser.typed(cx, "Holiday");
    browser.keys(cx, "escape");
    assert_eq!(renaming(&browser, cx), None);
    assert_eq!(name(&browser, &trip), "Trip");
}

#[gpui::test]
fn the_in_app_group_menu_renames_a_two_tab_group(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let a = browser.new_tab(cx, "https://a.example/");
    let b = browser.new_tab(cx, "https://b.example/");
    browser.settle_rows(cx);
    let trip = group(&browser, cx, &[&a, &b], "Trip", false);
    let header = header_over(&browser, cx, &a);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(header.center(), MouseButton::Right, Modifiers::none());
    visual.simulate_mouse_up(header.center(), MouseButton::Right, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
    browser.click(cx, "menu-rename");
    browser.redraw(cx);
    rename_in_place(&browser, cx, &trip, "Holiday");
}

#[gpui::test]
fn new_group_from_the_selection_menu_opens_its_rename(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let a = browser.new_tab(cx, "https://a.example/");
    let b = browser.new_tab(cx, "https://b.example/");
    browser.settle_rows(cx);
    browser.act(
        cx,
        Action::SelectTabs {
            window: browser.window.clone(),
            tabs: vec![a.clone(), b.clone()],
        },
    );
    browser.redraw(cx);
    let row = tab_row(&browser, cx, &b);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(row.center(), MouseButton::Right, Modifiers::none());
    visual.simulate_mouse_up(row.center(), MouseButton::Right, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
    browser.click(cx, "menu-newGroup");
    browser.redraw(cx);
    let made = browser
        .state()
        .groups
        .values()
        .find(|g| g.tab_ids.contains(&a) && g.tab_ids.contains(&b))
        .map(|g| g.id.clone())
        .expect("the new group");
    rename_in_place(&browser, cx, &made, "Trip");
}

#[gpui::test]
fn new_group_from_a_tab_menu_groups_that_tab_and_opens_its_rename(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let a = browser.new_tab(cx, "https://a.example/");
    let b = browser.new_tab(cx, "https://b.example/");
    browser.settle_rows(cx);
    assert_eq!(browser.active(), b);
    let row = tab_row(&browser, cx, &a);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(row.center(), MouseButton::Right, Modifiers::none());
    visual.simulate_mouse_up(row.center(), MouseButton::Right, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
    browser.click(cx, "menu-moveTo");
    browser.redraw(cx);
    browser.click(cx, "menu-newGroup");
    browser.redraw(cx);
    let made = browser
        .state()
        .groups
        .values()
        .find(|g| g.tab_ids.contains(&a))
        .map(|g| g.id.clone())
        .expect("the new group");
    assert!(
        !browser
            .state()
            .group(made.as_str())
            .unwrap()
            .tab_ids
            .contains(&b)
    );
    rename_in_place(&browser, cx, &made, "Reading");
}

#[gpui::test]
fn new_group_from_a_menu_whose_tab_closed_groups_nothing(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let a = browser.new_tab(cx, "https://a.example/");
    let b = browser.new_tab(cx, "https://b.example/");
    browser.settle_rows(cx);
    assert_eq!(browser.active(), b);
    let groups = browser.state().groups.len();
    browser.host.hold_menus();
    let row = tab_row(&browser, cx, &a);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(row.center(), MouseButton::Right, Modifiers::none());
    visual.simulate_mouse_up(row.center(), MouseButton::Right, Modifiers::none());
    visual.run_until_parked();
    browser.act(
        cx,
        Action::CloseTabs {
            tabs: vec![a.clone()],
            last_closes_window: false,
        },
    );
    assert!(browser.host.resolve_menu(Some("newGroup".into())));
    cx.run_until_parked();
    browser.redraw(cx);
    assert_eq!(browser.state().groups.len(), groups);
    assert_eq!(renaming(&browser, cx), None);
}

struct DrawnAsLinux;

impl Drop for DrawnAsLinux {
    fn drop(&mut self) {
        crate::window::caption_buttons::draw_as(None);
    }
}

#[gpui::test]
fn the_in_app_menu_renames_a_pinned_group_in_a_peeking_auto_hidden_sidebar(
    cx: &mut TestAppContext,
) {
    crate::window::caption_buttons::draw_as(Some(ardia_state::shortcuts::Platform::Linux));
    let _linux = DrawnAsLinux;
    let browser = Browser::open(cx);
    let a = browser.new_tab(cx, "https://a.example/");
    let b = browser.new_tab(cx, "https://b.example/");
    browser.settle_rows(cx);
    let trip = group(&browser, cx, &[&a, &b], "Trip", true);
    browser.keys(cx, "cmd-s");
    browser
        .handle
        .update(cx, |view, _, _| view.dock.snap(0.0))
        .expect("open");
    browser.redraw(cx);
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.handle(crate::msg::Msg::EdgeHover(false), window, cx);
            view.handle(crate::msg::Msg::EdgeHover(true), window, cx);
            view.peek.snap(1.0);
        })
        .expect("open");
    browser.redraw(cx);
    assert!(!browser.state().sidebar_shown(browser.window.as_str()));
    assert!(super::support::peeking(&browser));
    let header = header_over(&browser, cx, &a);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(header.center(), MouseButton::Right, Modifiers::none());
    visual.simulate_mouse_up(header.center(), MouseButton::Right, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
    browser.click(cx, "menu-rename");
    browser.redraw(cx);
    rename_in_place(&browser, cx, &trip, "Holiday");
}
