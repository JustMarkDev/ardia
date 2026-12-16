use ardia_state::group_names::{Member, group_label};
use ardia_state::groups::TabGroup;
use ardia_state::shared_folders::BaseEntry;
use ardia_state::{BrowserState, ProfileId};
use ardia_ui::host_data::SharedFolderState;
use serde_json::{Value, json};

use super::kit::now;
use super::schema;
use super::table::{SocketMethod, method};
use crate::control_methods::eligible_kind;
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;

fn link_count(base: &[BaseEntry]) -> usize {
    base.iter()
        .map(|b| match b {
            BaseEntry::Link { .. } => 1,
            BaseEntry::Dir { children, .. } => link_count(children),
        })
        .sum()
}

fn groups_for<'a>(s: &'a BrowserState, profile: &ProfileId, key: &str) -> Vec<&'a TabGroup> {
    s.groups
        .values()
        .map(|g| g.as_ref())
        .filter(|g| {
            g.profile_id == *profile
                && g.pinned
                && g.parent_id.is_none()
                && g.pin_key() == key
                && eligible_kind(s, g.window_id.as_str()) == Some("normal")
        })
        .collect()
}

fn label(s: &BrowserState, g: &TabGroup) -> String {
    let tabs: Vec<_> = g
        .tab_ids
        .iter()
        .filter_map(|id| s.tab(id.as_str()))
        .collect();
    let members: Vec<Member> = tabs
        .iter()
        .map(|t| Member {
            url: &t.url,
            title: &t.title,
        })
        .collect();
    group_label(&g.name, &members)
}

fn state_of(state: &SharedFolderState) -> (&'static str, u32, Option<String>) {
    match state {
        SharedFolderState::Syncing => ("syncing", 0, None),
        SharedFolderState::Synced => ("synced", 0, None),
        SharedFolderState::Waiting(n) => ("waiting", *n, None),
        SharedFolderState::Paused => ("paused", 0, None),
        SharedFolderState::Missing => ("missing", 0, None),
        SharedFolderState::Error(e) => ("error", 0, Some(e.clone())),
    }
}

fn list(c: &AppCoordinator, _: u64, _: &Value) -> Result<Value, ControlError> {
    let Some(folders) = crate::sync_engine::ui_bridge::shared_folders(c) else {
        return Ok(json!([]));
    };
    let s = now(c);
    let rows = folders
        .statuses()
        .into_iter()
        .filter(|st| !st.profile_id.is_incognito() && s.profiles.contains_key(&st.profile_id))
        .map(|st| {
            let groups = groups_for(&s, &st.profile_id, &st.group_key);
            let bound = folders.bound(&st.profile_id, &st.group_key);
            let name = groups.first().map_or_else(
                || {
                    st.path
                        .split('/')
                        .rfind(|p| !p.is_empty())
                        .unwrap_or_default()
                        .to_owned()
                },
                |g| label(&s, g),
            );
            let (state, waiting, error) = state_of(&st.state);
            json!({
                "profile": st.profile_id,
                "key": st.group_key,
                "groups": groups.iter().map(|g| g.id.clone()).collect::<Vec<_>>(),
                "name": name,
                "path": st.path,
                "url": crate::shared_folders::file_url_of(&st.path),
                "links": bound.as_ref().map_or(0, |f| link_count(&f.base)),
                "state": state,
                "waiting": waiting,
                "error": error,
                "addedAt": st.added_at,
            })
        })
        .collect();
    Ok(Value::Array(rows))
}

pub const METHODS: &[SocketMethod] = &[method! {
    "sharedFolders.list", false, Now(list), "[{profile, key, groups, name, path, url, links, state, waiting, error, addedAt}]",
    "Sidebar folders backed by a folder on disk (shared through iCloud Drive or another synced folder), with their sync state",
    schema::empty()
}];
