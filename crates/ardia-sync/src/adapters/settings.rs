use std::collections::HashSet;
use std::sync::Arc;

use ardia_state::BrowserState;
use ardia_state::actions::Action;
use ardia_state::settings::{RETIRED_DEFAULTS, SETTINGS, Settings, SettingsMeta, SettingsPatch};
use ardia_state::sync_engine::scope::{
    Adapter, ApplyRecords, ExtractContext, Extraction, ScopeState, SyncRecord,
};
use ardia_state::sync_engine::{IndexMap, IndexSet};
use ardia_state::sync_engine::{canonical, hlc_wall};
use serde_json::{Value, json};

use super::{CycleContext, InTodaysNames, from_legacy};

pub const SETTING: &str = "set:";
pub const CLEAN_UP_KEY: &str = "cleanUpInactiveTabsAfterMinutes";
pub const LEGACY_CLEAN_UP_KEY: &str = "cleanUpInactiveTabsAfterHours";
const TAB_SWITCHER_MODES: [&str; 2] = ["tabSwitcherOrder", "tabSwitcherView"];
const APPLIED_SETTINGS: &str = "appliedSettings";

pub fn synced_settings() -> impl Iterator<Item = &'static str> {
    SETTINGS.iter().filter(|s| s.synced).map(|s| s.key)
}

fn is_synced(name: &str) -> bool {
    synced_settings().any(|k| k == name)
}

pub fn record_key(name: &str) -> String {
    format!(
        "{SETTING}{}",
        if name == CLEAN_UP_KEY {
            LEGACY_CLEAN_UP_KEY
        } else {
            name
        }
    )
}

fn setting_of(key: &str) -> &str {
    let name = key.get(SETTING.len()..).unwrap_or_default();
    if name == LEGACY_CLEAN_UP_KEY {
        CLEAN_UP_KEY
    } else {
        name
    }
}

fn number(v: f64) -> Value {
    ardia_state::json::js_number(v)
}

fn to_record(name: &str, value: &Value) -> Value {
    if name != CLEAN_UP_KEY {
        return value.clone();
    }
    match value.as_f64() {
        Some(minutes) => number(minutes / 60.0),
        None => Value::Null,
    }
}

fn from_record(name: &str, value: &Value) -> Option<Value> {
    if name != CLEAN_UP_KEY {
        return Some(value.clone());
    }
    if value.is_null() {
        return Some(Value::Null);
    }
    let hours = value.as_f64().filter(|h| h.is_finite() && *h > 0.0)?;
    Some(number((hours * 60.0).round().max(1.0)))
}

pub fn valid_setting_value(name: &str, value: &Value) -> bool {
    Settings::default().set(name, value).is_ok()
}

fn default_of(name: &str) -> Value {
    Settings::default().get(name).unwrap_or(Value::Null)
}

fn record_v(record: Option<&Value>) -> Option<Value> {
    record
        .and_then(|r| r.get("v"))
        .filter(|v| !v.is_null())
        .cloned()
}

pub struct SettingsAdapter {
    cx: CycleContext,
}

pub fn chosen_since_synced<'a>(
    state: &BrowserState,
    values: &IndexMap<String, Value>,
    stamp: impl Fn(&str) -> Option<&'a str>,
) -> HashSet<String> {
    values
        .keys()
        .filter(|key| {
            state
                .settings_meta
                .chosen_at
                .get(setting_of(key))
                .is_some_and(|at| stamp(key).is_none_or(|synced| *at > hlc_wall(synced) as f64))
        })
        .cloned()
        .collect()
}

pub fn adapter(cx: &CycleContext) -> Box<dyn Adapter> {
    Box::new(InTodaysNames(SettingsAdapter { cx: cx.clone() }))
}

pub fn extract_values(
    state: &BrowserState,
    base: impl Fn(&str) -> Option<Value>,
) -> IndexMap<String, Value> {
    let settings = &state.settings;
    let chosen: HashSet<&str> = state
        .settings_meta
        .chosen
        .iter()
        .map(String::as_str)
        .collect();
    let inferred: HashSet<&str> = state
        .settings_meta
        .inferred
        .iter()
        .map(String::as_str)
        .collect();
    let last = |name: &str| record_v(base(&record_key(name)).as_ref());
    let filled_in = |name: &str, value: &Value| {
        inferred.contains(name)
            && canonical(value) == canonical(&default_of(name))
            && last(name).is_none()
    };
    let from_newer = |name: &str| {
        last(name)
            .is_some_and(|v| from_record(name, &v).is_none_or(|v| !valid_setting_value(name, &v)))
    };
    let synced_elsewhere = |name: &str| last(name).is_some();
    let mut values = IndexMap::new();
    for name in synced_settings() {
        let Some(value) = settings.get(name) else {
            continue;
        };
        if !chosen.contains(name) || filled_in(name, &value) || from_newer(name) {
            continue;
        }
        if TAB_SWITCHER_MODES.contains(&name) && inferred.contains(name) && synced_elsewhere(name) {
            continue;
        }
        values.insert(record_key(name), json!({ "v": to_record(name, &value) }));
    }
    if values.contains_key(&record_key("shortcuts")) {
        for name in TAB_SWITCHER_MODES {
            let value = settings.get(name).unwrap_or(Value::Null);
            if values.contains_key(&record_key(name))
                || value == default_of(name)
                || from_newer(name)
                || synced_elsewhere(name)
            {
                continue;
            }
            values.insert(record_key(name), json!({ "v": value }));
        }
    }
    values
}

pub fn settings_patch(
    state: &BrowserState,
    visible: &IndexMap<String, Value>,
    changed: &[String],
) -> SettingsPatch {
    let mut patch = SettingsPatch::new();
    for key in changed {
        let name = setting_of(key);
        let Some(record) = visible.get(key) else {
            continue;
        };
        if *key != record_key(name) || !is_synced(name) {
            continue;
        }
        let Some(value) = record.get("v").and_then(|v| from_record(name, v)) else {
            continue;
        };
        if valid_setting_value(name, &value) {
            patch = patch.set(name, value);
        }
    }
    let chosen = &state.settings_meta.chosen;
    let modes_synced = TAB_SWITCHER_MODES
        .iter()
        .any(|n| visible.contains_key(&record_key(n)));
    let modes_explicit = modes_synced
        || TAB_SWITCHER_MODES
            .iter()
            .any(|n| chosen.iter().any(|c| c == n));
    let shortcuts = visible
        .get(&record_key("shortcuts"))
        .and_then(|r| r.get("v"))
        .filter(|v| valid_setting_value("shortcuts", v))
        .cloned();
    if modes_synced
        && TAB_SWITCHER_MODES
            .iter()
            .any(|n| changed.contains(&record_key(n)))
        && let Some(shortcuts) = &shortcuts
    {
        if !patch.contains("shortcuts") {
            patch = patch.set("shortcuts", shortcuts.clone());
        }
        for name in TAB_SWITCHER_MODES {
            if !visible.contains_key(&record_key(name))
                && !patch.contains(name)
                && !chosen.iter().any(|c| c == name)
            {
                patch = patch.set(name, default_of(name));
            }
        }
    }
    if patch.contains("shortcuts")
        && !modes_explicit
        && !TAB_SWITCHER_MODES.iter().any(|n| patch.contains(n))
    {
        for name in TAB_SWITCHER_MODES {
            patch = patch.set(name, default_of(name));
        }
    }
    patch
}

fn apply_settings_patch(
    cx: &CycleContext,
    patch: SettingsPatch,
    choice_revisions: Vec<(String, u64)>,
) -> bool {
    patch.is_empty()
        || cx
            .host
            .dispatch(Action::ApplySyncedSettings {
                patch,
                choice_revisions,
            })
            .is_ok()
}

impl Adapter for SettingsAdapter {
    fn prefix(&self) -> &str {
        SETTING
    }

    fn adopt_remote_on_join(&self) -> bool {
        true
    }

    fn extract(&mut self, cx: &ExtractContext) -> Option<Extraction> {
        let state = self.cx.view.state();
        let mut values = extract_values(&state, |key| cx.base(key));
        let mut kept = chosen_since_synced(&state, &values, |key| cx.stamp(key));
        if cx.state().rebase.is_some() {
            kept.extend(
                values
                    .keys()
                    .filter(|key| chosen_after_receipt(&state, cx.state(), key))
                    .cloned(),
            );
        }
        for key in &cx.state().unapplied {
            let Some(revision) = queued_choice_revision(cx.state(), key) else {
                continue;
            };
            let name = setting_of(key);
            if state.settings_meta.choice_revision(name) == revision {
                values.shift_remove(key);
            } else if state.settings_meta.chosen_here(name) {
                kept.insert(key.clone());
            }
        }
        let mine: HashSet<String> = values.keys().cloned().collect();
        Some(
            Extraction::of(values)
                .ignoring(move |key| !mine.contains(key))
                .keeping_local(move |key| kept.contains(key)),
        )
    }

    fn apply(
        &mut self,
        visible: &IndexMap<String, Value>,
        changed: &IndexSet<String>,
        records: &ApplyRecords,
    ) -> bool {
        let changed: Vec<String> = changed.iter().cloned().collect();
        let state = self.cx.host.state();
        let patch = settings_patch(&state, visible, &changed);
        let choice_revisions = patch
            .0
            .iter()
            .map(|(name, value)| {
                let revision = queued_choice_revision(records.state(), &record_key(name))
                    .filter(|_| state.settings.get(name).as_ref() != Some(value))
                    .unwrap_or_else(|| state.settings_meta.choice_revision(name));
                (name.clone(), revision)
            })
            .collect();
        let receipts: Vec<_> = changed
            .iter()
            .filter(|key| patch.contains(setting_of(key)))
            .filter_map(|key| {
                let record = records.record(key)?;
                let receipt = setting_receipt(records.state(), key);
                receipt
                    .is_none_or(|receipt| receipt.get("at").is_none())
                    .then(|| {
                        let revision = state.settings_meta.choice_revision(setting_of(key));
                        (
                            key.clone(),
                            json!({ "h": record.h, "at": records.now, "choiceRevision": revision }),
                        )
                    })
            })
            .collect();
        if !apply_settings_patch(&self.cx, patch, choice_revisions) {
            return false;
        }
        if !receipts.is_empty() {
            let mut applied = records
                .state()
                .other
                .get(APPLIED_SETTINGS)
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            applied.extend(receipts);
            records.set_local_metadata(APPLIED_SETTINGS, Value::Object(applied));
        }
        true
    }
}

fn chosen_here(meta: &SettingsMeta, key: &str) -> bool {
    meta.chosen.iter().any(|k| k == key) && !meta.inferred.iter().any(|k| k == key)
}

fn record_newer_than_choice(meta: &SettingsMeta, name: &str, stamp: &str) -> bool {
    meta.chosen_at
        .get(name)
        .is_some_and(|at| hlc_wall(stamp) as f64 > *at)
}

fn setting_receipt<'a>(scope: &'a ScopeState, key: &str) -> Option<&'a Value> {
    let stamp = &scope.records.get(key)?.h;
    let receipt = scope.other.get(APPLIED_SETTINGS)?.get(key)?;
    (receipt.get("h")?.as_str()? == stamp).then_some(receipt)
}

fn queued_choice_revision(scope: &ScopeState, key: &str) -> Option<u64> {
    let receipt = setting_receipt(scope, key)?;
    if receipt.get("at").is_some() {
        return None;
    }
    receipt.get("choiceRevision")?.as_u64()
}

fn chosen_after_receipt(state: &BrowserState, scope: &ScopeState, key: &str) -> bool {
    let name = setting_of(key);
    state.settings_meta.chosen_here(name)
        && setting_receipt(scope, key).is_some_and(|receipt| {
            if let Some(revision) = receipt.get("choiceRevision").and_then(Value::as_u64) {
                return state.settings_meta.choice_revision(name) > revision;
            }
            receipt
                .get("at")
                .and_then(Value::as_i64)
                .is_some_and(|applied| {
                    state
                        .settings_meta
                        .chosen_at
                        .get(name)
                        .is_some_and(|chosen| *chosen > applied as f64)
                })
        })
}

fn legacy_record_v(record: &SyncRecord) -> Option<Value> {
    from_legacy(&record.v).get("v").cloned()
}

fn settings_to_reapply(state: &BrowserState, scope: &ScopeState) -> Vec<String> {
    let meta = &state.settings_meta;
    let chosen: HashSet<&str> = meta.chosen.iter().map(String::as_str).collect();
    let inferred_mode =
        |name: &str| TAB_SWITCHER_MODES.contains(&name) && meta.inferred.iter().any(|k| k == name);
    synced_settings()
        .filter_map(|name| {
            let key = record_key(name);
            let record = scope.records.get(&key)?;
            if chosen.contains(name)
                && !inferred_mode(name)
                && (!record_newer_than_choice(meta, name, &record.h)
                    || chosen_after_receipt(state, scope, &key))
            {
                return None;
            }
            let value = legacy_record_v(record).and_then(|v| from_record(name, &v))?;
            if !valid_setting_value(name, &value) {
                return None;
            }
            (canonical(&value) != canonical(&state.settings.get(name).unwrap_or(Value::Null)))
                .then_some(key)
        })
        .collect()
}

pub fn retired_defaults_held_by_sync(
    state: &BrowserState,
    records: &IndexMap<String, SyncRecord>,
) -> IndexMap<String, Value> {
    let meta = &state.settings_meta;
    let mut held = IndexMap::new();
    for retired in RETIRED_DEFAULTS
        .iter()
        .filter(|r| !meta.inferred.iter().any(|k| k == r.applied))
    {
        let key = record_key(retired.key);
        let Some(value) = records
            .get(&key)
            .and_then(legacy_record_v)
            .and_then(|v| from_record(retired.key, &v))
        else {
            continue;
        };
        if chosen_here(meta, retired.key)
            || value.is_null()
            || !valid_setting_value(retired.key, &value)
        {
            continue;
        }
        held.insert(key, json!({ "v": to_record(retired.key, &value) }));
    }
    held
}

pub fn settled_retired_defaults(
    state: &BrowserState,
    held_by_sync: &dyn Fn(&str) -> bool,
) -> Option<BrowserState> {
    let mut meta = (*state.settings_meta).clone();
    let mut settings = (*state.settings).clone();
    for retired in RETIRED_DEFAULTS {
        if meta.inferred.iter().any(|k| k == retired.applied) {
            continue;
        }
        let unchosen = |meta: &mut SettingsMeta| {
            meta.chosen.retain(|k| k != retired.key);
            meta.inferred.retain(|k| k != retired.key);
            meta.inferred.push(retired.applied.to_owned());
        };
        if held_by_sync(retired.key) && !chosen_here(&meta, retired.key) {
            unchosen(&mut meta);
            continue;
        }
        let old_nobody_chose = settings
            .get(retired.key)
            .is_some_and(|value| retired.old.matches(&value))
            && !chosen_here(&meta, retired.key);
        if !old_nobody_chose {
            meta.inferred.push(retired.applied.to_owned());
            continue;
        }
        let _ = settings.set(retired.key, &default_of(retired.key));
        unchosen(&mut meta);
    }
    if meta == *state.settings_meta && settings == *state.settings {
        return None;
    }
    let mut next = state.clone();
    next.settings = Arc::new(settings);
    next.settings_meta = Arc::new(meta);
    Some(next)
}

pub fn settle_from_saved_sync(
    cx: &CycleContext,
    app: Option<&mut ScopeState>,
    settings_synced: bool,
) {
    let state = cx.host.state();
    let held = match (&app, settings_synced) {
        (Some(app), true) => retired_defaults_held_by_sync(&state, &app.records),
        _ => IndexMap::new(),
    };
    if !held.is_empty() {
        let keys: Vec<String> = held.keys().cloned().collect();
        apply_settings_patch(cx, settings_patch(&state, &held, &keys), Vec::new());
    }
    let held_keys: HashSet<String> = held.keys().cloned().collect();
    super::data_engine::edit_state(cx, move |state| {
        settled_retired_defaults(state, &|name| held_keys.contains(&record_key(name)))
    });
    if let Some(app) = app
        && settings_synced
    {
        let state = cx.host.state();
        let mut receipts = app
            .other
            .get(APPLIED_SETTINGS)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        for key in settings_to_reapply(&state, app) {
            let revision = state.settings_meta.choice_revision(setting_of(&key));
            let stamp = &app.records[&key].h;
            receipts.insert(
                key.clone(),
                json!({ "h": stamp, "choiceRevision": revision }),
            );
            if !app.unapplied.contains(&key) {
                app.unapplied.push(key);
            }
        }
        if !receipts.is_empty() {
            app.other
                .insert(APPLIED_SETTINGS.into(), Value::Object(receipts));
        }
    }
}

pub fn settle_without_sync(cx: &CycleContext) {
    super::data_engine::edit_state(cx, |state| settled_retired_defaults(state, &|_| false));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::data_engine::fake;
    use crate::adapters::tests_support::{MemoryTransport, run_cycle, run_cycle_with_clock};
    use ardia_state::settings::SettingsMeta;

    fn state_with(chosen: &[&str], patch: SettingsPatch) -> BrowserState {
        let mut state = BrowserState::default();
        let mut settings = Settings::default();
        let mut meta = SettingsMeta::default();
        settings.apply(&mut meta, &patch, false, false);
        meta.chosen = chosen.iter().map(|s| (*s).to_owned()).collect();
        state.settings = Arc::new(settings);
        state.settings_meta = Arc::new(meta);
        state
    }

    #[test]
    fn only_chosen_synced_settings_publish_with_the_old_record_shape() {
        let state = state_with(
            &["appearance", "sidebarWidth", CLEAN_UP_KEY],
            SettingsPatch::new()
                .set("appearance", "dark")
                .set("sidebarWidth", 300.0)
                .set(CLEAN_UP_KEY, 90.0),
        );
        let values = extract_values(&state, |_| None);
        assert_eq!(values.get("set:appearance"), Some(&json!({ "v": "dark" })));
        assert_eq!(
            values.get("set:cleanUpInactiveTabsAfterHours"),
            Some(&json!({ "v": 1.5 }))
        );
        assert!(!values.contains_key("set:sidebarWidth"));
        assert_eq!(values.len(), 2);
    }

    #[test]
    fn records_from_a_newer_version_are_never_overwritten() {
        let state = state_with(
            &["appearance"],
            SettingsPatch::new().set("appearance", "dark"),
        );
        let values = extract_values(&state, |key| {
            (key == "set:appearance").then(|| json!({ "v": "sepia" }))
        });
        assert!(values.is_empty());
    }

    #[test]
    fn applying_converts_hours_and_skips_unsynced_and_invalid_values() {
        let state = BrowserState::default();
        let visible: IndexMap<String, Value> = [
            (
                "set:cleanUpInactiveTabsAfterHours".to_owned(),
                json!({ "v": 2 }),
            ),
            ("set:sidebarWidth".to_owned(), json!({ "v": 400 })),
            ("set:appearance".to_owned(), json!({ "v": 7 })),
            ("set:futureThing".to_owned(), json!({ "v": true })),
        ]
        .into_iter()
        .collect();
        let changed: Vec<String> = visible.keys().cloned().collect();
        let patch = settings_patch(&state, &visible, &changed);
        assert_eq!(patch.get(CLEAN_UP_KEY), Some(&json!(120)));
        assert!(
            !patch.contains("sidebarWidth")
                && !patch.contains("appearance")
                && !patch.contains("futureThing")
        );
    }

    #[test]
    fn nulls_from_another_mac_are_no_say_but_never_is_a_value() {
        let state = BrowserState::default();
        let visible: IndexMap<String, Value> = [
            (
                "set:cmdClickCreatesTabGroup".to_owned(),
                json!({ "v": null }),
            ),
            ("set:optShiftClickOpensInGroup".to_owned(), json!({})),
            (
                "set:cleanUpInactiveTabsAfterHours".to_owned(),
                json!({ "v": null }),
            ),
        ]
        .into_iter()
        .collect();
        let changed: Vec<String> = visible.keys().cloned().collect();
        let patch = settings_patch(&state, &visible, &changed);
        assert_eq!(patch.keys().collect::<Vec<_>>(), vec![CLEAN_UP_KEY]);
        assert_eq!(patch.get(CLEAN_UP_KEY), Some(&Value::Null));
        let filled = state_with(
            &["cmdClickCreatesTabGroup"],
            SettingsPatch::new().set("cmdClickCreatesTabGroup", false),
        );
        let mut meta = (*filled.settings_meta).clone();
        meta.inferred.push("cmdClickCreatesTabGroup".into());
        let mut filled = filled;
        filled.settings_meta = Arc::new(meta);
        assert!(!extract_values(&filled, |_| None).contains_key("set:cmdClickCreatesTabGroup"));
    }

    #[test]
    fn retired_defaults_settle_like_the_old_app() {
        let state = state_with(
            &[],
            SettingsPatch::new()
                .set("cmdClickCreatesTabGroup", true)
                .set("hideToolbarWhileScrolling", true),
        );
        let settled =
            settled_retired_defaults(&state, &|key| key == "cmdClickCreatesTabGroup").unwrap();
        assert!(settled.settings.cmd_click_creates_tab_group);
        assert!(!settled.settings.hide_toolbar_while_scrolling);
        assert!(
            settled
                .settings_meta
                .inferred
                .contains(&"cmdClickCreatesTabGroup:offByDefault".to_owned())
        );
        assert!(settled_retired_defaults(&settled, &|_| false).is_none());
    }

    #[test]
    fn startup_replays_a_newer_setting_settled_by_an_older_build() {
        use ardia_state::sync_engine::format_hlc;

        let name = "commandBarShowPinned";
        let key = record_key(name);
        let remote = json!({ "v": false });
        for (chosen_at, settings_synced, shows_pinned) in [
            (1000.0, true, false),
            (2000.0, true, true),
            (3000.0, true, true),
            (1000.0, false, true),
        ] {
            let transport = MemoryTransport::default();
            let mut state = state_with(&[name], SettingsPatch::new().set(name, true));
            Arc::make_mut(&mut state.settings_meta)
                .chosen_at
                .insert(name.to_owned(), chosen_at);
            let (cx, _) = fake::context(state, "AAAA");
            let mut scope = ScopeState {
                joined: true,
                ..ScopeState::default()
            };
            scope.put_record(
                &key,
                SyncRecord {
                    h: format_hlc(2000, 0, "BBBB"),
                    v: remote.clone(),
                    o: ("BBBB".into(), 1),
                },
            );
            scope.put_base(&key, canonical(&remote));

            settle_from_saved_sync(&cx, Some(&mut scope), settings_synced);
            assert_eq!(scope.unapplied.contains(&key), !shows_pinned);
            if settings_synced {
                run_cycle(&transport, "app", &mut scope, "AAAA", vec![adapter(&cx)]);
                assert!(scope.unapplied.is_empty());
            }
            assert_eq!(
                cx.host.state().settings.command_bar_shows_pinned(),
                shows_pinned
            );
            assert_eq!(
                scope.records[&key].v,
                json!({ "v": shows_pinned && settings_synced })
            );
        }
    }

    #[test]
    fn a_choice_after_the_last_extraction_is_not_overwritten_by_queued_replay() {
        let name = "commandBarShowPinned";
        let key = record_key(name);
        let show = json!({ "v": true });
        let (cx, _) = fake::context(BrowserState::default(), "AAAA");
        let mut scope = ScopeState {
            joined: true,
            ..ScopeState::default()
        };
        scope.put_record(
            &key,
            SyncRecord {
                h: ardia_state::sync_engine::format_hlc(61_000, 0, "BBBB"),
                v: show.clone(),
                o: ("BBBB".into(), 1),
            },
        );
        scope.put_base(&key, canonical(&show));
        settle_from_saved_sync(&cx, Some(&mut scope), true);
        assert_eq!(scope.unapplied, vec![key.clone()]);
        let mut replay = adapter(&cx);
        let extracted = replay.extract(&ExtractContext::new(&scope, 1_000)).unwrap();
        assert!(!extracted.values.contains_key(&key));

        cx.host
            .store()
            .dispatch_at(
                Action::UpdateSettings {
                    patch: SettingsPatch::new().set(name, false),
                    from_sync: false,
                },
                1_000,
            )
            .unwrap();
        let changed = IndexSet::from([key.clone()]);
        let records = ApplyRecords::new(&scope, 1_000, 0, true, &|| false);
        assert!(!replay.apply(&scope.visible(SETTING), &changed, &records));
        assert_eq!(cx.host.state().settings.get(name), Some(json!(false)));

        let transport = MemoryTransport::default();
        run_cycle_with_clock(
            &transport,
            "app",
            &mut scope,
            "AAAA",
            vec![adapter(&cx)],
            &|| 1_000,
        );
        assert!(scope.unapplied.is_empty());
        assert_eq!(cx.host.state().settings.get(name), Some(json!(false)));
        assert_eq!(scope.records[&key].v, json!({ "v": false }));
    }

    #[test]
    fn an_unpublished_hide_survives_restart_at_or_before_the_receipt_time() {
        use ardia_state::persistence::session::{LoadOptions, session_from_doc};
        use ardia_state::sync_engine::format_hlc;
        use ardia_state::sync_engine::scope::start_rebase;

        let name = "commandBarShowPinned";
        let key = record_key(name);
        let applied = 1_000;
        let remote_time = applied + 60_000;
        let adapters = |cx: &CycleContext| vec![super::super::from_session(adapter(cx))];
        for (rebasing, newer_record, offset) in [
            (false, false, 1),
            (false, false, 0),
            (false, false, -400),
            (true, false, 0),
            (true, false, -400),
            (false, true, 0),
        ] {
            let transport = MemoryTransport::default();
            let (before, _) = fake::context(BrowserState::default(), "AAAA");
            let mut scope = ScopeState {
                joined: true,
                ..ScopeState::default()
            };
            let show = json!({ "v": true });
            transport.inject_at("app", "BBBB", remote_time, vec![(&key, show.clone())]);
            run_cycle_with_clock(
                &transport,
                "app",
                &mut scope,
                "AAAA",
                adapters(&before),
                &|| applied,
            );
            assert_eq!(before.host.state().settings.get(name), Some(json!(true)));
            assert_eq!(scope.other[APPLIED_SETTINGS][&key]["at"], json!(applied));
            let local_time = applied + offset;
            assert!(local_time < remote_time);
            before
                .host
                .store()
                .dispatch_at(
                    Action::UpdateSettings {
                        patch: SettingsPatch::new().set(name, false),
                        from_sync: false,
                    },
                    local_time,
                )
                .unwrap();
            assert_eq!(scope.records[&key].v, show);

            let saved = before.host.state().to_session_value();
            let (session, _) =
                session_from_doc(saved.as_object().unwrap().clone(), LoadOptions::default());
            let (after, _) = fake::context(BrowserState::from_session(session, local_time), "AAAA");
            let mut scope = ScopeState::from_value(&serde_json::to_value(scope).unwrap()).unwrap();
            if newer_record {
                scope.put_record(
                    &key,
                    SyncRecord {
                        h: format_hlc(remote_time + 1, 0, "BBBB"),
                        v: show,
                        o: ("BBBB".into(), 2),
                    },
                );
            }
            if rebasing {
                start_rebase(&mut scope, None);
            }
            settle_from_saved_sync(&after, Some(&mut scope), true);
            assert_eq!(scope.unapplied.contains(&key), newer_record);
            run_cycle_with_clock(
                &transport,
                "app",
                &mut scope,
                "AAAA",
                adapters(&after),
                &|| local_time,
            );

            assert_eq!(
                after.host.state().settings.get(name),
                Some(json!(newer_record))
            );
            assert_eq!(scope.records[&key].v, json!({ "v": newer_record }));
        }
    }

    #[test]
    fn a_local_edit_wins_a_clock_skewed_sync_retry() {
        local_edit_wins_pending_setting(false, false);
    }

    #[test]
    fn a_local_edit_wins_a_clock_skewed_startup_replay() {
        local_edit_wins_pending_setting(true, false);
        local_edit_wins_pending_setting(true, true);
    }

    fn local_edit_wins_pending_setting(startup: bool, rebasing: bool) {
        use ardia_state::sync_engine::format_hlc;
        use ardia_state::sync_engine::scope::start_rebase;
        use std::sync::atomic::Ordering;

        let name = "appearance";
        let key = record_key(name);
        let remote = json!({ "v": "dark" });
        let local_time = ardia_state::store::now_ms();
        let remote_time = local_time + 60_000;
        let (cx, _) = fake::context(BrowserState::default(), "AAAA");
        let choose = |value, time| {
            cx.host
                .store()
                .dispatch_at(
                    Action::UpdateSettings {
                        patch: SettingsPatch::new().set(name, value),
                        from_sync: false,
                    },
                    time,
                )
                .unwrap();
        };
        choose("auto", local_time - 1);
        let transport = MemoryTransport::default();
        let mut scope = ScopeState {
            joined: true,
            ..ScopeState::default()
        };
        if startup {
            scope.put_record(
                &key,
                SyncRecord {
                    h: format_hlc(remote_time, 0, "BBBB"),
                    v: remote.clone(),
                    o: ("BBBB".into(), 1),
                },
            );
            scope.put_base(&key, canonical(&remote));
            settle_from_saved_sync(&cx, Some(&mut scope), true);
        } else {
            scope.put_base(&key, canonical(&json!({ "v": "auto" })));
            transport.inject_at("app", "BBBB", remote_time, vec![(&key, remote.clone())]);
        }
        if rebasing {
            start_rebase(&mut scope, None);
        }
        let adapters = || vec![super::super::from_session(adapter(&cx))];
        cx.host.fail_on_call.store(1, Ordering::Release);
        run_cycle(&transport, "app", &mut scope, "AAAA", adapters());
        assert!(scope.unapplied.contains(&key));
        assert_eq!(scope.records[&key].v, remote);
        assert_eq!(cx.host.state().settings.get(name), Some(json!("auto")));

        choose("light", local_time);
        run_cycle(&transport, "app", &mut scope, "AAAA", adapters());
        assert!(scope.unapplied.is_empty());
        assert_eq!(cx.host.state().settings.get(name), Some(json!("light")));
        assert_eq!(scope.records[&key].v, json!({ "v": "light" }));
    }

    fn saved_with_system_scroll_bars(meta: Value) -> BrowserState {
        use ardia_state::persistence::session::{LoadOptions, session_from_doc};

        let mut saved = BrowserState::default().to_session_value();
        saved["settings"]["pageScrollBars"] = json!("system");
        saved["settingsMeta"] = meta;
        let (session, _) =
            session_from_doc(saved.as_object().unwrap().clone(), LoadOptions::default());
        BrowserState::from_session(session, 1_000)
    }

    #[test]
    fn system_scroll_bars_sync_only_when_someone_chose_them() {
        let name = "pageScrollBars";
        for (meta, expected) in [
            (json!({"chosen": [], "inferred": []}), "thin"),
            (json!({"chosen": [name], "inferred": [name]}), "thin"),
            (json!({"chosen": [name], "inferred": []}), "system"),
        ] {
            let transport = MemoryTransport::default();
            let mut old = BrowserState::default();
            let mut settings = Settings::default();
            settings.set(name, &json!("system")).unwrap();
            old.settings = Arc::new(settings);
            old.settings_meta = Arc::new(SettingsMeta::from_value(Some(&meta)));
            let sender = if meta["inferred"] == json!([]) {
                old
            } else {
                saved_with_system_scroll_bars(meta.clone())
            };
            let (a, _) = fake::context(sender, "AAAA");
            let (b, _) = fake::context(
                saved_with_system_scroll_bars(json!({"chosen": [], "inferred": []})),
                "BBBB",
            );
            assert_eq!(b.host.state().settings.get(name), Some(json!("thin")));
            for (cx, device) in [(&a, "AAAA"), (&b, "BBBB")] {
                let mut scope = ScopeState {
                    joined: true,
                    ..ScopeState::default()
                };
                run_cycle(&transport, "app", &mut scope, device, vec![adapter(cx)]);
            }
            assert_eq!(
                b.host.state().settings.get(name),
                Some(json!(expected)),
                "{meta}"
            );
        }
    }

    #[test]
    fn system_scroll_bars_chosen_on_another_mac_come_back_after_the_default_changes() {
        let name = "pageScrollBars";
        let key = record_key(name);
        let remote = json!({ "v": "system" });
        let (cx, _) = fake::context(
            saved_with_system_scroll_bars(json!({"chosen": [], "inferred": []})),
            "AAAA",
        );
        let mut scope = ScopeState {
            joined: true,
            ..ScopeState::default()
        };
        scope.put_record(
            &key,
            SyncRecord {
                h: ardia_state::sync_engine::format_hlc(500, 0, "BBBB"),
                v: remote.clone(),
                o: ("BBBB".into(), 1),
            },
        );
        scope.put_base(&key, canonical(&remote));
        settle_from_saved_sync(&cx, Some(&mut scope), true);
        run_cycle(
            &MemoryTransport::default(),
            "app",
            &mut scope,
            "AAAA",
            vec![adapter(&cx)],
        );
        assert_eq!(cx.host.state().settings.get(name), Some(json!("system")));
        assert_eq!(scope.records[&key].v, remote);
    }

    #[test]
    fn two_macs_converge_on_settings_and_leave_unknown_records_alone() {
        let transport = MemoryTransport::default();
        let (a, _) = fake::context(
            state_with(
                &["appearance"],
                SettingsPatch::new().set("appearance", "dark"),
            ),
            "AAAA",
        );
        let (b, _) = fake::context(BrowserState::default(), "BBBB");
        let mut scope_a = ScopeState {
            joined: true,
            ..ScopeState::default()
        };
        let mut scope_b = ScopeState {
            joined: true,
            ..ScopeState::default()
        };
        run_cycle(&transport, "app", &mut scope_a, "AAAA", vec![adapter(&a)]);
        transport.inject("app", "ZZZZ", vec![("set:futureThing", json!({ "v": 1 }))]);
        run_cycle(&transport, "app", &mut scope_b, "BBBB", vec![adapter(&b)]);
        assert_eq!(
            b.host.state().settings.get("appearance"),
            Some(json!("dark"))
        );
        b.host
            .dispatch(Action::UpdateSettings {
                patch: SettingsPatch::new().set("appearance", "light"),
                from_sync: false,
            })
            .unwrap();
        run_cycle(&transport, "app", &mut scope_b, "BBBB", vec![adapter(&b)]);
        run_cycle(&transport, "app", &mut scope_a, "AAAA", vec![adapter(&a)]);
        assert_eq!(
            a.host.state().settings.get("appearance"),
            Some(json!("light"))
        );
        assert_eq!(scope_a.records["set:futureThing"].v, json!({ "v": 1 }));
        assert_eq!(scope_b.records["set:futureThing"].v, json!({ "v": 1 }));
        assert!(
            transport
                .all_ops()
                .iter()
                .all(|(k, v)| k != "set:futureThing" || !v.is_null())
        );
    }
}
