use crate::common::{World, check_invariants, reloaded};
use ardia_state::BrowserState;
use ardia_state::actions::{Action, PageUpdate};
use ardia_state::closed::ParkedPins;
use ardia_state::ids::TabId;
use ardia_state::model::TabPin;
use ardia_state::tabs::is_blank_address;
use serde_json::json;
use std::sync::Arc;

const HOME: &str = "https://chat.example/channels/@me";

fn report(w: &mut World, tab: &TabId, url: &str) {
    w.act(Action::UpdatePage {
        tab: tab.clone(),
        update: PageUpdate {
            url: Some(url.into()),
            ..PageUpdate::default()
        },
    });
}

fn pinned(pin: TabPin) -> (World, TabId) {
    let mut w = World::new();
    let win = w.open();
    let tab = w.open_tab(&win, HOME);
    w.set_pin(&tab, Some(pin));
    assert_eq!(w.state.tabs[&tab].pinned_url.as_deref(), Some(HOME));
    (w, tab)
}

fn set_url(state: &mut BrowserState, tab: &TabId, url: &str) {
    let tabs = Arc::make_mut(&mut state.tabs);
    Arc::make_mut(tabs.get_mut(tab).unwrap()).url = url.into();
}

#[test]
fn a_pinned_tab_shows_the_blank_page_it_reports_and_reopens_at_its_home() {
    let (mut w, tab) = pinned(TabPin::TILE);
    for blank in ["", "about:blank"] {
        report(&mut w, &tab, blank);
        assert_eq!(
            w.state.tabs[&tab].url, blank,
            "the address bar shows what the page shows"
        );
        let again = reloaded(&w.state, w.now);
        assert_eq!(
            again.tabs[&tab].url, HOME,
            "{blank:?} reopened as an empty tab"
        );
    }
    report(&mut w, &tab, "https://chat.example/channels/42");
    assert_eq!(w.state.tabs[&tab].url, "https://chat.example/channels/42");
    check_invariants(&w.state);
}

#[test]
fn a_session_that_saved_a_pinned_tab_as_blank_reopens_it_at_its_home() {
    for blank in ["", "about:blank"] {
        let (mut w, tab) = pinned(TabPin::TILE);
        set_url(&mut w.state, &tab, blank);
        let again = reloaded(&w.state, w.now);
        assert_eq!(
            again.tabs[&tab].url, HOME,
            "{blank:?} reopened as an empty tab"
        );
        assert_eq!(again.tabs[&tab].pinned_url.as_deref(), Some(HOME));
    }
}

#[test]
fn a_parked_pin_saved_as_blank_comes_back_at_its_home() {
    let parked_home = "https://mail.example/inbox";
    let (mut w, _) = pinned(TabPin::TILE);
    let profile = w.default_profile();
    let parked: ParkedPins = serde_json::from_value(json!({
        "tabs": [{
            "id": "parked-top-app", "url": "about:blank", "pinnedUrl": parked_home,
            "profileId": profile.as_str(), "pin": { "as": "tile" },
        }],
        "groups": [],
    }))
    .unwrap();
    Arc::make_mut(&mut w.state.persisted)
        .parked_pins
        .insert(profile.clone(), parked);
    let again = reloaded(&w.state, w.now);
    let back: Vec<&str> = again
        .tabs
        .values()
        .filter(|t| t.pin_key() == "parked-top-app")
        .map(|t| t.url.as_str())
        .chain(
            again
                .persisted
                .parked_pins
                .get(&profile)
                .into_iter()
                .flat_map(|p| p.tabs.iter())
                .filter(|t| t.id == "parked-top-app")
                .map(|t| t.snapshot.url.as_str()),
        )
        .collect();
    assert_eq!(back, [parked_home]);
}

#[test]
fn a_regular_tab_still_follows_the_engine_to_a_blank_page() {
    let mut w = World::new();
    let win = w.open();
    let tab = w.open_tab(&win, HOME);
    report(&mut w, &tab, "about:blank");
    assert_eq!(w.state.tabs[&tab].url, "about:blank");
}

#[test]
fn a_blank_address_never_becomes_a_pinned_tabs_home() {
    let mut w = World::new();
    let win = w.open();
    let tab = w.open_tab(&win, HOME);
    report(&mut w, &tab, "about:blank");
    w.set_pin(&tab, Some(TabPin::TILE));
    assert_eq!(w.state.tabs[&tab].pinned_url, None);
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Empty,
    AboutBlank,
    Page,
    OtherPage,
    Relaunch,
}

const STEPS: [Step; 5] = [
    Step::Empty,
    Step::AboutBlank,
    Step::Page,
    Step::OtherPage,
    Step::Relaunch,
];

impl Step {
    fn reported(self) -> Option<&'static str> {
        match self {
            Step::Empty => Some(""),
            Step::AboutBlank => Some("about:blank"),
            Step::Page => Some("https://chat.example/channels/1"),
            Step::OtherPage => Some("https://elsewhere.example/"),
            Step::Relaunch => None,
        }
    }
}

fn take(w: &mut World, tab: &TabId, step: Step) {
    match step.reported() {
        Some(url) => report(w, tab, url),
        None => w.state = reloaded(&w.state, w.now),
    }
}

#[test]
fn no_sequence_of_engine_reports_and_relaunches_reopens_a_pinned_tab_without_an_address() {
    let depth = 4;
    let mut walked = 0;
    for pin in [TabPin::TILE, TabPin::Row] {
        let mut frontier: Vec<Vec<Step>> = vec![Vec::new()];
        for _ in 0..depth {
            let mut next = Vec::new();
            for path in &frontier {
                for step in STEPS {
                    let mut path = path.clone();
                    path.push(step);
                    let (mut w, tab) = pinned(pin.clone());
                    for step in &path {
                        take(&mut w, &tab, *step);
                        let shown = &w.state.tabs[&tab];
                        if let Some(reported) = step.reported() {
                            assert_eq!(shown.url, reported, "{pin:?} {path:?}");
                        }
                        assert_eq!(shown.pinned_url.as_deref(), Some(HOME), "{pin:?} {path:?}");
                        let again = reloaded(&w.state, w.now);
                        assert!(
                            !is_blank_address(&again.tabs[&tab].url),
                            "{pin:?} {path:?} saved a blank address"
                        );
                    }
                    walked += 1;
                    next.push(path);
                }
            }
            frontier = next;
        }
    }
    assert_eq!(walked, 2 * (5 + 25 + 125 + 625));
}
