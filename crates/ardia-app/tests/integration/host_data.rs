use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use ardia_app::{AppCoordinator, CoordinatorConfig, ShellEffect};
use ardia_engine::mock::MockCall;
use ardia_engine::{
    BrowserEngine, CastDialog, CastSink, EngineEvent, EngineTabId, GlobalCommand, HostPolicy,
    KeyEvent, KeyEventKind, MockBrowserEngine, Modifiers, ServiceEvent, TabCommand,
};
use ardia_platform::OsKind;
use ardia_state::actions::{Action, NewTab};
use ardia_state::settings::SettingsPatch;
use ardia_state::tabs::FindState;
use ardia_state::windows::{Popover, WindowKind};
use ardia_state::{PageUpdate, ProfileId, TabId, WindowId};
use ardia_ui::host::ExtensionCommand;
use ardia_ui::host_data::{
    CastDeviceState, ExtensionList, HostSubscription, HostTopics, ImportPlan, StageState,
    SyncFolderState,
};
use ardia_ui::settings::data::{SettingsCall, SettingsQuery};
use ardia_ui::{UiHost, UtilityWindowKind};
use parking_lot::Mutex;
use serde_json::{Value, json};

use crate::common::fresh_store;

struct Harness {
    engine: Arc<MockBrowserEngine>,
    app: Arc<AppCoordinator>,
}

type LocalQueue = Rc<RefCell<Vec<ardia_app::coordinator::LocalTask>>>;

impl Harness {
    fn new(config: CoordinatorConfig, setup: impl FnOnce(&MockBrowserEngine)) -> Self {
        let engine = Arc::new(MockBrowserEngine::started());
        setup(&engine);
        let shared: Arc<dyn BrowserEngine> = engine.clone();
        let app = AppCoordinator::new(Arc::new(fresh_store("hostdata")), shared, config);
        app.start();
        app.pump();
        Harness { engine, app }
    }

    fn plain() -> Self {
        Self::new(CoordinatorConfig::default(), |_| {})
    }

    fn with_data_dir(dir: &Path) -> Self {
        Self::new(
            CoordinatorConfig {
                data_dir: Some(dir.to_path_buf()),
                ..CoordinatorConfig::default()
            },
            |_| {},
        )
    }

    fn window(&self) -> WindowId {
        self.app.focused_window().expect("a window")
    }

    fn active(&self) -> TabId {
        let window = self.window();
        self.app
            .store()
            .snapshot()
            .active_tab(window.as_str())
            .map(|tab| tab.id.clone())
            .expect("an active tab")
    }

    fn new_tab(&self, tab: NewTab) -> TabId {
        let id = self
            .app
            .dispatch_action(Action::NewTab {
                window: self.window(),
                tab,
            })
            .unwrap()
            .tab
            .unwrap();
        self.app.pump();
        id
    }

    fn open_window(&self, kind: WindowKind, url: Option<&str>) -> WindowId {
        let win = self
            .app
            .dispatch_action(Action::OpenWindow {
                kind,
                profile: None,
                url: url.map(str::to_owned),
                frame: None,
            })
            .unwrap()
            .window
            .unwrap();
        self.app.pump();
        win
    }

    fn navigate(&self, tab: &TabId, input: &str) {
        self.app
            .dispatch_action(Action::Navigate {
                tab: tab.clone(),
                input: input.into(),
            })
            .unwrap();
        self.app.pump();
    }

    fn set_find(&self, tab: &TabId, query: &str) {
        self.app
            .dispatch_action(Action::SetFind {
                tab: tab.clone(),
                find: FindState {
                    open: true,
                    query: query.into(),
                    ..FindState::default()
                },
            })
            .unwrap();
        self.app.pump();
    }

    fn emit_service(&self, topic: &str, payload: Value) {
        self.engine.emit(EngineEvent::Service(ServiceEvent {
            topic: topic.into(),
            profile: None,
            off_the_record: false,
            payload,
        }));
        self.app.pump();
    }

    fn emit_app_url(&self, tab: EngineTabId, url: &str, user_gesture: bool) {
        self.engine.emit(EngineEvent::AppUrlRequested {
            tab,
            url: url.into(),
            user_gesture,
        });
        self.app.pump();
    }

    fn counter(&self, topics: HostTopics) -> (Arc<AtomicUsize>, HostSubscription) {
        let hits = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&hits);
        let subscription =
            self.app
                .host_signal()
                .expect("the app signals")
                .subscribe(topics, move |_| {
                    seen.fetch_add(1, Ordering::SeqCst);
                });
        (hits, subscription)
    }

    fn pump_until(&self, done: impl Fn(&AppCoordinator) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done(&self.app) {
            assert!(Instant::now() < deadline, "timed out waiting");
            self.app.poll_parked();
            self.app.pump();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn service_calls(&self, name: &str) -> Vec<Value> {
        self.engine
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                MockCall::Service {
                    name: called, args, ..
                } if called == name => Some(args),
                _ => None,
            })
            .collect()
    }

    fn has_global(&self, cmd: GlobalCommand) -> bool {
        self.engine.calls().contains(&MockCall::Global(cmd))
    }

    fn loaded_extensions(&self, window: &WindowId) -> ExtensionList {
        let state = self.app.store().snapshot();
        let profile = &state.window(window.as_str()).unwrap().profile_id;
        let owner = if profile.is_incognito() {
            profile.incognito_original()
        } else {
            profile.clone()
        };
        self.pump_until(|app| {
            let list = app.extensions(window);
            list.loaded && list.profile.as_ref() == Some(&owner)
        });
        self.app.extensions(window)
    }

    fn toolbar_ids(&self, window: &WindowId) -> Vec<String> {
        self.app
            .extensions(window)
            .toolbar()
            .iter()
            .map(|item| item.id.clone())
            .collect()
    }

    fn attach_queue(&self) -> LocalQueue {
        let queue: LocalQueue = Rc::default();
        let sink = Rc::clone(&queue);
        self.app
            .attach_spawner(move |task| sink.borrow_mut().push(task));
        queue
    }

    fn open_peek(&self, url: &str) -> TabId {
        let peek = self
            .app
            .dispatch_action(Action::OpenPeek {
                window: self.window(),
                url: url.into(),
                source: Some(self.active()),
            })
            .unwrap()
            .tab
            .unwrap();
        self.pump_until(|app| app.engine_tab(&peek).is_some());
        peek
    }

    fn report_cast(&self, tab: &TabId, id: i32) {
        self.engine.emit(EngineEvent::CastDialog {
            tab: self.app.engine_tab(tab),
            dialog: CastDialog {
                id,
                open: true,
                ..CastDialog::default()
            },
        });
        self.app.pump();
    }

    fn popover(&self) -> Option<Popover> {
        self.app
            .store()
            .snapshot()
            .window(self.window().as_str())
            .and_then(|window| window.chrome.popover.clone())
    }
}

fn poll_queue(queue: &LocalQueue, app: Option<&AppCoordinator>, rounds: usize) {
    let waker = futures::task::noop_waker();
    let mut context = std::task::Context::from_waker(&waker);
    for _ in 0..rounds {
        let batch: Vec<_> = queue.borrow_mut().drain(..).collect();
        if batch.is_empty() {
            break;
        }
        for mut task in batch {
            let _ = task.as_mut().poll(&mut context);
        }
        if let Some(app) = app {
            app.pump();
        }
    }
}

fn extensions_engine(engine: &MockBrowserEngine) {
    let pinned = Arc::new(Mutex::new(false));
    let listed = Arc::clone(&pinned);
    engine.set_service_handler("ac_extensions_list", move |_, _| {
        Ok(json!({"extensions": [
            {"id": "alpha", "name": "Alpha", "enabled": true, "pinned": true, "pinnedIndex": 0,
             "icon": "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==", "hasAction": true},
            {"id": "bravo", "name": "Bravo", "enabled": true, "pinned": *listed.lock(), "hasAction": true},
            {"id": "off", "name": "Off", "enabled": false}
        ]}))
    });
    engine.set_service_handler("ac_extensions_configure", move |_, args| {
        *pinned.lock() = args["options"]["pinned"].as_bool().unwrap_or(false);
        Ok(json!({"ok": true}))
    });
    engine.set_service_handler("ac_extensions_watch_actions", |_, _| {
        Ok(json!({"ok": true}))
    });
}

fn alpha_toggle_engine(engine: &MockBrowserEngine, pinned: Arc<Mutex<bool>>, configure: bool) {
    let listed = Arc::clone(&pinned);
    engine.set_service_handler("ac_extensions_list", move |_, _| {
        let is_pinned = *listed.lock();
        Ok(json!({"extensions": [
            {"id": "alpha", "name": "Alpha", "enabled": true, "pinned": is_pinned,
             "pinnedIndex": is_pinned.then_some(0), "hasAction": true}
        ]}))
    });
    if configure {
        engine.set_service_handler("ac_extensions_configure", move |_, args| {
            if let Some(value) = args["options"]["pinned"].as_bool() {
                *pinned.lock() = value;
            }
            Ok(json!({"ok": true}))
        });
    }
    engine.set_service_handler("ac_extensions_watch_actions", |_, _| {
        Ok(json!({"ok": true}))
    });
}

fn action_state_queries(engine: &MockBrowserEngine) -> usize {
    engine
        .calls()
        .iter()
        .filter(|call| matches!(call, MockCall::ExtensionActionStates(_)))
        .count()
}

fn write_bookmarks_html(dir: &Path, body: &str) -> std::path::PathBuf {
    let path = dir.join("bookmarks.html");
    std::fs::write(
        &path,
        format!("<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<DL><p>\n{body}</DL><p>"),
    )
    .unwrap();
    path
}

fn write_sync_json(dir: &Path, doc: Value) {
    std::fs::write(dir.join("sync.json"), doc.to_string()).unwrap();
}

#[test]
fn extensions_list_icons_pin_settings_and_snapshot_caching() {
    let h = Harness::new(CoordinatorConfig::default(), extensions_engine);
    let window = h.window();
    let (hits, _sub) = h.counter(HostTopics::EXTENSIONS);
    let list = h.loaded_extensions(&window);
    assert!(hits.load(Ordering::SeqCst) >= 1);
    assert_eq!(list.items.len(), 3);
    let first_icon = list.find("alpha").unwrap().icon.clone().unwrap();
    assert!(Arc::ptr_eq(
        &first_icon,
        h.app
            .extensions(&window)
            .find("alpha")
            .unwrap()
            .icon
            .as_ref()
            .unwrap()
    ));
    assert_eq!(h.toolbar_ids(&window), ["alpha"]);
    assert_eq!(list.menu().len(), 2);
    assert!(!h.service_calls("ac_extensions_watch_actions").is_empty());

    h.app
        .extension_command(ardia_ui::host::ExtensionCommand::SetPinned {
            window: window.clone(),
            extension_id: "bravo".into(),
            pinned: true,
        });
    h.app.pump();
    assert_eq!(
        h.service_calls("ac_extensions_configure").last().unwrap()["id"],
        "bravo"
    );
    h.pump_until(|app| {
        app.extensions(&window)
            .find("bravo")
            .is_some_and(|item| item.pinned)
    });
    assert!(h.app.extensions(&window).find("bravo").unwrap().pinned);
    assert_eq!(h.app.extensions(&window).toolbar().len(), 2);

    let listings = h.service_calls("ac_extensions_list").len();
    let pinned = h.app.extensions(&window).items;
    h.emit_service("extensions.changed", json!({}));
    assert!(h.service_calls("ac_extensions_list").len() > listings);
    assert!(h.app.extensions(&window).loaded);
    h.pump_until(|app| !Arc::ptr_eq(&pinned, &app.extensions(&window).items));

    let other = h.new_tab(NewTab {
        url: Some("https://other.example/".into()),
        ..NewTab::default()
    });
    assert_eq!(h.active(), other);
    let queries = action_state_queries(&h.engine);
    assert!(h.app.extensions(&window).loaded);
    assert_eq!(action_state_queries(&h.engine), queries);
    h.emit_service("extensions.action", json!({}));
    let settled = action_state_queries(&h.engine);
    assert!(settled > queries);
    h.app.extensions(&window);
    h.app.extensions(&window);
    assert_eq!(action_state_queries(&h.engine), settled);

    let installed = Arc::new(Mutex::new(vec!["alpha"]));
    let listed = Arc::clone(&installed);
    let sh = Harness::new(CoordinatorConfig::default(), move |engine| {
        engine.set_service_handler("ac_extensions_list", move |_, _| {
            let items: Vec<Value> = listed
                .lock()
                .iter()
                .map(|id| json!({"id": id, "name": id, "enabled": true}))
                .collect();
            Ok(json!({ "extensions": items }))
        });
    });
    let profile = ProfileId::from(
        sh.app
            .store()
            .snapshot()
            .settings
            .default_profile_id
            .clone(),
    );
    let query = SettingsQuery::Extensions(profile);
    let count = |app: &AppCoordinator| {
        app.settings_value(&query)
            .and_then(|v| v["extensions"].as_array().map(Vec::len))
    };
    sh.pump_until(|app| count(app) == Some(1));
    installed.lock().push("bravo");
    sh.emit_service("extensions.changed", json!({}));
    sh.pump_until(|app| count(app) == Some(2));
}

#[test]
fn incognito_popup_reorder_and_side_panel_extensions() {
    let h = Harness::new(CoordinatorConfig::default(), |engine| {
        engine.set_service_handler("ac_extensions_list", |_, _| {
            Ok(json!({"extensions": [
                {"id": "alpha", "name": "Alpha", "enabled": true, "pinned": true, "pinnedIndex": 0,
                 "incognito": true, "hasAction": true},
                {"id": "bravo", "name": "Bravo", "enabled": true, "pinned": true, "pinnedIndex": 1,
                 "incognito": false, "hasAction": true}
            ]}))
        });
        engine.set_service_handler("ac_extensions_watch_actions", |_, _| {
            Ok(json!({"ok": true}))
        });
    });
    let private = h.open_window(WindowKind::Incognito, None);
    h.loaded_extensions(&private);
    let profile = h
        .app
        .store()
        .snapshot()
        .window(private.as_str())
        .unwrap()
        .profile_id
        .clone();
    assert!(profile.is_incognito());
    let feed = ardia_ui::content::toolbar_extensions::feed_from_host(&*h.app, &private, None);
    let shown: Vec<&str> = feed
        .actions_of(&profile)
        .iter()
        .map(|a| a.id.as_str())
        .collect();
    assert_eq!(shown, ["alpha"]);

    let h = Harness::new(CoordinatorConfig::default(), |engine| {
        extensions_engine(engine);
        engine.set_extension_popup("alpha", Some("chrome-extension://alpha/popup.html"));
    });
    let window = h.window();
    let tab = h.active();
    h.loaded_extensions(&window);
    let tabs_before = h
        .app
        .store()
        .snapshot()
        .view_tabs(window.as_str(), None)
        .len();
    let anchor = ardia_ui::window::layout::Rect::new(280.0, 100.0, 20.0, 20.0);
    h.app
        .extension_command(ardia_ui::host::ExtensionCommand::ExecuteAction {
            tab: tab.clone(),
            extension_id: "alpha".into(),
            anchor: Some(anchor),
        });
    h.app.pump();
    let popup = h.app.extension_popup(&window).expect("popup opens");
    assert_eq!(popup.anchor, Some(anchor));
    assert_eq!(
        (popup.extension_id.as_str(), popup.name.as_str()),
        ("alpha", "Alpha")
    );
    assert_eq!(
        h.app
            .store()
            .snapshot()
            .view_tabs(window.as_str(), None)
            .len(),
        tabs_before
    );
    h.engine.emit(EngineEvent::ExtensionActionPopup {
        tab: h.app.engine_tab(&tab),
        popup: json!({ "extensionId": "alpha" }),
    });
    h.app.pump();
    let popup = h.app.extension_popup(&window).expect("engine popup opens");
    assert_eq!(popup.anchor, None);
    h.app
        .extension_command(ardia_ui::host::ExtensionCommand::ExecuteAction {
            tab: tab.clone(),
            extension_id: "alpha".into(),
            anchor: None,
        });
    h.app.pump();
    assert!(h.app.extension_popup(&window).is_none());
    assert!(
        h.engine
            .calls()
            .iter()
            .any(|call| matches!(call, MockCall::Tab(_, TabCommand::CloseNow)))
    );
    h.app
        .extension_command(ardia_ui::host::ExtensionCommand::ExecuteAction {
            tab: tab.clone(),
            extension_id: "bravo".into(),
            anchor: None,
        });
    h.app.pump();
    assert!(h.app.extension_popup(&window).is_none());
    h.engine.emit(EngineEvent::ExtensionActionShortcut {
        tab: h.app.engine_tab(&tab),
        shortcut: json!({ "extensionId": "alpha" }),
    });
    h.app.pump();
    assert!(h.app.extension_popup(&window).is_some());
    h.app.dispatch(Action::SetPopover {
        window: window.clone(),
        popover: Some(Popover::Downloads),
    });
    assert!(h.app.extension_popup(&window).is_none());

    h.app
        .extension_command(ardia_ui::host::ExtensionCommand::ExecuteAction {
            tab: tab.clone(),
            extension_id: "alpha".into(),
            anchor: None,
        });
    h.app.pump();
    assert!(h.app.extension_popup(&window).is_some());
    h.app.dispatch(Action::SetCommandBar {
        window: window.clone(),
        state: ardia_state::windows::CommandBarState {
            open: true,
            ..Default::default()
        },
    });
    assert!(h.app.extension_popup(&window).is_none());

    h.app
        .extension_command(ardia_ui::host::ExtensionCommand::ExecuteAction {
            tab: tab.clone(),
            extension_id: "alpha".into(),
            anchor: None,
        });
    h.app.pump();
    assert!(h.app.extension_popup(&window).is_some());
    assert!(
        !h.app
            .store()
            .snapshot()
            .window(window.as_str())
            .expect("window")
            .chrome
            .command_bar
            .open
    );

    let _ = h.app.dispatch_action(Action::SetCommandBar {
        window: window.clone(),
        state: ardia_state::windows::CommandBarState {
            open: true,
            ..Default::default()
        },
    });
    assert!(h.app.extension_popup(&window).is_none());
    let _ = h.app.dispatch_action(Action::SetPopover {
        window: window.clone(),
        popover: Some(Popover::Downloads),
    });
    h.app
        .extension_command(ardia_ui::host::ExtensionCommand::ExecuteAction {
            tab,
            extension_id: "alpha".into(),
            anchor: None,
        });
    h.app.pump();
    assert!(h.app.extension_popup(&window).is_some());
    assert_eq!(
        h.app
            .store()
            .snapshot()
            .window(window.as_str())
            .expect("window")
            .chrome
            .popover,
        None
    );

    let h = Harness::new(CoordinatorConfig::default(), |engine| {
        engine.set_service_handler("ac_extensions_list", |_, _| {
            Ok(json!({"extensions": [
                {"id": "a", "name": "A", "enabled": true, "pinned": true, "pinnedIndex": 0, "sidePanel": "panel.html"},
                {"id": "b", "name": "B", "enabled": true, "pinned": true, "pinnedIndex": 1},
                {"id": "c", "name": "C", "enabled": true, "pinned": true, "pinnedIndex": 2}
            ]}))
        });
        engine.set_service_handler("ac_extensions_configure", |_, _| Ok(json!({"ok": true})));
        engine.set_service_handler("ac_extensions_watch_actions", |_, _| {
            Ok(json!({"ok": true}))
        });
    });
    let window = h.window();
    assert!(h.loaded_extensions(&window).find("a").unwrap().side_panel);
    h.app
        .extension_command(ardia_ui::host::ExtensionCommand::Move {
            window: window.clone(),
            extension_id: "a".into(),
            to: 2,
        });
    h.app.pump();
    assert_eq!(h.toolbar_ids(&window), ["b", "c", "a"]);
    assert_eq!(
        h.service_calls("ac_extensions_configure").last().unwrap()["options"]["pinnedIndex"],
        2
    );
    h.app
        .extension_command(ardia_ui::host::ExtensionCommand::ToggleSidePanel {
            window: window.clone(),
            extension_id: "a".into(),
        });
    h.app.pump();
    let panel = h.app.side_panel(&window).expect("side panel opens");
    assert_eq!(
        (panel.extension_id.as_str(), panel.title.as_str()),
        ("a", "A")
    );
    h.app
        .extension_command(ardia_ui::host::ExtensionCommand::ToggleSidePanel {
            window: window.clone(),
            extension_id: "a".into(),
        });
    h.app.pump();
    assert!(h.app.side_panel(&window).is_none());
}

fn delayed_extension_tab() -> (Harness, WindowId, TabId) {
    let h = Harness::new(
        CoordinatorConfig {
            delays_new_tab_pages: true,
            ..Default::default()
        },
        |engine| {
            extensions_engine(engine);
            engine.set_extension_popup("alpha", Some("chrome-extension://alpha/popup.html"));
            engine.set_side_panel_on_action_click("bravo", true);
        },
    );
    let window = h.window();
    h.app.dispatch(Action::UpdateSettings {
        patch: SettingsPatch::new().set("newTabOpens", "commandBar"),
        from_sync: false,
    });
    h.loaded_extensions(&window);
    let tab = h.new_tab(NewTab::default());
    assert_eq!(h.active(), tab);
    assert!(h.app.engine_tab(&tab).is_none());
    (h, window, tab)
}

#[test]
fn new_tab_extension_actions_use_the_blank_tabs_own_page_and_keep_it_selected() {
    let (h, window, tab) = delayed_extension_tab();
    let click = |id: &str| {
        h.app.extension_command(ExtensionCommand::ExecuteAction {
            tab: tab.clone(),
            extension_id: id.into(),
            anchor: None,
        });
        h.app.pump();
    };
    let count = h.app.store().snapshot().tabs.len();
    click("alpha");
    assert_eq!(
        h.app.extension_popup(&window).unwrap().extension_id,
        "alpha"
    );
    let page = h.app.engine_tab(&tab).unwrap();
    assert!(
        h.engine
            .calls()
            .contains(&MockCall::ExtensionActionStates(page))
    );
    click("alpha");
    assert!(h.app.extension_popup(&window).is_none());
    click("bravo");
    assert_eq!(h.app.side_panel(&window).unwrap().extension_id, "bravo");
    assert_eq!(h.app.engine_tab(&tab), Some(page));
    let state = h.app.store().snapshot();
    assert_eq!(state.tabs.len(), count);
    assert!(state.tab(tab.as_str()).unwrap().shows_new_tab());
    assert_eq!(h.active(), tab);
}

#[test]
fn new_tab_extension_panel_menu_waits_for_chromium_and_toggles_once() {
    let (h, window, tab) = delayed_extension_tab();
    h.engine.defer_tab_opens(true);
    let toggle = || {
        h.app.extension_command(ExtensionCommand::ToggleSidePanel {
            window: window.clone(),
            extension_id: "bravo".into(),
        });
        h.app.pump();
    };
    toggle();
    assert!(h.app.side_panel(&window).is_none());
    let page = h.app.engine_tab(&tab).expect("the menu requests a page");
    h.engine.finish_tab_open(page);
    h.app.pump();
    assert_eq!(h.app.side_panel(&window).unwrap().extension_id, "bravo");
    toggle();
    assert!(h.app.side_panel(&window).is_none());
}

#[test]
fn new_tab_extension_shortcut_targets_the_shown_tab_instead_of_the_last_web_page() {
    let (h, window, _) = delayed_extension_tab();
    let web = h.new_tab(NewTab {
        url: Some("https://previous.example/".into()),
        ..Default::default()
    });
    let previous = h.app.engine_tab(&web).unwrap();
    let blank = h.new_tab(NewTab::default());
    assert!(h.app.engine_tab(&blank).is_none());
    h.engine.emit(EngineEvent::ExtensionActionShortcut {
        tab: Some(previous),
        shortcut: json!({ "extensionId": "alpha" }),
    });
    h.app.pump();
    assert_eq!(
        h.app.extension_popup(&window).unwrap().extension_id,
        "alpha"
    );
    assert_ne!(h.app.engine_tab(&blank).unwrap(), previous);
    assert_eq!(h.active(), blank);
}

#[test]
fn new_tab_extension_action_does_not_follow_a_switch_while_chromium_is_opening() {
    let (h, window, tab) = delayed_extension_tab();
    h.engine.defer_tab_opens(true);
    h.app.extension_command(ExtensionCommand::ExecuteAction {
        tab: tab.clone(),
        extension_id: "bravo".into(),
        anchor: None,
    });
    let page = h.app.engine_tab(&tab).expect("the click requests a page");
    h.engine.defer_tab_opens(false);
    let next = h.new_tab(NewTab {
        url: Some("https://next.example/".into()),
        ..Default::default()
    });
    h.engine.finish_tab_open(page);
    h.app.pump();
    assert_eq!(h.active(), next);
    assert!(h.app.side_panel(&window).is_none());
}

#[test]
fn a_toolbar_click_whose_popup_the_engine_cannot_host_leaves_the_clicked_page_active() {
    let h = Harness::new(CoordinatorConfig::default(), |engine| {
        extensions_engine(engine);
        engine.set_extension_popup("alpha", Some("chrome-extension://alpha/popup.html"));
        engine.set_extension_views_unsupported(true);
    });
    let window = h.window();
    let tab = h.active();
    h.loaded_extensions(&window);
    let tabs_before = h
        .app
        .store()
        .snapshot()
        .view_tabs(window.as_str(), None)
        .len();
    h.app
        .extension_command(ardia_ui::host::ExtensionCommand::ExecuteAction {
            tab: tab.clone(),
            extension_id: "alpha".into(),
            anchor: None,
        });
    h.app.pump();
    assert!(h.app.extension_popup(&window).is_none());
    let state = h.app.store().snapshot();
    assert_eq!(
        state.view_tabs(window.as_str(), None).len(),
        tabs_before,
        "the popup page never opens as a tab, where it would read itself as the active tab"
    );
    assert_eq!(
        state
            .window(window.as_str())
            .and_then(|w| w.active_tab())
            .cloned(),
        Some(tab),
        "the clicked page stays the tab the extension's action targets"
    );
}

#[test]
fn a_toolbar_click_toggles_the_side_panel_of_an_extension_that_opens_it_on_action_click() {
    let h = Harness::new(CoordinatorConfig::default(), |engine| {
        extensions_engine(engine);
        engine.set_side_panel_on_action_click("alpha", true);
    });
    let window = h.window();
    let tab = h.active();
    h.loaded_extensions(&window);

    h.app
        .extension_command(ardia_ui::host::ExtensionCommand::ExecuteAction {
            tab: tab.clone(),
            extension_id: "alpha".into(),
            anchor: None,
        });
    h.app.pump();
    let panel = h
        .app
        .side_panel(&window)
        .expect("the click opens the extension's side panel");
    assert_eq!(
        (panel.extension_id.as_str(), panel.title.as_str()),
        ("alpha", "Alpha")
    );
    assert!(h.app.extension_popup(&window).is_none());

    h.app
        .extension_command(ardia_ui::host::ExtensionCommand::ExecuteAction {
            tab: tab.clone(),
            extension_id: "alpha".into(),
            anchor: None,
        });
    h.app.pump();
    assert!(
        h.app.side_panel(&window).is_none(),
        "a second click closes it"
    );

    h.engine.emit(EngineEvent::ExtensionActionShortcut {
        tab: h.app.engine_tab(&tab),
        shortcut: json!({ "extensionId": "alpha" }),
    });
    h.app.pump();
    assert_eq!(
        h.app.side_panel(&window).map(|panel| panel.extension_id),
        Some("alpha".to_owned()),
        "the extension's _execute_action key opens it like a click"
    );
}

#[test]
fn the_side_panel_shortcut_reopens_a_panel_closed_on_this_tab_before_the_panel_resyncs() {
    let h = Harness::new(CoordinatorConfig::default(), |engine| {
        extensions_engine(engine);
        engine.set_side_panel_on_action_click("alpha", true);
    });
    let window = h.window();
    let first = h.active();
    h.loaded_extensions(&window);
    h.app
        .extension_command(ardia_ui::host::ExtensionCommand::ExecuteAction {
            tab: first.clone(),
            extension_id: "alpha".into(),
            anchor: None,
        });
    h.app.pump();
    let second = h.new_tab(NewTab {
        url: Some("https://second.example/".into()),
        ..NewTab::default()
    });
    let _ = h.app.side_panel(&window);
    h.app.pump();
    h.app
        .extension_command(ardia_ui::host::ExtensionCommand::ExecuteAction {
            tab: second.clone(),
            extension_id: "alpha".into(),
            anchor: None,
        });
    h.app.pump();
    assert!(
        h.app.side_panel(&window).is_none(),
        "closed on the second tab"
    );
    h.app.dispatch(Action::ActivateTab { tab: first });
    let _ = h.app.side_panel(&window);
    h.app.pump();
    assert!(
        h.app.side_panel(&window).is_some(),
        "still open on the first tab"
    );

    h.app.dispatch(Action::ActivateTab {
        tab: second.clone(),
    });
    h.engine.emit(EngineEvent::ExtensionActionShortcut {
        tab: h.app.engine_tab(&second),
        shortcut: json!({ "extensionId": "alpha" }),
    });
    h.app.pump();
    assert_eq!(
        h.app.side_panel(&window).map(|panel| panel.extension_id),
        Some("alpha".to_owned()),
        "the shortcut reopens the panel the second tab had closed"
    );
}

#[test]
fn two_toolbar_clicks_under_a_peek_with_its_own_side_panel_open_it_then_keep_it_closed() {
    let h = Harness::new(CoordinatorConfig::default(), |engine| {
        extensions_engine(engine);
        engine.set_side_panel_on_action_click("alpha", true);
    });
    let window = h.window();
    let tab = h.active();
    h.loaded_extensions(&window);
    h.open_peek("https://peek-panel.example/");
    let render = || {
        let _ = h.app.side_panel(&window);
        h.app.pump();
        h.app.side_panel(&window).map(|panel| panel.extension_id)
    };

    h.app
        .extension_command(ardia_ui::host::ExtensionCommand::ExecuteAction {
            tab: tab.clone(),
            extension_id: "alpha".into(),
            anchor: None,
        });
    h.app.pump();
    assert_eq!(
        render(),
        Some("alpha".to_owned()),
        "the first click opens it"
    );

    h.app
        .extension_command(ardia_ui::host::ExtensionCommand::ExecuteAction {
            tab,
            extension_id: "alpha".into(),
            anchor: None,
        });
    h.app.pump();
    assert_eq!(render(), None, "the second click closes it");
    assert_eq!(render(), None, "and it stays closed");
}

#[test]
fn a_toolbar_click_under_a_peek_opens_the_side_panel_of_the_tab_it_ran_on() {
    let h = Harness::new(CoordinatorConfig::default(), |engine| {
        extensions_engine(engine);
        engine.set_side_panel_on_action_click("alpha", true);
    });
    let window = h.window();
    let tab = h.active();
    h.loaded_extensions(&window);
    let peek = h.open_peek("https://peek-panel.example/");
    h.engine
        .set_tab_has_side_panels(h.app.engine_tab(&peek).expect("live peek"), false);

    h.app
        .extension_command(ardia_ui::host::ExtensionCommand::ExecuteAction {
            tab,
            extension_id: "alpha".into(),
            anchor: None,
        });
    h.app.pump();
    assert!(
        h.app.side_panel_wanted(&window),
        "the click opens the panel of the tab the action ran on"
    );
    h.app
        .dispatch_action(Action::ClosePeek {
            window: window.clone(),
        })
        .unwrap();
    let _ = h.app.side_panel(&window);
    h.app.pump();
    assert_eq!(
        h.app.side_panel(&window).map(|panel| panel.extension_id),
        Some("alpha".to_owned()),
        "the panel shows once the peek closes"
    );
}

#[test]
fn extension_install_signals_refresh_the_menu_toolbar_and_settings_before_registry_delivery() {
    let id = "a".repeat(32);
    for (topic, profile) in [
        ("extensions.action", ""),
        ("extensionInstalled", "/chromium/Default"),
    ] {
        let rows = Arc::new(Mutex::new(json!([])));
        let listed = rows.clone();
        let h = Harness::new(CoordinatorConfig::default(), move |engine| {
            engine.set_service_handler("ac_extensions_list", move |_, _| {
                Ok(json!({"extensions": *listed.lock()}))
            });
        });
        let window = h.window();
        let query = SettingsQuery::Extensions(ProfileId::from(
            h.app.store().snapshot().settings.default_profile_id.clone(),
        ));
        assert!(h.loaded_extensions(&window).menu().is_empty());
        h.pump_until(|app| app.settings_value(&query).is_some());
        *rows.lock() = json!([{"id": id, "name": "Example", "enabled": true, "pinned": true}]);
        let event = json!({"profile": profile, "id": id, "name": "Example", "kind": "action"});
        h.engine.emit(ardia_engine::abi::decode_service_event(
            topic,
            &event.to_string(),
        ));
        h.app.pump();
        assert_eq!(h.toolbar_ids(&window), [id.as_str()], "{topic}");
        assert_eq!(h.app.extensions(&window).menu()[0].id, id);
        assert_eq!(
            h.app.settings_value(&query).unwrap()["extensions"][0]["id"],
            id
        );

        let calls = h.service_calls("ac_extensions_list").len();
        h.emit_service("extensions.action", json!({"id": id, "kind": "action"}));
        assert_eq!(h.service_calls("ac_extensions_list").len(), calls);
        *rows.lock() = json!([]);
        h.emit_service(
            "extensions.changed",
            json!({"event": "uninstalled", "id": id}),
        );
        assert!(h.app.extensions(&window).menu().is_empty());
        assert!(h.toolbar_ids(&window).is_empty());
        assert_eq!(
            h.app.settings_value(&query).unwrap()["extensions"],
            json!([])
        );
    }
}

#[test]
fn extension_registry_batches_refresh_only_the_source_profile_and_keep_settings_detailed() {
    let h = Harness::new(CoordinatorConfig::default(), extensions_engine);
    let window = h.window();
    let personal = ProfileId::default_profile();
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
    h.loaded_extensions(&window);
    let personal_dir = h.app.service_profile_dir(&personal).unwrap();
    let personal_query = SettingsQuery::Extensions(personal);
    h.pump_until(|app| app.settings_value(&personal_query).is_some());
    h.app
        .dispatch_action(Action::SwitchProfile {
            window: window.clone(),
            profile: work.clone(),
        })
        .unwrap();
    h.app.pump();
    h.loaded_extensions(&window);
    let work_query = SettingsQuery::Extensions(work);
    h.pump_until(|app| app.settings_value(&work_query).is_some());
    let before = h.engine.calls().len();
    h.engine.emit(EngineEvent::Service(ServiceEvent {
        topic: "extensions.changed".into(),
        profile: Some(personal_dir.clone()),
        off_the_record: false,
        payload: json!({"changes": [{"id": "alpha", "event": "loaded"}, {"id": "bravo", "event": "loaded"}]}),
    }));
    h.app.pump();
    assert!(h.app.extensions(&window).loaded);
    let mut summaries = Vec::new();
    for call in h.engine.calls().into_iter().skip(before) {
        if let MockCall::Service {
            name,
            profile_dir,
            args,
        } = call
            && name == "ac_extensions_list"
        {
            assert_eq!(profile_dir, personal_dir);
            summaries.push(args.get("summary").and_then(Value::as_bool));
        }
    }
    summaries.sort();
    assert_eq!(summaries, [None, Some(true)]);
}

#[test]
fn extension_settings_ignore_a_list_started_before_a_registry_change() {
    let rows = Arc::new(Mutex::new(json!([])));
    let listed = rows.clone();
    let h = Harness::new(CoordinatorConfig::default(), move |engine| {
        engine.set_service_handler("ac_extensions_list", move |_, _| {
            Ok(json!({"extensions": *listed.lock()}))
        });
    });
    let query = SettingsQuery::Extensions(ProfileId::from(
        h.app.store().snapshot().settings.default_profile_id.clone(),
    ));
    h.engine.gate().hold_services(&["ac_extensions_list"]);
    assert!(h.app.settings_value(&query).is_none());
    h.engine.gate().stop_holding();
    *rows.lock() = json!([{"id": "new", "enabled": false}]);
    h.emit_service(
        "extensions.changed",
        json!({"event": "installed", "id": "new"}),
    );
    assert_eq!(
        h.app.settings_value(&query).unwrap()["extensions"],
        *rows.lock()
    );
    assert_eq!(h.engine.gate().release_all(), 1);
    h.app.poll_parked();
    assert_eq!(
        h.app.settings_value(&query).unwrap()["extensions"],
        *rows.lock()
    );
}

#[test]
fn extension_registry_events_settings_pinning_and_inflight_refetch() {
    let pinned = Arc::new(Mutex::new(false));
    let p = Arc::clone(&pinned);
    let h = Harness::new(CoordinatorConfig::default(), move |engine| {
        alpha_toggle_engine(engine, p, false);
    });
    let window = h.window();
    assert!(h.loaded_extensions(&window).toolbar().is_empty());
    let before = h.service_calls("ac_extensions_list").len();
    h.emit_service(
        "extensions.action",
        json!({"id": "alpha", "kind": "action"}),
    );
    assert_eq!(h.service_calls("ac_extensions_list").len(), before);
    *pinned.lock() = true;
    h.emit_service("extensions.action", json!({"id": "", "kind": "registry"}));
    h.pump_until(|app| !app.extensions(&window).toolbar().is_empty());
    assert_eq!(h.toolbar_ids(&window), ["alpha"]);

    let pinned = Arc::new(Mutex::new(false));
    let h = Harness::new(CoordinatorConfig::default(), move |engine| {
        alpha_toggle_engine(engine, pinned, true);
    });
    let window = h.window();
    let profile = ProfileId::from(h.app.store().snapshot().settings.default_profile_id.clone());
    assert!(h.loaded_extensions(&window).toolbar().is_empty());
    let reply = h.app.settings_call(SettingsCall::ConfigureExtension {
        profile,
        id: "alpha".into(),
        options: json!({"pinned": true}),
    });
    h.pump_until(|app| !app.extensions(&window).toolbar().is_empty());
    assert!(futures::executor::block_on(reply).is_ok());
    assert_eq!(h.toolbar_ids(&window), ["alpha"]);

    let calls = Arc::new(AtomicUsize::new(0));
    let listed = Arc::clone(&calls);
    let h = Harness::new(CoordinatorConfig::default(), move |engine| {
        engine.set_service_handler("ac_extensions_list", move |_, _| {
            let pinned = listed.fetch_add(1, Ordering::SeqCst) >= 1;
            Ok(json!({"extensions": [
                {"id": "alpha", "name": "Alpha", "enabled": true, "pinned": pinned,
                 "pinnedIndex": pinned.then_some(0), "hasAction": true}
            ]}))
        });
        engine.set_service_handler("ac_extensions_watch_actions", |_, _| {
            Ok(json!({"ok": true}))
        });
    });
    let queued = h.attach_queue();
    let window = h.window();
    let _ = h.app.extensions(&window);
    h.app.pump();
    assert!(!queued.borrow().is_empty());
    h.emit_service("extensions.action", json!({"id": "", "kind": "registry"}));
    poll_queue(&queued, Some(&h.app), 8);
    assert!(calls.load(Ordering::SeqCst) >= 2);
    assert_eq!(h.toolbar_ids(&window), ["alpha"]);
}

#[test]
fn cast_devices_routes_and_casting_lifecycle() {
    let h = Harness::plain();
    let window = h.window();
    let tab = h.active();
    let engine_tab = h.app.engine_tab(&tab).expect("live page");
    let (hits, _sub) = h.counter(HostTopics::CAST);
    h.app
        .cast_command(ardia_ui::host::CastCommand::Show(tab.clone()));
    let dialog = |state: &str, route: &str| CastDialog {
        id: 7,
        open: true,
        header: "Cast tab".into(),
        sinks: vec![
            CastSink {
                id: "tv".into(),
                name: "Living Room".into(),
                state: state.into(),
                modes: 2 | 4,
                route_id: route.into(),
                ..CastSink::default()
            },
            CastSink {
                id: "speaker".into(),
                name: "Kitchen".into(),
                state: "available".into(),
                modes: 0,
                icon: 2,
                ..CastSink::default()
            },
            CastSink {
                id: "mirror".into(),
                name: "Screen Mirror".into(),
                state: "available".into(),
                modes: 4,
                icon: 6,
                ..CastSink::default()
            },
        ],
        ..CastDialog::default()
    };
    h.engine.emit(EngineEvent::CastDialog {
        tab: Some(engine_tab),
        dialog: dialog("available", ""),
    });
    h.app.pump();
    assert!(hits.load(Ordering::SeqCst) >= 1);
    assert_eq!(h.popover(), Some(Popover::Cast(tab.clone(), 7)));
    let panel = h.app.cast_panel(&tab).expect("dialog open");
    assert_eq!(panel.devices.len(), 3);
    assert_eq!(panel.devices[0].state, CastDeviceState::Available);

    let starts = || {
        h.engine
            .calls()
            .iter()
            .filter(|call| matches!(call, MockCall::Global(GlobalCommand::StartCasting { .. })))
            .count()
    };
    h.app.cast_command(ardia_ui::host::CastCommand::Start {
        tab: tab.clone(),
        device: "tv".into(),
    });
    assert!(h.has_global(GlobalCommand::StartCasting {
        dialog_id: 7,
        sink_id: "tv".into(),
        mode: 2,
    }));
    h.app.cast_command(ardia_ui::host::CastCommand::Start {
        tab: tab.clone(),
        device: "speaker".into(),
    });
    assert_eq!(starts(), 1);
    assert!(!h.app.cast_panel(&tab).unwrap().screen);
    h.app.cast_command(ardia_ui::host::CastCommand::Start {
        tab: tab.clone(),
        device: "mirror".into(),
    });
    assert_eq!(starts(), 1);
    let switched = h.app.cast_panel(&tab).unwrap();
    assert!(switched.screen && switched.title() == "Cast screen");
    h.app.cast_command(ardia_ui::host::CastCommand::Start {
        tab: tab.clone(),
        device: "mirror".into(),
    });
    assert!(h.has_global(GlobalCommand::StartCasting {
        dialog_id: 7,
        sink_id: "mirror".into(),
        mode: 4,
    }));
    h.app.cast_command(ardia_ui::host::CastCommand::Source {
        tab: tab.clone(),
        screen: false,
    });

    h.engine.emit(EngineEvent::CastDialog {
        tab: Some(engine_tab),
        dialog: dialog("connected", "route-1"),
    });
    h.app.pump();
    assert!(h.app.cast_panel(&tab).unwrap().devices[0].casting());
    h.app.cast_command(ardia_ui::host::CastCommand::Stop {
        tab: tab.clone(),
        device: "tv".into(),
    });
    assert!(h.has_global(GlobalCommand::StopCasting {
        dialog_id: 7,
        route_id: "route-1".into(),
    }));
    h.app.dispatch(Action::SetPopover {
        window: window.clone(),
        popover: None,
    });
    assert!(h.has_global(GlobalCommand::CloseCastDialog { dialog_id: 7 }));
    assert!(h.app.cast_panel(&tab).is_none());

    assert!(!h.app.casting(&window));
    h.engine.emit(EngineEvent::CastRoutes {
        profile: None,
        routes: vec![ardia_engine::CastRoute {
            id: "route-1".into(),
            sink: "Living Room".into(),
            source: String::new(),
            description: "YouTube".into(),
        }],
    });
    h.app.pump();
    assert!(h.app.casting(&window));
    let routes = UiHost::cast_routes(&*h.app, &window);
    assert_eq!(
        ardia_ui::host_data::cast_routes_tooltip(&routes),
        "YouTube on Living Room"
    );
    h.app
        .cast_command(ardia_ui::host::CastCommand::StopRoute("route-1".into()));
    assert!(h.has_global(GlobalCommand::TerminateCastRoute {
        route_id: "route-1".into(),
    }));
}

#[test]
fn peek_cast_lifecycle_and_settlement() {
    let h = Harness::plain();
    let peek = h.open_peek("https://peek-cast.example/");
    h.report_cast(&peek, 7);
    assert_eq!(h.popover(), Some(Popover::Cast(peek, 7)));
    h.app
        .dispatch_action(Action::ClosePeek { window: h.window() })
        .unwrap();
    assert_eq!(h.popover(), None);

    let h = Harness::plain();
    let source = h.active();
    let peek = h.open_peek("https://peek-cast.example/");
    h.report_cast(&source, 7);
    assert_eq!(h.popover(), Some(Popover::Cast(source.clone(), 7)));
    h.report_cast(&peek, 8);
    assert_eq!(h.popover(), Some(Popover::Cast(peek.clone(), 8)));
    assert!(h.has_global(GlobalCommand::CloseCastDialog { dialog_id: 7 }));
    h.report_cast(&source, 7);
    assert_eq!(h.popover(), Some(Popover::Cast(peek.clone(), 8)));
    h.engine.emit(EngineEvent::CastDialog {
        tab: h.app.engine_tab(&source),
        dialog: CastDialog {
            id: 7,
            ..CastDialog::default()
        },
    });
    h.app.pump();
    assert_eq!(h.popover(), Some(Popover::Cast(peek, 8)));

    for hide_via_link in [false, true] {
        let h = Harness::plain();
        let peek = h.open_peek("https://peek-cast.example/");
        let alternate = (!hide_via_link).then(|| {
            h.new_tab(NewTab {
                url: Some("https://elsewhere.example/".into()),
                background: true,
                ..Default::default()
            })
        });
        h.report_cast(&peek, 7);
        assert_eq!(h.popover(), Some(Popover::Cast(peek.clone(), 7)));
        if let Some(alt) = alternate {
            h.app
                .dispatch_action(Action::ActivateTab { tab: alt })
                .unwrap();
        } else {
            h.app
                .store()
                .dispatch(Action::NewTab {
                    window: h.window(),
                    tab: NewTab {
                        url: Some("https://foreground-link.example/".into()),
                        opener: Some(h.active()),
                        ..Default::default()
                    },
                })
                .unwrap();
            h.app.pump();
        }
        assert_eq!(h.popover(), None);
        assert!(h.app.engine_tab(&peek).is_some());
        assert!(h.has_global(GlobalCommand::CloseCastDialog { dialog_id: 7 }));
    }

    let h = Harness::plain();
    let peek = h.open_peek("https://peek-cast.example/");
    h.engine.emit(EngineEvent::CastDialog {
        tab: None,
        dialog: CastDialog {
            id: 7,
            open: true,
            ..CastDialog::default()
        },
    });
    h.app.pump();
    assert_eq!(h.popover(), None);
    h.report_cast(&peek, 7);
    assert_eq!(h.popover(), Some(Popover::Cast(peek, 7)));

    let h = Harness::plain();
    let peek = h.open_peek("https://peek-cast.example/");
    h.new_tab(NewTab {
        url: Some("https://replacement.example/".into()),
        ..Default::default()
    });
    let outcome = h
        .app
        .store()
        .dispatch(Action::SetPopover {
            window: h.window(),
            popover: Some(Popover::Cast(peek.clone(), 7)),
        })
        .unwrap();
    assert_eq!(h.popover(), None);
    assert_eq!(outcome.changes.closed_cast_dialogs, [7]);
    h.report_cast(&h.active(), 8);
    let outcome = h
        .app
        .store()
        .dispatch(Action::SetPopover {
            window: h.window(),
            popover: Some(Popover::Cast(peek, 9)),
        })
        .unwrap();
    let mut dismissed = outcome.changes.closed_cast_dialogs;
    dismissed.sort_unstable();
    assert_eq!(dismissed, [8, 9]);
}

#[test]
fn imports_stream_dedup_cancel_and_detect_browsers() {
    let h = Harness::plain();
    let (hits, _sub) = h.counter(HostTopics::IMPORT);
    let dir = tempfile::tempdir().unwrap();
    let links: String = (0..450)
        .map(|n| format!("<DT><A HREF=\"https://site{n}.example/\">Site {n}</A>\n"))
        .collect();
    let path = write_bookmarks_html(dir.path(), &links);
    let profile = ProfileId::default_profile();
    h.app.import_command(ardia_ui::host::ImportCommand::Start {
        source: format!("html:{}", path.display()),
        profile: profile.clone(),
    });
    assert_eq!(
        h.app
            .import_progress()
            .unwrap()
            .stage("bookmarks")
            .unwrap()
            .state,
        StageState::Running
    );
    h.pump_until(|app| app.import_progress().is_some_and(|p| p.finished));
    let done = h.app.import_progress().unwrap();
    assert!(done.succeeded(), "{done:?}");
    let bookmarks = done.stage("bookmarks").unwrap();
    assert_eq!(
        (bookmarks.state.clone(), bookmarks.done, bookmarks.total),
        (StageState::Done, 450, Some(450))
    );
    assert!(hits.load(Ordering::SeqCst) >= 3);

    h.app.import_command(ardia_ui::host::ImportCommand::Start {
        source: "chrome:passwords,cookies".into(),
        profile: profile.clone(),
    });
    let skipped = h.app.import_progress().unwrap();
    assert!(skipped.finished && skipped.error.is_none());
    for stage in ["passwords", "cookies"] {
        assert!(matches!(
            skipped.stage(stage).unwrap().state,
            StageState::Failed(_)
        ));
    }

    h.app.import_command(ardia_ui::host::ImportCommand::Start {
        source: "netscape:bookmarks".into(),
        profile,
    });
    h.pump_until(|app| app.import_progress().is_some_and(|p| p.finished));
    let failed = h.app.import_progress().unwrap();
    assert!(failed.error.is_some());
    assert!(matches!(
        failed.stage("bookmarks").unwrap().state,
        StageState::Failed(_)
    ));

    let h = Harness::plain();
    let tree_html = write_bookmarks_html(
        dir.path(),
        "<DT><H3>Work</H3>\n<DL><p>\n<DT><A HREF=\"https://work.example/\">Work site</A>\n</DL><p>\n<DT><A HREF=\"https://home.example/\">Home</A>\n<DT><A HREF=\"javascript:alert(1)\">Script</A>\n",
    );
    let profile = ProfileId::default_profile();
    h.app.import_command(ardia_ui::host::ImportCommand::Start {
        source: format!("html:{}", tree_html.display()),
        profile: profile.clone(),
    });
    h.pump_until(|app| app.import_progress().is_some_and(|p| p.finished));
    let state = h.app.store().snapshot();
    let tree = state.bookmarks_of(&profile).expect("bookmark tree");
    let urls: Vec<String> = tree.rows().map(|row| row.url.to_owned()).collect();
    assert!(urls.iter().any(|u| u == "https://work.example/"));
    assert!(urls.iter().any(|u| u == "https://home.example/"));
    assert!(!urls.iter().any(|u| u.starts_with("javascript:")));
    let count = tree.rows().count();
    h.app.import_command(ardia_ui::host::ImportCommand::Start {
        source: format!("html:{}", tree_html.display()),
        profile: profile.clone(),
    });
    h.pump_until(|app| app.import_progress().is_some_and(|p| p.finished));
    assert_eq!(
        h.app
            .store()
            .snapshot()
            .bookmarks_of(&profile)
            .unwrap()
            .rows()
            .count(),
        count
    );
    assert_eq!(
        h.app
            .import_progress()
            .unwrap()
            .stage("bookmarks")
            .unwrap()
            .done,
        0
    );

    let h = Harness::plain();
    let cancel_links: String = (0..50)
        .map(|n| format!("<DT><A HREF=\"https://cancel{n}.example/\">C {n}</A>\n"))
        .collect();
    let cancel_path = write_bookmarks_html(dir.path(), &cancel_links);
    h.app
        .import_command(ardia_ui::host::ImportCommand::Run(Box::new(ImportPlan {
            source_id: "html".into(),
            source_name: "bookmarks.html".into(),
            profiles: Vec::new(),
            kinds: vec!["bookmarks".into()],
            target: Some(ProfileId::default_profile()),
            file: Some(cancel_path.display().to_string()),
            ..Default::default()
        })));
    h.app.import_command(ardia_ui::host::ImportCommand::Cancel);
    let cancelled = h.app.import_progress().unwrap();
    assert!(cancelled.finished && cancelled.error.as_deref() == Some("Cancelled"));
    for _ in 0..40 {
        h.app.pump();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        h.app
            .store()
            .snapshot()
            .bookmarks_of(&ProfileId::default_profile())
            .is_none_or(|tree| !tree.rows().any(|r| r.url.starts_with("https://cancel")))
    );

    let home = tempfile::tempdir().unwrap();
    let os = OsKind::current();
    let local = os
        .is_windows()
        .then(|| home.path().join("redirected-local"));
    let chrome = home.path().join(match os {
        OsKind::Mac => "Library/Application Support/Google/Chrome",
        OsKind::Windows => "redirected-local/Google/Chrome/User Data",
        OsKind::Linux => ".config/google-chrome",
    });
    for sub in ["Default", "Profile 1", "Profile 2"] {
        std::fs::create_dir_all(chrome.join(sub)).unwrap();
    }
    std::fs::write(chrome.join("Default/Bookmarks"), "{}").unwrap();
    std::fs::write(chrome.join("Profile 1/Bookmarks"), "{}").unwrap();
    std::fs::write(
        chrome.join("Local State"),
        json!({"profile": {"info_cache": {
            "Default": {"name": "Personal", "user_name": "me@example.com"},
            "Profile 1": {"name": "Work"},
            "Profile 2": {"name": "Empty"}
        }}})
        .to_string(),
    )
    .unwrap();
    let places = ardia_app::import::Places {
        local,
        ..ardia_app::import::Places::on(ardia_app::import::Platform::current(), home.path())
    };
    let found = ardia_app::import::detect_browsers(&places);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, "Google Chrome");
    let names: Vec<&str> = found[0].profiles.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Personal", "Work"]);
    assert_eq!(
        found[0].profiles[0].email.as_deref(),
        Some("me@example.com")
    );
    assert!(found[0].profiles[0].is_default);
}

#[test]
fn sync_status_probing_and_checklist_persistence() {
    let data = tempfile::tempdir().unwrap();
    write_sync_json(
        data.path(),
        json!({"v": 1, "enabled": true, "folder": data.path().join("missing"), "deviceId": "dev",
               "lastSyncedAt": 1_795_000_000_000u64}),
    );
    let h = Harness::with_data_dir(data.path());
    let (hits, _sub) = h.counter(HostTopics::SYNC);
    assert!(!h.app.sync_status().loaded);
    h.app.sync_command(ardia_ui::host::SyncCommand::Refresh);
    h.pump_until(|app| app.sync_status().loaded);
    let status = h.app.sync_status();
    assert!(status.enabled && status.folder_state == SyncFolderState::Missing);
    assert_eq!((status.errors.len(), status.devices.len()), (1, 1));
    assert!(hits.load(Ordering::SeqCst) >= 1);
    h.app.begin_shutdown();

    let unset = Harness::plain();
    unset.app.sync_command(ardia_ui::host::SyncCommand::Refresh);
    assert!(unset.app.sync_status().loaded && !unset.app.sync_status().enabled);

    let data = tempfile::tempdir().unwrap();
    let folder = data.path().join("vault");
    std::fs::create_dir(&folder).unwrap();
    write_sync_json(
        data.path(),
        json!({"v": 1, "enabled": false, "folder": folder, "deviceId": "dev"}),
    );
    let h = Harness::with_data_dir(data.path());
    let expected = folder.to_str();
    h.app.sync_command(ardia_ui::host::SyncCommand::Refresh);
    h.pump_until(|app| {
        let status = app.sync_status();
        status.loaded
            && status.folder_exists
            && ardia_app::sync_engine::ui_bridge::running(app).is_some()
            && ardia_app::sync_status::folder_probe_settled(app, expected)
    });
    std::fs::remove_dir(&folder).unwrap();
    assert!(h.app.sync_status().folder_exists);
    assert!(ardia_app::sync_status::folder_probe_settled(
        &h.app, expected
    ));
    h.app.sync_command(ardia_ui::host::SyncCommand::Refresh);
    h.pump_until(|app| {
        !app.sync_status().folder_exists
            && ardia_app::sync_status::folder_probe_settled(app, expected)
    });
    h.app.begin_shutdown();

    let data = tempfile::tempdir().unwrap();
    write_sync_json(
        data.path(),
        json!({"v": 1, "enabled": true, "folder": data.path(), "deviceId": "dev"}),
    );
    let h = Harness::with_data_dir(data.path());
    h.app.sync_command(ardia_ui::host::SyncCommand::SetType {
        data_type: "history".into(),
        on: false,
    });
    h.pump_until(|app| app.sync_status().data_types.get("history") == Some(&false));
    let doc = data.path().join("sync.json");
    let read_saved = || -> Value {
        std::fs::read_to_string(&doc)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    };
    h.pump_until(|_| read_saved()["types"]["history"] == false);
    let saved = read_saved();
    assert_eq!(
        (&saved["types"]["history"], &saved["deviceId"]),
        (&json!(false), &json!("dev"))
    );
    h.app.sync_command(ardia_ui::host::SyncCommand::SetType {
        data_type: "not-a-type".into(),
        on: false,
    });
    assert!(h.app.sync_status().folder_exists);
    h.app.begin_shutdown();
}

#[test]
fn dropped_suggestions_stop_and_devtools_notifies_page_layout() {
    let h = Harness::new(CoordinatorConfig::default(), |engine| {
        engine.set_service_handler("ac_search_suggest", |_, _| {
            Ok(json!({ "status": 200, "body": "[\"a\", []]" }))
        });
        engine.set_service_handler("ac_search_suggest_stop", |_, _| Ok(json!({})));
    });
    let started = h.attach_queue();
    let profile = h.app.store().snapshot().last_active_profile();
    let engines = ardia_state::omnibox::built_in_engines();
    let request = |at: usize| engines[at].suggest_request("a").expect("a request");
    let kept = h.app.search_suggestions(profile.clone(), request(0));
    let dropped = h.app.search_suggestions(profile, request(1));
    drop(dropped);
    poll_queue(&started, None, 1);
    let stops = h.service_calls("ac_search_suggest_stop");
    let asked = h.service_calls("ac_search_suggest");
    assert_eq!(stops.len(), 1);
    assert_eq!(stops[0]["id"], asked[1]["id"]);
    assert!(futures::executor::block_on(kept).is_ok());

    let h = Harness::plain();
    let tab = h.active();
    let engine_tab = h.app.engine_tab(&tab).expect("engine tab");
    let (hits, _sub) = h.counter(HostTopics::PAGE);
    assert!(
        h.app
            .devtools_layout(tab.clone(), [1000.0, 600.0])
            .is_none()
    );
    h.engine
        .tab_command(engine_tab, TabCommand::ShowDevTools)
        .expect("show devtools");
    h.app.pump();
    assert!(hits.load(Ordering::SeqCst) >= 1);
    let layout = h.app.devtools_layout(tab, [1000.0, 600.0]).expect("layout");
    assert_eq!(
        (layout.devtools.height, layout.page.y, layout.page.height),
        (200.0, 200.0, 400.0)
    );
}

#[test]
fn unclaimed_escape_handles_peek_little_ardia_find_and_fullscreen() {
    let h = Harness::plain();
    let window = h.window();
    let peek_tab = h.open_peek("https://peek-esc.example/");
    let engine_window = h.app.engine_window(&window).expect("engine window");
    let policy = ardia_app::policy::AppPolicy::new(h.app.weak(), Vec::new());

    let esc = KeyEvent {
        kind: KeyEventKind::Down,
        key_code: 53,
        characters: "\u{1b}".into(),
        characters_ignoring_modifiers: "\u{1b}".into(),
        modifiers: Modifiers::NONE,
        is_repeat: false,
    };
    for ignored in [
        KeyEvent {
            modifiers: Modifiers::COMMAND,
            ..esc.clone()
        },
        KeyEvent {
            modifiers: Modifiers::SHIFT,
            ..esc.clone()
        },
        KeyEvent {
            is_repeat: true,
            ..esc.clone()
        },
        KeyEvent {
            kind: KeyEventKind::Up,
            ..esc.clone()
        },
        KeyEvent {
            key_code: 0,
            characters: "a".into(),
            characters_ignoring_modifiers: "a".into(),
            ..esc
        },
    ] {
        assert!(!policy.handle_key(engine_window, &ignored));
    }
    assert!(
        h.app
            .store()
            .snapshot()
            .shown_peek(window.as_str())
            .is_some()
    );

    h.set_find(&peek_tab, "needle");
    assert!(policy.handle_key(engine_window, &esc));
    h.app.pump();
    let after_find = h.app.store().snapshot();
    let peek_find = &after_find.tab(peek_tab.as_str()).unwrap().live.find;
    assert!(!peek_find.open && peek_find.query == "needle");
    assert!(after_find.shown_peek(window.as_str()).is_some());

    assert!(policy.handle_key(engine_window, &esc));
    h.app.pump();
    assert!(
        h.app
            .store()
            .snapshot()
            .shown_peek(window.as_str())
            .is_none()
    );

    let little = h.open_window(WindowKind::LittleArdia, Some("https://little-esc.example/"));
    let little_tab = h
        .app
        .store()
        .snapshot()
        .active_tab(little.as_str())
        .unwrap()
        .id
        .clone();
    for fs in [true, false] {
        h.app
            .dispatch_action(Action::UpdatePage {
                tab: little_tab.clone(),
                update: PageUpdate {
                    fullscreen: Some(fs),
                    ..PageUpdate::default()
                },
            })
            .unwrap();
        h.app.pump();
        if fs {
            assert!(!h.app.handle_unclaimed_escape_in_window(little.clone()));
        }
    }
    h.set_find(&little_tab, "find-me");
    assert!(h.app.handle_unclaimed_escape_in_window(little.clone()));
    h.app.pump();
    let after = h.app.store().snapshot();
    assert!(after.window(little.as_str()).is_some());
    let find = &after.tab(little_tab.as_str()).unwrap().live.find;
    assert!(!find.open && find.query == "find-me");

    assert!(h.app.handle_unclaimed_escape_in_window(little.clone()));
    h.app.pump();
    assert!(h.app.store().snapshot().window(little.as_str()).is_none());
}

#[test]
fn ardia_engine_urls_translate_to_chrome_scheme_for_chromium() {
    let h = Harness::plain();
    h.app
        .dispatch_action(Action::UpdateSettings {
            patch: SettingsPatch::new().set("engineMode", "webkit"),
            from_sync: false,
        })
        .unwrap();
    let opened = h.new_tab(NewTab {
        url: Some("chrome://extensions/shortcuts".into()),
        ..Default::default()
    });
    let engine_tab = h.app.engine_tab(&opened).expect("engine tab");
    assert_eq!(
        h.engine.tab_info(engine_tab).unwrap().url,
        "chrome://extensions/shortcuts"
    );

    for (input, expected) in [
        ("chrome://settings/cookies", "chrome://settings/cookies"),
        ("ardia://settings/cookies", "chrome://settings/cookies"),
        ("chrome://flags", "chrome://flags"),
        ("ardia://flags", "chrome://flags"),
        ("chrome://extensions", "chrome://extensions"),
        (
            "ardia://extensions/shortcuts",
            "chrome://extensions/shortcuts",
        ),
        ("chrome://settings", "chrome://settings"),
        ("chrome://gpu", "chrome://gpu"),
        ("chrome://version", "chrome://version"),
        (
            "view-source:chrome://version",
            "view-source:chrome://version",
        ),
        (
            "view-source:ardia://version",
            "view-source:chrome://version",
        ),
        ("about:flags", "chrome://flags"),
        ("about:version", "chrome://version"),
        ("about:settings", "chrome://settings"),
    ] {
        h.navigate(&opened, input);
        assert_eq!(h.app.engine_tab(&opened), Some(engine_tab), "{input}");
        assert_eq!(
            h.engine.tab_info(engine_tab).unwrap().url,
            expected,
            "{input}"
        );
        let state = h.app.store().snapshot();
        assert_eq!(state.tab(opened.as_str()).unwrap().url, expected, "{input}");
        assert_eq!(
            ardia_state::engines::tab_engine(&state, opened.as_str()),
            ardia_state::model::PageEngine::Chromium,
            "{input}"
        );
    }

    for (input, expected) in [
        ("ardia://flags", "chrome://flags"),
        ("ardia://settings/cookies", "chrome://settings/cookies"),
        ("ardia://management", "chrome://management"),
        (
            "ardia://extensions/shortcuts",
            "chrome://extensions/shortcuts",
        ),
    ] {
        h.app.take_effects();
        h.emit_app_url(engine_tab, input, true);
        assert_eq!(
            h.engine.tab_info(engine_tab).unwrap().url,
            expected,
            "{input}"
        );
        assert!(!h.app.take_effects().iter().any(|effect| matches!(
            effect,
            ShellEffect::OpenSettings { .. }
                | ShellEffect::OpenUtility(UtilityWindowKind::Settings)
        )));
    }

    for (url, gesture) in [
        ("ardia://flags", false),
        ("ardia://settings/cookies", false),
        ("ardia://kill", true),
        ("ardia://crash", true),
    ] {
        h.emit_app_url(engine_tab, url, gesture);
        assert_eq!(
            h.engine.tab_info(engine_tab).unwrap().url,
            "chrome://extensions/shortcuts",
            "{url} gesture={gesture}"
        );
    }

    let web_tab = h.new_tab(NewTab {
        url: Some("https://example.com/".into()),
        ..Default::default()
    });
    let web_et = h.app.engine_tab(&web_tab).expect("web engine tab");
    for url in ["ardia://flags", "ardia://settings/cookies"] {
        h.emit_app_url(web_et, url, true);
        assert_eq!(
            h.engine.tab_info(web_et).unwrap().url,
            "https://example.com/"
        );
    }

    h.navigate(&web_tab, "ardia://history");
    assert_eq!(
        h.app.internal_page_of(&web_tab).unwrap().url(),
        "ardia://history"
    );
    for url in ["ardia://flags", "ardia://settings/cookies"] {
        h.emit_app_url(web_et, url, true);
        assert_eq!(
            h.engine.tab_info(web_et).unwrap().url,
            "https://example.com/"
        );
        assert_eq!(
            h.app.internal_page_of(&web_tab).unwrap().url(),
            "ardia://history"
        );
    }

    for input in [
        "ardia://history",
        "ardia://bookmarks",
        "ardia://downloads",
        "ardia://newtab",
    ] {
        h.emit_app_url(engine_tab, input, true);
        assert_eq!(h.app.internal_page_of(&opened).unwrap().url(), input);
        assert_eq!(
            h.engine.tab_info(engine_tab).unwrap().url,
            "chrome://extensions/shortcuts"
        );
    }

    for input in ["ardia://welcome", "ardia://onboarding"] {
        h.emit_app_url(engine_tab, input, true);
        assert!(
            h.app
                .take_effects()
                .contains(&ShellEffect::OpenUtility(UtilityWindowKind::Onboarding))
        );
    }

    let pinned = h.new_tab(NewTab {
        url: Some("ardia://flags".into()),
        pin: Some(ardia_state::model::TabPin::TILE),
        ..Default::default()
    });
    h.app
        .dispatch_action(Action::UpdatePage {
            tab: pinned.clone(),
            update: PageUpdate {
                url: Some("chrome://flags/".into()),
                ..Default::default()
            },
        })
        .unwrap();
    h.app.pump();
    let state = h.app.store().snapshot();
    assert!(!ardia_ui::sidebar::away_title::away_from_pin(
        state.tab(pinned.as_str()).unwrap()
    ));
    assert!(
        h.app
            .dispatch_action(Action::ReturnToPinnedUrl { tab: pinned })
            .is_err()
    );
}

#[test]
fn settings_extensions_carry_the_api_permissions_chromium_granted() {
    let h = Harness::new(CoordinatorConfig::default(), |engine| {
        engine.set_service_handler("ac_extensions_list", |_, _| {
            Ok(json!({"extensions": [
                {"id": "icloud", "name": "iCloud Passwords", "enabled": true,
                    "permissions": ["更改您的隐私相关设置"]},
                {"id": "paused", "name": "Paused", "enabled": false}
            ]}))
        });
        engine.set_service_handler("ac_extension_grants_get", |_, args| {
            let grants: Vec<Value> = args["ids"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|id| *id == "icloud")
                .map(|id| json!({"id": id, "apis": ["nativeMessaging", "privacy"]}))
                .collect();
            Ok(json!({ "grants": grants }))
        });
    });
    let profile = ProfileId::from(h.app.store().snapshot().settings.default_profile_id.clone());
    let query = SettingsQuery::Extensions(profile);
    let apis = |app: &AppCoordinator| {
        app.settings_value(&query)
            .map(|listed| listed["extensions"][0]["apis"].clone())
    };
    h.pump_until(|app| apis(app) == Some(json!(["nativeMessaging", "privacy"])));
    assert_eq!(
        h.service_calls("ac_extension_grants_get").last().unwrap()["ids"],
        json!(["icloud"])
    );
    let listed = h.app.settings_value(&query).unwrap();
    assert!(listed["extensions"][1].get("apis").is_none());
}

#[test]
fn settings_extensions_still_list_when_the_engine_has_no_grants_call() {
    let h = Harness::new(CoordinatorConfig::default(), |engine| {
        engine.set_service_handler("ac_extensions_list", |_, _| {
            Ok(json!({"extensions": [
                {"id": "icloud", "name": "iCloud Passwords", "enabled": true,
                    "permissions": ["Change your privacy-related settings"]}
            ]}))
        });
        engine.set_service_handler("ac_extension_grants_get", |name, _| {
            Err(ardia_engine::EngineError::MissingService(name.to_owned()))
        });
    });
    let profile = ProfileId::from(h.app.store().snapshot().settings.default_profile_id.clone());
    let query = SettingsQuery::Extensions(profile);
    h.pump_until(|app| app.settings_value(&query).is_some());
    let listed = h.app.settings_value(&query).unwrap();
    assert_eq!(listed["extensions"][0]["name"], "iCloud Passwords");
    assert!(listed["extensions"][0].get("apis").is_none());
}

#[test]
fn a_privacy_grant_at_runtime_reaches_the_settings_extension_list() {
    let privacy = Arc::new(Mutex::new(false));
    let granted = Arc::clone(&privacy);
    let h = Harness::new(CoordinatorConfig::default(), move |engine| {
        engine.set_service_handler("ac_extensions_list", |_, _| {
            Ok(json!({"extensions": [
                {"id": "icloud", "name": "iCloud Passwords", "enabled": true}
            ]}))
        });
        engine.set_service_handler("ac_extension_grants_get", move |_, _| {
            let apis = if *granted.lock() {
                json!(["storage", "privacy"])
            } else {
                json!(["storage"])
            };
            Ok(json!({"grants": [{"id": "icloud", "apis": apis}]}))
        });
    });
    let profile = ProfileId::from(h.app.store().snapshot().settings.default_profile_id.clone());
    let query = SettingsQuery::Extensions(profile);
    let apis = |app: &AppCoordinator| {
        app.settings_value(&query)
            .map(|listed| listed["extensions"][0]["apis"].clone())
    };
    h.pump_until(|app| apis(app) == Some(json!(["storage"])));
    let listings = h.service_calls("ac_extensions_list").len();
    h.emit_service(
        "extensions.grants",
        json!({"id": "icloud", "apis": ["storage"]}),
    );
    assert_eq!(h.service_calls("ac_extensions_list").len(), listings);
    *privacy.lock() = true;
    h.emit_service(
        "extensions.grants",
        json!({"id": "icloud", "apis": ["storage", "privacy"]}),
    );
    h.pump_until(|app| apis(app) == Some(json!(["storage", "privacy"])));
}
