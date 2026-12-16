use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use ardia_engine::mock::MockCall;
use ardia_engine::{
    BrowserEngine, EngineEvent, EngineTabId, MockBrowserEngine, PasswordPrompt,
    PasswordPromptAction, TabCommand,
};
use ardia_state::actions::{Action, NewTab, ProfilePatch};
use ardia_state::ids::IdGen;
use ardia_state::windows::WindowKind;
use ardia_state::{ProfileId, TabId};
use serde_json::json;

use crate::webkit::services::PageMessage;
use crate::{AppCoordinator, CoordinatorConfig};

pub(crate) const LOGIN_ORIGIN: &str = "https://x.example";

static BENCHES: AtomicU64 = AtomicU64::new(0);

pub(crate) struct Bench {
    pub app: Arc<AppCoordinator>,
    pub engine: Arc<MockBrowserEngine>,
    pub tab: TabId,
    pub profile: ProfileId,
}

pub(crate) fn settle(app: &AppCoordinator) {
    for _ in 0..24 {
        if app.pump().rounds == 0 {
            break;
        }
    }
}

pub(crate) fn bench(manager: Option<&str>) -> Bench {
    let store = Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(
        format!("pwsave{}", BENCHES.fetch_add(1, Ordering::Relaxed)),
    )));
    let engine = Arc::new(MockBrowserEngine::started());
    let dyn_engine: Arc<dyn BrowserEngine> = engine.clone();
    let app = AppCoordinator::new(
        store,
        dyn_engine,
        CoordinatorConfig {
            background: true,
            scratch: true,
            ..CoordinatorConfig::default()
        },
    );
    app.set_waker(|| {});
    app.start();
    settle(&app);
    let window = app.store().snapshot().window_order[0].clone();
    let tab = app
        .dispatch_action(Action::NewTab {
            window,
            tab: NewTab {
                url: Some(format!("{LOGIN_ORIGIN}/login")),
                ..NewTab::default()
            },
        })
        .expect("opened")
        .tab
        .expect("tab");
    settle(&app);
    let profile = app
        .store()
        .snapshot()
        .tab(tab.as_str())
        .expect("listed")
        .profile_id
        .clone();
    choose_manager(&app, &profile, manager);
    app.write_profile_flag(&profile, ardia_ui::ProfileFlagKind::PasswordsOffered, true);
    Bench {
        app,
        engine,
        tab,
        profile,
    }
}

pub(crate) fn choose_manager(app: &AppCoordinator, profile: &ProfileId, manager: Option<&str>) {
    let _ = app.dispatch_action(Action::UpdateProfile {
        profile: profile.clone(),
        patch: ProfilePatch {
            password_manager: Some(manager.map(str::to_owned)),
            ..ProfilePatch::default()
        },
    });
    settle(app);
}

pub(crate) const MANAGERS: [(Option<&str>, bool); 4] = [
    (None, true),
    (Some("ardia"), true),
    (Some("none"), false),
    (Some("plugin:proton-pass"), true),
];

fn prompt(state: &str) -> PasswordPrompt {
    PasswordPrompt {
        state: state.into(),
        origin: LOGIN_ORIGIN.into(),
        username: "ann".into(),
        usernames: vec!["ann".into()],
        ..PasswordPrompt::default()
    }
}

fn dismissed(calls: &[MockCall], live: EngineTabId) -> bool {
    calls.iter().any(|call| {
        matches!(
            call,
            MockCall::Tab(
                tab,
                TabCommand::ResolvePasswordPrompt {
                    action: PasswordPromptAction::Dismiss,
                    ..
                }
            ) if *tab == live
        )
    })
}

fn shown_in_state(b: &Bench) -> usize {
    b.app
        .store()
        .snapshot()
        .tab(b.tab.as_str())
        .map_or(0, |listed| listed.live.prompts.len())
}

fn passwords_offered(b: &Bench) -> bool {
    b.app
        .engine_profile_flags(&b.profile)
        .is_some_and(|flags| flags.passwords_offered)
}

#[test]
fn chromium_save_and_update_prompts_show_only_when_ardia_keeps_passwords() {
    for (manager, shows) in MANAGERS {
        let b = bench(manager);
        let live = b.app.engine_tab(&b.tab).expect("engine tab");
        for state in ["save", "update"] {
            b.engine.take_calls();
            b.engine
                .simulate_password_prompt(live, prompt(state))
                .expect("prompt");
            settle(&b.app);
            let calls = b.engine.take_calls();
            let shown = b.app.bridge.lock().prompts.shown_password(&b.tab);
            assert_eq!(
                shown.as_ref().map(|p| p.state.as_str()),
                shows.then_some(state),
                "{manager:?} {state}"
            );
            assert_eq!(
                shown_in_state(&b),
                usize::from(shows),
                "{manager:?} {state}"
            );
            assert_eq!(dismissed(&calls, live), !shows, "{manager:?} {state}");
            assert_eq!(
                b.engine.password_prompt(live).expect("query").is_some(),
                shows,
                "{manager:?} {state}: the engine prompt is answered, never left hanging"
            );
            assert!(
                passwords_offered(&b),
                "{manager:?}: logins already saved in Ardia keep filling"
            );
        }
    }
}

#[test]
fn chromium_prompts_that_are_not_save_offers_are_never_dismissed_for_another_manager() {
    let b = bench(Some("none"));
    let live = b.app.engine_tab(&b.tab).expect("engine tab");
    b.engine.take_calls();
    b.engine
        .simulate_password_prompt(live, prompt("confirmation"))
        .expect("prompt");
    settle(&b.app);
    assert!(!dismissed(&b.engine.take_calls(), live));
    assert!(b.app.bridge.lock().prompts.shown_password(&b.tab).is_none());
}

#[test]
fn chromium_resync_drops_a_shown_prompt_once_another_manager_is_chosen() {
    let b = bench(Some("ardia"));
    let live = b.app.engine_tab(&b.tab).expect("engine tab");
    b.engine
        .simulate_password_prompt(live, prompt("save"))
        .expect("prompt");
    settle(&b.app);
    assert_eq!(shown_in_state(&b), 1);
    choose_manager(&b.app, &b.profile, Some("none"));
    b.engine.take_calls();
    b.engine.emit(EngineEvent::EventsDropped {
        count: 3,
        resync: true,
    });
    settle(&b.app);
    assert!(dismissed(&b.engine.take_calls(), live));
    assert!(b.app.bridge.lock().prompts.shown_password(&b.tab).is_none());
    assert_eq!(shown_in_state(&b), 0);
    assert!(b.engine.password_prompt(live).expect("query").is_none());
}

#[test]
fn chromium_private_windows_follow_the_original_profiles_manager() {
    for (manager, shows) in [(Some("ardia"), true), (Some("none"), false)] {
        let b = bench(manager);
        let opened = b
            .app
            .dispatch_action(Action::OpenWindow {
                kind: WindowKind::Incognito,
                profile: Some(b.profile.clone()),
                url: Some(format!("{LOGIN_ORIGIN}/login")),
                frame: None,
            })
            .expect("private window");
        settle(&b.app);
        let private = opened.tab.expect("private tab");
        let listed = b.app.store().snapshot();
        assert!(listed.tab(private.as_str()).expect("listed").is_incognito());
        let live = b.app.engine_tab(&private).expect("engine tab");
        b.engine.take_calls();
        b.engine
            .simulate_password_prompt(live, prompt("save"))
            .expect("prompt");
        settle(&b.app);
        assert_eq!(
            b.app
                .bridge
                .lock()
                .prompts
                .shown_password(&private)
                .is_some(),
            shows,
            "{manager:?}"
        );
        assert_eq!(
            dismissed(&b.engine.take_calls(), live),
            !shows,
            "{manager:?}"
        );
    }
}

pub(crate) fn login_submit() -> PageMessage {
    PageMessage {
        kind: "loginSubmit".into(),
        data: json!({ "origin": LOGIN_ORIGIN, "username": "ann", "password": "hunter2" }),
        frame: String::new(),
        main_frame: true,
        origin: Some(LOGIN_ORIGIN.into()),
        autofill: false,
        page_url: None,
    }
}

#[test]
fn webkit_login_submits_ask_to_save_only_when_ardia_keeps_passwords() {
    for (manager, shows) in MANAGERS {
        let b = bench(manager);
        b.engine.take_calls();
        b.app.webkit_login_submitted(&b.tab, &login_submit());
        let asked = b.engine.take_calls().iter().any(|call| {
            matches!(call, MockCall::Service { name, .. } if name == "ac_passwords_page_submitted")
        });
        assert_eq!(asked, shows, "{manager:?}");
        assert!(passwords_offered(&b), "{manager:?}");
    }
}
