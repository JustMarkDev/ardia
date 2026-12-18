use std::any::Any;
use std::sync::{Arc, Weak};

use ardia_state::windows::{Toast, ToastKind};
use ardia_state::{Action, BrowserState, ProfileId, TabId};
use serde_json::{Value, json};

use ardia_ui::UiHost as _;

use crate::coordinator::AppCoordinator;

pub type Done = Box<dyn FnOnce(Result<Value, String>) + Send>;
pub type Guard = Box<dyn Any + Send>;
pub type Watcher = Box<dyn Fn(Arc<BrowserState>) + Send + Sync>;

#[derive(Clone, Debug)]
pub struct StateUpdate {
    pub state: Arc<BrowserState>,
    pub history_deleted_profiles: Vec<ProfileId>,
}

pub type UpdateWatcher = Box<dyn Fn(StateUpdate) + Send + Sync>;

#[derive(Clone, Debug, PartialEq)]
pub enum DevtoolsOp {
    Open {
        tab: TabId,
        owner: String,
    },
    Send {
        session: i64,
        owner: String,
        profile: String,
        method: String,
        params: Option<Value>,
        child: Option<String>,
    },
    Close {
        session: i64,
        owner: String,
        profile: String,
    },
}

pub trait V3Env: Send + Sync {
    fn state(&self) -> Option<Arc<BrowserState>>;

    fn watch(&self, changed: Watcher) -> Option<Guard>;

    fn watch_updates(&self, changed: UpdateWatcher) -> Option<Guard> {
        self.watch(Box::new(move |state| {
            changed(StateUpdate {
                state,
                history_deleted_profiles: Vec::new(),
            });
        }))
    }

    fn dispatch(&self, action: Action) -> Result<Option<TabId>, String>;

    fn dispatch_outcome(&self, action: Action) -> Result<ardia_state::actions::Outcome, String> {
        self.dispatch(action)
            .map(|tab| ardia_state::actions::Outcome {
                tab,
                ..Default::default()
            })
    }

    fn control(&self, method: &str, params: Value, done: Done);

    fn devtools(&self, op: DevtoolsOp, done: Done);

    fn changed(&self);

    fn restore_migrated_control(&self) -> Result<(), String> {
        Err("Command Line control is unavailable".into())
    }

    fn turn_on_control(&self) -> Result<(), String> {
        Err("Command Line control is unavailable".into())
    }

    fn theme_stale(&self) {}

    fn official_updated(&self, _name: &str) {}

    fn toast(&self, title: &str, message: &str);

    fn engine_call(&self, _profile: &str, _service: &str, _args: Value, done: Done) {
        done(Err(NO_ENGINE.into()));
    }

    fn extension_profiles(&self) -> Vec<String> {
        Vec::new()
    }

    fn theme_overlay(&self, _overlay: Option<ardia_theme::plugin_overlay::Overlay>) {}

    fn webkit_scripts(&self, _owner: &str, _plan: super::webkit_bridge::WebKitPlan) {}

    fn webkit_bridge(&self, _owner: &str, _frame: Value) {}
}

pub const NO_ENGINE: &str = "Ardia's engine isn't running";

pub struct CoordinatorV3Env {
    coordinator: Weak<AppCoordinator>,
}

impl CoordinatorV3Env {
    pub fn new(coordinator: Weak<AppCoordinator>) -> Self {
        CoordinatorV3Env { coordinator }
    }

    fn with<T>(&self, use_it: impl FnOnce(&Arc<AppCoordinator>) -> T) -> Option<T> {
        self.coordinator.upgrade().map(|c| use_it(&c))
    }
}

fn engine_reply(
    c: &AppCoordinator,
    service: &'static str,
    profile: String,
    args: Value,
    shape: impl FnOnce(Value) -> Result<Value, String> + 'static,
    done: Done,
) {
    let Some(engine) = c.engine() else {
        return done(Err("Ardia's engine isn't running".into()));
    };
    let reply = engine.call_service(service, &profile, &args.to_string());
    c.spawn(async move {
        done(match reply.await {
            Ok(value) => shape(value),
            Err(error) => Err(error.to_string()),
        })
    });
}

pub const PRIVATE_OR_MISSING: &str = "DevTools can't open on a private or missing tab";
pub const LOCAL_FILE_TAB: &str =
    "DevTools can't open on a tab showing a file on this computer; plugins can't read local files";
pub const PRIVILEGED_PAGE_TAB: &str = "DevTools can't open on a browser or internal Ardia page";

pub fn shows_local_file(url: &str) -> bool {
    url.trim_start()
        .get(..5)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("file:"))
}

fn shows_privileged_page(url: &str) -> bool {
    let mut current = url.trim_start();
    for _ in 0..8 {
        let Some((scheme, rest)) = current.split_once(':') else {
            return false;
        };
        let lower = scheme.to_ascii_lowercase();
        if lower == "blob" || lower == "filesystem" {
            if shows_local_file(rest) {
                return true;
            }
            current = rest.trim_start();
            continue;
        }
        return lower == ardia_state::omnibox::url::APP_SCHEME
            || matches!(
                lower.as_str(),
                "view-source"
                    | "chrome"
                    | "chrome-untrusted"
                    | "chrome-search"
                    | "chrome-native"
                    | "chrome-extension"
                    | "devtools"
            );
    }
    true
}

pub fn open_refusal(tab: Option<&ardia_state::tabs::Tab>) -> Option<&'static str> {
    match tab {
        None => Some(PRIVATE_OR_MISSING),
        Some(tab) if tab.profile_id.is_incognito() => Some(PRIVATE_OR_MISSING),
        Some(tab) if shows_local_file(&tab.url) => Some(LOCAL_FILE_TAB),
        Some(tab) if shows_privileged_page(&tab.url) => Some(PRIVILEGED_PAGE_TAB),
        Some(_) => None,
    }
}

pub fn plugin_open_args(chrome_tab: i32, owner: &str) -> Value {
    json!({ "tab": chrome_tab, "owner": owner, "scope": "full", "localFiles": false })
}

pub const FILE_ACCESS_UNCONFIRMED: &str =
    "this Ardia engine build can't open a file-free DevTools session";

pub fn shape_opened(
    opened: &Value,
    profile: String,
    close: impl FnOnce(i64),
) -> Result<Value, String> {
    let session = opened.get("session").and_then(Value::as_i64).unwrap_or(0);
    if session == 0 {
        return Err("the DevTools session didn't open".into());
    }
    if opened.get("localFiles").and_then(Value::as_bool) != Some(false) {
        close(session);
        return Err(FILE_ACCESS_UNCONFIRMED.into());
    }
    let (Some(visible), Some(committed)) = (
        opened.get("visibleUrl").and_then(Value::as_str),
        opened.get("committedUrl").and_then(Value::as_str),
    ) else {
        close(session);
        return Err(FILE_ACCESS_UNCONFIRMED.into());
    };
    if shows_local_file(visible) || shows_local_file(committed) {
        close(session);
        return Err(LOCAL_FILE_TAB.into());
    }
    if shows_privileged_page(visible) || shows_privileged_page(committed) {
        close(session);
        return Err(PRIVILEGED_PAGE_TAB.into());
    }
    Ok(json!({
        "session": session,
        "targetId": opened.get("targetId").cloned().unwrap_or(Value::Null),
        "profile": profile,
    }))
}

fn control_failure(error: crate::ipc::ControlError) -> String {
    format!("{}: {}", error.code, error.message)
}

fn answer_control(c: &AppCoordinator, method: &str, params: Value, done: Done) {
    use crate::control_ops::table::{self, Run};
    let Some((entry, later)) = table::find(method).and_then(|entry| match &entry.run {
        Run::Later(later) => Some((entry, *later)),
        Run::Now(_) => None,
    }) else {
        return done(c.answer_control(method, &params).map_err(control_failure));
    };
    if let Err(problem) = c
        .control_admits(0, method)
        .and_then(|()| entry.checked(&params))
    {
        return done(Err(control_failure(problem)));
    }
    if crate::control_ops::tab_engine::plugin_reads_page(method) {
        return crate::control_ops::tab_engine::read_page_for_plugin(
            c,
            method,
            params,
            Box::new(move |answer| done(answer.map_err(control_failure))),
        );
    }
    later(
        c,
        0,
        params,
        Box::new(move |answer| done(answer.map_err(control_failure))),
    );
}

impl V3Env for CoordinatorV3Env {
    fn state(&self) -> Option<Arc<BrowserState>> {
        self.with(|c| c.store().snapshot())
    }

    fn watch(&self, changed: Watcher) -> Option<Guard> {
        self.with(|c| {
            let subscription = c.store().subscribe(
                ardia_state::Interest::Topics(ardia_state::Topics::ALL),
                move |update| changed(Arc::clone(&update.state)),
            );
            Box::new(subscription) as Guard
        })
    }

    fn watch_updates(&self, changed: UpdateWatcher) -> Option<Guard> {
        self.with(|c| {
            let topics = ardia_state::Topics::PROFILES
                | ardia_state::Topics::WINDOWS
                | ardia_state::Topics::TABS
                | ardia_state::Topics::GROUPS
                | ardia_state::Topics::SPLITS
                | ardia_state::Topics::CLOSED
                | ardia_state::Topics::SETTINGS
                | ardia_state::Topics::FOCUS
                | ardia_state::Topics::PINS
                | ardia_state::Topics::DOWNLOADS
                | ardia_state::Topics::HISTORY
                | ardia_state::Topics::BOOKMARKS
                | ardia_state::Topics::LIVE
                | ardia_state::Topics::CHROME;
            let subscription =
                c.store()
                    .subscribe(ardia_state::Interest::Topics(topics), move |update| {
                        changed(StateUpdate {
                            state: Arc::clone(&update.state),
                            history_deleted_profiles: update
                                .changes
                                .history_deleted_profiles
                                .clone(),
                        });
                    });
            Box::new(subscription) as Guard
        })
    }

    fn dispatch(&self, action: Action) -> Result<Option<TabId>, String> {
        self.with(|c| {
            c.store()
                .dispatch(action)
                .map(|outcome| outcome.tab)
                .map_err(|error| error.to_string())
        })
        .unwrap_or_else(|| Err("Ardia is closing".into()))
    }

    fn dispatch_outcome(&self, action: Action) -> Result<ardia_state::actions::Outcome, String> {
        self.with(|c| {
            c.store()
                .dispatch(action)
                .map_err(|error| error.to_string())
        })
        .unwrap_or_else(|| Err("Ardia is closing".into()))
    }

    fn control(&self, method: &str, params: Value, done: Done) {
        let Some(coordinator) = self.coordinator.upgrade() else {
            return done(Err("Ardia is closing".into()));
        };
        let method = method.to_owned();
        coordinator.post(move |c| answer_control(c, &method, params, done));
    }

    fn devtools(&self, op: DevtoolsOp, done: Done) {
        let Some(coordinator) = self.coordinator.upgrade() else {
            return done(Err("Ardia is closing".into()));
        };
        coordinator.post(move |c| match op {
            DevtoolsOp::Open { tab, owner } => {
                let state = c.store().snapshot();
                if let Some(refusal) = open_refusal(state.tab(tab.as_str()).map(Arc::as_ref)) {
                    return done(Err(refusal.into()));
                }
                let Some(target) = crate::control_ops::tab_engine::engine_tab(c, &tab) else {
                    return done(Err(format!("tab {tab} has no page open")));
                };
                let profile = target.profile.clone();
                let args = plugin_open_args(target.chrome_tab, &owner);
                let closer = c.engine();
                engine_reply(
                    c,
                    "ac_cli_devtools_open",
                    target.profile,
                    args,
                    move |opened| {
                        let close_profile = profile.clone();
                        shape_opened(&opened, profile, move |session| {
                            let close = json!({ "session": session, "owner": owner });
                            if let Some(engine) = closer {
                                drop(engine.call_service(
                                    "ac_cli_devtools_close",
                                    &close_profile,
                                    &close.to_string(),
                                ));
                            }
                        })
                    },
                    done,
                );
            }
            DevtoolsOp::Send {
                session,
                owner,
                profile,
                method,
                params,
                child,
            } => {
                let mut args = json!({ "session": session, "owner": owner, "method": method });
                if let Some(params) = params {
                    args["params"] = params;
                }
                if let Some(child) = child {
                    args["sessionId"] = Value::String(child);
                }
                engine_reply(
                    c,
                    "ac_cli_devtools_send",
                    profile,
                    args,
                    |reply| match crate::control_ops::devtools::size_refusal(&reply) {
                        Some(message) => Err(message),
                        None => Ok(reply),
                    },
                    done,
                );
            }
            DevtoolsOp::Close {
                session,
                owner,
                profile,
            } => {
                let args = json!({ "session": session, "owner": owner });
                engine_reply(c, "ac_cli_devtools_close", profile, args, Ok, done);
            }
        });
    }

    fn restore_migrated_control(&self) -> Result<(), String> {
        self.with(|c| c.restore_migrated_control())
            .unwrap_or_else(|| Err("Ardia is closing".into()))
    }

    fn turn_on_control(&self) -> Result<(), String> {
        self.with(|c| {
            let on = ardia_state::settings::SettingsPatch::new()
                .set(crate::program_control::CONTROL_KEY, true);
            c.store()
                .dispatch_if(
                    Action::UpdateSettings {
                        patch: on,
                        from_sync: false,
                    },
                    |state| !state.settings.cli_control,
                )
                .map_err(|problem| problem.to_string())?;
            c.restore_migrated_control()
        })
        .unwrap_or_else(|| Err("Ardia is closing".into()))
    }

    fn changed(&self) {
        self.with(|c| {
            c.signal.emit(ardia_ui::host_data::HostTopics::PLUGINS);
            c.wake();
        });
    }

    fn theme_stale(&self) {
        self.with(|c| c.theme_stale());
    }

    fn official_updated(&self, name: &str) {
        if name == super::CONTROL_PLUGIN {
            self.with(|c| {
                c.post(|c| {
                    if c.program_control_on() {
                        c.sync_control_server();
                    }
                })
            });
        }
    }

    fn engine_call(&self, profile: &str, service: &str, args: Value, done: Done) {
        let Some(coordinator) = self.coordinator.upgrade() else {
            return done(Err("Ardia is closing".into()));
        };
        let (profile, service) = (profile.to_owned(), service.to_owned());
        coordinator.post(move |c| {
            let Some(engine) = c.engine() else {
                return done(Err(NO_ENGINE.into()));
            };
            let state = c.store().snapshot();
            let directory = state
                .profile_order
                .iter()
                .filter(|id| !id.is_incognito() && state.profiles.contains_key(*id))
                .filter(|id| c.engine_profile(id).is_some())
                .find(|id| crate::reconcile::canonical_profile_folder(&state, id) == profile)
                .and_then(|id| c.service_profile_dir(id));
            let Some(directory) = directory else {
                return done(Err("the extension's profile is no longer loaded".into()));
            };
            let reply = engine.call_service(&service, &directory, &args.to_string());
            c.spawn(async move { done(reply.await.map_err(|error| error.to_string())) });
        });
    }

    fn extension_profiles(&self) -> Vec<String> {
        self.with(|c| {
            let state = c.store().snapshot();
            let mut folders: Vec<String> = state
                .profile_order
                .iter()
                .filter(|id| !id.is_incognito() && state.profiles.contains_key(*id))
                .filter(|id| c.engine_profile(id).is_some())
                .map(|id| crate::reconcile::canonical_profile_folder(&state, id))
                .collect();
            folders.sort();
            folders.dedup();
            folders
        })
        .unwrap_or_default()
    }

    fn theme_overlay(&self, overlay: Option<ardia_theme::plugin_overlay::Overlay>) {
        if ardia_theme::plugin_overlay::set_overlay(overlay) {
            crate::config_theme::publish_font_and_symbols();
            self.with(|c| {
                c.theme_stale();
                c.signal.emit(ardia_ui::host_data::HostTopics::PLUGINS);
                c.wake();
            });
        }
    }

    fn webkit_scripts(&self, owner: &str, plan: super::webkit_bridge::WebKitPlan) {
        #[cfg(target_os = "macos")]
        {
            let owner = owner.to_owned();
            self.with(|c| c.post(move |_| crate::webkit::plugin_scripts::set(&owner, plan)));
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (owner, plan);
        }
    }

    fn webkit_bridge(&self, owner: &str, frame: Value) {
        #[cfg(target_os = "macos")]
        {
            let owner = owner.to_owned();
            self.with(|c| {
                c.post(move |_| crate::webkit::plugin_scripts::bridge_frame(&owner, &frame))
            });
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (owner, frame);
        }
    }

    fn toast(&self, title: &str, message: &str) {
        let text = if message.is_empty() {
            title.to_owned()
        } else {
            format!("{title}\n{message}")
        };
        self.with(|c| {
            let state = c.store().snapshot();
            let Some(window) = state
                .focus_order
                .iter()
                .find(|window| crate::plugins::eligible(&state, window))
                .cloned()
            else {
                return;
            };
            let now = ardia_state::store::now_ms();
            c.dispatch(Action::PushToast {
                window,
                toast: Toast {
                    id: now.max(0) as u64,
                    kind: ToastKind::Info,
                    message: text,
                    action: None,
                    icon: None,
                    created_at: now,
                    expires_at: Some(now + 6_000),
                },
            });
        });
    }
}

#[cfg(test)]
#[path = "env_tests.rs"]
mod tests;
