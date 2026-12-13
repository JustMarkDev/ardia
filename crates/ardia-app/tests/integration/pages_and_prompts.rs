#![cfg_attr(not(unix), allow(unused_imports))]

use std::io::Cursor;
use std::path::PathBuf;

use ardia_app::menu_bridge::{IDC_INSTALL_PWA, IDC_OPEN_IN_PWA_WINDOW, IDC_PRINT, IDC_SAVE_PAGE};
use ardia_engine::mock::MockCall;
use ardia_engine::{BrowserEngine, EngineEvent, TabAction};
use ardia_state::TabId;
use ardia_state::actions::{Action, NewTab};
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::WindowKind;
use ardia_theme::IconTheme;
use ardia_ui::UiHost;

use crate::common::Harness;

impl Harness {
    fn close(&self, tab: &TabId) {
        self.app
            .dispatch_action(Action::CloseTabs {
                tabs: vec![tab.clone()],
                last_closes_window: false,
            })
            .unwrap();
        self.pump();
    }
}

fn png(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
    let image = image::RgbaImage::from_fn(width, height, |_, _| image::Rgba(rgba));
    let mut out = Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

#[test]
fn a_page_that_asks_before_closing_stays_or_goes_on_the_answer() {
    let h = Harness::new("pages");
    let window = h.window();
    let tab = h.open(&window, "https://draft.example/");
    let live = h.live(&tab);
    h.engine.set_asks_before_leaving(live, true).unwrap();

    h.close(&tab);
    assert_eq!(h.engine.leave_prompts(), vec![live], "the page asks");
    assert!(h.state().tab(tab.as_str()).is_some(), "nothing closes yet");
    assert!(h.engine.answer_leave_prompt(live, false));
    h.pump();
    assert!(h.state().tab(tab.as_str()).is_some(), "Stay keeps the tab");
    assert!(h.engine.live_tabs().contains(&live));

    h.close(&tab);
    assert_eq!(h.engine.leave_prompts(), vec![live], "it asks again");
    assert!(h.engine.answer_leave_prompt(live, true));
    h.pump();
    assert!(
        h.state().tab(tab.as_str()).is_none(),
        "Leave closes the tab"
    );
    assert!(!h.engine.live_tabs().contains(&live));
}

#[test]
fn closing_a_background_tab_with_beforeunload_never_steals_focus_when_no_dialog_opens() {
    let h = Harness::new("pages");
    let window = h.window();
    let front = h.open(&window, "https://browsing.example/");
    let other = h.open(&window, "https://other.example/");
    let work = h
        .app
        .dispatch_action(Action::CreateProfile {
            name: "Work".into(),
            color: None,
            icon: None,
        })
        .unwrap()
        .profile
        .unwrap();
    let bg_same = h
        .app
        .dispatch_action(Action::NewTab {
            window: window.clone(),
            tab: NewTab {
                url: Some("https://gmail.example/".into()),
                background: true,
                ..NewTab::default()
            },
        })
        .unwrap()
        .tab
        .unwrap();
    let bg_other_profile = h
        .app
        .dispatch_action(Action::NewTab {
            window: window.clone(),
            tab: NewTab {
                url: Some("https://claude.example/".into()),
                profile: Some(work),
                background: true,
                ..NewTab::default()
            },
        })
        .unwrap()
        .tab
        .unwrap();
    h.app
        .dispatch_action(Action::ActivateTab { tab: front.clone() })
        .unwrap();
    h.pump();

    let default_profile = h
        .state()
        .window(window.as_str())
        .unwrap()
        .profile_id
        .clone();
    let bg_same_live = h.live(&bg_same);
    let bg_other_live = h.live(&bg_other_profile);
    h.engine
        .set_asks_before_leaving(bg_same_live, true)
        .unwrap();
    h.engine
        .set_asks_before_leaving(bg_other_live, true)
        .unwrap();
    h.engine.take_calls();

    h.close(&bg_same);
    assert_eq!(h.engine.leave_prompts(), vec![bg_same_live]);
    assert_eq!(
        h.state().active_tab(window.as_str()).map(|t| t.id.clone()),
        Some(front.clone()),
        "closing a background tab never pre-activates it before a dialog opens"
    );
    h.close(&bg_same);
    assert_eq!(
        h.state().active_tab(window.as_str()).map(|t| t.id.clone()),
        Some(front),
        "a repeated close while beforeunload is still silent never steals focus"
    );
    h.app
        .dispatch_action(Action::ActivateTab { tab: other.clone() })
        .unwrap();
    h.pump();
    assert!(h.engine.answer_leave_prompt(bg_same_live, true));
    h.pump();
    assert!(h.state().tab(bg_same.as_str()).is_none());
    assert_eq!(
        h.state().active_tab(window.as_str()).map(|t| t.id.clone()),
        Some(other.clone()),
        "finishing a silent background close never yanks the user back to an older tab"
    );

    h.close(&bg_other_profile);
    assert_eq!(h.engine.leave_prompts(), vec![bg_other_live]);
    assert_eq!(
        h.state().active_tab(window.as_str()).map(|t| t.id.clone()),
        Some(other.clone()),
        "closing a background tab in another profile keeps the current tab active"
    );
    assert_eq!(
        h.state().window(window.as_str()).unwrap().profile_id,
        default_profile,
        "closing a background tab in another profile never switches the window's profile"
    );
    assert!(h.engine.answer_leave_prompt(bg_other_live, true));
    h.pump();
    assert!(h.state().tab(bg_other_profile.as_str()).is_none());
    assert_eq!(
        h.state().active_tab(window.as_str()).map(|t| t.id.clone()),
        Some(other)
    );
    assert_eq!(
        h.state().window(window.as_str()).unwrap().profile_id,
        default_profile
    );
}

#[test]
fn a_real_beforeunload_dialog_activates_the_tab_and_restores_the_front_tab_on_leave() {
    let h = Harness::new("pages");
    let window = h.window();
    let front = h.open(&window, "https://browsing.example/");
    let work = h
        .app
        .dispatch_action(Action::CreateProfile {
            name: "Work".into(),
            color: None,
            icon: None,
        })
        .unwrap()
        .profile
        .unwrap();
    let draft = h
        .app
        .dispatch_action(Action::NewTab {
            window: window.clone(),
            tab: NewTab {
                url: Some("https://draft.example/".into()),
                profile: Some(work.clone()),
                background: true,
                ..NewTab::default()
            },
        })
        .unwrap()
        .tab
        .unwrap();
    h.pump();
    let default_profile = h
        .state()
        .window(window.as_str())
        .unwrap()
        .profile_id
        .clone();
    let draft_live = h.live(&draft);
    h.engine.set_asks_before_leaving(draft_live, true).unwrap();

    h.close(&draft);
    assert_eq!(h.engine.leave_prompts(), vec![draft_live]);
    assert_eq!(
        h.state().active_tab(window.as_str()).map(|t| t.id.clone()),
        Some(front.clone())
    );

    h.engine.emit(EngineEvent::ActivationRequested {
        tab: draft_live,
        reason: "page".into(),
        from_other_app: false,
    });
    h.pump();
    assert_eq!(
        h.state().active_tab(window.as_str()).map(|t| t.id.clone()),
        Some(draft.clone()),
        "a real beforeunload dialog brings its tab forward"
    );
    assert_eq!(h.state().window(window.as_str()).unwrap().profile_id, work);

    h.app
        .dispatch_action(Action::ActivateTab { tab: front.clone() })
        .unwrap();
    h.pump();
    h.close(&draft);
    assert_eq!(
        h.state().active_tab(window.as_str()).map(|t| t.id.clone()),
        Some(draft.clone()),
        "re-closing a tab with an active dialog brings it forward again"
    );

    assert!(h.engine.answer_leave_prompt(draft_live, false));
    h.pump();
    assert!(h.state().tab(draft.as_str()).is_some());
    assert_eq!(
        h.state().active_tab(window.as_str()).map(|t| t.id.clone()),
        Some(draft.clone()),
        "Stay leaves the prompting tab focused"
    );

    h.app
        .dispatch_action(Action::ActivateTab { tab: front.clone() })
        .unwrap();
    h.pump();
    h.close(&draft);
    h.engine.emit(EngineEvent::ActivationRequested {
        tab: draft_live,
        reason: "page".into(),
        from_other_app: false,
    });
    h.pump();
    assert_eq!(
        h.state().active_tab(window.as_str()).map(|t| t.id.clone()),
        Some(draft.clone())
    );
    assert!(h.engine.answer_leave_prompt(draft_live, true));
    h.pump();
    assert!(h.state().tab(draft.as_str()).is_none());
    assert_eq!(
        h.state().active_tab(window.as_str()).map(|t| t.id.clone()),
        Some(front),
        "Leave restores the tab the user was browsing before the dialog appeared"
    );
    assert_eq!(
        h.state().window(window.as_str()).unwrap().profile_id,
        default_profile
    );
}

#[test]
fn closing_both_again_brings_forward_the_tab_whose_dialog_is_open_not_a_silent_one() {
    let h = Harness::new("pages");
    let window = h.window();
    let front = h.open(&window, "https://browsing.example/");
    let open_background = |url: &str| {
        h.app
            .dispatch_action(Action::NewTab {
                window: window.clone(),
                tab: NewTab {
                    url: Some(url.into()),
                    background: true,
                    ..NewTab::default()
                },
            })
            .unwrap()
            .tab
            .unwrap()
    };
    let mut pair = [
        open_background("https://one.example/"),
        open_background("https://two.example/"),
    ];
    pair.sort();
    let [silent, draft] = pair;
    h.app
        .dispatch_action(Action::ActivateTab { tab: front.clone() })
        .unwrap();
    h.pump();
    let silent_live = h.live(&silent);
    let draft_live = h.live(&draft);
    h.engine.set_asks_before_leaving(silent_live, true).unwrap();
    h.engine.set_asks_before_leaving(draft_live, true).unwrap();

    h.close(&silent);
    h.close(&draft);
    let mut asked = h.engine.leave_prompts();
    asked.sort();
    let mut expected = vec![silent_live, draft_live];
    expected.sort();
    assert_eq!(asked, expected);
    h.engine.emit(EngineEvent::ActivationRequested {
        tab: draft_live,
        reason: "page".into(),
        from_other_app: false,
    });
    h.pump();
    h.app
        .dispatch_action(Action::ActivateTab { tab: front.clone() })
        .unwrap();
    h.pump();
    h.app
        .dispatch_action(Action::CloseTabs {
            tabs: vec![silent.clone(), draft.clone()],
            last_closes_window: false,
        })
        .unwrap();
    h.pump();
    assert_eq!(
        h.state().active_tab(window.as_str()).map(|t| t.id.clone()),
        Some(draft.clone()),
        "the tab with the open dialog comes forward, not a silent tab still being asked"
    );

    assert!(h.engine.answer_leave_prompt(silent_live, true));
    assert!(h.engine.answer_leave_prompt(draft_live, true));
    h.pump();
    assert!(h.state().tab(silent.as_str()).is_none());
    assert!(h.state().tab(draft.as_str()).is_none());
    assert_eq!(
        h.state().active_tab(window.as_str()).map(|t| t.id.clone()),
        Some(front)
    );
}

#[test]
fn retiring_a_prompting_tab_restores_a_live_front_before_waiting_on_the_next_tab() {
    let h = Harness::new("pages");
    let window = h.window();
    let front = h.open(&window, "https://browsing.example/");
    let open_background = |url: &str| {
        h.app
            .dispatch_action(Action::NewTab {
                window: window.clone(),
                tab: NewTab {
                    url: Some(url.into()),
                    background: true,
                    ..NewTab::default()
                },
            })
            .unwrap()
            .tab
            .unwrap()
    };
    let first = open_background("https://first.example/");
    let second = open_background("https://second.example/");
    h.pump();
    let first_live = h.live(&first);
    let second_live = h.live(&second);
    h.engine.set_asks_before_leaving(first_live, true).unwrap();
    h.engine.set_asks_before_leaving(second_live, true).unwrap();

    h.app
        .dispatch_action(Action::CloseTabs {
            tabs: vec![first.clone(), second.clone()],
            last_closes_window: false,
        })
        .unwrap();
    h.pump();
    assert_eq!(h.engine.leave_prompts(), vec![first_live]);
    h.engine.emit(EngineEvent::ActivationRequested {
        tab: first_live,
        reason: "page".into(),
        from_other_app: false,
    });
    h.pump();
    assert_eq!(
        h.state().active_tab(window.as_str()).map(|t| t.id.clone()),
        Some(first.clone())
    );

    assert!(h.engine.answer_leave_prompt(first_live, true));
    h.pump();
    assert_eq!(h.engine.leave_prompts(), vec![second_live]);
    assert_eq!(
        h.state().active_tab(window.as_str()).map(|t| t.id.clone()),
        Some(front.clone()),
        "retiring the prompting tab restores the surviving front while the next tab is asked silently"
    );

    assert!(h.engine.answer_leave_prompt(second_live, true));
    h.pump();
    assert!(h.state().tab(first.as_str()).is_none());
    assert!(h.state().tab(second.as_str()).is_none());
    assert_eq!(
        h.state().active_tab(window.as_str()).map(|t| t.id.clone()),
        Some(front.clone())
    );

    h.app
        .dispatch_action(Action::UpdateSettings {
            patch: SettingsPatch(vec![(
                "afterClosingTab".into(),
                serde_json::json!("tabAbove"),
            )]),
            from_sync: false,
        })
        .unwrap();
    let active_first = h.open(&window, "https://active-first.example/");
    let _below = open_background("https://below.example/");
    let next_second = open_background("https://next-second.example/");
    h.pump();
    let active_first_live = h.live(&active_first);
    let next_second_live = h.live(&next_second);
    h.engine
        .set_asks_before_leaving(active_first_live, true)
        .unwrap();
    h.engine
        .set_asks_before_leaving(next_second_live, true)
        .unwrap();
    h.app
        .dispatch_action(Action::CloseTabs {
            tabs: vec![active_first.clone(), next_second.clone()],
            last_closes_window: false,
        })
        .unwrap();
    h.pump();
    assert!(h.engine.answer_leave_prompt(active_first_live, true));
    h.pump();
    assert_eq!(h.engine.leave_prompts(), vec![next_second_live]);
    assert_eq!(
        h.state().active_tab(window.as_str()).map(|t| t.id.clone()),
        Some(front.clone()),
        "retiring an active tab with no saved front follows after_closing_tab while the next tab waits"
    );
    assert!(h.engine.answer_leave_prompt(next_second_live, true));
    h.pump();
    assert!(h.state().tab(active_first.as_str()).is_none());
    assert!(h.state().tab(next_second.as_str()).is_none());
    assert_eq!(
        h.state().active_tab(window.as_str()).map(|t| t.id.clone()),
        Some(front)
    );
}

#[test]
fn a_window_with_tabs_stays_open_while_its_warning_is_unanswered() {
    let h = Harness::new("pages");
    let first = h.window();
    h.app
        .dispatch_action(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: Some("https://one.example/".into()),
            frame: None,
        })
        .unwrap();
    h.pump();
    let second = h
        .windows(WindowKind::Main)
        .into_iter()
        .find(|window| *window != first)
        .expect("a second window");
    h.open(&second, "https://two.example/");
    h.app.request_window_close(second.clone());
    h.pump();
    assert!(
        h.state().window(second.as_str()).is_some(),
        "a warning that can't be shown never closes the window"
    );
    h.app
        .dispatch_action(Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new()
                .set("warnBeforeClosingWindow", false),
            from_sync: false,
        })
        .unwrap();
    h.app.request_window_close(second.clone());
    h.pump();
    assert!(
        h.state().window(second.as_str()).is_none(),
        "with the warning off the window closes"
    );
}

#[test]
fn a_window_whose_page_asks_before_closing_stays_or_goes_on_the_answer() {
    let h = Harness::new("pages");
    let first = h.window();
    h.app
        .dispatch_action(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: Some("https://other.example/".into()),
            frame: None,
        })
        .unwrap();
    h.pump();
    let second = h
        .windows(WindowKind::Main)
        .into_iter()
        .find(|window| *window != first)
        .expect("a second window");
    let tab = h.open(&second, "https://upload.example/");
    let live = h.live(&tab);
    h.engine.set_asks_before_leaving(live, true).unwrap();
    h.app
        .dispatch_action(Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new()
                .set("warnBeforeClosingWindow", false),
            from_sync: false,
        })
        .unwrap();

    h.app.request_window_close(second.clone());
    h.pump();
    assert_eq!(h.engine.leave_prompts(), vec![live]);
    assert!(h.engine.answer_leave_prompt(live, false));
    h.pump();
    assert!(
        h.state().window(second.as_str()).is_some(),
        "Stay keeps the window"
    );
    assert!(h.state().tab(tab.as_str()).is_some());

    h.app.request_window_close(second.clone());
    h.pump();
    assert_eq!(h.engine.leave_prompts(), vec![live]);
    assert!(h.engine.answer_leave_prompt(live, true));
    h.pump();
    assert!(
        h.state().window(second.as_str()).is_none(),
        "Leave closes the window"
    );
    assert!(h.state().window(first.as_str()).is_some());
}

#[test]
fn duplicating_a_large_group_opens_only_the_copy_that_is_activated() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let h = Harness::new("duplicate-group");
    let window = h.window();
    let tabs = (0..48)
        .map(|i| h.open(&window, &format!("https://reading.example/{i}")))
        .collect();
    let group = h
        .act(Action::CreateGroup {
            tabs,
            name: "Reading".into(),
        })
        .group
        .unwrap();
    let active = h.active(&window);
    let before = h.engine.live_tabs();
    let history = h.state().history.clone();
    let events = h.engine.subscribe();
    let inserted = || {
        events
            .drain()
            .into_iter()
            .filter_map(|event| match event {
                EngineEvent::TabInserted { tab, .. } => Some(tab),
                _ => None,
            })
            .collect::<Vec<_>>()
    };

    let copy = h.act(Action::DuplicateGroup { group }).group.unwrap();
    let copies = h.state().groups[&copy].tab_ids.clone();
    assert_eq!(copies.len(), 48);
    assert_eq!(h.active(&window), active);
    assert!(inserted().is_empty());
    assert_eq!(h.engine.live_tabs(), before);
    assert_eq!(h.state().history, history);
    assert!(copies.iter().all(|id| h.app.engine_tab(id).is_none()));

    let chosen = &copies[23];
    let url = h.url(chosen);
    h.act(Action::ActivateTab {
        tab: chosen.clone(),
    });
    let live = h.live(chosen);
    assert_eq!(inserted(), [live]);
    assert_eq!(h.engine.live_tabs().len(), before.len() + 1);
    assert_eq!(h.engine.tab_info(live).unwrap().url, url);
}

#[test]
fn internal_pages_never_reach_the_engine() {
    let h = Harness::new("pages");
    let window = h.window();
    let tab = h.open(&window, "https://news.example/");
    h.app
        .dispatch_action(Action::Navigate {
            tab: tab.clone(),
            input: "ardia://history".into(),
        })
        .unwrap();
    h.pump();
    let listed = h.state().tab(tab.as_str()).unwrap().clone();
    assert_eq!(listed.url, "ardia://history");
    assert_eq!(listed.title, "History");
    assert!(listed.live.navigation.is_none() && !listed.live.loading);
    assert!(listed.live.can_go_back, "the web page waits underneath");

    let live = h.live(&tab);
    h.engine.emit(EngineEvent::TitleChanged {
        tab: live,
        title: "Late title".into(),
    });
    h.engine.emit(EngineEvent::UrlChanged {
        tab: live,
        url: "https://news.example/".into(),
    });
    h.pump();
    assert_eq!(
        h.url(&tab),
        "ardia://history",
        "stale page events are ignored"
    );

    h.app.send(ardia_ui::HostCommand::GoBack(tab.clone()));
    h.pump();
    assert_eq!(h.url(&tab), "https://news.example/");
    assert_eq!(
        h.loads(),
        Vec::<String>::new(),
        "going back reuses the page"
    );

    let progress = "ardia://plugin/reading/progress";
    let plugin = h.open(&window, progress);
    assert_eq!(h.url(&plugin), progress);
    assert_eq!(h.engine.tab_info(h.live(&plugin)).unwrap().url, "");

    let bookmarks = h.open(&window, "ardia://bookmarks");
    assert_eq!(h.url(&bookmarks), "ardia://bookmarks");
    assert_eq!(
        h.engine.tab_info(h.live(&bookmarks)).unwrap().url,
        "",
        "the engine tab under an internal page stays blank"
    );
    h.app
        .dispatch_action(Action::Navigate {
            tab: bookmarks.clone(),
            input: "https://after.example/".into(),
        })
        .unwrap();
    h.pump();
    assert_eq!(h.url(&bookmarks), "https://after.example/");
    assert!(
        h.loads()
            .iter()
            .all(|url| !url.starts_with("ardia://") && !url.starts_with("chrome://"))
    );
}

#[test]
fn history_and_bookmarks_open_from_the_menu_without_duplicates() {
    let h = Harness::new("pages");
    let window = h.window();
    h.open(&window, "https://a.example/");
    h.app.run_command("showHistory", None).unwrap();
    h.pump();
    let history = h.state().active_tab(window.as_str()).unwrap().id.clone();
    assert_eq!(h.url(&history), "ardia://history");
    h.open(&window, "https://b.example/");
    h.app.run_command("showHistory", None).unwrap();
    h.pump();
    assert_eq!(
        h.state().active_tab(window.as_str()).unwrap().id,
        history,
        "the open History tab comes forward"
    );
    let count = h.state().tabs.len();
    h.app.run_command("manageBookmarks", None).unwrap();
    h.pump();
    assert_eq!(h.state().tabs.len(), count + 1);
    let active = h.state().active_tab(window.as_str()).unwrap().url.clone();
    assert_eq!(active, "ardia://bookmarks");
}

#[test]
#[cfg(unix)]
fn open_file_print_and_save_go_through_the_engine() {
    let h = Harness::new("pages");
    let window = h.window();
    let tab = h.open(&window, "https://doc.example/");
    let live = h.live(&tab);
    h.engine.set_chosen_files([
        PathBuf::from("/tmp/ardia notes.html"),
        PathBuf::from("relative.txt"),
    ]);
    h.app.run_command("openFile", None).unwrap();
    h.pump();
    assert!(
        h.engine
            .calls()
            .contains(&MockCall::ChooseFilesToOpen(None))
    );
    let opened: Vec<String> = h.state().tabs.values().map(|t| t.url.clone()).collect();
    assert!(opened.contains(&"file:///tmp/ardia%20notes.html".to_owned()));
    assert!(opened.iter().all(|url| !url.contains("relative")));

    h.app
        .dispatch_action(Action::ActivateTab { tab: tab.clone() })
        .unwrap();
    h.pump();
    h.app.run_command("print", None).unwrap();
    h.app.run_command("savePage", None).unwrap();
    h.app.run_command("installPageAsApp", None).unwrap();
    let actions: Vec<TabAction> = h
        .engine
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            MockCall::TabAction(at, action) if at == live => Some(action),
            _ => None,
        })
        .collect();
    assert!(actions.contains(&TabAction::ExecuteChromeCommand { command: IDC_PRINT }));
    assert!(actions.contains(&TabAction::ExecuteChromeCommand {
        command: IDC_SAVE_PAGE
    }));
    assert!(actions.contains(&TabAction::ExecuteChromeCommand {
        command: IDC_INSTALL_PWA
    }));

    h.app
        .dispatch_action(Action::Navigate {
            tab,
            input: "ardia://history".into(),
        })
        .unwrap();
    h.pump();
    assert!(h.app.run_command("print", None).is_err());
}

#[test]
fn open_in_app_sends_the_pwa_window_command() {
    let h = Harness::new("pages");
    let window = h.window();
    let tab = h.open(&window, "https://www.youtube.com/watch?v=1");
    let live = h.live(&tab);
    h.pump();
    h.app.run_command("openInApp", None).unwrap();
    h.pump();
    let reparented = h
        .engine
        .calls()
        .into_iter()
        .filter(|call| {
            matches!(
                call,
                MockCall::TabAction(at, TabAction::ExecuteChromeCommand { command })
                    if *at == live && *command == IDC_OPEN_IN_PWA_WINDOW
            )
        })
        .count();
    assert_eq!(reparented, 1, "the tab is reparented into its app window");
    let engine_window = h.app.engine_window(&window).unwrap();
    h.engine.emit(EngineEvent::TabRemoved {
        window: engine_window,
        tab: live,
    });
    h.pump();
    assert!(
        h.state().tab(tab.as_str()).is_none(),
        "a reparented tab leaves Ardia's tab strip"
    );
    assert!(
        h.app.engine_tab(&tab).is_none(),
        "a reparented tab is unbound from the engine"
    );
}

#[test]
fn remote_favicons_load_once_and_skip_private_windows() {
    let h = Harness::new("pages");
    let window = h.window();
    let icon = "https://cdn.example/favicon.png";
    h.engine.set_icon(icon, png(16, 16, [220, 20, 20, 255]));
    let tab = h.open(&window, "https://site.example/");
    let profile = h.state().tab(tab.as_str()).unwrap().profile_id.clone();
    assert!(h.app.favicon_image(&profile, icon).is_none());
    h.engine.emit(EngineEvent::FaviconChanged {
        tab: h.live(&tab),
        url: Some(icon.into()),
    });
    h.pump();
    assert!(h.app.favicon_image(&profile, icon).is_some());
    assert!(matches!(
        h.app.icon_theme_for(tab),
        Some(IconTheme::Template { .. })
    ));
    let other = h.open(&window, "https://site.example/two");
    h.engine.emit(EngineEvent::FaviconChanged {
        tab: h.live(&other),
        url: Some(icon.into()),
    });
    h.pump();
    let fetched = |url: &str| {
        h.engine
            .icon_fetches()
            .iter()
            .filter(|(_, fetched)| fetched == url)
            .count()
    };
    assert_eq!(fetched(icon), 1, "the icon is fetched once");

    let history_icon = "https://history.example/icon.png";
    h.engine.set_icon(history_icon, png(8, 8, [0, 0, 200, 255]));
    assert!(h.app.favicon_image(&profile, history_icon).is_none());
    h.pump();
    assert!(
        h.app.favicon_image(&profile, history_icon).is_some(),
        "a list row's icon arrives after a pump"
    );

    h.app
        .dispatch_action(Action::OpenWindow {
            kind: WindowKind::Incognito,
            profile: None,
            url: Some("https://private.example/".into()),
            frame: None,
        })
        .unwrap();
    h.pump();
    let private_window = h.windows(WindowKind::Incognito)[0].clone();
    let private = h
        .state()
        .active_tab(private_window.as_str())
        .unwrap()
        .clone();
    let secret_icon = "https://private.example/icon.png";
    h.engine.set_icon(secret_icon, png(8, 8, [0, 200, 0, 255]));
    h.engine.emit(EngineEvent::FaviconChanged {
        tab: h.live(&private.id),
        url: Some(secret_icon.into()),
    });
    h.pump();
    assert!(
        h.app
            .favicon_image(&private.profile_id, secret_icon)
            .is_none()
    );
    h.pump();
    assert_eq!(fetched(secret_icon), 0, "private windows never fetch icons");
    assert_eq!(
        h.app.icon_theme_for(private.id.clone()),
        Some(IconTheme::Default)
    );

    let broken = "https://broken.example/x.ico";
    h.engine.set_icon(broken, b"<html>404</html>".to_vec());
    assert!(h.app.favicon_image(&profile, broken).is_none());
    h.pump();
    assert!(h.app.favicon_image(&profile, broken).is_none());
    h.pump();
    assert_eq!(
        fetched(broken),
        1,
        "a failed icon isn't refetched right away"
    );
}
