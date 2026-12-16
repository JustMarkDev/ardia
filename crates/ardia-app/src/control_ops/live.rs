use std::sync::Arc;

use ardia_state::live::query::{PullRequestQuery, UnknownTerm};
use ardia_state::live::{
    FolderState, LiveCommand, LiveFolder, LiveFolderKind, LiveItem, LiveSourceId, LiveState,
};
use serde_json::{Map, Value, json};

use super::kit::{
    ANY_WINDOW, PAGE_BYTE_BUDGET, bad, didnt, expect, failed, no_window, now, or_done, page,
    profile_arg, refused, shown, window_or_focused,
};
use super::schema;
use super::table::{Done, SocketMethod, method};
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;
use crate::live::LiveHub;

const MAX_NAME: usize = 200;
const MAX_QUERY: usize = 1000;

fn hub() -> Result<&'static Arc<LiveHub>, ControlError> {
    crate::live::hub()
        .ok_or_else(|| failed("Live folders haven't started yet; try again in a moment."))
}

fn sources_of(kind: LiveFolderKind) -> &'static [LiveSourceId] {
    match kind {
        LiveFolderKind::PullRequests => &[LiveSourceId::Github, LiveSourceId::Bitbucket],
        LiveFolderKind::Documents => &[
            LiveSourceId::Notion,
            LiveSourceId::Confluence,
            LiveSourceId::Gdrive,
        ],
    }
}

fn keys(sources: &[LiveSourceId]) -> Vec<&'static str> {
    sources.iter().map(|s| s.key()).collect()
}

fn folder_of(l: &LiveState, value: Option<&Value>) -> Result<LiveFolder, ControlError> {
    value
        .and_then(Value::as_str)
        .and_then(|id| l.folders.get(id))
        .filter(|f| !ardia_state::ProfileId::new(f.profile_id.as_str()).is_incognito())
        .cloned()
        .ok_or_else(|| no_window(format!("There's no live folder {}.", shown(value))))
}

fn state_name(state: FolderState) -> &'static str {
    match state {
        FolderState::Initializing | FolderState::Idle => "idle",
        FolderState::Updating => "updating",
        FolderState::Error => "error",
    }
}

fn folder_row(l: &LiveState, f: &LiveFolder) -> Value {
    let whole = serde_json::to_value(f).unwrap_or_default();
    let field = |k: &str| whole.get(k).cloned().unwrap_or(Value::Null);
    let status = l.status.get(&f.id).map_or_else(
        || json!({ "state": "idle", "lastFetch": null, "error": null }),
        |s| {
            json!({
                "state": state_name(s.state),
                "lastFetch": s.last_fetch,
                "error": s.error.as_ref().map(|e| json!({
                    "kind": serde_json::to_value(e.kind).unwrap_or_default(),
                    "message": e.message,
                    "source": e.source.key(),
                })),
            })
        },
    );
    let count = |m: usize| json!(m);
    json!({
        "id": f.id,
        "profile": f.profile_id,
        "kind": field("kind"),
        "name": f.name,
        "icon": f.icon,
        "color": f.color.clone().unwrap_or(Value::Null),
        "collapsed": f.collapsed,
        "sources": keys(&f.sources),
        "filters": field("filters"),
        "query": f.query,
        "groupStacks": f.group_stacks,
        "showCompleted": f.show_completed,
        "hiddenRepos": f.hidden_repos,
        "showNewRepos": f.show_new_repos,
        "status": status,
        "items": count(l.items.get(&f.id).map_or(0, Vec::len)),
        "unread": count(l.unread.get(&f.id).map_or(0, Vec::len)),
        "hidden": count(l.hidden.get(&f.id).map_or(0, Vec::len)),
        "createdAt": f.created_at,
    })
}

fn row_now(id: &str) -> Result<Value, ControlError> {
    let l = hub()?.snapshot();
    let f = folder_of(&l, Some(&json!(id)))?;
    Ok(folder_row(&l, &f))
}

fn list(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let profile = match p.get("profile") {
        Some(v) => Some(profile_arg(&now(c), Some(v))?),
        None => None,
    };
    let l = hub()?.snapshot();
    let folders: Vec<Value> = l
        .folder_order
        .iter()
        .filter_map(|id| l.folders.get(id))
        .filter(|f| !ardia_state::ProfileId::new(f.profile_id.as_str()).is_incognito())
        .filter(|f| profile.as_ref().is_none_or(|p| p.as_str() == f.profile_id))
        .map(|f| folder_row(&l, f))
        .collect();
    let accounts: Map<String, Value> = l
        .accounts
        .iter()
        .map(|(source, a)| {
            (
                source.key().to_owned(),
                json!({ "login": a.login, "name": a.name, "connectedAt": a.connected_at }),
            )
        })
        .collect();
    Ok(json!({ "folders": folders, "accounts": accounts }))
}

fn sendable(item: &LiveItem) -> Value {
    let whole = serde_json::to_value(item).unwrap_or_default();
    if whole.to_string().len() <= PAGE_BYTE_BUDGET / 2 {
        return whole;
    }
    json!({ "id": item.id, "source": item.source.key(), "oversized": true })
}

fn items(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let l = hub()?.snapshot();
    let f = folder_of(&l, p.get("folder"))?;
    let done = l.completed.get(&f.id).cloned().unwrap_or_default();
    let completed: std::collections::HashSet<String> =
        done.iter().map(|d| d.item.id.clone()).collect();
    let unread: std::collections::HashSet<String> = l
        .unread
        .get(&f.id)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .collect();
    let mut seen = std::collections::HashSet::new();
    let mut rows = Vec::new();
    let listed = l.items.get(&f.id).cloned().unwrap_or_default();
    let hidden = l.hidden.get(&f.id).cloned().unwrap_or_default();
    for (shown, item) in listed
        .iter()
        .map(|i| ("listed", i))
        .chain(hidden.iter().map(|i| ("hidden", i)))
        .filter(|(_, i)| !completed.contains(&i.id))
    {
        if seen.insert(item.id.clone()) {
            rows.push(json!({ "item": sendable(item), "shown": shown, "unread": unread.contains(&item.id), "completed": null }));
        }
    }
    for d in &done {
        if seen.insert(d.item.id.clone()) {
            rows.push(json!({
                "item": sendable(&d.item),
                "shown": "completed",
                "unread": unread.contains(&d.item.id),
                "completed": { "state": serde_json::to_value(d.state).unwrap_or_default(), "at": d.at },
            }));
        }
    }
    let _ = c;
    Ok(page(rows, p))
}

fn kind_of(p: &Value) -> LiveFolderKind {
    if p.get("kind").and_then(Value::as_str) == Some("documents") {
        LiveFolderKind::Documents
    } else {
        LiveFolderKind::PullRequests
    }
}

fn sources_for(
    l: &LiveState,
    kind: LiveFolderKind,
    given: Option<&Value>,
) -> Result<Vec<LiveSourceId>, ControlError> {
    let allowed = sources_of(kind);
    let Some(given) = given else {
        let connected = l.connected_sources(kind);
        if connected.is_empty() {
            return Err(refused(format!(
                "No {} account is connected; connect one in Settings › Automations first.",
                keys(allowed).join(" or ")
            )));
        }
        return Ok(connected);
    };
    let mut sources: Vec<LiveSourceId> = Vec::new();
    let mut wrong: Vec<String> = Vec::new();
    for key in given
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        match LiveSourceId::ALL.iter().find(|s| s.key() == key) {
            Some(s) if allowed.contains(s) => {
                if !sources.contains(s) {
                    sources.push(*s);
                }
            }
            _ => {
                if !wrong.iter().any(|w| w == key) {
                    wrong.push(key.to_owned());
                }
            }
        }
    }
    if !wrong.is_empty() {
        let kind_key = serde_json::to_value(kind).unwrap_or_default();
        return Err(bad(format!(
            "A {} folder takes {}, not {}.",
            kind_key.as_str().unwrap_or_default(),
            keys(allowed).join(", "),
            wrong.join(", ")
        )));
    }
    let connected: Vec<LiveSourceId> = l.connected_sources(kind);
    let off: Vec<&str> = sources
        .iter()
        .filter(|s| !connected.contains(s))
        .map(|s| s.key())
        .collect();
    if !off.is_empty() {
        let verb = if off.len() == 1 { "isn't" } else { "aren't" };
        return Err(refused(format!(
            "{} {verb} connected; connect in Settings › Automations first.",
            off.join(", ")
        )));
    }
    Ok(sources)
}

fn name_of(value: &Value) -> Result<String, ControlError> {
    let name = value.as_str().unwrap_or_default().trim().to_owned();
    if name.is_empty() || name.encode_utf16().count() > MAX_NAME {
        return Err(bad(format!("name is 1 to {MAX_NAME} characters.")));
    }
    Ok(name)
}

fn create(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let profile = profile_arg(&now(c), p.get("profile"))?;
    let kind = kind_of(p);
    let name = p.get("name").map(name_of).transpose()?;
    let hub = hub()?;
    let sources = sources_for(&hub.snapshot(), kind, p.get("sources"))?;
    let id = hub.new_folder_id();
    let at = crate::live::now_ms();
    let made = hub.update(true, |s| {
        let id = s.create_folder(id, profile.as_str(), kind, Some(sources), at);
        if let Some(name) = name {
            s.update_folder(&id, |f| f.name = name);
        }
        id
    });
    expect(
        hub.snapshot().folders.contains_key(&made),
        "the live folder wasn't made.",
    )?;
    hub.command(LiveCommand::Refresh {
        folder: made.clone(),
        manual: false,
    });
    row_now(&made)
}

fn query_for(kind: LiveFolderKind, value: &Value) -> Result<String, ControlError> {
    if kind != LiveFolderKind::PullRequests {
        return Err(bad("only a pull request folder takes a query."));
    }
    let Some(query) = value.as_str().map(str::trim) else {
        return Err(bad(
            "query is text in GitHub's search syntax, or \"\" for all.",
        ));
    };
    if query.chars().count() > MAX_QUERY {
        return Err(bad(format!("query is at most {MAX_QUERY} characters.")));
    }
    PullRequestQuery::parse(query).map_err(|UnknownTerm(term)| {
        bad(format!(
            "\"{term}\" isn't a filter Ardia knows. Use draft:, org:, user:, repo: and author:, with - in front to leave matches out."
        ))
    })?;
    Ok(query.to_owned())
}

fn update(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let hub = hub()?;
    let l = hub.snapshot();
    let f = folder_of(&l, p.get("folder"))?;
    let mut commands = Vec::new();
    if let Some(name) = p.get("name") {
        commands.push(LiveCommand::Rename {
            folder: f.id.clone(),
            name: name_of(name)?,
        });
    }
    if let Some(icon) = p.get("icon") {
        commands.push(LiveCommand::SetIcon {
            folder: f.id.clone(),
            icon: icon.as_str().map(str::to_owned),
        });
    }
    if let Some(color) = p.get("color") {
        commands.push(LiveCommand::SetColor {
            folder: f.id.clone(),
            color: (!color.is_null()).then(|| color.clone()),
        });
    }
    if let Some(collapsed) = p.get("collapsed").and_then(Value::as_bool) {
        commands.push(LiveCommand::SetCollapsed {
            folder: f.id.clone(),
            collapsed,
        });
    }
    let filters = match p.get("filters") {
        Some(given) => {
            let mut merged = serde_json::to_value(f.filters).unwrap_or_default();
            if let (Some(m), Some(g)) = (merged.as_object_mut(), given.as_object()) {
                for (k, v) in g {
                    m.insert(k.clone(), v.clone());
                }
            }
            Some(serde_json::from_value(merged).map_err(|e| bad(e.to_string()))?)
        }
        None => None,
    };
    if let Some(query) = p.get("query") {
        commands.push(LiveCommand::SetQuery {
            folder: f.id.clone(),
            query: query_for(f.kind, query)?,
        });
    }
    let sources = match p.get("sources") {
        Some(given) => Some(sources_for(&l, f.kind, Some(given))?),
        None => None,
    };
    let group_stacks = p.get("groupStacks").and_then(Value::as_bool);
    let show_completed = p.get("showCompleted").and_then(Value::as_bool);
    if filters.is_some() || sources.is_some() || group_stacks.is_some() || show_completed.is_some()
    {
        commands.push(LiveCommand::SetOptions {
            folder: f.id.clone(),
            group_stacks,
            show_completed,
            filters,
            sources,
        });
    }
    if commands.is_empty() {
        return Err(bad("live.update needs something to change."));
    }
    for command in commands {
        hub.command(command);
    }
    let _ = c;
    row_now(&f.id)
}

fn remove(_: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let hub = hub()?;
    let f = folder_of(&hub.snapshot(), p.get("folder"))?;
    hub.command(LiveCommand::RemoveFolder { folder: f.id });
    Ok(json!({ "ok": true }))
}

fn refresh(c: &AppCoordinator, connection: u64, p: Value, done: Done) {
    let hub = or_done!(hub(), done);
    let f = or_done!(folder_of(&hub.snapshot(), p.get("folder")), done);
    hub.command(LiveCommand::Refresh {
        folder: f.id.clone(),
        manual: true,
    });
    let weak = c.weak();
    c.spawn(async move {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            let busy = hub
                .snapshot()
                .status
                .get(&f.id)
                .is_some_and(|s| s.state == FolderState::Updating);
            if !busy || std::time::Instant::now() >= until {
                break;
            }
            let _ = crate::content_blocker::delay(std::time::Duration::from_millis(100)).await;
        }
        let serving = weak
            .upgrade()
            .is_some_and(|c| c.program_control_on() && (connection == 0 || c.control_connection_live(connection)));
        if !serving {
            return done(Err(failed(
                "Control was turned off during the refresh. The folder's hidden items were already shown again; nothing else changed.",
            )));
        }
        let l = hub.snapshot();
        let row = l.folders.get(&f.id).map_or_else(|| folder_row(&l, &f), |now| folder_row(&l, now));
        done(Ok(row));
    });
}

fn id_list(p: &Value) -> Option<Vec<String>> {
    p.get("items").and_then(Value::as_array).map(|list| {
        list.iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    })
}

fn hide(_: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let hub = hub()?;
    let l = hub.snapshot();
    let f = folder_of(&l, p.get("folder"))?;
    let wanted = id_list(p).unwrap_or_default();
    let shown_now: Vec<&LiveItem> = l
        .items
        .get(&f.id)
        .map(|v| v.iter().collect())
        .unwrap_or_default();
    let mut missing: Vec<&str> = Vec::new();
    for w in &wanted {
        if !shown_now.iter().any(|i| i.id == *w) && !missing.contains(&w.as_str()) {
            missing.push(w);
        }
    }
    if !missing.is_empty() {
        let verb = if missing.len() == 1 {
            "isn't"
        } else {
            "aren't"
        };
        return Err(no_window(format!(
            "{} {verb} shown in that folder.",
            missing.join(", ")
        )));
    }
    hub.command(LiveCommand::HideItems {
        folder: f.id.clone(),
        items: wanted,
    });
    row_now(&f.id)
}

fn unhide(_: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let hub = hub()?;
    let f = folder_of(&hub.snapshot(), p.get("folder"))?;
    hub.update(true, |s| s.unhide(&f.id));
    row_now(&f.id)
}

fn mark_read(_: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let hub = hub()?;
    let f = folder_of(&hub.snapshot(), p.get("folder"))?;
    hub.command(LiveCommand::MarkRead {
        folder: f.id.clone(),
        items: id_list(p),
    });
    row_now(&f.id)
}

fn repo_shaped(repo: &str) -> bool {
    let Some((source, rest)) = repo.split_once(':') else {
        return false;
    };
    !source.is_empty()
        && source.bytes().all(|b| b.is_ascii_lowercase())
        && !rest.is_empty()
        && !rest.chars().any(char::is_whitespace)
}

fn set_repo_hidden(_: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let hub = hub()?;
    let f = folder_of(&hub.snapshot(), p.get("folder"))?;
    if f.kind != LiveFolderKind::PullRequests {
        return Err(bad("Only pull request folders filter by repository."));
    }
    let repo = p["repo"].as_str().unwrap_or_default();
    if !repo_shaped(repo) {
        return Err(bad(
            "repo is source:owner/name, like github:ardia-browser/ardia.",
        ));
    }
    let hidden = p["hidden"].as_bool().unwrap_or(false);
    hub.command(LiveCommand::SetRepoHidden {
        folder: f.id.clone(),
        repo: repo.to_owned(),
        hidden,
    });
    if !hidden {
        hub.command(LiveCommand::Refresh {
            folder: f.id.clone(),
            manual: false,
        });
    }
    row_now(&f.id)
}

fn open(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let hub = hub()?;
    let l = hub.snapshot();
    let f = folder_of(&l, p.get("folder"))?;
    let item_id = p["item"].as_str().unwrap_or_default().to_owned();
    if l.folder_item(&f.id, &item_id).is_none()
        && !l
            .completed
            .get(&f.id)
            .is_some_and(|d| d.iter().any(|d| d.item.id == item_id))
    {
        return Err(no_window(format!(
            "There's no item {} in that folder.",
            shown(p.get("item"))
        )));
    }
    let s = now(c);
    let w = window_or_focused(&s, p.get("window"), ANY_WINDOW)?;
    if w.profile_id.as_str() != f.profile_id {
        return Err(bad("That window shows another profile than the folder's."));
    }
    let before: std::collections::HashSet<ardia_state::TabId> = s.tabs.keys().cloned().collect();
    hub.command(LiveCommand::OpenItem {
        window: w.id.clone(),
        folder: f.id,
        item: item_id,
        background: p.get("background").and_then(Value::as_bool) == Some(true),
    });
    let after = now(c);
    let tab = after
        .window(w.id.as_str())
        .and_then(|win| win.tab_ids.iter().find(|t| !before.contains(*t)).cloned());
    let Some(tab) = tab else {
        return Err(didnt("the tab didn't open."));
    };
    Ok(json!({ "tab": tab, "window": w.id }))
}

fn sources_schema(description: &str) -> Value {
    json!({
        "type": "array",
        "items": schema::one_of(&["github", "bitbucket", "notion", "confluence", "gdrive"], "A connected source"),
        "minItems": 1,
        "maxItems": 3,
        "description": description
    })
}

fn folder_params() -> Value {
    schema::obj(
        json!({ "folder": schema::id("A live folder id from live.list") }),
        &["folder"],
    )
}

pub const METHODS: &[SocketMethod] = &[
    method! {
        "live.list", false, Now(list), "{folders: [{id, profile, kind, name, sources, filters, status, items, unread, hidden, …}], accounts}",
        "Live folders (pull requests, documents) with their status and counts, and the connected accounts",
        schema::obj(json!({
            "profile": schema::text("Only this profile's folders; every profile's when left out")
        }), &[])
    },
    method! {
        "live.items", false, Now(items), "{items: [{item, shown, unread, completed}], total, nextOffset}",
        "A live folder's items, a page at a time: listed, then hidden, then recently completed, each with whether it's unread",
        schema::obj(json!({
            "folder": schema::id("A live folder id from live.list"),
            "limit": schema::page_limit(),
            "offset": schema::page_offset()
        }), &["folder"])
    },
    method! {
        "live.create", true, Now(create), "{id, profile, kind, name, sources, filters, status, items, unread, hidden, …}",
        "Make a live folder in a profile's sidebar; it fetches at once",
        schema::obj(json!({
            "profile": schema::profile(),
            "kind": schema::one_of(&["pullRequests", "documents"], "pullRequests or documents"),
            "sources": sources_schema("Connected sources; all connected ones of its kind when left out, refused when none is"),
            "name": schema::text("Its name")
        }), &["kind"])
    },
    method! {
        "live.update", true, Now(update), "{id, profile, kind, name, sources, filters, status, items, unread, hidden, …}",
        "Rename a live folder or change its icon, colour, sources, filters and options",
        schema::obj(json!({
            "folder": schema::id("A live folder id from live.list"),
            "name": schema::text("Its name"),
            "icon": {"type": ["string", "null"], "description": "An SF Symbol name or emoji; null for the default"},
            "color": {"type": ["string", "null"], "enum": ["none", "grey", "blue", "red", "yellow", "green", "pink", "purple", "cyan", "orange", null], "description": "Its colour; null for the default"},
            "collapsed": schema::bool("Folded in the sidebar"),
            "sources": sources_schema("Connected sources of its kind"),
            "filters": schema::obj(json!({
                "authored": schema::bool("Pull requests you opened"),
                "reviewRequests": schema::bool("Reviews asked of you")
            }), &[]),
            "query": {"type": "string", "maxLength": MAX_QUERY, "description": "Which pull requests to list, in GitHub's search syntax: draft:, org:, user:, repo: and author:, with - in front to leave matches out; empty for all"},
            "groupStacks": schema::bool("Group stacked pull requests"),
            "showCompleted": schema::bool("Show merged, closed and reviewed items for a while")
        }), &["folder"])
    },
    method! {
        "live.remove", true, Now(remove), "{ok}",
        "Delete a live folder and close the tabs opened from it",
        folder_params()
    },
    method! {
        "live.refresh", true, Later(refresh), "{id, profile, kind, name, sources, filters, status, items, unread, hidden, …}",
        "Fetch a live folder now, bringing back the items hidden in it",
        folder_params()
    },
    method! {
        "live.hide", true, Now(hide), "{id, profile, kind, name, sources, filters, status, items, unread, hidden, …}",
        "Hide items from a live folder until it's refreshed by hand",
        schema::obj(json!({
            "folder": schema::id("A live folder id from live.list"),
            "items": schema::ids("Item ids from live.items", 200)
        }), &["folder", "items"])
    },
    method! {
        "live.unhide", true, Now(unhide), "{id, profile, kind, name, sources, filters, status, items, unread, hidden, …}",
        "Show a live folder's hidden items again",
        folder_params()
    },
    method! {
        "live.markRead", true, Now(mark_read), "{id, profile, kind, name, sources, filters, status, items, unread, hidden, …}",
        "Mark a live folder's items read; all of them when items is left out",
        schema::obj(json!({
            "folder": schema::id("A live folder id from live.list"),
            "items": schema::ids("Item ids from live.items", 200)
        }), &["folder"])
    },
    method! {
        "live.setRepoHidden", true, Now(set_repo_hidden), "{id, profile, kind, name, sources, filters, status, items, unread, hidden, …}",
        "Hide or show a repository's pull requests in a folder",
        schema::obj(json!({
            "folder": schema::id("A live folder id from live.list"),
            "repo": schema::text("source:owner/name, like github:ardia-browser/ardia"),
            "hidden": schema::bool("Hidden")
        }), &["folder", "repo", "hidden"])
    },
    method! {
        "live.open", true, Now(open), "{tab, window}",
        "Open a live folder's item as a tab in a window showing its profile",
        schema::obj(json!({
            "folder": schema::id("A live folder id from live.list"),
            "item": schema::id("An item id from live.items"),
            "window": schema::id("A window id from windows; the focused one when left out"),
            "background": schema::bool("Open without switching to it")
        }), &["folder", "item"])
    },
];

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_query_from_the_socket_is_trimmed_bounded_and_text_only() {
        let given = |value: Value| {
            query_for(LiveFolderKind::PullRequests, &value).map_err(|error| error.message)
        };
        assert_eq!(
            given(json!("  draft:false  ")),
            Ok("draft:false".to_owned())
        );
        assert_eq!(given(json!("")), Ok(String::new()));
        assert!(given(json!(null)).is_err());
        assert!(given(json!(["draft:false"])).is_err());
        assert!(given(json!("label:bug")).is_err_and(|message| message.contains("label:bug")));
        let at_most = "draft:true ".repeat(MAX_QUERY / 11) + "org:a";
        assert!(at_most.chars().count() <= MAX_QUERY);
        assert!(given(json!(at_most)).is_ok());
        let over = "draft:true ".repeat(MAX_QUERY / 11 + 2);
        assert!(given(json!(over)).is_err_and(|message| message.contains("at most")));
        assert!(query_for(LiveFolderKind::Documents, &json!("")).is_err());
    }
}
