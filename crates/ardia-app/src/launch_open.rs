pub(crate) mod handoff;

use std::sync::Weak;

use ardia_state::actions::{Action, NewTab};
use ardia_state::windows::WindowKind;
use ardia_state::{ProfileId, TabId, WindowId};
use futures::FutureExt;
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

fn admitted_link(first: String, verdict: Option<Opening>) -> Option<String> {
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

pub(crate) fn window_params_schema() -> Value {
    let urls = json!({"type":"array", "items":{"type":"string"}, "maxItems":LAUNCH_URLS});
    json!({
        "type": "object",
        "oneOf": [
            {
                "properties": {"private":{"type":"boolean"}, "urls":urls},
                "additionalProperties": false
            },
            {
                "properties": {
                    "private": {"type":"boolean"},
                    "more": {"type":"boolean"},
                    "continuation": {"type":"string", "minLength":1, "maxLength":64},
                    "urls": urls
                },
                "required": ["private", "more"],
                "additionalProperties": false,
                "if": {"anyOf":[{"properties":{"more":{"const":true}}}, {"required":["continuation"]}]},
                "then": {"required":["urls"], "properties":{"urls":{"minItems":1}}}
            }
        ]
    })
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

#[derive(Default)]
struct LaunchProgress {
    window: Option<WindowId>,
    last: Option<TabId>,
    links: usize,
    activation: ardia_engine::LinkActivation,
}

impl LaunchProgress {
    fn open_decided(
        &mut self,
        app: &AppCoordinator,
        private: bool,
        url: Option<String>,
        require_profile: Option<ProfileId>,
        counters: &'static [&'static str],
    ) -> Result<(), ControlError> {
        if app.is_shutting_down() {
            return Err(ControlError::new("failed", QUITTING));
        }
        if url.as_deref().is_some_and(|url| {
            app.opened_as_settings(
                url,
                self.activation != ardia_engine::LinkActivation::Background,
            )
        }) {
            self.links += 1;
            return Ok(());
        }
        let kind = if private {
            WindowKind::Incognito
        } else {
            WindowKind::Main
        };
        if let Some(id) = &self.window
            && app
                .store()
                .snapshot()
                .window(id.as_str())
                .is_none_or(|w| w.kind != kind)
        {
            return Err(ControlError::new("no_window", "The launch window closed."));
        }
        let has_link = url.is_some();
        let action = match &self.window {
            None if self.activation == ardia_engine::LinkActivation::Background => {
                Action::OpenBackgroundWindow {
                    kind,
                    profile: app.store().snapshot().last_active_profile(),
                    url: url.unwrap_or_default(),
                }
            }
            None => Action::OpenWindow {
                kind,
                profile: None,
                url,
                frame: None,
            },
            Some(window) => Action::NewTab {
                window: window.clone(),
                tab: NewTab {
                    url,
                    background: true,
                    after: self.last.clone(),
                    require_profile,
                    ..NewTab::default()
                },
            },
        };
        let opened = crate::control_decide::passing_gate(|| app.dispatch_action(action))
            .map_err(|problem| ControlError::new("failed", problem.to_string()))?;
        if self.window.is_none() {
            let window = opened
                .window
                .ok_or_else(|| ControlError::new("failed", "no window opened"))?;
            if let ardia_engine::LinkActivation::Token(token) = std::mem::take(&mut self.activation)
            {
                app.effect(ShellEffect::FocusWindowWithToken {
                    window: window.clone(),
                    token,
                });
            }
            self.window = Some(window);
            for name in counters {
                ardia_telemetry::counts::count(name);
            }
        }
        if let Some(tab) = opened.tab {
            self.last = Some(tab);
            self.links += usize::from(has_link);
        }
        Ok(())
    }

    async fn decide_link(
        &mut self,
        weak: &Weak<AppCoordinator>,
        private: bool,
        url: String,
        counters: &'static [&'static str],
        connection: u64,
    ) -> Result<(), ControlError> {
        let app = || {
            let app = weak
                .upgrade()
                .ok_or_else(|| ControlError::new("failed", QUITTING))?;
            app.control_admits(connection, OPEN_WINDOW)?;
            Ok::<_, ControlError>(app)
        };
        if private {
            return self.open_decided(app()?.as_ref(), true, Some(url), None, counters);
        }
        let (send, receive) = futures::channel::oneshot::channel();
        let require_profile = {
            let app = app()?;
            let ask = OpeningAsk {
                url: url.clone(),
                via: if self.window.is_some() {
                    "newTab"
                } else {
                    "external"
                },
                window: self.window.clone(),
                tab: None,
                profile: self.window.as_ref().and_then(|id| {
                    app.store()
                        .snapshot()
                        .window(id.as_str())
                        .map(|w| w.profile_id.clone())
                }),
            };
            let profile = ask.profile.clone();
            app.decide_opening_then(ask, move |_, verdict| {
                let _ = send.send(verdict);
            });
            profile
        };
        let verdict = receive
            .await
            .map_err(|_| ControlError::new("failed", QUITTING))?;
        if let Some(url) = admitted_link(url, verdict) {
            let settings = matches!(
                crate::links::app_link_action(&url),
                Some(crate::links::AppLinkAction::Settings(_))
            );
            if settings || handoff::allows_link(app()?.as_ref(), &url).await? {
                self.open_decided(app()?.as_ref(), false, Some(url), require_profile, counters)?;
            }
        }
        Ok(())
    }

    async fn run(
        weak: Weak<AppCoordinator>,
        private: bool,
        targets: Vec<String>,
        counters: &'static [&'static str],
        activation: ardia_engine::LinkActivation,
    ) -> Result<Value, ControlError> {
        let app = || {
            weak.upgrade()
                .ok_or_else(|| ControlError::new("failed", QUITTING))
        };
        let mut progress = Self {
            activation,
            ..Self::default()
        };
        for url in targets {
            progress
                .decide_link(&weak, private, url, counters, 0)
                .await?;
        }
        if private && progress.window.is_none() {
            progress.open_decided(app()?.as_ref(), true, None, None, counters)?;
        }
        Ok(
            json!({"opened": progress.window.is_some() || progress.links > 0, "links": progress.links}),
        )
    }
}

impl AppCoordinator {
    pub(crate) fn open_launch_urls(
        &self,
        params: &Value,
        mut activation: ardia_engine::LinkActivation,
    ) -> Result<Value, ControlError> {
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
            if self.open_url_activated(url, Batch { index, len, id }, activation.take_for_link()) {
                opened += 1;
            }
        }
        if len > 1 {
            ardia_telemetry::counts::count(LINK_BATCHES);
        }
        Ok(json!({ "opened": opened }))
    }

    pub(crate) fn open_launch_window(&self, params: &Value) -> Result<Value, ControlError> {
        let (send, mut receive) = futures::channel::oneshot::channel();
        self.open_launch_window_then(params, move |answer| {
            let _ = send.send(answer);
        });
        receive.try_recv().ok().flatten().unwrap_or_else(|| {
            Err(ControlError::new(
                "failed",
                crate::control_protocol::NO_ANSWER_IN_TIME,
            ))
        })
    }

    fn launch_targets(&self, params: &Value) -> Result<(bool, Vec<String>), ControlError> {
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
        if self.is_shutting_down() {
            return Err(ControlError::new("failed", QUITTING));
        }
        Ok((private, targets))
    }

    fn open_launch_home(&self) -> Result<(), ControlError> {
        if !self.try_open_home_window(None) {
            return Err(ControlError::new("failed", "No window opened."));
        }
        ardia_telemetry::counts::count(WINDOWS_OPENED);
        Ok(())
    }

    pub(crate) fn open_launch_window_then(
        &self,
        params: &Value,
        done: impl FnOnce(Result<Value, ControlError>) + 'static,
    ) {
        match self.launch_targets(params) {
            Err(problem) => done(Err(problem)),
            Ok((false, targets)) if targets.is_empty() => {
                done(
                    self.open_launch_home()
                        .map(|()| json!({"opened":true,"links":0})),
                );
            }
            Ok((private, targets)) => self.start_launch_window(
                private,
                targets,
                &[WINDOWS_OPENED],
                ardia_engine::LinkActivation::Normal,
                done,
            ),
        }
    }

    fn start_launch_window(
        &self,
        private: bool,
        targets: Vec<String>,
        counters: &'static [&'static str],
        activation: ardia_engine::LinkActivation,
        done: impl FnOnce(Result<Value, ControlError>) + 'static,
    ) {
        let weak = self.weak();
        let mut launch = Box::pin(LaunchProgress::run(
            weak.clone(),
            private,
            targets,
            counters,
            activation,
        ));
        if let Some(answer) = launch.as_mut().now_or_never() {
            done(answer);
            return;
        }
        self.hold_quit_for_a_decision();
        self.spawn(async move {
            let answer = launch.await;
            if let Some(app) = weak.upgrade() {
                app.release_quit_for_a_decision();
            }
            done(answer);
        });
    }

    pub(crate) fn take_launch(&self, switches: &[String], urls: Vec<String>) {
        match launch_window_switch(switches) {
            Some(LaunchWindow::Private) => {
                self.after_first_windows(move |app| {
                    app.open_switch_window(true, urls, &[SWITCH_WINDOWS_OPENED])
                });
            }
            Some(LaunchWindow::New) if !urls.is_empty() => {
                self.after_first_windows(move |app| {
                    app.open_switch_window(false, urls, &[SWITCH_WINDOWS_OPENED])
                });
            }
            _ => self.queue_urls(urls),
        }
    }

    fn open_switch_window(
        &self,
        private: bool,
        urls: Vec<String>,
        counters: &'static [&'static str],
    ) {
        self.open_switch_window_activated(
            private,
            urls,
            counters,
            ardia_engine::LinkActivation::Normal,
        );
    }

    fn open_switch_window_activated(
        &self,
        private: bool,
        urls: Vec<String>,
        counters: &'static [&'static str],
        activation: ardia_engine::LinkActivation,
    ) {
        if self.is_shutting_down() {
            log::info!("a launch asked for a window while Ardia quits");
            return;
        }
        let search = self.store().snapshot().default_search_engine().url;
        let targets: Vec<String> = urls
            .iter()
            .filter_map(|input| launch_window_target(input, &search))
            .collect();
        if targets.len() < urls.len() {
            log::info!(
                "{} of a launch's links can't open",
                urls.len() - targets.len()
            );
        }
        self.start_launch_window(private, targets, counters, activation, |answer| {
            if let Err(problem) = answer {
                log::warn!("a launch's window couldn't open: {}", problem.message);
            }
        });
    }

    fn opened_as_settings(&self, url: &str, activate: bool) -> bool {
        let Some(crate::links::AppLinkAction::Settings(destination)) =
            crate::links::app_link_action(url)
        else {
            return false;
        };
        ardia_telemetry::counts::count("incoming_links_settings");
        self.effect(ShellEffect::OpenSettings {
            destination,
            activate,
        });
        true
    }

    pub(crate) fn open_relaunch_window(
        &self,
        private: bool,
        urls: &[String],
        activation: ardia_engine::LinkActivation,
    ) {
        if self.is_shutting_down() {
            log::info!("another launch asked for a window while Ardia quits");
            return;
        }
        if private || !urls.is_empty() {
            self.open_switch_window_activated(
                private,
                urls.to_vec(),
                &[WINDOWS_OPENED, SWITCH_WINDOWS_OPENED],
                activation,
            );
            return;
        }
        ardia_telemetry::counts::count(WINDOWS_OPENED);
        if activation == ardia_engine::LinkActivation::Background {
            let profile = self.store().snapshot().last_active_profile();
            self.dispatch_quietly(Action::OpenBackgroundWindow {
                kind: WindowKind::Main,
                profile,
                url: String::new(),
            });
            return;
        }
        if self.store().snapshot().main_window_for(None).is_none() {
            self.open_last_window_or_new(crate::last_window::LastWindowSource::Launch);
        } else {
            self.open_home_window_now(None);
        }
        if let ardia_engine::LinkActivation::Token(token) = activation
            && let Some(window) = self.store().snapshot().focus_order.first().cloned()
        {
            self.effect(ShellEffect::FocusWindowWithToken { window, token });
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ardia_engine::{BrowserEngine, MockBrowserEngine};

    use ardia_state::settings::SettingsPatch;
    use ardia_state::windows::WindowKind;
    use serde_json::json;

    use crate::coordinator::{AppCoordinator, CoordinatorConfig};

    fn app(patch: SettingsPatch) -> Arc<AppCoordinator> {
        let store = Arc::new(crate::test_fixtures::fresh_store(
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
    fn a_forwarded_window_decides_the_first_regular_link_but_never_private_links() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let dir = tempfile::tempdir().unwrap();
        let app = app_with_hooks(
            dir.path(),
            json!({ "hooks": [
                { "name": "Block", "on": "tab.opening", "match": ["*://b.test/*"], "cancel": true },
                { "name": "Rewrite", "on": "tab.opening", "match": ["*://a.test/*"],
                  "rewrite": [{ "match": "*://a.test/*", "to": "https://rewritten.test/" }] }
            ] }),
        );
        let before = windows(&app, WindowKind::Main).len();
        let private = ["https://b.test/", "https://a.test/"];
        app.answer_control("open_window", &json!({ "private": true, "urls": private }))
            .unwrap();
        settle(&app);
        assert_eq!(incognito_urls(&app), [launch(&private)]);
        let blocked = app
            .answer_control("open_window", &json!({"urls":["https://b.test/"]}))
            .unwrap();
        assert_eq!(blocked, json!({"opened":false,"links":0}));
        assert_eq!(windows(&app, WindowKind::Main).len(), before);
        let urls = [
            "https://b.test/",
            "ardia://settings",
            "https://a.test/",
            "https://b.test/later",
            "https://c.test/",
        ];
        let partial = app
            .answer_control("open_window", &json!({"urls":urls}))
            .unwrap();
        assert_eq!(partial, json!({"opened":true,"links":3}));
        settle(&app);
        assert_eq!(
            windows(&app, WindowKind::Main).last().unwrap().1,
            ["https://rewritten.test/", "https://c.test/"]
        );
    }

    #[test]
    fn forwarded_window_waits_for_the_hook_before_replying() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let dir = tempfile::tempdir().unwrap();
        let hooks = json!({ "hooks": [{ "name":"Ask", "on":"tab.opening", "run":["/bin/cat"] }] });
        let app = app_with_hooks(dir.path(), hooks.clone());
        let runner = Runner::serve(&app, &hooks, 9_389_002);
        let weak = app.weak();
        let request = json!({"id":7,"method":"open_window","params":{"urls":["https://a.test/"]}});
        let call = std::thread::spawn(move || {
            crate::ipc::wire::answer_line(request.to_string().as_bytes(), &weak)
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while app.queued_jobs() == 0 && std::time::Instant::now() < deadline {
            std::thread::yield_now();
        }
        settle(&app);
        assert!(app.links_wait_on_hooks());
        runner.answer(&app, "https://a.test/", json!({"cancel":true}));
        assert_eq!(
            call.join().unwrap(),
            json!({"id":7,"result":{"opened":false,"links":0}})
        );
        assert!(!app.links_wait_on_hooks());
    }

    #[test]
    fn a_forwarded_window_opens_settings_as_panes_and_keeps_web_links_in_order() {
        use crate::coordinator::ShellEffect;

        let _scope = crate::control_scope::ControlScope::isolated();
        let app = app(links_first());
        let before = windows(&app, WindowKind::Main).len();
        for urls in [
            vec!["ardia://settings"],
            vec![
                "ardia://settings/passwords",
                "https://a.test/",
                "ardia://settings",
                "https://b.test/",
            ],
        ] {
            let reply = app
                .answer_control("open_window", &json!({ "private": false, "urls": urls }))
                .unwrap();
            assert_eq!(reply, json!({ "opened": true, "links": urls.len() }));
            settle(&app);
        }
        let main = windows(&app, WindowKind::Main);
        assert_eq!(main.len(), before + 1);
        assert_eq!(
            main.last().unwrap().1,
            ["https://a.test/", "https://b.test/"]
        );
        let panes = app
            .take_effects()
            .into_iter()
            .filter(|e| matches!(e, ShellEffect::OpenSettings { .. }))
            .count();
        assert_eq!(panes, 3);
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
        let store = Arc::new(crate::test_fixtures::fresh_store(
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

        mock.emit(ardia_engine::EngineEvent::WindowRequested {
            private: false,
            urls: Vec::new(),
            activation: Default::default(),
        });
        settle(&app);
        assert_eq!(
            windows(&app, WindowKind::Main),
            [(1, vec!["https://kept.test/".to_owned()])],
            "the kept last window comes back instead of going to Recently Closed"
        );
        assert!(app.store().snapshot().closed.windows.is_empty());

        mock.emit(ardia_engine::EngineEvent::WindowRequested {
            private: false,
            urls: Vec::new(),
            activation: ardia_engine::LinkActivation::Token("xdg-bare".to_owned()),
        });
        settle(&app);
        assert_eq!(windows(&app, WindowKind::Main).len(), 2);
        assert!(app.take_effects().iter().any(|effect| matches!(
            effect,
            crate::coordinator::ShellEffect::FocusWindowWithToken { token, .. }
                if token == "xdg-bare"
        )));
    }

    #[test]
    fn a_relaunch_asking_for_a_private_or_new_window_opens_one_with_its_links() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let _started = crate::telemetry::test_client::start_isolated(true);
        let mock = Arc::new(MockBrowserEngine::started());
        let store = Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("relaunch-private"),
        ));
        let engine: Arc<dyn BrowserEngine> = mock.clone();
        let app = AppCoordinator::new(store, engine, CoordinatorConfig::default());
        app.start();
        settle(&app);
        let main_before = windows(&app, WindowKind::Main);
        let _ = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());

        mock.emit(ardia_engine::EngineEvent::WindowRequested {
            private: true,
            urls: Vec::new(),
            activation: ardia_engine::LinkActivation::Token("xdg-private".to_owned()),
        });
        settle(&app);
        assert_eq!(windows(&app, WindowKind::Incognito).len(), 1);
        assert_eq!(windows(&app, WindowKind::Main), main_before);
        assert!(app.take_effects().iter().any(|effect| matches!(
            effect,
            crate::coordinator::ShellEffect::FocusWindowWithToken { token, .. }
                if token == "xdg-private"
        )));

        mock.emit(ardia_engine::EngineEvent::WindowRequested {
            private: true,
            urls: vec!["https://private.test/".to_owned()],
            activation: Default::default(),
        });
        settle(&app);
        let private = incognito_urls(&app);
        assert_eq!(private.len(), 2);
        assert_eq!(private[1], ["https://private.test/"]);

        mock.emit(ardia_engine::EngineEvent::WindowRequested {
            private: false,
            urls: vec!["https://a.test/".to_owned(), "https://b.test/".to_owned()],
            activation: Default::default(),
        });
        settle(&app);
        let focused_before = app.store().snapshot().focus_order.first().cloned();
        mock.emit(ardia_engine::EngineEvent::WindowRequested {
            private: true,
            urls: vec!["https://bg.test/".to_owned()],
            activation: ardia_engine::LinkActivation::Background,
        });
        settle(&app);
        assert_eq!(
            app.store().snapshot().focus_order.first().cloned(),
            focused_before,
            "a background relaunch window never takes focus"
        );
        let main = windows(&app, WindowKind::Main);
        assert_eq!(main.len(), main_before.len() + 1);
        assert_eq!(
            main.last().unwrap().1,
            ["https://a.test/", "https://b.test/"]
        );
        assert!(
            !main_urls(&app).contains(&"https://private.test/".to_owned()),
            "a private launch's link never reaches a regular window"
        );
        let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        let of = |name: &str| counts.get(name).and_then(serde_json::Value::as_u64);
        assert_eq!(
            (of(super::WINDOWS_OPENED), of(super::SWITCH_WINDOWS_OPENED)),
            (Some(4), Some(4)),
            "each window a running Ardia opens for a launch switch counts as a relaunch window and a switch window"
        );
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
        let store = Arc::new(crate::test_fixtures::fresh_store(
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

    #[test]
    fn a_private_launch_handed_to_a_running_ardia_leaves_its_windows_alone() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let app = app(links_first());
        let main_before = windows(&app, WindowKind::Main);
        assert!(!main_before.is_empty());
        app.open_relaunch_window(true, &[], ardia_engine::LinkActivation::Normal);
        settle(&app);
        assert_eq!(windows(&app, WindowKind::Main), main_before);
        assert_eq!(windows(&app, WindowKind::Incognito).len(), 1);
    }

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
            .filter(|e| matches!(e, ShellEffect::OpenSettings { .. }))
            .collect();
        assert_eq!(
            settings,
            [
                ShellEffect::open_settings(ardia_ui::settings::SettingsDestination::from_section(
                    "passwords",
                    None
                )),
                ShellEffect::open_settings(None),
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
            &[super::SWITCH_WINDOWS_OPENED],
        );
        settle(&app);
        let main = windows(&app, WindowKind::Main);
        assert_eq!(main.len(), before + 1);
        assert_eq!(
            main.last().unwrap().1,
            ["https://a.test/"],
            "a cancelled link never opens, first or later"
        );

        app.open_switch_window(
            false,
            launch(&["https://b.test/only"]),
            &[super::SWITCH_WINDOWS_OPENED],
        );
        settle(&app);
        assert_eq!(
            windows(&app, WindowKind::Main).len(),
            before + 1,
            "a new window whose every link is cancelled doesn't open"
        );

        app.open_switch_window(
            true,
            launch(&["https://b.test/private"]),
            &[super::SWITCH_WINDOWS_OPENED],
        );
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
    fn launch_handoff_confirms_a_blank_window_when_the_home_link_is_vetoed() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let dir = tempfile::tempdir().unwrap();
        let app = app_with_hooks(
            dir.path(),
            json!({"hooks":[
                {"name":"Block","on":"tab.opening","match":["*://home.test/*"],"cancel":true}
            ]}),
        );
        app.dispatch_action(ardia_state::actions::Action::UpdateSettings {
            patch: SettingsPatch::new().set("newTabUrl", "https://home.test/"),
            from_sync: false,
        })
        .unwrap();
        settle(&app);
        let before = windows(&app, WindowKind::Main).len();
        let reply = forwarded(&app, json!({"private":false,"more":false,"urls":[]})).unwrap();
        assert_eq!(reply, json!({"accepted":[]}));
        let main = windows(&app, WindowKind::Main);
        assert_eq!(main.len(), before + 1);
        assert!(
            !main
                .last()
                .unwrap()
                .1
                .contains(&"https://home.test/".to_owned())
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
        super::LaunchProgress::default()
            .open_decided(
                &app,
                false,
                Some("https://home.test/".to_owned()),
                None,
                &[super::SWITCH_WINDOWS_OPENED],
            )
            .unwrap();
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
        super::LaunchProgress::default()
            .open_decided(
                &app,
                false,
                Some("https://a.test/".to_owned()),
                None,
                &[super::SWITCH_WINDOWS_OPENED],
            )
            .unwrap_err();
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
        app.open_switch_window(
            false,
            launch(&["https://a.test/"]),
            &[super::SWITCH_WINDOWS_OPENED],
        );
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
    #[test]
    fn a_link_veto_precedes_a_regular_window_reply_and_leaves_private_links_alone() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let dir = tempfile::tempdir().unwrap();
        let app = app_with_hooks(
            dir.path(),
            json!({"hooks":[
                {"name":"Block","on":"link.opening","match":["*://b.test/*"],"drop":true}
            ]}),
        );
        let before = windows(&app, WindowKind::Main).len();
        let urls = ["https://b.test/", "https://a.test/", "https://b.test/"];
        assert_eq!(
            forwarded(&app, json!({"urls":[urls[0]]})).unwrap(),
            json!({"opened":false,"links":0})
        );
        assert_eq!(windows(&app, WindowKind::Main).len(), before);
        assert_eq!(
            forwarded(&app, json!({"private":false,"more":false,"urls":urls})).unwrap(),
            json!({"accepted":[1]})
        );
        assert_eq!(
            windows(&app, WindowKind::Main).last().unwrap().1,
            ["https://a.test/"]
        );
        assert_eq!(
            forwarded(&app, json!({"private":true,"urls":urls})).unwrap(),
            json!({"opened":true,"links":3})
        );
        assert_eq!(incognito_urls(&app), [launch(&urls)]);
    }

    fn forwarded(
        app: &AppCoordinator,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, crate::ipc::ControlError> {
        let (tx, rx) = std::sync::mpsc::channel();
        let done = move |answer| tx.send(answer).unwrap();
        if params.get("more").is_some() {
            super::handoff::receive(app, 0, params, Box::new(done));
        } else {
            app.open_launch_window_then(&params, done);
        }
        settle(app);
        rx.try_recv().unwrap()
    }

    #[test]
    fn continued_launch_keeps_one_window_and_cannot_switch_privacy_or_replay() {
        let _scope = crate::control_scope::ControlScope::isolated();
        for (private, kind) in [(true, WindowKind::Incognito), (false, WindowKind::Main)] {
            let app = app(links_first());
            let before = windows(&app, kind).len();
            let links: Vec<_> = (0..65).map(|i| format!("https://a.test/{i}")).collect();
            let first = forwarded(
                &app,
                json!({"private":private,"more":true,"urls":&links[..64]}),
            )
            .unwrap();
            assert_eq!(first["accepted"].as_array().unwrap().len(), 64);
            let mut next = json!({"private":!private,"more":false,"continuation":first["continuation"],"urls":&links[64..]});
            assert!(forwarded(&app, next.clone()).is_err());
            next["private"] = json!(private);
            assert_eq!(
                forwarded(&app, next.clone()).unwrap(),
                json!({"accepted":[0]})
            );
            assert!(forwarded(&app, next).is_err());
            let all = windows(&app, kind);
            assert_eq!(all.len(), before + 1);
            assert_eq!(all.last().unwrap().1, links);
        }
    }

    #[test]
    fn forwarded_launch_respects_cancellation_settings_and_private_links() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let dir = tempfile::tempdir().unwrap();
        let app = app_with_hooks(
            dir.path(),
            json!({"hooks":[{"name":"Block","on":"tab.opening","match":["*://b.test/*"],"cancel":true}]}),
        );
        let before = windows(&app, WindowKind::Main).len();
        let first = forwarded(&app,json!({"private":false,"more":true,"urls":["https://b.test/","ardia://settings","data:text/html,x"]})).unwrap();
        assert_eq!(first["accepted"], json!([1]));
        assert_eq!(windows(&app, WindowKind::Main).len(), before);
        assert!(
            app.take_effects()
                .iter()
                .any(|e| matches!(e, crate::coordinator::ShellEffect::OpenSettings { .. }))
        );
        let next = forwarded(&app,json!({"private":false,"more":false,"continuation":first["continuation"],"urls":["https://a.test/","https://b.test/","ardia://settings","https://c.test/"]})).unwrap();
        assert_eq!(next["accepted"], json!([0, 2, 3]));
        assert_eq!(
            windows(&app, WindowKind::Main).last().unwrap().1,
            ["https://a.test/", "https://c.test/"]
        );
        forwarded(
            &app,
            json!({"private":true,"more":false,"urls":["https://b.test/"]}),
        )
        .unwrap();
        assert_eq!(incognito_urls(&app)[0], ["https://b.test/"]);
    }

    #[test]
    fn forwarded_launch_waits_for_a_rewrite_before_opening() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let dir = tempfile::tempdir().unwrap();
        let hooks = json!({"hooks":[{"name":"Ask","on":"tab.opening","run":["/bin/cat"]}]});
        let app = app_with_hooks(dir.path(), hooks.clone());
        let runner = Runner::serve(&app, &hooks, 9389002);
        let before = windows(&app, WindowKind::Main).len();
        let (tx, rx) = std::sync::mpsc::channel();
        super::handoff::receive(
            &app,
            0,
            json!({"private":false,"more":false,"urls":["https://a.test/"]}),
            Box::new(move |result| tx.send(result).unwrap()),
        );
        settle(&app);
        assert!(rx.try_recv().is_err());
        assert_eq!(windows(&app, WindowKind::Main).len(), before);
        runner.answer(
            &app,
            "https://a.test/",
            json!({"url":"https://rewritten.test/"}),
        );
        assert_eq!(rx.try_recv().unwrap().unwrap(), json!({"accepted":[0]}));
        assert_eq!(
            windows(&app, WindowKind::Main).last().unwrap().1,
            ["https://rewritten.test/"]
        );
    }

    #[test]
    fn launch_handoff_pending_tab_cannot_move_to_another_profile() {
        use ardia_state::actions::{Action, NewTab};

        let _scope = crate::control_scope::ControlScope::isolated();
        let dir = tempfile::tempdir().unwrap();
        let hooks = json!({"hooks":[{"name":"Ask","on":"tab.opening","match":["*://b.test/*"],"run":["/bin/cat"]}]});
        let app = app_with_hooks(dir.path(), hooks.clone());
        let runner = Runner::serve(&app, &hooks, 9389003);
        let work = app
            .dispatch_action(Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .unwrap()
            .profile
            .unwrap();
        let first = forwarded(
            &app,
            json!({"private":false,"more":true,"urls":["https://a.test/"]}),
        )
        .unwrap();
        let window = app.store().snapshot().window_order.last().unwrap().clone();
        let (tx, rx) = std::sync::mpsc::channel();
        super::handoff::receive(
            &app,
            0,
            json!({"private":false,"more":false,"continuation":first["continuation"],"urls":["https://b.test/"]}),
            Box::new(move |reply| tx.send(reply).unwrap()),
        );
        settle(&app);
        runner.asked("https://b.test/");
        app.dispatch_action(Action::SwitchProfile {
            window,
            profile: work,
        })
        .unwrap();
        runner.answer(&app, "https://b.test/", json!({}));
        assert!(
            rx.try_recv()
                .unwrap()
                .unwrap_err()
                .message
                .contains(NewTab::PROFILE_MOVED)
        );
        assert!(!main_urls(&app).contains(&"https://b.test/".to_owned()));
    }

    #[test]
    fn launch_handoff_abandoned_veto_preserves_the_newer_continuation() {
        use crate::request_ticket::{self, Ticket};
        use std::sync::atomic::Ordering;

        let _scope = crate::control_scope::ControlScope::isolated();
        let dir = tempfile::tempdir().unwrap();
        let hooks = json!({"hooks":[{"name":"Ask","on":"tab.opening","run":["/bin/cat"]}]});
        let app = app_with_hooks(dir.path(), hooks.clone());
        let runner = Runner::serve(&app, &hooks, 9389004);
        let (tx, rx) = std::sync::mpsc::channel();
        let abandoned = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let ticket = Ticket::admitted(
            app.clock(),
            std::time::Duration::from_secs(5),
            abandoned.clone(),
        );
        request_ticket::under(Some(ticket), || {
            super::handoff::receive(
                &app,
                0,
                json!({"private":false,"more":true,"urls":["https://a.test/"]}),
                Box::new(move |reply| tx.send(reply).unwrap()),
            );
        });
        settle(&app);
        runner.asked("https://a.test/");
        abandoned.store(true, Ordering::Release);
        let newer = forwarded(
            &app,
            json!({"private":true,"more":true,"urls":["https://b.test/"]}),
        )
        .unwrap();
        runner.answer(&app, "https://a.test/", json!({"cancel":true}));
        let last = forwarded(&app, json!({"private":true,"more":false,"continuation":newer["continuation"],"urls":["https://c.test/"]})).unwrap();
        assert_eq!(last["accepted"], json!([0]));
        assert_eq!(
            rx.try_recv().unwrap().unwrap_err().message,
            crate::control_protocol::NO_ANSWER_IN_TIME
        );
    }

    #[test]
    fn closing_a_launch_window_does_not_redirect_the_continuation() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let app = app(links_first());
        let first = forwarded(
            &app,
            json!({"private":true,"more":true,"urls":["https://a.test/"]}),
        )
        .unwrap();
        let window = app.store().snapshot().window_order.last().unwrap().clone();
        app.dispatch_action(ardia_state::actions::Action::CloseWindow { window })
            .unwrap();
        settle(&app);
        let next = json!({"private":true,"more":false,"continuation":first["continuation"],"urls":["https://b.test/"]});
        assert_eq!(forwarded(&app, next).unwrap_err().code, "no_window");
        assert!(incognito_urls(&app).is_empty());
        assert!(!main_urls(&app).contains(&"https://b.test/".to_owned()));
    }
}
