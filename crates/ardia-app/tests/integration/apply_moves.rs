use ardia_state::TabId;
use ardia_state::actions::Action;
use ardia_state::model::TabPin;
use ardia_state::settings::SettingsPatch;
use serde_json::json;

use crate::common::Harness;

fn harness() -> Harness {
    let h = Harness::new("moves");
    h.settings(SettingsPatch::new().set("cliControl", true));
    h
}

fn move_top(h: &Harness, tab: &TabId, pin: Option<TabPin>) {
    let answer = h
        .app
        .answer_control(
            "apply",
            &json!({
                "ops": [{"op": "tab.move", "tabs": [tab.as_str()], "group": null}]
            }),
        )
        .expect("apply answers");
    h.pump();
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(answer["applied"], 1, "{answer}");
    assert_eq!(answer["results"][0]["tabs"], json!([tab.as_str()]));
    let state = h.state();
    assert!(state.group_of(tab.as_str()).is_none());
    assert_eq!(state.tabs[tab].pin, pin);
}

fn out_of_group(pinned: bool, nested: bool) {
    let h = harness();
    let window = h.window();
    let moving = h.open(&window, "https://moving.example/");
    let kept = h.open(&window, "https://kept.example/");
    let next = h.open(&window, "https://next.example/");
    let group = |tabs| {
        h.act(Action::GroupTabs {
            tabs,
            name: String::new(),
            pinned,
        })
        .group
        .expect("group")
    };
    group(vec![moving.clone(), kept.clone()]);
    if nested {
        group(vec![moving.clone()]);
    }
    group(vec![next.clone()]);
    let order = || {
        let state = h.state();
        state.windows[&window]
            .tab_ids
            .iter()
            .filter(|id| [&moving, &kept, &next].contains(id))
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(order(), [moving.clone(), kept.clone(), next.clone()]);
    move_top(&h, &moving, pinned.then_some(TabPin::Row));
    assert_eq!(order(), [kept, moving, next]);
}

#[test]
fn top_between_pinned_groups_becomes_a_row() {
    out_of_group(true, false);
}

#[test]
fn top_leaves_every_pinned_group() {
    out_of_group(true, true);
}

#[test]
fn top_leaves_every_unpinned_group() {
    out_of_group(false, false);
    out_of_group(false, true);
}

#[test]
fn top_preserves_top_level_sections() {
    let h = harness();
    for pin in [None, Some(TabPin::Row), Some(TabPin::TILE)] {
        let tab = h.open(&h.window(), "https://top.example/");
        h.act(Action::SetPin {
            tab: tab.clone(),
            pin: pin.clone(),
        });
        move_top(&h, &tab, pin);
    }
}

#[test]
fn after_the_last_tab_moves_the_whole_selection_to_the_end_in_order() {
    let h = harness();
    let window = h.window();
    let a = h.open(&window, "https://a.example/");
    let b = h.open(&window, "https://b.example/");
    let last = h.open(&window, "https://last.example/");
    let answer = h.app.answer_control("apply", &json!({
        "ops": [{"op": "tab.move", "tabs": [b.as_str(), a.as_str()], "after": last.as_str()}]
    })).expect("apply answers");
    h.pump();
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(answer["applied"], 1, "{answer}");
    assert!(h.state().windows[&window].tab_ids.ends_with(&[last, b, a]));
}
