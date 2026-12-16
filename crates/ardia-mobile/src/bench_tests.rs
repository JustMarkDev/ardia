use std::path::Path;
use std::time::{Duration, Instant};

use ardia_mobile_store::history::{Transition, VisitInput};

use super::*;
use crate::tests::config;

const VISITS: i64 = 20_000;
const PAGES: i64 = 6_000;
const ROUNDS: usize = 40;

fn seed_visits(dir: &Path) {
    let conn = rusqlite::Connection::open(dir.join("Core").join(ardia_mobile_store::DATABASE_FILE))
        .unwrap();
    let tx = conn.unchecked_transaction().unwrap();
    {
        let mut insert = tx
            .prepare(
                "INSERT INTO visits (url, title, visited_ms, space_id, transition) \
                 VALUES (?1, ?2, ?3, NULL, 'link')",
            )
            .unwrap();
        for n in 0..VISITS {
            let page = (n * 7919) % PAGES;
            let url = format!("https://site{}.example/articles/{page}", page % 300);
            let title = format!("Article {page} about topic {}", page % 97);
            insert
                .execute(rusqlite::params![url, title, 1_000_000 + n * 1000])
                .unwrap();
        }
    }
    tx.commit().unwrap();
}

fn options(now_ms: i64) -> SuggestOptions {
    SuggestOptions {
        limit: 8,
        now_ms,
        current_tab_id: None,
        current_url: None,
        prevent_inline: false,
        remote: RemoteSuggestions {
            queries: Vec::new(),
            sites: Vec::new(),
        },
    }
}

fn median(mut samples: Vec<Duration>) -> Duration {
    samples.sort_unstable();
    samples[samples.len() / 2]
}

fn max(samples: &[Duration]) -> Duration {
    samples.iter().copied().max().unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "@shivamhwp until 2027-02-28: opt-in timing benchmark #8706, cargo test --release -p ardia-mobile bench -- --ignored --nocapture"]
async fn bench_first_keystroke_after_a_page_load() {
    let dir = tempfile::tempdir().unwrap();
    Core::open(config(dir.path(), None))
        .await
        .unwrap()
        .close()
        .await
        .unwrap();
    seed_visits(dir.path());
    let core = Core::open(config(dir.path(), None)).await.unwrap();
    let omnibox = core.omnibox();
    let history = core.history();
    let mut now = 1_000_000 + VISITS * 1000;
    omnibox
        .suggest("s".into(), options(now), None)
        .await
        .unwrap();

    let mut immediate = Vec::new();
    let mut settled = Vec::new();
    let mut later = Vec::new();
    let mut summary_5000 = Vec::new();
    let mut summary_400 = Vec::new();
    let visit = |round: usize, side: &str, now: i64| VisitInput {
        url: format!("https://fresh{round}.example/{side}"),
        title: format!("Fresh page {round} {side}"),
        transition: Transition::Link,
        space_id: None,
        visited_ms: now,
        is_private: false,
    };
    for round in 0..ROUNDS {
        now += 1000;
        history
            .record_visit(visit(round, "now", now))
            .await
            .unwrap();
        let started = Instant::now();
        omnibox
            .suggest("a".into(), options(now), None)
            .await
            .unwrap();
        immediate.push(started.elapsed());
        now += 1000;
        history
            .record_visit(visit(round, "settled", now))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(30)).await;
        let started = Instant::now();
        omnibox
            .suggest("a".into(), options(now), None)
            .await
            .unwrap();
        settled.push(started.elapsed());
        let started = Instant::now();
        omnibox
            .suggest("ar".into(), options(now), None)
            .await
            .unwrap();
        later.push(started.elapsed());
        let started = Instant::now();
        history.summary(5000, None).await.unwrap();
        summary_5000.push(started.elapsed());
        let started = Instant::now();
        history.summary(400, None).await.unwrap();
        summary_400.push(started.elapsed());
    }
    for (name, samples) in [
        ("first keystroke right after a visit", immediate),
        ("first keystroke 30 ms after a visit", settled),
        ("next keystroke", later),
        ("history summary 5000", summary_5000),
        ("history summary 400", summary_400),
    ] {
        println!(
            "{name}: median {:?} max {:?}",
            median(samples.clone()),
            max(&samples)
        );
    }
    core.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hot_paths_emit_typed_deltas_and_never_block_on_index_builds() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::open(config(dir.path(), None)).await.unwrap();
    let tabs = core.tabs();
    let opened = tabs
        .apply(
            ardia_mobile_store::TabAction::Open {
                request: ardia_mobile_store::OpenRequest::new(
                    "https://hotpath.example/",
                    ardia_mobile_store::TabOrigin::Typed,
                ),
            },
            1000,
        )
        .unwrap();
    let tab = opened.opened.unwrap();
    assert_eq!(opened.upserted.len(), 1);
    assert_eq!(opened.upserted[0].id, tab.id);
    assert_eq!(opened.removed_ids, Vec::<String>::new());
    assert!(!opened.clear_archived);
    assert_eq!(opened.archived_count, 0);
    assert!(!opened.can_reopen);

    let closed = tabs
        .apply(
            ardia_mobile_store::TabAction::Close { id: tab.id.clone() },
            2000,
        )
        .unwrap();
    assert_eq!(closed.archived_count, 1);
    assert!(closed.can_reopen);
    let reopened = tabs
        .apply(ardia_mobile_store::TabAction::ReopenLastClosed, 3000)
        .unwrap();
    assert_eq!(reopened.archived_count, 0);
    assert_eq!(reopened.reopened_ids, vec![tab.id.clone()]);
    let cleared = tabs
        .apply(ardia_mobile_store::TabAction::ClearArchive, 4000)
        .unwrap();
    assert!(cleared.clear_archived);

    let omnibox = core.omnibox();
    omnibox
        .suggest("hot".into(), options(5000), None)
        .await
        .unwrap();
    let (locked_tx, locked_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let holder_box = std::sync::Arc::clone(&omnibox);
    let holder = std::thread::spawn(move || {
        let guard = holder_box.inner.omnibox.lock_build();
        locked_tx.send(()).unwrap();
        release_rx.recv().unwrap();
        drop(guard);
    });
    locked_rx.recv().unwrap();
    let result = tokio::time::timeout(
        Duration::from_secs(2),
        omnibox.suggest("hot".into(), options(5001), None),
    )
    .await
    .unwrap()
    .unwrap();
    release_tx.send(()).unwrap();
    holder.join().unwrap();
    assert!(result.items.iter().any(|item| matches!(
        item,
        Suggestion::Page { url, .. } if url == "https://hotpath.example/"
    )));

    let committed = tabs
        .commit_navigation(ardia_mobile_store::navigation::NavigationCommit {
            tab_id: tab.id,
            navigation_id: 1,
            url: "https://hotpath.example/next".into(),
            title: "Next".into(),
            favicon_url: None,
            transition: Transition::Link,
            can_go_back: true,
            can_go_forward: false,
            committed_ms: 6000,
        })
        .await
        .unwrap();
    assert!(committed.tab_changed);
    assert!(committed.visit_id.is_some());
    core.close().await.unwrap();

    let again = Core::open(config(dir.path(), None)).await.unwrap();
    let visits = again
        .history()
        .page(None, String::new(), 10, None)
        .await
        .unwrap();
    assert_eq!(visits.len(), 1);
    assert_eq!(visits[0].url, "https://hotpath.example/next");
    again.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn suggest_warm_returns_none_when_cold_matches_suggest_when_warm_and_none_after_close() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::open(config(dir.path(), None)).await.unwrap();
    core.tabs()
        .apply(
            ardia_mobile_store::TabAction::Open {
                request: ardia_mobile_store::OpenRequest::new(
                    "https://warmpath.example/",
                    ardia_mobile_store::TabOrigin::Typed,
                ),
            },
            1000,
        )
        .unwrap();
    core.history()
        .record_visit(VisitInput {
            url: "https://warmpath.example/docs".into(),
            title: "Warm Docs".into(),
            transition: Transition::Typed,
            space_id: None,
            visited_ms: 1500,
            is_private: false,
        })
        .await
        .unwrap();
    let omnibox = core.omnibox();
    let guard = omnibox.inner.omnibox.lock_build();
    core.trim_memory();
    assert_eq!(omnibox.suggest_warm("warm".into(), options(2000)), None);
    drop(guard);

    let async_result = omnibox
        .suggest("warm".into(), options(2000), None)
        .await
        .unwrap();
    let warm_result = {
        let _build = omnibox.inner.omnibox.lock_build();
        omnibox
            .suggest_warm("warm".into(), options(2000))
            .expect("index should be warm after suggest")
    };
    assert_eq!(warm_result, async_result);

    core.close().await.unwrap();
    assert_eq!(omnibox.suggest_warm("warm".into(), options(2000)), None);
}
