use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_app::close_warnings::{WarningKind, leaves_empty_window, warning_for};
use ardia_app::{AppCoordinator, CoordinatorConfig, ShellEffect};
use ardia_engine::{
    BrowserEngine, EngineBackend, EngineEvent, EngineTabId, MockBrowserEngine, ServiceEvent,
};
use ardia_state::actions::{Action, PageUpdate};
use ardia_state::new_tab_home::NewTabHome;
use ardia_state::settings::SettingsPatch;
use ardia_state::tabs::NEW_TAB_ADDRESS;
use ardia_state::windows::{CommandBarPlacementState, CommandBarState, WindowKind};
use ardia_state::{NewTab, TabId, WindowId};
use ardia_ui::{HostCommand, InternalPage, UiHost};
use parking_lot::Mutex;
use serde_json::{Value, json};

use crate::common::fresh_store;

const CADRAN: &str = "aeblfdkhhhdcdjpifhhbdiojplfjncoa";
const SPEED_DIAL: &str = "imfeikbeimbfpmgfkkmjekabdehiiajc";

struct Harness {
    app: Arc<AppCoordinator>,
    engine: Arc<MockBrowserEngine>,
    listed: Arc<Mutex<Option<Value>>>,
    _folders: tempfile::TempDir,
    dial: String,
    cadran: String,
}

fn manifest(folder: &Path, page: Option<&str>) {
    std::fs::create_dir_all(folder).expect("folder");
    let overrides = page.map_or(json!({}), |page| json!({ "newtab": page }));
    std::fs::write(
        folder.join("manifest.json"),
        json!({ "name": "x", "version": "1", "chrome_url_overrides": overrides }).to_string(),
    )
    .expect("manifest");
}

fn dial_page() -> String {
    format!("chrome-extension://{SPEED_DIAL}/dial.html")
}

impl Harness {
    fn new() -> Harness {
        Self::with_backend(EngineBackend::Mock)
    }

    fn with_backend(backend: EngineBackend) -> Harness {
        let folders = tempfile::tempdir().expect("folders");
        let dial = folders.path().join("dial");
        let cadran = folders.path().join("cadran");
        manifest(&dial, Some("dial.html"));
        manifest(&cadran, None);
        let listed: Arc<Mutex<Option<Value>>> = Arc::default();
        let engine = Arc::new(MockBrowserEngine::started().reporting(backend));
        let answer = Arc::clone(&listed);
        engine.set_service_handler("ac_extensions_list", move |_, _| {
            answer
                .lock()
                .clone()
                .ok_or_else(|| ardia_engine::EngineError::Failed("not yet".into()))
        });
        let store = Arc::new(fresh_store("newtabext"));
        let shared: Arc<dyn BrowserEngine> = engine.clone();
        let app = AppCoordinator::new(store, shared, CoordinatorConfig::default());
        app.start();
        app.pump();
        Harness {
            app,
            engine,
            listed,
            dial: dial.to_string_lossy().into_owned(),
            cadran: cadran.to_string_lossy().into_owned(),
            _folders: folders,
        }
    }

    fn ready(dial_enabled: bool, cadran_enabled: bool) -> Harness {
        let h = Harness::new();
        h.list(dial_enabled, cadran_enabled);
        h.listed_now();
        h
    }

    fn list(&self, dial_enabled: bool, cadran_enabled: bool) {
        *self.listed.lock() = Some(json!({"extensions": [
            {"id": SPEED_DIAL, "name": "Speed Dial", "enabled": dial_enabled, "path": self.dial},
            {"id": CADRAN, "name": "Cadran", "enabled": cadran_enabled, "path": self.cadran},
        ]}));
    }

    fn arrive(&self, dial_enabled: bool, cadran_enabled: bool) {
        self.list(dial_enabled, cadran_enabled);
        self.engine.emit(EngineEvent::Service(ServiceEvent {
            topic: "extensions.changed".into(),
            profile: None,
            off_the_record: false,
            payload: json!({}),
        }));
    }

    fn window(&self) -> WindowId {
        self.app.focused_window().expect("a window")
    }

    fn active(&self, window: &WindowId) -> TabId {
        self.app
            .store()
            .snapshot()
            .active_tab(window.as_str())
            .map(|tab| tab.id.clone())
            .expect("an active tab")
    }

    fn url(&self, tab: &TabId) -> String {
        self.app
            .store()
            .snapshot()
            .tab(tab.as_str())
            .map(|tab| tab.url.clone())
            .unwrap_or_default()
    }

    fn live(&self, tab: &TabId) -> ardia_state::tabs::Tab {
        self.app
            .store()
            .snapshot()
            .tab(tab.as_str())
            .map(|tab| tab.as_ref().clone())
            .expect("a listed tab")
    }

    fn title(&self, tab: &TabId) -> String {
        self.app
            .store()
            .snapshot()
            .tab(tab.as_str())
            .map(|tab| tab.display_title())
            .unwrap_or_default()
    }

    fn settle(&self) {
        let until = Instant::now() + Duration::from_millis(400);
        while Instant::now() < until {
            self.app.pump();
            self.app.poll_parked();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn pump_until(&self, done: impl Fn(&Harness) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done(self) {
            assert!(Instant::now() < deadline, "timed out waiting");
            self.app.pump();
            self.app.poll_parked();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn listed_now(&self) {
        let window = self.window();
        self.pump_until(|h| !h.app.new_tab_home(&window).waits);
    }

    fn settings(&self, patch: SettingsPatch) {
        self.app
            .dispatch_action(Action::UpdateSettings {
                patch,
                from_sync: false,
            })
            .expect("settings");
    }

    fn navigate(&self, tab: &TabId, input: &str) {
        self.app
            .dispatch_action(Action::Navigate {
                tab: tab.clone(),
                input: input.into(),
            })
            .expect("navigate");
    }

    fn command_new_tab(&self, window: &WindowId) -> TabId {
        let home = self.app.new_tab_home(window);
        let tab = self
            .app
            .dispatch_action(Action::NewTab {
                window: window.clone(),
                tab: NewTab {
                    url: home.url.clone(),
                    ..NewTab::default()
                },
            })
            .expect("new tab")
            .tab
            .expect("a tab");
        self.app.opened_new_tab_home(&tab, &home);
        if home.waits {
            self.app.settle_new_tab_home(window, &tab);
        }
        tab
    }

    fn beside_sleeping_pin(&self, open: impl FnOnce(&WindowId) -> TabId) -> (WindowId, TabId) {
        let window = self.window();
        let pin = self.active(&window);
        self.navigate(&pin, "https://pin.example/");
        self.app.pump();
        self.app
            .dispatch_action(Action::SetPin {
                tab: pin.clone(),
                pin: Some(ardia_state::model::TabPin::TILE),
            })
            .unwrap();
        let page = open(&window);
        self.app
            .dispatch_action(Action::CloseTabs {
                tabs: vec![pin.clone()],
                last_closes_window: false,
            })
            .unwrap();
        self.app
            .dispatch_action(Action::SetCommandBar {
                window: window.clone(),
                state: CommandBarState::default(),
            })
            .unwrap();
        self.app.pump();
        assert_eq!(self.active(&window), page);
        assert!(self.live(&pin).pin.is_some());
        (window, page)
    }

    fn close_last_page_beside_pin(&self) -> (WindowId, TabId, EngineTabId) {
        let pin = self.active(&self.window());
        let (window, page) =
            self.beside_sleeping_pin(|_| self.engine_opens("https://page.example/").0);
        assert!(self.live(&pin).page.is_asleep());
        assert!(leaves_empty_window(&self.app.store().snapshot(), &page));
        self.app.run_menu_command("closeTab", None).unwrap();
        self.app.pump();
        let home = self.active(&window);
        assert_ne!(home, page);
        assert!(self.live(&pin).page.is_asleep());
        assert!(self.app.engine_tab(&pin).is_none());
        let engine = self.app.engine_tab(&home).unwrap();
        (window, home, engine)
    }

    fn close_to_chromium_new_tab(&self) -> (WindowId, TabId, EngineTabId) {
        let (window, home, engine) = self.close_last_page_beside_pin();
        self.set_page_url(engine, "chrome://newtab/", false);
        self.app.pump();
        (window, home, engine)
    }

    fn close_home(&self, window: &WindowId, home: &TabId) {
        self.settings(SettingsPatch::new().set("warnBeforeClosingLastTab", true));
        let state = self.app.store().snapshot();
        assert!(!state.hidden_empty_card(&self.live(home)));
        let close = Action::CloseTabs {
            tabs: vec![home.clone()],
            last_closes_window: !leaves_empty_window(&state, home),
        };
        let (next, _) = state
            .reduce(
                close.clone(),
                ardia_state::store::now_ms(),
                self.app.store().ids(),
            )
            .unwrap();
        assert_eq!(
            warning_for(&state, &next, &close).unwrap().kind,
            WarningKind::ClosingLastTab
        );
        self.settings(SettingsPatch::new().set("warnBeforeClosingLastTab", false));
        self.app.run_menu_command("closeTab", None).unwrap();
        self.app.pump();
        assert!(
            self.app
                .store()
                .snapshot()
                .window(window.as_str())
                .is_none()
        );
    }

    fn home_window(&self) -> TabId {
        let before = self.app.store().snapshot().window_order.len();
        self.app.open_home_window(None);
        let state = self.app.store().snapshot();
        assert_eq!(state.window_order.len(), before + 1, "a window opened");
        let window = state.window_order.last().expect("a window").clone();
        self.active(&window)
    }

    fn listed_as(&self, engine_tab: EngineTabId) -> Option<TabId> {
        let engine_tab = engine_tab.to_string();
        self.app
            .store()
            .snapshot()
            .tabs
            .values()
            .find(|t| t.live.engine_tab_id.as_deref() == Some(engine_tab.as_str()))
            .map(|t| t.id.clone())
    }

    fn engine_opens(&self, url: &str) -> (TabId, EngineTabId) {
        self.engine_opens_in(url, true)
    }

    fn engine_opens_in(&self, url: &str, foreground: bool) -> (TabId, EngineTabId) {
        let window = self
            .app
            .engine_window(&self.window())
            .expect("engine window");
        let profile = self.engine.default_profile().expect("profile");
        let opened = self
            .engine
            .open_tab(
                window,
                ardia_engine::OpenTab {
                    url: url.into(),
                    profile,
                    foreground,
                    container: None,
                },
            )
            .expect("opened");
        self.pump_until(|h| h.listed_as(opened).is_some());
        (self.listed_as(opened).expect("listed"), opened)
    }

    fn emit_url(&self, tab: EngineTabId, url: &str) {
        self.engine.emit(EngineEvent::UrlChanged {
            tab,
            url: url.into(),
        });
    }

    fn set_page_url(&self, tab: EngineTabId, url: &str, loading: bool) {
        self.engine.set_page(tab, url, loading).expect("page");
        self.emit_url(tab, url);
    }

    fn commit(&self, tab: EngineTabId, url: &str) {
        self.engine.set_committed_page(tab, url).expect("committed");
        self.engine.emit(EngineEvent::DocumentCommitted { tab });
    }

    fn resync(&self) {
        self.engine.emit(EngineEvent::EventsDropped {
            count: 1,
            resync: true,
        });
    }

    fn set_store_look(&self, tab: &TabId, favicon: &str, color: &str) {
        self.app
            .store()
            .dispatch(Action::UpdatePage {
                tab: tab.clone(),
                update: PageUpdate {
                    favicon: Some(Some(favicon.into())),
                    theme_color: Some(ardia_theme::RgbaColor::parse(color)),
                    ..Default::default()
                },
            })
            .expect("page look");
    }
}

#[test]
fn replacement_beside_a_sleeping_top_app_needs_no_engine_new_tab_event() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let custom = "https://home.example/";
    for (mode, url, expected) in [
        ("page", custom, custom),
        ("page", "", ""),
        ("commandBar", custom, ""),
    ] {
        let h = Harness::ready(false, false);
        h.settings(
            SettingsPatch::new()
                .set("newTabOpens", mode)
                .set("newTabUrl", url),
        );
        let (window, tab, engine) = h.close_last_page_beside_pin();
        let state = h.app.store().snapshot();
        let listed = &state.tabs[&tab];
        assert_eq!(h.engine.tab_info(engine).unwrap().url, expected);
        assert_eq!(listed.url, expected);
        assert_eq!(state.is_empty_card_tab(listed), expected.is_empty());
        assert_eq!(state.hidden_empty_card(listed), mode == "commandBar");
        assert_eq!(
            listed.live.new_tab_home,
            (!expected.is_empty()).then_some(NewTabHome::Committed)
        );
        if !expected.is_empty() {
            h.close_home(&window, &tab);
        }
    }
}

#[test]
fn clearing_the_last_regular_tab_opens_home_and_remains_undoable() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let h = Harness::ready(false, false);
    let custom = "https://home.example/";
    h.settings(SettingsPatch::new().set("newTabUrl", custom));
    let pin = h.active(&h.window());
    let (window, _) = h.beside_sleeping_pin(|_| h.engine_opens("https://page.example/").0);
    h.app
        .dispatch_action(Action::ClearUnpinned {
            window: window.clone(),
        })
        .unwrap();
    h.app.pump();
    assert_eq!(h.url(&h.active(&window)), custom);
    assert!(h.live(&pin).page.is_asleep());
    assert!(h.app.engine_tab(&pin).is_none());
    h.app
        .dispatch_action(Action::UndoClear {
            window: window.clone(),
        })
        .unwrap();
    assert_eq!(h.url(&h.active(&window)), "https://page.example/");
}

#[test]
fn opening_the_replacement_retires_the_last_awake_top_app_first() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let h = Harness::ready(false, false);
    let custom = "https://home.example/";
    h.settings(SettingsPatch::new().set("newTabUrl", custom));
    let sleeping = h.active(&h.window());
    let (window, awake) = h.beside_sleeping_pin(|_| h.engine_opens("https://page.example/").0);
    h.app
        .dispatch_action(Action::SetPin {
            tab: awake.clone(),
            pin: Some(ardia_state::model::TabPin::TILE),
        })
        .unwrap();
    h.app.run_menu_command("closeTab", None).unwrap();
    h.app.pump();
    for pin in [sleeping, awake] {
        assert!(h.live(&pin).page.is_asleep());
        assert!(h.app.engine_tab(&pin).is_none());
    }
    let home = h.active(&window);
    assert_eq!(h.url(&home), custom);
    h.close_home(&window, &home);
}

#[test]
fn closing_the_last_page_twice_closes_even_a_redirected_new_tab_home() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let h = Harness::ready(false, false);
    let home = "https://home.example/";
    let redirected = "https://www.home.example/?start";
    h.settings(
        SettingsPatch::new()
            .set("newTabOpens", "page")
            .set("newTabUrl", home),
    );
    h.engine.redirect(home, redirected);
    let (window, tab, _) = h.close_last_page_beside_pin();
    h.pump_until(|h| {
        h.url(&tab) == redirected && h.live(&tab).live.new_tab_home == Some(NewTabHome::Committed)
    });
    h.close_home(&window, &tab);
}

#[test]
fn closing_the_last_page_twice_closes_immediate_and_late_extension_homes() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    for late in [false, true] {
        let h = if late {
            Harness::new()
        } else {
            Harness::ready(true, true)
        };
        let (window, tab, _) = h.close_last_page_beside_pin();
        if late {
            assert!(h.url(&tab).is_empty());
            h.arrive(true, true);
        }
        h.pump_until(|h| h.url(&tab) == dial_page());
        h.app.pump();
        h.close_home(&window, &tab);
    }
}

#[test]
fn a_chromium_extension_commit_can_precede_the_override_list_by_a_pump() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    for cancelled in [false, true] {
        let h = Harness::new();
        let (window, tab, engine) = h.close_to_chromium_new_tab();
        assert!(h.url(&tab).is_empty());
        if cancelled {
            h.app.cancel_late_new_tab_home(&tab);
        }
        h.commit(engine, &dial_page());
        h.app.pump();
        assert_eq!(h.url(&tab), dial_page());
        h.arrive(true, true);
        h.listed_now();
        assert_eq!(
            leaves_empty_window(&h.app.store().snapshot(), &tab),
            cancelled
        );
        if !cancelled {
            h.close_home(&window, &tab);
        }
    }
}

#[test]
fn an_extension_address_before_its_first_document_does_not_count_as_two_commits() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let h = Harness::new();
    let (_, tab, engine) = h.close_to_chromium_new_tab();
    h.engine.set_committed_page(engine, &dial_page()).unwrap();
    h.emit_url(engine, "chrome://newtab/");
    h.app.pump();
    assert_eq!(h.url(&tab), dial_page());
    assert_eq!(h.live(&tab).live.new_tab_home, Some(NewTabHome::Opening));
    h.commit(engine, &dial_page());
    h.app.pump();
    assert_eq!(h.live(&tab).live.new_tab_home, Some(NewTabHome::Committed));
    h.commit(engine, &dial_page());
    h.app.pump();
    assert_eq!(h.live(&tab).live.new_tab_home, None);
}

#[test]
fn resync_with_the_first_extension_commit_in_the_same_drain_keeps_the_home() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let h = Harness::new();
    let (window, tab, engine) = h.close_to_chromium_new_tab();
    h.resync();
    h.commit(engine, &dial_page());
    h.app.pump();
    assert_eq!(h.url(&tab), dial_page());
    assert_eq!(h.live(&tab).live.new_tab_home, Some(NewTabHome::Committed));
    h.arrive(true, true);
    h.listed_now();
    h.close_home(&window, &tab);

    let h = Harness::new();
    let (_, tab, engine) = h.close_to_chromium_new_tab();
    h.resync();
    h.commit(engine, &dial_page());
    h.app.pump();
    assert_eq!(h.live(&tab).live.new_tab_home, Some(NewTabHome::Committed));
    h.commit(engine, &dial_page());
    h.app.pump();
    assert_eq!(h.live(&tab).live.new_tab_home, None);

    let h = Harness::new();
    let (_, tab, engine) = h.close_to_chromium_new_tab();
    h.resync();
    h.commit(engine, &dial_page());
    h.app.pump();
    assert_eq!(h.live(&tab).live.new_tab_home, Some(NewTabHome::Committed));
    h.engine.set_committed_page(engine, &dial_page()).unwrap();
    h.resync();
    h.app.pump();
    assert_eq!(h.live(&tab).live.new_tab_home, None);
}

#[test]
fn resync_with_a_completed_custom_home_and_first_commit_in_the_same_drain_keeps_the_home() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let home = "https://home.example/";
    let setup = || {
        let h = Harness::ready(false, false);
        h.settings(
            SettingsPatch::new()
                .set("newTabOpens", "page")
                .set("newTabUrl", home),
        );
        let (window, tab) = h.beside_sleeping_pin(|window| {
            h.engine.defer_tab_opens(true);
            h.command_new_tab(window)
        });
        h.pump_until(|h| h.app.engine_tab(&tab).is_some());
        let engine = h.app.engine_tab(&tab).unwrap();
        assert_eq!(h.live(&tab).live.new_tab_home, Some(NewTabHome::Opening));
        h.resync();
        h.engine.set_page(engine, home, false).unwrap();
        h.commit(engine, home);
        h.app.pump();
        assert_eq!(h.url(&tab), home);
        assert_eq!(h.live(&tab).live.new_tab_home, Some(NewTabHome::Committed));
        (h, window, tab, engine)
    };

    let (h, window, tab, _) = setup();
    h.close_home(&window, &tab);

    let (h, _, tab, engine) = setup();
    h.commit(engine, home);
    h.app.pump();
    assert_eq!(h.live(&tab).live.new_tab_home, None);

    let (h, _, tab, engine) = setup();
    h.engine.set_committed_page(engine, home).unwrap();
    h.resync();
    h.app.pump();
    assert_eq!(h.live(&tab).live.new_tab_home, None);
}

#[test]
fn uncommitted_loading_false_resync_and_crash_do_not_retire_an_opening_home() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let home = "https://home.example/";
    let h = Harness::ready(false, false);
    h.settings(
        SettingsPatch::new()
            .set("newTabOpens", "page")
            .set("newTabUrl", home),
    );
    let (window, tab) = h.beside_sleeping_pin(|window| {
        h.engine.defer_tab_opens(true);
        h.command_new_tab(window)
    });
    h.pump_until(|h| h.app.engine_tab(&tab).is_some());
    let engine = h.app.engine_tab(&tab).unwrap();
    assert_eq!(h.live(&tab).live.new_tab_home, Some(NewTabHome::Opening));

    h.engine.set_pending_page(engine, home, false).unwrap();
    let info = h.engine.tab_info(engine).unwrap();
    assert_eq!(info.url, home);
    assert!(info.committed_url.is_empty());
    assert_eq!(info.committed_document_count, 0);
    assert!(h.engine.navigation_entries(engine).unwrap().is_empty());

    h.engine.emit(EngineEvent::LoadingChanged {
        tab: engine,
        loading: true,
    });
    h.app.pump();
    assert!(h.live(&tab).live.loading);

    h.engine.emit(EngineEvent::LoadingChanged {
        tab: engine,
        loading: false,
    });
    h.app.pump();
    assert!(!h.live(&tab).live.loading);
    assert_eq!(h.live(&tab).live.new_tab_home, Some(NewTabHome::Opening));

    h.resync();
    h.app.pump();
    assert_eq!(h.live(&tab).live.new_tab_home, Some(NewTabHome::Opening));

    h.engine.emit(EngineEvent::LoadingChanged {
        tab: engine,
        loading: true,
    });
    h.app.pump();
    assert!(h.live(&tab).live.loading);

    h.engine.emit(EngineEvent::RendererGone {
        tab: engine,
        status: "crashed".into(),
        code: 11,
    });
    h.app.pump();
    assert!(!h.live(&tab).live.loading);
    assert_eq!(h.live(&tab).live.new_tab_home, Some(NewTabHome::Opening));

    h.commit(engine, home);
    h.app.pump();
    assert_eq!(h.live(&tab).live.new_tab_home, Some(NewTabHome::Committed));
    h.close_home(&window, &tab);
}

#[test]
fn an_engine_opened_new_tab_loading_a_custom_home_closes_on_command_w() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let home = "https://home.example/";
    let setup = || {
        let h = Harness::ready(false, false);
        h.settings(
            SettingsPatch::new()
                .set("newTabOpens", "page")
                .set("newTabUrl", home),
        );
        let (window, tab) = h.beside_sleeping_pin(|_| h.engine_opens("chrome://newtab/").0);
        h.pump_until(|h| h.url(&tab) == home && h.live(&tab).live.can_go_back);
        assert_eq!(h.live(&tab).live.new_tab_home, Some(NewTabHome::Committed));
        (h, window, tab)
    };

    let (h, window, tab) = setup();
    let engine = h.app.engine_tab(&tab).unwrap();
    h.set_page_url(engine, "https://home.example/#inbox", false);
    h.engine.emit(EngineEvent::NavigationStateChanged {
        tab: engine,
        can_go_back: true,
        can_go_forward: false,
    });
    h.app.pump();
    assert_eq!(h.url(&tab), "https://home.example/#inbox");
    assert_eq!(h.live(&tab).live.new_tab_home, Some(NewTabHome::Committed));
    h.close_home(&window, &tab);

    let (h, _, tab) = setup();
    let engine = h.app.engine_tab(&tab).unwrap();
    h.engine
        .push_same_document(engine, "https://home.example/inbox")
        .unwrap();
    h.app.pump();
    assert_eq!(h.url(&tab), "https://home.example/inbox");
    assert!(h.live(&tab).live.can_go_back);
    assert_eq!(h.live(&tab).live.new_tab_home, None);

    let (h, _, tab) = setup();
    h.app.send(HostCommand::GoBack(tab.clone()));
    h.pump_until(|h| !h.live(&tab).live.can_go_back);
    assert_eq!(h.live(&tab).live.new_tab_home, None);

    let (h, _, tab) = setup();
    let engine = h.app.engine_tab(&tab).unwrap();
    h.engine
        .load_url(engine, "https://link.example/", true)
        .unwrap();
    h.pump_until(|h| h.url(&tab) == "https://link.example/");
    assert_eq!(h.live(&tab).live.new_tab_home, None);

    let h = Harness::ready(false, false);
    h.settings(
        SettingsPatch::new()
            .set("newTabOpens", "page")
            .set("newTabUrl", home),
    );
    let (window, tab) = h.beside_sleeping_pin(|_| h.engine_opens("").0);
    let engine = h.app.engine_tab(&tab).unwrap();
    h.engine
        .set_pending_page(engine, "chrome://newtab/", true)
        .unwrap();
    h.emit_url(engine, "chrome://newtab/");
    h.pump_until(|h| {
        h.url(&tab) == home && h.live(&tab).live.new_tab_home == Some(NewTabHome::Committed)
    });
    assert!(!h.live(&tab).live.can_go_back);
    h.close_home(&window, &tab);

    let h = Harness::ready(false, false);
    h.settings(
        SettingsPatch::new()
            .set("newTabOpens", "page")
            .set("newTabUrl", home),
    );
    let (_, tab) = h.beside_sleeping_pin(|_| h.engine_opens("").0);
    let engine = h.app.engine_tab(&tab).unwrap();
    h.engine
        .set_pending_page(engine, "chrome://newtab/", true)
        .unwrap();
    h.emit_url(engine, "chrome://newtab/");
    h.pump_until(|h| {
        h.url(&tab) == home && h.live(&tab).live.new_tab_home == Some(NewTabHome::Committed)
    });
    h.engine
        .load_url(engine, "https://link.example/", true)
        .unwrap();
    h.pump_until(|h| h.url(&tab) == "https://link.example/");
    assert_eq!(h.live(&tab).live.new_tab_home, None);
}

#[test]
fn custom_about_blank_and_internal_page_homes_close_on_command_w() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let h = Harness::ready(false, false);
    h.settings(
        SettingsPatch::new()
            .set("newTabOpens", "page")
            .set("newTabUrl", "about:blank"),
    );
    let (window, tab) = h.beside_sleeping_pin(|window| {
        h.engine.defer_tab_opens(true);
        h.command_new_tab(window)
    });
    h.pump_until(|h| h.app.engine_tab(&tab).is_some());
    let engine = h.app.engine_tab(&tab).unwrap();
    assert_eq!(h.live(&tab).live.new_tab_home, Some(NewTabHome::Opening));
    h.commit(engine, "chrome://newtab/");
    h.set_page_url(engine, "chrome://newtab/", false);
    h.resync();
    h.app.pump();
    assert_eq!(h.url(&tab), "about:blank");
    assert_eq!(h.live(&tab).live.new_tab_home, Some(NewTabHome::Opening));
    h.commit(engine, "about:blank");
    h.app.pump();
    assert_eq!(h.live(&tab).live.new_tab_home, Some(NewTabHome::Committed));
    h.close_home(&window, &tab);

    let h = Harness::ready(false, false);
    h.settings(
        SettingsPatch::new()
            .set("newTabOpens", "page")
            .set("newTabUrl", "about:blank"),
    );
    let (window, tab) = h.beside_sleeping_pin(|_| h.engine_opens("chrome://newtab/").0);
    h.pump_until(|h| {
        h.url(&tab) == "about:blank"
            && h.live(&tab).live.can_go_back
            && h.live(&tab).live.new_tab_home == Some(NewTabHome::Committed)
    });
    h.close_home(&window, &tab);

    for internal in ["ardia://history", "ardia://newtab"] {
        let h = Harness::ready(false, false);
        h.settings(
            SettingsPatch::new()
                .set("newTabOpens", "page")
                .set("newTabUrl", internal),
        );
        let (window, tab) = h.beside_sleeping_pin(|window| h.command_new_tab(window));
        h.pump_until(|h| h.app.engine_tab(&tab).is_some());
        let engine = h.app.engine_tab(&tab).unwrap();
        assert_eq!(h.url(&tab), internal);
        assert_eq!(h.live(&tab).live.new_tab_home, Some(NewTabHome::Committed));
        h.commit(engine, "chrome://newtab/");
        h.set_page_url(engine, "chrome://newtab/", false);
        h.resync();
        h.app.pump();
        assert_eq!(h.url(&tab), internal);
        assert_eq!(h.live(&tab).live.new_tab_home, Some(NewTabHome::Committed));
        h.close_home(&window, &tab);

        let h = Harness::ready(false, false);
        h.settings(
            SettingsPatch::new()
                .set("newTabOpens", "page")
                .set("newTabUrl", internal),
        );
        let (window, tab) = h.beside_sleeping_pin(|_| h.engine_opens("chrome://newtab/").0);
        h.pump_until(|h| {
            h.url(&tab) == internal && h.live(&tab).live.new_tab_home == Some(NewTabHome::Committed)
        });
        assert!(!h.live(&tab).live.can_go_back);
        h.close_home(&window, &tab);
    }
}

#[test]
fn blank_split_pane_and_delayed_pinned_group_still_load_new_tab_without_home_marker() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let home = "https://home.example/";
    let h = Harness::ready(false, false);
    h.settings(
        SettingsPatch::new()
            .set("newTabOpens", "page")
            .set("newTabUrl", home),
    );
    let window = h.window();
    let base = h.active(&window);
    h.navigate(&base, "https://base.example/");
    h.app.pump();
    let pane = h
        .app
        .dispatch_action(Action::OpenSplitPane {
            window,
            side: ardia_state::splits::SplitSide::Right,
            url: None,
        })
        .unwrap()
        .tab
        .unwrap();
    h.pump_until(|h| h.app.engine_tab(&pane).is_some());
    let engine = h.app.engine_tab(&pane).unwrap();
    h.set_page_url(engine, "chrome://newtab/", false);
    h.pump_until(|h| h.url(&pane) == home);
    assert_eq!(h.live(&pane).live.new_tab_home, None);

    let h = Harness::new();
    let window = h.window();
    let seed = h.active(&window);
    h.navigate(&seed, "https://seed.example/");
    h.app.pump();
    let group = h
        .app
        .dispatch_action(Action::GroupTabs {
            tabs: vec![seed],
            name: "Pinned".into(),
            pinned: true,
        })
        .unwrap()
        .group
        .unwrap();
    let waiting = h
        .app
        .dispatch_action(Action::NewTab {
            window: window.clone(),
            tab: NewTab::default(),
        })
        .unwrap()
        .tab
        .unwrap();
    h.app
        .dispatch_action(Action::AddToGroup {
            group,
            tabs: vec![waiting.clone()],
        })
        .unwrap();
    h.app.settle_new_tab_home(&window, &waiting);
    h.arrive(true, true);
    h.pump_until(|h| h.url(&waiting) == dial_page());
    assert_eq!(h.live(&waiting).live.new_tab_home, None);
}

#[test]
fn stopping_an_inserted_new_tab_cancels_the_deferred_home_and_waiter() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    for waiting_for_list in [false, true] {
        let h = if waiting_for_list {
            Harness::new()
        } else {
            Harness::ready(false, false)
        };
        if !waiting_for_list {
            h.settings(
                SettingsPatch::new()
                    .set("newTabOpens", "page")
                    .set("newTabUrl", "https://home.example/"),
            );
        }
        let window = h.window();
        let engine_window = h.app.engine_window(&window).expect("engine window");
        let profile = h.engine.default_profile().expect("profile");
        let launch = h.active(&window);
        let logical_profile = h.live(&launch).profile_id;
        h.app.cancel_late_new_tab_home(&launch);
        assert!(!h.app.has_new_tab_waiter(&logical_profile));
        h.app.post(move |app| {
            let active = app
                .store()
                .snapshot()
                .active_tab(window.as_str())
                .map(|tab| tab.id.clone())
                .expect("active tab");
            app.send(HostCommand::StopLoading(active));
        });
        let opened = h
            .engine
            .open_tab(
                engine_window,
                ardia_engine::OpenTab {
                    url: "chrome://newtab/".into(),
                    profile,
                    foreground: true,
                    container: None,
                },
            )
            .expect("opened");
        h.app.pump();
        let tab = h.listed_as(opened).expect("listed");
        assert!(h.url(&tab).is_empty());
        assert_eq!(h.live(&tab).live.navigation, None);
        assert_eq!(h.live(&tab).live.new_tab_home, None);
        assert!(!h.app.has_new_tab_waiter(&logical_profile));
        assert!(!h.engine.calls().iter().any(|call| matches!(
            call,
            ardia_engine::mock::MockCall::Tab(call_tab, ardia_engine::TabCommand::LoadUrl { .. })
                if *call_tab == opened
        )));
    }
}

#[test]
fn a_failed_extension_list_expires_waiters_after_the_deadline_without_a_retry() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let h = Harness::new();
    let start = Instant::now();
    h.app.set_clock(move || start);
    let (window, tab, engine) = h.close_to_chromium_new_tab();
    let personal = h.live(&tab).profile_id;
    h.settle();
    assert!(h.app.has_new_tab_waiter(&personal));
    assert_eq!(
        h.live(&tab).live.new_tab_home,
        Some(NewTabHome::WaitingForExtension)
    );

    let work = h
        .app
        .dispatch_action(Action::CreateProfile {
            name: "Work".into(),
            color: None,
            icon: None,
        })
        .expect("profile")
        .profile
        .expect("profile id");
    h.app
        .dispatch_action(Action::SwitchProfile {
            window: window.clone(),
            profile: work.clone(),
        })
        .expect("switched");
    h.app.set_clock(move || start + Duration::from_secs(2));
    let work_tab = h.command_new_tab(&window);
    assert_eq!(h.live(&work_tab).profile_id, work);
    h.settle();
    assert!(h.app.has_new_tab_waiter(&personal));
    assert!(h.app.has_new_tab_waiter(&work));

    h.app.set_clock(move || start + Duration::from_millis(3100));
    h.pump_until(|h| !h.app.has_new_tab_waiter(&personal));
    assert_eq!(h.live(&tab).live.new_tab_home, None);
    assert!(h.app.has_new_tab_waiter(&work));

    h.commit(engine, &dial_page());
    h.app.pump();
    assert_eq!(h.url(&tab), dial_page());
    assert_eq!(h.live(&tab).live.new_tab_home, None);

    h.app.set_clock(move || start + Duration::from_millis(5100));
    h.pump_until(|h| !h.app.has_new_tab_waiter(&work));
    assert_eq!(h.live(&work_tab).live.new_tab_home, None);

    let event_first = Harness::new();
    let start = Instant::now();
    event_first.app.set_clock(move || start);
    let (_, tab, engine) = event_first.close_to_chromium_new_tab();
    let personal = event_first.live(&tab).profile_id;
    event_first.settle();
    assert!(event_first.app.has_new_tab_waiter(&personal));
    event_first
        .app
        .set_clock(move || start + Duration::from_millis(3100));
    event_first.commit(engine, &dial_page());
    event_first.app.pump();
    assert!(!event_first.app.has_new_tab_waiter(&personal));
    assert_eq!(event_first.url(&tab), dial_page());
    assert_eq!(event_first.live(&tab).live.new_tab_home, None);
}

#[test]
fn history_returning_to_chromiums_new_tab_is_an_ordinary_extension_visit() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let h = Harness::new();
    let (tab, engine) = h.engine_opens("chrome://newtab/");
    h.navigate(&tab, "https://ordinary.example/");
    h.pump_until(|h| h.live(&tab).live.can_go_back);
    h.app.send(HostCommand::GoBack(tab.clone()));
    h.pump_until(|h| h.url(&tab) == NEW_TAB_ADDRESS);
    h.commit(engine, &dial_page());
    h.app.pump();
    h.arrive(true, true);
    h.listed_now();
    assert_eq!(h.url(&tab), dial_page());
    assert_eq!(h.live(&tab).live.new_tab_home, None);
}

#[test]
fn reloading_the_same_home_with_unchanged_history_starts_the_close_sequence_over() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    for command in ["reload", "forceReload"] {
        let h = Harness::ready(false, false);
        h.settings(SettingsPatch::new().set("newTabUrl", "https://home.example/"));
        let (window, tab, _) = h.close_last_page_beside_pin();
        h.pump_until(|h| h.live(&tab).live.new_tab_home == Some(NewTabHome::Committed));
        let before = h.live(&tab);
        h.app.run_menu_command(command, None).unwrap();
        h.app.pump();
        let after = h.live(&tab);
        assert_eq!(after.url, before.url);
        assert_eq!(after.live.can_go_back, before.live.can_go_back);
        assert_eq!(after.live.can_go_forward, before.live.can_go_forward);
        assert!(leaves_empty_window(&h.app.store().snapshot(), &tab));
        h.app.run_menu_command("closeTab", None).unwrap();
        h.app.pump();
        assert_ne!(h.active(&window), tab);
    }
}

#[test]
fn a_home_rewriting_its_address_without_another_history_entry_still_closes() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let h = Harness::ready(false, false);
    let home = "https://home.example/";
    h.settings(SettingsPatch::new().set("newTabUrl", home));
    let (window, tab, engine) = h.close_last_page_beside_pin();
    h.pump_until(|h| h.live(&tab).live.new_tab_home == Some(NewTabHome::Committed));
    for url in [
        "https://home.example/mail/",
        "https://home.example/mail/#inbox",
    ] {
        h.set_page_url(engine, url, false);
        h.engine.emit(EngineEvent::NavigationStateChanged {
            tab: engine,
            can_go_back: false,
            can_go_forward: false,
        });
        h.app.pump();
        assert_eq!(h.url(&tab), url);
        assert_eq!(h.live(&tab).live.new_tab_home, Some(NewTabHome::Committed));
    }
    h.close_home(&window, &tab);
}

#[test]
fn another_chromium_document_retires_a_home_with_existing_history() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let h = Harness::ready(false, false);
    let (tab, engine) = h.engine_opens("https://before.example/");
    let home = "https://home.example/";
    h.engine.load_url(engine, home, true).unwrap();
    h.pump_until(|h| h.url(&tab) == home && h.live(&tab).live.can_go_back);
    h.app
        .dispatch_action(Action::UpdatePage {
            tab: tab.clone(),
            update: PageUpdate {
                new_tab_home: Some(Some(NewTabHome::Committed)),
                ..Default::default()
            },
        })
        .unwrap();
    let check = |expected| {
        let live = h.live(&tab).live;
        assert!(live.can_go_back && !live.can_go_forward);
        assert_eq!(live.new_tab_home, expected);
    };
    check(Some(NewTabHome::Committed));
    for url in [
        "https://home.example/mail",
        "https://home.example/mail#inbox",
    ] {
        h.set_page_url(engine, url, false);
        h.engine.emit(EngineEvent::NavigationStateChanged {
            tab: engine,
            can_go_back: true,
            can_go_forward: false,
        });
        h.app.pump();
        assert_eq!(h.url(&tab), url);
        check(Some(NewTabHome::Committed));
    }
    let article = "https://article.example/";
    h.engine.load_url(engine, article, true).unwrap();
    h.pump_until(|h| h.url(&tab) == article);
    check(None);
}

#[test]
fn same_batch_history_after_commit_retires_the_home_even_if_the_page_pops_back() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let home = "https://home.example/";
    for pop_back in [false, true] {
        let h = Harness::ready(false, false);
        h.settings(SettingsPatch::new().set("newTabUrl", home));
        let (window, tab) = h.beside_sleeping_pin(|window| {
            h.engine.defer_tab_opens(true);
            h.command_new_tab(window)
        });
        h.pump_until(|h| h.app.engine_tab(&tab).is_some());
        let engine = h.app.engine_tab(&tab).unwrap();
        assert_eq!(h.live(&tab).live.new_tab_home, Some(NewTabHome::Opening));
        h.engine.defer_tab_opens(false);
        h.engine.finish_tab_open(engine);
        h.emit_url(engine, "https://home.example/article");
        h.engine.emit(EngineEvent::NavigationStateChanged {
            tab: engine,
            can_go_back: true,
            can_go_forward: false,
        });
        if pop_back {
            h.engine.emit(EngineEvent::NavigationStateChanged {
                tab: engine,
                can_go_back: false,
                can_go_forward: false,
            });
        }
        h.app.pump();
        assert_eq!(h.live(&tab).live.new_tab_home, None);
        assert!(leaves_empty_window(&h.app.store().snapshot(), &tab));
        h.app.run_menu_command("closeTab", None).unwrap();
        h.app.pump();
        let replacement = h.active(&window);
        assert_ne!(replacement, tab);
        assert_eq!(h.url(&replacement), home);
    }
}

#[test]
fn an_early_link_retires_the_home_before_the_document_commits() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let h = Harness::ready(false, false);
    h.settings(SettingsPatch::new().set("newTabUrl", "https://home.example/"));
    h.engine.defer_tab_opens(true);
    let tab = h.command_new_tab(&h.window());
    h.pump_until(|h| h.app.engine_tab(&tab).is_some());
    let engine = h.app.engine_tab(&tab).unwrap();
    assert_eq!(h.live(&tab).live.new_tab_home, Some(NewTabHome::Opening));
    h.engine.emit(EngineEvent::NavigationStateChanged {
        tab: engine,
        can_go_back: true,
        can_go_forward: false,
    });
    h.engine.finish_tab_open(engine);
    h.app.pump();
    assert_eq!(h.live(&tab).live.new_tab_home, None);
}

#[test]
fn a_commit_before_the_url_ignores_an_outstanding_blank_document() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let home = "https://home.example/";
    for (backend, blank) in [
        (EngineBackend::Mac, "about:blank"),
        (EngineBackend::Mac, "chrome://newtab/"),
        (EngineBackend::Mock, "about:blank"),
        (EngineBackend::Mock, "chrome://newtab/"),
    ] {
        let h = Harness::with_backend(backend);
        h.settings(SettingsPatch::new().set("newTabUrl", home));
        h.engine.defer_tab_opens(true);
        let tab = h.command_new_tab(&h.window());
        h.pump_until(|h| h.app.engine_tab(&tab).is_some());
        let engine = h.app.engine_tab(&tab).unwrap();
        h.commit(engine, blank);
        h.set_page_url(engine, blank, false);
        h.engine.emit(EngineEvent::LoadingChanged {
            tab: engine,
            loading: false,
        });
        h.app.pump();
        assert_eq!(h.url(&tab), home);
        assert_eq!(h.live(&tab).live.new_tab_home, Some(NewTabHome::Opening));
        h.commit(engine, home);
        h.set_page_url(engine, home, true);
        h.app.pump();
        assert_eq!(h.live(&tab).live.new_tab_home, Some(NewTabHome::Committed));
        h.engine.emit(EngineEvent::LoadingChanged {
            tab: engine,
            loading: false,
        });
        h.app.pump();
        assert_eq!(h.live(&tab).live.new_tab_home, Some(NewTabHome::Committed));
        h.engine.finish_tab_open(engine);
        h.app.pump();
        assert_eq!(h.live(&tab).live.new_tab_home, Some(NewTabHome::Committed));
        h.commit(engine, home);
        h.app.pump();
        assert_eq!(h.live(&tab).live.new_tab_home, None);
    }
}

#[test]
fn following_a_link_on_the_home_page_starts_the_close_sequence_over() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let h = Harness::ready(false, false);
    h.settings(SettingsPatch::new().set("newTabUrl", "https://home.example/"));
    let (window, tab, engine) = h.close_last_page_beside_pin();
    h.pump_until(|h| {
        h.url(&tab) == "https://home.example/" && h.live(&tab).live.navigation.is_none()
    });
    assert!(!leaves_empty_window(&h.app.store().snapshot(), &tab));
    h.engine
        .load_url(engine, "https://link.example/", true)
        .unwrap();
    h.pump_until(|h| h.url(&tab) == "https://link.example/");
    assert!(h.live(&tab).live.can_go_back);
    assert!(leaves_empty_window(&h.app.store().snapshot(), &tab));
    h.app.run_menu_command("closeTab", None).unwrap();
    h.app.pump();
    assert_ne!(h.active(&window), tab);
}

#[test]
fn extension_new_tab_settings_and_window_modes() {
    let h = Harness::ready(true, true);
    let main = h.window();
    let tab = h.command_new_tab(&main);
    assert_eq!(h.url(&tab), dial_page(), "⌘T");
    assert_eq!(
        h.app.extension_new_tab_page(&main, &tab).as_deref(),
        Some(dial_page().as_str()),
        "only the extension's own new tab override counts"
    );
    let home = h.home_window();
    assert_eq!(h.url(&home), dial_page(), "a new window");
    let home_window = h.live(&home).window_id;
    assert_eq!(
        h.app.extension_new_tab_page(&home_window, &home).as_deref(),
        Some(dial_page().as_str()),
        "a new window opens on the extension's own new tab override"
    );

    let private = h
        .app
        .dispatch_action(Action::OpenWindow {
            kind: WindowKind::Incognito,
            profile: None,
            url: None,
            frame: None,
        })
        .expect("private window")
        .window
        .expect("a window");
    let choice = h.app.new_tab_home(&private);
    assert_eq!((choice.url, choice.waits), (None, false), "private window");
    assert_eq!(
        h.app.new_tab_home(&main).url.as_deref(),
        Some(dial_page().as_str())
    );
    h.settings(SettingsPatch::new().set("newTabOpens", "commandBar"));
    assert_eq!(h.app.new_tab_home(&main).url, None, "Command Bar mode");

    let disabled = Harness::ready(false, true);
    let tab = disabled.command_new_tab(&disabled.window());
    assert_eq!(disabled.url(&tab), "", "a disabled extension");
    assert_eq!(
        disabled
            .app
            .extension_new_tab_page(&disabled.window(), &tab),
        None
    );

    let cadran_url = format!("chrome-extension://{CADRAN}/app/app.html");
    for (cadran_enabled, expected) in [(true, Some(cadran_url.as_str())), (false, None)] {
        let h = Harness::new();
        h.list(true, cadran_enabled);
        h.settings(SettingsPatch::new().set("newTabUrl", cadran_url.as_str()));
        h.listed_now();
        assert_eq!(h.app.new_tab_home(&h.window()).url.as_deref(), expected);
        let tab = h.command_new_tab(&h.window());
        assert_eq!(
            h.app.extension_new_tab_page(&h.window(), &tab),
            None,
            "a typed extension address is not the extension's own new tab override"
        );
        if !cadran_enabled {
            h.settings(SettingsPatch::new().set("newTabUrl", "https://home.example/"));
            assert_eq!(
                h.app.new_tab_home(&h.window()).url.as_deref(),
                Some("https://home.example/"),
                "a web address wins"
            );
        }
    }
}

#[test]
fn a_direct_visit_to_the_override_address_shows_the_address() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let h = Harness::ready(true, true);
    let main = h.window();
    let page = h.command_new_tab(&main);
    assert_eq!(h.url(&page), dial_page());
    assert_eq!(
        h.app.extension_new_tab_page(&main, &page).as_deref(),
        Some(dial_page().as_str()),
        "⌘T opens the extension's own new tab override"
    );

    let typed = h
        .app
        .dispatch_action(Action::NewTab {
            window: main.clone(),
            tab: NewTab::default(),
        })
        .expect("a blank tab")
        .tab
        .expect("a tab");
    h.navigate(&typed, &dial_page());
    assert_eq!(h.url(&typed), dial_page());
    assert_eq!(
        h.app.extension_new_tab_page(&main, &typed),
        None,
        "typing the override address into a tab is an ordinary visit"
    );

    let opened = h
        .app
        .dispatch_action(Action::NewTab {
            window: main.clone(),
            tab: NewTab {
                url: Some(dial_page()),
                ..NewTab::default()
            },
        })
        .expect("a tab at the override address")
        .tab
        .expect("a tab");
    assert_eq!(h.url(&opened), dial_page());
    assert_eq!(
        h.app.extension_new_tab_page(&main, &opened),
        None,
        "opening the override address directly is an ordinary visit"
    );

    h.navigate(&page, "https://a.example/");
    assert_eq!(
        h.app.extension_new_tab_page(&main, &page).as_deref(),
        Some(dial_page().as_str()),
        "Back from a typed site still returns to the extension's new tab page"
    );
    h.navigate(&page, &format!("  {}  ", dial_page()));
    assert_eq!(
        h.app.extension_new_tab_page(&main, &page),
        None,
        "navigating the new tab page to its own address shows that address"
    );

    let dotted = h.command_new_tab(&main);
    assert!(h.app.extension_new_tab_page(&main, &dotted).is_some());
    h.navigate(
        &dotted,
        &format!("chrome-extension://{SPEED_DIAL}/./dial.html"),
    );
    assert_eq!(
        h.app.extension_new_tab_page(&main, &dotted),
        None,
        "an equivalent spelling of the override address is a direct visit too"
    );
}

#[test]
fn reset_pinned_tab_returns_to_the_extensions_own_new_tab_page() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let h = Harness::ready(true, true);
    let main = h.window();
    let tab = h.command_new_tab(&main);
    h.app
        .dispatch_action(Action::PinTabs {
            tabs: vec![tab.clone()],
            pin: Some(ardia_state::model::TabPin::Row),
        })
        .expect("pin");
    assert_eq!(
        h.live(&tab).pinned_url.as_deref(),
        Some(dial_page().as_str())
    );
    h.navigate(&tab, "https://a.example/");
    h.app
        .dispatch_action(Action::UpdatePage {
            tab: tab.clone(),
            update: PageUpdate {
                url: Some("https://a.example/".into()),
                ..Default::default()
            },
        })
        .expect("the site loads");
    h.app
        .dispatch_action(Action::ReturnToPinnedUrl { tab: tab.clone() })
        .expect("reset pinned tab");
    assert_eq!(
        h.app.extension_new_tab_page(&main, &tab).as_deref(),
        Some(dial_page().as_str()),
        "Reset Pinned Tab is not a typed visit to the override address"
    );
}

#[test]
fn a_changed_override_neither_hides_nor_keeps_a_direct_visit_to_the_new_page() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let h = Harness::ready(true, true);
    let main = h.window();
    let old = h.command_new_tab(&main);
    assert_eq!(h.url(&old), dial_page());

    let cadran_page = format!("chrome-extension://{CADRAN}/app/app.html");
    manifest(Path::new(&h.cadran), Some("app/app.html"));
    h.arrive(false, true);
    h.pump_until(|h| h.app.new_tab_home(&main).url.as_deref() == Some(cadran_page.as_str()));
    assert_eq!(
        h.app.extension_new_tab_page(&main, &old).as_deref(),
        Some(dial_page().as_str()),
        "the old tab remembers the page it opened, not the new override"
    );

    h.navigate(&old, &cadran_page);
    assert_eq!(
        h.app.extension_new_tab_page(&main, &old),
        None,
        "typing the new override address into the old tab is a direct visit"
    );
}

#[test]
fn evicting_a_waiter_retires_the_replacement_before_the_list_arrives() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let h = Harness::new();
    let (window, tab, _) = h.close_last_page_beside_pin();
    assert_eq!(
        h.live(&tab).live.new_tab_home,
        Some(NewTabHome::WaitingForExtension)
    );
    for _ in 0..ardia_state::new_tab_extensions::MAX_WAITERS {
        h.command_new_tab(&window);
    }
    assert_eq!(h.live(&tab).live.new_tab_home, None);
    h.arrive(true, true);
    h.listed_now();
    assert!(h.url(&tab).is_empty());
    assert_eq!(h.live(&tab).live.new_tab_home, None);
}

#[test]
fn a_moved_replacement_cannot_receive_a_delayed_extension_home() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let h = Harness::new();
    let (_, tab, _) = h.close_last_page_beside_pin();
    let state = h.app.store().snapshot();
    let listed = &state.tabs[&tab];
    assert_eq!(
        listed.live.new_tab_home,
        Some(NewTabHome::WaitingForExtension)
    );
    let container = state.profiles[&listed.profile_id].containers[0].id.clone();
    h.app
        .dispatch_action(Action::MoveTabToContainer {
            tab: tab.clone(),
            container: Some(container.clone()),
        })
        .unwrap();
    h.arrive(true, true);
    h.listed_now();
    h.app.pump();
    let listed = h.live(&tab);
    assert_eq!(listed.container_id, Some(container));
    assert!(listed.url.is_empty());
    assert_eq!(listed.live.navigation, None);
    assert_eq!(listed.live.new_tab_home, None);
}

#[test]
fn late_extension_list_settles_eligible_waiting_tabs_and_respects_deadline() {
    let h = Harness::new();
    let main = h.window();
    let first = h.home_window();
    let typed = h.home_window();
    let drafting = h.command_new_tab(&main);
    let untouched = h.command_new_tab(&main);
    let barred = h.home_window();
    let ardia_nt = h
        .app
        .dispatch_action(Action::NewTab {
            window: main.clone(),
            tab: NewTab {
                url: Some("chrome://newtab/".into()),
                ..NewTab::default()
            },
        })
        .expect("new tab")
        .tab
        .expect("a tab");
    assert_eq!(h.url(&first), "", "no list yet: the New Tab page");
    h.app.cancel_late_new_tab_home(&drafting);
    h.navigate(&typed, "https://typed.example/");
    let barred_window = h.live(&barred).window_id;
    h.pump_until(|h| h.app.engine_tab(&barred).is_some());
    h.set_page_url(
        h.app.engine_tab(&barred).unwrap(),
        "chrome://newtab/",
        false,
    );
    h.app.pump();
    assert_eq!(
        h.live(&barred).live.new_tab_home,
        Some(NewTabHome::WaitingForExtension)
    );
    h.app
        .dispatch_action(Action::SetCommandBar {
            window: barred_window,
            state: CommandBarState {
                open: true,
                initial_text: String::new(),
                new_tab: None,
                placement: CommandBarPlacementState::Centred,
            },
        })
        .expect("bar");
    h.settle();
    assert_eq!(h.url(&ardia_nt), NEW_TAB_ADDRESS);
    h.app.settle_new_tab_home(&main, &ardia_nt);
    h.settle();
    h.arrive(true, true);
    h.pump_until(|h| h.url(&first) == dial_page() && h.url(&ardia_nt) == dial_page());
    h.settle();
    assert_eq!(h.url(&typed), "https://typed.example/");
    assert_eq!(h.url(&drafting), "");
    assert_eq!(h.url(&barred), "");
    assert_eq!(h.live(&barred).live.new_tab_home, None);
    assert_eq!(h.url(&untouched), dial_page());

    let late = Harness::new();
    let start = Instant::now();
    late.app.set_clock(move || start);
    let (_, stale, _) = late.close_last_page_beside_pin();
    assert_eq!(
        late.live(&stale).live.new_tab_home,
        Some(NewTabHome::WaitingForExtension)
    );
    late.app
        .set_clock(move || start + Duration::from_millis(3100));
    late.arrive(true, true);
    late.listed_now();
    assert_eq!(late.url(&stale), "");
    assert_eq!(late.live(&stale).live.new_tab_home, None);
}

#[test]
fn extension_new_tab_pages_are_counted_hourly() {
    let _scope = ardia_telemetry::scope::isolated();
    let dir = tempfile::tempdir().expect("dir");
    std::fs::write(
        dir.path().join("telemetry.json"),
        json!({"version": 2, "sharing": true, "installId": "11111111-2222-4333-8444-555555555555", "decidedAt": 1, "askDoneAt": 1, "lastVersion": "9.9.9", "lastBuild": "gpui"}).to_string(),
    )
    .expect("doc");
    let _session = ardia_telemetry::start(ardia_telemetry::Config {
        data_dir: dir.path().to_path_buf(),
        info: ardia_telemetry::AppInfo {
            isolated: true,
            ..ardia_telemetry::AppInfo::default()
        },
        url: None,
        poster: None,
        continuing: false,
        launch_props: serde_json::Map::new(),
    });
    let consent = ardia_telemetry::consent_now();
    assert!(consent.is_some());
    let h = Harness::new();
    let first = h.home_window();
    h.settle();
    h.arrive(true, true);
    h.pump_until(|h| h.url(&first) == dial_page());
    let window = h.window();
    h.command_new_tab(&window);
    let url = format!("chrome-extension://{CADRAN}/app/app.html");
    h.settings(SettingsPatch::new().set("newTabUrl", url.as_str()));
    h.command_new_tab(&window);
    let fields = ardia_telemetry::counts::take(consent.as_ref());
    assert_eq!(
        fields.get("new_tab_extension_overrides"),
        Some(&json!(3)),
        "{fields:?}"
    );
    assert_eq!(
        fields.get("new_tab_extension_addresses"),
        Some(&json!(1)),
        "{fields:?}"
    );
    ardia_telemetry::client::stop();
}

#[test]
fn the_launch_window_and_a_fresh_dock_window_follow_the_extension_page() {
    let h = Harness::new();
    let launch = h.window();
    let first = h.active(&launch);
    assert_eq!(h.url(&first), "");
    h.settle();
    h.arrive(true, true);
    h.pump_until(|h| h.url(&first) == dial_page());
    h.app
        .dispatch_action(Action::CloseWindow { window: launch })
        .expect("close");
    h.app
        .dispatch_action(Action::ClearRecentlyClosed { window: None })
        .expect("forget");
    h.settle();
    h.engine.emit(EngineEvent::DockReopen);
    h.pump_until(|h| h.app.take_effects().contains(&ShellEffect::DockReopened));
    h.app.dock_clicked(false, || false);
    h.pump_until(|h| !h.app.store().snapshot().window_order.is_empty());
    let reopened = h
        .app
        .store()
        .snapshot()
        .window_order
        .last()
        .cloned()
        .expect("a window");
    assert_eq!(h.url(&h.active(&reopened)), dial_page());
}

#[test]
fn engine_opened_and_navigated_chromium_new_tab_targets_resolve_properly() {
    let h = Harness::ready(false, true);
    let (blank, blank_et) = h.engine_opens("chrome://newtab/");
    h.settle();
    assert_eq!(h.url(&blank), "");
    assert_eq!(h.live(&blank).live.new_tab_home, None);
    assert_eq!(h.title(&blank), "New Tab");
    h.emit_url(blank_et, "chrome://newtab/");
    h.settle();
    assert_eq!(h.url(&blank), "");
    h.resync();
    h.settle();
    assert_eq!(
        (
            h.url(&blank).as_str(),
            h.title(&blank).as_str(),
            h.live(&blank).title.as_str()
        ),
        ("", "New Tab", "")
    );

    let (page, page_et) = h.engine_opens("https://a.example/");
    h.settle();
    h.engine.emit(EngineEvent::ShownTitleChanged {
        tab: page_et,
        title: "New Tab".into(),
        url: "chrome://newtab/".into(),
    });
    h.settle();
    assert_eq!(h.title(&page), "a.example");
    h.set_page_url(page_et, "chrome://newtab/", false);
    h.pump_until(|h| h.url(&page) == NEW_TAB_ADDRESS);
    assert_eq!(h.app.internal_page_of(&page), Some(InternalPage::NewTab));
    assert_eq!(h.title(&page), "New Tab");

    let (typed_nt, _) = h.engine_opens("https://a.example/");
    h.navigate(&typed_nt, "chrome://newtab");
    h.pump_until(|h| h.url(&typed_nt) == NEW_TAB_ADDRESS);
    assert_eq!(
        h.app.internal_page_of(&typed_nt),
        Some(InternalPage::NewTab)
    );

    let (unfinished, unfinished_et) = h.engine_opens("https://a.example/");
    h.set_page_url(unfinished_et, "chrome://newtab/", false);
    h.pump_until(|h| h.url(&unfinished) == NEW_TAB_ADDRESS);
    h.app
        .store()
        .dispatch(Action::Navigate {
            tab: unfinished.clone(),
            input: "https://b.example/".into(),
        })
        .expect("navigate");
    assert!(h.live(&unfinished).live.navigation.is_some());
    h.emit_url(unfinished_et, "chrome://newtab/");
    h.settle();
    assert_eq!(h.live(&unfinished).live.navigation, None);
    assert_eq!(h.url(&unfinished), NEW_TAB_ADDRESS);
    assert_eq!(
        h.app.internal_page_of(&unfinished),
        Some(InternalPage::NewTab)
    );

    let (custom_home, custom_et) = h.engine_opens("https://home.example/");
    h.settings(SettingsPatch::new().set("newTabUrl", "https://home.example/"));
    h.settle();
    let (opened_custom, _) = h.engine_opens("chrome://newtab/");
    h.pump_until(|h| h.url(&opened_custom) == "https://home.example/");
    h.set_page_url(custom_et, "chrome://newtab/", false);
    h.pump_until(|h| h.url(&custom_home) != "https://home.example/");
    assert_eq!(h.url(&custom_home), NEW_TAB_ADDRESS);
}

#[test]
fn engine_opened_blank_link_and_resync_tabs_open_the_extensions_page() {
    let h = Harness::ready(true, true);
    let (upper, _) = h.engine_opens("CHROME://NEWTAB");
    h.pump_until(|h| h.url(&upper) == dial_page());

    let cmd = h.command_new_tab(&h.window());
    assert_eq!(h.url(&cmd), dial_page());
    h.pump_until(|h| h.app.engine_tab(&cmd).is_some());
    let cmd_et = h.app.engine_tab(&cmd).expect("engine tab");
    h.emit_url(cmd_et, "chrome://newtab/");
    h.settle();
    assert_eq!(h.url(&cmd), dial_page());

    let (_, opener) = h.engine_opens("https://a.example/");
    let engine_win = h.app.engine_window(&h.window()).expect("engine window");
    let link = h
        .engine
        .simulate_link_tab(engine_win, opener, "foreground_tab")
        .expect("link tab");
    h.settle();
    h.set_page_url(link, "chrome://newtab/", false);
    h.pump_until(|h| h.listed_as(link).is_some());
    let link_tab = h.listed_as(link).expect("listed");
    h.pump_until(|h| h.url(&link_tab) == dial_page());

    for mode in ["url", "resync", "commit_before_url"] {
        let (blank, blank_et) = h.engine_opens("");
        h.settle();
        assert_eq!(h.url(&blank), "");
        h.engine
            .set_page(blank_et, "chrome://newtab/", false)
            .expect("page");
        match mode {
            "url" => h.emit_url(blank_et, "chrome://newtab/"),
            "resync" => h.resync(),
            _ => {
                h.commit(blank_et, "chrome://newtab/");
                h.emit_url(blank_et, "chrome://newtab/");
            }
        }
        h.pump_until(|h| h.url(&blank) == dial_page());
    }
}

#[test]
fn back_forward_history_and_batch_flags_across_chromiums_new_tab_page() {
    let h = Harness::ready(false, true);
    let (tab, engine_tab) = h.engine_opens("chrome://newtab/");
    h.settle();
    assert_eq!(h.url(&tab), "");
    h.navigate(&tab, "https://a.example/");
    h.pump_until(|h| h.url(&tab) == "https://a.example/" && h.live(&tab).live.can_go_back);
    h.engine.emit(EngineEvent::PageMessage {
        tab: engine_tab,
        message: ardia_engine::PageMessage {
            kind: "theme".into(),
            json: serde_json::json!({ "color": "#00FF00", "source": "header" }).to_string(),
            frame_id: "1:1".into(),
            main_frame: true,
            origin: Some("https://a.example".into()),
        },
    });
    h.engine.emit(EngineEvent::ThemeColorChanged {
        tab: engine_tab,
        color: Some("#ff0000".into()),
    });
    let uses_page_tint = ardia_platform::OsKind::current().is_mac();
    let sampled = if uses_page_tint { "#00FF00" } else { "#FF0000" };
    let shown = |h: &Harness| h.live(&tab).live.theme_color.map(|c| c.to_hex_rgb());
    h.pump_until(|h| shown(h).as_deref() == Some(sampled));
    h.settle();
    assert_eq!(
        shown(&h).as_deref(),
        Some(sampled),
        "on a Mac a web page's toolbar keeps what its page script sampled, even when Chromium's theme-color lands after it"
    );
    h.app.send(HostCommand::GoBack(tab.clone()));
    h.pump_until(|h| h.url(&tab) == NEW_TAB_ADDRESS);
    h.settle();
    let back = h.live(&tab);
    assert_eq!(back.display_title(), "New Tab");
    assert_eq!(back.favicon, None);
    assert_eq!(back.live.theme_color, None);
    assert!(back.live.can_go_forward);
    assert!(!back.live.can_go_back);
    assert_eq!(h.app.internal_page_of(&tab), Some(InternalPage::NewTab));
    h.app.send(HostCommand::GoForward(tab.clone()));
    h.pump_until(|h| h.url(&tab) == "https://a.example/");
    h.settle();
    let forward = h.live(&tab);
    assert_eq!(forward.display_title(), "a.example");
    assert!(forward.live.can_go_back);
    assert!(!forward.live.can_go_forward);
    h.app.send(HostCommand::GoBack(tab.clone()));
    h.pump_until(|h| h.url(&tab) == NEW_TAB_ADDRESS);

    let (tinted, tinted_et) = h.engine_opens("https://a.example/");
    h.settle();
    h.engine.emit(EngineEvent::PageMessage {
        tab: tinted_et,
        message: ardia_engine::PageMessage {
            kind: "theme".into(),
            json: serde_json::json!({ "color": "#010409", "source": "header" }).to_string(),
            frame_id: "1:1".into(),
            main_frame: true,
            origin: Some("https://a.example".into()),
        },
    });
    h.pump_until(|h| {
        h.live(&tinted)
            .live
            .theme_color
            .map(|c| c.to_hex_rgb())
            .as_deref()
            == Some("#010409")
    });
    h.commit(tinted_et, "https://b.example/doc.pdf");
    h.settle();
    if uses_page_tint {
        assert_eq!(
            h.live(&tinted)
                .live
                .theme_color
                .map(|c| c.to_hex_rgb())
                .as_deref(),
            Some("#010409"),
            "commit holds the previous tint while the next page loads instead of flashing to the profile colour"
        );
    }
    h.engine.emit(EngineEvent::LoadingChanged {
        tab: tinted_et,
        loading: false,
    });
    h.settle();
    if uses_page_tint {
        assert_eq!(
            h.live(&tinted).live.theme_color,
            None,
            "when the next page finishes loading with no page-script sample, the stale tint is cleared"
        );
    }

    let (hist, hist_et) = h.engine_opens("chrome://newtab/");
    h.settle();
    h.navigate(&hist, "ardia://history");
    h.pump_until(|h| h.url(&hist) == "ardia://history");
    h.resync();
    h.settle();
    assert_eq!(h.url(&hist), "ardia://history");
    h.emit_url(hist_et, "chrome://newtab/");
    h.settle();
    assert_eq!(h.url(&hist), "ardia://history");

    let (batch, batch_et) = h.engine_opens("https://a.example/");
    h.set_page_url(batch_et, "chrome://newtab/", false);
    h.pump_until(|h| h.url(&batch) == NEW_TAB_ADDRESS);
    h.settle();
    assert!(!h.live(&batch).live.can_go_back);
    h.set_page_url(batch_et, "https://b.example/", false);
    h.engine.emit(EngineEvent::NavigationStateChanged {
        tab: batch_et,
        can_go_back: true,
        can_go_forward: false,
    });
    h.settle();
    assert_eq!(h.url(&batch), "https://b.example/");
    assert!(h.live(&batch).live.can_go_back);
}

#[test]
fn a_tab_the_engine_opens_follows_its_own_profiles_new_tab_page() {
    let h = Harness::new();
    let first_folder: Arc<Mutex<Option<String>>> = Arc::default();
    let (dial, cadran) = (h.dial.clone(), h.cadran.clone());
    let seen = Arc::clone(&first_folder);
    h.engine
        .set_service_handler("ac_extensions_list", move |folder, _| {
            let personal = seen.lock().get_or_insert_with(|| folder.to_owned()) == folder;
            Ok(json!({"extensions": [
                {"id": SPEED_DIAL, "name": "Speed Dial", "enabled": personal, "path": dial},
                {"id": CADRAN, "name": "Cadran", "enabled": true, "path": cadran},
            ]}))
        });
    h.listed_now();
    let window = h.window();
    let personal = h
        .app
        .store()
        .snapshot()
        .window(window.as_str())
        .unwrap()
        .profile_id
        .clone();
    let work = h
        .app
        .dispatch_action(Action::CreateProfile {
            name: "Work".into(),
            color: None,
            icon: None,
        })
        .expect("profile")
        .profile
        .expect("profile id");
    h.app
        .dispatch_action(Action::SwitchProfile {
            window: window.clone(),
            profile: work.clone(),
        })
        .expect("switched");
    h.listed_now();
    assert_eq!(h.app.new_tab_home(&window).url, None);
    let (tab, _) = h.engine_opens_in("chrome://newtab/", false);
    assert_eq!(h.live(&tab).profile_id, personal);
    assert_eq!(
        h.app
            .store()
            .snapshot()
            .window(window.as_str())
            .map(|w| w.profile_id.clone()),
        Some(work)
    );
    h.pump_until(|h| h.url(&tab) == dial_page());
}

#[test]
fn extension_override_history_commits_and_resync_preserve_extension_state() {
    let h = Harness::ready(true, true);
    let own_icon = format!("chrome-extension://{SPEED_DIAL}/icon.png");

    let (tab, et) = h.engine_opens(&dial_page());
    h.set_page_url(et, "https://a.example/", false);
    h.pump_until(|h| h.url(&tab) == "https://a.example/");
    h.engine.emit(EngineEvent::TitleChanged {
        tab: et,
        title: "A".into(),
    });
    h.pump_until(|h| h.live(&tab).title == "A");
    h.set_store_look(&tab, "data:image/png;base64,AA==", "#ff0000");
    h.engine
        .set_page_look(et, Some("https://a.example/favicon.ico"), Some("#00ff00"))
        .expect("stale look");
    h.set_page_url(et, "chrome://newtab/", true);
    h.pump_until(|h| h.url(&tab) != "https://a.example/");
    assert_eq!(h.url(&tab), dial_page());
    let shown = h.live(&tab);
    assert_eq!(shown.title, SPEED_DIAL);
    assert!(shown.live.loading);
    assert_eq!(shown.favicon, None);
    assert_eq!(shown.live.theme_color, None);
    assert_eq!(shown.live.icon_theme, None);

    let (tab, et) = h.engine_opens("https://a.example/");
    h.set_page_url(et, "chrome://newtab/", true);
    h.pump_until(|h| h.url(&tab) == NEW_TAB_ADDRESS);
    h.engine
        .set_page_look(et, Some(&own_icon), None)
        .expect("icon");
    h.commit(et, &dial_page());
    h.pump_until(|h| h.url(&tab) == dial_page());
    assert_eq!(h.live(&tab).favicon.as_deref(), Some(own_icon.as_str()));
    h.engine.emit(EngineEvent::TitleChanged {
        tab: et,
        title: "Speed Dial".into(),
    });
    h.pump_until(|h| h.live(&tab).title == "Speed Dial");

    let options = format!("chrome-extension://{SPEED_DIAL}/options.html");
    let (tab, et) = h.engine_opens(&options);
    assert_eq!(h.url(&tab), options);
    h.set_page_url(et, "chrome://newtab/", true);
    h.settle();
    assert_eq!(h.url(&tab), options);
    h.commit(et, "chrome://newtab/");
    h.pump_until(|h| h.url(&tab) == NEW_TAB_ADDRESS);
    assert_eq!(h.app.internal_page_of(&tab), Some(InternalPage::NewTab));

    let (tab, et) = h.engine_opens("https://a.example/");
    h.engine
        .set_page(et, "chrome://newtab/", true)
        .expect("page");
    h.commit(et, &dial_page());
    h.pump_until(|h| h.url(&tab) == dial_page());
    h.emit_url(et, "chrome://newtab/");
    h.settle();
    assert_eq!(h.url(&tab), dial_page());
    h.engine.emit(EngineEvent::TitleChanged {
        tab: et,
        title: "Speed Dial".into(),
    });
    h.engine.emit(EngineEvent::FaviconChanged {
        tab: et,
        url: Some(own_icon.clone()),
    });
    h.engine.emit(EngineEvent::ThemeColorChanged {
        tab: et,
        color: Some("#0000ff".into()),
    });
    assert!(h.live(&tab).live.loading);
    h.engine.emit(EngineEvent::LoadingChanged {
        tab: et,
        loading: false,
    });
    h.engine.emit(EngineEvent::ProgressChanged {
        tab: et,
        progress: 0.5,
    });
    h.pump_until(|h| h.live(&tab).title == "Speed Dial");
    h.settle();
    let shown = h.live(&tab);
    assert_eq!(shown.url, dial_page());
    assert_eq!(shown.favicon.as_deref(), Some(own_icon.as_str()));
    assert!(shown.live.theme_color.is_some());
    assert!(!shown.live.loading);
    assert!((shown.live.progress - 0.5).abs() < 1e-6);

    let cadran_opts = format!("chrome-extension://{CADRAN}/options.html");
    let (tab, et) = h.engine_opens(&cadran_opts);
    h.set_store_look(
        &tab,
        &format!("chrome-extension://{CADRAN}/icon.png"),
        "#ff0000",
    );
    h.set_page_url(et, "chrome://newtab/", true);
    h.settle();
    assert_eq!(h.url(&tab), cadran_opts);
    h.commit(et, &dial_page());
    h.pump_until(|h| h.url(&tab) == dial_page());
    let shown = h.live(&tab);
    assert_eq!(shown.favicon, None);
    assert_eq!(shown.live.theme_color, None);

    let (tab, et) = h.engine_opens(&dial_page());
    h.settle();
    h.engine
        .set_page(et, "chrome://newtab/", true)
        .expect("page");
    h.engine.set_progress(et, 0.25).expect("progress");
    h.resync();
    h.settle();
    let shown = h.live(&tab);
    assert_eq!(shown.url, dial_page());
    assert!(shown.live.loading);
    assert!((shown.live.progress - 0.25).abs() < 1e-6);
}
