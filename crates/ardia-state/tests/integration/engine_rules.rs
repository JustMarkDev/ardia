use ardia_state::engines::{
    chosen_engine, engine_for_url, recommended_engine_for, rule_for, rule_site_from_input,
    with_website_engine,
};
use ardia_state::model::PageEngine::{Chromium, Webkit};
use ardia_state::settings::{EngineMode, Settings};

#[test]
fn typed_rules_override_streaming_sites_and_defaults_on_descendants() {
    let mut settings = Settings::default();
    for (typed, engine) in [("netflix.com", Chromium), ("youtube.com", Webkit)] {
        settings
            .website_engines
            .insert(rule_site_from_input(typed).unwrap(), engine);
        for prefix in ["", "www.", "a.b."] {
            let url = format!("https://{prefix}{typed}/watch");
            assert_eq!(rule_for(&settings, &url), Some(engine), "{url}");
            assert_eq!(engine_for_url(&settings, &url), engine, "{url}");
        }
    }
    assert_eq!(
        chosen_engine(&settings, "https://www.hulu.com"),
        Some(Webkit)
    );
    settings.engine_mode = EngineMode::Chromium;
    assert_eq!(
        engine_for_url(&settings, "https://www.youtube.com"),
        Chromium
    );
}

#[test]
fn the_nearest_rule_wins_in_either_order_and_removal_restores_its_parent() {
    let rules = [
        ("https://netflix.com", Chromium),
        ("https://help.netflix.com", Webkit),
        ("https://uk.help.netflix.com", Chromium),
    ];
    let mut reversed = rules;
    reversed.reverse();
    for order in [rules, reversed] {
        let mut settings = Settings::default();
        for (site, engine) in order {
            settings.website_engines.insert(site.into(), engine);
        }
        let url = "https://uk.help.netflix.com/support";
        assert_eq!(chosen_engine(&settings, url), Some(Chromium));
        assert_eq!(recommended_engine_for(&settings, url), Webkit);
        assert_eq!(
            rule_for(&settings, "https://faq.uk.help.netflix.com"),
            Some(Chromium)
        );
        assert_eq!(
            rule_for(&settings, "https://faq.help.netflix.com"),
            Some(Webkit)
        );
        assert_eq!(
            rule_for(&settings, "https://www.netflix.com"),
            Some(Chromium)
        );
        for (site, fallback) in [
            (url, Webkit),
            ("https://help.netflix.com", Chromium),
            ("https://netflix.com", Webkit),
        ] {
            assert_eq!(recommended_engine_for(&settings, site), fallback);
            settings.website_engines =
                with_website_engine(&settings.website_engines, site, None).unwrap();
            assert_eq!(engine_for_url(&settings, site), fallback);
        }
    }
}

#[test]
fn matching_respects_labels_scheme_and_port() {
    let mut settings = Settings::default();
    for site in ["https://netflix.com", "http://example.com:8080"] {
        settings.website_engines.insert(site.into(), Chromium);
    }
    for url in [
        "https://evilnetflix.com",
        "https://netflix.com.evil.com",
        "http://www.netflix.com",
        "https://www.netflix.com:8443",
        "http://sub.example.com",
        "https://sub.example.com:8080",
        "file:///netflix.com",
    ] {
        assert_eq!(rule_for(&settings, url), None, "{url}");
    }
    for url in [
        "https://WWW.NETFLIX.COM:443/browse",
        "http://a.example.com:8080",
    ] {
        assert_eq!(rule_for(&settings, url), Some(Chromium), "{url}");
    }
}
