use std::sync::Arc;

use ardia_engine::{BrowserEngine, Services};
use ardia_state::extension_rules::ExtensionInstallSource;
use serde_json::{Value, json};

use super::kit::{EngineTarget, bad, didnt, engine_target, failed, later, now, refused, shown};
use super::schema;
use super::table::{Done, Run, SocketMethod};
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;

const NO_FOLDER_INSTALLS: &str = "installing an unpacked folder from the socket isn't supported; use Settings › Extensions › Load Unpacked";
const SPECIFIC_SITES_REFUSED: &str = "changing to specific sites needs engine support";

fn flag(row: &Value, key: &str) -> bool {
    row.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn name_of(row: &Value) -> String {
    row.get("name")
        .and_then(Value::as_str)
        .filter(|n| !n.is_empty())
        .or_else(|| row.get("id").and_then(Value::as_str))
        .unwrap_or_default()
        .to_owned()
}

fn row(x: &Value) -> Value {
    let field = |k: &str, fallback: Value| x.get(k).cloned().unwrap_or(fallback);
    json!({
        "id": field("id", json!("")),
        "name": name_of(x),
        "version": field("version", json!("")),
        "description": field("description", json!("")),
        "enabled": flag(x, "enabled"),
        "state": field("state", json!(if flag(x, "enabled") { "ENABLED" } else { "DISABLED" })),
        "pinned": flag(x, "pinned"),
        "permissions": field("permissions", json!([])),
        "sites": field("sites", json!([])),
        "incognito": flag(x, "incognito"),
        "fileAccess": flag(x, "fileAccess"),
        "mayModify": flag(x, "mayModify"),
        "blockedByPolicy": flag(x, "blockedByPolicy"),
        "optionsUrl": field("optionsUrl", Value::Null),
        "errors": field("errors", json!([])),
    })
}

async fn fresh(engine: Arc<dyn BrowserEngine>, dir: String) -> Result<Vec<Value>, ControlError> {
    let reply = Services::new(engine.as_ref(), &dir)
        .extensions()
        .list()
        .await
        .map_err(|e| {
            failed(format!(
                "Ardia couldn't read the profile's extensions from Chromium: {e}"
            ))
        })?;
    Ok(reply
        .get("extensions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default())
}

fn target_or_done(c: &AppCoordinator, p: &Value, done: Done) -> Option<(EngineTarget, Done)> {
    match engine_target(c, p) {
        Ok(t) => Some((t, done)),
        Err(e) => {
            done(Err(e));
            None
        }
    }
}

async fn extension_of(t: &EngineTarget, id: &Value) -> Result<Value, ControlError> {
    fresh(t.engine.clone(), t.dir.clone())
        .await?
        .into_iter()
        .find(|x| x.get("id") == Some(id))
        .ok_or_else(|| {
            ControlError::new(
                "no_window",
                format!("There's no extension {} in that profile.", shown(Some(id))),
            )
        })
}

fn modifiable(x: &Value) -> Result<(), ControlError> {
    if flag(x, "mayModify") {
        return Ok(());
    }
    Err(refused(format!(
        "{} is installed by policy, so it can't be changed.",
        name_of(x)
    )))
}

fn still_serving(
    c: &std::sync::Weak<AppCoordinator>,
    connection: u64,
) -> Result<Arc<AppCoordinator>, ControlError> {
    let c = c
        .upgrade()
        .ok_or_else(|| failed(crate::ipc::LEFT_BEFORE_ANSWER))?;
    if connection != 0 && (!c.program_control_on() || !c.control_connection_live(connection)) {
        return Err(failed(super::kit::STOPPED));
    }
    Ok(c)
}

fn list(c: &AppCoordinator, _: u64, p: Value, done: Done) {
    let Some((t, done)) = target_or_done(c, &p, done) else {
        return;
    };
    later(c, done, async move {
        Ok(Value::Array(
            fresh(t.engine.clone(), t.dir.clone())
                .await?
                .iter()
                .map(row)
                .collect(),
        ))
    });
}

fn set_enabled(c: &AppCoordinator, connection: u64, p: Value, done: Done) {
    let Some((t, done)) = target_or_done(c, &p, done) else {
        return;
    };
    let weak = c.weak();
    later(c, done, async move {
        let x = extension_of(&t, &p["id"]).await?;
        modifiable(&x)?;
        let c = still_serving(&weak, connection)?;
        let on = p["enabled"].as_bool().unwrap_or(false);
        let id = x["id"].as_str().unwrap_or_default().to_owned();
        Services::new(t.engine.as_ref(), &t.dir)
            .extensions()
            .set_enabled(&id, on)
            .await
            .map_err(|e| failed(e.to_string()))?;
        c.refresh_extension_settings(Some(&t.dir));
        let after = extension_of(&t, &p["id"]).await.ok();
        let took = after.as_ref().is_some_and(|a| flag(a, "enabled") == on);
        if !took {
            return Err(didnt(format!(
                "{} isn't {}.",
                name_of(&x),
                if on { "on" } else { "off" }
            )));
        }
        Ok(row(&after.unwrap_or_default()))
    });
}

fn set_pinned(c: &AppCoordinator, connection: u64, p: Value, done: Done) {
    let Some((t, done)) = target_or_done(c, &p, done) else {
        return;
    };
    let weak = c.weak();
    later(c, done, async move {
        let x = extension_of(&t, &p["id"]).await?;
        let c = still_serving(&weak, connection)?;
        let pinned = p["pinned"].as_bool().unwrap_or(false);
        let id = x["id"].as_str().unwrap_or_default().to_owned();
        let window = now(&c)
            .focus_order
            .iter()
            .chain(now(&c).window_order.iter())
            .find(|w| {
                now(&c).window(w.as_str()).is_some_and(|w| {
                    w.profile_id == t.profile || w.profile_id.incognito_original() == t.profile
                })
            })
            .cloned();
        let configured = match window {
            Some(window) => {
                c.pin_extension(&window, &id, pinned);
                Ok(())
            }
            None => Services::new(t.engine.as_ref(), &t.dir)
                .extensions()
                .configure(&id, json!({ "pinned": pinned }))
                .await
                .map(|_| ())
                .map_err(|e| e.to_string()),
        };
        let after = extension_of(&t, &p["id"]).await.ok();
        let took =
            configured.is_ok() && after.as_ref().is_some_and(|a| flag(a, "pinned") == pinned);
        if !took {
            return Err(didnt(format!(
                "{} isn't {}.",
                name_of(&x),
                if pinned { "pinned" } else { "unpinned" }
            )));
        }
        Ok(row(&after.unwrap_or_default()))
    });
}

fn reload(c: &AppCoordinator, connection: u64, p: Value, done: Done) {
    let Some((t, done)) = target_or_done(c, &p, done) else {
        return;
    };
    let weak = c.weak();
    later(c, done, async move {
        let x = extension_of(&t, &p["id"]).await?;
        still_serving(&weak, connection)?;
        let id = x["id"].as_str().unwrap_or_default().to_owned();
        let reloaded = Services::new(t.engine.as_ref(), &t.dir)
            .extensions()
            .reload(&id)
            .await;
        if reloaded.is_err() {
            return Err(didnt(format!("{} didn't reload.", name_of(&x))));
        }
        Ok(json!({ "ok": true }))
    });
}

fn uninstall(c: &AppCoordinator, connection: u64, p: Value, done: Done) {
    let Some((t, done)) = target_or_done(c, &p, done) else {
        return;
    };
    let weak = c.weak();
    later(c, done, async move {
        let x = extension_of(&t, &p["id"]).await?;
        modifiable(&x)?;
        let c = still_serving(&weak, connection)?;
        let Some(window) = crate::ipc::control_window(&now(&c)) else {
            return Err(refused(format!(
                "{} wasn't removed: Ardia asks the user first, and no window is open to ask in.",
                name_of(&x)
            )));
        };
        if !c.a_person_can_see_questions() {
            return Err(super::kit::unseen(format!(
                "{} wasn't removed",
                name_of(&x)
            )));
        }
        let message =
            if ExtensionInstallSource::from_engine_row(&x) == ExtensionInstallSource::Unpacked {
                "The extension's folder stays on your Mac.".to_owned()
            } else {
                "Its data and settings will be removed too.".to_owned()
            };
        let asked = c.ask_in_window_seen(
            &window,
            ardia_ui::host::Confirmation {
                title: format!("Remove “{}”?", name_of(&x)),
                message,
                confirm: "Remove".into(),
                destructive: true,
            },
        );
        drop(c);
        let answer = asked.await.ok().flatten();
        let c = still_serving(&weak, connection)?;
        let Some(yes) = answer else {
            return Err(super::kit::unseen(format!(
                "{} wasn't removed",
                name_of(&x)
            )));
        };
        if yes {
            let id = x["id"].as_str().unwrap_or_default().to_owned();
            c.uninstall_extension(&window, &id);
            let _ = Services::new(t.engine.as_ref(), &t.dir)
                .extensions()
                .uninstall(&id)
                .await;
        }
        let removed = !fresh(t.engine.clone(), t.dir.clone())
            .await?
            .iter()
            .any(|e| e.get("id") == x.get("id"));
        Ok(json!({ "removed": removed }))
    });
}

fn install(c: &AppCoordinator, connection: u64, p: Value, done: Done) {
    if p.get("folder").is_some() {
        return done(Err(refused(NO_FOLDER_INSTALLS)));
    }
    let Some(typed) = p.get("webStore").and_then(Value::as_str) else {
        return done(Err(bad(
            "extensions.install takes webStore, a Chrome Web Store link or extension id.",
        )));
    };
    let Some(id) = ardia_state::extension_rules::web_store_extension_id(typed) else {
        return done(Err(bad(
            "webStore is a Chrome Web Store link or extension id.",
        )));
    };
    let Some((t, done)) = target_or_done(c, &p, done) else {
        return;
    };
    let weak = c.weak();
    later(c, done, async move {
        let already = fresh(t.engine.clone(), t.dir.clone())
            .await?
            .into_iter()
            .find(|x| x["id"] == id.as_str());
        let c = still_serving(&weak, connection)?;
        if !now(&c).profiles.contains_key(&t.profile) {
            return Err(ControlError::new(
                "no_window",
                format!(
                    "Profile {} closed before Ardia made the change, so nothing changed.",
                    t.profile
                ),
            ));
        }
        if let Some(x) = already {
            return Ok(json!({
                "waiting": false,
                "installed": true,
                "extensions": [{ "id": x["id"], "name": name_of(&x), "version": x.get("version").cloned().unwrap_or(json!("")) }],
            }));
        }
        c.open_in_extension_profile(
            &t.profile,
            &[ardia_state::extension_rules::web_store_detail_url(&id)],
        );
        Ok(json!({ "waiting": true, "id": id }))
    });
}

fn site_access_state(choice: &str) -> &'static str {
    match choice {
        "allSites" => "ON_ALL_SITES",
        "specificSites" => "ON_SPECIFIC_SITES",
        _ => "ON_CLICK",
    }
}

fn configure(c: &AppCoordinator, connection: u64, p: Value, done: Done) {
    let Some((t, done)) = target_or_done(c, &p, done) else {
        return;
    };
    let weak = c.weak();
    later(c, done, async move {
        let x = extension_of(&t, &p["id"]).await?;
        let name = name_of(&x);
        if !flag(&x, "mayModify") {
            return Err(refused(format!(
                "{name} is installed by policy, so it can't be changed."
            )));
        }
        let (what, options) = if let Some(access) = p.get("siteAccess").and_then(Value::as_str) {
            if x.get("siteAccess")
                .and_then(Value::as_str)
                .is_none_or(str::is_empty)
            {
                return Err(refused(format!(
                    "{name} asks for no site access, so there's nothing to choose."
                )));
            }
            if access == "specificSites" {
                return Err(refused(SPECIFIC_SITES_REFUSED));
            }
            ("siteAccess", json!({ "siteAccess": access }))
        } else if let Some(on) = p.get("incognito").and_then(Value::as_bool) {
            let Some(allowed) = x.get("incognitoAllowed").and_then(Value::as_bool) else {
                return Err(refused(format!(
                    "Ardia can't confirm incognito eligibility for {name}, so Allow in Incognito stays as it is."
                )));
            };
            if x.get("path")
                .and_then(Value::as_str)
                .is_some_and(|p| !p.is_empty())
            {
                return Err(refused(format!(
                    "Allow in Incognito for {name}, an unpacked extension, needs engine support: Chromium doesn't report whether the loaded copy may run there."
                )));
            }
            if on && !allowed {
                return Err(refused(format!(
                    "{name} says it can't run in Incognito, so Allow in Incognito can't turn on."
                )));
            }
            ("incognito", json!({ "incognito": on }))
        } else {
            let on = p
                .get("userScripts")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if !flag(&x, "userScriptsAvailable") {
                return Err(refused(format!("{name} doesn't use user scripts.")));
            }
            ("userScripts", json!({ "userScripts": on }))
        };
        let c = still_serving(&weak, connection)?;
        if !now(&c).profiles.contains_key(&t.profile) {
            return Err(ControlError::new(
                "no_window",
                format!(
                    "Profile {} closed before Ardia made the change, so nothing changed.",
                    t.profile
                ),
            ));
        }
        let id = x["id"].as_str().unwrap_or_default().to_owned();
        if Services::new(t.engine.as_ref(), &t.dir)
            .extensions()
            .configure(&id, options.clone())
            .await
            .is_err()
        {
            return Err(failed(format!(
                "Ardia didn't do that: Chromium refused {name}'s {what} change, so nothing changed."
            )));
        }
        c.refresh_extension_settings(Some(&t.dir));
        let list = fresh(t.engine.clone(), t.dir.clone()).await.map_err(|e| {
            failed(format!(
                "Ardia couldn't read the profile's extensions from Chromium after the change: {}",
                e.message
            ))
        })?;
        let Some(after) = list.into_iter().find(|e| e["id"] == id.as_str()) else {
            return Err(failed(format!(
                "Ardia didn't do that: {name} wasn't in the profile's extensions when Ardia read them back after the change."
            )));
        };
        let took = match what {
            "incognito" => after["incognito"] == options["incognito"],
            "userScripts" => {
                flag(&after, "userScripts") == options["userScripts"].as_bool().unwrap_or(false)
            }
            _ => {
                after.get("siteAccess").and_then(Value::as_str)
                    == Some(site_access_state(
                        options["siteAccess"].as_str().unwrap_or_default(),
                    ))
            }
        };
        let sites: Vec<String> = after
            .get("sites")
            .and_then(Value::as_array)
            .map(|s| {
                s.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        if !took {
            let shown_sites = if sites.is_empty() {
                "no sites".to_owned()
            } else {
                sites.join(", ")
            };
            return Err(failed(format!(
                "Ardia didn't do that: Chromium didn't leave {name}'s {what} as asked ({}, {shown_sites}, incognito {}).",
                after
                    .get("siteAccess")
                    .and_then(Value::as_str)
                    .unwrap_or("no site access"),
                flag(&after, "incognito")
            )));
        }
        Ok(json!({
            "id": after["id"],
            "name": name_of(&after),
            "incognito": flag(&after, "incognito"),
            "userScripts": flag(&after, "userScripts"),
            "siteAccess": after.get("siteAccess").cloned().unwrap_or(Value::Null),
            "sites": sites,
        }))
    });
}

fn configure_params() -> Value {
    let mut params = schema::obj(
        json!({
            "profile": schema::profile(),
            "id": schema::id("An extension id from extensions.list"),
            "siteAccess": schema::one_of(&["allSites", "specificSites", "onClick"], "Which sites it can read and change: allSites or onClick; specificSites is refused until the engine can grant sites"),
            "incognito": schema::bool("Allow in Incognito"),
            "userScripts": schema::bool("Allow User Scripts")
        }),
        &["id"],
    );
    params["anyOf"] = Value::Array(
        ["siteAccess", "incognito", "userScripts"]
            .into_iter()
            .map(|key| {
                let mut variant = extension_params();
                variant["properties"][key] = params["properties"][key].clone();
                variant["required"] = json!(["id", key]);
                variant
            })
            .collect(),
    );
    params
}

fn extension_params() -> Value {
    schema::obj(
        json!({
            "profile": schema::profile(),
            "id": schema::id("An extension id from extensions.list")
        }),
        &["id"],
    )
}

pub const METHODS: &[SocketMethod] = &[
    SocketMethod {
        name: "extensions.list",
        mutates: false,
        description: "A profile's extensions",
        params: schema::optional_profile,
        result: "[extension]",
        run: Run::Later(list),
        wait: None,
    },
    SocketMethod {
        name: "extensions.setEnabled",
        mutates: true,
        description: "Turn an extension on or off",
        params: || {
            schema::obj(
                json!({
                    "profile": schema::profile(),
                    "id": schema::id("An extension id from extensions.list"),
                    "enabled": schema::bool("On or off")
                }),
                &["id", "enabled"],
            )
        },
        result: "extension",
        run: Run::Later(set_enabled),
        wait: None,
    },
    SocketMethod {
        name: "extensions.setPinned",
        mutates: true,
        description: "Show or hide an extension in the toolbar",
        params: || {
            schema::obj(
                json!({
                    "profile": schema::profile(),
                    "id": schema::id("An extension id from extensions.list"),
                    "pinned": schema::bool("In the toolbar")
                }),
                &["id", "pinned"],
            )
        },
        result: "extension",
        run: Run::Later(set_pinned),
        wait: None,
    },
    SocketMethod {
        name: "extensions.reload",
        mutates: true,
        description: "Reload an extension",
        params: extension_params,
        result: "{ok}",
        run: Run::Later(reload),
        wait: None,
    },
    SocketMethod {
        name: "extensions.uninstall",
        mutates: true,
        description: "Remove an extension; Ardia asks the user to confirm first",
        params: extension_params,
        result: "{removed}",
        run: Run::Later(uninstall),
        wait: Some(super::table::A_PERSON_ANSWERS),
    },
    SocketMethod {
        name: "extensions.install",
        mutates: true,
        description: "Add an extension from the Chrome Web Store, as Settings › Profiles › Extensions does: opens its store page, where the user adds it ({waiting}), or answers {installed} when it's already there. An unpacked folder is refused; Settings › Extensions › Load Unpacked adds one",
        params: || {
            schema::obj(
                json!({
                    "profile": schema::profile(),
                    "webStore": schema::text("A Chrome Web Store link or extension id"),
                    "folder": schema::text("Refused: unpacked folders install from Settings only")
                }),
                &[],
            )
        },
        result: "{waiting, id} | {installed, extensions}",
        run: Run::Later(install),
        wait: None,
    },
    SocketMethod {
        name: "extensions.configure",
        mutates: true,
        description: "Change exactly one of an extension's settings per call, as its page in Settings does: site access (allSites or onClick; specificSites is refused), Allow in Incognito or Allow User Scripts; a request with none or more than one fails validation",
        params: configure_params,
        result: "{id, name, incognito, userScripts, siteAccess, sites}",
        run: Run::Later(configure),
        wait: None,
    },
];
