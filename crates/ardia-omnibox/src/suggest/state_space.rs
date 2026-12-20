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

#[test]
fn bounded_selection_matches_stable_order_for_all_short_ties_and_limits() {
    for code in 0..3usize.pow(6) {
        let rows: [_; 6] = std::array::from_fn(|at| (code / 3usize.pow(at as u32) % 3, at));
        let mut sorted = rows;
        sorted.sort_by_key(|row| row.0);
        for limit in 0..=7 {
            let best = best_by_key(rows, limit, |row| row.0);
            assert_eq!(best, sorted[..limit.min(sorted.len())]);
        }
    }
}

#[test]
fn every_unicode_scalar_counts_as_one_character_when_extending() {
    let mut bytes = [0; 4];
    for ch in char::MIN..=char::MAX {
        let text = ch.encode_utf8(&mut bytes);
        assert!(!session::extends(text.as_bytes(), text.as_bytes()));
        let mut two = [0; 5];
        two[..text.len()].copy_from_slice(text.as_bytes());
        let prefix = &two[..=text.len()];
        assert!(session::extends(prefix, prefix));
    }
}

#[test]
fn every_short_unicode_edit_matches_a_fresh_query() {
    let urls = [
        "https://a.test/İstanbul",
        "https://b.test/ΟΣ",
        "https://c.test/doc#one",
        "https://c.test/doc#two",
    ];
    let rows = urls.map(|url| PageRow {
        url,
        title: "xxab İSTANBUL ΟΣΑ 中日",
        favicon: None,
        visits: 3,
        last_visit: 1,
    });
    let index = Arc::new(SuggestionIndex::build(rows, [rows[0]]));
    let source = Arc::new([TabId::new("one"), TabId::new("two")]);
    let tabs = [0, 1].map(|i| OpenTabRow {
        id: &source[i],
        url: urls[i + 2],
        title: "a中 Σ",
        custom_title: Some("Öx"),
        favicon: None,
    });
    let engines = built_in_engines();
    let mut options = SuggestOptions::new(&engines[0], 10);
    let mut cache = SuggestionSession::default();
    let mut check = |typed: &str, options: &SuggestOptions<'_>| {
        let cold = build_suggestions(typed, &index, &tabs, options);
        let warm = cache.suggest(typed, &index, &source, tabs, options);
        assert_eq!(warm, cold, "{typed:?}");
    };
    for text in words(&["a", "b", "İ", "Σ", "中", " ", "/"], 3) {
        for (at, _) in text.char_indices() {
            check(&text[..at], &options);
        }
        check(&text, &options);
    }
    for current in [Some(&source[0]), Some(&source[1]), None] {
        options.current_tab = current;
        for query in ["ΟΣ", "ΟΣΑ", "ab", "a b", "中日", urls[2], urls[3]] {
            check(query, &options);
        }
    }
}

#[test]
fn tab_snapshot_is_consumed_only_on_change_and_all_sources_invalidate_hits() {
    let id = TabId::new("tab");
    let tab = OpenTabRow {
        id: &id,
        url: "https://alpha.example",
        title: "QZX",
        custom_title: None,
        favicon: None,
    };
    let engines = built_in_engines();
    let options = SuggestOptions::new(&engines[0], 10);
    let mut cache = SuggestionSession::default();
    let mut index = Arc::new(SuggestionIndex::default());
    let source = Arc::new(vec![tab]);
    let first = cache.suggest("qz", &index, &source, source.iter().copied(), &options);
    assert!(first.items.iter().any(|r| r.url() == Some(tab.url)));
    let forbidden = std::iter::once_with(|| panic!("unchanged tabs read twice"));
    let next = cache.suggest("qzx", &index, &source, forbidden, &options);
    assert!(next.items.iter().any(|r| r.url() == Some(tab.url)));
    let empty = Arc::new(Vec::new());
    let gone = cache.suggest("qzx", &index, &empty, empty.iter().copied(), &options);
    assert!(gone.items.iter().all(|r| r.url() != Some(tab.url)));
    let page = PageRow {
        url: tab.url,
        title: tab.title,
        favicon: None,
        visits: 4,
        last_visit: 1,
    };
    index = Arc::new(SuggestionIndex::build([page], []));
    let back = cache.suggest("qzx", &index, &empty, [], &options);
    assert!(back.items.iter().any(|r| r.url() == Some(tab.url)));
    cache.invalidate();
    Arc::get_mut(&mut index)
        .unwrap()
        .evict_history_row(tab.url)
        .unwrap();
    assert_eq!(cache.suggest("qzx", &index, &empty, [], &options), gone);
}

#[test]
fn dense_prefix_overflow_is_never_reused_as_a_complete_hit_set() {
    let urls: Vec<_> = (0..600)
        .map(|i| format!("https://test{i}.example"))
        .collect();
    let index = Arc::new(SuggestionIndex::build(
        [],
        urls.iter().enumerate().map(|(i, url)| PageRow {
            url,
            title: if i == 599 { "QZX" } else { "QZ" },
            favicon: None,
            visits: 0,
            last_visit: 0,
        }),
    ));
    let engines = built_in_engines();
    let options = SuggestOptions::new(&engines[0], 10);
    let mut cache = SuggestionSession::default();
    let source = Arc::new(());
    cache.suggest("qz", &index, &source, [], &options);
    let next = cache.suggest("qzx", &index, &source, [], &options);
    assert!(next.items.iter().any(|r| r.url() == Some(&urls[599])));
}

#[test]
fn tab_outside_leading_five_can_still_win_the_completed_site() {
    let index = SuggestionIndex::build(
        [PageRow {
            url: "https://site.example/",
            title: "Site",
            favicon: None,
            visits: 200,
            last_visit: 10,
        }],
        [],
    );
    let ids: Vec<_> = (0..7).map(|i| TabId::new(i.to_string())).collect();
    let urls: Vec<_> = (0..6)
        .map(|i| format!("https://site{i}.example/"))
        .chain(["https://site.example/deep".into()])
        .collect();
    let tabs: Vec<_> = ids
        .iter()
        .zip(&urls)
        .map(|(id, url)| OpenTabRow {
            id,
            url,
            title: if id == &ids[6] { "Deep" } else { "Site" },
            custom_title: None,
            favicon: None,
        })
        .collect();
    let engines = built_in_engines();
    let result = build_suggestions("site", &index, &tabs, &SuggestOptions::new(&engines[0], 10));
    assert_eq!(result.items[0].url(), Some(urls[6].as_str()));
}

#[test]
fn every_short_lru_trace_keeps_only_live_most_recent_queries() {
    for code in 0..4usize.pow(6) {
        let mut cache = session::Lru::<usize, u64, 2>::default();
        let mut expected = std::collections::VecDeque::new();
        let mut generation = 0;
        for step in 0..6 {
            let key = code / 4usize.pow(step) % 4;
            if key == 3 {
                generation += 1;
                cache.invalidate();
                expected.clear();
            } else {
                if let Some(at) = cache.entries.iter().position(|r| r.0 == key) {
                    assert_eq!(cache.promote(at), Some(&generation));
                } else {
                    cache.insert(key, generation);
                }
                expected.retain(|row| row != &(key, generation));
                expected.push_back((key, generation));
                if expected.len() > 2 {
                    expected.pop_front();
                }
            }
            assert_eq!(cache.promote(cache.entries.len()), None);
            assert_eq!(cache.promote(usize::MAX), None);
            assert_eq!(cache.generation, generation);
            assert_eq!(expected, cache.entries);
        }
    }
}
