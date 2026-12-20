use std::sync::Arc;

use ardia_state::closed::ParkedPins;
use ardia_state::sync_engine::scope::{
    Adapter, ApplyRecords, ExtractContext, ScopeState, SyncRecord,
};
use ardia_state::sync_engine::{IndexMap, IndexSet};
use ardia_state::tabs::BLANK_ADDRESS;
use serde_json::{Value, json};

use super::adapters::pinned::PIN_HOME;
use super::adapters::pinned::small::HomesAdapter;
use super::rebase_tests::default_profile;
use super::tests::{Mac, mac};

const MAIL: &str = "https://mail.example/";

fn park(m: &Mac, tabs: Value) {
    let parked: ParkedPins = serde_json::from_value(json!({"tabs": tabs, "groups": []})).unwrap();
    let mut s = (*m.store.snapshot()).clone();
    Arc::make_mut(&mut s.persisted)
        .parked_pins
        .insert(default_profile(), parked);
    m.store.replace(s);
}

fn homes(m: &Mac) -> HomesAdapter {
    let cycle = m.engine.context(&m.engine.inner.lock(), &m.name, None);
    HomesAdapter::new(&cycle, &default_profile())
}

fn parked_home(m: &Mac, id: &str) -> Option<String> {
    let s = m.store.snapshot();
    let parked = &s.persisted.parked_pins[&default_profile()];
    let tab = parked.tabs.iter().find(|t| t.id == id).unwrap();
    tab.snapshot.pinned_url.clone()
}

#[test]
fn a_parked_pin_with_a_blank_home_never_syncs_about_blank_out() {
    let m = mac("blank-home-out");
    park(
        &m,
        json!([
            {"id": "blank", "groupId": "g", "profileId": "default", "url": BLANK_ADDRESS, "pinnedUrl": BLANK_ADDRESS},
            {"id": "blank-page", "groupId": "g", "profileId": "default", "url": BLANK_ADDRESS},
            {"id": "mail", "groupId": "g", "profileId": "default", "url": BLANK_ADDRESS, "pinnedUrl": MAIL},
        ]),
    );
    let extraction = homes(&m)
        .extract(&ExtractContext::new(&ScopeState::default(), 0))
        .unwrap();
    let offered: Vec<(&str, &Value)> = extraction
        .values
        .iter()
        .map(|(k, v)| (k.as_str(), v))
        .collect();
    assert_eq!(
        offered,
        vec![(format!("{PIN_HOME}mail").as_str(), &json!(MAIL))]
    );
}

#[test]
fn a_parked_pin_with_a_blank_home_takes_the_synced_one() {
    let m = mac("blank-home-in");
    park(
        &m,
        json!([{"id": "blank", "groupId": "g", "profileId": "default", "url": BLANK_ADDRESS, "pinnedUrl": BLANK_ADDRESS}]),
    );
    let key = format!("{PIN_HOME}blank");
    let mut scope = ScopeState::default();
    scope
        .base
        .insert(key.clone(), json!("https://older.example/").to_string());
    scope.records.insert(
        key.clone(),
        SyncRecord {
            h: "0000000000002-0000-other".into(),
            v: json!(MAIL),
            o: ("other".into(), 2),
        },
    );
    let held = || false;
    let records = ApplyRecords::new(&scope, 2, 0, true, &held);
    let visible: IndexMap<String, Value> = [(key.clone(), json!(MAIL))].into_iter().collect();
    let changed: IndexSet<String> = [key].into_iter().collect();
    homes(&m).apply(&visible, &changed, &records);
    assert_eq!(parked_home(&m, "blank").as_deref(), Some(MAIL));
}
