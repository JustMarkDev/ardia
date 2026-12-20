use ardia_omnibox::{
    PageRow, SuggestOptions, SuggestionIndex, build_suggestions, calc::format_number, classify,
    classify_paste, clean_url, engine_by_id, fixup_url, host_idn::display_host,
};

fn history() -> SuggestionIndex {
    SuggestionIndex::build(
        [PageRow {
            url: "https://example.org/path",
            title: "Example",
            favicon: None,
            visits: u32::MAX,
            last_visit: i64::MAX,
        }],
        [],
    )
}

#[test]
fn future_visits_have_zero_age_even_at_clock_extremes() {
    let index = history();
    let engine = engine_by_id(&[], "");
    let ranked = |now| build_suggestions("exam", &index, &[], &SuggestOptions::new(&engine, now));
    assert_eq!(ranked(i64::MIN), ranked(i64::MAX));
}

#[test]
fn excessive_precision_preserves_the_value() {
    assert_eq!(format_number(1.25, usize::MAX), "1.25");
}

#[test]
fn generated_queries_and_urls_stay_within_the_row_limit() {
    let index = history();
    let engine = engine_by_id(&[], "");
    let mut options = SuggestOptions::new(&engine, 42);
    for n in 0..12_000u32 {
        let bytes = n.to_le_bytes();
        let text = String::from_utf8_lossy(&bytes);
        let prefix = [
            "", "?", "https://", "xn--", "file:///", "例え/", "=(", "\0#",
        ][n as usize % 8];
        let input = format!("{prefix}{text}?&&a={n}#%ff");
        let _ = (
            classify(&input),
            classify_paste(&input),
            fixup_url(&input),
            clean_url(&input),
        );
        options.limit = n as usize % 9;
        let result = build_suggestions(&input, &index, &[], &options);
        assert!(result.items.len() <= options.limit);
    }
    for input in [
        "",
        "&&&",
        " \t\0 ",
        "xn--zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz",
    ] {
        let _ = (
            display_host(input),
            classify(input),
            build_suggestions(input, &index, &[], &options),
        );
    }
    let url = format!("https://example.org/{}?a=1", "界".repeat(350_000));
    assert_eq!(clean_url(&url), url);
    assert_eq!(fixup_url(&url).as_deref(), Some(url.as_str()));
}
