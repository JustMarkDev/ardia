use ardia_state::actions::Action;
use ardia_state::agent_forks::{CloseVerdict, ForkLedger, ForkRefusal, ForkSource};
use ardia_state::{BrowserState, TabId};
use serde_json::{Value, json};

use super::kit::{failed, no_window, refused};
use super::table::{SocketMethod, method};
use crate::control_methods::last_focused_eligible;
use crate::control_scope::PerScope;
use crate::coordinator::{AppCoordinator, LeaveState};
use crate::ipc::ControlError;

static FORKS: PerScope<ForkLedger<TabId, String>> = PerScope::new();

const SESSION_PATTERN: &str = "^[A-Za-z0-9._-]{1,64}$";
const CLONES_OPENED: &str = "cli_tab_clones_opened";
const CLONES_CLOSED_ON_DISCONNECT: &str = "cli_tab_clones_closed_on_disconnect";
const CLOSES_MORE: &str = "closing it would also close its window or another tab";
const STATE_NOT_COPIED: &str = "this engine couldn't copy the page with its history, session storage and scroll position (an unloaded tab, a WebKit page, or Windows until #6646), so no clone was left open; pass preserveState: false to open the same address in a fresh background tab instead";

fn tethered(connection: u64, session: &str) -> String {
    format!("{connection}\u{0}{session}")
}

fn with_forks<R>(state: &BrowserState, run: impl FnOnce(&mut ForkLedger<TabId, String>) -> R) -> R {
    FORKS.with(|forks| {
        forks.retain_open(|tab| state.tab(tab.as_str()).is_some());
        run(forks)
    })
}

fn hidden(id: &str) -> ControlError {
    no_window(format!("There's no tab {id} the ardia command can use."))
}

fn source_of(state: &BrowserState, params: &Value) -> Result<TabId, ControlError> {
    let id = match params.get("tab").and_then(Value::as_str) {
        Some(id) => TabId::new(id),
        None => last_focused_eligible(state)
            .and_then(|w| state.active_tab(w.as_str()).map(|t| t.id.clone()))
            .ok_or_else(|| no_window("No window the ardia command can use has a tab open."))?,
    };
    let source = ForkSource::of(state, id.as_str()).ok_or_else(|| hidden(id.as_str()))?;
    match source.refusal() {
        None => Ok(id),
        Some(ForkRefusal::Private) => Err(hidden(id.as_str())),
        Some(other) => Err(refused(format!(
            "Tab {id} can't be cloned: {}.",
            other.reason()
        ))),
    }
}

fn has_copyable_page(c: &AppCoordinator, state: &BrowserState, source: &TabId) -> bool {
    let holder = ardia_state::pin_share::holder_of_page(state.tab(source.as_str()).map(|t| &**t))
        .unwrap_or(source);
    let live = ardia_state::pin_share::live_page_of(state, holder);
    c.page_engine_of(state, &live) != ardia_state::model::PageEngine::Webkit
        && c.engine_tab(&live).is_some()
}

pub fn forget_closed_clones(state: &BrowserState) {
    with_forks(state, |_| ());
}

fn removes_only(c: &AppCoordinator, tabs: &[TabId]) -> bool {
    let state = c.store().snapshot();
    let Ok((next, _)) = state.reduce(
        Action::ForgetTabs {
            tabs: tabs.to_vec(),
        },
        ardia_state::store::now_ms(),
        c.store().ids(),
    ) else {
        return false;
    };
    state
        .tabs
        .keys()
        .filter(|tab| !next.tabs.contains_key(*tab))
        .all(|tab| tabs.contains(tab))
        && state
            .windows
            .keys()
            .all(|window| next.windows.contains_key(window))
}

fn close_quietly(c: &AppCoordinator, tabs: Vec<TabId>) -> Result<(), String> {
    if tabs.is_empty() {
        return Ok(());
    }
    if !removes_only(c, &tabs) {
        return Err(CLOSES_MORE.to_owned());
    }
    {
        let mut guard = c.bridge.lock();
        let bridge = &mut *guard;
        bridge.leave_states.extend(
            tabs.iter()
                .filter_map(|tab| bridge.tabs.by_left(tab).copied())
                .map(|page| (page, LeaveState::Confirmed)),
        );
    }
    crate::close_warnings::without_warnings(|| c.dispatch_action(Action::ForgetTabs { tabs }))
        .map(drop)
        .map_err(|problem| format!("closing it failed: {problem}"))
}

fn clone_tab(c: &AppCoordinator, connection: u64, params: &Value) -> Result<Value, ControlError> {
    let state = c.store().snapshot();
    let source = source_of(&state, params)?;
    let flag =
        |key: &str, default: bool| params.get(key).and_then(Value::as_bool).unwrap_or(default);
    let background = flag("background", true);
    let preserve_state = flag("preserveState", true);
    let until_disconnect = flag("untilDisconnect", false);
    if until_disconnect && connection == 0 {
        return Err(refused(
            "untilDisconnect needs a socket connection that stays open.",
        ));
    }
    let session = params
        .get("session")
        .and_then(Value::as_str)
        .unwrap_or("default");
    let owner = if until_disconnect {
        tethered(connection, session)
    } else {
        session.to_owned()
    };
    if preserve_state && !has_copyable_page(c, &state, &source) {
        return Err(refused(format!(
            "Tab {source} wasn't cloned: {STATE_NOT_COPIED}."
        )));
    }
    let copy = c
        .dispatch_action(Action::DuplicateTab {
            tab: source.clone(),
            background,
        })
        .map_err(|problem| failed(format!("Tab {source} wasn't cloned: {problem}")))?
        .tab
        .ok_or_else(|| failed(format!("Tab {source} wasn't cloned.")))?;
    let copied =
        c.bridge.lock().runtime(&copy).page_origin == crate::coordinator::PageOrigin::EngineCopy;
    if preserve_state && !copied {
        let Err(kept) = close_quietly(c, vec![copy.clone()]) else {
            return Err(refused(format!(
                "Tab {source} wasn't cloned: {STATE_NOT_COPIED}."
            )));
        };
        let after = c.store().snapshot();
        with_forks(&after, |forks| {
            forks.record(
                copy.clone(),
                source.clone(),
                owner,
                until_disconnect.then_some(connection),
            )
        });
        return Err(refused(format!(
            "Tab {source} wasn't cloned with its state, and its fresh copy {copy} stays open because {kept}; close it with tabs.closeClone once that changes."
        )));
    }
    if copied
        && let (Some(engine), Some(engine_tab)) = (c.engine(), c.engine_tab(&copy))
        && let Err(problem) = engine.tab_command(engine_tab, ardia_engine::TabCommand::LoadIfNeeded)
    {
        log::debug!("tab clone {copy} waits to load until it's shown: {problem}");
    }
    let after = c.store().snapshot();
    with_forks(&after, |forks| {
        forks.record(
            copy.clone(),
            source.clone(),
            owner,
            until_disconnect.then_some(connection),
        )
    });
    ardia_telemetry::counts::count(CLONES_OPENED);
    let row = crate::control_tabs::tab_row(&after, copy.as_str());
    Ok(json!({
        "tabId": copy.as_str(),
        "windowId": row["window"],
        "url": row["url"],
        "title": row["title"],
        "background": background,
        "sourceTabId": source.as_str(),
        "preserved": copied,
        "session": session,
        "untilDisconnect": until_disconnect,
        "tab": row,
    }))
}

fn close_clone(c: &AppCoordinator, connection: u64, params: &Value) -> Result<Value, ControlError> {
    let state = c.store().snapshot();
    let id = params
        .get("tab")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !crate::control_methods::eligible_tab(&state, id) {
        return Err(hidden(id));
    }
    let tab = TabId::new(id);
    let session = params
        .get("session")
        .and_then(Value::as_str)
        .unwrap_or("default");
    let verdict = with_forks(&state, |forks| {
        let tethered_verdict = forks.verdict(&tab, &tethered(connection, session));
        if tethered_verdict == CloseVerdict::OwnClone {
            tethered_verdict
        } else {
            forks.verdict(&tab, &session.to_owned())
        }
    });
    match verdict {
        CloseVerdict::NotAClone => {
            return Err(refused(format!(
                "Tab {id} isn't a clone from tabs.clone, so the ardia command leaves it open."
            )));
        }
        CloseVerdict::OtherOwner => {
            return Err(refused(format!(
                "Tab {id} is a clone another session or connection made, so this one leaves it open."
            )));
        }
        CloseVerdict::OwnClone => {}
    }
    if let Err(kept) = close_quietly(c, vec![tab.clone()]) {
        return Err(refused(format!(
            "Tab {id} stays open because {kept}, so the ardia command leaves it open."
        )));
    }
    let after = c.store().snapshot();
    let closed = after.tab(id).is_none();
    if closed {
        with_forks(&after, |forks| forks.forget(&tab));
    }
    Ok(json!({ "tab": id, "closed": closed }))
}

pub fn close_clones_of(c: &AppCoordinator, connection: u64) {
    let state = c.store().snapshot();
    let mine = with_forks(&state, |forks| forks.tethered_to(connection));
    for tab in &mine {
        if let Err(kept) = close_quietly(c, vec![tab.clone()]) {
            log::debug!("tab clone {tab} stays open: {kept}");
        }
    }
    let after = c.store().snapshot();
    let gone = mine
        .iter()
        .filter(|tab| after.tab(tab.as_str()).is_none())
        .count();
    with_forks(&after, |_| ());
    ardia_telemetry::counts::add(CLONES_CLOSED_ON_DISCONNECT, gone as u64);
}

pub const METHODS: &[SocketMethod] = &[
    method! {
        "tabs.clone", true, Now(clone_tab), "{tabId, windowId, url, title, background, sourceTabId, preserved, session, untilDisconnect, tab}",
        "Fork a tab into a background copy an agent can drive while the person keeps the original: same profile, container and cookies, with the page's back and forward history, session storage and scroll position copied by the engine. The person's active tab and focused window stay as they were. The copy belongs to the session that made it (and to this connection with untilDisconnect, closing when it ends); tabs.closeClone closes only such copies, never the tab they came from. A private tab, a Peek, or a tab outside a normal window or Little Ardia is refused. When the engine can't copy the page's state (an unloaded tab, a WebKit page, or Windows until #6646) the call is refused unless preserveState is false, which opens the same address fresh",
        json!({ "type": "object", "properties": {
            "tab": { "type": "string", "description": "The tab to copy, from windows or tabs.list (default: the focused window's active tab)" },
            "background": { "type": "boolean", "description": "false shows the copy (default true: the person's tab stays active)" },
            "preserveState": { "type": "boolean", "description": "false allows a fresh load of the same address when the engine can't copy history, session storage and scroll (default true)" },
            "session": { "type": "string", "pattern": SESSION_PATTERN, "description": "The ardia command session that owns the copy (default default)" },
            "untilDisconnect": { "type": "boolean", "description": "Close the copy when this connection closes (default false)" }
        }, "additionalProperties": false })
    },
    method! {
        "tabs.closeClone", true, Now(close_clone), "{tab, closed}",
        "Close a copy tabs.clone made for this session (or this connection, with untilDisconnect). Any other tab, including the one the copy came from, is refused and stays open",
        json!({ "type": "object", "properties": {
            "tab": { "type": "string", "description": "A tabId tabs.clone answered" },
            "session": { "type": "string", "pattern": SESSION_PATTERN, "description": "The session that made the copy (default default)" }
        }, "required": ["tab"], "additionalProperties": false })
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tab_lifecycle::tests::World;
    use ardia_engine::BrowserEngine;

    fn unload(world: &World, tab: &TabId) {
        if let Some(page) = world.app.engine_tab(tab) {
            world.app.unbind_tab(tab);
            let _ = world.engine.close_now(page);
        }
        world.app.dispatch_quietly(Action::ForgetPages {
            tabs: vec![tab.clone()],
        });
        world.pump();
        assert!(world.app.engine_tab(tab).is_none());
    }

    fn tab_count(world: &World) -> usize {
        world.app.store().snapshot().tabs.len()
    }

    #[test]
    fn an_engine_copy_keeps_the_persons_tab_active_and_is_marked_preserved() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let world = World::new(1);
        let window = world.app.store().snapshot().tabs[&world.front]
            .window_id
            .clone();
        let made =
            clone_tab(&world.app, 0, &json!({ "tab": world.front.as_str() })).expect("cloned");
        world.pump();
        assert_eq!(made["preserved"], true, "{made}");
        assert_eq!(made["sourceTabId"], world.front.as_str());
        let copy = TabId::new(made["tabId"].as_str().expect("a clone"));
        assert_eq!(
            world
                .app
                .store()
                .snapshot()
                .active_tab(window.as_str())
                .map(|t| t.id.clone()),
            Some(world.front.clone())
        );
        assert!(
            world.app.engine_tab(&copy).is_some(),
            "the clone is live for the agent"
        );
    }

    #[test]
    fn a_page_the_engine_cannot_copy_is_refused_and_leaves_no_tab_unless_fresh_is_allowed() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let world = World::new(1);
        let source = world.hidden[0].clone();
        unload(&world, &source);
        let before = tab_count(&world);
        let refused = clone_tab(&world.app, 0, &json!({ "tab": source.as_str() }))
            .expect_err("no state to copy");
        world.pump();
        assert_eq!(refused.code, "refused", "{}", refused.message);
        assert!(refused.message.contains("preserveState"));
        assert_eq!(
            tab_count(&world),
            before,
            "a refused clone leaves no tab behind"
        );
        unload(&world, &source);
        let fresh = clone_tab(
            &world.app,
            0,
            &json!({ "tab": source.as_str(), "preserveState": false }),
        )
        .expect("a fresh copy");
        world.pump();
        assert_eq!(fresh["preserved"], false, "{fresh}");
        assert_eq!(tab_count(&world), before + 1);
    }

    #[test]
    fn closing_refuses_the_source_and_a_disconnect_closes_only_tethered_clones() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let world = World::new(1);
        let tethered = clone_tab(
            &world.app,
            9,
            &json!({ "tab": world.front.as_str(), "untilDisconnect": true }),
        )
        .expect("cloned");
        let kept =
            clone_tab(&world.app, 9, &json!({ "tab": world.front.as_str() })).expect("cloned");
        world.pump();
        let refused = close_clone(&world.app, 9, &json!({ "tab": world.front.as_str() }))
            .expect_err("the person's tab");
        assert_eq!(refused.code, "refused");
        close_clones_of(&world.app, 9);
        world.pump();
        let state = world.app.store().snapshot();
        assert!(state.tab(world.front.as_str()).is_some());
        assert!(state.tab(tethered["tabId"].as_str().unwrap()).is_none());
        assert!(state.tab(kept["tabId"].as_str().unwrap()).is_some());
    }

    fn pinned_clone(world: &World, connection: u64, tethered: bool) -> TabId {
        let made = clone_tab(
            &world.app,
            connection,
            &json!({ "tab": world.front.as_str(), "untilDisconnect": tethered }),
        )
        .expect("cloned");
        let copy = TabId::new(made["tabId"].as_str().expect("a clone"));
        world.app.dispatch_quietly(Action::PinTabs {
            tabs: vec![copy.clone()],
            pin: Some(ardia_state::model::TabPin::TILE),
        });
        world.pump();
        assert!(
            world.app.store().snapshot().tabs[&copy].pin.is_some(),
            "the clone is pinned"
        );
        copy
    }

    #[test]
    fn a_pinned_clone_is_removed_by_close_clone_and_by_a_disconnect() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let world = World::new(1);
        let closed_by_call = pinned_clone(&world, 4, false);
        let answer =
            close_clone(&world.app, 4, &json!({ "tab": closed_by_call.as_str() })).expect("closed");
        world.pump();
        assert_eq!(answer["closed"], true, "{answer}");
        assert!(
            world
                .app
                .store()
                .snapshot()
                .tab(closed_by_call.as_str())
                .is_none()
        );
        let closed_by_hangup = pinned_clone(&world, 5, true);
        close_clones_of(&world.app, 5);
        world.pump();
        let state = world.app.store().snapshot();
        assert!(state.tab(closed_by_hangup.as_str()).is_none());
        assert!(state.tab(world.front.as_str()).is_some());
    }

    #[test]
    fn close_clone_answers_a_private_tab_exactly_like_an_unknown_one() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let world = World::new(0);
        let private = world
            .app
            .dispatch_action(Action::OpenWindow {
                kind: ardia_state::windows::WindowKind::Incognito,
                profile: None,
                url: Some("https://secret.example/".into()),
                frame: None,
            })
            .expect("a private window")
            .window
            .expect("its id");
        world.pump();
        let private_tab = world
            .app
            .store()
            .snapshot()
            .window(private.as_str())
            .expect("open")
            .tab_ids[0]
            .to_string();
        let hidden_answer =
            close_clone(&world.app, 1, &json!({ "tab": private_tab })).expect_err("hidden");
        let unknown_answer =
            close_clone(&world.app, 1, &json!({ "tab": "tab-nope" })).expect_err("unknown");
        assert_eq!(hidden_answer.code, "no_window");
        assert_eq!(hidden_answer.code, unknown_answer.code);
        assert_eq!(
            hidden_answer.message.replace(&private_tab, "<id>"),
            unknown_answer.message.replace("tab-nope", "<id>")
        );
    }

    #[test]
    fn a_clone_restored_by_undo_is_no_longer_the_agents() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let world = World::new(1);
        let window = world.app.store().snapshot().tabs[&world.front]
            .window_id
            .clone();
        let made = clone_tab(
            &world.app,
            12,
            &json!({ "tab": world.front.as_str(), "untilDisconnect": true }),
        )
        .expect("cloned");
        let copy = TabId::new(made["tabId"].as_str().expect("a clone"));
        world.pump();
        world.app.dispatch_quietly(Action::ClearUnpinned {
            window: window.clone(),
        });
        world.pump();
        assert!(world.app.store().snapshot().tab(copy.as_str()).is_none());
        world.app.dispatch_quietly(Action::UndoClear { window });
        world.pump();
        assert!(
            world.app.store().snapshot().tab(copy.as_str()).is_some(),
            "undo brings the tab back under its old id"
        );
        close_clones_of(&world.app, 12);
        world.pump();
        assert!(
            world.app.store().snapshot().tab(copy.as_str()).is_some(),
            "a tab the person brought back is theirs, not the disconnecting agent's"
        );
        let refused = close_clone(&world.app, 12, &json!({ "tab": copy.as_str() }))
            .expect_err("no longer a clone");
        assert_eq!(refused.code, "refused");
    }

    #[test]
    fn closing_a_clone_never_closes_its_window_or_the_persons_tab() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let world = World::new(0);
        let little = world
            .app
            .dispatch_action(Action::OpenWindow {
                kind: ardia_state::windows::WindowKind::LittleArdia,
                profile: None,
                url: Some("https://little.example/".into()),
                frame: None,
            })
            .expect("Little Ardia")
            .window
            .expect("its id");
        world.pump();
        let source = world
            .app
            .store()
            .snapshot()
            .window(little.as_str())
            .expect("open")
            .tab_ids[0]
            .clone();
        let made = clone_tab(
            &world.app,
            3,
            &json!({ "tab": source.as_str(), "untilDisconnect": true }),
        )
        .expect("cloned");
        let copy = TabId::new(made["tabId"].as_str().expect("a clone"));
        world.pump();
        world
            .app
            .dispatch_quietly(Action::ActivateTab { tab: copy.clone() });
        world.pump();
        unload(&world, &source);
        let answer = close_clone(&world.app, 3, &json!({ "tab": copy.as_str() }));
        world.pump();
        let state = world.app.store().snapshot();
        assert!(
            state.tab(source.as_str()).is_some(),
            "the person's tab stays"
        );
        assert!(state.window(little.as_str()).is_some(), "its window stays");
        match answer {
            Ok(closed) => {
                assert_eq!(closed["closed"], true);
                assert!(state.tab(copy.as_str()).is_none());
            }
            Err(refused) => {
                assert_eq!(refused.code, "refused");
                assert!(state.tab(copy.as_str()).is_some());
                let again = close_clone(&world.app, 3, &json!({ "tab": copy.as_str() }))
                    .expect_err("still owned, still refused for the same reason");
                assert!(
                    again.message.contains("would also close"),
                    "{}",
                    again.message
                );
            }
        }
        close_clones_of(&world.app, 3);
        world.pump();
        let state = world.app.store().snapshot();
        assert!(state.tab(source.as_str()).is_some());
        assert!(state.window(little.as_str()).is_some());
    }

    #[test]
    fn a_disconnect_leaves_a_tethered_clone_that_is_its_windows_last_tab() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let world = World::new(0);
        let little = world
            .app
            .dispatch_action(Action::OpenWindow {
                kind: ardia_state::windows::WindowKind::LittleArdia,
                profile: None,
                url: Some("https://little.example/".into()),
                frame: None,
            })
            .expect("Little Ardia")
            .window
            .expect("its id");
        world.pump();
        let source = world
            .app
            .store()
            .snapshot()
            .window(little.as_str())
            .expect("open")
            .tab_ids[0]
            .clone();
        let made = clone_tab(
            &world.app,
            3,
            &json!({ "tab": source.as_str(), "untilDisconnect": true }),
        )
        .expect("cloned");
        let copy = TabId::new(made["tabId"].as_str().expect("a clone"));
        world.pump();
        let normal = world.app.store().snapshot().tabs[&world.front]
            .window_id
            .clone();
        world.app.dispatch_quietly(Action::MoveTab {
            tab: source.clone(),
            window: normal,
            index: 0,
        });
        world.pump();
        assert!(!removes_only(&world.app, std::slice::from_ref(&copy)));
        close_clones_of(&world.app, 3);
        world.pump();
        let state = world.app.store().snapshot();
        assert!(state.tab(copy.as_str()).is_some(), "the clone stays");
        assert_eq!(
            with_forks(&state, |forks| forks.tethered_to(3)),
            vec![copy.clone()],
            "and stays this connection's"
        );
        assert!(
            state.tab(source.as_str()).is_some(),
            "the person's tab stays"
        );
        assert!(state.window(little.as_str()).is_some(), "its window stays");
        let again = close_clone(&world.app, 3, &json!({ "tab": copy.as_str() }))
            .expect_err("still owned, still refused for the same reason");
        assert!(again.message.contains(CLOSES_MORE), "{}", again.message);
    }

    #[test]
    fn a_close_the_quitting_store_rejects_is_reported_as_kept() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let dir = tempfile::tempdir().expect("a data dir");
        let (store, _) = ardia_state::BrowserStore::open(
            ardia_state::DataDir::new(dir.path()),
            Default::default(),
        )
        .expect("a store");
        let app = AppCoordinator::new(
            std::sync::Arc::new(store),
            std::sync::Arc::new(ardia_engine::MockBrowserEngine::started()),
            crate::CoordinatorConfig::default(),
        );
        let window = app
            .dispatch_action(Action::OpenWindow {
                kind: ardia_state::windows::WindowKind::Main,
                profile: None,
                url: None,
                frame: None,
            })
            .expect("a window")
            .window
            .expect("its id");
        for url in ["https://kept.example/", "https://other.example/"] {
            app.dispatch_quietly(Action::NewTab {
                window: window.clone(),
                tab: ardia_state::actions::NewTab {
                    url: Some(url.into()),
                    ..Default::default()
                },
            });
        }
        let kept = app
            .store()
            .snapshot()
            .tabs
            .values()
            .find(|tab| tab.url == "https://kept.example/")
            .map(|tab| tab.id.clone())
            .expect("the tab");
        assert!(removes_only(&app, std::slice::from_ref(&kept)));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        assert!(app.store().save_and_close_by(deadline).succeeded);
        let answer = close_quietly(&app, vec![kept.clone()]);
        assert!(
            answer.as_ref().is_err_and(|why| why.contains("quitting")),
            "{answer:?}"
        );
        assert!(app.store().snapshot().tab(kept.as_str()).is_some());
    }

    #[test]
    fn removes_only_rejects_a_removal_that_would_close_a_window() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let world = World::new(0);
        let little = world
            .app
            .dispatch_action(Action::OpenWindow {
                kind: ardia_state::windows::WindowKind::LittleArdia,
                profile: None,
                url: Some("https://only.example/".into()),
                frame: None,
            })
            .expect("Little Ardia")
            .window
            .expect("its id");
        world.pump();
        let only = world
            .app
            .store()
            .snapshot()
            .window(little.as_str())
            .expect("open")
            .tab_ids[0]
            .clone();
        assert!(!removes_only(&world.app, std::slice::from_ref(&only)));
    }
}
