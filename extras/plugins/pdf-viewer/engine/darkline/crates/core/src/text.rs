//! The text layer of a page: characters with quads in reading order, grouped into words and
//! lines, with hit-testing. Built from the engine's positioned glyphs, or from OCR words.

use crate::backend::RawGlyph;
use crate::geom::{Point, Quad, Rect, Size};
use std::ops::Range;
use unicode_normalization::UnicodeNormalization;

/// Where a page's text came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum TextSource {
    /// The PDF's own text.
    Pdf,
    /// Recognised from the page image.
    Ocr,
    /// PDF text plus OCR words for image regions without text.
    Mixed,
}

/// One character. Synthetic spaces between words have `synthetic` set and a quad spanning
/// the gap, so a selection highlight covers them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextChar {
    pub c: char,
    pub quad: Quad,
    pub size: f32,
    pub synthetic: bool,
    /// The character's style, 1-based in `TextPage::styles`; 0 when unknown (text read without
    /// styles, OCR, synthetic spaces). Fits in the padding, so a character is no larger.
    pub style: u16,
}

/// How some of a page's characters are set, when the page was read with styles
/// ([`TextPage::from_content`] of [`crate::Backend::content_styled`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CharStyle {
    /// `RawGlyph::font`.
    pub font: u32,
    /// `/BaseFont` (without a subset prefix).
    pub name: String,
    /// 100-900 when the font says, else 0.
    pub weight: u16,
    /// The font's name says bold.
    pub bold: bool,
    pub italic: bool,
    pub mono: bool,
    /// Mean ink of its letters and digits (`RawGlyph::ink`), 0 when unmeasured.
    pub ink: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextLine {
    /// Characters of the line, in logical order.
    pub chars: Range<usize>,
    pub words: Range<usize>,
    pub bbox: Rect,
    /// The line's base direction is right-to-left.
    pub rtl: bool,
    /// The line ends in a hyphen that splits a word continued on the next line (copy and
    /// search join the halves).
    pub hyphenated: bool,
    /// Recognised by OCR rather than drawn as text.
    pub ocr: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextWord {
    pub chars: Range<usize>,
    pub bbox: Rect,
}

/// A page's text in reading order. Caret positions are indices `0..=chars.len()`: position
/// `i` is before character `i`.
#[derive(Clone, Debug)]
pub struct TextPage {
    pub page: usize,
    pub size: Size,
    pub chars: Vec<TextChar>,
    pub words: Vec<TextWord>,
    pub lines: Vec<TextLine>,
    pub source: TextSource,
    /// Character styles (`TextChar::style`); empty unless read with styles.
    pub styles: Vec<CharStyle>,
}

/// Arabic script (the bidi algorithm's AL letters).
fn is_arabic(c: char) -> bool {
    matches!(c as u32, 0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF)
}

fn is_rtl(c: char) -> bool {
    !is_bidi_digit(c)
        && matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF)
}

/// Digits the bidi algorithm reads left to right inside a right-to-left line: ASCII's, and the
/// Arabic-Indic ones (AN, not right-to-left letters).
fn is_bidi_digit(c: char) -> bool {
    c.is_ascii_digit() || matches!(c as u32, 0x0660..=0x0669 | 0x06F0..=0x06F9)
}

/// Scripts written without spaces between words (Chinese, Japanese). Korean is written with
/// spaces, so Hangul is not one of them.
/// A word break is a gap this many em wider than the line's letter spacing.
pub(crate) const WORD_GAP: f32 = 0.18;

/// Which of a line's glyphs (visual order) follow the one before inside a word set wide for emphasis
/// (German's Sperrsatz, the Grundgesetz's "G r u n d g e s e t z f ü r d i e"): letters one at a
/// time, their gaps one width (within 0.03 em) between 0.1 and 0.35 em, four or more in a phrase
/// whose words have a space drawn between them, or are further apart (a gap 0.1 em wider, up to
/// 1.2 em), letters after set alike. A gap beside an ordinary word is that word's space.
fn set_wide(v: &[G]) -> Vec<bool> {
    // Empty (no allocation) unless a phrase is found; callers read a missing flag as false.
    let mut wide = Vec::new();
    let letter = |g: &G| g.c.is_alphanumeric() && !is_cjk(g.c);
    let between = |k: usize| k >= 1 && k < v.len() && letter(&v[k - 1]) && letter(&v[k]);
    let gap = |k: usize| (v[k].along - v[k - 1].end) / v[k - 1].size.max(v[k].size);
    let tight = |k: usize| between(k) && gap(k) < 0.1;
    let mut i = 1;
    while i < v.len() {
        if !(between(i) && (0.1..=0.35).contains(&gap(i))) {
            i += 1;
            continue;
        }
        let first = gap(i);
        let alike = |k: usize| between(k) && (gap(k) - first).abs() <= 0.03;
        // The phrase's letter gaps, past its word gaps.
        let (mut j, mut letters) = (i, Vec::new());
        while j < v.len() {
            if alike(j) {
                letters.push(j);
                j += 1;
            } else if between(j) && gap(j) > first + 0.1 && gap(j) < 1.2 && alike(j + 1) {
                j += 1;
            } else if v[j].c.is_whitespace() && alike(j + 2) {
                // A space drawn between the phrase's words (set as wide as its letters).
                j += 2;
            } else {
                break;
            }
        }
        if tight(i - 1) {
            letters.retain(|&k| k != i);
        }
        if tight(j) {
            letters.retain(|&k| k != j - 1);
        }
        if letters.len() >= 3 {
            if wide.is_empty() {
                wide = vec![false; v.len()];
            }
            letters.into_iter().for_each(|k| wide[k] = true);
        }
        i = j.max(i + 1);
    }
    wide
}

/// A line's letter spacing in em, from the gaps between its letters that no space separates: their
/// median when most are even with it, in a line that draws spaces (a title set wide, "DEPARTMENT"
/// tracked by 0.16 em), else none: TeX draws no spaces, and gaps alone can't tell its 0.2 em word
/// spaces from tracking; uneven gaps are a formula's spacing, and under 0.05 em a font's own fit.
pub(crate) fn tracking(spaced: bool, mut gaps: Vec<f32>) -> f32 {
    tracking_in(spaced, &mut gaps)
}

/// [`tracking`] on a buffer the caller reuses (sorted in place).
fn tracking_in(spaced: bool, gaps: &mut [f32]) -> f32 {
    if !spaced || gaps.len() < 4 {
        return 0.0;
    }
    gaps.sort_by(f32::total_cmp);
    let m = gaps[gaps.len() / 2];
    let even = gaps.iter().filter(|g| (*g - m).abs() <= 0.03).count();
    if even * 3 < gaps.len() * 2 || m < 0.05 { 0.0 } else { m.min(0.3) }
}

/// A justified line drawn without spaces (TeX's, set tight: the CV's "infrastructureoperations,and"):
/// three or more of its gaps one width, over 0.08 em but under the word gap's `threshold`, the
/// line's letters set closer than a third of that. A word break just under that width, else none.
pub(crate) fn even_word_gap(gaps: &[f32], threshold: f32) -> Option<f32> {
    // Too few to be even: no list made, nothing sorted (most lines).
    if gaps.iter().filter(|g| **g >= 0.08 && **g <= threshold).count() < 3 {
        return None;
    }
    let mut wide: Vec<f32> = gaps.iter().copied().filter(|g| *g >= 0.08 && *g <= threshold).collect();
    wide.sort_by(f32::total_cmp);
    // The most of them within 0.012 em of one another.
    let (n, low) = (0..wide.len()).map(|i| (wide[i..].iter().take_while(|g| **g - wide[i] <= 0.012).count(), wide[i])).max_by_key(|(n, _)| *n)?;
    let mut all = gaps.to_vec();
    all.sort_by(f32::total_cmp);
    (n >= 3 && all[all.len() / 2] < low / 3.0).then_some(low - 0.015)
}

/// A glyph's text that is its name, not words: a single glyph mapped to a run of capitals, digits
/// and hyphens (an icon font's `ToUnicode`: the CV's "HOUSE-CHIMNEY", "GITHUB-SQUARE", "LINKEDIN").
pub(crate) fn glyph_name(text: &str) -> bool {
    text.chars().count() >= 4 && text.chars().filter(char::is_ascii_uppercase).count() >= 3 && text.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '-')
}

pub fn is_cjk(c: char) -> bool {
    let u = c as u32;
    matches!(u, 0x2E80..=0x9FFF | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFFEF | 0x20000..=0x3FFFF)
        && !matches!(u, 0x3130..=0x318F)
}

fn is_strong_ltr(c: char) -> bool {
    c.is_alphabetic() && !is_rtl(c)
}

/// A line's characters from visual order (left to right) to logical order, and whether its base
/// direction is right to left (more right-to-left letters than left-to-right ones, or any on a page
/// mostly right to left: `page_rtl`, an English address in an Arabic paragraph). Right to left:
/// the line reversed, then its left-to-right runs (with the neutrals between their letters, and
/// a comma or stop right after a last letter, no space between: "New York," before "NY" on the
/// next line; not after a number: "אגף:00" is a label's colon) put back in reading order. Left to right: each right-to-left run (from its first right-to-left letter
/// to its last, with the neutrals between) reversed in place, the digits in it still left to right,
/// so an Arabic or Hebrew address in an English line reads as written. `reversed` gets the cells
/// (in logical order) left right to left: their brackets may be the glyphs' shapes, mirrored
/// (`mirror_brackets`). A run of a number ends where the size steps to or from a script's
/// (`size`): a footnote's raised mark is its own, not part of the number beside it (the Arabic
/// Wikipedia page's "3084.676" with "[2]" after it read "2]3084.676]"). Not a run of words: a
/// sentence in English keeps its marks ("Voodoo skies[54] and Bing Weather[55]").
fn to_logical<T>(cells: &mut [T], ch: impl Fn(&T) -> char, size: impl Fn(&T) -> f32, page_rtl: bool, reversed: &mut Vec<usize>) -> bool {
    let rtl_n = cells.iter().filter(|c| is_rtl(ch(c))).count();
    // No right-to-left letter: the line reads left to right as it is (both branches below need one).
    if rtl_n == 0 {
        return false;
    }
    let ltr_n = cells.iter().filter(|c| is_strong_ltr(ch(c))).count();
    let rtl = rtl_n > ltr_n || (page_rtl && rtl_n > 0);
    if rtl {
        cells.reverse();
        let mut kept = vec![false; cells.len()];
        let script_step = |a: &T, b: &T| size(a).min(size(b)) < 0.85 * size(a).max(size(b));
        let mut i = 0;
        while i < cells.len() {
            // Numbers with no Latin letter between them and the next right-to-left letter are European
            // numbers in a right-to-left paragraph (the bidi algorithm's W4-W5, N1-N2): one number is
            // its digits with a single separator between two of them ("9:10", "1990-2000",
            // "3084.676") and the terminators beside it ("#19", "20%"); anything else between two
            // numbers (brackets, a colon after a bracket, spaces, a spaced dash) reads right to left, so
            // each number is a run of its own ("[25]:9:10", "1990 - 2000"). Beside Latin letters a
            // number is theirs (W7), as below.
            if is_bidi_digit(ch(&cells[i])) {
                let mut end = i;
                while end < cells.len() && !is_rtl(ch(&cells[end])) {
                    end += 1;
                }
                if !(i..end).any(|k| is_strong_ltr(ch(&cells[k]))) {
                    // After Arabic letters they're Arabic numbers (W2): a terminator stays apart (W5 is
                    // European numbers'), and only a common separator joins two of them (W4): "20%" in
                    // the Arabic Wikipedia page's source is drawn "%20". The nearest letter before them,
                    // else after them on the line.
                    let letter = |k: &usize| {
                        let c = ch(&cells[*k]);
                        c.is_alphabetic() && (is_rtl(c) || is_strong_ltr(c))
                    };
                    let arabic = (0..i).rev().find(letter).or_else(|| (end..cells.len()).find(letter)).is_some_and(|k| is_arabic(ch(&cells[k])));
                    // The span's characters and sizes, and the one before it, read before any of it moves.
                    let from = i.saturating_sub(1);
                    let cs: Vec<char> = cells[from..end].iter().map(&ch).collect();
                    let raised: Vec<bool> = (from..end).map(|k| k + 1 < end && script_step(&cells[k], &cells[k + 1])).collect();
                    let at = |k: usize| cs[k - from];
                    let digit = |k: usize| is_bidi_digit(at(k));
                    let separator = |k: usize| matches!(at(k), ',' | '.' | ':' | '/') || !arabic && matches!(at(k), '+' | '-' | '\u{2212}');
                    let terminator = |k: usize| !arabic && matches!(at(k), '#' | '$' | '%' | '°' | '¢' | '£' | '¤' | '¥' | '€' | '‰' | '±');
                    // A step to or from a script's size between k and k + 1.
                    let step = |k: usize| raised[k - from];
                    let mut k = i;
                    while k < end {
                        if !digit(k) {
                            k += 1;
                            continue;
                        }
                        let (mut s, mut e) = (k, k);
                        loop {
                            if e + 1 < end && digit(e + 1) && !step(e) {
                                e += 1;
                            } else if e + 2 < end && separator(e + 1) && digit(e + 2) && !step(e) && !step(e + 1) {
                                e += 2;
                            } else {
                                break;
                            }
                        }
                        while s > from && s > 0 && !kept[s - 1] && terminator(s - 1) {
                            s -= 1;
                        }
                        while e + 1 < end && terminator(e + 1) {
                            e += 1;
                        }
                        cells[s..=e].reverse();
                        kept[s..=e].fill(true);
                        k = e + 1;
                    }
                    i = end;
                    continue;
                }
            }
            if is_strong_ltr(ch(&cells[i])) || is_bidi_digit(ch(&cells[i])) {
                let mut j = i;
                let mut last_strong = i;
                let mut words = false;
                while j < cells.len() && !is_rtl(ch(&cells[j])) && !(j > i && !words && script_step(&cells[j - 1], &cells[j])) {
                    words |= is_strong_ltr(ch(&cells[j]));
                    if is_strong_ltr(ch(&cells[j])) || is_bidi_digit(ch(&cells[j])) {
                        last_strong = j;
                    }
                    j += 1;
                }
                let first = if i > 0 && matches!(ch(&cells[i - 1]), ',' | '.') && is_strong_ltr(ch(&cells[i])) { i - 1 } else { i };
                cells[first..=last_strong].reverse();
                kept[first..=last_strong].fill(true);
                i = last_strong + 1;
            } else {
                i += 1;
            }
        }
        reversed.extend((0..cells.len()).filter(|&k| !kept[k]));
    } else if rtl_n > 0 {
        let mut i = 0;
        while i < cells.len() {
            if !is_rtl(ch(&cells[i])) {
                i += 1;
                continue;
            }
            let mut j = i;
            let mut last = i;
            while j < cells.len() && !is_strong_ltr(ch(&cells[j])) {
                if is_rtl(ch(&cells[j])) {
                    last = j;
                }
                j += 1;
            }
            cells[i..=last].reverse();
            reversed.extend(i..=last);
            // Numbers in the run (a year, a house number) still read left to right.
            let mut k = i;
            while k <= last {
                if is_bidi_digit(ch(&cells[k])) {
                    let s = k;
                    while k <= last && is_bidi_digit(ch(&cells[k])) {
                        k += 1;
                    }
                    cells[s..k].reverse();
                } else {
                    k += 1;
                }
            }
            i = last + 1;
        }
    }
    rtl
}

/// Brackets and their mirror images (Unicode's paired brackets, and the guillemets).
const BRACKETS: [(char, char); 38] = [
    ('(', ')'), ('[', ']'), ('{', '}'), ('<', '>'), ('«', '»'), ('‹', '›'), ('⁅', '⁆'), ('⁽', '⁾'), ('₍', '₎'), ('⌈', '⌉'),
    ('⌊', '⌋'), ('〈', '〉'), ('❨', '❩'), ('❪', '❫'), ('❬', '❭'), ('❮', '❯'), ('❰', '❱'), ('❲', '❳'), ('❴', '❵'), ('⟦', '⟧'),
    ('⟨', '⟩'), ('⟪', '⟫'), ('⦃', '⦄'), ('⦅', '⦆'), ('〈', '〉'), ('《', '》'), ('「', '」'), ('『', '』'), ('【', '】'), ('〔', '〕'),
    ('〖', '〗'), ('〘', '〙'), ('〚', '〛'), ('（', '）'), ('［', '］'), ('｛', '｝'), ('＜', '＞'), ('｢', '｣'),
];

/// A bracket's mirror image, and whether it opens.
fn bracket(c: char) -> Option<(char, bool)> {
    BRACKETS.iter().find_map(|&(o, e)| if c == o { Some((e, true)) } else if c == e { Some((o, false)) } else { None })
}

/// The brackets of a page's right-to-left runs (`at`, in reading order) mirrored when that pairs
/// them better: a PDF names each glyph either by what it means (udhr_ar: the "(" right of "Elyx"
/// opens it) or by its shape (Wikipedia's Cairo: "القاهرة )مصر(" as drawn, reversed), and one
/// maker names them all one way. Unpaired: a closing one with no match open before it, and
/// those left open.
fn mirror_brackets(chars: &mut [TextChar], at: &[usize]) {
    let seq: Vec<char> = at.iter().map(|&i| chars[i].c).filter(|&c| bracket(c).is_some()).collect();
    if seq.is_empty() {
        return;
    }
    let unpaired = |flip: bool| {
        let (mut open, mut bad) = (Vec::new(), 0);
        for &c in &seq {
            let Some((m, opens)) = bracket(c) else { continue };
            let (c, m, opens) = if flip { (m, c, !opens) } else { (c, m, opens) };
            if opens {
                open.push(m);
            } else if open.last() == Some(&c) {
                open.pop();
            } else {
                bad += 1;
            }
        }
        bad + open.len()
    };
    if unpaired(true) < unpaired(false) {
        for &i in at {
            if let Some((m, _)) = bracket(chars[i].c) {
                chars[i].c = m;
            }
        }
    }
}

/// Split a quad along its text direction into `n` equal parts.
fn split_quad(q: &Quad, n: usize) -> Vec<Quad> {
    if n <= 1 {
        return vec![*q];
    }
    let [tl, tr, br, bl] = q.points;
    let lerp = |a: Point, b: Point, t: f32| Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
    (0..n)
        .map(|i| {
            let (t0, t1) = (i as f32 / n as f32, (i + 1) as f32 / n as f32);
            Quad { points: [lerp(tl, tr, t0), lerp(tl, tr, t1), lerp(bl, br, t1), lerp(bl, br, t0)] }
        })
        .collect()
}

/// CJK Radicals Supplement characters some fonts map ideographs to, and the ideograph each
/// stands for (Unicode's EquivalentUnifiedIdeograph.txt, 18.0); NFKC leaves them alone.
const CJK_RADICALS: [(u32, u32); 114] = [
    (0x2E81, 0x5382), (0x2E82, 0x4E5B), (0x2E83, 0x4E5A), (0x2E84, 0x4E59), (0x2E85, 0x4EBB), (0x2E86, 0x5182), (0x2E87, 0x20628), (0x2E88, 0x5200),
    (0x2E89, 0x5202), (0x2E8A, 0x535C), (0x2E8B, 0x353E), (0x2E8C, 0x5C0F), (0x2E8D, 0x5C0F), (0x2E8E, 0x5140), (0x2E8F, 0x5C23), (0x2E90, 0x5C22),
    (0x2E91, 0x21BC2), (0x2E92, 0x5DF3), (0x2E93, 0x5E7A), (0x2E94, 0x5F51), (0x2E95, 0x2B739), (0x2E96, 0x5FC4), (0x2E97, 0x5FC3), (0x2E98, 0x624C),
    (0x2E99, 0x6535), (0x2E9B, 0x65E1), (0x2E9C, 0x65E5), (0x2E9D, 0x6708), (0x2E9E, 0x6B7A), (0x2E9F, 0x6BCD), (0x2EA0, 0x6C11), (0x2EA1, 0x6C35),
    (0x2EA2, 0x6C3A), (0x2EA3, 0x706C), (0x2EA4, 0x722B), (0x2EA5, 0x722B), (0x2EA6, 0x4E2C), (0x2EA7, 0x725B), (0x2EA8, 0x72AD), (0x2EA9, 0x738B),
    (0x2EAA, 0x24D14), (0x2EAB, 0x76EE), (0x2EAC, 0x793A), (0x2EAD, 0x793B), (0x2EAE, 0x25AD7), (0x2EAF, 0x7CF9), (0x2EB0, 0x7E9F), (0x2EB1, 0x7F53),
    (0x2EB2, 0x7F52), (0x2EB3, 0x34C1), (0x2EB4, 0x5197), (0x2EB5, 0x2626B), (0x2EB6, 0x7F8A), (0x2EB7, 0x2634C), (0x2EB8, 0x2634B), (0x2EB9, 0x8002),
    (0x2EBA, 0x8080), (0x2EBB, 0x807F), (0x2EBC, 0x8089), (0x2EBD, 0x26951), (0x2EBE, 0x8279), (0x2EBF, 0x8279), (0x2EC0, 0x8279), (0x2EC1, 0x864E),
    (0x2EC2, 0x8864), (0x2EC3, 0x8980), (0x2EC4, 0x897F), (0x2EC5, 0x89C1), (0x2EC6, 0x89D2), (0x2EC7, 0x278B2), (0x2EC8, 0x8BA0), (0x2EC9, 0x8D1D),
    (0x2ECA, 0x27FB7), (0x2ECB, 0x8F66), (0x2ECC, 0x8FB6), (0x2ECD, 0x8FB6), (0x2ECE, 0x8FB6), (0x2ECF, 0x9091), (0x2ED0, 0x9485), (0x2ED1, 0x9577),
    (0x2ED2, 0x9578), (0x2ED3, 0x957F), (0x2ED4, 0x95E8), (0x2ED5, 0x28E0F), (0x2ED6, 0x961D), (0x2ED7, 0x96E8), (0x2ED8, 0x9752), (0x2ED9, 0x97E6),
    (0x2EDA, 0x9875), (0x2EDB, 0x98CE), (0x2EDC, 0x98DE), (0x2EDD, 0x98DF), (0x2EDE, 0x2967F), (0x2EDF, 0x98E0), (0x2EE0, 0x9963), (0x2EE1, 0x29810),
    (0x2EE2, 0x9A6C), (0x2EE3, 0x9AA8), (0x2EE4, 0x9B3C), (0x2EE5, 0x9C7C), (0x2EE6, 0x9E1F), (0x2EE7, 0x5364), (0x2EE8, 0x9EA6), (0x2EE9, 0x9EC4),
    (0x2EEA, 0x9EFE), (0x2EEB, 0x6589), (0x2EEC, 0x9F50), (0x2EED, 0x6B6F), (0x2EEE, 0x9F7F), (0x2EEF, 0x7ADC), (0x2EF0, 0x9F99), (0x2EF1, 0x9F9C),
    (0x2EF2, 0x4E80), (0x2EF3, 0x9F9F),
];

/// The ideograph a CJK radical stands for.
fn radical(c: char) -> Option<char> {
    let u = c as u32;
    CJK_RADICALS.binary_search_by_key(&u, |p| p.0).ok().and_then(|i| char::from_u32(CJK_RADICALS[i].1))
}

/// Full-width punctuation (`，`, `：`, `（`) is CJK typography, kept as it is; full-width
/// letters and digits become ASCII for search.
fn fullwidth_punctuation(u: u32) -> bool {
    matches!(u, 0xFF01..=0xFF0F | 0xFF1A..=0xFF20 | 0xFF3B..=0xFF40 | 0xFF5B..=0xFF65)
}

/// Expand compatibility forms (ligatures, Arabic presentation forms, full-width letters, the
/// radicals some CJK fonts map their ideographs to) so copy and search see plain letters.
fn normalize(text: &str) -> Vec<char> {
    let mut out = Vec::with_capacity(text.len());
    for c in text.chars() {
        let u = c as u32;
        if (0x2E80..=0x2EFF).contains(&u)
            && let Some(r) = radical(c)
        {
            out.push(r);
        } else if matches!(u, 0xFB00..=0xFB4F | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF | 0xFF00..=0xFFEF | 0x2F00..=0x2FDF) && !fullwidth_punctuation(u) {
            out.extend(c.to_string().nfkc());
        } else if c == '\u{00A0}' {
            out.push(' ');
        } else if !c.is_control() && c != '\u{FEFF}' && c != '\u{200B}' {
            out.push(c);
        }
    }
    out
}

/// A glyph after normalisation, before layout.
#[derive(Clone, Copy)]
struct G {
    c: char,
    quad: Quad,
    size: f32,
    /// Origin along the text direction and across it (baseline), in the line's frame.
    along: f32,
    across: f32,
    end: f32,
    style: u16,
    /// Drawn invisibly (an OCR layer's text).
    hidden: bool,
    /// Where it goes in its line: `along`, but a big operator's limits keep the order they're
    /// drawn in right after it (stacked, they'd interleave), and the lower one starts a word.
    key: f32,
    under: bool,
}

/// A list's marker drawn as a piece of its own: a number of up to three digits with its full stop or
/// bracket ("2.", ".2", "(3)"), or a bullet.
fn marker(r: &[G]) -> bool {
    let t: String = r.iter().map(|g| g.c).filter(|c| !c.is_whitespace()).collect();
    let digits = t.chars().filter(char::is_ascii_digit).count();
    matches!(t.as_str(), "•" | "◦" | "▪" | "–") || (1..=3).contains(&digits) && t.chars().any(|c| matches!(c, '.' | ')' | '(')) && t.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | ')' | '('))
}

/// An n-ary operator (∑, ∏, ∐, the integrals, ⋀ ⋁ ⋂ ⋃, ⨀ to ⨌): set large, off the line's baseline.
fn big_op(c: char) -> bool {
    matches!(c as u32, 0x220F..=0x2211 | 0x222B..=0x2233 | 0x22C0..=0x22C3 | 0x2A00..=0x2A0C)
}

/// Pieces of one line drawn apart, each a run of its own: justified text drawn a run at a time, its
/// lines' pieces interleaved (the census report's footnotes read "per c ent", "Na tiv e", in any
/// direction). Runs in one direction, size and baseline, end to end with at most 0.8 em between them
/// (a word space; a gutter between columns is wider), are one, where the first of them was, when
/// one of them splits a word, or, in a right-to-left line, two touch with no space between (its
/// numbers and brackets drawn in visual pieces). Pieces split only at spaces stay apart (an
/// invoice's labels and values drawn a word at a time: the export reads those as pairs), and so do
/// a table's cells, which don't touch.
fn join_pieces(runs: Vec<Vec<G>>) -> Vec<Vec<G>> {
    struct Piece {
        dir: Point,
        size: f32,
        across: f32,
        lo: f32,
        hi: f32,
        hidden: bool,
    }
    let pieces: Vec<Option<Piece>> = runs
        .iter()
        .map(|r| {
            let (size, lo, hi) = span_of(r);
            // Its baseline: a glyph in its own size, not a script's.
            let base = r.iter().find(|g| g.size >= 0.85 * size)?;
            Some(Piece { dir: base.quad.direction(), size, across: base.across, lo, hi, hidden: base.hidden })
        })
        .collect();
    let mut order: Vec<usize> = (0..runs.len()).filter(|&i| pieces[i].is_some()).collect();
    let across = |i: usize| pieces[i].as_ref().map_or(0.0, |p| p.across);
    order.sort_by(|&a, &b| across(a).total_cmp(&across(b)).then(a.cmp(&b)));
    let mut parent: Vec<usize> = (0..runs.len()).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    // Pairs that could join, and whether they split a word: letters on both sides, no word gap.
    let mut joins: Vec<(usize, usize, bool)> = Vec::new();
    // A piece's glyph at its end (or start), and whether a space is there after (before) it.
    let edge = |r: &[G], last: bool| -> Option<(G, bool)> {
        let ink = |g: &&G| !g.c.is_whitespace();
        let (g, outer) = if last {
            (r.iter().filter(ink).max_by(|a, b| a.end.total_cmp(&b.end))?, r.iter().max_by(|a, b| a.end.total_cmp(&b.end))?)
        } else {
            (r.iter().filter(ink).min_by(|a, b| a.along.total_cmp(&b.along))?, r.iter().min_by(|a, b| a.along.total_cmp(&b.along))?)
        };
        Some((*g, outer.c.is_whitespace()))
    };
    for (k, &i) in order.iter().enumerate() {
        let Some(a) = &pieces[i] else { continue };
        for &j in &order[k + 1..] {
            let Some(b) = &pieces[j] else { continue };
            // Sorted by baseline: past 0.2 em of the larger size (at most 1.3 times a's), none further.
            if b.across - a.across > 0.26 * a.size {
                break;
            }
            let s = a.size.max(b.size);
            let gap = (b.lo - a.hi).max(a.lo - b.hi);
            if a.dir.x * b.dir.x + a.dir.y * b.dir.y > 0.95
                && a.hidden == b.hidden
                && s <= 1.3 * a.size.min(b.size)
                && (b.across - a.across).abs() <= 0.2 * s
                && gap <= 0.8 * s
                && gap >= -0.15 * s
            {
                let (l, r) = if b.lo >= a.hi - 0.15 * s { (i, j) } else { (j, i) };
                // Or, in a right-to-left line drawn in visual pieces, two that touch with no space between
                // (issue11656's "סעיף 15(ב)(4)": its number and brackets drawn after the words to their
                // right, each piece ending where the one before began).
                let rtl = |k: usize| runs[k].iter().any(|g| is_rtl(g.c));
                let word = match (edge(&runs[l], true), edge(&runs[r], false)) {
                    (Some((p, sp)), Some((q, sq))) => {
                        !sp && !sq && (p.c.is_alphanumeric() && q.c.is_alphanumeric() && q.along - p.end < WORD_GAP * s || (q.along - p.end).abs() < 0.1 * s && (rtl(l) || rtl(r)))
                    }
                    _ => false,
                // Or a list's marker at a right-to-left line's start, a word space to the right of its
                // words, drawn before them (the Arabic Wikipedia page's references: ".2" a line of its own).
                } || rtl(l) && marker(&runs[r]);
                joins.push((i, j, word));
            }
        }
    }
    // A line's pieces, joined when one of them splits a word.
    let mut tried: Vec<usize> = (0..runs.len()).collect();
    for &(i, j, _) in &joins {
        let (ra, rb) = (root(&mut tried, i), root(&mut tried, j));
        tried[ra.max(rb)] = ra.min(rb);
    }
    let mut split = vec![false; runs.len()];
    for &(i, _, word) in &joins {
        if word {
            split[root(&mut tried, i)] = true;
        }
    }
    let mut any = false;
    for &(i, j, _) in &joins {
        if split[root(&mut tried, i)] {
            let (ra, rb) = (root(&mut parent, i), root(&mut parent, j));
            parent[ra.max(rb)] = ra.min(rb);
            any = true;
        }
    }
    // Nothing joined: every run its own line, as drawn (and nothing for the ordering below).
    if !any {
        return runs.into_iter().filter(|r| !r.is_empty()).collect();
    }
    let n = runs.len();
    let mut groups: Vec<Vec<G>> = vec![Vec::new(); n];
    let mut members = vec![0usize; n];
    for (i, run) in runs.into_iter().enumerate() {
        let r = root(&mut parent, i);
        // A group's first run is its root's own (the lowest index): moved, the rest appended.
        if groups[r].is_empty() {
            groups[r] = run;
        } else {
            groups[r].extend(run);
        }
        members[r] += 1;
    }
    // Each group at its root, the least of its runs: where its first piece was drawn.
    let (mut out, joined): (Vec<Vec<G>>, Vec<bool>) = groups.into_iter().zip(members).filter(|(g, _)| !g.is_empty()).map(|(g, m)| (g, m > 1)).unzip();
    let info = pieces_of(&out, &joined);
    in_reading_order(&mut out, &joined, &info);
    out
}

/// A run's largest size and its extent along the line (lo, hi).
fn span_of(r: &[G]) -> (f32, f32, f32) {
    let (mut size, mut lo, mut hi) = (0.0f32, f32::MAX, f32::MIN);
    for g in r {
        size = size.max(g.size);
        lo = lo.min(g.along.min(g.end));
        hi = hi.max(g.along.max(g.end));
    }
    (size, lo, hi)
}

/// A run's direction, size, baseline, and start and end along it.
type Extent = (Point, f32, f32, f32, f32);

/// The [`Extent`] of each joined run (the ordering looks at no other: none).
fn pieces_of(runs: &[Vec<G>], joined: &[bool]) -> Vec<Option<Extent>> {
    runs.iter()
        .zip(joined)
        .map(|(r, &j)| {
            if !j {
                return None;
            }
            let (size, lo, hi) = span_of(r);
            let base = r.iter().find(|g| g.size >= 0.85 * size)?;
            Some((base.quad.direction(), size, base.across, lo, hi))
        })
        .collect()
}

/// Lines joined from pieces, in reading order: drawn interleaved, the second of two could come
/// first (copying them read so). Joined lines one under another (one direction, overlapping along
/// it, baselines within 2.5 em) are a block, sorted by baseline into the places its lines had. Lines
/// drawn whole keep theirs, and two blocks (columns) keep apart.
fn in_reading_order(runs: &mut [Vec<G>], joined: &[bool], info: &[Option<Extent>]) {
    let mut idx: Vec<usize> = (0..runs.len()).filter(|&i| joined[i] && info[i].is_some()).collect();
    if idx.len() < 2 {
        return;
    }
    let get = |i: usize| info[i].unwrap();
    idx.sort_by(|&a, &b| get(a).2.total_cmp(&get(b).2).then(a.cmp(&b)));
    // Sorted by baseline: past 2.5 em of the largest of them, none further.
    let reach = 2.5 * idx.iter().map(|&i| get(i).1).fold(0.0, f32::max);
    let mut block: Vec<usize> = (0..runs.len()).collect();
    fn root(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    for (k, &i) in idx.iter().enumerate() {
        let (da, sa, aa, la, ha) = get(i);
        for &j in &idx[k + 1..] {
            let (db, sb, ab, lb, hb) = get(j);
            if ab - aa > reach {
                break;
            }
            if ab - aa <= 2.5 * sa.max(sb) && da.x * db.x + da.y * db.y > 0.95 && ha.min(hb) > la.max(lb) {
                let (ra, rb) = (root(&mut block, i), root(&mut block, j));
                block[ra.max(rb)] = ra.min(rb);
            }
        }
    }
    let mut blocks: std::collections::BTreeMap<usize, Vec<usize>> = std::collections::BTreeMap::new();
    for &i in &idx {
        blocks.entry(root(&mut block, i)).or_default().push(i);
    }
    for (_, members) in blocks {
        if members.len() < 2 {
            continue;
        }
        let mut slots = members.clone();
        slots.sort_unstable();
        let mut by_line = members;
        by_line.sort_by(|&a, &b| get(a).2.total_cmp(&get(b).2).then(get(a).3.total_cmp(&get(b).3)));
        let lines: Vec<Vec<G>> = by_line.iter().map(|&i| std::mem::take(&mut runs[i])).collect();
        for (slot, line) in slots.into_iter().zip(lines) {
            runs[slot] = line;
        }
    }
}

/// Whether [`fake_bold_copies`] can find copies in `run`: it needs two pairs of twins beside each
/// other at one small offset, a quarter of the line's glyphs; these are fewer than its candidate
/// pairs, counted here as it counts them without building its list.
fn may_be_fake_bold(run: &[G]) -> bool {
    let n = run
        .windows(2)
        .filter(|w| {
            let (a, b) = (&w[0], &w[1]);
            a.c == b.c && (a.size - b.size).abs() < 0.01 * a.size && ((b.along - a.along) / a.size).abs() < 0.1 && ((b.across - a.across) / a.size).abs() < 0.1
        })
        .count();
    n >= 2 && 4 * n >= run.len()
}

/// Which of a line's glyphs (in drawing order: text, place along and across the line, size) are
/// fake bold's copies, drawn a letter at a time: each glyph again right after itself (a ligature's
/// letters after all of them), at the same size, a hair off and by the same amount all along the
/// line (Full Circle's titles, 0.05 em left and up: "UUBBUUNNTTUU"). Real double letters are a
/// letter's width apart; a rule's last dash over the one before, or a map's dots, share no offset
/// over most of their line.
pub(crate) fn fake_bold_copies<T: PartialEq>(line: &[(T, f32, f32, f32)]) -> Vec<bool> {
    let mut copy = vec![false; line.len()];
    let twin = |a: &(T, f32, f32, f32), b: &(T, f32, f32, f32)| a.0 == b.0 && (a.3 - b.3).abs() < 0.01 * a.3;
    let offset = |a: &(T, f32, f32, f32), b: &(T, f32, f32, f32)| ((b.1 - a.1) / a.3, (b.2 - a.2) / a.3);
    let pairs: Vec<(f32, f32)> = line.windows(2).filter(|w| twin(&w[0], &w[1])).map(|w| offset(&w[0], &w[1])).filter(|o| o.0.abs() < 0.1 && o.1.abs() < 0.1).collect();
    let Some(&first) = pairs.first() else { return copy };
    let same = |o: (f32, f32)| (o.0 - first.0).abs() < 0.01 && (o.1 - first.1).abs() < 0.01;
    let n = pairs.iter().filter(|&&o| same(o)).count();
    if n < 2 || 4 * n < line.len() {
        return copy;
    }
    for j in 1..line.len() {
        copy[j] = (j.saturating_sub(3)..j).any(|i| !copy[i] && twin(&line[i], &line[j]) && same(offset(&line[i], &line[j])));
    }
    copy
}

fn project(q: &Quad, dir: Point) -> (f32, f32, f32) {
    let o = q.points[3]; // bottom-left: origin at the descent
    let e = q.points[2];
    let along = o.x * dir.x + o.y * dir.y;
    let end = e.x * dir.x + e.y * dir.y;
    let across = -o.x * dir.y + o.y * dir.x;
    (along, across, end)
}

impl TextPage {
    pub fn empty(page: usize, size: Size) -> Self {
        Self { page, size, chars: Vec::new(), words: Vec::new(), lines: Vec::new(), source: TextSource::Pdf, styles: Vec::new() }
    }

    /// Lay out glyphs (in content-stream order) into lines and words in reading order.
    pub fn from_glyphs(page: usize, size: Size, glyphs: &[RawGlyph]) -> Self {
        Self::build(page, size, glyphs, &[])
    }

    /// [`TextPage::from_glyphs`] of a page read with styles, with each character's style
    /// (`TextChar::style`, `TextPage::styles`) from its glyph's font.
    pub fn from_content(page: usize, size: Size, content: &crate::backend::PageContent) -> Self {
        Self::build(page, size, &content.glyphs, &content.fonts)
    }

    fn build(page: usize, size: Size, glyphs: &[RawGlyph], fonts: &[crate::backend::FontInfo]) -> Self {
        // Styles, one per font the glyphs are set in (none when read without styles).
        let mut styles: Vec<CharStyle> = Vec::new();
        let mut inks: Vec<(f32, u32)> = Vec::new();
        let mut style_of = |g: &RawGlyph| -> u16 {
            if g.font == 0 {
                return 0;
            }
            let i = match styles.iter().position(|s| s.font == g.font) {
                Some(i) => i,
                None => {
                    let f = fonts.iter().find(|f| f.key == g.font);
                    styles.push(CharStyle { font: g.font, name: f.map(|f| f.name.clone()).unwrap_or_default(), weight: g.weight, bold: f.is_some_and(|f| f.bold), italic: f.is_some_and(|f| f.italic), mono: f.is_some_and(|f| f.mono), ink: 0.0 });
                    inks.push((0.0, 0));
                    styles.len() - 1
                }
            };
            if g.ink > 0.0 {
                inks[i].0 += g.ink;
                inks[i].1 += 1;
            }
            (i + 1).min(u16::MAX as usize) as u16
        };
        // 1. Normalise and split multi-character glyphs; keep whitespace as break hints.
        let mut runs: Vec<Vec<G>> = Vec::new();
        let mut cur: Vec<G> = Vec::new();
        let mut cur_dir = Point::new(1.0, 0.0);
        let mut last: Option<G> = None;
        // The run's last glyph in its own size, not a sub- or superscript's.
        let mut base: Option<G> = None;
        // A sub- or superscript, by its size against the line's (TeX's are 0.5 to 0.7 of it).
        let script = |size: f32, b: &G| size >= 0.45 * b.size && size < 0.85 * b.size;
        // After a big operator, its limits: where they go (right after it, in drawn order), how
        // many so far, and where the operator ends (a limit starts as far back as that).
        let mut limits: Option<(f32, usize, f32)> = None;
        for g in glyphs {
            if glyph_name(&g.text) {
                continue;
            }
            // One character normalize would leave as it is (below every range it maps, not a
            // no-break or zero-width space, not a control): no vectors for it and its quad.
            let mut it = g.text.chars();
            let one = match (it.next(), it.next()) {
                (Some(c), None) if (c as u32) < 0x2E80 && c != '\u{00A0}' && c != '\u{200B}' && !c.is_control() => Some(c),
                _ => None,
            };
            let chars = if one.is_some() { Vec::new() } else { normalize(&g.text) };
            if one.is_none() && chars.is_empty() {
                continue;
            }
            let dir = g.quad.direction();
            // The first glyph sets the direction: on a rotated page text runs down or up the
            // page, and starting from left-to-right split its first glyph off.
            if last.is_none() {
                cur_dir = dir;
            }
            let mut parts = if one.is_some() { Vec::new() } else { split_quad(&g.quad, chars.len()) };
            // A right-to-left ligature's characters run from its right edge.
            if chars.len() > 1 && is_rtl(chars[0]) {
                parts.reverse();
            }
            let style = style_of(g);
            for (c, q) in one.map(|c| (c, g.quad)).into_iter().chain(chars.into_iter().zip(parts)) {
                let (along, across, end) = project(&q, cur_dir);
                let size = g.size.max(0.1);
                let ng = G { c, quad: q, size, along, across, end, style, hidden: g.invisible, key: along, under: false };
                let breaks = match last {
                    None => false,
                    Some(p) => {
                        let same_dir = (dir.x * cur_dir.x + dir.y * cur_dir.y) > 0.95;
                        let tol = 0.45 * p.size.max(size);
                        let gap = along - p.end;
                        let backwards_ok = is_rtl(c) || is_rtl(p.c) || c.is_whitespace() || p.c.is_whitespace();
                        // A script, and the glyph after one, from the line's own baseline: W with Q
                        // over i sets Q 0.45 em up and i 0.28 em down, each its own line otherwise.
                        // Only right after the glyph before (i starts under Q): not the next line
                        // of smaller type under a heading.
                        let b = base.unwrap_or(p);
                        let near = gap <= b.size && (gap >= -(p.end - p.along).abs() - 0.3 * b.size || limits.is_some_and(|l| along >= l.2 - 0.3 * b.size));
                        // A big operator (∑, ∫) TeX hangs from a baseline near its top, up to an em
                        // above the line's (the extension font's); after it, its limits and the line
                        // go on from the line's baseline.
                        let off = if near && big_op(c) && base.is_some() {
                            (across - b.across).abs() > 1.2 * b.size
                        } else if near && script(size, &b) {
                            // A limit set over or under a large operator (display style): near the
                            // operator's own baseline too.
                            (across - b.across).abs() > 0.6 * b.size && !(big_op(p.c) && (across - p.across).abs() <= 0.6 * b.size)
                        } else if near && (script(p.size, &b) || big_op(p.c)) && base.is_some() {
                            (across - b.across).abs() > 0.45 * b.size.max(size)
                        } else {
                            (across - p.across).abs() > tol
                        };
                        !same_dir
                            || off
                            || gap > 4.0 * p.size.max(size)
                            || (gap < -1.5 * p.size.max(size) - (p.end - p.along).abs() && !backwards_ok)
                    }
                };
                if breaks {
                    runs.push(std::mem::take(&mut cur));
                    cur_dir = dir;
                    base = None;
                    limits = None;
                }
                let (along, across, end) = project(&q, cur_dir);
                let mut ng = G { along, across, end, key: along, ..ng };
                let in_line = base.is_some_and(|b| script(ng.size, &b));
                if big_op(ng.c) && base.is_some() {
                    limits = Some((along, 0, end));
                } else if let Some((at, n, op_end)) = limits.filter(|_| in_line) {
                    // A limit: right after the operator, as drawn; stepping back under the one
                    // before, the other limit.
                    ng.key = at + (n + 1) as f32 * 1e-3 * ng.size;
                    ng.under = last.is_some_and(|p| along < p.along - 0.3 * ng.size);
                    limits = Some((at, n + 1, op_end));
                } else {
                    limits = None;
                }
                if !in_line && !(big_op(ng.c) && base.is_some()) {
                    base = Some(ng);
                }
                cur.push(ng);
                last = Some(ng);
            }
        }
        if !cur.is_empty() {
            runs.push(cur);
        }

        let runs = join_pieces(runs);

        // 2. Each run is a line: order visually, then logically, and find words. A run that
        // repeats the one before it at almost the same place is simulated bold; drop it.
        let mut tp = TextPage::empty(page, size);
        let mut reversed = Vec::new();
        // Buffers the lines' gaps are measured in, reused line to line.
        let (mut gaps, mut all) = (Vec::new(), Vec::new());
        // The page mostly right to left: its lines with any right-to-left letters read so.
        let rtl_n = runs.iter().flatten().filter(|g| is_rtl(g.c)).count();
        let page_rtl = rtl_n > 0 && rtl_n > runs.iter().flatten().filter(|g| is_strong_ltr(g.c)).count();
        // A run that repeats the last one kept, as drawn.
        let mut repeat = vec![false; runs.len()];
        let mut kept: Option<usize> = None;
        for i in 0..runs.len() {
            if let Some(k) = kept
                && runs[k].len() == runs[i].len()
                && runs[k].iter().zip(&runs[i]).all(|(a, b)| a.c == b.c && (a.along - b.along).abs() < 0.15 * a.size && (a.across - b.across).abs() < 0.15 * a.size)
            {
                repeat[i] = true;
                continue;
            }
            kept = Some(i);
        }
        for (mut run, repeat) in runs.into_iter().zip(repeat) {
            if repeat {
                continue;
            }
            if may_be_fake_bold(&run) {
                let mut copies = fake_bold_copies(&run.iter().map(|g| (g.c, g.along, g.across, g.size)).collect::<Vec<_>>()).into_iter();
                run.retain(|_| !copies.next().unwrap_or(false));
            }
            // An OCR layer's line (all drawn invisibly, left to right) is in reading order as drawn:
            // kept so, a word whose box took in its neighbour's ("things" from where "more" starts)
            // can't interleave their letters ("tmohreings"); sorted by place, everything else.
            let ocr = run.iter().all(|g| g.hidden) && !run.iter().any(|g| is_rtl(g.c));
            if !ocr {
                run.sort_by(|a, b| a.key.total_cmp(&b.key));
            }
            // Drop exact duplicates (fake bold drawn twice).
            run.dedup_by(|b, a| a.c == b.c && (a.along - b.along).abs() < 0.05 * a.size && (a.across - b.across).abs() < 0.05 * a.size);
            tp.push_line(run, ocr, page_rtl, &mut reversed, &mut gaps, &mut all);
        }
        mirror_brackets(&mut tp.chars, &reversed);
        for (s, (sum, n)) in styles.iter_mut().zip(inks) {
            s.ink = if n > 0 { sum / n as f32 } else { 0.0 };
        }
        tp.styles = styles;
        tp
    }

    /// `drawn`: in drawn order (an OCR layer's), a step back is the next word; `page_rtl`: the
    /// page is mostly right to left; `reversed` gets the characters left right to left.
    /// `gaps` and `all`: buffers to measure in (reused line to line).
    fn push_line(&mut self, visual: Vec<G>, drawn: bool, page_rtl: bool, reversed: &mut Vec<usize>, gaps: &mut Vec<f32>, all: &mut Vec<f32>) {
        // The gaps between letters (or digits) no space separates, and whether the line draws spaces.
        gaps.clear();
        let (mut spaced, mut apart, mut last) = (false, false, None::<&G>);
        for g in &visual {
            if g.c.is_whitespace() {
                apart = last.is_some();
                continue;
            }
            if let Some(p) = last {
                if apart {
                    spaced = true;
                } else if p.c.is_alphanumeric() && g.c.is_alphanumeric() && !is_cjk(p.c) && !is_cjk(g.c) {
                    gaps.push((g.along - p.end) / p.size.max(g.size));
                }
            }
            (last, apart) = (Some(g), false);
        }
        let track = tracking_in(spaced, gaps);
        // A line without spaces, justified tight: its word gaps one width, under the usual one.
        let even = if spaced || drawn {
            None
        } else {
            all.clear();
            all.extend(visual.windows(2).filter(|w| !w[0].c.is_whitespace() && !w[1].c.is_whitespace() && !is_cjk(w[0].c) && !is_cjk(w[1].c)).map(|w| (w[1].along - w[0].end) / w[0].size.max(w[1].size)));
            even_word_gap(all, WORD_GAP + track)
        };
        let wide = if drawn { Vec::new() } else { set_wide(&visual) };
        // Insert word gaps as spaces (visual order), drop original whitespace (re-added).
        let mut cells: Vec<(char, Quad, f32, bool, u16)> = Vec::with_capacity(visual.len() + 8);
        let mut prev: Option<G> = None;
        let mut pending_space = false;
        for (i, g) in visual.into_iter().enumerate() {
            if g.c.is_whitespace() {
                pending_space = prev.is_some();
                continue;
            }
            if let Some(p) = prev {
                let gap = g.along - p.end;
                // A word break: a gap over 0.18 em more than the line's letter spacing, or 0.8 em
                // between CJK characters (set without spaces). Hangul isn't CJK here: Korean spaces
                // its words (treated as CJK, it lost its spaces and scored 0.764 against the
                // generated ground truth).
                let threshold = if is_cjk(p.c) || is_cjk(g.c) { 0.8 } else { even.unwrap_or(WORD_GAP + track) };
                // In an OCR layer's drawn order, a step back is the next word.
                let next_word = drawn && gap < -0.3 * p.size.max(g.size);
                if pending_space || (wide.get(i) != Some(&true) && gap > threshold * p.size.max(g.size)) || next_word || g.under {
                    let [_, ptr, pbr, _] = p.quad.points;
                    let [gtl, _, _, gbl] = g.quad.points;
                    cells.push((' ', Quad { points: [ptr, gtl, gbl, pbr] }, p.size, true, 0));
                }
            }
            cells.push((g.c, g.quad, g.size, false, g.style));
            prev = Some(g);
            pending_space = false;
        }
        if cells.is_empty() {
            return;
        }
        let mut back = Vec::new();
        let rtl = to_logical(&mut cells, |c| c.0, |c| c.2, page_rtl, &mut back);
        let start = self.chars.len();
        reversed.extend(back.into_iter().map(|k| start + k));
        let wstart = self.words.len();
        let mut bbox = Rect::EMPTY;
        let mut word: Option<(usize, Rect)> = None;
        for (c, q, size, synthetic, style) in cells {
            let idx = self.chars.len();
            let qb = q.bbox();
            if synthetic {
                if let Some((ws, wb)) = word.take() {
                    self.words.push(TextWord { chars: ws..idx, bbox: wb });
                }
            } else {
                bbox = bbox.union(&qb);
                word = Some(match word {
                    Some((ws, wb)) => (ws, wb.union(&qb)),
                    None => (idx, qb),
                });
            }
            self.chars.push(TextChar { c, quad: q, size, synthetic, style });
        }
        if let Some((ws, wb)) = word.take() {
            self.words.push(TextWord { chars: ws..self.chars.len(), bbox: wb });
        }
        self.lines.push(TextLine { chars: start..self.chars.len(), words: wstart..self.words.len(), bbox, rtl, hyphenated: false, ocr: false });
    }

    /// The text of `range` (caret positions), lines joined by `\n`; a word hyphenated across
    /// two lines is joined back without its hyphen.
    pub fn text_range(&self, range: Range<usize>) -> String {
        let mut s = String::new();
        let (a, b) = (range.start.min(self.chars.len()), range.end.min(self.chars.len()));
        let mut join = false;
        for line in &self.lines {
            let (la, lb) = (line.chars.start.max(a), line.chars.end.min(b));
            if la >= lb {
                continue;
            }
            if join {
                if s.ends_with('-') {
                    s.pop();
                }
            } else if !s.is_empty() {
                s.push('\n');
            }
            s.extend(self.chars[la..lb].iter().map(|c| c.c));
            join = line.hyphenated && lb == line.chars.end;
        }
        s
    }

    /// All text of the page, lines joined by `\n`.
    pub fn text(&self) -> String {
        self.text_range(0..self.chars.len())
    }

    pub fn line_of(&self, index: usize) -> Option<usize> {
        let i = index.min(self.chars.len().saturating_sub(1));
        self.lines.iter().position(|l| l.chars.contains(&i))
    }

    pub fn word_of(&self, index: usize) -> Option<&TextWord> {
        self.words.iter().find(|w| w.chars.contains(&index))
    }

    /// The character whose box contains `p`.
    pub fn char_at(&self, p: Point) -> Option<usize> {
        self.chars.iter().position(|c| !c.synthetic && c.quad.bbox().contains(p))
    }

    /// The line nearest `p`. A line as tall as `p` is high wins, however far `p` is past its
    /// end (a drag past a short line's end stays on it); of those, the one nearest horizontally
    /// (another column's), then the one whose middle is nearer. With none, vertical distance
    /// counts four times horizontal.
    fn nearest_line(&self, p: Point) -> Option<&TextLine> {
        let dist = |r: &Rect| {
            let dy = if p.y < r.y0 { r.y0 - p.y } else if p.y > r.y1 { p.y - r.y1 } else { 0.0 };
            let dx = if p.x < r.x0 { r.x0 - p.x } else if p.x > r.x1 { p.x - r.x1 } else { 0.0 };
            (dy > 0.0, dy * 4.0 + dx + 0.01 * (p.y - (r.y0 + r.y1) * 0.5).abs())
        };
        self.lines.iter().min_by(|a, b| {
            let (a, b) = (dist(&a.bbox), dist(&b.bbox));
            a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
        })
    }

    /// The character under or nearest `p` (on the nearest line), for word and line selection.
    pub fn char_near(&self, p: Point) -> Option<usize> {
        if let Some(i) = self.char_at(p) {
            return Some(i);
        }
        let line = self.nearest_line(p)?;
        line.chars.clone().filter(|i| !self.chars[*i].synthetic).min_by(|a, b| {
            let d = |i: usize| {
                let r = self.chars[i].quad.bbox();
                if p.x < r.x0 { r.x0 - p.x } else if p.x > r.x1 { p.x - r.x1 } else { 0.0 }
            };
            d(*a).total_cmp(&d(*b))
        })
    }

    /// The caret position closest to `p`, for starting and extending a selection.
    pub fn caret_at(&self, p: Point) -> usize {
        let Some(line) = self.nearest_line(p) else { return 0 };
        let mut best = (f32::INFINITY, line.chars.start);
        for i in line.chars.clone() {
            let b = self.chars[i].quad.bbox();
            let mid = (b.x0 + b.x1) * 0.5;
            let d = (p.x - mid).abs();
            if d < best.0 {
                // Before or after this character, by the side of its middle, in the line's
                // direction.
                let after = if line.rtl { p.x < mid } else { p.x > mid };
                best = (d, if after { i + 1 } else { i });
            }
        }
        best.1
    }

    /// Highlight rectangles for caret range `range`: one per line it touches.
    pub fn range_rects(&self, range: Range<usize>) -> Vec<Rect> {
        let mut out = Vec::new();
        for line in &self.lines {
            let (a, b) = (line.chars.start.max(range.start), line.chars.end.min(range.end));
            if a >= b {
                continue;
            }
            let mut r = Rect::EMPTY;
            for c in &self.chars[a..b] {
                r = r.union(&c.quad.bbox());
            }
            if !r.is_empty() {
                out.push(r);
            }
        }
        out
    }
}
