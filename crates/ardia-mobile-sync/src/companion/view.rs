use super::adapters::last_visit_of;
use super::legacy::from_legacy;
use super::logins::{ViewLoginOwner, view_logins};
use super::pinned::{ViewPinned, pinned_area};
use super::theme::{ViewTheme, theme_of};
use crate::collate::locale_compare;
use crate::js;
use ardia_sync_merge::order::folder_children;
use ardia_sync_merge::{IndexMap, ScopeState};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

pub const MAX_HISTORY_ITEMS: usize = 2_000;
const MAX_BOOKMARK_DEPTH: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceKind {
    Mac,
    Phone,
}

impl DeviceKind {
    fn of(value: Option<&Value>) -> DeviceKind {
        if js::as_str(value) == Some("phone") {
            DeviceKind::Phone
        } else {
            DeviceKind::Mac
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewDevice {
    pub id: String,
    pub name: String,
    pub kind: DeviceKind,
    pub last_seen: Option<i64>,
    pub is_current: bool,
    pub can_receive_tabs: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewTab {
    pub url: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewDeviceTabs {
    pub device_id: String,
    pub device_name: String,
    pub kind: DeviceKind,
    pub tabs: Vec<ViewTab>,
    pub last_seen: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BookmarkRoot {
    Bar,
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ViewBookmark {
    pub key: String,
    pub title: String,
    pub url: Option<String>,
    pub added: f64,
    pub root: Option<BookmarkRoot>,
    pub children: Option<Vec<ViewBookmark>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewHistory {
    pub url: String,
    pub title: String,
    pub visits: f64,
    pub last_visit: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewProfile {
    pub sync_id: String,
    pub name: String,
    pub color: Option<String>,
    pub icon: Option<String>,
    pub is_default: bool,
    pub theme: Option<ViewTheme>,
    pub send_targets: Vec<String>,
    pub device_tabs: Vec<ViewDeviceTabs>,
    pub pinned: ViewPinned,
    pub bookmarks: Vec<ViewBookmark>,
    pub history: Vec<ViewHistory>,
    pub logins_owner: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomEngine {
    pub id: String,
    pub name: String,
    pub keyword: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewSearch {
    pub engine_id: String,
    #[serde(rename = "customURL")]
    pub custom_url: Option<String>,
    pub custom_engines: Vec<CustomEngine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewLook {
    pub interface_style: Option<String>,
    pub appearance: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub devices: Vec<ViewDevice>,
    pub profiles: Vec<ViewProfile>,
    pub logins: Vec<ViewLoginOwner>,
    pub logins_truncated: bool,
    pub search: Option<ViewSearch>,
    pub look: Option<ViewLook>,
}

pub fn visible<'a>(
    scope: &'a ScopeState,
    prefix: &'a str,
) -> impl Iterator<Item = (&'a String, &'a Value)> + 'a {
    scope
        .records
        .iter()
        .filter(move |(k, r)| k.starts_with(prefix) && !r.v.is_null())
        .map(|(k, r)| (k, &r.v))
}

fn rest<'a>(key: &'a str, prefix: &str) -> &'a str {
    key.get(prefix.len()..).unwrap_or_default()
}

pub fn live_profiles(app: Option<&ScopeState>) -> IndexMap<String, Value> {
    let mut out = IndexMap::new();
    let Some(app) = app else { return out };
    for (k, v) in visible(app, "prof:") {
        if v.is_object() || v.is_array() {
            out.insert(rest(k, "prof:").to_owned(), v.clone());
        }
    }
    out
}

pub fn default_profile_id(profiles: &IndexMap<String, Value>) -> Option<String> {
    let mut ids: Vec<&String> = profiles.keys().collect();
    ids.sort_by(|a, b| js::order(a, b));
    ids.iter()
        .find(|id| {
            profiles.get(id.as_str()).and_then(|p| js::field(p, "d")) == Some(&Value::Bool(true))
        })
        .or_else(|| ids.first())
        .map(|id| (*id).clone())
}

pub fn data_owner(app: Option<&ScopeState>, sync_id: &str) -> String {
    let Some(app) = app else {
        return sync_id.to_owned();
    };
    let profiles = live_profiles(Some(app));
    let mut path = vec![sync_id.to_owned()];
    let mut at = sync_id.to_owned();
    loop {
        let owner = app
            .records
            .get(&format!("share:{at}"))
            .and_then(|r| js::field(&r.v, "o"))
            .and_then(Value::as_str);
        let Some(owner) = owner.filter(|o| *o != at && profiles.contains_key(*o)) else {
            return at;
        };
        if let Some(start) = path.iter().position(|p| p == owner) {
            let mut cycle: Vec<&String> = path.iter().skip(start).collect();
            cycle.sort_by(|a, b| js::order(a, b));
            return cycle.first().map_or(at.clone(), |s| (*s).clone());
        }
        path.push(owner.to_owned());
        owner.clone_into(&mut at);
    }
}

fn by_last_seen_then_id(devices: &HashMap<String, ViewDevice>, a: &str, z: &str) -> Ordering {
    let seen = |id: &str| devices.get(id).and_then(|d| d.last_seen).unwrap_or(0);
    seen(z).cmp(&seen(a)).then_with(|| js::order(a, z))
}

fn device_tabs(
    scope: Option<&ScopeState>,
    me: &str,
    devices: &HashMap<String, ViewDevice>,
) -> Vec<ViewDeviceTabs> {
    let Some(scope) = scope else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (k, v) in visible(scope, "tabs:") {
        let device_id = rest(k, "tabs:");
        let Some(device) = devices.get(device_id) else {
            continue;
        };
        let Some(list) = js::field(v, "tabs").and_then(Value::as_array) else {
            continue;
        };
        if device_id == me {
            continue;
        }
        let mut seen = HashSet::new();
        let mut tabs = Vec::new();
        for t in list {
            let url = super::legacy::from_legacy_url(js::str_or(js::field(t, "u"), ""));
            let title = js::str_or(js::field(t, "t"), "").to_owned();
            if url.is_empty() || !seen.insert(format!("{url}\n{title}")) {
                continue;
            }
            tabs.push(ViewTab { url, title });
        }
        if tabs.is_empty() {
            continue;
        }
        let device_name = if device.name.is_empty() {
            js::non_empty(js::field(v, "n")).unwrap_or_else(|| "Unknown Device".into())
        } else {
            device.name.clone()
        };
        let kind = if js::field(v, "k").is_some_and(js::truthy) {
            DeviceKind::of(js::field(v, "k"))
        } else {
            device.kind
        };
        out.push(ViewDeviceTabs {
            device_id: device_id.to_owned(),
            device_name,
            kind,
            tabs,
            last_seen: device.last_seen,
        });
    }
    out.sort_by(|a, z| by_last_seen_then_id(devices, &a.device_id, &z.device_id));
    out
}

fn send_targets(scope: Option<&ScopeState>, me: &str, devices: &[ViewDevice]) -> Vec<String> {
    let Some(scope) = scope else {
        return Vec::new();
    };
    let mut targets: Vec<&ViewDevice> = devices
        .iter()
        .filter(|d| d.id != me && d.can_receive_tabs && scope.seen.contains_key(&d.id))
        .collect();
    let seen = |id: &str| scope.seen.get(id).copied().unwrap_or(0);
    targets.sort_by(|a, z| {
        seen(&z.id)
            .cmp(&seen(&a.id))
            .then_with(|| js::order(&a.id, &z.id))
    });
    targets.into_iter().map(|d| d.id.clone()).collect()
}

fn by_pos_then_key(a: (&str, &str), z: (&str, &str)) -> Ordering {
    js::order(a.0, z.0).then_with(|| js::order(a.1, z.1))
}

fn node(
    key: &str,
    root: Option<BookmarkRoot>,
    depth: usize,
    values: &IndexMap<String, Value>,
    sorted: &dyn Fn(&str) -> Vec<String>,
) -> ViewBookmark {
    let v = values.get(key).unwrap_or(&Value::Null);
    let folder = js::as_str(js::field(v, "k")) == Some("f");
    let children = folder.then(|| {
        if depth >= MAX_BOOKMARK_DEPTH {
            Vec::new()
        } else {
            sorted(key)
                .iter()
                .map(|k| node(k, None, depth + 1, values, sorted))
                .collect()
        }
    });
    ViewBookmark {
        key: key.to_owned(),
        title: js::str_or(js::field(v, "t"), "").to_owned(),
        url: (!folder).then(|| js::str_or(js::field(v, "u"), "").to_owned()),
        added: js::field(v, "a").and_then(js::finite).unwrap_or(0.0),
        root,
        children,
    }
}

pub fn bookmark_tree(scope: Option<&ScopeState>) -> Vec<ViewBookmark> {
    let Some(scope) = scope else {
        return Vec::new();
    };
    let mut values: IndexMap<String, Value> = IndexMap::new();
    for (k, v) in visible(scope, "bm:") {
        let kind = js::as_str(js::field(v, "k"));
        if k != "bm:bar" && k != "bm:other" && v.is_object() && matches!(kind, Some("u" | "f")) {
            values.insert(rest(k, "bm:").to_owned(), from_legacy(v));
        }
    }
    let mut parent_of: IndexMap<String, String> = IndexMap::new();
    for (key, v) in &values {
        let p = js::str_or(js::field(v, "p"), "other");
        let parent = if p == "bar"
            || p == "other"
            || values.get(p).and_then(|f| js::as_str(js::field(f, "k"))) == Some("f")
        {
            p
        } else {
            "other"
        };
        parent_of.insert(key.clone(), parent.to_owned());
    }
    let mut keys: Vec<String> = values.keys().cloned().collect();
    keys.sort_by(|a, b| js::order(a, b));
    let children = folder_children(&mut parent_of, &keys, "other");
    let sorted = |parent: &str| -> Vec<String> {
        let mut list: Vec<(String, String)> = children.get(parent).map_or_default(|c| {
            c.iter()
                .map(|k| {
                    (
                        js::str_or(values.get(k).and_then(|v| js::field(v, "pos")), "").to_owned(),
                        k.clone(),
                    )
                })
                .collect()
        });
        list.sort_by(|a, z| by_pos_then_key((&a.0, &a.1), (&z.0, &z.1)));
        list.into_iter().map(|(_, k)| k).collect()
    };
    let mut tree: Vec<ViewBookmark> = sorted("bar")
        .iter()
        .map(|k| node(k, Some(BookmarkRoot::Bar), 1, &values, &sorted))
        .collect();
    tree.extend(
        sorted("other")
            .iter()
            .map(|k| node(k, Some(BookmarkRoot::Other), 1, &values, &sorted)),
    );
    tree
}

pub fn history_list(scope: Option<&ScopeState>) -> Vec<ViewHistory> {
    let Some(scope) = scope else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (k, v) in visible(scope, "h:") {
        let Some(times) = js::field(v, "vt").and_then(Value::as_array) else {
            continue;
        };
        if !v.is_object() || times.is_empty() {
            continue;
        }
        let visits = js::field(v, "n")
            .and_then(Value::as_f64)
            .unwrap_or(f64::from(u32::try_from(times.len()).unwrap_or(u32::MAX)));
        out.push(ViewHistory {
            url: super::legacy::from_legacy_url(rest(k, "h:")),
            title: js::str_or(js::field(v, "t"), "").to_owned(),
            visits,
            last_visit: last_visit_of(Some(v)),
        });
    }
    let rank = |v: f64| if v.is_nan() { f64::NEG_INFINITY } else { v };
    out.sort_by(|a, z| {
        rank(z.last_visit)
            .total_cmp(&rank(a.last_visit))
            .then_with(|| js::order(&a.url, &z.url))
    });
    out.truncate(MAX_HISTORY_ITEMS);
    out
}

fn setting_of(app: &ScopeState, name: &str) -> Option<Value> {
    let record = app.records.get(&format!("set:{name}"))?;
    let v = &record.v;
    (v.is_object() || v.is_array())
        .then(|| js::field(v, "v").map(from_legacy))
        .flatten()
}

fn one_of(value: Option<&Value>, choices: &[&str]) -> Option<String> {
    js::as_str(value)
        .filter(|v| choices.contains(v))
        .map(str::to_owned)
}

fn look_of(app: &ScopeState) -> Option<ViewLook> {
    let interface_style = one_of(
        setting_of(app, "interfaceStyle").as_ref(),
        &["glass", "classic"],
    );
    let appearance = one_of(
        setting_of(app, "appearance").as_ref(),
        &["auto", "light", "dark"],
    );
    (interface_style.is_some() || appearance.is_some()).then_some(ViewLook {
        interface_style,
        appearance,
    })
}

fn search_of(app: &ScopeState) -> Option<ViewSearch> {
    let engine = setting_of(app, "searchEngine");
    let custom_url = setting_of(app, "customSearchUrl");
    let custom = setting_of(app, "customSearchEngines");
    if engine.is_none() && custom_url.is_none() && custom.is_none() {
        return None;
    }
    let custom_engines = custom
        .as_ref()
        .and_then(Value::as_array)
        .map_or_default(|list| {
            list.iter()
                .filter_map(|e| {
                    let get = |f: &str| js::as_str(js::field(e, f)).map(str::to_owned);
                    Some(CustomEngine {
                        id: get("id")?,
                        name: get("name")?,
                        keyword: get("keyword")?,
                        url: get("url")?,
                    })
                })
                .collect()
        });
    Some(ViewSearch {
        engine_id: js::non_empty(engine.as_ref()).unwrap_or_else(|| "google".into()),
        custom_url: js::non_empty(custom_url.as_ref()),
        custom_engines,
    })
}

fn space_order(app: &ScopeState, me: &str) -> Vec<String> {
    let mut newest: Option<(&str, &str, Vec<String>)> = None;
    for (k, v) in visible(app, "dev:") {
        let id = rest(k, "dev:");
        let Some(stamp) = app.records.get(k).map(|r| r.h.as_str()) else {
            continue;
        };
        let Some(listed) = js::field(v, "o").and_then(Value::as_array) else {
            continue;
        };
        if id == me {
            continue;
        }
        let mut order: Vec<String> = Vec::new();
        for profile in listed.iter().filter_map(Value::as_str) {
            if !order.iter().any(|o| o == profile) {
                order.push(profile.to_owned());
            }
        }
        if order.is_empty() {
            continue;
        }
        let better = match &newest {
            None => true,
            Some((s, i, _)) => js::less(s, stamp) || (stamp == *s && js::less(id, i)),
        };
        if better {
            newest = Some((stamp, id, order));
        }
    }
    newest.map_or_default(|(_, _, o)| o)
}

pub fn build_view(scopes: &IndexMap<String, ScopeState>, me: &str) -> View {
    let Some(app) = scopes.get("app") else {
        return View::default();
    };
    let mut last_seen: HashMap<&str, i64> = HashMap::new();
    for scope in scopes.values() {
        for (device, at) in &scope.seen {
            let entry = last_seen.entry(device.as_str()).or_insert(*at);
            *entry = (*entry).max(*at).max(0);
        }
    }
    let mut devices: IndexMap<String, ViewDevice> = IndexMap::new();
    for (k, v) in visible(app, "dev:") {
        let id = rest(k, "dev:").to_owned();
        let device = ViewDevice {
            name: js::non_empty(js::field(v, "n")).unwrap_or_else(|| "Unknown Device".into()),
            kind: DeviceKind::of(js::field(v, "k")),
            last_seen: last_seen.get(id.as_str()).copied(),
            is_current: id == me,
            can_receive_tabs: js::field(v, "f")
                .and_then(Value::as_array)
                .is_some_and(|f| f.iter().any(|x| x == "send")),
            id: id.clone(),
        };
        devices.insert(id, device);
    }
    let mut device_list: Vec<ViewDevice> = devices.values().cloned().collect();
    device_list.sort_by(|a, z| {
        z.is_current
            .cmp(&a.is_current)
            .then_with(|| z.last_seen.unwrap_or(0).cmp(&a.last_seen.unwrap_or(0)))
            .then_with(|| js::order(&a.id, &z.id))
    });
    let by_id: HashMap<String, ViewDevice> = devices
        .iter()
        .map(|(k, d)| (k.clone(), d.clone()))
        .collect();
    let all_devices: Vec<ViewDevice> = devices.values().cloned().collect();
    let profiles = live_profiles(Some(app));
    let default_id = default_profile_id(&profiles);
    let mut profile_list: Vec<ViewProfile> = profiles
        .iter()
        .map(|(sync_id, p)| {
            let own = scopes.get(&format!("p:{sync_id}"));
            let owner = data_owner(Some(app), sync_id);
            let data = scopes.get(&format!("p:{owner}"));
            ViewProfile {
                sync_id: sync_id.clone(),
                name: js::non_empty(js::field(p, "n")).unwrap_or_else(|| "Profile".into()),
                color: js::non_empty(js::field(p, "c")),
                icon: js::non_empty(js::field(p, "i")),
                is_default: default_id.as_deref() == Some(sync_id.as_str()),
                theme: theme_of(app, sync_id, js::field(p, "th")),
                send_targets: send_targets(own, me, &all_devices),
                device_tabs: device_tabs(own, me, &by_id),
                pinned: pinned_area(own),
                bookmarks: bookmark_tree(data),
                history: history_list(data),
                logins_owner: owner,
            }
        })
        .collect();
    let order = space_order(app, me);
    let rank = |id: &str| order.iter().position(|o| o == id).unwrap_or(order.len());
    profile_list.sort_by(|a, z| {
        rank(&a.sync_id)
            .cmp(&rank(&z.sync_id))
            .then_with(|| z.is_default.cmp(&a.is_default))
            .then_with(|| locale_compare(&a.name, &z.name))
            .then_with(|| js::order(&a.sync_id, &z.sync_id))
    });
    let owners: Vec<String> = profile_list
        .iter()
        .map(|p| p.logins_owner.clone())
        .collect();
    let (logins, logins_truncated) = view_logins(&owners, scopes);
    View {
        devices: device_list,
        profiles: profile_list,
        logins,
        logins_truncated,
        search: search_of(app),
        look: look_of(app),
    }
}
