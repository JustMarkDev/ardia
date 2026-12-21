use std::collections::{BTreeMap, HashSet};

use crate::archive::AutoArchiveInterval;

use super::{
    LONGEST_SITE_SEARCHES, SettingError, SettingKey, SettingValue, Settings,
    adaptive_dark_sites_from, clamp_number, custom_site_searches_of, engine_id, format_number,
    host_list, id_list, keyboard_heights, language_code,
};

#[test]
fn every_key_is_unique_round_trips_and_default_validates() {
    let mut seen = HashSet::new();
    let defaults = Settings::default();
    let all = defaults.all();
    assert_eq!(all.len(), SettingKey::ALL.len());
    for (key, value, explicit) in all {
        assert!(seen.insert(key.key()), "{}", key.key());
        assert_eq!(SettingKey::from_key(key.key()), Some(key));
        assert!(!explicit, "{}", key.key());
        assert_eq!(value, key.default_value(), "{}", key.key());
        let stored = key.validate(&value).unwrap();
        if let Some(raw) = stored {
            assert_eq!(key.parse(&raw), Some(value), "{}", key.key());
        } else {
            assert_eq!(value, SettingValue::Unset, "{}", key.key());
        }
    }
    assert_eq!(SettingKey::from_key("unknown.key"), None);
}

#[test]
fn auto_archive_uses_shared_archive_intervals() {
    assert_eq!(
        Settings::default().get(SettingKey::AutoArchiveInterval),
        SettingValue::Text(AutoArchiveInterval::Day.key().into())
    );
    for interval in AutoArchiveInterval::ALL {
        assert_eq!(
            SettingKey::AutoArchiveInterval.parse(interval.key()),
            Some(SettingValue::Text(interval.key().into()))
        );
    }
    assert_eq!(SettingKey::AutoArchiveInterval.parse("twoDays"), None);
}

#[test]
fn numbers_are_clamped_stepped_and_formatted() {
    assert_eq!(clamp_number(99.0, 0.0, 24.0, 1.0), 24.0);
    assert_eq!(clamp_number(-5.0, 0.0, 24.0, 1.0), 0.0);
    assert_eq!(clamp_number(0.333, 0.0, 1.0, 0.01), 0.33);
    assert_eq!(clamp_number(1.23, 0.5, 3.0, 0.0), 1.23);
    assert_eq!(format_number(16.0), "16");
    assert_eq!(format_number(0.1 + 0.2), "0.3");

    assert_eq!(
        SettingKey::PageCornerRadius.parse("99"),
        Some(SettingValue::Number(24.0))
    );
    assert_eq!(
        SettingKey::PageCornerRadius.parse("-4"),
        Some(SettingValue::Number(0.0))
    );
    assert_eq!(
        SettingKey::GlassClarity.parse("0.333"),
        Some(SettingValue::Number(0.33))
    );
    assert_eq!(
        SettingKey::TalkToMeSpeed.parse("1.24"),
        Some(SettingValue::Number(1.25))
    );
    assert_eq!(SettingKey::GlassClarity.parse("NaN"), None);
    assert_eq!(SettingKey::GlassClarity.parse("inf"), None);
    assert_eq!(SettingKey::ReaderSizeStep.parse("1e3"), None);
    assert_eq!(SettingKey::ReaderSizeStep.parse(""), None);
    assert_eq!(
        SettingKey::GlassClarity.validate(&SettingValue::Number(f64::NAN)),
        Err(SettingError::InvalidNumber)
    );
    assert_eq!(
        SettingKey::GlassClarity.validate(&SettingValue::Number(f64::INFINITY)),
        Err(SettingError::InvalidNumber)
    );
    assert_eq!(
        SettingError::InvalidNumber.to_string(),
        "invalid setting number"
    );
    assert_eq!(
        SettingError::InvalidValue.to_string(),
        "invalid setting value"
    );
}

#[test]
fn invalid_values_are_refused() {
    let mut settings = Settings::default();
    assert_eq!(
        settings.set(
            SettingKey::NightShade,
            &SettingValue::Text("sometimes".into())
        ),
        Err(SettingError::InvalidValue)
    );
    assert_eq!(
        settings.set(
            SettingKey::SearchSuggestions,
            &SettingValue::Text("yes".into())
        ),
        Err(SettingError::InvalidValue)
    );
    assert_eq!(
        settings.set(
            SettingKey::CustomTheme,
            &SettingValue::Text("{bad json".into())
        ),
        Err(SettingError::InvalidValue)
    );
    assert_eq!(
        settings.set(
            SettingKey::TalkToMeVoice,
            &SettingValue::Text("bad\0voice".into())
        ),
        Err(SettingError::InvalidValue)
    );
    assert_eq!(
        settings.set(
            SettingKey::TalkToMeVoice,
            &SettingValue::Text("a".repeat(65))
        ),
        Err(SettingError::InvalidValue)
    );
    assert_eq!(
        settings.set(
            SettingKey::KeyboardHeights,
            &SettingValue::Text("1x1=1;2x2=2;3x3=3;4x4=4;5x5=5".into())
        ),
        Err(SettingError::InvalidValue)
    );
    assert_eq!(
        settings.set(
            SettingKey::BlockingExemptHosts,
            &SettingValue::Text("[\"a\u{0}\"]".into())
        ),
        Err(SettingError::InvalidValue)
    );
    assert_eq!(
        settings
            .set(
                SettingKey::KeyboardHeights,
                &SettingValue::Text("390x844=336".into())
            )
            .unwrap()
            .as_deref(),
        Some("390x844=336")
    );
}

#[test]
fn list_and_pattern_validators_enforce_bounds_and_syntax() {
    assert!(keyboard_heights(""));
    assert!(keyboard_heights("390x844=336;430x932=346"));
    assert!(!keyboard_heights("390x844"));
    assert!(!keyboard_heights("390=336"));
    assert!(!keyboard_heights("39000x844=336"));
    assert!(!keyboard_heights("390x844=abc"));

    assert!(host_list("[]"));
    assert!(host_list(r#"["example.com","sub.example.com"]"#));
    assert!(!host_list(r#"[""]"#));
    assert!(!host_list(&format!(r#"["{}"]"#, "a".repeat(254))));
    assert!(!host_list("not-json"));

    assert!(id_list("[]"));
    assert!(id_list(r#"["easylist","ublock-filters"]"#));
    assert!(!id_list(r#"[""]"#));
    assert!(!id_list(r#"["bad\u0000id"]"#));
    assert!(!id_list(&format!(r#"["{}"]"#, "a".repeat(129))));

    assert!(engine_id("google"));
    assert!(engine_id("duckduckgo-1"));
    assert!(!engine_id(""));
    assert!(!engine_id("bad\nengine"));
    assert!(!engine_id(&"a".repeat(129)));

    assert!(language_code("en"));
    assert!(language_code("zh-Hans-CN"));
    assert!(!language_code("e"));
    assert!(!language_code("a".repeat(17).as_str()));
    assert!(!language_code("en_US"));
}

#[test]
fn adaptive_dark_sites_and_site_searches_only_take_clean_lists() {
    let parsed = adaptive_dark_sites_from(r#"{"a.example":true,"b.example":false}"#).unwrap();
    assert_eq!(
        parsed,
        BTreeMap::from([("a.example".into(), true), ("b.example".into(), false)])
    );
    assert_eq!(
        SettingKey::AdaptiveDarkSites.parse(r#"{"a.example":true,"b.example":false}"#),
        Some(SettingValue::Text(
            r#"{"a.example":true,"b.example":false}"#.into()
        ))
    );
    assert_eq!(
        SettingKey::AdaptiveDarkSites.parse(r#"{"A.example":true}"#),
        None
    );
    assert_eq!(SettingKey::AdaptiveDarkSites.parse(r#"{"a b":true}"#), None);
    assert_eq!(
        SettingKey::AdaptiveDarkSites.parse(r#"{"a.example":1}"#),
        None
    );

    let good = r#"[{"id":"s1","name":"Docs","keyword":"docs","url":"https://docs.example/?q=%s"}]"#;
    assert_eq!(custom_site_searches_of(good).map(|v| v.len()), Some(1));
    assert!(SettingKey::CustomSiteSearches.parse(good).is_some());
    let shouting = good.replace("\"docs\"", "\"DOCS\"");
    assert_eq!(SettingKey::CustomSiteSearches.parse(&shouting), None);
    let script = good.replace("https://docs.example/?q=%s", "javascript:%s");
    assert_eq!(SettingKey::CustomSiteSearches.parse(&script), None);
    assert_eq!(SettingKey::CustomSiteSearches.parse("{}"), None);
    assert_eq!(
        custom_site_searches_of(&" ".repeat(LONGEST_SITE_SEARCHES + 1)),
        None
    );
}

#[test]
fn from_pairs_insert_loaded_and_unset_work_cleanly() {
    let mut settings = Settings::from_pairs([
        ("browsing.nightShade", "always"),
        ("browsing.pageCornerRadius", "99"),
        ("unknown.key", "ignored"),
        ("browsing.searchSuggestions", "not-a-bool"),
    ]);
    assert!(settings.is_explicit(SettingKey::NightShade));
    assert_eq!(
        settings.get(SettingKey::NightShade),
        SettingValue::Text("always".into())
    );
    assert_eq!(
        settings.get(SettingKey::PageCornerRadius),
        SettingValue::Number(24.0)
    );
    assert!(!settings.is_explicit(SettingKey::SearchSuggestions));
    assert_eq!(
        settings.get(SettingKey::SearchSuggestions),
        SettingValue::Bool(true)
    );

    assert!(settings.insert_loaded("browsing.searchSuggestions", "false"));
    assert!(!settings.insert_loaded("browsing.searchSuggestions", "nope"));
    assert!(!settings.insert_loaded("missing.key", "true"));
    assert_eq!(
        settings.get(SettingKey::SearchSuggestions),
        SettingValue::Bool(false)
    );

    settings
        .set(SettingKey::NightShade, &SettingValue::Unset)
        .unwrap();
    assert!(!settings.is_explicit(SettingKey::NightShade));
    assert_eq!(
        settings.get(SettingKey::NightShade),
        SettingValue::Text("disabled".into())
    );
}
