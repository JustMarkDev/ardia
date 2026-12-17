use ardia_engine::{BrowserEngine, EngineProfileId, EngineWindowId, NewBrowserKind, OpenTab};
use ardia_state::WindowId;
use ardia_state::windows::WindowKind;

use crate::common::Harness;

fn engine_made_window(h: &Harness, profile: EngineProfileId) -> (EngineWindowId, WindowId) {
    let made = h
        .engine
        .simulate_new_browser(Some(profile), NewBrowserKind::Normal)
        .expect("the policy gives a new normal browser a window");
    h.pump();
    let window = h
        .state()
        .window_order
        .iter()
        .find(|id| h.app.engine_window(id) == Some(made))
        .cloned()
        .expect("Ardia adopts the engine's window");
    (made, window)
}

#[test]
fn closing_targets_in_engine_made_windows_closes_those_windows_without_new_pages() {
    let h = Harness::new("engine-made-windows");
    let main = h.window();
    let opener = h.open(&main, "https://opener.example/");
    let profile = h
        .engine
        .tab_info(h.live(&opener))
        .unwrap()
        .profile
        .expect("profile");
    let pages_before = h.state().tabs.len();
    let mut made = Vec::new();
    for index in 0..3 {
        let (engine_window, window) = engine_made_window(&h, profile);
        let target = h
            .engine
            .open_tab(
                engine_window,
                OpenTab {
                    url: format!("https://target-{index}.example/"),
                    profile,
                    foreground: true,
                    container: None,
                },
            )
            .unwrap();
        h.pump();
        made.push((window, target));
    }
    assert_eq!(h.windows(WindowKind::Main).len(), 4);
    for (window, target) in &made {
        let state = h.state();
        let tabs = &state.window(window.as_str()).expect("adopted").tab_ids;
        assert_eq!(tabs.len(), 1, "the target is the window's only tab");
        assert_eq!(h.app.engine_tab(&tabs[0]), Some(*target));
    }
    for (_, target) in &made {
        h.engine.close_now(*target).unwrap();
        h.pump();
    }
    let state = h.state();
    for (window, _) in &made {
        assert!(
            state.window(window.as_str()).is_none(),
            "closing the last target of an engine-made window closes the window instead of opening a new tab in it"
        );
    }
    assert_eq!(h.windows(WindowKind::Main), vec![main]);
    assert_eq!(
        state.tabs.len(),
        pages_before,
        "no page outlives its closed target"
    );
    assert!(state.tab(opener.as_str()).is_some());
}

#[test]
fn the_engine_closing_the_last_tab_of_an_ardia_window_still_keeps_the_window() {
    let h = Harness::new("engine-closes-ardia-tab");
    let main = h.window();
    let page = h.open(&main, "https://page.example/");
    let others: Vec<_> = h
        .state()
        .tabs
        .keys()
        .filter(|tab| **tab != page)
        .cloned()
        .collect();
    h.act(ardia_state::actions::Action::CloseTabs {
        tabs: others,
        last_closes_window: false,
    });
    h.engine.close_now(h.live(&page)).unwrap();
    h.pump();
    let state = h.state();
    assert!(state.tab(page.as_str()).is_none());
    let window = state
        .window(main.as_str())
        .expect("Ardia's own window stays");
    assert_eq!(
        window.tab_ids.len(),
        1,
        "it shows a new tab in place of the page"
    );
}
