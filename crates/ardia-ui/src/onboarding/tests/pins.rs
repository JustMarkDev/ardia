use std::sync::Arc;

use ardia_state::model::{TabLayout, TabPin};
use ardia_state::windows::WindowKind;
use ardia_state::{Action, NewTab};
use gpui::{
    InputEvent as _, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, TestAppContext,
    VisualTestContext, WindowHandle, point, px, size,
};
use serde_json::json;

use crate::mock::MockUiHost;
use crate::onboarding::flow::{QuestionId, SetupMode, Source, patch};
use crate::onboarding::setup_code::{SetupChoices, encode};
use crate::onboarding::setup_screen::SetupCode;
use crate::onboarding::{OnboardingRecord, OnboardingWindowView};
use crate::tests::support::click_selector;
use crate::{UiHost, bind_global_keybindings, open_onboarding_picker};

const GMAIL: &str = "https://mail.google.com/";
const NOTION: &str = "https://www.notion.so/";
const OUTLOOK: &str = "https://outlook.office.com/mail/";
const OUTLOOK_REWRITTEN: &str = "https://outlook.live.com/mail/";
const SPOTIFY: &str = "https://open.spotify.com/";

struct Setup {
    host: Arc<MockUiHost>,
    handle: WindowHandle<OnboardingWindowView>,
}

impl Setup {
    fn open(cx: &mut TestAppContext, host: Arc<MockUiHost>) -> Self {
        cx.update(bind_global_keybindings);
        let handle = cx
            .update(|cx| {
                cx.set_reduce_motion(true);
                open_onboarding_picker(host.clone(), true, cx)
            })
            .unwrap()
            .downcast::<OnboardingWindowView>()
            .unwrap();
        let setup = Self { host, handle };
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.simulate_resize(size(px(1360.), px(860.)));
        visual.run_until_parked();
        visual.update(|window, _| window.refresh());
        visual.run_until_parked();
        setup
    }

    fn at_pins(cx: &mut TestAppContext, host: Arc<MockUiHost>, mode: SetupMode) -> Self {
        let redo = host.onboarding_record().is_some_and(|r| r.completed);
        let setup = Self::open(cx, host);
        if mode == SetupMode::Custom {
            let mut visual = VisualTestContext::from_window(setup.handle.into(), cx);
            let bounds = visual.debug_bounds("onboarding-setup-mode").unwrap();
            visual.simulate_click(
                point(bounds.left() + bounds.size.width * 0.75, bounds.center().y),
                Modifiers::none(),
            );
            visual.run_until_parked();
        }
        assert_eq!(
            setup
                .handle
                .read_with(cx, |v, _| (v.flow.redo, v.flow.mode))
                .unwrap(),
            (redo, mode)
        );
        setup.click(cx, "onboarding-source-fresh");
        assert_eq!(
            setup.handle.read_with(cx, |v, _| v.flow.source).unwrap(),
            Some(Source::Fresh)
        );
        while setup.current(cx) != QuestionId::Pins {
            let before = setup.current(cx);
            setup.click(cx, "onboarding-next");
            assert_ne!(setup.current(cx), before);
        }
        setup
    }

    fn current(&self, cx: &TestAppContext) -> QuestionId {
        self.handle
            .read_with(cx, |v, _| v.current())
            .unwrap()
            .unwrap()
    }

    fn click(&self, cx: &mut TestAppContext, selector: &'static str) {
        click_selector(cx, self.handle.into(), selector);
    }

    fn finish(&self, cx: &mut TestAppContext, opened: &[&str], expected: &[&str]) {
        assert_eq!(self.current(cx), QuestionId::Default);
        let assert_top_apps = || {
            let state = self.host.store().snapshot();
            let window = &state.windows[state.main_window_for(None).unwrap()];
            let apps: Vec<_> = window
                .tab_ids
                .iter()
                .map(|id| &state.tabs[id])
                .filter(|tab| ardia_state::pin_share::is_top_app(tab))
                .map(|tab| {
                    assert_eq!(tab.profile_id, window.profile_id);
                    assert_ne!(window.active_tab(), Some(&tab.id));
                    tab.pinned_url.as_deref().unwrap().to_owned()
                })
                .collect();
            assert_eq!(apps, expected);
        };
        let state = self.host.store().snapshot();
        let window = &state.windows[state.main_window_for(None).unwrap()];
        let dispatched = self.host.take_new_tabs();
        assert_eq!(dispatched.len(), opened.len());
        for ((id, tab), url) in dispatched.iter().zip(opened) {
            assert_eq!(id, &window.id);
            assert_eq!(tab.profile.as_ref(), Some(&window.profile_id));
            assert_eq!(tab.url.as_deref(), Some(*url));
            assert_eq!(tab.pin, Some(TabPin::TILE));
            assert!(tab.background);
        }
        assert_top_apps();
        self.click(cx, "onboarding-skip");
        if self.current(cx) == QuestionId::Links {
            self.click(cx, "onboarding-next");
        }
        assert_eq!(self.current(cx), QuestionId::Outro);
        self.host.take_calls();
        self.click(cx, "onboarding-next");
        assert!(self.host.onboarding_record().unwrap().completed);
        assert!(self.host.take_new_tabs().is_empty());
        assert_top_apps();
    }
}

fn record_visits(host: &MockUiHost, url: &str, count: usize) {
    let profile = host.store().snapshot().last_active_profile();
    for _ in 0..count {
        host.store()
            .dispatch(Action::RecordVisit {
                profile: profile.clone(),
                url: url.into(),
                title: "Site".into(),
                favicon: None,
            })
            .unwrap();
    }
}

#[gpui::test]
fn quick_setup_pins_checked_apps_once_in_grid_order(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, None).unwrap();
    let setup = Setup::at_pins(cx, host, SetupMode::Quick);
    setup.click(cx, "onboarding-pin-spotify");
    setup.click(cx, "onboarding-pin-gmail");
    setup.click(cx, "onboarding-next");
    setup.click(cx, "onboarding-back");
    setup.click(cx, "onboarding-pin-gmail");
    setup.click(cx, "onboarding-pin-gmail");
    setup.click(cx, "onboarding-next");
    setup.finish(cx, &[GMAIL, SPOTIFY], &[GMAIL, SPOTIFY]);
}

#[gpui::test]
fn custom_setup_pins_into_a_main_window_opened_after_the_picker(cx: &mut TestAppContext) {
    let setup = Setup::at_pins(cx, MockUiHost::fresh(), SetupMode::Custom);
    assert!(
        setup
            .handle
            .read_with(cx, |v, _| v.target.is_none())
            .unwrap()
    );
    setup.click(cx, "onboarding-pin-gmail");
    setup.host.open_window(WindowKind::Main, None).unwrap();
    setup.click(cx, "onboarding-next");
    setup.finish(cx, &[GMAIL], &[GMAIL]);
}

#[gpui::test]
fn redo_uses_the_replacement_window_and_skips_existing_pins(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    host.save_onboarding(OnboardingRecord {
        completed: true,
        ..Default::default()
    });
    let window = host.open_window(WindowKind::Main, None).unwrap();
    let setup = Setup::at_pins(cx, host, SetupMode::Quick);
    setup.click(cx, "onboarding-pin-gmail");
    setup.click(cx, "onboarding-pin-spotify");
    setup
        .host
        .store()
        .dispatch(Action::CloseWindow { window })
        .unwrap();
    let replacement = setup.host.open_window(WindowKind::Main, None).unwrap();
    setup
        .host
        .store()
        .dispatch(Action::NewTab {
            window: replacement,
            tab: NewTab {
                url: Some(GMAIL.into()),
                pin: Some(TabPin::TILE),
                background: true,
                ..Default::default()
            },
        })
        .unwrap();
    setup.click(cx, "onboarding-next");
    setup.finish(cx, &[SPOTIFY], &[GMAIL, SPOTIFY]);
}

#[gpui::test]
fn quick_setup_creates_a_main_window_only_for_confirmed_apps(cx: &mut TestAppContext) {
    let setup = Setup::at_pins(cx, MockUiHost::fresh(), SetupMode::Quick);
    setup.click(cx, "onboarding-pin-gmail");
    setup.click(cx, "onboarding-skip");
    assert!(
        setup
            .host
            .store()
            .snapshot()
            .main_window_for(None)
            .is_none()
    );
    setup.click(cx, "onboarding-back");
    setup.click(cx, "onboarding-next");
    setup.finish(cx, &[GMAIL], &[GMAIL]);
}

#[gpui::test]
fn keyboard_reaches_each_pin_once_in_both_directions(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, None).unwrap();
    let setup = Setup::at_pins(cx, host, SetupMode::Quick);
    let mut visual = VisualTestContext::from_window(setup.handle.into(), cx);
    let sites = &super::copy::PINNABLE_SITES;
    let mut expected = Vec::new();
    for back in [false, true] {
        for step in 0..sites.len() {
            let index = if back { sites.len() - 1 - step } else { step };
            let site = &sites[index];
            if !back || step != 0 {
                visual.simulate_keystrokes(if back { "shift-tab" } else { "tab" });
                visual.run_until_parked();
            }
            let ring = visual.debug_bounds("focus-ring").expect("pin focus ring");
            let tile = visual.update(|window, _| {
                window
                    .debug_bounds(&format!("onboarding-pin-{}", site.id))
                    .unwrap()
            });
            assert!(tile.contains(&ring.center()), "{}", site.id);
            visual.simulate_keystrokes("space");
            visual.simulate_event(gpui::KeyUpEvent {
                keystroke: gpui::Keystroke::parse("space").unwrap(),
            });
            visual.run_until_parked();
            if back {
                expected.pop();
            } else {
                expected.push(site.id.to_owned());
            }
            assert_eq!(
                setup
                    .handle
                    .read_with(&visual, |v, _| v.chosen_pins())
                    .unwrap(),
                expected,
                "{}",
                site.id
            );
        }
    }
}

#[gpui::test]
fn advancing_with_the_keyboard_keeps_explicit_picks(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, None).unwrap();
    let setup = Setup::at_pins(cx, host, SetupMode::Quick);
    setup.click(cx, "onboarding-pin-gmail");
    setup.click(cx, "onboarding-pin-spotify");
    setup.click(cx, "onboarding-pin-gmail");
    cx.simulate_keystrokes(setup.handle.into(), "down");
    cx.run_until_parked();
    setup.finish(cx, &[SPOTIFY], &[SPOTIFY]);
}

#[gpui::test]
fn history_update_before_repaint_does_not_reverse_first_click_or_drop_second(
    cx: &mut TestAppContext,
) {
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, None).unwrap();
    record_visits(&host, GMAIL, 3);
    record_visits(&host, SPOTIFY, 3);
    record_visits(&host, NOTION, 2);
    let setup = Setup::at_pins(cx, host, SetupMode::Quick);
    assert!(
        setup
            .handle
            .read_with(cx, |v, _| v.flow.extras.pins.is_none()
                && v.chosen_pins() == ["gmail", "spotify"])
            .unwrap()
    );
    let mut visual = VisualTestContext::from_window(setup.handle.into(), cx);
    let gmail_at = visual
        .debug_bounds("onboarding-pin-gmail")
        .unwrap()
        .center();
    let outlook_at = visual
        .debug_bounds("onboarding-pin-outlook")
        .unwrap()
        .center();
    record_visits(&setup.host, NOTION, 1);
    assert!(
        setup
            .handle
            .read_with(&visual.cx, |v, _| {
                let chosen = v.chosen_pins();
                v.flow.extras.pins.is_none()
                    && chosen.len() == 3
                    && chosen.iter().any(|id| id == "notion")
            })
            .unwrap()
    );
    visual.update(|window, cx| {
        for position in [gmail_at, outlook_at] {
            window.dispatch_event(
                MouseDownEvent {
                    position,
                    modifiers: Modifiers::none(),
                    button: MouseButton::Left,
                    click_count: 1,
                    first_mouse: false,
                }
                .to_platform_input(),
                cx,
            );
            window.dispatch_event(
                MouseUpEvent {
                    position,
                    modifiers: Modifiers::none(),
                    button: MouseButton::Left,
                    click_count: 1,
                }
                .to_platform_input(),
                cx,
            );
        }
    });
    assert_eq!(
        setup
            .handle
            .read_with(&visual.cx, |v, _| v.flow.extras.pins.clone())
            .unwrap(),
        Some(vec!["spotify".to_owned(), "outlook".to_owned()])
    );
    drop(visual);
    cx.run_until_parked();
    setup.click(cx, "onboarding-next");
    setup.finish(cx, &[OUTLOOK, SPOTIFY], &[OUTLOOK, SPOTIFY]);
}

#[gpui::test]
fn invalidated_target_between_resolve_and_pin_errors_and_retries_cleanly(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    let first = host.open_window(WindowKind::Main, None).unwrap();
    let second = host.open_window(WindowKind::Main, None).unwrap();
    let setup = Setup::at_pins(cx, host, SetupMode::Quick);
    setup.click(cx, "onboarding-pin-gmail");
    setup.click(cx, "onboarding-pin-spotify");
    let target = setup
        .handle
        .update(cx, |v, _, _| {
            v.ensure_pin_target(&["gmail".into(), "spotify".into()])
        })
        .unwrap()
        .unwrap()
        .unwrap();
    let gone = target.window.clone();
    let survivor = if gone == first { second } else { first };
    setup
        .host
        .store()
        .dispatch(Action::CloseWindow { window: gone })
        .unwrap();
    let err = setup
        .handle
        .update(cx, |v, _, _| {
            v.pin_sites_into(&target, &["gmail".into(), "spotify".into()])
        })
        .unwrap();
    assert!(err.is_err());
    assert!(setup.host.take_new_tabs().is_empty());
    setup.click(cx, "onboarding-next");
    assert_eq!(
        setup.host.store().snapshot().main_window_for(None),
        Some(&survivor)
    );
    setup.finish(cx, &[GMAIL, SPOTIFY], &[GMAIL, SPOTIFY]);
}

#[gpui::test]
fn declined_second_pin_stays_on_pins_and_retries_without_duplicates(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, None).unwrap();
    let setup = Setup::at_pins(cx, host, SetupMode::Quick);
    setup.click(cx, "onboarding-pin-gmail");
    setup.click(cx, "onboarding-pin-spotify");
    setup.host.decline_new_tab_url(SPOTIFY);
    setup.click(cx, "onboarding-next");
    assert_eq!(setup.current(cx), QuestionId::Pins);
    assert!(
        setup
            .handle
            .read_with(cx, |v, _| {
                v.pin_error.is_some() && v.chosen_pins() == ["gmail", "spotify"]
            })
            .unwrap()
    );
    assert_eq!(setup.host.take_new_tabs().len(), 2);
    setup.host.clear_declined_new_tab_urls();
    setup.click(cx, "onboarding-next");
    assert!(
        setup
            .handle
            .read_with(cx, |v, _| v.pin_error.is_none())
            .unwrap()
    );
    setup.finish(cx, &[SPOTIFY], &[GMAIL, SPOTIFY]);
}

#[gpui::test]
fn setup_code_rejects_partial_pin_failure_and_ignores_unknown_pins(cx: &mut TestAppContext) {
    let empty_host = MockUiHost::fresh();
    let no_window = Setup::open(cx, empty_host);
    assert_eq!(
        no_window
            .handle
            .update(cx, |v, _, _| v.ensure_pin_target(&["not-a-site".into()]))
            .unwrap(),
        Ok(None)
    );
    assert!(
        no_window
            .host
            .store()
            .snapshot()
            .main_window_for(None)
            .is_none()
    );

    let host = MockUiHost::fresh();
    let window = host.open_window(WindowKind::Main, None).unwrap();
    let setup = Setup::open(cx, host);
    let code = encode(&SetupChoices {
        color: Some("blue".into()),
        pins: Some(vec!["gmail".into(), "spotify".into()]),
        ..Default::default()
    });
    setup.click(cx, "onboarding-setup-code-link");
    cx.simulate_input(setup.handle.into(), &code);
    cx.run_until_parked();
    setup.host.decline_new_tab_url(SPOTIFY);
    setup.click(cx, "onboarding-setup-apply");
    assert!(
        setup
            .handle
            .read_with(cx, |v, _| matches!(
                v.setup_code,
                Some(SetupCode::Entering { error: Some(_), .. })
            ))
            .unwrap()
    );
    assert_eq!(setup.host.take_new_tabs().len(), 2);
    setup.host.clear_declined_new_tab_urls();
    setup.click(cx, "onboarding-setup-apply");
    assert!(
        setup
            .handle
            .read_with(cx, |v, _| matches!(
                v.setup_code,
                Some(SetupCode::Applied(_))
            ))
            .unwrap()
    );
    let retried = setup.host.take_new_tabs();
    assert_eq!(retried.len(), 1);
    assert_eq!(retried[0].1.url.as_deref(), Some(SPOTIFY));
    let state = setup.host.store().snapshot();
    let apps: Vec<_> = state.windows[&window]
        .tab_ids
        .iter()
        .map(|id| &state.tabs[id])
        .filter(|tab| ardia_state::pin_share::is_top_app(tab))
        .map(|tab| tab.pinned_url.as_deref().unwrap())
        .collect();
    assert_eq!(apps, [GMAIL, SPOTIFY]);
}

#[gpui::test]
fn keyboard_down_skips_untouched_history_suggestions(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, None).unwrap();
    record_visits(&host, GMAIL, 3);
    let setup = Setup::at_pins(cx, host, SetupMode::Quick);
    assert!(
        setup
            .handle
            .read_with(cx, |v, _| v.flow.extras.pins.is_none()
                && v.chosen_pins() == ["gmail"])
            .unwrap()
    );
    cx.simulate_keystrokes(setup.handle.into(), "down");
    cx.run_until_parked();
    setup.finish(cx, &[], &[]);
}

#[gpui::test]
fn declined_window_open_keeps_confirmed_suggestions_for_retry(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    record_visits(&host, GMAIL, 3);
    let setup = Setup::at_pins(cx, host, SetupMode::Quick);
    setup.host.set_decline_open_window(true);
    setup.click(cx, "onboarding-next");
    assert_eq!(setup.current(cx), QuestionId::Pins);
    assert!(
        setup
            .handle
            .read_with(cx, |v, _| {
                v.pin_error.is_some() && v.flow.extras.pins == Some(vec!["gmail".to_owned()])
            })
            .unwrap()
    );
    setup.host.set_decline_open_window(false);
    setup.click(cx, "onboarding-next");
    setup.finish(cx, &[GMAIL], &[GMAIL]);
}

#[gpui::test]
fn cross_host_rewrite_lands_once_and_retries_without_duplicates(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, None).unwrap();
    host.rewrite_new_tab_url(OUTLOOK, Some(OUTLOOK_REWRITTEN.into()));
    let setup = Setup::at_pins(cx, host, SetupMode::Quick);
    setup.click(cx, "onboarding-pin-outlook");
    setup.click(cx, "onboarding-pin-spotify");
    setup.host.decline_new_tab_url(SPOTIFY);
    setup.click(cx, "onboarding-next");
    assert_eq!(setup.current(cx), QuestionId::Pins);
    assert_eq!(setup.host.take_new_tabs().len(), 2);
    setup.host.clear_declined_new_tab_urls();
    setup.click(cx, "onboarding-next");
    assert_eq!(setup.current(cx), QuestionId::Default);
    setup.click(cx, "onboarding-back");
    setup.click(cx, "onboarding-next");
    setup.finish(cx, &[SPOTIFY], &[OUTLOOK_REWRITTEN, SPOTIFY]);

    let code_host = MockUiHost::fresh();
    let code_window = code_host.open_window(WindowKind::Main, None).unwrap();
    code_host.rewrite_new_tab_url(OUTLOOK, Some(OUTLOOK_REWRITTEN.into()));
    let code_setup = Setup::open(cx, code_host);
    let code = encode(&SetupChoices {
        pins: Some(vec!["outlook".into(), "spotify".into()]),
        ..Default::default()
    });
    code_setup.click(cx, "onboarding-setup-code-link");
    cx.simulate_input(code_setup.handle.into(), &code);
    cx.run_until_parked();
    code_setup.host.decline_new_tab_url(SPOTIFY);
    code_setup.click(cx, "onboarding-setup-apply");
    assert!(
        code_setup
            .handle
            .read_with(cx, |v, _| matches!(
                v.setup_code,
                Some(SetupCode::Entering { error: Some(_), .. })
            ))
            .unwrap()
    );
    assert_eq!(code_setup.host.take_new_tabs().len(), 2);
    code_setup.host.clear_declined_new_tab_urls();
    code_setup.click(cx, "onboarding-setup-apply");
    assert!(
        code_setup
            .handle
            .read_with(cx, |v, _| matches!(
                v.setup_code,
                Some(SetupCode::Applied(_))
            ))
            .unwrap()
    );
    let retried = code_setup.host.take_new_tabs();
    assert_eq!(retried.len(), 1);
    assert_eq!(retried[0].1.url.as_deref(), Some(SPOTIFY));
    let state = code_setup.host.store().snapshot();
    let apps: Vec<_> = state.windows[&code_window]
        .tab_ids
        .iter()
        .map(|id| &state.tabs[id])
        .filter(|tab| ardia_state::pin_share::is_top_app(tab))
        .map(|tab| tab.pinned_url.as_deref().unwrap())
        .collect();
    assert_eq!(apps, [OUTLOOK_REWRITTEN, SPOTIFY]);
}

#[gpui::test]
fn deferred_blank_pin_waits_for_navigation_without_duplicating(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    let window = host.open_window(WindowKind::Main, None).unwrap();
    host.rewrite_new_tab_url(OUTLOOK, None);
    let setup = Setup::at_pins(cx, host, SetupMode::Quick);
    setup.click(cx, "onboarding-pin-outlook");
    setup.click(cx, "onboarding-next");
    assert_eq!(setup.current(cx), QuestionId::Pins);
    assert_eq!(setup.host.take_new_tabs().len(), 1);
    setup.click(cx, "onboarding-next");
    assert_eq!(setup.current(cx), QuestionId::Pins);
    assert!(setup.host.take_new_tabs().is_empty());
    let snap = setup.host.store().snapshot();
    let pending_tab = snap.windows[&window]
        .tab_ids
        .iter()
        .find(|id| snap.tabs[*id].pin.is_some())
        .cloned()
        .unwrap();
    setup
        .host
        .store()
        .dispatch(Action::Navigate {
            tab: pending_tab,
            input: OUTLOOK_REWRITTEN.into(),
        })
        .unwrap();
    setup.click(cx, "onboarding-next");
    setup.finish(cx, &[], &[OUTLOOK_REWRITTEN]);
}

#[gpui::test]
fn two_window_cross_host_rewrite_survives_closing_original_window_without_duplicating(
    cx: &mut TestAppContext,
) {
    let host = MockUiHost::fresh();
    let first = host.open_window(WindowKind::Main, None).unwrap();
    let second = host.open_window(WindowKind::Main, None).unwrap();
    host.rewrite_new_tab_url(OUTLOOK, Some(OUTLOOK_REWRITTEN.into()));
    let setup = Setup::at_pins(cx, host, SetupMode::Quick);
    let original = setup
        .handle
        .read_with(cx, |v, _| v.target.clone())
        .unwrap()
        .unwrap();
    let survivor = if original == first { second } else { first };
    setup.click(cx, "onboarding-pin-outlook");
    setup.click(cx, "onboarding-pin-spotify");
    setup.host.decline_new_tab_url(SPOTIFY);
    setup.click(cx, "onboarding-next");
    assert_eq!(setup.current(cx), QuestionId::Pins);
    assert_eq!(setup.host.take_new_tabs().len(), 2);
    let snap = setup.host.store().snapshot();
    let orig_tab = snap.windows[&original]
        .tab_ids
        .iter()
        .map(|id| &snap.tabs[id])
        .find(|tab| ardia_state::pin_share::is_top_app(tab))
        .unwrap();
    let mirror_tab = snap.windows[&survivor]
        .tab_ids
        .iter()
        .map(|id| &snap.tabs[id])
        .find(|tab| ardia_state::pin_share::is_top_app(tab))
        .unwrap();
    let orig_id = orig_tab.id.clone();
    assert_ne!(orig_id, mirror_tab.id);
    assert_eq!(orig_tab.pin_key(), mirror_tab.pin_key());
    assert_eq!(mirror_tab.pinned_url.as_deref(), Some(OUTLOOK_REWRITTEN));
    setup
        .host
        .store()
        .dispatch(Action::CloseWindow { window: original })
        .unwrap();
    assert!(!setup.host.store().snapshot().tabs.contains_key(&orig_id));
    setup.host.clear_declined_new_tab_urls();
    setup.click(cx, "onboarding-next");
    assert_eq!(
        setup.host.store().snapshot().main_window_for(None),
        Some(&survivor)
    );
    setup.finish(cx, &[SPOTIFY], &[OUTLOOK_REWRITTEN, SPOTIFY]);
}

#[gpui::test]
fn deferred_cancel_allows_clean_retry_in_pins_and_setup_code(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    let window = host.open_window(WindowKind::Main, None).unwrap();
    host.rewrite_new_tab_url(OUTLOOK, None);
    let setup = Setup::at_pins(cx, host, SetupMode::Quick);
    setup.click(cx, "onboarding-pin-outlook");
    setup.click(cx, "onboarding-next");
    assert_eq!(setup.current(cx), QuestionId::Pins);
    assert_eq!(setup.host.take_new_tabs().len(), 1);
    setup.click(cx, "onboarding-next");
    assert_eq!(setup.current(cx), QuestionId::Pins);
    assert!(setup.host.take_new_tabs().is_empty());
    let pending = {
        let snap = setup.host.store().snapshot();
        snap.windows[&window]
            .tab_ids
            .iter()
            .find(|id| snap.tabs[*id].pin.is_some())
            .cloned()
            .unwrap()
    };
    setup
        .host
        .store()
        .dispatch(Action::SetPin {
            tab: pending.clone(),
            pin: None,
        })
        .unwrap();
    setup
        .host
        .store()
        .dispatch(Action::CloseTabs {
            tabs: vec![pending.clone()],
            last_closes_window: false,
        })
        .unwrap();
    setup.host.retire_pending_new_tab(&pending);
    assert!(!setup.host.store().snapshot().tabs.contains_key(&pending));
    setup.host.clear_rewritten_new_tab_urls();
    setup.click(cx, "onboarding-next");
    setup.finish(cx, &[OUTLOOK], &[OUTLOOK]);

    let code_host = MockUiHost::fresh();
    let code_window = code_host.open_window(WindowKind::Main, None).unwrap();
    code_host.rewrite_new_tab_url(OUTLOOK, None);
    let code_setup = Setup::open(cx, code_host);
    let code = encode(&SetupChoices {
        pins: Some(vec!["outlook".into()]),
        ..Default::default()
    });
    code_setup.click(cx, "onboarding-setup-code-link");
    cx.simulate_input(code_setup.handle.into(), &code);
    cx.run_until_parked();
    code_setup.click(cx, "onboarding-setup-apply");
    assert!(
        code_setup
            .handle
            .read_with(cx, |v, _| matches!(
                v.setup_code,
                Some(SetupCode::Entering { error: Some(_), .. })
            ))
            .unwrap()
    );
    assert_eq!(code_setup.host.take_new_tabs().len(), 1);
    code_setup.click(cx, "onboarding-setup-apply");
    assert!(
        code_setup
            .handle
            .read_with(cx, |v, _| matches!(
                v.setup_code,
                Some(SetupCode::Entering { error: Some(_), .. })
            ))
            .unwrap()
    );
    assert!(code_setup.host.take_new_tabs().is_empty());
    let pending_code = {
        let snap = code_setup.host.store().snapshot();
        snap.windows[&code_window]
            .tab_ids
            .iter()
            .find(|id| snap.tabs[*id].pin.is_some())
            .cloned()
            .unwrap()
    };
    code_setup
        .host
        .store()
        .dispatch(Action::SetPin {
            tab: pending_code.clone(),
            pin: None,
        })
        .unwrap();
    code_setup
        .host
        .store()
        .dispatch(Action::CloseTabs {
            tabs: vec![pending_code.clone()],
            last_closes_window: false,
        })
        .unwrap();
    code_setup.host.retire_pending_new_tab(&pending_code);
    assert!(
        !code_setup
            .host
            .store()
            .snapshot()
            .tabs
            .contains_key(&pending_code)
    );
    code_setup.host.clear_rewritten_new_tab_urls();
    code_setup.click(cx, "onboarding-setup-apply");
    assert!(
        code_setup
            .handle
            .read_with(cx, |v, _| matches!(
                v.setup_code,
                Some(SetupCode::Applied(_))
            ))
            .unwrap()
    );
    let retried = code_setup.host.take_new_tabs();
    assert_eq!(retried.len(), 1);
    assert_eq!(retried[0].1.url.as_deref(), Some(OUTLOOK));
    let state = code_setup.host.store().snapshot();
    let apps: Vec<_> = state.windows[&code_window]
        .tab_ids
        .iter()
        .map(|id| &state.tabs[id])
        .filter(|tab| ardia_state::pin_share::is_top_app(tab))
        .map(|tab| tab.pinned_url.as_deref().unwrap())
        .collect();
    assert_eq!(apps, [OUTLOOK]);
}

#[gpui::test]
fn renamed_deferred_placeholder_stays_intact_and_allows_retry_after_decision_ends(
    cx: &mut TestAppContext,
) {
    let host = MockUiHost::fresh();
    let window = host.open_window(WindowKind::Main, None).unwrap();
    host.rewrite_new_tab_url(OUTLOOK, None);
    let setup = Setup::at_pins(cx, host, SetupMode::Quick);
    setup.click(cx, "onboarding-pin-outlook");
    setup.click(cx, "onboarding-next");
    assert_eq!(setup.current(cx), QuestionId::Pins);
    assert_eq!(setup.host.take_new_tabs().len(), 1);
    let renamed = {
        let snap = setup.host.store().snapshot();
        snap.windows[&window]
            .tab_ids
            .iter()
            .find(|id| snap.tabs[*id].pin.is_some())
            .cloned()
            .unwrap()
    };
    setup
        .host
        .store()
        .dispatch(Action::RenameTab {
            tab: renamed.clone(),
            title: Some("Keep Me".into()),
        })
        .unwrap();
    setup.click(cx, "onboarding-next");
    assert_eq!(setup.current(cx), QuestionId::Pins);
    assert!(setup.host.take_new_tabs().is_empty());
    setup.host.retire_pending_new_tab(&renamed);
    setup.host.clear_rewritten_new_tab_urls();
    setup.click(cx, "onboarding-next");
    assert_eq!(setup.current(cx), QuestionId::Default);
    let retried = setup.host.take_new_tabs();
    assert_eq!(retried.len(), 1);
    assert_eq!(retried[0].1.url.as_deref(), Some(OUTLOOK));
    let state = setup.host.store().snapshot();
    assert_eq!(state.tabs[&renamed].pin, Some(TabPin::TILE));
    assert_eq!(
        state.tabs[&renamed].custom_title.as_deref(),
        Some("Keep Me")
    );
    assert_eq!(state.tabs[&renamed].pinned_url, None);
    let landed: Vec<_> = state.windows[&window]
        .tab_ids
        .iter()
        .map(|id| &state.tabs[id])
        .filter(|tab| ardia_state::pin_share::is_top_app(tab))
        .filter_map(|tab| tab.pinned_url.as_deref())
        .collect();
    assert_eq!(landed, [OUTLOOK]);

    let code_host = MockUiHost::fresh();
    let code_window = code_host.open_window(WindowKind::Main, None).unwrap();
    code_host.rewrite_new_tab_url(OUTLOOK, None);
    let code_setup = Setup::open(cx, code_host);
    let code = encode(&SetupChoices {
        pins: Some(vec!["outlook".into()]),
        ..Default::default()
    });
    code_setup.click(cx, "onboarding-setup-code-link");
    cx.simulate_input(code_setup.handle.into(), &code);
    cx.run_until_parked();
    code_setup.click(cx, "onboarding-setup-apply");
    assert!(
        code_setup
            .handle
            .read_with(cx, |v, _| matches!(
                v.setup_code,
                Some(SetupCode::Entering { error: Some(_), .. })
            ))
            .unwrap()
    );
    assert_eq!(code_setup.host.take_new_tabs().len(), 1);
    let renamed_code = {
        let snap = code_setup.host.store().snapshot();
        snap.windows[&code_window]
            .tab_ids
            .iter()
            .find(|id| snap.tabs[*id].pin.is_some())
            .cloned()
            .unwrap()
    };
    code_setup
        .host
        .store()
        .dispatch(Action::RenameTab {
            tab: renamed_code.clone(),
            title: Some("Keep Code".into()),
        })
        .unwrap();
    code_setup.click(cx, "onboarding-setup-apply");
    assert!(
        code_setup
            .handle
            .read_with(cx, |v, _| matches!(
                v.setup_code,
                Some(SetupCode::Entering { error: Some(_), .. })
            ))
            .unwrap()
    );
    assert!(code_setup.host.take_new_tabs().is_empty());
    code_setup.host.retire_pending_new_tab(&renamed_code);
    code_setup.host.clear_rewritten_new_tab_urls();
    code_setup.click(cx, "onboarding-setup-apply");
    assert!(
        code_setup
            .handle
            .read_with(cx, |v, _| matches!(
                v.setup_code,
                Some(SetupCode::Applied(_))
            ))
            .unwrap()
    );
    let retried_code = code_setup.host.take_new_tabs();
    assert_eq!(retried_code.len(), 1);
    assert_eq!(retried_code[0].1.url.as_deref(), Some(OUTLOOK));
    let state = code_setup.host.store().snapshot();
    assert_eq!(state.tabs[&renamed_code].pin, Some(TabPin::TILE));
    assert_eq!(
        state.tabs[&renamed_code].custom_title.as_deref(),
        Some("Keep Code")
    );
    assert_eq!(state.tabs[&renamed_code].pinned_url, None);
    let landed_code: Vec<_> = state.windows[&code_window]
        .tab_ids
        .iter()
        .map(|id| &state.tabs[id])
        .filter(|tab| ardia_state::pin_share::is_top_app(tab))
        .filter_map(|tab| tab.pinned_url.as_deref())
        .collect();
    assert_eq!(landed_code, [OUTLOOK]);
}

#[gpui::test]
fn rewrite_to_another_selected_site_does_not_duplicate_tile(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, None).unwrap();
    host.rewrite_new_tab_url(OUTLOOK, Some(SPOTIFY.into()));
    let setup = Setup::at_pins(cx, host, SetupMode::Quick);
    setup.click(cx, "onboarding-pin-outlook");
    setup.click(cx, "onboarding-pin-spotify");
    setup.click(cx, "onboarding-next");
    setup.finish(cx, &[OUTLOOK], &[SPOTIFY]);
}

#[gpui::test]
fn rewrite_to_earlier_selected_site_does_not_duplicate_tile(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, None).unwrap();
    host.rewrite_new_tab_url(OUTLOOK, Some(GMAIL.into()));
    let setup = Setup::at_pins(cx, host, SetupMode::Quick);
    setup.click(cx, "onboarding-pin-gmail");
    setup.click(cx, "onboarding-pin-outlook");
    setup.click(cx, "onboarding-next");
    setup.finish(cx, &[GMAIL, OUTLOOK], &[GMAIL]);
}

#[gpui::test]
fn redo_cancel_leaves_the_replacement_window_layout_alone(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    host.save_onboarding(OnboardingRecord {
        completed: true,
        ..Default::default()
    });
    let first = host.open_window(WindowKind::Main, None).unwrap();
    let second = host.open_window(WindowKind::Main, None).unwrap();
    let setup = Setup::open(cx, host);
    let previewed = setup
        .handle
        .read_with(cx, |v, _| v.target.clone())
        .unwrap()
        .unwrap();
    let replacement = if previewed == first { second } else { first };
    let store = setup.host.store().clone();
    store
        .dispatch(Action::SetTabLayout {
            window: Some(replacement.clone()),
            layout: TabLayout::Top,
        })
        .unwrap();
    assert_ne!(
        store.snapshot().tab_layout(previewed.as_str()),
        TabLayout::Top
    );
    setup
        .handle
        .update(cx, |v, _, cx| {
            assert!(v.flow.redo);
            v.change(patch(&[("tabLayout", json!("top"))]), true, cx);
        })
        .unwrap();
    assert_eq!(
        store.snapshot().tab_layout(previewed.as_str()),
        TabLayout::Top
    );
    store
        .dispatch(Action::CloseWindow { window: previewed })
        .unwrap();
    cx.run_until_parked();
    setup
        .handle
        .update(cx, |v, window, cx| {
            v.refresh_state();
            assert_eq!(v.target.as_ref(), Some(&replacement));
            v.cancel(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        store.snapshot().tab_layout(replacement.as_str()),
        TabLayout::Top
    );
}

#[gpui::test]
fn redo_cancel_restores_a_window_that_appeared_after_the_first_preview(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    host.save_onboarding(OnboardingRecord {
        completed: true,
        ..Default::default()
    });
    let setup = Setup::open(cx, host);
    let store = setup.host.store().clone();
    let preview_sidebar = |setup: &Setup, cx: &mut TestAppContext| {
        setup
            .handle
            .update(cx, |v, _, cx| {
                v.refresh_state();
                v.change(patch(&[("tabLayout", json!("sidebar"))]), true, cx);
            })
            .unwrap();
    };
    preview_sidebar(&setup, cx);
    let window = setup.host.open_window(WindowKind::Main, None).unwrap();
    store
        .dispatch(Action::SetTabLayout {
            window: Some(window.clone()),
            layout: TabLayout::Top,
        })
        .unwrap();
    cx.run_until_parked();
    preview_sidebar(&setup, cx);
    assert_eq!(
        store.snapshot().tab_layout(window.as_str()),
        TabLayout::Sidebar
    );
    setup
        .handle
        .update(cx, |v, window, cx| v.cancel(window, cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(store.snapshot().tab_layout(window.as_str()), TabLayout::Top);
}

#[gpui::test]
fn a_setup_code_layout_releases_the_previewed_window(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    host.save_onboarding(OnboardingRecord {
        completed: true,
        ..Default::default()
    });
    let first = host.open_window(WindowKind::Main, None).unwrap();
    let setup = Setup::open(cx, host);
    let store = setup.host.store().clone();
    setup
        .handle
        .update(cx, |v, _, cx| {
            v.change(patch(&[("tabLayout", json!("top"))]), true, cx)
        })
        .unwrap();
    assert_eq!(store.snapshot().tab_layout(first.as_str()), TabLayout::Top);
    let code = encode(&SetupChoices {
        settings: patch(&[("tabLayout", json!("top"))]),
        ..Default::default()
    });
    setup.click(cx, "onboarding-setup-code-link");
    cx.simulate_input(setup.handle.into(), &code);
    cx.run_until_parked();
    setup.click(cx, "onboarding-setup-apply");
    assert!(
        setup
            .handle
            .read_with(cx, |v, _| v.layout_window.is_none())
            .unwrap()
    );
    let second = setup.host.open_window(WindowKind::Main, None).unwrap();
    store
        .dispatch(Action::CloseWindow { window: first })
        .unwrap();
    cx.run_until_parked();
    setup
        .handle
        .update(cx, |v, _, cx| {
            v.refresh_state();
            v.change(patch(&[("tabLayout", json!("sidebar"))]), true, cx);
        })
        .unwrap();
    assert_eq!(
        store.snapshot().tab_layout(second.as_str()),
        TabLayout::Sidebar
    );
}
