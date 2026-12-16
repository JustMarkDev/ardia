use ardia_state::bookmarks::{BookmarkError, BookmarkNode, BookmarkTree};
use ardia_state::history::{History, HistoryEntry, MAX_ENTRIES, MAX_VISIT_TIMES};
use ardia_state::ids::{BookmarkId, IdGen, SplitId, TabId, WindowId};
use ardia_state::model::{Millis, Orientation};
use ardia_state::omnibox::engines::built_in_engines;
use ardia_state::omnibox::site_search::{ScopeKind, ScopeSources, find_scope};
use ardia_state::omnibox::suggest::{
    OpenTabRow, SuggestOptions, Suggestion, SuggestionIndex, build_suggestions, page_key,
};
use ardia_state::splits::{SplitSlot, SplitView};
use indexmap::IndexMap;
use std::collections::HashSet;
use std::hint::black_box;
use std::time::Instant;

const NOW: Millis = 1_795_656_501_578;
const DAY_MS: Millis = 86_400_000;

fn build_history(n: usize) -> History {
    let entries = (0..n).map(|i| {
        let last = NOW - ((i as i64 % 120) * DAY_MS) - (i as i64);
        let visits = ((i % 40) + 1) as u32;
        let visit_times = (0..10)
            .map(|k| last - (k as i64) * 3_600_000)
            .collect::<Vec<_>>();
        let host = if i % 7 == 0 {
            format!("host{}.github.com", i % 500)
        } else if i % 11 == 0 {
            format!("docs{}.rs", i % 500)
        } else {
            format!("site-{}.example.org", i % 50_000)
        };
        let title = if i % 5 == 0 {
            format!("Rust Serde Guide Page {i}")
        } else if i % 13 == 0 {
            format!("Ardia Browser Docs Entry {i}")
        } else {
            format!("Article Alpha Beta Gamma {i}")
        };
        HistoryEntry {
            url: format!("https://{host}/path/{i}/index.html"),
            title,
            favicon: None,
            visits,
            last_visit: last,
            visit_times,
        }
    });
    History::from_entries(entries)
}

fn build_bookmarks(n: usize) -> (BookmarkTree, BookmarkId) {
    let mut tree = BookmarkTree::new("bench", NOW);
    let ids = IdGen::with_launch("bench-bm");
    let bar = tree.bar();
    let other = tree.other();
    let big_folder = tree.add_folder(&ids, &other, None, "Archive", NOW).unwrap();
    let half = n / 2;
    for i in 0..half {
        tree.add_url(
            &ids,
            &big_folder,
            None,
            &format!("Archived Bookmark {i}"),
            &format!("https://bm-{i}.example.com/archive/{i}"),
            NOW - i as i64,
        )
        .unwrap();
    }
    for i in half..n {
        tree.add_url(
            &ids,
            &bar,
            None,
            &format!("Bookmark Bar Item {i}"),
            &format!("https://bm-{i}.example.com/item/{i}"),
            NOW - i as i64,
        )
        .unwrap();
    }
    (tree, big_folder)
}

fn reference_frecency(entry: &HistoryEntry, now: Millis) -> f64 {
    let weight = |at: Millis| match (now - at) / DAY_MS {
        0..=3 => 100.0,
        4..=13 => 70.0,
        14..=30 => 50.0,
        31..=89 => 30.0,
        _ => 10.0,
    };
    let samples: Vec<Millis> = if entry.visit_times.is_empty() {
        vec![entry.last_visit]
    } else {
        entry.visit_times.clone()
    };
    let mean = samples.iter().map(|&at| weight(at)).sum::<f64>() / samples.len() as f64;
    mean * f64::from(entry.visits.max(1))
}

fn reference_recent(history: &History, limit: usize) -> Vec<String> {
    let mut list: Vec<&HistoryEntry> = history.entries().collect();
    list.sort_by_key(|e| std::cmp::Reverse(e.last_visit));
    list.truncate(limit);
    list.into_iter().map(|e| e.url.clone()).collect()
}

fn reference_top_sites(history: &History, limit: usize, now: Millis) -> Vec<String> {
    let mut list: Vec<&HistoryEntry> = history.entries().collect();
    list.sort_by(|a, b| reference_frecency(b, now).total_cmp(&reference_frecency(a, now)));
    list.truncate(limit);
    list.into_iter().map(|e| e.url.clone()).collect()
}

fn reference_search(history: &History, text: &str, limit: usize) -> Vec<String> {
    let needle = text.trim().to_lowercase();
    if needle.is_empty() {
        return reference_recent(history, limit);
    }
    let mut found: Vec<&HistoryEntry> = history
        .entries()
        .filter(|e| {
            e.url.to_lowercase().contains(&needle) || e.title.to_lowercase().contains(&needle)
        })
        .collect();
    found.sort_by_key(|e| std::cmp::Reverse(e.last_visit));
    found.truncate(limit);
    found.into_iter().map(|e| e.url.clone()).collect()
}

fn linear_find_url<'a>(tree: &'a BookmarkTree, url: &str) -> Option<&'a BookmarkNode> {
    tree.nodes()
        .find(|n| matches!(n, BookmarkNode::Url { url: u, .. } if u == url))
}

#[test]
fn history_top_sites_recent_search_and_frecency_match_reference_with_ties_and_unicode() {
    let mut entries = Vec::new();
    for i in 0..600 {
        let bucket = (i % 15) as i64;
        let last = NOW - bucket * DAY_MS;
        let visit_times = if i % 4 == 0 {
            Vec::new()
        } else {
            vec![last, last - 5 * DAY_MS, last - 40 * DAY_MS]
        };
        let title = match i {
            5 => "İstanbul Guide".to_owned(),
            6 => "Kelvin Scale".to_owned(),
            7 => "Café Menu".to_owned(),
            _ if i % 3 == 0 => format!("GitHub Repo {i}"),
            _ => format!("Mixed Case Title {i}"),
        };
        entries.push(HistoryEntry {
            url: format!("https://example-{i}.org/Path/{i}"),
            title,
            favicon: None,
            visits: ((i % 7) + 1) as u32,
            last_visit: last,
            visit_times,
        });
    }
    let history = History::from_entries(entries);

    for entry in history.entries() {
        assert_eq!(
            entry.frecency(NOW).to_bits(),
            reference_frecency(entry, NOW).to_bits()
        );
    }

    for delta in [
        -5 * DAY_MS,
        -DAY_MS - 1,
        -DAY_MS,
        -DAY_MS + 1,
        -1,
        0,
        1,
        4 * DAY_MS - 1,
        4 * DAY_MS,
        14 * DAY_MS - 1,
        14 * DAY_MS,
        31 * DAY_MS - 1,
        31 * DAY_MS,
        90 * DAY_MS - 1,
        90 * DAY_MS,
        200 * DAY_MS,
    ] {
        let probe = HistoryEntry {
            url: "https://boundary.example/".into(),
            title: String::new(),
            favicon: None,
            visits: 3,
            last_visit: NOW - delta,
            visit_times: vec![NOW - delta],
        };
        assert_eq!(
            probe.frecency(NOW).to_bits(),
            reference_frecency(&probe, NOW).to_bits(),
            "frecency boundary delta={delta}"
        );
    }

    for limit in [0, 1, 5, 20, 256, 300, 1000] {
        let got_recent: Vec<String> = history
            .recent(limit)
            .into_iter()
            .map(|e| e.url.clone())
            .collect();
        assert_eq!(
            got_recent,
            reference_recent(&history, limit),
            "recent limit={limit}"
        );

        let got_top: Vec<String> = history
            .top_sites(limit, NOW)
            .into_iter()
            .map(|e| e.url.clone())
            .collect();
        assert_eq!(
            got_top,
            reference_top_sites(&history, limit, NOW),
            "top_sites limit={limit}"
        );

        for query in [
            "", "  ", "GITHUB", "path/1", "i", "k", "café", "CAFÉ", "istanbul", "zzzz",
        ] {
            let got_search: Vec<String> = history
                .search(query, limit)
                .into_iter()
                .map(|e| e.url.clone())
                .collect();
            assert_eq!(
                got_search,
                reference_search(&history, query, limit),
                "search query={query:?} limit={limit}"
            );
        }
    }
}

#[test]
fn history_trim_evicts_exact_oldest_entries_for_single_and_bulk_overflow() {
    let bulk_total = MAX_ENTRIES + 35;
    let bulk_entries: Vec<HistoryEntry> = (0..bulk_total)
        .map(|i| {
            let visit = NOW - ((i as i64 * 17) % 50_000);
            HistoryEntry {
                url: format!("https://bulk-{i}.example.com/"),
                title: String::new(),
                favicon: None,
                visits: 1,
                last_visit: visit,
                visit_times: Vec::new(),
            }
        })
        .collect();
    let mut expected_order: Vec<(Millis, usize, String)> = bulk_entries
        .iter()
        .enumerate()
        .map(|(i, e)| (e.last_visit, i, e.url.clone()))
        .collect();
    expected_order.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    expected_order.truncate(MAX_ENTRIES);
    let expected_urls: HashSet<String> = expected_order.into_iter().map(|(_, _, u)| u).collect();

    let mut history = History::from_entries(bulk_entries);
    assert_eq!(history.len(), MAX_ENTRIES);
    let actual_urls: HashSet<String> = history.entries().map(|e| e.url.clone()).collect();
    assert_eq!(actual_urls, expected_urls);

    let min_before = history.entries().map(|e| e.last_visit).min().unwrap();
    let expected_victim = history
        .entries()
        .enumerate()
        .min_by(|(ia, a), (ib, b)| a.last_visit.cmp(&b.last_visit).then_with(|| ib.cmp(ia)))
        .map(|(_, e)| e.url.clone())
        .unwrap();
    history.record_visit(
        "https://newest-single.example.com/",
        "Newest",
        None,
        NOW + 1,
    );
    assert_eq!(history.len(), MAX_ENTRIES);
    assert!(history.get("https://newest-single.example.com/").is_some());
    assert!(history.get(&expected_victim).is_none());
    assert!(history.entries().all(|e| e.last_visit >= min_before));
}

#[derive(Clone)]
struct ReferenceHistory {
    entries: IndexMap<String, HistoryEntry>,
}

impl ReferenceHistory {
    fn from_entries(entries: impl IntoIterator<Item = HistoryEntry>) -> Self {
        let mut history = Self {
            entries: IndexMap::new(),
        };
        for entry in entries {
            history.entries.insert(page_key(&entry.url), entry);
        }
        history.trim();
        history
    }

    fn record_visit(&mut self, url: &str, title: &str, favicon: Option<&str>, at: Millis) {
        let key = page_key(url);
        let entry = self.entries.entry(key).or_insert_with(|| HistoryEntry {
            url: url.to_owned(),
            title: String::new(),
            favicon: None,
            visits: 0,
            last_visit: at,
            visit_times: Vec::new(),
        });
        entry.url = url.to_owned();
        if !title.is_empty() {
            entry.title = title.to_owned();
        }
        if favicon.is_some() {
            entry.favicon = favicon.map(str::to_owned);
        }
        entry.visits = entry.visits.saturating_add(1);
        entry.last_visit = entry.last_visit.max(at);
        entry.visit_times.push(at);
        let over = entry.visit_times.len().saturating_sub(MAX_VISIT_TIMES);
        entry.visit_times.drain(..over);
        self.trim();
    }

    fn trim(&mut self) {
        if self.entries.len() <= MAX_ENTRIES {
            return;
        }
        self.entries
            .sort_by(|_, a, _, b| b.last_visit.cmp(&a.last_visit));
        self.entries.truncate(MAX_ENTRIES);
    }

    fn urls(&self) -> HashSet<String> {
        self.entries.values().map(|e| e.url.clone()).collect()
    }

    fn recent(&self, limit: usize) -> Vec<String> {
        let mut list: Vec<&HistoryEntry> = self.entries.values().collect();
        list.sort_by_key(|e| std::cmp::Reverse(e.last_visit));
        list.truncate(limit);
        list.into_iter().map(|e| e.url.clone()).collect()
    }

    fn top_sites(&self, limit: usize, now: Millis) -> Vec<String> {
        let mut list: Vec<&HistoryEntry> = self.entries.values().collect();
        list.sort_by(|a, b| reference_frecency(b, now).total_cmp(&reference_frecency(a, now)));
        list.truncate(limit);
        list.into_iter().map(|e| e.url.clone()).collect()
    }
}

#[test]
fn history_transitions_match_ordered_map_and_preserve_prior_snapshots() {
    const PAGES: [&str; 4] = [
        "https://a.test/",
        "https://a.test#section",
        "https://a.test/#/route",
        "https://a.test/#!/route",
    ];
    fn check(history: &History, model: &ReferenceHistory) {
        assert_eq!(history.len(), model.entries.len());
        assert!(history.entries().eq(model.entries.values()));
        for url in PAGES {
            assert_eq!(history.get(url), model.entries.get(&page_key(url)));
        }
    }
    fn explore(history: &History, model: &ReferenceHistory, depth: i64) {
        check(history, model);
        if depth == 0 {
            return;
        }
        for action in 0..8 {
            let mut next = history.clone();
            let mut expected = model.clone();
            match action {
                0..4 => {
                    let url = PAGES[action];
                    next.record_visit(url, "visit", Some("icon"), depth);
                    expected.record_visit(url, "visit", Some("icon"), depth);
                }
                4 | 5 => {
                    let url = PAGES[action - 3];
                    let removed = expected.entries.shift_remove(&page_key(url));
                    assert_eq!(next.remove(url), removed.is_some());
                }
                6 => {
                    let changed = expected
                        .entries
                        .get_mut(&page_key(PAGES[0]))
                        .is_some_and(|e| {
                            let changed = e.title != "edited";
                            e.title = "edited".into();
                            changed
                        });
                    assert_eq!(next.set_title(PAGES[1], "edited"), changed);
                }
                _ => {
                    let before = expected.entries.len();
                    expected
                        .entries
                        .retain(|_, e| !(2..5).contains(&e.last_visit));
                    assert_eq!(next.remove_between(2, 5), before - expected.entries.len());
                }
            }
            explore(&next, &expected, depth - 1);
            check(history, model);
        }
    }
    explore(&History::default(), &ReferenceHistory::from_entries([]), 5);
}

#[test]
fn history_compaction_keeps_order_lookups_and_untouched_blocks() {
    let original = build_history(384);
    let mut rows: Vec<_> = original.entries().cloned().collect();
    for (at, row) in rows.iter_mut().enumerate() {
        row.last_visit = at as Millis;
    }
    let before = History::from_entries(rows.clone());
    let mut after = before.clone();
    let last = &rows[383];
    assert!(!after.set_title(&last.url, &last.title));
    assert_eq!(after.remove_between(0, 192), 192);
    assert!(std::ptr::eq(
        before.get(&last.url).unwrap(),
        after.get(&last.url).unwrap()
    ));
    assert!(after.entries().eq(rows[192..].iter()));
    for row in &rows[192..] {
        assert_eq!(after.get(&row.url), Some(row));
    }
    assert!(before.entries().eq(rows.iter()));
    for row in rows.iter().skip(192).step_by(2) {
        assert!(after.remove(&row.url));
    }
    let survivors = rows[193..].iter().step_by(2);
    assert!(after.entries().eq(survivors.clone()));
    assert_eq!(after, History::from_entries(survivors.rev().cloned()));
}

#[test]
fn bench_history_store_snapshots() {
    if std::env::var_os("ARDIA_RUNTIME_BENCH").is_none() {
        return;
    }
    use ardia_state::{Action, BrowserState, BrowserStore, ProfileId};
    use std::sync::Arc;
    for (count, rounds) in [(5000, 20), (MAX_ENTRIES, 6)] {
        let mut state = BrowserState::default();
        let profile = ProfileId::default_profile();
        let key = state.engine_profile(&profile);
        let history = build_history(count);
        let urls: Vec<_> = history
            .entries()
            .step_by(211)
            .take(rounds)
            .map(|e| e.url.clone())
            .collect();
        Arc::make_mut(&mut state.history).insert(key, Arc::new(history));
        let store = BrowserStore::in_memory(state, IdGen::with_launch("bench"));
        let mut snapshots = Vec::with_capacity(urls.len());
        let start = Instant::now();
        for url in &urls {
            snapshots.push(store.snapshot());
            store
                .dispatch_at(
                    Action::RecordVisit {
                        profile: profile.clone(),
                        url: url.clone(),
                        title: "Updated".into(),
                        favicon: None,
                    },
                    NOW + 1,
                )
                .unwrap();
        }
        let elapsed = start.elapsed();
        assert_eq!(snapshots.len(), rounds);
        let current = store.snapshot();
        for (url, prior) in urls.iter().zip(snapshots) {
            let original = prior.history_of(&profile).unwrap().get(url).unwrap();
            let changed = current.history_of(&profile).unwrap().get(url).unwrap();
            assert_eq!(changed.visits, original.visits + 1);
        }
        println!(
            "PERF history={count} visits={rounds} elapsed_us={}",
            elapsed.as_micros()
        );
    }
}

#[test]
fn history_trim_consecutive_overflows_preserve_tie_order_and_top_sites() {
    let t_old = NOW - 15 * DAY_MS;
    let t_tie = NOW - 5 * DAY_MS;
    let t_mid = NOW - 4 * DAY_MS;
    let t_new = NOW;

    let mut initial = Vec::with_capacity(MAX_ENTRIES);
    initial.push(HistoryEntry {
        url: "https://o.example/".into(),
        title: "O".into(),
        favicon: None,
        visits: 1,
        last_visit: t_old,
        visit_times: vec![t_old],
    });
    initial.push(HistoryEntry {
        url: "https://a.example/".into(),
        title: "A".into(),
        favicon: None,
        visits: 2,
        last_visit: t_tie,
        visit_times: vec![t_tie, t_tie],
    });
    for i in 0..(MAX_ENTRIES - 2) {
        initial.push(HistoryEntry {
            url: format!("https://mid-{i}.example/"),
            title: format!("Mid {i}"),
            favicon: None,
            visits: 1,
            last_visit: t_mid,
            visit_times: vec![t_mid],
        });
    }

    let mut history = History::from_entries(initial.clone());
    let mut reference = ReferenceHistory::from_entries(initial);

    history.record_visit("https://b.example/", "B", None, t_tie);
    reference.record_visit("https://b.example/", "B", None, t_tie);
    history.record_visit("https://b.example/", "B", None, t_tie);
    reference.record_visit("https://b.example/", "B", None, t_tie);

    assert_eq!(history.len(), MAX_ENTRIES);
    assert!(history.get("https://o.example/").is_none());
    assert!(history.get("https://a.example/").is_some());
    assert!(history.get("https://b.example/").is_some());
    let urls_after_b: HashSet<String> = history.entries().map(|e| e.url.clone()).collect();
    assert_eq!(urls_after_b, reference.urls());
    let top_after_b: Vec<String> = history
        .top_sites(2, NOW)
        .into_iter()
        .map(|e| e.url.clone())
        .collect();
    assert_eq!(top_after_b, reference.top_sites(2, NOW));
    assert_eq!(
        top_after_b,
        vec![
            "https://a.example/".to_owned(),
            "https://b.example/".to_owned()
        ]
    );
    let recent_after_b: Vec<String> = history
        .recent(10)
        .into_iter()
        .map(|e| e.url.clone())
        .collect();
    assert_eq!(recent_after_b, reference.recent(10));

    history.record_visit("https://c.example/", "C", None, t_new);
    reference.record_visit("https://c.example/", "C", None, t_new);

    assert_eq!(history.len(), MAX_ENTRIES);
    assert!(history.get("https://a.example/").is_some());
    assert!(history.get("https://b.example/").is_none());
    assert!(history.get("https://c.example/").is_some());
    let urls_after_c: HashSet<String> = history.entries().map(|e| e.url.clone()).collect();
    assert_eq!(urls_after_c, reference.urls());
    let top_after_c: Vec<String> = history
        .top_sites(4, NOW)
        .into_iter()
        .map(|e| e.url.clone())
        .collect();
    assert_eq!(top_after_c, reference.top_sites(4, NOW));
    assert_eq!(
        top_after_c,
        vec![
            "https://a.example/".to_owned(),
            "https://c.example/".to_owned(),
            "https://mid-0.example/".to_owned(),
            "https://mid-1.example/".to_owned(),
        ]
    );
    let recent_after_c: Vec<String> = history
        .recent(10)
        .into_iter()
        .map(|e| e.url.clone())
        .collect();
    assert_eq!(recent_after_c, reference.recent(10));

    for (url, at) in [
        ("https://d1.example/", t_tie - 1),
        ("https://d2.example/", t_mid),
        ("https://d3.example/", t_mid),
        ("https://d4.example/", t_new + 1),
        ("https://d5.example/", t_new + 2),
    ] {
        history.record_visit(url, "D", None, at);
        reference.record_visit(url, "D", None, at);
        let actual_urls: HashSet<String> = history.entries().map(|e| e.url.clone()).collect();
        assert_eq!(actual_urls, reference.urls(), "after inserting {url}");
        let actual_recent: Vec<String> = history
            .recent(10)
            .into_iter()
            .map(|e| e.url.clone())
            .collect();
        assert_eq!(actual_recent, reference.recent(10), "recent after {url}");
    }
}

#[test]
fn bookmarks_find_url_cache_and_subtree_removals_preserve_exact_semantics() {
    let mut tree = BookmarkTree::new("default", NOW);
    let ids = IdGen::with_launch("bm-correctness");
    let bar = tree.bar();
    let other = tree.other();
    let f1 = tree.add_folder(&ids, &bar, None, "F1", NOW).unwrap();
    let f2 = tree.add_folder(&ids, &f1, None, "F2", NOW).unwrap();
    let dup1 = tree
        .add_url(&ids, &bar, None, "First", "https://dup.example/", NOW)
        .unwrap();
    let dup2 = tree
        .add_url(&ids, &f1, None, "Second", "https://dup.example/", NOW)
        .unwrap();
    let leaf_a = tree
        .add_url(&ids, &f2, None, "Leaf A", "https://leaf-a.example/", NOW)
        .unwrap();
    let leaf_b = tree
        .add_url(&ids, &other, None, "Leaf B", "https://leaf-b.example/", NOW)
        .unwrap();

    let debug_before = format!("{tree:?}");
    assert_eq!(
        tree.find_url("https://dup.example/").map(BookmarkNode::id),
        Some(&dup1)
    );
    assert_eq!(format!("{tree:?}"), debug_before);
    assert_eq!(
        tree.find_url("https://dup.example/"),
        linear_find_url(&tree, "https://dup.example/")
    );
    assert_eq!(
        tree.find_url("https://leaf-a.example/")
            .map(BookmarkNode::id),
        Some(&leaf_a)
    );
    assert_eq!(tree.find_url("https://missing.example/"), None);

    let snapshot = tree.clone();
    let cleaned = tree.without_pending_engine(|id| id == &dup1);
    assert_eq!(tree, cleaned);
    assert_eq!(
        snapshot
            .find_url("https://dup.example/")
            .map(BookmarkNode::id),
        Some(&dup1)
    );

    tree.set_url(dup1.as_str(), "https://renamed.example/")
        .unwrap();
    assert_eq!(
        tree.find_url("https://dup.example/").map(BookmarkNode::id),
        Some(&dup2)
    );
    assert_eq!(
        tree.find_url("https://renamed.example/")
            .map(BookmarkNode::id),
        Some(&dup1)
    );
    assert_eq!(
        snapshot
            .find_url("https://dup.example/")
            .map(BookmarkNode::id),
        Some(&dup1)
    );
    assert_eq!(snapshot.find_url("https://renamed.example/"), None);

    let removed_snap = tree.removal_of(std::slice::from_ref(&f1));
    assert_eq!(tree.remove(f1.as_str()), Ok(4));
    assert_eq!(tree.find_url("https://dup.example/"), None);
    assert_eq!(tree.find_url("https://leaf-a.example/"), None);
    assert_eq!(
        tree.find_url("https://leaf-b.example/")
            .map(BookmarkNode::id),
        Some(&leaf_b)
    );
    assert!(!tree.is_pending_engine(f1.as_str()));
    assert!(!tree.is_pending_engine(f2.as_str()));
    assert!(!tree.is_pending_engine(dup2.as_str()));
    assert!(!tree.is_pending_engine(leaf_a.as_str()));
    assert_eq!(tree.remove(bar.as_str()), Err(BookmarkError::Root));
    assert_eq!(tree.remove("nonexistent"), Err(BookmarkError::Missing));

    assert_eq!(tree.restore_removed(&removed_snap), 4);
    assert_eq!(
        tree.find_url("https://dup.example/").map(BookmarkNode::id),
        Some(&dup2)
    );
    assert_eq!(
        tree.find_url("https://leaf-a.example/")
            .map(BookmarkNode::id),
        Some(&leaf_a)
    );

    let count = tree.remove_many(&[f1, leaf_a, leaf_b, dup1]);
    assert_eq!(count, 6);
    assert_eq!(tree.find_url("https://dup.example/"), None);
    assert_eq!(tree.find_url("https://leaf-a.example/"), None);
    assert_eq!(tree.find_url("https://leaf-b.example/"), None);
    assert_eq!(tree.find_url("https://renamed.example/"), None);
    assert!(tree.is_empty());
}

#[test]
fn splits_holds_pane_count_and_tab_ids_cover_pane_and_stack() {
    let a = TabId::new("a");
    let b = TabId::new("b");
    let c = TabId::new("c");
    let pane = SplitSlot::Pane {
        size: 0.5,
        tab_id: a.clone(),
    };
    let stack = SplitSlot::Stack {
        size: 0.5,
        stack: [b.clone(), c.clone()],
        stack_sizes: [0.5, 0.5],
    };
    assert!(pane.holds("a"));
    assert!(!pane.holds("b"));
    assert!(stack.holds("b"));
    assert!(stack.holds("c"));
    assert!(!stack.holds("a"));
    let view = SplitView::new(
        SplitId::new("s1"),
        WindowId::new("w1"),
        Orientation::Horizontal,
        vec![pane, stack],
    );
    assert_eq!(view.pane_count(), 3);
    assert_eq!(view.tab_ids(), vec![a, b, c]);
    assert!(view.contains("a"));
    assert!(view.contains("b"));
    assert!(view.contains("c"));
    assert!(!view.contains("d"));
    assert!(!view.is_stacked("a"));
    assert!(view.is_stacked("b"));
    assert!(view.is_stacked("c"));
}

#[test]
fn omnibox_suggest_and_site_search_sorted_and_unsorted_match_expectations() {
    let history = build_history(1_000);
    let (bm_tree, _) = build_bookmarks(200);
    let index = SuggestionIndex::build(history.rows(), bm_tree.rows());
    let engines = built_in_engines();
    let tab_id = TabId::new("tab-open");
    let tabs = [OpenTabRow {
        id: &tab_id,
        url: "https://host0.github.com/path/0/index.html",
        title: "Rust Serde Guide Page 0",
        custom_title: None,
        favicon: None,
    }];

    for limit in [8, 300] {
        let mut opts = SuggestOptions::new(&engines[0], NOW);
        opts.limit = limit;
        let single = build_suggestions("a", &index, &tabs, &opts);
        assert!(!single.items.is_empty());
        assert!(single.items.len() <= limit);

        let multi = build_suggestions("rust serde", &index, &tabs, &opts);
        assert!(multi.items.iter().any(|item| matches!(
            item,
            Suggestion::Page { title, .. } if title.contains("Rust Serde")
        )));
        assert!(multi.items.len() <= limit);
    }

    let unsorted_hosts = vec![
        "zebra.example.org".to_owned(),
        "alpha.example.org".to_owned(),
        "middle.example.org".to_owned(),
    ];
    let mut sorted_hosts = unsorted_hosts.clone();
    sorted_hosts.sort_unstable();
    let unsorted_src = ScopeSources {
        engines: &engines,
        custom_sites: &[],
        hosts: &unsorted_hosts,
        providers: &[],
        hosts_sorted: false,
    };
    let sorted_src = ScopeSources {
        engines: &engines,
        custom_sites: &[],
        hosts: &sorted_hosts,
        providers: &[],
        hosts_sorted: true,
    };
    for query in [
        "alpha.example.org",
        "zebra.example.org",
        "middle.example.org",
        "missing.example.org",
        "sub.github.com",
        "notgithub.com",
        "youtube",
        "maps",
        "nodot",
    ] {
        assert_eq!(
            find_scope(query, &sorted_src),
            find_scope(query, &unsorted_src),
            "find_scope mismatch for {query}"
        );
    }
    assert_eq!(
        find_scope("alpha.example.org", &sorted_src).map(|s| s.kind),
        Some(ScopeKind::History)
    );
    assert_eq!(
        find_scope("sub.github.com", &sorted_src).map(|s| s.kind),
        Some(ScopeKind::Site)
    );
    assert_eq!(find_scope("notgithub.com", &sorted_src), None);
}

fn median_us(runs: usize, mut f: impl FnMut()) -> f64 {
    let mut samples = Vec::with_capacity(runs);
    for _ in 0..runs {
        let start = Instant::now();
        f();
        samples.push(start.elapsed().as_secs_f64() * 1_000_000.0);
    }
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

#[test]
fn bench_hot_paths() {
    let history_n = if cfg!(debug_assertions) {
        2_000
    } else {
        MAX_ENTRIES
    };
    let bm_n = if cfg!(debug_assertions) { 400 } else { 10_000 };
    let history = build_history(history_n);
    assert_eq!(history.len(), history_n);

    let top_sites_us = median_us(5, || {
        let res = history.top_sites(12, NOW);
        black_box(res.len());
    });
    eprintln!("BENCH history_top_sites_{history_n}: {top_sites_us:.1} us");

    let recent_us = median_us(5, || {
        let res = history.recent(20);
        black_box(res.len());
    });
    eprintln!("BENCH history_recent_{history_n}: {recent_us:.1} us");

    let search_common_us = median_us(5, || {
        let res = history.search("github", 20);
        black_box(res.len());
    });
    eprintln!("BENCH history_search_{history_n}_common: {search_common_us:.1} us");

    let search_miss_us = median_us(5, || {
        let res = history.search("zzzz-nonexistent-query", 20);
        black_box(res.len());
    });
    eprintln!("BENCH history_search_{history_n}_miss: {search_miss_us:.1} us");

    if history_n == MAX_ENTRIES {
        let mut trim_samples = Vec::with_capacity(5);
        for run in 0..5u64 {
            let mut h = history.clone();
            let start = Instant::now();
            h.record_visit(
                &format!("https://brand-new-{run}.example.com/"),
                "New Page",
                None,
                NOW + 10_000 + run as i64,
            );
            trim_samples.push(start.elapsed().as_secs_f64() * 1_000_000.0);
            black_box(h.len());
        }
        trim_samples.sort_by(f64::total_cmp);
        eprintln!(
            "BENCH history_trim_unsorted_100k_plus_1: {:.1} us",
            trim_samples[2]
        );
    }

    let (bm_tree, _) = build_bookmarks(bm_n);
    let _ = bm_tree.find_url("https://bm-0.example.com/archive/0");
    let find_url_us = median_us(5, || {
        let mut hits = 0usize;
        for i in 0..1_000 {
            let idx = (bm_n / 2) + (i % (bm_n / 2));
            let url = if i % 2 == 0 {
                format!("https://bm-{idx}.example.com/item/{idx}")
            } else {
                format!("https://missing-{i}.example.com/")
            };
            if bm_tree.find_url(&url).is_some() {
                hits += 1;
            }
        }
        black_box(hits);
    });
    eprintln!("BENCH bookmarks_find_url_1000x_in_{bm_n}: {find_url_us:.1} us");

    let mut rm_samples = Vec::with_capacity(5);
    for _ in 0..5 {
        let (mut t, folder) = build_bookmarks(bm_n);
        let start = Instant::now();
        let removed = t.remove(folder.as_str()).unwrap();
        rm_samples.push(start.elapsed().as_secs_f64() * 1_000_000.0);
        black_box(removed);
    }
    rm_samples.sort_by(f64::total_cmp);
    eprintln!(
        "BENCH bookmarks_remove_half_of_{bm_n}: {:.1} us",
        rm_samples[2]
    );

    let tab_ids: Vec<TabId> = (0..400).map(|i| TabId::new(format!("tab-{i}"))).collect();
    let splits: Vec<SplitView> = (0..100)
        .map(|i| {
            SplitView::new(
                SplitId::new(format!("split-{i}")),
                WindowId::new("w1"),
                Orientation::Horizontal,
                vec![
                    SplitSlot::Pane {
                        size: 0.5,
                        tab_id: tab_ids[i * 3].clone(),
                    },
                    SplitSlot::Stack {
                        size: 0.5,
                        stack: [tab_ids[i * 3 + 1].clone(), tab_ids[i * 3 + 2].clone()],
                        stack_sizes: [0.5, 0.5],
                    },
                ],
            )
        })
        .collect();
    let splits_holds_us = median_us(5, || {
        let mut found = 0usize;
        for _ in 0..20 {
            for tab in &tab_ids {
                if splits.iter().any(|s| s.contains(tab.as_str())) {
                    found += 1;
                }
            }
        }
        black_box(found);
    });
    eprintln!("BENCH splits_holds_800k_checks: {splits_holds_us:.1} us");

    let index = SuggestionIndex::build(history.rows(), bm_tree.rows());
    let engines = built_in_engines();
    let tab_urls: Vec<String> = (0..400)
        .map(|i| format!("https://tab-{i}.example.com/work/{i}"))
        .collect();
    let tab_titles: Vec<String> = (0..400).map(|i| format!("Open Tab Title {i}")).collect();
    let open_tabs: Vec<OpenTabRow<'_>> = (0..400)
        .map(|i| OpenTabRow {
            id: &tab_ids[i],
            url: &tab_urls[i],
            title: &tab_titles[i],
            custom_title: None,
            favicon: None,
        })
        .collect();
    let opts = SuggestOptions::new(&engines[0], NOW);

    let suggest_multi_us = median_us(5, || {
        let res = build_suggestions("alpha gamma", &index, &open_tabs, &opts);
        black_box(res.items.len());
    });
    eprintln!(
        "BENCH omnibox_suggest_multi_word_{}: {suggest_multi_us:.1} us",
        index.len()
    );

    let suggest_single_us = median_us(5, || {
        let res = build_suggestions("a", &index, &open_tabs, &opts);
        black_box(res.items.len());
    });
    eprintln!(
        "BENCH omnibox_suggest_single_char_{}: {suggest_single_us:.1} us",
        index.len()
    );

    let mut hosts: Vec<String> = index.hosts().map(str::to_owned).collect();
    hosts.sort_unstable();
    hosts.dedup();
    let sources = ScopeSources {
        engines: &engines,
        custom_sites: &[],
        hosts: &hosts,
        providers: &[],
        hosts_sorted: true,
    };
    let find_scope_us = median_us(5, || {
        let mut hits = 0usize;
        for i in 0..1_000 {
            let query = if i % 2 == 0 {
                format!("site-{}.example.org", 40_000 + (i % 10_000))
            } else {
                format!("unknown-{i}.example.net")
            };
            if find_scope(&query, &sources).is_some() {
                hits += 1;
            }
        }
        black_box(hits);
    });
    eprintln!(
        "BENCH omnibox_find_scope_1000x_{}_hosts: {find_scope_us:.1} us",
        hosts.len()
    );
}
