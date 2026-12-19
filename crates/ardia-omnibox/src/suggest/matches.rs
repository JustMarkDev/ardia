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
            Some(0) => s += 40.0,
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
    text.windows(2)
        .map(|pair| usize::from(pair[0].wrapping_mul(37).wrapping_add(pair[1])))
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
        let word = at / 64;
        let bit = 1u64 << (at % 64);
        let boost = c.visit_score.ceil() as u16
            + if c.bookmarked {
                BOOKMARK_BONUS as u16
            } else {
                0
            };
        if !append {
            self.max_boost[at] = boost;
            for plane in self.all() {
                plane[word] &= !bit;
            }
        } else {
            self.max_boost.push(boost);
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
                self.initials[i][word] |= bit;
            }
            let value = bucket.map_or(u8::MAX, |i| i as u8);
            if append {
                first.push(value);
            } else {
                first[at] = value;
            }
        }
        let mut characters = 0u128;
        for &byte in url.iter().chain(title) {
            if byte.is_ascii() {
                characters |= 1u128 << byte;
            }
        }
        while characters != 0 {
            self.characters[characters.trailing_zeros() as usize][word] |= bit;
            characters &= characters - 1;
        }
        for bucket in pairs(url) {
            self.url[bucket][word] |= bit;
        }
        for bucket in pairs(title) {
            self.title[bucket][word] |= bit;
        }
        let segments = url
            .windows(2)
            .filter(|p| matches!(p[0], b'.' | b'/'))
            .map(|p| p[1]);
        let words = c
            .title_words
            .as_bytes()
            .windows(2)
            .filter(|p| p[0] == b' ')
            .map(|p| p[1]);
        for bucket in segments
            .filter(|b| !matches!(b, b'.' | b'/'))
            .filter_map(initial)
        {
            self.url_segments[bucket][word] |= bit;
            self.initials[bucket][word] |= bit;
        }
        for bucket in words.filter_map(initial) {
            self.title_words[bucket][word] |= bit;
            self.initials[bucket][word] |= bit;
        }
    }

    pub(super) fn pop(&mut self, at: usize) {
        self.first_url.pop();
        self.first_title.pop();
        self.max_boost.pop();
        for plane in self.all() {
            if at.is_multiple_of(64) {
                plane.pop();
            } else {
                plane[at / 64] &= !(1 << (at % 64));
            }
        }
    }

    fn initial_score(&self, i: usize, at: usize, bit: u64) -> f64 {
        let url = if self.first_url[at] == i as u8 {
            URL_PREFIX
        } else if self.url_segments[i][at / 64] & bit != 0 {
            60.0
        } else {
            0.0
        };
        let title = if self.first_title[at] == i as u8 {
            40.0
        } else if self.title_words[i][at / 64] & bit != 0 {
            20.0
        } else {
            0.0
        };
        url + title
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
            let mut mask = match filter {
                QueryFilter::Initial(i) => self.initials[*i][word],
                QueryFilter::Pairs { tokens, singles } => {
                    let mut remaining = singles
                        .iter()
                        .fold(u64::MAX, |mask, &byte| mask & self.characters[byte][word]);
                    for token in tokens {
                        (url, title) = (remaining, remaining);
                        for &i in token {
                            url &= self.url[i][word];
                            title &= self.title[i][word];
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
                let score = match filter {
                    QueryFilter::Initial(i) => self.initial_score(*i, at, bit),
                    QueryFilter::Pairs { tokens, .. }
                        if tokens.len() == 1 && query.tokens.len() == 1 =>
                    {
                        query.score_word(&pages[at], url & bit != 0, title & bit != 0)
                    }
                    QueryFilter::Pairs { .. } => query.score(&pages[at]),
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
