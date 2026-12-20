mod common;

use ardia_storage::mailbox::Mailbox;
use ardia_storage::migrate::DATABASE;
use ardia_storage::{Delta, Record, SearchIndex, Snapshot, Store, Visit};
use common::{Shape, session, store_with, tab};
use serde_json::{Map, Value};
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

const SHAPE: Shape = Shape {
    windows: 2,
    profiles: 5,
    tabs: 500,
    groups: 50,
};

fn json_rewrite(dir: &Path, doc: &Map<String, Value>, fsync: bool) -> usize {
    let bytes = serde_json::to_vec(doc).expect("encode");
    let temp = dir.join("session.json.tmp");
    let mut file = File::create(&temp).expect("create");
    file.write_all(&bytes).expect("write");
    if fsync {
        file.sync_all().expect("sync");
    }
    drop(file);
    fs::rename(&temp, dir.join("session.json")).expect("rename");
    if fsync {
        sync_dir(dir);
    }
    bytes.len()
}

#[cfg(unix)]
fn sync_dir(dir: &Path) {
    File::open(dir)
        .and_then(|d| d.sync_all())
        .expect("sync dir");
}

#[cfg(not(unix))]
fn sync_dir(_dir: &Path) {}

fn edit(doc: &mut Map<String, Value>, n: usize) -> Value {
    let body = tab(&format!("tab-{}", n % 500), "w-0", "p-0", n + 10_000);
    if let Some(Value::Array(tabs)) = doc.get_mut("tabs") {
        tabs[n % 500] = body.clone();
    }
    body
}

fn wal_len(dir: &Path) -> u64 {
    fs::metadata(dir.join(format!("{DATABASE}-wal")))
        .map(|m| m.len())
        .unwrap_or(0)
}

#[test]
fn one_tab_edit_writes_a_tiny_fraction_of_a_json_rewrite() {
    let mut doc = session(&SHAPE);
    let dir = tempfile::tempdir().expect("tempdir");
    let mut store = store_with(dir.path(), &doc);
    store.checkpoint().expect("checkpoint");
    let json_bytes = json_rewrite(dir.path(), &doc, false);
    let mut mailbox: Mailbox<Delta> = Mailbox::new(store.applied_seq().expect("seq"), 16);
    let before = wal_len(dir.path());
    let edits = 20;
    for n in 0..edits {
        let body = edit(&mut doc, n * 37);
        let id = body["id"].as_str().expect("id").to_owned();
        mailbox
            .push(Delta::UpsertTab(Record::new(id, body)))
            .expect("push");
        store.apply_batch(&mailbox.drain()).expect("apply");
    }
    let per_delta = (wal_len(dir.path()) - before) / edits as u64;
    assert!(
        json_bytes > 200_000,
        "session is realistic: {json_bytes} bytes"
    );
    assert!(
        per_delta * 10 < json_bytes as u64,
        "a delta wrote {per_delta} WAL bytes against a {json_bytes}-byte rewrite"
    );
    assert_eq!(store.load_full().expect("full").to_document(), doc);
}

fn percentile(samples: &mut [Duration], p: f64) -> Duration {
    samples.sort();
    let at = ((samples.len() as f64 - 1.0) * p).round() as usize;
    samples[at]
}

fn report(name: &str, samples: &mut [Duration]) {
    let p50 = percentile(samples, 0.5);
    let p99 = percentile(samples, 0.99);
    println!(
        "{name:<44} p50 {:>9.1} us   p99 {:>9.1} us",
        p50.as_secs_f64() * 1e6,
        p99.as_secs_f64() * 1e6
    );
}

#[test]
#[ignore = "@mantrakp04 until 2027-03-31: opt-in timing benchmark #12427, cargo test --release -p ardia-storage --test bench -- --ignored --nocapture"]
fn bench_session_writes_and_boot() {
    let rounds = 200;
    let mut doc = session(&SHAPE);
    let dir = tempfile::tempdir().expect("tempdir");
    println!(
        "session: {} tabs, {} groups, {} bytes of JSON",
        SHAPE.tabs,
        SHAPE.groups,
        serde_json::to_vec(&doc).expect("encode").len()
    );
    for fsync in [false, true] {
        let mut samples = Vec::with_capacity(rounds);
        for n in 0..rounds {
            edit(&mut doc, n);
            let start = Instant::now();
            json_rewrite(dir.path(), &doc, fsync);
            samples.push(start.elapsed());
        }
        report(&format!("json full rewrite (fsync {fsync})"), &mut samples);
    }
    let mut store = store_with(dir.path(), &doc);
    for full in [false, true] {
        store.set_synchronous_full(full).expect("sync mode");
        let mut mailbox: Mailbox<Delta> = Mailbox::new(store.applied_seq().expect("seq"), 16);
        let mut samples = Vec::with_capacity(rounds);
        for n in 0..rounds {
            let body = edit(&mut doc, n);
            let id = body["id"].as_str().expect("id").to_owned();
            let start = Instant::now();
            mailbox
                .push(Delta::UpsertTab(Record::new(id, body)))
                .expect("push");
            store.apply_batch(&mailbox.drain()).expect("apply");
            samples.push(start.elapsed());
        }
        report(
            &format!(
                "sqlite delta commit (synchronous {})",
                if full { "FULL" } else { "NORMAL" }
            ),
            &mut samples,
        );
    }
    store.set_synchronous_full(false).expect("sync mode");
    let mut samples = Vec::with_capacity(rounds);
    let mut mailbox: Mailbox<Delta> = Mailbox::new(store.applied_seq().expect("seq"), 1024);
    for n in 0..rounds {
        for k in 0..50 {
            let body = edit(&mut doc, n * 50 + k);
            let id = body["id"].as_str().expect("id").to_owned();
            mailbox
                .push(Delta::UpsertTab(Record::new(id, body)))
                .expect("push");
        }
        let start = Instant::now();
        store.apply_batch(&mailbox.drain()).expect("apply");
        samples.push(start.elapsed());
    }
    report("sqlite 50-delta burst, one transaction", &mut samples);
    let mut samples = Vec::with_capacity(rounds);
    for _ in 0..rounds {
        let bytes = fs::read(dir.path().join("session.json")).expect("read");
        let start = Instant::now();
        let parsed: Value = serde_json::from_slice(&bytes).expect("parse");
        samples.push(start.elapsed());
        assert!(parsed.is_object());
    }
    report("json full parse at boot (500 tabs)", &mut samples);
    for (label, shape) in [
        ("500 tabs", SHAPE),
        (
            "1000 tabs",
            Shape {
                windows: 2,
                profiles: 5,
                tabs: 1000,
                groups: 50,
            },
        ),
    ] {
        let doc = session(&shape);
        let dir = tempfile::tempdir().expect("tempdir");
        drop(store_with(dir.path(), &doc));
        let store = Store::open(&dir.path().join(DATABASE)).expect("reopen");
        let mut fast = Vec::with_capacity(rounds);
        let mut deferred = Vec::with_capacity(rounds);
        let mut full = Vec::with_capacity(rounds);
        let mut opens = Vec::with_capacity(rounds);
        for _ in 0..rounds {
            let start = Instant::now();
            let mut hydration = store.hydrate().expect("hydrate");
            let boot = hydration.load_active_window_fast().expect("boot");
            fast.push(start.elapsed());
            let start = Instant::now();
            let rest = hydration.load_deferred_tabs().expect("deferred");
            deferred.push(start.elapsed());
            let start = Instant::now();
            let all = store.load_full().expect("full");
            full.push(start.elapsed());
            assert_eq!(Snapshot::merge(boot.snapshot, rest), all);
        }
        for _ in 0..20 {
            let start = Instant::now();
            drop(Store::open(&dir.path().join(DATABASE)).expect("open"));
            opens.push(start.elapsed());
        }
        report(&format!("load_active_window_fast ({label})"), &mut fast);
        report(&format!("load_deferred_tabs ({label})"), &mut deferred);
        report(&format!("load_full ({label})"), &mut full);
        report(&format!("open + quick_check ({label})"), &mut opens);
    }
    let mut index = SearchIndex::open(&dir.path().join("search.db")).expect("search");
    let words = [
        "github", "rust", "docs", "maps", "mail", "news", "video", "music", "store", "calendar",
        "notion", "figma", "linear", "stripe", "arxiv", "reddit",
    ];
    let urls: Vec<String> = (0..50_000)
        .map(|i| {
            format!(
                "https://{}{}.example/{}/{}",
                words[i % 16],
                i % 997,
                words[(i / 16) % 16],
                i
            )
        })
        .collect();
    let titles: Vec<String> = (0..50_000)
        .map(|i| format!("{} {} page {}", words[(i * 7) % 16], words[(i / 3) % 16], i))
        .collect();
    let visits: Vec<Visit<'_>> = (0..50_000)
        .map(|i| Visit {
            url: &urls[i],
            title: &titles[i],
            at_ms: 1_795_600_000_000 - (i as i64 % 400) * 3_600_000,
        })
        .collect();
    let start = Instant::now();
    index.record_visits(&visits).expect("index");
    println!(
        "indexed 50000 history rows in {:.1} ms",
        start.elapsed().as_secs_f64() * 1e3
    );
    let queries = [
        "git",
        "github",
        "rust doc",
        "mail",
        "calend",
        "fig",
        "linear 12",
        "arx",
        "reddit page",
        "stripe 42",
        "news",
        "notion maps",
    ];
    let mut samples = Vec::new();
    for _ in 0..50 {
        for q in queries {
            let start = Instant::now();
            let hits = index.query(q, 8).expect("query");
            samples.push(start.elapsed());
            assert!(hits.len() <= 8);
        }
    }
    report("fts5 prefix + frecency query (50k rows)", &mut samples);
    let mut worst = Vec::new();
    for _ in 0..50 {
        let start = Instant::now();
        index.query("p", 8).expect("query");
        worst.push(start.elapsed());
    }
    report("fts5 one-letter prefix matching every row", &mut worst);
}
