use crate::common::World;
use ardia_state::actions::{Action, PageUpdate};
use ardia_state::engines::tab_engine;
use ardia_state::model::PageEngine;
use ardia_state::settings::SettingsPatch;
use ardia_state::tabs::Tab;

fn webkit_only(w: &mut World) {
    w.act(Action::UpdateSettings {
        patch: SettingsPatch::new().set("engineMode", "webkit"),
        from_sync: false,
    });
}

fn page_moves_to(w: &mut World, tab: &ardia_state::TabId, url: &str) {
    w.act(Action::UpdatePage {
        tab: tab.clone(),
        update: PageUpdate {
            url: Some(url.into()),
            ..PageUpdate::default()
        },
    });
}

#[test]
fn asking_for_the_same_address_again_is_a_new_navigation() {
    let mut w = World::new();
    let win = w.open();
    let tab = w.open_tab(&win, "https://a.test/");
    let first = w.state.tabs[&tab].page.navigation_seq();
    w.act(Action::Navigate {
        tab: tab.clone(),
        input: "https://a.test/".into(),
    });
    let again = w.state.tabs[&tab].page.navigation_seq();
    assert!(first.is_some() && again.is_some());
    assert_ne!(first, again);
    page_moves_to(&mut w, &tab, "https://a.test/next");
    assert_eq!(
        w.state.tabs[&tab].page.navigation_seq(),
        again,
        "a page moving on by itself isn't a new request"
    );
}

#[test]
fn a_copy_of_a_chromium_page_keeps_the_address_its_source_asked_for() {
    let mut w = World::new();
    webkit_only(&mut w);
    let win = w.open();
    let tab = w.open_tab(&win, "chrome://extensions/");
    assert_eq!(tab_engine(&w.state, tab.as_str()), PageEngine::Chromium);
    let copy = w
        .act(Action::DuplicateTab {
            tab: tab.clone(),
            background: false,
        })
        .tab
        .expect("a copy");
    assert_eq!(
        w.state.tabs[&copy].page.navigation(),
        w.state.tabs[&tab].page.navigation()
    );
    page_moves_to(&mut w, &copy, "https://developer.chrome.com/docs");
    assert_eq!(
        tab_engine(&w.state, copy.as_str()),
        PageEngine::Chromium,
        "a link from the copy doesn't move it to WebKit by itself"
    );
}

#[test]
fn the_engine_a_page_made_a_tab_in_lasts_only_as_long_as_that_page() {
    let mut w = World::new();
    w.act(Action::UpdateSettings {
        patch: SettingsPatch::new().set("protectedVideoInWebKit", true),
        from_sync: false,
    });
    let win = w.open();
    let tab = w.open_tab(&win, "https://www.netflix.com/");
    w.act(Action::MarkPageMade {
        tab: tab.clone(),
        engine: Some(PageEngine::Chromium),
    });
    assert_eq!(tab_engine(&w.state, tab.as_str()), PageEngine::Chromium);
    let saved = serde_json::to_value(&*w.state.tabs[&tab]).expect("the tab saves");
    let restored: Tab = serde_json::from_value(saved).expect("the tab loads");
    assert_eq!(restored.page.made_by, None, "the mark isn't saved");
    assert_eq!(restored.engine, None);
    w.act(Action::MovePage {
        tab: tab.clone(),
        engine: PageEngine::Webkit,
    });
    assert_eq!(
        w.state.tabs[&tab].page.made_by, None,
        "a move replaces the page"
    );
}

#[test]
fn a_copy_runs_in_the_engine_its_source_page_runs_in() {
    let mut w = World::new();
    let win = w.open();
    let tab = w.open_tab(&win, "https://a.test/");
    w.act(Action::MarkPageMade {
        tab: tab.clone(),
        engine: Some(PageEngine::Webkit),
    });
    let copy = w
        .act(Action::DuplicateTab {
            tab,
            background: false,
        })
        .tab
        .expect("a copy");
    assert_eq!(tab_engine(&w.state, copy.as_str()), PageEngine::Webkit);
    assert_eq!(
        w.state.tabs[&copy].engine, None,
        "the copy saves no engine its source didn't"
    );
}
