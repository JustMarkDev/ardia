use ardia_state::BrowserState;
use ardia_state::actions::Action;
use ardia_state::air_traffic::{
    AirTrafficConfig, LinkSource, MAX_RULES, link_text_problem, pattern_problem, site_host,
};
use ardia_state::link_routing::{route_group_name, route_groups};
use serde_json::{Map, Value, json};

use super::kit::{bad, didnt, failed, no_window, now, refused, shown};
use super::schema;
use super::table::{SocketMethod, method};
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;

const UNSAVED: &str = "air-traffic.json couldn't be saved.";

fn config_value(s: &BrowserState) -> Value {
    s.air_traffic.to_value()
}

fn rules_of(config: &Value) -> Vec<Value> {
    config["rules"].as_array().cloned().unwrap_or_default()
}

fn rule_of(s: &BrowserState, id: Option<&Value>) -> Result<Value, ControlError> {
    rules_of(&config_value(s))
        .into_iter()
        .find(|r| id.is_some_and(|id| r["id"] == *id))
        .ok_or_else(|| no_window(format!("There's no Air Traffic rule {}.", shown(id))))
}

fn condition_of(value: &Value) -> Result<Value, ControlError> {
    let empty = Map::new();
    let fields = value.as_object().unwrap_or(&empty);
    let kind = fields
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let others: Vec<&String> = fields.keys().filter(|k| *k != "kind").collect();
    let only = |key: &str| -> Result<String, ControlError> {
        match fields.get(key).and_then(Value::as_str) {
            Some(text) if others.iter().all(|k| *k == key) => Ok(text.to_owned()),
            _ => Err(bad(format!(
                "when of kind {kind} takes {key} and nothing else."
            ))),
        }
    };
    match kind {
        "any" => {
            if !others.is_empty() {
                return Err(bad("when of kind any takes nothing else."));
            }
            Ok(json!({ "kind": "any" }))
        }
        "site" => {
            let typed = only("host")?;
            let host = site_host(&typed)
                .ok_or_else(|| bad(format!("{typed} isn't a site like example.com.")))?;
            Ok(json!({ "kind": "site", "host": host }))
        }
        "pattern" => {
            let pattern = only("pattern")?.trim().to_owned();
            if let Some(problem) = pattern_problem(&pattern) {
                return Err(bad(format!("pattern: {problem}.")));
            }
            Ok(json!({ "kind": "pattern", "pattern": pattern }))
        }
        _ => {
            let text = only("text")?;
            if let Some(problem) = link_text_problem(kind == "equals", &text) {
                return Err(bad(format!("text: {problem}.")));
            }
            Ok(json!({ "kind": kind, "text": text }))
        }
    }
}

fn profile_of(s: &BrowserState, value: &Value) -> Result<Value, ControlError> {
    if value.is_null() {
        return Ok(Value::Null);
    }
    let usable = value.as_str().is_some_and(|id| {
        let id = ardia_state::ProfileId::new(id);
        s.profiles.contains_key(&id) && !id.is_incognito()
    });
    if !usable {
        return Err(no_window(format!(
            "There's no profile {}.",
            shown(Some(value))
        )));
    }
    Ok(value.clone())
}

fn usable_now(s: &BrowserState, profile: &Value, key: &str) -> bool {
    profile.as_str().is_some_and(|p| {
        route_groups(s, &ardia_state::ProfileId::new(p))
            .iter()
            .any(|g| g.key == key)
    })
}

fn key_in_shared_folder(c: &AppCoordinator, s: &BrowserState, profile: &Value, key: &str) -> bool {
    let Some(folders) = crate::sync_engine::ui_bridge::shared_folders(c) else {
        return false;
    };
    let Some(profile) = profile.as_str() else {
        return false;
    };
    s.groups.values().any(|g| {
        g.profile_id.as_str() == profile
            && g.pin_key() == key
            && ardia_state::groups::root(&s.groups, g.id.as_str()).is_some_and(|root| {
                crate::shared_folders::shared_group_of(s, &folders, &root).is_some()
            })
    })
}

fn target_of(
    s: &BrowserState,
    p: &Value,
    base: &Value,
) -> Result<Map<String, Value>, ControlError> {
    let profile = match p.get("profile") {
        Some(v) => profile_of(s, v)?,
        None => base.get("profileId").cloned().unwrap_or(Value::Null),
    };
    let open = p
        .get("open")
        .and_then(Value::as_str)
        .or_else(|| base.get("open").and_then(Value::as_str))
        .unwrap_or("tab")
        .to_owned();
    let kept = if p.get("profile").is_some() || open != "tab" {
        None
    } else {
        base.get("groupKey")
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    let group = match p.get("group") {
        Some(v) => v.as_str().map(str::to_owned),
        None => kept,
    };
    if let Some(key) = &group {
        if open != "tab" {
            return Err(bad("Only links opened as a tab go into a group."));
        }
        if p.get("group").is_some() && (profile.is_null() || !usable_now(s, &profile, key)) {
            return Err(no_window(format!(
                "There's no group {key} in that profile; airTraffic.rules lists them."
            )));
        }
    }
    let mut out = Map::new();
    out.insert("profileId".into(), profile);
    out.insert("open".into(), json!(open));
    if let Some(key) = group {
        out.insert("groupKey".into(), json!(key));
    }
    Ok(out)
}

fn from_of(value: &Value) -> Result<Value, ControlError> {
    if value.is_null() {
        return Ok(Value::Null);
    }
    let name = value
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    let bundle = value.get("bundleId").and_then(Value::as_str).map(str::trim);
    if name.is_empty() || bundle.is_some_and(str::is_empty) {
        return Err(bad(
            "from is {name, bundleId?}, an app's name and its bundle id.",
        ));
    }
    Ok(json!({ "bundleId": bundle, "name": name }))
}

fn draft_of(
    c: &AppCoordinator,
    s: &BrowserState,
    p: &Value,
    base: &Value,
    turning_off_ok: bool,
) -> Result<Value, ControlError> {
    let from = match p.get("from") {
        Some(v) => from_of(v)?,
        None => base.get("from").cloned().unwrap_or(Value::Null),
    };
    let when = match p.get("when") {
        Some(v) => condition_of(v)?,
        None => base
            .get("when")
            .cloned()
            .unwrap_or(json!({ "kind": "any" })),
    };
    let enabled = p
        .get("enabled")
        .and_then(Value::as_bool)
        .or_else(|| base.get("enabled").and_then(Value::as_bool))
        .unwrap_or(true);
    let target = target_of(s, p, base)?;
    if enabled
        && let (Some(key), Some(profile)) = (
            target.get("groupKey").and_then(Value::as_str),
            target.get("profileId"),
        )
        && key_in_shared_folder(c, s, profile, key)
    {
        let tail = if turning_off_ok {
            " The rule can still be turned off."
        } else {
            ""
        };
        return Err(refused(format!(
            "Group {key} is a shared folder; {}, so links from other apps can't be sent into it from here.{tail}",
            crate::control_apply::SHARED_GROUPS_SIDEBAR_ONLY
        )));
    }
    let mut out = Map::new();
    out.insert("enabled".into(), json!(enabled));
    out.insert("from".into(), from);
    out.insert("when".into(), when);
    out.extend(target);
    Ok(Value::Object(out))
}

fn save(c: &AppCoordinator, doc: Value) -> Result<(), ControlError> {
    c.dispatch_action(Action::SetAirTraffic {
        config: AirTrafficConfig::from_value(&doc),
    })
    .map(|_| ())
    .map_err(|_| failed(UNSAVED))
}

fn new_rule_id() -> String {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let count = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let base36 = |mut v: u128| {
        let digits = b"0123456789abcdefghijklmnopqrstuvwxyz";
        let mut out = Vec::new();
        loop {
            out.push(digits[(v % 36) as usize]);
            v /= 36;
            if v == 0 {
                break;
            }
        }
        out.reverse();
        String::from_utf8(out).unwrap_or_default()
    };
    let salt = base36(u128::from(since.subsec_nanos()) * 7919 + u128::from(count) * 104_729);
    let salt: String = format!("{salt:0>5}").chars().rev().take(5).collect();
    format!("r{}{}", base36(since.as_millis()), salt)
}

fn rules(c: &AppCoordinator, _: u64, _: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let config = config_value(&s);
    let profiles: Vec<Value> = s
        .profile_order
        .iter()
        .filter(|p| !p.is_incognito())
        .filter_map(|p| {
            let profile = s.profiles.get(p)?;
            let groups: Vec<Value> = route_groups(&s, p)
                .into_iter()
                .map(|g| json!({ "key": g.key, "name": g.name }))
                .collect();
            Some(json!({ "id": p, "name": profile.name, "groups": groups }))
        })
        .collect();
    Ok(json!({
        "rules": config["rules"],
        "fallback": config["fallback"],
        "fallbackChosen": config.get("fallbackChosen") == Some(&Value::Bool(true)),
        "profiles": profiles,
    }))
}

fn add_rule(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let base = json!({ "enabled": true, "from": null, "when": { "kind": "any" }, "profileId": null, "open": "tab" });
    let mut draft = draft_of(c, &s, p, &base, false)?;
    let mut doc = config_value(&s);
    let mut list = rules_of(&doc);
    if list.len() >= MAX_RULES {
        return Err(refused(format!("There are already {MAX_RULES} rules.")));
    }
    let id = new_rule_id();
    if list.iter().any(|r| r["id"] == id.as_str()) {
        return Err(refused("A rule with that id exists."));
    }
    draft["id"] = json!(id);
    list.push(draft);
    doc["rules"] = Value::Array(list);
    save(c, doc)?;
    rule_of(&now(c), Some(&json!(id)))
}

fn update_rule(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let was = rule_of(&s, p.get("id"))?;
    let rest: Map<String, Value> = p
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, _)| *k != "id")
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if rest.is_empty() {
        return Err(bad("airTraffic.updateRule needs something to change."));
    }
    let mut draft = draft_of(c, &s, &Value::Object(rest), &was, true)?;
    draft["id"] = was["id"].clone();
    let mut doc = config_value(&s);
    let list: Vec<Value> = rules_of(&doc)
        .into_iter()
        .map(|r| {
            if r["id"] == was["id"] {
                draft.clone()
            } else {
                r
            }
        })
        .collect();
    doc["rules"] = Value::Array(list);
    let expected = AirTrafficConfig::from_value(&doc).to_value();
    save(c, doc)?;
    let after = rule_of(&now(c), Some(&was["id"]))?;
    let wanted = rules_of(&expected)
        .into_iter()
        .find(|r| r["id"] == was["id"]);
    if wanted.as_ref() != Some(&after) {
        return Err(didnt(UNSAVED));
    }
    Ok(after)
}

fn remove_rule(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let rule = rule_of(&s, p.get("id"))?;
    let mut config = (*s.air_traffic).clone();
    config.remove(rule["id"].as_str().unwrap_or_default());
    c.dispatch_action(Action::SetAirTraffic { config })
        .map_err(|_| failed(UNSAVED))?;
    if rules_of(&config_value(&now(c)))
        .iter()
        .any(|r| r["id"] == rule["id"])
    {
        return Err(didnt(UNSAVED));
    }
    Ok(json!({ "ok": true }))
}

fn move_rule(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let rule = rule_of(&s, p.get("id"))?;
    let id = rule["id"].as_str().unwrap_or_default().to_owned();
    let count = s.air_traffic.rules.len();
    let to = (p["index"].as_u64().unwrap_or(0) as usize).min(count.saturating_sub(1));
    let mut config = (*s.air_traffic).clone();
    if config.place(&id, to) {
        c.dispatch_action(Action::SetAirTraffic { config })
            .map_err(|_| failed(UNSAVED))?;
    }
    let after = now(c);
    if after
        .air_traffic
        .rules
        .iter()
        .position(|r| r.id.as_str() == id)
        != Some(to)
    {
        return Err(didnt(UNSAVED));
    }
    Ok(Value::Array(
        after
            .air_traffic
            .rules
            .iter()
            .map(|r| json!(r.id.as_str()))
            .collect(),
    ))
}

fn set_fallback(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let clearing = p.get("open").is_some_and(Value::is_null);
    if clearing && (p.get("profile").is_some() || p.get("group").is_some()) {
        return Err(bad(
            "open: null clears the fallback and takes nothing else.",
        ));
    }
    let target = if clearing {
        None
    } else {
        Some(target_of(
            &s,
            p,
            &json!({ "profileId": null, "open": "tab" }),
        )?)
    };
    if let Some(t) = &target
        && let (Some(key), Some(profile)) = (
            t.get("groupKey").and_then(Value::as_str),
            t.get("profileId"),
        )
        && key_in_shared_folder(c, &s, profile, key)
    {
        return Err(refused(format!(
            "Group {key} is a shared folder; {}, so links from other apps can't be sent into it from here.",
            crate::control_apply::SHARED_GROUPS_SIDEBAR_ONLY
        )));
    }
    let mut doc = config_value(&s);
    doc["fallback"] = target.map_or(Value::Null, Value::Object);
    doc["fallbackChosen"] = json!(true);
    let expected = AirTrafficConfig::from_value(&doc).to_value();
    save(c, doc)?;
    let after = config_value(&now(c));
    if after.get("fallbackChosen") != Some(&Value::Bool(true))
        || after["fallback"] != expected["fallback"]
    {
        return Err(didnt(UNSAVED));
    }
    Ok(json!({ "fallback": after["fallback"] }))
}

fn test(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let typed = p["url"].as_str().unwrap_or_default();
    let Some(url) = ardia_state::link_routing::preview_url(typed) else {
        return Err(bad(format!("{typed} isn't a link Ardia can open.")));
    };
    let source = LinkSource {
        bundle_id: p
            .get("from")
            .and_then(|f| f.get("bundleId"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        app_name: p
            .get("from")
            .and_then(|f| f.get("name"))
            .and_then(Value::as_str)
            .map(str::to_owned),
    };
    let decision = s.route_link(&url, &source);
    let decided = decision.by.is_some();
    let open = if decided {
        decision.open.key()
    } else if s.settings.open_links_in_little_ardia
        && url::Url::parse(&url).is_ok_and(|u| matches!(u.scheme(), "http" | "https"))
    {
        "littleArdia"
    } else {
        "tab"
    };
    let used_last = match &decision.by {
        Some(ardia_state::air_traffic::RoutedBy::Rule(id)) => s
            .air_traffic
            .rules
            .iter()
            .find(|r| &r.id == id)
            .is_none_or(|r| r.target.profile_id.is_none()),
        Some(ardia_state::air_traffic::RoutedBy::Fallback) => s
            .air_traffic
            .fallback
            .as_ref()
            .is_none_or(|t| t.profile_id.is_none()),
        None => true,
    };
    let group = decision
        .group_key
        .as_deref()
        .and_then(|key| route_group_name(&s, &decision.profile_id, key));
    Ok(json!({
        "ok": true,
        "url": url,
        "dropped": false,
        "profileName": s.profiles.get(&decision.profile_id).map(|p| p.name.clone()).unwrap_or_default(),
        "groupName": group,
        "usedLast": used_last,
        "open": open,
    }))
}

fn source_app_schema(kind: Value) -> Value {
    json!({
        "type": kind,
        "properties": {
            "name": schema::text("The app's name, like Slack"),
            "bundleId": schema::text("Its bundle id, like com.tinyspeck.slackmacgap")
        },
        "required": ["name"],
        "additionalProperties": false,
        "description": "The app the link comes from; any app when null"
    })
}

fn rule_properties() -> Value {
    json!({
        "from": source_app_schema(json!(["object", "null"])),
        "when": {
            "type": "object",
            "properties": {
                "kind": schema::one_of(&["any", "site", "pattern", "contains", "equals"], "any link, a site, a match pattern, or text the link contains or equals"),
                "host": schema::text("For site: example.com"),
                "pattern": schema::text("For pattern: *github* or https://*.example.com/docs/*"),
                "text": schema::text("For contains and equals")
            },
            "required": ["kind"],
            "additionalProperties": false,
            "description": "Which links"
        },
        "profile": {"type": ["string", "null"], "description": "A profile id from profiles.list; null for the profile used last"},
        "open": schema::one_of(&["tab", "window", "littleArdia"], "Open as a tab, a new window or in Little Ardia"),
        "group": {"type": ["string", "null"], "description": "A group key from airTraffic.rules; only when open is tab"},
        "enabled": schema::bool("On or off")
    })
}

fn update_rule_params() -> Value {
    let mut properties = rule_properties();
    if let Some(fields) = properties.as_object_mut() {
        fields.shift_insert(
            0,
            "id".into(),
            schema::id("A rule id from airTraffic.rules"),
        );
    }
    schema::obj(properties, &["id"])
}

pub const METHODS: &[SocketMethod] = &[
    method! {
        "airTraffic.rules", false, Now(rules), "{rules, fallback, fallbackChosen, profiles: [{id, name, groups: [{key, name}]}]}",
        "Air Traffic Control: the rules routing links from other apps, the Everything Else choice, and the profiles and groups a rule can send to",
        schema::empty()
    },
    method! {
        "airTraffic.addRule", true, Now(add_rule), "{id, enabled, from, when, profileId, open, groupKey?}",
        "Add a rule at the end; any app, any link, a tab in the last used profile unless given",
        schema::obj(rule_properties(), &[])
    },
    method! {
        "airTraffic.updateRule", true, Now(update_rule), "{id, enabled, from, when, profileId, open, groupKey?}",
        "Change a rule",
        update_rule_params()
    },
    method! {
        "airTraffic.removeRule", true, Now(remove_rule), "{ok}",
        "Delete a rule",
        schema::obj(
            json!({ "id": schema::id("A rule id from airTraffic.rules") }),
            &["id"],
        )
    },
    method! {
        "airTraffic.moveRule", true, Now(move_rule), "[rule id]",
        "Move a rule; the first rule that matches a link wins",
        schema::obj(json!({
            "id": schema::id("A rule id from airTraffic.rules"),
            "index": { "type": "integer", "minimum": 0, "description": "Its new place, 0 first" }
        }), &["id", "index"])
    },
    method! {
        "airTraffic.setFallback", true, Now(set_fallback), "{fallback}",
        "Where links no rule matches go (Everything Else); open: null puts them back to Ardia's usual choice",
        schema::obj(json!({
            "profile": {"type": ["string", "null"], "description": "A profile id from profiles.list; null for the profile used last"},
            "open": {"type": ["string", "null"], "enum": ["tab", "window", "littleArdia", null], "description": "tab, window or littleArdia; null clears it"},
            "group": {"type": ["string", "null"], "description": "A group key from airTraffic.rules; only when open is tab"}
        }), &["open"])
    },
    method! {
        "airTraffic.test", false, Now(test), "{ok, url, dropped, profileName, groupName, usedLast, open}",
        "Where a link from an app would open now, as the Settings pane's tester shows it",
        schema::obj(json!({
            "url": schema::text("A link"),
            "from": source_app_schema(json!("object"))
        }), &["url"])
    },
];
