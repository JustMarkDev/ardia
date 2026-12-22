use std::collections::HashSet;

use ardia_state::actions::Action;
use ardia_state::commands::{Command, InLittleArdia, Scope};
use ardia_state::windows::WindowKind;
use ardia_state::{BrowserState, EntryId, TabId, WindowId};
use serde_json::{Map, Value, json};

use crate::coordinator::AppCoordinator;
use crate::ipc::{ControlError, control_window};

pub const DEVTOOLS_ENDPOINT: &str = "control.devtoolsEndpoint";
pub const DEVTOOLS_ENDPOINT_CALL: &str = "ac_cli_devtools_endpoint";
pub const DEVTOOLS_REVOKE_CALL: &str = "ac_cli_token_revoke";
pub const SERVER_OFF: &str = "The DevTools token connection isn't running.";
pub const UNREADABLE: &str = "Ardia couldn't read the DevTools token.";
pub const STALE: &str = "The DevTools token connection restarted while Ardia read it; ask again.";
pub const LEFT: &str = "The connection closed before the token was ready.";
#[cfg(not(windows))]
const MAX_TOKEN_FILE: u64 = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Run,
    ChangesEngine,
    LeftOutSetting,
    Control,
    NeedsArgument,
    NeedsPerson,
}

impl Decision {
    fn refusal(self) -> &'static str {
        match self {
            Decision::Run => "",
            Decision::ChangesEngine => "changes which engine shows a page",
            Decision::LeftOutSetting => "changes a setting config files can't set",
            Decision::Control => "touches control itself",
            Decision::NeedsArgument => "needs an argument the socket doesn't pass",
            Decision::NeedsPerson => "needs the person to finish it",
        }
    }
}

const AUTOMATION: &[(&str, Decision)] = &[
    ("newTab", Decision::Run),
    ("newWindow", Decision::Run),
    ("newIncognitoWindow", Decision::Run),
    ("newLittleArdia", Decision::Run),
    ("toggleOpenLinksInLittleArdia", Decision::Run),
    ("searchWithLittleArdia", Decision::NeedsPerson),
    ("reopenClosedTab", Decision::Run),
    ("reopenClosedWindow", Decision::Run),
    ("restoreClosed", Decision::NeedsArgument),
    ("clearRecentlyClosed", Decision::Run),
    ("focusCommandBar", Decision::Run),
    ("closeTab", Decision::Run),
    ("closeAllTabs", Decision::Run),
    ("closeDuplicateTabs", Decision::Run),
    ("print", Decision::NeedsPerson),
    ("copyUrl", Decision::Run),
    ("copyUrlAsMarkdown", Decision::Run),
    ("findInPage", Decision::Run),
    ("findNext", Decision::Run),
    ("findPrevious", Decision::Run),
    ("hideElement", Decision::NeedsPerson),
    ("showHiddenElements", Decision::Run),
    ("setAppearance", Decision::Run),
    ("reload", Decision::Run),
    ("forceReload", Decision::Run),
    ("toggleTabLayout", Decision::Run),
    ("setTabLayout", Decision::Run),
    ("toggleSidebar", Decision::Run),
    ("toggleSidebarSide", Decision::Run),
    ("toggleCompactToolbar", Decision::Run),
    ("togglePinnedFold", Decision::Run),
    ("openSplitPane", Decision::Run),
    ("openSplitPaneBelow", Decision::Run),
    ("useSelectionForFind", Decision::Run),
    ("findAndReplace", Decision::Run),
    ("jumpToSelection", Decision::Run),
    ("focusNextPane", Decision::Run),
    ("focusPreviousPane", Decision::Run),
    ("moveSplitPaneLeft", Decision::Run),
    ("moveSplitPaneRight", Decision::Run),
    ("moveSplitPaneUp", Decision::Run),
    ("moveSplitPaneDown", Decision::Run),
    ("toggleFullUrl", Decision::Run),
    ("toggleJavaScriptFromAppleEvents", Decision::LeftOutSetting),
    ("toggleAddressBar", Decision::Run),
    ("toggleMinimalism", Decision::Run),
    ("cast", Decision::NeedsPerson),
    ("zoomReset", Decision::Run),
    ("zoomIn", Decision::Run),
    ("zoomOut", Decision::Run),
    ("devTools", Decision::Run),
    ("toggleDevTools", Decision::Run),
    ("javaScriptConsole", Decision::Run),
    ("inspectElements", Decision::Run),
    ("viewSource", Decision::Run),
    ("back", Decision::Run),
    ("forward", Decision::Run),
    ("nextTab", Decision::Run),
    ("previousTab", Decision::Run),
    ("selectTab", Decision::Run),
    ("selectLastTab", Decision::Run),
    ("togglePin", Decision::Run),
    ("togglePinnedRow", Decision::Run),
    ("duplicateTab", Decision::Run),
    ("moveTabToProfile", Decision::NeedsArgument),
    ("moveTabToWindow", Decision::NeedsArgument),
    ("bookmarkPage", Decision::Run),
    ("addBookmarkToFolder", Decision::NeedsArgument),
    ("openBookmark", Decision::NeedsArgument),
    ("addFolderToSidebar", Decision::NeedsArgument),
    ("restoreArcFolders", Decision::NeedsArgument),
    ("toggleMute", Decision::Run),
    ("togglePageEngine", Decision::ChangesEngine),
    ("toggleReader", Decision::Run),
    ("toggleAdaptiveDarkMode", Decision::Run),
    ("toggleAdaptiveDarkModeForSite", Decision::Run),
    ("downloads", Decision::Run),
    ("mergeAllWindows", Decision::Run),
    ("switchProfile", Decision::NeedsArgument),
    ("nextProfile", Decision::Run),
    ("previousProfile", Decision::Run),
    ("newProfile", Decision::NeedsPerson),
    ("openSettings", Decision::Run),
    ("importBrowserData", Decision::NeedsPerson),
    ("showHistory", Decision::Run),
    ("clearBrowsingData", Decision::NeedsPerson),
    ("manageBookmarks", Decision::Run),
    ("exportBookmarks", Decision::NeedsPerson),
    ("bookmarkAllTabs", Decision::NeedsPerson),
    ("setBookmarksBar", Decision::Run),
    ("toggleBookmarksBar", Decision::Run),
    ("newTabInGroup", Decision::Run),
    ("newGroupWithTabs", Decision::Run),
    ("cleanUpTabs", Decision::Run),
    ("tidyPins", Decision::Run),
    ("sortTabs", Decision::Run),
    ("searchTabs", Decision::Run),
    ("renameTab", Decision::NeedsPerson),
    ("changeTabIcon", Decision::NeedsPerson),
    ("returnToPinnedUrl", Decision::Run),
    ("tabSwitcher", Decision::NeedsPerson),
    ("share", Decision::NeedsPerson),
    ("reportProblem", Decision::NeedsPerson),
    ("keyboardShortcuts", Decision::Run),
    ("copyDiagnostics", Decision::Run),
    ("copyLastFreeze", Decision::Run),
    ("toolTour", Decision::NeedsPerson),
    ("videoTour", Decision::Run),
    ("releaseNotes", Decision::Run),
    ("showOnboarding", Decision::NeedsPerson),
    ("taskManager", Decision::Run),
    ("openExtension", Decision::NeedsArgument),
    ("addExtension", Decision::Run),
    ("manageExtensions", Decision::Run),
    ("pinExtensions", Decision::NeedsPerson),
    ("autofill", Decision::NeedsPerson),
    ("openFile", Decision::NeedsPerson),
    ("savePage", Decision::NeedsPerson),
    ("installPageAsApp", Decision::NeedsPerson),
    ("openInApp", Decision::NeedsPerson),
    ("emailPageLocation", Decision::NeedsPerson),
    ("printWithSystemDialog", Decision::NeedsPerson),
    ("stop", Decision::Run),
    ("caretBrowsing", Decision::NeedsPerson),
    ("moveTabDown", Decision::Run),
    ("moveTabUp", Decision::Run),
    ("closeTabGroup", Decision::Run),
    ("openProfileMenu", Decision::NeedsPerson),
];

const TAB_COMMANDS: &[&str] = &[
    "closeTab",
    "togglePin",
    "moveTabUp",
    "moveTabDown",
    "duplicateTab",
    "bookmarkPage",
];

pub fn catalog_command(id: &str) -> Option<Command> {
    Command::from_key(id).filter(|_| !id.starts_with("std:"))
}

pub fn decision(command: Command) -> Decision {
    let id = command.id();
    let listed = AUTOMATION
        .iter()
        .find(|(name, _)| *name == id)
        .map_or(Decision::Control, |(_, decision)| *decision);
    let spec = command.spec();
    let setting = spec.toggles.or(spec.chooses);
    let left_out = setting.is_some_and(|key| {
        !ardia_state::settings::Settings::info(key).is_some_and(|info| info.config_file)
    });
    if left_out && listed == Decision::Run {
        return Decision::LeftOutSetting;
    }
    listed
}

pub(crate) fn eligible_kind(state: &BrowserState, window: &str) -> Option<&'static str> {
    let w = state.window(window)?;
    if w.profile_id.is_incognito() {
        return None;
    }
    match w.kind {
        WindowKind::Main => Some("normal"),
        WindowKind::LittleArdia => Some("little"),
        _ => None,
    }
}

pub(crate) fn eligible_tab(state: &BrowserState, tab: &str) -> bool {
    state.tab(tab).is_some_and(|t| {
        !t.is_incognito() && !t.live.peek && eligible_kind(state, t.window_id.as_str()).is_some()
    })
}

pub(crate) fn last_focused_eligible(state: &BrowserState) -> Option<WindowId> {
    state
        .focus_order
        .iter()
        .chain(state.window_order.iter())
        .find(|id| eligible_kind(state, id.as_str()).is_some())
        .cloned()
}

pub fn params_problem(method: &str, params: &Value, takes: &[&str]) -> Option<ControlError> {
    let fields = params.as_object()?;
    let unknown = fields.keys().find(|key| !takes.contains(&key.as_str()))?;
    let listed = if takes.is_empty() {
        String::new()
    } else {
        format!(" (it takes {})", takes.join(", "))
    };
    Some(ControlError::new(
        "bad_request",
        format!("{method}: This method takes no {unknown}{listed}."),
    ))
}

fn optional_text<'a>(
    method: &str,
    params: &'a Value,
    key: &str,
) -> Result<Option<&'a str>, ControlError> {
    match params.get(key) {
        None => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        Some(_) => Err(ControlError::new(
            "bad_request",
            format!("{method}: {key} must be a string."),
        )),
    }
}

pub fn runnable_command(command_id: &str) -> Result<Command, ControlError> {
    if let Some(problem) = ardia_state::commands::refusal_of(command_id) {
        return Err(ControlError::new("refused", format!("{problem}.")));
    }
    let command = catalog_command(command_id).ok_or_else(|| {
        ControlError::new(
            "unknown_command",
            format!("There's no command {command_id}."),
        )
    })?;
    let verdict = decision(command);
    if verdict != Decision::Run {
        return Err(ControlError::new(
            "refused",
            format!(
                "{command_id} {}, so the ardia command can't run it.",
                verdict.refusal()
            ),
        ));
    }
    Ok(command)
}

pub fn shared_link_change(command_id: &str) -> Option<&'static str> {
    match command_id {
        "back" => Some("going back"),
        "forward" => Some("going forward"),
        _ => None,
    }
}

pub fn private_in_front(state: &BrowserState) -> bool {
    crate::menu_bridge::focused_window(state)
        .and_then(|window| state.window(window.as_str()))
        .is_some_and(|w| w.kind == WindowKind::Incognito || w.profile_id.is_incognito())
}

pub fn plugin_run_target(params: &Value) -> Option<&str> {
    params
        .get("command")
        .and_then(Value::as_str)
        .filter(|command| !command.is_empty() && catalog_command(command).is_none())
}

#[derive(Debug, PartialEq)]
pub struct RunPlan {
    pub command: Command,
    pub arg: Option<String>,
    pub window: Option<WindowId>,
    pub tab: Option<TabId>,
}

pub fn plan_run(state: &BrowserState, params: &Value) -> Result<RunPlan, ControlError> {
    if let Some(problem) = params_problem("run", params, &["command", "arg", "window", "tab"]) {
        return Err(problem);
    }
    let command_id = match params.get("command") {
        Some(Value::String(text)) if !text.is_empty() => text.as_str(),
        _ => {
            return Err(ControlError::new("bad_request", "run needs a command id."));
        }
    };
    let command = runnable_command(command_id)?;
    let variants: Vec<&str> = command.spec().variants.iter().map(|v| v.arg).collect();
    let arg = match params.get("arg") {
        None | Some(Value::Null) => None,
        Some(Value::String(arg)) if variants.contains(&arg.as_str()) => Some(arg.clone()),
        Some(_) if variants.is_empty() => {
            return Err(ControlError::new(
                "bad_request",
                format!("{command_id} takes no argument."),
            ));
        }
        Some(_) => {
            return Err(ControlError::new(
                "bad_request",
                format!("{command_id} takes one of: {}.", variants.join(", ")),
            ));
        }
    };
    let window = params.get("window").filter(|v| !v.is_null());
    if let Some(tab) = params.get("tab").filter(|v| !v.is_null()) {
        let shown = tab.as_str().map_or_else(|| tab.to_string(), str::to_owned);
        let Some(tab) = tab.as_str().filter(|id| eligible_tab(state, id)) else {
            return Err(ControlError::new(
                "no_window",
                format!("There's no tab {shown} the ardia command can use."),
            ));
        };
        if command.spec().scope != Scope::Page && !TAB_COMMANDS.contains(&command_id) {
            return Err(ControlError::new(
                "bad_request",
                format!("{command_id} doesn't act on a tab, so it takes no tab."),
            ));
        }
        let window_id = state
            .tab(tab)
            .map(|t| t.window_id.clone())
            .expect("an eligible tab has a window");
        if eligible_kind(state, window_id.as_str()) == Some("little")
            && command_id != "closeTab"
            && command.spec().little_ardia != InLittleArdia::Page
        {
            return Err(ControlError::new(
                "bad_request",
                format!("{command_id} doesn't work on a Little Ardia tab."),
            ));
        }
        if let Some(window) = window
            && window.as_str() != Some(window_id.as_str())
        {
            let shown = window
                .as_str()
                .map_or_else(|| window.to_string(), str::to_owned);
            return Err(ControlError::new(
                "no_window",
                format!("Tab {tab} isn't in window {shown}."),
            ));
        }
        return Ok(RunPlan {
            command,
            arg,
            window: Some(window_id),
            tab: Some(TabId::new(tab)),
        });
    }
    if let Some(window) = window {
        let shown = window
            .as_str()
            .map_or_else(|| window.to_string(), str::to_owned);
        let Some(id) = window
            .as_str()
            .filter(|id| eligible_kind(state, id).is_some())
        else {
            return Err(ControlError::new(
                "no_window",
                format!("There's no window {shown} the ardia command can use."),
            ));
        };
        return Ok(RunPlan {
            command,
            arg,
            window: Some(WindowId::new(id)),
            tab: None,
        });
    }
    if let Some(window) = last_focused_eligible(state) {
        return Ok(RunPlan {
            command,
            arg,
            window: Some(window),
            tab: None,
        });
    }
    if state.window_order.is_empty() {
        return Ok(RunPlan {
            command,
            arg,
            window: None,
            tab: None,
        });
    }
    Err(ControlError::new(
        "no_window",
        "No window the ardia command can use is open.",
    ))
}

pub(crate) fn shown_page(tab: &ardia_state::tabs::Tab) -> (String, String) {
    if tab.url.starts_with("ardia://") {
        let url = tab
            .url
            .split(['?', '#'])
            .next()
            .unwrap_or_default()
            .to_owned();
        return (url, tab.display_title());
    }
    let title = tab
        .custom_title
        .clone()
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| tab.title.clone());
    (tab.url.clone(), title)
}

pub fn automation_windows(state: &BrowserState) -> Value {
    let focused = crate::menu_bridge::focused_window(state);
    let rows: Vec<Value> = state
        .window_order
        .iter()
        .filter_map(|id| {
            let kind = eligible_kind(state, id.as_str())?;
            let w = state.window(id.as_str())?;
            let active = w.active_tab().cloned();
            let tabs: Vec<Value> = w
                .tab_ids
                .iter()
                .filter(|tab| {
                    state
                        .tab(tab.as_str())
                        .is_some_and(|t| t.window_id == w.id)
                        && eligible_tab(state, tab.as_str())
                })
                .filter_map(|tab| state.tab(tab.as_str()))
                .map(|t| {
                    let (url, title) = shown_page(t);
                    json!({
                        "id": t.id.as_str(),
                        "url": url,
                        "title": title,
                        "profile": t.profile_id.as_str(),
                        "active": active.as_ref() == Some(&t.id),
                        "pinned": t.is_pinned(),
                        "group": state.group_of(t.id.as_str()).map(|g| g.id.as_str().to_owned()),
                    })
                })
                .collect();
            Some(json!({
                "id": w.id.as_str(),
                "kind": kind,
                "focused": focused.as_ref() == Some(&w.id),
                "profile": w.profile_id.as_str(),
                "profileName": state.profile(w.profile_id.as_str()).map(|p| p.name.clone()).unwrap_or_default(),
                "tabs": tabs,
            }))
        })
        .collect();
    Value::Array(rows)
}

fn closed_ids(state: &BrowserState) -> impl Iterator<Item = &EntryId> {
    state
        .closed
        .tabs
        .iter()
        .filter(|c| !c.tab.profile_id.is_incognito())
        .map(|c| &c.id)
        .chain(state.closed.windows.iter().map(|c| &c.id))
        .chain(state.closed.groups.iter().map(|c| &c.id))
}

impl AppCoordinator {
    pub(crate) fn control_windows(&self, params: &Value) -> Result<Value, ControlError> {
        if let Some(problem) = params_problem("windows", params, &[]) {
            return Err(problem);
        }
        Ok(automation_windows(&self.store().snapshot()))
    }

    pub(crate) fn control_run(
        &self,
        connection: u64,
        params: &Value,
    ) -> Result<Value, ControlError> {
        if self.config.background {
            return Err(ControlError::new(
                "refused",
                "run isn't available in background instances; use the dedicated methods (apply, tabs.*, windows.*, closed.restore, …).",
            ));
        }
        if let Some(ran) = self.control_run_plugin(connection, params)? {
            return Ok(ran);
        }
        let state = self.store().snapshot();
        let plan = plan_run(&state, params)?;
        crate::control_tabs::shared_run_refusal(
            self,
            &state,
            plan.command.id(),
            plan.window.as_ref(),
            plan.tab.as_ref(),
        )?;
        self.with_program_control(|book| book.begin_run(connection));
        let ran = self.run_command_at(
            plan.command.id(),
            plan.arg.as_deref(),
            plan.window,
            plan.tab,
        );
        self.with_program_control(|book| book.end_run());
        match ran {
            Ok(_) => Ok(json!({ "ok": true })),
            Err(problem) => Err(ControlError::new("refused", problem)),
        }
    }

    fn control_run_plugin(
        &self,
        connection: u64,
        params: &Value,
    ) -> Result<Option<Value>, ControlError> {
        let Some(target) = plugin_run_target(params) else {
            return Ok(None);
        };
        let Some(manager) = self.plugins_v3() else {
            return Ok(None);
        };
        let found = match manager.resolve_declared(target) {
            crate::plugins::v3::commands::Resolved::Unknown => return Ok(None),
            crate::plugins::v3::commands::Resolved::Ambiguous(choices) => {
                return Err(ControlError::new(
                    "bad_request",
                    format!(
                        "More than one plugin has the command {target}; run one of {}.",
                        choices.join(", ")
                    ),
                ));
            }
            crate::plugins::v3::commands::Resolved::Found(found) => found,
        };
        if let Some(problem) = params_problem("run", params, &["command"]) {
            return Err(ControlError::new(
                problem.code,
                format!("{} A plugin command takes only command.", problem.message),
            ));
        }
        if manager.commands_paused() {
            return Err(ControlError::new(
                "refused",
                crate::plugins::v3::safe_mode::SAFE_MODE_ON,
            ));
        }
        let Some(ctx) = manager.running(&found.plugin) else {
            return Ok(None);
        };
        if private_in_front(&self.store().snapshot()) && !ctx.effective.private_windows {
            return Err(ControlError::new(
                "refused",
                format!(
                    "a private window is in front, and {} isn't allowed in private windows",
                    found.plugin
                ),
            ));
        }
        self.with_program_control(|book| book.begin_run(connection));
        let ran = manager.run_declared(&ctx, &found);
        self.with_program_control(|book| book.end_run());
        match ran {
            Ok(()) => Ok(Some(json!({ "ok": true, "plugin": found.plugin }))),
            Err(problem) => Err(ControlError::new("refused", problem)),
        }
    }

    pub(crate) fn control_closed_restore(&self, params: &Value) -> Result<Value, ControlError> {
        if let Some(problem) = params_problem("closed.restore", params, &["id", "window"]) {
            return Err(problem);
        }
        let id = match params.get("id") {
            None => {
                return Err(ControlError::new(
                    "bad_request",
                    "closed.restore: Id is required.",
                ));
            }
            Some(Value::String(id)) => id.clone(),
            Some(_) => {
                return Err(ControlError::new(
                    "bad_request",
                    "closed.restore: id must be a string.",
                ));
            }
        };
        let window = optional_text("closed.restore", params, "window")?;
        let before = self.store().snapshot();
        let Some(entry) = closed_ids(&before)
            .find(|entry| entry.as_str() == id)
            .cloned()
        else {
            return Err(ControlError::new(
                "no_window",
                format!("There's no closed tab, window or group {id}."),
            ));
        };
        let window = match window {
            Some(window) if eligible_kind(&before, window) == Some("normal") => {
                Some(WindowId::new(window))
            }
            Some(window) => {
                return Err(ControlError::new(
                    "no_window",
                    format!("There's no window {window} the ardia command can use."),
                ));
            }
            None => None,
        };
        let had: HashSet<&TabId> = before.tabs.keys().collect();
        let restored = self.dispatch_action(Action::RestoreClosed {
            id: entry.clone(),
            window: window.or_else(|| control_window(&before)),
        });
        let after = self.store().snapshot();
        let opened: Vec<&str> = after
            .tabs
            .keys()
            .filter(|tab| !had.contains(tab) && eligible_tab(&after, tab.as_str()))
            .map(TabId::as_str)
            .collect();
        let still_listed = closed_ids(&after).any(|e| e == &entry);
        if restored.is_err() || (opened.is_empty() && still_listed) {
            return Err(ControlError::new(
                "failed",
                format!("Ardia didn't do that: {id} wasn't restored."),
            ));
        }
        Ok(json!({ "tabs": opened }))
    }
}

pub fn endpoint_from_engine(
    reply: &Value,
    expected_grant: Option<&str>,
) -> Result<Value, &'static str> {
    let port = whole(reply.get("port")).filter(|p| (1..=65535).contains(p));
    let generation = whole(reply.get("generation")).filter(|g| *g > 0);
    let (Some(port), Some(generation)) = (port, generation) else {
        return Err(SERVER_OFF);
    };
    if let Some(expected) = expected_grant
        && reply.get("grant").and_then(Value::as_str) != Some(expected)
    {
        return Err(UNREADABLE);
    }
    let token = reply
        .get("token")
        .and_then(Value::as_str)
        .filter(|t| is_token(t))
        .ok_or(UNREADABLE)?;
    Ok(json!({ "port": port, "generation": generation, "token": token }))
}

pub fn endpoint_args(scope: &crate::control_doorbell::TokenScope) -> Value {
    match scope {
        crate::control_doorbell::TokenScope::Server => json!({}),
        crate::control_doorbell::TokenScope::Grant { id, until } => {
            json!({ "grant": id, "until": until })
        }
    }
}

pub fn endpoint_from_status(status: &Value, pid: u32) -> Result<Value, &'static str> {
    let port = whole(status.get("port")).filter(|p| (1..=65535).contains(p));
    let generation = whole(status.get("generation")).filter(|g| *g > 0);
    let on = status.get("state").and_then(Value::as_str) == Some("on");
    let (true, Some(port), Some(generation)) = (on, port, generation) else {
        return Err(SERVER_OFF);
    };
    let file = status
        .get("file")
        .and_then(Value::as_str)
        .filter(|path| path.starts_with('/'))
        .and_then(own_file)
        .ok_or(UNREADABLE)?;
    if whole(file.get("port")) != Some(port)
        || whole(file.get("generation")) != Some(generation)
        || whole(file.get("pid")) != Some(i64::from(pid))
    {
        return Err(STALE);
    }
    let token = file
        .get("token")
        .and_then(Value::as_str)
        .filter(|t| is_token(t))
        .ok_or(UNREADABLE)?;
    Ok(json!({ "port": port, "generation": generation, "token": token }))
}

fn whole(value: Option<&Value>) -> Option<i64> {
    let number = value?.as_f64()?;
    (number.is_finite() && number == number.trunc() && number.abs() < 1e15).then_some(number as i64)
}

pub fn is_token(text: &str) -> bool {
    (16..=256).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[cfg(unix)]
fn own_file(path: &str) -> Option<Map<String, Value>> {
    use std::io::Read;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    let me = unsafe { libc::getuid() };
    if !meta.is_file()
        || meta.uid() != me
        || meta.mode() & 0o077 != 0
        || meta.len() == 0
        || meta.len() > MAX_TOKEN_FILE
    {
        return None;
    }
    let mut bytes = zeroize::Zeroizing::new(Vec::new());
    file.take(MAX_TOKEN_FILE + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_TOKEN_FILE {
        return None;
    }
    serde_json::from_slice::<Value>(&bytes)
        .ok()?
        .as_object()
        .cloned()
}

#[cfg(not(unix))]
fn own_file(_: &str) -> Option<Map<String, Value>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_back_and_forward_meet_the_shared_folder_guard_and_eval_command_meets_the_run_policy() {
        assert_eq!(shared_link_change("back"), Some("going back"));
        assert_eq!(shared_link_change("forward"), Some("going forward"));
        assert_eq!(shared_link_change("reload"), None);
        assert!(runnable_command("reload").is_ok());
        assert_eq!(
            runnable_command("toggleJavaScriptFromAppleEvents")
                .expect_err("refused")
                .code,
            "refused"
        );
        assert_eq!(
            runnable_command("std:quit").expect_err("unknown").code,
            "unknown_command"
        );
    }

    #[test]
    fn the_policy_matches_the_old_apps_table() {
        let run = |id: &str| decision(catalog_command(id).expect(id));
        assert_eq!(run("reload"), Decision::Run);
        assert_eq!(run("print"), Decision::NeedsPerson);
        assert_eq!(run("togglePageEngine"), Decision::ChangesEngine);
        assert_eq!(
            run("toggleJavaScriptFromAppleEvents"),
            Decision::LeftOutSetting
        );
        assert!(catalog_command("std:quit:").is_none());
        assert!(catalog_command("teleport").is_none());
    }

    #[test]
    fn devtools_endpoints_are_checked_like_the_old_app() {
        let token = "a".repeat(32);
        assert_eq!(
            endpoint_from_engine(
                &json!({ "port": 9222, "generation": 3, "token": token }),
                None
            ),
            Ok(json!({ "port": 9222, "generation": 3, "token": token }))
        );
        assert_eq!(
            endpoint_from_engine(
                &json!({ "port": 9222, "generation": 3, "token": token, "grant": "c7" }),
                Some("c7")
            ),
            Ok(json!({ "port": 9222, "generation": 3, "token": token }))
        );
        assert_eq!(
            endpoint_from_engine(
                &json!({ "port": 9222, "generation": 3, "token": token }),
                Some("c7")
            ),
            Err(UNREADABLE)
        );
        assert_eq!(
            endpoint_from_engine(&json!({ "port": 0, "generation": 3, "token": token }), None),
            Err(SERVER_OFF)
        );
        assert_eq!(
            endpoint_from_engine(
                &json!({ "port": 9222, "generation": 3, "token": "short" }),
                None
            ),
            Err(UNREADABLE)
        );
        assert_eq!(
            endpoint_from_status(&json!({ "state": "off" }), 1),
            Err(SERVER_OFF)
        );
        assert!(!is_token(&"a/b".repeat(10)));
    }
}
