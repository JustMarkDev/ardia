use ardia_engine::EngineTabId;
use ardia_state::{BrowserState, TabId, Topics};
use serde_json::json;

use crate::control_methods::{eligible_tab, last_focused_eligible};
use crate::coordinator::AppCoordinator;
use crate::engine_cli_counts::STATUS_CALL;

pub const NO_PAGE: i32 = -1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SentActive {
    tab: Option<EngineTabId>,
    chrome_tab: i32,
}

impl Default for SentActive {
    fn default() -> Self {
        SentActive {
            tab: None,
            chrome_tab: NO_PAGE,
        }
    }
}

#[derive(Clone)]
pub(crate) struct PendingActiveTab {
    revision: u64,
    token: crate::counted::Token,
}

pub fn shown_tab(state: &BrowserState) -> Option<TabId> {
    let window = last_focused_eligible(state)?;
    let tab = state.active_tab(window.as_str())?;
    (!tab.url.is_empty() && eligible_tab(state, tab.id.as_str())).then(|| tab.id.clone())
}

impl AppCoordinator {
    pub(crate) fn note_cli_active_tab_update(&self, topics: Topics, revision: u64) {
        if topics.intersects(
            Topics::WINDOWS
                | Topics::TABS
                | Topics::SPLITS
                | Topics::FOCUS
                | Topics::LIVE
                | Topics::SETTINGS,
        ) {
            let mut token = crate::counted::token();
            let mut owed = self.cli_active_tab_owed.lock();
            if owed.as_ref().is_some_and(|prev| prev.token != token) {
                token = None;
            }
            *owed = Some(PendingActiveTab { revision, token });
        }
    }

    pub(crate) fn report_cli_active_tab_owed(&self, showing_windows: bool) {
        let pending = {
            let mut owed = self.cli_active_tab_owed.lock();
            if showing_windows {
                owed.clone()
            } else {
                owed.take()
            }
        };
        if let Some(pending) = pending {
            let (revision, state) = self.store().current();
            let token = pending.token.filter(|_| pending.revision == revision);
            ardia_telemetry::counts::counting_under(token, || {
                self.report_cli_active_tab_for(&state);
            });
        }
    }

    pub(crate) fn report_cli_active_tab(&self) {
        if !self.on_main_thread() {
            self.post_effect_under(crate::counted::token(), Self::report_cli_active_tab);
            return;
        }
        self.report_cli_active_tab_for(&self.store().snapshot());
    }

    fn report_cli_active_tab_for(&self, state: &BrowserState) {
        let Some(engine) = self.engine().filter(|engine| engine.is_started()) else {
            return;
        };
        if !state.settings.cli_control {
            return;
        }
        let engine_tab = shown_tab(state).and_then(|tab| self.engine_tab(&tab));
        let sent = self.bridge.lock().cli_active_tab;
        if engine_tab.is_some() && sent.tab == engine_tab {
            return;
        }
        let chrome_tab = engine_tab
            .and_then(|tab| engine.tab_info(tab).ok())
            .filter(|info| !info.closed && info.tab_id >= 0)
            .map_or(NO_PAGE, |info| info.tab_id);
        self.bridge.lock().cli_active_tab = SentActive {
            tab: engine_tab.filter(|_| chrome_tab != NO_PAGE),
            chrome_tab,
        };
        if sent.chrome_tab == chrome_tab {
            return;
        }
        ardia_telemetry::counts::count("cli_active_tab_reports");
        drop(engine.call_service(
            STATUS_CALL,
            "",
            &json!({ "active": chrome_tab }).to_string(),
        ));
    }
}

#[cfg(test)]
mod tests {
    use ardia_engine::BrowserEngine;
    use ardia_engine::mock::MockCall;
    use ardia_state::actions::{Action, NewTab};
    use ardia_state::windows::WindowKind;
    use serde_json::{Value, json};

    use super::*;
    use crate::tab_lifecycle::tests::World;

    fn reported(world: &World) -> Vec<Value> {
        world
            .engine
            .take_calls()
            .into_iter()
            .filter_map(|call| match call {
                MockCall::Service { name, args, .. } if name == STATUS_CALL => {
                    args.get("active").cloned()
                }
                _ => None,
            })
            .collect()
    }

    fn control(world: &World, on: bool) {
        world.engine.set_service_handler(STATUS_CALL, |_, args| {
            let on = args.get("on").and_then(Value::as_bool) == Some(true);
            Ok(json!({ "state": if on { "on" } else { "off" }, "connections": 0, "generation": 1 }))
        });
        world.app.dispatch_quietly(Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("cliControl", on),
            from_sync: false,
        });
        world.pump();
        world.app.poll_parked();
        world.pump();
    }

    fn chrome_tab(world: &World, tab: &TabId) -> i32 {
        world
            .engine
            .tab_info(world.engine_tab(tab))
            .expect("tab info")
            .tab_id
    }

    #[test]
    fn the_selected_web_tab_of_the_focused_window_is_named_to_the_engine_while_control_is_on() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let world = World::new(1);
        let front = chrome_tab(&world, &world.front);
        assert!(front >= 0);
        assert_eq!(
            reported(&world),
            [json!(front)],
            "/ardia/active names the tab the user is looking at"
        );
        let window = world.app.store().snapshot().window_order[0].clone();
        let hidden = world.hidden[0].clone();
        world.app.dispatch_quietly(Action::ActivateTab {
            tab: hidden.clone(),
        });
        world.pump();
        assert_eq!(reported(&world), [json!(chrome_tab(&world, &hidden))]);
        world.app.dispatch_quietly(Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("showCliPill", false),
            from_sync: false,
        });
        world.pump();
        assert!(
            reported(&world).is_empty(),
            "an unchanged tab isn't sent again"
        );
        world.app.dispatch_quietly(Action::NewTab {
            window,
            tab: NewTab::default(),
        });
        world.pump();
        assert_eq!(
            reported(&world),
            [json!(NO_PAGE)],
            "a New Tab has no page to name"
        );
    }

    fn open_window(world: &World, kind: WindowKind, url: &str) -> TabId {
        world.app.dispatch_quietly(Action::OpenWindow {
            kind,
            profile: None,
            url: Some(url.into()),
            frame: None,
        });
        world.pump();
        let state = world.app.store().snapshot();
        state
            .tabs
            .values()
            .find(|tab| tab.url == url)
            .map(|tab| tab.id.clone())
            .expect("the new window's tab")
    }

    #[test]
    fn the_last_focused_normal_window_names_its_tab_and_a_private_window_is_passed_over() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let world = World::new(0);
        let first = world.app.store().snapshot().window_order[0].clone();
        assert_eq!(reported(&world), [json!(chrome_tab(&world, &world.front))]);
        let second = open_window(&world, WindowKind::Main, "https://second.example/");
        assert_eq!(
            reported(&world).last(),
            Some(&json!(chrome_tab(&world, &second))),
            "the newly focused window's tab is named once its page is there"
        );
        open_window(&world, WindowKind::Incognito, "https://private.example/");
        assert!(
            reported(&world).is_empty(),
            "a private window never takes the place of the last normal one"
        );
        world
            .app
            .dispatch_quietly(Action::FocusWindow { window: first });
        world.pump();
        assert_eq!(reported(&world), [json!(chrome_tab(&world, &world.front))]);
    }

    #[test]
    fn a_tab_chosen_while_control_was_off_is_named_when_it_comes_back_on() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let world = World::new(1);
        assert_eq!(reported(&world), [json!(chrome_tab(&world, &world.front))]);
        control(&world, false);
        world.app.report_cli_active_tab();
        world.pump();
        assert!(reported(&world).is_empty(), "control is off");
        control(&world, true);
        assert!(
            reported(&world).is_empty(),
            "the engine still holds the same tab across a restart of its server"
        );
        control(&world, false);
        let hidden = world.hidden[0].clone();
        world.app.dispatch_quietly(Action::ActivateTab {
            tab: hidden.clone(),
        });
        world.pump();
        assert!(
            reported(&world).is_empty(),
            "nothing is sent while control is off"
        );
        control(&world, true);
        assert_eq!(reported(&world), [json!(chrome_tab(&world, &hidden))]);
    }

    fn counted(consent: &Option<ardia_telemetry::Consent>) -> u64 {
        ardia_telemetry::counts::take(consent.as_ref())
            .get("cli_active_tab_reports")
            .and_then(Value::as_u64)
            .unwrap_or(0)
    }

    #[test]
    fn a_window_show_turn_publishes_the_latest_commit_even_before_its_notification() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let _started = crate::telemetry::test_client::start_isolated(true);
        let world = World::new(2);
        let on = ardia_telemetry::consent_now();
        assert!(on.is_some());
        reported(&world);
        counted(&on);
        let app = world.app.clone();
        let first = world.hidden[0].clone();
        let second = world.hidden[1].clone();
        let _subscription = world.app.store().subscribe(
            ardia_state::Interest::Topics(Topics::ALL),
            move |update| {
                if shown_tab(&update.state).as_ref() == Some(&first) {
                    let _unshared = ardia_telemetry::counts::counting_nothing();
                    app.dispatch_quietly(Action::ActivateTab {
                        tab: second.clone(),
                    });
                    app.windows_waiting_to_show
                        .store(true, std::sync::atomic::Ordering::Release);
                    app.pump();
                }
            },
        );
        world.app.dispatch_quietly(Action::ActivateTab {
            tab: world.hidden[0].clone(),
        });
        assert_eq!(
            reported(&world),
            [json!(chrome_tab(&world, &world.hidden[1]))]
        );
        assert_eq!(counted(&on), 0);
        world.pump();
        assert!(reported(&world).is_empty());
    }

    #[test]
    fn a_report_is_counted_under_the_consent_of_the_update_that_asked_for_it() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let started = crate::telemetry::test_client::start_isolated(false);
        let world = World::new(2);
        let [first, second] = [world.hidden[0].clone(), world.hidden[1].clone()];
        let activate = |tab: &TabId| {
            world
                .app
                .dispatch_quietly(Action::ActivateTab { tab: tab.clone() });
        };
        let named = |tab: &TabId| json!(chrome_tab(&world, tab));
        reported(&world);

        activate(&first);
        started
            .client
            .set_sharing(true, ardia_telemetry::SharingSource::Settings, None);
        let on = ardia_telemetry::consent_now();
        assert!(on.is_some());
        world.pump();
        assert_eq!(reported(&world), [named(&first)]);
        assert_eq!(counted(&on), 0, "asked for while sharing was off");

        activate(&second);
        world.pump();
        assert_eq!(reported(&world), [named(&second)]);
        assert_eq!(counted(&on), 1, "asked for while sharing is on");

        {
            let _unshared = ardia_telemetry::counts::counting_nothing();
            activate(&world.front);
        }
        activate(&first);
        world.pump();
        assert_eq!(
            reported(&world),
            [named(&first)],
            "two updates in one turn report once"
        );
        assert_eq!(counted(&on), 0, "the turn began with an unshared update");

        world.app.dispatch_quietly(Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("showCliPill", false),
            from_sync: false,
        });
        let target = world.front.clone();
        world.app.post_under(None, move |coordinator| {
            coordinator.dispatch_quietly(Action::ActivateTab { tab: target });
        });
        world.pump();
        assert_eq!(
            reported(&world),
            [named(&world.front)],
            "an unshared switch after an opted-in settings update still sends"
        );
        assert_eq!(
            counted(&on),
            0,
            "an earlier opted-in settings update must not authorize a later unshared switch"
        );

        let (store, next, seen) = (world.app.store().clone(), first.clone(), named(&second));
        world
            .engine
            .set_service_handler(STATUS_CALL, move |_, args| {
                if args.get("active") == Some(&seen) {
                    let _ = store.dispatch(Action::ActivateTab { tab: next.clone() });
                }
                Ok(Value::Null)
            });
        activate(&second);
        world.pump();
        assert_eq!(
            reported(&world),
            [named(&second), named(&first)],
            "an update that lands while a report is sent gets its own"
        );
        assert_eq!(counted(&on), 2);
    }

    #[test]
    fn a_window_with_no_page_sends_nothing_the_engine_does_not_already_know() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let world = World::new(0);
        let window = world.app.store().snapshot().window_order[0].clone();
        world.app.dispatch_quietly(Action::NewTab {
            window,
            tab: NewTab::default(),
        });
        world.pump();
        control(&world, false);
        world.engine.take_calls();
        control(&world, true);
        assert!(
            reported(&world).is_empty(),
            "the engine already knows there is no page"
        );
    }
}
