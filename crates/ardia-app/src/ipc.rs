use ardia_state::actions::{Action, NewTab};
use ardia_state::{TabId, WindowId};
use serde_json::{Value, json};

use crate::coordinator::{AppCoordinator, ShellEffect};
use crate::menu_bridge::{CommandOutcome, focused_window};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControlError {
    pub code: &'static str,
    pub message: String,
}

impl ControlError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

pub use crate::control_protocol::CONTROL_OFF;

pub const LEFT_BEFORE_ANSWER: &str = "The connection closed before Ardia answered.";

pub const COMMANDS_BESIDE_PRIVATE_WINDOWS: &[&str] = &[
    "quit",
    "openSettings",
    "importBrowserData",
    "showOnboarding",
    "newWindow",
    "newLittleArdia",
    "reopenClosedWindow",
    "toggleOpenLinksInLittleArdia",
];

pub fn control_window(state: &ardia_state::BrowserState) -> Option<WindowId> {
    state
        .focus_order
        .iter()
        .filter_map(|id| state.window(id.as_str()))
        .find(|w| w.kind.has_tabs() && w.kind != ardia_state::windows::WindowKind::Incognito)
        .map(|w| w.id.clone())
}

fn text<'a>(params: &'a Value, key: &str) -> Option<&'a str> {
    params
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
}

fn alias_url(url: &str) -> Result<String, ControlError> {
    crate::control_ops::openable_url(url).map_err(|problem| ControlError::new("refused", problem))
}

impl AppCoordinator {
    pub fn answer_control(&self, method: &str, params: &Value) -> Result<Value, ControlError> {
        self.answer_control_from(0, method, params)
    }

    pub fn answer_control_from(
        &self,
        connection: u64,
        method: &str,
        params: &Value,
    ) -> Result<Value, ControlError> {
        if !params.is_null() && !params.is_object() {
            return Err(ControlError::new(
                "bad_request",
                "params must be an object.",
            ));
        }
        let _span = ardia_profile::span(ardia_profile::Span::ControlHandler);
        self.control_admits(connection, method)?;
        match method {
            "hello" => {
                let version = crate::cli::current_app_version();
                if let Some(problem) =
                    crate::control_protocol::client_protocol_problem(params, &version)
                {
                    return Err(problem);
                }
                let caller = params
                    .get("caller")
                    .and_then(crate::program_control::parse_control_caller);
                self.with_program_control(|book| book.hello(connection, caller));
                Ok(crate::control_protocol::hello(&version))
            }
            "caller" => {
                let known = self.with_program_control(|book| book.note_caller(connection));
                Ok(json!({ "ok": known }))
            }
            "run" => {
                if !self.program_control_on() {
                    return Err(ControlError::new("failed", CONTROL_OFF));
                }
                self.control_run(connection, params)
            }
            "windows" => self.control_windows(params),
            "commands" => match crate::control_methods::params_problem("commands", params, &[]) {
                Some(problem) => Err(problem),
                None => Ok(crate::control_tabs::commands_listing_with(
                    &self
                        .plugins_v3()
                        .map(|manager| manager.declared_commands())
                        .unwrap_or_default(),
                )),
            },
            "workspace" => self.control_workspace(params),
            "apply" => self.control_apply(params),
            "subscribe" => self.control_subscribe(connection, params),
            "answer" => crate::control_decide::answer(connection, params),
            tabs if crate::control_tabs::is_tab_method(tabs) => {
                self.control_tabs_method(connection, tabs, params)
            }
            "closed.restore" => self.control_closed_restore(params),
            "methods" => Ok(crate::control_protocol::catalog()),
            "profile" => Ok(ardia_profile::snapshot_json()),
            "status" => Ok(self.control_status()),
            "input" => {
                if !crate::synthetic_input::enabled() {
                    return Err(ControlError::new(
                        "refused",
                        "input is only available when Ardia starts with ARDIA_TEST_INPUT=1",
                    ));
                }
                let steps = crate::synthetic_input::parse(params)
                    .map_err(|problem| ControlError::new("bad_request", problem))?;
                let state = self.store().snapshot();
                let window = match text(params, "window") {
                    Some(
                        special @ (crate::synthetic_input::SETTINGS_WINDOW
                        | crate::synthetic_input::ONBOARDING_WINDOW
                        | crate::synthetic_input::RECORDING_PILL_WINDOW),
                    ) => WindowId::new(special),
                    Some(id) => state
                        .window(id)
                        .map(|w| w.id.clone())
                        .ok_or_else(|| ControlError::new("no_window", "there is no such window"))?,
                    None => control_window(&state).ok_or_else(|| {
                        ControlError::new("no_window", "no browser window is open")
                    })?,
                };
                let count = steps.len();
                self.effect(ShellEffect::SyntheticInput {
                    window: window.clone(),
                    steps,
                });
                Ok(json!({ "queued": count, "window": window.as_str() }))
            }
            "open_url" => {
                if let Some(problem) =
                    crate::control_methods::params_problem("open_url", params, &["url"])
                {
                    return Err(problem);
                }
                let url = text(params, "url")
                    .ok_or_else(|| ControlError::new("bad_request", "open_url needs a url"))?;
                if !crate::links::is_openable(url) || !self.open_url(url) {
                    return Err(ControlError::new("bad_request", "that url can't be opened"));
                }
                Ok(json!({ "opened": true }))
            }
            crate::control_protocol::OPEN_QUEUED => self.open_queued(params),
            crate::control_protocol::OPEN_URLS => self.open_launch_urls(params),
            crate::control_protocol::OPEN_WINDOW => self.open_launch_window(params),
            "new_tab" => {
                use crate::control_tabs::{Param, Ty, schema_problem};
                let takes = [
                    Param {
                        name: "window",
                        ty: Ty::Text,
                    },
                    Param {
                        name: "url",
                        ty: Ty::Text,
                    },
                    Param {
                        name: "background",
                        ty: Ty::Bool,
                    },
                ];
                if let Some(problem) = schema_problem(method, params, &takes, &[]) {
                    return Err(problem);
                }
                let url = text(params, "url")
                    .map(alias_url)
                    .transpose()?
                    .filter(|url| !url.is_empty());
                let state = self.store().snapshot();
                let window = match text(params, "window") {
                    Some(id) => {
                        let id = WindowId::new(id);
                        let kind = state.window(id.as_str()).map(|w| w.kind);
                        if kind == Some(ardia_state::windows::WindowKind::Incognito) {
                            return Err(ControlError::new(
                                "refused",
                                "the control socket doesn't act on private windows",
                            ));
                        }
                        if kind.is_none_or(|kind| !kind.has_tabs()) {
                            return Err(ControlError::new("no_window", "there's no such window"));
                        }
                        id
                    }
                    None => control_window(&state)
                        .ok_or_else(|| ControlError::new("no_window", "there's no window"))?,
                };
                let outcome = self
                    .dispatch_action(Action::NewTab {
                        window: window.clone(),
                        tab: NewTab {
                            url,
                            background: params
                                .get("background")
                                .and_then(Value::as_bool)
                                .unwrap_or(false),
                            ..NewTab::default()
                        },
                    })
                    .map_err(|e| ControlError::new("failed", e.to_string()))?;
                let tab = outcome
                    .tab
                    .ok_or_else(|| ControlError::new("failed", "no tab opened"))?;
                Ok(json!({ "tab": tab.as_str(), "window": window.as_str() }))
            }
            "list_tabs" => Ok(self.control_tabs()),
            "eval_command" => {
                let command = text(params, "command").ok_or_else(|| {
                    ControlError::new("bad_request", "eval_command needs a command")
                })?;
                if self.config.background {
                    return Err(ControlError::new(
                        "refused",
                        "eval_command isn't available in background instances; use the dedicated methods (apply, tabs.*, windows.*, closed.restore, …).",
                    ));
                }
                crate::control_methods::runnable_command(command)?;
                let state = self.store().snapshot();
                crate::control_tabs::shared_run_refusal(self, &state, command, None, None)?;
                let private_in_front = focused_window(&state)
                    .and_then(|window| state.window(window.as_str()).map(|w| w.kind))
                    .is_some_and(|kind| kind == ardia_state::windows::WindowKind::Incognito);
                if private_in_front && !COMMANDS_BESIDE_PRIVATE_WINDOWS.contains(&command) {
                    return Err(ControlError::new(
                        "refused",
                        "a private window is in front, and the control socket doesn't act on private windows",
                    ));
                }
                match self.run_command(command, text(params, "arg")) {
                    Ok(CommandOutcome::Ran) => Ok(json!({ "ran": true, "by": "app" })),
                    Ok(CommandOutcome::ForUi) => Ok(json!({ "ran": true, "by": "ui" })),
                    Err(problem) => Err(ControlError::new("refused", problem)),
                }
            }
            "navigate" => {
                use crate::control_tabs::{Param, Ty, schema_problem};
                let takes = [
                    Param {
                        name: "tab",
                        ty: Ty::Text,
                    },
                    Param {
                        name: "url",
                        ty: Ty::Text,
                    },
                ];
                if let Some(problem) = schema_problem(method, params, &takes, &["tab", "url"]) {
                    return Err(problem);
                }
                let tab = self.control_tab(params)?;
                let url = alias_url(text(params, "url").unwrap_or_default())?;
                crate::control_tabs::shared_link_refusal(
                    self,
                    &self.store().snapshot(),
                    &tab,
                    "loading another page",
                )?;
                let input = if url.is_empty() {
                    "ardia://newtab".to_owned()
                } else {
                    url
                };
                self.dispatch_action(Action::Navigate {
                    tab: tab.clone(),
                    input,
                })
                .map_err(|e| ControlError::new("failed", e.to_string()))?;
                Ok(json!({ "tab": tab.as_str() }))
            }
            "activate_tab" => {
                let tab = self.control_tab(params)?;
                self.dispatch_action(Action::ActivateTab { tab: tab.clone() })
                    .map_err(|e| ControlError::new("failed", e.to_string()))?;
                Ok(json!({ "tab": tab.as_str() }))
            }
            "close_tab" => {
                let tab = self.control_tab(params)?;
                self.dispatch_action(Action::CloseTabs {
                    tabs: vec![tab.clone()],
                    last_closes_window: false,
                })
                .map_err(|e| ControlError::new("failed", e.to_string()))?;
                if self.bridge.lock().runtime(&tab).closing {
                    return Ok(json!({ "tab": tab.as_str(), "closed": false, "asking": true }));
                }
                Ok(json!({ "closed": tab.as_str() }))
            }
            "quit" => {
                self.request_quit();
                Ok(json!({ "quitting": true }))
            }
            _ => match crate::control_ops::table::find(method) {
                Some(entry) => {
                    crate::control_ops::table::answer_now(self, connection, entry, params)
                }
                None => Err(crate::control_protocol::unknown_method(method)),
            },
        }
    }

    pub(super) fn open_queued(&self, params: &Value) -> Result<Value, ControlError> {
        use crate::control_protocol::OPEN_QUEUED;
        if let Some(problem) =
            crate::control_methods::params_problem(OPEN_QUEUED, params, &["record"])
        {
            return Err(problem);
        }
        let record = match params.get("record") {
            None => None,
            Some(Value::String(name)) if crate::instance::is_record_name(name) => {
                Some(name.as_str())
            }
            Some(_) => {
                return Err(ControlError::new(
                    "bad_request",
                    format!("{OPEN_QUEUED}: record must name a launch queue record."),
                ));
            }
        };
        if self.is_shutting_down() {
            return Err(ControlError::new(
                "failed",
                crate::control_protocol::QUITTING,
            ));
        }
        let opened = self
            .config
            .data_dir
            .as_deref()
            .map_or(0, |dir| crate::instance::deliver_queued(dir, record, self));
        if self.is_shutting_down() {
            return Err(ControlError::new(
                "failed",
                crate::control_protocol::QUITTING,
            ));
        }
        Ok(json!({ "opened": opened }))
    }

    pub(crate) fn control_wait(&self, wait: std::time::Duration) -> std::time::Duration {
        self.bridge
            .lock()
            .control_wait_cap
            .map_or(wait, |cap| wait.min(cap))
    }

    pub(crate) fn control_admits(&self, connection: u64, method: &str) -> Result<(), ControlError> {
        if connection == 0 {
            return Ok(());
        }
        if !crate::request_ticket::live() {
            return Err(ControlError::new(
                "failed",
                crate::control_protocol::NO_ANSWER_IN_TIME,
            ));
        }
        if !self.control_connection_live(connection) {
            return Err(ControlError::new("failed", LEFT_BEFORE_ANSWER));
        }
        #[cfg(target_os = "linux")]
        if !crate::launch_open::opens_launch_links(method)
            && self.control_connection_launch_only(connection)
        {
            return Err(ControlError::new(
                "refused",
                crate::launch_open::LAUNCH_ONLY_REFUSAL,
            ));
        }
        let answers_while_off = (crate::launch_open::opens_launch_links(method)
            && self.control_connection_instance(connection))
            || (matches!(method, "input" | "profile") && crate::synthetic_input::enabled());
        if !self.program_control_on() && !answers_while_off {
            return Err(ControlError::new("failed", CONTROL_OFF));
        }
        Ok(())
    }

    pub(crate) fn read_devtools_endpoint(
        &self,
        connection: u64,
        done: impl FnOnce(Result<Value, ControlError>) + Send + 'static,
    ) {
        let ticket = crate::request_ticket::current();
        #[cfg(windows)]
        if connection != 0 {
            use crate::control_methods::{DEVTOOLS_REVOKE_CALL, LEFT, SERVER_OFF, UNREADABLE};

            let Some(engine) = self.engine() else {
                return done(Err(ControlError::new("failed", SERVER_OFF)));
            };
            let probe = engine.call_service(
                DEVTOOLS_REVOKE_CALL,
                "",
                &json!({"grant": crate::control_doorbell::token_grant_for_connection(0)})
                    .to_string(),
            );
            let weak = self.weak();
            self.spawn(async move {
                let can_revoke = probe.await.is_ok_and(|reply| {
                    reply.get("revoked").and_then(Value::as_bool) == Some(false)
                        && reply.get("closed").and_then(Value::as_i64) == Some(0)
                });
                if !can_revoke {
                    return done(Err(ControlError::new("failed", UNREADABLE)));
                }
                let Some(coordinator) = weak.upgrade() else {
                    return done(Err(ControlError::new("failed", LEFT)));
                };
                coordinator.read_devtools_endpoint_for_connection(connection, ticket, done);
            });
            return;
        }
        self.read_devtools_endpoint_for_connection(connection, ticket, done);
    }

    fn read_devtools_endpoint_for_connection(
        &self,
        connection: u64,
        ticket: Option<crate::request_ticket::Ticket>,
        done: impl FnOnce(Result<Value, ControlError>) + Send + 'static,
    ) {
        use crate::control_methods::{
            DEVTOOLS_ENDPOINT_CALL, LEFT, endpoint_from_engine, endpoint_from_status,
        };
        if let Err(problem) = crate::request_ticket::check_write(ticket.as_ref()) {
            return done(Err(problem));
        }
        let Some(scope) = self.claim_control_token_scope(connection) else {
            return done(Err(ControlError::new("failed", LEFT)));
        };
        let Some(engine) = self.engine() else {
            return done(Err(ControlError::new(
                "failed",
                crate::control_methods::SERVER_OFF,
            )));
        };
        let secret = engine.call_service_secret(
            DEVTOOLS_ENDPOINT_CALL,
            "",
            zeroize::Zeroizing::new(crate::control_methods::endpoint_args(&scope).to_string()),
        );
        let weak = self.weak();
        self.spawn(async move {
            let granted = match &scope {
                crate::control_doorbell::TokenScope::Grant { id, .. } => Some(id.clone()),
                crate::control_doorbell::TokenScope::Server => None,
            };
            let read = match secret.await {
                Ok(reply) => endpoint_from_engine(reply.expose(), granted.as_deref()),
                Err(_) if granted.is_some() => Err(crate::control_methods::UNREADABLE),
                Err(_) => {
                    let Some(engine) = weak.upgrade().and_then(|c| c.engine()) else {
                        return done(Err(ControlError::new("failed", LEFT)));
                    };
                    match engine.call_service("ac_cli_control", "", "{}").await {
                        Ok(status) => endpoint_from_status(&status, std::process::id()),
                        Err(_) => Err(crate::control_methods::SERVER_OFF),
                    }
                }
            };
            let Some(coordinator) = weak.upgrade() else {
                return done(Err(ControlError::new("failed", LEFT)));
            };
            if !coordinator.program_control_on() {
                if let Some(id) = granted {
                    coordinator.revoke_devtools_grant(id);
                }
                return done(Err(ControlError::new("failed", CONTROL_OFF)));
            }
            if !coordinator.control_connection_live(connection) {
                if let Some(id) = granted {
                    coordinator.revoke_devtools_grant(id);
                }
                return done(Err(ControlError::new("failed", LEFT)));
            }
            if let Err(problem) = crate::request_ticket::check_write(ticket.as_ref()) {
                if let Some(id) = granted {
                    coordinator.revoke_devtools_grant(id);
                }
                return done(Err(problem));
            }
            done(read.map_err(|problem| ControlError::new("failed", problem)));
        });
    }

    fn control_tab(&self, params: &Value) -> Result<TabId, ControlError> {
        let id = text(params, "tab")
            .ok_or_else(|| ControlError::new("bad_request", "this method needs a tab"))?;
        let state = self.store().snapshot();
        let tab = state
            .tab(id)
            .filter(|tab| !tab.is_incognito() && !tab.live.peek)
            .ok_or_else(|| ControlError::new("no_window", "there's no such tab"))?;
        Ok(tab.id.clone())
    }

    fn control_status(&self) -> Value {
        let state = self.store().snapshot();
        let focused = control_window(&state);
        let active = focused
            .as_ref()
            .and_then(|w| state.active_tab(w.as_str()))
            .map(|t| t.id.to_string());
        let live = self.bridge.lock().tabs.len();
        let mut status = json!({
            "version": crate::cli::current_app_version(),
            "engine": format!("{:?}", self.backend()).to_lowercase(),
            "started": self.is_started(),
            "shuttingDown": self.is_shutting_down(),
            "windows": state.windows.values().filter(|w| w.kind.has_tabs()).count(),
            "tabs": state.tabs.len(),
            "liveTabs": live,
            "profiles": state.profiles.len(),
            "focusedWindow": focused.map(|w| w.to_string()),
            "activeTab": active,
        });
        if crate::synthetic_input::enabled() {
            crate::synthetic_input::add_status(&mut status);
        }
        status
    }

    fn control_tabs(&self) -> Value {
        let state = self.store().snapshot();
        let rows: Vec<Value> = state
            .window_order
            .iter()
            .filter_map(|id| state.window(id.as_str()))
            .filter(|w| w.kind.has_tabs() && w.kind != ardia_state::windows::WindowKind::Incognito)
            .flat_map(|w| {
                let active = w.active_tab().cloned();
                w.tab_ids
                    .iter()
                    .filter_map(|id| state.tab(id.as_str()))
                    .filter(|tab| !tab.is_incognito() && !tab.live.peek)
                    .map(|tab| {
                        json!({
                            "id": tab.id.as_str(),
                            "window": w.id.as_str(),
                            "profile": tab.profile_id.as_str(),
                            "url": tab.url,
                            "title": tab.display_title(),
                            "active": active.as_ref() == Some(&tab.id),
                            "pinned": tab.is_pinned(),
                            "split": state.split_of(tab.id.as_str()).map(|s| s.id.to_string()),
                            "loading": tab.live.loading,
                            "canGoBack": tab.live.can_go_back,
                            "live": self.engine_tab(&tab.id).is_some(),
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        Value::Array(rows)
    }
}

#[path = "ipc_wire.rs"]
pub mod wire;

#[cfg(test)]
pub(crate) static TEARDOWNS: crate::control_scope::PerScope<u32> =
    crate::control_scope::PerScope::new();

#[cfg(any(windows, test))]
const FIRST_INSTANCE_TRIES: usize = 3;

#[cfg(any(windows, test))]
pub(crate) fn claim_first_instance<T>(
    mut create: impl FnMut() -> std::io::Result<T>,
    mut exists: impl FnMut() -> bool,
) -> std::io::Result<T> {
    let mut refused = None;
    for _ in 0..FIRST_INSTANCE_TRIES {
        match create() {
            Ok(made) => return Ok(made),
            Err(problem) if problem.kind() == std::io::ErrorKind::PermissionDenied => {
                if exists() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::AddrInUse,
                        "another Ardia is serving this control pipe",
                    ));
                }
                refused = Some(problem);
            }
            Err(problem) => return Err(problem),
        }
    }
    Err(refused.unwrap_or_else(|| std::io::Error::other("the control pipe couldn't be created")))
}

pub(crate) fn join_unless_current(thread: std::thread::JoinHandle<()>) -> bool {
    if thread.thread().id() == std::thread::current().id() {
        drop(thread);
        return false;
    }
    let _ = thread.join();
    true
}

#[cfg(windows)]
#[path = "ipc_pipe.rs"]
pub mod socket;

#[cfg(unix)]
pub mod socket {
    use std::io::{self, BufReader, Write};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Weak};
    use std::thread::JoinHandle;
    use std::time::Duration;

    use serde_json::Value;

    use super::ControlError;
    pub use super::wire::{
        ANSWER_TIMEOUT, APPLY_TIMEOUT, MAX_LINE, answer_line, answer_line_from, answer_wire_line,
    };
    use super::wire::{REQUESTS, answer_wire_line_with, read_line, reply};
    use crate::control_doorbell::{Grant, refusal_line};
    use crate::coordinator::AppCoordinator;
    use crate::plugins::os_fs::{FileLock, TryLock};

    pub const MAX_CONNECTIONS: usize = 8;
    pub const IDLE_TIMEOUT: Duration = Duration::from_secs(60);
    const MAX_SOCKET_PATH: usize = 100;
    const ACCEPT_BACKOFF: Duration = Duration::from_millis(50);

    type Open = Arc<parking_lot::Mutex<std::collections::HashMap<u64, UnixStream>>>;

    pub struct ControlServer {
        path: PathBuf,
        identity: Option<(u64, u64)>,
        stop: Arc<AtomicBool>,
        exited: Arc<AtomicBool>,
        scope: crate::control_scope::ControlScope,
        wake: Option<UnixStream>,
        thread: Option<JoinHandle<()>>,
        open: Open,
        _lock: FileLock,
    }

    fn only_owner_can_connect(path: &Path) -> bool {
        std::fs::symlink_metadata(path).is_ok_and(|meta| {
            meta.file_type().is_socket()
                && meta.uid() == unsafe { libc::geteuid() }
                && meta.mode() & 0o777 == 0o600
        })
    }

    fn identity(path: &Path) -> Option<(u64, u64)> {
        std::fs::symlink_metadata(path)
            .ok()
            .filter(|meta| meta.file_type().is_socket())
            .map(|meta| (meta.dev(), meta.ino()))
    }

    impl std::fmt::Debug for ControlServer {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("ControlServer")
                .field("path", &self.path)
                .finish()
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Access {
        None,
        DenyOnly,
        AllowsOthers,
        Unknown,
    }

    #[cfg(target_os = "macos")]
    mod acl {
        use std::ffi::{CString, c_void};
        use std::os::raw::{c_char, c_int};

        use super::Access;

        const ACL_TYPE_EXTENDED: c_int = 0x0000_0100;
        const ACL_FIRST_ENTRY: c_int = 0;
        const ACL_NEXT_ENTRY: c_int = -1;
        const ACL_EXTENDED_ALLOW: c_int = 1;
        const ACL_EXTENDED_DENY: c_int = 2;
        const MODIFYING: [c_int; 6] = [1 << 2, 1 << 5, 1 << 4, 1 << 6, 1 << 12, 1 << 13];

        unsafe extern "C" {
            fn acl_get_fd_np(fd: c_int, kind: c_int) -> *mut c_void;
            fn acl_get_link_np(path: *const c_char, kind: c_int) -> *mut c_void;
            fn acl_get_entry(acl: *mut c_void, entry_id: c_int, entry: *mut *mut c_void) -> c_int;
            fn acl_get_tag_type(entry: *mut c_void, tag: *mut c_int) -> c_int;
            fn acl_get_permset(entry: *mut c_void, permset: *mut *mut c_void) -> c_int;
            fn acl_get_perm_np(permset: *mut c_void, perm: c_int) -> c_int;
            fn acl_get_qualifier(entry: *mut c_void) -> *mut c_void;
            fn acl_free(object: *mut c_void) -> c_int;
            fn acl_init(count: c_int) -> *mut c_void;
            fn acl_set_fd_np(fd: c_int, acl: *mut c_void, kind: c_int) -> c_int;
            fn mbr_uid_to_uuid(uid: libc::uid_t, uuid: *mut u8) -> c_int;
        }

        fn missing(error: Option<i32>) -> Access {
            match error {
                Some(libc::ENOENT | libc::ENOTSUP) => Access::None,
                _ => Access::Unknown,
            }
        }

        fn classify(acl: *mut c_void, modifying_only: bool) -> Access {
            let mut owner = [0u8; 16];
            let owner_known = unsafe { mbr_uid_to_uuid(libc::geteuid(), owner.as_mut_ptr()) } == 0;
            let mut entry: *mut c_void = std::ptr::null_mut();
            let mut id = ACL_FIRST_ENTRY;
            let mut entries = 0;
            while unsafe { acl_get_entry(acl, id, &mut entry) } == 0 && !entry.is_null() {
                id = ACL_NEXT_ENTRY;
                entries += 1;
                let mut tag = 0;
                if unsafe { acl_get_tag_type(entry, &mut tag) } != 0 {
                    return Access::AllowsOthers;
                }
                if tag == ACL_EXTENDED_DENY {
                    continue;
                }
                if tag != ACL_EXTENDED_ALLOW {
                    return Access::AllowsOthers;
                }
                if modifying_only {
                    let mut permissions: *mut c_void = std::ptr::null_mut();
                    if unsafe { acl_get_permset(entry, &mut permissions) } != 0
                        || permissions.is_null()
                    {
                        return Access::AllowsOthers;
                    }
                    if !MODIFYING
                        .iter()
                        .any(|perm| unsafe { acl_get_perm_np(permissions, *perm) } != 0)
                    {
                        continue;
                    }
                }
                if !owner_known {
                    return Access::AllowsOthers;
                }
                let qualifier = unsafe { acl_get_qualifier(entry) };
                if qualifier.is_null() {
                    return Access::AllowsOthers;
                }
                let names_owner =
                    unsafe { std::slice::from_raw_parts(qualifier.cast::<u8>(), 16) } == owner;
                unsafe { acl_free(qualifier) };
                if !names_owner {
                    return Access::AllowsOthers;
                }
            }
            if entries == 0 {
                Access::None
            } else {
                Access::DenyOnly
            }
        }

        fn classified(acl: *mut c_void, modifying_only: bool) -> Access {
            if acl.is_null() {
                return missing(std::io::Error::last_os_error().raw_os_error());
            }
            let access = classify(acl, modifying_only);
            unsafe { acl_free(acl) };
            access
        }

        pub fn extended_access(fd: c_int) -> Access {
            classified(unsafe { acl_get_fd_np(fd, ACL_TYPE_EXTENDED) }, false)
        }

        pub fn others_can_modify(path: &std::path::Path) -> Access {
            use std::os::unix::ffi::OsStrExt;
            let Ok(name) = CString::new(path.as_os_str().as_bytes()) else {
                return Access::Unknown;
            };
            classified(
                unsafe { acl_get_link_np(name.as_ptr(), ACL_TYPE_EXTENDED) },
                true,
            )
        }

        pub fn clear(fd: c_int) -> bool {
            let empty = unsafe { acl_init(0) };
            if empty.is_null() {
                return false;
            }
            let cleared = unsafe { acl_set_fd_np(fd, empty, ACL_TYPE_EXTENDED) } == 0;
            unsafe { acl_free(empty) };
            cleared
        }
    }

    #[cfg(not(target_os = "macos"))]
    mod acl {
        use super::Access;

        pub fn extended_access(_: std::os::raw::c_int) -> Access {
            Access::None
        }

        pub fn others_can_modify(_: &std::path::Path) -> Access {
            Access::None
        }

        pub fn clear(_: std::os::raw::c_int) -> bool {
            false
        }
    }

    pub use acl::{extended_access, others_can_modify};

    #[cfg(target_os = "macos")]
    fn ignores_ownership(fd: std::os::raw::c_int) -> Option<bool> {
        let mut volume: libc::statfs = unsafe { std::mem::zeroed() };
        (unsafe { libc::fstatfs(fd, &mut volume) } == 0)
            .then_some(volume.f_flags & libc::MNT_IGNORE_OWNERSHIP as u32 != 0)
    }

    #[cfg(not(target_os = "macos"))]
    fn ignores_ownership(_: std::os::raw::c_int) -> Option<bool> {
        Some(false)
    }

    pub fn lock_path(socket: &Path) -> PathBuf {
        let mut name = socket.as_os_str().to_owned();
        name.push(".lock");
        PathBuf::from(name)
    }

    fn only_owner_can_read(lock: &std::fs::File) -> bool {
        let fd = lock.as_raw_fd();
        if unsafe { libc::fchmod(fd, 0o600) } != 0 {
            return false;
        }
        if extended_access(fd) != Access::None
            && (!acl::clear(fd) || extended_access(fd) != Access::None)
        {
            return false;
        }
        lock.metadata().is_ok_and(|meta| {
            meta.file_type().is_file()
                && meta.uid() == unsafe { libc::geteuid() }
                && meta.mode() & 0o7777 == 0o600
        })
    }

    fn open_lock_file(path: &Path) -> io::Result<std::fs::File> {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(path)
    }

    #[cfg(target_os = "macos")]
    fn repair_owned_lock_mode(path: &Path) -> bool {
        use std::os::unix::ffi::OsStrExt;
        let Ok(meta) = std::fs::symlink_metadata(path) else {
            return false;
        };
        if !meta.file_type().is_file() || meta.uid() != unsafe { libc::geteuid() } {
            return false;
        }
        let Ok(name) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
            return false;
        };
        unsafe {
            libc::fchmodat(
                libc::AT_FDCWD,
                name.as_ptr(),
                0o600,
                libc::AT_SYMLINK_NOFOLLOW,
            ) == 0
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn repair_owned_lock_mode(_path: &Path) -> bool {
        false
    }

    fn take_lock(socket: &Path) -> io::Result<FileLock> {
        let path = lock_path(socket);
        let lock = match open_lock_file(&path) {
            Ok(lock) => Ok(lock),
            Err(problem)
                if problem.kind() == io::ErrorKind::PermissionDenied
                    && repair_owned_lock_mode(&path) =>
            {
                open_lock_file(&path)
            }
            Err(problem) => Err(problem),
        }
        .map_err(|problem| {
            io::Error::new(
                problem.kind(),
                format!("Couldn't open the socket's lock file ({problem})."),
            )
        })?;
        if !only_owner_can_read(&lock) {
            ardia_telemetry::counts::count("cli_socket_lock_refusals");
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "The socket's lock file isn't yours alone, so Ardia won't serve this data folder.",
            ));
        }
        match FileLock::try_acquire(lock) {
            TryLock::Held(lock) => Ok(lock),
            TryLock::Busy(_) | TryLock::Failed(_) => {
                ardia_telemetry::counts::count("cli_socket_lock_refusals");
                Err(io::Error::new(
                    io::ErrorKind::AddrInUse,
                    "Another Ardia is serving this data folder.",
                ))
            }
        }
    }

    fn claim(path: &Path) -> io::Result<(UnixListener, FileLock)> {
        if path.as_os_str().len() > MAX_SOCKET_PATH {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the data folder's path is too long for a control socket",
            ));
        }
        let lock = take_lock(path)?;
        claim_locked(path).map(|listener| (listener, lock))
    }

    fn claim_locked(path: &Path) -> io::Result<UnixListener> {
        if let Ok(meta) = std::fs::symlink_metadata(path) {
            if !meta.file_type().is_socket() {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "something that isn't a control socket has the socket's name, so it stays",
                ));
            }
            let stale = Some((meta.dev(), meta.ino()));
            if UnixStream::connect(path).is_ok() {
                return Err(io::Error::new(
                    io::ErrorKind::AddrInUse,
                    "another Ardia already answers on this control socket",
                ));
            }
            if identity(path) != stale {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "the control socket changed while Ardia checked it, so it stays",
                ));
            }
            std::fs::remove_file(path)?;
        }
        bind_privately(path)
    }

    fn bind_privately(path: &Path) -> io::Result<UnixListener> {
        use std::os::unix::fs::DirBuilderExt;
        static STAGED: AtomicUsize = AtomicUsize::new(0);
        let mut staging = PathBuf::new();
        for attempt in 0..8 {
            let tag = (std::process::id() as usize)
                .wrapping_mul(31)
                .wrapping_add(STAGED.fetch_add(1, Ordering::Relaxed))
                & 0xff_ffff;
            staging = path.with_file_name(format!(".acs{tag:06x}"));
            match std::fs::DirBuilder::new().mode(0o700).create(&staging) {
                Ok(()) => break,
                Err(problem) if problem.kind() == io::ErrorKind::AlreadyExists && attempt < 7 => {
                    continue;
                }
                Err(problem) => return Err(problem),
            }
        }
        let inner = staging.join("s");
        let placed = UnixListener::bind(&inner).and_then(|listener| {
            std::fs::set_permissions(&inner, std::fs::Permissions::from_mode(0o600))?;
            std::fs::rename(&inner, path)?;
            Ok(listener)
        });
        if placed.is_err() {
            let _ = std::fs::remove_file(&inner);
        }
        let _ = std::fs::remove_dir(&staging);
        placed
    }

    fn refused(problem: String) -> io::Error {
        io::Error::new(io::ErrorKind::PermissionDenied, problem)
    }

    fn writable_by_others(mode: u32) -> bool {
        mode & 0o022 != 0
    }

    pub fn folder_problem(dir: &Path) -> Option<String> {
        use std::os::unix::ffi::OsStrExt;
        let shown = dir.display();
        let Ok(name) = std::ffi::CString::new(dir.as_os_str().as_bytes()) else {
            return Some(format!("The data folder {shown} isn't a real folder."));
        };
        let fd = unsafe {
            libc::open(
                name.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            let error = io::Error::last_os_error();
            return Some(match error.raw_os_error() {
                Some(libc::ELOOP | libc::ENOTDIR) => {
                    format!("The data folder {shown} isn't a real folder.")
                }
                _ => format!("Couldn't read the data folder {shown} ({error})."),
            });
        }
        let folder = unsafe { <std::os::fd::OwnedFd as std::os::fd::FromRawFd>::from_raw_fd(fd) };
        let file = std::fs::File::from(folder);
        let Ok(meta) = file.metadata() else {
            return Some(format!("Couldn't read the data folder {shown}."));
        };
        if !meta.is_dir() {
            return Some(format!("The data folder {shown} isn't a real folder."));
        }
        if meta.uid() != unsafe { libc::geteuid() } {
            return Some(format!("The data folder {shown} belongs to another user."));
        }
        if writable_by_others(meta.mode()) {
            return Some(format!("Others can write to the data folder {shown}."));
        }
        let fd = file.as_raw_fd();
        match ignores_ownership(fd) {
            None => {
                return Some(format!(
                    "Couldn't read the disk the data folder {shown} is on."
                ));
            }
            Some(true) => {
                ardia_telemetry::counts::count("cli_socket_open_folders_refused");
                return Some(format!(
                    "The data folder {shown} is on a disk that ignores ownership, so anyone could use the socket there."
                ));
            }
            Some(false) => {}
        }
        match extended_access(fd) {
            Access::None | Access::DenyOnly => None,
            Access::AllowsOthers => {
                ardia_telemetry::counts::count("cli_socket_open_folders_refused");
                Some(format!(
                    "The data folder {shown} has an access list that lets someone else in."
                ))
            }
            Access::Unknown => Some(format!(
                "Couldn't read the data folder {shown}'s access list."
            )),
        }
    }

    pub fn ancestor_problem(dir: &Path) -> Option<String> {
        let Ok(real) = std::fs::canonicalize(dir) else {
            return Some(format!(
                "Couldn't tell where the data folder {} is.",
                dir.display()
            ));
        };
        let me = unsafe { libc::geteuid() };
        for ancestor in real.ancestors().skip(1) {
            let shown = ancestor.display();
            let Ok(meta) = std::fs::symlink_metadata(ancestor) else {
                return Some(format!("Couldn't read {shown}."));
            };
            if !meta.file_type().is_dir() {
                return Some(format!(
                    "{shown}, which holds the data folder, isn't a real folder."
                ));
            }
            if meta.uid() != 0 && meta.uid() != me {
                return Some(format!(
                    "{shown}, which holds the data folder, belongs to another user, who could swap it."
                ));
            }
            if writable_by_others(meta.mode()) && meta.mode() & 0o1000 == 0 {
                return Some(format!(
                    "Others can write to {shown}, which holds the data folder, so they could swap it."
                ));
            }
            match others_can_modify(ancestor) {
                Access::None | Access::DenyOnly => {}
                Access::AllowsOthers => {
                    ardia_telemetry::counts::count("cli_socket_open_folders_refused");
                    return Some(format!(
                        "{shown}, which holds the data folder, has an access list that lets someone else change it."
                    ));
                }
                Access::Unknown => {
                    return Some(format!(
                        "Couldn't read the access list of {shown}, which holds the data folder."
                    ));
                }
            }
        }
        None
    }

    #[cfg(target_os = "macos")]
    fn peer_uid(stream: &UnixStream) -> Option<libc::uid_t> {
        let mut uid: libc::uid_t = 0;
        let mut gid: libc::gid_t = 0;
        (unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) } == 0).then_some(uid)
    }

    #[cfg(not(target_os = "macos"))]
    fn peer_uid(stream: &UnixStream) -> Option<libc::uid_t> {
        let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
        let mut length = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        let got = unsafe {
            libc::getsockopt(
                stream.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                (&mut cred as *mut libc::ucred).cast(),
                &mut length,
            )
        };
        (got == 0).then_some(cred.uid)
    }

    pub(crate) fn peer_hung_up(stream: &UnixStream) -> bool {
        let mut probe = libc::pollfd {
            fd: stream.as_raw_fd(),
            events: libc::POLLOUT,
            revents: 0,
        };
        let ready = unsafe { libc::poll(&mut probe, 1, 0) };
        ready == 1 && probe.revents & (libc::POLLHUP | libc::POLLERR) != 0
    }

    pub fn same_user(stream: &UnixStream) -> bool {
        peer_uid(stream).is_some_and(|uid| uid == unsafe { libc::geteuid() })
    }

    impl ControlServer {
        pub fn start(path: PathBuf, coordinator: &Arc<AppCoordinator>) -> io::Result<Self> {
            if let Some(parent) = path.parent() {
                crate::private_folder::ensure(parent)?;
                if let Some(problem) = folder_problem(parent).or_else(|| ancestor_problem(parent)) {
                    return Err(refused(problem));
                }
            }
            let (listener, lock) = claim(&path)?;
            crate::control_events::record_launch(&coordinator.store().snapshot());
            let identity = identity(&path);
            let (wake, woken) = UnixStream::pair()?;
            listener.set_nonblocking(true)?;
            let stop = Arc::new(AtomicBool::new(false));
            let exited = Arc::new(AtomicBool::new(false));
            let weak = Arc::downgrade(coordinator);
            let open: Open = Arc::default();
            let scope = crate::control_scope::ControlScope::current();
            let thread = std::thread::Builder::new()
                .name("ardia-control".into())
                .spawn({
                    let stop = stop.clone();
                    let exited = exited.clone();
                    let open = open.clone();
                    move || scope.run(|| accept_loop(listener, woken, weak, stop, exited, open))
                })?;
            log::info!("control socket at {}", path.display());
            Ok(Self {
                identity,
                path,
                stop,
                exited,
                scope,
                wake: Some(wake),
                thread: Some(thread),
                open,
                _lock: lock,
            })
        }

        pub fn path(&self) -> &Path {
            &self.path
        }

        pub fn scope(&self) -> crate::control_scope::ControlScope {
            self.scope
        }

        #[cfg(test)]
        pub(crate) fn fd_copies(&self) -> Vec<std::os::fd::OwnedFd> {
            use std::os::fd::AsFd;
            let mut copies = vec![self._lock.as_fd().try_clone_to_owned().expect("lock copy")];
            if let Some(wake) = &self.wake {
                copies.push(wake.as_fd().try_clone_to_owned().expect("wake copy"));
            }
            copies
        }

        pub fn healthy(&self) -> bool {
            !self.stop.load(Ordering::Acquire)
                && !self.exited.load(Ordering::Acquire)
                && self.identity.is_some()
                && identity(&self.path) == self.identity
                && only_owner_can_connect(&self.path)
        }
    }

    impl Drop for ControlServer {
        fn drop(&mut self) {
            let _own_scope = self.scope.enter();
            #[cfg(test)]
            super::TEARDOWNS.with(|count| *count += 1);
            self.stop.store(true, Ordering::Release);
            crate::control_events::stop_all();
            crate::control_decide::stop_responders();
            crate::control_tabs::release_all_holds();
            let served: Vec<u64> = self.open.lock().keys().copied().collect();
            crate::control_ops::devtools::close_served(&served);
            if let Some(wake) = self.wake.take() {
                let _ = wake.shutdown(std::net::Shutdown::Both);
            }
            for (_, stream) in self.open.lock().drain() {
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
            if let Some(thread) = self.thread.take() {
                super::join_unless_current(thread);
            }
            if self.identity.is_some() && identity(&self.path) == self.identity {
                let _ = std::fs::remove_file(&self.path);
            }
        }
    }

    fn wait_for_clients(listener: &UnixListener, woken: &UnixStream) -> bool {
        let mut fds = [
            libc::pollfd {
                fd: listener.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: woken.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        loop {
            let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, -1) };
            if ready >= 0 {
                break;
            }
            if io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                return false;
            }
        }
        fds[1].revents == 0 && fds[0].revents & libc::POLLIN != 0
    }

    fn next_client(listener: &UnixListener) -> Option<UnixStream> {
        loop {
            match listener.accept() {
                Ok((stream, _)) => return stream.set_nonblocking(false).is_ok().then_some(stream),
                Err(problem) if problem.kind() == io::ErrorKind::Interrupted => {}
                Err(problem) if problem.kind() == io::ErrorKind::WouldBlock => return None,
                Err(problem) => {
                    log::debug!("the control socket couldn't take a client: {problem}");
                    std::thread::sleep(ACCEPT_BACKOFF);
                    return None;
                }
            }
        }
    }

    struct ExitMark(Arc<AtomicBool>);

    impl Drop for ExitMark {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }

    fn accept_loop(
        listener: UnixListener,
        woken: UnixStream,
        coordinator: Weak<AppCoordinator>,
        stop: Arc<AtomicBool>,
        exited: Arc<AtomicBool>,
        streams: Open,
    ) {
        let _exited = ExitMark(exited);
        let open = Arc::new(AtomicUsize::new(0));
        while !stop.load(Ordering::Acquire) && wait_for_clients(&listener, &woken) {
            while let Some(stream) = next_client(&listener) {
                if stop.load(Ordering::Acquire) {
                    return;
                }
                admit(stream, &open, &coordinator, &stop, &streams);
            }
        }
    }

    fn admit(
        stream: UnixStream,
        open: &Arc<AtomicUsize>,
        coordinator: &Weak<AppCoordinator>,
        stop: &Arc<AtomicBool>,
        streams: &Open,
    ) {
        if !same_user(&stream) {
            ardia_telemetry::counts::count("cli_socket_other_users_refused");
            return;
        }
        if open.fetch_add(1, Ordering::AcqRel) >= MAX_CONNECTIONS {
            open.fetch_sub(1, Ordering::AcqRel);
            let mut stream = stream;
            let _ = writeln!(
                stream,
                "{}",
                crate::control_doorbell::refusal_line(crate::control_doorbell::Outcome::Full)
            );
            return;
        }
        let coordinator = coordinator.clone();
        let stop = stop.clone();
        let counted = open.clone();
        let streams = streams.clone();
        let scope = crate::control_scope::ControlScope::current();
        let spawned = std::thread::Builder::new()
            .name("ardia-control-client".into())
            .spawn(move || {
                let _scope = scope.enter();
                serve(stream, &coordinator, &stop, &streams);
                counted.fetch_sub(1, Ordering::AcqRel);
            });
        if spawned.is_err() {
            open.fetch_sub(1, Ordering::AcqRel);
        }
    }

    fn serve(
        stream: UnixStream,
        coordinator: &Weak<AppCoordinator>,
        stop: &AtomicBool,
        streams: &Open,
    ) {
        static CONNECTIONS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let connection = CONNECTIONS.fetch_add(1, Ordering::Relaxed);
        let Ok(closer) = stream.try_clone() else {
            return;
        };
        if let Ok(copy) = stream.try_clone() {
            streams.lock().insert(connection, copy);
        }
        if stop.load(Ordering::Acquire) {
            streams.lock().remove(&connection);
            return;
        }
        let owner = crate::control_ops::devtools::owner_of(connection);
        let Some(grant) = admit_peer(connection, &stream, coordinator, stop) else {
            streams.lock().remove(&connection);
            return;
        };
        serve_connection(connection, stream, coordinator, stop, grant);
        crate::control_events::closed(connection);
        let _ = closer.shutdown(std::net::Shutdown::Both);
        streams.lock().remove(&connection);
        super::wire::connection_ended(connection, coordinator, owner);
    }

    fn admit_peer(
        connection: u64,
        stream: &UnixStream,
        coordinator: &Weak<AppCoordinator>,
        stop: &AtomicBool,
    ) -> Option<Grant> {
        let coordinator = coordinator.upgrade()?;
        match coordinator.admit_control_peer(connection, stream, stop) {
            Ok(grant) => Some(grant),
            Err(outcome) => {
                if let Some(outcome) = outcome {
                    let mut writer = stream;
                    let _ = writeln!(writer, "{}", refusal_line(outcome));
                }
                None
            }
        }
    }

    fn still_approved(coordinator: &Weak<AppCoordinator>, grant: &mut Grant) -> bool {
        grant.until.is_none()
            || coordinator
                .upgrade()
                .is_some_and(|coordinator| coordinator.control_still_approved(grant))
    }

    pub fn read_timeout(grant: &Grant, now: f64) -> Option<Duration> {
        grant.until.map(|until| {
            Duration::from_secs_f64((until - now).clamp(0.001, IDLE_TIMEOUT.as_secs_f64()))
        })
    }

    pub fn expired(grant: &Grant, now: f64) -> bool {
        grant.until.is_some_and(|until| until <= now)
    }

    fn now_seconds() -> f64 {
        ardia_state::store::now_ms() as f64 / 1000.0
    }

    type SharedGrant = Arc<parking_lot::Mutex<Grant>>;

    fn write_permit(
        connection: u64,
        coordinator: &Weak<AppCoordinator>,
        grant: &SharedGrant,
        closer: Option<UnixStream>,
    ) -> crate::control_events::Permit {
        let coordinator = coordinator.clone();
        let grant = grant.clone();
        Arc::new(move || {
            let allowed = coordinator.upgrade().is_some_and(|c| {
                c.control_connection_live(connection) && {
                    let mut grant = grant.lock();
                    grant.until.is_none() || c.control_still_approved(&mut grant)
                }
            });
            if !allowed && let Some(stream) = &closer {
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
            allowed
        })
    }

    pub struct ExpiringWriter {
        stream: UnixStream,
        grant: SharedGrant,
        coordinator: Weak<AppCoordinator>,
    }

    impl ExpiringWriter {
        pub fn new(stream: UnixStream, grant: Grant, coordinator: Weak<AppCoordinator>) -> Self {
            Self {
                stream,
                grant: Arc::new(parking_lot::Mutex::new(grant)),
                coordinator,
            }
        }

        fn cut(&self) -> io::Error {
            ardia_telemetry::counts::count("cli_socket_writes_cut_at_expiry");
            let _ = self.stream.shutdown(std::net::Shutdown::Both);
            io::Error::new(
                io::ErrorKind::TimedOut,
                "the program's approval ran out while Ardia waited for it to read",
            )
        }
    }

    impl Write for ExpiringWriter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            loop {
                let timeout = read_timeout(&self.grant.lock(), now_seconds());
                self.stream.set_write_timeout(timeout)?;
                match self.stream.write(bytes) {
                    Err(problem)
                        if matches!(
                            problem.kind(),
                            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                        ) && timeout.is_some() =>
                    {
                        let mut grant = self.grant.lock();
                        if !expired(&grant, now_seconds())
                            || still_approved(&self.coordinator, &mut grant)
                        {
                            continue;
                        }
                        drop(grant);
                        return Err(self.cut());
                    }
                    other => return other,
                }
            }
        }

        fn flush(&mut self) -> io::Result<()> {
            self.stream.flush()
        }
    }

    const MAX_IN_FLIGHT: usize = 32;

    type InFlight = Arc<(parking_lot::Mutex<usize>, parking_lot::Condvar)>;

    struct InFlightSlot(InFlight);

    impl InFlightSlot {
        fn take(in_flight: &InFlight) -> Self {
            *in_flight.0.lock() += 1;
            Self(in_flight.clone())
        }
    }

    impl Drop for InFlightSlot {
        fn drop(&mut self) {
            let (lock, cvar) = &*self.0;
            let mut count = lock.lock();
            *count = count.saturating_sub(1);
            cvar.notify_all();
        }
    }

    fn still_approved_shared(coordinator: &Weak<AppCoordinator>, grant: &SharedGrant) -> bool {
        still_approved(coordinator, &mut grant.lock())
    }

    fn serial_method(method: &str) -> bool {
        crate::control_protocol::mutates(method)
            || matches!(
                method,
                "hello"
                    | "caller"
                    | "subscribe"
                    | "tabs.hold"
                    | "tabs.release"
                    | "devtools.attach"
                    | "devtools.detach"
                    | "devtools.perfTrace"
            )
    }

    fn serial_request(line: &[u8]) -> bool {
        crate::control_protocol::parse_request(line)
            .map_or(true, |request| serial_method(&request.method))
    }

    #[derive(Clone)]
    struct Replier {
        connection: u64,
        coordinator: Weak<AppCoordinator>,
        grant: SharedGrant,
        writer: crate::control_events::Writer,
        permit: crate::control_events::Permit,
    }

    impl Replier {
        fn live(&self) -> bool {
            self.coordinator
                .upgrade()
                .is_some_and(|c| c.control_connection_live(self.connection))
                && still_approved_shared(&self.coordinator, &self.grant)
        }

        fn answer(&self, request: u64, line: &[u8], peer: Option<&UnixStream>) -> bool {
            let _counting = crate::counted::carried().enter();
            let peer_state = || match peer {
                Some(stream) if crate::control_doorbell::peer_left(stream) => {
                    if crate::control_doorbell::peer_hung_up(stream) {
                        super::wire::Peer::Gone
                    } else {
                        super::wire::Peer::DoneWriting
                    }
                }
                _ => super::wire::Peer::Here,
            };
            let answer = answer_wire_line_with(
                self.connection,
                request,
                line,
                &self.coordinator,
                Some(&peer_state),
            );
            if !self.live()
                || !crate::control_events::write_permitted(&self.writer, &*self.permit, &answer)
            {
                return false;
            }
            crate::control_events::after_reply(self.connection, request);
            true
        }
    }

    struct InFlightGate<'a> {
        replier: &'a Replier,
        stop: &'a AtomicBool,
        in_flight: &'a InFlight,
        broken: &'a AtomicBool,
    }

    impl InFlightGate<'_> {
        fn wait_until_at_most(&self, most: usize) -> bool {
            let (lock, cvar) = &**self.in_flight;
            loop {
                let mut count = lock.lock();
                if self.broken.load(Ordering::Acquire) || self.stop.load(Ordering::Acquire) {
                    return false;
                }
                if *count <= most {
                    return true;
                }
                let _ = cvar.wait_for(&mut count, Duration::from_millis(200));
                let still_waiting = *count > most;
                drop(count);
                if still_waiting && !self.replier.live() {
                    return false;
                }
            }
        }
    }

    fn serve_connection(
        connection: u64,
        stream: UnixStream,
        coordinator: &Weak<AppCoordinator>,
        stop: &AtomicBool,
        grant: Grant,
    ) {
        let Ok(writer) = stream.try_clone() else {
            return;
        };
        let writer = ExpiringWriter::new(writer, grant, coordinator.clone());
        let shared = writer.grant.clone();
        let writer: crate::control_events::Writer =
            Arc::new(parking_lot::Mutex::new(Box::new(writer)));
        let permit = write_permit(connection, coordinator, &shared, stream.try_clone().ok());
        crate::control_events::connected_with(connection, writer.clone(), permit.clone());
        let timeouts = stream.try_clone().ok();
        let replier = Replier {
            connection,
            coordinator: coordinator.clone(),
            grant: shared.clone(),
            writer: writer.clone(),
            permit: permit.clone(),
        };
        let in_flight: InFlight =
            Arc::new((parking_lot::Mutex::new(0), parking_lot::Condvar::new()));
        let broken = Arc::new(AtomicBool::new(false));
        let gate = InFlightGate {
            replier: &replier,
            stop,
            in_flight: &in_flight,
            broken: &broken,
        };
        let mut reader = BufReader::new(stream);
        let mut line = Vec::new();
        loop {
            if stop.load(Ordering::Acquire) || broken.load(Ordering::Acquire) {
                break;
            }
            if let Some(stream) = &timeouts {
                let _ = stream.set_read_timeout(read_timeout(&shared.lock(), now_seconds()));
            }
            match read_line(&mut reader, &mut line) {
                Ok(true) => {}
                Ok(false) => break,
                Err(problem)
                    if matches!(
                        problem.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    let mut grant = shared.lock();
                    if !expired(&grant, now_seconds()) || still_approved(coordinator, &mut grant) {
                        continue;
                    }
                    return;
                }
                Err(problem) => {
                    if problem.kind() == io::ErrorKind::InvalidData {
                        let _ = gate.wait_until_at_most(0);
                        let answer = reply(
                            Value::Null,
                            Err(ControlError::new("bad_request", problem.to_string())),
                        );
                        let _ = crate::control_events::write_permitted(
                            &writer,
                            &*permit,
                            &answer.to_string(),
                        );
                    }
                    return;
                }
            }
            let raw = std::mem::take(&mut line);
            let payload = raw.trim_ascii().to_vec();
            if payload.is_empty() {
                continue;
            }
            if !still_approved_shared(coordinator, &shared) {
                return;
            }
            let request = REQUESTS.fetch_add(1, Ordering::Relaxed);
            if serial_request(&payload) {
                if !gate.wait_until_at_most(0)
                    || !replier.answer(request, &payload, timeouts.as_ref())
                {
                    return;
                }
                continue;
            }
            if !gate.wait_until_at_most(MAX_IN_FLIGHT - 1) {
                return;
            }
            let slot = InFlightSlot::take(&in_flight);
            let worker = replier.clone();
            let worker_broken = broken.clone();
            let worker_peer = timeouts.as_ref().and_then(|s| s.try_clone().ok());
            let worker_payload = payload.clone();
            let carried = crate::counted::carried();
            let scope = crate::control_scope::ControlScope::current();
            let spawned = std::thread::Builder::new()
                .name("ardia-ipc-req".into())
                .spawn(move || {
                    let _counting = carried.enter();
                    let _slot = slot;
                    let _scope = scope.enter();
                    if !worker.answer(request, &worker_payload, worker_peer.as_ref()) {
                        worker_broken.store(true, Ordering::Release);
                        if let Some(stream) = worker_peer {
                            let _ = stream.shutdown(std::net::Shutdown::Both);
                        }
                    }
                });
            if spawned.is_err() && !replier.answer(request, &payload, timeouts.as_ref()) {
                return;
            }
        }
        if !broken.load(Ordering::Acquire) && !stop.load(Ordering::Acquire) {
            let _ = gate.wait_until_at_most(0);
        }
    }

    #[cfg(test)]
    mod tests {
        use std::io::Read;

        use super::*;

        #[test]
        fn persistent_sessions_have_no_idle_cutoff_and_timed_ones_wait_for_expiry() {
            assert_eq!(read_timeout(&Grant::default(), 100.0), None);
            let timed = Grant {
                until: Some(10_000.0),
                ..Grant::default()
            };
            assert_eq!(read_timeout(&timed, 100.0), Some(IDLE_TIMEOUT));
            assert!(!expired(&timed, 100.0));
            assert!(expired(&timed, 10_000.0));
            assert!(!expired(&Grant::default(), f64::MAX));
        }

        struct Pieces(Vec<Option<&'static [u8]>>);

        impl Read for Pieces {
            fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
                if self.0.is_empty() {
                    return Ok(0);
                }
                match self.0.remove(0) {
                    Some(bytes) => {
                        out[..bytes.len()].copy_from_slice(bytes);
                        Ok(bytes.len())
                    }
                    None => Err(io::Error::from(io::ErrorKind::WouldBlock)),
                }
            }
        }

        #[test]
        fn only_read_only_requests_run_alongside_others_on_one_connection() {
            for line in [
                br#"{"id":1,"method":"tabs.list"}"#.as_slice(),
                br#"{"id":2,"method":"tabs.screenshot","params":{"tab":"1"}}"#,
            ] {
                assert!(!serial_request(line), "{}", String::from_utf8_lossy(line));
            }
            for line in [
                br#"{"id":1,"method":"devtools.batch","params":{"session":1}}"#.as_slice(),
                br#"{"id":2,"method":"hello"}"#,
                br#"{"id":3,"method":"subscribe","params":{"events":[]}}"#,
                br#"{"id":4,"method":"devtools.attach","params":{"tab":"1"}}"#,
                br#"{"id":5,"method":"devtools.detach","params":{"session":1}}"#,
                br#"{"id":6,"method":"tabs.hold","params":{"tab":"1"}}"#,
                b"not json",
            ] {
                assert!(serial_request(line), "{}", String::from_utf8_lossy(line));
            }
        }

        #[test]
        fn a_line_split_across_a_read_timeout_is_kept_whole() {
            let mut reader = BufReader::new(Pieces(vec![Some(b"{\"id\":"), None, Some(b"1}\n")]));
            let mut line = Vec::new();
            assert!(read_line(&mut reader, &mut line).is_err());
            assert!(read_line(&mut reader, &mut line).expect("a line"));
            assert_eq!(line, b"{\"id\":1}\n");
            line.clear();
            assert!(!read_line(&mut reader, &mut line).expect("closed"));
        }

        #[test]
        fn the_socket_folder_must_be_private_and_the_peer_the_same_user() {
            let dir = tempfile::tempdir().expect("dir");
            let folder = std::fs::canonicalize(dir.path())
                .expect("real")
                .join("data");
            std::fs::create_dir(&folder).expect("data");
            std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700))
                .expect("private");
            assert_eq!(folder_problem(&folder), None);
            assert_eq!(ancestor_problem(&folder), None);
            std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o777))
                .expect("open");
            assert!(folder_problem(&folder).is_some_and(|p| p.contains("Others can write")));
            let inner = folder.join("inner");
            std::fs::create_dir(&inner).expect("inner");
            assert!(ancestor_problem(&inner).is_some_and(|p| p.contains("could swap it")));
            std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700))
                .expect("private");
            let link = folder.join("link");
            std::os::unix::fs::symlink(&inner, &link).expect("link");
            assert!(folder_problem(&link).is_some_and(|p| p.contains("isn't a real folder")));
            let socket = inner.join("s.sock");
            let listener = claim(&socket).expect("claimed");
            let mode = std::fs::symlink_metadata(&socket).expect("socket").mode() & 0o777;
            assert_eq!(mode, 0o600);
            drop(listener);
            let (mine, theirs) = UnixStream::pair().expect("pair");
            assert!(same_user(&mine) && same_user(&theirs));
        }

        #[test]
        fn a_write_to_a_program_that_stopped_reading_ends_when_its_approval_runs_out() {
            let (ours, theirs) = UnixStream::pair().expect("pair");
            let grant = Grant {
                key: Some("program".into()),
                until: Some(now_seconds() + 0.3),
                ..Grant::default()
            };
            let writer: crate::control_events::Writer = Arc::new(parking_lot::Mutex::new(
                Box::new(ExpiringWriter::new(ours, grant, Weak::new())),
            ));
            let (done, finished) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let line = "x".repeat(4 << 20);
                let wrote = crate::control_events::write_permitted(&writer, &|| true, &line);
                let _ = done.send(wrote);
            });
            let wrote = finished.recv_timeout(Duration::from_secs(5));
            assert_eq!(wrote, Ok(false), "the blocked write gives up at expiry");
            let mut rest = Vec::new();
            let mut theirs = theirs;
            let _ = theirs.set_read_timeout(Some(Duration::from_secs(5)));
            assert!(
                theirs.read_to_end(&mut rest).is_ok(),
                "the program is cut off"
            );
            assert!(rest.len() < 4 << 20);
        }

        #[cfg(target_os = "macos")]
        fn add_acl(path: &Path, entry: &str) {
            let added = std::process::Command::new("/bin/chmod")
                .arg("+a")
                .arg(entry)
                .arg(path)
                .status()
                .expect("chmod");
            assert!(added.success(), "chmod +a {entry}");
        }

        fn private_folder(dir: &tempfile::TempDir, name: &str) -> PathBuf {
            let folder = std::fs::canonicalize(dir.path()).expect("real").join(name);
            std::fs::create_dir(&folder).expect("folder");
            std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700))
                .expect("private");
            folder
        }

        #[cfg(target_os = "macos")]
        #[test]
        fn an_access_list_that_lets_someone_else_in_is_refused_like_the_old_app() {
            let dir = tempfile::tempdir().expect("dir");
            let folder = private_folder(&dir, "data");
            assert_eq!(folder_problem(&folder), None);
            add_acl(&folder, "everyone deny delete");
            assert_eq!(folder_problem(&folder), None, "a deny-only list is fine");
            add_acl(&folder, "everyone allow list");
            assert!(
                folder_problem(&folder).is_some_and(|p| p.contains("access list")),
                "{:?}",
                folder_problem(&folder)
            );
            let holder = private_folder(&dir, "holder");
            let inner = holder.join("inner");
            std::fs::create_dir(&inner).expect("inner");
            std::fs::set_permissions(&inner, std::fs::Permissions::from_mode(0o700))
                .expect("private");
            assert_eq!(ancestor_problem(&inner), None);
            add_acl(&holder, "everyone allow list");
            assert_eq!(
                ancestor_problem(&inner),
                None,
                "reading a parent changes nothing"
            );
            add_acl(&holder, "everyone allow delete_child");
            assert!(
                ancestor_problem(&inner).is_some_and(|p| p.contains("access list")),
                "{:?}",
                ancestor_problem(&inner)
            );
        }

        #[test]
        fn one_server_holds_the_socket_lock_until_it_stops() {
            let dir = tempfile::tempdir().expect("dir");
            let folder = private_folder(&dir, "data");
            let socket = folder.join("ArdiaControl.sock");
            let first = claim(&socket).expect("claimed");
            std::fs::remove_file(&socket).expect("gone before it was published");
            let second = claim(&socket);
            assert!(
                second
                    .as_ref()
                    .is_err_and(|p| p.kind() == io::ErrorKind::AddrInUse),
                "a second server never publishes over the first: {second:?}"
            );
            assert!(std::fs::symlink_metadata(&socket).is_err());
            let lock = lock_path(&socket);
            assert_eq!(
                std::fs::symlink_metadata(&lock).expect("lock").mode() & 0o7777,
                0o600
            );
            drop(first);
            std::fs::set_permissions(&lock, std::fs::Permissions::from_mode(0o644))
                .expect("loosened");
            #[cfg(target_os = "macos")]
            add_acl(&lock, "everyone allow read");
            let again = claim(&socket).expect("the lock is free once the first stops");
            assert_eq!(
                std::fs::symlink_metadata(&lock).expect("lock").mode() & 0o7777,
                0o600
            );
            assert_eq!(
                extended_access(std::os::fd::AsFd::as_fd(&again.1).as_raw_fd()),
                Access::None
            );
            drop(again);
            std::fs::remove_file(&lock).expect("lock");
            std::os::unix::fs::symlink(folder.join("elsewhere"), &lock).expect("link");
            assert!(
                claim(&socket).is_err(),
                "a linked lock file is never followed"
            );
            assert!(std::fs::symlink_metadata(folder.join("elsewhere")).is_err());
        }

        #[test]
        fn stale_unreadable_owned_lock_recovers_and_healthy_detects_missing_socket() {
            let _scope = crate::control_scope::ControlScope::isolated();
            let dir = tempfile::tempdir().expect("dir");
            let folder = private_folder(&dir, "data");
            let socket = folder.join("ArdiaControl.sock");
            let lock = lock_path(&socket);
            std::fs::write(&lock, b"").expect("lock");
            #[cfg(target_os = "macos")]
            std::fs::set_permissions(&lock, std::fs::Permissions::from_mode(0o000))
                .expect("unreadable");
            let store = Arc::new(ardia_state::BrowserStore::in_memory(
                ardia_state::BrowserState::from_session(
                    ardia_state::persistence::session::SessionData::fresh(
                        ardia_state::persistence::session::LoadOptions::default(),
                    ),
                    1_795_000_000_000,
                ),
                ardia_state::ids::IdGen::with_launch("ipc-stale-lock"),
            ));
            let engine: Arc<dyn ardia_engine::BrowserEngine> =
                Arc::new(ardia_engine::MockBrowserEngine::started());
            let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
            let server = ControlServer::start(socket.clone(), &app).expect("recovered lock");
            assert!(server.healthy());
            assert_eq!(
                std::fs::symlink_metadata(&lock).expect("lock").mode() & 0o7777,
                0o600
            );
            std::fs::remove_file(&socket).expect("remove socket");
            assert!(!server.healthy());
            drop(server);
        }

        #[test]
        fn control_socket_recovers_on_demand_after_lock_clears_and_recreates_after_wake() {
            let _scope = crate::control_scope::ControlScope::isolated();
            let dir = tempfile::tempdir().expect("dir");
            let folder = private_folder(&dir, "data");
            let socket = folder.join("ArdiaControl.sock");
            let mut session = ardia_state::persistence::session::SessionData::fresh(
                ardia_state::persistence::session::LoadOptions::default(),
            );
            session.settings.cli_control = true;
            let store = Arc::new(ardia_state::BrowserStore::in_memory(
                ardia_state::BrowserState::from_session(session, 1_795_000_000_000),
                ardia_state::ids::IdGen::with_launch("ipc-wake-recovery"),
            ));
            let engine: Arc<dyn ardia_engine::BrowserEngine> =
                Arc::new(ardia_engine::MockBrowserEngine::started());
            let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
            let held = take_lock(&socket).expect("initial holder");
            app.configure_control_socket(folder, Some(socket.clone()));
            assert!(!app.control_socket_healthy());
            let note = app
                .program_control_note()
                .expect("explain the unavailable socket");
            assert!(
                note.contains("Another Ardia is serving this data folder"),
                "{note}"
            );
            drop(held);
            app.sync_control_server();
            assert!(app.control_socket_healthy());
            assert_eq!(app.program_control_note(), None);
            assert!(UnixStream::connect(&socket).is_ok());
            std::fs::remove_file(&socket).expect("simulate socket lost during sleep");
            assert!(!app.control_socket_healthy());
            crate::control_signals::notify_wake_in_scope();
            assert!(app.control_socket_healthy());
            assert!(UnixStream::connect(&socket).is_ok());
            app.stop_control_socket();
        }

        #[test]
        fn a_wake_that_lands_during_another_restart_still_finds_the_socket_healthy() {
            let _scope = crate::control_scope::ControlScope::isolated();
            let dir = tempfile::tempdir().expect("dir");
            let folder = private_folder(&dir, "data");
            let socket = folder.join("ArdiaControl.sock");
            let app = control_app(&folder, "ipc-wake-during-restart");
            app.configure_control_socket(folder, Some(socket.clone()));
            assert!(app.control_socket_healthy());
            for _ in 0..40 {
                std::fs::remove_file(&socket).expect("simulate socket lost during sleep");
                let start = Arc::new(std::sync::Barrier::new(2));
                let rival = {
                    let app = Arc::clone(&app);
                    let start = Arc::clone(&start);
                    std::thread::spawn(move || {
                        start.wait();
                        app.ensure_control_socket()
                    })
                };
                start.wait();
                crate::control_signals::notify_wake_in_scope();
                assert!(app.control_socket_healthy());
                rival.join().expect("rival restart");
            }
            app.stop_control_socket();
        }

        #[test]
        fn a_restart_while_a_spawned_child_still_holds_copies_of_the_servers_fds_succeeds() {
            let _scope = crate::control_scope::ControlScope::isolated();
            let dir = tempfile::tempdir().expect("dir");
            let folder = private_folder(&dir, "data");
            let socket = folder.join("ArdiaControl.sock");
            let app = control_app(&folder, "ipc-spawned-child-copies");
            app.set_control_socket_retry_delay(Duration::from_secs(3600));
            let held = take_lock(&socket).expect("another instance holds the lock");
            app.configure_control_socket(folder, Some(socket.clone()));
            assert!(!app.control_socket_healthy());
            let spawned_child_copy = std::os::fd::AsFd::as_fd(&held)
                .try_clone_to_owned()
                .expect("copy");
            drop(held);
            assert!(app.ensure_control_socket());
            drop(spawned_child_copy);
            let spawned_child_copies = app.control_socket_fd_copies();
            assert_eq!(spawned_child_copies.len(), 2);
            std::fs::remove_file(&socket).expect("simulate socket lost during sleep");
            crate::control_signals::notify_wake_in_scope();
            assert!(app.control_socket_healthy());
            drop(spawned_child_copies);
            assert!(UnixStream::connect(&socket).is_ok());
            app.stop_control_socket();
        }

        #[test]
        fn a_retry_left_from_a_busy_lock_never_recreates_a_socket_that_started_since() {
            let _scope = crate::control_scope::ControlScope::isolated();
            let dir = tempfile::tempdir().expect("dir");
            let folder = private_folder(&dir, "data");
            let socket = folder.join("ArdiaControl.sock");
            let app = control_app(&folder, "ipc-stale-retry");
            app.set_control_socket_retry_delay(Duration::from_secs(3600));
            let held = take_lock(&socket).expect("another instance holds the lock");
            app.configure_control_socket(folder, Some(socket.clone()));
            assert_eq!(app.control_socket_retry_state(), (true, 1));
            let (epoch, token) = (app.control_socket_epoch(), app.control_socket_retry_token());
            drop(held);
            assert!(app.ensure_control_socket());
            assert_eq!(app.control_socket_retry_state(), (false, 0));
            std::fs::remove_file(&socket).expect("simulate socket lost during sleep");
            assert!(!app.run_control_socket_retry(epoch, token));
            assert!(!socket.exists());
            assert!(!app.control_socket_healthy());
            app.stop_control_socket();
        }

        #[test]
        fn a_retry_still_waiting_for_a_busy_lock_starts_the_socket_once_the_lock_clears() {
            let _scope = crate::control_scope::ControlScope::isolated();
            let dir = tempfile::tempdir().expect("dir");
            let folder = private_folder(&dir, "data");
            let socket = folder.join("ArdiaControl.sock");
            let app = control_app(&folder, "ipc-current-retry");
            app.set_control_socket_retry_delay(Duration::from_secs(3600));
            let held = take_lock(&socket).expect("another instance holds the lock");
            app.configure_control_socket(folder, Some(socket));
            assert_eq!(app.control_socket_retry_state(), (true, 1));
            let (epoch, token) = (app.control_socket_epoch(), app.control_socket_retry_token());
            assert!(!app.run_control_socket_retry(epoch, token));
            assert_eq!(app.control_socket_retry_state(), (true, 2));
            drop(held);
            assert!(app.run_control_socket_retry(epoch, token));
            assert_eq!(app.control_socket_retry_state(), (false, 0));
            assert!(app.control_socket_healthy());
            app.stop_control_socket();
        }

        #[test]
        fn a_retry_refused_during_a_quit_still_lets_a_later_start_schedule_another() {
            let _scope = crate::control_scope::ControlScope::isolated();
            let dir = tempfile::tempdir().expect("dir");
            let folder = private_folder(&dir, "data");
            let socket = folder.join("ArdiaControl.sock");
            let app = control_app(&folder, "ipc-retry-while-quitting");
            app.set_control_socket_retry_delay(Duration::from_secs(3600));
            let held = take_lock(&socket).expect("another instance holds the lock");
            app.configure_control_socket(folder, Some(socket));
            assert_eq!(app.control_socket_retry_state(), (true, 1));
            let (epoch, token) = (app.control_socket_epoch(), app.control_socket_retry_token());
            app.shutting_down.store(true, Ordering::Release);
            assert!(!app.run_control_socket_retry(epoch, token));
            assert_eq!(app.control_socket_retry_state(), (false, 1));
            app.shutting_down.store(false, Ordering::Release);
            assert!(!app.ensure_control_socket());
            assert_eq!(app.control_socket_retry_state(), (true, 2));
            drop(held);
            app.stop_control_socket();
        }

        #[test]
        fn a_data_folder_an_older_ardia_left_group_writable_still_gets_its_control_socket() {
            let _scope = crate::control_scope::ControlScope::isolated();
            let dir = tempfile::tempdir().expect("dir");
            let folder = std::fs::canonicalize(dir.path())
                .expect("real")
                .join("ardia-gpui");
            std::fs::create_dir(&folder).expect("data");
            std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o775))
                .expect("group writable");
            let crate::instance::Claim::Ours(lock) =
                crate::instance::claim(&folder).expect("claimed")
            else {
                panic!("nothing else holds the folder");
            };
            assert_eq!(folder_problem(&folder), None);
            let socket = folder.join("ArdiaControl.sock");
            let app = control_app(&folder, "ipc-group-writable");
            app.configure_control_socket(folder, Some(socket.clone()));
            app.sync_control_server();
            assert!(app.control_socket_healthy());
            assert!(UnixStream::connect(&socket).is_ok());
            app.stop_control_socket();
            drop(lock);
        }

        fn control_app(folder: &Path, launch: &str) -> Arc<AppCoordinator> {
            let mut session = ardia_state::persistence::session::SessionData::fresh(
                ardia_state::persistence::session::LoadOptions::default(),
            );
            session.settings.cli_control = true;
            let store = Arc::new(ardia_state::BrowserStore::in_memory(
                ardia_state::BrowserState::from_session(session, 1_795_000_000_000),
                ardia_state::ids::IdGen::with_launch(launch),
            ));
            let engine: Arc<dyn ardia_engine::BrowserEngine> =
                Arc::new(ardia_engine::MockBrowserEngine::started());
            AppCoordinator::new(
                store,
                engine,
                crate::CoordinatorConfig {
                    data_dir: Some(folder.to_path_buf()),
                    ..crate::CoordinatorConfig::default()
                },
            )
        }

        fn wait_until(what: &str, condition: impl Fn() -> bool) {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            while !condition() {
                assert!(std::time::Instant::now() < deadline, "timed out: {what}");
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        #[test]
        fn control_socket_disabled_at_launch_explains_how_to_enable_it() {
            let _scope = crate::control_scope::ControlScope::isolated();
            let dir = tempfile::tempdir().unwrap();
            let folder = private_folder(&dir, "data");
            let app = control_app(&folder, "ipc-disabled");
            app.configure_control_socket(folder.clone(), None);
            let note = app.program_control_note().expect("explain disabled IPC");
            assert!(note.contains("--no-ipc"), "{note}");
            app.configure_control_socket(folder.clone(), Some(folder.join("ArdiaControl.sock")));
            assert!(app.control_socket_healthy());
            assert_eq!(app.program_control_note(), None);
            app.stop_control_socket();
        }

        #[test]
        fn a_persistently_held_lock_retries_a_bounded_number_of_times() {
            let _scope = crate::control_scope::ControlScope::isolated();
            let dir = tempfile::tempdir().expect("dir");
            let folder = private_folder(&dir, "data");
            let socket = folder.join("ArdiaControl.sock");
            let app = control_app(&folder, "ipc-held-lock");
            app.set_control_socket_retry_delay(Duration::from_millis(1));
            let held = take_lock(&socket).expect("another instance holds the lock");
            app.configure_control_socket(folder, Some(socket));
            wait_until("retries to run out", || {
                app.control_socket_retry_state() == (false, 20)
            });
            std::thread::sleep(Duration::from_millis(50));
            assert_eq!(app.control_socket_retry_state(), (false, 20));
            assert!(!app.control_socket_healthy());
            drop(held);
            assert!(app.ensure_control_socket());
            assert_eq!(app.control_socket_retry_state(), (false, 0));
            app.stop_control_socket();
        }

        #[test]
        fn a_socket_whose_mode_was_changed_is_unhealthy_and_is_recreated() {
            let _scope = crate::control_scope::ControlScope::isolated();
            let dir = tempfile::tempdir().expect("dir");
            let folder = private_folder(&dir, "data");
            let socket = folder.join("ArdiaControl.sock");
            let app = control_app(&folder, "ipc-socket-mode");
            app.configure_control_socket(folder, Some(socket.clone()));
            assert!(app.control_socket_healthy());
            std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o000))
                .expect("chmod");
            assert!(!app.control_socket_healthy());
            app.check_control_socket_health();
            assert!(app.control_socket_healthy());
            assert_eq!(
                std::fs::symlink_metadata(&socket).expect("socket").mode() & 0o777,
                0o600
            );
            assert!(UnixStream::connect(&socket).is_ok());
            app.stop_control_socket();
        }

        #[test]
        fn wake_recovery_from_another_scope_restarts_the_socket_in_its_own_scope() {
            let registered = crate::control_scope::ControlScope::fresh();
            let _entered = registered.enter();
            let dir = tempfile::tempdir().expect("dir");
            let folder = private_folder(&dir, "data");
            let socket = folder.join("ArdiaControl.sock");
            let app = control_app(&folder, "ipc-wake-scope");
            app.configure_control_socket(folder, Some(socket.clone()));
            std::fs::remove_file(&socket).expect("lost during sleep");
            let waker = Arc::clone(&app);
            std::thread::spawn(move || {
                assert_eq!(
                    crate::control_scope::ControlScope::current(),
                    crate::control_scope::ControlScope::PROCESS
                );
                waker.on_system_wake();
                waker.check_control_socket_health();
            })
            .join()
            .expect("waker");
            assert!(app.control_socket_healthy());
            assert_eq!(app.control_socket_server_scope(), Some(registered));
            app.stop_control_socket();
        }

        #[test]
        fn teardown_from_another_scope_clears_only_the_servers_own_scope() {
            let owner = crate::control_scope::ControlScope::fresh();
            let other = crate::control_scope::ControlScope::fresh();
            let dir = tempfile::tempdir().expect("dir");
            let folder = private_folder(&dir, "data");
            let socket = folder.join("ArdiaControl.sock");
            let app = control_app(&folder, "ipc-teardown-scope");
            owner.run(|| app.configure_control_socket(folder.clone(), Some(socket.clone())));
            assert!(app.control_socket_healthy());
            other.run(|| app.stop_control_socket());
            let count = |scope: crate::control_scope::ControlScope| {
                scope.run(|| super::super::TEARDOWNS.with(|count| *count))
            };
            assert_eq!((count(owner), count(other)), (1, 0));
            owner.run(|| app.configure_control_socket(folder.clone(), Some(socket.clone())));
            other.run(|| app.configure_control_socket(folder, Some(socket)));
            assert_eq!((count(owner), count(other)), (2, 0));
            app.stop_control_socket();
            assert_eq!(count(other), 1);
        }

        #[test]
        fn a_start_from_a_superseded_configuration_never_installs_its_server() {
            let first = crate::control_scope::ControlScope::fresh();
            let second = crate::control_scope::ControlScope::fresh();
            let dir = tempfile::tempdir().expect("dir");
            let folder = private_folder(&dir, "data");
            let socket = folder.join("ArdiaControl.sock");
            let app = control_app(&folder, "ipc-superseded-start");
            first.run(|| app.configure_control_socket(folder.clone(), Some(socket.clone())));
            let superseded = app.control_socket_epoch();
            second.run(|| app.configure_control_socket(folder.clone(), Some(socket.clone())));
            drop(app.take_control_socket_server());
            assert!(!first.run(|| app.ensure_control_socket_for(superseded)));
            assert!(!app.control_socket_healthy());
            assert_eq!(app.control_socket_retry_state(), (false, 0));
            assert!(app.ensure_control_socket());
            assert_eq!(app.control_socket_server_scope(), Some(second));
            app.stop_control_socket();
        }

        struct SwitchablePeer(parking_lot::Mutex<crate::control_peer::ControlPeer>);

        impl crate::control_doorbell::PeerSource for SwitchablePeer {
            fn identify(
                &self,
                _: std::os::fd::RawFd,
            ) -> Option<(
                crate::control_peer::ControlPeer,
                crate::control_peer::PeerToken,
            )> {
                let peer = self.0.lock().clone();
                let token = crate::control_peer::token_for(
                    unsafe { libc::geteuid() },
                    unsafe { libc::getegid() },
                    peer.pid,
                    1,
                )?;
                Some((peer, token))
            }

            fn alive(&self, _: &crate::control_peer::PeerToken) -> bool {
                true
            }
        }

        fn command_line(cdhash: &str, path: &str) -> crate::control_peer::ControlPeer {
            crate::control_peer::ControlPeer {
                pid: 4242,
                path: Some(path.to_owned()),
                identifier: None,
                signer: crate::control_peer::Signer::Other,
                developer: None,
                cdhash: Some(cdhash.to_owned()),
                hardened: false,
                bundle_name: None,
            }
        }

        fn ask_status(app: &Arc<AppCoordinator>, socket: &Path, wait: Duration) -> Option<Value> {
            use std::io::BufRead;
            let mut stream = UnixStream::connect(socket).expect("connect");
            writeln!(
                stream,
                "{}",
                serde_json::json!({"id": 7, "method": "status"})
            )
            .expect("send");
            let (sender, answered) = std::sync::mpsc::channel();
            let reader = stream.try_clone().expect("reader");
            std::thread::spawn(move || {
                let mut line = String::new();
                if BufReader::new(reader)
                    .read_line(&mut line)
                    .is_ok_and(|n| n > 0)
                {
                    let _ = sender.send(line);
                }
            });
            let deadline = std::time::Instant::now() + wait;
            while std::time::Instant::now() < deadline {
                app.pump();
                if let Ok(line) = answered.try_recv() {
                    return serde_json::from_str(&line).ok();
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            let _ = stream.shutdown(std::net::Shutdown::Both);
            None
        }

        #[test]
        fn an_updated_command_line_client_needs_a_fresh_decision_while_the_approved_one_is_served()
        {
            let _scope = crate::control_scope::ControlScope::isolated();
            let dir = tempfile::tempdir().expect("dir");
            let folder = private_folder(&dir, "data");
            let socket = folder.join("ArdiaControl.sock");
            let app = control_app(&folder, "ipc-cli-boundary");
            app.set_control_policy(crate::control_peer::Policy::default());
            let installed = "/Users/me/.ardia/plugins/command-line/0.6.0/ardia";
            let approved = command_line("aaaa", installed);
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_secs_f64();
            let key = approved.approval_key().expect("key");
            assert!(
                crate::control_approvals::add(&folder, approved.approval(&key, now, None), now)
                    .is_some()
            );
            let peers = Arc::new(SwitchablePeer(parking_lot::Mutex::new(approved)));
            app.set_control_peers(peers.clone());
            app.configure_control_socket(folder.clone(), Some(socket.clone()));
            assert!(app.control_socket_healthy());

            let served = ask_status(&app, &socket, Duration::from_secs(10))
                .expect("the approved client is answered");
            assert_eq!(served["id"], serde_json::json!(7));
            assert!(served.get("result").is_some(), "{served}");
            assert!(served.get("error").is_none(), "{served}");

            for updated in [
                command_line("bbbb", installed),
                command_line("aaaa", "/Users/me/.ardia/plugins/command-line/0.7.0/ardia"),
            ] {
                *peers.0.lock() = updated.clone();
                assert!(matches!(
                    crate::control_peer::Policy::default().verdict(
                        &updated,
                        &crate::control_approvals::load(&folder, now).entries,
                        now
                    ),
                    crate::control_peer::Verdict::Ask(Some(_))
                ));
                let answer = ask_status(&app, &socket, Duration::from_millis(300));
                assert!(
                    answer.as_ref().is_none_or(|a| a.get("result").is_none()),
                    "a changed client is asked again instead of being served: {answer:?}"
                );
            }
            let kept: Vec<String> = crate::control_approvals::load(&folder, now)
                .entries
                .into_iter()
                .map(|approval| approval.key)
                .collect();
            assert_eq!(kept, vec![key]);
            app.stop_control_socket();
        }
    }
}

#[cfg(test)]
mod first_instance_tests {
    use std::io;

    fn denied() -> io::Error {
        io::Error::from(io::ErrorKind::PermissionDenied)
    }

    #[test]
    fn a_pipe_held_by_another_server_is_a_retryable_conflict() {
        let made: io::Result<()> = super::claim_first_instance(|| Err(denied()), || true);
        assert_eq!(made.unwrap_err().kind(), io::ErrorKind::AddrInUse);
    }

    #[test]
    fn a_pipe_freed_between_the_create_and_the_check_is_claimed_on_the_next_try() {
        let mut tries = 0;
        let made = super::claim_first_instance(
            || {
                tries += 1;
                if tries == 1 { Err(denied()) } else { Ok(tries) }
            },
            || false,
        );
        assert_eq!(made.unwrap(), 2);
    }

    #[test]
    fn a_persistent_permission_problem_without_a_pipe_stays_final() {
        let mut tries = 0;
        let made: io::Result<()> = super::claim_first_instance(
            || {
                tries += 1;
                Err(denied())
            },
            || false,
        );
        assert_eq!(made.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(tries, 3);
        let other: io::Result<()> =
            super::claim_first_instance(|| Err(io::Error::from(io::ErrorKind::NotFound)), || true);
        assert_eq!(other.unwrap_err().kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn a_name_whose_only_instance_is_taken_is_a_conflict_on_the_first_try() {
        let mut tries = 0;
        let made: io::Result<()> = super::claim_first_instance(
            || {
                tries += 1;
                Err(io::Error::from(io::ErrorKind::AddrInUse))
            },
            || false,
        );
        assert_eq!(made.unwrap_err().kind(), io::ErrorKind::AddrInUse);
        assert_eq!(tries, 1);
    }
}

#[cfg(test)]
mod join_tests {
    #[test]
    fn a_thread_that_drops_its_own_handle_is_never_joined_by_itself() {
        let (send, receive) = std::sync::mpsc::channel::<std::thread::JoinHandle<()>>();
        let (done, finished) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let own = receive.recv().expect("own handle");
            let _ = done.send(super::join_unless_current(own));
        });
        let other = std::thread::spawn(|| {});
        assert!(super::join_unless_current(other));
        send.send(worker).expect("hand over");
        assert!(
            !finished
                .recv_timeout(std::time::Duration::from_secs(10))
                .expect("no self-join deadlock")
        );
    }
}

#[cfg(test)]
mod profile_tests {
    use std::sync::Weak;

    use serde_json::{Value, json};

    #[test]
    fn profile_answers_numbers_off_the_main_thread_and_changes_nothing() {
        let line = json!({"id": 7, "method": "profile"}).to_string();
        let answer = super::wire::answer_line(line.as_bytes(), &Weak::new());
        assert_eq!(answer["id"], 7);
        let result = &answer["result"];
        assert_eq!(result["enabled"], ardia_profile::ENABLED);
        for key in [
            "spans",
            "frames",
            "main_thread",
            "hangs",
            "actions",
            "trace",
        ] {
            assert!(!result[key].is_null(), "{key}");
        }
        let query = &result["spans"]["omnibox.query"];
        for field in ["count", "p50_ms", "p90_ms", "p99_ms", "max_ms"] {
            assert!(query[field].is_number(), "{field}");
        }
        for slot in ["main", "settings", "onboarding", "little"] {
            let frames = &result["frames"][slot];
            for field in ["frames", "late", "dropped"] {
                assert!(frames[field].is_u64(), "{slot}.{field}");
            }
            for metric in [
                "layout",
                "prepaint",
                "paint",
                "draw",
                "handoff",
                "frame",
                "input_to_frame",
            ] {
                assert!(frames[metric]["p99_ms"].is_number(), "{slot}.{metric}");
            }
            for kind in ["scroll", "momentum", "magnify"] {
                let input = &result["input_latency"][slot][kind];
                for field in [
                    "count",
                    "p50_ms",
                    "p99_ms",
                    "late",
                    "under_17ms",
                    "over_100ms",
                ] {
                    assert!(input[field].is_number(), "{slot}.{kind}.{field}");
                }
            }
        }
        let spec = crate::control_protocol::catalog()
            .as_array()
            .and_then(|all| all.iter().find(|m| m["name"] == "profile").cloned())
            .expect("profile is listed");
        assert_eq!(spec["mutates"], Value::Bool(false));
        let refused = json!({"id": 8, "method": "profile", "params": [1]}).to_string();
        let answer = super::wire::answer_line(refused.as_bytes(), &Weak::new());
        assert!(answer["error"].is_object());
    }
}

#[cfg(test)]
mod socket_family_tests {
    use super::wire::socket_call_field;

    #[test]
    fn each_method_area_counts_under_the_old_apps_socket_family() {
        let cases = [
            ("hello", "cli_socket_calls_core"),
            ("apply.run", "cli_socket_calls_workspace"),
            ("tabGroups.list", "cli_socket_calls_workspace"),
            ("closed.list", "cli_socket_calls_tabs"),
            ("littleArdia.open", "cli_socket_calls_windows"),
            ("search.engines", "cli_socket_calls_settings"),
            ("passwords.list", "cli_socket_calls_secrets"),
            ("autofill.cards", "cli_socket_calls_secrets"),
            ("sharedFolders.list", "cli_socket_calls_shared_folders"),
            ("airTraffic.rules", "cli_socket_calls_air_traffic"),
            ("devtools.endpoint", "cli_socket_calls_devtools"),
            ("files.arm", "cli_socket_calls_files"),
            ("unknownArea.call", "cli_socket_calls_core"),
        ];
        for (method, field) in cases {
            assert_eq!(socket_call_field(method), field, "{method}");
        }
        let old = &ardia_telemetry::schema::old_events()["usage_counts"].fields;
        for family in [
            "core",
            "workspace",
            "tabs",
            "windows",
            "profiles",
            "splits",
            "peek",
            "bookmarks",
            "history",
            "downloads",
            "settings",
            "sites",
            "extensions",
            "plugins",
            "media",
            "sync",
            "secrets",
            "pins",
            "favicons",
            "shared_folders",
            "live",
            "presets",
            "air_traffic",
            "permissions",
            "menus",
            "devtools",
            "files",
        ] {
            let field = format!("cli_socket_calls_{family}");
            assert!(old.contains(&field), "{field} is an old field");
        }
    }
}
