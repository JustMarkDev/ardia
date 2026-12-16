use std::sync::Arc;

use ardia_app::control_scope::ControlScope;
use ardia_app::sync_engine::ui_bridge;
use ardia_app::{AppCoordinator, CoordinatorConfig};
use ardia_engine::MockBrowserEngine;
use ardia_state::actions::Action;
use ardia_state::settings::SettingsPatch;
use ardia_state::{GroupId, ProfileId, TabId};
use serde_json::{Value, json};

use crate::common::{Harness, fresh_store, pump_until};

fn harness(dir: &std::path::Path) -> Harness {
    let h = Harness::scratch("closes", dir);
    h.settings(SettingsPatch::new().set("cliControl", true));
    h
}

fn work(h: &Harness) -> ProfileId {
    h.act(Action::CreateProfile {
        name: "Work".into(),
        color: None,
        icon: None,
    })
    .profile
    .expect("profile")
}

fn apply_before_pump(h: &Harness, ops: Value) -> Value {
    h.app
        .answer_control("apply", &json!({ "ops": ops }))
        .expect("apply answers")
}

fn apply(h: &Harness, ops: Value) -> Value {
    let answer = apply_before_pump(h, ops);
    h.pump();
    answer
}

fn opened(h: &Harness, profile: &ProfileId, extra: Value) -> TabId {
    let mut op =
        json!({"op": "open", "urls": ["https://example.org/"], "profile": profile.as_str()});
    if let (Some(op), Some(extra)) = (op.as_object_mut(), extra.as_object()) {
        op.extend(extra.clone());
    }
    let answer = apply(h, json!([op]));
    assert_eq!(answer["ok"], true, "{answer}");
    let tab = TabId::new(answer["results"][0]["tabs"][0].as_str().expect("a tab"));
    assert_eq!(h.tab_profile(&tab), *profile);
    tab
}

fn asks_before_leaving(h: &Harness, tab: &TabId) {
    h.engine
        .set_asks_before_leaving(h.live(tab), true)
        .expect("the page asks");
}

fn leaves(h: &Harness, tab: &TabId, leave: bool) {
    assert!(
        h.engine.answer_leave_prompt(h.live(tab), leave),
        "{tab} was asked"
    );
    h.app.poll_parked();
    h.pump();
}

fn ok(answer: &Value) -> &Value {
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(answer["applied"], 1, "{answer}");
    &answer["results"][0]["outcomes"]
}

fn closes_after_the_page_answers(profile: impl Fn(&Harness) -> ProfileId) {
    let dir = tempfile::tempdir().expect("data dir");
    let h = harness(dir.path());
    let profile = profile(&h);
    let tab = opened(&h, &profile, json!({}));
    asks_before_leaving(&h, &tab);
    let answer = apply(&h, json!([{"op": "tab.close", "tabs": [tab.as_str()]}]));
    assert_eq!(ok(&answer)[tab.as_str()], "asking", "{answer}");
    assert!(
        h.state().tab(tab.as_str()).is_some(),
        "the page is still asked"
    );
    leaves(&h, &tab, true);
    assert!(
        h.state().tab(tab.as_str()).is_none(),
        "{tab} closed once the page let it go"
    );
}

#[test]
fn tab_close_in_another_profile_answers_ok_while_its_page_asks_before_leaving() {
    closes_after_the_page_answers(work);
}

#[test]
fn tab_close_in_the_default_profile_answers_ok_while_its_page_asks_before_leaving() {
    closes_after_the_page_answers(|h| h.profile());
}

#[test]
fn tab_close_answers_ok_and_the_tab_stays_when_its_page_keeps_it() {
    let dir = tempfile::tempdir().expect("data dir");
    let h = harness(dir.path());
    let work = work(&h);
    let tab = opened(&h, &work, json!({}));
    asks_before_leaving(&h, &tab);
    let answer = apply(&h, json!([{"op": "tab.close", "tabs": [tab.as_str()]}]));
    assert_eq!(ok(&answer)[tab.as_str()], "asking", "{answer}");
    leaves(&h, &tab, false);
    assert!(h.state().tab(tab.as_str()).is_some(), "the page kept {tab}");
    h.engine
        .set_asks_before_leaving(h.live(&tab), false)
        .expect("the page lets go");
    let answer = apply(&h, json!([{"op": "tab.close", "tabs": [tab.as_str()]}]));
    assert_eq!(ok(&answer), &Value::Null, "{answer}");
    assert!(h.state().tab(tab.as_str()).is_none(), "{tab} closed");
}

#[test]
fn tab_close_of_several_tabs_waits_whole_while_one_page_asks() {
    let dir = tempfile::tempdir().expect("data dir");
    let h = harness(dir.path());
    let work = work(&h);
    let asks = opened(&h, &work, json!({}));
    let plain = opened(&h, &work, json!({}));
    asks_before_leaving(&h, &asks);
    let answer = apply(
        &h,
        json!([{"op": "tab.close", "tabs": [asks.as_str(), plain.as_str()]}]),
    );
    assert_eq!(
        ok(&answer),
        &json!({ asks.as_str(): "asking", plain.as_str(): "asking" }),
        "{answer}"
    );
    let again = apply(&h, json!([{"op": "tab.close", "tabs": [asks.as_str()]}]));
    assert_eq!(ok(&again)[asks.as_str()], "asking", "{again}");
    leaves(&h, &asks, true);
    for tab in [&asks, &plain] {
        assert!(h.state().tab(tab.as_str()).is_none(), "{tab} closed");
    }
}

#[test]
fn tab_close_in_another_profile_keeps_its_answer_without_outcomes() {
    let dir = tempfile::tempdir().expect("data dir");
    let h = harness(dir.path());
    let work = work(&h);
    let tab = opened(&h, &work, json!({}));
    let pinned = opened(&h, &work, json!({"pin": "row"}));
    let answer = apply(
        &h,
        json!([{"op": "tab.close", "tabs": [tab.as_str(), pinned.as_str()]}]),
    );
    assert_eq!(ok(&answer), &Value::Null, "{answer}");
    assert_eq!(
        answer["results"][0],
        json!({"op": "tab.close", "tabs": [tab.as_str(), pinned.as_str()]}),
        "{answer}"
    );
    let state = h.state();
    assert!(state.tab(tab.as_str()).is_none());
    assert!(
        !state
            .tab(pinned.as_str())
            .expect("a pinned tab stays")
            .page
            .has_page()
    );
}

fn grouped(h: &Harness, tabs: &[&TabId]) -> GroupId {
    h.act(Action::GroupTabs {
        tabs: tabs.iter().map(|t| (*t).clone()).collect(),
        name: "Reading".into(),
        pinned: false,
    })
    .group
    .expect("a group")
}

fn group_goes_after_the_page_answers(op: &str) {
    let dir = tempfile::tempdir().expect("data dir");
    let h = harness(dir.path());
    let work = work(&h);
    let tab = opened(&h, &work, json!({}));
    let plain = opened(&h, &work, json!({}));
    let group = grouped(&h, &[&tab, &plain]);
    asks_before_leaving(&h, &tab);
    let answer = apply(&h, json!([{"op": op, "group": group.as_str()}]));
    assert_eq!(
        ok(&answer),
        &json!({ tab.as_str(): "asking", plain.as_str(): "asking" }),
        "{answer}"
    );
    leaves(&h, &tab, true);
    assert!(h.state().group(group.as_str()).is_none(), "{group} went");
    for t in [&tab, &plain] {
        assert!(h.state().tab(t.as_str()).is_none(), "{t} closed");
    }
}

fn group_stays_when_its_close_is_dropped(op: &str) {
    let dir = tempfile::tempdir().expect("data dir");
    let h = harness(dir.path());
    let work = work(&h);
    let tab = opened(&h, &work, json!({}));
    let plain = opened(&h, &work, json!({}));
    let group = grouped(&h, &[&tab, &plain]);
    asks_before_leaving(&h, &tab);
    h.act(Action::CloseTabs {
        tabs: vec![tab.clone()],
        last_closes_window: false,
    });
    let answer = apply(&h, json!([{"op": op, "group": group.as_str()}]));
    assert_eq!(answer["ok"], false, "{answer}");
    assert_eq!(answer["error"]["code"], "failed", "{answer}");
    assert!(
        answer["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("is still there")),
        "{answer}"
    );
    leaves(&h, &tab, true);
    assert!(
        h.state().tab(tab.as_str()).is_none(),
        "{tab} closed by its own ✕"
    );
    assert!(h.state().tab(plain.as_str()).is_some(), "{plain} stays");
    assert!(h.state().group(group.as_str()).is_some(), "{group} stays");
}

#[test]
fn tab_close_fails_for_a_loaded_pinned_tab_its_dropped_close_never_unloads() {
    let dir = tempfile::tempdir().expect("data dir");
    let h = harness(dir.path());
    let work = work(&h);
    let asks = opened(&h, &work, json!({"pin": "row"}));
    let loaded = opened(&h, &work, json!({"pin": "row"}));
    asks_before_leaving(&h, &asks);
    let pending = apply(&h, json!([{"op": "tab.close", "tabs": [asks.as_str()]}]));
    assert_eq!(ok(&pending)[asks.as_str()], "asking", "{pending}");
    let answer = apply(
        &h,
        json!([{"op": "tab.close", "tabs": [asks.as_str(), loaded.as_str()]}]),
    );
    assert_eq!(answer["ok"], false, "{answer}");
    assert!(
        answer["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains(&format!("tab {loaded} is still open"))),
        "{answer}"
    );
    leaves(&h, &asks, true);
    let state = h.state();
    assert!(!state.tab(asks.as_str()).expect("pinned").page.has_page());
    assert!(
        state.tab(loaded.as_str()).expect("pinned").page.has_page(),
        "{loaded} never unloaded"
    );
}

fn pinned_group_stays_while_closing_tabs(op: &str, folders_ready: bool) {
    let _scope = ControlScope::isolated();
    let dir = tempfile::tempdir().expect("data dir");
    let engine = Arc::new(MockBrowserEngine::started());
    let app = AppCoordinator::new(
        Arc::new(fresh_store("closes")),
        engine.clone(),
        CoordinatorConfig {
            scratch: true,
            data_dir: Some(dir.path().to_path_buf()),
            ..CoordinatorConfig::default()
        },
    );
    let h = Harness { app, engine };
    h.act(Action::OpenLastWindowOrNew);
    h.settings(SettingsPatch::new().set("cliControl", true));
    let work = work(&h);
    let tab = opened(&h, &work, json!({}));
    let plain = opened(&h, &work, json!({}));
    let group = h
        .act(Action::GroupTabs {
            tabs: vec![tab.clone(), plain.clone()],
            name: "Pinned".into(),
            pinned: true,
        })
        .group
        .expect("a pinned group");
    h.app.start();
    if folders_ready {
        pump_until(&h.app, |app| ui_bridge::shared_folders(app).is_some());
    }
    asks_before_leaving(&h, &tab);
    let closing = apply_before_pump(
        &h,
        json!([{"op": "tab.close", "tabs": [tab.as_str(), plain.as_str()]}]),
    );
    assert_eq!(ok(&closing)[tab.as_str()], "asking", "{closing}");
    assert_eq!(ui_bridge::shared_folders(&h.app).is_some(), folders_ready);
    let answer = apply_before_pump(&h, json!([{"op": op, "group": group.as_str()}]));
    assert_eq!(answer["ok"], false, "{answer}");
    assert!(
        answer["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("is still there")),
        "{answer}"
    );
    leaves(&h, &tab, true);
    pump_until(&h.app, |app| ui_bridge::shared_folders(app).is_some());
    let state = h.state();
    assert!(state.group(group.as_str()).is_some(), "{group} stays");
    for t in [&tab, &plain] {
        let kept = state.tab(t.as_str()).expect("a pinned member stays");
        assert!(!kept.page.has_page(), "{t} only unloaded");
    }
    let retry = apply(&h, json!([{"op": op, "group": group.as_str()}]));
    ok(&retry);
    assert!(h.state().group(group.as_str()).is_none());
}

#[test]
fn group_close_fails_when_a_tab_close_of_its_pinned_members_is_asking() {
    pinned_group_stays_while_closing_tabs("group.close", false);
    pinned_group_stays_while_closing_tabs("group.close", true);
}

#[test]
fn group_delete_fails_when_a_tab_close_of_its_pinned_members_is_asking() {
    pinned_group_stays_while_closing_tabs("group.delete", false);
    pinned_group_stays_while_closing_tabs("group.delete", true);
}

#[test]
fn group_close_fails_when_another_close_of_one_member_is_still_asking() {
    group_stays_when_its_close_is_dropped("group.close");
}

#[test]
fn group_delete_fails_when_another_close_of_one_member_is_still_asking() {
    group_stays_when_its_close_is_dropped("group.delete");
}

#[test]
fn group_close_in_another_profile_answers_ok_while_a_page_asks_before_leaving() {
    group_goes_after_the_page_answers("group.close");
}

#[test]
fn group_delete_in_another_profile_answers_ok_while_a_page_asks_before_leaving() {
    group_goes_after_the_page_answers("group.delete");
}

#[test]
fn tab_sleep_of_a_pinned_tab_reports_asking_while_its_page_asks_before_leaving() {
    let dir = tempfile::tempdir().expect("data dir");
    let h = harness(dir.path());
    let work = work(&h);
    let pinned = opened(&h, &work, json!({"pin": "row"}));
    asks_before_leaving(&h, &pinned);
    let answer = apply(&h, json!([{"op": "tab.sleep", "tabs": [pinned.as_str()]}]));
    assert_eq!(ok(&answer)[pinned.as_str()], "asking", "{answer}");
    leaves(&h, &pinned, true);
    let state = h.state();
    let kept = state.tab(pinned.as_str()).expect("a pinned tab stays");
    assert!(!kept.page.has_page(), "{pinned} unloaded");
}

#[test]
fn control_profile_name_opens_and_lists_the_same_tabs_as_the_id() {
    let dir = tempfile::tempdir().expect("data dir");
    let h = harness(dir.path());
    let profile = work(&h);
    let answer = apply(
        &h,
        json!([{"op": "open", "urls": ["https://example.org/"], "profile": "work", "activate": false}]),
    );
    assert_eq!(answer["ok"], true, "{answer}");
    let tab = TabId::new(answer["results"][0]["tabs"][0].as_str().expect("a tab"));
    assert_eq!(h.tab_profile(&tab), profile);
    let list = |given: &str| {
        h.app
            .answer_control("tabs.list", &json!({"profile": given}))
            .expect("tabs.list answers")
    };
    let rows = list("Work");
    assert_eq!(rows, list(profile.as_str()));
    assert!(
        rows.as_array()
            .unwrap()
            .iter()
            .any(|row| row["id"] == tab.as_str())
    );
    let group = apply(
        &h,
        json!([{"op":"group.create","name":"Reading","profile":"Work","tabs":[tab.as_str()]}]),
    );
    assert_eq!(group["ok"], true, "{group}");
    let workspace = |given: &str| {
        h.app
            .answer_control("workspace", &json!({"profile": given}))
            .expect("workspace answers")
    };
    let tree = workspace("work");
    assert_eq!(tree, workspace(profile.as_str()));
    assert_eq!(tree["windows"][0]["spaces"][0]["profile"], profile.as_str());
}

#[test]
fn control_profile_name_rejects_private_ids_before_group_lookup() {
    let dir = tempfile::tempdir().expect("data dir");
    let h = harness(dir.path());
    h.app.run_command("newIncognitoWindow", None).unwrap();
    h.pump();
    let window = &h.windows(ardia_state::windows::WindowKind::Incognito)[0];
    let private = h.tab_profile(&h.active(window));
    assert!(private.is_incognito());
    let answer = apply(
        &h,
        json!([{"op":"open","urls":["https://example.org/"],"profile":private.as_str(),"group":"Reading"}]),
    );
    assert_eq!(answer["error"]["code"], "no_window", "{answer}");
    assert_eq!(
        answer["error"]["message"],
        format!("Operation 0 (open): There's no profile {private}.")
    );
    let error = h
        .app
        .answer_control("workspace", &json!({"profile":private.as_str()}))
        .unwrap_err();
    assert_eq!(error.code, "no_window");
}
