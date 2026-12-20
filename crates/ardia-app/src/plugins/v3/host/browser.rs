mod documents;

use crate::plugins::v3::host::state::window_visible;
use std::collections::HashMap;
use std::sync::{Arc, Weak};

use ardia_shell::{HostModule, Signature};
use ardia_state::model::TabPin;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, BrowserState, NewTab, ProfileId, TabId, WindowId};
use parking_lot::Mutex;
use serde_json::{Value, json};

use super::{PluginCtx, STOPPED, options_arg, text_arg};

pub const TABS: &str = "ardia/tabs";
pub const BROWSER: &str = "ardia/browser";
pub const MAX_URL_BYTES: usize = 8 * 1024;
pub const TAB_INFO: &str = "{ id: string; windowId: string; url: string; title: string; profile: string; profileName: string; space: string; loading: boolean; active: boolean; pinned: boolean; pinKind: \"tile\" | \"row\" | null; homeUrl: string | null; groupId: string | null; splitId: string | null; order: number | null; favicon: string | null; audible: boolean; muted: boolean; discarded: boolean; asleep: boolean; unloaded: boolean; canGoBack: boolean; canGoForward: boolean; unreadCount: number; lastActiveAt: number; private: boolean }";
pub const CONTROL_METHODS: &[&str] = &[
    "tabs.list",
    "tabs.get",
    "tabs.navigate",
    "tabs.reload",
    "tabs.back",
    "tabs.forward",
    "tabs.duplicate",
    "tabs.snapshot",
    "tabs.waitSettled",
    "windows.get",
    "windows.focus",
    "spaces.list",
    "profiles.list",
    "bookmarks.search",
    "bookmarks.tree",
    "history.search",
];
pub const PAGE_METHODS: &[&str] = &[
    "tabs.snapshot",
    "tabs.pageDelta",
    "tabs.networkDelta",
    "tabs.act",
    "tabs.waitSettled",
    "tabs.hitTest",
    "tabs.click",
    "tabs.screenshot",
    "tabs.diagnostics",
    "tabs.input",
    "tabs.setInterceptors",
    "tabs.getInterceptors",
    "tabs.answerDialog",
    "offscreen",
];

pub fn call_refusal(method: &str) -> Option<String> {
    if crate::control_ops::debug::socket_only(method) {
        return Some(format!(
            "{method} answers only the control socket, never a plugin"
        ));
    }
    if !CONTROL_METHODS.contains(&method) && crate::control_ops::table::find(method).is_none() {
        return Some(format!("{method} isn't a known control method"));
    }
    None
}

fn checked_profile(raw: Option<&str>, private_windows: bool) -> Result<Option<ProfileId>, String> {
    let Some(raw) = raw.filter(|p| !p.is_empty()) else {
        return Ok(None);
    };
    let profile = ProfileId::new(raw);
    if !private_windows && profile.is_incognito() {
        return Err(
            "plugins can't target a private profile without the privateWindows grant".into(),
        );
    }
    Ok(Some(profile))
}

#[derive(Clone, Debug, PartialEq)]
pub struct TabInfo {
    pub id: String,
    pub window: String,
    pub url: String,
    pub title: String,
    pub profile: String,
    pub profile_name: String,
    pub loading: bool,
    pub active: bool,
    pub pinned: bool,
    pub pin_kind: Option<&'static str>,
    pub home_url: Option<String>,
    pub group_id: Option<String>,
    pub split_id: Option<String>,
    pub order: Option<usize>,
    pub favicon: Option<String>,
    pub audible: bool,
    pub muted: bool,
    pub discarded: bool,
    pub asleep: bool,
    pub unloaded: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub unread_count: u32,
    pub last_active_at: i64,
    pub private: bool,
}

impl TabInfo {
    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "windowId": self.window,
            "url": self.url,
            "title": self.title,
            "profile": self.profile,
            "profileName": self.profile_name,
            "space": self.profile_name,
            "loading": self.loading,
            "active": self.active,
            "pinned": self.pinned,
            "pinKind": self.pin_kind,
            "homeUrl": self.home_url,
            "groupId": self.group_id,
            "splitId": self.split_id,
            "order": self.order,
            "favicon": self.favicon,
            "audible": self.audible,
            "muted": self.muted,
            "discarded": self.discarded,
            "asleep": self.asleep,
            "unloaded": self.unloaded,
            "canGoBack": self.can_go_back,
            "canGoForward": self.can_go_forward,
            "unreadCount": self.unread_count,
            "lastActiveAt": self.last_active_at,
            "private": self.private,
        })
    }
}

fn tab_info_with_order(state: &BrowserState, tab: &TabId, order: Option<usize>) -> Option<TabInfo> {
    let found = state.tab(tab.as_str())?;
    let profile_name = state
        .profile(found.profile_id.as_str())
        .map(|profile| profile.name.clone())
        .unwrap_or_default();
    let pin_kind = match &found.pin {
        Some(TabPin::Tile { .. }) => Some("tile"),
        Some(TabPin::Row) => Some("row"),
        None => None,
    };
    Some(TabInfo {
        id: found.id.to_string(),
        window: found.window_id.to_string(),
        url: found.url.clone(),
        title: found
            .custom_title
            .clone()
            .unwrap_or_else(|| found.title.clone()),
        profile: found.profile_id.to_string(),
        profile_name,
        loading: found.live.loading,
        active: state
            .active_tab(found.window_id.as_str())
            .is_some_and(|active| active.id == found.id),
        pinned: found.pin.is_some(),
        pin_kind,
        home_url: found.pinned_url.clone(),
        group_id: state.group_of(found.id.as_str()).map(|g| g.id.to_string()),
        split_id: state.split_of(found.id.as_str()).map(|s| s.id.to_string()),
        order,
        favicon: found.favicon.clone(),
        audible: found.live.audible,
        muted: found.muted,
        discarded: found.live.discarded,
        asleep: found.page.is_asleep(),
        unloaded: ardia_state::pin_share::is_page_unloaded(state, &found.id),
        can_go_back: found.live.can_go_back,
        can_go_forward: found.live.can_go_forward,
        unread_count: found.live.unread_count,
        last_active_at: found.last_active_at,
        private: found.profile_id.is_incognito(),
    })
}

pub fn tab_info(state: &BrowserState, tab: &TabId) -> Option<TabInfo> {
    let found = state.tab(tab.as_str())?;
    let order = state
        .window(found.window_id.as_str())
        .and_then(|window| window.tab_ids.iter().position(|id| id == &found.id));
    tab_info_with_order(state, tab, order)
}

pub fn focused_window(state: &BrowserState, private_windows: bool) -> Option<WindowId> {
    state
        .focus_order
        .iter()
        .chain(state.window_order.iter())
        .find(|window| window_visible(state, window, private_windows))
        .cloned()
}

pub fn active_tab(state: &BrowserState, private_windows: bool) -> Option<TabInfo> {
    let window = focused_window(state, private_windows)?;
    let active = state.active_tab(window.as_str())?;
    tab_info(state, &active.id)
}

fn visible_positions(state: &BrowserState, private_windows: bool) -> HashMap<&TabId, usize> {
    let mut positions = HashMap::with_capacity(state.tabs.len());
    for window in state.windows.values() {
        if window_visible(state, &window.id, private_windows) {
            for (index, tab_id) in window.tab_ids.iter().enumerate() {
                positions.insert(tab_id, index);
            }
        }
    }
    positions
}

pub fn visible_tabs(state: &BrowserState, private_windows: bool) -> HashMap<String, TabInfo> {
    let positions = visible_positions(state, private_windows);
    state
        .tabs
        .values()
        .filter(|tab| window_visible(state, &tab.window_id, private_windows))
        .filter_map(|tab| tab_info_with_order(state, &tab.id, positions.get(&tab.id).copied()))
        .map(|info| (info.id.clone(), info))
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub enum TabEvent {
    Active(Option<TabInfo>),
    Opened(TabInfo),
    Updated(TabInfo),
    Closed(String),
}

impl TabEvent {
    pub fn name(&self) -> &'static str {
        match self {
            TabEvent::Active(_) => "activeChanged",
            TabEvent::Opened(_) => "opened",
            TabEvent::Updated(_) => "updated",
            TabEvent::Closed(_) => "closed",
        }
    }

    pub fn payload(&self) -> Value {
        match self {
            TabEvent::Active(tab) => tab.as_ref().map_or(Value::Null, TabInfo::to_json),
            TabEvent::Opened(tab) | TabEvent::Updated(tab) => tab.to_json(),
            TabEvent::Closed(id) => json!({ "id": id }),
        }
    }
}

struct TabSnapshot {
    tabs: Arc<ardia_state::state::TabMap>,
    windows: Arc<ardia_state::state::WindowMap>,
    groups: Arc<ardia_state::groups::Groups>,
    splits: Arc<ardia_state::state::SplitMap>,
    focus_order: Arc<Vec<WindowId>>,
    profiles: Arc<ardia_state::state::ProfileMap>,
}

impl TabSnapshot {
    fn capture(state: &BrowserState) -> Self {
        Self {
            tabs: Arc::clone(&state.tabs),
            windows: Arc::clone(&state.windows),
            groups: Arc::clone(&state.groups),
            splits: Arc::clone(&state.splits),
            focus_order: Arc::clone(&state.focus_order),
            profiles: Arc::clone(&state.profiles),
        }
    }
}

#[derive(Default)]
pub struct TabWatch {
    seen: HashMap<String, TabInfo>,
    active: Option<TabInfo>,
    last: Option<TabSnapshot>,
}

impl TabWatch {
    pub fn prime(&mut self, state: &Arc<BrowserState>, private_windows: bool) {
        self.seen = visible_tabs(state, private_windows);
        self.active = active_tab(state, private_windows);
        self.last = Some(TabSnapshot::capture(state));
    }

    pub fn changes(&mut self, state: &Arc<BrowserState>, private_windows: bool) -> Vec<TabEvent> {
        if let Some(last) = self.last.as_ref()
            && Arc::ptr_eq(&last.tabs, &state.tabs)
            && Arc::ptr_eq(&last.windows, &state.windows)
            && Arc::ptr_eq(&last.groups, &state.groups)
            && Arc::ptr_eq(&last.splits, &state.splits)
            && Arc::ptr_eq(&last.focus_order, &state.focus_order)
            && Arc::ptr_eq(&last.profiles, &state.profiles)
        {
            return Vec::new();
        }
        let previous = self.last.replace(TabSnapshot::capture(state));
        let mut events = Vec::new();
        let positions = visible_positions(state, private_windows);
        let reusable = previous.as_ref().filter(|previous| {
            Arc::ptr_eq(&previous.groups, &state.groups)
                && Arc::ptr_eq(&previous.splits, &state.splits)
                && Arc::ptr_eq(&previous.profiles, &state.profiles)
        });
        for tab in state.tabs.values() {
            if !window_visible(state, &tab.window_id, private_windows) {
                continue;
            }
            let order = positions.get(&tab.id).copied();
            let known = self.seen.get(tab.id.as_str());
            if let (Some(previous), Some(info)) = (reusable, known)
                && previous
                    .tabs
                    .get(&tab.id)
                    .is_some_and(|old| Arc::ptr_eq(old, tab))
                && let Some(window) = state.windows.get(&tab.window_id)
                && (previous
                    .windows
                    .get(&tab.window_id)
                    .is_some_and(|old| Arc::ptr_eq(old, window))
                    || (info.order == order
                        && info.active == (window.active_tab() == Some(&tab.id))))
            {
                continue;
            }
            let Some(info) = tab_info_with_order(state, &tab.id, order) else {
                continue;
            };
            match known {
                None => events.push(TabEvent::Opened(info.clone())),
                Some(known) if *known != info => events.push(TabEvent::Updated(info.clone())),
                Some(_) => continue,
            }
            self.seen.insert(info.id.clone(), info);
        }
        self.seen.retain(|id, _| {
            let visible = state
                .tab(id)
                .is_some_and(|tab| window_visible(state, &tab.window_id, private_windows));
            if !visible {
                events.push(TabEvent::Closed(id.clone()));
            }
            visible
        });
        let active = focused_window(state, private_windows)
            .and_then(|window| state.active_tab(window.as_str()))
            .and_then(|tab| self.seen.get(tab.id.as_str()));
        if active != self.active.as_ref() {
            self.active = active.cloned();
            events.push(TabEvent::Active(self.active.clone()));
        }
        events
    }
}

fn watch_tabs(ctx: &Arc<PluginCtx>) {
    let private_windows = ctx.effective.private_windows;
    let watch = Arc::new(Mutex::new(TabWatch::default()));
    if let Some(state) = ctx.env.state() {
        watch.lock().prime(&state, private_windows);
    }
    let weak: Weak<PluginCtx> = Arc::downgrade(ctx);
    let guard = ctx.env.watch(Box::new(move |state| {
        let Some(ctx) = weak.upgrade() else {
            return;
        };
        if !ctx.alive() {
            return;
        }
        let events = watch.lock().changes(&state, private_windows);
        if events.is_empty() {
            return;
        }
        ardia_telemetry::plugins_v3::note_many(
            ardia_telemetry::plugins_v3::Event::TabEventsSent,
            events.len() as u64,
        );
        for event in events {
            ctx.emit(TABS, event.name(), &event.payload());
        }
    }));
    if let Some(guard) = guard {
        ctx.teardown.on_close(Box::new(move || drop(guard)));
    }
}

pub fn disallowed_url(url: &str) -> bool {
    let trimmed = url.trim_start();
    if is_app_page(trimmed) {
        return true;
    }
    let Some((scheme, _)) = trimmed.split_once(':') else {
        return false;
    };
    let valid_scheme = scheme
        .bytes()
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic())
        && scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'));
    if !valid_scheme {
        return false;
    }
    matches!(
        scheme.to_ascii_lowercase().as_str(),
        "file"
            | "view-source"
            | "chrome"
            | "chrome-untrusted"
            | "chrome-search"
            | "chrome-native"
            | "chrome-extension"
            | "devtools"
            | "javascript"
            | "filesystem"
            | "blob"
            | "data"
    )
}

fn looks_like_local_path(input: &str) -> bool {
    let bytes = input.as_bytes();
    let drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/');
    drive || matches!(bytes.first(), Some(b'/' | b'\\' | b'~'))
}

fn is_app_page(url: &str) -> bool {
    url.split_once(':').is_some_and(|(scheme, _)| {
        scheme.eq_ignore_ascii_case(ardia_state::omnibox::url::APP_SCHEME)
    }) && !ardia_state::tabs::is_new_tab_address(url)
}

pub fn plugin_openable_url(url: &str) -> Result<String, String> {
    if url.is_empty() || url.len() > MAX_URL_BYTES || url.chars().any(char::is_control) {
        return Err(format!("url must be 1 to {MAX_URL_BYTES} bytes"));
    }
    let input = url.trim();
    if input.is_empty() || looks_like_local_path(input) {
        return Err("plugins can't open local or privileged URLs".into());
    }
    let Some(resolved) = ardia_state::omnibox::url::fixup_url(input) else {
        return Err("plugins can only open http, https, about:blank or new-tab URLs".into());
    };
    if resolved.eq_ignore_ascii_case("about:blank") {
        return Ok("about:blank".into());
    }
    if ardia_state::tabs::is_new_tab_address(&resolved) {
        return Ok(resolved);
    }
    match crate::control_decide::url_parts(&resolved) {
        Some(parts) if parts.scheme == "http" || parts.scheme == "https" => Ok(resolved),
        _ => Err("plugins can't open local or privileged URLs".into()),
    }
}

pub fn plugin_may_open(url: &str) -> bool {
    plugin_openable_url(url).is_ok()
}

#[cfg(test)]
fn checked_url(args: &[Value]) -> Result<String, String> {
    let url = text_arg(args, 0, "url")?;
    plugin_openable_url(&url)
}

fn visible_tab(ctx: &PluginCtx, raw: &str) -> Result<TabId, String> {
    let state = ctx.env.state().ok_or(STOPPED)?;
    let tab = TabId::new(raw);
    let found = state
        .tab(tab.as_str())
        .ok_or_else(|| format!("there's no tab {raw}"))?;
    if !window_visible(&state, &found.window_id, ctx.effective.private_windows) {
        return Err(format!("there's no tab {raw}"));
    }
    Ok(tab)
}

pub fn plugin_browser_url(url: &str) -> Result<String, String> {
    if url.is_empty() || url.len() > MAX_URL_BYTES || url.chars().any(char::is_control) {
        return Err(format!("url must be 1 to {MAX_URL_BYTES} bytes"));
    }
    let input = url.trim();
    if input.is_empty() {
        return Err("url can't be empty".into());
    }
    if input.eq_ignore_ascii_case("about:blank") {
        return Ok("about:blank".into());
    }
    if let Some((scheme, rest)) = input.split_once(':') {
        let lower = scheme.to_ascii_lowercase();
        if lower == "javascript" {
            return Err("plugins can't navigate to javascript: URLs".into());
        }
        if matches!(
            lower.as_str(),
            "http" | "https" | "about" | "file" | "chrome" | "chrome-extension" | "devtools"
        ) || lower == ardia_state::omnibox::url::APP_SCHEME
        {
            return Ok(format!("{lower}:{rest}"));
        }
    }
    plugin_openable_url(input)
}

fn checked_url_for(_ctx: &PluginCtx, args: &[Value]) -> Result<String, String> {
    let url = text_arg(args, 0, "url")?;
    plugin_browser_url(&url)
}

fn parse_pin(value: Option<&Value>) -> Option<TabPin> {
    match value {
        Some(Value::String(kind)) if kind.eq_ignore_ascii_case("tile") => Some(TabPin::TILE),
        Some(Value::String(kind)) if kind.eq_ignore_ascii_case("row") => Some(TabPin::Row),
        Some(Value::Bool(true)) => Some(TabPin::Row),
        _ => None,
    }
}

fn holds_a_layout(state: &BrowserState, window: &WindowId) -> bool {
    state
        .window(window.as_str())
        .is_some_and(|listed| matches!(listed.kind, WindowKind::Main | WindowKind::Incognito))
}

fn focused_layout_window(state: &BrowserState, private_windows: bool) -> Option<WindowId> {
    state
        .focus_order
        .iter()
        .chain(state.window_order.iter())
        .filter(|window| holds_a_layout(state, window))
        .find(|window| window_visible(state, window, private_windows))
        .cloned()
}

fn layout_window(
    state: &BrowserState,
    options: &serde_json::Map<String, Value>,
    private_windows: bool,
) -> Result<Option<WindowId>, String> {
    let Some(raw) = options.get("windowId").and_then(Value::as_str) else {
        return Ok(focused_layout_window(state, private_windows));
    };
    let window = WindowId::new(raw);
    if !window_visible(state, &window, private_windows) {
        return Err(format!("there's no window {raw}"));
    }
    if !holds_a_layout(state, &window) {
        return Err(format!("window {raw} isn't a main or private window"));
    }
    Ok(Some(window))
}

fn restore_layout(
    ctx: &PluginCtx,
    options: &serde_json::Map<String, Value>,
) -> Result<Value, String> {
    let state = ctx.env.state().ok_or(STOPPED)?;
    let private_windows = ctx.effective.private_windows;
    let window =
        layout_window(&state, options, private_windows)?.ok_or("there's no browser window open")?;
    let restore = super::layout::parse_restore(options, plugin_browser_url, |profile| {
        checked_profile(profile, private_windows)
    })?;
    let count = restore.layout.tabs.len();
    ctx.audit
        .record("tabs", &format!("restoreLayout ({count} tabs)"));
    if count == 0 {
        return Ok(json!({ "tabIds": [], "groupIds": [] }));
    }
    let outcome = ctx.env.dispatch_outcome(Action::RestoreLayout {
        window,
        layout: Box::new(restore.layout),
        close_others: restore.close_others,
    })?;
    let made = outcome.layout.unwrap_or_default();
    ardia_telemetry::counts::add("plugin_layout_restored_tabs", made.tabs.len() as u64);
    Ok(json!({
        "tabIds": made.tabs.iter().map(ToString::to_string).collect::<Vec<_>>(),
        "groupIds": made
            .groups
            .iter()
            .map(|g| g.as_ref().map(ToString::to_string))
            .collect::<Vec<_>>(),
    }))
}

pub fn tabs_module_with_watch(ctx: &Arc<PluginCtx>, watch: bool) -> HostModule {
    if watch {
        watch_tabs(ctx);
    }
    let save_ctx = Arc::clone(ctx);
    let type_ctx = Arc::clone(ctx);
    let active_ctx = Arc::clone(ctx);
    let list_ctx = Arc::clone(ctx);
    let open_ctx = Arc::clone(ctx);
    let activate_ctx = Arc::clone(ctx);
    let close_ctx = Arc::clone(ctx);
    let navigate_ctx = Arc::clone(ctx);
    let restore_ctx = Arc::clone(ctx);
    let layout_ctx = Arc::clone(ctx);
    HostModule::new(TABS)
        .doc("The active tab, full tab layout metadata, and live tab events.")
        .sync_fn(
            "active",
            Signature::new().returns(format!("{TAB_INFO} | null")),
            move |_| {
                let state = active_ctx.env.state().ok_or(STOPPED)?;
                Ok(active_tab(&state, active_ctx.effective.private_windows)
                    .map_or(Value::Null, |tab| tab.to_json()))
            },
        )
        .sync_fn(
            "list",
            Signature::new().returns(format!("{TAB_INFO}[]")),
            move |_| {
                let state = list_ctx.env.state().ok_or(STOPPED)?;
                let mut tabs: Vec<TabInfo> =
                    visible_tabs(&state, list_ctx.effective.private_windows)
                        .into_values()
                        .collect();
                tabs.sort_by(|a, b| {
                    (&a.window, a.order.unwrap_or(usize::MAX), &a.id).cmp(&(
                        &b.window,
                        b.order.unwrap_or(usize::MAX),
                        &b.id,
                    ))
                });
                Ok(Value::Array(tabs.iter().map(TabInfo::to_json).collect()))
            },
        )
        .async_fn(
            "saveDocument",
            Signature::new().param("tabId", "string").param("destPath", "string")
                .returns("{ path: string; source: \"file\" | \"network\" | \"cdp\"; mimeType: string | null; bytes: number }"),
            move |args, reply| save_ctx.document_io("plugin_v3_save_document", reply, move |ctx| documents::save_document(ctx, &args)),
        )
        .async_fn(
            "contentType",
            Signature::new().param("tabId", "string").returns("{ mimeType: string | null; url: string }"),
            move |args, reply| type_ctx.document_io("plugin_v3_content_type", reply, move |ctx| documents::content_type(ctx, &args)),
        )
        .async_fn(
            "open",
            Signature::new()
                .param("url", "string")
                .opt_param(
                    "options",
                    "{ background?: boolean; windowId?: string; profile?: string; index?: number; after?: string; pin?: \"tile\" | \"row\" | boolean; opensSplit?: boolean }",
                )
                .returns("string | null"),
            move |args, responder| {
                open_ctx.io(responder, move |ctx| {
                    let url = checked_url_for(ctx, &args)?;
                    let options = options_arg(&args, 1);
                    let state = ctx.env.state().ok_or(STOPPED)?;
                    let window = match options.get("windowId").and_then(Value::as_str) {
                        Some(raw) => {
                            let window = WindowId::new(raw);
                            if !window_visible(&state, &window, ctx.effective.private_windows) {
                                return Err(format!("there's no window {raw}"));
                            }
                            window
                        }
                        None => focused_window(&state, ctx.effective.private_windows)
                            .ok_or("there's no browser window open")?,
                    };
                    let profile = checked_profile(
                        options.get("profile").and_then(Value::as_str),
                        ctx.effective.private_windows,
                    )?;
                    let index = options
                        .get("index")
                        .and_then(Value::as_u64)
                        .map(|n| n as usize);
                    let after = options
                        .get("after")
                        .and_then(Value::as_str)
                        .filter(|t| !t.is_empty())
                        .map(TabId::new);
                    let pin = parse_pin(options.get("pin"));
                    let opens_split = options
                        .get("opensSplit")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    ctx.audit.record("tabs", &format!("open {url}"));
                    let tab = ctx.env.dispatch(Action::NewTab {
                        window,
                        tab: NewTab {
                            url: Some(url),
                            profile,
                            index,
                            after,
                            pin,
                            opens_split,
                            background: options
                                .get("background")
                                .and_then(Value::as_bool)
                                .unwrap_or(false),
                            ..NewTab::default()
                        },
                    })?;
                    Ok(tab.map_or(Value::Null, |tab| Value::String(tab.to_string())))
                });
            },
        )
        .async_fn(
            "activate",
            Signature::new().param("tabId", "string").returns("void"),
            move |args, responder| {
                activate_ctx.io(responder, move |ctx| {
                    let tab = visible_tab(ctx, &text_arg(&args, 0, "tabId")?)?;
                    ctx.audit.record("tabs", &format!("activate {tab}"));
                    ctx.env.dispatch(Action::ActivateTab { tab })?;
                    Ok(Value::Null)
                });
            },
        )
        .async_fn(
            "close",
            Signature::new().param("tabId", "string").returns("void"),
            move |args, responder| {
                close_ctx.io(responder, move |ctx| {
                    let tab = visible_tab(ctx, &text_arg(&args, 0, "tabId")?)?;
                    ctx.audit.record("tabs", &format!("close {tab}"));
                    ctx.env.dispatch(Action::CloseTabs {
                        tabs: vec![tab],
                        last_closes_window: false,
                    })?;
                    Ok(Value::Null)
                });
            },
        )
        .async_fn(
            "navigate",
            Signature::new()
                .param("tabId", "string")
                .param("url", "string")
                .returns("void"),
            move |args, responder| {
                navigate_ctx.io(responder, move |ctx| {
                    let tab = visible_tab(ctx, &text_arg(&args, 0, "tabId")?)?;
                    let input = checked_url_for(ctx, args.get(1..).unwrap_or(&[]))?;
                    ctx.audit.record("tabs", &format!("navigate {tab} {input}"));
                    ctx.env.dispatch(Action::Navigate { tab, input })?;
                    Ok(Value::Null)
                });
            },
        )
        .sync_fn(
            "layout",
            Signature::new()
                .opt_param("options", "{ windowId?: string; profile?: string }")
                .returns(format!("{} | null", super::layout::layout_type())),
            move |args| {
                let options = options_arg(&args, 0);
                let state = layout_ctx.env.state().ok_or(STOPPED)?;
                let private_windows = layout_ctx.effective.private_windows;
                let Some(window) = layout_window(&state, &options, private_windows)? else {
                    return Ok(Value::Null);
                };
                let profile = checked_profile(
                    options.get("profile").and_then(Value::as_str),
                    private_windows,
                )?;
                let Some(layout) =
                    ardia_state::saved_layout::SavedLayout::of(&state, &window, profile.as_ref())
                else {
                    return Ok(Value::Null);
                };
                super::layout::fits_a_restore(&layout)?;
                Ok(super::layout::layout_json(&layout))
            },
        )
        .async_fn(
            "restoreLayout",
            Signature::new()
                .param("options", super::layout::restore_type())
                .returns("{ tabIds: string[]; groupIds: (string | null)[] }"),
            move |args, responder| {
                restore_ctx.io(responder, move |ctx| {
                    let restored = restore_layout(ctx, &options_arg(&args, 0));
                    ardia_telemetry::counts::count(if restored.is_ok() {
                        "plugin_layout_restores"
                    } else {
                        "plugin_layout_restores_refused"
                    });
                    restored
                });
            },
        )
        .event("activeChanged", format!("{TAB_INFO} | null"))
        .event("opened", TAB_INFO)
        .event("updated", TAB_INFO)
        .event("closed", "{ id: string }")
}

#[cfg(test)]
pub(crate) fn prepare_browser_call(
    method: &str,
    params: Value,
    state: Option<&BrowserState>,
    private_windows: bool,
) -> Result<Value, String> {
    let effective = super::super::grants::Effective {
        enabled: true,
        subprocesses: true,
        extensions: true,
        private_windows,
        ..Default::default()
    };
    prepare_browser_call_for(method, params, state, &effective)
}

pub(crate) fn prepare_browser_call_for(
    method: &str,
    mut params: Value,
    state: Option<&BrowserState>,
    effective: &super::super::grants::Effective,
) -> Result<Value, String> {
    let private_windows = effective.private_windows;
    if let Some(refusal) = call_refusal(method) {
        return Err(refusal);
    }
    if matches!(method, "windows.get" | "windows.focus") {
        let state = state.ok_or(STOPPED)?;
        let raw = params
            .get("window")
            .or_else(|| params.get("windowId"))
            .and_then(Value::as_str);
        match raw {
            Some(raw) => {
                let window = WindowId::new(raw);
                if !window_visible(state, &window, private_windows) {
                    return Err(format!("there's no window {raw}"));
                }
            }
            None => {
                if focused_window(state, private_windows).is_none() {
                    return Err("there's no browser window open".into());
                }
            }
        }
    }
    if !private_windows {
        if let Some(raw) = params
            .get("profile")
            .or_else(|| params.get("profileId"))
            .and_then(Value::as_str)
        {
            checked_profile(Some(raw), false)?;
        }
        if let Some(state) = state {
            if let Some(raw) = params
                .get("window")
                .or_else(|| params.get("windowId"))
                .and_then(Value::as_str)
                && !window_visible(state, &WindowId::new(raw), false)
            {
                return Err(format!("there's no window {raw}"));
            }
            if let Some(raw) = params
                .get("tab")
                .or_else(|| params.get("tabId"))
                .and_then(Value::as_str)
                && state
                    .tab(raw)
                    .is_some_and(|tab| !window_visible(state, &tab.window_id, false))
            {
                return Err(format!("there's no tab {raw}"));
            }
        }
    }
    if method == "tabs.navigate"
        && let Some(raw) = params.get("url").and_then(Value::as_str)
    {
        let resolved = plugin_browser_url(raw)?;
        if let Some(map) = params.as_object_mut() {
            map.insert("url".into(), Value::String(resolved));
        }
    }
    Ok(params)
}

pub fn browser_module(ctx: &Arc<PluginCtx>) -> HostModule {
    let call_ctx = Arc::clone(ctx);
    let methods_ctx = Arc::clone(ctx);
    let windows_ctx = Arc::clone(ctx);
    HostModule::new(BROWSER)
        .doc("Browser windows and Ardia's full control catalog for tabs, groups, splits, Spaces, bookmarks, history and settings.")
        .async_fn(
            "call",
            Signature::new()
                .param("method", "string")
                .opt_param("params", "Record<string, unknown>")
                .returns("unknown"),
            move |args, responder| {
                if !call_ctx.alive() {
                    return responder.reject(STOPPED);
                }
                let method = match text_arg(&args, 0, "method") {
                    Ok(method) => method,
                    Err(problem) => return responder.reject(problem),
                };
                let state = call_ctx.env.state();
                let params = match prepare_browser_call_for(
                    &method,
                    args.get(1).cloned().unwrap_or(json!({})),
                    state.as_deref(),
                    &call_ctx.effective,
                ) {
                    Ok(params) => params,
                    Err(problem) => return responder.reject(problem),
                };
                call_ctx.audit.record("browser", &method);
                call_ctx.env.control(
                    &method,
                    params,
                    Box::new(move |outcome| match outcome {
                        Ok(value) => responder.resolve(value),
                        Err(problem) => responder.reject(problem),
                    }),
                );
            },
        )
        .sync_fn(
            "methods",
            Signature::new().returns(
                "{ name: string; area: string; mutates: boolean; description: string; result: string }[]",
            ),
            move |_| {
                methods_ctx.audit.record("browser", "methods");
                Ok(Value::Array(
                    crate::control_ops::table::listed()
                        .map(|method| {
                            json!({
                                "name": method.name,
                                "area": method.area(),
                                "mutates": method.mutates,
                                "description": method.description,
                                "result": method.result,
                            })
                        })
                        .collect(),
                ))
            },
        )
        .sync_fn(
            "windows",
            Signature::new().returns(
                "{ id: string; profile: string; tabs: number; focused: boolean; private: boolean }[]",
            ),
            move |_| {
                let state = windows_ctx.env.state().ok_or(STOPPED)?;
                let private_windows = windows_ctx.effective.private_windows;
                let focused = focused_window(&state, private_windows);
                Ok(Value::Array(
                    state
                        .window_order
                        .iter()
                        .filter(|window| window_visible(&state, window, private_windows))
                        .filter_map(|window| state.window(window.as_str()))
                        .map(|window| {
                            json!({
                                "id": window.id.to_string(),
                                "profile": window.profile_id.to_string(),
                                "tabs": window.tab_ids.len(),
                                "focused": focused.as_ref() == Some(&window.id),
                                "private": window.profile_id.is_incognito(),
                            })
                        })
                        .collect(),
                ))
            },
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_state::windows::WindowKind;

    #[test]
    fn browser_call_allows_known_control_methods_and_rejects_unknown_ones() {
        for method in [
            "tabs.list",
            "splits.list",
            "settings.get",
            "extensions.install",
            "downloads.open",
        ]
        .iter()
        .chain(PAGE_METHODS)
        {
            assert_eq!(call_refusal(method), None, "{method}");
        }
        let incog = ProfileId::incognito(&WindowId::new("w1"), &ProfileId::default_profile());
        assert!(checked_profile(Some(incog.as_str()), false).is_err());
        assert!(checked_profile(Some(incog.as_str()), true).is_ok());
        assert!(
            prepare_browser_call_for(
                "history.search",
                json!({ "profile": incog.as_str() }),
                None,
                &crate::plugins::v3::grants::Effective::default(),
            )
            .is_err()
        );
        assert!(
            call_refusal("eval_command").is_some_and(|why| why.contains("known control method"))
        );
        let private_rows = call_refusal("debug.windows");
        assert!(private_rows.is_some_and(|why| why.contains("only the control socket")));
        for granted in [false, true] {
            let effective = crate::plugins::v3::grants::Effective {
                private_windows: granted,
                ..Default::default()
            };
            assert!(
                prepare_browser_call_for("debug.windows", json!({}), None, &effective).is_err()
            );
        }
    }

    #[test]
    fn browser_urls_allow_internal_and_file_pages_but_block_javascript() {
        assert_eq!(
            plugin_browser_url("ardia://settings").as_deref(),
            Ok("ardia://settings")
        );
        assert_eq!(
            plugin_browser_url("ardia://history").as_deref(),
            Ok("ardia://history")
        );
        assert_eq!(
            plugin_browser_url("file:///tmp/demo.html").as_deref(),
            Ok("file:///tmp/demo.html")
        );
        assert_eq!(
            plugin_browser_url("https://example.com").as_deref(),
            Ok("https://example.com")
        );
        assert!(plugin_browser_url("javascript:alert(1)").is_err());
    }

    #[test]
    fn checked_url_refuses_local_and_privileged_schemes() {
        for blocked in [
            "file:///etc/passwd",
            "  FILE:///Users/me/.ssh/id_ed25519",
            "chrome://settings",
            "chrome-untrusted://media-app",
            "chrome-search://local-ntp",
            "devtools://devtools/bundled/inspector.html",
            "view-source:file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,hi",
        ] {
            assert!(disallowed_url(blocked), "{blocked} must be refused");
            assert!(checked_url(&[json!(blocked)]).is_err(), "{blocked}");
        }
        for fixed_up in [
            "/etc/passwd",
            "  /Users/me/.ssh/id_ed25519",
            "~/secret",
            "~",
            "C:\\Users\\me\\secret.txt",
            "c:/Windows/win.ini",
            "\\\\server\\share\\secret.txt",
            "about:settings",
            "ardia://settings",
            "ardia://history",
            "view-source:ardia://settings",
            "custom-app://do/thing",
            "mailto:me@example.com",
            "search words",
        ] {
            assert!(
                !plugin_may_open(fixed_up),
                "{fixed_up} resolves to a local, privileged or non-web destination"
            );
            assert!(checked_url(&[json!(fixed_up)]).is_err(), "{fixed_up}");
        }
        for (allowed, expected) in [
            ("https://example.com/path", "https://example.com/path"),
            ("http://localhost:3000", "http://localhost:3000"),
            ("about:blank", "about:blank"),
            ("ABOUT:BLANK", "about:blank"),
            ("ardia://newtab", "ardia://newtab"),
            ("example.com", "https://example.com"),
            ("example.com/path?q=1", "https://example.com/path?q=1"),
        ] {
            assert!(plugin_may_open(allowed), "{allowed} should be allowed");
            assert!(!disallowed_url(allowed), "{allowed} should be allowed");
            assert_eq!(
                checked_url(&[json!(allowed)]).as_deref(),
                Ok(expected),
                "{allowed}"
            );
        }
    }

    #[test]
    fn tab_watch_keeps_unmoved_tabs_and_updates_shifted_orders() {
        let store = ardia_state::BrowserStore::in_memory(
            BrowserState::default(),
            ardia_state::IdGen::with_launch("tab-watch"),
        );
        let open = || {
            store
                .dispatch(Action::OpenWindow {
                    kind: WindowKind::Main,
                    profile: None,
                    url: None,
                    frame: None,
                })
                .unwrap()
                .window
                .unwrap()
        };
        let first = open();
        let second = open();
        let add = |window: &WindowId, index| {
            store
                .dispatch(Action::NewTab {
                    window: window.clone(),
                    tab: NewTab {
                        index: Some(index),
                        background: true,
                        ..Default::default()
                    },
                })
                .unwrap()
                .tab
                .unwrap()
        };
        let outside = add(&first, 0);
        let before = add(&second, 0);
        let shifted = add(&second, 1);
        let mut watch = TabWatch::default();
        watch.prime(&store.snapshot(), false);
        let outside_id = watch.seen[outside.as_str()].id.as_ptr();
        let before_id = watch.seen[before.as_str()].id.as_ptr();
        add(&second, 1);
        let state = store.snapshot();
        let events = watch.changes(&state, false);
        assert_eq!(outside_id, watch.seen[outside.as_str()].id.as_ptr());
        assert_eq!(before_id, watch.seen[before.as_str()].id.as_ptr());
        assert_eq!(watch.seen, visible_tabs(&state, false));
        assert!(events.iter().any(|event| matches!(event, TabEvent::Updated(info) if info.id == shifted.as_str() && info.order == Some(2))));
    }

    #[test]
    fn new_pinned_tab_preserves_current_url_and_distinct_home_url() {
        let store = ardia_state::BrowserStore::in_memory(
            BrowserState::default(),
            ardia_state::IdGen::with_launch("pin-home"),
        );
        let window = store
            .dispatch(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: None,
                frame: None,
            })
            .unwrap()
            .window
            .unwrap();
        let tab = store
            .dispatch(Action::NewTab {
                window,
                tab: NewTab {
                    url: Some("https://mail.example/inbox/42".into()),
                    pinned_url: Some("https://mail.example/".into()),
                    pin: Some(TabPin::TILE),
                    background: true,
                    ..NewTab::default()
                },
            })
            .unwrap()
            .tab
            .unwrap();
        let info = tab_info(&store.snapshot(), &tab).unwrap();
        assert_eq!(info.url, "https://mail.example/inbox/42");
        assert_eq!(info.home_url.as_deref(), Some("https://mail.example/"));
        assert_eq!(info.pin_kind, Some("tile"));
    }

    #[test]
    fn a_tab_reports_sleeping_and_unloaded_pages_the_way_the_sidebar_reads_them() {
        let store = ardia_state::BrowserStore::in_memory(
            BrowserState::default(),
            ardia_state::IdGen::with_launch("tab-sleep"),
        );
        let window = store
            .dispatch(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: None,
                frame: None,
            })
            .unwrap()
            .window
            .unwrap();
        let pinned = |url: &str| {
            store
                .dispatch(Action::NewTab {
                    window: window.clone(),
                    tab: NewTab {
                        url: Some(url.into()),
                        pin: Some(TabPin::TILE),
                        background: true,
                        ..NewTab::default()
                    },
                })
                .unwrap()
                .tab
                .unwrap()
        };
        let (sleeper, unloaded) = (
            pinned("https://mail.example/"),
            pinned("https://chat.example/"),
        );
        let awake = tab_info(&store.snapshot(), &sleeper).unwrap();
        assert!(!awake.asleep && !awake.unloaded);
        store
            .dispatch(Action::SleepTabs {
                tabs: vec![sleeper.clone()],
            })
            .unwrap();
        store
            .dispatch(Action::UnloadTopApp {
                tab: unloaded.clone(),
            })
            .unwrap();
        let state = store.snapshot();
        let slept = tab_info(&state, &sleeper).unwrap();
        assert!(slept.asleep, "a slept pinned tab reads as asleep");
        assert!(
            !slept.discarded,
            "sleeping clears the page's live state, so discarded alone misses it"
        );
        assert_eq!(slept.to_json()["asleep"], json!(true));
        assert_eq!(
            slept.unloaded,
            ardia_state::pin_share::is_page_unloaded(&state, &sleeper)
        );
        let gone = tab_info(&state, &unloaded).unwrap();
        assert!(gone.unloaded, "an unloaded Top App reads as unloaded");
        assert_eq!(gone.to_json()["unloaded"], json!(true));
        assert!(TAB_INFO.contains("asleep: boolean; unloaded: boolean"));
    }
}
