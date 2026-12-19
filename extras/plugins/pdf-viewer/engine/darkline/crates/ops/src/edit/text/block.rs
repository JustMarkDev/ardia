//! Paragraph edits: a block of page text ([`super::blocks`]) set anew from its new text, one line
//! at a time. Each line is drawn where the block's line of that number was drawn (at its first run's
//! operator, in its state and its marked content), the line's other runs taken out; lines the
//! paragraph grows by go after its last, into blank space below it. A line comes out as it was
//! (and isn't touched) when its text is: the edit's lines stop being set at the first one that does.
//!
//! Lines are broken one at a time, first-fit: each line keeps where it broke while its text still
//! fits there spaced as the block's lines are spaced, else takes as many words as fit. No line
//! is set looking at the lines after it: a paragraph-wide optimiser of breaks (Knuth-Plass, or
//! Adobe's multi-line composer, US 7,949,951) is deliberately not used.
//!
//! Its text keeps its styles: each character set in the font and colour it was (italic words,
//! bold ones, links), what's typed in those of the character before it, each switched to and back.
//!
//! What the block is ([`Prep`]) is worked out once, from the page walked once; setting new text
//! in it ([`lay`]) is all a keystroke's preview does, and an edit writes what that set.

use super::*;
use std::collections::BTreeMap;
use std::ops::Range;

/// A soft hyphen: where a word broken at a line's end was joined again (drawn as a hyphen where a
/// line breaks there, else not at all).
const SOFT: char = '\u{AD}';

/// A line of the block as it was.
#[derive(Clone)]
struct Old {
    /// Its runs (in content order, places among [`Prep::shows`]); the first is where its new line
    /// is drawn.
    runs: Vec<usize>,
    baseline: f64,
    left: f64,
    right: f64,
    text: String,
    /// Each character of its text's run (a place among [`Prep::shows`]), and where along the line
    /// it's drawn (page x, from its start to where the next starts).
    by: Vec<usize>,
    xs: Vec<[f64; 2]>,
}

/// A style the block's text is set in: a font (its name on the page, resource entry, dictionary,
/// and the word space its runs set where it has no space glyph) and a fill colour, as its run
/// `show` (a place among [`Prep::shows`]) sets them.
#[derive(Clone)]
struct Style {
    font: Vec<u8>,
    entry: Obj,
    dict: Option<Dict>,
    gap: f64,
    show: usize,
}

/// A glyph as it's set: its style (a place among [`Prep::styles`]), what it's set in, and the piece.
type Styled = (usize, Set, Piece);

/// A piece of the new text between two places a line may break, as it's set: its glyphs, the
/// spaces after it (and their style), and where it ends in the text.
struct Seg {
    glyphs: Vec<Styled>,
    /// Its glyphs' advances (text space, character spacing left out: lines set their own), and
    /// how many glyphs it has (for that spacing).
    width: f64,
    count: usize,
    /// It ends at a soft hyphen: a hyphen's glyphs and width where a line breaks after it.
    hyphen: Option<(Vec<Styled>, f64)>,
    spaces: usize,
    space_style: usize,
    /// Byte offset where trailing spaces start in the text.
    space_at: usize,
    /// True when this segment ends with an explicit line break (`'\n'`).
    hard_break: bool,
    end: usize,
    /// Where each character it draws is in the text (a soft hyphen's where its hyphen is drawn).
    bytes: Vec<usize>,
    soft: Option<usize>,
    /// Its text as drawn mid-line (no soft hyphen), and how far past a margin it may end: some of
    /// its last glyph, when that's punctuation (TeX's microtype hangs it out into the margin).
    text: String,
    hang: f64,
}

/// A word as an old line drew it: its glyphs (each with its style), its advance (text space, its
/// line's character spacing taken out), and how many glyphs it has.
type Drawn = (Vec<(usize, Piece)>, f64, usize);

/// A pair of glyphs in a font: its name on the page, and the two glyphs' codes.
type Pair = (Vec<u8>, Vec<u8>, Vec<u8>);

/// A stretch of a line in one style (a place among [`Prep::styles`]): its segments, by what each is
/// set in.
type Stretch = (usize, Vec<(Set, Vec<Piece>)>);

/// How a justified block's lines reach the margin, as its producer had them: word spacing (`Tw`),
/// character spacing (`Tc`), or adjustments between words in the text itself (TeX's way).
#[derive(Clone, Copy, PartialEq)]
enum Fill {
    Adjust,
    Words,
    Chars,
}

/// A block as an edit of it starts, worked out once: its lines and runs as they were, its styles,
/// its words as they were drawn, the page's kerning, and how far down below it is blank.
#[derive(Clone)]
pub(super) struct Prep {
    /// The block's runs (as the walk found them), and each one's style.
    shows: Vec<Show>,
    style_of: Vec<usize>,
    old: Vec<Old>,
    align: Align,
    leading: f64,
    /// Its styles: the first, its first line's first run's.
    styles: Vec<Style>,
    /// Each word of the old lines (the first drawn of each in a style), and each where it was in
    /// the old text (`at_old`: byte offsets in `old_text`, whose lines start at `starts` and whose
    /// bytes are each in the style `by_old` says).
    pool: HashMap<(String, usize), Drawn>,
    at_old: HashMap<usize, Drawn>,
    old_text: String,
    starts: Vec<usize>,
    by_old: Vec<usize>,
    /// Pairs of glyphs the page kerns, in a font (its name on the page): by how much.
    kerns: HashMap<Pair, f64>,
    /// Each old line's word gaps (text space) and its page space per text space unit along it.
    gaps: Vec<Vec<f64>>,
    scales: Vec<f64>,
    /// How far below the block's last line is blank (page space), from its last run's box.
    room: f64,
    /// The column the block is in (page x, from its left to where its lines end), how far down
    /// it goes (its runs' boxes), and the page's height.
    column: [f64; 2],
    bottom: f64,
    height: f64,
    /// How far either side of the column nothing else is set beside the block (page x: one page's
    /// single column of text, or a paper's column), and where the page's text starts from its top.
    reach: [f64; 2],
    top: f64,
    /// The runs below it in its column, top first, each with its font's resource entry; and (worked
    /// out once, [`Prep::push`]) which of them a paragraph growing moves down, and how far down they
    /// may go.
    under: Vec<(Show, Obj)>,
    push: Option<(Vec<usize>, f64)>,
    /// The page's annotations, and its user space per page space (for moving them).
    annots: Vec<Anchor>,
    to_user: Affine,
    /// The annotations on its own lines, by what they mark, and each character of the old text
    /// drawn ([`joined`]'s).
    inside: Vec<Inside>,
    at_char: Vec<Placed>,
    /// How much smaller than it was its text is set ([`Grow::Fit`]): 1, as it was.
    fit: f64,
    /// Every line set anew, none kept as it was ([`warmed_up`]).
    anew: bool,
}

/// An annotation on the page, by what it's anchored to: its object, its popup's, its box and the
/// points it marks (page space: each quad's centre, else its box's).
#[derive(Clone)]
struct Anchor {
    annot: Obj,
    popup: Option<Obj>,
    rect: [f64; 4],
    points: Vec<[f64; 2]>,
    /// Its quads (page space; its box where it has none), its kind, what it is as a markup the
    /// editor makes (a highlight's, an underline's), and when it was last changed.
    quads: Vec<[f64; 4]>,
    quadded: bool,
    subtype: Vec<u8>,
    markup: Option<super::super::annots::Markup>,
    changed: Option<String>,
}

/// An annotation on the block's own lines: which it is (a place among [`Prep::annots`]), the lines
/// it's on, the characters it marks (a range of the old text's bytes, or why that can't be told:
/// the edit is refused), how its quads sit about their baseline (page y, top and bottom), and how far
/// past its characters they reach (page x: its first quad before them, its last after).
/// One that marks no text (a note's icon) marks the character under it, and moves with it.
#[derive(Clone)]
struct Inside {
    anchor: usize,
    lines: Vec<usize>,
    marks: std::result::Result<Range<usize>, String>,
    band: [f64; 2],
    pad: [f64; 2],
    quadded: bool,
}

/// What an edit does to an annotation on the lines it sets anew: rebuilds its quads (page space)
/// where its characters went, moves it as its character moved (page space), or removes it with
/// its characters.
enum Remark {
    Quads(usize, Vec<[f64; 4]>),
    Moved(usize, [f64; 2]),
    Gone(usize),
}

/// A line as [`lay`] set it: which line it is, its baseline and where it starts (page space), how
/// it's spaced, its text as it reads, and (a line set anew: `set`) its glyphs, segment by segment
/// (each in a style, and set in its font or from what sets what that lacks).
struct Line {
    k: usize,
    baseline: f64,
    x: f64,
    tc: f64,
    tw: f64,
    text: String,
    /// Where each character of its text is in the new text.
    bytes: Vec<usize>,
    /// True when this line ended at an explicit `'\n'`.
    hard_break: bool,
    set: bool,
    segs: Vec<(usize, Set, Vec<Piece>)>,
}

/// New text set in a block: its lines, the old lines it no longer has, and the area its lines set
/// anew take (and took).
struct Lay {
    lines: Vec<Line>,
    gone: Vec<usize>,
    area: [f64; 4],
}

/// The paragraph's text as an edit of block `lines` (its lines' boxes: [`super::blocks`]) on page
/// `page` starts from: its lines' text joined by spaces, a word a line's end broke with a hyphen
/// joined again by a soft hyphen.
pub fn block_text(d: &EditDoc, page: usize, lines: &[[f64; 4]]) -> Result<String> {
    let cache = FontCache::new();
    let mut faces = HashMap::new();
    let w = walk(d, page, &cache, &mut faces)?;
    let b = gate(d, page, lines)?;
    Ok(joined(&old_lines(&w, &b).1, &compounds(&w)).0)
}

/// Block `lines` on page `page` checked for editing as a paragraph: why not, as the error.
fn gate(d: &EditDoc, page: usize, lines: &[[f64; 4]]) -> Result<Block> {
    let b = blocks(d, page, &[lines.to_vec()])?.pop().ok_or_else(|| invalid("there's no such block of text on the page"))?;
    match (&b.line_only, b.align) {
        (Some(why), _) => Err(invalid(why.clone())),
        (None, None) => Err(invalid("It can't be told how its lines are set.")),
        _ => Ok(b),
    }
}

/// The block's runs (copied from the walk), and its lines as they were (their runs' places among
/// those).
fn old_lines(w: &Walk, b: &Block) -> (Vec<Show>, Vec<Old>) {
    let mut shows: Vec<Show> = Vec::new();
    let old = b
        .lines
        .iter()
        .map(|l| {
            let mut by_op = l.runs.clone();
            by_op.sort_by_key(|&i| w.shows[i].op);
            let first = shows.len();
            shows.extend(by_op.iter().map(|&i| w.shows[i].clone()));
            let copy = |i: usize| first + by_op.iter().position(|&j| j == i).unwrap_or(0);
            let (text, by, xs) = line_text(&shows, &l.runs.iter().map(|&i| copy(i)).collect::<Vec<_>>());
            Old { runs: (first..shows.len()).collect(), baseline: l.baseline, left: l.left, right: l.right, text, by, xs }
        })
        .collect();
    (shows, old)
}

/// A line's text from its `runs`' pieces (places among `shows`), as its characters read along it,
/// trimmed, spaces in a row as one; each character's run, and where along the line it's drawn
/// (a ligature's characters share its glyph evenly).
fn line_text(shows: &[Show], runs: &[usize]) -> (String, Vec<usize>, Vec<[f64; 2]>) {
    let chars: Vec<(char, usize, [f64; 2])> = line_pieces(shows, runs)
        .iter()
        .flat_map(|(p, end, s)| {
            let w = (end - p.x) / p.ch.chars().count().max(1) as f64;
            p.ch.chars().enumerate().map(move |(i, c)| (c, *s, [p.x + w * i as f64, p.x + w * (i + 1) as f64]))
        })
        .collect();
    let start = chars.iter().position(|c| !c.0.is_whitespace()).unwrap_or(chars.len());
    let end = chars.iter().rposition(|c| !c.0.is_whitespace()).map_or(start, |e| e + 1);
    let (mut text, mut by, mut xs) = (String::new(), Vec::new(), Vec::new());
    for &(c, s, x) in &chars[start..end] {
        if c == ' ' && text.ends_with(' ') {
            continue;
        }
        text.push(c);
        by.push(s);
        xs.push(x);
    }
    (text, by, xs)
}

/// A line's pieces (its `runs`' among `shows`), in order along it, with where each ends (page
/// space) and its run; a space put between two where they're apart by more than 0.15 em with none
/// (runs set apart by moving to where the next starts: a citation's numbers, each a run of its own).
fn line_pieces(shows: &[Show], runs: &[usize]) -> Vec<(Piece, f64, usize)> {
    let mut all: Vec<(Piece, f64, usize)> = runs
        .iter()
        .flat_map(|&i| {
            let s = &shows[i];
            (0..s.pieces.len()).map(move |k| (s.pieces[k].clone(), s.pieces.get(k + 1).map_or(s.end, |n| n.x), i))
        })
        .collect();
    all.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
    // A piece ends where the next along the line starts, at the latest (a run's end can take in
    // an adjustment after its last glyph that the next run, placed where it is, undoes).
    for k in 1..all.len() {
        let next = all[k].0.x;
        if next > all[k - 1].0.x {
            all[k - 1].1 = all[k - 1].1.min(next);
        }
    }
    let mut out: Vec<(Piece, f64, usize)> = Vec::new();
    let mut end: Option<f64> = None;
    for (p, e, i) in all {
        let blank = p.ch.trim().is_empty();
        if let Some(prev) = end
            && !blank
            && let Some(last) = out.last().filter(|q| !q.0.ch.trim().is_empty())
            && p.x - prev > 0.15 * shows[i].page_size
        {
            let run = last.2;
            out.push((Piece { ch: " ".into(), kind: Kind::Gap(0.0), pre: 0.0, x: prev, kept_font: None }, p.x, run));
        }
        end = Some(e);
        out.push((p, e, i));
    }
    out
}

/// The words the page's text joins to another by a hyphen within a line (lower case): a line's end
/// broken after one of them is a hyphen of the text's own (`device-` of `device-independent`), not
/// a word broken there.
fn compounds(w: &Walk) -> HashSet<String> {
    let mut out = HashSet::new();
    for s in &w.shows {
        let text: Vec<char> = s.pieces.iter().flat_map(|p| p.ch.chars()).collect();
        for k in 1..text.len().saturating_sub(1) {
            if matches!(text[k], '-' | '‐') && text[k + 1].is_alphabetic() && text[k - 1].is_alphabetic() {
                let start = text[..k].iter().rposition(|c| !c.is_alphabetic()).map_or(0, |i| i + 1);
                out.insert(text[start..k].iter().collect::<String>().to_lowercase());
            }
        }
    }
    out
}

/// A character of a block's old text drawn: where it starts in the text, its line, and where along
/// that it's drawn (page x, from its start to where the next starts).
type Placed = (usize, usize, [f64; 2]);

/// The lines' text joined (see [`block_text`]; `compounds`: as [`compounds`] gives them), where each
/// line starts in it, each of its bytes' run, and each character drawn: where it starts in it, its
/// line, and where along that it's drawn.
fn joined(old: &[Old], compounds: &HashSet<String>) -> (String, Vec<usize>, Vec<usize>, Vec<Placed>) {
    let mut s = String::new();
    let mut starts = Vec::new();
    let mut by: Vec<usize> = Vec::new();
    let mut at: Vec<Placed> = Vec::new();
    for (k, l) in old.iter().enumerate() {
        if k > 0 {
            let next = l.text.chars().next().unwrap_or(' ');
            let mut tail = s.chars().rev();
            let left: String = s.chars().rev().skip(1).take_while(|c| c.is_alphabetic()).collect::<Vec<_>>().into_iter().rev().collect();
            // A word a line's end breaks after a hyphen: broken there (joined by a soft hyphen), or,
            // a hyphen of the text's own, joined as it is.
            let hyphen = matches!(tail.next(), Some('-' | '\u{2010}')) && tail.next().is_some_and(char::is_alphabetic) && next.is_lowercase();
            let run = by.last().copied().unwrap_or(0);
            if hyphen && !compounds.contains(&left.to_lowercase()) {
                let h = s.pop().map_or(0, char::len_utf8);
                by.truncate(by.len() - h);
                // (Where the hyphen's drawn, the letter before's: what marks it marks that.)
                if let (Some(hy), Some(c)) = (at.pop(), at.last_mut()) {
                    c.2[1] = hy.2[1];
                }
                s.push(SOFT);
            } else if !hyphen {
                s.push(' ');
            }
            by.resize(s.len(), run);
        }
        starts.push(s.len());
        for ((c, &r), &x) in l.text.chars().zip(&l.by).zip(&l.xs) {
            at.push((s.len(), k, x));
            s.push(c);
            by.resize(s.len(), r);
        }
    }
    (s, starts, by, at)
}

impl Prep {
    /// Block `b` of a page (walked: `w`), as an edit of it starts.
    fn new(d: &EditDoc, page: usize, w: &Walk, b: &Block) -> Result<Prep> {
        let (shows, old) = old_lines(w, b);
        // Its styles: each font and fill colour its runs set, its first line's first run's first.
        let mut styles: Vec<Style> = Vec::new();
        let mut style_of = vec![0; shows.len()];
        for i in std::iter::once(old[0].runs[0]).chain(0..shows.len()) {
            let s = &shows[i];
            style_of[i] = match styles.iter().position(|t| shows[t.show].font == s.font && shows[t.show].color == s.color) {
                Some(k) => k,
                None => {
                    let entry = w.fonts.get(&s.font).cloned().unwrap_or(Obj::Null);
                    let dict = d.resolve(&entry).as_dict().cloned();
                    styles.push(Style { font: s.font.clone(), entry, dict, gap: word_gap(s), show: i });
                    styles.len() - 1
                }
            };
        }
        let th = shows[old[0].runs[0]].th;
        let em = shows[old[0].runs[0]].page_size;
        // Page space per text space unit along each line (pdfTeX's font expansion widens or narrows
        // each line by its own text matrix): the layout's in text space, each line's room in it.
        let along = |s: &Show| (s.line.as_coeffs()[0].powi(2) + s.line.as_coeffs()[1].powi(2)).sqrt().max(1e-9);
        let scales: Vec<f64> = old.iter().map(|l| along(&shows[l.runs[0]])).collect();

        // Each word of the old lines, its glyphs (spaces and the hyphen ending a line apart), to set
        // again as they were (kerning and ligatures kept), with its advance as drawn (text space,
        // its line's character spacing taken out) and how many glyphs it has.
        let mut pool: HashMap<(String, usize), Drawn> = HashMap::new();
        // (In order, each word as it may read in the joined text: one a line's end broke by a
        // hyphen, with it or without.)
        let mut order: Vec<Vec<(String, Option<Drawn>)>> = Vec::new();
        for (k, l) in old.iter().enumerate() {
            let tc = shows[l.runs[0]].tc;
            // (A word drawn by one run, kerned within it: its pieces' adjustments are between them.
            // One drawn by several, or spread out between its letters, isn't set as it was again:
            // an adjustment is from its run's glyph before, or spaces its letters for that line.)
            let measured = |word: &[(Piece, f64, usize)]| -> Option<Drawn> {
                if word.iter().any(|p| p.2 != word[0].2) || word[1..].iter().any(|p| p.0.pre.abs() >= 150.0) {
                    return None;
                }
                let mut pieces: Vec<(usize, Piece)> = word.iter().map(|p| (style_of[p.2], p.0.clone())).collect();
                if let Some(first) = pieces.first_mut() {
                    first.1.pre = 0.0;
                }
                let count = pieces.iter().filter(|p| matches!(p.1.kind, Kind::Code(_))).count();
                let width = word.last().map_or(0.0, |e| e.1) - word.first().map_or(0.0, |s| s.0.x);
                Some((pieces, width / scales[k] - tc * th * count as f64, count))
            };
            // (A word in one style, pooled by it.)
            let mut pooled = |key: String, m: Option<Drawn>| {
                if let Some(m) = m
                    && let Some(&(st, _)) = m.0.first()
                    && m.0.iter().all(|p| p.0 == st)
                {
                    pool.entry((key, st)).or_insert(m);
                }
            };
            let mut word: Vec<(Piece, f64, usize)> = Vec::new();
            for (p, end, run) in line_pieces(&shows, &l.runs).into_iter().chain([(Piece { ch: " ".into(), kind: Kind::Gap(0.0), pre: 0.0, x: 0.0, kept_font: None }, 0.0, 0)]) {
                if p.ch.trim().is_empty() || matches!(p.kind, Kind::Gap(_)) {
                    if word.len() > 1 && word.last().is_some_and(|h| h.0.ch == "-") {
                        pooled("-".into(), measured(&word[word.len() - 1..]));
                    }
                    let key: String = word.iter().map(|p| p.0.ch.as_str()).collect();
                    if !key.is_empty() {
                        // A word broken at the line's end: its part before the hyphen too.
                        let mut ways = vec![(key.clone(), measured(&word))];
                        if key.len() > 1 && key.ends_with('-') {
                            pooled(key[..key.len() - 1].to_string(), measured(&word[..word.len() - 1]));
                            ways.push((key[..key.len() - 1].to_string(), measured(&word[..word.len() - 1])));
                        }
                        order.push(ways);
                        pooled(key, measured(&word));
                    }
                    word.clear();
                } else {
                    word.push((p, end, run));
                }
            }
        }
        // Each old word where it was in the old text (the same word drawn on different lines can
        // differ, a producer adjusting its letters to fit each): text an edit keeps sets its words
        // as they were there, each its own.
        let (old_text, starts, by_run, at_char) = joined(&old, &compounds(w));
        let by_old = by_run.iter().map(|&r| style_of[r]).collect();
        let mut at_old: HashMap<usize, Drawn> = HashMap::new();
        let mut words_in = order.into_iter();
        let mut pos = 0;
        for token in old_text.split([' ', SOFT]) {
            if !token.is_empty() {
                match words_in.next().and_then(|ways| ways.into_iter().find(|(w, _)| w == token)) {
                    Some((_, Some(m))) => {
                        at_old.insert(pos, m);
                    }
                    Some((_, None)) => {}
                    None => break,
                }
            }
            pos += token.len() + 1 + usize::from(old_text[pos + token.len()..].starts_with(SOFT));
        }
        // A pair is kerned by what it's most often adjusted by, seen twice at least, and less than
        // 0.15 em (a producer spacing a line out between its letters adjusts pairs at random, and
        // most not at all).
        let mut seen: HashMap<Pair, HashMap<i64, usize>> = HashMap::new();
        for s in w.shows.iter().filter(|s| styles.iter().any(|t| t.font == s.font)) {
            for p in s.pieces.windows(2) {
                if let (Kind::Code(a), Kind::Code(b)) = (&p[0].kind, &p[1].kind) {
                    *seen.entry((s.font.clone(), a.clone(), b.clone())).or_default().entry((p[1].pre * 100.0).round() as i64).or_default() += 1;
                }
            }
        }
        let kerns = seen
            .into_iter()
            .filter_map(|(pair, values)| {
                let (v, n) = values.into_iter().max_by_key(|&(v, n)| (n, -v.abs()))?;
                (v != 0 && n >= 2 && v.abs() < 15_000).then_some((pair, v as f64 / 100.0))
            })
            .collect();
        // Each old line's word gaps: from a glyph's end to the next's start, where that's more
        // than 0.15 em (text space).
        let gaps = old
            .iter()
            .enumerate()
            .map(|(k, l)| {
                let mut g: Vec<(f64, f64)> = l
                    .runs
                    .iter()
                    .flat_map(|&i| {
                        let s = &shows[i];
                        (0..s.pieces.len()).filter(|&k| !s.pieces[k].ch.trim().is_empty()).map(move |k| (s.pieces[k].x, s.pieces.get(k + 1).map_or(s.end, |n| n.x)))
                    })
                    .collect();
                g.sort_by(|a, b| a.0.total_cmp(&b.0));
                g.windows(2).map(|p| p[1].0 - p[0].1).filter(|&x| x > 0.15 * em).map(|x| x / scales[k]).collect()
            })
            .collect();
        let align = b.align.unwrap_or(Align::Left);
        let mut p = Prep { shows, style_of, old, align, leading: b.leading, styles, pool, at_old, old_text, starts, by_old, kerns, gaps, scales, room: f64::NAN, column: [0.0; 2], bottom: 0.0, height: 0.0, reach: [0.0; 2], top: 0.0, under: Vec::new(), push: None, annots: Vec::new(), to_user: Affine::IDENTITY, inside: Vec::new(), at_char, fit: 1.0, anew: false };
        // The column: from its lines' left to where they end; the runs below it there.
        let tol = (0.12 * em).max(1.0);
        p.column = [p.old.iter().map(|l| l.left).fold(f64::MAX, f64::min) - tol, p.edge() + tol];
        p.bottom = p.shows.iter().map(|s| s.rect[3]).fold(f64::MIN, f64::max);
        p.height = PageGeom::of(d, w.pid).size().1;
        let mine: HashSet<usize> = p.shows.iter().map(|s| s.op).collect();
        let span = [p.shows.iter().map(|s| s.rect[1]).fold(f64::MAX, f64::min), p.bottom];
        let wide = PageGeom::of(d, w.pid).size().0;
        let beside: Vec<&Show> = w.shows.iter().filter(|s| !mine.contains(&s.op) && s.pieces.iter().any(|x| !x.ch.trim().is_empty()) && s.rect[1] < span[1] && s.rect[3] > span[0]).collect();
        p.reach = [
            beside.iter().filter(|s| s.rect[2] <= p.column[0]).map(|s| s.rect[2]).fold(0.0, f64::max),
            beside.iter().filter(|s| s.rect[0] >= p.column[1]).map(|s| s.rect[0]).fold(wide, f64::min),
        ];
        p.top = w.shows.iter().filter(|s| s.pieces.iter().any(|x| !x.ch.trim().is_empty())).map(|s| s.rect[1]).fold(f64::MAX, f64::min).min(p.height);
        p.under = w
            .shows
            .iter()
            .filter(|s| !mine.contains(&s.op) && !s.pieces.is_empty() && s.rect[1] >= p.bottom - 0.5 && s.rect[2] > p.column[0] && s.rect[0] < p.column[1])
            .map(|s| (s.clone(), w.fonts.get(&s.font).cloned().unwrap_or(Obj::Null)))
            .collect();
        p.under.sort_by(|a, b| a.0.rect[1].total_cmp(&b.0.rect[1]));
        // The page's annotations, by what they mark.
        let g = PageGeom::of(d, w.pid);
        let to_page = g.to_page();
        p.to_user = to_page.inverse();
        let list = d.get_dict(w.pid).and_then(|pd| d.dget(&pd, b"Annots")).and_then(|a| a.as_array().cloned()).unwrap_or_default();
        let marks: HashMap<Ref, super::super::annots::Markup> = super::super::annots::list(d, page).unwrap_or_default().into_iter().filter_map(|a| a.markup.map(|m| (a.annot, m))).collect();
        for a in list {
            let Some(ad) = d.resolve(&a).as_dict().cloned() else { continue };
            let nums = |k: &[u8]| -> Vec<f64> { d.dget(&ad, k).and_then(|o| o.as_array().cloned()).unwrap_or_default().iter().filter_map(|x| d.resolve(x).as_f64()).collect() };
            let r = nums(b"Rect");
            if r.len() != 4 {
                continue;
            }
            let rect = super::super::annots::page_rect(&g, [r[0].min(r[2]), r[1].min(r[3]), r[0].max(r[2]), r[1].max(r[3])]);
            let q = nums(b"QuadPoints");
            let points = if q.len() >= 8 {
                q.chunks(8).filter(|c| c.len() == 8).map(|c| {
                    let m = to_page * Point::new((c[0] + c[2] + c[4] + c[6]) / 4.0, (c[1] + c[3] + c[5] + c[7]) / 4.0);
                    [m.x, m.y]
                }).collect()
            } else {
                vec![[(rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0]]
            };
            let popup = ad.get(b"Popup").filter(|o| o.as_ref().is_some()).cloned();
            let quads: Vec<[f64; 4]> = if q.len() >= 8 {
                q.chunks(8).filter(|c| c.len() == 8).map(|c| {
                    let ps = [(c[0], c[1]), (c[2], c[3]), (c[4], c[5]), (c[6], c[7])].map(|(x, y)| to_page * Point::new(x, y));
                    [ps.iter().map(|p| p.x).fold(f64::MAX, f64::min), ps.iter().map(|p| p.y).fold(f64::MAX, f64::min), ps.iter().map(|p| p.x).fold(f64::MIN, f64::max), ps.iter().map(|p| p.y).fold(f64::MIN, f64::max)]
                }).collect()
            } else {
                vec![rect]
            };
            let subtype = ad.name(b"Subtype").unwrap_or(b"").to_vec();
            let markup = a.as_ref().and_then(|r| marks.get(&r).cloned());
            let changed = match d.dget(&ad, b"M") {
                Some(Obj::Str(b)) => Some(String::from_utf8_lossy(&b).into_owned()),
                _ => None,
            };
            p.annots.push(Anchor { annot: a, popup, rect, points, quads, quadded: q.len() >= 8, subtype, markup, changed });
        }
        let inside = p.marked(&p.at_char);
        p.inside = inside;
        Ok(p)
    }

    /// The annotations on the block's own lines ([`Inside`]), from where the old text's characters
    /// are drawn (`at`: as [`joined`] gives them).
    fn marked(&self, at: &[Placed]) -> Vec<Inside> {
        let em = self.slot().page_size;
        let tol = (0.12 * em).max(1.0);
        let n = self.old.len();
        let band = |k: usize| {
            let rs = self.old[k].runs.iter().map(|&i| self.shows[i].rect);
            let (y0, y1) = rs.fold((f64::MAX, f64::MIN), |(a, b), r| (a.min(r[1]), b.max(r[3])));
            [self.old[k].left - tol, y0, self.old[k].right + tol, y1]
        };
        let bands: Vec<[f64; 4]> = (0..n).map(band).collect();
        let within = |pt: &[f64; 2], r: &[f64; 4]| pt[0] >= r[0] && pt[0] <= r[2] && pt[1] >= r[1] && pt[1] <= r[3];
        let text_marks = |t: &[u8]| matches!(t, b"Link" | b"Highlight" | b"Underline" | b"StrikeOut" | b"Squiggly");
        let mut out = Vec::new();
        for (ai, a) in self.annots.iter().enumerate() {
            let lines: Vec<usize> = (0..n).filter(|&k| a.points.iter().any(|pt| within(pt, &bands[k]))).collect();
            if lines.is_empty() {
                continue;
            }
            let quadded = a.quadded;
            if !text_marks(&a.subtype) {
                // (A note's icon and the like: the character under it, else its line's nearest.)
                let pt = a.points[0];
                let k = lines[0];
                let near = at.iter().filter(|c| c.1 == k).min_by(|x, y| (((x.2[0] + x.2[1]) / 2.0) - pt[0]).abs().total_cmp(&(((y.2[0] + y.2[1]) / 2.0) - pt[0]).abs()));
                let marks = near.map(|c| c.0..c.0 + self.old_text[c.0..].chars().next().map_or(1, char::len_utf8)).ok_or_else(|| "An annotation on it marks no character it can tell.".to_string());
                out.push(Inside { anchor: ai, lines, marks, band: [0.0; 2], pad: [0.0; 2], quadded });
                continue;
            }
            // Each character it marks: its line's baseline in a quad, more than half its width too
            // (producers' boxes overhang their text by a third of a glyph); one about half in can't
            // be told.
            let mut covered: Vec<usize> = Vec::new();
            let mut why: Option<&str> = None;
            let mut spans: Vec<[f64; 2]> = Vec::new();
            for q in &a.quads {
                let mut any = false;
                let mut span = [f64::MAX, f64::MIN];
                for (ci, c) in at.iter().enumerate() {
                    let base = self.old[c.1].baseline;
                    if base < q[1] - 1.0 || base > q[3] + 0.3 * em {
                        continue;
                    }
                    let w = (c.2[1] - c.2[0]).max(1e-6);
                    let part = (c.2[1].min(q[2]) - c.2[0].max(q[0])).max(0.0) / w;
                    let blank = self.old_text[c.0..].starts_with(char::is_whitespace);
                    if (part - 0.5).abs() < 0.05 && !blank {
                        why = Some("An annotation on it marks half a character: which characters it marks can't be told.");
                    } else if part > 0.5 {
                        covered.push(ci);
                        any = true;
                        span = [span[0].min(c.2[0]), span[1].max(c.2[1])];
                    }
                }
                spans.push(span);
                if !any {
                    why = why.or(Some("An annotation on it marks no character it can tell."));
                }
            }
            if a.quads.iter().any(|q| !bands.iter().any(|b| within(&[(q[0] + q[2]) / 2.0, (q[1] + q[3]) / 2.0], b))) {
                why = why.or(Some("An annotation marks this paragraph's text and text outside it."));
            }
            covered.sort_unstable();
            covered.dedup();
            // Contiguous in the text, but for spaces it leaves out.
            if let (Some(&f), Some(&l)) = (covered.first(), covered.last())
                && (f..=l).any(|ci| !covered.contains(&ci) && !self.old_text[at[ci].0..].starts_with(char::is_whitespace))
            {
                why = why.or(Some("An annotation on it marks characters apart from each other: which it marks can't be told."));
            }
            let marks = match (why, covered.first(), covered.last()) {
                (Some(w), _, _) => Err(w.to_string()),
                (None, Some(&f), Some(&l)) => Ok(at[f].0..at[l].0 + self.old_text[at[l].0..].chars().next().map_or(1, char::len_utf8)),
                _ => Err("An annotation on it marks no character it can tell.".to_string()),
            };
            let first = covered.first().map_or(lines[0], |&ci| at[ci].1);
            let base = self.old[first].baseline;
            let (q0, q1) = (a.quads[0], a.quads[a.quads.len() - 1]);
            let pad = [q0[0] - spans[0][0], q1[2] - spans[spans.len() - 1][1]];
            out.push(Inside { anchor: ai, lines, marks, band: [q0[1] - base, q0[3] - base], pad, quadded });
        }
        out
    }

    /// The annotations that mark runs `moved` (places among `under`), and so move with them: each
    /// one all of whose points are on them. Refused where one marks those and text that stays too.
    fn anchored(&self, moved: &[usize]) -> Result<Vec<usize>> {
        let em = self.slot().page_size;
        let on = |pt: &[f64; 2], r: &[f64; 4]| pt[0] >= r[0] - 1.0 && pt[0] <= r[2] + 1.0 && pt[1] >= r[1] - 0.25 * em && pt[1] <= r[3] + 0.25 * em;
        let mut out = Vec::new();
        for (k, a) in self.annots.iter().enumerate() {
            let on_moved = a.points.iter().filter(|pt| moved.iter().any(|&i| on(pt, &self.under[i].0.rect))).count();
            if on_moved == 0 {
                continue;
            }
            if on_moved < a.points.len() {
                return Err(invalid("An annotation below it marks text that would move and text that wouldn't: it doesn't fit."));
            }
            if a.annot.as_ref().is_none() {
                return Err(invalid("An annotation below it can't be moved with its text: it doesn't fit."));
            }
            out.push(k);
        }
        // (A form field beside text that would move: its label, parted from it.)
        let beside = |a: &Anchor| moved.iter().any(|&i| self.under[i].0.rect[1] - 0.25 * em < a.rect[3] && self.under[i].0.rect[3] + 0.25 * em > a.rect[1]);
        if self.annots.iter().enumerate().any(|(k, a)| a.subtype == b"Widget" && !out.contains(&k) && beside(a)) {
            return Err(invalid("Text below it that would move labels a form field, which wouldn't: it doesn't fit."));
        }
        Ok(out)
    }

    /// Which runs below the block (places among `under`) a paragraph growing moves down, and how far
    /// down they may go (page space): those down the column, as far as a run reaching past where
    /// nothing is beside the block (another column's), a gap of more than a line and a half (a
    /// page's foot, its number), something else drawn there (a picture, a rule), or the page's foot
    /// (its text as far from its bottom as from its top); worked out once.
    fn push(&mut self, d: &EditDoc, page: usize) -> Result<(Vec<usize>, f64)> {
        if let Some(p) = &self.push {
            return Ok(p.clone());
        }
        let (moved, floor, _) = self.chain(d, page, self.bottom)?;
        self.push = Some((moved, floor));
        Ok(self.push.clone().unwrap_or_default())
    }

    /// [`Prep::push`]'s runs as though the block ended at `from` (page space), how far down they may
    /// go, and where what's drawn that stops them starts (a picture, a rule), where that does.
    fn chain(&self, d: &EditDoc, page: usize, from: f64) -> Result<(Vec<usize>, f64, Option<f64>)> {
        let [x0, x1] = self.column;
        let em = self.slot().page_size;
        // (No lower than the page's foot: its text as far from its bottom as from its top.)
        let (mut moved, mut floor, mut last) = (Vec::new(), self.height - self.top, from);
        for (i, (s, _)) in self.under.iter().enumerate() {
            if s.rect[0] < self.reach[0] - 0.5 * em || s.rect[2] > self.reach[1] + 0.5 * em || s.rect[1] - last > 1.6 * self.leading {
                floor = s.rect[1];
                break;
            }
            moved.push(i);
            last = last.max(s.rect[3]);
        }
        // (Text's ink may reach past its font's boxes: a descender below them, a mark over them,
        // an italic's lean beside them.)
        let em = self.slot().page_size;
        let boxes: Vec<[f64; 4]> = self.shows.iter().chain(self.under.iter().map(|u| &u.0)).map(|s| [s.rect[0] - 0.25 * em, s.rect[1] - 0.25 * em, s.rect[2] + 0.25 * em, s.rect[3] + 0.25 * em]).collect();
        if let Some(y) = super::super::verify::obstacle(d, page, [x0, self.bottom + 0.5, x1, floor], &boxes)? {
            floor = floor.min(y);
            moved.retain(|&i| self.under[i].0.rect[3] <= y);
            return Ok((moved, floor, Some(y)));
        }
        Ok((moved, floor, None))
    }

    /// How a paragraph growing `below` further down (page space) makes room: the column's text below
    /// it moved down that far, where there is some and it still fits above what's under it (its
    /// places among `under`); into blank space, where there's none. Refused when neither fits.
    fn make_room(&mut self, d: &EditDoc, page: usize, below: f64) -> Result<Room> {
        if below <= 0.0 {
            return Ok(Room::Made(Vec::new()));
        }
        let (moved, floor) = self.push(d, page)?;
        if moved.is_empty() {
            return Ok(if below > self.room(d, page)? { Room::Short("It doesn't fit: the paragraph would run into what's below it.") } else { Room::Made(Vec::new()) });
        }
        let last = moved.iter().map(|&i| self.under[i].0.rect[3]).fold(f64::MIN, f64::max);
        if last + below > floor - 0.5 {
            return Ok(Room::Short("It doesn't fit: the text below it in its column would run into what's under it, or off the page."));
        }
        Ok(Room::Made(moved))
    }

    /// The block as set [`Grow::Fit`] `fit` of its size: its runs' sizes so, and none of its words
    /// reused as they were drawn (at the size they had).
    pub(super) fn scaled(&self, fit: f64) -> Prep {
        let mut p = self.clone();
        for s in &mut p.shows {
            s.size *= fit;
            s.page_size *= fit;
        }
        p.pool.clear();
        p.at_old.clear();
        p.fit = fit;
        p
    }

    /// Block `lines` of page `page` checked ([`gate`]) and worked out, as an edit of it starts.
    pub(super) fn open(d: &EditDoc, page: usize, lines: &[[f64; 4]]) -> Result<Prep> {
        let b = gate(d, page, lines)?;
        let cache = FontCache::new();
        let mut faces = HashMap::new();
        let w = walk(d, page, &cache, &mut faces)?;
        Prep::new(d, page, &w, &b)
    }

    /// The text an edit of the block starts from ([`block_text`]).
    pub(super) fn text(&self) -> &str {
        &self.old_text
    }

    /// The block's first line's first run: the size and spacing its text is set in.
    fn slot(&self) -> &Show {
        &self.shows[self.old[0].runs[0]]
    }

    /// The run that new lines below the block go after: the last line's last in content.
    fn after(&self) -> usize {
        let last = &self.old[self.old.len() - 1];
        *last.runs.iter().max_by_key(|&&i| self.shows[i].op).unwrap_or(&last.runs[0])
    }

    /// Where the block's lines end (page space).
    fn edge(&self) -> f64 {
        let n = self.old.len();
        let em = self.slot().page_size;
        let rights: Vec<f64> = self.old.iter().map(|l| l.right).collect();
        let tails: Vec<char> = self.old.iter().map(|l| l.text.chars().last().unwrap_or(' ')).collect();
        if self.align == Align::Justified { margin(&rights[..n - 1], &tails[..n - 1], (0.12 * em).max(1.0), em).unwrap_or(rights[0]) } else { rights.iter().copied().fold(f64::MIN, f64::max) }
    }

    /// Where its lines but the first start (page space).
    fn body_left(&self) -> f64 {
        self.old[self.old.len().min(2) - 1].left
    }

    /// How far below the block it's blank (page space), from its last line: worked out once.
    fn room(&mut self, d: &EditDoc, page: usize) -> Result<f64> {
        if self.room.is_nan() {
            let r = self.shows[self.old[self.old.len() - 1].runs[0]].rect;
            // (From a quarter em under its box, as [`Prep::chain`] pads text: its own descenders
            // reach below it, and the lines set anew reach as far below theirs.)
            let top = r[3] + 0.25 * self.slot().page_size;
            self.room = super::super::verify::blank_below(d, page, [self.body_left(), top, self.edge(), top], 20.0 * self.leading)?;
        }
        Ok(self.room)
    }

    /// Its styles' fonts, loaded.
    fn faces<'a>(&self, d: &'a EditDoc, cache: &FontCache<'a>) -> Vec<Face<'a>> {
        self.styles.iter().map(|s| Face::load(d, cache, &s.entry)).collect()
    }

    /// Its styles' fonts' resource entries (in [`Prep::faces`]' order).
    pub(super) fn entries(&self) -> Vec<Obj> {
        self.styles.iter().map(|s| s.entry.clone()).collect()
    }
}

impl Prep {
    /// Each byte of new text `text`'s style: as the old text had it where the edit kept it, else the
    /// style of the character before what the edit put in (after it, at the start); where it'd take
    /// more than [`kept`] looks at to tell, kept from its start and its end.
    fn styles_of(&self, text: &str) -> Vec<usize> {
        let old = &self.old_text;
        // (What the edit kept by a shortest edit script: text kept between two changes, a session's
        // edits in two places, keeps its style too.)
        if let Some(map) = kept(old, text) {
            let mut by = vec![usize::MAX; text.len()];
            for (&o, &n) in &map {
                let len = text[n..].chars().next().map_or(1, char::len_utf8);
                by[n..n + len].fill(self.by_old[o]);
            }
            let mut before = by.iter().copied().find(|&s| s != usize::MAX).unwrap_or(0);
            for s in &mut by {
                if *s == usize::MAX {
                    *s = before;
                } else {
                    before = *s;
                }
            }
            return by;
        }
        let prefix = old.bytes().zip(text.bytes()).take_while(|(a, b)| a == b).count();
        let suffix = old.bytes().rev().zip(text.bytes().rev()).take_while(|(a, b)| a == b).count().min(old.len().min(text.len()) - prefix);
        let put = if prefix > 0 { self.by_old[prefix - 1] } else { self.by_old.get(old.len() - suffix).copied().unwrap_or(0) };
        (0..text.len()).map(|at| if at < prefix { self.by_old[at] } else if at >= text.len() - suffix { self.by_old[at + old.len() - text.len()] } else { put }).collect()
    }

    /// Where what each style's font lacks of the new text `text` (in its styles: `by`) is set from,
    /// each naming its fonts apart.
    #[allow(clippy::too_many_arguments)]
    fn sources_for<'a>(&self, d: &'a EditDoc, page: usize, cache: &FontCache<'a>, faces: &[Face], text: &str, by: &[usize], search: Search) -> Vec<Sources<'a>> {
        (0..self.styles.len())
            .map(|k| {
                let mine: String = text.char_indices().filter(|(i, _)| by[*i] == k).map(|(_, c)| c).collect();
                let s = &self.styles[k];
                let mut src = Sources::new(d, page, cache, s.dict.clone(), s.gap, 0.0, &faces[k], text, &mine, search);
                if k > 0 {
                    src.tag = format!("S{k}");
                }
                src
            })
            .collect()
    }
}

/// `text` set in block `p` (each style in its font, `faces`, what that lacks from `sources`): every
/// line, broken one at a time, and the glyphs of those set anew; and how far below the block's last
/// line its lines reach (page space; nothing when it doesn't grow).
fn lay(p: &Prep, d: &EditDoc, faces: &[Face], sources: &mut [Sources], text: &str) -> Result<(Lay, f64)> {
    let old = &p.old;
    let n = old.len();
    let slot = p.slot();
    let (size, th) = (slot.size, slot.th);
    let em = slot.page_size;
    let tol = (0.12 * em).max(1.0);
    let scale_of = |k: usize| p.scales[k.min(n - 1)];
    let by = p.styles_of(text);

    // A glyph's width in its font (thousandths of an em over a thousand).
    let code_of = |b: &[u8]| b.iter().fold(0u32, |a, &x| a << 8 | x as u32);
    let width_in = |info: &FontInfo, b: &[u8]| info.widths.get(&code_of(b)).copied().unwrap_or(info.default) * info.scale;
    let space_codes: Vec<Option<Vec<u8>>> = faces.iter().map(|f| f.inverse().get(&' ').cloned()).collect();
    // Word spacing applies to a one-byte font's code 32 only.
    let tw_in = |st: usize| space_codes[st].as_ref().is_some_and(|b| !faces[st].info.two_byte && b.as_slice() == [32]);
    // A space's advance (text space) in style `st`, set with character and word spacing `tc` and `tw`.
    let space_in = |st: usize, tc: f64, tw: f64| space_codes[st].as_ref().map(|b| (width_in(&faces[st].info, b) * size + tc + if tw_in(st) { tw } else { 0.0 }) * th);
    let space_at = |tc: f64, tw: f64| space_in(0, tc, tw);
    let tw_applies = tw_in(0);
    // A word in style `st`: its glyphs (onto `glyphs`), its advance (text space, character spacing
    // aside) and how many glyphs it has.
    let set = |sources: &mut [Sources], glyphs: &mut Vec<Styled>, word: &str, st: usize| -> std::result::Result<(f64, usize), char> {
        let mut width = 0.0;
        let mut count = 0;
        if let Some((pieces, w, c)) = p.pool.get(&(word.to_string(), st)) {
            glyphs.extend(pieces.iter().map(|(s, p)| (*s, Set::Own, p.clone())));
            return Ok((*w, *c));
        }
        let (f, src) = (&faces[st], &mut sources[st]);
        let font = &p.styles[st].font;
        let mut chain = String::new();
        for ch in word.chars() {
            let cur = glyphs.last().filter(|g| g.0 == st).map_or(Set::Own, |g| g.1);
            let (s, kind) = src.glyph(d, f, ch, cur).ok_or(ch)?;
            let mut pre = 0.0;
            if let (Some((pst, Set::Own, prev)), Set::Own, Kind::Code(b)) = (glyphs.last(), s, &kind)
                && *pst == st
                && let Kind::Code(a) = &prev.kind
            {
                pre = p.kerns.get(&(font.clone(), a.clone(), b.clone())).copied().unwrap_or(0.0);
            }
            count += 1;
            width += match (&s, &kind) {
                (Set::Own, Kind::Code(b)) => width_in(&f.info, b) * size * th - pre / 1000.0 * size * th,
                (Set::Sibling(k), Kind::Code(b)) => width_in(&src.sibling_faces[*k].info, b) * size * th,
                (Set::Full, Kind::Code(b)) => src.full.get(&(code_of(b) as u16)).map_or(0.0, |g| g.1) / 1000.0 * size * th,
                _ => {
                    chain.push(ch);
                    0.0
                }
            };
            glyphs.push((st, s, Piece { ch: ch.to_string(), kind, pre, x: 0.0, kept_font: None }));
        }
        // The chain's glyphs, shaped together.
        for run in chain.split(|c: char| c.is_whitespace()).filter(|r| !r.is_empty()) {
            width += src.setter.measure(run)? / 1000.0 * size * th;
        }
        Ok((width, count))
    };

    // The old line breaks, where the new text still has them: before the edit, as they were;
    // after it, moved by what it added.
    let old_text = &p.old_text;
    let prefix = old_text.bytes().zip(text.bytes()).take_while(|(a, b)| a == b).count();
    let suffix = old_text.bytes().rev().zip(text.bytes().rev()).take_while(|(a, b)| a == b).count().min(old_text.len().min(text.len()) - prefix);
    let shift = text.len() as isize - old_text.len() as isize;
    let to_old = |at: usize| -> Option<usize> {
        if at < prefix {
            Some(at)
        } else if at >= text.len() - suffix {
            Some((at as isize - shift) as usize)
        } else {
            None
        }
    };
    let breaks: Vec<usize> = p.starts[1..]
        .iter()
        .filter_map(|&s| {
            if s <= prefix {
                Some(s)
            } else if s >= old_text.len() - suffix {
                Some((s as isize + shift) as usize)
            } else {
                None
            }
        })
        .collect();

    // The new text's segments.
    let mut segs: Vec<Seg> = Vec::new();
    let mut impossible = Vec::new();
    let mut from = 0;
    for (at, _) in unicode_linebreak::linebreaks(text) {
        let piece = &text[from..at];
        let hard_break = piece.ends_with('\n');
        let piece_no_nl = piece.strip_suffix('\n').unwrap_or(piece);
        let body = piece_no_nl.trim_end_matches(' ');
        let spaces = piece_no_nl.len() - body.len();
        let space_at = from + body.len();
        let soft = body.ends_with(SOFT);
        let drawn: String = body.chars().filter(|&c| c != SOFT).collect();
        let mut glyphs = Vec::new();
        let (mut width, mut count) = (0.0, 0);
        let mut part_at = from;
        for part in body.split(SOFT) {
            let here = part_at;
            part_at += part.len() + SOFT.len_utf8();
            if part.is_empty() {
                continue;
            }
            // (Its whole extent kept by the edit: the old word there, as it was there.)
            let kept = to_old(here).zip(to_old(here + part.len() - 1)).filter(|(a, b)| b + 1 - a == part.len()).and_then(|(a, _)| p.at_old.get(&a)).filter(|m| m.0.iter().map(|p| p.1.ch.as_str()).collect::<String>() == part);
            if let Some((pieces, x, c)) = kept {
                glyphs.extend(pieces.iter().map(|(s, p)| (*s, Set::Own, p.clone())));
                (width, count) = (width + x, count + c);
                continue;
            }
            // In its styles: each stretch of one set alone.
            let mut i = 0;
            while i < part.len() {
                let st = by[here + i];
                let len = part[i..].char_indices().find(|(k, _)| by[here + i + k] != st).map_or(part.len() - i, |(k, _)| k);
                match set(sources, &mut glyphs, &part[i..i + len], st) {
                    Ok((x, c)) => (width, count) = (width + x, count + c),
                    Err(c) => impossible.push(c),
                }
                i += len;
            }
        }
        let last_style = by.get(space_at.saturating_sub(1).max(from)).or_else(|| by.last()).copied().unwrap_or(0);
        let hyphen = if soft {
            let mut g = Vec::new();
            match set(sources, &mut g, "-", last_style) {
                Ok((x, _)) => Some((g, x)),
                Err(c) => {
                    impossible.push(c);
                    None
                }
            }
        } else {
            None
        };
        // Of the last glyph's advance (text space), what TeX's microtype hangs: 0.7 of it at most.
        let hang = match glyphs.last() {
            Some((st, Set::Own, p)) if p.ch.chars().all(|c| past(c, 0.0, 1.0) > 0.0) => match &p.kind {
                Kind::Code(b) => 0.7 * width_in(&faces[*st].info, b) * size * th,
                Kind::Gap(_) => 0.0,
            },
            _ => 0.0,
        };
        let space_style = if spaces > 0 { by[space_at] } else { last_style };
        let bytes = (from..space_at).filter(|&i| text.is_char_boundary(i) && !text[i..].starts_with(SOFT)).collect();
        let soft = soft.then(|| space_at - SOFT.len_utf8());
        segs.push(Seg { glyphs, width, count, hyphen, spaces, space_style, space_at, hard_break, end: at, bytes, soft, text: drawn, hang });
        from = at;
    }
    // A trailing explicit newline starts an empty line below (so preview shows the caret there).
    if text.ends_with('\n') {
        let style = by.last().copied().unwrap_or(0);
        segs.push(Seg { glyphs: Vec::new(), width: 0.0, count: 0, hyphen: None, spaces: 0, space_style: style, space_at: text.len(), hard_break: false, end: text.len(), bytes: Vec::new(), soft: None, text: String::new(), hang: 0.0 });
    }
    if !impossible.is_empty() {
        return Err(unsettable(&mut impossible));
    }
    // Spacing: the natural word space (the font's space glyph, else the last line's own when
    // it ends short of the margin, else the tightest line's), and the least and most the block's
    // lines are spaced.
    let justified = p.align == Align::Justified;
    let edge = p.edge();
    let ends_short = (old[n - 1].right - edge).abs() > tol;
    // Each line's character and word spacing (its first run's), and how lines spaced out to the
    // margin did it: the spacing the lines but the last differ in.
    let tcs: Vec<f64> = old.iter().map(|l| p.shows[l.runs[0]].tc).collect();
    let tws: Vec<f64> = old.iter().map(|l| p.shows[l.runs[0]].tw).collect();
    let body = n.saturating_sub(1).max(1);
    let differ = |v: &[f64]| v[..body].iter().copied().fold(f64::MIN, f64::max) - v[..body].iter().copied().fold(f64::MAX, f64::min) > 1e-3 * size;
    let fill = if !justified {
        Fill::Adjust
    } else if tw_applies && differ(&tws) {
        Fill::Words
    } else if differ(&tcs) {
        Fill::Chars
    } else {
        Fill::Adjust
    };
    // Natural spacing: the last line's when it ends short (it wasn't spaced out), else the
    // lines' most usual.
    let (tc0, tw0) = if ends_short { (tcs[n - 1], tws[n - 1]) } else { (median(tcs.clone()).unwrap_or(0.0), median(tws.clone()).unwrap_or(0.0)) };
    let (tc_lo, tc_hi) = (tcs[..body].iter().copied().fold(f64::MAX, f64::min).min(tc0), tcs[..body].iter().copied().fold(f64::MIN, f64::max).max(tc0));
    let medians: Vec<f64> = p.gaps.iter().filter_map(|g| median(g.clone())).collect();
    let natural = space_at(tc0, tw0).or_else(|| ends_short.then(|| median(p.gaps[n - 1].clone())).flatten()).or_else(|| medians.iter().copied().reduce(f64::min)).unwrap_or(0.3 * size * th);
    let inner = &medians[..medians.len().saturating_sub(1).max(1).min(medians.len())];
    let least = inner.iter().copied().fold(natural, f64::min);
    let most = inner.iter().copied().fold(1.5 * natural, f64::max);

    // Where each line starts and how wide it may be.
    let body_left = p.body_left();
    let centre = (old.iter().map(|l| l.left).fold(f64::MAX, f64::min) + edge) / 2.0;
    // Where line `k` starts (page space) and how wide it may be (text space).
    let room = |k: usize| -> (f64, f64) {
        let left = if k < n { old[k].left } else { body_left };
        let width = match p.align {
            Align::Right | Align::Center => edge - old.iter().map(|l| l.left).fold(f64::MAX, f64::min),
            _ => edge - left,
        };
        (left, width / scale_of(k))
    };
    // A line's words' advance set with character spacing `tc`, how many glyphs and word spaces
    // it has, and whether it fits `width` with its spaces `space` wide.
    let glyphs_in = |r: &Range<usize>| -> usize { segs[r.clone()].iter().map(|s| s.count).sum::<usize>() + segs[r.end - 1].hyphen.as_ref().map_or(0, |h| h.0.len()) };
    let content = |r: &Range<usize>, tc: f64| -> f64 { segs[r.clone()].iter().map(|s| s.width).sum::<f64>() + segs[r.end - 1].hyphen.as_ref().map_or(0.0, |h| h.1) + tc * th * glyphs_in(r) as f64 };
    let gaps = |r: &Range<usize>| -> usize { segs[r.start..r.end - 1].iter().map(|s| s.spaces.min(1)).sum() };
    // (A line broken at a soft hyphen hangs the hyphen drawn there.)
    let hang = |s: &Seg| s.hyphen.as_ref().map_or(s.hang, |h| 0.7 * h.1);
    let fits_at = |r: &Range<usize>, tc: f64, space: f64, width: f64| content(r, tc) + gaps(r) as f64 * space <= width + tol / scale_of(0) + hang(&segs[r.end - 1]);
    // Line `k`'s own spacing, but what it was spread to the margin by (the old line's, where
    // there was one; else natural).
    let own = |k: usize| -> (f64, f64) {
        match (k < n, fill) {
            (false, _) => (tc0, tw0),
            (true, Fill::Words) => (tcs[k], tw0),
            (true, Fill::Chars) => (tc0, tws[k]),
            (true, Fill::Adjust) => (tcs[k], tws[k]),
        }
    };
    let natural_at = |k: usize| space_at(own(k).0, own(k).1).unwrap_or(natural);
    // Fits spaced as tightly as the block's lines are: their least word space, or (spaced out
    // between letters) their least character spacing.
    let fits = |r: &Range<usize>, k: usize, width: f64| match fill {
        Fill::Chars => fits_at(r, tc_lo, space_at(tc_lo, own(k).1).unwrap_or(natural), width),
        _ if justified => fits_at(r, own(k).0, least, width),
        _ => fits_at(r, own(k).0, natural_at(k), width),
    };
    // The character spacing that brings line `k` to `width` with natural word spaces.
    let tc_for = |r: &Range<usize>, k: usize, width: f64| (width - content(r, 0.0) - gaps(r) as f64 * space_at(0.0, own(k).1).unwrap_or(natural)) / (th * (glyphs_in(r) + gaps(r)) as f64);

    // One line at a time.
    let mut new: Vec<(Range<usize>, f64, f64, f64, f64)> = Vec::new();
    let mut i = 0;
    while i < segs.len() {
        let k = new.len();
        let (left, width) = room(k);
        let mut j = i + 1;
        while j < segs.len() && !segs[j - 1].hard_break && fits(&(i..j + 1), k, width) {
            j += 1;
        }
        // Where this line broke, if the text still breaks there: kept while it fits, and (a
        // justified line) isn't spaced wider than the block's widest, or (ragged) the next word
        // still wouldn't fit.
        let start = if i == 0 { 0 } else { segs[i - 1].end };
        if let Some(o) = breaks.iter().find(|&&x| x > start).and_then(|&x| segs.iter().position(|s| s.end == x)).map(|o| o + 1)
            && o > i
            && !segs[i..o - 1].iter().any(|s| s.hard_break)
            && fits(&(i..o), k, width)
        {
            let r = i..o;
            let keep = if o == segs.len() || segs[o - 1].hard_break {
                true
            } else if fill == Fill::Chars {
                tc_for(&r, k, width) <= tc_hi + 0.02 * size
            } else if justified {
                gaps(&r) > 0 && (width - content(&r, own(k).0)) / gaps(&r) as f64 <= most
            } else {
                !fits(&(i..o + 1), k, width)
            };
            if keep {
                j = o;
            }
        }
        let r = i..j;
        let hard = segs[r.end - 1].hard_break;
        let last = j == segs.len() || hard;
        let spread = justified && (gaps(&r) > 0 || fill == Fill::Chars) && (!last || (!hard && !ends_short));
        // The line's spacing: natural, or spread to the margin the producer's way.
        let (tc, tw) = own(k);
        let (tc, tw, space) = match fill {
            _ if !spread => (tc, tw, natural_at(k)),
            Fill::Chars => {
                let tc = tc_for(&r, k, width).max(tc_lo);
                (tc, tw, space_at(tc, tw).unwrap_or(natural))
            }
            Fill::Words => {
                let space = ((width - content(&r, tc)) / gaps(&r) as f64).max(least);
                (tc, space / th - space_at(tc, 0.0).unwrap_or(0.0) / th, space)
            }
            Fill::Adjust => (tc, tw, ((width - content(&r, tc)) / gaps(&r) as f64).max(least)),
        };
        let set_width = (content(&r, tc) + gaps(&r) as f64 * space) * scale_of(k);
        let x = match p.align {
            Align::Right => edge - set_width,
            Align::Center => centre - set_width / 2.0,
            _ => left,
        };
        new.push((r, x, space, tc, tw));
        i = j;
    }

    // Each new line's text as it reads, and whether it's the old line of its number.
    let drawn = |r: &Range<usize>| -> String {
        let mut s = String::new();
        for (q, seg) in segs[r.clone()].iter().enumerate() {
            s.push_str(&seg.text);
            if r.start + q + 1 < r.end && seg.spaces > 0 {
                s.push(' ');
            }
        }
        if segs[r.end - 1].hyphen.is_some() {
            s.push('-');
        }
        s
    };
    let last_new = new.len() - 1;
    let same = |k: usize| !p.anew && p.fit == 1.0 && k < n && k < new.len() && !(justified && segs[new[k].0.end - 1].hard_break && k < n - 1) && drawn(&new[k].0) == old[k].text && (k == last_new) == (k == n - 1) && (new[k].1 - old[k].left).abs() <= 0.01;
    // Set from the first line that isn't the old one to the last; up to where the rest are.
    let total = n.max(new.len());
    let first = (0..total).find(|&k| !same(k)).unwrap_or(total);
    let stop = (first + 1..total).find(|&k| (k..total).all(same)).unwrap_or(total);

    let mut area = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    let mut grow = |r: [f64; 4]| area = [area[0].min(r[0]), area[1].min(r[1]), area[2].max(r[2]), area[3].max(r[3])];
    let (ascent, descent) = (faces[0].info.ascent * em, faces[0].info.descent * em);
    for l in old.iter().take(stop.min(n)).skip(first) {
        for &ri in &l.runs {
            grow(p.shows[ri].rect);
        }
    }
    let mut lines = Vec::new();
    for (k, (r, x, space, tc, tw)) in new.iter().enumerate() {
        let baseline = if k < n { old[k].baseline } else { old[n - 1].baseline + (k + 1 - n) as f64 * p.leading };
        let width = (content(r, *tc) + gaps(r) as f64 * space) * scale_of(k);
        let set = (first..stop).contains(&k);
        // A line set anew: its glyphs segment by segment, the space between words as wide as the
        // line's spacing wants (a TJ adjustment after the space glyph, or the word space itself).
        let mut grouped: Vec<(usize, Set, Vec<Piece>)> = Vec::new();
        if set {
            grow([*x, baseline - ascent, x + width.max(1.0), baseline - descent]);
            let mut pieces: Vec<Styled> = Vec::new();
            for (q, seg) in segs[r.clone()].iter().enumerate() {
                pieces.extend(seg.glyphs.iter().cloned());
                if r.start + q + 1 == r.end {
                    if let Some((h, _)) = &seg.hyphen {
                        pieces.extend(h.iter().cloned());
                    }
                } else if seg.spaces > 0 {
                    let st = seg.space_style;
                    match &space_codes[st] {
                        Some(code) => {
                            pieces.push((st, Set::Own, Piece { ch: " ".into(), kind: Kind::Code(code.clone()), pre: 0.0, x: 0.0, kept_font: None }));
                            let extra = space - space_in(st, *tc, *tw).unwrap_or(0.0);
                            if extra.abs() > 1e-6 {
                                pieces.push((st, Set::Own, Piece { ch: String::new(), kind: Kind::Gap(-extra * 1000.0 / (size * th)), pre: 0.0, x: 0.0, kept_font: None }));
                            }
                        }
                        None => pieces.push((st, Set::Own, Piece { ch: " ".into(), kind: Kind::Gap(-space * 1000.0 / (size * th)), pre: 0.0, x: 0.0, kept_font: None })),
                    }
                }
            }
            for (st, s, piece) in pieces {
                match grouped.last_mut() {
                    Some((y, x, v)) if *y == st && *x == s => v.push(piece),
                    _ => grouped.push((st, s, vec![piece])),
                }
            }
        }
        let mut bytes = Vec::new();
        for (q, seg) in segs[r.clone()].iter().enumerate() {
            bytes.extend(&seg.bytes);
            if r.start + q + 1 < r.end && seg.spaces > 0 {
                bytes.push(seg.space_at);
            }
        }
        bytes.extend(segs[r.end - 1].hyphen.as_ref().and(segs[r.end - 1].soft));
        let hard_break = segs[r.end - 1].hard_break;
        lines.push(Line { k, baseline, x: *x, tc: *tc, tw: *tw, text: drawn(r), bytes, hard_break, set, segs: grouped });
    }
    let gone = (first..stop).filter(|&k| k >= new.len() && k < n).collect();
    let below = new.len().saturating_sub(n) as f64 * p.leading;
    Ok((Lay { lines, gone, area }, below))
}

/// Text as a paragraph edit sets it: tabs as spaces, spaces in a row as one per line, explicit
/// line breaks (`'\n'`) kept; empty throughout is refused. When `keep_trailing_empty` is false
/// (on commit), stray blank lines at the end are dropped.
fn normalized(text: &str, keep_trailing_empty: bool) -> Result<String> {
    let unix = text.replace("\r\n", "\n").replace('\r', "\n").replace('\t', " ");
    let mut lines: Vec<String> = unix.split('\n').map(|l| spaced(l).trim().to_string()).collect();
    if !keep_trailing_empty {
        while lines.last().is_some_and(String::is_empty) {
            lines.pop();
        }
    }
    if lines.iter().all(String::is_empty) {
        return Err(invalid("A paragraph can't be emptied this way: delete its text instead."));
    }
    Ok(lines.join("\n"))
}

/// The refusal of a paragraph that would grow into what's below it.
/// How a paragraph growing makes room ([`Prep::make_room`]): the runs below it it moves down, or
/// why it can't (it doesn't fit).
enum Room {
    Made(Vec<usize>),
    Short(&'static str),
}

/// What [`edit_block_with`] did: what it set, each line set anew's baseline and text as it reads,
/// and the area it drew in.
#[derive(Default)]
struct Done {
    setting: Setting,
    expect: Vec<(f64, String)>,
    area: [f64; 4],
    /// The runs below it moved down, and the annotations marking them: each one's text, or
    /// object, and where it now is.
    moved: Vec<(String, [f64; 4])>,
    annots: Vec<(Ref, [f64; 4])>,
    /// The annotations on the lines it set anew: each one's quads now, or none (gone).
    marks: Vec<(Ref, Option<Vec<[f64; 4]>>)>,
    /// The block's leading; how far up its last line came (page space), and its lines now.
    leading: f64,
    gap: f64,
    now: Vec<[f64; 4]>,
    /// Let to overlap what's below it: the page's other runs, which it may be set over (each's
    /// text, and its box in hundredths of a point).
    over: Vec<(String, [i64; 4])>,
}

/// Set block `lines` (its lines' boxes, [`super::blocks`]) on page `page` to `text` as a paragraph,
/// checked as a line's edit is ([`super::verify`]): undone, and the error says why, when it
/// doesn't read back as typed, draws a glyph its font hasn't, or changes the page outside it.
pub fn edit_block(d: &mut EditDoc, page: usize, lines: &[[f64; 4]], text: &str, grow: Grow) -> Result<Setting> {
    let before = d.clone();
    let done = edit_block_with(d, page, lines, text, Search::Full, grow)?;
    if let Err(e) = check_block(&before, d, page, &done) {
        *d = before;
        return Err(e);
    }
    let mut setting = done.setting;
    // A line or more of space left below it: closing it up offered, where that can be done.
    if done.gap >= done.leading - 0.01 && close_up(&mut d.clone(), page, &done.now, done.gap, done.leading).is_ok() {
        setting.close_up = Some(CloseUp { lines: done.now, by: done.gap, leading: done.leading });
    }
    Ok(setting)
}

/// Close up the space an edit left below block `lines` of page `page` (its lines `leading` apart, as
/// they were before: it may be one now): the text below it a paragraph growing `by` (page space)
/// would move down ([`Prep::push`]) pulled up that far, and the
/// annotations marking it with it, as one edit checked as a paragraph's is. Refused, saying why,
/// where there's none, it would run into the block, or it'd part text from what it
/// belongs to: a caption or a signature line's label from the picture or rule set close below it,
/// a form field's label from the field.
pub fn close_up(d: &mut EditDoc, page: usize, lines: &[[f64; 4]], by: f64, leading: f64) -> Result<()> {
    let before = d.clone();
    let done = close_up_with(d, page, lines, by, leading)?;
    if let Err(e) = check_block(&before, d, page, &done) {
        *d = before;
        return Err(e);
    }
    Ok(())
}

/// [`close_up`] unchecked.
fn close_up_with(d: &mut EditDoc, page: usize, lines: &[[f64; 4]], by: f64, leading: f64) -> Result<Done> {
    if by.is_nan() || by <= 0.0 || leading.is_nan() || leading <= 0.0 {
        return Err(invalid("There's no space below it to close up."));
    }
    // (As it's set doesn't matter here, only where: what's left of a paragraph may not be one.)
    let mut b = blocks(d, page, &[lines.to_vec()])?.pop().filter(|b| !b.lines.is_empty()).ok_or_else(|| invalid("there's no such block of text on the page"))?;
    b.leading = leading;
    let (content, pid, edits, done, carry, shift) = {
        let cache = FontCache::new();
        let mut faces = HashMap::new();
        let w = walk(d, page, &cache, &mut faces)?;
        let p = Prep::new(d, page, &w, &b)?;
        let (pulled, _, stop) = p.chain(d, page, p.bottom + by)?;
        // (Of the runs that draw something: one of spaces alone, as a line's end left, draws nothing.)
        let inked: Vec<usize> = pulled.iter().copied().filter(|&i| p.under[i].0.pieces.iter().any(|x| !x.ch.trim().is_empty())).collect();
        let baseline = |i: usize| p.under[i].0.glyphs.first().map_or(p.under[i].0.rect[3], |g| (g.1 * Point::ZERO).y);
        let Some(first) = inked.iter().map(|&i| baseline(i)).reduce(f64::min) else {
            return Err(invalid("There's no text below it to close up."));
        };
        // (As near as it was before the edit: a list may follow a little nearer than a line, never
        // much, unless what's asked for is more than the edit left.)
        if first - by < p.old[p.old.len() - 1].baseline + 0.8 * p.leading {
            return Err(invalid("Closing up that far would run the text below it into it."));
        }
        let last = inked.iter().map(|&i| p.under[i].0.rect[3]).fold(f64::MIN, f64::max);
        if stop.is_some_and(|y| y - last < p.leading) {
            return Err(invalid("The text below it is set close to a picture or rule below it (a caption, a signature line's label): closing up would part them."));
        }
        let carried = p.anchored(&pulled)?;
        let edits = push_edits(&w, &p, &pulled, -by)?;
        let mut area = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        let Moves { runs: moved, annots, carry, shift } = moves(&p, &pulled, &carried, -by, &mut area);
        ((w.content, w.spans, w.parts), w.pid, edits, Done { moved, annots, area, leading: p.leading, ..Done::default() }, carry, shift)
    };
    let setting = write_set(d, content, pid, Vec::new(), edits)?;
    for a in &carry {
        super::super::crop::move_annot(d, a, &shift);
    }
    Ok(Done { setting, ..done })
}

/// Runs below a block moved, and the annotations marking them with them ([`moves`]): each run's text
/// and where it'll be, each annotation's object and where it'll be, the objects to move (their
/// popups too) and by what (user space).
struct Moves {
    runs: Vec<(String, [f64; 4])>,
    annots: Vec<(Ref, [f64; 4])>,
    carry: Vec<Obj>,
    shift: Affine,
}

/// Runs `pushed` below block `p` moved `dy` down (page space), and the annotations `carried` with
/// them ([`Moves`]); `area` grown over where they were and where they'll be.
fn moves(p: &Prep, pushed: &[usize], carried: &[usize], dy: f64, area: &mut [f64; 4]) -> Moves {
    let mut grow = |r: [f64; 4]| *area = [area[0].min(r[0]), area[1].min(r[1].min(r[1] + dy)), area[2].max(r[2]), area[3].max(r[3].max(r[3] + dy))];
    let mut moved = Vec::new();
    for &i in pushed {
        let r = p.under[i].0.rect;
        grow(r);
        moved.push((p.under[i].0.pieces.iter().map(|x| x.ch.as_str()).collect(), [r[0], r[1] + dy, r[2], r[3] + dy]));
    }
    let mut annots = Vec::new();
    for &k in carried {
        let a = &p.annots[k];
        annots.extend(a.annot.as_ref().map(|r| (r, [a.rect[0], a.rect[1] + dy, a.rect[2], a.rect[3] + dy])));
        grow(a.rect);
    }
    let popups = carried.iter().filter_map(|&k| p.annots[k].popup.clone());
    let carry: Vec<Obj> = carried.iter().map(|&k| p.annots[k].annot.clone()).chain(popups).collect();
    Moves { runs: moved, annots, carry, shift: Affine::translate((p.to_user * Point::new(0.0, dy)) - (p.to_user * Point::ZERO)) }
}

/// A run as what it says and where (its box in hundredths of a point): one left as it was.
fn said(s: &Show) -> (String, [i64; 4]) {
    (s.pieces.iter().map(|p| p.ch.as_str()).collect(), s.rect.map(|v| (v * 100.0).round() as i64))
}

/// [`edit_block`] unchecked.
fn edit_block_with(d: &mut EditDoc, page: usize, lines: &[[f64; 4]], text: &str, search: Search, grow: Grow) -> Result<Done> {
    let b = gate(d, page, lines)?;
    let text = normalized(text, false)?;
    if let Grow::Fit(f) = grow
        && !(MIN_FIT - 1e-9..=1.0).contains(&f)
    {
        return Err(invalid("It can be set at most a tenth smaller to fit."));
    }
    let mut over = Vec::new();
    let (content, pid, takens, edits, expect, area, moved) = {
        let cache = FontCache::new();
        let mut faces = HashMap::new();
        let w = walk(d, page, &cache, &mut faces)?;
        let mut p = Prep::new(d, page, &w, &b)?;
        if let Grow::Fit(f) = grow {
            p = p.scaled(f);
        }
        let faces = p.faces(d, &cache);
        let by = p.styles_of(&text);
        let mut sources = p.sources_for(d, page, &cache, &faces, &text, &by, search);
        let (lay, below) = lay(&p, d, &faces, &mut sources, &text)?;
        // (Let to overlap what's below it: never off the page.)
        let pushed = match (grow, p.make_room(d, page, below)?) {
            (_, Room::Made(v)) => v,
            (Grow::Overlap, Room::Short(_)) if lay.area[3] <= p.height => {
                let mine: HashSet<usize> = p.shows.iter().map(|s| s.op).collect();
                over = w.shows.iter().filter(|s| !mine.contains(&s.op)).map(said).collect();
                Vec::new()
            }
            (Grow::Overlap, Room::Short(_)) => return Err(invalid("It doesn't fit: it would run off the page.")),
            (_, Room::Short(why)) => return Err(invalid(why)),
        };
        let carried = p.anchored(&pushed)?;
        let remarked = remarks(&p, &faces, &mut sources, &lay, &text)?;
        let mut edits = emit(&p, &w, &faces, &mut sources, &lay)?;
        edits.extend(push_edits(&w, &p, &pushed, below)?);
        edits.sort_by_key(|(r, _)| (r.start, r.end));
        let mut expect: Vec<(f64, String)> = lay.lines.iter().filter(|l| l.set).map(|l| (l.baseline, l.text.clone())).collect();
        expect.extend(lay.gone.iter().map(|&k| (p.old[k].baseline, String::new())));
        // The area drawn in, the text moved down too (where it was and where it is), and the
        // annotations marking it with it.
        let mut area = lay.area;
        let Moves { runs: moved, annots, carry, shift } = moves(&p, &pushed, &carried, below, &mut area);
        // How far up its last line came (the space that leaves below it can close up), and its lines.
        let n = p.old.len();
        let gap = if lay.lines.len() < n { lay.lines.last().map_or(0.0, |l| p.old[n - 1].baseline - l.baseline) } else { 0.0 };
        let (x0, x1) = lines.iter().fold((f64::MAX, f64::MIN), |(a, b), r| (a.min(r[0]), b.max(r[2])));
        let now: Vec<[f64; 4]> = lines[..lay.lines.len().min(n)].iter().map(|r| [x0, r[1], x1, r[3]]).collect();
        // The annotations on the lines set anew: where each will be (its quads, or gone).
        let mut marks: Vec<(Ref, Option<Vec<[f64; 4]>>)> = Vec::new();
        for rm in &remarked {
            let (k, q) = match rm {
                Remark::Quads(k, q) => (*k, Some(q.clone())),
                Remark::Gone(k) => (*k, None),
                Remark::Moved(k, dv) => {
                    let r = p.annots[*k].rect;
                    (*k, Some(vec![[r[0] + dv[0], r[1] + dv[1], r[2] + dv[0], r[3] + dv[1]]]))
                }
            };
            // (Its old place and its new one may draw differently: an appearance moves or goes.)
            let was = p.annots[k].rect;
            for b in q.iter().flatten().chain([&was]) {
                area = [area[0].min(b[0]), area[1].min(b[1]), area[2].max(b[2]), area[3].max(b[3])];
            }
            if let Some(r) = p.annots[k].annot.as_ref() {
                marks.push((r, q));
            }
        }
        let plan: Vec<(Remark, Anchor, bool)> = remarked
            .into_iter()
            .map(|rm| {
                let k = match &rm {
                    Remark::Quads(k, _) | Remark::Gone(k) | Remark::Moved(k, _) => *k,
                };
                let quadded = p.inside.iter().find(|i| i.anchor == k).is_some_and(|i| i.quadded);
                let a = &p.annots[k];
                (rm, Anchor { annot: a.annot.clone(), popup: a.popup.clone(), rect: a.rect, points: Vec::new(), quads: Vec::new(), quadded, subtype: a.subtype.clone(), markup: a.markup.clone(), changed: a.changed.clone() }, quadded)
            })
            .collect();
        let to_user = p.to_user;
        ((w.content, w.spans, w.parts), w.pid, sources.into_iter().map(|s| s.taken()).collect::<Vec<_>>(), edits, expect, area, (moved, annots, carry, shift, marks, plan, p, to_user, gap, now))
    };
    let (moved, annots, carry, shift, marks, plan, p, to_user, gap, now) = moved;
    let leading = p.leading;
    // Nothing to set (the text as it was): nothing written.
    if edits.is_empty() {
        let mut setting = Setting::default();
        for t in takens {
            setting.fallbacks.extend(t.setting.fallbacks);
        }
        return Ok(Done { setting, expect, area, moved, annots, marks, leading, gap, now, over });
    }
    let setting = write_set(d, content, pid, takens, edits)?;
    for a in &carry {
        super::super::crop::move_annot(d, a, &shift);
    }
    for (rm, a, quadded) in &plan {
        match rm {
            Remark::Quads(_, q) => requad(d, page, &p, a, q, *quadded)?,
            Remark::Gone(_) => {
                if let Some(r) = a.annot.as_ref() {
                    super::super::annots::delete(d, &[(page, r)])?;
                }
            }
            Remark::Moved(_, dv) => {
                let by = Affine::translate((to_user * Point::new(dv[0], dv[1])) - (to_user * Point::ZERO));
                super::super::crop::move_annot(d, &a.annot, &by);
                if let Some(pp) = &a.popup {
                    super::super::crop::move_annot(d, pp, &by);
                }
            }
        }
    }
    Ok(Done { setting, expect, area, moved, annots, marks, leading, gap, now, over })
}

/// A line's segments by style: stretches of one style, each its segments by what they're set in.
fn by_style(segs: &[(usize, Set, Vec<Piece>)]) -> Vec<Stretch> {
    let mut out: Vec<Stretch> = Vec::new();
    for (st, set, pieces) in segs {
        match out.last_mut() {
            Some((s, v)) if s == st => v.push((*set, pieces.clone())),
            _ => out.push((*st, vec![(*set, pieces.clone())])),
        }
    }
    out
}

/// The operators that draw `lay`'s lines set anew in block `p` (walked: `w`): each at its old
/// line's first run, that line's other runs taken out; lines past the old last after its last run;
/// the old lines it no longer has taken out. A line's words in another style than its run's are
/// set in their font and colour, switched to and back.
fn emit(p: &Prep, w: &Walk, faces: &[Face], sources: &mut [Sources], lay: &Lay) -> Result<Vec<(Range<usize>, Vec<Operation>)>> {
    let n = p.old.len();
    let mut edits: Vec<(Range<usize>, Vec<Operation>)> = Vec::new();
    for &k in &lay.gone {
        for &ri in &p.old[k].runs {
            let op = p.shows[ri].op;
            edits.push((op..op + 1, Vec::new()));
        }
    }
    for l in lay.lines.iter().filter(|l| l.set) {
        let k = l.k;
        let ai = if k < n { p.old[k].runs[0] } else { p.after() };
        let at = &p.shows[ai];
        if l.segs.is_empty() {
            if k < n {
                let mut keep = Vec::new();
                match w.ops[at.op].operator.as_str() {
                    "'" => keep.push(Operation::new("T*", vec![])),
                    "\"" => {
                        keep.push(Operation::new("Tw", vec![w.ops[at.op].operands.first().cloned().unwrap_or(Obj::Int(0))]));
                        keep.push(Operation::new("Tc", vec![w.ops[at.op].operands.get(1).cloned().unwrap_or(Obj::Int(0))]));
                        keep.push(Operation::new("T*", vec![]));
                    }
                    _ => {}
                }
                edits.push((at.op..at.op + 1, keep));
                for &ri in &p.old[k].runs[1..] {
                    let op = p.shows[ri].op;
                    edits.push((op..op + 1, Vec::new()));
                }
            }
            continue;
        }
        let mut ops = Vec::new();
        // Moved from where the operator would draw it: there and back, by its line's matrix.
        let origin = at.line * Point::ZERO;
        let (dx, dy) = (l.x - if k < n { at.origin.x } else { origin.x }, if k < n { 0.0 } else { l.baseline - origin.y });
        let back = |dx: f64, dy: f64| -> Option<(f64, f64)> {
            let m = at.line.as_coeffs();
            let det = m[0] * m[3] - m[1] * m[2];
            (det.abs() > 1e-12).then(|| ((m[3] * dx - m[2] * dy) / det, (m[0] * dy - m[1] * dx) / det))
        };
        // (From the line's own start: Td sets the text matrix to the line matrix moved.)
        let td = if dx.abs() > 0.01 || dy.abs() > 0.01 { back(if k < n { l.x - origin.x } else { dx }, if k < n { 0.0 } else { dy }) } else { None };
        if let Some((tx, ty)) = td {
            ops.push(Operation::new("Td", vec![super::super::real(tx), super::super::real(ty)]));
        }
        let op = if k < n { w.ops[at.op].clone() } else { Operation::new("TJ", vec![]) };
        // Set with the line's own character and word spacing, the operator's put back after.
        let home = p.style_of[ai];
        let tw_applies = faces[home].inverse().get(&' ').is_some_and(|b| !faces[home].info.two_byte && b.as_slice() == [32]);
        let (mut set, mut reset) = (Vec::new(), Vec::new());
        if (l.tc - at.tc).abs() > 1e-6 {
            set.push(Operation::new("Tc", vec![super::super::real(l.tc)]));
            reset.push(Operation::new("Tc", vec![super::super::real(at.tc)]));
        }
        if tw_applies && (l.tw - at.tw).abs() > 1e-6 {
            set.push(Operation::new("Tw", vec![super::super::real(l.tw)]));
            reset.push(Operation::new("Tw", vec![super::super::real(at.tw)]));
        }
        // Each stretch in its style: its font and colour switched to, the run's put back after.
        let switch = |ops: &mut Vec<Operation>, from: usize, to: usize| {
            let (a, b) = (&p.shows[p.styles[from].show], &p.shows[p.styles[to].show]);
            if a.font != b.font {
                ops.push(Operation::new("Tf", vec![Obj::Name(b.font.clone()), Obj::from(b.size)]));
            }
            if a.color != b.color
                && let Some(c) = &b.fill_op
            {
                ops.push(c.clone());
            }
        };
        // (Set smaller to fit: its size so, the operator's put back after.)
        if p.fit != 1.0 {
            ops.push(Operation::new("Tf", vec![Obj::Name(at.font.clone()), Obj::from(at.size)]));
        }
        let stretches = by_style(&l.segs);
        let mut cur = home;
        let last = stretches.len().saturating_sub(1);
        for (j, (st, segs)) in stretches.iter().enumerate() {
            switch(&mut ops, cur, *st);
            cur = *st;
            let first = if j == 0 { op.clone() } else { Operation::new("TJ", vec![]) };
            let shown = &p.shows[p.styles[*st].show];
            ops.extend(sources[*st].emit(shown, &first, segs, 0.0, if j == 0 { &set } else { &[] }, if j == last { &reset } else { &[] })?);
        }
        switch(&mut ops, cur, home);
        if p.fit != 1.0 {
            ops.push(Operation::new("Tf", vec![Obj::Name(at.font.clone()), Obj::from(at.size / p.fit)]));
        }
        if let Some((tx, ty)) = td {
            ops.push(Operation::new("Td", vec![super::super::real(-tx), super::super::real(-ty)]));
        }
        if k < n {
            edits.push((at.op..at.op + 1, ops));
            for &ri in &p.old[k].runs[1..] {
                let op = p.shows[ri].op;
                edits.push((op..op + 1, Vec::new()));
            }
        } else {
            let after = at.op + 1;
            match edits.iter_mut().find(|(r, o)| r.start == after && r.end == after && !o.is_empty()) {
                Some((_, o)) => o.extend(ops),
                None => edits.push((after..after, ops)),
            }
        }
    }
    edits.sort_by_key(|(r, _)| (r.start, r.end));
    Ok(edits)
}

/// Where each character of line `l` (as [`lay`] set it) is drawn along it (page x, from where it
/// starts to where the next does): as the operators written for it draw it, or as it was.
fn char_xs(p: &Prep, faces: &[Face], sources: &mut [Sources], l: &Line) -> Result<Vec<[f64; 2]>> {
    if !l.set {
        return Ok(p.old[l.k].xs.clone());
    }
    let n = p.old.len();
    let s = if l.k < n { &p.shows[p.old[l.k].runs[0]] } else { &p.shows[p.after()] };
    let mut pen = Pen::of(s, l.x, l.baseline);
    (pen.along, pen.tc, pen.tw) = (p.scales[l.k.min(n - 1)], l.tc, l.tw);
    let hinting = hayro_font::HintingCache::new();
    let (mut glyphs, mut at) = (Vec::new(), Vec::new());
    for (st, segs) in by_style(&l.segs) {
        let to = place(&pen, &segs, &faces[st], &[], &mut sources[st], 0.0, &hinting, &mut glyphs, &mut at)?;
        (pen.x, pen.y) = (to.x, to.y);
    }
    if at.len() != l.text.chars().count() {
        return Err(invalid("Where an annotation's characters went can't be told."));
    }
    Ok((0..at.len()).map(|i| [at[i].1.x, at.get(i + 1).map_or(pen.x, |n| n.1.x)]).collect())
}

/// Which characters of `old` an edit to `new` keeps, and where each went (a byte of each to a byte
/// of the other): a shortest edit script (Myers's), so text kept between two changes counts as
/// kept. None where it'd take more than a thousand insertions and deletions to tell.
fn kept(old: &str, new: &str) -> Option<BTreeMap<usize, usize>> {
    let a: Vec<(usize, char)> = old.char_indices().collect();
    let b: Vec<(usize, char)> = new.char_indices().collect();
    let head = a.iter().zip(&b).take_while(|(x, y)| x.1 == y.1).count();
    let tail = a[head..].iter().rev().zip(b[head..].iter().rev()).take_while(|(x, y)| x.1 == y.1).count();
    let (x, y) = (&a[head..a.len() - tail], &b[head..b.len() - tail]);
    let mut out: BTreeMap<usize, usize> = a[..head].iter().zip(&b[..head]).chain(a[a.len() - tail..].iter().zip(&b[b.len() - tail..])).map(|(p, q)| (p.0, q.0)).collect();
    let (n, m) = (x.len() as i32, y.len() as i32);
    // The furthest x reached on each diagonal k (x - y) with d edits, kept for each d (k in -d..=d).
    let mut v = vec![0i32; 2];
    let mut trace: Vec<Vec<i32>> = Vec::new();
    let end = 'search: {
        for d in 0..=(n + m).min(1000) {
            let at = |v: &[i32], k: i32| v[(k + d) as usize];
            let mut next = vec![0i32; 2 * d as usize + 1];
            for k in (-d..=d).step_by(2) {
                let down = k == -d || (k != d && at(&v, k - 1) < at(&v, k + 1));
                let mut i = if d == 0 { 0 } else if down { at(&v, k + 1) } else { at(&v, k - 1) + 1 };
                while i < n && i - k < m && x[i as usize].1 == y[(i - k) as usize].1 {
                    i += 1;
                }
                next[(k + d) as usize] = i;
                if i >= n && i - k >= m {
                    trace.push(next);
                    break 'search Some(d);
                }
            }
            trace.push(next.clone());
            // (Padded a place each side, for the next d's -d - 1 and d + 1.)
            v = std::iter::once(0).chain(next).chain(std::iter::once(0)).collect();
        }
        None
    }?;
    // Back from the end, the characters on each run of the diagonal kept.
    let (mut i, mut j) = (n, m);
    for d in (0..=end).rev() {
        let k = i - j;
        let (pi, pj) = if d == 0 {
            (0, 0)
        } else {
            let prev = &trace[d as usize - 1];
            let at = |k: i32| prev[(k + d - 1) as usize];
            let down = k == -d || (k != d && at(k - 1) < at(k + 1));
            let pk = if down { k + 1 } else { k - 1 };
            (at(pk), at(pk) - pk)
        };
        while i > pi && j > pj {
            (i, j) = (i - 1, j - 1);
            out.insert(x[i as usize].0, y[j as usize].0);
        }
        (i, j) = (pi, pj);
    }
    Some(out)
}

/// What edit `lay` (of block `p` to `text`) does to the annotations on the lines it sets anew
/// ([`Remark`]): each keeps the characters of its it kept, and what's typed strictly within it (not
/// at its ends); rebuilt one quad a line over them, or gone with them. Refused where what one marks
/// can't be told.
fn remarks(p: &Prep, faces: &[Face], sources: &mut [Sources], lay: &Lay, text: &str) -> Result<Vec<Remark>> {
    let n = p.old.len();
    let touched: HashSet<usize> = lay.lines.iter().filter(|l| l.set && l.k < n).map(|l| l.k).chain(lay.gone.iter().copied()).collect();
    let mine: Vec<&Inside> = p.inside.iter().filter(|i| i.lines.iter().any(|k| touched.contains(k))).collect();
    if mine.is_empty() {
        return Ok(Vec::new());
    }
    let old = &p.old_text;
    let to_new = kept(old, text).ok_or_else(|| invalid("So much of it changed that where its annotations' text went can't be told."))?;
    let xs: Vec<Vec<[f64; 2]>> = lay.lines.iter().map(|l| char_xs(p, faces, sources, l)).collect::<Result<_>>()?;
    let text_mark = |t: &[u8]| matches!(t, b"Link" | b"Highlight" | b"Underline" | b"StrikeOut" | b"Squiggly");
    let mut out = Vec::new();
    for ins in mine {
        let r = ins.marks.clone().map_err(invalid)?;
        // From the first of its characters kept to the last: what's typed between them too.
        let mut at = to_new.range(r.clone()).map(|(_, &b)| b);
        let (start, end) = match at.next() {
            Some(f) => {
                let l = at.next_back().unwrap_or(f);
                (f, l + text[l..].chars().next().map_or(1, char::len_utf8))
            }
            None => (text.len(), text.len()),
        };
        let a = &p.annots[ins.anchor];
        if !text_mark(&a.subtype) {
            // Moved as the character it's on moved (the nearest kept, that one gone).
            let Some(&(_, k0, x0)) = p.at_char.iter().find(|c| c.0 == r.start) else { continue };
            let goal = start.min(text.len().saturating_sub(1));
            let found = lay.lines.iter().enumerate().flat_map(|(li, l)| l.bytes.iter().enumerate().map(move |(ci, &b)| (li, ci, b))).find(|c| c.2 >= goal);
            if let Some((li, ci, _)) = found {
                out.push(Remark::Moved(ins.anchor, [xs[li][ci][0] - x0[0], lay.lines[li].baseline - p.old[k0].baseline]));
            }
            continue;
        }
        let mut quads = Vec::new();
        if start < end {
            for (li, l) in lay.lines.iter().enumerate() {
                // (A hyphen breaking a word drawn, its letter before's, as the producer had it.)
                let on = |b: usize| (b >= start && b < end && !text[b..].starts_with(char::is_whitespace)) || (b == end && text[b..].starts_with(SOFT));
                let span = l.bytes.iter().enumerate().filter(|(_, b)| on(**b)).map(|(ci, _)| xs[li][ci]).reduce(|a, b| [a[0].min(b[0]), a[1].max(b[1])]);
                if let Some(v) = span {
                    quads.push([v[0] + ins.pad[0], l.baseline + ins.band[0], v[1] + ins.pad[1], l.baseline + ins.band[1]]);
                }
            }
        }
        out.push(if quads.is_empty() { Remark::Gone(ins.anchor) } else { Remark::Quads(ins.anchor, quads) });
    }
    Ok(out)
}

/// Annotation `a` of block `p` (on page `page` of `d`) rebuilt over `quads` (page space): a text
/// mark the editor makes through it (its appearance drawn again), any other its box and quads set.
fn requad(d: &mut EditDoc, page: usize, p: &Prep, a: &Anchor, quads: &[[f64; 4]], quadded: bool) -> Result<()> {
    use super::super::annots::{Markup, Shape};
    let Some(r) = a.annot.as_ref() else { return Err(invalid("An annotation on it can't be changed.")) };
    if let Some(m) = &a.markup {
        let shape = match &m.shape {
            Shape::Highlight(_) => Some(Shape::Highlight(quads.to_vec())),
            Shape::Underline(_) => Some(Shape::Underline(quads.to_vec())),
            Shape::StrikeOut(_) => Some(Shape::StrikeOut(quads.to_vec())),
            _ => None,
        };
        if let Some(shape) = shape {
            let date = a.changed.clone().unwrap_or_else(|| super::super::annots::stamp().1);
            return super::super::annots::edit(d, page, r, &Markup { shape, ..m.clone() }, &date);
        }
    }
    let user = |x: f64, y: f64| {
        let q = p.to_user * Point::new(x, y);
        [q.x, q.y]
    };
    let mut ad = d.get_dict(r).ok_or_else(|| invalid("annotation object missing"))?;
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    let mut points = Vec::new();
    for q in quads {
        // Upper left, upper right, lower left, lower right, as producers write them.
        for c in [user(q[0], q[1]), user(q[2], q[1]), user(q[0], q[3]), user(q[2], q[3])] {
            (lo, hi) = ([lo[0].min(c[0]), lo[1].min(c[1])], [hi[0].max(c[0]), hi[1].max(c[1])]);
            points.extend([super::super::real(c[0]), super::super::real(c[1])]);
        }
    }
    ad.set("Rect", Obj::Array([lo[0], lo[1], hi[0], hi[1]].map(super::super::real).to_vec()));
    if quadded || quads.len() > 1 {
        ad.set("QuadPoints", Obj::Array(points));
    }
    d.set(r, Obj::Dict(ad));
    Ok(())
}

/// The operators moving runs below block `p` (`moved`: places among its `under`; walked: `w`) down
/// by `dy` (page space): each stretch of the content between two places text is positioned that
/// draws them, moved there and back (a Td pair). Refused where such a stretch draws text that
/// wouldn't move.
fn push_edits(w: &Walk, p: &Prep, moved: &[usize], dy: f64) -> Result<Vec<(Range<usize>, Vec<Operation>)>> {
    let places = |o: &str| matches!(o, "BT" | "ET" | "Td" | "TD" | "Tm" | "T*" | "'" | "\"");
    let shown = |o: &str| matches!(o, "'" | "\"");
    let moving: HashSet<usize> = moved.iter().map(|&i| p.under[i].0.op).collect();
    let drawing: HashSet<usize> = w.shows.iter().map(|s| s.op).collect();
    let mut stretches: std::collections::BTreeMap<usize, (usize, Affine)> = std::collections::BTreeMap::new();
    for &i in moved {
        let s = &p.under[i].0;
        let start = if shown(&w.ops[s.op].operator) { s.op } else { (0..s.op).rev().find(|&k| places(&w.ops[k].operator)).unwrap_or(0) };
        let end = (s.op + 1..w.ops.len()).find(|&k| places(&w.ops[k].operator)).unwrap_or(w.ops.len());
        let first = if start == s.op { s.op } else { start + 1 };
        if (first..end).any(|k| drawing.contains(&k) && !moving.contains(&k)) {
            return Err(invalid("Text below it shares a line with text that wouldn't move with it: it doesn't fit."));
        }
        stretches.entry(start).or_insert((end, s.line));
    }
    let mut out = Vec::new();
    for (start, (end, line)) in stretches {
        let m = line.as_coeffs();
        let det = m[0] * m[3] - m[1] * m[2];
        if det.abs() < 1e-12 {
            return Err(invalid("Text below it can't be moved."));
        }
        let (tx, ty) = (-m[2] * dy / det, m[0] * dy / det);
        let at = if shown(&w.ops[start].operator) { start } else { start + 1 };
        out.push((at..at, vec![Operation::new("Td", vec![super::super::real(tx), super::super::real(ty)])]));
        out.push((end..end, vec![Operation::new("Td", vec![super::super::real(-tx), super::super::real(-ty)])]));
    }
    Ok(out)
}

/// Block `p` (of page `page` of `d`) drawn as an edit to `text` would draw it, for a screen at
/// `scale`, in the fonts the session `loaded` (its styles'): the glyphs of the lines it sets anew
/// (each in its colour), and carets throughout.
pub(super) fn preview<'a>(p: &mut Prep, d: &'a EditDoc, page: usize, text: &str, scale: f64, search: Search, loaded: &super::editing::Loaded<'a>) -> Result<Preview> {
    let set_text = normalized(text, true)?;
    let (cache, faces, hinting) = (&loaded.cache, &loaded.faces, &loaded.hinting);
    let by = p.styles_of(&set_text);
    let mut sources = p.sources_for(d, page, cache, faces, &set_text, &by, search);
    let (lay, below) = lay(p, d, faces, &mut sources, &set_text)?;
    // Too long for the room it can make: drawn over what's below.
    let (pushed, overflow) = match p.make_room(d, page, below)? {
        Room::Made(v) => (v, false),
        Room::Short(_) => (Vec::new(), true),
    };
    p.anchored(&pushed)?;
    remarks(p, faces, &mut sources, &lay, &set_text)?;
    let n = p.old.len();
    let (mut glyphs, mut colors, mut drawn) = (Vec::new(), Vec::new(), Vec::new());
    let mut end = (p.old[0].left, p.old[0].baseline);
    for l in &lay.lines {
        if l.set {
            let s = if l.k < n { &p.shows[p.old[l.k].runs[0]] } else { &p.shows[p.after()] };
            let mut pen = Pen::of(s, l.x, l.baseline);
            (pen.along, pen.tc, pen.tw) = (p.scales[l.k.min(n - 1)], l.tc, l.tw);
            for (st, segs) in by_style(&l.segs) {
                let mut at = Vec::new();
                let before = glyphs.len();
                let to = place(&pen, &segs, &faces[st], &[], &mut sources[st], scale, hinting, &mut glyphs, &mut at)?;
                (pen.x, pen.y) = (to.x, to.y);
                colors.resize(glyphs.len().max(before), p.shows[p.styles[st].show].color);
                drawn.extend(at.into_iter().map(|(c, p)| (c, p.x, p.y)));
            }
            end = (pen.x, pen.y);
        } else {
            // A line as it was: its characters where they're drawn.
            for (piece, to, _) in line_pieces(&p.shows, &p.old[l.k].runs) {
                let k = piece.ch.chars().count().max(1);
                drawn.extend(piece.ch.chars().enumerate().map(|(i, c)| (c, piece.x + (to - piece.x) * i as f64 / k as f64, l.baseline)));
                end = (to, l.baseline);
            }
        }
        if l.hard_break {
            drawn.push(('\n', end.0, end.1));
        }
    }
    let (carets, baselines) = carets(text, &drawn, end);
    let mut rect = if lay.area[0].is_finite() { lay.area } else { [0.0; 4] };
    // The text below moved down, drawn where it goes.
    let mut fonts: HashMap<Vec<u8>, Face> = HashMap::new();
    for &i in &pushed {
        let (s, entry) = &p.under[i];
        let f = fonts.entry(s.font.clone()).or_insert_with(|| Face::load(d, cache, entry));
        for (code, m) in &s.glyphs {
            if let Some(path) = outline_at(f.font.as_ref(), f.written.as_ref(), *code, Affine::translate((0.0, below)) * *m, scale, hinting).filter(|p| !p.elements().is_empty()) {
                glyphs.push(path);
                colors.push(s.color);
            }
        }
        let r = s.rect;
        rect = [rect[0].min(r[0]), rect[1].min(r[1]), rect[2].max(r[2]), rect[3].max(r[3] + below)];
    }
    let mut setting = Setting::default();
    for s in sources {
        for f in s.setting.fallbacks {
            for c in f.chars {
                add_fallback(&mut setting.fallbacks, f.font.clone(), f.kind, c);
            }
        }
    }
    Ok(Preview { glyphs, colors, carets, baselines, rect, color: p.slot().color, setting, overflow })
}

/// What block `p`'s (of page `page` of `d`) edit's previews take first, done as editing starts so the
/// first keys typed are as quick as the rest: what growing needs found and kept (the text below it
/// and what stops that, or the blank space below), then the block set anew throughout once, its
/// text as it is, for nothing (its fonts' glyphs placed and hinted at `scale`, the layout's work).
pub(super) fn warmed_up<'a>(p: &mut Prep, d: &'a EditDoc, page: usize, scale: f64, loaded: &super::editing::Loaded<'a>) -> Result<()> {
    p.make_room(d, page, f64::MIN_POSITIVE)?;
    let mut q = p.clone();
    q.anew = true;
    let text = q.text().to_string();
    preview(&mut q, d, page, &text, scale, Search::Indexed, loaded).map(|_| ())
}

/// How much of its size block `p` (of page `page` of `d`, in the fonts the session `loaded`) needs
/// to be set at to fit `text` in the room it can make ([`Grow::Fit`]), and the type's size so
/// (page space): all of it where it fits as it is, else half a point smaller at a time, at most a
/// tenth; none where that's not enough.
pub(super) fn fit<'a>(p: &Prep, d: &'a EditDoc, page: usize, text: &str, search: Search, loaded: &super::editing::Loaded<'a>) -> Result<Option<(f64, f64)>> {
    let text = &normalized(text, false)?;
    let size = p.slot().page_size;
    let mut k = 0.0;
    while (size - 0.5 * k) / size >= MIN_FIT - 1e-9 {
        let f = (size - 0.5 * k) / size;
        let mut q = if k == 0.0 { p.clone() } else { p.scaled(f) };
        let by = q.styles_of(text);
        let mut sources = q.sources_for(d, page, &loaded.cache, &loaded.faces, text, &by, search);
        let (_, below) = lay(&q, d, &loaded.faces, &mut sources, text)?;
        if matches!(q.make_room(d, page, below)?, Room::Made(_)) {
            return Ok(Some((f, size * f)));
        }
        k += 1.0;
    }
    Ok(None)
}

/// How much smaller a paragraph may be set to fit ([`Grow::Fit`]): a tenth.
const MIN_FIT: f64 = 0.9;

/// [`edit_block`]'s check: the block's new lines read as `expect` says (each line's baseline and
/// text), in glyphs their fonts draw, the page's marked content as it was, and nothing changed
/// outside `area` (padded a quarter of a line up and down and half of one each side).
fn check_block(before: &EditDoc, after: &EditDoc, page: usize, done: &Done) -> Result<()> {
    let Done { expect, moved, annots, marks, leading, .. } = done;
    let area = done.area;
    let undone = |why: String| Error::new(ErrorKind::Unsupported, format!("the edit was undone: {why}"));
    let (ca, cb) = (FontCache::new(), FontCache::new());
    let (mut fa, mut fb) = (HashMap::new(), HashMap::new());
    let wa = walk(before, page, &ca, &mut fa)?;
    let wb = walk(after, page, &cb, &mut fb)?;
    let kept: HashSet<(Vec<u8>, Vec<u8>)> = wa.shows.iter().flat_map(|s| s.pieces.iter().filter_map(|p| if let Kind::Code(b) = &p.kind { Some((s.font.clone(), b.clone())) } else { None })).collect();
    // (Let to overlap: what it's set over, as it was, isn't its.)
    let under: HashSet<&(String, [i64; 4])> = done.over.iter().collect();
    for (baseline, line) in expect {
        let on: Vec<&Show> = wb
            .shows
            .iter()
            // (Runs of spaces alone draw nothing: a word processor's empty line where the
            // paragraph grows into.)
            .filter(|s| s.pieces.iter().any(|p| !p.ch.trim().is_empty()) && !under.contains(&said(s)))
            .filter(|s| s.glyphs.first().is_some_and(|g| ((g.1 * Point::ZERO).y - baseline).abs() < 0.5) && s.rect[0] < area[2] && s.rect[2] > area[0])
            .collect();
        let mut pieces: Vec<&Piece> = on.iter().flat_map(|s| s.pieces.iter()).collect();
        pieces.sort_by(|a, b| a.x.total_cmp(&b.x));
        let read: String = pieces.iter().map(|p| p.ch.as_str()).collect();
        if spaced(read.trim()) != spaced(line) {
            return Err(undone(format!("a line would read “{}”, not “{line}”", read.trim())));
        }
        for s in &on {
            let f = &fb[&s.font];
            for p in &s.pieces {
                let Kind::Code(b) = &p.kind else { continue };
                let code = b.iter().fold(0u32, |a, &x| a << 8 | x as u32);
                if !kept.contains(&(s.font.clone(), b.clone())) && !f.draws(code, p.ch.chars().next().unwrap_or(' ')) {
                    return Err(undone(format!("“{}” would be drawn as nothing", p.ch)));
                }
            }
        }
    }
    // The text below moved down whole, each run where it should be.
    for (text, r) in moved {
        let found = wb.shows.iter().any(|s| s.pieces.iter().map(|p| p.ch.as_str()).collect::<String>() == *text && (0..4).all(|k| (s.rect[k] - r[k]).abs() < 0.05));
        if !found {
            return Err(undone(format!("“{}” below it wouldn't move down as a whole", text.trim())));
        }
    }
    // Their annotations with them, each where its text went.
    let g = PageGeom::of(after, after.page(page)?);
    for (r, want) in annots {
        let at = after.get_dict(*r).and_then(|a| a.get(b"Rect").and_then(|o| after.resolve(o).as_array().cloned())).map(|v| v.iter().filter_map(|x| after.resolve(x).as_f64()).collect::<Vec<_>>());
        let ok = at.filter(|v| v.len() == 4).map(|v| super::super::annots::page_rect(&g, [v[0].min(v[2]), v[1].min(v[3]), v[0].max(v[2]), v[1].max(v[3])])).is_some_and(|got| (0..4).all(|k| (got[k] - want[k]).abs() < 0.05));
        if !ok {
            return Err(undone("an annotation marking text below it wouldn't move with it".into()));
        }
    }
    // The annotations on its lines over their characters where they went, or gone with them.
    let on_page = super::super::annots::list(after, page)?;
    for (r, want) in marks {
        let here = on_page.iter().any(|a| a.annot == *r);
        let ok = match want {
            None => !here,
            Some(q) => here && {
                let a = after.get_dict(*r).unwrap_or_default();
                let nums = |k: &[u8]| -> Vec<f64> { after.dget(&a, k).and_then(|o| o.as_array().cloned()).unwrap_or_default().iter().filter_map(|x| after.resolve(x).as_f64()).collect() };
                let qp = nums(b"QuadPoints");
                let got: Vec<[f64; 4]> = if qp.len() >= 8 {
                    qp.chunks(8).filter(|c| c.len() == 8).map(|c| super::super::annots::page_rect(&g, [c[0].min(c[6]), c[1].min(c[7]), c[0].max(c[6]), c[1].max(c[7])])).collect()
                } else {
                    let r = nums(b"Rect");
                    if r.len() == 4 { vec![super::super::annots::page_rect(&g, [r[0].min(r[2]), r[1].min(r[3]), r[0].max(r[2]), r[1].max(r[3])])] } else { Vec::new() }
                };
                got.len() == q.len() && got.iter().zip(q).all(|(x, y)| (0..4).all(|k| (x[k] - y[k]).abs() < 0.05))
            },
        };
        if !ok {
            return Err(undone("an annotation on it wouldn't be over its text".into()));
        }
    }
    if super::super::verify::structure(&wa.ops) != super::super::verify::structure(&wb.ops) {
        return Err(undone("the page's marked content (what its tags point at) would change".into()));
    }
    let lh = leading.abs().max(1.0);
    let pad = [area[0] - lh / 2.0, area[1] - lh / 4.0, area[2] + lh / 2.0, area[3] + lh / 4.0];
    if let Some(px) = super::super::verify::changed_outside(before, after, page, pad)?
        && px > 0
    {
        return Err(undone(format!("it would change the page outside the paragraph ({px} pixels)")));
    }
    Ok(())
}
