use crate::common::{World, reloaded};
use ardia_state::actions::Action;
use ardia_state::persistence::session::{LoadOptions, session_from_doc};
use ardia_state::settings::{
    PageScrollBars, SETTINGS, Settings, SettingsMeta, SettingsPatch, SleepUnusedTabsAfter,
};
use ardia_state::state::BrowserState;
use serde_json::{Value, json};

fn loaded_from(session: Value, now: i64) -> BrowserState {
    let Value::Object(doc) = session else {
        panic!("session is not an object");
    };
    BrowserState::from_session(session_from_doc(doc, LoadOptions::default()).0, now)
}

#[test]
fn the_three_new_settings_take_mains_defaults_values_and_sync_rules() {
    let defaults = Settings::default();
    assert!(defaults.pinned_tabs_reopen_at_pinned_url);
    assert_eq!(
        defaults.sleep_unused_tabs_after,
        SleepUnusedTabsAfter::FourHours
    );
    assert_eq!(defaults.page_scroll_bars, PageScrollBars::Thin);
    let info = |key: &str| Settings::info(key).unwrap_or_else(|| panic!("{key}"));
    assert!(info("pinnedTabsReopenAtPinnedUrl").synced);
    assert!(!info("sleepUnusedTabsAfter").synced);
    assert!(info("pageScrollBars").synced);
    for key in [
        "pinnedTabsReopenAtPinnedUrl",
        "sleepUnusedTabsAfter",
        "pageScrollBars",
    ] {
        assert!(info(key).config_file, "{key}");
    }
    let hours: Vec<Option<u64>> = ["never", "1h", "4h", "12h", "24h"]
        .iter()
        .map(|v| {
            Settings::from_value(Some(&json!({ "sleepUnusedTabsAfter": v })))
                .sleep_unused_tabs_after
                .hours()
        })
        .collect();
    assert_eq!(hours, [None, Some(1), Some(4), Some(12), Some(24)]);
    let odd = Settings::from_value(Some(&json!({
        "sleepUnusedTabsAfter": "2h",
        "pageScrollBars": "overlay",
        "pinnedTabsReopenAtPinnedUrl": "yes",
    })));
    assert_eq!(odd.sleep_unused_tabs_after, SleepUnusedTabsAfter::FourHours);
    assert_eq!(odd.page_scroll_bars, PageScrollBars::Thin);
    assert!(odd.pinned_tabs_reopen_at_pinned_url);
    assert_eq!(SETTINGS.len(), 165);
}

#[test]
fn a_thin_scroll_bar_choice_from_0246_loads_and_stays_chosen() {
    let mut w = World::new();
    w.open();
    let mut session = w.state.to_session_value();
    session["settings"]["pageScrollBars"] = json!("thin");
    session["settingsMeta"] = json!({"chosen": ["pageScrollBars"], "inferred": []});
    let loaded = loaded_from(session, w.now);
    assert_eq!(loaded.settings.page_scroll_bars, PageScrollBars::Thin);
    assert!(loaded.settings_meta.chosen_here("pageScrollBars"));
}

#[test]
fn an_old_session_nobody_chose_system_scroll_bars_in_turns_thin_once() {
    let mut old: Value = serde_json::from_str(include_str!("../fixtures/session-v12.json"))
        .expect("the fixture is JSON");
    assert_eq!(old["settings"]["pageScrollBars"], json!("system"));
    let loaded = loaded_from(old.clone(), 1);
    assert_eq!(loaded.settings.page_scroll_bars, PageScrollBars::Thin);
    assert!(!loaded.settings_meta.chosen_here("pageScrollBars"));

    old["settingsMeta"]["chosen"]
        .as_array_mut()
        .unwrap()
        .push(json!("pageScrollBars"));
    let mut chosen = loaded_from(old, 1);
    for _ in 0..2 {
        assert_eq!(chosen.settings.page_scroll_bars, PageScrollBars::System);
        assert!(chosen.settings_meta.chosen_here("pageScrollBars"));
        chosen = reloaded(&chosen, 1);
    }
}

#[test]
fn choosing_system_scroll_bars_after_the_update_survives_reload() {
    let mut w = World::new();
    w.open();
    assert_eq!(w.state.settings.page_scroll_bars, PageScrollBars::Thin);
    w.set_setting("pageScrollBars", "system");
    let back = reloaded(&w.state, w.now);
    assert_eq!(back.settings.page_scroll_bars, PageScrollBars::System);
}

#[test]
fn cli_control_defaults_on_and_an_explicit_off_survives_reload() {
    let mut w = World::new();
    w.open();
    assert!(w.state.settings.cli_control);
    w.set_setting("cliControl", false);
    let back = reloaded(&w.state, w.now);
    assert!(!back.settings.cli_control);
    assert!(back.settings_meta.chosen_here("cliControl"));
}

#[test]
fn a_persons_choice_stamps_chosen_at_and_an_app_write_stays_inferred() {
    let mut w = World::new();
    w.open();
    w.set_setting("cliControl", true);
    let chosen_at = w.now;
    let meta = w.state.settings_meta.clone();
    assert!(meta.chosen_here("cliControl"));
    assert_eq!(meta.chosen_at.get("cliControl"), Some(&(chosen_at as f64)));
    let again = w.set_setting("cliControl", true);
    assert!(
        again.changes.is_empty(),
        "choosing it again changes nothing"
    );
    assert_eq!(
        w.state.settings_meta.chosen_at.get("cliControl"),
        Some(&(chosen_at as f64))
    );
    w.act(Action::InferSettings {
        patch: SettingsPatch::new().set("cliControl", false),
    });
    let meta = w.state.settings_meta.clone();
    assert!(!w.state.settings.cli_control);
    assert!(meta.chosen.iter().any(|k| k == "cliControl"));
    assert!(meta.inferred.iter().any(|k| k == "cliControl"));
    assert!(!meta.chosen_here("cliControl"));
    assert_eq!(meta.chosen_at.get("cliControl"), Some(&(chosen_at as f64)));
    w.set_setting("cliControl", false);
    let meta = w.state.settings_meta.clone();
    assert!(meta.chosen_here("cliControl"));
    assert_eq!(meta.chosen_at.get("cliControl"), Some(&(w.now as f64)));
    w.act(Action::UpdateSettings {
        patch: SettingsPatch::new().set("appearance", "dark"),
        from_sync: true,
    });
    assert!(!w.state.settings_meta.chosen_at.contains_key("appearance"));
}

#[test]
fn chosen_at_saves_and_reads_back_and_drops_what_is_not_a_number() {
    let mut w = World::new();
    w.open();
    w.set_setting("tabLayout", "top");
    let saved = w.state.to_session_value();
    assert_eq!(
        saved["settingsMeta"]["chosenAt"]["tabLayout"],
        json!(w.now),
        "saved as a whole number of milliseconds"
    );
    let back = reloaded(&w.state, w.now);
    assert_eq!(
        back.settings_meta.chosen_at,
        w.state.settings_meta.chosen_at
    );
    let meta = SettingsMeta::from_value(Some(&json!({
        "chosen": ["a"],
        "inferred": [],
        "chosenAt": {"a": 5, "b": "soon", "c": null, "d": 1.5},
    })));
    assert_eq!(
        meta.chosen_at.into_iter().collect::<Vec<_>>(),
        [("a".to_owned(), 5.0), ("d".to_owned(), 1.5)]
    );
    let none = SettingsMeta::from_value(Some(&json!({"chosen": [], "inferred": []})));
    assert!(none.chosen_at.is_empty());
    assert_eq!(
        ardia_state::settings::to_json(&none),
        json!({"chosen": [], "inferred": []})
    );
}
