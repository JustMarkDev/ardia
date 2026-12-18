use ardia_engine::Services;
use ardia_ui::site::model::ContentBlockerCommand;
use serde_json::{Map, Value, json};

use super::kit::{
    bad, didnt, engine_failed, engine_target, failed, later, or_done, refused, shown,
};
use super::schema;
use super::table::{Done, SocketMethod, method};
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;

const NOT_HERE_YET: &str = "This Ardia can't change the ad blocker's trusted sites from the ardia command yet; turn off Block Ads & Trackers in Site Controls for the site instead.";

fn origin_of(value: Option<&Value>) -> Result<String, ControlError> {
    let text = value.and_then(Value::as_str).unwrap_or_default();
    let origin = url::Url::parse(text)
        .ok()
        .map(|u| u.origin().ascii_serialization())
        .filter(|o| o != "null");
    match origin {
        Some(origin) if origin == text => Ok(origin),
        _ => Err(bad(format!(
            "{} isn't an origin like https://example.com.",
            shown(value)
        ))),
    }
}

fn is_host_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 63
        && label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        && !label.starts_with('-')
        && !label.ends_with('-')
}

fn site_of(value: Option<&Value>) -> Result<String, ControlError> {
    let site = value
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    let shaped = (1..=253).contains(&site.len()) && site.split('.').all(is_host_label);
    if !shaped || (!site.contains('.') && site != "localhost") {
        return Err(bad(format!(
            "{} isn't a site like example.com (a host name, no scheme, port or path).",
            shown(value)
        )));
    }
    Ok(site)
}

fn settings_of(reply: Value) -> Value {
    match reply.get("settings") {
        Some(settings) if settings.is_object() => settings.clone(),
        _ if reply.get("settings").is_some() => json!({}),
        _ => reply,
    }
}

fn zoom_factors(reply: &Value) -> Value {
    let levels = reply.get("levels").unwrap_or(reply);
    Value::Object(
        levels
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(host, level)| {
                let factor = crate::page_zoom::ZOOM_FACTOR_BASE.powf(level.as_f64()?);
                Some((
                    host.clone(),
                    ardia_state::json::js_number((factor * 1e6).round() / 1e6),
                ))
            })
            .collect::<Map<String, Value>>(),
    )
}

fn origins(c: &AppCoordinator, _: u64, p: Value, done: Done) {
    let t = or_done!(engine_target(c, &p), done);
    let reply = Services::new(t.engine.as_ref(), &t.dir).sites().origins();
    later(c, done, async move {
        let reply = reply.await.map_err(engine_failed)?;
        Ok(reply.get("origins").cloned().unwrap_or(reply))
    });
}

fn get(c: &AppCoordinator, _: u64, p: Value, done: Done) {
    let origin = or_done!(origin_of(p.get("origin")), done);
    let t = or_done!(engine_target(c, &p), done);
    let reply = Services::new(t.engine.as_ref(), &t.dir)
        .sites()
        .settings(&origin);
    later(c, done, async move {
        Ok(settings_of(reply.await.map_err(engine_failed)?))
    });
}

fn set(c: &AppCoordinator, _: u64, p: Value, done: Done) {
    let origin = or_done!(origin_of(p.get("origin")), done);
    let t = or_done!(engine_target(c, &p), done);
    let kind = p["type"].as_str().unwrap_or_default().to_owned();
    let value = p["value"].as_str().unwrap_or_default().to_owned();
    let write = c.write_site_setting(
        Services::new(t.engine.as_ref(), &t.dir),
        &origin,
        Some((&kind, &value)),
    );
    let engine = t.engine.clone();
    let dir = t.dir.clone();
    later(c, done, async move {
        write.await.map_err(engine_failed)?;
        let after = settings_of(
            Services::new(engine.as_ref(), &dir)
                .sites()
                .settings(&origin)
                .await
                .map_err(engine_failed)?,
        );
        let row = &after[&kind];
        let took = if value == "default" {
            row["isDefault"] == true
        } else {
            row["value"] == value.as_str()
        };
        if !took {
            return Err(didnt(format!("{kind} didn't change for {origin}.")));
        }
        Ok(after)
    });
}

fn reset(c: &AppCoordinator, _: u64, p: Value, done: Done) {
    let origin = or_done!(origin_of(p.get("origin")), done);
    let t = or_done!(engine_target(c, &p), done);
    let reply = c.write_site_setting(Services::new(t.engine.as_ref(), &t.dir), &origin, None);
    later(c, done, async move {
        reply.await.map_err(engine_failed)?;
        Ok(json!({ "ok": true }))
    });
}

fn clear_data(c: &AppCoordinator, _: u64, p: Value, done: Done) {
    let site = or_done!(site_of(p.get("site")), done);
    let t = or_done!(engine_target(c, &p), done);
    let carry_profile = c.store().snapshot().engine_profile(&t.profile);
    let reply = c.clear_one_site(
        t.engine,
        t.dir,
        carry_profile,
        format!("https://{site}"),
        crate::webkit::site_data::SiteReach::EveryContainer,
    );
    later(c, done, async move {
        let cleared = reply
            .await
            .map_err(|_| failed("clear did not finish"))?
            .map_err(engine_failed)?;
        Ok(json!({
            "site": site,
            "cookies": cleared.get("cookies").cloned().unwrap_or(json!(false)),
            "storage": cleared.get("storage").cloned().unwrap_or(json!(false)),
        }))
    });
}

fn ad_blocker_now(c: &AppCoordinator) -> Result<(bool, Vec<String>), ControlError> {
    let Some(view) = c.content_blocker_view() else {
        return Err(failed(
            "Ardia couldn't read the ad blocker's state; try again in a moment.",
        ));
    };
    if !view.stats.ready && view.stats.error.is_some() {
        return Err(failed(
            "Ardia couldn't read the ad blocker's state; try again in a moment.",
        ));
    }
    let mut allowed = view.allowed_hosts.clone();
    allowed.sort();
    Ok((view.enabled, allowed))
}

fn blocker_row(enabled: bool, allowed: &[String]) -> Value {
    json!({ "enabled": enabled, "allowedSites": allowed })
}

fn ad_blocker(c: &AppCoordinator, _: u64, _: &Value) -> Result<Value, ControlError> {
    let (enabled, allowed) = ad_blocker_now(c)?;
    Ok(blocker_row(enabled, &allowed))
}

fn merged(base: Value, extra: Value) -> Value {
    let mut out = base;
    if let (Some(out), Some(extra)) = (out.as_object_mut(), extra.as_object()) {
        for (k, v) in extra {
            out.insert(k.clone(), v.clone());
        }
    }
    out
}

fn allow_ads(c: &AppCoordinator, _: u64, p: Value, done: Done) {
    let site = or_done!(site_of(p.get("site")), done);
    let t = or_done!(engine_target(c, &json!({})), done);
    let probe = format!("ardia-probe.{site}");
    let check = Services::new(t.engine.as_ref(), &t.dir)
        .sites()
        .registrable_domains(&[site.clone(), probe]);
    let weak = c.weak();
    later(c, done, async move {
        let reply = check.await.map_err(|e| {
            if e.to_string().contains("unknown") {
                refused(NOT_HERE_YET)
            } else {
                failed("Ardia couldn't check whether that's one site; try again.")
            }
        })?;
        let domains: Vec<Option<String>> = reply
            .get("domains")
            .and_then(Value::as_array)
            .map(|d| d.iter().map(|x| x.as_str().map(str::to_owned)).collect())
            .unwrap_or_default();
        let registrable = match domains.as_slice() {
            [Some(a), Some(b)] if a == b => Some(a.clone()),
            _ => None,
        };
        let one_site = registrable
            .as_ref()
            .is_some_and(|r| site == *r || site.ends_with(&format!(".{r}")));
        if !one_site {
            return Err(bad(format!(
                "{site} isn't one site: it's a public suffix or an IP address, so trusting it would cover sites run by others. Give the site itself, like example.com or app.example.com."
            )));
        }
        let c = weak
            .upgrade()
            .ok_or_else(|| failed(crate::ipc::LEFT_BEFORE_ANSWER))?;
        let (enabled, mut allowed) = ad_blocker_now(&c)?;
        let _write = crate::request_ticket::admit_write()?;
        let written = c.content_blocker_command(ContentBlockerCommand::SetAllowed {
            host: site.clone(),
            allowed: true,
        });
        match written.await {
            Ok(Ok(_)) => {}
            Ok(Err(problem)) => return Err(failed(problem)),
            Err(_) => return Err(failed(crate::ipc::LEFT_BEFORE_ANSWER)),
        }
        if !allowed.contains(&site) {
            allowed.push(site.clone());
            allowed.sort();
        }
        Ok(merged(
            json!({ "site": site, "trusted": true, "covers": format!("{site} and its subdomains") }),
            blocker_row(enabled, &allowed),
        ))
    });
}

fn block_ads(c: &AppCoordinator, _: u64, p: Value, done: Done) {
    let site = or_done!(site_of(p.get("site")), done);
    let (enabled, before) = or_done!(ad_blocker_now(c), done);
    if !before.contains(&site) {
        let broader = before.iter().find(|e| site.ends_with(&format!(".{e}")));
        return done(Err(refused(match broader {
            Some(b) => format!(
                "{site} isn't in the trusted list itself; {b} is, and covers it. Block ads on {b} to take that entry out."
            ),
            None => format!("{site} isn't in the ad blocker's trusted list."),
        })));
    }
    let written = c.content_blocker_command(ContentBlockerCommand::RemoveAllowed(site.clone()));
    later(c, done, async move {
        match written.await {
            Ok(Ok(_)) => {}
            Ok(Err(problem)) => return Err(failed(problem)),
            Err(_) => return Err(failed(crate::ipc::LEFT_BEFORE_ANSWER)),
        }
        let after: Vec<String> = before.into_iter().filter(|e| *e != site).collect();
        let covered = after
            .iter()
            .find(|e| site.ends_with(&format!(".{e}")))
            .cloned();
        let mut out = json!({ "site": site, "removed": true, "trusted": covered.is_some() });
        if let Some(covered) = covered {
            out["coveredBy"] = json!(covered);
        }
        Ok(merged(out, blocker_row(enabled, &after)))
    });
}

fn zoom_levels(c: &AppCoordinator, _: u64, p: Value, done: Done) {
    let t = or_done!(engine_target(c, &p), done);
    let reply = Services::new(t.engine.as_ref(), &t.dir)
        .sites()
        .zoom_levels();
    later(c, done, async move {
        Ok(zoom_factors(&reply.await.map_err(engine_failed)?))
    });
}

fn host_shaped(host: &str) -> bool {
    let (name, port) = host.split_once(':').unwrap_or((host, ""));
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        && (host.find(':').is_none()
            || (!port.is_empty() && port.bytes().all(|b| b.is_ascii_digit())))
}

fn set_zoom(c: &AppCoordinator, _: u64, p: Value, done: Done) {
    let host = p["host"].as_str().unwrap_or_default().to_owned();
    if !host_shaped(&host) {
        return done(Err(bad("host is a host name like example.com.")));
    }
    let t = or_done!(engine_target(c, &p), done);
    let zoom = p["zoom"].as_f64().unwrap_or(1.0);
    let level = crate::page_zoom::zoom_level(zoom);
    let write = Services::new(t.engine.as_ref(), &t.dir)
        .sites()
        .set_zoom(&host, level);
    let engine = t.engine.clone();
    let dir = t.dir.clone();
    later(c, done, async move {
        write.await.map_err(engine_failed)?;
        let reply = Services::new(engine.as_ref(), &dir)
            .sites()
            .zoom_levels()
            .await
            .map_err(engine_failed)?;
        Ok(zoom_factors(&reply))
    });
}

fn origin_params() -> Value {
    schema::obj(
        json!({
            "profile": schema::profile(),
            "origin": {"type": "string", "pattern": "^https?://[^/?#\\s]+$", "description": "An origin like https://example.com"}
        }),
        &["origin"],
    )
}

fn site_params() -> Value {
    schema::obj(
        json!({ "site": schema::text("A host like example.com: no scheme, port, path or wildcard") }),
        &["site"],
    )
}

pub const METHODS: &[SocketMethod] = &[
    method! {
        "sites.origins", false, Later(origins), "[origin]",
        "Origins with their own site settings",
        schema::optional_profile()
    },
    method! {
        "sites.get", false, Later(get), "{type: {value, isDefault}}",
        "An origin's settings and permissions: camera, location, notifications, pop-ups, JavaScript, sound, …",
        origin_params()
    },
    method! {
        "sites.set", true, Later(set), "{type: {value, isDefault}}",
        "Allow, block or ask for one permission on an origin, or put it back to the default",
        schema::obj(json!({
            "profile": schema::profile(),
            "origin": {"type": "string", "pattern": "^https?://[^/?#\\s]+$", "description": "An origin like https://example.com"},
            "type": schema::one_of(&["popups", "camera", "microphone", "location", "notifications", "sound", "autoplay", "javascript", "images", "clipboard", "automaticDownloads", "cookies", "midi", "sensors", "windowManagement", "localFonts", "idleDetection", "storageAccess", "fileSystem", "keyboardLock", "pointerLock", "cameraPanTiltZoom"], "Which setting"),
            "value": schema::one_of(&["allow", "block", "ask", "default"], "allow, block, ask or default")
        }), &["origin", "type", "value"])
    },
    method! {
        "sites.reset", true, Later(reset), "{ok}",
        "Put every setting of an origin back to the default",
        origin_params()
    },
    method! {
        "sites.clearData", true, Later(clear_data), "{site, cookies, storage}",
        "Delete a whole site's cookies and stored data: its registrable domain and every subdomain, over http and https (mail.example.com clears all of example.com)",
        schema::obj(json!({
            "profile": schema::profile(),
            "site": schema::text("A host like example.com; the whole site it belongs to is cleared")
        }), &["site"])
    },
    method! {
        "sites.adBlocker", false, Now(ad_blocker), "{enabled, allowedSites}",
        "The built-in ad blocker (uBlock Origin): whether it's on and the sites it lets through",
        schema::empty()
    },
    method! {
        "sites.allowAds", true, Later(allow_ads), "{site, trusted, covers, enabled, allowedSites}",
        "Add a site to the built-in ad blocker's trusted list, as turning off Block Ads & Trackers in Site Controls does: it covers the site's subdomains, in every profile, from the next page load. A public suffix or IP address is refused",
        site_params()
    },
    method! {
        "sites.blockAds", true, Later(block_ads), "{site, removed, trusted, coveredBy?, enabled, allowedSites}",
        "Take a site out of the built-in ad blocker's trusted list. Only that entry goes: an entry sites.adBlocker lists, never a broader one or one uBlock ships with. trusted says whether a broader entry (coveredBy) still lets the site through",
        site_params()
    },
    method! {
        "sites.zoomLevels", false, Later(zoom_levels), "{host: zoom}",
        "Zoom per host",
        schema::optional_profile()
    },
    method! {
        "sites.setZoom", true, Later(set_zoom), "{host: zoom}",
        "Set a host's zoom (1 is 100%)",
        schema::obj(json!({
            "profile": schema::profile(),
            "host": schema::text("A host like example.com"),
            "zoom": {"type": "number", "minimum": 0.25, "maximum": 5, "description": "1 is 100%"}
        }), &["host", "zoom"])
    },
];
