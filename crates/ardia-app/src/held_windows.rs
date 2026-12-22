use std::cell::Cell;
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use ardia_state::actions::{ActionError, Outcome};
use ardia_state::{Action, BrowserState, ProfileId, WindowId};

use crate::coordinator::{AppCoordinator, ShellEffect};
use crate::launch_open::LaunchWindow;

pub(crate) type HeldWindows = parking_lot::Mutex<HashSet<WindowId>>;

thread_local! {
    static FROM_SYNC: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn at_launch(launch: Option<LaunchWindow>, state: &BrowserState) -> HeldWindows {
    let regular = state.windows.values().filter(|w| w.kind.is_saved());
    let held = regular
        .filter(|_| launch == Some(LaunchWindow::Private))
        .map(|w| w.id.clone());
    HeldWindows::new(held.collect())
}

impl AppCoordinator {
    pub(crate) fn holds_window(&self, window: &WindowId) -> bool {
        self.held_windows.lock().contains(window)
    }

    pub(crate) fn holds_windows(&self) -> bool {
        !self.held_windows.lock().is_empty()
    }

    pub(crate) fn shown_state(&self) -> Arc<BrowserState> {
        let state = self.store().snapshot();
        let held = self.held_windows.lock();
        if held.is_empty() {
            return state;
        }
        let mut shown = (*state).clone();
        Arc::make_mut(&mut shown.windows).retain(|id, _| !held.contains(id));
        Arc::make_mut(&mut shown.window_order).retain(|id| !held.contains(id));
        Arc::make_mut(&mut shown.focus_order).retain(|id| !held.contains(id));
        Arc::new(shown)
    }

    pub(crate) fn show_held_windows(&self) -> bool {
        if std::mem::take(&mut *self.held_windows.lock()).is_empty() {
            return false;
        }
        crate::auto_clean_up::start(self);
        self.schedule_release_notes_after_update();
        self.mark_dirty();
        true
    }

    pub(crate) fn show_held_window_in(&self, profile: Option<&ProfileId>) -> bool {
        if !self.show_held_windows() && !self.reopen_owed_window() {
            return false;
        }
        let state = self.store().snapshot();
        let asked = |id: &&WindowId| {
            let shows = state.window(id.as_str()).map(|w| &w.profile_id);
            profile.is_none_or(|profile| shows == Some(profile))
        };
        let Some(window) = state.main_window_for(profile).filter(asked).cloned() else {
            return false;
        };
        self.dispatch_quietly(Action::FocusWindow { window });
        true
    }

    fn reopen_owed_window(&self) -> bool {
        if !self.closed_window_owed.swap(false, Ordering::Relaxed)
            || !crate::last_window::closed_window_waits(&self.store().snapshot())
        {
            return false;
        }
        self.open_last_window_or_new(crate::last_window::LastWindowSource::Launch);
        true
    }

    pub(crate) fn show_held_windows_if_asked(&self) {
        if !self.holds_windows() {
            return;
        }
        let shown = self.shown_state();
        if shown.windows.values().any(|w| w.kind.is_saved()) {
            self.show_held_windows();
        }
    }

    pub(crate) fn show_held_windows_clicked_into(&self, action: &Action) {
        if let Action::NewTab { window, .. } = action {
            self.show_if_held(window);
        }
    }

    pub(crate) fn show_held_windows_focused_by(&self, action: &Action) {
        match action {
            Action::FocusWindow { window } => self.show_if_held(window),
            Action::ActivateTab { tab } if self.holds_windows() => {
                if let Some(tab) = self.store().snapshot().tab(tab.as_str()) {
                    self.show_if_held(&tab.window_id);
                }
            }
            _ => {}
        }
    }

    pub(crate) fn show_held_windows_to_focus(&self, effect: &ShellEffect) {
        if let ShellEffect::FocusWindow { window }
        | ShellEffect::FocusWindowWithToken { window, .. } = effect
        {
            self.show_if_held(window);
        }
    }

    fn show_if_held(&self, window: &WindowId) {
        if self.holds_window(window) {
            self.show_held_windows();
        }
    }

    pub(crate) fn dispatch_from_sync(&self, action: Action) -> Result<Outcome, ActionError> {
        let before = FROM_SYNC.replace(true);
        let outcome = self.dispatch_action(action);
        FROM_SYNC.set(before);
        outcome
    }

    pub(crate) fn dispatch_to_store(&self, action: Action) -> Result<Outcome, ActionError> {
        if !self.holds_windows() {
            return self.store().dispatch(action);
        }
        let from_sync = FROM_SYNC.get();
        let (action, opens_held) = match action {
            Action::OpenWindow {
                kind,
                profile: Some(profile),
                url,
                ..
            } if from_sync => {
                let url = url.unwrap_or_default();
                (Action::OpenBackgroundWindow { kind, profile, url }, true)
            }
            other => (other, false),
        };
        let before = self.store().snapshot();
        let outcome = self.store().dispatch(action)?;
        if opens_held && let Some(window) = outcome.window.clone() {
            self.held_windows.lock().insert(window);
        }
        if !from_sync && self.switched_a_held_window(&before) {
            if self.on_main_thread() {
                self.show_held_windows();
            } else {
                self.post(|app| {
                    app.show_held_windows();
                });
            }
        }
        Ok(outcome)
    }

    fn switched_a_held_window(&self, before: &BrowserState) -> bool {
        let after = self.store().snapshot();
        self.held_windows.lock().iter().any(|window| {
            let was = before.active_tab(window.as_str()).map(|t| &t.id);
            let now = after.active_tab(window.as_str()).map(|t| &t.id);
            now.is_some() && now != was && was.is_some_and(|t| after.tabs.contains_key(t))
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use ardia_engine::{BrowserEngine, MockBrowserEngine};
    use ardia_state::model::TabPin;
    use ardia_state::persistence::session::SESSION;
    use ardia_state::windows::WindowKind;
    use ardia_state::{BrowserStore, DataDir, NewTab, TabId};
    use serde_json::Value;

    use super::*;
    use crate::coordinator::CoordinatorConfig;

    fn open(kind: WindowKind, url: Option<&str>) -> Action {
        Action::OpenWindow {
            kind,
            profile: None,
            url: url.map(str::to_owned),
            frame: None,
        }
    }

    fn settle(app: &AppCoordinator) {
        for _ in 0..12 {
            app.poll_parked();
            if app.pump().rounds == 0 && app.poll_parked() == 0 {
                break;
            }
        }
    }

    struct Launch {
        app: Arc<AppCoordinator>,
        data: DataDir,
        saved: Value,
        private: WindowId,
        held: Vec<WindowId>,
        tab: TabId,
        other_tab: TabId,
        _dir: tempfile::TempDir,
        _scope: crate::control_scope::Entered,
    }

    impl Launch {
        fn private(start_fresh: bool) -> Launch {
            Launch::after(start_fresh, |_| {})
        }

        fn after(start_fresh: bool, seed: impl FnOnce(&BrowserStore)) -> Launch {
            let scope = crate::control_scope::ControlScope::isolated();
            let dir = tempfile::tempdir().unwrap();
            let data = DataDir::new(dir.path());
            let (store, _) = BrowserStore::open(data.clone(), Default::default()).unwrap();
            for url in ["https://first.test/", "https://second.test/"] {
                let window = store.dispatch(open(WindowKind::Main, Some(url)));
                let window = window.unwrap().window.unwrap();
                let tab = NewTab {
                    url: Some("https://other.test/".into()),
                    background: true,
                    ..NewTab::default()
                };
                store.dispatch(Action::NewTab { window, tab }).unwrap();
            }
            let patch = ardia_state::settings::SettingsPatch::new()
                .set("cleanUpInactiveTabsAfterMinutes", 1)
                .set("restoreSession", !start_fresh);
            let from_sync = false;
            store
                .dispatch(Action::UpdateSettings { patch, from_sync })
                .unwrap();
            seed(&store);
            assert!(store.flush(Duration::from_secs(5)));
            drop(store);
            let saved = session(&data);
            let (store, _) = BrowserStore::open(data.clone(), Default::default()).unwrap();
            let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
            let config = CoordinatorConfig {
                launch_window: Some(LaunchWindow::Private),
                ..CoordinatorConfig::default()
            };
            let app = AppCoordinator::new(Arc::new(store), engine, config);
            crate::auto_clean_up::start(&app);
            app.take_launch(&["--incognito".to_owned()], Vec::new());
            app.start();
            settle(&app);
            let state = app.store().snapshot();
            let of = |kind| {
                let mine = state.windows.values().filter(move |w| w.kind == kind);
                mine.map(|w| w.id.clone()).collect::<Vec<_>>()
            };
            let (private, held) = (of(WindowKind::Incognito), of(WindowKind::Main));
            assert_eq!(private.len(), 1);
            assert_eq!(
                app.shown_state().window_order.as_slice(),
                private.as_slice()
            );
            let tab = held.first().and_then(|w| state.active_tab(w.as_str()));
            let mut others = state
                .tabs
                .values()
                .filter(|t| t.url == "https://other.test/");
            Launch {
                tab: tab.map_or_else(|| TabId::new("none"), |t| t.id.clone()),
                other_tab: others
                    .next()
                    .map_or_else(|| TabId::new("none"), |t| t.id.clone()),
                private: private[0].clone(),
                held,
                app,
                data,
                saved,
                _dir: dir,
                _scope: scope,
            }
        }

        fn assert_held(&self, why: &str) {
            assert!(self.app.holds_windows(), "{why}");
            for window in &self.held {
                assert_eq!(self.app.engine_window(window), None, "{why}: {window}");
            }
            assert_eq!(self.app.engine_tab(&self.tab), None, "{why}: a page loaded");
            assert!(self.app.auto_clean_up.get().is_none(), "{why}: clean-up");
        }

        fn regular(&self) -> Vec<WindowId> {
            let state = self.app.store().snapshot();
            let regular = |id: &&WindowId| state.windows[*id].kind.is_saved();
            state.window_order.iter().filter(regular).cloned().collect()
        }

        fn assert_shown(&self, why: &str) {
            assert!(!self.app.holds_windows(), "{why}");
            assert!(self.regular().starts_with(&self.held), "{why}: the order");
            for window in &self.held {
                assert!(self.app.engine_window(window).is_some(), "{why}: {window}");
            }
            assert!(self.app.auto_clean_up.get().is_some(), "{why}: clean-up");
        }

        fn close_private(&self) {
            let window = self.private.clone();
            self.app.dispatch_quietly(Action::CloseWindow { window });
            settle(&self.app);
        }
    }

    fn differences(at: &str, was: &Value, now: &Value, found: &mut Vec<String>) {
        match (was, now) {
            (Value::Object(was), Value::Object(now)) => {
                let keys: std::collections::BTreeSet<_> = was.keys().chain(now.keys()).collect();
                for key in keys {
                    let (was, now) = (was.get(key), now.get(key));
                    let (was, now) = (was.unwrap_or(&Value::Null), now.unwrap_or(&Value::Null));
                    differences(&format!("{at}/{key}"), was, now, found);
                }
            }
            (Value::Array(was), Value::Array(now)) if was.len() == now.len() => {
                for (index, (was, now)) in was.iter().zip(now).enumerate() {
                    differences(&format!("{at}/{index}"), was, now, found);
                }
            }
            _ if was != now => found.push(format!("{at}: {was} -> {now}")),
            _ => {}
        }
    }

    fn session(data: &DataDir) -> Value {
        let text = std::fs::read_to_string(data.root().join(SESSION)).unwrap();
        serde_json::from_str(&text).unwrap()
    }

    #[test]
    fn a_private_launch_holds_every_regular_window_and_saves_the_session_as_it_was() {
        let launch = Launch::private(false);
        assert_eq!(launch.held.len(), 2);
        launch.assert_held("at launch");
        assert_eq!(launch.app.focused_window().as_ref(), Some(&launch.private));
        launch.close_private();
        launch.assert_held("after the private window closed");
        let closed = launch.app.run_command("closeTab", None);
        assert!(closed.is_err(), "nothing shown to close: {closed:?}");
        launch.assert_held("after a command with no window");
        assert!(crate::last_window::quits_without_windows(
            &launch.app.shown_state(),
            false,
            0
        ));
        assert!(launch.app.store().flush(Duration::from_secs(5)));
        let mut changed = Vec::new();
        differences("", &launch.saved, &session(&launch.data), &mut changed);
        let set_by_every_load = |line: &String| line.contains("/lastActiveAt: ");
        assert!(
            changed.iter().all(set_by_every_load),
            "{}",
            changed.join("\n")
        );
        assert!(changed.len() <= launch.held.len());
    }

    #[test]
    fn a_request_for_a_regular_window_shows_the_held_ones_and_quiet_work_does_not() {
        type Ask = fn(&Launch);
        let asks: [(&str, usize, Ask); 10] = [
            ("New Window", 2, |l| l.app.open_home_window_now(None)),
            ("the Dock", 2, |l| {
                l.close_private();
                l.app.reopen_from_dock(false);
            }),
            ("a window with a link", 3, |l| {
                let action = open(WindowKind::Main, Some("https://link.test/"));
                l.app.dispatch_quietly(action);
            }),
            ("a window opened past the app", 3, |l| {
                let _ = l.app.store().dispatch(open(WindowKind::Main, None));
            }),
            ("a tab in a held window", 2, |l| {
                let (window, tab) = (l.held[0].clone(), NewTab::default());
                l.app.dispatch_quietly(Action::NewTab { window, tab });
            }),
            ("a page the engine or a plugin opens there", 2, |l| {
                let (window, tab) = (l.held[0].clone(), NewTab::default());
                let _ = l.app.dispatch_to_store(Action::NewTab { window, tab });
            }),
            ("switching to another tab in a held window", 2, |l| {
                let tab = l.other_tab.clone();
                l.app.dispatch_quietly(Action::ActivateTab { tab });
            }),
            ("switching tabs after the launch tab closed", 2, |l| {
                let tabs = vec![l.tab.clone()];
                l.app.dispatch_quietly(Action::CloseTabs {
                    tabs,
                    last_closes_window: false,
                });
                settle(&l.app);
                assert!(l.app.holds_windows(), "closing a tab is no request");
                let tab = l.other_tab.clone();
                l.app.dispatch_quietly(Action::ActivateTab { tab });
            }),
            ("focusing a held window", 2, |l| {
                let window = l.held[1].clone();
                l.app.dispatch_quietly(Action::FocusWindow { window });
            }),
            ("focusing one with no window showing", 2, |l| {
                l.close_private();
                let front = l.app.store().snapshot().focus_order[0].clone();
                assert!(l.held.contains(&front), "already the store's front window");
                l.app
                    .dispatch_quietly(Action::FocusWindow { window: front });
            }),
        ];
        for (name, windows, ask) in asks {
            let launch = Launch::private(false);
            launch.assert_held(name);
            ask(&launch);
            launch.app.mark_dirty();
            settle(&launch.app);
            launch.assert_shown(name);
            assert_eq!(launch.regular().len(), windows, "{name}");
        }
        let launch = Launch::private(false);
        let window = launch.held[0].clone();
        let tab = NewTab {
            background: true,
            ..NewTab::default()
        };
        launch.app.dispatch_quietly(Action::NewTab { window, tab });
        settle(&launch.app);
        launch.assert_held("a background tab from another device");
    }

    #[test]
    fn new_window_in_a_profile_opens_in_that_profile() {
        for start_fresh in [false, true] {
            let launch = Launch::private(start_fresh);
            let work = ProfileId::new("work");
            launch.app.dispatch_quietly(Action::CreateProfileAs {
                id: work.clone(),
                name: "Work".into(),
                color: None,
                icon: None,
            });
            launch.app.open_home_window_now(Some(work.clone()));
            settle(&launch.app);
            let state = launch.app.store().snapshot();
            let regular = state.windows.values().filter(|w| w.kind.is_saved());
            assert_eq!(regular.count(), launch.held.len() + 1);
            let front = launch.app.focused_window().unwrap();
            assert_eq!(state.windows[&front].profile_id, work, "{start_fresh}");
        }
    }

    #[test]
    fn settings_changed_twice_while_held_reach_the_held_windows_each_time() {
        let launch = Launch::private(false);
        let (window, tab) = (launch.held[0].clone(), launch.tab.clone());
        let zoomed = tab.clone();
        launch.app.dispatch_quietly(Action::SetZoom {
            tab: zoomed,
            zoom: 1.25,
        });
        launch.app.dispatch_quietly(Action::ToggleSidebar {
            window: window.clone(),
        });
        let before = launch.app.store().snapshot();
        assert_eq!(before.windows[&window].auto_hide_tabs, Some(true));
        for (key, value) in [
            ("defaultPageZoom", Value::from(1.25)),
            ("defaultPageZoom", Value::from(1.5)),
            ("autoHideTabs", Value::from(true)),
            ("autoHideTabs", Value::from(false)),
        ] {
            let patch = ardia_state::settings::SettingsPatch::new().set(key, value);
            let from_sync = false;
            launch
                .app
                .dispatch_quietly(Action::UpdateSettings { patch, from_sync });
        }
        let state = launch.app.store().snapshot();
        assert!((state.tabs[&tab].zoom - 1.5).abs() < 1e-3);
        assert_eq!(state.windows[&window].auto_hide_tabs, None);
        settle(&launch.app);
        launch.assert_held("after changing settings");
    }

    #[test]
    fn a_second_private_launch_keeps_them_held_and_a_plain_one_shows_them() {
        let normal = ardia_engine::LinkActivation::Normal;
        let launch = Launch::private(false);
        let urls = ["https://again.test/".to_owned()];
        launch.app.open_relaunch_window(true, &urls, normal.clone());
        settle(&launch.app);
        launch.assert_held("a second private launch");
        assert_eq!(launch.app.shown_state().windows.len(), 2);
        launch.app.open_relaunch_window(false, &[], normal);
        settle(&launch.app);
        launch.assert_shown("a plain second launch");
        assert_eq!(launch.regular(), launch.held);
    }

    #[test]
    fn a_link_from_another_app_is_never_left_out_of_sight_unless_the_app_asked() {
        use ardia_engine::LinkActivation;
        let link = |launch: &Launch, activation| {
            let single = crate::links::Batch::SINGLE;
            let url = "https://link.test/";
            assert!(launch.app.open_url_activated(url, single, activation));
            settle(&launch.app);
            let state = launch.app.store().snapshot();
            let tab = state.tabs.values().find(|t| t.url == url).unwrap();
            state.windows[&tab.window_id].clone()
        };
        let in_tabs = |store: &BrowserStore| {
            let patch = ardia_state::settings::SettingsPatch::new();
            let patch = patch.set("openLinksInLittleArdia", false);
            let from_sync = false;
            store
                .dispatch(Action::UpdateSettings { patch, from_sync })
                .unwrap();
        };
        let launch = Launch::after(false, in_tabs);
        let private = link(&launch, LinkActivation::Normal);
        assert_eq!(private.id, launch.private, "the window in front takes it");
        launch.assert_held("a link in the private window");

        let launch = Launch::private(false);
        launch.close_private();
        let little = link(&launch, LinkActivation::Normal);
        assert_eq!(little.kind, WindowKind::LittleArdia);
        launch.assert_held("a link in Little Ardia");

        let launch = Launch::after(false, in_tabs);
        launch.close_private();
        let regular = link(&launch, LinkActivation::Background);
        assert!(launch.held.contains(&regular.id));
        launch.assert_held("a link its app wanted in the background");
        let regular = link(&launch, LinkActivation::Normal);
        assert!(launch.held.contains(&regular.id));
        launch.assert_shown("a link someone clicked");
    }

    #[test]
    fn a_background_tab_someone_opens_in_ardia_shows_the_window_it_went_to() {
        let launch = Launch::private(false);
        let tab = NewTab {
            background: true,
            url: Some("https://clicked.test/".into()),
            ..NewTab::default()
        };
        let window = launch.held[0].clone();
        ardia_ui::host::UiHost::dispatch(&*launch.app, Action::NewTab { window, tab });
        settle(&launch.app);
        launch.assert_shown("a tab clicked open in the background");
    }

    #[test]
    fn a_store_page_asked_for_shows_the_window_it_went_to() {
        let launch = Launch::private(false);
        let state = launch.app.store().snapshot();
        let profile = state.windows[&launch.held[0]].profile_id.clone();
        let page = "https://chromewebstore.google.com/detail/abc".to_owned();
        launch.app.open_in_extension_profile(&profile, &[page]);
        settle(&launch.app);
        launch.assert_shown("a store page");
    }

    #[test]
    fn new_window_brings_back_a_session_that_ended_by_closing_its_last_window() {
        let launch = Launch::after(false, |store| {
            for window in store.snapshot().window_order.iter().cloned() {
                store.dispatch(Action::CloseWindow { window }).unwrap();
            }
        });
        assert!(launch.held.is_empty() && !launch.app.holds_windows());
        launch.app.open_home_window_now(None);
        settle(&launch.app);
        assert_eq!(launch.regular().len(), 1, "no empty window next to it");
        let state = launch.app.store().snapshot();
        assert!(state.tabs.values().any(|t| t.url == "https://second.test/"));
        launch.app.open_home_window_now(None);
        settle(&launch.app);
        assert_eq!(launch.regular().len(), 2, "the next one is a new window");
    }

    #[test]
    fn a_window_sync_opens_for_a_sent_tab_waits_with_the_held_ones() {
        let work = ProfileId::new("work");
        let launch = Launch::after(false, |store| {
            let made = Action::CreateProfileAs {
                id: work.clone(),
                name: "Work".into(),
                color: None,
                icon: None,
            };
            store.dispatch(made).unwrap();
        });
        let app = &launch.app;
        let quitting = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let sync = ardia_sync::host::SyncHost::new(app.store().clone(), Some(app.weak()), quitting);
        let sent = Action::OpenWindow {
            kind: WindowKind::Main,
            profile: Some(work),
            url: Some("https://sent.test/".into()),
            frame: None,
        };
        let sent = sync.dispatch(sent).unwrap().window.unwrap();
        settle(app);
        launch.assert_held("a tab sent from another device");
        assert!(app.holds_window(&sent) && app.engine_window(&sent).is_none());
        assert_eq!(app.focused_window().as_ref(), Some(&launch.private));
        let front = app.store().snapshot().focus_order.first().cloned();
        assert_eq!(front.as_ref(), Some(&launch.private));
        app.open_home_window_now(None);
        settle(app);
        launch.assert_shown("New Window after a sent tab");
        assert!(app.engine_window(&sent).is_some());
        assert_eq!(launch.regular().len(), 3);
    }

    #[test]
    fn tabs_closed_on_another_device_never_show_the_held_windows() {
        for launch_tab_is_a_pin in [true, false] {
            let launch = Launch::after(false, |store| {
                if !launch_tab_is_a_pin {
                    let patch = ardia_state::settings::SettingsPatch::new()
                        .set("restoreTabsUnloaded", true)
                        .set("newTabOpens", "commandBar");
                    let from_sync = false;
                    let set = Action::UpdateSettings { patch, from_sync };
                    store.dispatch(set).unwrap();
                    return;
                }
                let state = store.snapshot();
                for window in state.window_order.iter() {
                    let tab = state.active_tab(window.as_str()).unwrap().id.clone();
                    let pin = Some(TabPin::TILE);
                    store.dispatch(Action::SetPin { tab, pin }).unwrap();
                }
            });
            let app = &launch.app;
            let active = |state: &BrowserState| -> Vec<TabId> {
                let active = |w: &WindowId| state.active_tab(w.as_str()).unwrap().id.clone();
                launch.held.iter().map(active).collect()
            };
            let state = app.store().snapshot();
            let at_launch = active(&state);
            let is_pin = |t: &TabId| state.tabs[t].is_pinned();
            assert!(at_launch.iter().all(|t| is_pin(t) == launch_tab_is_a_pin));
            let in_held = launch
                .held
                .iter()
                .flat_map(|w| state.windows[w].tab_ids.iter());
            let tabs: Vec<TabId> = in_held
                .filter(|t| !is_pin(t) && !state.tabs[*t].url.is_empty())
                .cloned()
                .collect();
            assert_eq!(tabs.len(), if launch_tab_is_a_pin { 2 } else { 4 });
            let quitting = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let sync =
                ardia_sync::host::SyncHost::new(app.store().clone(), Some(app.weak()), quitting);
            let closed = Action::CloseTabsClosedElsewhere { tabs };
            sync.dispatch(closed).unwrap();
            settle(app);
            let state = app.store().snapshot();
            assert!(at_launch.iter().all(|t| state.tabs.contains_key(t)));
            let replaced = active(&state) != at_launch;
            assert_eq!(replaced, !launch_tab_is_a_pin, "a new tab took over");
            launch.assert_held("tabs closed on another device");
            app.open_home_window_now(None);
            settle(app);
            launch.assert_shown("New Window after that");
        }
    }

    #[test]
    fn a_crash_while_held_loses_no_saved_window_or_tab() {
        let launch = Launch::private(false);
        let before = launch.app.store().snapshot();
        for saved_first in [false, true] {
            if saved_first {
                launch
                    .app
                    .dispatch_quietly(Action::SetLastTabKeepsWindow { keeps: true });
                assert!(launch.app.store().flush(Duration::from_secs(5)));
            }
            let crashed = tempfile::tempdir().unwrap();
            let left = launch.data.root().join(SESSION);
            std::fs::copy(left, crashed.path().join(SESSION)).unwrap();
            let data = DataDir::new(crashed.path());
            let (store, _) = BrowserStore::open(data, Default::default()).unwrap();
            let after = store.snapshot();
            assert_eq!(*after.window_order, launch.held, "{saved_first}");
            for window in &launch.held {
                let (was, now) = (&before.windows[window], &after.windows[window]);
                assert_eq!(was.tab_ids, now.tab_ids);
                assert_eq!(was.active_tab(), now.active_tab());
                let url = |state: &BrowserState, tab: &TabId| state.tabs[tab].url.clone();
                assert!(
                    was.tab_ids
                        .iter()
                        .all(|t| url(&before, t) == url(&after, t))
                );
            }
        }
    }

    #[test]
    fn two_profiles_come_back_together_and_new_window_picks_the_one_asked_for() {
        let work = ProfileId::new("work");
        let launch = Launch::after(false, |store| {
            let made = Action::CreateProfileAs {
                id: work.clone(),
                name: "Work".into(),
                color: None,
                icon: None,
            };
            store.dispatch(made).unwrap();
            let opened = Action::OpenWindow {
                kind: WindowKind::Main,
                profile: Some(work.clone()),
                url: Some("https://work.test/".into()),
                frame: None,
            };
            store.dispatch(opened).unwrap();
            let default = store.snapshot().window_order[0].clone();
            store
                .dispatch(Action::FocusWindow { window: default })
                .unwrap();
        });
        assert_eq!(launch.held.len(), 3);
        launch.assert_held("two profiles");
        launch.app.open_home_window_now(Some(work.clone()));
        settle(&launch.app);
        launch.assert_shown("New Window in Work");
        assert_eq!(launch.regular(), launch.held, "no extra window");
        let front = launch.app.focused_window().unwrap();
        let state = launch.app.store().snapshot();
        assert_eq!(state.windows[&front].profile_id, work);
    }

    #[test]
    fn with_start_fresh_there_is_nothing_to_hold_and_new_window_opens_one() {
        let launch = Launch::private(true);
        assert!(launch.held.is_empty() && !launch.app.holds_windows());
        launch.app.open_home_window_now(None);
        settle(&launch.app);
        let state = launch.app.store().snapshot();
        assert_eq!(
            state.windows.values().filter(|w| w.kind.is_saved()).count(),
            1
        );
    }
}
