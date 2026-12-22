use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use ardia_state::actions::Action;
use ardia_state::model::{PageKind, TabPin};
use ardia_state::{BrowserState, TabId, WindowId};
use serde_json::{Map, Value, json};

use crate::control_methods::{eligible_kind, eligible_tab, last_focused_eligible, shown_page};
use crate::control_scope::PerScope;
use crate::control_workspace::window_active;
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;

pub const HOLD_DEFAULT_S: u64 = 120;
pub const HOLD_MAX_S: u64 = 300;
pub const HOLD_MAX_TABS: usize = 32;
const HOLD_MAX_SESSIONS: usize = 4;
const CONSOLE_DELTA_MAX: i64 = 200;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ty {
    Text,
    Session,
    Bool,
    Int(i64, i64),
    Ids(usize),
}

pub struct Param {
    pub name: &'static str,
    pub ty: Ty,
}

const fn param(name: &'static str, ty: Ty) -> Param {
    Param { name, ty }
}

fn type_words(ty: Ty) -> &'static str {
    match ty {
        Ty::Text | Ty::Session => "a string",
        Ty::Bool => "a boolean",
        Ty::Int(..) => "a whole number",
        Ty::Ids(_) => "a list",
    }
}

fn is_session(text: &str) -> bool {
    (1..=64).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn whole(value: &Value) -> Option<i64> {
    let number = value.as_f64()?;
    (number.is_finite() && number.fract() == 0.0 && number.abs() <= 9_007_199_254_740_991.0)
        .then_some(number as i64)
}

fn value_problem(ty: Ty, value: &Value, path: &str) -> Option<String> {
    let wrong = || Some(format!("{path} must be {}.", type_words(ty)));
    match ty {
        Ty::Text => (!value.is_string()).then(&wrong).flatten(),
        Ty::Session => match value.as_str() {
            None => wrong(),
            Some(text) if !is_session(text) => Some(format!("{path} doesn't have the right form.")),
            Some(_) => None,
        },
        Ty::Bool => (!value.is_boolean()).then(&wrong).flatten(),
        Ty::Int(min, max) => match whole(value) {
            None if value.is_number() && value.as_f64().is_some_and(|n| !n.is_finite()) => {
                Some(format!("{path} must be a finite number."))
            }
            None => wrong(),
            Some(n) if n < min => Some(format!("{path} must be at least {min}.")),
            Some(n) if n > max => Some(format!("{path} must be at most {max}.")),
            Some(_) => None,
        },
        Ty::Ids(max) => {
            let Some(items) = value.as_array() else {
                return wrong();
            };
            if items.is_empty() {
                return Some(format!("{path} needs at least 1 item."));
            }
            if items.len() > max {
                return Some(format!("{path} takes at most {max} items."));
            }
            items
                .iter()
                .position(|item| !item.is_string())
                .map(|at| format!("{path}[{at}] must be a string."))
        }
    }
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

pub fn schema_problem(
    method: &str,
    params: &Value,
    takes: &[Param],
    required: &[&str],
) -> Option<ControlError> {
    let empty = Map::new();
    let fields = params.as_object().unwrap_or(&empty);
    let problem = required
        .iter()
        .find(|key| fields.get(**key).is_none())
        .map(|key| format!("{} is required.", capitalized(key)))
        .or_else(|| {
            fields
                .iter()
                .find_map(|(key, value)| match takes.iter().find(|p| p.name == key) {
                    Some(p) => value_problem(p.ty, value, key),
                    None => {
                        let names: Vec<&str> = takes.iter().map(|p| p.name).collect();
                        let listed = if names.is_empty() {
                            String::new()
                        } else {
                            format!(" (it takes {})", names.join(", "))
                        };
                        Some(format!("This method takes no {key}{listed}."))
                    }
                })
        })?;
    Some(ControlError::new(
        "bad_request",
        format!("{method}: {problem}"),
    ))
}

struct Lease {
    tabs: Vec<TabId>,
    until: Option<Instant>,
    connection: Option<u64>,
    live: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HeldTab {
    pub tab: TabId,
    pub until: Option<Instant>,
    pub live: bool,
}

#[derive(Default)]
struct Holds {
    leases: HashMap<String, Lease>,
}

static HOLDS: PerScope<Holds> = PerScope::new();

#[cfg(test)]
pub(crate) static HOLD_TESTS: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

fn tethered(connection: u64, session: &str) -> String {
    format!("{connection}\u{0}{session}")
}

fn with_holds<R>(run: impl FnOnce(&mut Holds) -> R) -> R {
    HOLDS.with(|holds| {
        let now = Instant::now();
        holds
            .leases
            .retain(|_, lease| lease.until.is_none_or(|until| until > now));
        run(holds)
    })
}

pub fn held_by_cli(tab: &TabId) -> bool {
    with_holds(|holds| holds.leases.values().any(|lease| lease.tabs.contains(tab)))
}

pub fn holds_left() -> Vec<HeldTab> {
    with_holds(|holds| {
        let mut left: Vec<HeldTab> = Vec::new();
        for lease in holds.leases.values() {
            for tab in &lease.tabs {
                match left.iter_mut().find(|held| &held.tab == tab) {
                    Some(held) => {
                        held.until = match (held.until, lease.until) {
                            (Some(a), Some(b)) => Some(a.max(b)),
                            _ => None,
                        };
                        held.live |= lease.live;
                    }
                    None => left.push(HeldTab {
                        tab: tab.clone(),
                        until: lease.until,
                        live: lease.live,
                    }),
                }
            }
        }
        left
    })
}

pub fn release_holds_of(connection: u64) -> usize {
    with_holds(|holds| {
        let mut released: HashSet<TabId> = HashSet::new();
        holds.leases.retain(|_, lease| {
            if lease.connection == Some(connection) {
                released.extend(lease.tabs.iter().cloned());
                false
            } else {
                true
            }
        });
        ardia_telemetry::counts::add("cli_holds_released_on_disconnect", released.len() as u64);
        released.len()
    })
}

pub fn release_all_holds() {
    with_holds(|holds| holds.leases.clear());
}

pub fn release_program_holds(connections: &[u64], timed: bool) {
    with_holds(|holds| {
        holds.leases.retain(|_, lease| match lease.connection {
            Some(connection) => !connections.contains(&connection),
            None => !timed,
        });
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct HoldsStarted {
    held: usize,
    live: usize,
}

#[cfg(test)]
pub(crate) fn hold_tabs_for_tests(session: &str, tabs: Vec<TabId>) {
    hold(session, tabs, 120, None, false).expect("held");
}

fn hold(
    session: &str,
    tabs: Vec<TabId>,
    seconds: u64,
    connection: Option<u64>,
    live: bool,
) -> Result<HoldsStarted, String> {
    with_holds(|holds| {
        let key = match connection {
            Some(connection) => tethered(connection, session),
            None => session.to_owned(),
        };
        if !holds.leases.contains_key(&key) && holds.leases.len() >= HOLD_MAX_SESSIONS {
            return Err(format!(
                "At most {HOLD_MAX_SESSIONS} sessions can hold tabs at once."
            ));
        }
        let (before, was_live) = holds
            .leases
            .remove(&key)
            .map_or((Vec::new(), false), |lease| (lease.tabs, lease.live));
        let tabs: Vec<TabId> = tabs.into_iter().take(HOLD_MAX_TABS).collect();
        let started = HoldsStarted {
            held: tabs.iter().filter(|t| !before.contains(t)).count(),
            live: if live {
                tabs.iter()
                    .filter(|t| !(was_live && before.contains(t)))
                    .count()
            } else {
                0
            },
        };
        if !tabs.is_empty() {
            let until = connection
                .is_none()
                .then(|| Instant::now() + Duration::from_secs(seconds.clamp(1, HOLD_MAX_S)));
            holds.leases.insert(
                key,
                Lease {
                    tabs,
                    until,
                    connection,
                    live,
                },
            );
        }
        Ok(started)
    })
}

fn release(session: &str, connection: u64) -> Vec<String> {
    with_holds(|holds| {
        let mut keys = vec![session.to_owned()];
        if connection > 0 {
            keys.push(tethered(connection, session));
        }
        let mut tabs: Vec<String> = Vec::new();
        for key in keys {
            if let Some(lease) = holds.leases.remove(&key) {
                for tab in lease.tabs {
                    if !tabs.contains(&tab.to_string()) {
                        tabs.push(tab.to_string());
                    }
                }
            }
        }
        tabs
    })
}

fn page_kind(kind: &PageKind) -> &'static str {
    match kind {
        PageKind::Idle => "idle",
        PageKind::Asleep => "asleep",
        PageKind::Frozen { .. } => "frozen",
        PageKind::Loaded => "loaded",
        PageKind::Adopted => "adopted",
    }
}

fn whole_number(value: f64) -> Value {
    if value.is_finite() && value.fract() == 0.0 && value.abs() < 9_007_199_254_740_992.0 {
        json!(value as i64)
    } else {
        json!(value)
    }
}

pub fn tab_row(state: &BrowserState, id: &str) -> Value {
    let Some(t) = state.tab(id) else {
        return Value::Null;
    };
    let (url, title) = shown_page(t);
    json!({
        "id": id,
        "window": t.window_id.as_str(),
        "profile": t.profile_id.as_str(),
        "container": t.container_id.as_ref().map(|c| c.as_str()),
        "url": url,
        "title": title,
        "customTitle": t.custom_title,
        "customIcon": t.custom_icon,
        "pinned": t.pin.as_ref().map(|p| if p.is_row() { "row" } else { "tile" }),
        "tileFolder": t.pin.as_ref().and_then(TabPin::folder).map(|f| f.id.clone()),
        "pinnedUrl": t.pinned_url,
        "group": state.group_of(id).map(|g| g.id.to_string()),
        "split": state.split_of(id).map(|s| s.id.to_string()),
        "active": window_active(state, t.window_id.as_str()).as_ref().map(TabId::as_str) == Some(id),
        "muted": t.muted,
        "zoom": whole_number(t.zoom),
        "page": page_kind(&t.page.kind),
        "loading": t.live.loading,
        "playingAudio": t.live.audible,
        "canGoBack": t.live.can_go_back,
        "canGoForward": t.live.can_go_forward,
        "opener": t.opener_id.as_ref().map(TabId::as_str),
        "createdAt": t.created_at,
        "lastActiveAt": t.last_active_at,
        "challenge": crate::control_ops::challenge::seen_row(id),
    })
}

fn tab_of(state: &BrowserState, id: Option<&Value>) -> Result<TabId, ControlError> {
    match id.and_then(Value::as_str) {
        Some(id) if eligible_tab(state, id) => Ok(TabId::new(id)),
        _ => Err(ControlError::new(
            "no_window",
            format!(
                "There's no tab {} the ardia command can use.",
                id.and_then(Value::as_str).unwrap_or("undefined")
            ),
        )),
    }
}

fn window_of(state: &BrowserState, id: &str, kinds: &[&str]) -> Result<WindowId, ControlError> {
    match eligible_kind(state, id) {
        Some(kind) if kinds.contains(&kind) => Ok(WindowId::new(id)),
        _ => Err(ControlError::new(
            "no_window",
            format!("There's no window {id} the ardia command can use."),
        )),
    }
}

fn window_or_focused(state: &BrowserState, id: Option<&str>) -> Result<WindowId, ControlError> {
    if let Some(id) = id {
        return window_of(state, id, &["normal"]);
    }
    let normal = |w: &WindowId| eligible_kind(state, w.as_str()) == Some("normal");
    last_focused_eligible(state)
        .filter(normal)
        .or_else(|| state.window_order.iter().find(|w| normal(w)).cloned())
        .ok_or_else(|| {
            ControlError::new("no_window", "No window the ardia command can use is open.")
        })
}

fn openable(url: &str) -> Result<String, ControlError> {
    crate::control_ops::openable_url(url).map_err(|problem| ControlError::new("refused", problem))
}

fn listed_closed(state: &BrowserState, window: &WindowId) -> Vec<Value> {
    let listed = ardia_state::closed::recently_closed_to_clear(state, Some(window));
    let mut rows: Vec<(i64, Value)> = Vec::new();
    for c in &state.closed.tabs {
        if c.tab.profile_id.is_incognito() || !listed.contains(&c.id) {
            continue;
        }
        let title = c
            .tab
            .custom_title
            .clone()
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| c.tab.title.clone());
        rows.push((
            c.closed_at,
            json!({
                "id": c.id.as_str(), "kind": "tab", "closedAt": c.closed_at, "url": c.tab.url,
                "title": title, "profile": c.tab.profile_id.as_str(),
                "group": c.group.as_ref().map(|g| g.name.clone()),
            }),
        ));
    }
    for c in &state.closed.windows {
        if !listed.contains(&c.id) {
            continue;
        }
        rows.push((
            c.closed_at,
            json!({
                "id": c.id.as_str(), "kind": "window", "closedAt": c.closed_at,
                "profile": c.window.profile_id.as_ref().map(|p| p.as_str()),
                "tabs": c.tabs.len(), "groups": c.groups.len(),
            }),
        ));
    }
    for c in &state.closed.groups {
        if !listed.contains(&c.id) {
            continue;
        }
        rows.push((
            c.closed_at,
            json!({
                "id": c.id.as_str(), "kind": "group", "closedAt": c.closed_at, "name": c.group.name,
                "tabs": c.tabs.len(), "profile": c.tabs.first().map(|t| t.profile_id.as_str()),
            }),
        ));
    }
    rows.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    rows.into_iter().map(|(_, row)| row).collect()
}

const UNTITLED_IN_OLD_CATALOG: [&str; 5] = [
    "setAppearance",
    "setTabLayout",
    "selectTab",
    "setBookmarksBar",
    "sortTabs",
];

pub fn commands_listing() -> Value {
    use ardia_state::commands::{COMMANDS, Scope};
    Value::Array(
        COMMANDS
            .iter()
            .filter(|spec| {
                spec.command.refusal().is_none()
                    && crate::control_methods::catalog_command(spec.command.id()).is_some()
                    && crate::control_methods::decision(spec.command)
                        == crate::control_methods::Decision::Run
            })
            .map(|spec| {
                let variants: Option<Vec<&str>> = (!spec.variants.is_empty())
                    .then(|| spec.variants.iter().map(|v| v.arg).collect());
                json!({
                    "id": spec.command.id(),
                    "title": if UNTITLED_IN_OLD_CATALOG.contains(&spec.command.id()) { spec.command.id() } else { spec.title },
                    "scope": match spec.scope {
                        Scope::App => Value::Null,
                        Scope::Window => json!("window"),
                        Scope::Page => json!("page"),
                    },
                    "variants": variants,
                })
            })
            .collect(),
    )
}

pub fn commands_listing_with(plugins: &[crate::plugins::v3::commands::Declared]) -> Value {
    let mut listed = commands_listing();
    if let Value::Array(rows) = &mut listed {
        rows.extend(plugins.iter().map(|declared| {
            let shared = plugins
                .iter()
                .filter(|other| other.command == declared.command)
                .count()
                > 1
                || crate::control_methods::catalog_command(&declared.command).is_some();
            let id = if shared {
                crate::plugins::v3::commands::qualified(&declared.plugin, &declared.command)
            } else {
                declared.command.clone()
            };
            json!({
                "id": id,
                "title": declared.title,
                "scope": Value::Null,
                "variants": Value::Null,
                "plugin": declared.plugin,
            })
        }));
    }
    listed
}

const TAB_ONLY: &[Param] = &[param("tab", Ty::Text)];
const WINDOW_ONLY: &[Param] = &[param("window", Ty::Text)];

pub const TAB_METHOD_NAMES: &[&str] = &[
    "tabs.list",
    "tabs.hold",
    "tabs.consoleDelta",
    "tabs.release",
    "tabs.get",
    "tabs.navigate",
    "tabs.reload",
    "tabs.back",
    "tabs.forward",
    "tabs.duplicate",
    "tabs.setPinnedUrl",
    "tabs.returnToPinnedUrl",
    "closed.list",
    "closed.clear",
];

pub fn is_tab_method(method: &str) -> bool {
    TAB_METHOD_NAMES.contains(&method)
}

pub(crate) fn shared_link_refusal(
    c: &AppCoordinator,
    state: &BrowserState,
    tab: &TabId,
    what: &str,
) -> Result<(), ControlError> {
    let Some(t) = state.tab(tab.as_str()) else {
        return Ok(());
    };
    if t.pinned_url
        .as_deref()
        .is_some_and(|u| !ardia_state::tabs::is_blank_address(u))
    {
        return Ok(());
    }
    let Some(folders) = crate::sync_engine::ui_bridge::shared_folders(c) else {
        return Ok(());
    };
    let hit = ardia_state::groups::innermost_group_of(&state.groups, tab.as_str())
        .and_then(|g| ardia_state::groups::root(&state.groups, g.as_str()))
        .filter(|root| crate::shared_folders::shared_group_of(state, &folders, root).is_some());
    match hit {
        Some(root) => Err(ControlError::new(
            "refused",
            format!(
                "Tab {tab} is a link in shared folder {root}, and {what} would change the link it syncs; {}.",
                crate::control_apply::SHARED_GROUPS_SIDEBAR_ONLY
            ),
        )),
        None => Ok(()),
    }
}

pub(crate) fn shared_run_refusal(
    c: &AppCoordinator,
    state: &BrowserState,
    command: &str,
    window: Option<&WindowId>,
    tab: Option<&TabId>,
) -> Result<(), ControlError> {
    let window = window
        .cloned()
        .or_else(|| {
            tab.and_then(|t| state.tab(t.as_str()))
                .map(|t| t.window_id.clone())
        })
        .or_else(|| crate::menu_bridge::focused_window(state));
    let target = tab.cloned().or_else(|| {
        window
            .as_ref()
            .and_then(|w| state.active_tab(w.as_str()))
            .map(|t| t.id.clone())
    });
    let Some(target) = target else {
        return Ok(());
    };
    if let Some(what) = crate::control_methods::shared_link_change(command) {
        return shared_link_refusal(c, state, &target, what);
    }
    if command != "closeTab" && command != "closeTabGroup" {
        return Ok(());
    }
    let chrome = window
        .as_ref()
        .and_then(|w| state.window(w.as_str()))
        .map(|w| &w.chrome);
    if tab.is_none()
        && command == "closeTab"
        && chrome.is_some_and(|chrome| chrome.command_bar.open || chrome.peek.is_some())
    {
        return Ok(());
    }
    let Some(folders) = crate::sync_engine::ui_bridge::shared_folders(c) else {
        return Ok(());
    };
    let hit = ardia_state::groups::innermost_group_of(&state.groups, target.as_str())
        .and_then(|g| ardia_state::groups::root(&state.groups, g.as_str()))
        .filter(|root| crate::shared_folders::shared_group_of(state, &folders, root).is_some());
    match hit {
        Some(root) => {
            ardia_telemetry::counts::count("cli_run_shared_folder_refusals");
            Err(ControlError::new(
                "refused",
                format!(
                    "Group {root} is a shared folder; {}, so {command} didn't run.",
                    crate::control_apply::SHARED_GROUPS_SIDEBAR_ONLY
                ),
            ))
        }
        None => Ok(()),
    }
}

impl AppCoordinator {
    pub(crate) fn control_tabs_method(
        &self,
        connection: u64,
        method: &str,
        params: &Value,
    ) -> Result<Value, ControlError> {
        let (takes, required): (&[Param], &[&str]) = match method {
            "tabs.list" => (
                &[param("window", Ty::Text), param("profile", Ty::Text)],
                &[],
            ),
            "tabs.hold" => (
                &[
                    param("session", Ty::Session),
                    param("tabs", Ty::Ids(HOLD_MAX_TABS)),
                    param("seconds", Ty::Int(1, HOLD_MAX_S as i64)),
                    param("untilDisconnect", Ty::Bool),
                    param("live", Ty::Bool),
                ],
                &["session", "tabs"],
            ),
            "tabs.consoleDelta" => (
                &[
                    param("tab", Ty::Text),
                    param("after", Ty::Int(0, 9_007_199_254_740_991)),
                    param("generation", Ty::Int(0, 9_007_199_254_740_991)),
                    param("limit", Ty::Int(1, CONSOLE_DELTA_MAX)),
                ],
                &["tab"],
            ),
            "tabs.release" => (&[param("session", Ty::Session)], &["session"]),
            "tabs.navigate" => (
                &[param("tab", Ty::Text), param("url", Ty::Text)],
                &["tab", "url"],
            ),
            "tabs.reload" => (
                &[param("tab", Ty::Text), param("bypassCache", Ty::Bool)],
                &["tab"],
            ),
            "tabs.setPinnedUrl" => (&[param("tab", Ty::Text), param("url", Ty::Text)], &["tab"]),
            "closed.list" | "closed.clear" => (WINDOW_ONLY, &[]),
            _ => (TAB_ONLY, &["tab"]),
        };
        if let Some(problem) = schema_problem(method, params, takes, required) {
            return Err(problem);
        }
        let state = self.store().snapshot();
        let text = |key: &str| params.get(key).and_then(Value::as_str);
        match method {
            "tabs.list" => {
                let windows: Vec<WindowId> = match text("window") {
                    Some(w) => vec![window_of(&state, w, &["normal", "little"])?],
                    None => state
                        .window_order
                        .iter()
                        .filter(|w| eligible_kind(&state, w.as_str()).is_some())
                        .cloned()
                        .collect(),
                };
                let profile = text("profile")
                    .map(|p| crate::control_profiles::control_profile(&state, p))
                    .transpose()?;
                let rows: Vec<Value> = windows
                    .iter()
                    .filter_map(|w| state.window(w.as_str()))
                    .flat_map(|w| w.tab_ids.iter().map(move |t| (w.id.clone(), t.clone())))
                    .filter(|(w, t)| {
                        state.tab(t.as_str()).is_some_and(|tab| {
                            &tab.window_id == w
                                && profile.as_ref().is_none_or(|p| &tab.profile_id == p)
                        }) && eligible_tab(&state, t.as_str())
                    })
                    .map(|(_, t)| tab_row(&state, t.as_str()))
                    .collect();
                Ok(Value::Array(rows))
            }
            "tabs.hold" => {
                let mut asked: Vec<TabId> = Vec::new();
                for id in params["tabs"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                {
                    let id = TabId::new(id);
                    if !asked.contains(&id) {
                        asked.push(id);
                    }
                }
                let held: Vec<TabId> = asked
                    .iter()
                    .filter(|t| eligible_tab(&state, t.as_str()))
                    .cloned()
                    .collect();
                let until_disconnect = params.get("untilDisconnect") == Some(&Value::Bool(true));
                if until_disconnect && connection == 0 {
                    return Err(ControlError::new(
                        "refused",
                        "untilDisconnect needs a socket connection that stays open.",
                    ));
                }
                let seconds = params
                    .get("seconds")
                    .and_then(whole)
                    .map_or(HOLD_DEFAULT_S, |s| s as u64);
                let session = text("session").unwrap_or_default();
                let live = params.get("live") == Some(&Value::Bool(true));
                let started = hold(
                    session,
                    held.clone(),
                    seconds,
                    until_disconnect.then_some(connection),
                    live,
                )
                .map_err(|problem| ControlError::new("refused", problem))?;
                ardia_telemetry::counts::add("cli_tabs_held", started.held as u64);
                ardia_telemetry::counts::add("cli_tabs_held_live", started.live as u64);
                if until_disconnect {
                    ardia_telemetry::counts::add(
                        "cli_tabs_held_until_disconnect",
                        started.held as u64,
                    );
                }
                let pushed = self.push_cli_holds();
                let gone: Vec<&str> = asked
                    .iter()
                    .filter(|t| !held.contains(t))
                    .map(TabId::as_str)
                    .collect();
                let mut out = json!({
                    "held": held.iter().map(TabId::as_str).collect::<Vec<_>>(),
                    "gone": gone,
                    "seconds": if until_disconnect { Value::Null } else { json!(seconds) },
                });
                if until_disconnect {
                    out["untilDisconnect"] = json!(true);
                }
                if live {
                    out["live"] =
                        json!(!matches!(pushed, crate::control_holds::Pushed::Unsupported));
                }
                if let Some(keeps) = pushed.engine_keeps(&held) {
                    out["engineKeeps"] = json!(keeps);
                }
                Ok(out)
            }
            "tabs.release" => {
                let released = release(text("session").unwrap_or_default(), connection);
                self.push_cli_holds();
                Ok(json!({ "released": released }))
            }
            "tabs.get" => {
                let tab = tab_of(&state, params.get("tab"))?;
                Ok(tab_row(&state, tab.as_str()))
            }
            "tabs.navigate" => {
                let tab = tab_of(&state, params.get("tab"))?;
                let url = openable(text("url").unwrap_or_default())?;
                shared_link_refusal(self, &state, &tab, "loading another page")?;
                let input = if url.is_empty() {
                    "ardia://newtab".to_owned()
                } else {
                    url
                };
                self.dispatch_action(Action::Navigate {
                    tab: tab.clone(),
                    input,
                })
                .map_err(|problem| {
                    ControlError::new("failed", format!("Ardia didn't do that: {problem}."))
                })?;
                Ok(tab_row(&self.store().snapshot(), tab.as_str()))
            }
            "tabs.reload" | "tabs.back" | "tabs.forward" => {
                let tab = tab_of(&state, params.get("tab"))?;
                let t = state.tab(tab.as_str()).cloned().ok_or_else(|| {
                    ControlError::new("no_window", format!("There's no tab {tab}."))
                })?;
                let (command, what) = match method {
                    "tabs.reload" if params.get("bypassCache") == Some(&Value::Bool(true)) => {
                        ("forceReload", "reload")
                    }
                    "tabs.reload" => ("reload", "reload"),
                    "tabs.back" => ("back", "go back"),
                    _ => ("forward", "go forward"),
                };
                if method == "tabs.back" {
                    shared_link_refusal(self, &state, &tab, "going back")?;
                }
                if method == "tabs.forward" {
                    shared_link_refusal(self, &state, &tab, "going forward")?;
                }
                let has_page =
                    self.engine_tab(&tab).is_some() || self.internal_page_of(&tab).is_some();
                let can = match method {
                    "tabs.back" => t.live.can_go_back || self.internal_page_of(&tab).is_some(),
                    "tabs.forward" => t.live.can_go_forward,
                    _ => true,
                };
                if !has_page || !can {
                    return Err(match method {
                        "tabs.back" => ControlError::new(
                            "refused",
                            format!(
                                "Tab {tab} stayed on its page: the page has changes that going back may lose and the user chose to stay, the page moved on meanwhile, or its shared page couldn't be brought to it."
                            ),
                        ),
                        "tabs.forward" => ControlError::new(
                            "failed",
                            format!(
                                "Tab {tab} didn't go forward: it has no page, or its shared page couldn't be brought to it."
                            ),
                        ),
                        _ => ControlError::new(
                            "failed",
                            format!(
                                "Tab {tab} didn't reload: it has no page to reload, or its shared page couldn't be brought to it."
                            ),
                        ),
                    });
                }
                self.run_command_at(command, None, Some(t.window_id.clone()), Some(tab.clone()))
                    .map_err(|problem| {
                        ControlError::new("failed", format!("Tab {tab} didn't {what}: {problem}"))
                    })?;
                Ok(json!({ "ok": true }))
            }
            "tabs.duplicate" => {
                let tab = tab_of(&state, params.get("tab"))?;
                let copy = self
                    .dispatch_action(Action::DuplicateTab {
                        tab,
                        background: false,
                    })
                    .ok()
                    .and_then(|o| o.tab)
                    .ok_or_else(|| {
                        ControlError::new(
                            "failed",
                            "Ardia didn't do that: the tab wasn't duplicated.",
                        )
                    })?;
                Ok(tab_row(&self.store().snapshot(), copy.as_str()))
            }
            "tabs.setPinnedUrl" | "tabs.returnToPinnedUrl" => {
                let tab = tab_of(&state, params.get("tab"))?;
                let t = state.tab(tab.as_str()).cloned().ok_or_else(|| {
                    ControlError::new("no_window", format!("There's no tab {tab}."))
                })?;
                if t.pin.is_none() {
                    return Err(ControlError::new(
                        "bad_request",
                        format!("Tab {tab} isn't pinned."),
                    ));
                }
                let action = if method == "tabs.returnToPinnedUrl" {
                    Action::ReturnToPinnedUrl { tab: tab.clone() }
                } else {
                    let url = match text("url") {
                        None => None,
                        Some(given) => {
                            let url = openable(given)?;
                            if url.is_empty() {
                                return Err(ControlError::new(
                                    "refused",
                                    "A pinned tab's home can't be a New Tab.",
                                ));
                            }
                            Some(url)
                        }
                    };
                    Action::SetPinnedUrl {
                        tab: tab.clone(),
                        url,
                    }
                };
                if let Err(problem) = self.dispatch_action(action) {
                    log::debug!("{method} changed nothing: {problem}");
                }
                Ok(tab_row(&self.store().snapshot(), tab.as_str()))
            }
            "closed.list" => {
                let window = window_or_focused(&state, text("window"))?;
                Ok(Value::Array(listed_closed(&state, &window)))
            }
            "closed.clear" => {
                let window = window_or_focused(&state, text("window"))?;
                let listed = listed_closed(&state, &window).len();
                if let Err(problem) = self.dispatch_action(Action::ClearRecentlyClosed {
                    window: Some(window.clone()),
                }) {
                    log::debug!("closed.clear changed nothing: {problem}");
                }
                let left = listed_closed(&self.store().snapshot(), &window).len();
                if left > 0 {
                    return Err(ControlError::new(
                        "failed",
                        format!(
                            "Ardia didn't do that: {left} recently closed item{} still there.",
                            if left == 1 { " is" } else { "s are" }
                        ),
                    ));
                }
                Ok(json!({ "cleared": listed }))
            }
            _ => Err(crate::control_protocol::unknown_method(method)),
        }
    }

    pub(crate) fn read_console_delta(
        &self,
        params: Value,
        done: impl FnOnce(Result<Value, ControlError>) + Send + 'static,
    ) {
        let checked = self.control_tabs_method_check_console(&params);
        let (tab, engine_profile) = match checked {
            Ok(found) => found,
            Err(problem) => return done(Err(problem)),
        };
        let (Some(engine), Some(engine_tab)) = (self.engine(), self.engine_tab(&tab)) else {
            return done(Err(ControlError::new(
                "failed",
                format!("Tab {tab} has no page to read console messages from."),
            )));
        };
        let Ok(info) = engine.tab_info(engine_tab) else {
            return done(Err(ControlError::new(
                "failed",
                format!("Tab {tab} has no page to read console messages from."),
            )));
        };
        let mut ask = json!({ "tab": info.tab_id });
        for key in ["after", "generation", "limit"] {
            if let Some(value) = params.get(key).and_then(whole) {
                ask[key] = json!(value);
            }
        }
        let reply = engine.call_service("ac_cli_console_delta", &engine_profile, &ask.to_string());
        self.spawn(async move {
            done(reply.await.map_err(|problem| {
                ControlError::new(
                    "failed",
                    format!("Ardia couldn't read the console: {problem}"),
                )
            }));
        });
    }

    fn control_tabs_method_check_console(
        &self,
        params: &Value,
    ) -> Result<(TabId, String), ControlError> {
        let takes = [
            param("tab", Ty::Text),
            param("after", Ty::Int(0, 9_007_199_254_740_991)),
            param("generation", Ty::Int(0, 9_007_199_254_740_991)),
            param("limit", Ty::Int(1, CONSOLE_DELTA_MAX)),
        ];
        if let Some(problem) = schema_problem("tabs.consoleDelta", params, &takes, &["tab"]) {
            return Err(problem);
        }
        let state = self.store().snapshot();
        let tab = tab_of(&state, params.get("tab"))?;
        let profile = state
            .tab(tab.as_str())
            .map(|t| state.engine_profile(&t.profile_id))
            .unwrap_or_default();
        Ok((tab, profile))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn params_are_checked_like_the_old_schema() {
        let takes = [
            param("session", Ty::Session),
            param("tabs", Ty::Ids(32)),
            param("seconds", Ty::Int(1, 300)),
        ];
        let err = |params: Value| {
            schema_problem("tabs.hold", &params, &takes, &["session", "tabs"])
                .expect("refused")
                .message
        };
        assert_eq!(err(json!({})), "tabs.hold: Session is required.");
        assert_eq!(err(json!({"session": "a"})), "tabs.hold: Tabs is required.");
        assert_eq!(
            err(json!({"session": "a b", "tabs": ["t"]})),
            "tabs.hold: session doesn't have the right form."
        );
        assert_eq!(
            err(json!({"session": "a", "tabs": []})),
            "tabs.hold: tabs needs at least 1 item."
        );
        assert_eq!(
            err(json!({"session": "a", "tabs": [1]})),
            "tabs.hold: tabs[0] must be a string."
        );
        assert_eq!(
            err(json!({"session": "a", "tabs": ["t"], "seconds": 0})),
            "tabs.hold: seconds must be at least 1."
        );
        assert_eq!(
            err(json!({"session": "a", "tabs": ["t"], "seconds": 1.5})),
            "tabs.hold: seconds must be a whole number."
        );
        assert_eq!(
            err(json!({"session": "a", "tabs": ["t"], "x": 1})),
            "tabs.hold: This method takes no x (it takes session, tabs, seconds)."
        );
        assert!(
            schema_problem(
                "tabs.hold",
                &json!({"session": "a", "tabs": ["t"], "seconds": 300}),
                &takes,
                &["session", "tabs"]
            )
            .is_none()
        );
        let many: Vec<Value> = (0..33).map(|i| json!(format!("t{i}"))).collect();
        assert_eq!(
            err(json!({"session": "a", "tabs": many})),
            "tabs.hold: tabs takes at most 32 items."
        );
    }

    fn started(held: usize, live: usize) -> Result<HoldsStarted, String> {
        Ok(HoldsStarted { held, live })
    }

    #[test]
    fn turning_live_on_for_a_tab_already_held_counts_one_live_hold_and_no_new_one() {
        let _serial = HOLD_TESTS.lock();
        let _scope = crate::control_scope::ControlScope::isolated();
        release_all_holds();
        let t = |id: &str| TabId::new(id);
        assert_eq!(
            hold("live", vec![t("l")], 120, Some(9), true),
            started(1, 1)
        );
        assert_eq!(
            hold("live", vec![t("l")], 120, Some(9), true),
            started(0, 0)
        );
        assert_eq!(
            hold("plain", vec![t("p")], 120, Some(9), false),
            started(1, 0)
        );
        assert_eq!(
            hold("plain", vec![t("p")], 120, Some(9), true),
            started(0, 1)
        );
        release_all_holds();
    }

    #[test]
    fn holds_are_per_session_and_capped() {
        let _serial = HOLD_TESTS.lock();
        let _scope = crate::control_scope::ControlScope::isolated();
        release_all_holds();
        let t = |id: &str| TabId::new(id);
        assert_eq!(
            hold("s1", vec![t("a"), t("b")], 120, None, false),
            started(2, 0)
        );
        assert!(held_by_cli(&t("a")));
        assert_eq!(
            hold("s1", vec![t("b"), t("c")], 120, None, true),
            started(1, 2)
        );
        assert!(!held_by_cli(&t("a")));
        assert_eq!(hold("s2", vec![t("d")], 120, Some(7), false), started(1, 0));
        assert_eq!(release_holds_of(7), 1);
        assert!(!held_by_cli(&t("d")));
        for s in ["s2", "s3", "s4"] {
            assert!(hold(s, vec![t("x")], 120, None, false).is_ok());
        }
        assert_eq!(
            hold("s5", vec![t("y")], 120, None, false),
            Err("At most 4 sessions can hold tabs at once.".into())
        );
        assert_eq!(release("s1", 0), vec!["b".to_owned(), "c".to_owned()]);
        release_all_holds();
    }

    #[test]
    fn the_commands_listing_only_offers_what_run_runs() {
        let listed = commands_listing();
        let ids: Vec<&str> = listed
            .as_array()
            .expect("list")
            .iter()
            .filter_map(|c| c["id"].as_str())
            .collect();
        assert!(ids.contains(&"newTab"));
        assert!(ids.contains(&"reload"));
        assert!(!ids.contains(&"print"));
        assert!(!ids.contains(&"quit"));
        assert!(!ids.iter().any(|id| id.starts_with("std:")));
        let reload = listed
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == "reload")
            .unwrap();
        assert_eq!(reload["scope"], json!("page"));
    }

    #[test]
    fn plugin_commands_join_the_listing_under_an_id_run_resolves() {
        use crate::plugins::v3::commands::Declared;
        let declared = |plugin: &str, command: &str| Declared {
            plugin: plugin.into(),
            command: command.into(),
            title: format!("{plugin} {command}"),
        };
        let listed = commands_listing_with(&[
            declared("solo", "solo.go"),
            declared("a", "shared.run"),
            declared("b", "shared.run"),
            declared("clash", "reload"),
        ]);
        let plugin_ids: Vec<(String, String)> = listed
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row.get("plugin").is_some())
            .map(|row| {
                (
                    row["plugin"].as_str().unwrap().to_owned(),
                    row["id"].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        assert_eq!(
            plugin_ids,
            vec![
                ("solo".to_owned(), "solo.go".to_owned()),
                ("a".to_owned(), "plugin:a/shared.run".to_owned()),
                ("b".to_owned(), "plugin:b/shared.run".to_owned()),
                ("clash".to_owned(), "plugin:clash/reload".to_owned()),
            ]
        );
        for (_, id) in &plugin_ids {
            assert!(
                crate::control_methods::plugin_run_target(&json!({ "command": id })).is_some(),
                "{id} reaches the plugin path of run"
            );
        }
    }

    #[test]
    fn caller_rpc_updates_title_and_validates_params() {
        use std::sync::Arc;

        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::ids::IdGen;

        use crate::coordinator::CoordinatorConfig;

        let store = Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(
            "ctrl-caller-rpc",
        )));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let visible = AppCoordinator::new(store, engine, CoordinatorConfig::default());
        visible.start();
        visible.pump();

        visible
            .answer_control(
                "hello",
                &json!({ "caller": { "agent": "claude-code", "title": "Inspect tabs" } }),
            )
            .expect("hello");
        let updated = visible
            .answer_control("caller", &json!({ "title": "Settings QA" }))
            .expect("caller update");
        assert_eq!(updated["ok"], json!(true));
        let bad = visible
            .answer_control("caller", &json!({ "title": 123 }))
            .expect_err("bad title");
        assert_eq!(bad.code, "bad_request");
    }
}
