use super::*;
use crate::url::address_key;
use std::sync::Weak;

const MAX_QUERY_BYTES: usize = 256;
const MAX_HITS: usize = 512;
const QUERIES: usize = 8;

#[derive(Default)]
pub struct SuggestionSession<T> {
    source: Weak<T>,
    index: Weak<SuggestionIndex>,
    current: Option<TabId>,
    tabs: Tabs,
    queries: Queries,
}

impl<T> SuggestionSession<T> {
    pub fn invalidate(&mut self) {
        self.source = Weak::new();
        self.index = Weak::new();
        self.tabs = Tabs::default();
        self.queries.invalidate();
    }

    pub fn prepare<'a>(
        &mut self,
        index: &Arc<SuggestionIndex>,
        source: &Arc<T>,
        tabs: impl IntoIterator<Item = OpenTabRow<'a>>,
        current: Option<&TabId>,
    ) {
        if self.index.as_ptr() != Arc::as_ptr(index)
            || self.source.as_ptr() != Arc::as_ptr(source)
            || self.current.as_ref() != current
        {
            self.queries.invalidate();
            self.index = Arc::downgrade(index);
            self.source = Arc::downgrade(source);
            self.current = current.cloned();
            self.tabs = Tabs::new(index, tabs, current, true);
        }
    }

    pub fn suggest<'a>(
        &mut self,
        raw: &str,
        index: &Arc<SuggestionIndex>,
        source: &Arc<T>,
        tabs: impl IntoIterator<Item = OpenTabRow<'a>>,
        options: &SuggestOptions<'_>,
    ) -> SuggestionResult {
        self.prepare(index, source, tabs, options.current_tab);
        suggest(raw, index, &self.tabs, options, Some(&mut self.queries))
    }
}

struct Open {
    id: TabId,
    row: SavedRow,
    empty_custom: bool,
}

impl Open {
    fn page(&self, url: String, title: &str) -> Suggestion {
        Suggestion::Page {
            url,
            title: title.to_owned(),
            favicon: self.row.favicon.as_deref().map(str::to_owned),
            tab_id: Some(self.id.clone()),
            bookmarked: false,
            visited: false,
        }
    }
}

#[derive(Default)]
pub(super) struct Tabs {
    rows: HashMap<TabId, Open>,
    preferred: HashMap<Arc<str>, TabId>,
    duplicates: HashMap<Arc<str>, Vec<TabId>>,
    addresses: HashMap<String, TabId>,
    pub(super) listed: HashMap<usize, TabId>,
    pub(super) renamed: HashSet<Arc<str>>,
    extra: Vec<Candidate>,
    filters: Option<Planes>,
}

impl Tabs {
    pub(super) fn new<'a>(
        index: &SuggestionIndex,
        tabs: impl IntoIterator<Item = OpenTabRow<'a>>,
        current: Option<&TabId>,
        prepare: bool,
    ) -> Self {
        let mut out = Self::default();
        for tab in tabs
            .into_iter()
            .filter(|t| !t.url.is_empty() && Some(t.id) != current)
        {
            let key: Arc<str> = page_key(tab.url).into();
            let named = tab.custom_title.filter(|t| !t.is_empty());
            let saved = SavedRow {
                url: tab.url.into(),
                title: named.unwrap_or(tab.title).into(),
                favicon: tab.favicon.map(Arc::from),
                visits: 0,
            };
            out.addresses
                .entry(address_key(tab.url))
                .or_insert_with(|| tab.id.clone());
            out.rows.insert(
                tab.id.clone(),
                Open {
                    id: tab.id.clone(),
                    row: saved.clone(),
                    empty_custom: tab.custom_title == Some(""),
                },
            );
            if let Some(first) = out.preferred.get(&key) {
                out.duplicates
                    .entry(key.clone())
                    .or_insert_with(|| vec![first.clone()])
                    .push(tab.id.clone());
                if named.is_none() {
                    continue;
                }
            }
            out.preferred.insert(key.clone(), tab.id.clone());
            let listed = index.by_key.get(&key).copied();
            if let Some(at) = listed
                && named.is_none()
            {
                out.listed.insert(at, tab.id.clone());
                continue;
            }
            let mut c = Candidate::from_saved(&saved, 0, key);
            if let Some(name) = named {
                c.title_lower = format!("{}\n{}", name.to_lowercase(), tab.title.to_lowercase());
                if let Some(mark) = index.marks_at.get(with_root_slash(tab.url).as_str()) {
                    c.title_lower.push('\n');
                    c.title_lower
                        .push_str(&clip(&mark.title, MAX_INDEXED_TITLE).to_lowercase());
                }
                c.title_words = words_of(&c.title_lower);
                c.renamed = true;
                out.renamed.insert(c.key.clone());
                if let Some(listed) = listed.and_then(|at| index.pages.get(at)) {
                    c.visits = listed.visits;
                    c.visit_score = listed.visit_score;
                    c.last_visit = listed.last_visit;
                    c.bookmarked = listed.bookmarked;
                }
            }
            c.tab_id = Some(tab.id.clone());
            c.fresh = true;
            if prepare {
                out.filters
                    .get_or_insert_default()
                    .set(out.extra.len(), &c, true);
            }
            out.extra.push(c);
        }
        out
    }

    pub(super) fn open_at(&self, url: &str, literal: bool) -> Option<Suggestion> {
        let (url, id) = with_host_case(url, |url| {
            self.preferred.get(page_key(&with_root_slash(url)).as_str())
        })?;
        let opened = with_root_slash(&url);
        let key = page_key(&opened);
        let keyed = self.rows.get(id)?;
        let fragment = plain_fragment(&opened);
        let document = |url: &str| with_root_slash(url.split('#').next().unwrap_or(url));
        let same = |t: &&Open| {
            plain_fragment(&t.row.url) == fragment
                && (!literal || document(&t.row.url) == document(&opened))
        };
        let shown = Some(keyed)
            .filter(same)
            .or_else(|| {
                self.duplicates
                    .get(key.as_str())?
                    .iter()
                    .filter_map(|id| self.rows.get(id))
                    .find(same)
            })
            .or_else(|| (fragment.is_empty() && !literal).then_some(keyed))?;
        Some(shown.page(opened, &shown.row.title))
    }

    pub(super) fn on_one_page(&self, key: &str) -> bool {
        self.duplicates.contains_key(key)
    }

    pub(super) fn guessed(&self, guess: &str) -> Option<Suggestion> {
        let t = self.rows.get(self.addresses.get(&address_key(guess))?)?;
        Some(t.page(
            t.row.url.to_string(),
            if t.empty_custom { "" } else { &t.row.title },
        ))
    }

    pub(super) fn switch(
        &self,
        index: &SuggestionIndex,
        c: &Candidate,
        tab: Option<&TabId>,
    ) -> Suggestion {
        if let Some(open) = tab.and_then(|id| self.rows.get(id))
            && plain_fragment(&open.row.url) != plain_fragment(&c.url)
        {
            let at = with_root_slash(&open.row.url);
            let mut row = open.page(open.row.url.to_string(), &open.row.title);
            if let Suggestion::Page {
                bookmarked,
                visited,
                ..
            } = &mut row
            {
                *bookmarked = index.marks_at.contains_key(at.as_str());
                *visited = index
                    .visits_at
                    .get(at.as_str())
                    .is_some_and(|v| v.visits > 0);
            }
            return row;
        }
        c.row(tab)
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Hit {
    Listed(usize),
    Extra(usize),
}

impl Hit {
    pub(super) fn candidate<'a>(
        self,
        index: &'a SuggestionIndex,
        tabs: &'a Tabs,
    ) -> Option<&'a Candidate> {
        match self {
            Self::Listed(at) => index.pages.get(at),
            Self::Extra(at) => tabs.extra.get(at),
        }
    }
}

#[derive(Default)]
pub(super) struct Lru<K, V, const CAP: usize> {
    pub(super) generation: u64,
    pub(super) entries: Vec<(K, V)>,
}

impl<K, V, const CAP: usize> Lru<K, V, CAP> {
    pub(super) fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.entries.clear();
    }

    pub(super) fn promote(&mut self, at: usize) -> Option<&V> {
        let (selected, rest) = self.entries.get_mut(at..)?.split_first_mut()?;
        for later in rest.iter_mut().rev() {
            std::mem::swap(selected, later);
        }
        self.entries.last().map(|(_, value)| value)
    }

    pub(super) fn insert(&mut self, key: K, value: V) {
        if CAP == 0 {
            return;
        }
        if self.entries.len() == CAP {
            self.promote(0);
            self.entries.pop();
        }
        self.entries.push((key, value));
    }
}

type Scores = Arc<[(Hit, f64)]>;
pub(super) type Queries = Lru<String, Scores, QUERIES>;

pub(super) fn extends(prefix: &[u8], query: &[u8]) -> bool {
    query.starts_with(prefix) && prefix.iter().skip(1).any(|b| b & 0xc0 != 0x80)
}

impl Queries {
    fn lookup(&mut self, q: &str, one_word: bool) -> Option<(bool, Scores)> {
        let (at, (key, _)) = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, (key, _))| key == q || one_word && extends(key.as_bytes(), q.as_bytes()))
            .max_by_key(|(_, (key, _))| key.len())?;
        Some((key == q, self.promote(at)?.clone()))
    }
}

pub(super) fn scores<'a>(
    index: &'a SuggestionIndex,
    tabs: &'a Tabs,
    parsed: &'a Query,
    q: &str,
    filter: &'a QueryFilter,
    cache: Option<&mut Queries>,
) -> Box<dyn Iterator<Item = (Hit, f64)> + 'a> {
    let saved = index
        .ranges()
        .flat_map(move |range| index.filters.scores(filter, parsed, &index.pages, range))
        .map(|(at, score)| (Hit::Listed(at), score));
    let extra = || {
        tabs.extra
            .iter()
            .enumerate()
            .map(|(at, c)| (at, parsed.score(c)))
            .filter(|(_, m)| *m > 0.0)
    };
    let indexed = tabs
        .filters
        .iter()
        .flat_map(move |planes| planes.scores(filter, parsed, &tabs.extra, 0..tabs.extra.len()));
    let extra = indexed
        .chain(tabs.filters.is_none().then(extra).into_iter().flatten())
        .map(|(at, m)| (Hit::Extra(at), m));
    let mut hits = saved.chain(extra);
    let Some(cache) = cache.filter(|_| q.len() <= MAX_QUERY_BYTES) else {
        return Box::new(hits);
    };
    let scores = match cache.lookup(q, parsed.tokens.len() == 1) {
        Some((true, prev)) => {
            return Box::new((0..prev.len()).filter_map(move |i| prev.get(i).copied()));
        }
        Some((false, prev)) => prev
            .iter()
            .filter_map(|&(hit, _)| {
                let m = parsed.score(hit.candidate(index, tabs)?);
                (m > 0.0).then_some((hit, m))
            })
            .collect::<Scores>(),
        None => {
            let first: Vec<_> = hits.by_ref().take(MAX_HITS + 1).collect();
            if first.len() > MAX_HITS {
                return Box::new(first.into_iter().chain(hits));
            }
            first.into()
        }
    };
    cache.insert(q.to_string(), scores.clone());
    Box::new((0..scores.len()).filter_map(move |i| scores.get(i).copied()))
}
