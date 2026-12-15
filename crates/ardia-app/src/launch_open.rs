use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use ardia_state::actions::{Action, NewTab};
use ardia_state::windows::WindowKind;
use serde_json::{Value, json};

use crate::control_decide::{Opening, OpeningAsk};
use crate::control_protocol::{OPEN_URLS, OPEN_WINDOW, QUITTING};
use crate::coordinator::{AppCoordinator, ShellEffect};
use crate::ipc::ControlError;
use crate::links::Batch;

pub const LAUNCH_URLS: usize = 64;
pub const LINK_BATCHES: &str = "launch_link_batches";
pub const WINDOWS_OPENED: &str = "launch_windows_opened";
pub const SWITCH_WINDOWS_OPENED: &str = "launch_switch_windows_opened";
pub const LAUNCH_ONLY_REFUSAL: &str = "This connection can only open links.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaunchWindow {
    New,
    Private,
}

pub fn launch_window_switch(switches: &[impl AsRef<str>]) -> Option<LaunchWindow> {
    let mut asked = None;
    for switch in switches {
        let switch = switch
            .as_ref()
            .trim_matches(|c: char| c.is_ascii_whitespace());
        if switch == "--" {
            break;
        }
        let Some(name) = switch
            .strip_prefix("--")
            .or_else(|| switch.strip_prefix('-'))
        else {
            continue;
        };
        match name.split_once('=').map_or(name, |(name, _)| name) {
            "incognito" => return Some(LaunchWindow::Private),
            "new-window" => asked = Some(LaunchWindow::New),
            _ => {}
        }
    }
    asked
}

fn is_settings_link(url: &str) -> bool {
    matches!(
        crate::links::app_link_action(url),
        Some(crate::links::AppLinkAction::Settings(_))
    )
}

fn admitted_first(first: String, verdict: Option<Opening>) -> Option<String> {
    match verdict {
        Some(Opening::Cancel) => None,
        Some(Opening::Url(target)) => {
            let admitted = crate::links::admit_incoming_url(&target);
            if admitted.is_none() {
                ardia_telemetry::counts::count("incoming_links_refused");
                log::info!("refused a rewritten link Ardia doesn't open");
            }
            admitted
        }
        None => Some(first),
    }
}

pub fn opens_launch_links(method: &str) -> bool {
    matches!(
        method,
        "open_url" | crate::control_protocol::OPEN_QUEUED | OPEN_URLS | OPEN_WINDOW
    )
}

fn launch_urls(method: &str, params: &Value, required: bool) -> Result<Vec<String>, ControlError> {
    let malformed = || {
        ControlError::new(
            "bad_request",
            format!("{method}: urls must be a list of up to {LAUNCH_URLS} links."),
        )
    };
    let items = match params.get("urls") {
        None if !required => return Ok(Vec::new()),
        Some(Value::Array(items)) if items.len() <= LAUNCH_URLS => items,
        _ => return Err(malformed()),
    };
    if required && items.is_empty() {
        return Err(malformed());
    }
    items
        .iter()
        .map(|item| item.as_str().map(str::to_owned).ok_or_else(malformed))
        .collect()
}

fn launch_window_target(input: &str, search: &str) -> Option<String> {
    if !crate::links::is_openable(input)
        || crate::links::runs_javascript(input)
        || crate::links::has_unsafe_character(&input.replace(' ', ""))
    {
        return None;
    }
    crate::links::admit_incoming_url(&ardia_state::omnibox::url::resolve_input(input, search))
}

impl AppCoordinator {
    pub(crate) fn open_launch_urls(&self, params: &Value) -> Result<Value, ControlError> {
        if let Some(problem) = crate::control_methods::params_problem(OPEN_URLS, params, &["urls"])
        {
            return Err(problem);
        }
        let urls = launch_urls(OPEN_URLS, params, true)?;
        let openable: Vec<&String> = urls
            .iter()
            .filter(|url| crate::links::is_openable(url))
            .collect();
        let len = openable.len();
        let id = self.new_link_batch();
        let mut opened = 0;
        for (index, url) in openable.into_iter().enumerate() {
            if self.open_url_at(url, Batch { index, len, id }) {
                opened += 1;
            }
        }
        if len > 1 {
            ardia_telemetry::counts::count(LINK_BATCHES);
        }
        Ok(json!({ "opened": opened }))
    }

    pub(crate) fn open_launch_window(&self, params: &Value) -> Result<Value, ControlError> {
        if let Some(problem) =
            crate::control_methods::params_problem(OPEN_WINDOW, params, &["private", "urls"])
        {
            return Err(problem);
        }
        let private = match params.get("private") {
            None => false,
            Some(Value::Bool(private)) => *private,
            Some(_) => {
                return Err(ControlError::new(
                    "bad_request",
                    format!("{OPEN_WINDOW}: private must be true or false."),
                ));
            }
        };
        let urls = launch_urls(OPEN_WINDOW, params, false)?;
        let search = self.store().snapshot().default_search_engine().url;
        let targets: Vec<String> = urls
            .iter()
            .filter_map(|input| launch_window_target(input, &search))
            .collect();
        if !urls.is_empty() && targets.is_empty() {
            return Err(ControlError::new("bad_request", "that url can't be opened"));
        }
        let links = targets.len();
        if self.is_shutting_down() {
            return Err(ControlError::new("failed", QUITTING));
        }
        ardia_telemetry::counts::count(WINDOWS_OPENED);
        if !private && urls.is_empty() {
            self.open_home_window_now(None);
            return Ok(json!({ "opened": true, "links": 0 }));
        }
        self.open_window_holding(private, targets, false)?;
        Ok(json!({ "opened": true, "links": links }))
    }

    fn open_window_holding(
        &self,
        private: bool,
        targets: Vec<String>,
        first_decided: bool,
    ) -> Result<(), ControlError> {
        let mut targets = targets.into_iter();
        let failed = |problem: ardia_state::actions::ActionError| {
            ControlError::new("failed", problem.to_string())
        };
        let first = Action::OpenWindow {
            kind: if private {
                WindowKind::Incognito
            } else {
                WindowKind::Main
            },
            profile: None,
            url: targets.next(),
            frame: None,
        };
        let opened = if first_decided {
            crate::control_decide::passing_gate(|| self.dispatch_action(first))
        } else {
            self.dispatch_action(first)
        }
        .map_err(failed)?;
        let window = opened
            .window
            .ok_or_else(|| ControlError::new("failed", "no window opened"))?;
        let mut last = opened.tab;
        for url in targets {
            let added = self
                .dispatch_action(Action::NewTab {
                    window: window.clone(),
                    tab: NewTab {
                        url: Some(url),
                        background: true,
                        after: last.clone(),
                        ..NewTab::default()
                    },
                })
                .map_err(failed)?;
            last = added.tab.or(last);
        }
        Ok(())
    }

    pub(crate) fn take_launch(&self, switches: &[String], urls: Vec<String>) {
        let asked = if cfg!(target_os = "macos") {
            None
        } else {
            launch_window_switch(switches)
        };
        match asked {
            Some(LaunchWindow::Private) => {
                self.after_first_windows(move |app| app.open_switch_window(true, urls));
            }
            Some(LaunchWindow::New) if !urls.is_empty() => {
                self.after_first_windows(move |app| app.open_switch_window(false, urls));
            }
            _ => self.queue_urls(urls),
        }
    }

    fn open_switch_window(&self, private: bool, urls: Vec<String>) {
        if self.is_shutting_down() {
            log::info!("a launch asked for a window while Ardia quits");
            return;
        }
        let search = self.store().snapshot().default_search_engine().url;
        let targets: VecDeque<String> = urls
            .iter()
            .filter_map(|input| launch_window_target(input, &search))
            .collect();
        if targets.len() < urls.len() {
            log::info!(
                "{} of a launch's links can't open",
                urls.len() - targets.len()
            );
        }
        if private {
            self.open_switch_window_now(true, targets.into(), false);
        } else if !targets.is_empty() {
            self.open_regular_window_deciding(targets);
        }
    }

    fn open_regular_window_deciding(&self, mut targets: VecDeque<String>) {
        while let Some(first) = targets.pop_front() {
            let ask = OpeningAsk {
                url: first.clone(),
                via: "external",
                window: None,
                tab: None,
                profile: None,
            };
            let rest = Rc::new(RefCell::new(std::mem::take(&mut targets)));
            let (later_first, later_rest) = (first.clone(), rest.clone());
            let settled = self.decide_now_or_later(ask, move |me, verdict| {
                me.open_decided_window(later_first, later_rest.take(), verdict);
                me.release_quit_for_a_decision();
            });
            let Some(verdict) = settled else {
                self.hold_quit_for_a_decision();
                return;
            };
            targets = rest.take();
            if let Some(first) = admitted_first(first, verdict) {
                if self.opened_as_settings(&first) {
                    continue;
                }
                targets.push_front(first);
                self.open_switch_window_now(false, targets.into(), true);
                return;
            }
        }
        log::info!("a launch's new window has no link left to open in it");
    }

    fn open_decided_window(
        &self,
        first: String,
        mut rest: VecDeque<String>,
        verdict: Option<Opening>,
    ) {
        if self.is_shutting_down() {
            log::info!("a launch's new window was decided while Ardia quits");
            return;
        }
        match admitted_first(first, verdict) {
            Some(first) if !is_settings_link(&first) => {
                rest.push_front(first);
                self.open_switch_window_now(false, rest.into(), true);
            }
            Some(settings) => {
                self.opened_as_settings(&settings);
                self.open_regular_window_deciding(rest);
            }
            None => self.open_regular_window_deciding(rest),
        }
    }

    fn open_switch_window_now(&self, private: bool, targets: Vec<String>, first_decided: bool) {
        let (settings, targets): (Vec<String>, Vec<String>) =
            targets.into_iter().partition(|url| is_settings_link(url));
        match self.open_window_holding(private, targets, first_decided) {
            Ok(()) => ardia_telemetry::counts::count(SWITCH_WINDOWS_OPENED),
            Err(problem) => log::warn!("a launch's window couldn't open: {}", problem.message),
        }
        for url in settings {
            self.opened_as_settings(&url);
        }
    }

    fn opened_as_settings(&self, url: &str) -> bool {
        let Some(crate::links::AppLinkAction::Settings(destination)) =
            crate::links::app_link_action(url)
        else {
            return false;
        };
        ardia_telemetry::counts::count("incoming_links_settings");
        self.effect(ShellEffect::OpenSettings(destination));
        true
    }

    pub(crate) fn open_relaunch_window(&self) {
        if self.is_shutting_down() {
            log::info!("another launch asked for a window while Ardia quits");
            return;
        }
        ardia_telemetry::counts::count(WINDOWS_OPENED);
        if self.store().snapshot().main_window_for(None).is_none() {
            self.open_last_window_or_new(crate::last_window::LastWindowSource::Launch);
        } else {
            self.open_home_window_now(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ardia_engine::{BrowserEngine, MockBrowserEngine};
    use ardia_state::BrowserStore;
    use ardia_state::settings::SettingsPatch;
    use ardia_state::windows::WindowKind;
    use serde_json::json;

    use crate::coordinator::{AppCoordinator, CoordinatorConfig};

    fn app(patch: SettingsPatch) -> Arc<AppCoordinator> {
        let store = Arc::new(BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(
                    ardia_state::persistence::session::LoadOptions::default(),
                ),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch("launch-open"),
        ));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = AppCoordinator::new(store, engine, CoordinatorConfig::default());
        app.start();
        settle(&app);
        app.dispatch_action(ardia_state::actions::Action::UpdateSettings {
            patch,
            from_sync: false,
        })
        .unwrap();
        settle(&app);
        app.take_effects();
        app
    }

    fn settle(app: &AppCoordinator) {
        for _ in 0..12 {
            app.poll_parked();
            if app.pump().rounds == 0 && app.poll_parked() == 0 {
                break;
            }
        }
    }

    fn main_urls(app: &AppCoordinator) -> Vec<String> {
        let state = app.store().snapshot();
        state
            .window_order
            .iter()
            .filter(|w| state.windows[*w].kind == WindowKind::Main)
            .flat_map(|w| state.windows[w].tab_ids.clone())
            .map(|t| state.tabs[&t].url.clone())
            .collect()
    }

    fn windows(app: &AppCoordinator, kind: WindowKind) -> Vec<(usize, Vec<String>)> {
        let state = app.store().snapshot();
        state
            .window_order
            .iter()
            .filter(|w| state.windows[*w].kind == kind)
            .map(|w| {
                let tabs = &state.windows[w].tab_ids;
                (
                    tabs.len(),
                    tabs.iter().map(|t| state.tabs[t].url.clone()).collect(),
                )
            })
            .collect()
    }

    fn links_first() -> SettingsPatch {
        SettingsPatch::new()
            .set("openLinksInLittleArdia", false)
            .set("appLinksFirst", true)
    }

    #[test]
    fn a_launch_batch_keeps_its_order_when_links_from_other_apps_go_first() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let app = app(links_first());
        assert_eq!(
            app.answer_control("open_url", &json!({ "url": "https://first.test/" }))
                .unwrap(),
            json!({ "opened": true })
        );
        settle(&app);
        let links = ["https://a.test/", "https://b.test/", "https://c.test/"];
        assert_eq!(
            app.answer_control("open_urls", &json!({ "urls": links }))
                .unwrap(),
            json!({ "opened": 3 })
        );
        settle(&app);
        let all = main_urls(&app);
        let at = all.iter().position(|u| u == "https://a.test/").unwrap();
        assert_eq!(all[at..at + 3], links, "{all:?}");
    }

    #[test]
    fn a_launch_batch_counts_only_the_links_it_opens_and_rejects_bad_lists() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let app = app(links_first());
        assert_eq!(
            app.answer_control(
                "open_urls",
                &json!({ "urls": ["https://ok.test/", "javascript:alert(1)", "", "https://two.test/"] })
            )
            .unwrap(),
            json!({ "opened": 2 })
        );
        for bad in [
            json!({}),
            json!({ "urls": [] }),
            json!({ "urls": "https://a.test/" }),
            json!({ "urls": [1] }),
            json!({ "urls": vec!["https://a.test/"; 65] }),
            json!({ "urls": ["https://a.test/"], "window": "w1" }),
        ] {
            let error = app.answer_control("open_urls", &bad).unwrap_err();
            assert_eq!(error.code, "bad_request", "{bad}");
        }
    }

    #[test]
    fn a_launch_window_opens_its_links_in_order_in_a_window_of_its_own() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let app = app(links_first());
        let before = windows(&app, WindowKind::Main).len();
        assert_eq!(
            app.answer_control(
                "open_window",
                &json!({ "urls": ["https://b.test/", "https://a.test/"] })
            )
            .unwrap(),
            json!({ "opened": true, "links": 2 })
        );
        settle(&app);
        let main = windows(&app, WindowKind::Main);
        assert_eq!(main.len(), before + 1);
        let (_, urls) = main.last().unwrap();
        assert_eq!(urls, &["https://b.test/", "https://a.test/"]);
        assert_eq!(
            app.answer_control("open_window", &json!({ "private": false }))
                .unwrap(),
            json!({ "opened": true, "links": 0 })
        );
        settle(&app);
        assert_eq!(windows(&app, WindowKind::Main).len(), before + 2);
    }

    #[test]
    fn a_launch_window_opens_the_links_it_admits_and_counts_them() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let app = app(links_first());
        let before = windows(&app, WindowKind::Main).len();
        assert_eq!(
            app.answer_control(
                "open_window",
                &json!({ "urls": ["https://a.test/", "mailto:a@b.test", "data:text/html,x", "https://b.test/"] })
            )
            .unwrap(),
            json!({ "opened": true, "links": 2 })
        );
        settle(&app);
        let main = windows(&app, WindowKind::Main);
        assert_eq!(main.len(), before + 1);
        assert_eq!(
            main.last().unwrap().1,
            ["https://a.test/", "https://b.test/"]
        );
    }

    #[test]
    fn a_launch_window_keeps_its_order_wherever_new_tabs_go() {
        for position in ["top", "nextToCurrent", "bottom"] {
            let _scope = crate::control_scope::ControlScope::isolated();
            let app = app(links_first().set("newTabPosition", position));
            let links = ["https://a.test/", "https://b.test/", "https://c.test/"];
            for private in [false, true] {
                app.answer_control("open_window", &json!({ "private": private, "urls": links }))
                    .unwrap();
                settle(&app);
                let kind = if private {
                    WindowKind::Incognito
                } else {
                    WindowKind::Main
                };
                let (_, urls) = windows(&app, kind).last().cloned().unwrap();
                assert_eq!(urls, links, "{position} private={private}");
            }
        }
    }

    #[test]
    fn a_private_launch_window_opens_a_private_window_and_searches_text() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let app = app(links_first());
        assert!(windows(&app, WindowKind::Incognito).is_empty());
        app.answer_control("open_window", &json!({ "private": true }))
            .unwrap();
        settle(&app);
        assert_eq!(windows(&app, WindowKind::Incognito).len(), 1);
        app.answer_control(
            "open_window",
            &json!({ "private": true, "urls": ["https://a.test/", "? launch words"] }),
        )
        .unwrap();
        settle(&app);
        let private = windows(&app, WindowKind::Incognito);
        assert_eq!(private.len(), 2);
        let (count, urls) = private.last().unwrap();
        assert_eq!(*count, 2);
        assert_eq!(urls[0], "https://a.test/");
        assert!(urls[1].contains("launch%20words"), "{urls:?}");
    }

    #[test]
    fn a_relaunch_into_an_ardia_without_windows_brings_its_last_window_back_then_opens_new_ones() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let mock = Arc::new(MockBrowserEngine::started());
        let store = Arc::new(BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(
                    ardia_state::persistence::session::LoadOptions::default(),
                ),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch("relaunch-window"),
        ));
        let engine: Arc<dyn BrowserEngine> = mock.clone();
        let app = AppCoordinator::new(store, engine, CoordinatorConfig::default());
        app.start();
        settle(&app);
        let window = app.store().snapshot().window_order[0].clone();
        let tab = app
            .store()
            .snapshot()
            .active_tab(window.as_str())
            .map(|tab| tab.id.clone())
            .expect("a tab");
        app.dispatch_action(ardia_state::actions::Action::Navigate {
            tab,
            input: "https://kept.test/".into(),
        })
        .unwrap();
        settle(&app);
        app.dispatch_action(ardia_state::actions::Action::CloseWindow { window })
            .unwrap();
        settle(&app);
        assert!(app.store().snapshot().windows.is_empty());

        mock.emit(ardia_engine::EngineEvent::WindowRequested);
        settle(&app);
        assert_eq!(
            windows(&app, WindowKind::Main),
            [(1, vec!["https://kept.test/".to_owned()])],
            "the kept last window comes back instead of going to Recently Closed"
        );
        assert!(app.store().snapshot().closed.windows.is_empty());

        mock.emit(ardia_engine::EngineEvent::WindowRequested);
        settle(&app);
        assert_eq!(windows(&app, WindowKind::Main).len(), 2);
    }

    #[test]
    fn a_launch_window_refuses_scripts_and_bad_params_without_opening_anything() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let app = app(links_first());
        let before = app.store().snapshot().window_order.len();
        for bad in [
            json!({ "urls": ["javascript:alert(1)"] }),
            json!({ "urls": ["data:text/html,<script>alert(1)</script>"] }),
            json!({ "urls": ["view-source:https://a.test/"] }),
            json!({ "urls": ["mailto:a@b.test", "chrome://net-internals"] }),
            json!({ "urls": ["https://a.test/\u{200b}"] }),
            json!({ "urls": [""] }),
            json!({ "urls": "https://a.test/" }),
            json!({ "urls": vec!["https://a.test/"; 65] }),
            json!({ "private": "yes" }),
            json!({ "window": "w1" }),
        ] {
            let error = app.answer_control("open_window", &bad).unwrap_err();
            assert_eq!(error.code, "bad_request", "{bad}");
        }
        settle(&app);
        assert_eq!(app.store().snapshot().window_order.len(), before);
    }

    fn incognito_urls(app: &AppCoordinator) -> Vec<Vec<String>> {
        windows(app, WindowKind::Incognito)
            .into_iter()
            .map(|(_, urls)| urls)
            .collect()
    }

    fn launch(urls: &[&str]) -> Vec<String> {
        urls.iter().map(|url| (*url).to_owned()).collect()
    }

    fn switch_windows_counted() -> u64 {
        ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref())
            .get(super::SWITCH_WINDOWS_OPENED)
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0)
    }

    #[test]
    fn launch_switches_read_as_chromium_reads_them() {
        use super::{LaunchWindow, launch_window_switch};
        for (switches, asked) in [
            (vec!["--incognito"], Some(LaunchWindow::Private)),
            (vec!["-incognito"], Some(LaunchWindow::Private)),
            (vec![" --incognito\t"], Some(LaunchWindow::Private)),
            (vec!["--incognito=1"], Some(LaunchWindow::Private)),
            (vec!["--new-window"], Some(LaunchWindow::New)),
            (
                vec!["--new-window", "--incognito"],
                Some(LaunchWindow::Private),
            ),
            (
                vec!["--incognito", "--new-window"],
                Some(LaunchWindow::Private),
            ),
            (
                vec!["--enable-logging=stderr", "--new-window"],
                Some(LaunchWindow::New),
            ),
            (vec![], None),
            (vec!["--enable-logging=stderr"], None),
            (vec!["--incognitox"], None),
            (vec!["incognito"], None),
            (vec!["---incognito"], None),
            (vec!["--Incognito"], None),
            (vec!["--", "--incognito"], None),
            (vec![" -- ", "--new-window"], None),
            (
                vec!["--incognito", "--", "--new-window"],
                Some(LaunchWindow::Private),
            ),
            (
                vec!["--new-window", "--", "--incognito"],
                Some(LaunchWindow::New),
            ),
        ] {
            assert_eq!(launch_window_switch(&switches), asked, "{switches:?}");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_mac_launch_routes_its_links_as_before_whatever_its_switches() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let app = app(links_first());
        let before = windows(&app, WindowKind::Main).len();
        app.take_launch(
            &["--incognito".to_owned()],
            vec!["https://a.test/".to_owned()],
        );
        app.take_launch(
            &["--new-window".to_owned()],
            vec!["https://b.test/".to_owned()],
        );
        app.take_launch(&["--incognito".to_owned()], Vec::new());
        settle(&app);
        assert!(incognito_urls(&app).is_empty());
        assert_eq!(windows(&app, WindowKind::Main).len(), before);
        let main = main_urls(&app);
        assert!(main.contains(&"https://a.test/".to_owned()), "{main:?}");
        assert!(main.contains(&"https://b.test/".to_owned()), "{main:?}");
    }

    fn app_with_hooks(dir: &std::path::Path, hooks: serde_json::Value) -> Arc<AppCoordinator> {
        std::fs::create_dir_all(dir.join("config")).expect("config dir");
        std::fs::write(dir.join("config/hooks.json"), hooks.to_string()).expect("hooks");
        let mut approvals = ardia_state::automation_rules::Approvals::default();
        for hook in ardia_state::automation_rules::parse_hooks_document(&hooks).hooks {
            if let Some(rule) = ardia_state::automation_rules::approval_for(&hook) {
                approvals.approve(rule, 1.0);
            }
        }
        std::fs::write(
            dir.join(ardia_state::automation_rules::APPROVALS_DOC),
            approvals.to_value().to_string(),
        )
        .expect("approvals");
        let store = Arc::new(BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(
                    ardia_state::persistence::session::LoadOptions::default(),
                ),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch("launch-hooks"),
        ));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = AppCoordinator::new(
            store,
            engine,
            CoordinatorConfig {
                data_dir: Some(dir.to_path_buf()),
                scratch: true,
                ..CoordinatorConfig::default()
            },
        );
        app.start();
        settle(&app);
        app.dispatch_action(ardia_state::actions::Action::UpdateSettings {
            patch: links_first(),
            from_sync: false,
        })
        .unwrap();
        settle(&app);
        app
    }

    struct Lines(Arc<parking_lot::Mutex<Vec<u8>>>);

    impl std::io::Write for Lines {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    struct Runner {
        connection: u64,
        lines: Arc<parking_lot::Mutex<Vec<u8>>>,
        loaded: Vec<ardia_state::automation_rules::HookSpec>,
    }

    impl Runner {
        fn serve(app: &AppCoordinator, hooks: &serde_json::Value, connection: u64) -> Self {
            let held = std::time::Instant::now();
            app.set_clock(move || held);
            let lines = Arc::new(parking_lot::Mutex::new(Vec::new()));
            let writer: crate::control_events::Writer =
                Arc::new(parking_lot::Mutex::new(Box::new(Lines(lines.clone()))));
            crate::control_events::connected(connection, writer);
            let (loaded, _) = app.active_decide_hooks();
            let (served, _) =
                crate::control_decide::serve_hooks(connection, Some(&hooks["hooks"]), &loaded)
                    .expect("served");
            assert_eq!(served.len(), loaded.len(), "every hook is served");
            Self {
                connection,
                lines,
                loaded,
            }
        }

        fn asked(&self, url: &str) -> serde_json::Value {
            for _ in 0..200 {
                let found = String::from_utf8(self.lines.lock().clone())
                    .expect("utf-8")
                    .lines()
                    .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
                    .find(|line| line["event"] == "tab.opening" && line["data"]["url"] == url);
                if let Some(found) = found {
                    return found;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            panic!("the program was never asked about {url}");
        }

        fn answer(&self, app: &AppCoordinator, url: &str, answer: serde_json::Value) {
            let asked = self.asked(url);
            crate::control_decide::answer(
                self.connection,
                &json!({ "decide": asked["decide"], "answer": answer }),
            )
            .expect("answered");
            for _ in 0..100 {
                settle(app);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
    }

    impl Drop for Runner {
        fn drop(&mut self) {
            let _ = crate::control_decide::serve_hooks(self.connection, None, &self.loaded);
        }
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_single_dash_private_launch_reaches_its_private_window_with_every_link() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let args = ["ardia", "-incognito", "https://a.test/", "https://b.test/"]
            .map(std::ffi::OsString::from);
        let crate::cli::CliOutcome::Run(launch) = crate::cli::parse(args, &|_| None) else {
            panic!("a single-dash private launch parses");
        };
        let app = app(links_first());
        let main_before = windows(&app, WindowKind::Main);
        app.take_launch(&launch.switches, launch.open_urls.clone());
        settle(&app);
        assert_eq!(
            incognito_urls(&app),
            [vec![
                "https://a.test/".to_owned(),
                "https://b.test/".to_owned()
            ]]
        );
        assert_eq!(windows(&app, WindowKind::Main), main_before);
    }

    #[cfg(not(target_os = "macos"))]
    fn regular_urls(app: &AppCoordinator) -> Vec<String> {
        let state = app.store().snapshot();
        let mut urls: Vec<String> = state
            .windows
            .values()
            .filter(|window| window.kind != WindowKind::Incognito)
            .flat_map(|window| window.tab_ids.iter())
            .filter_map(|tab| state.tabs.get(tab).map(|tab| tab.url.clone()))
            .collect();
        urls.sort();
        urls
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_private_launch_link_never_reaches_a_regular_window_or_little_ardia() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let app = app(SettingsPatch::new().set("openLinksInLittleArdia", true));
        let regular_before = regular_urls(&app);
        app.take_launch(&["--incognito".to_owned()], launch(&["https://c.test/"]));
        settle(&app);
        assert_eq!(incognito_urls(&app), [vec!["https://c.test/".to_owned()]]);
        assert_eq!(regular_urls(&app), regular_before);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_private_launch_without_links_opens_a_private_window() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let app = app(links_first());
        let main_before = windows(&app, WindowKind::Main).len();
        app.take_launch(&["--incognito".to_owned()], Vec::new());
        settle(&app);
        let private = windows(&app, WindowKind::Incognito);
        assert_eq!(private.len(), 1);
        assert_eq!(private[0].0, 1, "the private window opens on a New Tab");
        assert_eq!(windows(&app, WindowKind::Main).len(), main_before);

        app.take_launch(
            &["--incognito".to_owned()],
            launch(&["javascript:alert(1)"]),
        );
        settle(&app);
        assert_eq!(
            windows(&app, WindowKind::Incognito).len(),
            2,
            "a private launch whose links can't open still opens its private window"
        );
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_new_window_launch_opens_its_links_in_a_window_of_their_own() {
        use crate::coordinator::ShellEffect;

        let _scope = crate::control_scope::ControlScope::isolated();
        let app = app(links_first());
        let before = windows(&app, WindowKind::Main).len();
        app.take_launch(
            &["--new-window".to_owned()],
            launch(&[
                "ardia://settings/passwords",
                "https://a.test/",
                "ardia://settings",
                "https://b.test/",
            ]),
        );
        settle(&app);
        let main = windows(&app, WindowKind::Main);
        assert_eq!(main.len(), before + 1);
        assert_eq!(
            main.last().unwrap().1,
            ["https://a.test/", "https://b.test/"],
            "settings links open their pane, never a tab"
        );
        assert!(incognito_urls(&app).is_empty());
        let settings: Vec<ShellEffect> = app
            .take_effects()
            .into_iter()
            .filter(|e| matches!(e, ShellEffect::OpenSettings(_)))
            .collect();
        assert_eq!(
            settings,
            [
                ShellEffect::OpenSettings(ardia_ui::settings::SettingsDestination::from_section(
                    "passwords",
                    None
                )),
                ShellEffect::OpenSettings(None),
            ]
        );

        app.take_launch(&["--new-window".to_owned()], Vec::new());
        app.take_launch(&[], launch(&["https://queued.test/"]));
        settle(&app);
        assert_eq!(
            windows(&app, WindowKind::Main).len(),
            before + 1,
            "--new-window alone, or links without a switch, open what a plain start opens"
        );
        assert!(main_urls(&app).contains(&"https://queued.test/".to_owned()));
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_launch_window_opens_every_link_past_the_socket_cap() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let app = app(links_first());
        let links: Vec<String> = (0..super::LAUNCH_URLS + 6)
            .map(|index| format!("https://many.test/{index}"))
            .collect();
        app.take_launch(&["--incognito".to_owned()], links.clone());
        app.take_launch(&["--new-window".to_owned()], links.clone());
        settle(&app);
        assert_eq!(incognito_urls(&app), std::slice::from_ref(&links));
        assert_eq!(windows(&app, WindowKind::Main).last().unwrap().1, links);
    }

    #[test]
    fn a_launch_new_window_asks_tab_opening_and_private_windows_are_never_asked() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let _started = crate::telemetry::test_client::start_isolated(true);
        let dir = tempfile::tempdir().expect("dir");
        let app = app_with_hooks(
            dir.path(),
            json!({ "hooks": [
                { "name": "Block", "on": "tab.opening", "match": ["*://b.test/*"], "cancel": true }
            ] }),
        );
        let _ = switch_windows_counted();
        let before = windows(&app, WindowKind::Main).len();
        app.open_switch_window(
            false,
            launch(&["https://b.test/", "https://a.test/", "https://b.test/later"]),
        );
        settle(&app);
        let main = windows(&app, WindowKind::Main);
        assert_eq!(main.len(), before + 1);
        assert_eq!(
            main.last().unwrap().1,
            ["https://a.test/"],
            "a cancelled link never opens, first or later"
        );

        app.open_switch_window(false, launch(&["https://b.test/only"]));
        settle(&app);
        assert_eq!(
            windows(&app, WindowKind::Main).len(),
            before + 1,
            "a new window whose every link is cancelled doesn't open"
        );

        app.open_switch_window(true, launch(&["https://b.test/private"]));
        settle(&app);
        assert_eq!(
            incognito_urls(&app),
            [vec!["https://b.test/private".to_owned()]]
        );
        assert_eq!(
            switch_windows_counted(),
            2,
            "only windows that opened are counted"
        );
    }

    #[test]
    fn a_decided_first_link_that_is_the_home_page_is_not_asked_again() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let dir = tempfile::tempdir().expect("dir");
        let app = app_with_hooks(
            dir.path(),
            json!({ "hooks": [
                { "name": "NoHome", "on": "tab.opening", "match": ["*://home.test/*"], "cancel": true }
            ] }),
        );
        app.dispatch_action(ardia_state::actions::Action::UpdateSettings {
            patch: SettingsPatch::new().set("newTabUrl", "https://home.test/"),
            from_sync: false,
        })
        .unwrap();
        settle(&app);
        let before = windows(&app, WindowKind::Main).len();
        app.open_decided_window(
            "https://home.test/".to_owned(),
            std::collections::VecDeque::new(),
            None,
        );
        settle(&app);
        let main = windows(&app, WindowKind::Main);
        assert_eq!(main.len(), before + 1);
        assert_eq!(main.last().unwrap().1, ["https://home.test/"]);
    }

    #[test]
    fn a_launch_window_decided_after_quit_begins_does_not_open() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let app = app(links_first());
        let before = app.store().snapshot().window_order.len();
        app.begin_shutdown();
        app.open_decided_window(
            "https://a.test/".to_owned(),
            std::collections::VecDeque::new(),
            None,
        );
        settle(&app);
        assert_eq!(app.store().snapshot().window_order.len(), before);
    }

    #[test]
    fn a_launch_new_window_waiting_on_a_hook_program_holds_quit_then_opens_when_it_decides() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let _started = crate::telemetry::test_client::start_isolated(true);
        let dir = tempfile::tempdir().expect("dir");
        let hooks = json!({ "hooks": [
            { "name": "Ask", "on": "tab.opening", "run": ["/bin/cat"] }
        ] });
        let app = app_with_hooks(dir.path(), hooks.clone());
        let runner = Runner::serve(&app, &hooks, 9_389_001);
        let _ = switch_windows_counted();
        let before = windows(&app, WindowKind::Main).len();
        app.open_switch_window(false, launch(&["https://a.test/"]));
        settle(&app);
        assert_eq!(windows(&app, WindowKind::Main).len(), before);
        assert_eq!(switch_windows_counted(), 0);
        assert!(app.links_wait_on_hooks());
        runner.answer(&app, "https://a.test/", json!({}));
        let main = windows(&app, WindowKind::Main);
        assert_eq!(main.len(), before + 1);
        assert_eq!(main.last().unwrap().1, ["https://a.test/"]);
        assert_eq!(switch_windows_counted(), 1);
        assert!(!app.links_wait_on_hooks());
    }
}
