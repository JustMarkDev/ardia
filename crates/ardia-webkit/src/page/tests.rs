use super::*;

#[test]
fn an_opening_page_keeps_its_hosts_zoom_and_never_saves_an_untouched_one() {
    assert_eq!(opening_zoom(Some(1.5), 1.0, 1.25), (1.5, false));
    assert_eq!(opening_zoom(Some(1.5), 1.25, 1.25), (1.5, false));
    assert_eq!(opening_zoom(None, 1.25, 1.25), (1.25, false));
    assert_eq!(opening_zoom(None, 1.5, 1.25), (1.5, true));
    assert_eq!(opening_zoom(None, f64::NAN, 1.25), (1.25, false));
    assert_eq!(opening_zoom(None, 0.0, 1.25), (1.25, false));
}

#[test]
fn a_new_default_drops_only_the_site_zooms_that_match_it() {
    let mut zooms = std::collections::HashMap::from([("a", 1.25), ("b", 1.5), ("c", 1.2504)]);
    without_default_zooms(&mut zooms, 1.25);
    let mut kept: Vec<_> = zooms.into_iter().collect();
    kept.sort_by(|x, y| x.0.cmp(y.0));
    assert_eq!(kept, [("b", 1.5)]);
}

#[test]
fn paused_video_click_filter_matches_only_subject_highlight_overlay() {
    assert!(swallows_paused_video_click("VKCImageSubjectHighlightView"));
    assert!(!swallows_paused_video_click("VKCImageAnalysisOverlayView"));
    assert!(!swallows_paused_video_click("VKImageAnalysisButton"));
    assert!(!swallows_paused_video_click("WKWebView"));
    assert!(!swallows_paused_video_click(""));
}

#[test]
fn fullscreen_window_class_matches_only_fullscreen_windows() {
    assert!(is_fullscreen_window_class("WebCoreFullScreenWindow"));
    assert!(is_fullscreen_window_class("WKFullScreenWindow"));
    assert!(!is_fullscreen_window_class("GPUIWindow"));
    assert!(!is_fullscreen_window_class("NSWindow"));
    assert!(!is_fullscreen_window_class(""));
}

#[test]
fn uuid_strings_are_hyphenated_upper_hex() {
    let bytes = [
        0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd,
        0xef,
    ];
    assert_eq!(uuid_string(&bytes), "01234567-89AB-CDEF-0123-456789ABCDEF");
}

#[test]
fn store_identifiers_match_the_old_app() {
    let id = store_identifier("", "");
    assert_eq!(id[6] & 0xF0, 0x50);
    assert_eq!(id[8] & 0xC0, 0x80);
    assert_eq!(
        store_identifier("", ""),
        [
            0xe7, 0x59, 0xfb, 0xd0, 0x71, 0x5c, 0x5c, 0x5c, 0xbd, 0x62, 0xf9, 0xc9, 0x6b, 0x18,
            0x99, 0x6d
        ]
    );
    assert_ne!(store_identifier("/tmp/a", ""), store_identifier("", ""));
}

#[test]
fn scopes_are_absolute_and_tidy() {
    let cwd = Path::new("/work/here");
    assert_eq!(normalized_scope(None, cwd), "");
    assert_eq!(normalized_scope(Some(""), cwd), "");
    assert_eq!(normalized_scope(Some("/tmp/x/"), cwd), "/tmp/x");
    assert_eq!(normalized_scope(Some("/tmp/./x/../y"), cwd), "/tmp/y");
    assert_eq!(normalized_scope(Some("data"), cwd), "/work/here/data");
    assert_eq!(private_base("incognito:w1@Default"), "Default");
    assert_eq!(
        private_base("incognito:w1@work"),
        private_base("incognito:w2@work")
    );
    assert_eq!(private_base("incognito:w1@"), "");
    assert_eq!(private_base("Default"), "Default");
}

#[test]
fn helpers_follow_webkit_tab() {
    assert_eq!(safari_version(Some("26.1.2")), "26.1");
    assert_eq!(safari_version(None), "18.6");
    assert_eq!(application_name("26.1"), "Version/26.1 Safari/605.1.15");
    assert_eq!(hex_color(1.0, 0.5, 0.0), "#FF8000");
    assert_eq!(host_of("https://WWW.Example.com:8/a"), "www.example.com");
    assert!(is_web_scheme("HTTPS"));
    assert!(!is_web_scheme("mailto"));
    assert_eq!(
        disposition(true, false, false, false),
        Disposition::Background
    );
    assert_eq!(
        disposition(true, true, false, false),
        Disposition::Foreground
    );
    assert_eq!(
        disposition(false, false, true, false),
        Disposition::Background
    );
    assert_eq!(disposition(false, false, false, true), Disposition::Popup);
    assert!(popup_blocked(Disposition::Popup, false));
    assert!(!popup_blocked(Disposition::Background, false));
    assert!(!popup_blocked(Disposition::Foreground, true));
    assert!(
        evaluate_body("post(\"result\", \"1\")").contains("setTimeout(() => resolve(null), 3000)")
    );
    let note = |text: &str| page_message(&serde_json::from_str(text).unwrap());
    assert_eq!(
        note(
            r#"{"kind":"icons","data":{"icons":["data:image/png;base64,AAAA","data:ImAgE/PNG;base64,aBcD","https://a/x.ico","javascript:1","data:text/plain,a"]}}"#
        ),
        Some(PageNote::Icons(vec![
            "data:image/png;base64,AAAA".to_owned(),
            "data:ImAgE/PNG;base64,aBcD".to_owned(),
            "https://a/x.ico".to_owned()
        ]))
    );
    assert_eq!(note(r#"{"kind":"other"}"#), None);
    assert_eq!(
        note(r##"{"kind":"theme","data":{"color":"#1A2B3C","source":"header"}}"##),
        Some(PageNote::Theme(Some(PageTheme {
            color: "#1A2B3C".to_owned(),
            sampled: true
        })))
    );
    assert_eq!(
        note(r##"{"kind":"theme","data":{"color":"#FFFFFF","source":"meta"}}"##),
        Some(PageNote::Theme(Some(PageTheme {
            color: "#FFFFFF".to_owned(),
            sampled: false
        })))
    );
    assert_eq!(
        note(r##"{"kind":"theme","data":{"color":"#1E5A3C","source":"background"}}"##),
        Some(PageNote::Theme(Some(PageTheme {
            color: "#1E5A3C".to_owned(),
            sampled: true
        })))
    );
    for bad in [
        r##"{"kind":"theme","data":{"color":"red","source":"header"}}"##,
        r##"{"kind":"theme","data":{"color":"#1a2b3c","source":"header"}}"##,
        r##"{"kind":"theme","data":{"color":"#1A2B3C","source":"page"}}"##,
        r##"{"kind":"theme","data":{"color":null,"source":"meta"}}"##,
    ] {
        assert_eq!(note(bad), Some(PageNote::Theme(None)));
    }
    assert!(count_script("a\"b").contains("\"a\\\"b\""));
}

#[test]
fn plain_escape_key_matches_only_unmodified_non_repeat_escape_down() {
    assert!(is_plain_escape_key(true, false, 53, Some("\u{1b}"), false));
    assert!(is_plain_escape_key(true, false, 53, None, false));
    assert!(is_plain_escape_key(true, false, 0, Some("\u{1b}"), false));
    assert!(!is_plain_escape_key(
        false,
        false,
        53,
        Some("\u{1b}"),
        false
    ));
    assert!(!is_plain_escape_key(true, true, 53, Some("\u{1b}"), false));
    assert!(!is_plain_escape_key(true, false, 53, Some("\u{1b}"), true));
    assert!(!is_plain_escape_key(true, false, 0, Some("a"), false));
}
