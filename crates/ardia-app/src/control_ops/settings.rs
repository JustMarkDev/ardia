use std::sync::LazyLock;

use ardia_state::BrowserState;
use ardia_state::actions::Action;
use ardia_state::model::TabLayout;
use ardia_state::omnibox::engines::SearchEngine;
use ardia_state::settings::{Settings, SettingsPatch};
use serde_json::{Map, Value, json};

use super::kit::{bad, didnt, expect, no_window, now, refused, shown};
use super::schema::{empty, id, ids, obj, text};
use super::table::{SocketMethod, method};
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;
use crate::plugins::defaults::{CONFIG_SETTING_KEYS, same_value};

const OWN_METHOD: &[(&str, &str)] = &[
    ("defaultProfileId", "profiles.setDefault"),
    (
        "customSearchEngines",
        "search.add, search.update and search.remove",
    ),
    (
        "customSiteSearches",
        "search.addSite, search.updateSite and search.removeSite",
    ),
    (
        crate::program_control::CONTROL_KEY,
        "nothing: the ardia command can't switch its own control",
    ),
    (
        "cliPrivateWindows",
        "nothing: a program can't let itself into private windows",
    ),
    (
        "cliRemoteControl",
        "nothing: a program can't enable remote control on its own",
    ),
    (
        "showCliPill",
        "nothing: the ardia command can't hide its own control pill",
    ),
    (
        "allowJavaScriptFromAppleEvents",
        "nothing: it would let any AppleScript run script in every page",
    ),
    (
        "extensionSearchEngines",
        "nothing: it mirrors the search engines extensions add, so install, turn off or remove the extension (extensions.*)",
    ),
];

const RULED: &[&str] = &[
    "pageEngine",
    "websiteEngines",
    "protectedVideoInWebKit",
    "newTabUrl",
    "customSearchUrl",
];

const NO_WEBKIT: &str =
    "WebKit isn't part of Ardia on this platform, so pages always open in Chromium";

static SETTING_ROWS: LazyLock<Vec<Value>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("setting_schemas.json")).unwrap_or_default()
});

fn setting_row(key: &str) -> Option<&'static Value> {
    SETTING_ROWS.iter().find(|row| row["key"] == key)
}

fn setting_keys() -> impl Iterator<Item = &'static str> {
    SETTING_ROWS.iter().filter_map(|row| row["key"].as_str())
}

fn is_setting(key: &str) -> bool {
    setting_row(key).is_some() && Settings::info(key).is_some()
}

fn known_setting_keys() -> impl Iterator<Item = &'static str> {
    setting_keys().filter(|key| Settings::info(key).is_some())
}

fn why_not(key: &str) -> Option<String> {
    if !is_setting(key) {
        return Some(format!("{key} isn't a setting"));
    }
    if CONFIG_SETTING_KEYS.contains(&key) || RULED.contains(&key) {
        return None;
    }
    Some(match OWN_METHOD.iter().find(|(k, _)| *k == key) {
        Some((_, own)) => format!("{key} is set with {own}"),
        None => format!("{key} can't be set from the ardia command yet"),
    })
}

fn value_of(settings: &Settings, key: &str) -> Value {
    settings.get(key).unwrap_or(Value::Null)
}

fn get(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let keys: Vec<String> = match p.get("keys").and_then(Value::as_array) {
        Some(list) => list
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        None => known_setting_keys().map(str::to_owned).collect(),
    };
    let unknown: Vec<&str> = keys
        .iter()
        .map(String::as_str)
        .filter(|k| !is_setting(k))
        .collect();
    if !unknown.is_empty() {
        return Err(bad(format!("Not settings: {}.", unknown.join(", "))));
    }
    Ok(Value::Object(
        keys.iter()
            .map(|k| (k.clone(), value_of(&s.settings, k)))
            .collect(),
    ))
}

fn shortcuts_input() -> Value {
    json!({
        "type": "object",
        "additionalProperties": { "type": "string" },
        "description": "Command id to a shortcut like \"cmd+shift+t\" or \"⇧⌘T\", or \"\" for none; settings.set adds these to the custom shortcuts",
    })
}

fn schema(_: &AppCoordinator, _: u64, _: &Value) -> Result<Value, ControlError> {
    let defaults = Settings::default();
    let rows: Vec<Value> = known_setting_keys()
        .map(|key| {
            let schema = if key == "shortcuts" {
                shortcuts_input()
            } else {
                setting_row(key).map_or_else(|| json!({}), |row| row["schema"].clone())
            };
            let mut row = json!({
                "key": key,
                "schema": schema,
                "default": value_of(&defaults, key),
                "writable": why_not(key).is_none(),
            });
            if let Some(why) = why_not(key) {
                row["why"] = json!(why);
            }
            row["synced"] = json!(Settings::info(key).is_some_and(|info| info.synced));
            row
        })
        .collect();
    Ok(Value::Array(rows))
}

fn controlling_extension(settings: &Settings) -> Option<(String, String)> {
    settings
        .extension_search_engines
        .iter()
        .find(|e| e.is_default)
        .map(|e| (e.extension_id.clone(), e.extension_name.clone()))
}

fn refuse_while_extension_controls_search(settings: &Settings) -> Result<(), ControlError> {
    match controlling_extension(settings) {
        Some((_, name)) => {
            let who = if name.is_empty() {
                "An extension".to_owned()
            } else {
                name
            };
            Err(refused(format!(
                "{who} controls the default search engine; turn it off or change its settings first."
            )))
        }
        None => Ok(()),
    }
}

fn shaped(
    settings: &Settings,
    key: &str,
    value: &Value,
    then: impl FnOnce() -> Result<Vec<(String, Value)>, String>,
) -> Result<Vec<(String, Value)>, String> {
    let mut probe = settings.clone();
    if probe.set(key, value).is_err() {
        return Err(format!("{key} isn't a value Settings can choose"));
    }
    then()
}

fn needs_webkit(
    settings: &Settings,
    key: &str,
    value: &Value,
    then: impl FnOnce() -> Result<Vec<(String, Value)>, String>,
) -> Result<Vec<(String, Value)>, String> {
    shaped(settings, key, value, || {
        let default = value_of(&Settings::default(), key);
        if AppCoordinator::SUPPORTS_WEBKIT || same_value(value, &default) {
            then()
        } else {
            Err(format!("{key}: {NO_WEBKIT}"))
        }
    })
}

fn has_scheme(text: &str) -> bool {
    let Some((scheme, rest)) = text.split_once("://") else {
        return false;
    };
    let _ = rest;
    let mut chars = scheme.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || "_+.-".contains(c))
}

fn typed_site(typed: &str) -> Option<String> {
    let trimmed = typed.trim();
    let url = if has_scheme(trimmed) {
        trimmed.to_owned()
    } else {
        ardia_state::omnibox::url::resolve_input(trimmed, "")
    };
    ardia_state::engines::site_of(&url)
}

fn web_prefix(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"));
    rest.and_then(|r| r.chars().next())
        .is_some_and(|c| !"/?#".contains(c) && !c.is_whitespace())
}

fn rule(
    key: &str,
    value: &Value,
    settings: &Settings,
    requested: &Map<String, Value>,
) -> Result<Vec<(String, Value)>, String> {
    let one = |v: Value| Ok(vec![(key.to_owned(), v)]);
    match key {
        "pageEngine" => shaped(settings, key, value, || {
            if value == "webkit" && !AppCoordinator::SUPPORTS_WEBKIT {
                Err(format!("pageEngine: {NO_WEBKIT}"))
            } else {
                one(value.clone())
            }
        }),
        "websiteEngines" => needs_webkit(settings, key, value, || {
            let mut rules = Map::new();
            for (typed, engine) in value.as_object().into_iter().flatten() {
                let Some(site) = typed_site(typed) else {
                    return Err(format!(
                        "websiteEngines: {typed} isn't a website address, like netflix.com"
                    ));
                };
                rules.insert(site, engine.clone());
            }
            one(Value::Object(rules))
        }),
        "protectedVideoInWebKit" => needs_webkit(settings, key, value, || one(value.clone())),
        "newTabUrl" => shaped(settings, key, value, || {
            let url = value.as_str().unwrap_or_default().trim().to_owned();
            if !url.is_empty() && ardia_state::new_tab_home::home_address(&url).is_none() {
                return Err("newTabUrl: a New Tab page is an http or https address, about:blank, an extension page or an Ardia page".into());
            }
            one(json!(url))
        }),
        "customSearchUrl" => {
            shaped(settings, key, value, || {
                let url = value.as_str().unwrap_or_default().trim().to_owned();
                if url.is_empty() {
                    if requested.get("searchEngine").and_then(Value::as_str) == Some("custom") {
                        return Err("customSearchUrl: the Custom engine can't be the default without its URL".into());
                    }
                    let fall_back = settings.search_engine == "custom"
                        && !requested.contains_key("searchEngine");
                    let mut out = vec![("customSearchUrl".to_owned(), json!(""))];
                    if fall_back {
                        out.push((
                            "searchEngine".into(),
                            json!(Settings::default().search_engine),
                        ));
                    }
                    return Ok(out);
                }
                if !web_prefix(&url) {
                    return Err(
                        "customSearchUrl: enter a URL that starts with http:// or https://".into(),
                    );
                }
                if !url.contains("%s") {
                    return Err(
                        "customSearchUrl: the URL must contain %s where the search terms go".into(),
                    );
                }
                let taken = ardia_state::omnibox::engines::all_engines(
                    &settings.custom_search_engines,
                    &settings.extension_search_engines,
                    &settings.custom_search_url,
                )
                .iter()
                .any(|e| e.id != "custom" && e.keyword.to_lowercase() == "custom");
                if taken {
                    return Err(
                        "customSearchUrl: “custom” is already used by another search engine".into(),
                    );
                }
                one(json!(url))
            })
        }
        _ => Err(format!("{key} isn't a setting")),
    }
}

fn merge(into: &mut Vec<(String, Value)>, more: Vec<(String, Value)>) {
    for (key, value) in more {
        into.retain(|(k, _)| *k != key);
        into.push((key, value));
    }
}

fn with_values(settings: &Settings, values: &[(String, Value)]) -> Settings {
    let mut out = settings.clone();
    for (key, value) in values {
        let _ = out.set(key, value);
    }
    out
}

fn search_problem(before: &Settings, after: &Settings) -> Option<String> {
    if before.search_engine == after.search_engine
        && before.custom_search_url == after.custom_search_url
    {
        return None;
    }
    let exists = ardia_state::omnibox::engines::all_engines(
        &after.custom_search_engines,
        &after.extension_search_engines,
        &after.custom_search_url,
    )
    .iter()
    .any(|e| e.id == after.search_engine);
    (!exists).then(|| {
        format!(
            "searchEngine {} wouldn't exist after this change",
            after.search_engine
        )
    })
}

fn window_layouts(s: &BrowserState) -> Vec<(String, TabLayout)> {
    s.windows
        .keys()
        .map(|id| (id.to_string(), s.tab_layout(id.as_str())))
        .collect()
}

fn apply(
    c: &AppCoordinator,
    values: &Map<String, Value>,
    label: &str,
    replaced: Vec<(String, Value)>,
) -> Result<Value, ControlError> {
    let refusals: Vec<String> = values.keys().filter_map(|k| why_not(k)).collect();
    if !refusals.is_empty() {
        return Err(refused(format!("{}.", refusals.join("; "))));
    }
    let before = now(c);
    let settings = &before.settings;
    if values.contains_key("searchEngine") {
        refuse_while_extension_controls_search(settings)?;
    }
    let mut from_rules = Vec::new();
    let mut rule_problems = Vec::new();
    for (key, value) in values.iter().filter(|(k, _)| RULED.contains(&k.as_str())) {
        match rule(key, value, settings, values) {
            Ok(patch) => merge(&mut from_rules, patch),
            Err(problem) => rule_problems.push(problem),
        }
    }
    let plain: Map<String, Value> = values
        .iter()
        .filter(|(k, _)| !RULED.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let base = with_values(settings, &from_rules);
    let checked = crate::config_settings::checked(label, &plain, &base, &before.profile_order);
    let mut problems = checked.problems;
    problems.extend(rule_problems.into_iter().map(|p| format!("{label}: {p}")));
    let mut merged = from_rules;
    merge(&mut merged, checked.values);
    merge(&mut merged, replaced);
    if problems.is_empty()
        && let Some(problem) = search_problem(settings, &with_values(settings, &merged))
    {
        problems.push(format!("{label}: {problem}"));
    }
    if !problems.is_empty() {
        return Err(bad(problems.join("; ")));
    }
    let patch: Vec<(String, Value)> = merged
        .into_iter()
        .filter(|(k, v)| k == "tabLayout" || !same_value(v, &value_of(settings, k)))
        .collect();
    let layouts = window_layouts(&before);
    if !patch.is_empty() {
        let update = patch
            .iter()
            .fold(SettingsPatch::new(), |p, (k, v)| p.set(k, v.clone()));
        c.dispatch_action(Action::UpdateSettings {
            patch: update,
            from_sync: false,
        })
        .map_err(|e| didnt(e.to_string()))?;
    }
    let after = now(c);
    let moved = patch.iter().any(|(k, _)| k == "tabLayout") && window_layouts(&after) != layouts;
    let mut changed: Vec<String> = patch
        .iter()
        .map(|(k, _)| k.clone())
        .filter(|k| !same_value(&value_of(&after.settings, k), &value_of(settings, k)))
        .collect();
    if moved && !changed.iter().any(|k| k == "tabLayout") {
        changed.push("tabLayout".into());
    }
    let shown_values: Map<String, Value> = values
        .keys()
        .map(|k| (k.clone(), value_of(&after.settings, k)))
        .collect();
    Ok(json!({ "changed": changed, "values": shown_values }))
}

fn set(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let empty = Map::new();
    let values = p.get("values").and_then(Value::as_object).unwrap_or(&empty);
    apply(c, values, "settings.set", Vec::new())
}

fn reset(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let defaults = Settings::default();
    let keys: Vec<&str> = p
        .get("keys")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let values: Map<String, Value> = keys
        .iter()
        .map(|k| ((*k).to_owned(), defaults.get(k).unwrap_or(Value::Null)))
        .collect();
    let replaced = if keys.contains(&"shortcuts") {
        vec![("shortcuts".to_owned(), value_of(&defaults, "shortcuts"))]
    } else {
        Vec::new()
    };
    apply(c, &values, "settings.reset", replaced)
}

fn engine_rows(s: &BrowserState) -> Vec<Value> {
    let effective = s.default_search_engine().id;
    let controlling = controlling_extension(&s.settings);
    s.search_engines()
        .into_iter()
        .map(|e: SearchEngine| {
            let mut row = json!({
                "id": e.id,
                "name": e.name,
                "keyword": e.keyword,
                "url": e.url,
                "custom": e.custom,
                "default": e.id == effective,
            });
            if let Some(color) = e.brand_color {
                row["brandColor"] = json!(color);
            }
            if e.id == effective
                && let Some((extension, _)) = &controlling
            {
                row["controlledBy"] = json!(extension);
            }
            row
        })
        .collect()
}

fn engine_of(s: &BrowserState, value: Option<&Value>) -> Result<Value, ControlError> {
    engine_rows(s)
        .into_iter()
        .find(|e| value.is_some_and(|v| e["id"] == *v))
        .ok_or_else(|| no_window(format!("There's no search engine {}.", shown(value))))
}

fn engines(c: &AppCoordinator, _: u64, _: &Value) -> Result<Value, ControlError> {
    Ok(Value::Array(engine_rows(&now(c))))
}

fn set_default(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let engine = engine_of(&s, p.get("id"))?;
    refuse_while_extension_controls_search(&s.settings)?;
    let id = engine["id"].as_str().unwrap_or_default().to_owned();
    c.dispatch_action(Action::UpdateSettings {
        patch: SettingsPatch::new().set("searchEngine", id.clone()),
        from_sync: false,
    })
    .map_err(|e| didnt(e.to_string()))?;
    let after = now(c);
    expect(
        after.default_search_engine().id == id,
        format!(
            "{} isn't the default.",
            engine["name"].as_str().unwrap_or_default()
        ),
    )?;
    engine_of(&after, Some(&json!(id)))
}

fn field<'a>(p: &'a Value, key: &str, was: Option<&'a Value>) -> &'a str {
    p.get(key)
        .and_then(Value::as_str)
        .or_else(|| was.and_then(|w| w[key].as_str()))
        .unwrap_or_default()
}

fn optional_field<'a>(p: &'a Value, key: &str, was: Option<&'a Value>) -> &'a str {
    match p.get(key) {
        Some(Value::String(text)) => text.as_str(),
        Some(_) => "",
        None => was.and_then(|w| w[key].as_str()).unwrap_or_default(),
    }
}

fn write_engine(c: &AppCoordinator, patch: SettingsPatch) -> Result<(), ControlError> {
    c.dispatch_action(Action::UpdateSettings {
        patch,
        from_sync: false,
    })
    .map(|_| ())
    .map_err(|e| didnt(e.to_string()))
}

fn add(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let patch = ardia_ui::settings::subpages::engine_patch_with_color(
        &s.settings,
        None,
        field(p, "name", None),
        field(p, "keyword", None),
        field(p, "url", None),
        optional_field(p, "brandColor", None),
    )
    .map_err(bad)?;
    let before: std::collections::HashSet<String> = s
        .settings
        .custom_search_engines
        .iter()
        .map(|e| e.id.clone())
        .collect();
    write_engine(c, patch)?;
    let after = now(c);
    let made = after
        .settings
        .custom_search_engines
        .iter()
        .find(|e| !before.contains(&e.id))
        .map(|e| e.id.clone());
    let Some(made) = made else {
        return Err(didnt("the engine wasn't added."));
    };
    engine_of(&after, Some(&json!(made)))
}

fn refuse_built_in(was: &Value, verb: &str) -> Result<(), ControlError> {
    if was["custom"] == true {
        return Ok(());
    }
    Err(refused(format!(
        "{} is built in; only engines added in Settings {verb}.",
        was["name"].as_str().unwrap_or_default()
    )))
}

fn refuse_legacy_engine(s: &BrowserState, was: &Value) -> Result<(), ControlError> {
    if was["id"] == "custom"
        && !s
            .settings
            .custom_search_engines
            .iter()
            .any(|e| e.id == "custom")
    {
        return Err(refused(
            "The Custom engine comes from the custom search URL setting, which the socket doesn't change; edit it in Settings › Search.",
        ));
    }
    Ok(())
}

fn update(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let was = engine_of(&s, p.get("id"))?;
    refuse_built_in(&was, "change")?;
    refuse_legacy_engine(&s, &was)?;
    let id = was["id"].as_str().unwrap_or_default().to_owned();
    let patch = ardia_ui::settings::subpages::engine_patch_with_color(
        &s.settings,
        Some(&id),
        field(p, "name", Some(&was)),
        field(p, "keyword", Some(&was)),
        field(p, "url", Some(&was)),
        optional_field(p, "brandColor", Some(&was)),
    )
    .map_err(bad)?;
    write_engine(c, patch)?;
    engine_of(&now(c), Some(&json!(id)))
}

fn remove(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let was = engine_of(&s, p.get("id"))?;
    refuse_built_in(&was, "can be removed")?;
    refuse_legacy_engine(&s, &was)?;
    let id = was["id"].as_str().unwrap_or_default().to_owned();
    write_engine(
        c,
        ardia_ui::settings::subpages::remove_engine_patch(&s.settings, &id),
    )?;
    expect(
        !engine_rows(&now(c)).iter().any(|e| e["id"] == id.as_str()),
        "the engine is still there.",
    )?;
    Ok(json!({ "ok": true }))
}

fn site_rows(s: &BrowserState) -> Vec<Value> {
    s.settings
        .custom_site_searches
        .iter()
        .map(|site| {
            let mut row = json!({
                "id": site.id,
                "name": site.name,
                "keyword": site.keyword,
                "url": site.url,
                "host": site.host(),
            });
            if let Some(color) = &site.brand_color {
                row["brandColor"] = json!(color);
            }
            row
        })
        .collect()
}

fn site_of(s: &BrowserState, value: Option<&Value>) -> Result<Value, ControlError> {
    site_rows(s)
        .into_iter()
        .find(|site| value.is_some_and(|v| site["id"] == *v))
        .ok_or_else(|| no_window(format!("There's no site search {}.", shown(value))))
}

fn sites(c: &AppCoordinator, _: u64, _: &Value) -> Result<Value, ControlError> {
    Ok(Value::Array(site_rows(&now(c))))
}

fn add_site(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let patch = ardia_ui::settings::subpages::site_search_patch_for(
        &s.settings,
        None,
        field(p, "name", None),
        field(p, "keyword", None),
        field(p, "url", None),
        optional_field(p, "brandColor", None),
    )
    .map_err(bad)?;
    let before: std::collections::HashSet<String> = s
        .settings
        .custom_site_searches
        .iter()
        .map(|site| site.id.clone())
        .collect();
    write_engine(c, patch)?;
    let after = now(c);
    let made = after
        .settings
        .custom_site_searches
        .iter()
        .find(|site| !before.contains(&site.id))
        .map(|site| site.id.clone());
    let Some(made) = made else {
        return Err(didnt("the site search wasn't added."));
    };
    site_of(&after, Some(&json!(made)))
}

fn update_site(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let was = site_of(&s, p.get("id"))?;
    let id = was["id"].as_str().unwrap_or_default().to_owned();
    let patch = ardia_ui::settings::subpages::site_search_patch_for(
        &s.settings,
        Some(&id),
        field(p, "name", Some(&was)),
        field(p, "keyword", Some(&was)),
        field(p, "url", Some(&was)),
        optional_field(p, "brandColor", Some(&was)),
    )
    .map_err(bad)?;
    write_engine(c, patch)?;
    site_of(&now(c), Some(&json!(id)))
}

fn remove_site(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let was = site_of(&s, p.get("id"))?;
    let id = was["id"].as_str().unwrap_or_default().to_owned();
    write_engine(
        c,
        ardia_ui::settings::subpages::remove_site_search_patch(&s.settings, &id),
    )?;
    expect(
        !site_rows(&now(c))
            .iter()
            .any(|site| site["id"] == id.as_str()),
        "the site search is still there.",
    )?;
    Ok(json!({ "ok": true }))
}

pub const METHODS: &[SocketMethod] = &[
    method! {
        "settings.get", false, Now(get), "{key: value}",
        "Settings and their values: every one, or the keys given",
        obj(json!({ "keys": ids("Setting keys", 200) }), &[])
    },
    method! {
        "settings.schema", false, Now(schema), "[{key, schema, default, writable, why?, synced}]",
        "Every setting: its JSON schema, default, whether the command can set it, and whether it syncs",
        empty()
    },
    method! {
        "settings.set", true, Now(set), "{changed, values}",
        "Change settings, as the Settings window does; the keys and values config.json takes. Nothing changes unless every value is valid",
        obj(
            json!({
                "values": {"type": "object", "description": "Setting key to new value (settings.schema lists them)"}
            }),
            &["values"],
        )
    },
    method! {
        "settings.reset", true, Now(reset), "{changed, values}",
        "Put settings back to their defaults",
        obj(json!({ "keys": ids("Setting keys", 200) }), &["keys"])
    },
    method! {
        "search.engines", false, Now(engines), "[{id, name, keyword, url, custom, default, controlledBy?}]",
        "Search engines: built in, added in Settings and from extensions; default marks the one searches use, and controlledBy names the extension that set it",
        empty()
    },
    method! {
        "search.setDefault", true, Now(set_default), "engine",
        "Make a search engine the default; refused while an extension controls it, as Settings disables the picker",
        obj(
            json!({ "id": id("An engine id from search.engines") }),
            &["id"],
        )
    },
    method! {
        "search.add", true, Now(add), "engine",
        "Add a search engine",
        obj(
            json!({
                "name": text("Its name"),
                "keyword": text("The keyword that searches it from the address bar"),
                "url": text("Its search URL, with %s for the query"),
                "brandColor": text("Optional hex brand colour for Tab-to-search (for example #D97757)")
            }),
            &["name", "keyword", "url"],
        )
    },
    method! {
        "search.update", true, Now(update), "engine",
        "Change a search engine added in Settings",
        obj(
            json!({
                "id": text("An engine id"),
                "name": text("Its name"),
                "keyword": text("The keyword that searches it from the address bar"),
                "url": text("Its search URL, with %s for the query"),
                "brandColor": text("Optional hex brand colour for Tab-to-search, or empty string to clear")
            }),
            &["id"],
        )
    },
    method! {
        "search.remove", true, Now(remove), "{ok}",
        "Remove a search engine added in Settings",
        obj(json!({ "id": text("An engine id") }), &["id"])
    },
    method! {
        "search.sites", false, Now(sites), "[{id, name, keyword, url, host, brandColor?}]",
        "Custom Tab-to-search site shortcuts added in Settings",
        json!({ "type": "object", "properties": {}, "additionalProperties": false })
    },
    method! {
        "search.addSite", true, Now(add_site), "site",
        "Add a Tab-to-search site shortcut without changing the default search engine",
        json!({
            "type": "object",
            "properties": {
                "name": { "type": "string", "description": "Its name" },
                "keyword": { "type": "string", "description": "The shortcut or host for Tab-to-search" },
                "url": { "type": "string", "description": "Its search URL, with %s for the query" },
                "brandColor": { "type": "string", "description": "Optional hex brand colour for the Tab-to-search pulse" }
            },
            "required": ["name", "keyword", "url"],
            "additionalProperties": false
        })
    },
    method! {
        "search.updateSite", true, Now(update_site), "site",
        "Change a custom Tab-to-search site shortcut",
        json!({
            "type": "object",
            "properties": {
                "id": { "type": "string", "description": "A site search id" },
                "name": { "type": "string", "description": "Its name" },
                "keyword": { "type": "string", "description": "The shortcut or host for Tab-to-search" },
                "url": { "type": "string", "description": "Its search URL, with %s for the query" },
                "brandColor": { "type": "string", "description": "Optional hex brand colour, or empty string to clear" }
            },
            "required": ["id"],
            "additionalProperties": false
        })
    },
    method! {
        "search.removeSite", true, Now(remove_site), "{ok}",
        "Remove a custom Tab-to-search site shortcut",
        json!({
            "type": "object",
            "properties": {
                "id": { "type": "string", "description": "A site search id" }
            },
            "required": ["id"],
            "additionalProperties": false
        })
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setting_schemas_match_writability_reasons_and_sync_policy() {
        assert!(setting_keys().count() >= 130);
        for key in setting_keys() {
            let info = Settings::info(key).unwrap_or_else(|| panic!("unknown setting {key}"));
            let row = setting_row(key).expect("setting schema");
            assert_eq!(row["writable"], why_not(key).is_none(), "{key} writable");
            assert_eq!(
                row.get("why").cloned(),
                why_not(key).map(Value::from),
                "{key} why"
            );
            assert_eq!(row["synced"], info.synced, "{key} synced");
        }
    }
}
