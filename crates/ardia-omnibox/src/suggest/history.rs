use super::{Candidate, PageRow, SavedRow, SuggestionIndex, log_visits, page_key, with_root_slash};

impl SuggestionIndex {
    pub fn refresh_history_rows(&mut self, rows: &[PageRow<'_>]) -> bool {
        let mut at = Vec::with_capacity(rows.len());
        for row in rows {
            match self.by_key.get(&page_key(row.url)) {
                Some(&i) if self.pages[i].url == row.url && !self.pages[i].bookmarked => at.push(i),
                _ => return false,
            }
        }
        for (row, i) in rows.iter().zip(at) {
            let mut c = Candidate::new(row.url, row.title, row.favicon);
            c.visits = row.visits;
            c.visit_score = log_visits(row.visits);
            c.last_visit = row.last_visit;
            self.filters[i] = super::MatchFilter::new(&c);
            self.pages[i] = c;
            if let Some(saved) = self.visits_at.get_mut(&with_root_slash(row.url))
                && saved.url == row.url
            {
                *saved = SavedRow::of(row);
            }
        }
        true
    }
}
