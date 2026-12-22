use super::*;
use ardia_state::new_tab_home::NewTabHome;
use ardia_state::windows::WindowKind;
use ardia_ui::UiHost;

const HOME: &str = "https://ask.test/home";

fn asking() -> Fixture {
    let f = Fixture::new("deferred-home");
    f.hold_clock();
    f.subscribe(json!([]));
    f.settings(SettingsPatch::new().set("newTabUrl", HOME));
    f
}

fn open_held_home(f: &Fixture, new_window: bool) -> TabId {
    let tab = if new_window {
        f.app.run_command_at("newWindow", None, None, None).unwrap();
        let state = f.app.store().snapshot();
        state
            .active_tab(state.window_order.last().unwrap().as_str())
            .unwrap()
            .id
            .clone()
    } else {
        let window = f.app.store().snapshot().window_order[0].clone();
        let home = f.app.new_tab_home(&window);
        let tab = f
            .app
            .dispatch_action(Action::NewTab {
                window,
                tab: ardia_state::NewTab {
                    url: home.url.clone(),
                    ..Default::default()
                },
            })
            .unwrap()
            .tab
            .unwrap();
        f.app.opened_new_tab_home(&tab, &home);
        tab
    };
    f.wait_for(Duration::from_secs(3), |_| !f.decides().is_empty());
    let engine = f.app.engine_tab(&tab).unwrap();
    f.engine.emit(EngineEvent::LoadingChanged {
        tab: engine,
        loading: false,
    });
    f.engine.set_page(engine, "about:blank", false).unwrap();
    f.engine.emit(EngineEvent::EventsDropped {
        count: 1,
        resync: true,
    });
    f.pump();
    assert!(f.app.store().snapshot().tabs[&tab].url.is_empty());
    f.engine
        .set_page(engine, "chrome://newtab/", false)
        .unwrap();
    f.engine.emit(EngineEvent::UrlChanged {
        tab: engine,
        url: "chrome://newtab/".into(),
    });
    f.engine
        .emit(EngineEvent::DocumentCommitted { tab: engine });
    f.pump();
    let state = f.app.store().snapshot();
    assert!(state.tabs[&tab].url.is_empty());
    assert_eq!(state.tabs[&tab].live.new_tab_home, None);
    assert!(!crate::control_decide::typed_opening_waits(&tab));
    assert_eq!(f.decides().len(), 1);
    tab
}

fn answer(f: &Fixture, verdict: Value) {
    crate::control_decide::answer(
        f.connection,
        &json!({"decide": f.decides()[0]["decide"], "answer": verdict}),
    )
    .unwrap();
    f.app.poll_parked();
    assert!(f.app.bridge.lock().pending_openings.is_empty());
}

#[test]
fn blank_engine_events_do_not_repeat_or_commit_a_deferred_home_opening() {
    for new_window in [false, true] {
        for rewrite in [false, true] {
            let _scope = ControlScope::isolated();
            let f = asking();
            let tab = open_held_home(&f, new_window);
            let target = if rewrite {
                "https://ask.test/rewritten"
            } else {
                HOME
            };
            answer(
                &f,
                if rewrite {
                    json!({"url": target})
                } else {
                    Value::Null
                },
            );
            let state = f.app.store().snapshot();
            assert_eq!(
                state.tabs[&tab].live.new_tab_home,
                Some(NewTabHome::Opening)
            );
            assert_eq!(state.tabs[&tab].live.navigation.as_deref(), Some(target));
            f.pump();
            let state = f.app.store().snapshot();
            assert_eq!(
                state.tabs[&tab].live.new_tab_home,
                Some(NewTabHome::Committed)
            );
            assert_eq!(state.tabs[&tab].url, target);
            assert_eq!(f.decides().len(), 1);
        }
    }
}

#[test]
fn a_disabled_home_and_an_explicit_bookmark_never_gain_home_status_on_approval() {
    for new_window in [false, true] {
        let _scope = ControlScope::isolated();
        let f = asking();
        let tab = open_held_home(&f, new_window);
        f.settings(SettingsPatch::new().set("newTabUrl", ""));
        answer(&f, Value::Null);
        f.pump();
        let state = f.app.store().snapshot();
        assert_eq!(state.tabs[&tab].url, HOME);
        assert_eq!(state.tabs[&tab].live.new_tab_home, None);
    }
    let _scope = ControlScope::isolated();
    let f = asking();
    let tab = f
        .app
        .dispatch_action(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: Some(HOME.into()),
            frame: None,
        })
        .unwrap()
        .tab
        .unwrap();
    f.wait_for(Duration::from_secs(3), |_| !f.decides().is_empty());
    answer(&f, Value::Null);
    f.pump();
    let state = f.app.store().snapshot();
    assert_eq!(state.tabs[&tab].url, HOME);
    assert_eq!(state.tabs[&tab].live.new_tab_home, None);
}

#[test]
fn navigation_or_cancellation_releases_the_pending_home() {
    for navigate in [false, true] {
        let _scope = ControlScope::isolated();
        let f = asking();
        let tab = open_held_home(&f, false);
        if navigate {
            f.app
                .dispatch_action(Action::Navigate {
                    tab: tab.clone(),
                    input: "https://article.example/".into(),
                })
                .unwrap();
            f.pump();
            answer(&f, Value::Null);
            f.pump();
            let state = f.app.store().snapshot();
            assert_eq!(state.tabs[&tab].url, "https://article.example/");
            assert_eq!(state.tabs[&tab].live.new_tab_home, None);
        } else {
            answer(&f, json!({"cancel": true}));
            f.pump();
            assert!(!f.app.store().snapshot().tabs.contains_key(&tab));
        }
    }
}

#[test]
fn the_new_window_command_opens_the_home_page_through_tab_opening() {
    let _scope = ControlScope::isolated();
    let f = asking();
    let before = f.app.store().snapshot().window_order.len();
    let opened = open_held_home(&f, true);
    let asked = f.decides();
    assert_eq!(asked[0]["event"], "tab.opening");
    assert_eq!(asked[0]["data"]["url"], HOME);
    answer(&f, json!({"cancel": true}));
    let engine = f.app.engine_tab(&opened).unwrap();
    f.engine
        .emit(EngineEvent::DocumentCommitted { tab: engine });
    f.pump();
    assert_eq!(f.decides().len(), 1);
    assert!(!crate::control_decide::typed_opening_waits(&opened));
    let state = f.app.store().snapshot();
    assert_eq!(state.window_order.len(), before + 1);
    let window = state.window_order.last().unwrap();
    let tab = state.active_tab(window.as_str()).unwrap();
    assert!(tab.url.is_empty());
    assert_eq!(tab.live.new_tab_home, None);
}

#[test]
fn rejected_navigation_does_not_reopen_a_cancelled_window_home() {
    let _scope = ControlScope::isolated();
    let f = asking();
    f.app.open_home_window_now(None);
    f.wait_for(Duration::from_secs(3), |_| !f.decides().is_empty());
    answer(&f, json!({"cancel": true}));
    f.pump();
    let state = f.app.store().snapshot();
    let window = state.window_order.last().unwrap();
    let tab = state.active_tab(window.as_str()).unwrap().id.clone();
    let navigate = |input: &str| {
        f.app.dispatch_action(Action::Navigate {
            tab: tab.clone(),
            input: input.into(),
        })
    };
    for input in ["   ", "?"] {
        assert!(matches!(
            navigate(input),
            Err(ardia_state::ActionError::Invalid(_))
        ));
    }
    let engine = f.app.engine_tab(&tab).unwrap();
    f.engine
        .set_page(engine, "chrome://newtab/", false)
        .unwrap();
    f.engine
        .emit(EngineEvent::DocumentCommitted { tab: engine });
    f.pump();
    assert_eq!(f.decides().len(), 1);
    assert!(f.app.store().snapshot().tabs[&tab].url.is_empty());
    assert!(f.app.bridge.lock().runtime(&tab).consumed_auto_home);

    navigate("https://article.example/").unwrap();
    assert!(!f.app.bridge.lock().runtime(&tab).consumed_auto_home);
}

#[test]
fn cancelling_before_chromiums_first_new_tab_event_consumes_the_home_once() {
    for deferred in [false, true] {
        for first in ["url", "commit", "resync"] {
            let _scope = ControlScope::isolated();
            let _counts = crate::telemetry::test_client::start_isolated(true);
            let f = asking();
            if !deferred {
                f.settings(SettingsPatch::new().set("newTabUrl", "https://blocked.test/home"));
            }
            let before = f.app.store().snapshot().window_order.len();
            f.app.open_home_window_now(None);
            if deferred {
                f.wait_for(Duration::from_secs(3), |_| !f.decides().is_empty());
                answer(&f, json!({"cancel": true}));
            }
            f.pump();
            let state = f.app.store().snapshot();
            let window = state.window_order.last().unwrap();
            let tab = state.active_tab(window.as_str()).unwrap().id.clone();
            let engine = f.app.engine_tab(&tab).unwrap();
            let resync = || {
                f.engine.emit(EngineEvent::EventsDropped {
                    count: 1,
                    resync: true,
                })
            };
            let check = || {
                let state = f.app.store().snapshot();
                assert_eq!(state.window_order.len(), before + 1);
                let listed = state.active_tab(window.as_str()).unwrap();
                assert_eq!(listed.id, tab);
                assert!(listed.url.is_empty());
                assert_eq!(listed.live.navigation, None);
                assert_eq!(listed.live.new_tab_home, None);
                assert!(!crate::control_decide::typed_opening_waits(&tab));
                assert!(f.app.bridge.lock().pending_openings.is_empty());
                assert_eq!(f.decides().len(), usize::from(deferred));
            };
            check();
            f.engine.set_page(engine, "about:blank", false).unwrap();
            resync();
            f.pump();
            check();
            f.engine
                .set_page(engine, "chrome://newtab/", false)
                .unwrap();
            let changed = || {
                f.engine.emit(EngineEvent::UrlChanged {
                    tab: engine,
                    url: "chrome://newtab/".into(),
                })
            };
            let committed = || {
                f.engine
                    .emit(EngineEvent::DocumentCommitted { tab: engine })
            };
            match first {
                "url" => changed(),
                "commit" => committed(),
                _ => resync(),
            }
            f.pump();
            check();
            changed();
            committed();
            f.pump();
            resync();
            f.pump();
            check();
            let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
            let rules = counts
                .get("cli_decide_rules_applied")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            assert_eq!(rules + f.decides().len() as u64, 1);
        }
    }
}

#[test]
fn a_replacement_moved_to_a_container_ignores_approval_and_timeout() {
    for timeout in [false, true] {
        let _scope = ControlScope::isolated();
        let f = asking();
        let now = Instant::now();
        f.app.set_clock(move || now);
        let pin = f.active_tab();
        let window = f.app.store().snapshot().tabs[&pin].window_id.clone();
        f.app
            .dispatch_action(Action::Navigate {
                tab: pin.clone(),
                input: "https://pin.example/".into(),
            })
            .unwrap();
        f.pump();
        f.app
            .dispatch_action(Action::SetPin {
                tab: pin.clone(),
                pin: Some(ardia_state::model::TabPin::TILE),
            })
            .unwrap();
        let page = f
            .app
            .dispatch_action(Action::NewTab {
                window: window.clone(),
                tab: ardia_state::NewTab {
                    url: Some("https://page.example/".into()),
                    ..Default::default()
                },
            })
            .unwrap()
            .tab
            .unwrap();
        f.app
            .dispatch_action(Action::CloseTabs {
                tabs: vec![pin],
                last_closes_window: false,
            })
            .unwrap();
        f.app
            .dispatch_action(Action::SetCommandBar {
                window: window.clone(),
                state: Default::default(),
            })
            .unwrap();
        f.pump();
        f.app
            .run_command_at("closeTab", None, Some(window), Some(page.clone()))
            .unwrap();
        f.pump();
        let tab = f.active_tab();
        assert_ne!(tab, page);
        let engine = f.app.engine_tab(&tab).unwrap();
        f.engine
            .set_page(engine, "chrome://newtab/", false)
            .unwrap();
        f.engine.emit(EngineEvent::UrlChanged {
            tab: engine,
            url: "chrome://newtab/".into(),
        });
        f.wait_for(Duration::from_secs(3), |_| !f.decides().is_empty());
        assert_eq!(f.decides()[0]["data"]["via"], "typed");
        assert!(crate::control_decide::typed_opening_waits(&tab));
        let state = f.app.store().snapshot();
        let profile = &state.tabs[&tab].profile_id;
        let container = state.profiles[profile].containers[0].id.clone();
        f.app
            .dispatch_action(Action::MoveTabToContainer {
                tab: tab.clone(),
                container: Some(container.clone()),
            })
            .unwrap();
        if timeout {
            f.app.set_clock(move || now + Duration::from_secs(1));
            f.wait_for(Duration::from_secs(2), |_| {
                !crate::control_decide::typed_opening_waits(&tab)
            });
        } else {
            answer(&f, Value::Null);
        }
        f.pump();
        assert!(!crate::control_decide::typed_opening_waits(&tab));
        assert_eq!(f.decides().len(), 1);
        let state = f.app.store().snapshot();
        let listed = &state.tabs[&tab];
        assert_eq!(listed.container_id.as_ref(), Some(&container));
        assert!(listed.url.is_empty());
        assert_eq!(listed.live.navigation, None);
        assert_eq!(listed.live.new_tab_home, None);
    }
}

#[test]
fn moved_deferred_home_window_tab_never_gains_home_marker() {
    use ardia_state::NewTab;
    use ardia_state::model::TabPin;

    let _scope = ControlScope::isolated();
    let f = Fixture::new("moved-home");
    let start = Instant::now();
    let elapsed_ms = Arc::new(AtomicU64::new(0));
    let clock_ms = elapsed_ms.clone();
    f.app
        .set_clock(move || start + Duration::from_millis(clock_ms.load(Ordering::Relaxed)));
    f.subscribe(json!([]));
    f.settings(
        SettingsPatch::new()
            .set("newTabUrl", "https://ask.test/home")
            .set("shareTabsAcrossWindows", false),
    );
    let dest = f.app.store().snapshot().window_order[0].clone();
    let pin = f
        .app
        .dispatch_action(Action::NewTab {
            window: dest.clone(),
            tab: NewTab {
                url: Some("https://example.com/pin".into()),
                pin: Some(TabPin::TILE),
                background: true,
                ..Default::default()
            },
        })
        .expect("pin")
        .tab
        .expect("pin id");
    f.app
        .dispatch_action(Action::CloseTabs {
            tabs: vec![pin],
            last_closes_window: false,
        })
        .expect("sleep pin");
    f.pump();
    let window_openings = || {
        f.decides()
            .into_iter()
            .filter(|ask| {
                ask["data"]["via"] == "newTab" && ask["data"]["url"] == "https://ask.test/home"
            })
            .collect::<Vec<_>>()
    };
    let open_held = |idx: usize| {
        let _ = f.app.run_command_at("newWindow", None, None, None);
        f.wait_for(Duration::from_secs(3), |_| window_openings().len() > idx);
        let state = f.app.store().snapshot();
        let origin = state.window_order.last().unwrap().clone();
        let tab = state.active_tab(origin.as_str()).unwrap().id.clone();
        (origin, tab)
    };
    let move_into_dest = |origin: ardia_state::WindowId, tab: &TabId| {
        let regulars: Vec<TabId> = f.app.store().read(|s| {
            s.windows[&dest]
                .tab_ids
                .iter()
                .filter(|id| !s.tabs[*id].is_pinned())
                .cloned()
                .collect()
        });
        f.app
            .dispatch_action(Action::MoveTab {
                tab: tab.clone(),
                window: dest.clone(),
                index: 1,
            })
            .expect("move");
        if !regulars.is_empty() {
            f.app
                .dispatch_action(Action::CloseTabs {
                    tabs: regulars,
                    last_closes_window: false,
                })
                .expect("trim");
        }
        let _ = f.app.dispatch_action(Action::CloseWindow {
            window: origin.clone(),
        });
        f.pump();
        assert!(f.app.store().snapshot().window(origin.as_str()).is_none());
    };
    let check_close_replaces = |tab: &TabId| {
        let state = f.app.store().snapshot();
        assert_eq!(state.tabs[tab].url, "https://ask.test/home");
        assert_eq!(state.tabs[tab].live.new_tab_home, None);
        assert!(crate::close_warnings::leaves_empty_window(&state, tab));
        f.app
            .run_command_at("closeTab", None, Some(dest.clone()), Some(tab.clone()))
            .expect("closeTab");
        f.pump();
        let after = f.app.store().snapshot();
        assert!(after.window(dest.as_str()).is_some());
        assert!(!after.tabs.contains_key(tab));
        assert!(
            after.windows[&dest]
                .tab_ids
                .iter()
                .any(|id| id != tab && !after.tabs[id].is_pinned())
        );
    };
    let approve = |idx: usize| {
        crate::control_decide::answer(
            f.connection,
            &json!({"decide": window_openings()[idx]["decide"], "answer": null}),
        )
        .expect("approve");
        f.pump();
    };

    let (origin1, moved_approve) = open_held(0);
    move_into_dest(origin1, &moved_approve);
    approve(0);
    check_close_replaces(&moved_approve);

    let (origin2, moved_expire) = open_held(1);
    move_into_dest(origin2, &moved_expire);
    elapsed_ms.fetch_add(1_000, Ordering::Relaxed);
    f.app.clock().moved();
    f.wait_for(Duration::from_secs(2), |_| {
        !f.app.store().snapshot().tabs[&moved_expire].url.is_empty()
    });
    check_close_replaces(&moved_expire);

    let (origin3, reordered) = open_held(2);
    f.app
        .dispatch_action(Action::NewTab {
            window: origin3.clone(),
            tab: NewTab {
                url: Some("https://example.com/sibling".into()),
                ..Default::default()
            },
        })
        .expect("sibling");
    f.app
        .dispatch_action(Action::MoveTab {
            tab: reordered.clone(),
            window: origin3,
            index: 1,
        })
        .expect("reorder");
    approve(2);
    assert!(
        f.app.store().snapshot().tabs[&reordered]
            .live
            .new_tab_home
            .is_some()
    );

    let (_origin4, untouched) = open_held(3);
    approve(3);
    assert!(
        f.app.store().snapshot().tabs[&untouched]
            .live
            .new_tab_home
            .is_some()
    );
}

#[test]
fn a_page_sync_opens_a_window_for_passes_the_same_rules_held_or_not() {
    let rewritten = "https://ask.test/rewritten";
    for held in [false, true] {
        for (home, late, expected) in [
            ("https://blocked.test/home", None, ""),
            (HOME, Some(json!({"cancel": true})), ""),
            (HOME, Some(json!({"url": rewritten})), rewritten),
            (HOME, Some(Value::Null), HOME),
        ] {
            let _scope = ControlScope::isolated();
            let f = asking();
            f.settings(SettingsPatch::new().set("newTabUrl", home));
            let first = f.app.store().snapshot().window_order[0].clone();
            if held {
                f.app.held_windows.lock().insert(first);
            }
            let sent = f.app.dispatch_from_sync(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: Some(ardia_state::ProfileId::new("default")),
                url: Some(home.into()),
                frame: None,
            });
            let sent = sent.unwrap();
            let (window, tab) = (sent.window.unwrap(), sent.tab.unwrap());
            if let Some(verdict) = late {
                f.wait_for(Duration::from_secs(3), |_| !f.decides().is_empty());
                answer(&f, verdict);
            }
            f.pump();
            assert_eq!(f.app.holds_window(&window), held, "{home}");
            assert_eq!(f.app.engine_window(&window).is_none(), held, "{home}");
            f.app.show_held_windows();
            f.pump();
            assert!(f.app.engine_window(&window).is_some(), "{home}");
            let state = f.app.store().snapshot();
            assert_eq!(state.tabs[&tab].url, expected, "held {held}, {home}");
        }
    }
}
