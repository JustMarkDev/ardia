use ardia_telemetry::consent::{Consent, PeriodTally, still_valid};
use ardia_telemetry::sanitize::{clean_properties, scrub_text, scrub_tokens, valid_key};
use ardia_telemetry::{scope, test_endpoint};
use proptest::prelude::*;
use serde_json::{Map, Value};

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn scrub_tokens_and_scrub_text_strip_secrets_urls_emails_and_paths(
        gh_body in "[A-Za-z0-9]{24,36}",
        sk_body in "[A-Za-z0-9_-]{20,32}",
        user in "[a-z]{3,8}",
        domain in "[a-z]{3,8}\\.(com|org|io)",
        secret_val in "[A-Za-z0-9]{16,24}",
        max_len in 64usize..256,
    ) {
        let gh_token = format!("ghp_{gh_body}");
        let sk_token = format!("sk-proj-{sk_body}");
        let email = format!("{user}@{domain}");
        let url = format!("https://{domain}/private/{user}?token={secret_val}");
        let payload = format!("err {gh_token} {sk_token} {email} {url} password={secret_val}");

        let scrubbed_tokens = scrub_tokens(&payload);
        prop_assert!(!scrubbed_tokens.contains(&gh_token), "gh token leaked: {scrubbed_tokens}");
        prop_assert!(!scrubbed_tokens.contains(&sk_token), "sk token leaked: {scrubbed_tokens}");
        prop_assert!(!scrubbed_tokens.contains(&secret_val), "password secret leaked: {scrubbed_tokens}");

        let scrubbed_text = scrub_text(&payload, max_len);
        prop_assert!(scrubbed_text.chars().count() <= max_len + 16);
        prop_assert!(!scrubbed_text.contains(&gh_token));
        prop_assert!(!scrubbed_text.contains(&sk_token));
        prop_assert!(!scrubbed_text.contains(&email));
        let url_prefix = format!("https://{domain}");
        prop_assert!(!scrubbed_text.contains(&url_prefix));
    }

    #[test]
    fn clean_properties_drops_invalid_keys_and_scrubs_string_values(
        secret_body in "[A-Za-z0-9]{24,32}",
        bad_key in "[^a-zA-Z0-9_]{1,8}",
    ) {
        let mut map = Map::new();
        let tok = format!("ghp_{secret_body}");
        map.insert("error_detail".into(), Value::String(format!("failed with {tok}")));
        map.insert(bad_key.clone(), Value::String("ignored".into()));
        let cleaned = clean_properties(&map);
        if !valid_key(&bad_key) {
            prop_assert!(!cleaned.contains_key(&bad_key));
        }
        if let Some(Value::String(s)) = cleaned.get("error_detail") {
            prop_assert!(!s.contains(&tok));
        }
    }

    #[test]
    fn test_endpoint_only_accepts_loopback_when_isolated(
        host in prop_oneof![
            Just("127.0.0.1"),
            Just("localhost"),
            Just("example.com"),
            Just("127.0.0.1.evil.com"),
            Just("0.0.0.0"),
        ],
        scheme in prop_oneof![Just("http"), Just("https"), Just("file")],
        port in 1024u16..65535,
        isolated in any::<bool>(),
    ) {
        let raw = format!("{scheme}://{host}:{port}/ingest");
        let got = test_endpoint(isolated, Some(&raw));
        let expected_ok = isolated && scheme == "http" && matches!(host, "127.0.0.1" | "localhost");
        prop_assert_eq!(got.is_some(), expected_ok, "raw={} isolated={}", raw, isolated);
    }

    #[test]
    fn isolated_scope_never_accepts_stale_or_empty_consent_tokens(
        epoch in "[a-z0-9-]{1,16}",
        n in 1usize..10,
    ) {
        let _guard = scope::isolated();
        prop_assert_eq!(Consent::from_epoch(""), None);
        let token = Consent::from_epoch(&epoch).unwrap();
        prop_assert!(!still_valid(Some(&token)));
        let mut tally: PeriodTally<u64> = PeriodTally::default();
        for _ in 0..n {
            prop_assert!(!tally.count(Some(&token), |v| *v += 1));
        }
        prop_assert_eq!(tally.take(Some(&token)), None);
    }
}
