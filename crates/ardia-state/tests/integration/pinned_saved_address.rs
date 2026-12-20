use crate::common::World;
use ardia_state::BrowserState;
use ardia_state::actions::{Action, PageUpdate};
use ardia_state::ids::TabId;
use ardia_state::model::TabPin;
use ardia_state::saved_layout::SavedLayout;
use ardia_state::tabs::is_blank_address;
use serde_json::Value;
use std::sync::Arc;

const HOME: &str = "https://chat.example/channels/@me";
const PAGE: &str = "https://chat.example/channels/42";

fn saved_row(session: &Value, tab: &TabId) -> Value {
    let rows = &session["tabs"];
    let found = match rows {
        Value::Object(rows) => rows.get(tab.as_str()).cloned(),
        Value::Array(rows) => rows.iter().find(|row| row["id"] == tab.as_str()).cloned(),
        _ => None,
    };
    found.unwrap_or_else(|| panic!("tab {tab} was not saved"))
}

fn saved_urls(state: &BrowserState, tab: &TabId) -> Vec<(&'static str, String)> {
    let listed = &state.tabs[tab];
    let streamed: Value = serde_json::from_str(&state.session_json()).unwrap();
    let layout = SavedLayout::of(state, &listed.window_id, None).unwrap();
    let laid_out = layout
        .tabs
        .iter()
        .find(|t| t.id.as_ref() == Some(tab))
        .map(|t| t.url.clone())
        .unwrap();
    vec![
        (
            "session.json",
            saved_row(&streamed, tab)["url"]
                .as_str()
                .unwrap()
                .to_owned(),
        ),
        (
            "session value",
            saved_row(&state.to_session_value(), tab)["url"]
                .as_str()
                .unwrap()
                .to_owned(),
        ),
        ("closed or parked snapshot", listed.snapshot().url),
        ("saved layout", laid_out),
    ]
}

fn edit(state: &mut BrowserState, tab: &TabId, change: impl FnOnce(&mut ardia_state::tabs::Tab)) {
    let tabs = Arc::make_mut(&mut state.tabs);
    change(Arc::make_mut(tabs.get_mut(tab).unwrap()));
}

#[test]
fn a_pinned_tab_whose_first_page_never_commits_is_saved_at_its_home() {
    let mut w = World::new();
    let win = w.open();
    let tab = w.open_tab(&win, HOME);
    w.set_pin(&tab, Some(TabPin::TILE));
    w.act(Action::UpdatePage {
        tab: tab.clone(),
        update: PageUpdate {
            url: Some(String::new()),
            loading: Some(true),
            ..PageUpdate::default()
        },
    });
    assert_eq!(
        w.state.tabs[&tab].url, "",
        "the live address follows the engine"
    );
    for (path, url) in saved_urls(&w.state, &tab) {
        assert_eq!(
            url, HOME,
            "{path} saved the pending pinned tab without its home"
        );
    }
}

#[test]
fn every_save_path_keeps_a_pinned_home_over_a_blank_address_and_nothing_else() {
    let pins = [None, Some(TabPin::TILE), Some(TabPin::Row)];
    let urls = ["", "about:blank", PAGE];
    let homes = [None, Some(""), Some("about:blank"), Some(HOME)];
    let mut walked = 0;
    for pin in &pins {
        for url in urls {
            for home in homes {
                let mut w = World::new();
                let win = w.open();
                let tab = w.open_tab(&win, PAGE);
                edit(&mut w.state, &tab, |t| {
                    t.pin = pin.clone();
                    t.url = url.to_owned();
                    t.pinned_url = home.map(str::to_owned);
                });
                let repairs = pin.is_some() && is_blank_address(url) && home == Some(HOME);
                let expected = if repairs { HOME } else { url };
                let case = format!("pin {pin:?} url {url:?} home {home:?}");
                for (path, saved) in saved_urls(&w.state, &tab) {
                    assert_eq!(saved, expected, "{path}: {case}");
                }
                assert_eq!(w.state.tabs[&tab].saved_url(), expected, "{case}");
                assert_eq!(
                    w.state.tabs[&tab].url, url,
                    "saving changed live state: {case}"
                );
                walked += 1;
            }
        }
    }
    assert_eq!(walked, pins.len() * urls.len() * homes.len());
}

#[test]
fn duplicating_a_pinned_tab_with_a_blank_page_copies_the_blank_page_not_its_home() {
    for blank in ["", "about:blank"] {
        let mut w = World::new();
        let win = w.open();
        let tab = w.open_tab(&win, HOME);
        w.set_pin(&tab, Some(TabPin::TILE));
        edit(&mut w.state, &tab, |t| t.url = blank.to_owned());
        let copy = w
            .act(Action::DuplicateTab {
                tab: tab.clone(),
                background: true,
            })
            .tab
            .expect("a copy");
        let copied = &w.state.tabs[&copy];
        assert_ne!(copy, tab);
        assert_eq!(copied.pin, None);
        assert_eq!(
            copied.url, blank,
            "the copy of {blank:?} opened the pin's home"
        );
        assert_eq!(
            w.state.tabs[&tab].snapshot().url,
            HOME,
            "closing or parking the source still saves its home"
        );
    }
}
