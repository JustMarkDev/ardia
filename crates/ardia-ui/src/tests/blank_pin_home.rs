use std::sync::Arc;

use ardia_state::ids::IdGen;
use ardia_state::model::TabPin;
use ardia_state::persistence::session::{LoadOptions, SessionData};
use ardia_state::tabs::BLANK_ADDRESS;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, BrowserState, BrowserStore, NewTab, TabId, WindowId};

use crate::popovers::pin_prompts::edit_pinned_url_prompt;

const MAIL: &str = "https://mail.example/";
const CALENDAR: &str = "https://calendar.google.com/calendar/u/0/r";

pub(crate) fn pinned_at_blank_home(url: &str) -> (BrowserState, WindowId, TabId) {
    let fresh = BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 0);
    let store = BrowserStore::in_memory(fresh, IdGen::with_launch("blank-pin-home"));
    let window = store
        .dispatch(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: None,
            frame: None,
        })
        .unwrap()
        .window
        .unwrap();
    let tab = store
        .dispatch(Action::NewTab {
            window: window.clone(),
            tab: NewTab {
                url: Some(url.to_owned()),
                pin: Some(TabPin::TILE),
                ..NewTab::default()
            },
        })
        .unwrap()
        .tab
        .unwrap();
    let mut state = (*store.snapshot()).clone();
    let pinned = Arc::make_mut(Arc::make_mut(&mut state.tabs).get_mut(&tab).unwrap());
    pinned.pinned_url = Some(BLANK_ADDRESS.to_owned());
    pinned.url = url.to_owned();
    (state, window, tab)
}

#[test]
fn the_edit_pinned_page_prompt_offers_the_page_over_a_blank_home() {
    let (state, _, tab) = pinned_at_blank_home(MAIL);
    let prompt = edit_pinned_url_prompt(&state, &tab).unwrap();
    assert_eq!(prompt.value, MAIL);
}

#[test]
fn the_settings_pin_list_sees_a_pin_with_a_blank_home_by_its_page() {
    let (state, window, _) = pinned_at_blank_home(MAIL);
    let hosts = crate::settings::extras::pinned_hosts(&state, &window);
    assert_eq!(hosts, vec!["mail.example".to_owned()]);
}

#[test]
fn a_calendar_pinned_at_a_blank_home_is_still_a_calendar() {
    let (state, _, tab) = pinned_at_blank_home(CALENDAR);
    let tab = &state.tabs[&tab];
    assert!(crate::popovers::tab_menu_extras::is_calendar_tab(tab));
    assert!(crate::live::views::calendar_tab(tab));
}

#[test]
fn a_top_app_with_a_blank_home_draws_no_pinned_face() {
    let (state, _, tab) = pinned_at_blank_home(MAIL);
    assert!(crate::primitives::favicon::pinned_tile_face(&state.tabs[&tab]).is_none());
}
