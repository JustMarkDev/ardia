use crate::common::World;
use ardia_state::Action;
use ardia_state::settings::SettingsPatch;

fn counted(w: &mut World, patch: SettingsPatch, from_sync: bool) -> Vec<(&'static str, u64)> {
    w.act(Action::UpdateSettings { patch, from_sync }).counts
}

#[test]
fn minimalism_choices_are_counted_by_the_old_apps_names_only_when_they_change() {
    let mut w = World::new();
    assert_eq!(
        counted(
            &mut w,
            SettingsPatch::new().set("minimalismMode", true),
            false
        ),
        [("minimalism_turned_on", 1)]
    );
    assert!(
        counted(
            &mut w,
            SettingsPatch::new().set("minimalismMode", true),
            false
        )
        .is_empty()
    );
    assert_eq!(
        counted(
            &mut w,
            SettingsPatch::new().set("minimalismPinnedIcons", "logos"),
            false
        ),
        [("minimalism_pinned_icons_logos", 1)]
    );
    assert!(
        counted(
            &mut w,
            SettingsPatch::new().set("minimalismMode", false),
            true
        )
        .is_empty(),
        "a synced change is someone else's choice"
    );
    assert_eq!(
        counted(
            &mut w,
            SettingsPatch::new().set("minimalismMode", true),
            false
        ),
        [("minimalism_turned_on", 1)]
    );
    assert_eq!(
        counted(
            &mut w,
            SettingsPatch::new().set("minimalismMode", false),
            false
        ),
        [("minimalism_turned_off", 1)]
    );
    assert_eq!(
        counted(
            &mut w,
            SettingsPatch::new().set("minimalismPinnedIcons", "letters"),
            false
        ),
        [("minimalism_pinned_icons_letters", 1)]
    );
    let inferred = w.act(Action::InferSettings {
        patch: SettingsPatch::new().set("minimalismPinnedIcons", "logos"),
    });
    assert!(
        inferred.counts.is_empty(),
        "an inferred icon style isn't a choice"
    );
}

fn closing_counts(w: &mut World, tab: &ardia_state::ids::TabId) -> Vec<&'static str> {
    w.close(&[tab])
        .counts
        .iter()
        .map(|(field, _)| *field)
        .filter(|field| field.starts_with("close_"))
        .collect()
}

#[test]
fn closing_the_active_tab_counts_whether_the_chosen_side_had_a_tab() {
    let mut w = World::new();
    let win = w.open();
    w.open_tab(&win, "https://b.example/");
    w.open_tab(&win, "https://c.example/");
    counted(
        &mut w,
        SettingsPatch::new().set("afterClosingTab", "tabAbove"),
        false,
    );
    let order = w.order(&win);
    let (top, lower) = (order[0].clone(), order[order.len() - 1].clone());
    w.act(Action::ActivateTab { tab: lower.clone() });
    assert_eq!(
        closing_counts(&mut w, &lower),
        ["close_activated_tab_above"]
    );
    w.act(Action::ActivateTab { tab: top.clone() });
    assert_eq!(closing_counts(&mut w, &top), ["close_tab_above_fallbacks"]);
    counted(
        &mut w,
        SettingsPatch::new().set("afterClosingTab", "tabBelow"),
        false,
    );
    w.open_tab(&win, "https://d.example/");
    let order = w.order(&win);
    let top = order[0].clone();
    w.act(Action::ActivateTab { tab: top.clone() });
    assert_eq!(closing_counts(&mut w, &top), ["close_activated_tab_below"]);
    counted(
        &mut w,
        SettingsPatch::new().set("afterClosingTab", "previouslyActive"),
        false,
    );
    let last = w.order(&win)[0].clone();
    w.act(Action::ActivateTab { tab: last.clone() });
    assert!(closing_counts(&mut w, &last).is_empty());
}

#[test]
fn each_settings_key_turned_down_is_counted_even_when_nothing_else_changes() {
    let mut w = World::new();
    assert_eq!(
        counted(
            &mut w,
            SettingsPatch::new()
                .set("notASetting", true)
                .set("minimalismMode", "loud"),
            false
        ),
        [("settings_writes_rejected", 2)]
    );
    assert_eq!(
        counted(&mut w, SettingsPatch::new().set("notASetting", 1), true),
        [("settings_writes_rejected", 1)],
        "the old app checked synced writes too"
    );
}
