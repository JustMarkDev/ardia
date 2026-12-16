use std::collections::{HashMap, HashSet};

use ardia_state::groups::{self, TabGroup};
use ardia_state::model::TabPin;
use ardia_state::tabs::Tab;
use ardia_state::{BrowserState, GroupId, ProfileId, TabId, WindowId};
use serde_json::{Map, Value, json};

use crate::control_methods::{eligible_kind, eligible_tab, shown_page};
use crate::control_ops::{NO_GROUP_ICON, NO_ROW_ICON};
use crate::ipc::ControlError;

pub fn icon_name(icon: Option<&str>) -> Value {
    match icon {
        Some(NO_GROUP_ICON | NO_ROW_ICON) => json!("none"),
        Some(icon) => json!(icon),
        None => Value::Null,
    }
}

pub fn color_name(group: &TabGroup) -> &'static str {
    group.color.map_or("neutral", |color| color.key())
}

pub fn group_label(state: &BrowserState, group: &TabGroup) -> String {
    crate::close_warnings::group_title(state, group)
}

pub fn is_eligible_group(state: &BrowserState, id: &str) -> bool {
    state.group(id).is_some_and(|g| {
        eligible_kind(state, g.window_id.as_str()) == Some("normal") && !g.profile_id.is_incognito()
    })
}

pub fn active_in(state: &BrowserState, window: &WindowId, profile: &ProfileId) -> Option<TabId> {
    state
        .window(window.as_str())
        .and_then(|w| w.active_tab_ids.get(profile).cloned())
}

pub fn window_active(state: &BrowserState, window: &str) -> Option<TabId> {
    state.window(window).and_then(|w| w.active_tab().cloned())
}

pub fn pin_section(tab: &Tab) -> Option<&'static str> {
    tab.pin
        .as_ref()
        .map(|pin| if pin.is_row() { "row" } else { "tile" })
}

pub fn is_asleep(tab: &Tab) -> bool {
    !tab.page.has_page() && !tab.url.is_empty()
}

pub fn tab_node(state: &BrowserState, id: &str, index: i64) -> Value {
    let Some(t) = state.tab(id) else {
        return Value::Null;
    };
    let (url, title) = shown_page(t);
    let folder = t
        .pin
        .as_ref()
        .and_then(TabPin::folder)
        .map(|f| json!({ "id": f.id, "name": f.name }));
    json!({
        "type": "tab",
        "id": id,
        "url": url,
        "title": title,
        "customTitle": t.custom_title,
        "icon": icon_name(t.custom_icon.as_deref()),
        "pin": pin_section(t),
        "pinned": state.in_pinned_container(id),
        "folder": folder,
        "group": groups::innermost_group_of(&state.groups, id).map(|g| g.to_string()),
        "split": state.split_of(id).map(|s| s.id.to_string()),
        "active": active_in(state, &t.window_id, &t.profile_id).as_ref().map(TabId::as_str) == Some(id),
        "muted": t.muted,
        "asleep": is_asleep(t),
        "index": index,
    })
}

pub fn group_fields(state: &BrowserState, g: &TabGroup) -> Map<String, Value> {
    let Value::Object(fields) = json!({
        "type": "group",
        "id": g.id.as_str(),
        "name": g.name,
        "label": group_label(state, g),
        "icon": icon_name(g.icon.as_deref()),
        "color": color_name(g),
        "collapsed": g.collapsed,
        "pinned": g.pinned,
        "parent": g.parent_id.as_ref().map(GroupId::as_str),
    }) else {
        return Map::new();
    };
    fields
}

fn group_path(state: &BrowserState, id: &str) -> Vec<GroupId> {
    let mut path = groups::ancestors(&state.groups, id);
    path.reverse();
    if state.groups.contains_key(id) {
        path.push(GroupId::new(id));
    }
    path
}

fn space_tab_ids(state: &BrowserState, window: &WindowId, profile: &ProfileId) -> Vec<TabId> {
    state
        .window(window.as_str())
        .map(|w| {
            w.tab_ids
                .iter()
                .filter(|id| {
                    state
                        .tab(id.as_str())
                        .is_some_and(|t| &t.window_id == window && &t.profile_id == profile)
                        && eligible_tab(state, id.as_str())
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

struct SpaceBuilder<'a> {
    state: &'a BrowserState,
    index: HashMap<TabId, i64>,
    built: HashSet<GroupId>,
}

impl SpaceBuilder<'_> {
    fn node(&self, id: &TabId) -> Value {
        tab_node(
            self.state,
            id.as_str(),
            self.index.get(id).copied().unwrap_or(-1),
        )
    }

    fn group_node(&mut self, g: &TabGroup) -> Value {
        self.built.insert(g.id.clone());
        let mut items = Vec::new();
        for id in &g.tab_ids {
            if !self.index.contains_key(id) {
                continue;
            }
            let inner = groups::innermost_group_of(&self.state.groups, id.as_str())
                .unwrap_or_else(|| g.id.clone());
            let path = group_path(self.state, inner.as_str());
            let child = path
                .iter()
                .position(|p| p == &g.id)
                .and_then(|at| path.get(at + 1));
            match child {
                None => items.push(self.node(id)),
                Some(child) if !self.built.contains(child) => {
                    if let Some(sub) = self.state.group(child.as_str()).cloned() {
                        items.push(self.group_node(&sub));
                    }
                }
                Some(_) => {}
            }
        }
        let mut fields = group_fields(self.state, g);
        fields.insert("items".into(), Value::Array(items));
        Value::Object(fields)
    }
}

fn build_space(state: &BrowserState, window: &WindowId, profile: &ProfileId, shown: bool) -> Value {
    let ids = space_tab_ids(state, window, profile);
    let mut builder = SpaceBuilder {
        state,
        index: ids
            .iter()
            .enumerate()
            .map(|(i, id)| (id.clone(), i as i64))
            .collect(),
        built: HashSet::new(),
    };
    let mut top_apps: Vec<Value> = Vec::new();
    let mut pinned: Vec<Value> = Vec::new();
    let mut tabs: Vec<Value> = Vec::new();
    for id in &ids {
        let Some(t) = state.tab(id.as_str()) else {
            continue;
        };
        if let Some(TabPin::Tile { folder }) = &t.pin {
            let node = builder.node(id);
            match folder {
                None => top_apps.push(node),
                Some(folder) => {
                    let joins = top_apps.last().is_some_and(|last| {
                        last["type"] == "folder" && last["id"] == json!(folder.id)
                    });
                    if joins {
                        if let Some(items) = top_apps
                            .last_mut()
                            .and_then(|last| last.get_mut("items"))
                            .and_then(Value::as_array_mut)
                        {
                            items.push(node);
                        }
                    } else {
                        top_apps.push(json!({ "type": "folder", "id": folder.id, "name": folder.name, "items": [node] }));
                    }
                }
            }
            continue;
        }
        let root = groups::innermost_group_of(&state.groups, id.as_str())
            .and_then(|inner| groups::root(&state.groups, inner.as_str()))
            .and_then(|root| state.group(root.as_str()).cloned());
        if root.as_ref().is_some_and(|r| builder.built.contains(&r.id)) {
            continue;
        }
        let in_pinned = root.as_ref().map_or(t.pin.is_some(), |r| r.pinned);
        let node = match &root {
            Some(root) => builder.group_node(root),
            None => builder.node(id),
        };
        if in_pinned {
            pinned.push(node);
        } else {
            tabs.push(node);
        }
    }
    json!({
        "profile": profile.as_str(),
        "profileName": state.profile(profile.as_str()).map(|p| p.name.clone()).unwrap_or_default(),
        "shown": shown,
        "activeTab": active_in(state, window, profile).map(|t| t.to_string()),
        "topApps": top_apps,
        "pinned": pinned,
        "tabs": tabs,
    })
}

pub fn workspace(state: &BrowserState, window: Option<&str>, profile: Option<&str>) -> Value {
    let focused = crate::menu_bridge::focused_window(state);
    let profiles: Vec<Value> = state
        .profile_order
        .iter()
        .filter(|id| !id.is_incognito())
        .filter_map(|id| state.profile(id.as_str()))
        .map(|p| json!({ "id": p.id.as_str(), "name": p.name }))
        .collect();
    let windows: Vec<Value> = state
        .window_order
        .iter()
        .filter_map(|id| {
            let kind = eligible_kind(state, id.as_str())?;
            let w = state.window(id.as_str())?;
            if window.is_some_and(|want| want != id.as_str()) {
                return None;
            }
            let mut present: Vec<ProfileId> = vec![w.profile_id.clone()];
            for tab in &w.tab_ids {
                if let Some(t) = state.tab(tab.as_str())
                    && !present.contains(&t.profile_id)
                {
                    present.push(t.profile_id.clone());
                }
            }
            let mut order: Vec<ProfileId> = state
                .profile_order
                .iter()
                .filter(|p| present.contains(p))
                .cloned()
                .collect();
            order.extend(
                present
                    .iter()
                    .filter(|p| !state.profile_order.contains(p))
                    .cloned(),
            );
            let spaces: Vec<Value> = order
                .iter()
                .filter(|p| !p.is_incognito() && profile.is_none_or(|want| want == p.as_str()))
                .map(|p| build_space(state, id, p, p == &w.profile_id))
                .collect();
            if profile.is_some() && spaces.is_empty() {
                return None;
            }
            Some(json!({
                "id": id.as_str(),
                "kind": kind,
                "focused": focused.as_ref() == Some(id),
                "profile": w.profile_id.as_str(),
                "profileName": state.profile(w.profile_id.as_str()).map(|p| p.name.clone()).unwrap_or_default(),
                "activeTab": window_active(state, id.as_str()).map(|t| t.to_string()),
                "spaces": spaces,
            }))
        })
        .collect();
    json!({ "profiles": profiles, "windows": windows })
}

fn id_or_null<'a>(params: &'a Value, key: &str) -> Result<Option<&'a str>, ()> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.as_str()).filter(|t| !t.is_empty())),
        Some(_) => Err(()),
    }
}

pub struct WorkspaceAsk {
    pub window: Option<String>,
    pub profile: Option<String>,
    pub usage: bool,
}

pub fn workspace_ask(state: &BrowserState, params: &Value) -> Result<WorkspaceAsk, ControlError> {
    let (Ok(window), Ok(profile)) = (id_or_null(params, "window"), id_or_null(params, "profile"))
    else {
        return Err(ControlError::new(
            "bad_request",
            "window takes an ID and profile takes an ID or name.",
        ));
    };
    if let Some(fields) = params.as_object() {
        let unknown: Vec<&str> = fields
            .keys()
            .map(String::as_str)
            .filter(|key| !matches!(*key, "window" | "profile" | "usage"))
            .collect();
        if !unknown.is_empty() {
            return Err(ControlError::new(
                "bad_request",
                format!(
                    "workspace takes window, profile and usage, not {}.",
                    unknown.join(", ")
                ),
            ));
        }
    }
    let usage = match params.get("usage") {
        None => false,
        Some(Value::Bool(usage)) => *usage,
        Some(_) => {
            return Err(ControlError::new("bad_request", "usage is true or false."));
        }
    };
    if let Some(window) = window
        && eligible_kind(state, window).is_none()
    {
        return Err(ControlError::new(
            "no_window",
            format!("There's no window {window} the ardia command can use."),
        ));
    }
    let profile = profile
        .map(|given| crate::control_profiles::control_profile(state, given))
        .transpose()?;
    Ok(WorkspaceAsk {
        window: window.map(str::to_owned),
        profile: profile.map(|id| id.to_string()),
        usage,
    })
}

pub type TabUsage = HashMap<String, (Option<i64>, Option<f64>, Option<i64>)>;

fn with_usage(node: &mut Value, usage: &TabUsage) {
    if node["type"] == "tab" {
        let id = node["id"].as_str().unwrap_or_default().to_owned();
        let (pid, cpu, memory) = usage.get(&id).copied().unwrap_or((None, None, None));
        if let Some(fields) = node.as_object_mut() {
            fields.insert("pid".into(), json!(pid));
            fields.insert("cpu".into(), json!(cpu));
            fields.insert("memory".into(), json!(memory));
        }
        return;
    }
    if let Some(items) = node.get_mut("items").and_then(Value::as_array_mut) {
        for item in items {
            with_usage(item, usage);
        }
    }
}

pub fn workspace_with_usage(mut tree: Value, usage: &TabUsage) -> Value {
    if let Some(windows) = tree.get_mut("windows").and_then(Value::as_array_mut) {
        for w in windows {
            if let Some(spaces) = w.get_mut("spaces").and_then(Value::as_array_mut) {
                for space in spaces {
                    for key in ["topApps", "pinned", "tabs"] {
                        if let Some(nodes) = space.get_mut(key).and_then(Value::as_array_mut) {
                            for node in nodes {
                                with_usage(node, usage);
                            }
                        }
                    }
                }
            }
        }
    }
    tree
}

pub fn usage_by_tab(tasks: &Value, sessions: &HashMap<i64, TabId>) -> TabUsage {
    let rows = tasks
        .get("tasks")
        .and_then(Value::as_array)
        .or_else(|| tasks.as_array());
    let mut usage = TabUsage::new();
    for task in rows.into_iter().flatten() {
        let pid = task["pid"].as_i64().filter(|p| *p > 0);
        let cpu = task["cpu"]
            .as_f64()
            .filter(|c| c.is_finite())
            .map(|c| (c * 10.0).round() / 10.0);
        let memory = task["memory"]
            .as_f64()
            .filter(|m| *m > 0.0)
            .map(|m| m.round() as i64);
        for id in task["tabIds"].as_array().into_iter().flatten() {
            let Some(tab) = id.as_i64().and_then(|n| sessions.get(&n)) else {
                continue;
            };
            usage.entry(tab.to_string()).or_insert((pid, cpu, memory));
        }
    }
    usage
}

const FIRST_SAMPLE: std::time::Duration = std::time::Duration::from_millis(2200);
const SAMPLER_KEPT_MS: i64 = 12_000;
static LAST_USAGE_READ: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

impl crate::coordinator::AppCoordinator {
    pub(crate) fn control_workspace(&self, params: &Value) -> Result<Value, ControlError> {
        let state = self.store().snapshot();
        let ask = workspace_ask(&state, params)?;
        Ok(workspace(
            &state,
            ask.window.as_deref(),
            ask.profile.as_deref(),
        ))
    }

    pub(crate) fn read_workspace_usage(
        &self,
        params: Value,
        done: impl FnOnce(Result<Value, ControlError>) + Send + 'static,
    ) {
        let ask = match workspace_ask(&self.store().snapshot(), &params) {
            Ok(ask) => ask,
            Err(problem) => return done(Err(problem)),
        };
        let now = ardia_state::store::now_ms();
        let last = LAST_USAGE_READ.swap(now, std::sync::atomic::Ordering::AcqRel);
        let warm = now - last <= SAMPLER_KEPT_MS;
        self.sample_usage(ask, warm, Box::new(done));
    }

    fn sample_usage(
        &self,
        ask: WorkspaceAsk,
        warm: bool,
        done: Box<dyn FnOnce(Result<Value, ControlError>) + Send>,
    ) {
        let Some(engine) = self.engine() else {
            return done(Err(ControlError::new(
                "failed",
                "Ardia couldn't read its processes: the engine isn't running.",
            )));
        };
        let reply = engine.call_service("ac_tasks_list", "", "{}");
        let me = self.weak();
        self.spawn(async move {
            let tasks = reply.await;
            let Some(me) = me.upgrade() else {
                return done(Err(ControlError::new("failed", "Ardia is shutting down.")));
            };
            let tasks = match tasks {
                Ok(tasks) => tasks,
                Err(problem) => {
                    return done(Err(ControlError::new(
                        "failed",
                        format!("Ardia couldn't read its processes: {problem}"),
                    )));
                }
            };
            if !warm {
                let weak = me.weak();
                let started = crate::counted::schedule_under(
                    "usage-sample",
                    FIRST_SAMPLE,
                    move || match weak.upgrade() {
                        Some(me) => me.post(move |me| {
                            LAST_USAGE_READ.store(
                                ardia_state::store::now_ms(),
                                std::sync::atomic::Ordering::Release,
                            );
                            me.sample_usage(ask, true, done)
                        }),
                        None => done(Err(ControlError::new("failed", "Ardia is shutting down."))),
                    },
                );
                if !started {
                    log::debug!("the usage sampler couldn't schedule a timer");
                }
                return;
            }
            let usage = usage_by_tab(&tasks, &me.session_tab_map());
            let state = me.store().snapshot();
            let tree = workspace(&state, ask.window.as_deref(), ask.profile.as_deref());
            done(Ok(workspace_with_usage(tree, &usage)));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_read_back_like_the_old_app() {
        assert_eq!(icon_name(Some(NO_GROUP_ICON)), json!("none"));
        assert_eq!(icon_name(Some(NO_ROW_ICON)), json!("none"));
        assert_eq!(icon_name(Some("😀")), json!("😀"));
        assert_eq!(icon_name(None), Value::Null);
    }

    #[test]
    fn workspace_params_are_strict() {
        let state = BrowserState::default();
        let err = |params: Value| workspace_ask(&state, &params).err().expect("refused");
        assert_eq!(
            err(json!({"window": 3})).message,
            "window takes an ID and profile takes an ID or name."
        );
        assert_eq!(
            err(json!({"x": 1})).message,
            "workspace takes window, profile and usage, not x."
        );
        assert_eq!(
            err(json!({"usage": "yes"})).message,
            "usage is true or false."
        );
        assert_eq!(err(json!({"window": "w9"})).code, "no_window");
        assert_eq!(
            err(json!({"profile": "p9"})).message,
            "There's no profile p9."
        );
        let empty = workspace(&state, None, None);
        assert_eq!(empty, json!({"profiles": [], "windows": []}));
    }
}
