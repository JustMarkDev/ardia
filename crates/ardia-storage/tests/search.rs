use ardia_storage::search::{frecency, match_expression};
use ardia_storage::{SearchIndex, Visit};

const DAY: i64 = 24 * 60 * 60 * 1000;
const NOW: i64 = 1_795_600_000_000;

#[test]
fn prefix_queries_rank_by_frecency() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut index = SearchIndex::open(&dir.path().join("search.db")).expect("open");
    let mut visits = Vec::new();
    for _ in 0..20 {
        visits.push(Visit {
            url: "https://github.com/ardia",
            title: "Ardia on GitHub",
            at_ms: NOW - 40 * DAY,
        });
    }
    for _ in 0..3 {
        visits.push(Visit {
            url: "https://gist.github.com/x",
            title: "A gist",
            at_ms: NOW,
        });
    }
    visits.push(Visit {
        url: "https://example.com/gizmo",
        title: "Gizmo reviews",
        at_ms: NOW,
    });
    visits.push(Visit {
        url: "https://news.example/",
        title: "Unrelated",
        at_ms: NOW,
    });
    index.record_visits(&visits).expect("record");
    assert_eq!(index.len().expect("len"), 4);
    let hits = index.query("gi", 10).expect("query");
    let urls: Vec<&str> = hits.iter().map(|h| h.url.as_str()).collect();
    assert_eq!(
        urls,
        [
            "https://github.com/ardia",
            "https://gist.github.com/x",
            "https://example.com/gizmo"
        ]
    );
    assert_eq!(hits[0].visits, 20);
    let hits = index.query("ardia git", 10).expect("multi-term");
    assert_eq!(hits.len(), 1);
    assert!(index.query("   ", 10).expect("blank").is_empty());
    assert!(
        index
            .query("\"*)(", 10)
            .expect("operators are escaped")
            .is_empty()
    );
}

#[test]
fn recency_can_outrank_raw_visit_counts() {
    assert!(frecency(10, NOW) > frecency(10, NOW - DAY));
    assert!(frecency(1, NOW) > frecency(1_000, NOW - 365 * DAY));
    assert!(frecency(2, NOW) > frecency(1, NOW));
}

#[test]
fn titles_follow_the_latest_visit_and_forget_removes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut index = SearchIndex::open(&dir.path().join("search.db")).expect("open");
    index
        .record_visits(&[Visit {
            url: "https://a.example/",
            title: "Old title",
            at_ms: NOW,
        }])
        .expect("record");
    index
        .record_visits(&[Visit {
            url: "https://a.example/",
            title: "Shiny new",
            at_ms: NOW + 1,
        }])
        .expect("record");
    assert!(index.query("old", 5).expect("old").is_empty());
    assert_eq!(index.query("shiny", 5).expect("new")[0].visits, 2);
    assert_eq!(
        index
            .set_open_tab("https://a.example/", Some("tab-1"))
            .expect("open tab"),
        1
    );
    assert_eq!(
        index.query("shi", 5).expect("tab")[0].open_tab.as_deref(),
        Some("tab-1")
    );
    assert_eq!(index.forget("https://a.example/").expect("forget"), 1);
    assert!(index.query("shiny", 5).expect("gone").is_empty());
}

#[test]
fn match_expressions_quote_every_term() {
    assert_eq!(
        match_expression("Git Hub").as_deref(),
        Some("\"git\"* \"hub\"*")
    );
    assert_eq!(match_expression("a\"b").as_deref(), Some("\"a\"* \"b\"*"));
    assert_eq!(match_expression("--"), None);
}

#[test]
fn an_older_visit_never_replaces_a_newer_title() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut index = SearchIndex::open(&dir.path().join("search.db")).expect("open");
    index
        .record_visits(&[
            Visit {
                url: "https://a.example/",
                title: "Current title",
                at_ms: NOW,
            },
            Visit {
                url: "https://a.example/",
                title: "Obsolete title",
                at_ms: NOW - DAY,
            },
        ])
        .expect("record");
    let hits = index.query("current", 5).expect("current");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].title, "Current title");
    assert_eq!(hits[0].visits, 2);
    assert_eq!(hits[0].last_visit_ms, NOW);
    assert!(index.query("obsolete", 5).expect("obsolete").is_empty());
}

#[test]
fn decomposed_accents_stay_inside_their_term() {
    assert_eq!(
        match_expression("re\u{301}sume\u{301} cafe\u{301}").as_deref(),
        Some("\"re\u{301}sume\u{301}\"* \"cafe\u{301}\"*")
    );
    let dir = tempfile::tempdir().expect("tempdir");
    let mut index = SearchIndex::open(&dir.path().join("search.db")).expect("open");
    index
        .record_visits(&[Visit {
            url: "https://jobs.example/cv",
            title: "Résumé tips",
            at_ms: NOW,
        }])
        .expect("record");
    for query in ["résumé", "re\u{301}sume\u{301}", "resume", "re\u{301}su"] {
        assert_eq!(index.query(query, 5).expect("query").len(), 1, "{query:?}");
    }
}
