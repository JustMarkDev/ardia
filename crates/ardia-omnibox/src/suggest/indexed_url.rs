use super::{MAX_INDEXED_SHOWN, display_url};

#[derive(Clone, Debug, PartialEq)]
pub(super) struct IndexedUrl {
    pub(super) display: String,
    pub(super) lower: String,
    pub(super) words: String,
    pub(super) clipped: bool,
    pub(super) has_space: bool,
}

impl IndexedUrl {
    pub(super) fn new(url: &str) -> Self {
        let raw = display_url(url);
        let display = clip(&raw, MAX_INDEXED_SHOWN).to_owned();
        let lower = display.to_lowercase();
        Self {
            clipped: raw.len() > MAX_INDEXED_SHOWN,
            has_space: lower.contains(char::is_whitespace),
            words: words_of(&lower),
            display,
            lower,
        }
    }
}

pub(super) fn clip(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

pub(super) fn words_of(lower: &str) -> String {
    let mut out = String::with_capacity(lower.len() + 1);
    let mut gap = true;
    for c in lower.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if gap {
                out.push(' ');
            }
            out.push(c);
            gap = false;
        } else {
            gap = true;
        }
    }
    out
}
