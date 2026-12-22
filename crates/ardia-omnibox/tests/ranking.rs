use ardia_omnibox::suggest::IncrementalIndex;
use ardia_omnibox::{
    PageRow, SuggestOptions, Suggestion, SuggestionIndex, SuggestionResult, build_suggestions,
    built_in_engines,
};

const DAY: i64 = 86_400_000;
const NOW: i64 = 20_000 * DAY;
const WANTED: &str = "https://notes.example.org/d/42";
const SUGGESTED: [&str; 4] = ["atlas one", "atlas two", "atlas three", "atlas four"];

struct Page {
    url: String,
    title: &'static str,
    visits: u32,
    days_ago: i64,
}

fn page(url: impl Into<String>, title: &'static str, visits: u32, days_ago: i64) -> Page {
    Page {
        url: url.into(),
        title,
        visits,
        days_ago,
    }
}

fn listed(pages: &[Page]) -> Vec<Suggestion> {
    answer("atlas", pages, false).items
}

fn answer(typed: &str, pages: &[Page], website_first: bool) -> SuggestionResult {
    let rows = pages.iter().map(|page| PageRow {
        url: &page.url,
        title: page.title,
        favicon: None,
        visits: page.visits,
        last_visit: NOW - page.days_ago * DAY,
    });
    let full = SuggestionIndex::build(rows.clone(), []);
    let incremental = IncrementalIndex::build(rows, []);
    let engines = built_in_engines();
    let remote = SUGGESTED.map(str::to_owned);
    let mut options = SuggestOptions::new(&engines[0], NOW);
    options.website_first = website_first;
    options.prevent_inline = !website_first;
    options.remote = &remote;
    let result = build_suggestions(typed, &full, &[], &options);
    let incrementally = build_suggestions(typed, &incremental.ranking, &[], &options);
    assert_eq!(result, incrementally, "{typed}");
    result
}

fn page_urls(rows: &[Suggestion]) -> Vec<&str> {
    rows.iter()
        .filter(|row| matches!(row, Suggestion::Page { .. }))
        .filter_map(Suggestion::url)
        .collect()
}

#[test]
fn a_page_used_this_week_leads_old_pages_with_more_visits_wherever_they_match() {
    for (host, path, title) in [
        ("atlas", "", "Atlas home"),
        ("atlas", "", "Home"),
        ("docs", "atlas/", "Atlas guide"),
        ("docs", "atlas/", "The atlas guide"),
        ("docs", "atlas/", "Guide"),
        ("docs", "", "Atlas guide"),
        ("docs", "", "The atlas guide"),
    ] {
        let mut pages: Vec<_> = (0..8)
            .map(|n| {
                let visits = 12 + n % 5;
                let url = format!("https://{host}{n}.example.com/{path}");
                page(url, title, visits, 100 + i64::from(n) * 7)
            })
            .collect();
        pages.push(page(WANTED, "Team atlas", 6, 5));
        let rows = listed(&pages);
        let urls = page_urls(&rows);
        assert_eq!(
            urls.first(),
            Some(&WANTED),
            "{host} {path} {title}: {urls:?}"
        );
    }
}

#[test]
fn four_pages_visited_equally_often_this_week_list_the_latest_first() {
    let pages = [3, 2, 1, 0].map(|days| {
        let url = format!("https://notes{days}.example.org/");
        page(url, "Team atlas", 2, days)
    });
    let latest = [0, 1, 2].map(|days| format!("https://notes{days}.example.org/"));
    assert_eq!(page_urls(&listed(&pages)), latest);
}

#[test]
fn enter_still_opens_the_page_that_matches_well_when_a_weaker_match_is_used_more() {
    let strong = "https://docs.example.com/atlas/";
    let pages = [
        page(strong, "Atlas guide", 14, 120),
        page(WANTED, "Team atlas", 6, 5),
    ];
    let rows = answer("atlas", &pages, true).items;
    assert_eq!(rows[0].url(), Some(strong), "{rows:?}");
    assert_eq!(page_urls(&rows), [strong, WANTED]);
}

#[test]
fn many_weak_matches_used_lately_never_take_enter_from_the_page_that_matches_well() {
    let strong = "https://docs.example.com/atlas/";
    for (weak, first) in [(8, true), (9, false), (9, true), (40, false), (200, true)] {
        let mut pages: Vec<_> = (0..weak)
            .map(|n| {
                page(
                    format!("https://notes{n:03}.example.org/"),
                    "Team atlas",
                    10,
                    0,
                )
            })
            .collect();
        let at = if first { 0 } else { pages.len() };
        pages.insert(at, page(strong, "Atlas guide", 14, 120));
        let rows = answer("atlas", &pages, true).items;
        assert_eq!(rows[0].url(), Some(strong), "{weak} weak pages: {rows:?}");
        assert_eq!(page_urls(&rows).len(), 4, "{rows:?}");
    }
}

#[test]
fn a_site_used_far_more_still_completes_over_one_opened_today() {
    let pages = [
        page("https://atlas.example.com/", "Atlas", 90, 6),
        page("https://atlantic.example.com/", "Atlantic", 12, 0),
    ];
    let result = answer("atl", &pages, true);
    assert_eq!(result.completion, "as.example.com", "{:?}", result.items);
    assert_eq!(result.items[0].url(), Some("https://atlas.example.com/"));
}

#[test]
fn more_visits_or_a_later_visit_never_lower_a_page() {
    let visits = [1, 2, 5, 9, 10, 11, 40, 1_000, u32::MAX];
    let ages = [0, 1, 4, 5, 14, 15, 31, 32, 90, 91, 365, 366, 5_000];
    let first = |pages: [Page; 2]| {
        let rows = listed(&pages);
        page_urls(&rows).first().map(|url| (*url).to_owned())
    };
    let better = "https://better.example.com/";
    let worse = "https://worse.example.com/";
    for (at, &many) in visits.iter().enumerate() {
        for &few in &visits[..at] {
            for &age in &ages {
                let lead = first([
                    page(worse, "The atlas guide", few, age),
                    page(better, "The atlas guide", many, age),
                ]);
                assert_eq!(
                    lead.as_deref(),
                    Some(better),
                    "{many} over {few}, {age} days ago"
                );
            }
        }
        for &few in &visits[..=at] {
            for (late_at, &late) in ages.iter().enumerate() {
                for &early in &ages[late_at..] {
                    let lead = first([
                        page(better, "The atlas guide", many, late),
                        page(worse, "The atlas guide", few, early),
                    ]);
                    assert_eq!(
                        lead.as_deref(),
                        Some(better),
                        "{many} visits {late} days ago against {few} visits {early} days ago"
                    );
                }
            }
        }
    }
}
