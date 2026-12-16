use ardia_state::actions::NewTab;
use ardia_state::{Action, ProfileId, TabId};
use gpui::{Modifiers, TestAppContext, point};
use serde_json::{Map, Value};

use super::page_chrome_counts::{Sharing, sharing_on};
use super::support::{Browser, InWindow, dot_selector, tab_row_selector};
use crate::UiHost;

fn frames(browser: &Browser, cx: &mut TestAppContext) {
    for _ in 0..4 {
        cx.in_window(browser.handle.into(), |_, window, cx| {
            window.simulate_next_frame(cx);
        });
        cx.run_until_parked();
    }
}

fn reports(sharing: &Sharing) -> Vec<Map<String, Value>> {
    sharing.events(crate::press_telemetry::PROFILE_SWITCHED_EVENT)
}

fn shown_profile(browser: &Browser) -> ProfileId {
    browser.profile()
}

fn tab_in(browser: &Browser, cx: &mut TestAppContext, profile: &ProfileId, url: &str) -> TabId {
    let outcome = browser
        .host
        .store()
        .dispatch(Action::NewTab {
            window: browser.window.clone(),
            tab: NewTab {
                url: Some(url.to_owned()),
                profile: Some(profile.clone()),
                background: true,
                ..NewTab::default()
            },
        })
        .expect("a new tab");
    cx.run_until_parked();
    outcome.tab.expect("a tab id")
}

#[gpui::test]
fn only_a_change_of_the_windows_profile_is_reported_and_each_names_its_input(
    cx: &mut TestAppContext,
) {
    let sharing = sharing_on("profile-switch-reports");
    crate::sidebar::motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    browser.create_profile(cx, "Work", Some(ardia_theme::ProfileColor::Green));
    let home = shown_profile(&browser);
    let work = browser
        .state()
        .profile_order
        .iter()
        .find(|p| **p != home)
        .cloned()
        .expect("the work profile");
    let first = browser.active();
    let second = browser.new_tab(cx, "https://second.test/");
    let third = browser.new_tab(cx, "https://third.test/");
    browser.redraw(cx);
    browser.settle_rows(cx);
    frames(&browser, cx);
    assert!(
        reports(&sharing).is_empty(),
        "opening tabs switches nothing"
    );

    for tab in [&first, &third, &second, &first, &third] {
        browser.click(cx, tab_row_selector(tab));
        frames(&browser, cx);
        assert_eq!(browser.active(), *tab, "the click selected the row");
    }
    assert!(
        reports(&sharing).is_empty(),
        "switching between tabs of one profile is not a profile switch"
    );

    let elsewhere = tab_in(&browser, cx, &work, "https://work.test/");
    browser.activate_tab(cx, &elsewhere);
    frames(&browser, cx);
    assert_eq!(shown_profile(&browser), work);
    let sent = reports(&sharing);
    assert_eq!(sent.len(), 1, "a tab of another profile switches once");
    assert_eq!(sent[0]["via_switcher"], false);
    assert_eq!(sent[0]["via"], crate::press_telemetry::UNATTRIBUTED_SWITCH);

    browser.settle_rows(cx);
    browser.click(cx, dot_selector(&home));
    frames(&browser, cx);
    assert_eq!(shown_profile(&browser), home);
    let sent = reports(&sharing);
    assert_eq!(sent.len(), 2, "the switcher switches once");
    assert_eq!(sent[1]["via_switcher"], true);
    assert_eq!(sent[1]["via"], "switcher");

    browser.settle_rows(cx);
    let over = browser.drawn(cx, "sidebar").center();
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(over, None, Modifiers::none());
    crate::sidebar::motion_clock::advance(std::time::Duration::from_millis(700));
    visual.simulate_event(gpui::ScrollEvent {
        position: over,
        delta: gpui::ScrollDelta::Lines(point(-1.0, 0.0)),
        touch_phase: gpui::TouchPhase::Moved,
        ..gpui::ScrollEvent::default()
    });
    visual.run_until_parked();
    frames(&browser, cx);
    assert_eq!(shown_profile(&browser), work);
    crate::sidebar::motion_clock::run_freely();
    let sent = reports(&sharing);
    assert_eq!(
        sent.len(),
        3,
        "a wheel notch over the sidebar switches once"
    );
    assert_eq!(sent[2]["via_switcher"], false);
    assert_eq!(sent[2]["via"], "wheel_lines");

    for tab in [&first, &second] {
        browser.activate_tab(cx, tab);
        frames(&browser, cx);
    }
    browser.activate_tab(cx, &third);
    frames(&browser, cx);
    assert_eq!(
        reports(&sharing).len(),
        4,
        "returning to the first profile's tabs is one switch, the rest are tab switches"
    );
}
