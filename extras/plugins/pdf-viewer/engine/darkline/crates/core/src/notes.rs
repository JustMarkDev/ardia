//! Notes on a page, as every app shows them: which annotations are listed as notes, the words a
//! text mark covers, and where their markers go so they never cover the text.

use crate::Document;
use crate::outline::PageAnnot;
use crate::text::{TextChar, TextPage};

/// A marker's sizes, in view points: a note's (where it was put), a markup's comment's (beside
/// its text) and the badge a comment falls back to with no room anywhere.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sizes {
    pub note: f32,
    pub comment: f32,
    pub badge: f32,
}

impl Default for Sizes {
    fn default() -> Self {
        Self { note: 20.0, comment: 16.0, badge: 12.0 }
    }
}

/// A marker placed on its page: its annotation (its place in the page's `/Annots`), its top left
/// in view points from the page's top left, its side, and whether it's a markup's comment, beside
/// the text (a note is where it was put).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Marker {
    pub index: usize,
    pub x: f32,
    pub y: f32,
    pub side: f32,
    pub comment: bool,
}

impl PageAnnot {
    /// Listed as a note: a note, or a markup with a comment (a text box's words are on the
    /// page); never a reply.
    pub fn listed(&self) -> bool {
        // Media is never a note: a poster's or a clip's `/Contents` is not a comment on it.
        !crate::media::is_media_subtype(&self.subtype) && self.reply_to.is_none() && (self.note() || (self.contents.is_some() && self.subtype != "FreeText"))
    }
}

/// The text under a text mark's lines, its spaces collapsed.
pub fn quote(tp: &TextPage, a: &PageAnnot) -> Option<String> {
    let inside = |c: &TextChar| {
        let m = c.quad.bbox().center();
        a.lines.iter().any(|r| m.x >= r[0] - 1.0 && m.x <= r[2] + 1.0 && m.y >= r[1] - 1.0 && m.y <= r[3] + 1.0)
    };
    let hits: Vec<usize> = tp.chars.iter().enumerate().filter(|(_, c)| inside(c)).map(|(i, _)| i).collect();
    let (a, b) = (hits.first()?, hits.last()?);
    Some(tp.text_range(*a..*b + 1).split_whitespace().collect::<Vec<_>>().join(" ")).filter(|q| !q.is_empty())
}

/// Page `p`'s note markers at zoom `z` (view points a page point), `room` view points free
/// beside the page. A note sits where it was put (its rectangle's top left, where the spec
/// anchors the icon). A markup's comment never covers text: just past the end of its line nearer
/// its words, level with it (the other end when that would touch text), side by side with others
/// there; with no room on the page, just outside it; without room there either, a small badge
/// over its last line's end. In page order (top to bottom, then left to right).
pub fn markers(doc: &Document, p: usize, z: f32, room: f32, sizes: Sizes) -> Vec<Marker> {
    let list = doc.annots(p);
    let pw = doc.page_size(p).map_or(612.0, |s| s.w);
    let tp = if list.iter().any(|a| a.listed() && !a.note()) { doc.text_page(p).ok() } else { None };
    let small = sizes.comment;
    let mut out: Vec<Marker> = Vec::new();
    for a in list.iter().filter(|a| a.listed()) {
        if a.note() {
            out.push(Marker { index: a.index, x: a.rect[0] * z, y: a.rect[1] * z, side: sizes.note, comment: false });
            continue;
        }
        let first = a.lines.first().copied().unwrap_or(a.rect);
        let (cx, cy) = ((first[0] + first[2]) / 2.0, (first[1] + first[3]) / 2.0);
        // The text line the comment's words are on: its ends.
        let line = tp.as_ref().and_then(|tp| tp.lines.iter().find(|l| l.bbox.y0 <= cy && l.bbox.y1 >= cy && l.bbox.x0 <= cx && l.bbox.x1 >= cx)).map(|l| (l.bbox.x0, l.bbox.x1));
        let (left, right) = line.unwrap_or((first[0], first[2]));
        let y = cy * z - small / 2.0;
        // A box clear of every line of text, and on the page.
        let clear = |x: f32| {
            let (x0, y0, x1, y1) = (x / z, y / z, (x + small) / z, (y + small) / z);
            x0 >= 0.0 && x1 <= pw && tp.as_ref().is_none_or(|tp| !tp.lines.iter().any(|l| l.bbox.x0 < x1 && l.bbox.x1 > x0 && l.bbox.y0 < y1 && l.bbox.y1 > y0))
        };
        let near_right = cx >= (left + right) / 2.0;
        let ends = [(right * z + 6.0, 1.0), (left * z - 6.0 - small, -1.0)];
        let order = if near_right { [ends[0], ends[1]] } else { [ends[1], ends[0]] };
        let spot = order.into_iter().find_map(|(x, away)| {
            // Side by side, away from the text, with those already level with it on that side.
            let mut x = x;
            while out.iter().any(|o| o.comment && o.side == small && (o.y - y).abs() < small && (o.x - x).abs() < small) {
                x += away * (small + 4.0);
            }
            clear(x).then_some(x)
        });
        let x = match spot {
            Some(x) => x,
            None if room >= small + 12.0 => {
                if near_right {
                    pw * z + 8.0
                } else {
                    -small - 8.0
                }
            }
            None => {
                let last = a.lines.last().copied().unwrap_or(a.rect);
                out.push(Marker { index: a.index, x: last[2] * z - sizes.badge / 2.0, y: last[1] * z - sizes.badge * 0.8, side: sizes.badge, comment: true });
                continue;
            }
        };
        out.push(Marker { index: a.index, x, y, side: small, comment: true });
    }
    out.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
    out
}
