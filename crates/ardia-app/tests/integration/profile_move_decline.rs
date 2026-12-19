use std::path::Path;
use std::sync::Arc;

use ardia_state::actions::{Action, NewTab};
use ardia_state::windows::WindowKind;
use ardia_state::{ProfileId, WindowId};

use crate::common::Harness;

fn answer_next_dialog(dir: &Path, pick: &str) {
    std::fs::write(dir.join("dialog.json.pick"), pick).expect("pick file");
}

#[test]
fn a_declined_move_after_paging_to_another_profile_pages_back_home() {
    unsafe { std::env::set_var("ARDIA_TEST", "appDialog") };
    let dir = tempfile::tempdir().expect("data dir");
    let h = Harness::scratch("decline", dir.path());
    let window = h.window();
    let home = h.shown_profile(&window);
    let tab = h
        .act(Action::NewTab {
            window: window.clone(),
            tab: NewTab {
                url: Some("https://a.example/".into()),
                ..NewTab::default()
            },
        })
        .tab
        .expect("tab");
    let work = h
        .act(Action::CreateProfile {
            name: "Work".into(),
            color: None,
            icon: None,
        })
        .profile
        .expect("profile");
    let moving = Action::MoveTabsToProfile {
        tabs: vec![tab.clone()],
        profile: work.clone(),
        before: None,
        background: false,
    };

    h.act(Action::SwitchProfile {
        window: window.clone(),
        profile: work.clone(),
    });
    answer_next_dialog(dir.path(), "cancel");
    let _ = h.app.dispatch_action(moving.clone());
    h.pump();
    let asked: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("dialog.json")).expect("dumped"))
            .expect("json");
    assert_eq!(asked["warning"], "warnBeforeMovingTabsToProfile");
    assert_eq!(
        h.tab_profile(&tab),
        home,
        "a declined move keeps the tab home"
    );
    assert_eq!(
        h.shown_profile(&window),
        home,
        "the window pages back to the profile the tab stayed in"
    );

    answer_next_dialog(dir.path(), "cancel");
    let _ = h.app.dispatch_action(moving.clone());
    h.pump();
    assert_eq!(
        h.shown_profile(&window),
        home,
        "declining from the menu, without paging, leaves the window where it is"
    );

    h.act(Action::SwitchProfile {
        window: window.clone(),
        profile: work.clone(),
    });
    answer_next_dialog(dir.path(), "confirm");
    let _ = h.app.dispatch_action(moving);
    h.pump();
    assert_eq!(
        h.shown_profile(&window),
        work,
        "a confirmed move stays there"
    );
    assert_ne!(
        h.state().tab(tab.as_str()).map(|t| t.profile_id.clone()),
        Some(home)
    );
}

fn asked(dir: &Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(dir.join("dialog.json")).expect("dumped")).expect("json")
}

fn open_window(h: &Harness, urls: &[&str]) -> WindowId {
    let window = h
        .act(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: Some(urls[0].to_owned()),
            frame: None,
        })
        .window
        .expect("window");
    for url in &urls[1..] {
        h.act(Action::NewTab {
            window: window.clone(),
            tab: NewTab {
                url: Some((*url).to_owned()),
                ..NewTab::default()
            },
        });
    }
    window
}

#[test]
fn the_menus_close_tab_asks_before_a_windows_last_tab_closes_it() {
    unsafe { std::env::set_var("ARDIA_TEST", "appDialog") };
    let dir = tempfile::tempdir().expect("data dir");
    let h = Harness::scratch("decline", dir.path());
    let window = open_window(&h, &["https://only.example/"]);
    let tab = h.state().window(window.as_str()).expect("window").tab_ids[0].clone();
    answer_next_dialog(dir.path(), "cancel");
    h.app.run_command("closeTab", None).expect("ran");
    h.pump();
    assert_eq!(asked(dir.path())["warning"], "warnBeforeClosingLastTab");
    assert!(
        h.state().tab(tab.as_str()).is_some(),
        "cancel keeps the tab"
    );
    answer_next_dialog(dir.path(), "confirm");
    h.app.run_command("closeTab", None).expect("ran");
    h.pump();
    assert!(
        h.state().window(window.as_str()).is_none(),
        "the last tab takes its window, as the window's own Close Tab does"
    );
}

#[test]
fn the_menus_close_tab_keeps_the_window_when_the_command_bar_opens_new_tabs() {
    unsafe { std::env::set_var("ARDIA_TEST", "appDialog") };
    let dir = tempfile::tempdir().expect("data dir");
    let h = Harness::scratch("decline", dir.path());
    h.act(Action::UpdateSettings {
        patch: ardia_state::settings::SettingsPatch::new().set("newTabOpens", "commandBar"),
        from_sync: false,
    });
    let window = open_window(&h, &["https://only.example/"]);
    let tab = h.state().window(window.as_str()).expect("window").tab_ids[0].clone();
    answer_next_dialog(dir.path(), "cancel");
    h.app.run_command("closeTab", None).expect("ran");
    h.pump();
    assert!(
        h.state().tab(tab.as_str()).is_none(),
        "the last page closes without asking"
    );
    assert!(
        h.state().window(window.as_str()).is_some(),
        "the window stays open behind the Command Bar"
    );
}

#[test]
fn the_menus_close_tab_dismisses_an_open_command_bar_first() {
    let dir = tempfile::tempdir().expect("data dir");
    let h = Harness::scratch("decline", dir.path());
    let window = open_window(&h, &["https://one.example/", "https://two.example/"]);
    let tabs = h
        .state()
        .window(window.as_str())
        .expect("window")
        .tab_ids
        .len();
    h.act(Action::SetCommandBar {
        window: window.clone(),
        state: ardia_state::windows::CommandBarState {
            open: true,
            ..Default::default()
        },
    });
    h.app.run_command("closeTab", None).expect("ran");
    h.pump();
    let state = h.state();
    let shown = state.window(window.as_str()).expect("window");
    assert_eq!(shown.tab_ids.len(), tabs, "no tab closes");
    assert!(!shown.chrome.command_bar.open, "the Command Bar closes");
}

#[test]
fn moving_a_group_to_another_profile_asks_first() {
    unsafe { std::env::set_var("ARDIA_TEST", "appDialog") };
    let dir = tempfile::tempdir().expect("data dir");
    let h = Harness::scratch("decline", dir.path());
    let window = open_window(&h, &["https://a.example/", "https://b.example/"]);
    let home = h.shown_profile(&window);
    let tabs = h
        .state()
        .window(window.as_str())
        .expect("window")
        .tab_ids
        .clone();
    let group = h
        .act(Action::CreateGroup {
            tabs,
            name: "Trip".into(),
        })
        .group
        .expect("group");
    let work = h
        .act(Action::CreateProfile {
            name: "Work".into(),
            color: None,
            icon: None,
        })
        .profile
        .expect("profile");
    let moving = Action::MoveGroupToProfile {
        group: group.clone(),
        profile: work.clone(),
        background: false,
        place: None,
    };
    let group_profile = |h: &Harness| {
        h.state()
            .group(group.as_str())
            .map(|g| g.profile_id.clone())
    };

    answer_next_dialog(dir.path(), "cancel");
    let _ = h.app.dispatch_action(moving.clone());
    h.pump();
    let shown = asked(dir.path());
    assert_eq!(shown["warning"], "warnBeforeMovingTabsToProfile");
    assert_eq!(shown["title"], "Move Group to Work?");
    assert_eq!(shown["confirmTitle"], "Move Group");
    assert_eq!(
        shown["message"],
        "Moving tabs between profiles could result in some data being lost."
    );
    assert_eq!(group_profile(&h), Some(home), "a declined move stays home");

    answer_next_dialog(dir.path(), "confirm");
    let _ = h.app.dispatch_action(moving);
    h.pump();
    let trips: Vec<ProfileId> = h
        .state()
        .groups
        .values()
        .filter(|g| g.name == "Trip")
        .map(|g| g.profile_id.clone())
        .collect();
    assert_eq!(trips, vec![work], "a confirmed move takes the group over");
}

fn import_two(h: &Harness, second: &str) {
    use ardia_app::import::{ImportRequest, stages_for};
    use ardia_app::import_run::ReadProfile;
    let plan = ardia_ui::host_data::ImportPlan {
        source_id: "chrome".into(),
        source_name: "Chrome".into(),
        kinds: vec!["history".into()],
        ..Default::default()
    };
    let run = h.app.begin_import(
        "Chrome",
        stages_for(&ImportRequest {
            source: plan.source_id.clone(),
            data: plan.kinds.clone(),
        }),
    );
    let read = vec![
        ReadProfile {
            name: "Person".into(),
            ..ReadProfile::default()
        },
        ReadProfile {
            name: second.into(),
            ..ReadProfile::default()
        },
    ];
    h.app.apply_import_after_asking(
        run,
        Arc::new(std::sync::atomic::AtomicBool::new(false)),
        plan,
        Ok(read),
        None,
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !h.app.import_progress().is_some_and(|p| p.finished) {
        assert!(std::time::Instant::now() < deadline, "the import finishes");
        h.pump();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn profiles_named(h: &Harness, name: &str) -> usize {
    let state = h.state();
    state
        .profile_order
        .iter()
        .filter(|id| {
            state
                .profile(id.as_str())
                .is_some_and(|p| p.name.eq_ignore_ascii_case(name))
        })
        .count()
}

#[test]
fn reimporting_a_profile_whose_name_is_taken_asks_before_making_another() {
    unsafe { std::env::set_var("ARDIA_TEST", "appDialog") };
    let dir = tempfile::tempdir().expect("data dir");
    let h = Harness::scratch("decline", dir.path());
    h.act(Action::CreateProfile {
        name: "Work".into(),
        color: None,
        icon: None,
    });
    let before = h.state().profile_order.len();

    let (replace, new) = if ardia_platform::OsKind::current().is_linux() {
        ("confirm", "cancel")
    } else {
        ("cancel", "confirm")
    };
    answer_next_dialog(dir.path(), replace);
    import_two(&h, " work ");
    let shown = asked(dir.path());
    assert_eq!(shown["title"], "Import as new profile?");
    assert_eq!(shown[format!("{new}Title")], "Import as new profile");
    assert_eq!(shown[format!("{replace}Title")], "Replace this profile");
    assert_eq!(
        h.state().profile_order.len(),
        before,
        "Replace this profile imports into the one already there"
    );
    assert_eq!(profiles_named(&h, "Work"), 1);

    std::fs::remove_file(dir.path().join("dialog.json")).expect("asked once");
    answer_next_dialog(dir.path(), new);
    import_two(&h, "Work");
    assert!(dir.path().join("dialog.json").exists(), "it asks again");
    assert_eq!(
        profiles_named(&h, "Work"),
        2,
        "Import as new profile makes one"
    );

    std::fs::remove_file(dir.path().join("dialog.json")).expect("asked");
    import_two(&h, "Elsewhere");
    assert!(
        !dir.path().join("dialog.json").exists(),
        "a free name never asks"
    );
    assert_eq!(profiles_named(&h, "Elsewhere"), 1);
}
