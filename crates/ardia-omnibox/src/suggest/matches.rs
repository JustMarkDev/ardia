use super::page_use::{UNUSED_PAGE, USED_AS_BOOKMARK, visit_weight};
use super::{BOOKMARK_BONUS, Candidate, Query, URL_PREFIX, has};

impl Query {
    pub(super) fn score_word(&self, c: &Candidate, url: bool, title: bool) -> f64 {
        let si = if !url {
            None
        } else if c.shown.lower.as_bytes().starts_with(self.q_finder.needle()) {
            Some(0)
        } else {
            self.q_finder.find(c.shown.lower.as_bytes())
        };
        let ti = if title {
            self.q_finder.find(c.title_lower.as_bytes())
        } else {
            None
        };
        if si.is_none() && ti.is_none() {
            return 0.0;
        }
        let long = self.q_at_least_2_chars;
        let mut s = match si {
            Some(0) => URL_PREFIX,
            Some(_) if self.at_segment_start(&c.shown.lower) => 60.0,
            Some(_) if long => 30.0,
            _ => 0.0,
        };
        match ti {
            Some(at) if self.starts_a_name(c, at) => s += 40.0,
            Some(_) if long => s += 20.0,
            _ if !long && self.word && has(&c.title_words, &self.spaced_q) => s += 20.0,
            _ => {}
        }
        s
    }
}

#[derive(Clone, Debug)]
pub(super) struct Planes {
    url: Box<[Vec<u64>; 256]>,
    title: Box<[Vec<u64>; 256]>,
    characters: Box<[Vec<u64>; 128]>,
    initials: Box<[Vec<u64>; 68]>,
    url_segments: Box<[Vec<u64>; 68]>,
    title_words: Box<[Vec<u64>; 68]>,
    first_url: Vec<u8>,
    first_title: Vec<u8>,
    pub(super) max_boost: Vec<u16>,
    pub(super) most_used: Vec<f32>,
    unfiltered: bool,
}

impl Default for Planes {
    fn default() -> Self {
        Self {
            url: Box::new(std::array::from_fn(|_| Vec::new())),
            title: Box::new(std::array::from_fn(|_| Vec::new())),
            characters: Box::new(std::array::from_fn(|_| Vec::new())),
            initials: Box::new(std::array::from_fn(|_| Vec::new())),
            url_segments: Box::new(std::array::from_fn(|_| Vec::new())),
            title_words: Box::new(std::array::from_fn(|_| Vec::new())),
            first_url: Vec::new(),
            first_title: Vec::new(),
            max_boost: Vec::new(),
            most_used: Vec::new(),
            unfiltered: false,
        }
    }
}

fn initial(byte: u8) -> Option<usize> {
    match byte {
        b'!'..=b'@' => Some(usize::from(byte - b'!')),
        b'['..=b'~' => Some(usize::from(byte - b'!' - 26)),
        _ => None,
    }
}

fn pairs(text: &[u8]) -> impl Iterator<Item = usize> + '_ {
    text.array_windows()
        .map(|&[a, b]| usize::from(a.wrapping_mul(37).wrapping_add(b)))
}

impl Planes {
    fn all(&mut self) -> impl Iterator<Item = &mut Vec<u64>> {
        self.url
            .iter_mut()
            .chain(self.title.iter_mut())
            .chain(self.characters.iter_mut())
            .chain(self.initials.iter_mut())
            .chain(self.url_segments.iter_mut())
            .chain(self.title_words.iter_mut())
    }

    pub(super) fn set(&mut self, at: usize, c: &Candidate, append: bool) {
        if !self.unfiltered && self.index(at, c, append).is_none() {
            self.unfiltered = true;
        }
    }

    fn index(&mut self, at: usize, c: &Candidate, append: bool) -> Option<()> {
        let word = at / 64;
        let bit = 1u64 << (at % 64);
        let mark = |planes: &mut [Vec<u64>], bucket: usize| {
            *planes.get_mut(bucket)?.get_mut(word)? |= bit;
            Some(())
        };
        let boost = c.visit_score.ceil() as u16
            + if c.bookmarked {
                BOOKMARK_BONUS as u16
            } else {
                0
            };
        let marked = if c.bookmarked { USED_AS_BOOKMARK } else { 0.0 };
        let most_used = ((UNUSED_PAGE + visit_weight(c.visits) + marked) as f32).next_up();
        if !append {
            *self.max_boost.get_mut(at)? = boost;
            *self.most_used.get_mut(at)? = most_used;
            for plane in self.all() {
                *plane.get_mut(word)? &= !bit;
            }
        } else {
            self.max_boost.push(boost);
            self.most_used.push(most_used);
            if at.is_multiple_of(64) {
                for plane in self.all() {
                    plane.push(0);
                }
            }
        }
        let url = c.shown.lower.as_bytes();
        let title = c.title_lower.as_bytes();
        for (text, first) in [(url, &mut self.first_url), (title, &mut self.first_title)] {
            let bucket = text.first().copied().and_then(initial);
            if let Some(i) = bucket {
                mark(self.initials.as_mut(), i)?;
            }
            let value = bucket.map_or(u8::MAX, |i| i as u8);
            if append {
                first.push(value);
            } else {
                *first.get_mut(at)? = value;
            }
        }
        let mut characters = 0u128;
        for &byte in url.iter().chain(title) {
            if byte.is_ascii() {
                characters |= 1u128 << byte;
            }
        }
        while characters != 0 {
            mark(
                self.characters.as_mut(),
                characters.trailing_zeros() as usize,
            )?;
            characters &= characters - 1;
        }
        for bucket in pairs(url) {
            mark(self.url.as_mut(), bucket)?;
        }
        for bucket in pairs(title) {
            mark(self.title.as_mut(), bucket)?;
        }
        let segments = url
            .array_windows()
            .filter_map(|&[a, b]| matches!(a, b'.' | b'/').then_some(b));
        let words = c
            .title_words
            .as_bytes()
            .array_windows()
            .filter_map(|&[a, b]| (a == b' ').then_some(b));
        for bucket in segments
            .filter(|b| !matches!(b, b'.' | b'/'))
            .filter_map(initial)
        {
            mark(self.url_segments.as_mut(), bucket)?;
            mark(self.initials.as_mut(), bucket)?;
        }
        for bucket in words.filter_map(initial) {
            mark(self.title_words.as_mut(), bucket)?;
            mark(self.initials.as_mut(), bucket)?;
        }
        Some(())
    }

    pub(super) fn pop(&mut self, at: usize) {
        self.first_url.pop();
        self.first_title.pop();
        self.max_boost.pop();
        self.most_used.pop();
        for plane in self.all() {
            if at.is_multiple_of(64) {
                plane.pop();
            } else if let Some(word) = plane.get_mut(at / 64) {
                *word &= !(1 << (at % 64));
            }
        }
    }

    fn initial_score(&self, i: usize, at: usize, bit: u64) -> Option<f64> {
        let url = if *self.first_url.get(at)? == i as u8 {
            URL_PREFIX
        } else if self.url_segments.get(i)?.get(at / 64)? & bit != 0 {
            60.0
        } else {
            0.0
        };
        let title = if *self.first_title.get(at)? == i as u8 {
            40.0
        } else if self.title_words.get(i)?.get(at / 64)? & bit != 0 {
            20.0
        } else {
            0.0
        };
        Some(url + title)
    }

    pub(super) fn boost(&self, at: usize) -> f64 {
        if self.unfiltered {
            return f64::INFINITY;
        }
        self.max_boost
            .get(at)
            .map_or(f64::INFINITY, |&boost| f64::from(boost))
    }

    pub(super) fn most_used(&self, at: usize) -> f64 {
        if self.unfiltered {
            return f64::INFINITY;
        }
        self.most_used
            .get(at)
            .map_or(f64::INFINITY, |&used| f64::from(used))
    }

    pub(super) fn scores<'a>(
        &'a self,
        filter: &'a QueryFilter,
        query: &'a Query,
        pages: &'a [Candidate],
        range: std::ops::Range<usize>,
    ) -> impl Iterator<Item = (usize, f64)> + 'a {
        let words = if range.is_empty() {
            0..0
        } else {
            range.start / 64..range.end.div_ceil(64)
        };
        words.flat_map(move |word| {
            let base = word * 64;
            let (mut url, mut title) = (u64::MAX, u64::MAX);
            let mask_for = |planes: &[Vec<u64>], bucket: usize| {
                planes
                    .get(bucket)
                    .and_then(|plane| plane.get(word))
                    .copied()
                    .unwrap_or(u64::MAX)
            };
            let mut mask = if self.unfiltered {
                u64::MAX
            } else {
                match filter {
                    QueryFilter::Initial(i) => mask_for(self.initials.as_ref(), *i),
                    QueryFilter::Pairs { tokens, singles } => {
                        let mut remaining = singles.iter().fold(u64::MAX, |mask, &byte| {
                            mask & mask_for(self.characters.as_ref(), byte)
                        });
                        for token in tokens {
                            (url, title) = (remaining, remaining);
                            for &i in token {
                                url &= mask_for(self.url.as_ref(), i);
                                title &= mask_for(self.title.as_ref(), i);
                                if url | title == 0 {
                                    break;
                                }
                            }
                            remaining = url | title;
                            if remaining == 0 {
                                break;
                            }
                        }
                        remaining
                    }
                }
            };
            mask &= u64::MAX << range.start.saturating_sub(base);
            mask &= u64::MAX >> (base + 64).saturating_sub(range.end);
            std::iter::from_fn(move || {
                if mask == 0 {
                    return None;
                }
                let at = base + mask.trailing_zeros() as usize;
                let bit = 1u64 << (at % 64);
                mask &= mask - 1;
                let page = pages.get(at)?;
                let score = match filter {
                    _ if self.unfiltered => query.score(page),
                    QueryFilter::Initial(i) => self
                        .initial_score(*i, at, bit)
                        .unwrap_or_else(|| query.score(page)),
                    QueryFilter::Pairs { tokens, .. }
                        if tokens.len() == 1 && query.tokens.len() == 1 =>
                    {
                        query.score_word(page, url & bit != 0, title & bit != 0)
                    }
                    QueryFilter::Pairs { .. } => query.score(page),
                };
                Some((at, score))
            })
            .filter(|(_, score)| *score > 0.0)
        })
    }
}

pub(super) enum QueryFilter {
    Initial(usize),
    Pairs {
        tokens: Vec<Vec<usize>>,
        singles: Vec<usize>,
    },
}

impl QueryFilter {
    pub(super) fn new(query: &Query) -> Self {
        if let [byte] = query.q_finder.needle()
            && let Some(i) = initial(*byte)
        {
            return Self::Initial(i);
        }
        let mut singles = Vec::new();
        let mut tokens = Vec::new();
        for token in &query.tokens {
            if let [byte] = token.raw.as_bytes() {
                singles.push(usize::from(*byte));
            } else {
                let mut buckets: Vec<_> = pairs(token.raw.as_bytes()).collect();
                buckets.sort_unstable();
                buckets.dedup();
                tokens.push(buckets);
            }
        }
        Self::Pairs { tokens, singles }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_index_falls_back_to_full_scoring() {
        let pages = [Candidate::new("https://a.test", "Alpha", None)];
        let mut planes = Planes::default();
        planes.set(0, &pages[0], false);
        for q in ["a", "alp", "test", "z"] {
            let query = Query::new(q);
            let filter = QueryFilter::new(&query);
            let score = query.score(&pages[0]);
            let expected = (score > 0.0).then_some((0, score));
            assert!(planes.scores(&filter, &query, &pages, 0..1).eq(expected));
            assert!(planes.boost(0) >= pages[0].visit_score);
        }
    }

    #[test]
    fn filtered_scores_match_full_scoring_for_every_initial_and_token_shape() {
        for (url, title) in [
            (
                "https://www.rust-lang.org/a9/path#abc",
                "Rust 0123456789 élan",
            ),
            ("https://xn--mnchen-3ya.de/Ö/3", "Kelvin İSTANBUL"),
            ("https://example.net/9.abc/", "π abc/123-foo"),
            ("about:blank", ""),
            ("https://a.test/-name/..", "/a b"),
            ("https://c.test/a+b", ".Punctuated"),
            ("https://🦀.example/hi there", "Case\nwith spaces"),
        ] {
            let old = Candidate::new("https://z.test/g", "Green Zebra", None);
            let mut pages = vec![old; 66];
            let mut planes = Planes::default();
            for (at, page) in pages.iter().enumerate() {
                planes.set(at, page, true);
            }
            planes.pop(65);
            planes.pop(64);
            pages.truncate(65);
            pages[63] = Candidate::new(url, title, None);
            planes.set(63, &pages[63], false);
            pages[64] = Candidate::new(url, title, None);
            planes.set(64, &pages[64], true);
            for q in ('a'..='z').chain('0'..='9').map(|ch| ch.to_string()).chain(
                [
                    "", "abc", "ü", "9.", "a9 path", "rust 01", "12 foo", "?", "/", " ",
                    "hi there", "🦀", "rust", "example", "0123", "k", "3", "www", "foo", "a rust",
                    "9 a", "a b", "/", ".", "-", ":", "a +", "c .", "a / b",
                ]
                .map(str::to_owned),
            ) {
                let query = Query::new(&q);
                let filter = QueryFilter::new(&query);
                let mut scores = [0.0; 3];
                for (at, score) in planes.scores(&filter, &query, &pages, 62..65) {
                    assert!(score > 0.0, "nonmatch reached ranking for {url} {q}");
                    scores[at - 62] = score;
                }
                let expected: [f64; 3] = std::array::from_fn(|i| query.score(&pages[62 + i]));
                assert_eq!(scores, expected, "{url} {q}");
            }
        }
    }
}
