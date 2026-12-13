use super::{
    Candidate, MatchFilter, Millis, PageRow, SavedRow, SuggestionIndex, log_visits, page_key,
    with_root_slash, words_of,
};
use std::collections::{HashMap, HashSet};
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IncrementalIndex {
    pub ranking: SuggestionIndex,
    history: Vec<HistoryEntry>,
    history_pages: usize,
    marks: Vec<Candidate>,
    mark_of: HashMap<String, usize>,
}

#[derive(Clone, Debug, PartialEq)]
struct HistoryEntry {
    row: SavedRow,
    last_visit: Millis,
    key: String,
    slash: String,
}

impl HistoryEntry {
    fn of(row: &PageRow<'_>) -> Self {
        HistoryEntry {
            row: SavedRow::of(row),
            last_visit: row.last_visit,
            key: page_key(row.url),
            slash: with_root_slash(row.url),
        }
    }

    fn precedes(&self, last_visit: Millis, url: &str) -> bool {
        self.last_visit > last_visit
            || (self.last_visit == last_visit && self.row.url.as_str() < url)
    }
}

impl IncrementalIndex {
    pub fn build<'a>(
        history: impl IntoIterator<Item = PageRow<'a>>,
        bookmarks: impl IntoIterator<Item = PageRow<'a>>,
    ) -> Self {
        let mut index = Self::default();
        for b in bookmarks {
            index
                .ranking
                .marks_at
                .entry(with_root_slash(b.url))
                .or_insert_with(|| SavedRow::of(&b));
            let mut c = Candidate::new(b.url, b.title, b.favicon);
            c.bookmarked = true;
            index.mark_of.insert(c.key.clone(), index.marks.len());
            index.marks.push(c);
        }
        for h in history {
            let entry = HistoryEntry::of(&h);
            index
                .ranking
                .visits_at
                .entry(entry.slash.clone())
                .or_insert_with(|| entry.row.clone());
            if !index.ranking.by_key.contains_key(&entry.key) {
                let c = index.history_candidate(&entry);
                index
                    .ranking
                    .by_key
                    .insert(entry.key.clone(), index.ranking.pages.len());
                index.ranking.filters.push(MatchFilter::new(&c));
                index.ranking.pages.push(c);
            }
            index.history.push(entry);
        }
        index.history_pages = index.ranking.pages.len();
        for c in &index.marks {
            if !index.ranking.by_key.contains_key(&c.key) {
                index
                    .ranking
                    .by_key
                    .insert(c.key.clone(), index.ranking.pages.len());
                index.ranking.filters.push(MatchFilter::new(c));
                index.ranking.pages.push(c.clone());
            }
        }
        index
    }

    pub fn update_history(&mut self, url: &str, row: Option<PageRow<'_>>, limit: usize) -> bool {
        let boundary = (self.history.len() >= limit)
            .then(|| self.history.last())
            .flatten()
            .map(|last| (last.last_visit, last.row.url.clone()));
        let mut keys: Vec<String> = Vec::new();
        let mut slashes: Vec<String> = Vec::new();
        if let Some(at) = self.history.iter().position(|e| e.row.url == url) {
            let gone = self.history.remove(at);
            keys.push(gone.key);
            slashes.push(gone.slash);
        }
        if let Some(row) = row.filter(|row| row.url == url) {
            let entry = HistoryEntry::of(&row);
            let at = self
                .history
                .partition_point(|e| e.precedes(entry.last_visit, url));
            keys.push(entry.key.clone());
            slashes.push(entry.slash.clone());
            self.history.insert(at, entry);
        }
        let complete = boundary.is_none_or(|(last_visit, url)| {
            self.history.partition_point(|e| {
                e.precedes(last_visit, &url) || (e.last_visit == last_visit && e.row.url == url)
            }) >= limit
        });
        while self.history.len() > limit {
            if let Some(gone) = self.history.pop() {
                keys.push(gone.key);
                slashes.push(gone.slash);
            }
        }
        keys.sort_unstable();
        keys.dedup();
        slashes.sort_unstable();
        slashes.dedup();
        for slash in slashes {
            match self.history.iter().find(|e| e.slash == slash) {
                Some(first) => {
                    self.ranking.visits_at.insert(slash, first.row.clone());
                }
                None => {
                    self.ranking.visits_at.remove(&slash);
                }
            }
        }
        self.refresh_pages(keys);
        complete
    }

    fn history_candidate(&self, entry: &HistoryEntry) -> Candidate {
        let mut c = Candidate::new(
            &entry.row.url,
            &entry.row.title,
            entry.row.favicon.as_deref(),
        );
        c.visits = entry.row.visits;
        c.visit_score = log_visits(entry.row.visits);
        c.last_visit = entry.last_visit;
        if let Some(mark) = self.mark_of.get(&c.key).and_then(|&at| self.marks.get(at)) {
            c.bookmarked = true;
            if !mark.title.is_empty()
                && mark.title_lower != c.title_lower
                && with_root_slash(&mark.url) == entry.slash
            {
                c.title.clone_from(&mark.title);
                c.title_lower = format!("{}\n{}", mark.title_lower, c.title_lower);
                c.title_words = words_of(&c.title_lower);
            }
        }
        c
    }

    fn refresh_pages(&mut self, keys: Vec<String>) {
        let mut gone: Vec<usize> = keys
            .iter()
            .filter_map(|key| self.ranking.by_key.remove(key))
            .collect();
        gone.sort_unstable_by(|a, b| b.cmp(a));
        for &at in &gone {
            self.ranking.pages.remove(at);
            self.ranking.filters.remove(at);
            if at < self.history_pages {
                self.history_pages -= 1;
            }
        }
        if let Some(&from) = gone.last() {
            self.reindex(from);
        }
        let mut visited: Vec<(usize, String)> = Vec::new();
        let mut marked: Vec<(usize, String)> = Vec::new();
        for key in keys {
            if let Some(first) = self.history.iter().position(|e| e.key == key) {
                visited.push((first, key));
            } else if let Some(first) = self.marks.iter().position(|c| c.key == key) {
                marked.push((first, key));
            }
        }
        visited.sort_unstable();
        marked.sort_unstable();
        for (first, key) in visited {
            let at = self.placed_before(
                self.history[..first].iter().map(|e| e.key.as_str()),
                0..self.history_pages,
            );
            let c = self.history_candidate(&self.history[first]);
            self.history_pages += 1;
            self.place(at, key, c);
        }
        for (first, key) in marked {
            let at = self.history_pages
                + self.placed_before(
                    self.marks[..first].iter().map(|c| c.key.as_str()),
                    self.history_pages..usize::MAX,
                );
            let c = self.marks[first].clone();
            self.place(at, key, c);
        }
    }

    fn placed_before<'k>(
        &self,
        keys: impl Iterator<Item = &'k str>,
        section: std::ops::Range<usize>,
    ) -> usize {
        let mut seen: HashSet<&str> = HashSet::new();
        for key in keys {
            if self
                .ranking
                .by_key
                .get(key)
                .is_some_and(|at| section.contains(at))
            {
                seen.insert(key);
            }
        }
        seen.len()
    }

    fn place(&mut self, at: usize, key: String, c: Candidate) {
        self.ranking.filters.insert(at, MatchFilter::new(&c));
        self.ranking.pages.insert(at, c);
        self.ranking.by_key.insert(key, at);
        self.reindex(at);
    }

    fn reindex(&mut self, from: usize) {
        for (at, c) in self.ranking.pages.iter().enumerate().skip(from) {
            if let Some(slot) = self.ranking.by_key.get_mut(&c.key) {
                *slot = at;
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use proptest::prelude::*;

    use super::*;

    const URLS: &[&str] = &[
        "https://a.example",
        "https://a.example/",
        "https://a.example/#top",
        "https://a.example/#/inbox",
        "https://b.example/docs",
        "https://b.example/docs/",
        "http://c.example/",
        "https://C.example/",
        "https://d.example/search?q=1",
        "https://e.example/a/b",
    ];
    const TITLES: &[&str] = &["", "Alpha", "Docs", "alpha"];

    #[derive(Clone, Debug)]
    enum Step {
        Visit {
            url: usize,
            title: usize,
            visits: u32,
            last_visit: Millis,
        },
        Forget {
            url: usize,
        },
    }

    fn step() -> impl Strategy<Value = Step> {
        prop_oneof![
            4 => (0..URLS.len(), 0..TITLES.len(), 1u32..6, 0i64..12).prop_map(
                |(url, title, visits, last_visit)| Step::Visit { url, title, visits, last_visit }
            ),
            1 => (0..URLS.len()).prop_map(|url| Step::Forget { url }),
        ]
    }

    type Saved = BTreeMap<&'static str, (&'static str, u32, Millis)>;

    fn rebuilt(saved: &Saved, marks: &[(usize, usize)], limit: usize) -> IncrementalIndex {
        let mut rows: Vec<PageRow<'_>> = saved
            .iter()
            .map(|(url, (title, visits, last_visit))| PageRow {
                url,
                title,
                favicon: None,
                visits: *visits,
                last_visit: *last_visit,
            })
            .collect();
        rows.sort_by(|a, b| b.last_visit.cmp(&a.last_visit).then(a.url.cmp(b.url)));
        rows.truncate(limit);
        IncrementalIndex::build(
            rows,
            marks.iter().map(|&(url, title)| PageRow {
                url: URLS[url],
                title: TITLES[title],
                favicon: None,
                visits: 0,
                last_visit: 0,
            }),
        )
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(512))]

        #[test]
        fn updating_one_page_at_a_time_matches_a_full_rebuild(
            marks in prop::collection::vec((0..URLS.len(), 0..TITLES.len()), 0..5),
            steps in prop::collection::vec(step(), 1..40),
            limit in 1usize..8,
        ) {
            let mut saved = Saved::new();
            let mut index = rebuilt(&saved, &marks, limit);
            for step in steps {
                let (url, row) = match step {
                    Step::Visit { url, title, visits, last_visit } => {
                        saved.insert(URLS[url], (TITLES[title], visits, last_visit));
                        (URLS[url], Some(PageRow {
                            url: URLS[url],
                            title: TITLES[title],
                            favicon: None,
                            visits,
                            last_visit,
                        }))
                    }
                    Step::Forget { url } => {
                        saved.remove(URLS[url]);
                        (URLS[url], None)
                    }
                };
                let expected = rebuilt(&saved, &marks, limit);
                if !index.update_history(url, row, limit) {
                    index = rebuilt(&saved, &marks, limit);
                }
                prop_assert_eq!(&index, &expected);
            }
        }
    }

    #[test]
    fn a_visit_to_a_known_page_needs_no_rebuild_at_the_cap() {
        let rows = [
            ("https://a.example/", 3),
            ("https://b.example/", 2),
            ("https://c.example/", 1),
        ];
        let mut index = IncrementalIndex::build(
            rows.iter().map(|&(url, last_visit)| PageRow {
                url,
                title: "",
                favicon: None,
                visits: 1,
                last_visit,
            }),
            Vec::new(),
        );
        let fresh = PageRow {
            url: "https://c.example/",
            title: "C",
            favicon: None,
            visits: 2,
            last_visit: 4,
        };
        assert!(index.update_history(fresh.url, Some(fresh), 3));
        assert_eq!(index.ranking.pages[0].url, "https://c.example/");
        assert_eq!(index.ranking.by_key.get("https://c.example"), Some(&0));
        assert!(!index.update_history("https://a.example/", None, 3));
    }
}
