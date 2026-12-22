use super::*;

#[test]
fn check_for_updates_from_the_menu_reaches_the_updater() {
    let store = std::sync::Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("menu-updates"),
    ));
    let engine: std::sync::Arc<dyn ardia_engine::BrowserEngine> =
        std::sync::Arc::new(ardia_engine::MockBrowserEngine::started());
    let app = crate::AppCoordinator::new(
        store,
        engine,
        crate::CoordinatorConfig {
            background: true,
            scratch: true,
            ..crate::CoordinatorConfig::default()
        },
    );
    assert!(matches!(
        app.run_command("checkForUpdates", None),
        Ok(CommandOutcome::Ran)
    ));
}

#[test]
fn menu_zoom_runs_in_the_window_so_the_zoom_bubble_shows() {
    let store = std::sync::Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("menu-zoom"),
    ));
    let engine: std::sync::Arc<dyn ardia_engine::BrowserEngine> =
        std::sync::Arc::new(ardia_engine::MockBrowserEngine::started());
    let app = crate::AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
    app.start();
    app.pump();
    let window = app.focused_window().expect("a window");
    app.dispatch_action(Action::NewTab {
        window: window.clone(),
        tab: ardia_state::NewTab {
            url: Some("https://zoom.example/".into()),
            ..ardia_state::NewTab::default()
        },
    })
    .expect("a page");
    app.pump();
    for command in ["zoomIn", "zoomOut", "zoomReset"] {
        assert!(
            matches!(app.run_command(command, None), Ok(CommandOutcome::ForUi)),
            "{command} from the menu goes to the window, as the old app's zoomStep reported a user zoom"
        );
        let shown = app
            .store()
            .snapshot()
            .window(window.as_str())
            .and_then(|w| w.chrome.popover.clone());
        assert_eq!(shown, Some(Popover::Custom(format!("command:{command}"))));
        app.dispatch_action(Action::SetPopover {
            window: window.clone(),
            popover: None,
        })
        .expect("cleared");
    }
}

#[test]
fn profiles_cycle_in_both_directions() {
    let mut state = BrowserState::from_session(
        ardia_state::persistence::session::SessionData::fresh(Default::default()),
        1,
    );
    let ids = ardia_state::ids::IdGen::with_launch("menu");
    state
        .apply(
            Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            },
            2,
            &ids,
        )
        .unwrap();
    let first = state.profile_order[0].clone();
    let second = state.profile_order[1].clone();
    assert_eq!(profile_neighbor(&state, &first, 1), Some(second.clone()));
    assert_eq!(profile_neighbor(&state, &first, -1), Some(second.clone()));
    assert_eq!(profile_neighbor(&state, &second, 1), Some(first));
}

#[test]
fn history_lists_the_tab_whose_close_switched_the_window_to_another_profile() {
    let mut state = BrowserState::from_session(
        ardia_state::persistence::session::SessionData::fresh(Default::default()),
        1,
    );
    let ids = ardia_state::ids::IdGen::with_launch("menu-switch");
    let mut now = 1;
    let mut act = |state: &mut BrowserState, action: Action| {
        now += 1_000;
        state.apply(action, now, &ids).expect("the action applies")
    };
    let window = act(
        &mut state,
        Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: None,
            frame: None,
        },
    )
    .window
    .expect("a window");
    let personal = state.windows[&window].profile_id.clone();
    act(
        &mut state,
        Action::NewTab {
            window: window.clone(),
            tab: ardia_state::NewTab {
                url: Some("https://personal.example/".into()),
                ..ardia_state::NewTab::default()
            },
        },
    );
    let work = act(
        &mut state,
        Action::CreateProfile {
            name: "Work".into(),
            color: None,
            icon: None,
        },
    )
    .profile
    .expect("a profile");
    act(
        &mut state,
        Action::SwitchProfile {
            window: window.clone(),
            profile: work,
        },
    );
    act(
        &mut state,
        Action::NewTab {
            window: window.clone(),
            tab: ardia_state::NewTab {
                url: Some("https://video.example/".into()),
                ..ardia_state::NewTab::default()
            },
        },
    );
    let grouped: Vec<TabId> = ["https://one.example/", "https://two.example/"]
        .into_iter()
        .filter_map(|url| {
            act(
                &mut state,
                Action::NewTab {
                    window: window.clone(),
                    tab: ardia_state::NewTab {
                        url: Some(url.into()),
                        ..ardia_state::NewTab::default()
                    },
                },
            )
            .tab
        })
        .collect();
    act(
        &mut state,
        Action::CreateGroup {
            tabs: grouped,
            name: "Trip".into(),
        },
    );
    let group = state
        .groups
        .values()
        .find(|g| g.window_id == window)
        .map(|g| g.id.clone())
        .expect("a group");
    act(&mut state, Action::CloseGroup { group });
    let work_tabs: Vec<TabId> = state
        .view_tabs(window.as_str(), None)
        .iter()
        .map(|t| t.id.clone())
        .collect();
    act(
        &mut state,
        Action::CloseTabs {
            tabs: work_tabs,
            last_closes_window: true,
        },
    );
    assert_eq!(state.windows[&window].profile_id, personal);
    let video = state
        .closed
        .tabs
        .iter()
        .find(|c| c.tab.url == "https://video.example/")
        .map(|c| c.id.clone())
        .expect("the closed video");
    assert!(
        recently_closed_in(&state, Some(&window))
            .iter()
            .any(|(id, _)| *id == video)
    );
    let trip = state
        .closed
        .groups
        .iter()
        .find(|g| g.group.name == "Trip")
        .map(|g| g.id.clone())
        .expect("the closed group");
    assert!(
        recently_closed_groups_in(&state, Some(&window))
            .iter()
            .any(|(id, _)| *id == trip),
        "History's closed groups offer what ⇧⌘T and Clear see"
    );
}

pub(crate) fn routed_app() -> std::sync::Arc<crate::AppCoordinator> {
    let store = std::sync::Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("menu-routes"),
    ));
    let engine: std::sync::Arc<dyn ardia_engine::BrowserEngine> =
        std::sync::Arc::new(ardia_engine::MockBrowserEngine::started());
    let app = crate::AppCoordinator::new(
        store,
        engine,
        crate::CoordinatorConfig {
            background: true,
            scratch: true,
            ..crate::CoordinatorConfig::default()
        },
    );
    app.start();
    app.pump();
    let window = app.focused_window().expect("a window");
    app.dispatch_action(Action::NewTab {
        window,
        tab: ardia_state::NewTab {
            url: Some("https://routes.example/".into()),
            ..ardia_state::NewTab::default()
        },
    })
    .expect("a page");
    app.pump();
    app
}

pub(crate) fn unrouted(result: &Result<CommandOutcome, String>) -> bool {
    matches!(result, Err(problem) if problem.ends_with("isn't a command") || problem.ends_with("has no handler here"))
}

#[test]
fn every_command_reaches_a_handler_and_app_commands_never_bounce_to_the_window() {
    use ardia_ui::window::command_home::{CommandHome, home};
    let app = routed_app();
    let mut dead = Vec::new();
    let mut bounced = Vec::new();
    for command in Command::ALL.iter().copied() {
        if matches!(command, Command::Quit) || home(command) == CommandHome::Platform {
            continue;
        }
        let id = command.id();
        let result = app.run_command(id, command.spec().variants.first().map(|v| v.arg));
        if let Some(reason) = command.refusal() {
            assert_eq!(result, Err(reason.to_owned()), "{id}");
            continue;
        }
        if unrouted(&result) {
            dead.push(id);
        }
        if home(command) == CommandHome::App && matches!(result, Ok(CommandOutcome::ForUi)) {
            bounced.push(id);
        }
        if let Some(window) = app.focused_window() {
            app.dispatch_quietly(Action::SetPopover {
                window,
                popover: None,
            });
        }
        app.pump();
    }
    assert!(dead.is_empty(), "commands with no handler: {dead:?}");
    assert!(
        bounced.is_empty(),
        "app commands sent back to the window, which would loop: {bounced:?}"
    );
}

#[test]
fn a_command_this_platform_refuses_says_why_on_every_route() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let app = routed_app();
    let listed = crate::control_tabs::commands_listing();
    let listed: Vec<&str> = listed
        .as_array()
        .expect("a list")
        .iter()
        .filter_map(|command| command["id"].as_str())
        .collect();
    let mut refused = 0;
    for command in Command::ALL.iter().copied() {
        let Some(reason) = command.refusal() else {
            continue;
        };
        refused += 1;
        let id = command.id();
        app.take_effects();
        assert_eq!(app.run_command(id, None), Err(reason.to_owned()), "{id}");
        assert_eq!(
            app.run_menu_command(id, None),
            Err(reason.to_owned()),
            "{id}"
        );
        assert!(app.take_effects().is_empty(), "{id} had an effect");
        assert!(!app.command_enabled(id, None), "{id}");
        assert!(!listed.contains(&id), "{id}");
        let answer = crate::control_methods::runnable_command(id).expect_err(id);
        assert_eq!(answer.code, "refused", "{id}");
        assert!(answer.message.contains(reason), "{id}: {}", answer.message);
        let launch = crate::config_settings::launch_action_problem(id).expect(id);
        assert!(launch.contains(reason), "{id}: {launch}");
    }
    assert!(refused > 0);
}

#[test]
fn copy_last_freeze_copies_what_was_recorded() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let app = routed_app();
    app.take_effects();
    assert_eq!(
        app.run_command("copyLastFreeze", None),
        Ok(CommandOutcome::Ran)
    );
    let copied = app
        .take_effects()
        .into_iter()
        .find_map(|effect| match effect {
            crate::coordinator::ShellEffect::Copy(text) => Some(text),
            _ => None,
        })
        .expect("copied text");
    let (version, report) = copied.split_once('\n').expect("a version, then a report");
    assert_eq!(
        version,
        format!("Ardia {}", crate::cli::current_app_version())
    );
    let whole = match report.split_once('\n') {
        Some((froze, fields)) => {
            froze.starts_with("The main thread froze for ")
                && froze.ends_with(" s ago")
                && serde_json::from_str::<serde_json::Value>(fields).is_ok()
        }
        None => {
            report == crate::app_commands::NO_FREEZES
                || (report.starts_with("No freeze ") && report.ends_with(" ms."))
        }
    };
    assert!(whole, "{copied}");
}

#[test]
fn chrome_command_reports_false_engine_result_as_not_run() {
    let app = routed_app();
    let window = app.focused_window();
    assert_eq!(
        app.chrome_command(window.clone(), IDC_TASK_MANAGER),
        Ok(CommandOutcome::Ran)
    );
    assert!(app.chrome_command(window, 0).is_err());
}
