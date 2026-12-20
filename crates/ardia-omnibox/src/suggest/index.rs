use super::*;

impl PartialEq for SuggestionIndex {
    fn eq(&self, other: &Self) -> bool {
        self.visits_at == other.visits_at
            && self.marks_at == other.marks_at
            && self.ordered_pages().eq(other.ordered_pages())
    }
}

impl SavedRow {
    pub(super) fn of(row: &PageRow<'_>) -> Self {
        SavedRow {
            url: row.url.into(),
            title: row.title.into(),
            favicon: row.favicon.map(Arc::from),
            visits: row.visits,
        }
    }

    pub(super) fn slash(&self) -> Arc<str> {
        let slash = with_root_slash(&self.url);
        if slash == self.url.as_ref() {
            self.url.clone()
        } else {
            slash.into()
        }
    }

    pub(super) fn key(&self) -> Arc<str> {
        let key = page_key(&self.url);
        if key == self.url.as_ref() {
            self.url.clone()
        } else {
            key.into()
        }
    }
}

impl SuggestionIndex {
    pub(super) fn push(&mut self, c: Candidate) -> usize {
        let at = self
            .vacant
            .pop()
            .filter(|&at| at < self.pages.len())
            .unwrap_or(self.pages.len());
        self.by_key.insert(c.key.clone(), at);
        if let Some(count) = self.hosts.get_mut(c.host_lower.as_str()) {
            *count += 1;
        } else {
            self.hosts.insert(Arc::from(c.host_lower.as_str()), 1);
        }
        self.filters.set(at, &c, at == self.pages.len());
        if let Some(slot) = self.pages.get_mut(at) {
            *slot = c;
        } else {
            self.pages.push(c);
        }
        at
    }

    pub fn build<'a>(
        history: impl IntoIterator<Item = PageRow<'a>>,
        bookmarks: impl IntoIterator<Item = PageRow<'a>>,
    ) -> Self {
        Self::build_with_redirects(history, std::iter::empty(), bookmarks)
    }

    pub fn build_with_redirects<'a>(
        history: impl IntoIterator<Item = PageRow<'a>>,
        redirects: impl IntoIterator<Item = PageRow<'a>>,
        bookmarks: impl IntoIterator<Item = PageRow<'a>>,
    ) -> Self {
        let mut index = Self::default();
        let marks: Vec<_> = bookmarks
            .into_iter()
            .map(|b| {
                let row = SavedRow::of(&b);
                let mut c = Candidate::from_saved(&row, 0, row.key());
                c.visits = 0;
                c.visit_score = 0.0;
                c.bookmarked = true;
                index.marks_at.entry(row.slash()).or_insert(row);
                c
            })
            .collect();
        let mut marked = HashMap::with_capacity(marks.len());
        for mark in &marks {
            if marked.insert(&mark.key, mark).is_some() {
                index.duplicate_marks.insert(
                    mark.key.clone(),
                    SavedRow {
                        url: mark.url.clone(),
                        title: mark.title.clone(),
                        favicon: mark.favicon.clone(),
                        visits: 0,
                    },
                );
            }
        }
        let add = |index: &mut Self, h: PageRow<'_>| {
            let row = SavedRow::of(&h);
            let key = row.key();
            let slash = row.slash();
            if !index.by_key.contains_key(&key) {
                let mut c = Candidate::from_saved(&row, h.last_visit, key);
                if let Some(mark) = marked.get(&c.key) {
                    c.merge_mark(mark, &slash);
                }
                index.push(c);
            }
            index.visits_at.entry(slash).or_insert(row);
        };
        for h in history {
            add(&mut index, h);
        }
        let history_end = index.len();
        index.history.push(0..history_end);
        for h in redirects {
            index.redirect_keys.insert(page_key(h.url).into());
            add(&mut index, h);
        }
        for c in marks {
            if !index.by_key.contains_key(&c.key) {
                index.push(c);
            }
        }
        if history_end < index.len() {
            index.suffix.push(history_end..index.len());
        }
        index
    }

    pub(super) fn ranges(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        self.history
            .iter()
            .chain(&self.suffix)
            .cloned()
            .chain(self.order.is_some().then_some(0..self.len()))
    }

    pub(super) fn ordered<'a, T: 'a>(
        &'a self,
        indices: impl Iterator<Item = (usize, T)> + 'a,
    ) -> impl Iterator<Item = (usize, T)> + 'a {
        let mut sorted = Vec::new();
        let mut direct = Some(indices);
        if let Some(order) = &self.order {
            sorted.extend(direct.take().into_iter().flatten());
            sorted.sort_unstable_by(|a, b| order.get(a.0).cmp(&order.get(b.0)));
        }
        direct.into_iter().flatten().chain(sorted)
    }

    pub(super) fn ordered_pages(&self) -> impl Iterator<Item = &Candidate> {
        self.ordered(self.ranges().flatten().map(|i| (i, ())))
            .filter_map(|(i, ())| self.pages.get(i))
    }

    pub fn has_host(&self, host: &str) -> bool {
        !host.is_empty() && self.hosts.contains_key(host)
    }

    pub fn hosts(&self) -> impl Iterator<Item = &str> {
        self.ordered_pages()
            .map(|c| c.host_lower.as_str())
            .filter(|h| !h.is_empty())
    }

    pub fn len(&self) -> usize {
        self.by_key.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_key.is_empty()
    }
}
