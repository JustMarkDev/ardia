use std::hint::black_box;
use std::time::Instant;

use crate::common::World;
use ardia_state::actions::{Action, PageUpdate};
use ardia_state::omnibox::engines::all_engines;
use ardia_state::omnibox::suggest::{
    OpenTabRow, PageRow, SuggestOptions, SuggestionIndex, build_suggestions,
};
use ardia_state::splits::SplitSide;

#[test]
fn bench_runtime_hot_paths() {
    if std::env::var_os("ARDIA_RUNTIME_BENCH").is_none() {
        return;
    }
    let mut w = World::new();
    let win = w.open();
    let mut tab_ids = Vec::with_capacity(500);
    for i in 0..500usize {
        tab_ids.push(w.open_tab(&win, &format!("site{}.example.com/page/{i}", i % 50)));
    }
    for s in 0..50usize {
        let _ = w.try_act(Action::DropIntoSplit {
            tab: tab_ids[s * 2 + 1].clone(),
            anchor: tab_ids[s * 2].clone(),
            side: SplitSide::Right,
        });
    }
    for g in 0..40usize {
        let base = 100 + g * 4;
        let _ = w.try_act(Action::CreateGroup {
            name: format!("Group {g}"),
            tabs: vec![
                tab_ids[base].clone(),
                tab_ids[base + 1].clone(),
                tab_ids[base + 2].clone(),
            ],
        });
    }

    let t0 = Instant::now();
    for i in 0..2000usize {
        let tid = tab_ids[i % tab_ids.len()].clone();
        black_box(w.act(Action::UpdatePage {
            tab: tid,
            update: PageUpdate {
                title: Some(format!("Updated Title {i}")),
                loading: Some(i % 2 == 0),
                ..PageUpdate::default()
            },
        }));
    }
    let tab_update_us = t0.elapsed().as_secs_f64() * 1e6 / 2000.0;

    let t1 = Instant::now();
    let mut split_hits = 0usize;
    for round in 0..1000usize {
        for tid in &tab_ids {
            if black_box(w.state.split_of(tid.as_str())).is_some() {
                split_hits += 1;
            }
        }
        black_box(round);
    }
    let split_of_ns = t1.elapsed().as_secs_f64() * 1e9 / (1000.0 * tab_ids.len() as f64);

    let t2 = Instant::now();
    let mut group_hits = 0usize;
    for round in 0..500usize {
        for tid in &tab_ids {
            if black_box(w.state.group_of(tid.as_str())).is_some() {
                group_hits += 1;
            }
        }
        black_box(round);
    }
    let group_of_ns = t2.elapsed().as_secs_f64() * 1e9 / (500.0 * tab_ids.len() as f64);

    let hist_urls: Vec<String> = (0..5000)
        .map(|i| {
            format!(
                "https://site{}.example.com/docs/rust-perf-guide-{i}",
                i % 400
            )
        })
        .collect();
    let hist_titles: Vec<String> = (0..5000)
        .map(|i| format!("Article {i}: Fast Browser Architecture & Rust Optimization"))
        .collect();
    let bm_urls: Vec<String> = (0..1000)
        .map(|i| format!("https://github.com/org{}/ardia-repo-{i}", i % 80))
        .collect();
    let bm_titles: Vec<String> = (0..1000)
        .map(|i| format!("GitHub Repo {i}: Systems Performance"))
        .collect();
    let hist_rows: Vec<PageRow<'_>> = (0..5000)
        .map(|i| PageRow {
            url: &hist_urls[i],
            title: &hist_titles[i],
            favicon: None,
            visits: (i % 40) as u32 + 1,
            last_visit: 1_700_000_000_000 + (i as i64) * 10_000,
        })
        .collect();
    let bm_rows: Vec<PageRow<'_>> = (0..1000)
        .map(|i| PageRow {
            url: &bm_urls[i],
            title: &bm_titles[i],
            favicon: None,
            visits: 0,
            last_visit: 0,
        })
        .collect();
    let index = SuggestionIndex::build(hist_rows, bm_rows);
    let open_tabs: Vec<OpenTabRow<'_>> = tab_ids
        .iter()
        .take(200)
        .enumerate()
        .map(|(i, id)| OpenTabRow {
            id,
            url: &hist_urls[i],
            title: &hist_titles[i],
            favicon: None,
            custom_title: None,
        })
        .collect();
    let engines = all_engines(&[], &[], "google");
    let engine = &engines[0];
    let opts = SuggestOptions::new(engine, 1_700_100_000_000);
    let queries = [
        "rust perf",
        "github.com/org1",
        "site42.example",
        "browser arch",
        "guide-499",
    ];

    let t3 = Instant::now();
    let mut suggest_count = 0usize;
    for _ in 0..40 {
        for q in queries {
            let res = black_box(build_suggestions(q, &index, &open_tabs, &opts));
            suggest_count += res.items.len();
        }
    }
    let suggest_us = t3.elapsed().as_secs_f64() * 1e6 / 200.0;

    println!(
        "RUNTIME_BENCH {{\"tab_update_us\":{tab_update_us:.2},\"split_of_ns\":{split_of_ns:.2},\"group_of_ns\":{group_of_ns:.2},\"suggest_us\":{suggest_us:.2},\"split_hits\":{split_hits},\"group_hits\":{group_hits},\"suggest_count\":{suggest_count}}}"
    );
}
