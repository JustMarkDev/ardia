use ardia_app::ShellEffect;
use ardia_app::app_commands::is_settings_menu_command;
use ardia_app::links::{AppLinkAction, admit_incoming_url, app_link_action};
use ardia_engine::{HostPolicy, KeyEvent, KeyEventKind, Modifiers};
use ardia_state::actions::Action;
use ardia_state::commands::Command;
use ardia_state::omnibox::url::{AppRoute, app_url_route};
use ardia_state::tabs::FindState;
use ardia_state::windows::{Popover, WindowKind};
use ardia_state::{ProfileId, TabId};
use ardia_ui::UtilityWindowKind;
use ardia_ui::settings::SettingsDestination;
use ardia_ui::settings::rows::Pane;
use ardia_ui::settings::subpages::Detail;
use ardia_ui::window::command_home::home;

use crate::common::Harness;

#[test]
fn every_internal_route_and_settings_section_resolves_and_unsafe_app_urls_are_rejected() {
    assert_eq!(app_url_route("ardia://newtab"), Some(AppRoute::NewTab));
    assert_eq!(
        app_link_action("ardia://newtab"),
        Some(AppLinkAction::NewTab)
    );
    assert_eq!(
        admit_incoming_url("ardia://newtab"),
        Some("ardia://newtab".into())
    );
    for given in [
        "chrome://newtab/",
        "chrome-native://newtab/",
        "CHROME://NEWTAB",
        "ardia://newtab/",
    ] {
        assert_eq!(app_url_route(given), Some(AppRoute::NewTab), "{given}");
        assert_eq!(
            app_link_action(given),
            Some(AppLinkAction::NewTab),
            "{given}"
        );
        assert_eq!(
            admit_incoming_url(given),
            Some("ardia://newtab".into()),
            "{given}"
        );
    }

    assert_eq!(
        app_url_route("ardia://settings"),
        Some(AppRoute::Settings(None))
    );
    assert_eq!(
        app_link_action("ardia://settings"),
        Some(AppLinkAction::Settings(None))
    );
    assert_eq!(
        admit_incoming_url("ardia://settings"),
        Some("ardia://settings".into())
    );

    for pane in Pane::ALL {
        let url = format!("ardia://settings/{}", pane.title().to_lowercase());
        assert_eq!(
            app_link_action(&url),
            Some(AppLinkAction::Settings(Some(SettingsDestination::pane(
                pane
            )))),
            "settings pane route {url}"
        );
        assert!(
            admit_incoming_url(&url).is_some(),
            "settings pane {url} is admitted"
        );
    }

    let profile = Some(ProfileId::new("work"));
    let expected_sections: &[(&str, Pane, Option<Detail>)] = &[
        ("passwords", Pane::Profiles, Some(Detail::Passwords)),
        ("addresses", Pane::Profiles, Some(Detail::Addresses)),
        ("payments", Pane::Profiles, Some(Detail::Cards)),
        ("cards", Pane::Profiles, Some(Detail::Cards)),
        ("sites", Pane::Profiles, Some(Detail::Sites)),
        ("sitesettings", Pane::Profiles, Some(Detail::Sites)),
        ("searchengines", Pane::General, Some(Detail::OtherEngines)),
        ("otherengines", Pane::General, Some(Detail::OtherEngines)),
        ("filterlists", Pane::General, Some(Detail::FilterLists)),
        ("crashdetails", Pane::General, Some(Detail::CrashDetails)),
        ("extensions", Pane::Profiles, None),
        ("people", Pane::Profiles, None),
        ("manageprofile", Pane::Profiles, None),
        ("autofill", Pane::Profiles, None),
        (
            "search",
            Pane::General,
            Some(Detail::Preferences(
                ardia_ui::settings::subpages::Preferences::Search,
            )),
        ),
        ("sync", Pane::General, None),
        ("syncsetup", Pane::General, None),
        ("privacy", Pane::General, None),
        ("airtraffic", Pane::Automations, None),
        ("livefolders", Pane::Automations, None),
        ("calendar", Pane::Automations, None),
        (
            "engines",
            Pane::Advanced,
            Some(Detail::Preferences(
                ardia_ui::settings::subpages::Preferences::WebEngine,
            )),
        ),
    ];

    for (section, expected_pane, expected_detail) in expected_sections {
        let resolved = SettingsDestination::from_section(section, profile.clone())
            .unwrap_or_else(|| panic!("section {section} must resolve"));
        assert_eq!(resolved.pane, *expected_pane, "section {section} pane");
        assert_eq!(
            resolved.detail, *expected_detail,
            "section {section} detail"
        );
        let url = format!("ardia://settings/{section}");
        match app_link_action(&url) {
            Some(AppLinkAction::Settings(Some(dispatched))) => {
                assert_eq!(dispatched.pane, *expected_pane, "{url} dispatched pane");
                assert_eq!(
                    dispatched.detail, *expected_detail,
                    "{url} dispatched detail"
                );
            }
            other => {
                panic!("app_link_action({url:?}) must return Settings(Some(...)), got {other:?}")
            }
        }
        assert!(
            admit_incoming_url(&url).is_some(),
            "admit_incoming_url must admit {url}"
        );
    }

    for engine_page in ["ardia://game", "ardia://version"] {
        assert!(matches!(
            app_url_route(engine_page),
            Some(AppRoute::Engine(_))
        ));
        assert_eq!(
            admit_incoming_url(engine_page),
            Some(engine_page.to_owned())
        );
    }

    for rejected in [
        "ardia://restart",
        "ardia://quit",
        "ardia://kill",
        "ardia://crash",
        "ardia://hang",
        "ardia://flags",
        "chrome://flags",
        "ardia://settings/cookies",
        "chrome://settings/cookies",
        "ardia://extensions",
        "chrome://extensions/shortcuts",
        "ardia://settings/nowhere",
        "ardia://settings/reset",
        "view-source:ardia://settings",
    ] {
        assert_eq!(
            admit_incoming_url(rejected),
            None,
            "{rejected} must be rejected"
        );
    }
}

#[test]
fn every_registered_command_has_a_home_and_round_trips_its_id() {
    for command in Command::ALL.iter().copied() {
        let _ = home(command);
        assert_eq!(
            Command::parse_id(command.id()),
            Some((command, None)),
            "{}",
            command.id()
        );
    }
}

#[test]
fn settings_key_menu_commands_route_to_settings_without_touching_browser_window_behind() {
    let h = Harness::new("parity");
    let window = h.window();
    let tab = h.open(&window, "https://behind-settings.example/");
    h.app.take_effects();
    h.app.follow_key_utility(Some(UtilityWindowKind::Settings));

    for command in [
        "findInPage",
        "focusCommandBar",
        "searchTabs",
        "closeTab",
        "closeWindow",
        "std:closeWindow:",
    ] {
        assert!(is_settings_menu_command(command, None));
        assert!(
            h.app.command_enabled(command, None),
            "{command} must stay enabled while Settings is key"
        );
        h.app.run_menu_command(command, None).unwrap();
        h.pump();
        let effects = h.app.take_effects();
        assert!(
            effects.contains(&ShellEffect::UtilityCommand {
                kind: UtilityWindowKind::Settings,
                command: command.to_owned(),
            }),
            "{command} must dispatch to Settings when Settings is key"
        );
        let state = h.app.store().snapshot();
        assert!(
            state.window(window.as_str()).is_some(),
            "{command} must not close the browser window behind Settings"
        );
        assert!(
            state.tab(tab.as_str()).is_some(),
            "{command} must not close the browser tab behind Settings"
        );
        assert_eq!(
            state.window(window.as_str()).unwrap().chrome.popover,
            None,
            "{command} must not open a popover on the browser window behind Settings"
        );
        assert!(
            !state.tab(tab.as_str()).unwrap().live.find.open,
            "{command} must not open the browser tab's Find bar behind Settings"
        );
    }

    h.app.follow_key_utility(None);
    h.app.run_menu_command("findInPage", None).unwrap();
    h.pump();
    assert!(
        !h.app
            .take_effects()
            .iter()
            .any(|effect| matches!(effect, ShellEffect::UtilityCommand { .. })),
        "without Settings in front, Find routes back to the browser window"
    );
    assert_eq!(
        h.app
            .store()
            .snapshot()
            .window(window.as_str())
            .unwrap()
            .chrome
            .popover,
        Some(Popover::Custom("command:findInPage".into())),
        "without Settings in front, findInPage must route to the browser window via for_ui"
    );
}

fn escape_key(modifiers: Modifiers, is_repeat: bool) -> KeyEvent {
    KeyEvent {
        kind: KeyEventKind::Down,
        key_code: 53,
        modifiers,
        characters: "\u{1b}".into(),
        characters_ignoring_modifiers: "\u{1b}".into(),
        is_repeat,
    }
}

#[test]
fn unclaimed_escape_dismisses_overlays_in_priority_order_and_ignores_modified_escape() {
    let h = Harness::new("parity");
    let window = h.window();
    let tab = h.open(&window, "https://escape-matrix.example/");
    let engine_window = h.app.engine_window(&window).expect("engine window");
    let policy = ardia_app::policy::AppPolicy::new(h.app.weak(), Vec::new());

    h.app
        .dispatch_action(Action::SetPopover {
            window: window.clone(),
            popover: Some(Popover::Downloads),
        })
        .unwrap();
    h.app
        .dispatch_action(Action::SetFind {
            tab: tab.clone(),
            find: FindState {
                open: true,
                query: "hello".into(),
                count: Some(2),
                active: 0,
                ..FindState::default()
            },
        })
        .unwrap();
    h.pump();

    for modifier in [
        Modifiers::COMMAND,
        Modifiers::SHIFT,
        Modifiers::CONTROL,
        Modifiers::OPTION,
    ] {
        assert!(
            !policy.handle_key(engine_window, &escape_key(modifier, false)),
            "modified escape {modifier:?} must not be swallowed while overlays are open"
        );
    }
    assert!(
        !policy.handle_key(engine_window, &escape_key(Modifiers::NONE, true)),
        "repeated escape must not be swallowed while overlays are open"
    );
    h.pump();
    assert_eq!(
        h.app
            .store()
            .snapshot()
            .window(window.as_str())
            .unwrap()
            .chrome
            .popover,
        Some(Popover::Downloads),
        "modified and repeated escape must leave Downloads open"
    );
    assert!(
        h.app
            .store()
            .snapshot()
            .tab(tab.as_str())
            .unwrap()
            .live
            .find
            .open,
        "modified and repeated escape must leave Find bar open"
    );

    assert!(policy.handle_key(engine_window, &escape_key(Modifiers::NONE, false)));
    h.pump();
    assert_eq!(
        h.app
            .store()
            .snapshot()
            .window(window.as_str())
            .unwrap()
            .chrome
            .popover,
        None,
        "unclaimed escape closes Downloads popover before Find bar"
    );
    assert!(
        h.app
            .store()
            .snapshot()
            .tab(tab.as_str())
            .unwrap()
            .live
            .find
            .open,
        "Find bar stays open until next Escape"
    );

    assert!(policy.handle_key(engine_window, &escape_key(Modifiers::NONE, false)));
    h.pump();
    let find = h
        .app
        .store()
        .snapshot()
        .tab(tab.as_str())
        .unwrap()
        .live
        .find
        .clone();
    assert!(!find.open, "second unclaimed escape closes Find bar");
    assert_eq!(
        find.query, "hello",
        "closing Find bar via unclaimed escape preserves the query"
    );

    let little = h
        .app
        .dispatch_action(Action::OpenWindow {
            kind: WindowKind::LittleArdia,
            profile: None,
            url: Some("https://little.example/".into()),
            frame: None,
        })
        .unwrap()
        .window
        .unwrap();
    h.pump();
    let little_engine = h.app.engine_window(&little).expect("little engine window");
    assert!(policy.handle_key(little_engine, &escape_key(Modifiers::NONE, false)));
    h.pump();
    assert!(
        h.app.store().snapshot().window(little.as_str()).is_none(),
        "unclaimed escape closes non-fullscreen Little Ardia"
    );
}

#[test]
fn the_desktop_undo_and_redo_commands_reopen_and_reclose_tabs_only_when_turned_on() {
    let h = Harness::new("parity");
    let window = h.window();
    let kept = h.open(&window, "https://kept.example/");
    let closed = h.open(&window, "https://closed.example/");
    let close = |tab: &TabId| {
        h.app
            .dispatch_action(Action::CloseTabs {
                tabs: vec![tab.clone()],
                last_closes_window: false,
            })
            .unwrap();
        h.pump();
    };
    let open_urls = || -> Vec<String> {
        let state = h.app.store().snapshot();
        state
            .view_tabs(window.as_str(), None)
            .iter()
            .map(|tab| tab.url.clone())
            .collect()
    };
    let shows_closed = || {
        open_urls()
            .iter()
            .any(|url| url == "https://closed.example/")
    };

    close(&closed);
    h.app.run_command("std:undo:", None).unwrap();
    h.pump();
    assert!(
        !shows_closed(),
        "undo leaves closed tabs alone until the setting is on"
    );

    h.app
        .dispatch_action(Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("undoReopensClosedTab", true),
            from_sync: false,
        })
        .unwrap();
    h.pump();
    h.app.run_command("std:undo:", None).unwrap();
    h.pump();
    assert!(shows_closed(), "undo reopens the closed tab");
    assert!(open_urls().iter().any(|url| url == "https://kept.example/"));

    h.app.run_command("std:redo:", None).unwrap();
    h.pump();
    assert!(!shows_closed(), "redo closes the tab undo reopened");

    h.app.run_command("std:undo:", None).unwrap();
    h.pump();
    assert!(shows_closed(), "undo reopens it again after redo");
    assert!(h.app.store().snapshot().tab(kept.as_str()).is_some());
}
