use std::sync::Arc;

use ardia_state::windows::WindowKind;
use ardia_state::{Action, TabId};
use gpui::TestAppContext;
use gpui::accesskit::Role;

use super::support::Browser;
use crate::mock::MockUiHost;
use crate::sidebar::tab_row::rows_built;
use crate::window::browser_window::BrowserWindowView;
use crate::{OpenWindowTarget, UiHost, bind_global_keybindings, open_browser_window};

fn titled_tabs(browser: &Browser, cx: &mut TestAppContext, count: usize) -> Vec<TabId> {
    (0..count)
        .map(|i| {
            let tab = browser.new_tab(cx, &format!("https://site{i}.test/"));
            browser.act(
                cx,
                Action::RenameTab {
                    tab: tab.clone(),
                    title: Some(format!("Row {i}")),
                },
            );
            tab
        })
        .collect()
}

fn selected_rows(browser: &Browser, cx: &mut TestAppContext) -> Vec<String> {
    let tree = browser
        .handle
        .update(cx, |_, window, _| window.a11y_tree_for_tests())
        .expect("the window is open")
        .expect("an accessibility tree");
    let mut rows: Vec<String> = tree
        .nodes
        .iter()
        .filter(|(_, data)| data.role() == Role::Button && data.is_selected() == Some(true))
        .filter_map(|(_, data)| data.label().map(str::to_owned))
        .filter(|label| label.starts_with("Row "))
        .collect();
    rows.sort();
    rows
}

#[gpui::test]
fn switching_tabs_rebuilds_only_the_rows_whose_selection_changed(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tabs = titled_tabs(&browser, cx, 20);
    browser
        .handle
        .update(cx, |_, window, _| window.activate_a11y_for_tests())
        .expect("the window is open");
    browser.activate_tab(cx, &tabs[2]);
    browser.redraw(cx);
    browser.settle_rows(cx);
    assert_eq!(selected_rows(&browser, cx), vec!["Row 2".to_owned()]);

    let before = rows_built();
    browser.activate_tab(cx, &tabs[5]);
    let switched = rows_built() - before;
    assert_eq!(
        selected_rows(&browser, cx),
        vec!["Row 5".to_owned()],
        "the new row is selected and the old one let go"
    );
    browser.settle_rows(cx);

    let before = rows_built();
    browser.redraw(cx);
    let everything = rows_built() - before;
    assert!(
        everything >= 10,
        "a full redraw rebuilds every shown row ({everything})"
    );
    assert!(
        (1..=2).contains(&switched),
        "a tab switch rebuilt {switched} rows instead of just the two that changed"
    );
}

#[gpui::test]
fn a_new_window_draws_its_panes_once(cx: &mut TestAppContext) {
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    let window = host
        .open_window(WindowKind::Main, Some("https://example.com/"))
        .expect("a window");
    let state = host.store().snapshot();
    cx.update(|cx| crate::keybindings::sync(&state, cx));
    cx.run_until_parked();
    let shared: Arc<dyn UiHost> = host;
    let handle = cx
        .update(|cx| {
            open_browser_window(
                shared,
                OpenWindowTarget {
                    window_id: window,
                    ..OpenWindowTarget::default()
                },
                cx,
            )
        })
        .expect("the window opens")
        .downcast::<BrowserWindowView>()
        .expect("a browser window");
    cx.run_until_parked();
    let counts = handle
        .update(cx, |view, _, cx| view.pane_render_counts(cx))
        .expect("the window is open");
    let sidebar_renders = counts[0].0;
    let card_renders = counts[1].0;
    assert_eq!(
        (sidebar_renders, card_renders),
        (1, 1),
        "opening a window draws the sidebar and card once, not again for appearance and the first store sync"
    );
    assert!(
        handle
            .update(cx, |view, _, _| view.report_sheet.is_none())
            .expect("the window is open"),
        "the report sheet waits until a report opens"
    );
}

#[gpui::test]
fn a_profile_switch_keeps_both_pages_section_generations(cx: &mut TestAppContext) {
    use crate::sidebar::model::shared_sections_for;

    let browser = Browser::open(cx);
    titled_tabs(&browser, cx, 3);
    let home = browser.profile();
    browser.create_profile(cx, "Work", None);
    let work = browser
        .state()
        .profile_order
        .iter()
        .find(|p| **p != home)
        .cloned()
        .expect("the work profile");
    browser.switch_profile(cx, &work);
    browser.new_tab(cx, "https://work.test/");
    browser.switch_profile(cx, &home);
    browser.new_tab(cx, "https://home.test/");
    let window = browser.window.as_str().to_owned();
    let state = browser.state();
    let shown = shared_sections_for(&state, &window, None).generation;
    let beside = shared_sections_for(&state, &window, Some(&work)).generation;

    browser.switch_profile(cx, &work);
    let state = browser.state();
    assert_eq!(
        state.window(&window).map(|w| w.profile_id.clone()),
        Some(work.clone())
    );
    assert_eq!(
        shared_sections_for(&state, &window, None).generation,
        beside,
        "the incoming page keeps the sections it was swiped in with"
    );
    assert_eq!(
        shared_sections_for(&state, &window, Some(&home)).generation,
        shown,
        "the outgoing page keeps the sections it was drawn with"
    );
}
