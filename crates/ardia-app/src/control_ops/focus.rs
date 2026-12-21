use std::time::Duration;

use ardia_state::TabId;
use ardia_state::actions::Action;
use futures::channel::oneshot;
use serde_json::{Value, json};

use super::kit::{now, or_done, refused};
use super::table::{Done, SocketMethod, method};
use super::targets::tab_of;
use crate::coordinator::{AppCoordinator, ShellEffect};
use crate::ipc::ControlError;

const PIN_MOVE_LIMIT: Duration = Duration::from_secs(1);
const FOCUS_CONFIRM_LIMIT: Duration = Duration::from_millis(1500);
const FOCUS_WAIT: Duration = Duration::from_secs(5);

fn pin_moving(c: &AppCoordinator, tab: &TabId) -> Option<oneshot::Receiver<()>> {
    c.pin_moving(tab)
}

async fn settle_pin_move(weak: &std::sync::Weak<AppCoordinator>, tab: &TabId) {
    let Some(first) = weak.upgrade().and_then(|c| pin_moving(&c, tab)) else {
        return;
    };
    let mut limit = crate::counted::sleep_under("focus pin move", PIN_MOVE_LIMIT);
    let mut next = Some(first);
    while let Some(moved) = next.take() {
        if let futures::future::Either::Right(_) = futures::future::select(moved, &mut limit).await
        {
            break;
        }
        next = weak.upgrade().and_then(|c| pin_moving(&c, tab));
    }
}

fn focus(c: &AppCoordinator, connection: u64, params: Value, done: Done) {
    if c.config.background && !c.control_policy().handoff_in_background {
        return done(Err(refused(
            "Focusing a tab needs a visible window, and this Ardia runs in the background.",
        )));
    }
    let state = now(c);
    let tab = or_done!(tab_of(&state, params.get("tab")), done);
    let Some(initial) = state.tab(tab.as_str()) else {
        return done(Err(ControlError::new(
            "no_window",
            format!("There's no tab {tab}."),
        )));
    };
    let window = initial.window_id.clone();
    let profile = initial.profile_id.clone();
    let initial_holder = ardia_state::pin_share::holder_of(&state, &tab)
        .map(|holder| holder.id.clone())
        .filter(|holder| *holder != tab);
    let weak = c.weak();
    c.spawn(async move {
        settle_pin_move(&weak, &tab).await;
        if let Some(holder) = &initial_holder {
            settle_pin_move(&weak, holder).await;
        }
        let Some(c) = weak.upgrade() else {
            return;
        };
        if let Err(problem) = c.control_admits(connection, "tabs.focus") {
            return done(Err(problem));
        }
        let state = now(&c);
        let at_target = |id: &TabId| {
            state
                .tab(id.as_str())
                .is_some_and(|shown| shown.window_id == window && shown.profile_id == profile)
        };
        let target_tab = if at_target(&tab) {
            tab.clone()
        } else if let Some(holder) = initial_holder.as_ref().filter(|holder| at_target(holder)) {
            holder.clone()
        } else {
            return done(Err(ControlError::new("no_window", "That tab just closed.")));
        };
        let pin_holder = ardia_state::pin_share::holder_of(&state, &target_tab)
            .map(|holder| holder.id.clone())
            .filter(|holder| *holder != target_tab);
        if let Err(problem) = c.dispatch_action(Action::ActivateTab {
            tab: target_tab.clone(),
        }) {
            return done(Err(ControlError::new(
                "failed",
                format!("Ardia didn't activate tab {target_tab}: {problem}."),
            )));
        }
        settle_pin_move(&weak, &target_tab).await;
        if let Some(holder) = &pin_holder {
            settle_pin_move(&weak, holder).await;
        }
        let Some(c) = weak.upgrade() else {
            return;
        };
        if let Err(problem) = c.control_admits(connection, "tabs.focus") {
            return done(Err(problem));
        }
        let state = now(&c);
        let in_target = |id: &TabId| {
            state
                .tab(id.as_str())
                .is_some_and(|shown| shown.window_id == window && shown.profile_id == profile)
        };
        let swapped_to = pin_holder.filter(|holder| {
            in_target(holder)
                && state
                    .active_tab(window.as_str())
                    .is_some_and(|shown| shown.id == *holder)
        });
        let resolved_tab = match swapped_to {
            Some(holder) => holder,
            None if in_target(&target_tab) => target_tab,
            None => {
                return done(Err(ControlError::new("no_window", "That tab just closed.")));
            }
        };
        let mut focus_rx = c.wait_platform_focus();
        c.effect(ShellEffect::FocusWindow {
            window: window.clone(),
        });
        let mut limit = crate::counted::sleep_under("tabs.focus confirm", FOCUS_CONFIRM_LIMIT);
        loop {
            let after = now(&c);
            let window_focused = c.platform_focus_window().as_ref() == Some(&window);
            let profile_shown = after
                .window(window.as_str())
                .is_some_and(|shown| shown.profile_id == profile);
            let tab_active = after
                .active_tab(window.as_str())
                .is_some_and(|active| active.id == resolved_tab);
            if window_focused && profile_shown && tab_active {
                return done(Ok(json!({
                    "ok": true,
                    "tab": resolved_tab.as_str(),
                    "window": window.as_str(),
                    "focused": true,
                })));
            }
            if let futures::future::Either::Right(_) =
                futures::future::select(focus_rx, &mut limit).await
            {
                break;
            }
            focus_rx = c.wait_platform_focus();
        }
        done(Err(ControlError::new(
            "failed",
            format!("Ardia couldn't confirm focus on tab {resolved_tab}."),
        )))
    });
}

pub const METHODS: &[SocketMethod] = &[method! {
    "tabs.focus", true, Later(focus) wait Some(FOCUS_WAIT),
    "{ ok, tab, window, focused }",
    "Activate a tab, bring its window to the front, and fail unless native window focus is confirmed.",
    json!({
        "type": "object",
        "properties": { "tab": { "type": "string" } },
        "required": ["tab"],
        "additionalProperties": false
    }),
}];

#[cfg(test)]
mod tests {
    use std::sync::{Arc, mpsc};

    use ardia_engine::{BrowserEngine, MockBrowserEngine};
    use ardia_state::ids::IdGen;

    use super::*;
    use crate::coordinator::CoordinatorConfig;

    type Queue = std::rc::Rc<std::cell::RefCell<Vec<crate::coordinator::LocalTask>>>;

    fn make_app(tag: &str, background: bool) -> (Arc<AppCoordinator>, Queue) {
        let store = Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(tag)));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let config = CoordinatorConfig {
            background,
            ..CoordinatorConfig::default()
        };
        let app = AppCoordinator::new(store, engine, config);
        let queue: Queue = Default::default();
        let sink = queue.clone();
        app.attach_spawner(move |task| sink.borrow_mut().push(task));
        app.start();
        app.pump();
        (app, queue)
    }

    fn poll_queued(queue: &Queue) {
        let waker = futures::task::noop_waker();
        let mut context = std::task::Context::from_waker(&waker);
        let tasks: Vec<_> = queue.borrow_mut().drain(..).collect();
        let mut still_pending = Vec::new();
        for mut task in tasks {
            if task.as_mut().poll(&mut context).is_pending() {
                still_pending.push(task);
            }
        }
        queue.borrow_mut().extend(still_pending);
    }

    fn recv_pumping(
        app: &AppCoordinator,
        queue: &Queue,
        rx: &mpsc::Receiver<Result<Value, ControlError>>,
        limit: Duration,
    ) -> Result<Value, ControlError> {
        let deadline = std::time::Instant::now() + limit;
        loop {
            app.pump();
            poll_queued(queue);
            if let Ok(reply) = rx.try_recv() {
                return reply;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for focus reply"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn tabs_focus_confirms_only_after_native_window_focus_and_refuses_background() {
        let (visible, queue) = make_app("ctrl-tabs-focus-native", false);
        let first = visible
            .answer_control("tabs.list", &json!({}))
            .expect("tabs.list")[0]["id"]
            .as_str()
            .expect("tab id")
            .to_owned();
        let opened = visible
            .answer_control("new_tab", &json!({ "url": "https://example.com" }))
            .expect("new_tab");
        let window_id = opened["window"].as_str().expect("window").to_owned();

        let (tx, rx) = mpsc::channel();
        focus(
            &visible,
            0,
            json!({ "tab": first }),
            Box::new(move |res| {
                let _ = tx.send(res);
            }),
        );
        visible.pump();
        poll_queued(&queue);
        visible.follow_platform_focus(Some(&ardia_state::WindowId::new(window_id.clone())));
        let confirmed =
            recv_pumping(&visible, &queue, &rx, Duration::from_secs(3)).expect("focus ok");
        assert_eq!(confirmed["ok"], json!(true));
        assert_eq!(confirmed["focused"], json!(true));
        assert_eq!(confirmed["tab"], json!(first));
        assert_eq!(confirmed["window"], json!(window_id));

        let (bg, bg_queue) = make_app("ctrl-tabs-focus-bg", true);
        let bg_tab = bg
            .answer_control("tabs.list", &json!({}))
            .expect("tabs.list")[0]["id"]
            .as_str()
            .expect("tab id")
            .to_owned();
        let (btx, brx) = mpsc::channel();
        focus(
            &bg,
            0,
            json!({ "tab": bg_tab }),
            Box::new(move |res| {
                let _ = btx.send(res);
            }),
        );
        let refused_err = recv_pumping(&bg, &bg_queue, &brx, Duration::from_secs(2))
            .expect_err("background refuses focus");
        assert_eq!(refused_err.code, "refused");
    }

    #[test]
    fn tabs_focus_fails_when_native_focus_never_arrives() {
        let (visible, queue) = make_app("ctrl-tabs-focus-unconfirmed", false);
        let first = visible
            .answer_control("tabs.list", &json!({}))
            .expect("tabs.list")[0]["id"]
            .as_str()
            .expect("tab id")
            .to_owned();
        let (tx, rx) = mpsc::channel();
        focus(
            &visible,
            0,
            json!({ "tab": first }),
            Box::new(move |res| {
                let _ = tx.send(res);
            }),
        );
        let err = recv_pumping(&visible, &queue, &rx, Duration::from_secs(4))
            .expect_err("unconfirmed focus must fail");
        assert_eq!(err.code, "failed");
    }
}
