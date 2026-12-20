use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use ardia_engine::mock::MockCall;
use ardia_engine::{BrowserEngine, EngineEvent, EngineTabId, MockBrowserEngine, WindowCommand};
use ardia_state::actions::Action;
use ardia_state::ids::IdGen;
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::WindowKind;
use ardia_state::{TabId, WindowId};
use parking_lot::Mutex;
use serde_json::{Value, json};

use crate::control_events::{Writer, closed, connected};
use crate::coordinator::{AppCoordinator, CoordinatorConfig};

static NEXT: AtomicU64 = AtomicU64::new(7_400_000);

const HOOKS: &str = r#"{"hooks": [
    {"name": "Ask", "on": "tab.opening", "match": ["*://ask.test/*"], "run": ["/bin/cat"]}
]}"#;

const ASKED: &str = "https://ask.test/go";
const REWRITTEN: &str = "https://example.com/rewritten";
const PATIENCE: Duration = Duration::from_secs(10);

struct Lines(Arc<Mutex<Vec<u8>>>);

impl Write for Lines {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

static ONE_MOUSE: Mutex<()> = Mutex::new(());

struct Fixture {
    _quiet: Option<ardia_telemetry::counts::CountingNothing>,
    app: Arc<AppCoordinator>,
    engine: Arc<MockBrowserEngine>,
    data: PathBuf,
    buffer: Arc<Mutex<Vec<u8>>>,
    connection: u64,
    hooks: Value,
    holds_questions: bool,
    _mouse: parking_lot::MutexGuard<'static, ()>,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let mouse = ONE_MOUSE.lock();
        let hooks: Value = serde_json::from_str(HOOKS).expect("hooks");
        let data = std::env::temp_dir().join(format!(
            "feng3-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&data);
        std::fs::create_dir_all(data.join("config")).expect("config dir");
        std::fs::write(data.join("config/hooks.json"), hooks.to_string()).expect("hooks");
        let mut approvals = ardia_state::automation_rules::Approvals::default();
        for hook in ardia_state::automation_rules::parse_hooks_document(&hooks).hooks {
            if let Some(rule) = ardia_state::automation_rules::approval_for(&hook) {
                approvals.approve(rule, 1.0);
            }
        }
        std::fs::write(
            data.join(ardia_state::automation_rules::APPROVALS_DOC),
            approvals.to_value().to_string(),
        )
        .expect("approvals");
        let store = Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(
            "feng3",
        )));
        let engine = Arc::new(MockBrowserEngine::started());
        let dyn_engine: Arc<dyn BrowserEngine> = engine.clone();
        let app = AppCoordinator::new(
            store,
            dyn_engine,
            CoordinatorConfig {
                data_dir: Some(data.clone()),
                scratch: true,
                ..CoordinatorConfig::default()
            },
        );
        app.set_waker(|| {});
        app.start();
        let fixture = Self {
            _quiet: crate::telemetry::test_client::quiet_unless_counting(),
            app,
            engine,
            data,
            buffer: Arc::new(Mutex::new(Vec::new())),
            connection: NEXT.fetch_add(1, Ordering::Relaxed),
            hooks,
            holds_questions: false,
            _mouse: mouse,
        };
        fixture.pump();
        let writer: Writer = Arc::new(Mutex::new(Box::new(Lines(fixture.buffer.clone()))));
        connected(fixture.connection, writer);
        fixture
            .app
            .control_subscribe(
                fixture.connection,
                &json!({"events": ["tab.navigated"], "hooks": fixture.hooks["hooks"]}),
            )
            .expect("subscribed");
        fixture.pump();
        fixture
    }

    fn answering(name: &str) -> Self {
        let mut fixture = Self::new(name);
        let held = Instant::now();
        fixture.app.set_clock(move || held);
        fixture.holds_questions = true;
        fixture
    }

    fn pump(&self) {
        for _ in 0..12 {
            if self.app.pump().rounds == 0 && self.app.poll_parked() == 0 {
                break;
            }
        }
    }

    fn decides(&self) -> Vec<Value> {
        String::from_utf8_lossy(&self.buffer.lock())
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|l| l.get("decide").is_some() && l.get("event").is_some())
            .collect()
    }

    fn until(&self, within: Duration, done: impl Fn() -> bool) -> bool {
        let until = Instant::now() + within;
        loop {
            self.pump();
            if done() {
                return true;
            }
            if Instant::now() > until {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn until_answering(
        &self,
        answer: impl Fn(&Value) -> Value,
        within: Duration,
        done: impl Fn() -> bool,
    ) -> bool {
        assert!(
            self.holds_questions,
            "a test that answers hook questions starts from Fixture::answering, whose held clock keeps each question open until it is answered"
        );
        let answered = std::cell::Cell::new(0);
        self.until(within, || {
            let decides = self.decides();
            for asked in decides.iter().skip(answered.get()) {
                let _ = crate::control_decide::answer(
                    self.connection,
                    &json!({"decide": asked["decide"], "answer": answer(asked)}),
                );
            }
            answered.set(decides.len());
            done()
        })
    }

    fn window_of(&self, kind: WindowKind) -> WindowId {
        let state = self.app.store().snapshot();
        state
            .window_order
            .iter()
            .find(|w| state.window(w.as_str()).is_some_and(|w| w.kind == kind))
            .cloned()
            .expect("a window of that kind")
    }

    fn active_in(&self, window: &WindowId) -> TabId {
        let state = self.app.store().snapshot();
        state.active_tab(window.as_str()).expect("a tab").id.clone()
    }

    fn url_of(&self, tab: &TabId) -> String {
        self.app
            .store()
            .snapshot()
            .tab(tab.as_str())
            .map(|t| t.url.clone())
            .unwrap_or_default()
    }

    fn click_link_from(&self, opener: &TabId) -> EngineTabId {
        let state = self.app.store().snapshot();
        let window = state.tab(opener.as_str()).expect("tab").window_id.clone();
        let engine_window = self.app.engine_window(&window).expect("engine window");
        let engine_opener = self.app.engine_tab(opener).expect("engine tab");
        crate::peek_links::note_mouse_up(0, Instant::now());
        self.engine
            .simulate_page_message(
                engine_opener,
                "newTabLink",
                &json!({ "url": ASKED }).to_string(),
                "",
                true,
            )
            .expect("the page notes the clicked link");
        let link = self
            .engine
            .simulate_link_tab(engine_window, engine_opener, "foreground_tab")
            .expect("link tab");
        self.engine.set_page(link, ASKED, false).expect("page");
        self.engine.emit(EngineEvent::UrlChanged {
            tab: link,
            url: ASKED.into(),
        });
        link
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        closed(self.connection);
        let _ = std::fs::remove_dir_all(&self.data);
    }
}

fn rewrite_links_only(asked: &Value) -> Value {
    if asked["data"]["via"] == "link" {
        json!({ "url": REWRITTEN })
    } else {
        Value::Null
    }
}

#[test]
fn little_ardia_keeps_a_rewritten_link_it_opens_in_place() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let f = Fixture::answering("in-place");
    let opens_in_place = |on: bool| {
        f.app
            .dispatch_action(Action::UpdateSettings {
                patch: SettingsPatch::new().set("littleArdiaOpensNewTabLinks", on),
                from_sync: false,
            })
            .expect("settings");
    };
    opens_in_place(false);
    f.app
        .dispatch_action(Action::OpenWindow {
            kind: WindowKind::LittleArdia,
            profile: None,
            url: Some("https://a.example/page".into()),
            frame: None,
        })
        .expect("little ardia");
    f.pump();
    let little = f.window_of(WindowKind::LittleArdia);
    let opener = f.active_in(&little);
    assert!(f.until(Duration::from_secs(2), || {
        f.app.engine_tab(&opener).is_some()
    }));
    let link = f.click_link_from(&opener);
    assert!(f.until(Duration::from_secs(2), || !f.decides().is_empty()));
    opens_in_place(true);
    crate::peek_links::note_mouse_up(0, Instant::now());
    assert!(
        f.until_answering(rewrite_links_only, PATIENCE, || f.url_of(&opener)
            == REWRITTEN),
        "the page went to {} after asking {:?}",
        f.url_of(&opener),
        f.decides()
            .iter()
            .map(|d| d["data"]["via"].clone())
            .collect::<Vec<_>>()
    );
    assert!(f.app.state_tab(link).is_none());
}

#[test]
fn a_waiting_click_keeps_its_origin_if_the_opener_moves_to_a_shared_profile() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let f = Fixture::answering("link-origin");
    f.app
        .dispatch_action(Action::UpdateSettings {
            patch: SettingsPatch::new().set("newTabLinksOpenIn", "peek"),
            from_sync: false,
        })
        .expect("settings");
    let main = f.window_of(WindowKind::Main);
    let personal = ardia_state::ProfileId::default_profile();
    let work = f
        .app
        .dispatch_action(Action::CreateProfile {
            name: "Work".into(),
            color: None,
            icon: None,
        })
        .expect("create profile")
        .profile
        .expect("profile");
    f.app
        .dispatch_action(Action::ShareProfileData {
            profile: work.clone(),
            with: personal.clone(),
        })
        .expect("share data");
    let opener = page_opener(&f);
    let link = f.click_link_from(&opener);
    assert!(f.until(Duration::from_secs(2), || {
        f.decides()
            .iter()
            .any(|request| request["data"]["via"] == "link")
    }));
    f.app
        .dispatch_action(Action::MoveTabsToProfile {
            tabs: vec![opener.clone()],
            profile: work.clone(),
            before: None,
            background: false,
        })
        .expect("move source to Work");
    assert_eq!(f.app.store().snapshot().tabs[&opener].profile_id, work);
    crate::peek_links::note_mouse_up(0, Instant::now());
    let offering = crate::race_lab::offer_webkit();
    let shown = f.until_answering(rewrite_links_only, PATIENCE, || {
        f.app.state_tab(link).is_some()
    });
    drop(offering);
    assert!(shown);
    let state = f.app.store().snapshot();
    let listed = &state.tabs[&f.app.state_tab(link).expect("listed tab")];
    assert_eq!(listed.profile_id, personal);
    assert_eq!(listed.window_id, main);
    assert!(!listed.live.peek);
    assert_eq!(
        listed.page.made_by,
        Some(ardia_state::model::PageEngine::Chromium)
    );
    assert_eq!(state.windows[&main].profile_id, work);
}

#[test]
fn a_waiting_click_does_not_replace_the_peek_in_the_space_now_showing() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let f = Fixture::answering("link-peek-profile");
    f.app
        .dispatch_action(Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("newTabLinksOpenIn", "peek")
                .set("cmdClickCreatesTabGroup", true),
            from_sync: false,
        })
        .expect("settings");
    let main = f.window_of(WindowKind::Main);
    let work = f
        .app
        .dispatch_action(Action::CreateProfile {
            name: "Work".into(),
            color: None,
            icon: None,
        })
        .expect("create profile")
        .profile
        .expect("profile");
    let opener = page_opener(&f);
    let link = f.click_link_from(&opener);
    assert!(f.until(Duration::from_secs(2), || {
        f.decides()
            .iter()
            .any(|request| request["data"]["via"] == "link")
    }));
    f.app
        .dispatch_action(Action::SwitchProfile {
            window: main.clone(),
            profile: work.clone(),
        })
        .expect("switch to Work");
    let peek = f
        .app
        .dispatch_action(Action::OpenPeek {
            window: main.clone(),
            url: "https://work.example/peek".into(),
            source: None,
        })
        .expect("Work Peek")
        .tab
        .expect("peek tab");
    crate::peek_links::note_mouse_up(0, Instant::now());
    let offering = crate::race_lab::offer_webkit();
    let shown = f.until_answering(rewrite_links_only, PATIENCE, || {
        f.app.state_tab(link).is_some()
    });
    drop(offering);
    assert!(shown);
    let state = f.app.store().snapshot();
    let listed = &state.tabs[&f.app.state_tab(link).expect("listed tab")];
    assert_eq!(listed.profile_id, state.tabs[&opener].profile_id);
    assert_eq!(listed.window_id, main);
    assert!(!listed.live.peek);
    assert!(state.group_of(listed.id.as_str()).is_none());
    assert_eq!(
        listed.page.made_by,
        Some(ardia_state::model::PageEngine::Chromium)
    );
    assert_eq!(state.windows[&main].profile_id, work);
    assert_eq!(
        state.windows[&main]
            .chrome
            .peek
            .as_ref()
            .map(|card| &card.tab_id),
        Some(&peek)
    );
}

#[test]
fn a_rewritten_link_that_opens_little_ardia_loads_the_rewrite_there() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let f = Fixture::answering("stray");
    f.app
        .dispatch_action(Action::UpdateSettings {
            patch: SettingsPatch::new().set("newTabLinksOpenIn", "littleArdia"),
            from_sync: false,
        })
        .expect("settings");
    let main = f.window_of(WindowKind::Main);
    let opener = f.active_in(&main);
    f.app
        .dispatch_action(Action::Navigate {
            tab: opener.clone(),
            input: "https://a.example/page".into(),
        })
        .expect("navigate");
    assert!(f.until(Duration::from_secs(2), || {
        f.app.engine_tab(&opener).is_some()
    }));
    let link = f.click_link_from(&opener);
    let shown = || {
        f.app.state_tab(link).is_some_and(|tab| {
            f.url_of(&tab) == REWRITTEN
                && f.engine
                    .tab_info(link)
                    .is_ok_and(|info| info.url == REWRITTEN)
        })
    };
    assert!(
        f.until_answering(rewrite_links_only, PATIENCE, shown),
        "Little Ardia shows {:?} and loads {:?}",
        f.app.state_tab(link).map(|tab| f.url_of(&tab)),
        f.engine.tab_info(link).map(|info| info.url)
    );
    let little = f.window_of(WindowKind::LittleArdia);
    assert_eq!(f.app.state_tab(link).as_ref(), Some(&f.active_in(&little)));
}

#[test]
fn a_container_pages_link_in_little_ardia_keeps_the_container() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let f = Fixture::new("stray");
    f.app
        .dispatch_action(Action::UpdateSettings {
            patch: SettingsPatch::new().set("newTabLinksOpenIn", "littleArdia"),
            from_sync: false,
        })
        .expect("settings");
    let main = f.window_of(WindowKind::Main);
    let opener = f.active_in(&main);
    let state = f.app.store().snapshot();
    let profile = state
        .tab(opener.as_str())
        .expect("opener")
        .profile_id
        .clone();
    let work = state.profiles[&profile].containers[1].id.clone();
    f.app
        .dispatch_action(Action::MoveTabToContainer {
            tab: opener.clone(),
            container: Some(work.clone()),
        })
        .expect("move");
    f.app
        .dispatch_action(Action::Navigate {
            tab: opener.clone(),
            input: "https://a.example/page".into(),
        })
        .expect("navigate");
    assert!(f.until(Duration::from_secs(2), || {
        f.app.engine_tab(&opener).is_some()
    }));
    let link = f.click_link_from(&opener);
    assert!(f.until(Duration::from_secs(2), || {
        f.app.state_tab(link).is_some()
    }));
    let listed = f.app.state_tab(link).expect("the link's tab");
    assert_eq!(
        f.app.store().snapshot().tabs[&listed].container_id,
        Some(work)
    );
}

#[cfg(test)]
fn link_counts() -> serde_json::Map<String, Value> {
    ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref())
}

fn count_of(counts: &serde_json::Map<String, Value>, name: &str) -> u64 {
    counts.get(name).and_then(Value::as_u64).unwrap_or(0)
}

fn page_opener(f: &Fixture) -> TabId {
    let main = f.window_of(WindowKind::Main);
    let opener = f.active_in(&main);
    f.app
        .dispatch_action(Action::Navigate {
            tab: opener.clone(),
            input: "https://a.example/page".into(),
        })
        .expect("navigate");
    assert!(f.until(Duration::from_secs(2), || {
        f.app.engine_tab(&opener).is_some()
    }));
    opener
}

fn open_link(f: &Fixture, opener: &TabId, url: &str, noted: Option<&str>) -> EngineTabId {
    let state = f.app.store().snapshot();
    let window = state.tab(opener.as_str()).expect("tab").window_id.clone();
    let engine_window = f.app.engine_window(&window).expect("engine window");
    let engine_opener = f.app.engine_tab(opener).expect("engine tab");
    crate::peek_links::note_mouse_up(0, Instant::now());
    if let Some(noted) = noted {
        f.engine
            .simulate_page_message(
                engine_opener,
                "newTabLink",
                &json!({ "url": noted }).to_string(),
                "",
                true,
            )
            .expect("note");
    }
    let link = f
        .engine
        .simulate_link_tab(engine_window, engine_opener, "foreground_tab")
        .expect("link tab");
    f.engine.set_page(link, url, false).expect("page");
    f.engine.emit(EngineEvent::UrlChanged {
        tab: link,
        url: url.into(),
    });
    link
}

fn peeked(f: &Fixture, link: EngineTabId) -> Option<bool> {
    let tab = f.app.state_tab(link)?;
    f.app
        .store()
        .snapshot()
        .tab(tab.as_str())
        .map(|t| t.live.peek)
}

#[test]
fn an_anchor_refused_by_the_engine_does_not_count_as_reuse() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let f = Fixture::new("refused-anchor");
    let window = f.window_of(WindowKind::Main);
    let page = page_opener(&f);
    f.app
        .dispatch_action(Action::UpdateSettings {
            patch: SettingsPatch::new().set("switchToExistingTab", "sameWindow"),
            from_sync: false,
        })
        .unwrap();
    f.pump();
    let before = f.app.store().snapshot();
    let tab = &before.tabs[&page];
    let link = crate::links::existing_tab(
        &before,
        &window,
        &tab.profile_id,
        "https://a.example/page#two",
        None,
        None,
        Default::default(),
    )
    .unwrap();
    f.engine
        .remove_tab_losing_its_events(f.app.engine_tab(&page).unwrap());
    assert!(!f.app.finish_link_activation(&link));
    assert_eq!(
        f.app.store().snapshot().tabs[&page].live.navigation,
        tab.live.navigation
    );
}

#[test]
fn a_late_unmatched_click_keeps_its_opener_and_foreground_placement() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let f = Fixture::new("late-reuse");
    let window = f.window_of(WindowKind::Main);
    let opener = page_opener(&f);
    let profile = f.app.store().snapshot().tabs[&opener].profile_id.clone();
    let url = "https://unseen.test/page";
    let tab = open_link(&f, &opener, url, None);
    f.app
        .store()
        .dispatch(Action::NewTab {
            window: window.clone(),
            tab: ardia_state::NewTab {
                url: Some("https://other.test/".into()),
                ..Default::default()
            },
        })
        .unwrap();
    assert_ne!(f.active_in(&window), opener);
    let pending = crate::events_pump::PendingLink {
        window: window.clone(),
        opener: opener.clone(),
        opener_engine: f.app.engine_tab(&opener),
        profile: Some(profile.clone()),
        container: None,
        disposition: "foreground_tab".into(),
        app_link: false,
    };
    let link = super::ClickedLink {
        window: window.clone(),
        opener: Some(opener.clone()),
        profile: Some(profile),
        opener_is_current: true,
        disposition: pending.disposition.clone(),
        page_route: Some(super::LinkRoute::TryExisting),
        original: url.into(),
        rewrite: None,
        mouse_seq: 0,
        peek: None,
    };
    f.app
        .place_link_tab_late(tab, pending, f.engine.tab_info(tab).unwrap(), link);
    let listed = f.app.state_tab(tab).unwrap();
    assert_eq!(f.active_in(&window), listed);
    assert_eq!(
        f.app.store().snapshot().tabs[&listed].opener_id.as_ref(),
        Some(&opener)
    );
}

#[test]
fn a_clicked_link_reuses_the_rewritten_destination_before_listing_a_tab() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let f = Fixture::answering("reuse-link");
    let main = f.window_of(WindowKind::Main);
    let opener = page_opener(&f);
    f.app
        .dispatch_action(Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("newTabLinksOpenIn", "tab")
                .set("switchToExistingTab", "sameWindow"),
            from_sync: false,
        })
        .expect("settings");
    let target = f
        .app
        .dispatch_action(Action::NewTab {
            window: main.clone(),
            tab: ardia_state::NewTab {
                url: Some(REWRITTEN.into()),
                background: true,
                ..Default::default()
            },
        })
        .expect("open destination")
        .tab
        .expect("destination");
    f.pump();
    let tabs = f.app.store().snapshot().tabs.len();
    assert_eq!(f.active_in(&main), opener);
    let link = f.click_link_from(&opener);
    assert!(f.until_answering(rewrite_links_only, PATIENCE, || {
        f.app.state_tab(link).is_some() || f.engine.tab_info(link).is_err()
    }));
    f.pump();
    assert_eq!(f.active_in(&main), target);
    assert_eq!(f.app.store().snapshot().tabs.len(), tabs);
    assert!(f.app.state_tab(link).is_none());
    assert!(f.engine.tab_info(link).is_err());
}

#[test]
fn a_clicked_link_is_matched_and_opens_where_new_tab_links_go() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let _started = crate::telemetry::test_client::start_isolated(true);
    let f = Fixture::new("matched");
    let opener = page_opener(&f);
    let _ = link_counts();
    let link = open_link(
        &f,
        &opener,
        "https://b.example/next",
        Some("https://b.example/next"),
    );
    assert!(f.until(Duration::from_secs(2), || peeked(&f, link).is_some()));
    assert_eq!(
        peeked(&f, link),
        Some(true),
        "a clicked link opens in a Peek"
    );
    let counts = link_counts();
    assert_eq!(count_of(&counts, "link_tabs_matched"), 1, "{counts:?}");
    assert_eq!(count_of(&counts, "link_tab_wait_timeouts"), 0);
}

#[test]
fn a_tab_the_page_noted_no_click_for_waits_then_opens_as_a_tab() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let _started = crate::telemetry::test_client::start_isolated(true);
    let f = Fixture::new("unmatched");
    let opener = page_opener(&f);
    let _ = link_counts();
    let started = Instant::now();
    let link = open_link(
        &f,
        &opener,
        "https://b.example/scripted",
        Some("https://c.example/other"),
    );
    assert!(f.until(Duration::from_secs(2), || peeked(&f, link).is_some()));
    assert!(
        started.elapsed() >= crate::link_clicks::MATCH_STEP * crate::link_clicks::MATCH_TRIES,
        "it waited for the page's note first"
    );
    assert_eq!(
        peeked(&f, link),
        Some(false),
        "a tab no click made isn't routed like a link"
    );
    let counts = link_counts();
    assert_eq!(count_of(&counts, "link_tab_wait_timeouts"), 1, "{counts:?}");
    assert_eq!(count_of(&counts, "link_tabs_matched"), 0);
}

#[test]
fn a_note_that_lands_during_the_wait_still_matches() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let _started = crate::telemetry::test_client::start_isolated(true);
    let f = Fixture::new("late-note");
    let opener = page_opener(&f);
    let _ = link_counts();
    let link = open_link(&f, &opener, "https://b.example/late", None);
    f.pump();
    std::thread::sleep(crate::link_clicks::MATCH_STEP * 2);
    let engine_opener = f.app.engine_tab(&opener).expect("engine tab");
    f.engine
        .simulate_page_message(
            engine_opener,
            "newTabLink",
            &json!({ "url": "https://b.example/late" }).to_string(),
            "",
            true,
        )
        .expect("note");
    assert!(f.until(Duration::from_secs(2), || peeked(&f, link).is_some()));
    assert_eq!(peeked(&f, link), Some(true));
    let counts = link_counts();
    assert_eq!(count_of(&counts, "link_tabs_matched"), 1, "{counts:?}");
}

#[test]
fn a_link_onto_the_blocked_page_opens_behind_its_page() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let _started = crate::telemetry::test_client::start_isolated(true);
    let f = Fixture::new("blocked-behind");
    let opener = page_opener(&f);
    let main = f.window_of(WindowKind::Main);
    let _ = link_counts();
    let blocked = format!(
        "chrome-extension://{}/document-blocked.html?details=x",
        crate::content_blocker::scripts::EXTENSION_ID
    );
    let link = open_link(&f, &opener, &blocked, None);
    assert!(f.until(Duration::from_secs(2), || peeked(&f, link).is_some()));
    assert_eq!(
        peeked(&f, link),
        Some(false),
        "it opens as a tab, not a Peek"
    );
    assert_eq!(f.active_in(&main), opener, "the page stays in front");
    let counts = link_counts();
    assert_eq!(
        count_of(&counts, "content_blocker_pages_behind"),
        1,
        "{counts:?}"
    );
}

#[test]
fn a_link_tab_closed_during_its_wait_leaves_the_next_click_its_note() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let _started = crate::telemetry::test_client::start_isolated(true);
    let f = Fixture::new("closed-wait");
    let opener = page_opener(&f);
    let _ = link_counts();
    let gone = open_link(&f, &opener, "https://b.example/gone", None);
    f.pump();
    f.engine.close_now(gone).expect("closed");
    f.pump();
    let next = open_link(
        &f,
        &opener,
        "https://b.example/next",
        Some("https://b.example/next"),
    );
    assert!(f.until(Duration::from_secs(2), || peeked(&f, next).is_some()));
    assert_eq!(
        peeked(&f, next),
        Some(true),
        "the next click keeps its note"
    );
    std::thread::sleep(crate::link_clicks::MATCH_STEP * (crate::link_clicks::MATCH_TRIES + 2));
    f.pump();
    assert!(
        f.app.state_tab(gone).is_none(),
        "the closed tab is never listed"
    );
    let counts = link_counts();
    assert_eq!(count_of(&counts, "link_tabs_matched"), 1, "{counts:?}");
    assert_eq!(count_of(&counts, "link_tab_wait_timeouts"), 0);
}

#[test]
fn a_link_peek_that_lands_on_the_blocked_page_goes_behind_its_page() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let _started = crate::telemetry::test_client::start_isolated(true);
    let f = Fixture::new("blocked-peek");
    let opener = page_opener(&f);
    let main = f.window_of(WindowKind::Main);
    let _ = link_counts();
    let link = open_link(
        &f,
        &opener,
        "https://ads.example/",
        Some("https://ads.example/"),
    );
    assert!(f.until(Duration::from_secs(2), || peeked(&f, link) == Some(true)));
    let blocked = format!(
        "chrome-extension://{}/document-blocked.html?details=x",
        crate::content_blocker::scripts::EXTENSION_ID
    );
    f.engine
        .set_page(link, "https://ads.example/hop", false)
        .expect("page");
    f.engine.emit(EngineEvent::UrlChanged {
        tab: link,
        url: "https://ads.example/hop".into(),
    });
    f.pump();
    assert_eq!(
        peeked(&f, link),
        Some(true),
        "an unblocked hop stays a Peek"
    );
    f.engine.set_page(link, &blocked, false).expect("page");
    f.engine.emit(EngineEvent::UrlChanged {
        tab: link,
        url: blocked,
    });
    assert!(f.until(Duration::from_secs(2), || peeked(&f, link) == Some(false)));
    assert_eq!(f.active_in(&main), opener, "the page stays in front");
    assert!(
        !f.engine.calls().iter().any(|call| matches!(
            call,
            MockCall::Window(_, WindowCommand::ActivateTab { tab }) if *tab == link
        )),
        "the blocked tab never takes the selection"
    );
    let counts = link_counts();
    assert_eq!(
        count_of(&counts, "content_blocker_pages_behind"),
        1,
        "{counts:?}"
    );
}

#[test]
fn a_blocked_link_peek_left_behind_keeps_the_tab_the_person_switched_to() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let _started = crate::telemetry::test_client::start_isolated(true);
    let f = Fixture::new("blocked-peek-elsewhere");
    let opener = page_opener(&f);
    let main = f.window_of(WindowKind::Main);
    let other = f
        .app
        .dispatch_action(Action::NewTab {
            window: main.clone(),
            tab: ardia_state::NewTab {
                url: Some("https://c.example/".into()),
                background: true,
                ..ardia_state::NewTab::default()
            },
        })
        .expect("tab")
        .tab
        .expect("tab id");
    f.pump();
    let link = open_link(
        &f,
        &opener,
        "https://ads.example/",
        Some("https://ads.example/"),
    );
    assert!(f.until(Duration::from_secs(2), || peeked(&f, link) == Some(true)));
    f.app
        .dispatch_action(Action::ActivateTab { tab: other.clone() })
        .expect("switch");
    f.pump();
    let blocked = format!(
        "chrome-extension://{}/document-blocked.html?details=x",
        crate::content_blocker::scripts::EXTENSION_ID
    );
    f.engine.set_page(link, &blocked, false).expect("page");
    f.engine.emit(EngineEvent::UrlChanged {
        tab: link,
        url: blocked,
    });
    assert!(f.until(Duration::from_secs(2), || peeked(&f, link) == Some(false)));
    assert_eq!(
        f.active_in(&main),
        other,
        "the tab the person chose stays in front"
    );
}

#[test]
fn extension_tabs_stay_with_their_opener_without_switching_spaces() {
    let _scope = crate::control_scope::ControlScope::isolated();
    for share in [false, true] {
        let f = Fixture::new("extension-space");
        let main = f.window_of(WindowKind::Main);
        let opener = page_opener(&f);
        let personal = f
            .app
            .store()
            .snapshot()
            .tab(opener.as_str())
            .unwrap()
            .profile_id
            .clone();
        let work = f
            .app
            .dispatch_action(Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .unwrap()
            .profile
            .unwrap();
        if share {
            f.app
                .dispatch_action(Action::ShareProfileData {
                    profile: work.clone(),
                    with: personal.clone(),
                })
                .unwrap();
        }
        let switch = |profile| {
            f.app
                .dispatch_action(Action::SwitchProfile {
                    window: main.clone(),
                    profile,
                })
                .unwrap();
            f.pump();
        };
        switch(work.clone());
        let other = page_opener(&f);
        switch(personal.clone());
        let now = Instant::now();
        f.app.set_clock(move || now);
        let window = f.app.engine_window(&main).unwrap();
        let activate = |tab| {
            f.engine.emit(EngineEvent::TabActivated { window, tab });
            f.pump();
        };
        let url = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/notes.html";
        let notes = open_link(&f, &opener, url, None);
        activate(notes);
        let visible = f.app.state_tab(notes).unwrap();
        let state = f.app.store().snapshot();
        let tab = state.tab(visible.as_str()).unwrap();
        assert_eq!(tab.profile_id, personal);
        assert_eq!(tab.opener_id.as_ref(), Some(&opener));
        assert_eq!(f.active_in(&main), visible);
        f.app.set_clock(move || now + Duration::from_millis(40));
        activate(f.app.engine_tab(&other).unwrap());
        assert_eq!(f.active_in(&main), visible);
        let late = open_link(&f, &other, url, None);
        activate(late);
        let state = f.app.store().snapshot();
        let tab = state.tab(f.app.state_tab(late).unwrap().as_str()).unwrap();
        assert_eq!(tab.profile_id, work);
        assert_eq!(tab.opener_id.as_ref(), Some(&other));
        assert_eq!(state.window(main.as_str()).unwrap().profile_id, personal);
        assert_eq!(f.active_in(&main), visible);
        assert_eq!(
            state.window(main.as_str()).unwrap().active_tab_ids[&work],
            other
        );
    }
}

#[test]
fn a_page_opened_tab_joins_the_space_it_was_opened_in_when_spaces_share_data() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let _started = crate::telemetry::test_client::start_isolated(true);
    let f = Fixture::new("shared-space");
    let main = f.window_of(WindowKind::Main);
    let profile_of = |window: &WindowId| {
        f.app
            .store()
            .snapshot()
            .window(window.as_str())
            .expect("window")
            .profile_id
            .clone()
    };
    let personal = profile_of(&main);
    f.app
        .dispatch_action(Action::CreateProfile {
            name: "Work".into(),
            color: None,
            icon: None,
        })
        .expect("work");
    let work = f
        .app
        .store()
        .snapshot()
        .profile_order
        .iter()
        .find(|p| **p != personal)
        .cloned()
        .expect("the new space");
    f.app
        .dispatch_action(Action::ShareProfileData {
            profile: work.clone(),
            with: personal.clone(),
        })
        .expect("share");
    let switch = |profile: &ardia_state::ProfileId| {
        f.app
            .dispatch_action(Action::SwitchProfile {
                window: main.clone(),
                profile: profile.clone(),
            })
            .expect("switch");
        f.pump();
    };
    switch(&work);
    let work_tab = f.active_in(&main);
    f.app
        .dispatch_action(Action::Navigate {
            tab: work_tab.clone(),
            input: "https://work.example/".into(),
        })
        .expect("navigate");
    assert!(f.until(Duration::from_secs(2), || {
        f.app.engine_tab(&work_tab).is_some()
    }));
    switch(&personal);
    let opener = page_opener(&f);
    let shared = f
        .app
        .engine_profile(&personal)
        .expect("personal's engine profile");
    assert_eq!(f.app.engine_profile(&work), Some(shared));
    assert!(
        f.app
            .profile_owner(shared)
            .is_some_and(|known| known.owner == crate::maps::ProfileOwner::Regular(work.clone())),
        "the last space opened owns the shared engine profile"
    );
    let _ = link_counts();
    let engine_window = f.app.engine_window(&main).expect("engine window");
    let engine_opener = f.app.engine_tab(&opener).expect("engine tab");
    crate::peek_links::note_mouse_up(0, Instant::now());
    let link = f
        .engine
        .simulate_link_tab(engine_window, engine_opener, "background_tab")
        .expect("link tab");
    let url = "https://b.example/cmd-clicked";
    f.engine.set_page(link, url, false).expect("page");
    f.engine.emit(EngineEvent::UrlChanged {
        tab: link,
        url: url.into(),
    });
    assert!(f.until(Duration::from_secs(3), || f.app.state_tab(link).is_some()));
    let state = f.app.store().snapshot();
    let tab = state
        .tab(f.app.state_tab(link).expect("listed").as_str())
        .expect("tab")
        .clone();
    assert_eq!(
        tab.profile_id, personal,
        "a ⌘-clicked link opens in the space it was clicked in, not the last one opened"
    );
    assert_eq!(tab.window_id, main);
    let counts = link_counts();
    assert_eq!(
        count_of(&counts, "page_tabs_kept_in_their_space"),
        1,
        "{counts:?}"
    );
}

#[test]
fn a_link_the_engine_opens_in_a_new_split_view_splits_with_its_page() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let f = Fixture::new("split-link");
    let main = f.window_of(WindowKind::Main);
    let opener = page_opener(&f);
    let engine_window = f.app.engine_window(&main).expect("engine window");
    let engine_opener = f.app.engine_tab(&opener).expect("engine tab");
    let open_in_split = |url: &str| {
        let link = f
            .engine
            .simulate_link_tab(engine_window, engine_opener, "split_view")
            .expect("link tab");
        f.engine.set_page(link, url, false).expect("page");
        f.engine.emit(EngineEvent::UrlChanged {
            tab: link,
            url: url.into(),
        });
        assert!(f.until(Duration::from_secs(3), || f.app.state_tab(link).is_some()));
        f.app.state_tab(link).expect("listed")
    };
    let first = open_in_split("https://b.example/first");
    let state = f.app.store().snapshot();
    let split = state
        .split_of(first.as_str())
        .expect("Open Link in Split View opens the link in a split");
    assert_eq!(split.tab_ids(), vec![opener.clone(), first.clone()]);
    assert_eq!(f.active_in(&main), opener, "the page keeps focus");
    let second = open_in_split("https://b.example/second");
    let state = f.app.store().snapshot();
    let split = state.split_of(opener.as_str()).expect("still split");
    assert_eq!(split.tab_ids(), vec![opener.clone(), second.clone()]);
    let order = &state.window(main.as_str()).expect("window").tab_ids;
    let after = |tab: &TabId| order.iter().position(|t| t == tab).expect("listed");
    assert_eq!(
        after(&first),
        after(&second) + 1,
        "the link the next pane held stays in the list right after the split"
    );
    assert_eq!(f.active_in(&main), opener);
}

#[test]
fn a_window_the_engine_opens_joins_the_space_in_front_when_spaces_share_data() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let _started = crate::telemetry::test_client::start_isolated(true);
    let f = Fixture::new("shared-space-window");
    f.app
        .dispatch_action(Action::UpdateSettings {
            patch: SettingsPatch::new().set("popupsOpenAsTabs", false),
            from_sync: false,
        })
        .expect("settings");
    let main = f.window_of(WindowKind::Main);
    let personal = f
        .app
        .store()
        .snapshot()
        .window(main.as_str())
        .expect("window")
        .profile_id
        .clone();
    f.app
        .dispatch_action(Action::CreateProfile {
            name: "Work".into(),
            color: None,
            icon: None,
        })
        .expect("work");
    let work = f
        .app
        .store()
        .snapshot()
        .profile_order
        .iter()
        .find(|p| **p != personal)
        .cloned()
        .expect("the new space");
    f.app
        .dispatch_action(Action::ShareProfileData {
            profile: work.clone(),
            with: personal.clone(),
        })
        .expect("share");
    f.app
        .dispatch_action(Action::OpenWindow {
            kind: WindowKind::LittleArdia,
            profile: Some(work.clone()),
            url: Some("https://work.example/".into()),
            frame: None,
        })
        .expect("little ardia");
    f.pump();
    let little = f.window_of(WindowKind::LittleArdia);
    let little_tab = f.active_in(&little);
    assert!(f.until(Duration::from_secs(2), || {
        f.app.engine_tab(&little_tab).is_some()
    }));
    let shared = f.app.engine_profile(&work).expect("work's engine profile");
    assert_eq!(f.app.engine_profile(&personal), Some(shared));
    let popup_space = |front: &WindowId| {
        f.app
            .dispatch_action(Action::FocusWindow {
                window: front.clone(),
            })
            .expect("focus");
        f.pump();
        let before: Vec<WindowId> = f
            .app
            .store()
            .snapshot()
            .window_order
            .iter()
            .cloned()
            .collect();
        f.engine
            .simulate_new_browser(Some(shared), ardia_engine::NewBrowserKind::Popup)
            .expect("a popup window");
        assert!(f.until(Duration::from_secs(2), || {
            f.app.store().snapshot().window_order.len() > before.len()
        }));
        let state = f.app.store().snapshot();
        let opened = state
            .window_order
            .iter()
            .find(|w| !before.contains(w))
            .and_then(|w| state.window(w.as_str()))
            .expect("the popup's window");
        opened.profile_id.clone()
    };
    assert_eq!(
        popup_space(&main),
        personal,
        "a popup from the page in front opens in that page's space"
    );
    assert_eq!(
        popup_space(&little),
        work,
        "with Little Ardia in front, its space wins over the last main window's"
    );
}

#[test]
fn a_page_opened_tab_waiting_for_its_address_survives_little_ardia_opening_in_ardia() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let _started = crate::telemetry::test_client::start(true);
    let f = Fixture::new("expand-wait");
    f.app
        .dispatch_action(Action::OpenWindow {
            kind: WindowKind::LittleArdia,
            profile: None,
            url: Some("https://a.example/page".into()),
            frame: None,
        })
        .expect("little ardia");
    f.pump();
    let little = f.window_of(WindowKind::LittleArdia);
    let opener = f.active_in(&little);
    assert!(f.until(Duration::from_secs(2), || {
        f.app.engine_tab(&opener).is_some()
    }));
    let engine_little = f.app.engine_window(&little).expect("engine window");
    let engine_opener = f.app.engine_tab(&opener).expect("engine tab");
    let _ = link_counts();
    let link = f
        .engine
        .simulate_link_tab(engine_little, engine_opener, "foreground_tab")
        .expect("link tab");
    f.pump();
    assert!(
        f.app.state_tab(link).is_none(),
        "a blank page-opened tab waits for its address before it is listed"
    );
    f.app
        .dispatch_action(Action::PromoteLittleArdia { window: little })
        .expect("open in Ardia");
    f.pump();
    let home_window = f
        .app
        .store()
        .snapshot()
        .tab(opener.as_str())
        .map(|t| t.window_id.clone())
        .expect("the page's new window");
    f.engine.emit(EngineEvent::TabInserted {
        window: f.app.engine_window(&home_window).expect("engine window"),
        tab: link,
        opener: None,
        disposition: "background_tab".into(),
    });
    f.pump();
    assert!(
        f.app.state_tab(link).is_none(),
        "moved with its page, the tab still waits for its address instead of being listed blank"
    );
    let url = "https://b.example/scripted";
    f.engine.set_page(link, url, false).expect("page");
    f.engine.emit(EngineEvent::UrlChanged {
        tab: link,
        url: url.into(),
    });
    let home = || {
        let state = f.app.store().snapshot();
        state.tab(opener.as_str()).map(|t| t.window_id.clone())
    };
    assert!(
        f.until(Duration::from_secs(2), || {
            f.app.state_tab(link).is_some_and(|tab| {
                let state = f.app.store().snapshot();
                state.tab(tab.as_str()).map(|t| t.window_id.clone()) == home()
            })
        }),
        "the tab follows its page into Ardia: listed as {:?}, engine says {:?}",
        f.app.state_tab(link),
        f.engine.tab_info(link).map(|info| info.url)
    );
    let listed = f.app.state_tab(link).expect("listed");
    assert_eq!(
        f.app
            .store()
            .snapshot()
            .tab(listed.as_str())
            .and_then(|t| t.opener_id.clone()),
        Some(opener.clone()),
        "it is listed as the page's link, opened by it"
    );
    assert_eq!(
        f.active_in(&home_window),
        listed,
        "a native move's background insert doesn't turn the page's foreground link into a background one"
    );
    let counts = link_counts();
    assert_eq!(
        count_of(&counts, "link_tabs_kept_from_closed_window"),
        1,
        "{counts:?}"
    );
}

#[test]
fn async_opening_hook_placeholder_propagates_no_window_error() {
    let f = Fixture::new("async-hook-no-window");
    let res = f.app.dispatch_action(Action::NewTab {
        window: WindowId::new("missing-window"),
        tab: ardia_state::actions::NewTab {
            url: Some(ASKED.into()),
            background: true,
            ..Default::default()
        },
    });
    assert!(
        matches!(res, Err(ardia_state::ActionError::NoWindow(_))),
        "placeholder dispatch failure must propagate Err(NoWindow), got {res:?}"
    );
}

#[test]
fn a_blank_tab_a_page_opens_is_listed_as_the_pages_tab_not_a_new_tab() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let _started = crate::telemetry::test_client::start_isolated(true);
    let f = Fixture::new("blank-page-tab");
    let opener = page_opener(&f);
    let state = f.app.store().snapshot();
    let window = state.tab(opener.as_str()).expect("tab").window_id.clone();
    let engine_window = f.app.engine_window(&window).expect("engine window");
    let engine_opener = f.app.engine_tab(&opener).expect("engine tab");
    let blank = f
        .engine
        .simulate_link_tab(engine_window, engine_opener, "foreground_tab")
        .expect("a blank tab the page opened");
    assert!(f.until(Duration::from_secs(3), || f.app.state_tab(blank).is_some()));
    let listed = f.app.state_tab(blank).expect("listed");
    let state = f.app.store().snapshot();
    let tab = state.tab(listed.as_str()).expect("the listed tab");
    assert!(tab.url.is_empty(), "the page hasn't sent it anywhere yet");
    assert!(tab.live.opened_by_page);
    assert!(
        !tab.shows_new_tab(),
        "a blank tab a page opened waits for its address instead of showing New Tab"
    );
    assert!(!state.is_empty_card_tab(tab));

    f.engine
        .set_page(blank, "https://script.example/home", false)
        .expect("page");
    f.engine.emit(EngineEvent::UrlChanged {
        tab: blank,
        url: "https://script.example/home".into(),
    });
    assert!(f.until(Duration::from_secs(2), || {
        f.app
            .store()
            .snapshot()
            .tab(listed.as_str())
            .is_some_and(|tab| tab.url == "https://script.example/home")
    }));
}

#[test]
fn a_chromium_new_tab_page_an_extension_inserts_is_ardias_new_tab_with_no_back_from_history() {
    for chromium_new_tab in ["chrome://newtab/", "chrome://new-tab-page/"] {
        let _scope = crate::control_scope::ControlScope::isolated();
        let f = Fixture::new("extension-new-tab");
        let opener = page_opener(&f);
        let state = f.app.store().snapshot();
        let window = state.tab(opener.as_str()).expect("tab").window_id.clone();
        let engine_window = f.app.engine_window(&window).expect("engine window");
        let engine_opener = f.app.engine_tab(&opener).expect("engine tab");
        let inserted = f
            .engine
            .simulate_link_tab(engine_window, engine_opener, "foreground_tab")
            .expect("the extension's tab");
        f.engine
            .set_page(inserted, chromium_new_tab, false)
            .expect("page");
        f.engine.emit(EngineEvent::UrlChanged {
            tab: inserted,
            url: chromium_new_tab.into(),
        });
        let shows_new_tab = || {
            f.app.state_tab(inserted).is_some_and(|listed| {
                f.app.shows_engine_new_tab(&listed)
                    && f.app
                        .store()
                        .snapshot()
                        .tab(listed.as_str())
                        .is_some_and(|tab| tab.shows_new_tab())
            })
        };
        assert!(
            f.until(Duration::from_secs(3), shows_new_tab),
            "{chromium_new_tab} inserted by Chromium is listed as Ardia's New Tab"
        );
        let listed = f.app.state_tab(inserted).expect("listed");
        f.app.show_internal_page(
            &listed,
            &ardia_ui::InternalPage::History {
                query: String::new(),
            },
        );
        f.pump();
        let state = f.app.store().snapshot();
        let tab = state.tab(listed.as_str()).expect("the listed tab");
        assert!(
            !tab.live.can_go_back,
            "{chromium_new_tab}: History over Ardia's New Tab has no Chromium page to go back to"
        );
    }
}
