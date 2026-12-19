mod actions;
use actions::match_command_actions;
pub use actions::{PreparedAction, match_actions};
mod groups;
pub use groups::{GroupMatch, matching_groups};
mod history;
mod incremental;
pub use incremental::IncrementalIndex;
mod matches;
use matches::{Planes, QueryFilter};
use std::ops::Range;
use std::sync::Arc;
mod indexed_url;
use indexed_url::{IndexedUrl, clip, words_of};
use memchr::memmem::Finder;

use crate::Millis;
use crate::TabId;
use crate::bangs::{BangMatch, Bangs};
use crate::calc::calculate;
use crate::engines::SearchEngine;
use crate::providers::{
    ExtensionCandidate, ExtensionOpen, ProviderSection, extension_suggestions,
    global_provider_rows, provider_scope_rows,
};
use crate::site_search::{ScopeKind, SearchScope, scoped_search_url};
use crate::url::{
    display_url, email_domain_url, fixup_url, host_of, preserve_chrome_scheme, same_address,
    spaced_address_guess,
};
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, HashSet};

const DAY_MS: f64 = 86_400_000.0;
const MAX_INDEXED_SHOWN: usize = 2048;
const MAX_INDEXED_TITLE: usize = 512;
const LEADING_PAGE_ROWS: usize = 3;
const LEADING_ROWS: usize = 5;
const MAX_ACTION_ROWS: usize = 4;
const CURRENT_PAGE_DERANK: f64 = 80.0;
const OPEN_TAB_BONUS: f64 = 6.0;
const BOOKMARK_BONUS: f64 = 20.0;
const STRONG_MATCH: f64 = 40.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Suggestion {
    Page {
        url: String,
        title: String,
        favicon: Option<String>,
        tab_id: Option<TabId>,
        bookmarked: bool,
        visited: bool,
    },
    Search {
        query: String,
        url: String,
        engine: String,
        suggested: bool,
        bang: bool,
    },
    Calc {
        expression: String,
        value: String,
        url: String,
    },
    Action {
        id: String,
        title: String,
        hint: Option<String>,
        icon: Option<String>,
    },
    Extension {
        id: String,
        title: String,
        icon: Option<String>,
        open: ExtensionOpen,
    },
    Provider {
        provider_id: String,
        provider: String,
        title: String,
        url: String,
        subtitle: Option<String>,
        icon: Option<String>,
    },
}

impl Suggestion {
    pub fn key(&self) -> String {
        match self {
            Suggestion::Page {
                url,
                tab_id: Some(_),
                ..
            } => format!("tab:{}", page_key(url)),
            Suggestion::Page { url, .. } => format!("page:{}", with_root_slash(url)),
            Suggestion::Search { url, .. } => format!("search:{url}"),
            Suggestion::Calc { expression, .. } => format!("calc:{expression}"),
            Suggestion::Action { id, .. } => format!("action:{id}"),
            Suggestion::Extension { id, open, .. } => format!(
                "extension:{}:{id}",
                match open {
                    ExtensionOpen::Action => "action",
                    ExtensionOpen::Options => "options",
                }
            ),
            Suggestion::Provider {
                provider_id, url, ..
            } => format!("provider:{provider_id}:{}", page_key(url)),
        }
    }

    pub fn url(&self) -> Option<&str> {
        match self {
            Suggestion::Page { url, .. }
            | Suggestion::Search { url, .. }
            | Suggestion::Calc { url, .. }
            | Suggestion::Provider { url, .. } => Some(url),
            Suggestion::Action { .. } | Suggestion::Extension { .. } => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SuggestionResult {
    pub items: Vec<Suggestion>,
    pub completion: String,
    pub exact_action_yielded: bool,
    pub via: Vec<(String, SuggestionVia)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SuggestionVia {
    Literal,
    RenamedTab,
    EngineSite,
    SearchFirstInline,
    SpacedAddress,
    OpenTab,
    LeadingTab,
    MatchingTab,
    PathSegment,
}

impl SuggestionVia {
    pub fn as_str(self) -> &'static str {
        match self {
            SuggestionVia::Literal => "literal",
            SuggestionVia::RenamedTab => "renamed_tab",
            SuggestionVia::EngineSite => "engine_site",
            SuggestionVia::SearchFirstInline => "search_first_inline",
            SuggestionVia::SpacedAddress => "spaced_address",
            SuggestionVia::OpenTab => "open_tab",
            SuggestionVia::LeadingTab => "leading_tab",
            SuggestionVia::MatchingTab => "matching_tab",
            SuggestionVia::PathSegment => "path_segment",
        }
    }
}

impl SuggestionResult {
    pub fn via_of(&self, chosen: &Suggestion) -> Option<SuggestionVia> {
        let key = chosen.key();
        self.via
            .iter()
            .find(|(at, _)| *at == key)
            .map(|(_, via)| *via)
    }
}

fn shown_via(
    items: &[Suggestion],
    tagged: &[(Suggestion, SuggestionVia)],
) -> Vec<(String, SuggestionVia)> {
    let mut shown: Vec<(String, SuggestionVia)> = Vec::new();
    for item in items {
        if let Some((_, via)) = tagged.iter().rev().find(|(s, _)| s == item) {
            let key = item.key();
            if !shown.iter().any(|(at, _)| *at == key) {
                shown.push((key, *via));
            }
        }
    }
    shown
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandAction {
    pub id: String,
    pub title: String,
    pub keywords: Vec<String>,
    pub hint: Option<String>,
    pub icon: Option<String>,
}

#[derive(Clone, Copy, Debug)]
pub struct PageRow<'a> {
    pub url: &'a str,
    pub title: &'a str,
    pub favicon: Option<&'a str>,
    pub visits: u32,
    pub last_visit: Millis,
}

#[derive(Clone, Copy, Debug)]
pub struct OpenTabRow<'a> {
    pub id: &'a TabId,
    pub url: &'a str,
    pub title: &'a str,
    pub custom_title: Option<&'a str>,
    pub favicon: Option<&'a str>,
}

pub fn document_key(url: &str) -> &str {
    let doc = url.split('#').next().unwrap_or(url);
    doc.strip_suffix('/').unwrap_or(doc)
}

pub fn route_of(url: &str) -> &str {
    match url.find('#') {
        Some(at) if url[at..].starts_with("#/") || url[at..].starts_with("#!/") => &url[at..],
        _ => "",
    }
}

pub fn page_key(url: &str) -> String {
    format!("{}{}", document_key(url), route_of(url))
}

fn plain_fragment(url: &str) -> &str {
    match url.find('#') {
        Some(at) if route_of(url).is_empty() => &url[at..],
        _ => "",
    }
}

pub fn with_root_slash(url: &str) -> String {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    let after = if lower.starts_with("https://") {
        8
    } else if lower.starts_with("http://") {
        7
    } else {
        return url.to_owned();
    };
    let host_end = url[after..]
        .find(['/', '?', '#'])
        .map_or(url.len(), |i| after + i);
    if url[host_end..].starts_with('/') {
        url.to_owned()
    } else {
        format!("{}/{}", &url[..host_end], &url[host_end..])
    }
}

fn log_visits(visits: u32) -> f64 {
    (1.0 + f64::from(visits)).log2() * 8.0
}

#[derive(Clone, Debug, PartialEq)]
struct Candidate {
    url: Arc<str>,
    title: Arc<str>,
    favicon: Option<Arc<str>>,
    visits: u32,
    visit_score: f64,
    last_visit: Millis,
    bookmarked: bool,
    key: Arc<str>,
    shown: IndexedUrl,
    title_lower: String,
    title_words: String,
    host_lower: String,
    origin: Option<String>,
    tab_id: Option<TabId>,
    fresh: bool,
    renamed: bool,
}

impl Candidate {
    fn new(url: &str, title: &str, favicon: Option<&str>) -> Self {
        Self::from_saved(
            &SavedRow {
                url: Arc::from(url),
                title: Arc::from(title),
                favicon: favicon.map(Arc::from),
                visits: 0,
            },
            0,
            page_key(url).into(),
        )
    }

    fn from_saved(row: &SavedRow, last_visit: Millis, key: Arc<str>) -> Self {
        let url = row.url.as_ref();
        let title = row.title.as_ref();
        let shown = IndexedUrl::new(url);
        let title_lower = clip(title, MAX_INDEXED_TITLE).to_lowercase();
        let host_lower = shown
            .lower
            .split(['/', '?', '#'])
            .next()
            .unwrap_or("")
            .to_owned();
        let lower_url = url.get(..8).unwrap_or(url).to_ascii_lowercase();
        let origin =
            (lower_url.starts_with("https://") || lower_url.starts_with("http://")).then(|| {
                let after = url.find("://").map_or(0, |i| i + 3);
                let end = url[after..]
                    .find(['/', '?', '#'])
                    .map_or(url.len(), |i| after + i);
                url[..end].to_owned()
            });
        Candidate {
            url: row.url.clone(),
            title: row.title.clone(),
            favicon: row.favicon.clone(),
            visits: row.visits,
            visit_score: log_visits(row.visits),
            last_visit,
            bookmarked: false,
            key,
            title_words: words_of(&title_lower),
            shown,
            title_lower,
            host_lower,
            origin: origin.filter(|o| o.len() > o.find("://").map_or(0, |i| i + 3)),
            tab_id: None,
            fresh: false,
            renamed: false,
        }
    }

    fn merge_mark(&mut self, mark: &Candidate, slash: &str) {
        self.bookmarked = true;
        if !mark.title.is_empty()
            && mark.title_lower != self.title_lower
            && with_root_slash(&mark.url) == slash
        {
            self.title = mark.title.clone();
            self.title_lower = format!("{}\n{}", mark.title_lower, self.title_lower);
            self.title_words = words_of(&self.title_lower);
        }
    }

    fn row(&self, tab_id: Option<&TabId>) -> Suggestion {
        Suggestion::Page {
            url: self.url.to_string(),
            title: self.title.to_string(),
            favicon: self.favicon.as_deref().map(str::to_owned),
            tab_id: tab_id.cloned(),
            bookmarked: self.bookmarked,
            visited: self.visits > 0,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct SuggestionIndex {
    pages: Vec<Candidate>,
    filters: Planes,
    by_key: HashMap<Arc<str>, usize>,
    visits_at: HashMap<Arc<str>, SavedRow>,
    marks_at: HashMap<Arc<str>, SavedRow>,
    hosts: HashMap<Arc<str>, usize>,
    history: Vec<Range<usize>>,
    vacant: Vec<usize>,
    redirect_keys: HashSet<Arc<str>>,
    suffix: Vec<Range<usize>>,
    duplicate_marks: HashMap<Arc<str>, SavedRow>,
    order: Option<Vec<incremental::Rank>>,
}

#[derive(Clone, Debug, PartialEq)]
struct SavedRow {
    url: Arc<str>,
    title: Arc<str>,
    favicon: Option<Arc<str>>,
    visits: u32,
}

mod index;

#[derive(Clone, Copy)]
pub struct SuggestOptions<'a> {
    pub limit: usize,
    pub now: Millis,
    pub engine: &'a SearchEngine,
    pub website_first: bool,
    pub remote: &'a [String],
    pub remote_sites: &'a [(String, String)],
    pub actions: &'a [CommandAction],
    pub prepared_actions: &'a [Arc<PreparedAction>],
    pub exact_group_opens: &'a [CommandAction],
    pub group_actions: &'a [CommandAction],
    pub current_tab: Option<&'a TabId>,
    pub current_url: Option<&'a str>,
    pub prevent_inline: bool,
    pub switch_to_open_tab: bool,
    pub bangs: Option<&'a Bangs>,
    pub scope: Option<&'a SearchScope>,
    pub extensions: &'a [ExtensionCandidate],
    pub providers: &'a [ProviderSection],
}

impl<'a> SuggestOptions<'a> {
    pub fn new(engine: &'a SearchEngine, now: Millis) -> Self {
        SuggestOptions {
            limit: 8,
            now,
            engine,
            website_first: true,
            remote: &[],
            remote_sites: &[],
            actions: &[],
            prepared_actions: &[],
            exact_group_opens: &[],
            group_actions: &[],
            current_tab: None,
            current_url: None,
            prevent_inline: false,
            switch_to_open_tab: true,
            bangs: None,
            scope: None,
            extensions: &[],
            providers: &[],
        }
    }
}

struct QueryToken {
    raw: String,
    spaced: String,
    is_word: bool,
    at_least_3_chars: bool,
}

struct Query {
    q_finder: Finder<'static>,
    spaced_q: Finder<'static>,
    q_at_least_2_chars: bool,
    tokens: Vec<QueryToken>,
    needle: Finder<'static>,
    word: bool,
    segment_starts: Option<[Finder<'static>; 2]>,
}

fn finder(needle: &str) -> Finder<'static> {
    Finder::new(needle).into_owned()
}

fn has(haystack: &str, needle: &Finder<'_>) -> bool {
    needle.find(haystack.as_bytes()).is_some()
}

fn is_word(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

impl Query {
    fn new(q: &str) -> Self {
        let tokens: Vec<QueryToken> = q
            .split_whitespace()
            .map(|token| QueryToken {
                raw: token.to_owned(),
                spaced: format!(" {token}"),
                is_word: is_word(token),
                at_least_3_chars: token.chars().count() >= 3,
            })
            .collect();
        let needle = tokens
            .iter()
            .max_by_key(|t| t.raw.len())
            .map(|t| finder(&t.raw))
            .unwrap_or_else(|| finder(""));
        Query {
            segment_starts: (!q.contains(['.', '/']))
                .then(|| [finder(&format!(".{q}")), finder(&format!("/{q}"))]),
            word: is_word(q),
            q_at_least_2_chars: q.chars().count() >= 2,
            spaced_q: finder(&format!(" {q}")),
            needle,
            tokens,
            q_finder: finder(q),
        }
    }

    fn at_segment_start(&self, shown: &str) -> bool {
        self.segment_starts
            .as_ref()
            .is_some_and(|[a, b]| has(shown, a) || has(shown, b))
    }

    fn score_words(&self, c: &Candidate) -> f64 {
        let (shown, title) = (c.shown.lower.as_str(), c.title_lower.as_str());
        if !has(shown, &self.needle) && !has(title, &self.needle) {
            return 0.0;
        }
        let mut s = 0.0;
        if c.shown.has_space {
            if shown.as_bytes().starts_with(self.q_finder.needle()) {
                s = 100.0;
            } else if self.at_segment_start(shown) {
                s = 60.0;
            } else if has(shown, &self.q_finder) {
                s = 30.0;
            }
        }
        match self.q_finder.find(title.as_bytes()) {
            Some(0) => s += 40.0,
            Some(_) => s += 20.0,
            None => {}
        }
        if s > 0.0 {
            return s;
        }
        for token in &self.tokens {
            if token.is_word && c.title_words.contains(&token.spaced) {
                s += 15.0;
            } else if token.is_word && c.shown.words.contains(&token.spaced) {
                s += 10.0;
            } else if token.at_least_3_chars
                && (title.contains(token.raw.as_str()) || shown.contains(token.raw.as_str()))
            {
                s += 5.0;
            } else {
                return 0.0;
            }
        }
        s
    }

    fn score(&self, c: &Candidate) -> f64 {
        if self.tokens.len() == 1 {
            self.score_word(c, true, true)
        } else {
            self.score_words(c)
        }
    }
}

#[derive(Clone)]
struct Ranked<'c> {
    c: &'c Candidate,
    tab: Option<TabId>,
    m: f64,
    s: f64,
}

const TOP_RANKED_HEAP_MAX: usize = 256;

struct TopRanked<'c> {
    ranked: Ranked<'c>,
    order: usize,
}

impl PartialEq for TopRanked<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for TopRanked<'_> {}

impl PartialOrd for TopRanked<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for TopRanked<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .ranked
            .s
            .total_cmp(&self.ranked.s)
            .then_with(|| self.order.cmp(&other.order))
    }
}

fn inline_match(c: &Candidate, q: &str) -> bool {
    (c.host_lower.starts_with(q) && c.origin.is_some())
        || (!c.shown.clipped
            && q.contains('/')
            && !c.shown.display.contains(['?', '#'])
            && c.shown.lower.starts_with(q))
}

fn inline_target(q: &str, c: &Candidate) -> (String, String) {
    let host = c
        .shown
        .display
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .to_owned();
    match (&c.origin, segment_end(q, c)) {
        (Some(origin), _) if host.to_lowercase().starts_with(q) => (host, format!("{origin}/")),
        (Some(origin), Some(slash)) => (
            c.shown.display[..=slash].to_owned(),
            format!("{origin}{}", &c.shown.display[host.len()..=slash]),
        ),
        (Some(_), None)
            if c.url.ends_with('/')
                && typed_end(&c.shown.display, q).is_some_and(|at| at < c.shown.display.len()) =>
        {
            (format!("{}/", c.shown.display), c.url.to_string())
        }
        _ => (c.shown.display.clone(), c.url.to_string()),
    }
}

fn typed_end(text: &str, q: &str) -> Option<usize> {
    let mut rest = q;
    for (at, ch) in text.char_indices() {
        if rest.is_empty() {
            return Some(at);
        }
        for lower in ch.to_lowercase() {
            rest = rest
                .strip_prefix(lower)
                .or_else(|| rest.strip_prefix('ς').filter(|_| lower == 'σ'))?;
        }
    }
    rest.is_empty().then_some(text.len())
}

fn address_break(text: &str) -> Option<usize> {
    text.bytes().position(|b| matches!(b, b'/' | b'?' | b'#'))
}

fn path_start(display: &str) -> Option<usize> {
    address_break(display).filter(|&at| display.as_bytes()[at] == b'/')
}

fn folder_end(display: &str, path: &str, q: &str) -> Option<usize> {
    let host_len = path_start(display)?;
    let typed = typed_end(display, q)?;
    let slash = typed + address_break(&display[typed..])?;
    let folder = &display[..=slash];
    let folder_path = &folder[host_len..];
    (folder.ends_with('/')
        && folder.bytes().all(|b| b != b'?' && b != b'#')
        && path.len() > folder_path.len()
        && path.starts_with(folder_path))
    .then_some(slash)
}

fn segment_end(q: &str, c: &Candidate) -> Option<usize> {
    let path = c.url.strip_prefix(c.origin.as_deref()?)?;
    folder_end(&c.shown.display, path, q)
}

struct Segment<'c> {
    visits: u64,
    top_s: f64,
    pick: Option<Ranked<'c>>,
    pick_cut: bool,
    folder: Option<(f64, &'c Candidate)>,
}

fn segment_of<'c>(q: &str, c: &'c Candidate) -> Option<(&'c str, Option<usize>, bool)> {
    let typed = typed_end(&c.shown.display, q)?;
    let host_len = path_start(&c.shown.display).unwrap_or(0);
    if let Some(cut) = segment_end(q, c) {
        return Some((&c.shown.display[host_len..cut], Some(cut), true));
    }
    let page_end = c
        .shown
        .display
        .find(['?', '#'])
        .unwrap_or(c.shown.display.len());
    if typed > page_end || c.shown.clipped {
        return None;
    }
    let page = &c.shown.display[host_len.min(page_end)..page_end];
    let page = if page_end < c.shown.display.len() {
        page.strip_suffix('/').unwrap_or(page)
    } else {
        page
    };
    Some((page, None, inline_match(c, q)))
}

fn typed_is_page(c: &Candidate, q: &str) -> bool {
    (!c.shown.clipped && q == c.shown.lower) || q == c.host_lower
}

struct Output {
    items: Vec<Suggestion>,
    seen: HashSet<String>,
    limit: usize,
}

impl Output {
    fn push(&mut self, row: Suggestion) {
        if self.items.len() >= self.limit {
            return;
        }
        if self.seen.insert(row.key()) {
            self.items.push(row);
        }
    }
}

fn dedupe_remote<'r>(remote: &'r [String], query: &str) -> Vec<&'r str> {
    let mut seen = HashSet::from([query.trim().to_lowercase()]);
    remote
        .iter()
        .map(|r| r.trim())
        .filter(|r| !r.is_empty() && seen.insert(r.to_lowercase()))
        .collect()
}

fn is_subsequence(needle: &str, haystack: &str) -> bool {
    let mut rest = haystack.chars();
    needle.chars().all(|n| rest.any(|h| h == n))
}

fn match_limit(query_len: usize, exact: usize, short_limit: usize) -> usize {
    let normal = if query_len >= 4 {
        short_limit * 2
    } else {
        short_limit
    };
    normal.max(exact).min(MAX_ACTION_ROWS)
}

fn action_row(action: &CommandAction) -> Suggestion {
    Suggestion::Action {
        id: action.id.clone(),
        title: action.title.clone(),
        hint: action.hint.clone(),
        icon: action.icon.clone(),
    }
}

fn strip_web_scheme(query: &str) -> &str {
    let head = query.get(..8).unwrap_or(query).to_ascii_lowercase();
    let cut = if head.starts_with("https://") {
        8
    } else if head.starts_with("http://") {
        7
    } else {
        return query;
    };
    match query[cut..].chars().next() {
        Some(c) if !c.is_whitespace() => &query[cut..],
        _ => query,
    }
}

pub fn build_suggestions(
    raw: &str,
    index: &SuggestionIndex,
    tabs: &[OpenTabRow<'_>],
    options: &SuggestOptions<'_>,
) -> SuggestionResult {
    let query = raw.trim();
    let provider_scope = options
        .scope
        .is_some_and(|scope| scope.kind == ScopeKind::Provider);
    if query.is_empty() && !provider_scope {
        return SuggestionResult::default();
    }
    let mut out = Output {
        items: Vec::new(),
        seen: HashSet::new(),
        limit: options.limit,
    };
    let engine = options.engine;
    if let Some(scope) = options.scope {
        return scoped_suggestions(query, scope, index, tabs, options);
    }
    if let Some(found) = options.bangs.and_then(|b| b.find(query)) {
        return bang_suggestions(found, index, tabs, options);
    }
    if let Some(text) = query.strip_prefix('?') {
        let text = text.trim();
        if text.is_empty() {
            return SuggestionResult::default();
        }
        out.push(Suggestion::Search {
            query: text.to_owned(),
            url: engine.search_url(text),
            engine: engine.name.clone(),
            suggested: false,
            bang: false,
        });
        for remote in dedupe_remote(options.remote, text).into_iter().take(4) {
            out.push(Suggestion::Search {
                query: remote.to_owned(),
                url: engine.search_url(remote),
                engine: engine.name.clone(),
                suggested: true,
                bang: false,
            });
        }
        return SuggestionResult {
            items: out.items,
            ..Default::default()
        };
    }
    let bare = strip_web_scheme(query);
    let q = bare.to_lowercase();
    let parsed = Query::new(&q);
    let one_word = parsed.tokens.len() == 1;
    let no_inline = options.prevent_inline
        || (one_word && raw.len() != query.len() && raw.ends_with(char::is_whitespace));
    let completes = one_word && !no_inline;
    let current_key = options.current_url.map(page_key);

    let mut tab_of: HashMap<std::borrow::Cow<'_, str>, &TabId> = HashMap::with_capacity(tabs.len());
    let mut page_tabs: Vec<(usize, &TabId)> = Vec::new();
    let mut extra: Vec<Candidate> = Vec::new();
    for tab in tabs
        .iter()
        .filter(|t| !t.url.is_empty() && Some(t.id) != options.current_tab)
    {
        let key = if route_of(tab.url).is_empty() {
            std::borrow::Cow::Borrowed(document_key(tab.url))
        } else {
            std::borrow::Cow::Owned(page_key(tab.url))
        };
        let renamed = tab.custom_title.filter(|t| !t.is_empty());
        if tab_of.contains_key(&key) && renamed.is_none() {
            continue;
        }
        let listed_at = index.by_key.get(key.as_ref()).copied();
        tab_of.insert(key, tab.id);
        if let Some(at) = listed_at
            && renamed.is_none()
        {
            page_tabs.push((at, tab.id));
            continue;
        }
        let mut c = Candidate::new(tab.url, renamed.unwrap_or(tab.title), tab.favicon);
        if let Some(name) = renamed {
            c.title_lower = format!("{}\n{}", name.to_lowercase(), tab.title.to_lowercase());
            c.title_words = words_of(&c.title_lower);
            c.renamed = true;
            if let Some(at) = listed_at {
                let listed = &index.pages[at];
                c.visits = listed.visits;
                c.visit_score = listed.visit_score;
                c.last_visit = listed.last_visit;
                c.bookmarked = listed.bookmarked;
            }
        }
        c.tab_id = Some(tab.id.clone());
        c.fresh = true;
        extra.push(c);
    }
    page_tabs.sort_unstable_by_key(|(at, _)| *at);
    let renamed_keys: HashSet<&str> = extra
        .iter()
        .filter(|c| c.renamed)
        .map(|c| c.key.as_ref())
        .collect();

    let keep = options.limit.saturating_add(1);
    let use_heap = keep <= TOP_RANKED_HEAP_MAX;
    let mut ranked_heap: BinaryHeap<TopRanked<'_>> = if use_heap {
        BinaryHeap::with_capacity(keep)
    } else {
        BinaryHeap::new()
    };
    let mut ranked_all: Vec<TopRanked<'_>> = Vec::new();
    let mut tab_rows: Vec<Ranked<'_>> = Vec::new();
    let mut inline: Option<Ranked<'_>> = None;
    let by_segment = q.contains('/');
    let mut segments: HashMap<&str, Segment<'_>> = HashMap::new();
    let mut segment_counted_pages: HashSet<&str> = HashSet::new();
    let mut order = 0usize;
    let mut score_floor = f64::NEG_INFINITY;
    let has_renamed = !renamed_keys.is_empty();
    let filter = QueryFilter::new(&parsed);
    let hits = index
        .ranges()
        .flat_map(|range| index.filters.scores(&filter, &parsed, &index.pages, range));
    for (page_idx, listed, c, m) in index
        .ordered(hits)
        .map(|(i, score)| (i, true, &index.pages[i], score))
        .chain(
            extra
                .iter()
                .map(|c| (usize::MAX, false, c, parsed.score(c))),
        )
    {
        if listed && m + f64::from(index.filters.max_boost[page_idx]) < score_floor {
            continue;
        }
        if listed && has_renamed && renamed_keys.contains(c.key.as_ref()) {
            continue;
        }
        if m <= 0.0 {
            continue;
        }
        let current = current_key.as_deref() == Some(c.key.as_ref());
        let derank = if current { CURRENT_PAGE_DERANK } else { 0.0 };
        let last = if c.fresh { options.now } else { c.last_visit };
        let age = if last > 0 {
            ((options.now - last) as f64 / DAY_MS).clamp(0.0, 30.0)
        } else {
            10.0
        };
        let tab_ref = if listed {
            page_tabs
                .binary_search_by_key(&page_idx, |(at, _)| *at)
                .ok()
                .map(|at| page_tabs[at].1)
        } else {
            c.tab_id.as_ref()
        };
        let s = m + c.visit_score - age
            + if c.bookmarked { BOOKMARK_BONUS } else { 0.0 }
            + if tab_ref.is_some() {
                OPEN_TAB_BONUS
            } else {
                0.0
            }
            - derank;
        if completes && (c.visits > 0 || (by_segment && c.bookmarked)) {
            let ranked = || Ranked {
                c,
                tab: tab_ref.cloned(),
                m,
                s,
            };
            if by_segment {
                if let Some((path, cut, completable)) = segment_of(&q, c) {
                    let segment = segments.entry(path).or_insert_with(|| Segment {
                        visits: 0,
                        top_s: f64::NEG_INFINITY,
                        pick: None,
                        pick_cut: false,
                        folder: None,
                    });
                    if completable && cut.is_none() && segment.folder.is_none_or(|(at, _)| s > at) {
                        segment.folder = Some((s, c));
                    }
                    if c.visits > 0 {
                        if !current && (!c.renamed || segment_counted_pages.insert(c.key.as_ref()))
                        {
                            segment.visits += u64::from(c.visits);
                        }
                        segment.top_s = segment.top_s.max(s);
                    }
                    if completable
                        && c.visits > 0
                        && segment.pick.as_ref().is_none_or(|p| {
                            cut.is_some()
                                .cmp(&segment.pick_cut)
                                .then(s.total_cmp(&p.s))
                                .is_gt()
                        })
                    {
                        segment.pick = Some(ranked());
                        segment.pick_cut = cut.is_some();
                    }
                }
            } else if inline.as_ref().is_none_or(|i| s > i.s) && inline_match(c, &q) {
                inline = Some(ranked());
            }
        }
        if let Some(tab) = tab_ref {
            tab_rows.push(Ranked {
                c,
                tab: Some(tab.clone()),
                m,
                s,
            });
        }
        if use_heap {
            if ranked_heap.len() < keep {
                ranked_heap.push(TopRanked {
                    ranked: Ranked {
                        c,
                        tab: tab_ref.cloned(),
                        m,
                        s,
                    },
                    order,
                });
            } else if ranked_heap
                .peek()
                .is_some_and(|worst| worst.ranked.s.total_cmp(&s).is_lt())
                && let Some(mut worst) = ranked_heap.peek_mut()
            {
                *worst = TopRanked {
                    ranked: Ranked {
                        c,
                        tab: tab_ref.cloned(),
                        m,
                        s,
                    },
                    order,
                };
            }
            if !by_segment
                && page_tabs.is_empty()
                && ranked_heap.len() == keep
                && let Some(worst) = ranked_heap.peek()
            {
                score_floor = if completes {
                    inline
                        .as_ref()
                        .map_or(f64::NEG_INFINITY, |i| i.s.min(worst.ranked.s))
                } else {
                    worst.ranked.s
                };
            }
        } else {
            ranked_all.push(TopRanked {
                ranked: Ranked {
                    c,
                    tab: tab_ref.cloned(),
                    m,
                    s,
                },
                order,
            });
        }
        order += 1;
    }
    let mut segment_cut = false;
    let mut segment_folder: Option<&Candidate> = None;
    if let Some((_, picked)) = segments
        .into_iter()
        .filter(|(_, segment)| segment.pick.is_some())
        .max_by(|(a, sa), (b, sb)| {
            sa.visits
                .cmp(&sb.visits)
                .then(sa.top_s.total_cmp(&sb.top_s))
                .then_with(|| b.cmp(a))
        })
    {
        segment_cut = picked.pick_cut;
        segment_folder = picked.folder.map(|(_, c)| c);
        inline = picked.pick;
    }
    let ranked: Vec<Ranked<'_>> = if use_heap {
        ranked_heap
            .into_sorted_vec()
            .into_iter()
            .map(|t| t.ranked)
            .collect()
    } else {
        if keep < ranked_all.len() {
            ranked_all.select_nth_unstable(keep);
            ranked_all.truncate(keep);
        }
        ranked_all.sort_unstable();
        ranked_all.into_iter().map(|t| t.ranked).collect()
    };
    tab_rows.sort_by(|a, b| b.m.total_cmp(&a.m).then(b.s.total_cmp(&a.s)));

    let typed = fixup_url(query)
        .map(|url| preserve_chrome_scheme(query, url))
        .or_else(|| email_domain_url(query));
    let guessed = if typed.is_none() {
        spaced_address_guess(query)
    } else {
        None
    };
    let search = Suggestion::Search {
        query: query.to_owned(),
        url: engine.search_url(query),
        engine: engine.name.clone(),
        suggested: false,
        bang: false,
    };
    let calc = calculate(query);
    let action_hits = match_command_actions(
        query,
        options.actions,
        options.prepared_actions,
        MAX_ACTION_ROWS,
    );
    let (exact, other) = action_hits.split_at(action_hits.partition_point(|(_, _, exact)| *exact));
    let exact_action = exact.first().copied();
    let target = inline.as_ref().map(|i| {
        let (text, url) = inline_target(&q, i.c);
        let saved = segment_cut
            .then(|| {
                segment_folder.map(|c| c.url.to_string()).or_else(|| {
                    let folder = url.strip_suffix('/')?;
                    let row = index.visits_at.get(folder);
                    row.or_else(|| index.marks_at.get(folder))
                        .map(|saved| saved.url.to_string())
                })
            })
            .flatten();
        (text, saved.unwrap_or(url))
    });
    let inline_page = target.as_ref().and_then(|(text, url)| {
        let suffix = &text[typed_end(text, &q)?..];
        (options.limit > 0 && !suffix.is_empty()).then_some((url, suffix))
    });

    let open_tab_at = |url: &str, literal: bool| -> Option<Suggestion> {
        if tabs.is_empty() || !options.switch_to_open_tab {
            return None;
        }
        let opened = with_root_slash(url);
        let key = page_key(&opened);
        let fragment = plain_fragment(&opened);
        let document = |url: &str| with_root_slash(url.split('#').next().unwrap_or(url));
        let same_page = |t: &&OpenTabRow<'_>| {
            plain_fragment(t.url) == fragment && (!literal || document(t.url) == document(&opened))
        };
        let keyed = tab_of
            .get(key.as_str())
            .and_then(|&tab| tabs.iter().find(|t| *t.id == *tab));
        let shown = keyed
            .filter(same_page)
            .or_else(|| {
                tabs.iter().find(|t| {
                    Some(t.id) != options.current_tab && page_key(t.url) == key && same_page(t)
                })
            })
            .or(keyed.filter(|_| fragment.is_empty() && !literal))?;
        Some(Suggestion::Page {
            url: opened,
            title: shown
                .custom_title
                .filter(|t| !t.is_empty())
                .unwrap_or(shown.title)
                .to_owned(),
            favicon: shown.favicon.map(str::to_owned),
            tab_id: Some(shown.id.clone()),
            bookmarked: false,
            visited: false,
        })
    };
    let known = |url: &str| -> Option<(Suggestion, bool)> {
        let c = &index.pages[*index.by_key.get(page_key(url).as_str())?];
        let opened = with_root_slash(url);
        if with_root_slash(&c.url) == opened {
            return Some((c.row(None), false));
        }
        let visit = index.visits_at.get(opened.as_str());
        let mark = index.marks_at.get(opened.as_str());
        let (title, favicon) = match visit.or(mark) {
            Some(saved) => (
                saved.title.to_string(),
                saved.favicon.as_deref().map(str::to_owned),
            ),
            None => (c.title.to_string(), c.favicon.as_deref().map(str::to_owned)),
        };
        let row = Suggestion::Page {
            url: visit.map_or(opened, |v| v.url.to_string()),
            title,
            favicon,
            tab_id: None,
            bookmarked: mark.is_some(),
            visited: visit.is_some_and(|v| v.visits > 0),
        };
        Some((row, true))
    };
    let literal = |is: bool| is.then_some(SuggestionVia::Literal);
    let mut tagged: Vec<(Suggestion, SuggestionVia)> = Vec::new();
    let mut tag = |row: Suggestion, via: Option<SuggestionVia>| {
        if let Some(via) = via {
            tagged.push((row.clone(), via));
        }
        row
    };
    let renamed_tab = |c: &Candidate| c.renamed.then_some(SuggestionVia::RenamedTab);

    let tabs_lead = options.switch_to_open_tab && options.website_first && guessed.is_none();
    let can_lead = |r: &Ranked<'_>| r.m >= STRONG_MATCH && (!no_inline || typed_is_page(r.c, &q));
    let tab_leads = tab_rows.first().filter(|t| tabs_lead && can_lead(t));
    let site_tab = match (inline_page, &inline) {
        (Some((root, _)), Some(i)) if tabs_lead => tab_rows.iter().find(|t| {
            let origin = t.c.origin.as_deref().unwrap_or_default();
            let elsewhere =
                !i.c.origin
                    .as_deref()
                    .is_some_and(|o| o.eq_ignore_ascii_case(origin));
            t.m >= STRONG_MATCH
                && (elsewhere && t.m >= i.m && t.s > i.s
                    || format!("{origin}/").eq_ignore_ascii_case(root))
        }),
        _ => None,
    };
    let switch_row = |c: &Candidate, tab: Option<&TabId>| {
        let mut row = c.row(tab);
        if let Some(tab) = tab
            && let Some(open) = tabs.iter().find(|t| t.id == tab)
            && plain_fragment(open.url) != plain_fragment(&c.url)
            && let Suggestion::Page {
                url,
                title,
                favicon,
                bookmarked,
                visited,
                ..
            } = &mut row
        {
            let at = with_root_slash(open.url);
            *bookmarked = index.marks_at.contains_key(at.as_str());
            *visited = index
                .visits_at
                .get(at.as_str())
                .is_some_and(|v| v.visits > 0);
            *url = open.url.to_owned();
            *title = open
                .custom_title
                .filter(|t| !t.is_empty())
                .unwrap_or(open.title)
                .to_owned();
            *favicon = open.favicon.map(str::to_owned);
        }
        row
    };
    let matching_tab = |t: &Ranked<'_>| switch_row(t.c, t.tab.as_ref());

    let (extension_rows, extension_exact) =
        extension_suggestions(query, options.extensions, EXTENSION_ROWS);
    let completes_origin = |url: &str| {
        inline
            .as_ref()
            .and_then(|i| i.c.origin.as_deref())
            .is_some_and(|origin| url.strip_prefix(origin) == Some("/"))
    };
    let tab_at_inline = inline_page.and_then(|(url, _)| open_tab_at(url, completes_origin(url)));
    let site_tab_leads = tab_at_inline.is_none() && site_tab.is_some();
    let action_over_site_tab = exact_action.filter(|_| site_tab_leads);
    let completed_row = inline_page.map(|(url, _)| {
        known(url).unwrap_or_else(|| {
            let row = Suggestion::Page {
                url: url.clone(),
                title: String::new(),
                favicon: inline
                    .as_ref()
                    .and_then(|i| i.c.favicon.as_deref().map(str::to_owned)),
                tab_id: None,
                bookmarked: false,
                visited: false,
            };
            (row, false)
        })
    });
    let shown_inline = inline_page.filter(|_| !site_tab_leads);
    let below_site_tab = completed_row
        .as_ref()
        .filter(|_| site_tab_leads)
        .map(|(row, _)| row.clone());
    let first = if let Some((row, is_literal)) = completed_row {
        if let Some(tab) = tab_at_inline {
            tag(tab, Some(SuggestionVia::OpenTab))
        } else if let Some((action, _, _)) = action_over_site_tab {
            action_row(action)
        } else if let Some(t) = site_tab {
            tag(matching_tab(t), Some(SuggestionVia::MatchingTab))
        } else {
            let row = tag(row, literal(is_literal && !segment_cut));
            let row = tag(
                row,
                (!options.website_first).then_some(SuggestionVia::SearchFirstInline),
            );
            tag(row, segment_cut.then_some(SuggestionVia::PathSegment))
        }
    } else if let Some((action, _, _)) = exact_action {
        action_row(action)
    } else if let Some(url) = &typed {
        match (open_tab_at(url, true), known(url)) {
            (Some(tab), _) => tag(tab, Some(SuggestionVia::OpenTab)),
            (None, Some((row, is_literal))) => tag(row, literal(is_literal)),
            (None, None) => Suggestion::Page {
                url: url.clone(),
                title: String::new(),
                favicon: None,
                tab_id: None,
                bookmarked: false,
                visited: false,
            },
        }
    } else if let Some(row) = extension_rows.first().filter(|_| extension_exact) {
        row.clone()
    } else if let Some(best) = ranked
        .iter()
        .find(|b| !b.c.fresh || (options.switch_to_open_tab && can_lead(b)))
        .filter(|b| guessed.is_none() && options.website_first && can_lead(b))
    {
        let best_tab = best.tab.as_ref().filter(|_| options.switch_to_open_tab);
        match tab_leads.filter(|t| best_tab.is_none() && t.m >= best.m) {
            Some(t) => tag(matching_tab(t), Some(SuggestionVia::MatchingTab)),
            None => tag(switch_row(best.c, best_tab), renamed_tab(best.c)),
        }
    } else if let Some(t) = tab_leads {
        tag(matching_tab(t), Some(SuggestionVia::MatchingTab))
    } else {
        search.clone()
    };
    out.push(first);
    if let Some(t) = site_tab.filter(|_| action_over_site_tab.is_some()) {
        out.push(tag(matching_tab(t), Some(SuggestionVia::MatchingTab)));
    }
    if let Some(row) = below_site_tab {
        out.push(row);
    }
    out.push(search);
    let mut guess_row = None;
    if let Some(guess) = &guessed {
        let row = tabs
            .iter()
            .find(|t| Some(t.id) != options.current_tab && same_address(t.url, guess))
            .map(|t| Suggestion::Page {
                url: t.url.to_owned(),
                title: t.custom_title.unwrap_or(t.title).to_owned(),
                favicon: t.favicon.map(str::to_owned),
                tab_id: Some(t.id.clone()),
                bookmarked: false,
                visited: false,
            })
            .or_else(|| known(guess).map(|(row, is_literal)| tag(row, literal(is_literal))))
            .unwrap_or(Suggestion::Page {
                url: guess.clone(),
                title: String::new(),
                favicon: None,
                tab_id: None,
                bookmarked: false,
                visited: false,
            });
        guess_row = Some(row.clone());
        out.push(row);
    }
    if let Some(calc) = calc {
        out.push(Suggestion::Calc {
            url: engine.search_url(&calc.expression),
            expression: calc.expression,
            value: calc.display,
        });
    }
    if let Some((action, _, _)) = exact_action.filter(|_| shown_inline.is_some()) {
        out.push(action_row(action));
    }
    let action_limit = match_limit(
        query.chars().count(),
        options.exact_group_opens.len() + exact.len(),
        2,
    );
    let actions = other
        .iter()
        .filter(|(_, score, _)| *score >= 50.0)
        .map(|hit| hit.0);
    for action in options
        .exact_group_opens
        .iter()
        .chain(exact.iter().skip(1).map(|hit| hit.0))
        .chain(options.group_actions)
        .chain(actions)
        .take(action_limit - usize::from(exact_action.is_some()))
    {
        out.push(action_row(action));
    }
    for row in &extension_rows {
        out.push(row.clone());
    }
    let listed: Vec<&Ranked<'_>> = ranked
        .iter()
        .filter(|r| guessed.as_ref().is_none_or(|g| !same_address(&r.c.url, g)))
        .collect();
    let mut lead: Vec<&Ranked<'_>> = Vec::new();
    for r in &listed {
        if lead.len() >= LEADING_PAGE_ROWS {
            break;
        }
        if !lead.iter().any(|l| l.c.key == r.c.key) {
            lead.push(r);
        }
    }
    let bar = if lead.len() == LEADING_PAGE_ROWS {
        lead[LEADING_PAGE_ROWS - 1].m
    } else {
        0.0
    };
    for t in tab_rows.iter().take(LEADING_ROWS) {
        if lead.len() >= LEADING_ROWS {
            break;
        }
        if t.m >= bar && !lead.iter().any(|l| l.c.key == t.c.key) {
            lead.push(t);
        }
    }
    for (at, r) in lead.iter().enumerate() {
        let via = if at < 3 {
            renamed_tab(r.c)
        } else {
            Some(SuggestionVia::LeadingTab)
        };
        out.push(tag(switch_row(r.c, r.tab.as_ref()), via));
    }
    for (url, title) in options
        .remote_sites
        .iter()
        .take(2)
        .filter(|(url, _)| guessed.as_ref().is_none_or(|g| !same_address(url, g)))
    {
        let row = match known(url) {
            Some((row, is_literal)) => tag(row, literal(is_literal)),
            None => tag(
                Suggestion::Page {
                    url: url.clone(),
                    title: title.clone(),
                    favicon: None,
                    tab_id: None,
                    bookmarked: false,
                    visited: false,
                },
                Some(SuggestionVia::EngineSite),
            ),
        };
        out.push(row);
    }
    let provider_at = out.items.len();
    for remote in dedupe_remote(options.remote, query).into_iter().take(4) {
        out.push(Suggestion::Search {
            query: remote.to_owned(),
            url: engine.search_url(remote),
            engine: engine.name.clone(),
            suggested: true,
            bang: false,
        });
    }
    let trailing: Vec<Suggestion> = listed
        .iter()
        .filter(|r| !lead.iter().any(|l| l.c.key == r.c.key))
        .map(|r| tag(switch_row(r.c, r.tab.as_ref()), renamed_tab(r.c)))
        .collect();
    let provider_rows = if options.providers.is_empty() {
        Vec::new()
    } else {
        let mut shown = out.items.clone();
        shown.extend(
            trailing
                .iter()
                .filter(|r| {
                    matches!(
                        r,
                        Suggestion::Page {
                            tab_id: Some(_),
                            ..
                        }
                    )
                })
                .cloned(),
        );
        global_provider_rows(options.providers, &shown)
    };
    let offered: Vec<String> = provider_rows
        .iter()
        .filter_map(|r| r.url().map(page_key))
        .collect();
    for row in trailing {
        let tab = matches!(
            row,
            Suggestion::Page {
                tab_id: Some(_),
                ..
            }
        );
        if tab || row.url().is_none_or(|u| !offered.contains(&page_key(u))) {
            out.push(row);
        }
    }
    let mut items = out.items;
    if !provider_rows.is_empty() {
        let at = provider_at.min(items.len());
        items.splice(at..at, provider_rows);
    }
    if let Some(row) = guess_row.filter(|row| items.contains(row)) {
        tagged.push((row, SuggestionVia::SpacedAddress));
    }
    if let Some(first) = items.first().filter(|first| {
        tagged
            .iter()
            .any(|(row, via)| *via == SuggestionVia::MatchingTab && row == *first)
    }) {
        tagged.push((first.clone(), SuggestionVia::MatchingTab));
    }
    let via = shown_via(&items, &tagged);
    SuggestionResult {
        items,
        completion: shown_inline.map_or_else(String::new, |(_, suffix)| suffix.to_owned()),
        exact_action_yielded: shown_inline.is_some() && exact_action.is_some(),
        via,
    }
}

const SCOPED_PAGE_ROWS: usize = 4;
const EXTENSION_ROWS: usize = 2;
const SCOPED_SEARCH_POOL: usize = 64;

fn scoped_suggestions(
    query: &str,
    scope: &SearchScope,
    index: &SuggestionIndex,
    tabs: &[OpenTabRow<'_>],
    options: &SuggestOptions<'_>,
) -> SuggestionResult {
    if scope.kind == ScopeKind::Provider {
        return SuggestionResult {
            items: provider_scope_rows(
                query,
                scope.provider_id.as_deref().unwrap_or(""),
                &scope.name,
                (!scope.url.is_empty()).then_some(scope.url.as_str()),
                options.providers,
                options.limit,
            ),
            ..Default::default()
        };
    }
    let mut out = Output {
        items: Vec::new(),
        seen: HashSet::new(),
        limit: options.limit,
    };
    out.push(Suggestion::Search {
        query: query.to_owned(),
        url: scoped_search_url(scope, query, options.engine),
        engine: scope.name.clone(),
        suggested: false,
        bang: false,
    });
    let unscoped = SuggestOptions {
        bangs: None,
        scope: None,
        remote: &[],
        remote_sites: &[],
        actions: &[],
        prepared_actions: &[],
        exact_group_opens: &[],
        group_actions: &[],
        prevent_inline: true,
        limit: SCOPED_SEARCH_POOL,
        ..*options
    };
    let suffix = format!(".{}", scope.host);
    let pages = build_suggestions(query, index, tabs, &unscoped);
    for row in pages
        .items
        .into_iter()
        .filter(|row| match row {
            Suggestion::Page { url, .. } => {
                let host = host_of(url);
                host == scope.host || host.ends_with(&suffix)
            }
            _ => false,
        })
        .take(SCOPED_PAGE_ROWS)
    {
        out.push(row);
    }
    SuggestionResult {
        items: out.items,
        ..Default::default()
    }
}

fn bang_suggestions(
    found: BangMatch,
    index: &SuggestionIndex,
    tabs: &[OpenTabRow<'_>],
    options: &SuggestOptions<'_>,
) -> SuggestionResult {
    let mut out = Output {
        items: Vec::new(),
        seen: HashSet::new(),
        limit: options.limit,
    };
    if found.query.is_empty() {
        out.push(Suggestion::Page {
            url: found.bang.home.clone(),
            title: found.bang.name,
            favicon: None,
            tab_id: None,
            bookmarked: false,
            visited: false,
        });
        return SuggestionResult {
            items: out.items,
            ..Default::default()
        };
    }
    out.push(Suggestion::Search {
        query: found.query.clone(),
        url: found.url.clone(),
        engine: found.bang.name.clone(),
        suggested: false,
        bang: true,
    });
    let site = host_of(&found.bang.home);
    let scoped = SuggestOptions {
        bangs: None,
        remote: &[],
        remote_sites: &[],
        actions: &[],
        prepared_actions: &[],
        exact_group_opens: &[],
        group_actions: &[],
        ..*options
    };
    let pages = build_suggestions(&found.query, index, tabs, &scoped);
    for row in pages.items {
        if let Suggestion::Page { url, .. } = &row {
            let host = host_of(url);
            if host == site || host.ends_with(&format!(".{site}")) {
                out.push(row);
            }
        }
    }
    SuggestionResult {
        items: out.items,
        ..Default::default()
    }
}

#[cfg(kani)]
mod proofs;

#[cfg(test)]
mod state_space;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engines::built_in_engines;

    const NOW: Millis = 1_795_656_501_578;

    fn history() -> Vec<PageRow<'static>> {
        vec![
            PageRow {
                url: "https://github.com/ardia-browser/ardia",
                title: "Ardia on GitHub",
                favicon: None,
                visits: 40,
                last_visit: NOW - 1000,
            },
            PageRow {
                url: "https://github.com/",
                title: "GitHub",
                favicon: None,
                visits: 90,
                last_visit: NOW - 5000,
            },
            PageRow {
                url: "https://gist.github.com/x",
                title: "A gist",
                favicon: None,
                visits: 2,
                last_visit: NOW - 30 * 86_400_000,
            },
            PageRow {
                url: "https://docs.rs/serde",
                title: "serde - Rust",
                favicon: None,
                visits: 5,
                last_visit: NOW - 86_400_000,
            },
            PageRow {
                url: "https://news.ycombinator.com/",
                title: "Hacker News",
                favicon: None,
                visits: 12,
                last_visit: NOW - 3 * 86_400_000,
            },
        ]
    }

    fn bookmarks() -> Vec<PageRow<'static>> {
        vec![
            PageRow {
                url: "https://docs.rs/serde",
                title: "Serde docs",
                favicon: None,
                visits: 0,
                last_visit: 0,
            },
            PageRow {
                url: "https://rust-lang.org/",
                title: "Rust",
                favicon: None,
                visits: 0,
                last_visit: 0,
            },
        ]
    }

    fn suggest(text: &str, tabs: &[OpenTabRow<'_>]) -> SuggestionResult {
        let index = SuggestionIndex::build(history(), bookmarks());
        let engines = built_in_engines();
        build_suggestions(text, &index, tabs, &SuggestOptions::new(&engines[0], NOW))
    }

    #[test]
    fn typing_a_host_prefix_completes_inline_to_the_most_visited_origin() {
        let result = suggest("git", &[]);
        assert_eq!(result.completion, "hub.com");
        assert!(
            matches!(&result.items[0], Suggestion::Page { url, .. } if url == "https://github.com/")
        );
        assert!(matches!(&result.items[1], Suggestion::Search { query, .. } if query == "git"));
        assert!(result.items.len() <= 8);
    }

    #[test]
    fn an_exact_action_yields_only_to_a_shown_inline_page() {
        let engines = built_in_engines();
        let mut options = SuggestOptions::new(&engines[0], NOW);
        let command = CommandAction {
            id: "show-status".into(),
            title: "Command Line: Show Status".into(),
            keywords: vec!["link".into()],
            hint: None,
            icon: None,
        };
        options.actions = std::slice::from_ref(&command);
        let url = "https://linkedin.com/";
        let index = SuggestionIndex::build(vec![saved(url, "LinkedIn", None)], vec![]);
        let empty = SuggestionIndex::build(vec![], vec![]);
        let result = build_suggestions("link", &empty, &[], &options);
        assert_eq!(result.items[0], action_row(&command));
        assert!(result.completion.is_empty());

        let result = build_suggestions("link", &index, &[], &options);
        assert_eq!(first_url(&result), Some(url));
        assert_eq!(result.completion, "edin.com");
        assert!(result.items[1..].contains(&action_row(&command)));

        options.prevent_inline = true;
        let result = build_suggestions("link", &index, &[], &options);
        assert_eq!(result.items[0], action_row(&command));
        assert!(result.completion.is_empty());
    }

    #[test]
    fn an_exact_action_leads_an_open_tab_on_its_completed_site() {
        let engines = built_in_engines();
        let mut options = SuggestOptions::new(&engines[0], NOW);
        let command = CommandAction {
            id: "show-status".into(),
            title: "Command Line: Show Status".into(),
            keywords: vec!["link".into()],
            hint: None,
            icon: None,
        };
        options.actions = std::slice::from_ref(&command);
        let feed = TabId::new("tab-feed");
        let tabs = [OpenTabRow {
            id: &feed,
            url: "https://linkedin.com/feed/",
            title: "Feed | LinkedIn",
            custom_title: None,
            favicon: None,
        }];
        let index = SuggestionIndex::build(
            vec![saved("https://linkedin.com/", "LinkedIn", None)],
            vec![],
        );
        let result = build_suggestions("link", &index, &tabs, &options);
        assert_eq!(result.items[0], action_row(&command), "{:?}", result.items);
        assert!(result.completion.is_empty());
        assert!(!result.exact_action_yielded);
        assert!(
            matches!(&result.items[1], Suggestion::Page { tab_id: Some(id), .. } if *id == feed),
            "{:?}",
            result.items
        );
        assert_eq!(
            result
                .items
                .iter()
                .filter(|row| **row == action_row(&command))
                .count(),
            1
        );
    }

    #[test]
    fn a_typed_address_without_a_fragment_opens_itself_over_a_tab_on_another_fragment() {
        let board = TabId::new("tab-board");
        let tabs = [OpenTabRow {
            id: &board,
            url: "https://excalidraw.com/#json=old,key",
            title: "Excalidraw",
            custom_title: None,
            favicon: None,
        }];
        let result = suggest("https://excalidraw.com/", &tabs);
        assert!(
            matches!(
                &result.items[0],
                Suggestion::Page { url, tab_id: None, .. } if url == "https://excalidraw.com/"
            ),
            "{:?}",
            result.items
        );
        let result = suggest("https://excalidraw.com/#json=old,key", &tabs);
        assert!(
            matches!(&result.items[0], Suggestion::Page { tab_id: Some(id), .. } if *id == board),
            "{:?}",
            result.items
        );
    }

    #[test]
    fn a_typed_address_without_a_trailing_slash_never_switches_to_its_folder_tab() {
        let board = TabId::new("tab-board");
        let tabs = [OpenTabRow {
            id: &board,
            url: "https://example.com/board/",
            title: "Board",
            custom_title: None,
            favicon: None,
        }];
        let result = suggest("https://example.com/board", &tabs);
        assert!(
            matches!(
                &result.items[0],
                Suggestion::Page { url, tab_id: None, .. } if url == "https://example.com/board"
            ),
            "{:?}",
            result.items
        );
        let result = suggest("https://example.com/board/", &tabs);
        assert!(
            matches!(&result.items[0], Suggestion::Page { tab_id: Some(id), .. } if *id == board),
            "{:?}",
            result.items
        );
    }

    #[test]
    fn an_equally_matching_tab_on_another_site_leads_a_weak_completed_page() {
        let lab = TabId::new("tab-lab");
        let tabs = [OpenTabRow {
            id: &lab,
            url: "https://gitlab.example.net/",
            title: "Projects",
            custom_title: Some("git"),
            favicon: None,
        }];
        let index = SuggestionIndex::build(
            vec![PageRow {
                url: "https://github.com/",
                title: "GitHub",
                favicon: None,
                visits: 1,
                last_visit: NOW - 20 * 86_400_000,
            }],
            vec![],
        );
        let engines = built_in_engines();
        let mut options = SuggestOptions::new(&engines[0], NOW);
        let result = build_suggestions("git", &index, &tabs, &options);
        assert_eq!(result.completion, "", "{:?}", result.items);
        assert!(
            matches!(&result.items[0], Suggestion::Page { tab_id: Some(id), .. } if *id == lab),
            "{:?}",
            result.items
        );
        assert!(
            matches!(
                &result.items[1],
                Suggestion::Page { url, tab_id: None, .. } if url == "https://github.com/"
            ),
            "{:?}",
            result.items
        );
        let command = CommandAction {
            id: "show-status".into(),
            title: "Command Line: Show Status".into(),
            keywords: vec!["git".into()],
            hint: None,
            icon: None,
        };
        options.actions = std::slice::from_ref(&command);
        let result = build_suggestions("git", &index, &tabs, &options);
        assert_eq!(result.items[0], action_row(&command), "{:?}", result.items);
        assert!(
            matches!(&result.items[1], Suggestion::Page { tab_id: Some(id), .. } if *id == lab),
            "{:?}",
            result.items
        );
    }

    #[test]
    fn a_completed_origin_never_names_a_tab_on_another_fragment() {
        let board = TabId::new("tab-board");
        let tabs = [OpenTabRow {
            id: &board,
            url: "https://excalidraw.com/#json=old,key",
            title: "Excalidraw",
            custom_title: None,
            favicon: None,
        }];
        let result = suggest_in_with_tabs("exca", &[("https://excalidraw.com/", 10)], &tabs);
        assert_eq!(result.completion, "", "{:?}", result.items);
        assert!(
            matches!(
                &result.items[0],
                Suggestion::Page { url, tab_id: Some(id), .. }
                    if *id == board && url == "https://excalidraw.com/#json=old,key"
            ),
            "{:?}",
            result.items
        );
        assert!(
            matches!(
                &result.items[1],
                Suggestion::Page { url, tab_id: None, .. } if url == "https://excalidraw.com/"
            ),
            "{:?}",
            result.items
        );
    }

    #[test]
    fn a_weakly_matching_fresh_tab_never_hides_a_strong_saved_page() {
        let notes = TabId::new("tab-notes");
        let tabs = [OpenTabRow {
            id: &notes,
            url: "https://notes.example.org/page",
            title: "Scratch",
            custom_title: Some("My rust book notes"),
            favicon: None,
        }];
        let page = |url, title, days: i64| PageRow {
            url,
            title,
            favicon: None,
            visits: 40,
            last_visit: NOW - days * 86_400_000,
        };
        let index = SuggestionIndex::build(
            vec![
                page("https://guide.example.com/rust", "Rust Book Guide", 20),
                page("https://notes.example.org/page", "Scratch", 0),
            ],
            Vec::new(),
        );
        let engines = built_in_engines();
        let result = build_suggestions(
            "rust book",
            &index,
            &tabs,
            &SuggestOptions::new(&engines[0], NOW),
        );
        assert_eq!(
            first_url(&result),
            Some("https://guide.example.com/rust"),
            "{:?}",
            result.items
        );
    }

    #[test]
    fn switch_to_tab_off_never_makes_an_open_tab_the_default_row() {
        let plan = TabId::new("tab-plan");
        let roadmap = TabId::new("tab-roadmap");
        let tabs = [
            OpenTabRow {
                id: &plan,
                url: "https://docs.example.org/quarterly",
                title: "Quarterly plan",
                custom_title: None,
                favicon: None,
            },
            OpenTabRow {
                id: &roadmap,
                url: "https://docs.example.org/roadmap",
                title: "Roadmap",
                custom_title: None,
                favicon: None,
            },
        ];
        let index = SuggestionIndex::build(
            vec![saved("https://docs.example.org/roadmap", "Roadmap", None)],
            vec![],
        );
        let engines = built_in_engines();
        let mut options = SuggestOptions::new(&engines[0], NOW);
        options.switch_to_open_tab = false;
        for query in ["quarterly", "roadmap"] {
            let result = build_suggestions(query, &index, &tabs, &options);
            assert!(
                !matches!(
                    &result.items[0],
                    Suggestion::Page {
                        tab_id: Some(_),
                        ..
                    }
                ),
                "{query}: {:?}",
                result.items
            );
        }
        options.switch_to_open_tab = true;
        let result = build_suggestions("quarterly", &index, &tabs, &options);
        assert!(
            matches!(&result.items[0], Suggestion::Page { tab_id: Some(id), .. } if *id == plan),
            "{:?}",
            result.items
        );
    }

    #[test]
    fn no_rows_means_no_inline_completion() {
        let engines = built_in_engines();
        let index = SuggestionIndex::build(history(), vec![]);
        let mut options = SuggestOptions::new(&engines[0], NOW);
        options.limit = 0;
        let result = build_suggestions("git", &index, &[], &options);
        assert!(result.items.is_empty());
        assert!(result.completion.is_empty());
    }

    #[test]
    fn a_trailing_space_stops_inline_completion() {
        let result = suggest("git ", &[]);
        assert_eq!(result.completion, "");
    }

    fn suggest_in(text: &str, pages: &[(&'static str, u32)]) -> SuggestionResult {
        suggest_in_with_tabs(text, pages, &[])
    }

    fn suggest_in_with_tabs(
        text: &str,
        pages: &[(&'static str, u32)],
        tabs: &[OpenTabRow<'_>],
    ) -> SuggestionResult {
        let rows: Vec<PageRow<'static>> = pages
            .iter()
            .map(|&(url, visits)| PageRow {
                url,
                title: "",
                favicon: None,
                visits,
                last_visit: NOW - 1000,
            })
            .collect();
        let index = SuggestionIndex::build(rows, Vec::new());
        let engines = built_in_engines();
        build_suggestions(text, &index, tabs, &SuggestOptions::new(&engines[0], NOW))
    }

    fn first_url(result: &SuggestionResult) -> Option<&str> {
        match result.items.first() {
            Some(Suggestion::Page { url, .. }) => Some(url),
            _ => None,
        }
    }

    const REPO_PAGES: &[(&str, u32)] = &[
        ("https://github.com/rust-lang/rust/issues", 9),
        ("https://github.com/rust-lang/rust", 3),
    ];

    #[test]
    fn a_typed_path_completes_one_segment_at_a_time() {
        let org = suggest_in("github.com/ru", REPO_PAGES);
        assert_eq!(org.completion, "st-lang/");
        assert_eq!(first_url(&org), Some("https://github.com/rust-lang/"));

        let repo = suggest_in("github.com/rust-lang/", REPO_PAGES);
        assert_eq!(repo.completion, "rust/");
        assert_eq!(first_url(&repo), Some("https://github.com/rust-lang/rust"));

        let leaf = suggest_in("github.com/rust-lang/rust/i", REPO_PAGES);
        assert_eq!(leaf.completion, "ssues");
        assert_eq!(
            first_url(&leaf),
            Some("https://github.com/rust-lang/rust/issues")
        );
    }

    #[test]
    fn a_segment_typed_in_full_completes_only_its_slash() {
        let org = suggest_in("github.com/rust-lang", REPO_PAGES);
        assert_eq!(org.completion, "/");
        assert_eq!(first_url(&org), Some("https://github.com/rust-lang/"));

        let typed_slash = suggest_in("github.com/rust-lang/", REPO_PAGES);
        assert_eq!(typed_slash.completion, "rust/");
    }

    #[test]
    fn a_segment_opens_the_saved_address_up_to_it() {
        let pages = &[("https://www.example.com:8443/a%2Fb/Docs/page", 4)];
        let first = suggest_in("example.com:8443/a", pages);
        assert_eq!(first.completion, "%2Fb/");
        assert_eq!(
            first_url(&first),
            Some("https://www.example.com:8443/a%2Fb/")
        );

        let second = suggest_in("Example.com:8443/a%2fb/d", pages);
        assert_eq!(second.completion, "ocs/");
        assert_eq!(
            first_url(&second),
            Some("https://www.example.com:8443/a%2Fb/Docs/")
        );
    }

    #[test]
    fn a_segment_after_a_non_ascii_path_stops_at_the_next_slash() {
        let pages = &[("https://example.com/İ/one/two", 4)];
        let result = suggest_in("example.com/İ", pages);
        assert_eq!(result.completion, "/");
        assert_eq!(first_url(&result), Some("https://example.com/İ/"));

        let next = suggest_in("example.com/İ/o", pages);
        assert_eq!(next.completion, "ne/");
    }

    #[test]
    fn segments_with_equal_visits_go_to_the_better_scoring_page() {
        let result = suggest_in(
            "example.com/",
            &[
                ("https://example.com/beta/one", 6),
                ("https://example.com/alpha/one", 3),
                ("https://example.com/alpha/two", 3),
            ],
        );
        assert_eq!(result.completion, "beta/");
    }

    #[test]
    fn the_segment_with_the_most_visits_under_it_wins_over_one_busy_page() {
        let result = suggest_in(
            "example.com/",
            &[
                ("https://example.com/alpha/one", 30),
                ("https://example.com/beta/one", 15),
                ("https://example.com/beta/two", 15),
                ("https://example.com/beta/three", 15),
            ],
        );
        assert_eq!(result.completion, "beta/");
        assert_eq!(first_url(&result), Some("https://example.com/beta/"));
    }

    #[test]
    fn a_folder_page_counts_its_own_visits_with_the_pages_under_it() {
        let result = suggest_in(
            "github.com/rust-lang/r",
            &[
                ("https://github.com/rust-lang/rust", 10),
                ("https://github.com/rust-lang/rust/issues", 5),
                ("https://github.com/rust-lang/rustlings/exercises", 12),
            ],
        );
        assert_eq!(result.completion, "ust/");
        assert_eq!(
            first_url(&result),
            Some("https://github.com/rust-lang/rust")
        );
    }

    #[test]
    fn a_saved_folder_page_opens_as_saved_and_is_listed_once() {
        let result = suggest_in("github.com/rust-lang/", REPO_PAGES);
        assert_eq!(result.completion, "rust/");
        assert_eq!(
            page(&result.items[0]),
            ("https://github.com/rust-lang/rust", "", None, false, true)
        );
        assert_eq!(via_of(&result), Some(SuggestionVia::PathSegment));
        let listed = result
            .items
            .iter()
            .filter(|s| s.url() == Some("https://github.com/rust-lang/rust"))
            .count();
        assert_eq!(listed, 1, "{:?}", result.items);
    }

    #[test]
    fn a_folder_no_page_was_saved_at_opens_with_its_slash() {
        let result = suggest_in("github.com/ru", REPO_PAGES);
        assert_eq!(
            page(&result.items[0]),
            ("https://github.com/rust-lang/", "", None, false, false)
        );
        assert_eq!(via_of(&result), Some(SuggestionVia::PathSegment));
    }

    #[test]
    fn the_current_page_adds_no_visits_to_its_segment() {
        let pages: Vec<PageRow<'static>> = [
            ("https://example.com/alpha", 30),
            ("https://example.com/about", 5),
        ]
        .iter()
        .map(|&(url, visits)| PageRow {
            url,
            title: "",
            favicon: None,
            visits,
            last_visit: NOW - 1000,
        })
        .collect();
        let index = SuggestionIndex::build(pages, Vec::new());
        let engines = built_in_engines();
        let mut options = SuggestOptions::new(&engines[0], NOW);
        options.current_url = Some("https://example.com/alpha");
        let result = build_suggestions("example.com/a", &index, &[], &options);
        assert_eq!(result.completion, "bout");
    }

    #[test]
    fn pages_with_a_query_or_fragment_count_toward_the_folder_above_them() {
        let result = suggest_in(
            "github.com/rust-lang/r",
            &[
                ("https://github.com/rust-lang/rust/issues?q=is%3Aopen", 40),
                ("https://github.com/rust-lang/rust/pulls#files", 10),
                ("https://github.com/rust-lang/rust/issues", 1),
                ("https://github.com/rust-lang/rustlings/exercises", 5),
            ],
        );
        assert_eq!(result.completion, "ust/");
        assert_eq!(
            first_url(&result),
            Some("https://github.com/rust-lang/rust/")
        );

        let query_leaf = suggest_in(
            "example.com/sea",
            &[("https://example.com/search?q=rust", 9)],
        );
        assert_eq!(query_leaf.completion, "");
    }

    #[test]
    fn a_leaf_counts_the_visits_of_its_query_forms() {
        let result = suggest_in(
            "github.com/no",
            &[
                (
                    "https://github.com/notifications?query=reason%3Amention",
                    200,
                ),
                ("https://github.com/notifications", 2),
                ("https://github.com/nodejs/node", 10),
            ],
        );
        assert_eq!(result.completion, "tifications");
        assert_eq!(first_url(&result), Some("https://github.com/notifications"));
    }

    #[test]
    fn a_folder_saved_on_another_origin_of_the_site_opens_as_saved() {
        let result = suggest_in(
            "example.com/",
            &[
                ("https://www.example.com/a", 50),
                ("http://example.com/a/y", 1),
            ],
        );
        assert_eq!(result.completion, "a/");
        assert_eq!(first_url(&result), Some("https://www.example.com/a"));
        let listed = result
            .items
            .iter()
            .filter(|s| s.url() == Some("https://www.example.com/a"))
            .count();
        assert_eq!(listed, 1, "{:?}", result.items);
    }

    #[test]
    fn large_histories_under_one_host_stay_fast_with_a_typed_slash() {
        let urls: Vec<String> = (0..20_000)
            .map(|i| format!("https://example.com/team{}/repo{i}/issues", i % 50))
            .collect();
        let rows: Vec<PageRow<'_>> = urls
            .iter()
            .map(|u| PageRow {
                url: u,
                title: "Some page title",
                favicon: None,
                visits: 3,
                last_visit: NOW,
            })
            .collect();
        let index = SuggestionIndex::build(rows, Vec::new());
        let engines = built_in_engines();
        let started = std::time::Instant::now();
        let result = build_suggestions(
            "example.com/team1",
            &index,
            &[],
            &SuggestOptions::new(&engines[0], NOW),
        );
        assert!(!result.completion.is_empty());
        assert!(
            started.elapsed().as_millis() < 500,
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_leaf_saved_with_a_trailing_slash_completes_and_opens_with_it() {
        let result = suggest_in("example.com/ab", &[("https://example.com/abc/", 4)]);
        assert_eq!(result.completion, "c/");
        assert_eq!(first_url(&result), Some("https://example.com/abc/"));
    }

    #[test]
    fn a_typed_folder_page_lends_no_visits_to_an_empty_child_segment() {
        let result = suggest_in(
            "example.com/a/",
            &[
                ("https://example.com/a/?q=1", 100),
                ("https://example.com/a//child", 1),
                ("https://example.com/a/b", 10),
            ],
        );
        assert_eq!(result.completion, "b");
    }

    #[test]
    fn a_folder_bookmarked_on_another_origin_of_the_site_opens_as_saved() {
        let result = suggest_from(
            "example.com/a",
            vec![saved("http://example.com/a/child", "Child", None)],
            vec![saved("https://www.example.com/a", "Folder", None)],
        );
        assert_eq!(result.completion, "/");
        assert_eq!(first_url(&result), Some("https://www.example.com/a"));
    }

    #[test]
    fn a_folder_bookmarked_behind_a_fragment_page_opens_as_saved() {
        let result = suggest_from(
            "example.com/do",
            vec![
                saved("https://example.com/docs#overview", "Overview", None),
                saved("https://example.com/docs/intro", "Intro", None),
            ],
            vec![saved("https://example.com/docs", "Docs", None)],
        );
        assert_eq!(result.completion, "cs/");
        assert_eq!(
            page(&result.items[0]),
            ("https://example.com/docs", "Docs", None, true, false)
        );
        assert_eq!(via_of(&result), Some(SuggestionVia::PathSegment));
    }

    #[test]
    fn a_folder_visited_behind_a_fragment_page_opens_as_saved() {
        let result = suggest_from(
            "example.com/do",
            vec![
                saved("https://example.com/docs#overview", "Overview", None),
                saved("https://example.com/docs", "Docs", None),
                saved("https://example.com/docs/intro", "Intro", None),
            ],
            Vec::new(),
        );
        assert_eq!(result.completion, "cs/");
        assert_eq!(
            page(&result.items[0]),
            ("https://example.com/docs", "Docs", None, false, true)
        );
    }

    #[test]
    fn a_final_sigma_in_the_typed_path_still_finds_its_segment() {
        let result = suggest_in("example.com/ΟΣ", &[("https://example.com/ΟΣ/one", 10)]);
        assert_eq!(result.completion, "/");
        assert_eq!(first_url(&result), Some("https://example.com/ΟΣ/"));
    }

    #[test]
    fn a_segment_pick_is_reported_as_one_under_prefer_search_engine() {
        let rows = vec![saved("https://example.com/alpha/child", "Child", None)];
        let index = SuggestionIndex::build(rows, Vec::new());
        let engines = built_in_engines();
        let mut options = SuggestOptions::new(&engines[0], NOW);
        options.website_first = false;
        let result = build_suggestions("example.com/al", &index, &[], &options);
        assert_eq!(result.completion, "pha/");
        assert_eq!(via_of(&result), Some(SuggestionVia::PathSegment));
    }

    #[test]
    fn a_path_ending_in_two_slashes_completes_one_segment() {
        let result = suggest_in("example.com/do", &[("https://example.com/docs//", 5)]);
        assert_eq!(result.completion, "cs/");
        assert_eq!(first_url(&result), Some("https://example.com/docs/"));
        assert_eq!(via_of(&result), Some(SuggestionVia::PathSegment));
    }

    #[test]
    fn a_completed_folder_switches_to_its_renamed_open_tab() {
        let id = TabId::new("tab-1");
        let tabs = [OpenTabRow {
            id: &id,
            url: "https://example.com/docs/#overview",
            title: "Docs",
            custom_title: Some("Guide"),
            favicon: None,
        }];
        let result = suggest_in_with_tabs(
            "example.com/do",
            &[
                ("https://example.com/docs", 10),
                ("https://example.com/docs/intro", 5),
            ],
            &tabs,
        );
        assert_eq!(result.completion, "cs/");
        assert_eq!(first_url(&result), Some("https://example.com/docs"));
        assert!(
            matches!(&result.items[0], Suggestion::Page { tab_id: Some(tab), .. } if *tab == id),
            "{:?}",
            result.items
        );
    }

    #[test]
    fn a_completed_folder_switches_to_its_open_tab() {
        let id = TabId::new("tab-1");
        let tabs = [OpenTabRow {
            id: &id,
            url: "https://example.com/docs/",
            title: "Docs",
            custom_title: None,
            favicon: None,
        }];
        let result = suggest_in_with_tabs(
            "example.com/do",
            &[("https://example.com/docs/intro", 5)],
            &tabs,
        );
        assert_eq!(result.completion, "cs/");
        assert!(
            matches!(
                &result.items[0],
                Suggestion::Page { url, tab_id: Some(tab), .. }
                    if url == "https://example.com/docs/" && *tab == id
            ),
            "{:?}",
            result.items
        );
        assert_eq!(via_of(&result), Some(SuggestionVia::OpenTab));
    }

    #[test]
    fn a_letter_that_only_starts_a_longer_lowercase_form_completes_nothing_from_it() {
        let result = suggest_in(
            "example.com/i",
            &[
                ("https://example.com/İ/one", 100),
                ("https://example.com/inbox/a", 5),
            ],
        );
        assert_eq!(result.completion, "nbox/");
    }

    #[test]
    fn folders_differing_only_in_path_case_count_their_visits_apart() {
        let result = suggest_in(
            "example.com/",
            &[
                ("https://example.com/Alpha/one", 20),
                ("https://example.com/alpha/two", 20),
                ("https://example.com/beta/one", 30),
            ],
        );
        assert_eq!(result.completion, "beta/");
        assert_eq!(first_url(&result), Some("https://example.com/beta/"));
    }

    #[test]
    fn renamed_tabs_on_one_page_count_its_visits_once() {
        let first = TabId::new("tab-1");
        let second = TabId::new("tab-2");
        let tabs = [
            OpenTabRow {
                id: &first,
                url: "https://example.com/alpha/one",
                title: "Alpha",
                custom_title: Some("Work"),
                favicon: None,
            },
            OpenTabRow {
                id: &second,
                url: "https://example.com/alpha/one",
                title: "Alpha",
                custom_title: Some("Notes"),
                favicon: None,
            },
        ];
        let result = suggest_in_with_tabs(
            "example.com/",
            &[
                ("https://example.com/alpha/one", 10),
                ("https://example.com/beta/one", 15),
            ],
            &tabs,
        );
        assert_eq!(result.completion, "beta/");
        assert_eq!(first_url(&result), Some("https://example.com/beta/"));
    }

    #[test]
    fn the_full_page_stays_listed_below_a_segment_completion() {
        let result = suggest_in("github.com/ru", REPO_PAGES);
        assert!(
            result.items.iter().any(|s| matches!(
                s,
                Suggestion::Page { url, .. } if url == "https://github.com/rust-lang/rust/issues"
            )),
            "{:?}",
            result.items
        );
    }

    #[test]
    fn open_tabs_offer_switch_to_tab_rows() {
        let tab = TabId::new("tab-1");
        let tabs = [OpenTabRow {
            id: &tab,
            url: "https://news.ycombinator.com/",
            title: "HN",
            custom_title: None,
            favicon: None,
        }];
        let result = suggest("hacker", &tabs);
        assert!(
            result
                .items
                .iter()
                .any(|s| matches!(s, Suggestion::Page { tab_id: Some(id), .. } if id == &tab)),
            "{:?}",
            result.items
        );
    }

    #[test]
    fn a_matching_open_tab_on_the_completed_site_comes_before_opening_it_again() {
        let tab = TabId::new("tab-gh");
        let tabs = [OpenTabRow {
            id: &tab,
            url: "https://github.com/notifications",
            title: "Notifications",
            custom_title: None,
            favicon: None,
        }];
        let result = suggest("git", &tabs);
        assert!(
            matches!(&result.items[0], Suggestion::Page { tab_id: Some(id), .. } if id == &tab),
            "{:?}",
            result.items
        );
        assert_eq!(
            result.via_of(&result.items[0]),
            Some(SuggestionVia::MatchingTab)
        );
        assert!(
            matches!(&result.items[1], Suggestion::Page { url, tab_id: None, .. } if url == "https://github.com/"),
            "{:?}",
            result.items
        );
        assert_eq!(result.completion, "");
        for query in ["github.com/notifications", "notifications"] {
            let result = suggest(query, &tabs);
            assert!(
                matches!(&result.items[0], Suggestion::Page { tab_id: Some(id), .. } if id == &tab),
                "{query}: {:?}",
                result.items
            );
        }
        let result = suggest("git ", &tabs);
        assert!(
            result
                .items
                .iter()
                .any(|row| matches!(row, Suggestion::Page { tab_id: Some(id), .. } if id == &tab))
        );
    }

    #[test]
    fn open_saved_and_renamed_tabs_lead_inline_completion_without_duplicates() {
        let pinned = TabId::new("tab-pinned");
        let plan = TabId::new("tab-plan");
        let tabs = [
            OpenTabRow {
                id: &pinned,
                url: "https://mail.example.com/u/0/#inbox",
                title: "Inbox (3)",
                custom_title: Some("Work mail"),
                favicon: None,
            },
            OpenTabRow {
                id: &plan,
                url: "https://docs.example.org/quarterly",
                title: "Quarterly plan",
                custom_title: None,
                favicon: None,
            },
        ];
        let history = [
            PageRow {
                url: "https://mail.example.com/",
                title: "Example Mail",
                favicon: None,
                visits: 40,
                last_visit: NOW - 1000,
            },
            PageRow {
                url: "https://docs.example.org/quarterly",
                title: "Quarterly plan",
                favicon: None,
                visits: 8,
                last_visit: NOW - 1000,
            },
        ];
        let index = SuggestionIndex::build(history, Vec::new());
        let engines = built_in_engines();
        let options = SuggestOptions::new(&engines[0], NOW);
        for query in [
            "mail",
            "https://mail.example.com/u/0/#inbox",
            "work",
            "work mail",
        ] {
            let result = build_suggestions(query, &index, &tabs, &options);
            assert!(
                matches!(&result.items[0], Suggestion::Page { tab_id: Some(id), .. } if *id == pinned),
                "{query}: {:?}",
                result.items
            );
            assert!(
                !result.items.iter().any(|row| matches!(
                    row,
                    Suggestion::Page { url, tab_id: None, .. } if url.contains("#inbox")
                )),
                "{query}: {:?}",
                result.items
            );
        }
        let result = build_suggestions("mail", &index, &tabs, &options);
        assert_eq!(result.completion, "");
        assert!(
            matches!(&result.items[1], Suggestion::Page { url, tab_id: None, .. } if url == "https://mail.example.com/"),
            "{:?}",
            result.items
        );
        for query in ["quarterly", "docs.example.org/quarterly", "docs"] {
            let result = build_suggestions(query, &index, &tabs, &options);
            assert!(
                matches!(&result.items[0], Suggestion::Page { tab_id: Some(id), .. } if *id == plan),
                "{query}: {:?}",
                result.items
            );
        }
    }

    #[test]
    fn an_open_video_on_the_completed_site_leads_without_completing_another_page() {
        let video = TabId::new("tab-video");
        let tabs = [OpenTabRow {
            id: &video,
            url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            title: "A YouTube video",
            custom_title: None,
            favicon: None,
        }];
        let history = [
            PageRow {
                url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
                title: "A YouTube video",
                favicon: None,
                visits: 3,
                last_visit: NOW - 1000,
            },
            PageRow {
                url: "https://www.youtube.com/",
                title: "YouTube",
                favicon: None,
                visits: 40,
                last_visit: NOW - 86_400_000,
            },
        ];
        let extensions = [ExtensionCandidate {
            id: "unhook".into(),
            title: "Unhook - Remove YouTube Recommended Videos".into(),
            icon: None,
            action: false,
            options: true,
        }];
        let index = SuggestionIndex::build(history, Vec::new());
        let engines = built_in_engines();
        let mut options = SuggestOptions::new(&engines[0], NOW);
        options.extensions = &extensions;
        let result = build_suggestions("yout", &index, &tabs, &options);
        assert_eq!(result.completion, "");
        assert!(
            matches!(&result.items[0], Suggestion::Page { tab_id: Some(id), .. } if *id == video),
            "{:?}",
            result.items
        );
        assert!(
            matches!(
                &result.items[1],
                Suggestion::Page { url, tab_id: None, .. } if url == "https://www.youtube.com/"
            ),
            "{:?}",
            result.items
        );
        assert!(
            result.items[2..]
                .iter()
                .any(|row| matches!(row, Suggestion::Search { .. }))
        );
        assert!(
            result.items[2..]
                .iter()
                .any(|row| matches!(row, Suggestion::Extension { .. }))
        );
        let result = build_suggestions("yout", &index, &[], &options);
        assert_eq!(result.completion, "ube.com");
        assert_eq!(first_url(&result), Some("https://www.youtube.com/"));
    }

    #[test]
    fn renamed_tabs_match_their_new_name() {
        let tab = TabId::new("tab-2");
        let tabs = [OpenTabRow {
            id: &tab,
            url: "https://docs.rs/serde",
            title: "serde - Rust",
            custom_title: Some("Work Notes"),
            favicon: None,
        }];
        let result = suggest("work notes", &tabs);
        assert!(result.items.iter().any(|s| matches!(s, Suggestion::Page { title, tab_id: Some(_), .. } if title == "Work Notes")), "{:?}", result.items);
    }

    #[test]
    fn rows_say_why_they_were_offered_as_the_old_suggester_did() {
        let tab = TabId::new("tab-2");
        let tabs = [OpenTabRow {
            id: &tab,
            url: "https://docs.rs/serde",
            title: "serde - Rust",
            custom_title: Some("Work Notes"),
            favicon: None,
        }];
        let result = suggest("work notes", &tabs);
        let renamed = result
            .items
            .iter()
            .find(|s| matches!(s, Suggestion::Page { title, .. } if title == "Work Notes"))
            .expect("renamed row");
        assert_eq!(result.via_of(renamed), Some(SuggestionVia::RenamedTab));
        let search = result
            .items
            .iter()
            .find(|s| matches!(s, Suggestion::Search { .. }))
            .expect("search row");
        assert_eq!(result.via_of(search), None);
        let plain = suggest("git", &[]);
        assert_eq!(plain.via_of(&plain.items[0]), None);
        let index = SuggestionIndex::build(history(), bookmarks());
        let engines = built_in_engines();
        let mut options = SuggestOptions::new(&engines[0], NOW);
        options.website_first = false;
        let search_first = build_suggestions("git", &index, &[], &options);
        assert_eq!(
            search_first.via_of(&search_first.items[0]),
            Some(SuggestionVia::SearchFirstInline)
        );
    }

    #[test]
    fn bookmarks_merge_into_history_and_get_a_boost() {
        let index = SuggestionIndex::build(history(), bookmarks());
        assert_eq!(index.len(), 6);
        let result = suggest("serde", &[]);
        assert!(result.items.iter().any(|s| matches!(s, Suggestion::Page { url, bookmarked: true, .. } if url == "https://docs.rs/serde")));
    }

    #[test]
    fn urls_math_and_search_only_mode() {
        let typed = suggest("example.org/path", &[]);
        assert!(
            matches!(&typed.items[0], Suggestion::Page { url, .. } if url == "https://example.org/path")
        );
        let math = suggest("2+2", &[]);
        assert!(
            math.items
                .iter()
                .any(|s| matches!(s, Suggestion::Calc { value, .. } if value == "4"))
        );
        let search_only = suggest("?github", &[]);
        assert_eq!(search_only.items.len(), 1);
        assert!(
            matches!(&search_only.items[0], Suggestion::Search { query, .. } if query == "github")
        );
        assert_eq!(suggest("   ", &[]), SuggestionResult::default());
    }

    #[test]
    fn remote_queries_are_deduplicated_and_capped() {
        let index = SuggestionIndex::build(history(), bookmarks());
        let engines = built_in_engines();
        let remote: Vec<String> = [
            "rust",
            "Rust",
            "rust lang",
            "rust book",
            "rust analyzer",
            "rust std",
            "rusty",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let mut options = SuggestOptions::new(&engines[0], NOW);
        options.remote = &remote;
        let result = build_suggestions("rust", &index, &[], &options);
        let suggested = result
            .items
            .iter()
            .filter(|s| {
                matches!(
                    s,
                    Suggestion::Search {
                        suggested: true,
                        ..
                    }
                )
            })
            .count();
        assert!(suggested <= 4);
        assert!(result.items.iter().all(|s| !matches!(s, Suggestion::Search { query, suggested: true, .. } if query.eq_ignore_ascii_case("rust"))));
    }

    #[test]
    fn omnibox_groups_preserve_the_default_pick() {
        let engines = built_in_engines();
        let index = SuggestionIndex::build(history(), bookmarks());
        let mut options = SuggestOptions::new(&engines[0], NOW);
        let command = CommandAction {
            id: "newTab".into(),
            title: "New Tab".into(),
            keywords: vec![],
            hint: None,
            icon: None,
        };
        options.actions = std::slice::from_ref(&command);
        for query in ["new tab", "example.com", "git", "orchards"] {
            let original = build_suggestions(query, &index, &[], &options);
            let open = CommandAction {
                id: "openGroup:g".into(),
                title: format!("Open {query}"),
                ..command.clone()
            };
            let result = build_suggestions(
                query,
                &index,
                &[],
                &SuggestOptions {
                    group_actions: std::slice::from_ref(&open),
                    ..options
                },
            );
            assert_eq!(result.items[0], original.items[0]);
            assert_eq!(result.completion, original.completion);
            assert!(result.items.contains(&action_row(&open)));
        }
    }

    #[test]
    fn short_queries_keep_tied_exact_actions_up_to_the_row_budget() {
        let engines = built_in_engines();
        let index = SuggestionIndex::default();
        let mut options = SuggestOptions::new(&engines[0], NOW);
        let commands = ["one", "two", "three", "four", "five"].map(|id| CommandAction {
            id: id.into(),
            title: format!("Move Tab to {id}"),
            keywords: vec!["UX".into(), "API".into()],
            hint: None,
            icon: None,
        });
        let secondary = CommandAction {
            id: "pin".into(),
            ..commands[0].clone()
        };
        options.group_actions = std::slice::from_ref(&secondary);
        for query in ["UX", "API"] {
            for count in 2..=commands.len() {
                for split in 0..=count {
                    let (opens, actions) = commands[..count].split_at(split);
                    options.exact_group_opens = opens;
                    options.actions = actions;
                    let result = build_suggestions(query, &index, &[], &options);
                    let ids = result
                        .items
                        .iter()
                        .filter_map(|row| match row {
                            Suggestion::Action { id, .. } => Some(id.as_str()),
                            _ => None,
                        })
                        .collect::<Vec<_>>();
                    assert_eq!(ids.len(), count.min(4));
                    assert!(!ids.contains(&"pin"));
                    if count <= 4 {
                        for command in &commands[..count] {
                            assert!(ids.contains(&command.id.as_str()));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn omnibox_groups_share_the_action_limit_with_the_default_command() {
        let engines = built_in_engines();
        let index = SuggestionIndex::build(history(), bookmarks());
        let command = CommandAction {
            id: "newTab".into(),
            title: "New Tab".into(),
            keywords: vec![],
            hint: None,
            icon: None,
        };
        let groups = ["New Tab", "New Tab notes"]
            .into_iter()
            .flat_map(|name| {
                [
                    CommandAction {
                        id: format!("openGroup:{name}"),
                        title: format!("Open {name}"),
                        ..command.clone()
                    },
                    CommandAction {
                        id: format!("addToGroup:{name}"),
                        title: format!("Add to {name}"),
                        ..command.clone()
                    },
                ]
            })
            .collect::<Vec<_>>();
        let mut options = SuggestOptions::new(&engines[0], NOW);
        options.actions = std::slice::from_ref(&command);
        options.group_actions = &groups;
        let result = build_suggestions("new tab", &index, &[], &options);
        assert_eq!(result.items[0], action_row(&command));
        let actions = result
            .items
            .iter()
            .filter(|row| matches!(row, Suggestion::Action { .. }))
            .count();
        assert_eq!(actions, 4);
    }

    #[test]
    fn commands_match_by_fuzzy_title_and_keywords() {
        let actions = vec![
            CommandAction {
                id: "newTab".into(),
                title: "New Tab".into(),
                keywords: vec![],
                hint: Some("⌘T".into()),
                icon: None,
            },
            CommandAction {
                id: "reopenClosedTab".into(),
                title: "Reopen Closed Tab".into(),
                keywords: vec!["undo close".into()],
                hint: None,
                icon: None,
            },
        ];
        let prepared: Vec<_> = actions.iter().cloned().map(PreparedAction::new).collect();
        for query in [
            "N",
            "new tab",
            "NEW    TAB",
            "undo close",
            "clos",
            "nt",
            "re cl",
            "tab!",
            "!!",
        ] {
            assert_eq!(
                match_command_actions(query, &[], &prepared, 3),
                match_actions(query, &actions, 3)
            );
        }
        let hits = match_actions("new tab", &actions, 3);
        assert_eq!(hits[0].0.id, "newTab");
        assert!(hits[0].2);
        assert_eq!(
            match_actions("undo", &actions, 3)[0].0.id,
            "reopenClosedTab"
        );
        assert!(match_actions("n", &actions, 3).is_empty());
        let index = SuggestionIndex::build(history(), bookmarks());
        let engines = built_in_engines();
        let mut options = SuggestOptions::new(&engines[0], NOW);
        options.actions = &actions;
        let result = build_suggestions("new tab", &index, &[], &options);
        assert!(matches!(&result.items[0], Suggestion::Action { id, .. } if id == "newTab"));
    }

    #[test]
    fn bangs_scope_suggestions_to_their_site() {
        let index = SuggestionIndex::build(history(), bookmarks());
        let engines = built_in_engines();
        let mut options = SuggestOptions::new(&engines[0], NOW);
        options.bangs = Some(Bangs::bundled());
        let result = build_suggestions("!gh ardia", &index, &[], &options);
        assert!(matches!(
            &result.items[0],
            Suggestion::Search { bang: true, .. }
        ));
        assert!(result.items.iter().skip(1).all(
            |s| matches!(s, Suggestion::Page { url, .. } if host_of(url).ends_with("github.com"))
        ));
        let home = build_suggestions("!gh", &index, &[], &options);
        assert!(
            matches!(&home.items[0], Suggestion::Page { url, .. } if url.starts_with("https://github.com"))
        );
    }

    fn email_rows(
        text: &str,
        history: Vec<PageRow<'_>>,
        tabs: &[OpenTabRow<'_>],
        prevent_inline: bool,
        website_first: bool,
    ) -> SuggestionResult {
        let index = SuggestionIndex::build(history, Vec::new());
        let engines = built_in_engines();
        let mut options = SuggestOptions::new(&engines[0], NOW);
        options.prevent_inline = prevent_inline;
        options.website_first = website_first;
        build_suggestions(text, &index, tabs, &options)
    }

    fn searches_for(row: &Suggestion, text: &str) -> bool {
        matches!(row, Suggestion::Search { query, url, suggested: false, bang: false, .. }
            if query == text && url.contains(&crate::url::encode_uri_component(text)))
    }

    #[test]
    fn a_custom_domain_email_leads_with_its_site_then_searches_the_email() {
        for prevent_inline in [false, true] {
            for website_first in [true, false] {
                let result = email_rows(
                    "haroon@jamil.no",
                    history(),
                    &[],
                    prevent_inline,
                    website_first,
                );
                assert_eq!(
                    result.items[0],
                    Suggestion::Page {
                        url: "https://jamil.no".into(),
                        title: String::new(),
                        favicon: None,
                        tab_id: None,
                        bookmarked: false,
                        visited: false,
                    },
                    "prevent_inline {prevent_inline}, website_first {website_first}"
                );
                assert!(
                    searches_for(&result.items[1], "haroon@jamil.no"),
                    "{:?}",
                    result.items
                );
                assert_eq!(result.completion, "");
            }
        }
        let shouted = email_rows("  Haroon@Jamil.NO ", history(), &[], true, true);
        assert!(
            matches!(&shouted.items[0], Suggestion::Page { url, .. } if url == "https://jamil.no")
        );
        assert!(searches_for(&shouted.items[1], "Haroon@Jamil.NO"));
    }

    #[test]
    fn a_custom_domain_email_reuses_a_visited_site_and_an_open_tab() {
        let visited = vec![PageRow {
            url: "https://jamil.no/",
            title: "Jamil",
            favicon: Some("https://jamil.no/favicon.ico"),
            visits: 3,
            last_visit: NOW - 1000,
        }];
        let result = email_rows("haroon@jamil.no", visited, &[], true, true);
        assert!(
            matches!(&result.items[0], Suggestion::Page { url, title, favicon: Some(_), visited: true, tab_id: None, .. }
                if url == "https://jamil.no/" && title == "Jamil"),
            "{:?}",
            result.items
        );
        assert!(searches_for(&result.items[1], "haroon@jamil.no"));

        let tab = TabId::new("tab-jamil");
        let tabs = [OpenTabRow {
            id: &tab,
            url: "https://jamil.no/",
            title: "Jamil",
            custom_title: None,
            favicon: None,
        }];
        let switched = email_rows("haroon@jamil.no", history(), &tabs, true, true);
        assert!(
            matches!(&switched.items[0], Suggestion::Page { tab_id: Some(id), url, .. }
                if id == &tab && url == "https://jamil.no/"),
            "{:?}",
            switched.items
        );
        assert_eq!(
            switched.via_of(&switched.items[0]),
            Some(SuggestionVia::OpenTab)
        );
        assert!(searches_for(&switched.items[1], "haroon@jamil.no"));
    }

    #[test]
    fn an_idn_email_finds_its_punycode_tab_and_history() {
        let visited = vec![PageRow {
            url: "https://xn--mnchen-3ya.de/",
            title: "München",
            favicon: Some("https://xn--mnchen-3ya.de/favicon.ico"),
            visits: 2,
            last_visit: NOW - 1000,
        }];
        let result = email_rows("haroon@münchen.de", visited, &[], true, true);
        assert!(
            matches!(&result.items[0], Suggestion::Page { url, title, visited: true, tab_id: None, .. }
                if url == "https://xn--mnchen-3ya.de/" && title == "München"),
            "{:?}",
            result.items
        );
        assert!(searches_for(&result.items[1], "haroon@münchen.de"));

        let tab = TabId::new("tab-munchen");
        let tabs = [OpenTabRow {
            id: &tab,
            url: "https://xn--mnchen-3ya.de/",
            title: "München",
            custom_title: None,
            favicon: None,
        }];
        let switched = email_rows("haroon@MÜNCHEN.de", history(), &tabs, true, true);
        assert!(
            matches!(&switched.items[0], Suggestion::Page { tab_id: Some(id), .. } if id == &tab),
            "{:?}",
            switched.items
        );
        assert_eq!(
            switched.via_of(&switched.items[0]),
            Some(SuggestionVia::OpenTab)
        );
        assert!(searches_for(&switched.items[1], "haroon@MÜNCHEN.de"));

        let fullwidth = email_rows("haroon@ｇｍａｉｌ.com", history(), &[], true, true);
        assert!(searches_for(&fullwidth.items[0], "haroon@ｇｍａｉｌ.com"));
    }

    #[test]
    fn webmail_and_malformed_emails_lead_with_search() {
        for text in [
            "haroon@gmail.com",
            "foo@icloud.com",
            "a@proton.me",
            "haroon@localhost",
            "haroon@foo.local",
            "user:pass@jamil.no",
            "haroon@jamil.no/path",
        ] {
            let result = email_rows(text, history(), &[], true, true);
            assert!(
                result
                    .items
                    .iter()
                    .all(|row| !matches!(row, Suggestion::Page { url, .. } if url.contains("jamil.no") || url.contains("gmail.com") || url.contains("icloud.com") || url.contains("proton.me"))),
                "{text}: {:?}",
                result.items
            );
            assert!(
                searches_for(&result.items[0], text),
                "{text}: {:?}",
                result.items
            );
        }
    }

    #[test]
    fn keys_normalize_root_slashes_and_routes() {
        assert_eq!(with_root_slash("https://a.com"), "https://a.com/");
        assert_eq!(with_root_slash("https://a.com?x"), "https://a.com/?x");
        assert_eq!(with_root_slash("ftp://a"), "ftp://a");
        assert_eq!(
            page_key("https://a.com/x/#/route"),
            "https://a.com/x#/route"
        );
        assert_eq!(page_key("https://a.com/x#frag"), "https://a.com/x");
        assert_eq!(route_of("https://a.com/#!/r"), "#!/r");
    }

    #[test]
    fn large_histories_stay_fast_and_bounded() {
        let urls: Vec<String> = (0..20_000)
            .map(|i| format!("https://site{i}.example.com/page/{i}"))
            .collect();
        let rows: Vec<PageRow<'_>> = urls
            .iter()
            .map(|u| PageRow {
                url: u,
                title: "Some page title",
                favicon: None,
                visits: 3,
                last_visit: NOW,
            })
            .collect();
        let index = SuggestionIndex::build(rows, Vec::new());
        let engines = built_in_engines();
        let started = std::time::Instant::now();
        let result = build_suggestions(
            "site19999",
            &index,
            &[],
            &SuggestOptions::new(&engines[0], NOW),
        );
        assert!(result.items.len() <= 8);
        assert!(
            started.elapsed().as_millis() < 500,
            "{:?}",
            started.elapsed()
        );
    }

    fn saved(
        url: &'static str,
        title: &'static str,
        favicon: Option<&'static str>,
    ) -> PageRow<'static> {
        PageRow {
            url,
            title,
            favicon,
            visits: 3,
            last_visit: NOW - 1000,
        }
    }

    fn suggest_from(
        typed: &str,
        history: Vec<PageRow<'_>>,
        marks: Vec<PageRow<'_>>,
    ) -> SuggestionResult {
        let engines = built_in_engines();
        let options = SuggestOptions::new(&engines[0], NOW);
        let index = SuggestionIndex::build(history, marks);
        build_suggestions(typed, &index, &[], &options)
    }

    fn page(row: &Suggestion) -> (&str, &str, Option<&str>, bool, bool) {
        match row {
            Suggestion::Page {
                url,
                title,
                favicon,
                bookmarked,
                visited,
                ..
            } => (url, title, favicon.as_deref(), *bookmarked, *visited),
            other => panic!("not a page: {other:?}"),
        }
    }

    fn via_of(result: &SuggestionResult) -> Option<SuggestionVia> {
        let key = result.items[0].key();
        result
            .via
            .iter()
            .find(|(at, _)| *at == key)
            .map(|(_, via)| *via)
    }

    #[test]
    fn a_typed_address_keeps_its_fragment_when_the_page_is_saved_under_another() {
        let share = "https://excalidraw.com/#json=id,key";
        for url in [
            "https://excalidraw.com/",
            "https://excalidraw.com",
            "https://excalidraw.com/#json=old,key",
            "https://excalidraw.com/#room=a",
        ] {
            let result = suggest_from(share, vec![saved(url, "Excalidraw", Some("icon"))], vec![]);
            assert_eq!(
                page(&result.items[0]),
                (share, "Excalidraw", Some("icon"), false, false),
                "saved {url}: opens the typed address with the saved title and icon, and isn't offered for removal"
            );
            assert_eq!(via_of(&result), Some(SuggestionVia::Literal), "saved {url}");
        }
        let marked = suggest_from(
            share,
            vec![],
            vec![saved("https://excalidraw.com/", "Excalidraw", None)],
        );
        assert_eq!(page(&marked.items[0]).0, share, "a bookmarked page too");
        let guide = suggest_from(
            "https://docs.example.com/guide#install",
            vec![saved("https://docs.example.com/guide", "Guide", None)],
            vec![],
        );
        assert_eq!(
            page(&guide.items[0]).0,
            "https://docs.example.com/guide#install"
        );
    }

    #[test]
    fn a_typed_address_keeps_its_fragment_when_an_open_tab_shows_the_page_at_another() {
        let share = "https://excalidraw.com/#json=id,key";
        let (old_board, shared_board, front) = (
            TabId::new("old-board"),
            TabId::new("shared-board"),
            TabId::new("front"),
        );
        let open = |id, url| OpenTabRow {
            id,
            url,
            title: "Excalidraw",
            custom_title: None,
            favicon: None,
        };
        let switches_to = |items: &[Suggestion], tab: &TabId| {
            items
                .iter()
                .any(|row| matches!(row, Suggestion::Page { tab_id: Some(id), .. } if id == tab))
        };
        for url in [
            "https://excalidraw.com/",
            "https://excalidraw.com/#json=old,key",
        ] {
            let result = suggest(share, &[open(&old_board, url)]);
            assert!(
                matches!(&result.items[0], Suggestion::Page { url, tab_id: None, .. } if url == share),
                "a tab at {url}: {:?}",
                result.items[0]
            );
            assert!(
                !switches_to(&result.items, &old_board),
                "a tab at {url} is offered for the typed address: {:?}",
                result.items
            );
        }
        let both = suggest(
            share,
            &[
                open(&old_board, "https://excalidraw.com/#json=old,key"),
                open(&shared_board, share),
            ],
        );
        assert!(
            switches_to(&both.items, &shared_board) && !switches_to(&both.items, &old_board),
            "the tab already at the typed address: {:?}",
            both.items
        );
        let whole_page = suggest(
            "https://excalidraw.com/",
            &[open(&front, "https://excalidraw.com/#json=old,key")],
        );
        assert!(
            switches_to(&whole_page.items, &front),
            "an address typed without a fragment still offers the tab: {:?}",
            whole_page.items
        );
    }

    #[test]
    fn a_switch_row_never_shows_a_saved_fragment_its_tab_is_not_at() {
        let share = "https://excalidraw.com/#json=id,key";
        let old = "https://excalidraw.com/#json=old,key";
        let old_board = TabId::new("old-board");
        let tabs = [OpenTabRow {
            id: &old_board,
            url: old,
            title: "Excalidraw",
            custom_title: None,
            favicon: None,
        }];
        let engines = built_in_engines();
        let options = SuggestOptions::new(&engines[0], NOW);
        let index = SuggestionIndex::build(vec![saved(share, "Shared board", None)], vec![]);
        for typed in [share, "excalidraw"] {
            let result = build_suggestions(typed, &index, &tabs, &options);
            for row in &result.items {
                if let Suggestion::Page {
                    url,
                    tab_id: Some(tab),
                    bookmarked,
                    visited,
                    ..
                } = row
                {
                    assert!(
                        tab != &old_board || url == old || !url.contains('#'),
                        "typed {typed}: a row shows {url} but switches to the tab at {old}: {:?}",
                        result.items
                    );
                    assert!(
                        url != old || (!bookmarked && !visited),
                        "typed {typed}: the tab's own address is neither saved nor bookmarked: {row:?}"
                    );
                }
            }
        }
        let by_name = build_suggestions("excalidraw", &index, &tabs, &options);
        let switches = by_name
            .items
            .iter()
            .filter_map(|row| match row {
                Suggestion::Page { tab_id, .. } => tab_id.as_ref(),
                _ => None,
            })
            .filter(|tab| *tab == &old_board)
            .count();
        assert_eq!(
            switches, 1,
            "one switch row for the tab: {:?}",
            by_name.items
        );
    }

    #[test]
    fn a_typed_address_saved_as_typed_stays_its_own_history_row() {
        let share = "https://excalidraw.com/#json=id,key";
        let exact = suggest_from(share, vec![saved(share, "Excalidraw", None)], vec![]);
        assert_eq!(
            page(&exact.items[0]),
            (share, "Excalidraw", None, false, true)
        );
        assert_eq!(
            via_of(&exact),
            None,
            "the exact saved address is no literal row"
        );

        let twice = vec![
            saved(
                "https://excalidraw.com/#json=old,key",
                "Old board",
                Some("old"),
            ),
            saved(share, "Shared board", Some("shared")),
        ];
        let later = suggest_from(share, twice, vec![]);
        assert_eq!(
            page(&later.items[0]),
            (share, "Shared board", Some("shared"), false, true),
            "saved under two fragments: the typed one, with its own title, icon and remove button"
        );

        let marks = vec![saved(share, "Board", None)];
        let marked = suggest_from(
            share,
            vec![saved("https://excalidraw.com/", "Excalidraw", None)],
            marks,
        );
        assert_eq!(
            page(&marked.items[0]),
            (share, "Board", None, true, false),
            "the exact address is bookmarked"
        );
    }

    #[test]
    fn a_typed_address_opens_its_own_slash_form() {
        let board = "https://example.com/board";
        let plain = suggest_from(
            board,
            vec![
                saved("https://example.com/board/", "Board with slash", None),
                saved(board, "Board", None),
            ],
            vec![],
        );
        assert_eq!(page(&plain.items[0]), (board, "Board", None, false, true));
        let room = "https://example.com/board#room";
        let slash_only = suggest_from(
            room,
            vec![saved(
                "https://example.com/board/#room",
                "Room with slash",
                None,
            )],
            vec![],
        );
        assert_eq!(
            page(&slash_only.items[0]),
            (room, "Room with slash", None, false, false),
            "no exact row: the typed address, not the saved slash form"
        );
    }

    #[test]
    fn a_typed_route_borrows_only_from_its_own_route() {
        let history = vec![
            saved("https://a.com/#/a", "Route A", Some("a.ico")),
            saved("https://a.com/#/b", "Route B", Some("b.ico")),
        ];
        let b = suggest_from("https://a.com/#/b", history.clone(), vec![]);
        assert_eq!(
            page(&b.items[0]),
            ("https://a.com/#/b", "Route B", Some("b.ico"), false, true)
        );
        let c = suggest_from("https://a.com/#/c", history, vec![]);
        assert_eq!(
            page(&c.items[0]),
            ("https://a.com/#/c", "", None, false, false)
        );
    }

    #[test]
    fn an_inline_completion_opens_the_completed_host_not_a_saved_fragment() {
        let linkedin = suggest_from(
            "lin",
            vec![saved("https://www.linkedin.com/#feed", "LinkedIn", None)],
            vec![],
        );
        assert_eq!(linkedin.completion, "kedin.com");
        assert_eq!(
            page(&linkedin.items[0]),
            ("https://www.linkedin.com/", "LinkedIn", None, false, false)
        );
        for typed in ["ugc.hek", "ugc.hekuto.dev"] {
            let grid = suggest_from(
                typed,
                vec![saved("https://ugc.hekuto.dev/#grid", "UGC Radar", None)],
                vec![],
            );
            assert_eq!(
                page(&grid.items[0]).0,
                "https://ugc.hekuto.dev/",
                "{typed}: the host, not the saved #grid"
            );
        }
    }
}
