use ardia_omnibox::suggest::SuggestionSession;
use ardia_omnibox::{
    OpenTabRow, PageRow, SuggestOptions, SuggestionIndex, TabId, built_in_engines,
};
use std::hint::black_box;
use std::sync::Arc;
use std::time::Instant;

fn main() {
    for count in [1_000, 50_000] {
        let urls: Vec<_> = (0..count * 2)
            .map(|i| format!("https://r{:04x}.example.net/docs/{i}", i % 65536))
            .collect();
        let rows = urls.iter().enumerate().map(|(i, url)| PageRow {
            url,
            title: "Project notes",
            favicon: None,
            visits: (i % 13 + 1) as u32,
            last_visit: 1000,
        });
        let index = Arc::new(SuggestionIndex::build(
            rows.clone().take(count),
            rows.skip(count),
        ));
        for size in [50, 500] {
            let source = Arc::new(
                (0..size)
                    .map(|i| {
                        (
                            TabId::new(i.to_string()),
                            format!("https://r{i:04x}.example.org/path"),
                        )
                    })
                    .collect::<Vec<_>>(),
            );
            let tabs: Vec<_> = source
                .iter()
                .map(|(id, url)| OpenTabRow {
                    id,
                    url,
                    title: "Open project",
                    custom_title: None,
                    favicon: None,
                })
                .collect();
            let engines = built_in_engines();
            let options = SuggestOptions::new(&engines[0], 2000);
            let mut session = SuggestionSession::default();
            let start = Instant::now();
            session.prepare(&index, &source, tabs.iter().copied(), None);
            let prep = start.elapsed().as_micros();
            let mut score = |text: &str| {
                let start = Instant::now();
                let result = session.suggest(text, &index, &source, tabs.iter().copied(), &options);
                let elapsed = start.elapsed().as_nanos();
                black_box(result);
                elapsed
            };
            let mut samples = [Vec::new(), Vec::new(), Vec::new()];
            for n in 0..101 {
                let prefix = format!("r{:03x}", (n * 37) % (count / 16));
                let extended = format!("{prefix}0");
                samples[0].push(score(&prefix));
                samples[1].push(score(&extended));
                samples[2].push(score("p"));
            }
            let timings = samples.map(|mut times| {
                times.sort_unstable();
                (times[50] / 1000, times[95] / 1000)
            });
            println!(
                "tabs={size} history={count} bookmarks={count} prep_us={prep} cold/extension/broad (median,p95) us={timings:?}"
            );
        }
    }
}
