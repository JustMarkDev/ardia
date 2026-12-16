use ardia_state::groups::TabGroup;
use ardia_state::{BrowserState, ProfileId};
use serde_json::{Value, json};

use super::kit::{now, page, profile_arg};
use super::schema;
use super::table::{SocketMethod, method};
use crate::control_methods::{eligible_kind, eligible_tab, last_focused_eligible, shown_page};
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;

pub const MAX_GROUP_TABS: usize = 200;
pub const MAX_GROUP_BYTES: usize = 768 * 1024;
pub const MAX_TAB_URL: usize = 2048;
pub const MAX_TAB_TITLE: usize = 512;

fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

fn cut(text: &str, max: usize) -> String {
    String::from_utf16_lossy(&text.encode_utf16().take(max).collect::<Vec<u16>>())
}

fn clipped_tab(id: &str, url: &str, title: &str, active: bool) -> Value {
    let mut clipped = Vec::new();
    if units(url) > MAX_TAB_URL {
        clipped.push("url");
    }
    if units(title) > MAX_TAB_TITLE {
        clipped.push("title");
    }
    let mut row = json!({
        "id": id,
        "url": cut(url, MAX_TAB_URL),
        "title": cut(title, MAX_TAB_TITLE),
        "active": active,
    });
    if !clipped.is_empty() {
        row["clipped"] = json!(clipped);
    }
    row
}

fn space_ids(s: &BrowserState) -> Vec<ProfileId> {
    s.profile_order
        .iter()
        .filter(|p| s.profiles.contains_key(*p) && !p.is_incognito())
        .cloned()
        .collect()
}

fn group_window_ok(s: &BrowserState, g: &TabGroup) -> bool {
    eligible_kind(s, g.window_id.as_str()).is_some() && !g.profile_id.is_incognito()
}

fn space_row(s: &BrowserState, profile: &ProfileId, focused: Option<&ProfileId>) -> Value {
    let Some(p) = s.profiles.get(profile) else {
        return Value::Null;
    };
    let tabs: Vec<_> = s
        .tabs
        .values()
        .filter(|t| t.profile_id == *profile && eligible_tab(s, t.id.as_str()))
        .collect();
    let groups = s
        .groups
        .values()
        .filter(|g| g.profile_id == *profile && group_window_ok(s, g))
        .count();
    let windows: Vec<&str> = s
        .window_order
        .iter()
        .filter(|w| eligible_kind(s, w.as_str()).is_some())
        .filter(|w| {
            s.window(w.as_str())
                .is_some_and(|w| w.profile_id == *profile)
        })
        .map(|w| w.as_str())
        .collect();
    json!({
        "id": profile,
        "name": p.name,
        "profileId": profile,
        "color": serde_json::to_value(&p.color).unwrap_or(Value::Null),
        "icon": p.icon,
        "active": focused == Some(profile),
        "default": s.settings.default_profile_id == profile.as_str(),
        "windowIds": windows,
        "tabCount": tabs.len(),
        "pinnedCount": tabs.iter().filter(|t| t.pin.is_some()).count(),
        "groupCount": groups,
    })
}

fn list(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let focused =
        last_focused_eligible(&s).and_then(|w| s.window(w.as_str()).map(|w| w.profile_id.clone()));
    let rows = space_ids(&s)
        .iter()
        .map(|id| space_row(&s, id, focused.as_ref()))
        .collect();
    Ok(page(rows, p))
}

fn group_row(s: &BrowserState, g: &TabGroup) -> Value {
    let members: Vec<&ardia_state::TabId> = g
        .tab_ids
        .iter()
        .filter(|t| {
            s.tab(t.as_str())
                .is_some_and(|tab| tab.window_id == g.window_id)
                && eligible_tab(s, t.as_str())
        })
        .collect();
    let active = s
        .window(g.window_id.as_str())
        .and_then(|w| w.active_tab_ids.get(&g.profile_id))
        .filter(|id| {
            s.tab(id.as_str())
                .is_some_and(|t| t.window_id == g.window_id)
        })
        .cloned();
    let mut tabs = Vec::new();
    let mut bytes = 0;
    for id in members.iter().take(MAX_GROUP_TABS) {
        let Some(tab) = s.tab(id.as_str()) else {
            continue;
        };
        let (url, title) = shown_page(tab);
        let row = clipped_tab(id.as_str(), &url, &title, active.as_ref() == Some(*id));
        let size = row.to_string().len() * 2 + 2;
        if bytes + size > MAX_GROUP_BYTES {
            break;
        }
        bytes += size;
        tabs.push(row);
    }
    let shown: Vec<Value> = tabs.iter().map(|r| r["id"].clone()).collect();
    let mut out = json!({
        "id": g.id,
        "title": cut(&g.name, MAX_TAB_TITLE),
        "color": g.color,
        "icon": g.icon,
        "spaceId": g.profile_id,
        "windowId": g.window_id,
        "collapsed": g.collapsed,
        "pinned": g.pinned,
        "parentId": g.parent_id,
        "tabIds": shown,
        "tabs": tabs,
    });
    if members.len() > shown.len() {
        out["truncated"] = json!(true);
        out["tabCount"] = json!(members.len());
    }
    out
}

fn tab_groups(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let space = match p.get("space") {
        Some(v) => Some(profile_arg(&s, Some(v))?),
        None => None,
    };
    let rank = |w: &ardia_state::WindowId| s.window_order.iter().position(|x| x == w).unwrap_or(0);
    let mut groups: Vec<&TabGroup> = s
        .groups
        .values()
        .map(|g| g.as_ref())
        .filter(|g| group_window_ok(&s, g) && space.as_ref().is_none_or(|p| g.profile_id == *p))
        .collect();
    groups.sort_by_key(|g| (rank(&g.window_id), g.created_at));
    let rows = groups.into_iter().map(|g| group_row(&s, g)).collect();
    Ok(page(rows, p))
}

pub const METHODS: &[SocketMethod] = &[
    method! {
        "spaces.list", false, Now(list), "{items: [{id, name, profileId, color, icon, active, default, windowIds, tabCount, pinnedCount, groupCount}], total, nextOffset}",
        "Spaces: each profile's tabs, with how many tabs, pinned tabs and groups it holds and whether the last focused window shows it",
        schema::obj(json!({
            "limit": schema::int("At most this many spaces (default 100)", Some(1), Some(1000)),
            "offset": schema::int("Skip this many spaces first (default 0)", Some(0), None)
        }), &[])
    },
    method! {
        "tabGroups.list", false, Now(tab_groups), "{items: [{id, title, color, icon, spaceId, windowId, collapsed, pinned, parentId, tabIds, tabs: [{id, url, title, active, clipped?}], truncated?}], total, nextOffset}",
        "Tab groups in regular windows, with their tabs in order (at most 200 per group and about 768 KiB of them, URLs cut at 2,048 characters and titles at 512, named in clipped; a group cut short says truncated and tabCount); private windows are left out",
        schema::obj(json!({
            "space": schema::id("A space id from spaces.list (a profile id); every space when left out"),
            "limit": schema::int("At most this many groups (default 100)", Some(1), Some(1000)),
            "offset": schema::int("Skip this many groups first (default 0)", Some(0), None)
        }), &[])
    },
];
