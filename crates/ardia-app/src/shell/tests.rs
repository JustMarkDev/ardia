use ardia_platform::{HostCapabilities, OsKind};

use super::DownloadsQuestion;

#[test]
fn windows_claims_its_app_id_before_any_window_opens() {
    assert_eq!(super::WINDOWS_APP_ID, "Ardia.Browser");
    let shell = include_str!("mod.rs");
    let (_, install) = shell.split_once("pub fn install(").expect("install");
    let (_, body) = install.split_once(") {").expect("the body");
    assert!(
        body.trim_start()
            .starts_with("Shell::install_identity(cx);"),
        "the app id is the first thing install sets, before any window or icon"
    );
    let windows = include_str!("windows.rs");
    let (_, identity) = windows
        .split_once("fn install_identity(")
        .expect("Windows identity");
    let (_, body) = identity.split_once(") {").expect("the body");
    assert!(
        body.trim_start()
            .starts_with("cx.set_app_identity(WINDOWS_APP_ID, WINDOWS_APP_NAME);")
    );
}

#[test]
fn only_a_shown_floating_window_that_is_not_ardias_own_counts_as_floating() {
    use super::{ShownWindow, floats_over_the_app};
    let video = ShownWindow {
        visible: true,
        on_active_space: true,
        level: 3,
        ..ShownWindow::default()
    };
    assert!(floats_over_the_app(&video));
    for not in [
        ShownWindow {
            visible: false,
            ..video
        },
        ShownWindow {
            miniaturized: true,
            ..video
        },
        ShownWindow {
            on_active_space: false,
            ..video
        },
        ShownWindow {
            panel: true,
            ..video
        },
        ShownWindow {
            ours: true,
            ..video
        },
        ShownWindow {
            child: true,
            ..video
        },
        ShownWindow { level: 0, ..video },
    ] {
        assert!(!floats_over_the_app(&not), "{not:?}");
    }
}

#[test]
fn launch_cards_are_the_active_tabs_of_the_windows_there_at_start() {
    use std::sync::Arc;

    use ardia_engine::{BrowserEngine, MockBrowserEngine};
    use ardia_state::Action;
    use ardia_state::windows::WindowKind;
    use ardia_ui::host::UiHost;

    let store = Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("launch-cards"),
    ));
    let open = |store: &Arc<ardia_state::BrowserStore>| {
        store
            .dispatch(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: None,
                frame: None,
            })
            .expect("a window");
        let state = store.snapshot();
        let window = state.window_order.last().expect("opened").clone();
        state
            .active_tab(window.as_str())
            .expect("its card")
            .id
            .clone()
    };
    let restored = open(&store);
    let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
    let app =
        crate::AppCoordinator::new(store.clone(), engine, crate::CoordinatorConfig::default());
    let later = open(&store);
    assert!(app.is_launch_card(&restored));
    assert!(
        !app.is_launch_card(&later),
        "a window opened after start, like the one onboarding opens, is not a launch window"
    );
}

#[test]
fn a_dock_click_over_a_floating_video_is_counted_apart() {
    use std::sync::Arc;

    use ardia_engine::{BrowserEngine, MockBrowserEngine};

    let _started = crate::telemetry::test_client::start_isolated(true);
    let store = Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("dock-floating"),
    ));
    let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
    let app = crate::AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
    app.dock_clicked(false, || true);
    app.dock_clicked(false, || false);
    app.dock_clicked(true, || {
        panic!("a shown browser window ends the click first")
    });
    let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
    assert_eq!(counts["dock_reopens"], 2);
    assert_eq!(counts["dock_reopens_past_floating"], 1);
}

#[test]
fn a_dock_click_with_only_a_minimized_main_window_brings_that_window_back() {
    use std::sync::Arc;

    use ardia_engine::{BrowserEngine, MockBrowserEngine};
    use ardia_state::actions::Action;

    let store = Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("dock-minimized"),
    ));
    let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
    let app =
        crate::AppCoordinator::new(store.clone(), engine, crate::CoordinatorConfig::default());
    app.dispatch_action(Action::OpenWindow {
        kind: ardia_state::windows::WindowKind::Main,
        profile: None,
        url: None,
        frame: None,
    })
    .unwrap();
    let state = store.snapshot();
    let main = state
        .focus_order
        .iter()
        .find(|window| {
            state
                .window(window.as_str())
                .is_some_and(|w| w.kind.has_tabs())
        })
        .cloned()
        .expect("a main window");
    app.take_effects();
    app.dock_clicked(false, || false);
    let effects = app.take_effects();
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            crate::ShellEffect::FocusWindow { window } if *window == main
        )),
        "{effects:?}"
    );
    app.dock_clicked(true, || false);
    assert!(app.take_effects().is_empty());
}

#[gpui::test]
fn a_shown_settings_window_never_stands_in_for_a_minimized_or_closed_browser_window(
    cx: &mut gpui::TestAppContext,
) {
    use std::sync::Arc;

    use ardia_engine::{BrowserEngine, MockBrowserEngine};
    use ardia_state::actions::Action;

    struct Blank;
    impl gpui::Render for Blank {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            gpui::div()
        }
    }

    let store = Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("dock-settings"),
    ));
    let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
    let app =
        crate::AppCoordinator::new(store.clone(), engine, crate::CoordinatorConfig::default());
    app.dispatch_action(Action::OpenWindow {
        kind: ardia_state::windows::WindowKind::Main,
        profile: None,
        url: None,
        frame: None,
    })
    .unwrap();
    let state = store.snapshot();
    let main = state
        .focus_order
        .iter()
        .find(|window| {
            state
                .window(window.as_str())
                .is_some_and(|w| w.kind.has_tabs())
        })
        .cloned()
        .expect("a main window");
    let browser: gpui::AnyWindowHandle = cx.add_window(|_, _| Blank).into();
    let settings: gpui::AnyWindowHandle = cx.add_window(|_, _| Blank).into();
    {
        let mut bridge = app.bridge.lock();
        bridge.gpui.insert(main.clone(), browser);
        bridge.mirror_escape_facts(&main);
    }
    let only_settings = move |window: &mut gpui::Window| window.window_handle() == settings;
    let only_browser = move |window: &mut gpui::Window| window.window_handle() == browser;

    assert!(cx.update(|cx| app.browser_window_shown(cx, only_browser)));
    assert!(!cx.update(|cx| app.browser_window_shown(cx, only_settings)));
    app.take_effects();
    cx.update(|cx| {
        let shown = app.browser_window_shown(cx, only_settings);
        app.dock_clicked(shown, || false);
    });
    let effects = app.take_effects();
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            crate::ShellEffect::FocusWindow { window } if *window == main
        )),
        "a minimized browser window comes back while Settings is up: {effects:?}"
    );

    cx.update(|cx| browser.update(cx, |_, window, _| window.remove_window()))
        .unwrap();
    cx.run_until_parked();
    assert!(
        !cx.update(|cx| app.browser_window_shown(cx, |_| true)),
        "with the browser window closed, a shown Settings window is not a browser window"
    );
}

#[gpui::test]
fn a_second_launch_link_keeps_the_first_links_token_until_the_window_opens(
    cx: &mut gpui::TestAppContext,
) {
    use std::sync::Arc;

    use crate::ShellEffect;
    use ardia_engine::{LinkActivation, MockBrowserEngine};

    let _scope = crate::control_scope::ControlScope::isolated();
    let store = Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("pending-activation"),
    ));
    let app = crate::AppCoordinator::new(
        store,
        Arc::new(MockBrowserEngine::started()),
        crate::CoordinatorConfig::default(),
    );
    let mut shell = super::Shell::new(app.clone(), super::ShellMode::Standalone);
    app.open_launch_urls(
        &serde_json::json!({"urls": ["https://first.example/", "https://second.example/"]}),
        LinkActivation::Token("launch".into()),
    )
    .unwrap();
    let state = app.store().snapshot();
    assert_eq!(state.windows.len(), 1);
    let window = state.main_window_for(None).unwrap().clone();
    assert_eq!(state.windows[&window].tab_ids.len(), 2);
    let effects: Vec<_> = app
        .take_effects()
        .into_iter()
        .filter(|e| {
            matches!(
                e,
                ShellEffect::FocusWindowWithToken { .. } | ShellEffect::FocusWindow { .. }
            )
        })
        .collect();
    assert_eq!(
        effects,
        [
            ShellEffect::FocusWindowWithToken {
                window: window.clone(),
                token: "launch".into()
            },
            ShellEffect::FocusWindow {
                window: window.clone()
            },
        ]
    );
    cx.update(|cx| {
        for effect in effects {
            shell.apply(effect, cx);
        }
        assert_eq!(
            shell.pending_focus,
            Some((window.clone(), Some("launch".into())))
        );
        shell.apply(
            ShellEffect::FocusWindowWithToken {
                window: window.clone(),
                token: "newer".into(),
            },
            cx,
        );
        assert_eq!(shell.pending_focus, Some((window, Some("newer".into()))));
        app.open_home_window_now(None);
        let other = app.store().snapshot().window_order.last().unwrap().clone();
        shell.apply(
            ShellEffect::FocusWindow {
                window: other.clone(),
            },
            cx,
        );
        assert_eq!(shell.pending_focus, Some((other, None)));
    });
}

#[gpui::test]
fn the_last_window_quits_only_when_no_window_opened_before_the_check_ran(
    cx: &mut gpui::TestAppContext,
) {
    use std::sync::Arc;

    use ardia_engine::{BrowserEngine, MockBrowserEngine};
    use ardia_state::actions::Action;

    use crate::ShellEffect;

    struct Blank;
    impl gpui::Render for Blank {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            gpui::div()
        }
    }

    let store = Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("w7140-race"),
    ));
    let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
    let app = crate::AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
    app.open_home_window_now(None);
    let main = app.store().snapshot().window_order[0].clone();
    let browser: gpui::AnyWindowHandle = cx.add_window(|_, _| Blank).into();
    {
        let mut bridge = app.bridge.lock();
        bridge.gpui.insert(main.clone(), browser);
        bridge.mirror_escape_facts(&main);
    }
    let mut shell = super::Shell::new(app.clone(), super::ShellMode::Standalone);
    assert_eq!(
        shell.quits_with_last_window,
        HostCapabilities::current().quits_with_last_window()
    );
    shell.quits_with_last_window = true;
    cx.update(|cx| super::watch_closed_windows(app.clone(), cx));
    let run_out_checks = |shell: &mut super::Shell, cx: &mut gpui::TestAppContext| {
        let ran_out: Vec<ShellEffect> = app
            .take_effects()
            .into_iter()
            .filter(|effect| *effect == ShellEffect::WindowsRanOut)
            .collect();
        let checks = ran_out.len();
        cx.update(|cx| {
            for effect in ran_out {
                shell.apply(effect, cx);
            }
        });
        checks
    };

    app.dispatch_quietly(Action::CloseWindow { window: main });
    cx.update(|cx| browser.update(cx, |_, window, _| window.remove_window()))
        .unwrap();
    cx.run_until_parked();
    let settings: gpui::AnyWindowHandle = cx.add_window(|_, _| Blank).into();
    assert_eq!(run_out_checks(&mut shell, cx), 1);
    assert!(
        !app.take_effects().contains(&ShellEffect::Quit),
        "Settings opened after the browser window closed, so Ardia stays"
    );

    cx.update(|cx| settings.update(cx, |_, window, _| window.remove_window()))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(run_out_checks(&mut shell, cx), 1);
    assert!(app.take_effects().contains(&ShellEffect::Quit));
}

#[gpui::test]
fn only_the_mac_shell_keeps_running_once_the_last_window_closes(cx: &mut gpui::TestAppContext) {
    use std::sync::Arc;

    use ardia_engine::{BrowserEngine, MockBrowserEngine};
    use ardia_state::actions::Action;

    use crate::ShellEffect;

    let store = Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("w7687-default"),
    ));
    let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
    let app = crate::AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
    app.open_home_window_now(None);
    let main = app.store().snapshot().window_order[0].clone();
    app.dispatch_quietly(Action::CloseWindow { window: main });
    app.take_effects();
    let mut shell = super::Shell::new(app.clone(), super::ShellMode::Standalone);

    app.effect(ShellEffect::WindowsRanOut);
    cx.update(|cx| {
        let _ = shell.run_pump(cx);
    });

    assert_eq!(
        app.take_effects().contains(&ShellEffect::Quit),
        HostCapabilities::current().quits_with_last_window(),
        "Windows and Linux quit with their last window, the Mac keeps its dock"
    );
}

#[gpui::test]
fn a_relaunch_in_the_same_pump_as_the_last_window_closing_opens_a_window(
    cx: &mut gpui::TestAppContext,
) {
    use std::sync::Arc;

    use ardia_engine::{BrowserEngine, EngineEvent, MockBrowserEngine};
    use ardia_state::actions::Action;

    use crate::ShellEffect;

    let store = Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("w7687-relaunch"),
    ));
    let mock = Arc::new(MockBrowserEngine::started());
    let engine: Arc<dyn BrowserEngine> = mock.clone();
    let app = crate::AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
    app.open_home_window_now(None);
    let main = app.store().snapshot().window_order[0].clone();
    app.dispatch_quietly(Action::CloseWindow { window: main });
    app.take_effects();
    let mut shell = super::Shell::new(app.clone(), super::ShellMode::Standalone);
    shell.quits_with_last_window = true;

    app.effect(ShellEffect::WindowsRanOut);
    mock.emit(EngineEvent::WindowRequested {
        private: false,
        urls: Vec::new(),
        activation: Default::default(),
    });
    cx.update(|cx| {
        let _ = shell.run_pump(cx);
    });

    assert!(
        !app.is_shutting_down(),
        "the relaunch the engine already answered keeps Ardia running"
    );
    assert!(!app.take_effects().contains(&ShellEffect::Quit));
    assert_eq!(app.store().snapshot().windows.len(), 1);
}

#[gpui::test]
fn presenting_the_first_window_leaves_activation_to_the_launcher(cx: &mut gpui::TestAppContext) {
    use std::sync::Arc;

    use ardia_engine::{BrowserEngine, MockBrowserEngine};

    struct Blank;
    impl gpui::Render for Blank {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            gpui::div()
        }
    }

    let store = Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("w90-focus"),
    ));
    let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
    let app = crate::AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
    app.dispatch_action(ardia_state::actions::Action::OpenWindow {
        kind: ardia_state::windows::WindowKind::Main,
        profile: None,
        url: None,
        frame: None,
    })
    .expect("opened");
    let focused = app
        .store()
        .snapshot()
        .focus_order
        .first()
        .cloned()
        .expect("a fresh session has a window");
    assert_eq!(
        app.present_window(&focused),
        crate::coordinator::Presentation::Activate
    );
    let mut shell = super::Shell::new(app, super::ShellMode::Standalone);
    let handle: gpui::AnyWindowHandle = cx.add_window(|_, _| Blank).into();
    cx.update(|cx| shell.present(&focused, handle, None, cx));
    cx.run_until_parked();
    assert_eq!(
        cx.app_activations(),
        Vec::<bool>::new(),
        "a launch with open -g stays in the background, as the old app did"
    );
}

#[gpui::test]
fn external_settings_links_only_activate_the_window_when_requested(cx: &mut gpui::TestAppContext) {
    use std::sync::Arc;

    use ardia_engine::{LinkActivation, MockBrowserEngine};

    let _scope = crate::control_scope::ControlScope::isolated();
    let store = Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("settings-link"),
    ));
    let app = crate::AppCoordinator::new(
        store,
        Arc::new(MockBrowserEngine::started()),
        crate::CoordinatorConfig::default(),
    );
    let mut shell = super::Shell::new(app.clone(), super::ShellMode::Standalone);
    let settings: gpui::AnyWindowHandle = cx.add_window(|_, _| gpui::Empty).into();
    let browser: gpui::AnyWindowHandle = cx.add_window(|_, _| gpui::Empty).into();
    shell
        .utility
        .insert(super::UtilityWindowKind::Settings, settings);
    browser
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();

    for (activation, expected, activates) in [
        (LinkActivation::Background, browser, false),
        (LinkActivation::Normal, settings, true),
    ] {
        assert!(app.open_url_activated(
            "ardia://settings",
            crate::links::Batch::SINGLE,
            activation
        ));
        let effect = app
            .take_effects()
            .into_iter()
            .find(|effect| matches!(effect, crate::ShellEffect::OpenSettings { .. }))
            .expect("a settings link opens Settings");
        assert_eq!(
            effect,
            crate::ShellEffect::OpenSettings {
                destination: None,
                activate: activates
            }
        );
        cx.update(|cx| {
            shell.apply(effect, cx);
            assert_eq!(cx.active_window(), Some(expected));
        });
        assert_eq!(cx.app_activations().len(), usize::from(activates));
    }
}

#[gpui::test]
fn the_in_place_intro_takes_the_onboarding_utility_slot(cx: &mut gpui::TestAppContext) {
    use ardia_engine::{BrowserEngine, MockBrowserEngine};
    use ardia_state::ids::IdGen;
    use ardia_ui::UtilityWindowKind;
    use ardia_ui::platform::Platform;
    use std::sync::Arc;

    cx.update(|cx| {
        ardia_ui::platform::set(Platform::Windows, cx);
        cx.set_reduce_motion(false);
        assert_eq!(
            super::utility::utility_slot(UtilityWindowKind::Intro, cx),
            UtilityWindowKind::Onboarding
        );
        ardia_ui::platform::set(Platform::Mac, cx);
        assert_eq!(
            super::utility::utility_slot(UtilityWindowKind::Intro, cx),
            UtilityWindowKind::Intro
        );
        cx.set_reduce_motion(true);
        assert_eq!(
            super::utility::utility_slot(UtilityWindowKind::Intro, cx),
            UtilityWindowKind::Onboarding
        );
    });

    let store = Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(
        "intro-slot",
    )));
    let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
    let app = crate::AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
    let mut shell = super::Shell::new(app, super::ShellMode::Standalone);
    cx.update(|cx| {
        shell.show_utility(UtilityWindowKind::Intro, false, cx);
        let intro = shell
            .utility
            .get(&UtilityWindowKind::Onboarding)
            .copied()
            .expect("the in-place intro is registered as the onboarding utility");
        assert!(!shell.utility.contains_key(&UtilityWindowKind::Intro));
        let before = cx.windows().len();
        shell.show_utility(UtilityWindowKind::Onboarding, false, cx);
        assert_eq!(
            cx.windows().len(),
            before,
            "opening Onboarding raises the in-place intro instead of opening another wizard"
        );
        assert_eq!(
            shell.utility.get(&UtilityWindowKind::Onboarding).copied(),
            Some(intro)
        );
    });
}

#[gpui::test]
fn the_intro_handoff_never_activates_ardia_even_once_the_intro_has_closed(
    cx: &mut gpui::TestAppContext,
) {
    use ardia_engine::{BrowserEngine, MockBrowserEngine};
    use ardia_state::ids::IdGen;
    use ardia_ui::UiHost;
    use ardia_ui::host::UtilityWindowKind;
    use std::sync::Arc;

    struct Blank;
    impl gpui::Render for Blank {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            gpui::div()
        }
    }

    let store = Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(
        "intro-handoff",
    )));
    let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
    let app = crate::AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
    assert!(!app.config().background);
    let intro: gpui::AnyWindowHandle = cx.add_window(|_, _| Blank).into();
    let onboarding: gpui::AnyWindowHandle = cx.add_window(|_, _| Blank).into();
    let settings: gpui::AnyWindowHandle = cx.add_window(|_, _| Blank).into();
    let in_use: gpui::AnyWindowHandle = cx.add_window(|_, _| Blank).into();
    let mut shell = super::Shell::new(app.clone(), super::ShellMode::Standalone);
    shell.utility.insert(UtilityWindowKind::Intro, intro);
    shell
        .utility
        .insert(UtilityWindowKind::Onboarding, onboarding);
    shell.utility.insert(UtilityWindowKind::Settings, settings);
    app.open_onboarding_picker();
    let handoff = app.take_effects();
    assert_eq!(handoff, vec![crate::ShellEffect::OpenOnboardingPicker]);
    intro
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        assert!(!cx.windows().contains(&intro));
        in_use
            .update(cx, |_, window, _| window.activate_window())
            .unwrap();
        for effect in handoff {
            shell.apply(effect, cx);
        }
        assert_eq!(
            cx.active_window(),
            Some(in_use),
            "the automatic handoff from Intro never activates the onboarding window"
        );
    });
    assert_eq!(
        cx.app_activations(),
        Vec::<bool>::new(),
        "the automatic handoff from Intro never pulls Ardia in front of the app in use"
    );
    cx.update(|cx| {
        shell.apply(
            crate::ShellEffect::OpenUtility(UtilityWindowKind::Settings),
            cx,
        );
        assert_eq!(cx.active_window(), Some(settings));
    });
    assert_eq!(cx.app_activations(), vec![true]);
}

#[gpui::test]
fn the_intro_closing_while_active_hands_activation_to_onboarding_over_the_browser(
    cx: &mut gpui::TestAppContext,
) {
    use ardia_engine::{BrowserEngine, MockBrowserEngine};
    use ardia_state::ids::IdGen;
    use ardia_ui::UiHost;
    use ardia_ui::host::UtilityWindowKind;
    use std::sync::Arc;

    struct Blank;
    impl gpui::Render for Blank {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            gpui::div()
        }
    }

    for (was_active, background) in [(true, false), (false, false), (true, true)] {
        let store = Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(
            "intro-closed",
        )));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = crate::AppCoordinator::new(
            store,
            engine,
            crate::CoordinatorConfig {
                background,
                ..crate::CoordinatorConfig::default()
            },
        );
        let browser: gpui::AnyWindowHandle = cx.add_window(|_, _| Blank).into();
        let onboarding: gpui::AnyWindowHandle = cx.add_window(|_, _| Blank).into();
        let mut shell = super::Shell::new(app.clone(), super::ShellMode::Standalone);
        shell
            .utility
            .insert(UtilityWindowKind::Onboarding, onboarding);
        app.intro_closed(was_active);
        let effects = app.take_effects();
        assert_eq!(
            effects,
            vec![crate::ShellEffect::IntroClosed { was_active }]
        );
        cx.update(|cx| {
            browser
                .update(cx, |_, window, _| window.activate_window())
                .unwrap();
            for effect in effects {
                shell.apply(effect, cx);
            }
            let expected = if was_active && !background {
                onboarding
            } else {
                browser
            };
            assert_eq!(
                cx.active_window(),
                Some(expected),
                "intro was active {was_active}, background {background}"
            );
        });
    }
}

#[gpui::test]
fn closing_a_little_ardia_placeholder_stops_counting_it_as_floating(cx: &mut gpui::TestAppContext) {
    use ardia_engine::{BrowserEngine, MockBrowserEngine};
    use ardia_state::ids::IdGen;
    use ardia_ui::sidebar::strip_drag::{note_window_floating, window_floating};
    use std::sync::Arc;

    let store = Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(
        "little-placeholder",
    )));
    let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
    let app = crate::AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
    let little = ardia_state::WindowId::new("little-placeholder");
    let handle = cx
        .update(|cx| super::open_placeholder(cx, &app, Some(little.clone()), "Little Ardia", None))
        .expect("a placeholder window");
    note_window_floating(&little, true);
    assert!(window_floating(&little));
    handle
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert!(
        !window_floating(&little),
        "a closed placeholder must not keep its window id in floating tracking"
    );
}

#[test]
fn the_downloads_question_names_what_cancels_them() {
    let closing = DownloadsQuestion::new(1, false);
    assert_eq!(closing.title, "Close and cancel downloads?");
    assert_eq!(
        closing.detail,
        "A download is still in progress. Closing the window cancels it."
    );
    assert_eq!(closing.keep, "Keep Downloading");
    let quitting = DownloadsQuestion::new(3, true);
    let (word, verb) = if OsKind::current().is_windows() {
        ("Exit", "exit")
    } else {
        ("Quit", "quit")
    };
    assert_eq!(quitting.leave, word);
    assert_eq!(quitting.keep, "Cancel");
    assert_eq!(
        quitting.title,
        format!("Are you sure you want to {verb} Ardia?")
    );
    assert_eq!(
        quitting.detail,
        format!(
            "You have 3 downloads in progress. If you {verb} now, these downloads will be canceled."
        )
    );
    assert_eq!(
        DownloadsQuestion::new(1, true).detail,
        format!(
            "You have 1 download in progress. If you {verb} now, this download will be canceled."
        )
    );
}

#[gpui::test]
fn a_pump_that_stays_busy_gives_the_platform_a_turn_before_pumping_again(
    cx: &mut gpui::TestAppContext,
) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    const BUSY_JOBS: usize = 1_000;
    fn keep_busy(app: &super::AppCoordinator, runs: Arc<AtomicUsize>) {
        if runs.fetch_add(1, Ordering::SeqCst) < BUSY_JOBS {
            app.post(move |app| keep_busy(app, runs));
        }
    }

    let _scope = crate::control_scope::ControlScope::isolated();
    let app = crate::tab_lifecycle::tests::World::new(0).app;
    for _ in 0..12 {
        if app.pump().rounds == 0 {
            break;
        }
    }
    app.take_effects();
    let (sender, wakes) = super::wake_channel();
    let backlog = sender.clone();
    app.set_waker(move || {
        let _ = sender.try_send(());
    });
    let shell = super::Shell::new(app.clone(), super::ShellMode::Standalone);
    let runs = Arc::new(AtomicUsize::new(0));
    keep_busy(&app, runs.clone());
    cx.spawn(|mut cx| async move { super::pump::keep_pumping(shell, wakes, false, &mut cx).await })
        .detach();
    let other_turn = Arc::new(AtomicBool::new(false));
    let seen = other_turn.clone();
    cx.spawn(|_| async move { seen.store(true, Ordering::SeqCst) })
        .detach();
    cx.run_until_parked();
    let first = runs.load(Ordering::SeqCst);
    assert!(
        other_turn.load(Ordering::SeqCst) && first < BUSY_JOBS,
        "a pump that ends busy yields before pumping again, so other main-thread work runs ({first} busy jobs ran first)"
    );
    let first_backlog = backlog.max_capacity() - backlog.capacity();
    let mut before = first;
    for _ in 0..3 {
        cx.executor().advance_clock(super::pump::PLATFORM_TURN);
        cx.run_until_parked();
        let after = runs.load(Ordering::SeqCst);
        assert!(
            after > before && after - before < BUSY_JOBS,
            "each turn pumps once more and yields again ({before} then {after})"
        );
        assert!(
            backlog.max_capacity() - backlog.capacity() <= first_backlog,
            "busy turns drain the wakes they already served ({} queued, {first_backlog} after the first turn)",
            backlog.max_capacity() - backlog.capacity()
        );
        before = after;
    }
    drop(backlog);
    app.set_waker(|| {});
    runs.store(BUSY_JOBS, Ordering::SeqCst);
    cx.executor().advance_clock(super::pump::PLATFORM_TURN);
    cx.run_until_parked();
}

#[test]
fn an_idle_shell_waits_for_a_wake_and_stops_when_the_channel_closes() {
    use futures::FutureExt as _;

    let _scope = crate::control_scope::ControlScope::isolated();
    let world = crate::tab_lifecycle::tests::World::new(0);
    let mut shell = super::Shell::new(world.app, super::ShellMode::Standalone);
    let (sender, mut wakes) = super::wake_channel();
    let mut next = || {
        shell
            .wait_for_pump(&mut wakes, |_| panic!("no menu is pending"))
            .now_or_never()
    };
    assert_eq!(next(), None);
    for _ in 0..4 {
        sender.try_send(()).unwrap();
        for _ in 0..1024 {
            assert!(matches!(
                sender.try_send(()),
                Err(tokio::sync::mpsc::error::TrySendError::Full(()))
            ));
        }
        assert_eq!(next(), Some(true));
        assert_eq!(next(), None);
    }
    drop(sender);
    assert_eq!(next(), Some(false));
}

#[test]
fn launch_warms_the_first_frame_faces_and_leaves_bold_and_tabular_digits_for_later() {
    let base = gpui::font("Inter");
    let (first, later) = super::ui_font_set(&base);
    let weights = |fonts: &[gpui::Font]| fonts.iter().map(|f| f.weight).collect::<Vec<_>>();
    assert_eq!(
        weights(&first),
        [
            gpui::FontWeight::EXTRA_LIGHT,
            gpui::FontWeight::LIGHT,
            gpui::FontWeight::NORMAL,
            gpui::FontWeight::MEDIUM,
            gpui::FontWeight::SEMIBOLD
        ]
    );
    assert!(first.iter().all(|font| font.features == base.features));
    assert_eq!(later.len(), 5);
    assert_eq!(later[0].weight, gpui::FontWeight::BOLD);
    assert_eq!(later[0].features, base.features);
    assert!(later[1..].iter().all(|font| font.features != base.features));
    assert_eq!(
        weights(&later[1..]),
        [
            gpui::FontWeight::NORMAL,
            gpui::FontWeight::MEDIUM,
            gpui::FontWeight::SEMIBOLD,
            gpui::FontWeight::BOLD
        ]
    );
    assert!(
        first
            .iter()
            .chain(&later)
            .all(|font| font.family == base.family)
    );
}

#[gpui::test]
fn launch_binds_the_keymap_the_first_window_would_otherwise_reinstall(
    cx: &mut gpui::TestAppContext,
) {
    let _scope = crate::control_scope::ControlScope::isolated();
    let world = crate::tab_lifecycle::tests::World::new(0);
    let state = world.app.store().snapshot();
    cx.update(ardia_ui::bind_global_keybindings);
    assert!(
        cx.update(|cx| ardia_ui::keybindings::sync(&state, cx)),
        "the boot defaults alone leave the first window a keymap to reinstall"
    );
    cx.update(ardia_ui::bind_global_keybindings);
    cx.update(|cx| super::bind_launch_shortcuts(&world.app, cx));
    assert!(
        !cx.update(|cx| ardia_ui::keybindings::sync(&state, cx)),
        "the first window's sync_shortcuts finds the launch keymap already bound"
    );
}
