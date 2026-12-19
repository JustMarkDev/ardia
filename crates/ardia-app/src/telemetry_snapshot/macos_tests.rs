use crate::telemetry_snapshot::{ctrl_tab_mode, settings_props};
use ardia_state::settings::Settings;
use serde_json::json;

#[test]
fn changed_settings_are_reported_against_their_defaults() {
    let mut settings = Settings {
        tab_layout: ardia_state::model::TabLayout::Top,
        interface_scale: 1.25,
        clean_up_inactive_tabs_after_minutes: Some(720.0),
        new_tab_url: "example.com".into(),
        unread_hidden_sites: vec!["a".into(), "b".into()],
        ..Settings::default()
    };
    settings
        .shortcuts
        .insert("reload".into(), vec!["r".into(), "option".into()]);
    settings
        .shortcuts
        .insert("back".into(), vec!["\u{f702}".into(), "command".into()]);
    settings
        .mouse_shortcuts
        .insert("back".into(), vec!["mouse:4".into()]);
    settings.command_bar_start = json!({"openTabs": {"hidePinned": true, "limit": 3}});
    let props = settings_props(&settings);
    assert_eq!(props["setting_tabLayout"], "top");
    assert_eq!(props["setting_interfaceScale"], "125");
    assert_eq!(props["setting_cleanUpInactiveTabsAfterMinutes"], "720");
    assert_eq!(props["default_cleanUpInactiveTabsAfterMinutes"], "null");
    assert_eq!(props["custom_new_tab_url"], "true");
    assert_eq!(props["unread_hidden_sites"], "2");
    assert_eq!(props["custom_shortcuts"], "2");
    assert_eq!(props["custom_shortcuts_navigation_keys"], "1");
    assert_eq!(props["custom_shortcuts_option_only"], "1");
    assert_eq!(props["custom_mouse_shortcuts"], "1");
    assert_eq!(props["setting_commandBarStart_hidePinned"], "true");
    assert_eq!(props["setting_commandBarStart_limit"], "3");
    assert_eq!(ctrl_tab_mode(&settings, &[]), "switcher");
    let profile = ardia_state::ProfileId::new("work");
    let mut to_profile = settings.clone();
    to_profile.shortcuts.insert(
        "switchProfile:work".into(),
        vec!["\t".into(), "control".into()],
    );
    assert_eq!(
        ctrl_tab_mode(&to_profile, std::slice::from_ref(&profile)),
        "custom",
        "a profile's shortcut on ⌃Tab takes it from the switcher"
    );
    settings
        .shortcuts
        .insert("nextTab".into(), vec!["\t".into(), "control".into()]);
    assert_eq!(ctrl_tab_mode(&settings, &[]), "custom");
}
