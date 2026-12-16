use std::time::Duration;

use ardia_ui::host_data::SyncStatus;
use ardia_ui::sync_api::{DeviceKind, RemoteProfile, SyncAction, SyncAnswer, SyncState};
use serde_json::{Map, Value, json};

use super::kit::{didnt, failed, later, no_window, now, or_done, profile_arg, refused, tab_of};
use super::schema;
use super::table::{Done, SocketMethod, method};
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;
use crate::sync_engine::ui_bridge;

const ACKNOWLEDGED: Duration = Duration::from_secs(15);
const ACKNOWLEDGED_ANSWER: Duration = Duration::from_secs(20);

fn state_name(state: SyncState) -> &'static str {
    match state {
        SyncState::Off => "off",
        SyncState::Starting => "starting",
        SyncState::Updating => "updating",
        SyncState::Updated => "updated",
        SyncState::Stalled => "stalled",
        SyncState::Offline => "offline",
        SyncState::Locked => "locked",
        SyncState::Unavailable => "unavailable",
    }
}

fn kind_name(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Mac => "mac",
        DeviceKind::Phone => "phone",
    }
}

fn current(c: &AppCoordinator) -> SyncStatus {
    ui_bridge::status(c)
}

fn state_of(c: &AppCoordinator, s: &SyncStatus) -> SyncState {
    if ui_bridge::running(c).is_none() && !ui_bridge::can_build(c) {
        return SyncState::Unavailable;
    }
    if !s.enabled {
        return SyncState::Off;
    }
    s.engine.state
}

fn profiles_of(s: &SyncStatus) -> Value {
    Value::Object(
        s.profiles
            .iter()
            .map(|p| (p.profile_id.to_string(), json!({ "enabled": p.enabled })))
            .collect::<Map<String, Value>>(),
    )
}

fn summary(c: &AppCoordinator) -> Value {
    let s = current(c);
    json!({
        "status": state_name(state_of(c, &s)),
        "lastSyncedAt": s.last_synced_at,
        "pending": s.engine.pending,
        "error": s.engine.error.clone().or_else(|| s.errors.first().cloned()),
        "types": s.data_types,
        "profiles": profiles_of(&s),
    })
}

fn remote_profiles_of(s: &SyncStatus) -> Value {
    Value::Array(
        s.engine
            .remote_profiles
            .iter()
            .map(|p| {
                json!({
                    "syncId": p.sync_id,
                    "name": p.name,
                    "color": p.color,
                    "icon": p.icon,
                    "waiting": p.waiting,
                    "sharedByOthers": p.shared_by_others,
                })
            })
            .collect(),
    )
}

fn status(c: &AppCoordinator, _: u64, _: &Value) -> Result<Value, ControlError> {
    let s = current(c);
    let devices: Vec<Value> = s
        .engine
        .devices
        .iter()
        .map(|d| {
            json!({
                "id": d.id,
                "name": d.name,
                "kind": kind_name(d.kind),
                "receivesTabs": d.receives_tabs,
                "lastSeen": d.last_seen,
                "current": d.current,
                "version": d.version,
                "os": d.os,
            })
        })
        .collect();
    let remote_tabs: Map<String, Value> = s
        .engine
        .remote_tabs
        .iter()
        .map(|(profile, devices)| {
            let rows: Vec<Value> = devices
                .iter()
                .map(|d| {
                    json!({
                        "deviceId": d.device_id,
                        "name": d.name,
                        "kind": kind_name(d.kind),
                        "tabs": d.tabs.iter().map(|t| json!({ "url": t.url, "title": t.title })).collect::<Vec<_>>(),
                    })
                })
                .collect();
            (profile.to_string(), Value::Array(rows))
        })
        .collect();
    Ok(json!({
        "status": state_name(state_of(c, &s)),
        "enabled": s.enabled,
        "folder": s.folder,
        "types": s.data_types,
        "profiles": profiles_of(&s),
        "lastSyncedAt": s.last_synced_at,
        "error": s.engine.error.clone().or_else(|| s.errors.first().cloned()),
        "pending": s.engine.pending,
        "devices": devices,
        "remoteProfiles": remote_profiles_of(&s),
        "remoteTabs": remote_tabs,
    }))
}

fn syncing(c: &AppCoordinator, what: &str) -> Result<SyncStatus, ControlError> {
    let s = current(c);
    match state_of(c, &s) {
        SyncState::Unavailable => Err(refused("Sync isn't available in this build of Ardia.")),
        _ if !s.enabled => Err(refused(format!(
            "Sync is off; turn it on in Settings › General before {what}."
        ))),
        SyncState::Locked => Err(refused(
            "Sync is locked; enter the recovery phrase in Settings › General first.",
        )),
        _ => Ok(s),
    }
}

fn writable(c: &AppCoordinator, what: &str) -> Result<SyncStatus, ControlError> {
    let s = syncing(c, what)?;
    let open = ui_bridge::running(c).is_some_and(|engine| !engine.stopping())
        && state_of(c, &s) != SyncState::Starting;
    if !open {
        let doing = if s.enabled && state_of(c, &s) != SyncState::Starting {
            "turning off"
        } else {
            "starting"
        };
        return Err(refused(format!(
            "Sync is {doing}; try again once Settings › General shows it running."
        )));
    }
    Ok(s)
}

fn acknowledgement() -> (
    ui_bridge::ChoiceAck,
    futures::channel::oneshot::Receiver<bool>,
) {
    let (sent, answered) = futures::channel::oneshot::channel();
    let ack = ui_bridge::ChoiceAck::new(move |landed| {
        let _ = sent.send(landed);
    });
    (ack, answered)
}

async fn answer_of(answered: futures::channel::oneshot::Receiver<bool>) -> Option<bool> {
    use futures::FutureExt as _;
    let timeout = crate::content_blocker::delay(ACKNOWLEDGED).fuse();
    let answered = answered.fuse();
    futures::pin_mut!(timeout, answered);
    futures::select! {
        landed = answered => Some(landed.unwrap_or(false)),
        _ = timeout => None,
    }
}

fn turned(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

fn still_saving(what: &str, on: bool) -> ControlError {
    didnt(format!(
        "{what} is still being saved and may still turn {}.",
        turned(on)
    ))
}

async fn landed(
    answered: futures::channel::oneshot::Receiver<bool>,
    what: String,
    on: bool,
) -> Result<(), ControlError> {
    match answer_of(answered).await {
        Some(true) => Ok(()),
        Some(false) => Err(didnt(format!("{what} didn't turn {}.", turned(on)))),
        None => Err(still_saving(&what, on)),
    }
}

fn upgraded(
    weak: &std::sync::Weak<AppCoordinator>,
) -> Result<std::sync::Arc<AppCoordinator>, ControlError> {
    weak.upgrade()
        .ok_or_else(|| failed(crate::ipc::LEFT_BEFORE_ANSWER))
}

fn now_(c: &AppCoordinator, connection: u64, _: Value, done: Done) {
    if let Err(e) = writable(c, "syncing now") {
        return done(Err(e));
    }
    let answer = ui_bridge::action(c, SyncAction::SyncNow);
    let weak = c.weak();
    later(c, done, async move {
        let answer = answer.await;
        let c = upgraded(&weak)?;
        if connection != 0 && (!c.program_control_on() || !c.control_connection_live(connection)) {
            return Err(failed(super::kit::STOPPED));
        }
        match answer {
            Ok(SyncAnswer::Failed(problem)) => Err(failed(problem)),
            Ok(_) => Ok(summary(&c)),
            Err(_) => Err(refused(
                "Sync turned off while the last cycle finished, so no new one started.",
            )),
        }
    });
}

fn on_param(p: &Value) -> bool {
    p.get("on").and_then(Value::as_bool).unwrap_or(false)
}

fn set_type(c: &AppCoordinator, _: u64, p: Value, done: Done) {
    if let Err(e) = writable(c, "choosing what syncs") {
        return done(Err(e));
    }
    let kind = p["type"].as_str().unwrap_or_default().to_owned();
    let on = on_param(&p);
    let (ack, answered) = acknowledgement();
    c.write_sync_type_then(&kind, on, Some(ack));
    let weak = c.weak();
    later(c, done, async move {
        landed(answered, kind.clone(), on).await?;
        let c = upgraded(&weak)?;
        Ok(summary(&c))
    });
}

fn link_of(c: &AppCoordinator, profile: &ardia_state::ProfileId) -> Result<bool, ControlError> {
    let s = writable(c, "choosing which profiles sync")?;
    s.profiles
        .iter()
        .find(|p| p.profile_id == *profile)
        .map(|p| p.enabled)
        .ok_or_else(|| {
            refused(format!(
                "Profile {profile} isn't linked to sync yet; it links on the next sync after it opens."
            ))
        })
}

fn set_profile(c: &AppCoordinator, _: u64, p: Value, done: Done) {
    let profile = or_done!(profile_arg(&now(c), p.get("profile")), done);
    if let Err(e) = link_of(c, &profile) {
        return done(Err(e));
    }
    let on = on_param(&p);
    let (ack, answered) = acknowledgement();
    c.write_profile_synced_then(profile.clone(), on, Some(ack));
    let weak = c.weak();
    later(c, done, async move {
        landed(answered, format!("profile {profile}"), on).await?;
        let c = upgraded(&weak)?;
        Ok(summary(&c))
    });
}

fn set_open_tabs(c: &AppCoordinator, _: u64, p: Value, done: Done) {
    let profile = or_done!(profile_arg(&now(c), p.get("profile")), done);
    match link_of(c, &profile) {
        Ok(true) => {}
        Ok(false) => {
            return done(Err(refused(format!(
                "Profile {profile} doesn't sync; turn it on with sync.setProfile first."
            ))));
        }
        Err(e) => return done(Err(e)),
    }
    if current(c).data_types.get("tabs").copied() != Some(true) {
        return done(Err(refused(
            "Open Tabs don't sync; turn them on with sync.setType first.",
        )));
    }
    let on = on_param(&p);
    let (ack, answered) = acknowledgement();
    c.write_profile_tabs_synced_then(profile.clone(), on, Some(ack));
    let weak = c.weak();
    later(c, done, async move {
        match answer_of(answered).await {
            Some(true) => {}
            Some(false) => {
                return Err(didnt(format!(
                    "profile {profile}'s open tabs are {} on this Mac, but other devices weren't told yet because the change didn't save to sync.",
                    turned(on)
                )));
            }
            None => {
                return Err(didnt(format!(
                    "profile {profile}'s open tabs are {} on this Mac, and the sync commit is still waiting to finish.",
                    turned(on)
                )));
            }
        }
        let c = upgraded(&weak)?;
        Ok(summary(&c))
    });
}

fn targets_of(s: &SyncStatus, profile: &ardia_state::ProfileId) -> Vec<Value> {
    s.engine
        .send_targets
        .get(profile)
        .into_iter()
        .flatten()
        .map(|t| json!({ "id": t.id, "name": t.name, "kind": kind_name(t.kind) }))
        .collect()
}

fn devices(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = syncing(c, "listing devices")?;
    let profile = profile_arg(&now(c), p.get("profile"))?;
    Ok(Value::Array(targets_of(&s, &profile)))
}

fn send_tab(c: &AppCoordinator, connection: u64, p: Value, done: Done) {
    let checked = sendable(c, &p);
    let (tab, url, device) = or_done!(checked, done);
    let device_id = device["id"].as_str().unwrap_or_default().to_owned();
    let queued = ui_bridge::send_tab(c, tab, device_id, url, still_wanted(c, connection));
    later(c, done, async move {
        if !queued.await.unwrap_or(false) {
            return Err(didnt("the tab wasn't queued for the device."));
        }
        Ok(json!({ "ok": true, "device": device }))
    });
}

fn sendable(
    c: &AppCoordinator,
    p: &Value,
) -> Result<(ardia_state::TabId, String, Value), ControlError> {
    let s = writable(c, "sending a tab")?;
    let t = tab_of(&now(c), p.get("tab"))?;
    let lower = t.url.to_ascii_lowercase();
    if !(lower.starts_with("http:") || lower.starts_with("https:")) {
        return Err(refused(
            "Only http and https pages can be sent to another device.",
        ));
    }
    let device = targets_of(&s, &t.profile_id)
        .into_iter()
        .find(|d| d.get("id") == p.get("device"));
    let Some(device) = device else {
        return Err(no_window(format!(
            "There's no device {} that takes tabs from this profile (sync.devices lists them).",
            super::kit::shown(p.get("device"))
        )));
    };
    Ok((t.id.clone(), t.url.clone(), device))
}
const ADDING: &str = "adding a profile from your other devices";
const REMOVING: &str = "removing a profile from sync";

fn sync_id_of(p: &Value) -> String {
    p.get("syncId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn offered(s: &SyncStatus, sync_id: &str) -> Option<RemoteProfile> {
    s.engine
        .remote_profiles
        .iter()
        .find(|p| p.sync_id == sync_id)
        .cloned()
}

fn not_offered(sync_id: &str) -> ControlError {
    no_window(format!(
        "There's no profile {sync_id} on your other devices that isn't on this one (sync.status lists remoteProfiles)."
    ))
}

fn addable(profile: &RemoteProfile) -> Result<(), ControlError> {
    if profile.waiting {
        return Err(refused(format!(
            "{} shares data with a profile that hasn't synced yet; try again after the next sync.",
            profile.name
        )));
    }
    Ok(())
}

fn removable(profile: &RemoteProfile) -> Result<(), ControlError> {
    if profile.shared_by_others {
        return Err(refused(format!(
            "Other profiles share {}'s data; remove them first.",
            profile.name
        )));
    }
    Ok(())
}

fn offered_now(
    c: &AppCoordinator,
    sync_id: &str,
    what: &str,
    allowed: fn(&RemoteProfile) -> Result<(), ControlError>,
) -> Result<RemoteProfile, ControlError> {
    let s = writable(c, what)?;
    let profile = offered(&s, sync_id).ok_or_else(|| not_offered(sync_id))?;
    allowed(&profile)?;
    Ok(profile)
}

const SETTLE: Duration = Duration::from_secs(3);
const SETTLE_STEP: Duration = Duration::from_millis(50);

fn still_wanted(c: &AppCoordinator, connection: u64) -> impl FnOnce() -> bool + Send + 'static {
    let ticket = crate::request_ticket::current();
    let weak = c.weak();
    move || {
        crate::request_ticket::check_write(ticket.as_ref()).is_ok()
            && weak.upgrade().is_some_and(|c| {
                connection == 0 || (c.program_control_on() && c.control_connection_live(connection))
            })
    }
}

async fn settled(
    weak: &std::sync::Weak<AppCoordinator>,
    shows: impl Fn(&AppCoordinator, &SyncStatus) -> bool,
) {
    let mut waited = Duration::ZERO;
    while waited < SETTLE {
        let Some(c) = weak.upgrade() else { return };
        if shows(&c, &current(&c)) {
            return;
        }
        drop(c);
        let _ = crate::content_blocker::delay(SETTLE_STEP).await;
        waited += SETTLE_STEP;
    }
}

fn add_remote(c: &AppCoordinator, connection: u64, p: Value, done: Done) {
    let sync_id = sync_id_of(&p);
    let profile = or_done!(offered_now(c, &sync_id, ADDING, addable), done);
    let added = ui_bridge::add_remote_profile(c, sync_id.clone(), still_wanted(c, connection));
    let weak = c.weak();
    later(c, done, async move {
        let added = added.await.ok().flatten();
        let Some(added) = added else {
            let c = upgraded(&weak)?;
            offered_now(&c, &sync_id, ADDING, addable)?;
            return Err(didnt(format!("{} wasn't added.", profile.name)));
        };
        ardia_telemetry::counts::count("cli_sync_remote_profiles_added");
        let profile_id = added.clone();
        settled(&weak, move |c, s| {
            now(c).profiles.contains_key(&profile_id)
                && s.profiles.iter().any(|p| p.profile_id == profile_id)
        })
        .await;
        let c = upgraded(&weak)?;
        let mut reply = summary(&c);
        reply["profile"] = json!(added.to_string());
        Ok(reply)
    });
}

fn remove_remote(c: &AppCoordinator, connection: u64, p: Value, done: Done) {
    let sync_id = sync_id_of(&p);
    let profile = or_done!(offered_now(c, &sync_id, REMOVING, removable), done);
    let Some(window) = crate::ipc::control_window(&now(c)) else {
        return done(Err(refused(format!(
            "{} wasn't removed from sync: Ardia asks the user first, and no window is open to ask in.",
            profile.name
        ))));
    };
    if !c.a_person_can_see_questions() {
        return done(Err(super::kit::unseen(format!(
            "{} wasn't removed from sync",
            profile.name
        ))));
    }
    let answer = c.ask_in_window_seen(
        &window,
        ardia_ui::settings::sync_sheets::remove_profile_question(&profile.name),
    );
    let weak = c.weak();
    later(c, done, async move {
        let answer = answer.await.ok().flatten();
        let c = upgraded(&weak)?;
        if !c.program_control_on() || !c.control_connection_live(connection) {
            return Err(failed(super::kit::STOPPED));
        }
        let Some(yes) = answer else {
            return Err(super::kit::unseen(format!(
                "{} wasn't removed from sync",
                profile.name
            )));
        };
        if !yes {
            return Ok(
                json!({ "removed": false, "remoteProfiles": remote_profiles_of(&current(&c)) }),
            );
        }
        offered_now(&c, &sync_id, REMOVING, removable)?;
        let _write = crate::request_ticket::admit_write()?;
        let removal =
            ui_bridge::remove_remote_profile(&c, sync_id.clone(), still_wanted(&c, connection));
        drop(c);
        match removal.await.ok().flatten() {
            Some(true) => {}
            Some(false) => {
                return Err(failed(format!(
                    "{} is marked for removal on this Mac, but the mark couldn't be saved, so it may come back after Ardia restarts.",
                    profile.name
                )));
            }
            None => {
                let c = upgraded(&weak)?;
                offered_now(&c, &sync_id, REMOVING, removable)?;
                return Err(didnt(format!("{} wasn't removed from sync.", profile.name)));
            }
        }
        ardia_telemetry::counts::count("cli_sync_remote_profiles_removed");
        let gone = sync_id.clone();
        settled(&weak, move |_, s| offered(s, &gone).is_none()).await;
        let c = upgraded(&weak)?;
        Ok(json!({ "removed": true, "remoteProfiles": remote_profiles_of(&current(&c)) }))
    });
}

fn sync_id_params() -> Value {
    schema::obj(
        json!({ "syncId": schema::id("A profile's syncId from sync.status remoteProfiles") }),
        &["syncId"],
    )
}

fn profile_toggle_params() -> Value {
    schema::obj(
        json!({
            "profile": schema::profile(),
            "on": schema::bool("On or off")
        }),
        &["profile", "on"],
    )
}

pub const METHODS: &[SocketMethod] = &[
    method! {
        "sync.status", false, Now(status), "{status, enabled, folder, types, profiles, devices, remoteTabs, …}",
        "Sync: on or off, its folder, what syncs, devices and their tabs",
        schema::empty()
    },
    method! {
        "sync.now", true, Later(now_), "{status, lastSyncedAt, pending, error, types, profiles}",
        "Sync now, as Settings › General › Advanced › Sync Now does; answers when the cycle ends",
        schema::empty()
    },
    method! {
        "sync.setType", true, Later(set_type) wait Some(ACKNOWLEDGED_ANSWER), "{status, types, profiles, …}",
        "Choose whether a kind of data syncs, as the checklist in Settings › General does",
        schema::obj(json!({
            "type": schema::one_of(&["bookmarks", "history", "tabs", "pinned", "passwords", "extensions", "settings"], "The kind of data"),
            "on": schema::bool("On or off")
        }), &["type", "on"])
    },
    method! {
        "sync.setProfile", true, Later(set_profile) wait Some(ACKNOWLEDGED_ANSWER), "{status, types, profiles, …}",
        "Choose whether a profile syncs, as Settings › Profiles › Sync This Profile does",
        profile_toggle_params()
    },
    method! {
        "sync.setOpenTabs", true, Later(set_open_tabs) wait Some(ACKNOWLEDGED_ANSWER), "{status, types, profiles, …}",
        "Sync every open tab of a profile, not just pinned ones",
        profile_toggle_params()
    },
    method! {
        "sync.addRemoteProfile", true, Later(add_remote) wait Some(ACKNOWLEDGED_ANSWER), "{profile, status, types, profiles, …}",
        "Add a profile from your other devices to this one, as Add beside it under Settings › General › Profiles on your other devices does",
        sync_id_params()
    },
    method! {
        "sync.removeRemoteProfile", true, Later(remove_remote) wait Some(super::table::A_PERSON_ANSWERS), "{removed, remoteProfiles}",
        "Remove a profile that's only on your other devices from sync, as Remove… beside it under Settings › General › Profiles on your other devices does; Ardia asks the user to confirm first",
        sync_id_params()
    },
    method! {
        "sync.devices", false, Now(devices), "[{id, name, kind}]",
        "The devices a profile's tabs can be sent to",
        schema::optional_profile()
    },
    method! {
        "sync.sendTab", true, Later(send_tab) wait Some(ACKNOWLEDGED_ANSWER), "{ok, device}",
        "Send a tab to another device, as the tab menu's Send to Device does",
        schema::obj(json!({
            "tab": schema::tab(),
            "device": schema::id("A device id from sync.devices")
        }), &["tab", "device"])
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    fn offering(sync_id: &str) -> SyncStatus {
        let mut status = SyncStatus::default();
        status.engine.remote_profiles.push(RemoteProfile {
            sync_id: sync_id.to_owned(),
            name: "Work".to_owned(),
            ..RemoteProfile::default()
        });
        status
    }

    #[test]
    fn a_sync_id_finds_only_the_row_it_names_and_every_hostile_value_finds_none() {
        let offered_id = "kjdbvongjcpb7modwdo2vf525i";
        let status = offering(offered_id);
        let found = offered(&status, &sync_id_of(&json!({ "syncId": offered_id })));
        assert_eq!(
            found.map(|p| p.name),
            Some("Work".to_owned()),
            "positive control"
        );
        for value in crate::control_ops::tests::shared_hostile_values() {
            let mut shapes = vec![json!({ "syncId": value })];
            if let Some(text) = value.as_str() {
                for shape in [
                    format!("{offered_id}{text}"),
                    format!("{text}{offered_id}"),
                    format!("{text}{offered_id}{text}"),
                ] {
                    if shape != offered_id {
                        shapes.push(json!({ "syncId": shape }));
                    }
                }
            }
            for params in shapes {
                if params["syncId"] == offered_id {
                    continue;
                }
                assert!(
                    offered(&status, &sync_id_of(&params)).is_none(),
                    "{params} found a row"
                );
            }
        }
    }

    #[test]
    fn add_refuses_a_waiting_row_and_remove_refuses_one_others_share_data_with() {
        let waiting = RemoteProfile {
            name: "Child".to_owned(),
            waiting: true,
            ..RemoteProfile::default()
        };
        assert_eq!(addable(&waiting).unwrap_err().code, "refused");
        assert!(removable(&waiting).is_ok());
        let shared = RemoteProfile {
            name: "Owner".to_owned(),
            shared_by_others: true,
            ..RemoteProfile::default()
        };
        assert_eq!(removable(&shared).unwrap_err().code, "refused");
        assert!(addable(&shared).is_ok());
    }
}
