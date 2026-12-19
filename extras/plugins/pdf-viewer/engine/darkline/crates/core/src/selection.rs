//! The selection model: a range of caret positions that can span pages, extended by
//! characters, words or lines.

use crate::text::TextPage;

/// A caret position in the document.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct TextPos {
    pub page: usize,
    pub index: usize,
}

impl TextPos {
    pub const fn new(page: usize, index: usize) -> Self {
        Self { page, index }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Granularity {
    #[default]
    Char,
    Word,
    Line,
}

/// A selection: the unit the gesture started on (`anchor`, a range so a double-click keeps
/// its word) and where it is now (`focus`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub anchor_start: TextPos,
    pub anchor_end: TextPos,
    pub focus: TextPos,
    pub granularity: Granularity,
}

/// Snap a caret to the start or end of its word or line.
pub fn snap(page: &TextPage, pos: usize, g: Granularity, to_end: bool) -> usize {
    let probe = if to_end { pos.saturating_sub(1) } else { pos };
    match g {
        Granularity::Char => pos,
        Granularity::Word => match page.word_of(probe.min(page.chars.len().saturating_sub(1))) {
            Some(w) => {
                if to_end {
                    w.chars.end
                } else {
                    w.chars.start
                }
            }
            None => pos,
        },
        Granularity::Line => match page.line_of(probe) {
            Some(l) => {
                let l = &page.lines[l];
                if to_end { l.chars.end } else { l.chars.start }
            }
            None => pos,
        },
    }
}

impl Selection {
    /// A selection starting at a caret. For words and lines the anchor covers the unit under it.
    pub fn start(page: &TextPage, pos: usize, granularity: Granularity) -> Self {
        let p = page.page;
        let (a, b) = match granularity {
            Granularity::Char => (pos, pos),
            _ => {
                let probe = pos.min(page.chars.len().saturating_sub(1));
                (snap(page, probe, granularity, false), snap(page, probe + 1, granularity, true))
            }
        };
        Self { anchor_start: TextPos::new(p, a), anchor_end: TextPos::new(p, b), focus: TextPos::new(p, b), granularity }
    }

    /// Move the focus, snapping by the selection's granularity.
    pub fn extend(&mut self, page: &TextPage, pos: usize) {
        let to_end = TextPos::new(page.page, pos) >= self.anchor_start;
        self.focus = TextPos::new(page.page, snap(page, pos, self.granularity, to_end));
    }

    /// The ordered range `[start, end)` the selection covers.
    pub fn range(&self) -> (TextPos, TextPos) {
        if self.focus < self.anchor_start {
            (self.focus, self.anchor_end)
        } else {
            (self.anchor_start, self.focus.max(self.anchor_end))
        }
    }

    pub fn is_empty(&self) -> bool {
        let (a, b) = self.range();
        a == b
    }

    /// The caret range this selection covers on `page` (of `chars` characters).
    pub fn page_range(&self, page: usize, chars: usize) -> Option<std::ops::Range<usize>> {
        let (a, b) = self.range();
        if page < a.page || page > b.page {
            return None;
        }
        let s = if page == a.page { a.index } else { 0 };
        let e = if page == b.page { b.index } else { chars };
        (s < e).then_some(s..e.min(chars))
    }
}
