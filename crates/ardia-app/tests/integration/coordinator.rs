use std::io::Cursor;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use ardia_app::{AppCoordinator, CoordinatorConfig, ShellEffect};
use ardia_engine::mock::MockCall;
use ardia_engine::{
    BrowserEngine, DownloadEvent, DownloadItem, EngineBackend, EngineEvent, EngineTabId,
    GlobalCommand, MockBrowserEngine, NewBrowserKind, PermissionRequest, PermissionResult,
    TabAction, TabCommand, WindowCommand,
};
use ardia_state::actions::{Action, NewTab, PageUpdate, ProfilePatch};
use ardia_state::ids::IdGen;
use ardia_state::model::{Orientation, PageKind, TabPin};
use ardia_state::persistence::session::LoadOptions;
use ardia_state::settings::SettingsPatch;
use ardia_state::tabs::{PermissionKind, SitePrompt};
use ardia_state::windows::{Popover, WindowKind};
use ardia_state::{BrowserState, BrowserStore, DataDir, ProfileId, TabId, WindowId};
use ardia_theme::IconTheme;
use ardia_ui::{HostCommand, UiHost, UtilityWindowKind};
use base64::Engine as _;
use serde_json::{Value, json};

use crate::common::fresh_store;

struct Harness {
    engine: Arc<MockBrowserEngine>,
    app: Arc<AppCoordinator>,
    wakes: Arc<AtomicUsize>,
}

impl Harness {
    fn new() -> Self {
        Self::build(Arc::new(fresh_store("e2e")), |_| {})
    }

    fn with_engine(setup: impl FnOnce(&MockBrowserEngine)) -> Self {
        Self::build(Arc::new(fresh_store("e2e")), setup)
    }

    fn build(store: Arc<BrowserStore>, setup: impl FnOnce(&MockBrowserEngine)) -> Self {
        let engine = Arc::new(MockBrowserEngine::started());
        setup(&engine);
        Self::start(store, engine)
    }

    fn start(store: Arc<BrowserStore>, engine: Arc<MockBrowserEngine>) -> Self {
        let shared: Arc<dyn BrowserEngine> = engine.clone();
        let app = AppCoordinator::new(store, shared, CoordinatorConfig::default());
        let wakes = Arc::new(AtomicUsize::new(0));
        let counter = wakes.clone();
        app.set_waker(move || {
            counter.fetch_add(1, Ordering::Relaxed);
        });
        app.start();
        let harness = Self { engine, app, wakes };
        harness.pump();
        harness
    }

    fn pump(&self) {
        crate::common::pump(&self.app);
    }

    fn state(&self) -> Arc<BrowserState> {
        self.app.store().snapshot()
    }

    fn windows(&self, kind: WindowKind) -> Vec<WindowId> {
        let state = self.state();
        state
            .window_order
            .iter()
            .filter(|id| state.window(id.as_str()).is_some_and(|w| w.kind == kind))
            .cloned()
            .collect()
    }

    fn window(&self) -> WindowId {
        self.windows(WindowKind::Main)[0].clone()
    }

    fn active(&self, window: &WindowId) -> TabId {
        self.state()
            .active_tab(window.as_str())
            .map(|t| t.id.clone())
            .expect("an active tab")
    }

    fn open_with(&self, window: &WindowId, tab: NewTab) -> TabId {
        let id = self
            .app
            .dispatch_action(Action::NewTab {
                window: window.clone(),
                tab,
            })
            .unwrap()
            .tab
            .unwrap();
        self.pump();
        id
    }

    fn open(&self, window: &WindowId, url: &str) -> TabId {
        self.open_with(
            window,
            NewTab {
                url: Some(url.into()),
                ..NewTab::default()
            },
        )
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
        self.pump();
        win
    }

    fn create_profile(&self, name: &str) -> ProfileId {
        self.app
            .dispatch_action(Action::CreateProfile {
                name: name.into(),
                color: None,
                icon: None,
            })
            .unwrap()
            .profile
            .unwrap()
    }

    fn switch_profile(&self, window: &WindowId, profile: &ProfileId) {
        self.app
            .dispatch_action(Action::SwitchProfile {
                window: window.clone(),
                profile: profile.clone(),
            })
            .unwrap();
        self.pump();
    }

    fn share_profile(&self, profile: &ProfileId, with: &ProfileId) {
        self.app
            .dispatch_action(Action::ShareProfileData {
                profile: profile.clone(),
                with: with.clone(),
            })
            .unwrap();
    }

    fn enable_top_apps(&self, profiles: &[&ProfileId]) {
        for profile in profiles {
            self.app
                .dispatch_action(Action::UpdateProfile {
                    profile: (*profile).clone(),
                    patch: ProfilePatch {
                        share_top_apps: Some(true),
                        ..Default::default()
                    },
                })
                .unwrap();
        }
    }

    fn patch_settings(&self, patch: SettingsPatch) {
        self.app
            .dispatch_action(Action::UpdateSettings {
                patch,
                from_sync: false,
            })
            .unwrap();
        self.pump();
    }

    fn close_tabs(&self, tabs: Vec<TabId>, last_closes_window: bool) {
        self.app.dispatch(Action::CloseTabs {
            tabs,
            last_closes_window,
        });
        self.pump();
    }

    fn pin(&self, tab: &TabId, pin: TabPin) {
        self.app
            .dispatch_action(Action::PinTabs {
                tabs: vec![tab.clone()],
                pin: Some(pin),
            })
            .unwrap();
        self.pump();
    }

    fn activate(&self, tab: &TabId) {
        self.app
            .dispatch_action(Action::ActivateTab { tab: tab.clone() })
            .unwrap();
        self.pump();
    }

    fn live(&self, tab: &TabId) -> EngineTabId {
        self.app
            .engine_tab(tab)
            .unwrap_or_else(|| panic!("{tab} has no engine tab"))
    }

    fn calls(&self) -> Vec<MockCall> {
        self.engine.calls()
    }

    fn service_args(&self, expected: &str) -> Vec<Value> {
        self.calls()
            .into_iter()
            .filter_map(|call| match call {
                MockCall::Service { name, args, .. } if name == expected => Some(args),
                _ => None,
            })
            .collect()
    }

    fn effects(&self) -> Vec<ShellEffect> {
        self.app.take_effects()
    }

    fn has_tab(&self, url: &str) -> bool {
        self.state().tabs.values().any(|t| t.url == url)
    }

    fn tab_with_url(&self, url: &str) -> TabId {
        self.state()
            .tabs
            .values()
            .find(|t| t.url == url)
            .map(|t| t.id.clone())
            .expect("tab with url")
    }

    fn emit_install_prompt(
        &self,
        tab: Option<EngineTabId>,
        request_id: &str,
        id: &str,
        name: &str,
        version: &str,
        permissions: Vec<String>,
    ) {
        self.engine.emit(EngineEvent::ExtensionInstallPrompt {
            profile: None,
            tab,
            prompt: ardia_engine::ExtensionInstallPrompt {
                request_id: request_id.into(),
                id: id.into(),
                name: name.into(),
                version: version.into(),
                kind: "install".into(),
                icon: String::new(),
                permissions,
                ..Default::default()
            },
        });
        self.pump();
    }

    fn has_resolved_install(&self, id: &str, accepted: bool) -> bool {
        self.engine.calls().iter().any(|call| {
            matches!(
                call,
                MockCall::Global(GlobalCommand::ResolveExtensionInstall {
                    request_id,
                    accepted: got,
                }) if request_id == id && *got == accepted
            )
        })
    }

    #[cfg(target_os = "macos")]
    fn pump_thread<T>(&self, handle: std::thread::JoinHandle<T>, secs: u64) -> T {
        let deadline = Instant::now() + Duration::from_secs(secs);
        while !handle.is_finished() && Instant::now() < deadline {
            self.pump();
            std::thread::sleep(Duration::from_millis(2));
        }
        handle.join().unwrap()
    }
}

fn png(width: u32, height: u32, paint: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    let image = image::RgbaImage::from_fn(width, height, |x, y| image::Rgba(paint(x, y)));
    let mut out = Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

fn data_url(bytes: &[u8]) -> String {
    let uri = format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    );
    ardia_ui::primitives::favicon::prime_data_uri(&uri);
    uri
}

fn hosted(background: bool) -> (Arc<MockBrowserEngine>, Arc<AppCoordinator>) {
    let engine = Arc::new(MockBrowserEngine::started());
    let shared: Arc<dyn BrowserEngine> = engine.clone();
    let app = AppCoordinator::new(
        Arc::new(fresh_store("e2e")),
        shared,
        CoordinatorConfig {
            hosts_native_windows: true,
            background,
            ..CoordinatorConfig::default()
        },
    );
    app.start();
    app.pump();
    (engine, app)
}

fn private_harness() -> (Harness, WindowId, EngineTabId) {
    let h = Harness::new();
    h.app.run_command("newIncognitoWindow", None).unwrap();
    h.pump();
    let private = h.windows(WindowKind::Incognito)[0].clone();
    let tab = h.active(&private);
    let engine_tab = h.live(&tab);
    (h, private, engine_tab)
}

fn downloading(h: &Harness) {
    let profile = h
        .app
        .service_profile_dir(&ProfileId::default_profile())
        .expect("default profile folder");
    h.engine.emit(EngineEvent::Download(DownloadEvent::Changed {
        profile: Some(profile),
        item: Box::new(DownloadItem {
            id: "slow".into(),
            url: "https://files.example/big.iso".into(),
            filename: "big.iso".into(),
            state: "downloading".into(),
            received: 10.0,
            total: 1_000.0,
            ..DownloadItem::default()
        }),
    }));
    h.pump();
}

#[test]
fn windows_and_linux_pages_reach_gpui_as_the_engines_child_windows() {
    for backend in [EngineBackend::Windows, EngineBackend::Linux] {
        let engine = Arc::new(MockBrowserEngine::started().reporting(backend));
        let shared: Arc<dyn BrowserEngine> = engine.clone();
        let app = AppCoordinator::new(
            Arc::new(fresh_store("e2e")),
            shared,
            CoordinatorConfig::default(),
        );
        app.set_waker(|| {});
        app.start();
        for _ in 0..12 {
            if app.pump().rounds == 0 {
                break;
            }
        }
        assert!(app.hands_out_page_views(), "{backend:?}");
        let state = app.store().snapshot();
        let window = state.window_order[0].clone();
        let tab = state.active_tab(window.as_str()).unwrap().id.clone();
        let expected = engine
            .native_view_handle(app.engine_tab(&tab).unwrap())
            .unwrap()
            .handle();
        assert_eq!(
            app.tab_native_views(tab.clone()).unwrap().page_view,
            Some(expected)
        );
        assert_eq!(app.tab_native_views(tab).unwrap().page_view, Some(expected));
    }
}

#[test]
fn boot_background_navigation_split_and_profile_switching() {
    let h = Harness::new();
    assert_eq!(h.windows(WindowKind::Main).len(), 1);
    let window = h.window();
    let engine_window = h.app.engine_window(&window).unwrap();
    let tab = h.active(&window);
    let engine_tab = h.live(&tab);
    assert_eq!(h.engine.window_tabs(engine_window), [engine_tab]);
    assert_eq!(h.engine.active_tab(engine_window), Some(engine_tab));
    assert!(h.calls().contains(&MockCall::Tab(
        engine_tab,
        TabCommand::NoteShown { shown: true }
    )));
    assert_eq!(
        h.state().tab(tab.as_str()).unwrap().live.engine_tab_id,
        Some(engine_tab.to_string())
    );
    let effects = h.effects();
    assert!(effects.contains(&ShellEffect::OpenBrowserWindow {
        window: window.clone(),
        kind: WindowKind::Main,
        host: None,
    }));
    assert!(effects.contains(&ShellEffect::InstallMenu));
    assert!(h.wakes.load(Ordering::Relaxed) > 0);
    assert!(
        h.app
            .tab_native_views(tab.clone())
            .unwrap()
            .page_view
            .is_none()
    );
    h.engine.emit(EngineEvent::UrlChanged {
        tab: engine_tab,
        url: "about:blank".into(),
    });
    h.engine.emit(EngineEvent::TitleChanged {
        tab: engine_tab,
        title: "about:blank".into(),
    });
    h.pump();
    let state = h.state();
    let blank = state.tab(tab.as_str()).unwrap();
    assert_eq!(
        (blank.url.as_str(), blank.display_title().as_str()),
        ("", "New Tab")
    );

    let bg = h.open_with(
        &window,
        NewTab {
            url: Some("https://later.example".into()),
            background: true,
            ..NewTab::default()
        },
    );
    let bg_et = h.live(&bg);
    assert_eq!(
        h.engine.tab_info(bg_et).unwrap().url,
        "https://later.example"
    );
    assert_eq!(h.active(&window), tab);
    assert_ne!(h.engine.active_tab(engine_window), Some(bg_et));
    assert!(h.calls().contains(&MockCall::Tab(
        bg_et,
        TabCommand::NoteShown { shown: false }
    )));
    h.activate(&bg);
    assert_eq!(h.engine.active_tab(engine_window), Some(bg_et));
    assert!(h.calls().contains(&MockCall::Tab(
        engine_tab,
        TabCommand::NoteShown { shown: false }
    )));

    let nav = h.open(&window, "https://example.com/a");
    assert_eq!(h.active(&window), nav);
    let nav_et = h.live(&nav);
    assert!(
        h.calls()
            .contains(&MockCall::Tab(nav_et, TabCommand::DeliverHeldPageMessages))
    );
    let state = h.state();
    let listed = state.tab(nav.as_str()).unwrap();
    assert_eq!(
        (
            listed.url.as_str(),
            listed.title.as_str(),
            listed.live.progress,
            listed.live.loading
        ),
        ("https://example.com/a", "example.com", 1.0, false)
    );
    h.app.send(HostCommand::Navigate(
        window.clone(),
        nav.clone(),
        "https://example.org/b".into(),
    ));
    h.pump();
    assert!(h.calls().contains(&MockCall::Tab(
        nav_et,
        TabCommand::LoadUrl {
            url: "https://example.org/b".into(),
            user_initiated: true,
        }
    )));
    let state = h.state();
    let listed = state.tab(nav.as_str()).unwrap();
    assert!(
        listed.url == "https://example.org/b"
            && listed.live.can_go_back
            && listed.live.navigation.is_none()
    );
    h.app.send(HostCommand::GoBack(nav.clone()));
    h.pump();
    let state = h.state();
    assert_eq!(
        state.tab(nav.as_str()).unwrap().url,
        "https://example.com/a"
    );
    assert!(state.tab(nav.as_str()).unwrap().live.can_go_forward);
    h.close_tabs(vec![nav.clone()], false);
    assert!(h.state().tab(nav.as_str()).is_none() && h.app.engine_tab(&nav).is_none());
    assert!(!h.engine.live_tabs().contains(&nav_et));
    assert!(
        h.calls()
            .contains(&MockCall::Tab(nav_et, TabCommand::Close))
    );
    assert_eq!(h.windows(WindowKind::Main).len(), 1);

    let left = h.open(&window, "https://left.example");
    let right = h.open(&window, "https://right.example");
    h.app.dispatch(Action::SplitTabs {
        tabs: vec![left.clone(), right.clone()],
        orientation: Orientation::Horizontal,
    });
    h.pump();
    let calls = h.calls();
    for et in [h.live(&left), h.live(&right)] {
        let last = calls.iter().rev().find_map(|c| match c {
            MockCall::Tab(id, TabCommand::NoteShown { shown }) if *id == et => Some(*shown),
            _ => None,
        });
        assert_eq!(last, Some(true));
    }

    let profile = h.create_profile("Work");
    h.switch_profile(&window, &profile);
    let ep = h.app.engine_profile(&profile).unwrap();
    assert_eq!(
        h.engine.profile_info(ep).unwrap().name,
        format!("Profile {}", h.state().engine_profile(&profile))
    );
    assert!(h.calls().contains(&MockCall::Window(
        engine_window,
        WindowCommand::SetActiveProfile { profile: Some(ep) }
    )));
    let ptab = h.active(&window);
    assert_eq!(h.state().tab(ptab.as_str()).unwrap().profile_id, profile);
    assert_eq!(h.engine.tab_info(h.live(&ptab)).unwrap().profile, Some(ep));
}

#[test]
fn switching_away_during_reopen_leaves_history_for_the_next_activation() {
    reopen_then_switch(false);
}

#[test]
fn switching_away_during_reopen_honors_an_explicit_reload() {
    reopen_then_switch(true);
}

fn reopen_then_switch(reload: bool) {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let h = Harness::with_engine(|engine| {
        engine.set_service_handler("ac_tab_restore_take", |_, _| {
            Ok(json!({"state": "[\"https://a.example/1\",\"https://a.example/2\"]", "entry": 7}))
        });
        engine.set_service_handler("ac_tab_restore_forget", |_, _| Ok(json!({})));
    });
    let window = h.window();
    let other = h.open(&window, "https://other.example/");
    let original = h.open(&window, "https://a.example/2");
    h.close_tabs(vec![original.clone()], false);
    h.engine.gate().hold_services(&["ac_tab_restore_take"]);
    h.app.run_command("reopenClosedTab", None).unwrap();
    h.pump();
    let reopened = h.active(&window);
    assert_eq!(h.engine.gate().held().len(), 1);
    if reload {
        h.app.run_command("reload", None).unwrap();
        h.pump();
    }
    h.activate(&other);
    h.engine.gate().stop_holding();
    assert_eq!(h.engine.gate().release_all(), 1);
    h.app.poll_parked();
    h.pump();

    let take = json!({"key": original.as_str(), "keep": true});
    if reload {
        assert_eq!(h.service_args("ac_tab_restore_take"), [take]);
        assert_eq!(h.active(&window), other);
    } else {
        assert_eq!(h.app.engine_tab(&reopened), None);
        let state = h.state();
        let page = &state.tabs[&reopened].page;
        assert_eq!(page.kind, PageKind::Idle);
        assert_eq!(page.pending_restore(), Some(original.as_str()));
        assert!(h.service_args("ac_tab_restore_forget").is_empty());
        h.activate(&reopened);
        assert_eq!(h.service_args("ac_tab_restore_take"), [take.clone(), take]);
    }
    let entries = h.engine.navigation_entries(h.live(&reopened)).unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].url, "https://a.example/1");
    assert!(h.state().tabs[&reopened].live.can_go_back);
    assert_eq!(
        h.service_args("ac_tab_restore_forget"),
        [json!({"entry": 7})]
    );
}

#[test]
fn reopening_closed_tabs_and_pending_restore_navigation() {
    let h = Harness::with_engine(|engine| {
        engine.set_service_handler("ac_tab_restore_take", |_, _| {
            Ok(json!({"state": "[\"https://a.example/1\",\"https://a.example/2\"]", "entry": 7}))
        });
        engine.set_service_handler("ac_tab_restore_tag", |_, _| Ok(json!({"ok": true})));
    });
    let window = h.window();
    let tab = h.open(&window, "https://a.example/2");
    assert!(h.calls().into_iter().any(|call| matches!(
        &call,
        MockCall::Service { name, args, profile_dir }
            if name == "ac_tab_restore_tag"
                && args["key"] == json!(tab.as_str())
                && profile_dir == "/mock/Default"
    )));
    h.close_tabs(vec![tab.clone()], false);
    h.engine.take_calls();
    h.app.run_command("reopenClosedTab", None).unwrap();
    h.pump();
    let reopened = h.tab_with_url("https://a.example/2");
    let et = h.live(&reopened);
    assert!(
        h.service_args("ac_tab_restore_take")
            .iter()
            .any(|a| a["key"] == json!(tab.as_str()))
    );
    assert_eq!(h.engine.navigation_entries(et).unwrap().len(), 2);
    assert!(h.state().tab(reopened.as_str()).unwrap().live.can_go_back);
    assert_ne!(reopened, tab);
    let tag_keys: Vec<Value> = h
        .service_args("ac_tab_restore_tag")
        .into_iter()
        .map(|a| a["key"].clone())
        .collect();
    assert_eq!(tag_keys, vec![json!(reopened.as_str())]);
    assert!(h.state().tab(reopened.as_str()).unwrap().page.has_page());

    h.close_tabs(vec![reopened.clone()], false);
    h.engine.take_calls();
    h.app.run_command("reopenClosedTab", None).unwrap();
    h.pump();
    let again = h.tab_with_url("https://a.example/2");
    h.live(&again);
    let taken: Vec<Value> = h
        .service_args("ac_tab_restore_take")
        .into_iter()
        .map(|a| a["key"].clone())
        .collect();
    assert_eq!(taken, vec![json!(reopened.as_str())]);

    let h = Harness::with_engine(|engine| {
        engine.set_service_handler("ac_tab_restore_take", |_, _| {
            Ok(json!({"state": "[\"https://old.example/1\",\"https://old.example/2\"]"}))
        });
    });
    let parked = Rc::new(std::cell::RefCell::new(Vec::new()));
    let queue = parked.clone();
    h.app
        .attach_spawner(move |task| queue.borrow_mut().push(task));
    let window = h.window();
    let tab = h.open(&window, "https://old.example/2");
    parked.borrow_mut().clear();
    h.close_tabs(vec![tab], false);
    h.app.run_command("reopenClosedTab", None).unwrap();
    h.pump();
    let reopened = h.active(&window);
    assert!(h.app.engine_tab(&reopened).is_none());
    h.app.send(HostCommand::Navigate(
        window,
        reopened.clone(),
        "https://new.example/".into(),
    ));
    h.pump();
    let waker = futures::task::noop_waker();
    let mut context = std::task::Context::from_waker(&waker);
    let tasks: Vec<_> = parked.borrow_mut().drain(..).collect();
    for mut task in tasks {
        let _ = task.as_mut().poll(&mut context);
    }
    h.pump();
    assert_eq!(
        h.engine.tab_info(h.live(&reopened)).unwrap().url,
        "https://new.example/"
    );
    assert_eq!(
        h.state().tab(reopened.as_str()).unwrap().url,
        "https://new.example/"
    );
}

#[test]
fn undo_reaches_a_folders_older_moves_after_the_folder_closes_and_comes_back() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    for (pinned, nested) in [(false, false), (true, false), (false, true), (true, true)] {
        let h = Harness::new();
        let window = h.window();
        let tabs: Vec<TabId> = [
            "https://a.example",
            "https://b.example",
            "https://c.example",
        ]
        .map(|url| h.open(&window, url))
        .into();
        let folder = h
            .app
            .dispatch_action(Action::GroupTabs {
                tabs: tabs.clone(),
                name: "Folder".into(),
                pinned,
            })
            .unwrap()
            .group
            .unwrap();
        let outer = nested.then(|| {
            let sibling = h.open(&window, "https://x.example");
            let outer = h
                .app
                .dispatch_action(Action::GroupTabs {
                    tabs: vec![sibling.clone()],
                    name: "Outer".into(),
                    pinned,
                })
                .unwrap()
                .group
                .unwrap();
            h.app
                .dispatch_action(Action::MoveGroup {
                    group: folder.clone(),
                    before: Some(sibling),
                    pinned,
                    parent: Some(outer.clone()),
                })
                .unwrap();
            outer
        });
        h.patch_settings(
            SettingsPatch::new()
                .set("undoReopensClosedTab", true)
                .set("warnBeforeClosingTabGroup", false),
        );
        h.pump();
        let shown = || -> Vec<String> {
            let state = h.state();
            let Some(group) = state.groups.get(&folder) else {
                return Vec::new();
            };
            state
                .window(window.as_str())
                .unwrap()
                .tab_ids
                .iter()
                .filter(|id| group.tab_ids.contains(id))
                .map(|id| {
                    let url = &state.tab(id.as_str()).unwrap().url;
                    url["https://".len()..][..1].to_owned()
                })
                .collect()
        };
        let undo = || {
            h.app.undo_or_reopen_closed_tab();
            h.pump();
        };
        let redo = || {
            h.app.redo_or_close_reopened_tab();
            h.pump();
        };
        let held_by_outer = || {
            let state = h.state();
            outer.as_ref().is_none_or(|outer| {
                let held = &state.groups[outer].tab_ids;
                let inner = state.groups.get(&folder);
                held.len() == 4 && inner.is_some_and(|g| g.tab_ids.iter().all(|t| held.contains(t)))
            })
        };
        assert_eq!(shown(), ["a", "b", "c"]);
        assert!(held_by_outer(), "nested before the move");
        h.app
            .dispatch_action(Action::MoveTabs {
                tabs: vec![tabs[2].clone()],
                window: window.clone(),
                before: Some(tabs[0].clone()),
            })
            .unwrap();
        assert_eq!(shown(), ["c", "a", "b"]);

        for round in 1..=2 {
            h.app
                .dispatch_action(Action::CloseGroup {
                    group: folder.clone(),
                })
                .unwrap();
            h.pump();
            assert!(shown().is_empty(), "closed, round {round}");
            undo();
            assert_eq!(shown(), ["c", "a", "b"], "folder back, round {round}");
            assert!(held_by_outer(), "nested again, round {round}");
        }
        undo();
        assert_eq!(
            shown(),
            ["a", "b", "c"],
            "move undone, pinned {pinned}, nested {nested}"
        );
        redo();
        assert_eq!(
            shown(),
            ["c", "a", "b"],
            "move redone, pinned {pinned}, nested {nested}"
        );
        redo();
        assert!(
            shown().is_empty(),
            "folder closed again, pinned {pinned}, nested {nested}"
        );
        undo();
        undo();
        assert_eq!(
            shown(),
            ["a", "b", "c"],
            "undone again, pinned {pinned}, nested {nested}"
        );
    }
}

#[test]
fn little_ardia_promotion_hooks_and_air_traffic_routing() {
    let h = Harness::new();
    let main = h.window();
    let little = h.open_window(WindowKind::LittleArdia, Some("https://little.example"));
    let little_engine = h.app.engine_window(&little).unwrap();
    let tab = h.active(&little);
    let engine_tab = h.live(&tab);
    assert!(h.effects().iter().any(|e| matches!(
        e,
        ShellEffect::OpenBrowserWindow { window, kind: WindowKind::LittleArdia, .. } if *window == little
    )));
    h.app.open_little_ardia_in_main(little.clone());
    h.pump();
    assert!(h.windows(WindowKind::LittleArdia).is_empty());
    assert_eq!(h.state().tab(tab.as_str()).unwrap().window_id, main);
    assert_eq!(h.live(&tab), engine_tab);
    assert!(
        h.engine
            .window_tabs(h.app.engine_window(&main).unwrap())
            .contains(&engine_tab)
    );
    assert!(
        h.calls()
            .contains(&MockCall::Window(little_engine, WindowCommand::Close))
    );
    assert!(h.engine.live_tabs().contains(&engine_tab));
    let effects = h.effects();
    let close = effects
        .iter()
        .position(|e| matches!(e, ShellEffect::CloseWindow { window } if *window == little));
    let focus = effects
        .iter()
        .position(|e| matches!(e, ShellEffect::FocusWindow { window } if *window == main));
    assert!(close.unwrap() < focus.unwrap());
    assert_eq!(h.state().focus_order.first(), Some(&main));

    let h = Harness::new();
    let old_main = h.window();
    let little = h.open_window(WindowKind::LittleArdia, Some("https://little.example"));
    h.app
        .dispatch_action(Action::CloseWindow { window: old_main })
        .unwrap();
    h.pump();
    assert!(h.windows(WindowKind::Main).is_empty());
    let tab = h.active(&little);
    let live = h.live(&tab);
    h.effects();
    let outcome = h
        .app
        .dispatch_action(Action::PromoteLittleArdia { window: little })
        .unwrap();
    h.pump();
    let main = h.window();
    let effects = h.effects();
    let open = effects.iter().position(|e| {
        matches!(e, ShellEffect::OpenBrowserWindow { window, kind: WindowKind::Main, .. } if *window == main)
    });
    let focus = effects
        .iter()
        .position(|e| matches!(e, ShellEffect::FocusWindow { window } if *window == main));
    assert!(open.unwrap() < focus.unwrap());
    assert_eq!(
        (outcome.window, outcome.tab),
        (Some(main.clone()), Some(tab.clone()))
    );
    assert_eq!(h.state().focus_order.first(), Some(&main));
    assert_eq!(
        h.state().window(main.as_str()).unwrap().tab_ids,
        std::slice::from_ref(&tab)
    );
    assert_eq!(h.live(&tab), live);
    assert!(h.windows(WindowKind::LittleArdia).is_empty());

    let h = Harness::new();
    let little = h.open_window(WindowKind::LittleArdia, Some("https://little.example"));
    assert_eq!(h.app.window_transitions(&little), 0);
    h.app.act_window_full_screen(little.clone(), true);
    h.app.move_window_to_display(
        little.clone(),
        "37D8832A-2D66-02CA-B9F7-8F30A301B230".into(),
    );
    h.app.act_window_full_screen(little.clone(), false);
    h.pump();
    assert_eq!(h.windows(WindowKind::LittleArdia), vec![little]);

    let h = Harness::new();
    let main = h.window();
    h.app.open_url("https://from-mail.example");
    h.pump();
    let little = h.windows(WindowKind::LittleArdia);
    assert_eq!(little.len(), 1);
    assert_eq!(
        h.engine
            .tab_info(h.live(&h.active(&little[0])))
            .unwrap()
            .url,
        "https://from-mail.example"
    );
    h.patch_settings(SettingsPatch::new().set("openLinksInLittleArdia", false));
    h.app.open_url("https://docs.example");
    h.pump();
    assert_eq!(h.windows(WindowKind::LittleArdia).len(), 1);
    assert_eq!(
        h.state().tab(h.active(&main).as_str()).unwrap().url,
        "https://docs.example"
    );
    h.app.dispatch(Action::SetAirTraffic {
        config: ardia_state::air_traffic::AirTrafficConfig::from_value(&json!({
            "rules": [{"id": "r", "enabled": true, "from": null, "when": {"kind": "site", "host": "news.example"}, "open": "window", "profileId": null}]
        })),
    });
    h.app.open_url("https://news.example/today");
    h.pump();
    assert_eq!(h.windows(WindowKind::Main).len(), 2);
    h.engine.emit(EngineEvent::OpenUrls {
        activation: Default::default(),
        urls: vec!["https://apple-event.example".into()],
        sender: None,
    });
    h.engine.emit(EngineEvent::ContinuedActivity {
        url: "https://handoff.example/read".into(),
    });
    h.app
        .queue_urls(vec!["https://launched.example/".to_owned()]);
    for _ in 0..5 {
        h.pump();
    }
    for url in [
        "https://apple-event.example",
        "https://handoff.example/read",
        "https://launched.example/",
    ] {
        assert!(h.has_tab(url), "{url}");
    }

    let h = Harness::new();
    let main = h.window();
    let personal = h.state().window(main.as_str()).unwrap().profile_id.clone();
    let work = h.create_profile("Work");
    h.pump();
    assert_eq!(
        h.state().window(main.as_str()).unwrap().profile_id,
        personal
    );
    h.app.dispatch(Action::SetAirTraffic {
        config: ardia_state::air_traffic::AirTrafficConfig::from_value(&json!({
            "rules": [
                {"id": "work-site", "enabled": true, "from": {"bundleId": "com.tinyspeck.slackmacgap", "name": "Slack"},
                 "when": {"kind": "site", "host": "company.atlassian.net"}, "open": "tab", "profileId": work.as_str()},
                {"id": "work-sso", "enabled": true, "from": null,
                 "when": {"kind": "contains", "text": "company.atlassian.net/wiki"}, "open": "tab", "profileId": work.as_str()}
            ]
        })),
    });
    for url in [
        "https://slack-redir.net/link?url=https%3A%2F%2Fcompany.atlassian.net%2Fwiki%2Fspaces",
        "https://id.atlassian.com/login/authorize?continue=https%3A%2F%2Fcompany.atlassian.net%2Fwiki%2Fspaces",
    ] {
        h.switch_profile(&main, &personal);
        h.engine.emit(EngineEvent::OpenUrls {
            activation: Default::default(),
            urls: vec![url.into()],
            sender: Some(ardia_engine::UrlSender {
                bundle_id: Some("com.tinyspeck.slackmacgap".into()),
                app_name: Some("Slack".into()),
            }),
        });
        h.pump();
        let state = h.state();
        assert_eq!(state.window(main.as_str()).unwrap().profile_id, work);
        let active = h.active(&main);
        let tab = state.tab(active.as_str()).unwrap();
        assert_eq!((tab.url.as_str(), &tab.profile_id), (url, &work));
        assert_eq!(h.engine.tab_info(h.live(&active)).unwrap().url, url);
    }
}

#[test]
fn a_new_default_page_zoom_reaches_the_engine_and_new_tabs_push_no_stale_zoom() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let h = Harness::with_engine(|engine| {
        engine.set_service_handler("ac_zoom_default", |_, args| {
            Ok(json!({ "level": args["level"] }))
        });
    });
    let window = h.window();
    h.app.dispatch(Action::UpdateSettings {
        patch: SettingsPatch::new().set("defaultPageZoom", 1.25),
        from_sync: false,
    });
    h.pump();
    let tab = h.open(&window, "https://zoom.example");
    let engine_tab = h.live(&tab);
    h.pump();
    let calls = h.calls();
    let wanted = ardia_app::page_zoom::zoom_level(1.25);
    assert!(calls.iter().any(|call| matches!(
        call,
        MockCall::Service { name, args, .. }
            if name == "ac_zoom_default"
                && args["level"].as_f64().is_some_and(|level| (level - wanted).abs() < 1e-9)
    )));
    assert_eq!(h.state().tab(tab.as_str()).unwrap().zoom, 1.25);
    assert!(
        !calls.iter().any(
            |call| matches!(call, MockCall::Tab(t, TabCommand::SetZoom { .. }) if *t == engine_tab)
        ),
        "a page that opens at the default isn't given a site zoom"
    );
}

#[test]
fn changing_the_default_page_zoom_sends_no_site_zoom_for_tabs_that_followed_it() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let h = Harness::with_engine(|engine| {
        engine.set_service_handler("ac_zoom_default", |_, args| {
            Ok(json!({ "level": args["level"] }))
        });
    });
    let window = h.window();
    let plain = h.open(&window, "https://same.example/a");
    let zoomed = h.open(&window, "https://same.example/b");
    let plain_engine = h.live(&plain);
    let zoomed_engine = h.live(&zoomed);
    h.app.send(HostCommand::SetZoom(zoomed.clone(), 1.5));
    h.pump();
    let site_zooms = |h: &Harness, engine_tab: EngineTabId| {
        h.calls()
            .into_iter()
            .filter(|call| matches!(call, MockCall::Tab(t, TabCommand::SetZoom { .. }) if *t == engine_tab))
            .count()
    };
    let (plain_before, zoomed_before) =
        (site_zooms(&h, plain_engine), site_zooms(&h, zoomed_engine));
    h.app.dispatch(Action::UpdateSettings {
        patch: SettingsPatch::new().set("defaultPageZoom", 1.25),
        from_sync: false,
    });
    h.pump();
    h.pump();
    assert_eq!(h.state().tab(plain.as_str()).unwrap().zoom, 1.25);
    assert_eq!(h.state().tab(zoomed.as_str()).unwrap().zoom, 1.5);
    assert_eq!(
        site_zooms(&h, plain_engine),
        plain_before,
        "the engine already moved the tab with its default; a site zoom here would reach private windows"
    );
    assert_eq!(site_zooms(&h, zoomed_engine), zoomed_before);
}

#[test]
fn a_dock_click_reaches_the_shell_and_brings_back_a_minimized_browser_window() {
    let h = Harness::new();
    let window = h.window();
    h.effects();
    h.engine.emit(EngineEvent::DockReopen);
    h.pump();
    assert!(
        h.effects().contains(&ShellEffect::DockReopened),
        "the engine's Dock click goes to the shell, which knows which windows are minimized"
    );
    h.app.dock_clicked(false, || false);
    assert!(
        h.effects().contains(&ShellEffect::FocusWindow { window }),
        "with no browser window shown, the minimized one comes back"
    );
    h.app.dock_clicked(true, || false);
    assert!(h.effects().is_empty());
}

#[test]
fn menu_commands_platform_focus_window_close_and_dock_profiles() {
    let h = Harness::new();
    let work = h.create_profile("Work");
    h.pump();
    h.app.run_command("newWindow", Some(work.as_str())).unwrap();
    h.pump();
    assert!(h.windows(WindowKind::Main).iter().any(|w| {
        h.state()
            .window(w.as_str())
            .is_some_and(|w| w.profile_id == work)
    }));

    let h = Harness::new();
    let window = h.window();
    let tab = h.open(&window, "https://menu.example");
    let et = h.live(&tab);
    h.app.run_command("reload", None).unwrap();
    for cmd in ["zoomIn", "renameTab", "focusCommandBar"] {
        assert_eq!(
            h.app.run_command(cmd, None),
            Ok(ardia_app::menu_bridge::CommandOutcome::ForUi)
        );
        assert_eq!(
            h.state().window(window.as_str()).unwrap().chrome.popover,
            Some(Popover::Custom(format!("command:{cmd}")))
        );
    }
    h.app.send(HostCommand::ZoomStep(tab.clone(), 1));
    h.pump();
    let calls = h.calls();
    assert!(calls.contains(&MockCall::Tab(et, TabCommand::Reload)));
    assert!(calls.contains(&MockCall::Tab(et, TabCommand::ZoomStep { direction: 1 })));
    assert!((h.state().tab(tab.as_str()).unwrap().zoom - 1.1).abs() < 1e-9);
    h.effects();
    h.app.run_command("copyUrl", None).unwrap();
    h.app.run_command("openSettings", None).unwrap();
    let effects = h.effects();
    assert!(effects.contains(&ShellEffect::Copy("https://menu.example".into())));
    assert!(effects.contains(&ShellEffect::OpenUtility(UtilityWindowKind::Settings)));

    h.app.run_command("newTab", None).unwrap();
    h.pump();
    let fresh = h.active(&window);
    assert_ne!(fresh, tab);
    assert!(
        h.state()
            .window(window.as_str())
            .unwrap()
            .chrome
            .command_bar
            .open
    );
    h.app.run_command("closeTab", None).unwrap();
    h.pump();
    assert!(
        !h.state()
            .window(window.as_str())
            .unwrap()
            .chrome
            .command_bar
            .open
    );
    assert!(h.state().tab(fresh.as_str()).is_some());
    h.app.run_command("closeTab", None).unwrap();
    h.pump();
    assert!(h.state().tab(fresh.as_str()).is_none());

    h.app.run_command("setAppearance", Some("dark")).unwrap();
    assert_eq!(h.state().settings.get("appearance"), Some(json!("dark")));
    let compact = h.state().settings.get("compactToolbar");
    h.app.run_command("toggleCompactToolbar", None).unwrap();
    assert_ne!(h.state().settings.get("compactToolbar"), compact);
    assert!(h.app.run_command("selectTab:1", None).is_ok());
    assert!(h.app.run_command("bogus", None).is_err());

    h.app.run_command("newIncognitoWindow", None).unwrap();
    h.pump();
    let private = h.windows(WindowKind::Incognito);
    assert_eq!(private.len(), 1);
    let ep = h
        .engine
        .tab_info(h.live(&h.active(&private[0])))
        .unwrap()
        .profile
        .unwrap();
    assert!(h.engine.profile_info(ep).unwrap().off_the_record);

    h.engine.emit(EngineEvent::MenuCommand {
        command: "newWindow".into(),
        arg: None,
    });
    h.pump();
    assert_eq!(h.windows(WindowKind::Main).len(), 2);
    h.app.run_command("quit", None).unwrap();
    assert!(h.app.is_shutting_down() && h.effects().contains(&ShellEffect::Quit));

    let h = Harness::new();
    let window = h.window();
    h.effects();
    h.app.run_app_command(window, "std:quit:");
    assert!(h.app.is_shutting_down() && h.effects().contains(&ShellEffect::Quit));

    let h = Harness::new();
    let first = h.window();
    h.engine.emit(EngineEvent::NavigationStateChanged {
        tab: h.live(&h.active(&first)),
        can_go_back: true,
        can_go_forward: false,
    });
    h.pump();
    h.app.run_command("newWindow", None).unwrap();
    h.pump();
    let second = h
        .windows(WindowKind::Main)
        .into_iter()
        .find(|w| *w != first)
        .unwrap();
    assert_eq!(h.state().focus_order.first(), Some(&second));
    assert!(!h.app.command_enabled("back", None));
    h.app.follow_platform_focus(Some(&first));
    assert_eq!(h.state().focus_order.first(), Some(&first));
    h.app.dispatch(Action::FocusWindow {
        window: second.clone(),
    });
    h.app.follow_platform_focus(Some(&first));
    assert_eq!(h.state().focus_order.first(), Some(&second));
    assert!(h.app.command_enabled("back", None));
    let tabs = |w: &WindowId| h.state().window(w.as_str()).unwrap().tab_ids.len();
    let before = tabs(&first);
    h.engine.emit(EngineEvent::MenuCommand {
        command: "newTab".into(),
        arg: None,
    });
    h.pump();
    assert_eq!(tabs(&first), before + 1);
    let (bf, bs) = (tabs(&first), tabs(&second));
    h.app.run_command("newTab", None).unwrap();
    h.pump();
    assert_eq!((tabs(&first), tabs(&second)), (bf + 1, bs));
    h.app.follow_platform_focus(None);
    assert_eq!(h.state().focus_order.first(), Some(&first));

    let h = Harness::new();
    let first = h.window();
    h.app.run_command("newWindow", None).unwrap();
    h.pump();
    let second = h.windows(WindowKind::Main)[1].clone();
    h.open(&second, "https://keep.example");
    let second_ew = h.app.engine_window(&second).unwrap();
    h.app.request_window_close(second.clone());
    assert!(h.state().window(second.as_str()).is_some());
    h.pump();
    assert!(h.state().window(second.as_str()).is_none());
    assert!(
        h.calls()
            .contains(&MockCall::Window(second_ew, WindowCommand::Close))
    );
    assert!(h.state().closed.windows.iter().any(|w| {
        w.tabs
            .iter()
            .any(|t| t.snapshot.url == "https://keep.example")
    }));
    let work = h.create_profile("Work");
    h.switch_profile(&first, &work);
    assert!(!h.app.command_enabled("reopenClosedWindow", None));
    assert!(h.app.run_command("reopenClosedWindow", None).is_err());
    h.switch_profile(&first, &ProfileId::default_profile());
    assert!(h.app.command_enabled("reopenClosedWindow", None));
    h.app.run_command("reopenClosedWindow", None).unwrap();
    h.pump();
    assert_eq!(h.windows(WindowKind::Main).len(), 2);
    assert!(h.has_tab("https://keep.example") && h.state().window(first.as_str()).is_some());
}

#[cfg(not(target_os = "macos"))]
#[test]
fn the_desktop_quit_command_waits_for_confirmation_and_can_be_retried() {
    let h = Harness::new();
    let window = h.window();
    h.patch_settings(SettingsPatch::new().set("warnBeforeQuitting", true));
    h.effects();

    for confirmed in [false, true] {
        h.app.run_app_command(window.clone(), "std:quit:");
        h.app.run_app_command(window.clone(), "std:quit:");
        let confirmations: Vec<_> = h
            .effects()
            .into_iter()
            .filter_map(|effect| match effect {
                ShellEffect::Confirm(request) => Some(request),
                _ => None,
            })
            .collect();
        let [request] = confirmations.as_slice() else {
            panic!("expected one quit confirmation, got {confirmations:?}");
        };
        assert_eq!(request.confirm, "Quit");
        assert!(!h.app.is_shutting_down());
        h.app.answer_confirm(request.id, confirmed);
        h.app.poll_parked();
        h.pump();
        assert_eq!(h.app.is_shutting_down(), confirmed);
        assert_eq!(h.effects().contains(&ShellEffect::Quit), confirmed);
    }
}

#[test]
fn prompts_resync_refusals_and_generation_guards() {
    let h = Harness::new();
    let window = h.window();
    let tab = h.open(&window, "https://camera.example");
    let et = h.live(&tab);
    h.engine.emit(EngineEvent::PermissionRequested {
        tab: Some(et),
        request: PermissionRequest {
            id: "p1".into(),
            origin: "https://camera.example".into(),
            permissions: vec!["camera".into()],
            ..PermissionRequest::default()
        },
    });
    h.pump();
    let camera = SitePrompt::Permission {
        kind: PermissionKind::Camera,
        origin: "https://camera.example".into(),
    };
    assert_eq!(
        h.state().tab(tab.as_str()).unwrap().live.prompts,
        std::slice::from_ref(&camera)
    );
    h.app.dispatch(Action::SetPrompts {
        tab: tab.clone(),
        prompts: Vec::new(),
    });
    h.app.dispatch(Action::UpdatePage {
        tab: tab.clone(),
        update: PageUpdate {
            title: Some("stale".into()),
            ..PageUpdate::default()
        },
    });
    h.engine.emit(EngineEvent::EventsDropped {
        count: 40,
        resync: true,
    });
    h.pump();
    let state = h.state();
    let listed = state.tab(tab.as_str()).unwrap();
    assert_eq!(
        (&listed.live.prompts[..], listed.title.as_str()),
        (&[camera][..], "camera.example")
    );
    h.app.send(HostCommand::ResolvePermission {
        request: "p1".into(),
        result: PermissionResult::Accept,
        remember: true,
    });
    h.pump();
    assert!(h.state().tab(tab.as_str()).unwrap().live.prompts.is_empty());
    assert!(h.calls().iter().any(|c| matches!(
        c,
        MockCall::Global(GlobalCommand::ResolvePermission { request_id, remember: true, .. })
            if request_id == "p1"
    )));

    let shop = h.open(&window, "https://shop.example");
    let shop_et = h.live(&shop);
    let shown = || h.state().tab(shop.as_str()).unwrap().live.prompts.len();
    let autofill = || ardia_engine::AutofillPrompt {
        id: 3,
        kind: "saveCard".into(),
        title: "Save card?".into(),
        ..Default::default()
    };
    h.engine
        .simulate_autofill_prompt(shop_et, autofill())
        .unwrap();
    h.pump();
    assert_eq!(shown(), 1);
    h.engine.close_prompts_without_telling(shop_et).unwrap();
    h.engine.emit(EngineEvent::EventsDropped {
        count: 40,
        resync: true,
    });
    h.pump();
    assert_eq!(shown(), 0);

    h.engine
        .simulate_autofill_prompt(shop_et, autofill())
        .unwrap();
    h.engine
        .simulate_password_prompt(
            shop_et,
            ardia_engine::PasswordPrompt {
                state: "save".into(),
                origin: "https://shop.example".into(),
                ..Default::default()
            },
        )
        .unwrap();
    h.pump();
    assert_eq!(shown(), 2);
    for (refuse, expected) in [(true, 2), (false, 0)] {
        h.engine.refuse_prompt_answers(refuse);
        h.app.send(HostCommand::ResolveAutofillPrompt {
            tab: shop.clone(),
            prompt: 3,
            action: ardia_engine::AutofillPromptAction::Decline,
        });
        h.app.send(HostCommand::ResolvePasswordPrompt {
            tab: shop.clone(),
            generation: None,
            action: ardia_engine::PasswordPromptAction::Save,
            username: None,
            password: None,
        });
        h.pump();
        assert_eq!(shown(), expected);
    }

    let pw = |generation: u64| {
        let mut extra = serde_json::Map::new();
        extra.insert(
            ardia_engine::PASSWORD_PROMPT_GENERATION.into(),
            json!(generation),
        );
        ardia_engine::PasswordPrompt {
            state: "save".into(),
            origin: "https://shop.example".into(),
            extra,
            ..Default::default()
        }
    };
    h.engine.simulate_password_prompt(shop_et, pw(1)).unwrap();
    h.pump();
    h.engine.simulate_password_prompt(shop_et, pw(2)).unwrap();
    h.pump();
    h.app.send(HostCommand::ResolvePasswordPrompt {
        tab: shop.clone(),
        generation: Some(1),
        action: ardia_engine::PasswordPromptAction::Save,
        username: None,
        password: None,
    });
    h.pump();
    assert_eq!(shown(), 1);
    assert!(h.engine.password_prompt(shop_et).unwrap().is_some());
    h.app.send(HostCommand::ResolvePasswordPrompt {
        tab: shop.clone(),
        generation: Some(2),
        action: ardia_engine::PasswordPromptAction::Save,
        username: None,
        password: None,
    });
    h.pump();
    assert_eq!(shown(), 0);
}

#[test]
fn tab_pip_opens_on_the_source_and_a_show_request_does_not_toggle_it_off() {
    for backend in [
        EngineBackend::Mac,
        EngineBackend::Linux,
        EngineBackend::Windows,
    ] {
        let h = Harness::start(
            Arc::new(fresh_store("pip")),
            Arc::new(MockBrowserEngine::started().reporting(backend)),
        );
        let window = h.window();
        let video = h.open(&window, "https://video.test/watch");
        let source = h.live(&video);
        h.app.send(HostCommand::ToggleMediaPip(video.clone()));
        h.pump();
        assert!(h.app.media_pip_open(&video), "{backend:?}");

        let other = h.open(&window, "https://other.test/");
        h.engine.take_calls();
        h.app.send(HostCommand::EnterPip(video.clone()));
        h.pump();
        assert!(
            h.calls().contains(&MockCall::EnterPip(source)),
            "{backend:?}"
        );
        assert!(h.app.media_pip_open(&video));
        assert!(!h.app.media_pip_open(&other));
        assert_eq!(h.active(&window), other);

        h.app.send(HostCommand::ToggleMediaPip(video.clone()));
        h.pump();
        assert!(!h.app.media_pip_open(&video));
    }
}

#[test]
fn favicons_downloads_media_titles_history_and_settings_propagation() {
    let h = Harness::new();
    let window = h.window();
    let tab = h.open(&window, "https://icons.example");
    let et = h.live(&tab);
    let flat = data_url(&png(16, 16, |_, _| [220, 20, 20, 255]));
    h.engine.emit(EngineEvent::FaviconChanged {
        tab: et,
        url: Some(flat.clone()),
    });
    h.pump();
    match h.app.icon_theme_for(tab.clone()) {
        Some(IconTheme::Template { mean, .. }) => assert!(mean.r > 0.8 && mean.g < 0.2),
        other => panic!("expected template, got {other:?}"),
    }
    let state = h.state();
    let listed = state.tab(tab.as_str()).unwrap();
    assert_eq!(listed.favicon.as_deref(), Some(flat.as_str()));
    assert!(matches!(
        listed.live.icon_theme,
        Some(IconTheme::Template { .. })
    ));

    let colorful = data_url(&png(32, 32, |x, _| {
        if x < 16 {
            [255, 0, 0, 255]
        } else {
            [0, 0, 255, 255]
        }
    }));
    for (url, check) in [
        (Some(colorful), "blur"),
        (Some("https://icons.example/favicon.ico".into()), "default"),
        (None, "none"),
    ] {
        h.engine.emit(EngineEvent::FaviconChanged { tab: et, url });
        h.pump();
        match check {
            "blur" => assert!(matches!(
                h.app.icon_theme_for(tab.clone()),
                Some(IconTheme::Blur { .. })
            )),
            "default" => assert_eq!(h.app.icon_theme_for(tab.clone()), Some(IconTheme::Default)),
            _ => assert_eq!(h.app.icon_theme_for(tab.clone()), None),
        }
    }

    for (id, off_the_record) in [("kept", false), ("private", true)] {
        h.engine.emit(EngineEvent::Download(DownloadEvent::Changed {
            profile: Some("/Users/me/Library/Application Support/Ardia/Chromium/Default".into()),
            item: Box::new(DownloadItem {
                id: id.into(),
                url: format!("https://files.example/{id}.zip"),
                filename: format!("{id}.zip"),
                state: "finished".into(),
                received: 10.0,
                total: 10.0,
                off_the_record,
                ..DownloadItem::default()
            }),
        }));
    }
    h.pump();
    let state = h.state();
    let kept = state.downloads.get("kept").unwrap();
    assert!(ardia_state::downloads::download_visible_in(
        &state, kept, &window
    ));
    assert!(
        state
            .downloads
            .get("private")
            .is_none_or(|d| !ardia_state::downloads::download_visible_in(&state, d, &window))
    );
    assert!(state.downloads.has_ended("private"));
    let unreached = ardia_app::download_watch::unreached_new_download;
    let mut running = kept.clone();
    running.state = ardia_state::downloads::DownloadState::Downloading;
    assert_eq!(
        (
            unreached(false, &running, &state),
            unreached(true, &running, &state)
        ),
        (None, None)
    );
    let mut elsewhere = running.clone();
    elsewhere.id = ardia_state::ids::DownloadId::new("kept");
    elsewhere.profile = Some("/data/Chromium/Profile nobody".into());
    let mut moved = (*state).clone();
    let mut list = (*moved.downloads).clone();
    list.upsert(elsewhere.clone());
    moved.downloads = Arc::new(list);
    assert_eq!(
        unreached(false, &elsewhere, &moved),
        Some("downloads_started_in_no_window")
    );
    let mut dropped = running;
    dropped.id = ardia_state::ids::DownloadId::new("never-listed");
    dropped.off_the_record = Some(true);
    assert_eq!(
        unreached(false, &dropped, &state),
        Some("private_downloads_dropped_at_start")
    );

    let media = h.open(&window, "https://media.example");
    let media_et = h.live(&media);
    h.engine.emit(EngineEvent::Download(DownloadEvent::Changed {
        profile: Some("/mock/Default".into()),
        item: Box::new(DownloadItem {
            id: "d1".into(),
            url: "https://media.example/a.zip".into(),
            filename: "a.zip".into(),
            state: "downloading".into(),
            received: 10.0,
            total: 100.0,
            ..DownloadItem::default()
        }),
    }));
    h.engine.simulate_audio(media_et, true).unwrap();
    h.pump();
    assert_eq!(h.state().downloads.get("d1").unwrap().progress(), Some(0.1));
    assert!(h.state().tab(media.as_str()).unwrap().live.audible);
    h.app.send(HostCommand::SetMuted(media.clone(), true));
    h.pump();
    assert!(h.calls().contains(&MockCall::Tab(
        media_et,
        TabCommand::SetMuted { muted: true }
    )));
    h.app.send(HostCommand::FindInPage {
        tab: media.clone(),
        query: "media".into(),
        forward: true,
    });
    h.pump();
    let find = h.state().tab(media.as_str()).unwrap().live.find.clone();
    assert!(find.open && find.count == Some(2));
    h.app.send(HostCommand::StopFinding(media.clone()));
    h.pump();
    assert!(!h.state().tab(media.as_str()).unwrap().live.find.open);
    h.engine.emit(EngineEvent::FullscreenChanged {
        window: h.app.engine_window(&window).unwrap(),
        tab: media_et,
        fullscreen: true,
    });
    h.engine.emit(EngineEvent::Download(DownloadEvent::Removed {
        profile: None,
        id: "d1".into(),
        off_the_record: false,
    }));
    h.pump();
    assert!(h.state().tab(media.as_str()).unwrap().live.fullscreen);
    assert!(!h.state().window(window.as_str()).unwrap().is_full_screen());
    assert!(h.state().downloads.get("d1").is_none());

    let t = h.open(&window, "https://first.example/");
    let et = h.live(&t);
    h.engine.emit(EngineEvent::TitleChanged {
        tab: et,
        title: "First".into(),
    });
    h.pump();
    h.engine.emit(EngineEvent::UrlChanged {
        tab: et,
        url: "https://second.example/".into(),
    });
    h.engine.emit(EngineEvent::TitleChanged {
        tab: et,
        title: "Second".into(),
    });
    h.pump();
    let state = h.state();
    let hist = state.history_of(&ProfileId::default_profile()).unwrap();
    assert_eq!(hist.get("https://first.example/").unwrap().title, "First");
    assert_eq!(hist.get("https://second.example/").unwrap().title, "Second");

    let blank = h.open(&window, "");
    let bet = h.live(&blank);
    h.engine.emit(EngineEvent::TitleChanged {
        tab: bet,
        title: "about:blank".into(),
    });
    for url in ["about:blank", ""] {
        h.engine.emit(EngineEvent::ShownTitleChanged {
            tab: bet,
            title: "about:blank".into(),
            url: url.into(),
        });
    }
    h.pump();
    let st = h.state();
    let shown = st.tab(blank.as_str()).unwrap();
    assert!(shown.title != "about:blank" && shown.display_title() == "New Tab");

    let untitled = h.open(&window, "http://127.0.0.1:9418/a.html");
    let uet = h.live(&untitled);
    h.engine.emit(EngineEvent::TitleChanged {
        tab: uet,
        title: "Source".into(),
    });
    h.pump();
    let visits = |url: &str| {
        h.state()
            .history_of(&ProfileId::default_profile())
            .and_then(|hist| hist.get(url).map(|e| e.visits))
            .unwrap_or(0)
    };
    let before = visits("http://127.0.0.1:9418/a.html");
    h.engine.emit(EngineEvent::UrlChanged {
        tab: uet,
        url: "http://127.0.0.1:9418/b.html".into(),
    });
    h.engine.emit(EngineEvent::ShownTitleChanged {
        tab: uet,
        title: String::new(),
        url: "http://127.0.0.1:9418/b.html".into(),
    });
    h.pump();
    assert_eq!(h.state().tab(untitled.as_str()).unwrap().title, "");
    h.engine.emit(EngineEvent::ShownTitleChanged {
        tab: uet,
        title: "127.0.0.1:9418/b.html".into(),
        url: "http://127.0.0.1:9418/b.html".into(),
    });
    h.pump();
    assert_eq!(
        h.state().tab(untitled.as_str()).unwrap().title,
        "127.0.0.1:9418/b.html"
    );
    assert_eq!(
        (
            visits("http://127.0.0.1:9418/b.html"),
            visits("http://127.0.0.1:9418/a.html")
        ),
        (0, before)
    );

    let ic = h.open(&window, "https://iconic.example/");
    let iet = h.live(&ic);
    let icon = data_url(&png(4, 4, |_, _| [200, 30, 30, 255]));
    h.engine.emit(EngineEvent::FaviconChanged {
        tab: iet,
        url: Some(icon.clone()),
    });
    h.engine.emit(EngineEvent::TitleChanged {
        tab: iet,
        title: "Iconic".into(),
    });
    h.pump();
    h.engine.emit(EngineEvent::UrlChanged {
        tab: iet,
        url: "https://plain.example/".into(),
    });
    h.pump();
    h.engine.emit(EngineEvent::TitleChanged {
        tab: iet,
        title: "Plain".into(),
    });
    h.pump();
    let state = h.state();
    let hist = state.history_of(&ProfileId::default_profile()).unwrap();
    assert_eq!(
        hist.get("https://iconic.example/")
            .unwrap()
            .favicon
            .as_deref(),
        Some(icon.as_str())
    );
    assert_eq!(hist.get("https://plain.example/").unwrap().favicon, None);

    let upscale = || {
        h.engine
            .query(ardia_engine::EngineQuery::VideoUpscalingState)
            .unwrap()["enabled"]
            .as_bool()
    };
    assert_eq!(upscale(), Some(true));
    for v in [false, true] {
        h.patch_settings(SettingsPatch::new().set("videoUpscaling", v));
        assert_eq!(upscale(), Some(v));
    }

    let pip_calls = || {
        h.calls()
            .iter()
            .filter_map(|c| match c {
                MockCall::Global(GlobalCommand::SetPictureInPictureClosePausesVideo { pauses }) => {
                    Some(*pauses)
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(pip_calls(), vec![false]);
    h.patch_settings(SettingsPatch::new().set("pipClosePausesVideo", true));
    assert_eq!(pip_calls(), vec![false, true]);
    h.patch_settings(SettingsPatch::new().set("showTabHoverMenu", false));
    assert_eq!(pip_calls(), vec![false, true]);
    h.patch_settings(SettingsPatch::new().set("pipClosePausesVideo", false));
    assert_eq!(pip_calls(), vec![false, true, false]);

    let glass_calls = || {
        h.calls()
            .iter()
            .filter_map(|c| match c {
                MockCall::Global(GlobalCommand::SetPictureInPictureGlass { glass }) => Some(*glass),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    if ardia_platform::OsKind::current().is_mac() {
        assert_eq!(glass_calls(), vec![true]);
        h.patch_settings(SettingsPatch::new().set("interfaceStyle", "classic"));
        assert_eq!(glass_calls(), vec![true, false]);
        h.patch_settings(SettingsPatch::new().set("showTabHoverMenu", true));
        assert_eq!(glass_calls(), vec![true, false]);
        h.patch_settings(SettingsPatch::new().set("interfaceStyle", "glass"));
        assert_eq!(glass_calls(), vec![true, false, true]);
    } else {
        assert!(glass_calls().is_empty());
    }
}

#[test]
fn engine_opened_tabs_notifications_session_flush_and_imports() {
    let h = Harness::with_engine(|engine| {
        engine.set_service_handler("ac_site_settings_get", |_, _| {
            Ok(json!({"settings": {"notifications": {"value": "block", "isDefault": true}}}))
        });
    });
    let window = h.window();
    let opener = h.open(&window, "https://opener.example");
    let ew = h.app.engine_window(&window).unwrap();
    let profile = h.engine.default_profile().unwrap();
    let popup = h
        .engine
        .open_tab(
            ew,
            ardia_engine::OpenTab {
                url: "https://child.example".into(),
                profile,
                foreground: false,
                container: None,
            },
        )
        .unwrap();
    h.pump();
    let state = h.state();
    let child = state
        .tabs
        .values()
        .find(|t| t.live.engine_tab_id.as_deref() == Some(popup.to_string().as_str()))
        .unwrap();
    assert_eq!(
        (&child.window_id, child.url.as_str()),
        (&window, "https://child.example")
    );
    assert_eq!(h.active(&window), opener);
    let child_id = child.id.clone();
    h.engine.close(popup).unwrap();
    h.pump();
    assert!(h.state().tab(child_id.as_str()).is_none());

    let ntab = h.open(&window, "https://n.example/");
    let net = h.live(&ntab);
    let note = |origin: Option<&str>| EngineEvent::PageMessage {
        tab: net,
        message: ardia_engine::PageMessage {
            kind: "notification".into(),
            json: json!({"id": "7:1", "title": "Hi", "body": "b"}).to_string(),
            frame_id: "7:9".into(),
            main_frame: false,
            origin: origin.map(str::to_owned),
        },
    };
    h.engine.emit(note(None));
    h.engine.emit(note(Some("null")));
    h.pump();
    assert_eq!(h.service_args("ac_site_settings_get").len(), 0);
    h.engine.emit(note(Some("https://n.example")));
    h.pump();
    assert_eq!(h.service_args("ac_site_settings_get").len(), 1);
    assert!(h.calls().into_iter().any(|c| matches!(
        &c,
        MockCall::Tab(t, TabCommand::CallFrame { frame, kind, json })
            if *t == net && frame == "7:9" && kind == "notification"
                && serde_json::from_str::<Value>(json).ok() == Some(json!({"id": "7:1", "action": "close"}))
    )));

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("b.html");
    std::fs::write(
        &file,
        "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<DL><p><DT><A HREF=\"https://imported.example/\">Imported</A></DL><p>",
    )
    .unwrap();
    h.app.import_command(ardia_ui::host::ImportCommand::Start {
        source: format!("html:{}", file.display()),
        profile: ProfileId::default_profile(),
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while !h.app.import_progress().is_some_and(|p| p.finished) && Instant::now() < deadline {
        h.pump();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        h.state()
            .bookmarks_of(&ProfileId::default_profile())
            .unwrap()
            .rows()
            .any(|row| row.url == "https://imported.example/")
    );

    let dir = tempfile::tempdir().unwrap();
    let (store, _) = BrowserStore::open(DataDir::new(dir.path()), LoadOptions::default()).unwrap();
    let store = Arc::new(store);
    let h = Harness::build(store.clone(), |_| {});
    let window = h.window();
    h.open(&window, "https://persist.example");
    h.engine.quit().unwrap();
    assert!(h.app.is_shutting_down() && !store.has_unsaved_changes());
    h.pump();
    assert!(h.state().window(window.as_str()).is_some());
    assert!(
        std::fs::read_to_string(dir.path().join("session.json"))
            .unwrap()
            .contains("https://persist.example")
    );
    let reloaded = BrowserStore::open(DataDir::new(dir.path()), LoadOptions::default())
        .unwrap()
        .0;
    assert!(
        reloaded
            .snapshot()
            .tabs
            .values()
            .any(|t| t.url == "https://persist.example")
    );

    assert_eq!(
        Harness::new().service_args("ac_cli_control"),
        vec![json!({ "on": true })]
    );
    let off = Arc::new(fresh_store("e2e"));
    off.dispatch(Action::UpdateSettings {
        patch: SettingsPatch::new().set("cliControl", false),
        from_sync: false,
    })
    .unwrap();
    assert_eq!(
        Harness::build(off, |_| {}).service_args("ac_cli_control"),
        vec![json!({})]
    );
}

#[cfg(target_os = "macos")]
#[test]
fn the_control_socket_speaks_json_lines() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;

    let h = Harness::new();
    h.patch_settings(SettingsPatch::new().set("cliControl", true));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ArdiaControl.sock");
    let server = ardia_app::ipc::socket::ControlServer::start(path.clone(), &h.app).unwrap();
    let mode = std::fs::metadata(&path).unwrap();
    assert_eq!(
        std::os::unix::fs::PermissionsExt::mode(&mode.permissions()) & 0o777,
        0o600
    );
    assert!(ardia_app::ipc::socket::ControlServer::start(path.clone(), &h.app).is_err());
    let client = std::thread::spawn(move || {
        let stream = UnixStream::connect(&path).unwrap();
        let mut writer = stream.try_clone().unwrap();
        let mut reader = BufReader::new(stream);
        let mut ask = |line: &str| -> Value {
            writeln!(writer, "{line}").unwrap();
            let mut reply = String::new();
            reader.read_line(&mut reply).unwrap();
            serde_json::from_str(&reply).unwrap()
        };
        let mut replies = vec![
            ask(r#"{"id": 1, "method": "status"}"#),
            ask(r#"{"id": 2, "method": "new_tab", "params": {"url": "https://ipc.example"}}"#),
        ];
        let tab = replies[1]["result"]["tab"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        for req in [
            json!({"id": 3, "method": "navigate", "params": {"tab": tab, "url": "https://ipc.example/next"}}).to_string(),
            r#"{"id": 4, "method": "list_tabs"}"#.into(),
            r#"{"id": 5, "method": "eval_command", "params": {"command": "reload"}}"#.into(),
            r#"{"id": 6, "method": "navigate", "params": {"tab": "missing", "url": "https://x.example"}}"#.into(),
            r#"{"id": 7, "method": "teleport"}"#.into(),
            "{not json".into(),
            r#"{"id": 9, "method": "status", "params": [1]}"#.into(),
            r#"{"id": 10, "method": "open_url", "params": {}}"#.into(),
            json!({"id": 11, "method": "close_tab", "params": {"tab": tab}}).to_string(),
            r#"{"id": 12, "method": "quit"}"#.into(),
        ] {
            replies.push(ask(&req));
        }
        replies
    });
    let replies = h.pump_thread(client, 20);
    assert_eq!(
        (
            &replies[0]["id"],
            &replies[0]["result"]["engine"],
            &replies[0]["result"]["windows"]
        ),
        (&json!(1), &json!("mock"), &json!(1))
    );
    let tab = replies[1]["result"]["tab"].as_str().unwrap().to_owned();
    assert_eq!(replies[2]["result"]["tab"], json!(tab));
    let row = replies[3]["result"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == json!(tab))
        .unwrap();
    assert_eq!(
        (&row["url"], &row["canGoBack"], &row["live"]),
        (
            &json!("https://ipc.example/next"),
            &json!(true),
            &json!(true)
        )
    );
    assert_eq!(replies[4]["result"]["ran"], true);
    for (idx, code) in [
        (5, "no_window"),
        (6, "unknown_method"),
        (7, "bad_request"),
        (8, "bad_request"),
        (9, "bad_request"),
    ] {
        assert_eq!(replies[idx]["error"]["code"], code);
    }
    assert_eq!(replies[10]["result"]["closed"], json!(tab));
    assert_eq!(replies[11]["result"]["quitting"], true);
    assert!(h.app.is_shutting_down() && h.state().tab(tab.as_str()).is_none());
    assert!(
        h.calls()
            .iter()
            .any(|call| matches!(call, MockCall::Tab(_, TabCommand::Reload)))
    );
    let socket = server.path().to_path_buf();
    drop(server);
    assert!(!socket.exists());
}

#[cfg(target_os = "macos")]
#[test]
fn the_socket_aliases_take_only_what_tabs_navigate_takes() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;

    let h = Harness::new();
    h.patch_settings(SettingsPatch::new().set("cliControl", true));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ArdiaControl.sock");
    let server = ardia_app::ipc::socket::ControlServer::start(path.clone(), &h.app).unwrap();
    let tabs_before = h.state().tabs.len();
    let client = std::thread::spawn(move || {
        let stream = UnixStream::connect(&path).unwrap();
        let mut writer = stream.try_clone().unwrap();
        let mut reader = BufReader::new(stream);
        let mut ask = |line: Value| -> Value {
            writeln!(writer, "{line}").unwrap();
            let mut reply = String::new();
            reader.read_line(&mut reply).unwrap();
            serde_json::from_str(&reply).unwrap()
        };
        let opened =
            ask(json!({"id": 1, "method": "new_tab", "params": {"url": "https://alias.example/"}}));
        let tab = opened["result"]["tab"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let refused_new_tabs: Vec<_> = [
            json!({"url": {"href": "https://object.example/"}}),
            json!({"url": 7}),
            json!({"url": "javascript:alert(1)"}),
            json!({"url": "data:text/html,hi"}),
            json!({"url": "not a url at all"}),
            json!({"url": "a".repeat(9000)}),
            json!({"background": "yes"}),
            json!({"window": 3}),
            json!({"url": "https://ok.example/", "extra": true}),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, params)| ask(json!({"id": 10 + i, "method": "new_tab", "params": params})))
        .collect();
        let refused_navigations: Vec<_> = [
            json!({"tab": tab, "url": "not a url at all"}),
            json!({"tab": tab, "url": "javascript:alert(1)"}),
            json!({"tab": tab, "url": {"href": "https://object.example/"}}),
            json!({"tab": tab, "url": ["https://list.example/"]}),
            json!({"tab": 5, "url": "https://ok.example/"}),
            json!({"tab": tab, "url": "https://ok.example/", "extra": 1}),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, params)| ask(json!({"id": 30 + i, "method": "navigate", "params": params})))
        .collect();
        let navigated = ask(
            json!({"id": 50, "method": "navigate", "params": {"tab": tab, "url": "https://alias.example/next"}}),
        );
        (
            tab,
            opened,
            refused_new_tabs,
            refused_navigations,
            navigated,
        )
    });
    let (tab, opened, refused_new_tabs, refused_navigations, navigated) = h.pump_thread(client, 20);
    assert_eq!(opened["result"]["tab"], json!(tab), "{opened}");
    for reply in refused_new_tabs.iter().chain(&refused_navigations) {
        assert!(
            matches!(
                reply["error"]["code"].as_str(),
                Some("bad_request" | "refused")
            ),
            "{reply}"
        );
    }
    assert_eq!(h.state().tabs.len(), tabs_before + 1);
    assert_eq!(navigated["result"]["tab"], json!(tab), "{navigated}");
    assert_eq!(
        h.state().tab(&tab).map(|t| t.url.as_str()),
        Some("https://alias.example/next")
    );
    drop(server);
}

#[cfg(target_os = "macos")]
#[test]
fn macos_instance_forwarding_and_devtools_endpoint() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixStream;

    let h = Harness::new();
    let dir = tempfile::tempdir().unwrap();
    let held = match ardia_app::instance::claim(dir.path()).unwrap() {
        ardia_app::instance::Claim::Ours(lock) => lock,
        ardia_app::instance::Claim::Taken { .. } => panic!("folder starts free"),
    };
    let socket = dir.path().join("ArdiaControl.sock");
    let _server = ardia_app::ipc::socket::ControlServer::start(socket.clone(), &h.app).unwrap();
    let pid = match ardia_app::instance::claim(dir.path()).unwrap() {
        ardia_app::instance::Claim::Taken { pid } => pid,
        ardia_app::instance::Claim::Ours(_) => panic!("running instance holds folder"),
    };
    assert_eq!(pid, Some(std::process::id()));
    let urls = vec!["https://handed.example/".to_owned()];
    let fwd = std::thread::spawn(move || {
        ardia_app::instance::forward(&socket, &urls, Duration::from_secs(5))
    });
    assert_eq!(h.pump_thread(fwd, 5).unwrap(), 1);
    h.pump();
    assert!(h.has_tab("https://handed.example/"));
    drop(held);

    let h = Harness::new();
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("ArdiaControl.sock");
    let target = socket.clone();
    let urls = vec!["https://early.example/".to_owned()];
    let fwd = std::thread::spawn(move || {
        ardia_app::instance::forward(&target, &urls, Duration::from_secs(5))
    });
    std::thread::sleep(Duration::from_millis(400));
    assert!(!fwd.is_finished());
    let _server = ardia_app::ipc::socket::ControlServer::start(socket, &h.app).unwrap();
    assert_eq!(h.pump_thread(fwd, 5).unwrap(), 1);
    h.pump();
    assert!(h.has_tab("https://early.example/"));

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("ArdiaControl.json");
    let token = "t".repeat(40);
    std::fs::write(
        &file,
        json!({ "port": 9333, "generation": 2, "pid": std::process::id(), "token": token })
            .to_string(),
    )
    .unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    let shown = file.to_string_lossy().into_owned();
    let h = Harness::with_engine(move |engine| {
        engine.set_service_handler("ac_cli_control", move |_, _| {
            Ok(json!({ "state": "on", "port": 9333, "generation": 2, "file": shown, "connections": 0 }))
        });
    });
    h.patch_settings(SettingsPatch::new().set("cliControl", true));
    let path = dir.path().join("ArdiaControl.sock");
    let _server = ardia_app::ipc::socket::ControlServer::start(path.clone(), &h.app).unwrap();
    let client = std::thread::spawn(move || {
        let stream = UnixStream::connect(&path).unwrap();
        let mut writer = stream.try_clone().unwrap();
        let mut reader = BufReader::new(stream);
        writeln!(
            writer,
            r#"{{"id": 1, "method": "control.devtoolsEndpoint"}}"#
        )
        .unwrap();
        let mut reply = String::new();
        reader.read_line(&mut reply).unwrap();
        serde_json::from_str::<Value>(&reply).unwrap()
    });
    let reply = h.pump_thread(client, 20);
    assert_eq!(
        reply["result"],
        json!({ "port": 9333, "generation": 2, "token": "t".repeat(40) })
    );
}

#[cfg(unix)]
#[test]
fn unix_control_socket_file_safety_and_drop() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let h = Harness::new();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ArdiaControl.sock");
    std::fs::write(&path, b"keep me").unwrap();
    assert!(ardia_app::ipc::socket::ControlServer::start(path.clone(), &h.app).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"keep me");
    std::fs::remove_file(&path).unwrap();

    let server = ardia_app::ipc::socket::ControlServer::start(path.clone(), &h.app).unwrap();
    std::fs::remove_file(&path).unwrap();
    h.app
        .answer_control("subscribe", &json!({ "events": ["tab.navigated"] }))
        .unwrap();
    assert!(ardia_app::control_events::subscribed(0));
    let (done, finished) = std::sync::mpsc::channel();
    let scope = ardia_app::control_scope::ControlScope::current();
    std::thread::spawn(move || {
        scope.run(|| drop(server));
        let _ = done.send(());
    });
    assert!(finished.recv_timeout(Duration::from_secs(3)).is_ok());
    assert!(!ardia_app::control_events::subscribed(0));

    let server = ardia_app::ipc::socket::ControlServer::start(path.clone(), &h.app).unwrap();
    std::fs::remove_file(&path).unwrap();
    std::fs::write(&path, b"not a socket").unwrap();
    let started = Instant::now();
    drop(server);
    assert!(started.elapsed() < Duration::from_secs(1));
    assert_eq!(std::fs::read(&path).unwrap(), b"not a socket");
    std::fs::remove_file(&path).unwrap();

    let other_name = dir.path().join("still-here.sock");
    let server = ardia_app::ipc::socket::ControlServer::start(path.clone(), &h.app).unwrap();
    std::fs::hard_link(&path, &other_name).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(std::os::unix::net::UnixStream::connect(&other_name).is_ok());
    drop(server);
    assert!(std::os::unix::net::UnixStream::connect(&other_name).is_err());
}

#[test]
fn private_windows_profiles_popups_and_isolation() {
    let (h, _, engine_tab) = private_harness();
    let private_profile = h.engine.tab_info(engine_tab).unwrap().profile.unwrap();
    let popup_window = h
        .engine
        .simulate_new_browser(Some(private_profile), NewBrowserKind::Popup)
        .unwrap();
    h.pump();
    h.engine
        .open_tab(
            popup_window,
            ardia_engine::OpenTab {
                url: "https://secret.example/".into(),
                profile: private_profile,
                foreground: true,
                container: None,
            },
        )
        .unwrap();
    h.pump();
    let state = h.state();
    let tab = state
        .tabs
        .values()
        .find(|t| t.url == "https://secret.example/")
        .unwrap();
    assert!(tab.is_incognito());
    assert_eq!(
        state.window(tab.window_id.as_str()).unwrap().kind,
        WindowKind::Incognito
    );
    assert!(
        !h.app
            .answer_control("list_tabs", &Value::Null)
            .unwrap()
            .to_string()
            .contains("secret.example")
    );
    assert!(
        state
            .history_of(&ProfileId::default_profile())
            .is_none_or(|hist| !format!("{hist:?}").contains("secret.example"))
    );

    let (h, first, _) = private_harness();
    h.app.run_command("newIncognitoWindow", None).unwrap();
    h.pump();
    let windows = h.windows(WindowKind::Incognito);
    assert_eq!(windows.len(), 2);
    for w in &windows {
        h.live(&h.active(w));
    }
    assert!(windows.contains(&first));
    assert_eq!((0..4).map(|_| h.app.pump().rounds).sum::<usize>(), 0);

    let (h, private, et) = private_harness();
    let private_profile = h.engine.tab_info(et).unwrap().profile.unwrap();
    let regular = h.window();
    let regular_ew = h.app.engine_window(&regular).unwrap();
    let stray = h
        .engine
        .open_tab(
            regular_ew,
            ardia_engine::OpenTab {
                url: "https://stray.example/".into(),
                profile: private_profile,
                foreground: false,
                container: None,
            },
        )
        .unwrap();
    h.pump();
    let state = h.state();
    assert!(
        state
            .window(regular.as_str())
            .unwrap()
            .tab_ids
            .iter()
            .all(|id| {
                state
                    .tab(id.as_str())
                    .is_some_and(|t| t.url != "https://stray.example/")
            })
    );
    let sheltered = state
        .tabs
        .values()
        .find(|t| t.url == "https://stray.example/")
        .unwrap();
    assert!(sheltered.is_incognito() && sheltered.window_id != private);
    assert_eq!(
        state.window(sheltered.window_id.as_str()).unwrap().kind,
        WindowKind::Incognito
    );
    assert_eq!(h.app.engine_tab(&sheltered.id), Some(stray));
    let home = h.app.engine_window(&sheltered.window_id).unwrap();
    assert!(h.engine.window_tabs(home).contains(&stray));
    assert!(!h.engine.window_tabs(regular_ew).contains(&stray));
    assert_eq!((0..4).map(|_| h.app.pump().rounds).sum::<usize>(), 0);

    let h = Harness::new();
    let window = h.window();
    let work = h.create_profile("Work");
    h.switch_profile(&window, &work);
    assert_eq!(h.state().last_active_profile(), work);
    let default = h.app.engine_profile(&ProfileId::default_profile()).unwrap();
    let private = futures::executor::block_on(h.engine.off_the_record_profile(default)).unwrap();
    h.engine
        .simulate_new_browser(Some(private), NewBrowserKind::Normal)
        .unwrap();
    h.pump();
    let state = h.state();
    let adopted = state
        .windows
        .values()
        .find(|w| w.kind == WindowKind::Incognito)
        .unwrap();
    assert_eq!(
        adopted.profile_id.incognito_original(),
        ProfileId::default_profile()
    );
    assert_eq!(h.app.engine_profile(&adopted.profile_id), Some(private));

    let h = Harness::new();
    let work = h.create_profile("Work");
    let folder = h.state().engine_profile(&work);
    let work_engine = futures::executor::block_on(h.engine.load_profile(&folder)).unwrap();
    assert_eq!(h.app.engine_profile(&work), None);
    let private =
        futures::executor::block_on(h.engine.off_the_record_profile(work_engine)).unwrap();
    h.engine
        .simulate_new_browser(Some(private), NewBrowserKind::Normal)
        .unwrap();
    h.pump();
    let state = h.state();
    let adopted = state
        .windows
        .values()
        .find(|w| w.kind == WindowKind::Incognito)
        .unwrap();
    assert_eq!(adopted.profile_id.incognito_original(), work);
    assert_eq!(h.app.engine_profile(&adopted.profile_id), Some(private));

    let (h, default_window, et) = private_harness();
    let default_private = h.engine.tab_info(et).unwrap().profile.unwrap();
    let stranger = futures::executor::block_on(h.engine.load_profile("Stranger")).unwrap();
    let stranger_private =
        futures::executor::block_on(h.engine.off_the_record_profile(stranger)).unwrap();
    h.engine
        .simulate_new_browser(Some(stranger_private), NewBrowserKind::Normal)
        .unwrap();
    h.pump();
    let state = h.state();
    let stranger_window = state
        .windows
        .values()
        .find(|w| w.kind == WindowKind::Incognito && w.id != default_window)
        .unwrap()
        .id
        .clone();
    assert_eq!(
        h.app
            .engine_profile(&state.window(stranger_window.as_str()).unwrap().profile_id),
        Some(stranger_private)
    );
    assert_eq!(h.app.window_for_new_tabs(Some(stranger_private)), None);
    assert_eq!(state.focus_order.first(), Some(&stranger_window));
    assert_eq!(
        h.app.window_for_new_tabs(Some(default_private)),
        h.app.engine_window(&default_window)
    );
    h.engine
        .open_tab(
            h.app.engine_window(&stranger_window).unwrap(),
            ardia_engine::OpenTab {
                url: "https://mixed.example/".into(),
                profile: default_private,
                foreground: false,
                container: None,
            },
        )
        .unwrap();
    h.pump();
    let state = h.state();
    let mixed = state
        .tabs
        .values()
        .find(|t| t.url == "https://mixed.example/")
        .unwrap();
    assert_ne!(mixed.window_id, stranger_window);
    assert_eq!(
        h.app
            .engine_profile(&state.window(mixed.window_id.as_str()).unwrap().profile_id),
        Some(default_private)
    );
}

#[test]
fn hosted_windows_and_download_confirmation_questions() {
    let (engine, app) = hosted(false);
    let ew = app.engine_window(&app.focused_window().unwrap()).unwrap();
    engine.emit(EngineEvent::ConfirmCloseWithDownloads {
        window: ew,
        count: 1,
        request: 12,
    });
    engine
        .events()
        .settle_prompt(&ardia_engine::PromptKey::CloseWithDownloads(12));
    app.pump();
    assert!(app.take_effects().iter().any(|e| matches!(
        e,
        ShellEffect::ConfirmCloseWithDownloads { request: 12, .. }
    )));

    let (engine, app) = hosted(false);
    let window = app.focused_window().unwrap();
    let ew = app.engine_window(&window).unwrap();
    app.request_quit();
    app.take_effects();
    engine.emit(EngineEvent::ConfirmCloseWithDownloads {
        window: ew,
        count: 2,
        request: 41,
    });
    app.pump();
    let answered = || {
        engine.calls().into_iter().find_map(|c| match c {
            MockCall::Global(GlobalCommand::ResolveCloseWithDownloads {
                request: 41,
                close_anyway,
            }) => Some(close_anyway),
            _ => None,
        })
    };
    assert_eq!(answered(), None);
    assert!(
        app.take_effects()
            .contains(&ShellEffect::ConfirmCloseWithDownloads {
                window: Some(window),
                request: 41,
                count: 2,
                quitting: true,
            })
    );
    assert_eq!(app.held_prompts().len(), 1);
    app.answer_close_with_downloads(41, false);
    assert_eq!(answered(), Some(false));
    assert!(app.held_prompts().is_empty());

    let (engine, app) = hosted(false);
    let ew = app.engine_window(&app.focused_window().unwrap()).unwrap();
    let asked = |req: u64| {
        app.take_effects()
            .iter()
            .filter(|e| matches!(e, ShellEffect::ConfirmCloseWithDownloads { request, .. } if *request == req))
            .count()
    };
    let confirm = |request: u64, count: i32| {
        engine.emit(EngineEvent::ConfirmCloseWithDownloads {
            window: ew,
            count,
            request,
        });
    };
    confirm(9, 1);
    app.pump();
    assert_eq!(asked(9), 1);
    confirm(9, 2);
    app.pump();
    assert_eq!(asked(9), 0);
    engine.emit(EngineEvent::EventsDropped {
        count: 1,
        resync: true,
    });
    app.pump();
    assert_eq!(asked(9), 0);
    engine.refuse_download_answers(true);
    app.answer_close_with_downloads(9, true);
    app.pump();
    assert_eq!((asked(9), app.held_prompts().len()), (1, 1));
    engine.refuse_download_answers(false);
    confirm(9, 3);
    app.answer_close_with_downloads(9, true);
    app.pump();
    assert_eq!((asked(9), app.held_prompts().len()), (0, 0));
    confirm(10, 1);
    app.pump();
    assert_eq!(asked(10), 1);
    engine.refuse_download_answers(true);
    app.answer_downloads_question(10, false, false);
    app.pump();
    assert_eq!(asked(10), 0);

    let (engine, app) = hosted(true);
    let window = app.focused_window().unwrap();
    let ew = app.engine_window(&window).unwrap();
    assert_eq!(
        app.present_window(&window),
        ardia_app::Presentation::ShowInactive
    );
    assert!(
        engine
            .calls()
            .contains(&MockCall::Window(ew, WindowCommand::ShowInactive))
    );
    assert!(engine.window_info(ew).unwrap().visible);
    engine.emit(EngineEvent::ConfirmCloseWithDownloads {
        window: ew,
        count: 1,
        request: 7,
    });
    app.pump();
    assert!(engine.calls().contains(&MockCall::Global(
        GlobalCommand::ResolveCloseWithDownloads {
            request: 7,
            close_anyway: true,
        }
    )));
    assert!(
        !app.take_effects()
            .iter()
            .any(|e| matches!(e, ShellEffect::ConfirmCloseWithDownloads { .. }))
    );

    let (engine, app) = hosted(false);
    let first = app.focused_window().unwrap();
    assert_eq!(
        app.present_window(&first),
        ardia_app::Presentation::Activate
    );
    app.run_command("newWindow", None).unwrap();
    app.pump();
    let second = app.focused_window().unwrap();
    assert_ne!(second, first);
    assert_eq!(
        app.present_window(&second),
        ardia_app::Presentation::Activate
    );
    assert_eq!(
        app.present_window(&first),
        ardia_app::Presentation::ShowInactive
    );
    assert!(
        engine
            .window_info(app.engine_window(&first).unwrap())
            .unwrap()
            .visible
    );

    let h = Harness::new();
    downloading(&h);
    h.effects();
    h.app.request_quit();
    assert!(h.effects().contains(&ShellEffect::Quit));

    let h = Harness::new();
    downloading(&h);
    let window = h.window();
    h.app.dispatch(Action::CloseWindow { window });
    h.pump();
    assert!(h.windows(WindowKind::Main).is_empty());
    h.effects();
    h.app.request_quit();
    let effects = h.effects();
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, ShellEffect::ConfirmQuitWithDownloads { count: 1, .. }))
    );
    assert!(!effects.contains(&ShellEffect::Quit) && !h.app.is_shutting_down());
    h.app.quit_now();
    assert!(h.effects().contains(&ShellEffect::Quit) && h.app.is_shutting_down());

    let h = Harness::new();
    h.app.request_quit();
    h.engine.emit(EngineEvent::QuitCancelled);
    h.pump();
    assert!(!ardia_app::updater::retries_stopped());
}

fn windows_with_targets(h: &Harness) -> Value {
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.read_windows(&json!({}), move |answer| {
        let _ = tx.send(answer);
    });
    h.pump();
    rx.try_recv().unwrap().unwrap()
}

fn listed_tab(windows: &Value, tab: &TabId) -> Value {
    windows
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|w| w["tabs"].as_array().unwrap().iter())
        .find(|t| t["id"] == json!(tab.as_str()))
        .cloned()
        .unwrap()
}

#[test]
fn control_api_privacy_windows_targets_holds_splits_and_downloads() {
    let h = Harness::new();
    assert_eq!(
        h.app
            .answer_control("open_url", &json!({"url": "https://"}))
            .unwrap_err()
            .code,
        "bad_request"
    );

    let (h, private, _) = private_harness();
    let regular = h.window();
    assert_eq!(h.state().focus_order.first(), Some(&private));
    assert_eq!(
        h.app
            .answer_control("eval_command", &json!({"command": "copyUrlAsMarkdown"}))
            .unwrap_err()
            .code,
        "refused"
    );
    assert!(
        !h.effects()
            .iter()
            .any(|e| matches!(e, ShellEffect::Copy(_)))
    );
    assert_eq!(
        h.app.answer_control("status", &Value::Null).unwrap()["focusedWindow"],
        json!(regular.as_str())
    );
    assert_eq!(
        h.app
            .answer_control("new_tab", &json!({"url": "https://regular.example/"}))
            .unwrap()["window"],
        json!(regular.as_str())
    );
    assert!(
        h.app
            .answer_control("eval_command", &json!({"command": "newWindow"}))
            .is_ok()
    );
    assert_eq!(
        h.app
            .answer_control(
                "new_tab",
                &json!({"window": private.as_str(), "url": "https://sneak.example/"}),
            )
            .unwrap_err()
            .code,
        "refused"
    );
    assert!(!h.has_tab("https://sneak.example/"));

    let h = Harness::new();
    let window = h.window();
    let tab = h.open(&window, "https://listed.example/");
    h.app.run_command("newIncognitoWindow", None).unwrap();
    h.pump();
    let listed = h.app.answer_control("windows", &json!({})).unwrap();
    let rows = listed.as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (&rows[0]["id"], &rows[0]["kind"]),
        (&json!(window.as_str()), &json!("normal"))
    );
    let ltab = rows[0]["tabs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == json!(tab.as_str()))
        .unwrap();
    for key in ["url", "title", "profile", "active", "pinned", "group"] {
        assert!(ltab.get(key).is_some(), "{key}");
    }
    let refused = h
        .app
        .answer_control("windows", &json!({ "extra": 1 }))
        .unwrap_err();
    assert_eq!(
        (refused.code, refused.message.as_str()),
        ("bad_request", "windows: This method takes no extra.")
    );

    let closed_tab = h.open(&window, "https://closed.example/");
    h.close_tabs(vec![closed_tab], false);
    let entry = h.state().closed.tabs.last().unwrap().id.clone();
    let restored = h
        .app
        .answer_control("closed.restore", &json!({ "id": entry.as_str() }))
        .unwrap();
    let opened = restored["tabs"].as_array().unwrap();
    assert_eq!(opened.len(), 1);
    assert_eq!(
        h.state().tab(opened[0].as_str().unwrap()).unwrap().url,
        "https://closed.example/"
    );
    let gone = h
        .app
        .answer_control("closed.restore", &json!({ "id": entry.as_str() }))
        .unwrap_err();
    assert_eq!(gone.code, "no_window");
    assert_eq!(
        gone.message,
        format!("There's no closed tab, window or group {}.", entry.as_str())
    );
    assert_eq!(
        h.app
            .answer_control("closed.restore", &json!({}))
            .unwrap_err()
            .message,
        "closed.restore: Id is required."
    );

    let h = Harness::new();
    let window = h.window();
    let first = h.open(&window, "https://first.example/");
    let second = h.open(&window, "https://second.example/");
    h.patch_settings(SettingsPatch::new().set("cliControl", true));
    h.app.run_command("newIncognitoWindow", None).unwrap();
    h.pump();
    let private_tab = h.active(&h.windows(WindowKind::Incognito)[0]);
    for (params, code) in [
        (json!({ "command": "print" }), "refused"),
        (json!({ "command": "teleport" }), "unknown_command"),
        (
            json!({ "command": "reload", "tab": private_tab.as_str() }),
            "no_window",
        ),
        (
            json!({ "command": "newWindow", "tab": first.as_str() }),
            "bad_request",
        ),
    ] {
        assert_eq!(h.app.answer_control("run", &params).unwrap_err().code, code);
    }
    let before = h.calls().len();
    h.app
        .answer_control(
            "run",
            &json!({ "command": "reload", "tab": first.as_str() }),
        )
        .unwrap();
    h.pump();
    let reloads: Vec<EngineTabId> = h.calls()[before..]
        .iter()
        .filter_map(|c| match c {
            MockCall::Tab(t, TabCommand::Reload) => Some(*t),
            _ => None,
        })
        .collect();
    assert_eq!(reloads, vec![h.live(&first)]);
    assert!(!reloads.contains(&h.live(&second)) && !reloads.contains(&h.live(&private_tab)));
    let before = h.calls().len();
    h.app
        .answer_control("run", &json!({ "command": "reload" }))
        .unwrap();
    h.pump();
    assert!(
        !h.calls()[before..].iter().any(
            |c| matches!(c, MockCall::Tab(t, TabCommand::Reload) if *t == h.live(&private_tab))
        )
    );

    let h = Harness::new();
    let window = h.window();
    let tab = h.open(&window, "https://targets.example/");
    let live = h.live(&tab);
    let row = listed_tab(&windows_with_targets(&h), &tab);
    let keys: Vec<&str> = row
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        &keys[keys.len() - 3..],
        ["group", "targetId", "pageGeneration"]
    );
    assert_eq!(row["targetId"], json!(format!("TARGET-{}-0", live.get())));
    assert_eq!(row["pageGeneration"], 1);
    assert_eq!(
        listed_tab(&windows_with_targets(&h), &tab)["pageGeneration"],
        1
    );
    h.engine.replace_target(live);
    let swapped = listed_tab(&windows_with_targets(&h), &tab);
    assert_eq!(
        swapped["targetId"],
        json!(format!("TARGET-{}-1", live.get()))
    );
    assert_eq!(swapped["pageGeneration"], 2);
    h.engine.set_awaiting_first_document(live, true);
    let waiting = listed_tab(&windows_with_targets(&h), &tab);
    assert_eq!(
        (&waiting["targetId"], &waiting["pageGeneration"]),
        (&Value::Null, &json!(2))
    );
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.read_windows(&json!({ "extra": 1 }), move |a| {
        let _ = tx.send(a);
    });
    assert_eq!(rx.try_recv().unwrap().unwrap_err().code, "bad_request");

    let held = h
        .app
        .answer_control(
            "tabs.hold",
            &json!({ "session": "w49b-live", "tabs": [tab.as_str(), "nope"], "seconds": 30, "live": true }),
        )
        .unwrap();
    assert_eq!(
        (
            &held["held"],
            &held["gone"],
            &held["live"],
            &held["engineKeeps"]
        ),
        (
            &json!([tab.as_str()]),
            &json!(["nope"]),
            &json!(true),
            &json!(true)
        )
    );
    let pushed = h
        .engine
        .cli_holds()
        .into_iter()
        .find(|x| x.tab == live)
        .unwrap();
    assert!(pushed.live && pushed.until > 1_000.0);
    assert_eq!(
        h.app
            .answer_control("tabs.release", &json!({ "session": "w49b-live" }))
            .unwrap()["released"],
        json!([tab.as_str()])
    );
    assert!(h.engine.cli_holds().iter().all(|x| x.tab != live));
    let plain = h
        .app
        .answer_control(
            "tabs.hold",
            &json!({ "session": "w49b-plain", "tabs": [tab.as_str()] }),
        )
        .unwrap();
    assert!(plain.get("live").is_none() && plain["engineKeeps"] == true);
    assert!(
        h.engine
            .cli_holds()
            .iter()
            .any(|x| x.tab == live && !x.live)
    );
    h.app
        .answer_control("tabs.release", &json!({ "session": "w49b-plain" }))
        .unwrap();

    let anchor = h.open(&window, "https://anchor.example/");
    let held_tab = h.open(&window, "https://held.example/");
    h.app
        .dispatch_action(Action::DropIntoSplit {
            tab: held_tab.clone(),
            anchor: anchor.clone(),
            side: ardia_state::splits::SplitSide::Right,
        })
        .unwrap();
    h.pump();
    let split = h.state().split_of(anchor.as_str()).unwrap().id.to_string();
    for method in ["list_tabs", "tabs.list"] {
        let rows: Vec<Value> = h
            .app
            .answer_control(method, &Value::Null)
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["id"] == json!(anchor.as_str()) || r["id"] == json!(held_tab.as_str()))
            .map(|r| r["split"].clone())
            .collect();
        assert_eq!(rows, vec![json!(split), json!(split)], "{method}");
    }
    let tree = h.app.answer_control("workspace", &json!({})).unwrap();
    let mut nodes = Vec::new();
    let mut stack = vec![&tree];
    while let Some(node) = stack.pop() {
        match node {
            Value::Object(map) => {
                if map.get("type") == Some(&json!("tab"))
                    && (map["id"] == json!(anchor.as_str())
                        || map["id"] == json!(held_tab.as_str()))
                {
                    nodes.push(map["split"].clone());
                }
                stack.extend(map.values());
            }
            Value::Array(items) => stack.extend(items),
            _ => {}
        }
    }
    assert_eq!(nodes, vec![json!(split), json!(split)]);

    let h = Harness::new();
    let window = h.window();
    let default = h
        .state()
        .window(window.as_str())
        .unwrap()
        .profile_id
        .clone();
    let shared = h.create_profile("Shared");
    h.share_profile(&shared, &default);
    let work = h.create_profile("Work");
    let work_key = h.state().engine_profile(&work);
    for doc in [
        json!({"id": "dl-raw-1", "url": "https://dl.example/archive.zip", "filename": "archive.zip",
               "path": "/tmp/archive.zip", "state": "downloading", "received": 100, "total": 200,
               "profile": "/Users/me/Library/Application Support/com.ardia.browser/Chromium/Default"}),
        json!({"id": "dl-restored-work", "url": "https://dl.example/report.pdf", "filename": "report.pdf",
               "path": "/tmp/report.pdf", "state": "finished", "received": 100, "total": 100,
               "profile": format!("Profile {work_key}")}),
        json!({"id": "dl-default-none", "url": "https://dl.example/readme.txt", "filename": "readme.txt",
               "path": "/tmp/readme.txt", "state": "finished", "received": 10, "total": 10}),
    ] {
        let dl: ardia_state::downloads::Download = serde_json::from_value(doc).unwrap();
        h.app
            .dispatch_action(Action::UpsertDownload {
                download: Box::new(dl),
            })
            .unwrap();
    }
    let shared_items = h
        .app
        .answer_control("downloads.list", &json!({ "profile": shared.as_str() }))
        .unwrap()["items"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(shared_items.len(), 2);
    assert!(shared_items.iter().all(|item| item["profile"] == json!("")));
    assert!(
        shared_items
            .iter()
            .any(|item| item["id"] == json!("dl-raw-1"))
    );
    assert!(
        shared_items
            .iter()
            .any(|item| item["id"] == json!("dl-default-none"))
    );
    let work_items = h
        .app
        .answer_control("downloads.list", &json!({ "profile": work.as_str() }))
        .unwrap()["items"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(
        (
            work_items.len(),
            &work_items[0]["id"],
            &work_items[0]["profile"]
        ),
        (1, &json!("dl-restored-work"), &json!(work_key))
    );
}

#[test]
fn popups_window_focus_and_extension_install_prompts() {
    let popup_from = |h: &Harness, refuse: bool| {
        h.engine.refuse_popup_windows(refuse);
        let main = h.window();
        let opener = h.open(&main, "https://opener.example/");
        let ew = h.app.engine_window(&main).unwrap();
        let eo = h.live(&opener);
        let popup = h.engine.simulate_link_tab(ew, eo, "popup").unwrap();
        h.pump();
        let _ = h.engine.tab_command(
            popup,
            TabCommand::LoadUrl {
                url: "https://popup.example/sign-in".into(),
                user_initiated: false,
            },
        );
        h.pump();
        (main, opener, eo, popup)
    };
    let listed = |h: &Harness, et: EngineTabId| {
        h.state()
            .tabs
            .keys()
            .any(|t| h.app.engine_tab(t) == Some(et))
    };
    let popup_asks = |h: &Harness, popup: EngineTabId| {
        h.calls()
            .into_iter()
            .filter_map(|c| match c {
                MockCall::TabAction(t, a)
                    if t == popup && matches!(a, TabAction::OpenPopupWindow { .. }) =>
                {
                    Some(a)
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };

    let h = Harness::new();
    let tabs_before = h.state().tabs.len() + 1;
    let (main, opener, eo, popup) = popup_from(&h, false);
    assert_eq!(
        popup_asks(&h, popup),
        vec![TabAction::OpenPopupWindow {
            home: h.app.engine_window(&main).unwrap(),
            opener: Some(eo),
        }]
    );
    assert!(!listed(&h, popup) && h.state().tabs.len() == tabs_before && h.active(&main) == opener);

    let h = Harness::new();
    h.patch_settings(SettingsPatch::new().set("popupsOpenAsTabs", true));
    let (_, _, _, popup) = popup_from(&h, false);
    assert!(popup_asks(&h, popup).is_empty() && listed(&h, popup));

    let h = Harness::new();
    let (_, _, _, popup) = popup_from(&h, true);
    assert_eq!(popup_asks(&h, popup).len(), 1);
    assert!(listed(&h, popup));

    let h = Harness::new();
    let main = h.window();
    h.open(&main, "https://opener.example/");
    let ew = h.app.engine_window(&main).unwrap();
    let focus_count = |h: &Harness, w: &WindowId| {
        h.effects()
            .into_iter()
            .filter(|e| matches!(e, ShellEffect::FocusWindow { window } if window == w))
            .count()
    };
    let _ = h.effects();
    h.engine.emit(EngineEvent::ShowRequested {
        window: ew,
        active: true,
    });
    h.pump();
    assert_eq!(focus_count(&h, &main), 0);
    let made = h
        .engine
        .simulate_new_browser(None, NewBrowserKind::Normal)
        .unwrap();
    h.pump();
    let made_win = h
        .state()
        .window_order
        .iter()
        .find(|id| h.app.engine_window(id) == Some(made))
        .cloned()
        .unwrap();
    let _ = h.effects();
    for expected in [1, 0] {
        h.engine.emit(EngineEvent::ShowRequested {
            window: made,
            active: true,
        });
        h.pump();
        assert_eq!(focus_count(&h, &made_win), expected);
    }

    let ublock = "cjpalhdlnbpafiamejdnhcphjbkeiagm";
    let store_url = format!("https://chromewebstore.google.com/detail/ublock/{ublock}");
    let h = Harness::new();
    let window = h.window();
    let tab = h.open(&window, &store_url);
    let et = h.live(&tab);
    let other = h.open_window(WindowKind::Main, Some("https://other.example/"));
    assert_eq!(h.state().focus_order.first(), Some(&other));
    h.emit_install_prompt(
        Some(et),
        "install1",
        ublock,
        "uBlock Origin",
        "1.0.0",
        vec!["Read and change all your data".into()],
    );
    let (app, qw, ow) = (Arc::clone(&h.app), window.clone(), other.clone());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send((app.extension_install(&qw), app.extension_install(&ow)));
    });
    let (mine, theirs) = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("no deadlock");
    let view = mine.unwrap();
    assert_eq!(
        (
            view.request_id.as_str(),
            view.name.as_str(),
            view.kind.as_str()
        ),
        ("install1", "uBlock Origin", "install")
    );
    assert_eq!(view.permissions, vec!["Read and change all your data"]);
    assert!(theirs.is_none());
    h.app
        .extension_command(ardia_ui::host::ExtensionCommand::ResolveInstall {
            request_id: "install1".into(),
            accepted: true,
        });
    assert!(h.app.extension_install(&window).is_none() && h.has_resolved_install("install1", true));

    h.app
        .dispatch_action(Action::FocusWindow {
            window: other.clone(),
        })
        .unwrap();
    h.pump();
    h.emit_install_prompt(
        None,
        "install2",
        "abcdefghijklmnopabcdefghijklmnop",
        "Dropped Extension",
        "2.0.0",
        vec![],
    );
    let view = h.app.extension_install(&other).unwrap();
    assert_eq!(
        (view.request_id.as_str(), view.name.as_str()),
        ("install2", "Dropped Extension")
    );
    assert!(h.app.extension_install(&window).is_none());
    h.app
        .extension_command(ardia_ui::host::ExtensionCommand::ResolveInstall {
            request_id: "install2".into(),
            accepted: false,
        });
    assert!(h.app.extension_install(&other).is_none());

    h.emit_install_prompt(
        None,
        "install-otr",
        "abcdefghijklmnopabcdefghijklmnop",
        "Private Window Extension",
        "2.0.0",
        vec![],
    );
    assert_eq!(
        h.app.extension_install(&other).map(|view| view.request_id),
        Some("install-otr".into())
    );
    h.engine.emit(EngineEvent::ExtensionInstallDismissed {
        request_id: "install-otr".into(),
    });
    h.pump();
    assert!(h.app.extension_install(&other).is_none());

    for (req, close_kind) in [
        ("install3", "tab"),
        ("install4", "window"),
        ("install5", "late"),
    ] {
        let h = Harness::new();
        let window = h.window();
        let ew = h.app.engine_window(&window).unwrap();
        let tab = h.open(&window, &store_url);
        let et = h.live(&tab);
        let other = h.open_window(WindowKind::Main, Some("https://other.example/"));
        assert_eq!(h.state().focus_order.first(), Some(&other));
        if close_kind == "late" {
            h.engine.emit(EngineEvent::TabWillClose { tab: et });
            h.pump();
            h.emit_install_prompt(Some(et), req, ublock, "uBlock Origin", "1.0.0", vec![]);
        } else {
            h.emit_install_prompt(Some(et), req, ublock, "uBlock Origin", "1.0.0", vec![]);
            assert!(
                h.app.extension_install(&window).is_some()
                    && h.app.extension_install(&other).is_none()
            );
            if close_kind == "tab" {
                h.engine.emit(EngineEvent::TabWillClose { tab: et });
            } else {
                h.engine.emit(EngineEvent::WindowClosed { window: ew });
            }
            h.pump();
        }
        assert!(h.app.extension_install(&window).is_none());
        assert!(h.app.extension_install(&other).is_none());
        assert!(h.has_resolved_install(req, false), "{req}");
    }
}

#[test]
fn resync_emits_extensions_signal_only_when_dropping_held_install_prompt() {
    let h = Harness::new();
    let window = h.window();
    let hits = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&hits);
    let _sub = h.app.host_signal().expect("host signal").subscribe(
        ardia_ui::host_data::HostTopics::EXTENSIONS,
        move |_| {
            seen.fetch_add(1, Ordering::SeqCst);
        },
    );

    h.engine.emit(EngineEvent::EventsDropped {
        count: 40,
        resync: true,
    });
    h.pump();
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    h.emit_install_prompt(
        None,
        "install-resync-tabless",
        "abcdefghijklmnopabcdefghijklmnop",
        "Private Window Extension",
        "2.0.0",
        vec![],
    );
    assert_eq!(
        h.app.extension_install(&window).map(|view| view.request_id),
        Some("install-resync-tabless".into())
    );
    hits.store(0, Ordering::SeqCst);

    h.engine.emit(EngineEvent::EventsDropped {
        count: 40,
        resync: true,
    });
    h.pump();
    assert_eq!(
        h.app.extension_install(&window).map(|view| view.request_id),
        Some("install-resync-tabless".into())
    );
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    hits.store(0, Ordering::SeqCst);

    h.engine.emit(EngineEvent::EventsDropped {
        count: 40,
        resync: true,
    });
    h.engine.emit(EngineEvent::ExtensionInstallDismissed {
        request_id: "install-resync-tabless".into(),
    });
    h.pump();
    assert!(h.app.extension_install(&window).is_none());
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    h.engine.emit(EngineEvent::EventsDropped {
        count: 40,
        resync: true,
    });
    h.pump();
    assert_eq!(hits.load(Ordering::SeqCst), 1);
}

#[test]
fn pinned_tab_closing_and_cold_top_app_window_survival() {
    let h = Harness::new();
    let window = h.window();
    let tab = h.open(&window, "https://pin.example/home");
    h.app.run_command("togglePin", None).unwrap();
    h.pump();
    assert!(h.state().tab(tab.as_str()).unwrap().is_pinned());
    h.app.send(HostCommand::Navigate(
        window,
        tab.clone(),
        "https://pin.example/away".into(),
    ));
    h.pump();
    let old_page = h.live(&tab);
    assert_eq!(
        h.engine.tab_info(old_page).unwrap().url,
        "https://pin.example/away"
    );
    h.close_tabs(vec![tab.clone()], false);
    assert_eq!(
        h.state().tab(tab.as_str()).unwrap().url,
        "https://pin.example/home"
    );
    assert!(h.app.engine_tab(&tab).is_none() && !h.engine.live_tabs().contains(&old_page));
    h.activate(&tab);
    let fresh = h.live(&tab);
    assert_ne!(fresh, old_page);
    assert_eq!(
        h.engine.tab_info(fresh).unwrap().url,
        "https://pin.example/home"
    );

    for via_script in [false, true] {
        let h = Harness::new();
        let window = h.window();
        let blank = h.active(&window);
        let yt = h.open(&window, "https://www.youtube.com/watch?v=1");
        let other = h.open(&window, "https://other.example/");
        h.close_tabs(vec![blank], false);
        h.pin(&yt, TabPin::Row);
        h.activate(&yt);
        let et = h.live(&yt);
        h.app.dispatch(Action::UpdatePage {
            tab: yt.clone(),
            update: PageUpdate {
                audible: Some(true),
                ..Default::default()
            },
        });
        h.pump();
        if via_script {
            futures::executor::block_on(ardia_app::scripting::run(
                &h.app,
                ardia_app::scripting::ScriptRequest::CloseTab {
                    tab: yt.to_string(),
                },
            ))
            .unwrap();
        } else {
            h.app.run_command("closeTab", None).unwrap();
        }
        h.pump();
        assert_eq!(h.state().tabs[&yt].page.kind, PageKind::Asleep);
        assert!(h.app.engine_tab(&yt).is_none() && !h.engine.live_tabs().contains(&et));
        assert_eq!(h.active(&window), other);
    }

    let h = Harness::new();
    let window = h.window();
    let blank = h.active(&window);
    let tab = h.open(&window, "https://discarded.example/");
    let other = h.open(&window, "https://other.example/");
    h.close_tabs(vec![blank], false);
    let et = h.live(&tab);
    h.activate(&other);
    h.app.dispatch(Action::SleepTabs {
        tabs: vec![tab.clone()],
    });
    h.pin(&tab, TabPin::Row);
    assert!(
        h.state().tabs[&tab].page.kind == PageKind::Asleep && h.state().tabs[&tab].live.discarded
    );
    assert_eq!(h.app.engine_tab(&tab), Some(et));
    h.close_tabs(vec![tab.clone()], false);
    assert!(h.state().tabs[&tab].is_unloaded() && h.app.engine_tab(&tab).is_none());
    assert!(!h.engine.live_tabs().contains(&et) && h.active(&window) == other);

    let setup = Harness::new();
    let window = setup.window();
    let default = setup
        .state()
        .window(window.as_str())
        .unwrap()
        .profile_id
        .clone();
    let work = setup.create_profile("Work");
    setup.switch_profile(&window, &work);
    let work_tab = setup.open(&window, "https://work.example/");
    setup.switch_profile(&window, &default);
    let blank = setup.active(&window);
    let app = setup.open(&window, "https://app.example/");
    let page = setup.open(&window, "https://page.example/");
    setup.pin(&app, TabPin::TILE);
    setup.close_tabs(vec![blank], false);
    setup.close_tabs(vec![app.clone()], false);
    setup.patch_settings(SettingsPatch::new().set("warnBeforeClosingLastTab", true));
    setup.activate(&page);
    let doc = setup
        .state()
        .to_session_value()
        .as_object()
        .unwrap()
        .clone();
    let (session, _) =
        ardia_state::persistence::session::session_from_doc(doc, LoadOptions::default());
    let reloaded = Arc::new(BrowserStore::in_memory(
        BrowserState::from_session(session, 1_795_000_001_000),
        IdGen::with_launch("reloaded"),
    ));
    let h = Harness::build(reloaded, |_| {});
    assert!(h.state().tabs[&app].is_unloaded());
    let state = h.state();
    assert!(ardia_app::close_warnings::leaves_empty_window(
        &state, &page
    ));
    let close_page = Action::CloseTabs {
        tabs: vec![page],
        last_closes_window: false,
    };
    let (next, _) = state
        .reduce(
            close_page.clone(),
            ardia_state::store::now_ms(),
            h.app.store().ids(),
        )
        .unwrap();
    assert!(next.window(window.as_str()).is_some());
    assert!(ardia_app::close_warnings::warning_for(&state, &next, &close_page).is_none());
    h.app.dispatch(close_page);
    h.pump();
    let after_page = h.state();
    let new_tab = h.active(&window);
    assert!(after_page.is_empty_card_tab(&after_page.tabs[&new_tab]));
    assert!(!ardia_app::close_warnings::leaves_empty_window(
        &after_page,
        &new_tab
    ));
    let close_new_tab = Action::CloseTabs {
        tabs: vec![new_tab],
        last_closes_window: true,
    };
    let (after_close, _) = after_page
        .reduce(
            close_new_tab.clone(),
            ardia_state::store::now_ms(),
            h.app.store().ids(),
        )
        .unwrap();
    assert_eq!(
        after_close.window(window.as_str()).unwrap().profile_id,
        work
    );
    assert!(after_close.tabs.contains_key(&work_tab));
    assert_eq!(
        after_close
            .active_tab(window.as_str())
            .map(|t| t.id.clone()),
        Some(work_tab)
    );
    assert!(
        ardia_app::close_warnings::warning_for(&after_page, &after_close, &close_new_tab).is_none()
    );
    h.app.dispatch(close_new_tab);
    h.pump();
    assert_eq!(h.state().window(window.as_str()).unwrap().profile_id, work);
    assert!(h.app.command_enabled("reopenClosedTab", None));
    h.app.run_command("reopenClosedTab", None).unwrap();
    h.pump();
    let reopened = h.state();
    assert_ne!(reopened.window(window.as_str()).unwrap().profile_id, work);
    assert_eq!(
        reopened.active_tab(window.as_str()).map(|t| t.url.as_str()),
        Some("https://page.example/")
    );
}

#[test]
fn shared_spaces_top_apps_rebind_deletion_and_recovery() {
    let h = Harness::new();
    let window = h.window();
    let default = h
        .state()
        .window(window.as_str())
        .unwrap()
        .profile_id
        .clone();
    let work = h.create_profile("Work");
    let separate = h.create_profile("Separate");
    h.share_profile(&work, &default);
    h.enable_top_apps(&[&default, &work]);
    let video = h.open(&window, "https://video.example/watch?v=1");
    h.pin(&video, TabPin::TILE);
    let et = h.live(&video);
    h.switch_profile(&window, &work);
    let work_mirror = h
        .state()
        .tabs
        .values()
        .find(|t| t.profile_id == work && t.pin.as_ref().is_some_and(|p| p.is_tile()))
        .unwrap()
        .id
        .clone();
    h.activate(&work_mirror);
    assert_eq!(
        h.state().tab(video.as_str()).map(|t| &t.profile_id),
        Some(&work)
    );
    assert_eq!(h.app.engine_tab(&video), Some(et));
    for target in [&default, &work] {
        h.switch_profile(&window, target);
        assert_eq!(h.app.engine_tab(&video), Some(et));
    }
    h.patch_settings(SettingsPatch::new().set("warnBeforeMovingTabsToProfile", false));
    let moving = h.open(&window, "https://move.example/");
    let before_move = h.live(&moving);
    h.app
        .dispatch_action(Action::MoveTabsToProfile {
            tabs: vec![moving.clone()],
            profile: separate.clone(),
            before: None,
            background: false,
        })
        .unwrap();
    assert_eq!(
        h.state().tab(moving.as_str()).map(|t| &t.profile_id),
        Some(&separate)
    );
    h.switch_profile(&window, &separate);
    h.activate(&moving);
    assert_ne!(h.live(&moving), before_move);

    let h = Harness::new();
    let window = h.window();
    let ew = h.app.engine_window(&window).unwrap();
    let default = h
        .state()
        .window(window.as_str())
        .unwrap()
        .profile_id
        .clone();
    let default_engine = h.app.engine_profile(&default).unwrap();
    let work = h.create_profile("Work");
    h.switch_profile(&window, &work);
    let old_work_engine = h.app.engine_profile(&work).unwrap();
    assert_ne!(old_work_engine, default_engine);
    let old_work_tab = h.open(&window, "https://old-work.example/");
    let old_et = h.live(&old_work_tab);
    assert_eq!(
        h.engine.tab_info(old_et).unwrap().profile,
        Some(old_work_engine)
    );
    let calls_before = h.calls().len();
    h.share_profile(&work, &default);
    h.enable_top_apps(&[&default, &work]);
    h.pump();
    assert_eq!(h.app.engine_profile(&work), Some(default_engine));
    assert!(h.calls()[calls_before..].contains(&MockCall::Window(
        ew,
        WindowCommand::SetActiveProfile {
            profile: Some(default_engine)
        }
    )));
    let reopened_tab = h.live(&old_work_tab);
    assert_ne!(reopened_tab, old_et);
    assert_eq!(
        h.engine.tab_info(reopened_tab).unwrap().profile,
        Some(default_engine)
    );
    let fresh_work_tab = h.open(&window, "https://fresh-work.example/");
    assert_eq!(
        h.engine.tab_info(h.live(&fresh_work_tab)).unwrap().profile,
        Some(default_engine)
    );
    h.switch_profile(&window, &default);
    let video = h.open(&window, "https://video.example/watch?v=2");
    h.pin(&video, TabPin::TILE);
    let video_et = h.live(&video);
    h.switch_profile(&window, &work);
    let work_mirror = h
        .state()
        .tabs
        .values()
        .find(|t| t.profile_id == work && t.pin.as_ref().is_some_and(|p| p.is_tile()))
        .unwrap()
        .id
        .clone();
    h.activate(&work_mirror);
    assert_eq!(h.live(&video), video_et);
    assert_eq!(
        h.engine.tab_info(video_et).unwrap().profile,
        Some(default_engine)
    );

    let h = Harness::new();
    let window = h.window();
    let work = h.create_profile("Work");
    let side = h.create_profile("Side");
    h.share_profile(&side, &work);
    h.switch_profile(&window, &work);
    let work_tab = h.open(&window, "https://work.example/");
    assert!(h.app.engine_tab(&work_tab).is_some());
    let shared_engine = h.app.engine_profile(&work).unwrap();
    h.switch_profile(&window, &side);
    let pinned = h.open_with(
        &window,
        NewTab {
            url: Some("https://pinned.example/".into()),
            profile: Some(side.clone()),
            pin: Some(TabPin::Row),
            ..NewTab::default()
        },
    );
    assert_eq!(h.app.engine_profile(&side), Some(shared_engine));
    h.app
        .dispatch_action(Action::DeleteProfile { profile: work })
        .unwrap();
    h.pump();
    assert!(h.engine.profile_info(shared_engine).is_ok());
    h.switch_profile(&window, &side);
    h.activate(&pinned);
    assert!(h.app.engine_tab(&pinned).is_some());
    assert!(
        h.app
            .engine_tab(&h.open(&window, "https://www.google.com/search?q=ardia"))
            .is_some()
    );

    let h = Harness::new();
    let window = h.window();
    let work = h.create_profile("Work");
    let side = h.create_profile("Side");
    h.share_profile(&side, &work);
    h.switch_profile(&window, &side);
    let pinned = h.open_with(
        &window,
        NewTab {
            url: Some("https://pinned.example/".into()),
            profile: Some(side.clone()),
            pin: Some(TabPin::Row),
            ..NewTab::default()
        },
    );
    let stale = h.app.engine_profile(&side).unwrap();
    h.switch_profile(&window, &ProfileId::default_profile());
    h.app
        .dispatch_action(Action::SleepTabs {
            tabs: vec![pinned.clone()],
        })
        .unwrap();
    h.pump();
    h.engine.release_profile(stale).unwrap();
    h.switch_profile(&window, &side);
    h.activate(&pinned);
    assert!(h.app.engine_tab(&pinned).is_some());
    assert!(
        h.app
            .engine_tab(&h.open(&window, "https://www.google.com/search?q=ardia"))
            .is_some()
    );
    let separate = h.create_profile("Separate");
    h.switch_profile(&window, &separate);
    let before_share = h.open(&window, "https://separate.example/");
    let old_engine = h.app.engine_profile(&separate).unwrap();
    let personal_engine = h.app.engine_profile(&ProfileId::default_profile()).unwrap();
    assert_ne!(old_engine, personal_engine);
    h.share_profile(&separate, &ProfileId::default_profile());
    h.pump();
    assert_eq!(h.app.engine_profile(&separate), Some(personal_engine));
    assert!(h.app.engine_tab(&before_share).is_some());
    assert!(h.engine.profile_info(old_engine).is_err());
}

#[test]
fn stale_profile_aliasing_batch_closes_restore_and_shared_moves() {
    let h = Harness::new();
    let window = h.window();
    let short = ProfileId::new("work");
    let prefixed = ProfileId::new("Profile work");
    for (id, name) in [(&short, "Work"), (&prefixed, "Work Prefixed")] {
        h.app
            .dispatch_action(Action::CreateProfileAs {
                id: id.clone(),
                name: name.into(),
                color: None,
                icon: None,
            })
            .unwrap();
    }
    h.switch_profile(&window, &short);
    h.open(&window, "https://work.example/");
    let eid = h.app.engine_profile(&short).unwrap();
    assert!(h.app.service_profile_dir(&short).is_some());
    h.switch_profile(&window, &prefixed);
    h.open(&window, "https://prefixed.example/");
    assert_eq!(h.app.engine_profile(&prefixed), Some(eid));
    assert!(h.app.service_profile_dir(&prefixed).is_some());
    h.app
        .dispatch_action(Action::DeleteProfile { profile: short })
        .unwrap();
    h.pump();
    assert!(h.engine.profile_info(eid).is_ok());
    h.engine.release_profile(eid).unwrap();
    assert!(h.app.service_profile_dir(&prefixed).is_none());
    h.pump();
    assert!(h.app.service_profile_dir(&prefixed).is_some());

    let h = Harness::new();
    let window = h.window();
    let work = h.create_profile("Work");
    h.switch_profile(&window, &work);
    let first = h.open(&window, "https://one.example/");
    let second = h.open(&window, "https://two.example/");
    let (e1, e2) = (h.live(&first), h.live(&second));
    h.engine
        .release_profile(h.app.engine_profile(&work).unwrap())
        .unwrap();
    h.engine.emit(EngineEvent::TabWillClose { tab: e1 });
    h.engine.emit(EngineEvent::TabWillClose { tab: e2 });
    h.pump();
    assert!(h.state().tab(first.as_str()).is_some() && h.state().tab(second.as_str()).is_some());
    assert!(h.app.engine_tab(&second).is_some() && h.app.engine_tab(&second) != Some(e2));
    assert!(
        h.engine
            .profile_info(h.app.engine_profile(&work).unwrap())
            .is_ok()
    );

    let entry_present = Arc::new(AtomicBool::new(true));
    let forgot = Arc::new(AtomicUsize::new(0));
    let (tp, fp, fc) = (entry_present.clone(), entry_present.clone(), forgot.clone());
    let h = Harness::with_engine(move |engine| {
        engine.set_service_handler("ac_tab_restore_take", move |_, args| {
            if !tp.load(Ordering::SeqCst) {
                return Ok(json!({"state": null}));
            }
            if args.get("keep").and_then(Value::as_bool) != Some(true) {
                tp.store(false, Ordering::SeqCst);
            }
            Ok(json!({"state": "[\"https://a.example/1\",\"https://a.example/2\"]", "entry": 42}))
        });
        engine.set_service_handler("ac_tab_restore_forget", move |_, args| {
            if args.get("entry").and_then(Value::as_i64) == Some(42) {
                fp.store(false, Ordering::SeqCst);
                fc.fetch_add(1, Ordering::SeqCst);
            }
            Ok(json!({}))
        });
        engine.set_service_handler("ac_tab_restore_tag", |_, _| Ok(json!({"ok": true})));
    });
    let window = h.window();
    let work = h.create_profile("Work");
    h.switch_profile(&window, &work);
    let tab = h.open(&window, "https://a.example/2");
    let old_profile = h.app.engine_profile(&work).unwrap();
    h.close_tabs(vec![tab], false);
    h.engine.gate().hold_services(&["ac_tab_restore_take"]);
    h.app.run_command("reopenClosedTab", None).unwrap();
    h.pump();
    h.engine.release_profile(old_profile).unwrap();
    h.engine.gate().stop_holding();
    assert_eq!(h.engine.gate().release_all(), 1);
    for _ in 0..12 {
        h.app.poll_parked();
        if h.app.pump().rounds == 0 && h.app.poll_parked() == 0 {
            break;
        }
    }
    let state = h.state();
    let reopened = state
        .tabs
        .values()
        .find(|t| t.profile_id == work && t.url == "https://a.example/2")
        .unwrap()
        .id
        .clone();
    assert_eq!(
        h.engine
            .navigation_entries(h.live(&reopened))
            .unwrap()
            .len(),
        2
    );
    assert!(state.tab(reopened.as_str()).unwrap().live.can_go_back);
    assert_eq!(
        (
            forgot.load(Ordering::SeqCst),
            entry_present.load(Ordering::SeqCst)
        ),
        (1, false)
    );

    let h = Harness::new();
    let window = h.window();
    let first = h.create_profile("First");
    let second = h.create_profile("Second");
    h.switch_profile(&window, &first);
    h.open(&window, "https://first.example/");
    h.switch_profile(&window, &second);
    h.open(&window, "https://seed.example/");
    h.share_profile(&second, &first);
    h.pump();
    let moved = h.open(&window, "https://moved.example/");
    let et = h.live(&moved);
    h.app
        .dispatch_action(Action::MoveTabsToProfile {
            tabs: vec![moved.clone()],
            profile: first,
            before: None,
            background: false,
        })
        .unwrap();
    h.pump();
    assert_eq!(h.app.engine_tab(&moved), Some(et));
    h.engine.emit(EngineEvent::TabWillClose { tab: et });
    h.pump();
    assert!(h.state().tab(moved.as_str()).is_none() && h.app.engine_tab(&moved).is_none());
}

#[test]
fn batch_openers_and_pinned_folder_routes_preserve_order() {
    let h = Harness::new();
    let window = h.window();
    let urls_matching = |h: &Harness, win: &WindowId, pred: &dyn Fn(&str) -> bool| -> Vec<String> {
        let st = h.state();
        st.windows[win]
            .tab_ids
            .iter()
            .map(|id| st.tabs[id].url.clone())
            .filter(|u| pred(u))
            .collect()
    };
    h.patch_settings(
        SettingsPatch::new()
            .set("newTabPosition", json!("top"))
            .set("appLinksFirst", json!(false)),
    );
    let base = std::env::temp_dir();
    let paths = vec![
        base.join("ardia-batch-first.html"),
        base.join("ardia-batch-second.html"),
        base.join("ardia-batch-third.html"),
    ];
    let expected_files: Vec<String> = paths
        .iter()
        .map(|p| url::Url::from_file_path(p).unwrap().to_string())
        .collect();
    h.app.open_chosen_files(Some(&window), false, paths);
    h.pump();
    assert_eq!(
        urls_matching(&h, &window, &|u| expected_files.contains(&u.to_owned())),
        expected_files
    );

    let ext = [
        "https://ext-a.example/",
        "https://ext-b.example/",
        "https://ext-c.example/",
    ];
    for (index, url) in ext.iter().enumerate() {
        assert!(h.app.open_url_at(
            url,
            ardia_app::links::Batch {
                index,
                len: 3,
                id: 42
            }
        ));
    }
    h.pump();
    assert_eq!(
        urls_matching(&h, &window, &|u| u.starts_with("https://ext-")),
        ext
    );

    h.patch_settings(
        SettingsPatch::new()
            .set("newTabPosition", json!("nextToCurrent"))
            .set("cliControl", json!(true)),
    );
    let tail = h.state().windows[&window].tab_ids.last().cloned().unwrap();
    h.activate(&tail);
    let ctrl = [
        "https://ctrl-a.example/",
        "https://ctrl-b.example/",
        "https://ctrl-c.example/",
    ];
    let applied = h
        .app
        .answer_control(
            "apply",
            &json!({ "ops": [{ "op": "open", "window": window.as_str(), "urls": ctrl }] }),
        )
        .unwrap();
    assert_eq!(applied.get("ok"), Some(&json!(true)));
    assert_eq!(
        urls_matching(&h, &window, &|u| u.starts_with("https://ctrl-")),
        ctrl
    );

    let h = Harness::new();
    let window = h.window();
    let profile = h.state().windows[&window].profile_id.clone();
    let seed = h.open(&window, "https://seed.example/");
    let group_id = h
        .app
        .dispatch_action(Action::GroupTabs {
            tabs: vec![seed],
            name: "PinnedFolder".into(),
            pinned: true,
        })
        .unwrap()
        .group
        .unwrap();
    let group_key = h.state().groups[&group_id].pin_key().to_owned();
    h.patch_settings(
        SettingsPatch::new()
            .set("newTabPosition", json!("top"))
            .set("appLinksFirst", json!(false)),
    );
    h.app
        .dispatch_action(Action::SetAirTraffic {
            config: ardia_state::air_traffic::AirTrafficConfig {
                rules: vec![ardia_state::air_traffic::Rule {
                    id: ardia_state::ids::RuleId::new("pin-rule"),
                    enabled: true,
                    from: None,
                    when: ardia_state::air_traffic::LinkCondition::Site(
                        "ext-pinned.example".into(),
                    ),
                    target: ardia_state::air_traffic::Target {
                        profile_id: Some(profile),
                        open: ardia_state::air_traffic::OpenAs::Tab,
                        group_key: Some(group_key),
                    },
                }],
                ..Default::default()
            },
        })
        .unwrap();
    for (index, url) in [
        "https://ext-a.example/",
        "https://ext-pinned.example/",
        "https://ext-c.example/",
    ]
    .into_iter()
    .enumerate()
    {
        assert!(h.app.open_url_at(
            url,
            ardia_app::links::Batch {
                index,
                len: 3,
                id: 99
            }
        ));
    }
    h.pump();
    let state = h.state();
    assert!(
        state.groups[&group_id]
            .tab_ids
            .iter()
            .any(|id| state.tabs[id].url == "https://ext-pinned.example/")
    );
    let regular: Vec<&str> = state.windows[&window]
        .tab_ids
        .iter()
        .filter(|id| !state.in_pinned_container(id.as_str()))
        .map(|id| state.tabs[id].url.as_str())
        .filter(|u| u.starts_with("https://ext-"))
        .collect();
    assert_eq!(
        regular,
        vec!["https://ext-a.example/", "https://ext-c.example/"]
    );
}
fn pin_as_top_app(h: &Harness, tab: &TabId) {
    h.app
        .dispatch_action(Action::PinTabs {
            tabs: vec![tab.clone()],
            pin: Some(ardia_state::model::TabPin::TILE),
        })
        .unwrap();
    h.pump();
}

fn serve_page_icon(h: &Harness, page: &'static str, icon: &[u8]) {
    let encoded = base64::engine::general_purpose::STANDARD.encode(icon);
    h.engine
        .set_service_handler("ac_favicons_get", move |_, args: &Value| {
            let pages = args["pages"].as_array().cloned().unwrap_or_default();
            let found: serde_json::Map<String, Value> = pages
                .iter()
                .filter_map(Value::as_str)
                .filter(|asked| *asked == page)
                .map(|asked| (asked.to_owned(), json!({ "png": encoded })))
                .collect();
            Ok(json!({ "pages": found }))
        });
}

fn colourful_png() -> Vec<u8> {
    png(32, 32, |x, _| {
        if x < 16 {
            [255, 0, 0, 255]
        } else {
            [0, 0, 255, 255]
        }
    })
}

fn wait_for_page_icon(h: &Harness, profile: &ProfileId, url: &str) -> bool {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        h.pump();
        if h.app.page_favicon(profile, url).is_some() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    h.app.page_favicon(profile, url).is_some()
}

fn load_page_icon(h: &Harness, tab: &TabId) {
    let listed = h.state().tab(tab.as_str()).unwrap().clone();
    h.app.page_favicon(&listed.profile_id, &listed.url);
    assert!(
        wait_for_page_icon(h, &listed.profile_id, &listed.url),
        "the history icon arrived"
    );
}

#[test]
fn a_failed_icon_download_takes_the_history_icon_theme_once_it_arrives() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let h = Harness::new();
    let window = h.window();
    let page = "https://broken-icon.example/";
    let tab = h.open(&window, page);
    h.engine.emit(EngineEvent::FaviconChanged {
        tab: h.live(&tab),
        url: Some("https://broken-icon.example/missing.png".into()),
    });
    h.pump();
    assert_eq!(
        h.app.icon_theme_for(tab.clone()),
        Some(IconTheme::Default),
        "a failed download with no history icon draws the flat ring"
    );
    serve_page_icon(&h, page, &colourful_png());
    load_page_icon(&h, &tab);
    assert!(
        matches!(h.app.icon_theme_for(tab), Some(IconTheme::Blur { .. })),
        "the ring follows the history icon the tile now draws"
    );
}

#[test]
fn an_invalid_data_favicon_takes_the_history_icon_theme() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let h = Harness::new();
    let window = h.window();
    let page = "https://bad-data.example/";
    let tab = h.open(&window, page);
    let wrong_mime = format!(
        "data:text/plain;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(colourful_png())
    );
    let broken_image = format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(b"not-a-png")
    );
    for invalid in [
        "data:image/png;base64,not-valid-base64!!!".to_owned(),
        wrong_mime,
        broken_image,
    ] {
        h.engine.emit(EngineEvent::FaviconChanged {
            tab: h.live(&tab),
            url: Some(invalid),
        });
        h.pump();
        assert_eq!(
            h.state().tab(tab.as_str()).unwrap().live.icon_theme,
            None,
            "a data favicon the renderer rejects caches no theme"
        );
        assert_eq!(h.app.icon_theme_for(tab.clone()), None);
    }
    serve_page_icon(&h, page, &colourful_png());
    load_page_icon(&h, &tab);
    assert!(
        matches!(h.app.icon_theme_for(tab), Some(IconTheme::Blur { .. })),
        "the tile draws the history icon, so the ring takes its theme"
    );
}

#[test]
fn a_custom_emoji_on_a_live_tab_drops_the_favicon_ring() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let h = Harness::new();
    let window = h.window();
    let tab = h.open(&window, "https://emoji.example/");
    h.engine.emit(EngineEvent::FaviconChanged {
        tab: h.live(&tab),
        url: Some(data_url(&colourful_png())),
    });
    h.pump();
    assert!(matches!(
        h.state().tab(tab.as_str()).unwrap().live.icon_theme,
        Some(IconTheme::Blur { .. })
    ));
    h.app
        .dispatch_action(Action::SetTabIcon {
            tab: tab.clone(),
            icon: Some("🚀".into()),
        })
        .unwrap();
    h.pump();
    assert!(matches!(
        h.state().tab(tab.as_str()).unwrap().live.icon_theme,
        Some(IconTheme::Blur { .. })
    ));
    assert_eq!(
        h.app.icon_theme_for(tab),
        Some(IconTheme::Default),
        "the emoji tile never borrows the hidden favicon's coloured ring"
    );
}

#[test]
fn a_loaded_top_app_refreshes_pixels_at_repeated_and_returning_icon_urls() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let h = Harness::new();
    let tab = h.open(&h.window(), "https://chat.example/");
    pin_as_top_app(&h, &tab);
    let live = h.live(&tab);
    let icon = "https://chat.example/favicon.png";
    let normal = colourful_png();
    let badge = png(32, 32, |_, _| [220, 20, 20, 255]);
    let report = |url: &str| {
        h.engine.emit(EngineEvent::FaviconChanged {
            tab: live,
            url: Some(url.to_owned()),
        });
        h.pump();
        let state = h.state();
        let listed = state.tab(tab.as_str()).unwrap();
        assert_eq!(listed.page.kind, PageKind::Loaded);
        assert_eq!(listed.favicon.as_deref(), Some(url));
        h.app.icon_theme_for(tab.clone()).unwrap()
    };
    h.engine.set_icon(icon, normal.clone());
    assert!(matches!(report(icon), IconTheme::Blur { .. }));
    h.engine.set_icon(icon, badge.clone());
    assert!(matches!(report(icon), IconTheme::Template { .. }));
    h.engine.set_icon(icon, normal.clone());
    assert!(matches!(report(icon), IconTheme::Blur { .. }));
    let inline = data_url(&badge);
    assert!(matches!(report(&inline), IconTheme::Template { .. }));
    assert!(matches!(report(icon), IconTheme::Blur { .. }));
    h.engine.set_icon(icon, badge);
    assert!(matches!(report(icon), IconTheme::Template { .. }));
    assert!(matches!(report(&data_url(&normal)), IconTheme::Blur { .. }));
    h.engine.set_icon(icon, normal);
    assert!(matches!(report(icon), IconTheme::Blur { .. }));
    let missing = "https://chat.example/missing.png";
    assert_eq!(report(missing), IconTheme::Default);
    assert_eq!(report(missing), IconTheme::Default);
    assert!(matches!(report(&inline), IconTheme::Template { .. }));
    h.engine.emit(EngineEvent::FaviconChanged {
        tab: live,
        url: None,
    });
    h.pump();
    assert!(h.state().tab(tab.as_str()).unwrap().favicon_cleared());
    assert_eq!(h.app.icon_theme_for(tab), None);
}

#[test]
fn a_closed_top_app_keeps_its_icon_theme_before_its_page_loads_again() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let h = Harness::new();
    let window = h.window();
    let remote = "https://mail.example/favicon.png";
    h.engine.set_icon(
        remote,
        png(32, 32, |x, _| {
            if x < 16 {
                [255, 0, 0, 255]
            } else {
                [0, 0, 255, 255]
            }
        }),
    );
    let mail = h.open(&window, "https://mail.example/");
    let inline = h.open(&window, "https://inline.example/");
    h.open(&window, "https://other.example/");
    for (tab, icon) in [
        (&mail, remote.to_owned()),
        (&inline, data_url(&png(16, 16, |_, _| [220, 20, 20, 255]))),
    ] {
        pin_as_top_app(&h, tab);
        h.engine.emit(EngineEvent::FaviconChanged {
            tab: h.live(tab),
            url: Some(icon),
        });
        h.pump();
    }
    let mail_theme = h.app.icon_theme_for(mail.clone());
    let inline_theme = h.app.icon_theme_for(inline.clone());
    assert!(matches!(mail_theme, Some(IconTheme::Blur { .. })));
    assert!(matches!(inline_theme, Some(IconTheme::Template { .. })));
    h.app.dispatch(Action::CloseTabs {
        tabs: vec![mail.clone(), inline.clone()],
        last_closes_window: false,
    });
    h.pump();
    for (tab, theme) in [(&mail, mail_theme), (&inline, inline_theme)] {
        assert!(h.app.engine_tab(tab).is_none(), "the Top App closed");
        assert_eq!(h.state().tab(tab.as_str()).unwrap().live.icon_theme, None);
        assert_eq!(
            h.app.icon_theme_for(tab.clone()),
            theme,
            "a closed Top App keeps the theme of the icon its tile still shows"
        );
    }
    h.app.dispatch(Action::ActivateTab { tab: mail.clone() });
    assert_eq!(
        h.app.icon_theme_for(mail.clone()),
        mail_theme,
        "the click's first frame draws the coloured ring"
    );
    h.pump();
    assert_eq!(h.app.icon_theme_for(mail), mail_theme);
}

#[test]
fn an_unloaded_top_app_takes_the_theme_of_its_page_icon() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let h = Harness::new();
    let window = h.window();
    let page = "https://calendar.example/";
    let colourful = png(32, 32, |x, _| {
        if x < 16 {
            [255, 0, 0, 255]
        } else {
            [0, 0, 255, 255]
        }
    });
    serve_page_icon(&h, page, &colourful);
    let calendar = h.open(&window, page);
    h.open(&window, "https://other.example/");
    pin_as_top_app(&h, &calendar);
    h.app.dispatch(Action::CloseTabs {
        tabs: vec![calendar.clone()],
        last_closes_window: false,
    });
    h.pump();
    assert!(h.app.engine_tab(&calendar).is_none());
    let profile = h.state().tab(calendar.as_str()).unwrap().profile_id.clone();
    assert!(h.app.page_favicon(&profile, page).is_none());
    assert!(
        wait_for_page_icon(&h, &profile, page),
        "the tile draws the page icon from history"
    );
    assert!(
        matches!(h.app.icon_theme_for(calendar), Some(IconTheme::Blur { .. })),
        "the tile's ring follows the page icon it draws"
    );
}

#[test]
fn a_page_on_another_site_drops_the_old_icon_theme() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let h = Harness::new();
    let window = h.window();
    let tab = h.open(&window, "https://first.example/");
    let engine_tab = h.live(&tab);
    h.engine.emit(EngineEvent::FaviconChanged {
        tab: engine_tab,
        url: Some(data_url(&png(16, 16, |_, _| [220, 20, 20, 255]))),
    });
    h.pump();
    assert!(matches!(
        h.app.icon_theme_for(tab.clone()),
        Some(IconTheme::Template { .. })
    ));
    h.engine.emit(EngineEvent::UrlChanged {
        tab: engine_tab,
        url: "https://second.example/".into(),
    });
    h.pump();
    let listed = h.state().tab(tab.as_str()).unwrap().clone();
    assert_eq!(listed.favicon, None);
    assert_eq!(listed.live.icon_theme, None);
    assert_eq!(
        h.app.icon_theme_for(tab.clone()),
        None,
        "the first site's icon theme doesn't follow the tab to the second site"
    );
    let colourful = data_url(&png(32, 32, |x, _| {
        if x < 16 {
            [255, 0, 0, 255]
        } else {
            [0, 0, 255, 255]
        }
    }));
    h.engine.emit(EngineEvent::FaviconChanged {
        tab: engine_tab,
        url: Some(colourful),
    });
    h.pump();
    assert!(matches!(
        h.app.icon_theme_for(tab),
        Some(IconTheme::Blur { .. })
    ));
}
