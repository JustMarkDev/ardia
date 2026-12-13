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
