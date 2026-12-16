use std::sync::Arc;

use ardia_state::actions::{Action, ProfilePatch};
use ardia_state::{BrowserState, ProfileId};
use ardia_theme::ProfileColor;
use ardia_theme::profile_theme::ProfileTheme;
use serde_json::{Value, json};

use super::kit::{act, bad, didnt, expect, failed, now, or_done, profile_arg, refused};
use super::schema;
use super::table::{Done, SocketMethod, method};
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;

fn row(s: &BrowserState, id: &ProfileId) -> Value {
    let Some(p) = s.profiles.get(id) else {
        return Value::Null;
    };
    let engine = s.engine_profile(id);
    let shares: Vec<&ProfileId> = s
        .profile_order
        .iter()
        .filter(|other| *other != id && s.engine_profile(other) == engine)
        .collect();
    json!({
        "id": id,
        "name": p.name,
        "color": serde_json::to_value(&p.color).unwrap_or(Value::Null),
        "icon": p.icon,
        "theme": p.theme.as_ref().and_then(|t| serde_json::to_value(t.as_ref()).ok()).unwrap_or(Value::Null),
        "default": s.settings.default_profile_id == id.as_str(),
        "sharesDataWith": shares,
        "shareTopApps": p.share_top_apps,
        "syncTabs": p.sync_tabs,
        "pinnedCollapsed": p.pinned_collapsed.unwrap_or(false),
        "createdAt": p.created_at,
    })
}

fn rows(s: &BrowserState) -> Vec<Value> {
    s.profile_order
        .iter()
        .filter(|id| s.profiles.contains_key(*id) && !id.is_incognito())
        .map(|id| row(s, id))
        .collect()
}

fn list(c: &AppCoordinator, _: u64, _: &Value) -> Result<Value, ControlError> {
    Ok(Value::Array(rows(&now(c))))
}

fn containers(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let profile = profile_arg(&s, p.get("profile"))?;
    let listed = s.profiles.get(&profile).map_or_else(Vec::new, |owner| {
        owner
            .containers
            .iter()
            .map(|container| {
                json!({
                    "id": container.id.as_str(),
                    "name": container.name,
                    "color": serde_json::to_value(&container.color).unwrap_or(Value::Null),
                    "icon": container.icon,
                })
            })
            .collect()
    });
    Ok(json!({ "profile": profile.as_str(), "containers": listed }))
}

pub(super) fn is_name(value: Option<&Value>) -> bool {
    value
        .and_then(Value::as_str)
        .is_some_and(|n| !n.trim().is_empty() && n.encode_utf16().count() <= 200)
}

fn color_param(p: &Value) -> Option<ProfileColor> {
    p.get("color")
        .and_then(Value::as_str)
        .and_then(ProfileColor::from_key)
}

fn create(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    if !is_name(p.get("name")) {
        return Err(bad("name is 1 to 200 characters."));
    }
    let s = now(c);
    let share_with = match p.get("shareDataWith") {
        Some(v) => Some(profile_arg(&s, Some(v))?),
        None => None,
    };
    let before: std::collections::HashSet<ProfileId> = s.profiles.keys().cloned().collect();
    act(
        c,
        Action::CreateProfile {
            name: p["name"].as_str().unwrap_or_default().trim().to_owned(),
            color: color_param(p),
            icon: p.get("icon").and_then(Value::as_str).map(str::to_owned),
        },
    )?;
    let after = now(c);
    let made = after
        .profile_order
        .iter()
        .find(|id| !before.contains(*id))
        .cloned();
    let Some(made) = made else {
        return Err(didnt("the profile wasn't made."));
    };
    if let Some(with) = share_with {
        act(
            c,
            Action::ShareProfileData {
                profile: made.clone(),
                with,
            },
        )?;
    }
    if p.get("shareTopApps").and_then(Value::as_bool) == Some(true) {
        act(
            c,
            Action::UpdateProfile {
                profile: made.clone(),
                patch: ProfilePatch {
                    share_top_apps: Some(true),
                    ..ProfilePatch::default()
                },
            },
        )?;
    }
    Ok(row(&now(c), &made))
}

fn update(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let id = profile_arg(&s, p.get("profile"))?;
    if p.get("name").is_some() && !is_name(p.get("name")) {
        return Err(bad("name is 1 to 200 characters."));
    }
    let patch = ProfilePatch {
        name: p
            .get("name")
            .and_then(Value::as_str)
            .map(|n| n.trim().to_owned()),
        icon: p.get("icon").map(|v| v.as_str().map(str::to_owned)),
        pinned_collapsed: p.get("pinnedCollapsed").and_then(Value::as_bool),
        share_top_apps: p.get("shareTopApps").and_then(Value::as_bool),
        ..ProfilePatch::default()
    };
    let touched = patch.name.is_some()
        || patch.icon.is_some()
        || patch.pinned_collapsed.is_some()
        || patch.share_top_apps.is_some();
    let sync_tabs = p.get("syncTabs").and_then(Value::as_bool);
    if !touched && sync_tabs.is_none() {
        return Err(bad(
            "profiles.update needs name, icon, pinnedCollapsed, shareTopApps or syncTabs.",
        ));
    }
    if touched {
        act(
            c,
            Action::UpdateProfile {
                profile: id.clone(),
                patch,
            },
        )?;
    }
    if let Some(on) = sync_tabs
        && now(c).profiles.get(&id).is_some_and(|p| p.sync_tabs != on)
    {
        c.write_profile_tabs_synced(id.clone(), on);
    }
    Ok(row(&now(c), &id))
}

fn is_hex_colour(text: &str) -> bool {
    text.len() == 7 && text.starts_with('#') && text[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

fn set_look(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let id = profile_arg(&s, p.get("profile"))?;
    let theme: Option<Option<Arc<ProfileTheme>>> = match p.get("theme") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::String(hex)) => {
            let colour = is_hex_colour(hex)
                .then(|| ardia_theme::RgbaColor::parse(hex))
                .flatten()
                .ok_or_else(|| bad("theme is a #rrggbb colour, a theme object, or null."))?;
            Some(Some(Arc::new(
                ardia_ui::theme_editor::preset_starting_theme(colour),
            )))
        }
        Some(object) => Some(Some(Arc::new(ProfileTheme::sanitize(object).ok_or_else(
            || bad("That theme object isn't one Ardia reads (profiles.list shows the shape)."),
        )?))),
    };
    let color = color_param(p);
    if color.is_none() && theme.is_none() {
        return Err(bad("profiles.setLook needs color or theme."));
    }
    if let Some(color) = color {
        act(
            c,
            Action::UpdateProfile {
                profile: id.clone(),
                patch: ProfilePatch {
                    color: Some(color),
                    theme: Some(None),
                    ..ProfilePatch::default()
                },
            },
        )?;
    }
    if let Some(theme) = theme {
        act(
            c,
            Action::UpdateProfile {
                profile: id.clone(),
                patch: ProfilePatch {
                    theme: Some(theme),
                    ..ProfilePatch::default()
                },
            },
        )?;
    }
    Ok(row(&now(c), &id))
}

fn reorder(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let given: Vec<String> = p
        .get("profiles")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let own: Vec<&ProfileId> = s
        .profile_order
        .iter()
        .filter(|p| !p.is_incognito())
        .collect();
    let complete =
        given.len() == own.len() && own.iter().all(|p| given.iter().any(|g| g == p.as_str()));
    if !complete {
        let listed: Vec<&str> = own.iter().map(|p| p.as_str()).collect();
        return Err(bad(format!(
            "profiles lists every profile once: {}.",
            listed.join(", ")
        )));
    }
    act(
        c,
        Action::ReorderProfiles {
            order: given.iter().map(|g| ProfileId::new(g.as_str())).collect(),
        },
    )?;
    Ok(Value::Array(rows(&now(c))))
}

fn set_default(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let id = profile_arg(&s, p.get("profile"))?;
    act(
        c,
        Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("defaultProfileId", id.as_str()),
            from_sync: false,
        },
    )?;
    expect(
        now(c).settings.default_profile_id == id.as_str(),
        "the default didn't change.",
    )?;
    Ok(row(&now(c), &id))
}

fn has_bound_folders(c: &AppCoordinator, id: &ProfileId) -> bool {
    let Some(folders) = crate::sync_engine::ui_bridge::shared_folders(c) else {
        return false;
    };
    let s = now(c);
    s.groups.keys().any(|g| {
        crate::shared_folders::shared_group_of(&s, &folders, g).is_some_and(|(p, _, _)| p == *id)
    })
}

fn delete(c: &AppCoordinator, connection: u64, p: Value, done: Done) {
    let s = now(c);
    let id = or_done!(profile_arg(&s, p.get("profile")), done);
    if s.profile_order.len() <= 1 {
        return done(Err(refused("That's the only profile.")));
    }
    if has_bound_folders(c, &id) {
        return done(Err(refused(format!(
            "Profile {id} has groups synced to shared folders; {}, so it can be deleted only from the sidebar.",
            crate::control_apply::SHARED_GROUPS_SIDEBAR_ONLY
        ))));
    }
    let Some(window) = crate::ipc::control_window(&s) else {
        return done(Err(refused(format!(
            "Profile {id} wasn't deleted: Ardia asks the user first, and no window is open to ask in."
        ))));
    };
    if !c.a_person_can_see_questions() {
        return done(Err(super::kit::unseen(format!(
            "Profile {id} wasn't deleted"
        ))));
    }
    let name = s
        .profiles
        .get(&id)
        .map(|p| p.name.clone())
        .unwrap_or_default();
    let answer = c.ask_in_window_seen(&window, ardia_ui::settings::delete_profile_question(&name));
    let weak = c.weak();
    c.spawn(async move {
        let answer = answer.await.ok().flatten();
        let Some(c) = weak.upgrade() else {
            return done(Err(failed(crate::ipc::LEFT_BEFORE_ANSWER)));
        };
        if !c.program_control_on() || !c.control_connection_live(connection) {
            return done(Err(failed(super::kit::STOPPED)));
        }
        let Some(yes) = answer else {
            return done(Err(super::kit::unseen(format!(
                "Profile {id} wasn't deleted"
            ))));
        };
        if yes && !has_bound_folders(&c, &id) {
            let _write = or_done!(crate::request_ticket::admit_write(), done);
            let _ = c.dispatch_action(Action::DeleteProfile {
                profile: id.clone(),
            });
        }
        let deleted = !now(&c).profiles.contains_key(&id);
        done(Ok(json!({ "deleted": deleted })));
    });
}

fn profile_params() -> Value {
    schema::obj(json!({ "profile": schema::profile() }), &["profile"])
}

pub const METHODS: &[SocketMethod] = &[
    method! {
        "profiles.list", false, Now(list), "[profile]",
        "Profiles (spaces) in sidebar order, with their look and what they share",
        schema::empty()
    },
    method! {
        "profiles.containers", false, Now(containers), "{profile, containers: [{id, name, color, icon}]}",
        "A profile's containers, the separate sign-ins its tabs can open in (windows.create and apply's open take one by id or name)",
        schema::optional_profile()
    },
    method! {
        "profiles.create", true, Now(create), "profile",
        "Make a profile (space)",
        schema::obj(json!({
            "name": schema::text("Its name"),
            "color": schema::one_of(&["plum", "blue", "purple", "pink", "red", "orange", "yellow", "green", "neutral"], "Its colour"),
            "icon": schema::text("An emoji"),
            "shareDataWith": schema::text("A profile whose cookies, history and extensions it shares"),
            "shareTopApps": schema::bool("Share Top Apps with the default profile")
        }), &["name"])
    },
    method! {
        "profiles.update", true, Now(update), "profile",
        "Rename a profile or change its icon and switches",
        schema::obj(json!({
            "profile": schema::profile(),
            "name": schema::text("Its name"),
            "icon": {"type": ["string", "null"], "description": "An emoji, or null for none"},
            "pinnedCollapsed": schema::bool("Fold its pinned area"),
            "shareTopApps": schema::bool("Share Top Apps"),
            "syncTabs": schema::bool("Sync its open tabs")
        }), &["profile"])
    },
    method! {
        "profiles.setLook", true, Now(set_look), "profile",
        "Change a profile's colour and theme",
        schema::obj(json!({
            "profile": schema::profile(),
            "color": schema::one_of(&["plum", "blue", "purple", "pink", "red", "orange", "yellow", "green", "neutral"], "Its theme colour; switching brings back the edits you made to that colour"),
            "theme": {"type": ["string", "object", "null"], "description": "An edit of the theme colour: a #rrggbb to start one from, a theme object as profiles.list shows, or null to reset the colour to its original"}
        }), &["profile"])
    },
    method! {
        "profiles.reorder", true, Now(reorder), "[profile]",
        "Put the profiles in this order",
        schema::obj(
            json!({ "profiles": schema::ids("Every profile id, in the new order", 200) }),
            &["profiles"],
        )
    },
    method! {
        "profiles.setDefault", true, Now(set_default), "profile",
        "Make a profile the one new windows and links open in",
        profile_params()
    },
    method! {
        "profiles.delete", true, Later(delete) wait Some(super::table::A_PERSON_ANSWERS), "{deleted}",
        "Delete a profile and its data; Ardia asks the user to confirm first",
        profile_params()
    },
];
