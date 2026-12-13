use super::{Candidate, PageRow, SavedRow, SuggestionIndex};
use std::collections::HashSet;

impl SuggestionIndex {
    pub fn refresh_history_rows(&mut self, rows: &[PageRow<'_>]) -> bool {
        if self.order.is_some() {
            return false;
        }
        let mut pending = Vec::with_capacity(rows.len());
        let mut added = HashSet::new();
        for row in rows {
            let saved = SavedRow::of(row);
            let key = saved.key();
            let slash = saved.slash();
            let at = self.by_key.get(&key).copied();
            let c = Candidate::from_saved(&saved, row.last_visit, key);
            if let Some(i) = at {
                let old = &self.pages[i];
                if old.url.as_ref() != row.url || old.bookmarked || self.suffix.contains(&i) {
                    return false;
                }
            } else if !self.hosts.contains_key(c.host_lower.as_str())
                || self.marks_at.contains_key(&slash)
                || self.visits_at.contains_key(&slash)
                || !added.insert(c.key.clone())
            {
                return false;
            }
            pending.push((at, c, slash, saved));
        }
        for (at, c, slash, saved) in pending {
            if let Some(i) = at {
                self.filters.set(i, &c, false);
                self.pages[i] = c;
                if let Some(old) = self.visits_at.get_mut(&slash)
                    && old.url == saved.url
                {
                    *old = saved;
                }
            } else {
                self.push(c);
                self.visits_at.entry(slash).or_insert(saved);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engines::built_in_engines;
    use crate::suggest::{SuggestOptions, build_suggestions};

    fn row(url: &str) -> PageRow<'_> {
        PageRow {
            url,
            title: "Résumé Page",
            visits: 1,
            favicon: None,
            last_visit: 100,
        }
    }

    #[test]
    fn append_across_plane_boundary_preserves_suffix_and_rejects_mixed_batch() {
        let urls: Vec<_> = (0..66)
            .map(|n| format!("https://example.org/{n}"))
            .collect();
        let build = |count| {
            SuggestionIndex::build_with_redirects(
                urls.iter().take(count).map(|url| row(url)),
                [row("https://example.org/redirect")],
                [row("https://example.org/marked")],
            )
        };
        let mut index = build(62);
        assert!(
            index.refresh_history_rows(&urls[62..].iter().map(|url| row(url)).collect::<Vec<_>>())
        );
        let full = build(66);
        assert_eq!(index, full);
        let engines = built_in_engines();
        let options = SuggestOptions::new(&engines[0], 101);
        for query in [
            "e",
            "64",
            "résumé 6",
            "p",
            "example page",
            "marked",
            "redirect",
        ] {
            assert_eq!(
                build_suggestions(query, &index, &[], &options),
                build_suggestions(query, &full, &[], &options)
            );
        }
        for invalid in ["https://new.example/a", "https://example.org/marked"] {
            assert!(!index.refresh_history_rows(&[row("https://example.org/67"), row(invalid)]));
            assert_eq!(index, full);
        }
    }
}
