use super::*;
use crate::engines::built_in_engines;

fn words(alphabet: &[&str], longest: usize) -> Vec<String> {
    let mut all = vec![String::new()];
    let mut layer = vec![String::new()];
    for _ in 0..longest {
        layer = layer
            .iter()
            .flat_map(|word| alphabet.iter().map(move |letter| format!("{word}{letter}")))
            .collect();
        all.extend(layer.iter().cloned());
    }
    all
}

fn suggest_one(url: &str, typed: &str) -> SuggestionResult {
    let index = SuggestionIndex::build(
        vec![PageRow {
            url,
            title: "Page",
            favicon: None,
            visits: 3,
            last_visit: 1,
        }],
        vec![],
    );
    let engines = built_in_engines();
    build_suggestions(typed, &index, &[], &SuggestOptions::new(&engines[0], 10))
}

#[test]
fn a_slash_in_the_query_never_cuts_a_folder() {
    for (url, typed, completion, top) in [
        ("https://a.com?x=/y", "a", ".com", "https://a.com/"),
        ("http://ab.co?q/r/s", "ab", ".co", "http://ab.co/"),
        ("https://a.?a/", "a", ".", "https://a./"),
    ] {
        let result = suggest_one(url, typed);
        assert_eq!(result.completion, completion, "{url} {typed}");
        assert_eq!(result.items[0].url(), Some(top), "{url} {typed}");
    }
}

#[test]
fn folder_cuts_stay_inside_the_path_for_every_short_address() {
    let letters = ["a", "A", "/", "?", "#"];
    let paths = words(&letters, 2);
    let typed = words(&["a", "/", "?", "#"], 2);
    for display in words(&letters, 5) {
        let start = path_start(&display);
        if let Some(at) = start {
            assert_eq!(display.as_bytes()[at], b'/');
            assert!(!display[..at].contains(['/', '?', '#']));
        }
        for path in &paths {
            for q in &typed {
                let Some(cut) = folder_end(&display, path, q) else {
                    continue;
                };
                let start = start.expect("a cut needs a path");
                assert!(start <= cut && cut < display.len(), "{display} {path} {q}");
                assert_eq!(display.as_bytes()[cut], b'/');
                assert!(!display[..=cut].contains(['?', '#']));
                assert!(path.starts_with(&display[start..=cut]));
            }
        }
    }
}

#[test]
fn every_short_history_address_suggests_without_panicking() {
    let tails = words(&["a", ".", "/", "?", "#", "\u{e9}"], 3);
    let typed = words(&["a", ".", "/", "?", "\u{e9}", " "], 2);
    for tail in &tails {
        for url in [format!("https://a.{tail}"), format!("http://a{tail}")] {
            let index = SuggestionIndex::build(
                vec![PageRow {
                    url: &url,
                    title: "Page",
                    favicon: None,
                    visits: 3,
                    last_visit: 1,
                }],
                vec![],
            );
            let engines = built_in_engines();
            let options = SuggestOptions::new(&engines[0], 10);
            for q in &typed {
                let result = build_suggestions(q, &index, &[], &options);
                let mut keys = HashSet::new();
                assert!(
                    result.items.iter().all(|item| keys.insert(item.key())),
                    "{url} {q}"
                );
                if !result.completion.is_empty() {
                    assert!(!q.ends_with(char::is_whitespace), "{url} {q:?}");
                    assert!(
                        matches!(result.items.first(), Some(Suggestion::Page { .. })),
                        "{url} {q}"
                    );
                }
            }
        }
    }
}
