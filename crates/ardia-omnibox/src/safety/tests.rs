use super::*;
use proptest::prelude::*;

fn ok(text: &str, source: UrlSource) -> ValidatedUrl {
    validate_external_url(text, source).unwrap_or_else(|refusal| panic!("{text:?}: {refusal:?}"))
}

fn refused(text: &str, source: UrlSource) -> UrlRefusal {
    validate_external_url(text, source).expect_err(text)
}

const ALL_SOURCES: [UrlSource; 13] = [
    UrlSource::Typed,
    UrlSource::Pasted,
    UrlSource::DeepLinkSigned,
    UrlSource::DeepLinkUnsigned,
    UrlSource::DefaultBrowser,
    UrlSource::ShareExtension,
    UrlSource::ActionExtension,
    UrlSource::Widget,
    UrlSource::Intent,
    UrlSource::Handoff,
    UrlSource::Sync,
    UrlSource::Outbox,
    UrlSource::Page,
];

#[test]
fn top_level_dangerous_schemes_are_refused_from_every_source() {
    for source in ALL_SOURCES {
        for text in [
            "javascript:alert(1)",
            "JavaScript:alert(1)",
            " data:text/html,<script>alert(1)</script>",
            "blob:https://example.com/0b3c",
            "file:///etc/passwd",
            "vbscript:msgbox",
            "view-source:https://example.com",
        ] {
            assert!(
                matches!(refused(text, source), UrlRefusal::BlockedScheme { .. }),
                "{source:?} {text}"
            );
        }
    }
}

#[test]
fn typed_addresses_are_fixed_up() {
    let typed = ok("example.com", UrlSource::Typed);
    assert_eq!(typed.kind, UrlKind::Web);
    assert!(
        typed.url.starts_with("https://example.com") || typed.url.starts_with("http://example.com")
    );
    assert!(!typed.from_another_app);
}

#[test]
fn typed_internal_pages_are_allowed_but_never_from_outside() {
    assert_eq!(
        ok("ardia://newtab", UrlSource::Typed).kind,
        UrlKind::Internal
    );
    assert_eq!(ok("about:blank", UrlSource::Typed).url, "about:blank");
    for source in [
        UrlSource::DeepLinkUnsigned,
        UrlSource::ShareExtension,
        UrlSource::Sync,
    ] {
        assert_eq!(
            refused("ardia://settings", source),
            UrlRefusal::InternalPageFromOutside
        );
    }
}

#[test]
fn pages_open_only_web_addresses_and_an_opener_less_blank() {
    let opened = ok("https://example.com/next", UrlSource::Page);
    assert_eq!(opened.kind, UrlKind::Web);
    assert!(!opened.from_another_app);
    let blank = ok("ABOUT:BLANK", UrlSource::Page);
    assert_eq!(
        (blank.url.as_str(), blank.kind),
        ("about:blank", UrlKind::Internal)
    );
    for text in [
        "about:srcdoc",
        "about:blank#frag",
        "ardia://settings",
        "ardia://newtab",
    ] {
        assert!(
            matches!(
                refused(text, UrlSource::Page),
                UrlRefusal::InternalPageFromOutside | UrlRefusal::UnsupportedScheme
            ),
            "{text}"
        );
    }
    for text in [
        "mailto:a@example.com",
        "tel:123",
        "ftp://example.com/",
        "intent://x",
    ] {
        assert_eq!(
            refused(text, UrlSource::Page),
            UrlRefusal::UnsupportedScheme,
            "{text}"
        );
    }
    assert_eq!(
        refused("example.com", UrlSource::Page),
        UrlRefusal::Malformed
    );
}

#[test]
fn external_app_schemes_need_a_person() {
    assert_eq!(
        ok("mailto:someone@example.com", UrlSource::Typed).kind,
        UrlKind::ExternalApp {
            scheme: "mailto".into()
        }
    );
    assert_eq!(
        refused("tel:123", UrlSource::DeepLinkUnsigned),
        UrlRefusal::UnsupportedScheme
    );
}

#[test]
fn credentials_are_stripped_from_outside_links() {
    let link = ok(
        "https://user:secret@evil.example/path",
        UrlSource::DefaultBrowser,
    );
    assert_eq!(link.url, "https://evil.example/path");
    assert!(link.from_another_app);
}

#[test]
fn unsigned_deep_links_count_as_another_app_and_signed_ones_do_not() {
    assert!(ok("https://example.com", UrlSource::DeepLinkUnsigned).from_another_app);
    assert!(!ok("https://example.com", UrlSource::DeepLinkSigned).from_another_app);
    assert!(!ok("https://example.com", UrlSource::Widget).from_another_app);
}

#[test]
fn controls_and_bidi_are_refused() {
    assert_eq!(
        refused("https://exa\u{0}mple.com", UrlSource::Sync),
        UrlRefusal::ControlCharacters
    );
    assert_eq!(
        refused("https://example.com/\u{202E}gpj.exe", UrlSource::Intent),
        UrlRefusal::ControlCharacters
    );
    assert_eq!(
        refused("https://example.com/\nx", UrlSource::Handoff),
        UrlRefusal::ControlCharacters
    );
}

#[test]
fn pasted_line_breaks_inside_an_address_are_joined() {
    let pasted = ok("https://example.com/a\nb", UrlSource::Pasted);
    assert_eq!(pasted.url, "https://example.com/ab");
}

#[test]
fn lengths_are_capped_per_source() {
    let long = format!("https://example.com/{}", "a".repeat(LONGEST_URL));
    assert_eq!(
        refused(&long, UrlSource::Sync),
        UrlRefusal::TooLong { limit: LONGEST_URL }
    );
    let huge = "a".repeat(LONGEST_PASTE + 1);
    assert_eq!(
        refused(&huge, UrlSource::Pasted),
        UrlRefusal::TooLong {
            limit: LONGEST_PASTE
        }
    );
}

#[test]
fn hosts_are_required() {
    assert_eq!(refused("https://", UrlSource::Sync), UrlRefusal::Malformed);
    assert_eq!(refused("", UrlSource::Sync), UrlRefusal::Empty);
    assert_eq!(refused("   ", UrlSource::Typed), UrlRefusal::Empty);
    assert_eq!(
        refused("ftp://example.com", UrlSource::Sync),
        UrlRefusal::UnsupportedScheme
    );
}

#[test]
fn homograph_hosts_stay_in_punycode_and_are_flagged() {
    let shown = display_url("https://xn--pple-43d.com/login");
    assert!(shown.host_is_lookalike, "{shown:?}");
    assert!(shown.text.contains("xn--pple-43d.com"), "{shown:?}");
    let fine = display_url("https://xn--mnchen-3ya.de/");
    assert!(!fine.host_is_lookalike);
    assert_eq!(fine.host_unicode, "münchen.de");
    assert!(fine.is_secure);
}

#[test]
fn file_names_lose_bidi_and_path_characters() {
    assert_eq!(clean_file_name("invoice\u{202E}fdp.exe"), "invoicefdp.exe");
    assert_eq!(clean_file_name("../../etc/passwd"), "_.._etc_passwd");
    assert_eq!(clean_file_name("..."), "download");
    assert_eq!(clean_file_name("a\u{0}b\nc.txt"), "a b c.txt");
    assert_eq!(clean_file_name(" .hidden "), "hidden");
}

#[test]
fn long_file_names_keep_their_extension() {
    let name = format!("{}.pdf", "é".repeat(300));
    let clean = clean_file_name(&name);
    assert!(clean.len() <= LONGEST_FILE_NAME_BYTES);
    assert!(clean.ends_with(".pdf"));
    let shown = shown_file_name(&name);
    assert!(shown.chars().count() <= LONGEST_SHOWN_FILE_NAME);
    assert!(shown.ends_with("\u{2026}.pdf"));
}

#[test]
fn clamp_text_never_splits_a_surrogate_pair() {
    assert_eq!(clamp_text("a😀", 2), "a");
    assert_eq!(clamp_text("a😀", 3), "a😀");
    assert_eq!(flat_text("a\n\n\tb", 10), "a b");
    assert_eq!(flat_text("a\u{2028}\n\u{2029}b", 10), "a b");
    assert_eq!(clean_title("Shop\u{2028}Item\u{2029}"), "Shop Item");
}

#[test]
fn titles_lose_overrides_embeddings_and_isolates_without_a_gap() {
    for turn in ('\u{202A}'..='\u{202E}').chain('\u{2066}'..='\u{2069}') {
        assert_eq!(clean_title(&format!("in{turn}voice")), "invoice");
        assert_eq!(clean_title(&format!("a\n{turn}\tb")), "a b");
        assert_eq!(clean_title(&format!("{turn} \n")), "");
    }
    assert_eq!(
        clean_title("Chat with \u{2068}Alice\u{2069} now"),
        "Chat with Alice now"
    );
}

#[test]
fn ordinary_titles_come_out_unchanged() {
    for title in [
        "Plain title",
        "חדשות (12)\u{200F} - YouTube",
        "\u{200F}שלום C++\u{200E}!",
        "مرحبا\u{061C} 2026/12",
        "می\u{200C}خواهم",
        "Family \u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}",
    ] {
        assert_eq!(clean_title(title), title);
    }
}

#[test]
fn labels_keep_their_own_length_limit() {
    assert_eq!(clean_label("\u{202E}a😀b", 3), "a😀");
    assert_eq!(clean_label("ab \ncd", 3), "ab");
    assert_eq!(clean_label("a\n\n\nb", 3), "a b");
    assert_eq!(utf16_len(&clean_title(&"é".repeat(5000))), LONGEST_TITLE);
}

#[test]
fn links_and_file_names_still_refuse_direction_marks() {
    for mark in ['\u{200E}', '\u{200F}', '\u{061C}'] {
        let link = format!("https://a.example/{mark}x");
        assert!(!is_clean_url(&link));
        assert_eq!(
            refused(&link, UrlSource::Page),
            UrlRefusal::ControlCharacters
        );
        assert_eq!(clean_file_name(&format!("a{mark}.pdf")), "a.pdf");
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn validation_never_panics_and_accepted_urls_are_clean(text in any::<String>(), index in 0usize..12) {
        let source = ALL_SOURCES[index];
        if let Ok(valid) = validate_external_url(&text, source) {
            prop_assert!(valid.url.len() <= LONGEST_URL);
            prop_assert!(!valid.url.chars().any(|c| c.is_control() || is_bidi_control(c)));
            let lower = valid.url.to_ascii_lowercase();
            for blocked in ["javascript:", "data:", "blob:", "file:", "vbscript:"] {
                prop_assert!(!lower.starts_with(blocked));
            }
            if !source.is_typed_by_person() {
                prop_assert!(lower.starts_with("http://") || lower.starts_with("https://"));
            }
        }
    }

    #[test]
    fn accepted_web_urls_validate_again_unchanged(host in "[a-z]{1,12}\\.(com|org|de)", path in "[a-zA-Z0-9/_.-]{0,40}") {
        let first = validate_external_url(&format!("https://{host}/{path}"), UrlSource::Sync);
        if let Ok(first) = first {
            let second = validate_external_url(&first.url, UrlSource::Sync);
            prop_assert_eq!(second.map(|v| v.url), Ok(first.url));
        }
    }

    #[test]
    fn file_names_are_always_safe(name in any::<String>()) {
        let clean = clean_file_name(&name);
        prop_assert!(!clean.is_empty());
        prop_assert!(clean.len() <= LONGEST_FILE_NAME_BYTES);
        prop_assert!(!clean.contains(['/', '\\', ':']));
        prop_assert!(!clean.chars().any(|c| c.is_control() || is_bidi_control(c)));
        prop_assert!(!clean.starts_with('.'));
        prop_assert!(shown_file_name(&name).chars().count() <= LONGEST_SHOWN_FILE_NAME);
    }

    #[test]
    fn clamp_text_respects_utf16_budget(text in any::<String>(), budget in 0usize..64) {
        let clamped = clamp_text(&text, budget);
        prop_assert!(utf16_len(&clamped) <= budget);
        prop_assert!(text.starts_with(&clamped));
    }

    #[test]
    fn cleaned_labels_are_one_line_and_clean_again_to_themselves(
        parts in proptest::collection::vec(
            prop_oneof![any::<String>(), "[\u{0}-\u{20}\u{200C}-\u{200F}\u{2028}-\u{202E}\u{2066}-\u{2069}א😀]{0,6}"],
            0..6,
        ),
        limit in 0usize..40,
    ) {
        let text = parts.concat();
        let clean = clean_label(&text, limit);
        prop_assert!(utf16_len(&clean) <= limit);
        prop_assert!(!clean.chars().any(|c| is_control(c) || is_line_separator(c) || is_text_reordering(c)));
        prop_assert_eq!(clean.trim(), clean.as_str());
        prop_assert_eq!(&clean_label(&clean, limit), &clean);
    }

    #[test]
    fn display_url_never_panics(text in any::<String>()) {
        let shown = display_url(&text);
        prop_assert!(!shown.text.chars().any(is_bidi_control));
    }
}
