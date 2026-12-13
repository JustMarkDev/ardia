use std::time::Duration;

use ardia_state::splits::SplitSide;
use ardia_state::{Action, GroupId, TabId};
use gpui::{Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px};

use super::support::{Browser, id_selector as selector};
use crate::popovers::context_menu::{MenuEntry, MenuItem};
use crate::sidebar::model::{Entry, sections};

fn row(tab: &TabId) -> &'static str {
    selector("tab-row", tab.as_str())
}

fn drag_to_split(browser: &Browser, cx: &mut TestAppContext, from_tab: &TabId, onto_tab: &TabId) {
    let from = browser.bounds(cx, row(from_tab)).expect("source row");
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(from.center(), MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(
        from.center() + point(px(0.), px(12.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    let onto = browser.bounds(cx, row(onto_tab)).expect("target row");
    let target = point(onto.origin.x + onto.size.width * 0.25, onto.center().y);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    for _ in 0..2 {
        visual.simulate_mouse_move(target, MouseButton::Left, Modifiers::none());
        visual.run_until_parked();
    }
    std::thread::sleep(Duration::from_millis(
        crate::sidebar::drag::SPLIT_HOLD_MS + 40,
    ));
    let drop_at = target + point(px(1.), px(0.));
    visual.simulate_mouse_move(drop_at, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    visual.simulate_mouse_up(drop_at, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
}

fn find_group<'a>(entries: &'a [Entry], id: &GroupId) -> Option<&'a Entry> {
    entries.iter().find(|entry| match entry {
        Entry::Group { group, .. } => &group.id == id,
        _ => false,
    })
}

fn flat_items(entries: &[MenuEntry]) -> Vec<&MenuItem> {
    let mut out = Vec::new();
    for entry in entries {
        match entry {
            MenuEntry::Item(item) => {
                out.push(item);
                if let Some(alt) = &item.alternate {
                    out.push(alt);
                }
            }
            MenuEntry::Submenu(sub) => out.extend(flat_items(&sub.children)),
            MenuEntry::Separator | MenuEntry::Header(_) => {}
        }
    }
    out
}

#[gpui::test]
fn dragging_unpinned_tab_onto_sole_pinned_folder_and_unsplitting_restores_both_sections(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    browser.hold_makes(cx, "split");
    let sole = browser.new_tab(cx, "https://docs.test/");
    let loose = browser.new_tab(cx, "https://loose.test/");
    browser.act(
        cx,
        Action::GroupTabs {
            tabs: vec![sole.clone()],
            name: "Docs".into(),
            pinned: true,
        },
    );
    let folder = browser
        .state()
        .group_of(sole.as_str())
        .expect("pinned folder")
        .id
        .clone();
    browser.redraw(cx);
    browser.settle_rows(cx);

    drag_to_split(&browser, cx, &loose, &sole);
    browser.redraw(cx);
    browser.settle_rows(cx);

    let split = browser
        .state()
        .split_of(sole.as_str())
        .expect("tabs are split")
        .id
        .clone();
    browser.act(cx, Action::Unsplit { split });
    browser.redraw(cx);
    browser.settle_rows(cx);

    let state = browser.state();
    let tree = sections(&state, browser.window.as_str());
    let restored = find_group(&tree.pinned, &folder).expect("pinned folder renders in sidebar");
    assert_eq!(restored.tab_ids(), vec![sole]);
    assert!(
        tree.unpinned
            .iter()
            .any(|entry| entry.tab_ids().contains(&loose)),
        "unpinned tab returns to unpinned section"
    );
}

#[gpui::test]
fn splitting_sole_pinned_folder_onto_unpinned_converting_and_unsplitting_restores_folder(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let sole = browser.new_tab(cx, "https://docs.test/");
    let loose = browser.new_tab(cx, "https://loose.test/");
    browser.act(
        cx,
        Action::GroupTabs {
            tabs: vec![sole.clone()],
            name: "Docs".into(),
            pinned: true,
        },
    );
    let folder = browser
        .state()
        .group_of(sole.as_str())
        .expect("pinned folder")
        .id
        .clone();
    browser.act(
        cx,
        Action::DropIntoSplit {
            tab: sole.clone(),
            anchor: loose.clone(),
            side: SplitSide::Left,
        },
    );
    browser.redraw(cx);
    browser.settle_rows(cx);

    let state = browser.state();
    let entries = crate::content::toolbar_menus::split_menu(&state, &browser.window, &sole);
    let convert = flat_items(&entries)
        .into_iter()
        .find(|i| i.key.as_ref() == "convert")
        .expect("convert menu item");
    for msg in &convert.msgs {
        if let crate::msg::Msg::Store(action) = msg {
            browser.act(cx, action.clone());
        }
    }
    let separate = flat_items(&entries)
        .into_iter()
        .find(|i| i.key.as_ref() == "separate")
        .expect("separate menu item");
    for msg in &separate.msgs {
        if let crate::msg::Msg::Store(action) = msg {
            browser.act(cx, action.clone());
        }
    }
    browser.redraw(cx);
    browser.settle_rows(cx);

    let state = browser.state();
    let tree = sections(&state, browser.window.as_str());
    let restored = find_group(&tree.pinned, &folder).expect("pinned folder restored in sidebar");
    assert_eq!(restored.tab_ids(), vec![sole]);
    assert!(
        tree.unpinned
            .iter()
            .any(|entry| entry.tab_ids().contains(&loose)),
        "unpinned tab stays in unpinned section"
    );
}
