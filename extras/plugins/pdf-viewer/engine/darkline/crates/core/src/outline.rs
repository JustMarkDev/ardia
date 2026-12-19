//! The document outline (bookmarks).

/// One outline entry. `page` is a 0-based page index when the destination resolves.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct OutlineItem {
    pub title: String,
    pub page: Option<usize>,
    /// The destination's top in page space, when it names one.
    pub top: Option<f32>,
    /// Shown with its children open (`/Count` positive), as the file has it.
    #[cfg_attr(feature = "serde", serde(skip))]
    pub open: bool,
    /// The item's own action, when it isn't just a destination: a `SetOCGState` that changes the
    /// document's layers.
    #[cfg_attr(feature = "serde", serde(skip))]
    pub action: Option<LinkTarget>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub children: Vec<OutlineItem>,
}

/// A link on a page: a place in the document, a URI, another file, a named action, a media
/// target, a 3D view, a JavaScript action, a form submit or a launch. Launch and submit are data
/// only: the host classifies and confirms them.
#[derive(Clone, Debug, PartialEq)]
pub struct PageLink {
    /// The clickable area, `[x0, y0, x1, y1]` in page space.
    pub rect: [f32; 4],
    pub target: LinkTarget,
    /// The targets its action's `/Next` chains to, in order (16 deep, each action once).
    pub next: Vec<LinkTarget>,
}

/// An annotation a click could pick (not a link, form field or popup, nor a hidden one), or a
/// reply to one: what it is, where it is, what it says, and its place in the page's `/Annots`,
/// which the editor finds it by (an edit shows the editor's list in its order, so the place
/// holds where object numbers don't).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageAnnot {
    /// Its `/Subtype` (`Highlight`, `FreeText`, `Stamp` …).
    pub subtype: String,
    pub index: usize,
    /// `[x0, y0, x1, y1]` in page space.
    pub rect: [f32; 4],
    /// A text mark's lines (highlight, underline, strike-through, squiggly), page space; empty
    /// for anything else.
    pub lines: Vec<[f32; 4]>,
    /// `/Contents`: a note's text, a markup's comment.
    pub contents: Option<String>,
    /// `/T`: who wrote it.
    pub author: Option<String>,
    /// `/M`, when it last changed, as ISO 8601 (`2026-03-03T14:05:00+01:00`).
    pub modified: Option<String>,
    /// `/C` as RGB, 0..1 (grey and CMYK turned into it): the colour it was given.
    pub color: Option<[f32; 3]>,
    /// `/IRT`: the place in this page's `/Annots` of the annotation this one replies to. A
    /// reply is listed even when hidden (a review state always is), and never picked on the page.
    pub reply_to: Option<usize>,
    /// `/State`, a reviewer's verdict on what it replies to: `Accepted`, `Rejected`,
    /// `Cancelled`, `Completed`, `None` (the Review model) or `Marked`, `Unmarked`.
    pub state: Option<String>,
}

impl PageAnnot {
    /// A mark on text: it belongs to its text, so it's picked by its lines and doesn't move.
    pub fn text_mark(&self) -> bool {
        matches!(self.subtype.as_str(), "Highlight" | "Underline" | "StrikeOut" | "Squiggly")
    }

    /// A note (`/Text`): an icon of one size at any zoom, its text in `contents`.
    pub fn note(&self) -> bool {
        self.subtype == "Text"
    }

    /// A media annotation (`/Screen`, `/RichMedia`, `/Movie`, `/Sound`, `/3D`): never a note,
    /// never markup, never picked by the editor. Media has its own list
    /// ([`crate::Document::media`]) so a poster's `/Contents` can't look like a comment.
    pub fn is_media(&self) -> bool {
        crate::media::is_media_subtype(&self.subtype)
    }

    /// The topmost of `list` under page point `pt`: a text mark by its lines, anything else by
    /// its rectangle, with a little slack (the editor's pick, `reader_ops::edit::annots::pick`).
    /// Replies aren't on the page: they're read with what they reply to.
    pub fn under(list: &[PageAnnot], pt: [f32; 2]) -> Option<&PageAnnot> {
        let inside = |r: &[f32; 4], pad: f32| pt[0] >= r[0] - pad && pt[0] <= r[2] + pad && pt[1] >= r[1] - pad && pt[1] <= r[3] + pad;
        list.iter().rev().filter(|a| a.reply_to.is_none()).find(|a| if a.text_mark() && !a.lines.is_empty() { a.lines.iter().any(|r| inside(r, 1.0)) } else { inside(&a.rect, 2.0) })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum LinkTarget {
    /// A 0-based page, and the destination's top in page space when it names one.
    Page { page: usize, top: Option<f32> },
    /// The URI as the file gives it (callers decide what they open).
    Uri(String),
    /// A place in another file (`/S /GoToR`): its file specification, the destination as the
    /// other document wrote it, and `/NewWindow`. Never opened by the core: `gotor` classifies
    /// the name first.
    GoToR { file: crate::gotor::FileSpec, dest: Option<crate::gotor::RemoteDest>, new_window: Option<bool> },
    /// A viewer command (`/S /Named`): page navigation, Print, or a name this build doesn't do.
    Named(crate::action::NamedAction),
    /// A media action on a link (a rendition, RichMediaExecute, movie or sound action): data,
    /// never executed by the core.
    Media(Box<crate::media::MediaAction>),
    /// A `SetOCGState` action: layers turned on, off or over, in order.
    SetOcgState(crate::layers::SetOcgStateAction),
    /// A `JavaScript` action's source, to run in the document's script session.
    JavaScript(String),
    /// A `SubmitForm` action: the URL, the fields it names, and its ISO 32000-1 Table 237 flags.
    /// Never sent by the core; the host classifies and confirms it.
    SubmitForm { url: String, fields: Vec<String>, flags: u32 },
    /// A `Launch` action's file or command, kept as data and never run.
    Launch { target: String },
    /// A `GoTo3DView` action: the 3D annotation it drives (its page and place in `/Annots` when
    /// the target resolves) and the view it selects. Never executed by the core; a viewer applies
    /// [`reader_3d::Viewer3D::goto_3d_view`] with `view`.
    View3D {
        /// The target annotation's page (0-based), when `/TA` resolves to one in this document.
        page: Option<usize>,
        /// The target annotation's place in its page's `/Annots`, when it resolves.
        annot: Option<u32>,
        /// `/V`: a name (`F`, `L`, `N`, `P`, `D`), a 0-based `/VA` index, a text string matching
        /// `/IN` or `/XN`, or an inline view dictionary.
        view: reader_3d::GoTo3DViewTarget,
    },
}

impl OutlineItem {
    /// Depth-first walk with each item's depth.
    pub fn walk<'a>(items: &'a [OutlineItem], out: &mut Vec<(usize, &'a OutlineItem)>, depth: usize) {
        for item in items {
            out.push((depth, item));
            Self::walk(&item.children, out, depth + 1);
        }
    }
}


// ---- Generating an outline for a document that has none ----

/// Where a generated outline came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
pub enum OutlineSource {
    /// The tagged structure's headings (`H1`-`H6`).
    Tagged,
    /// Lines that look like headings: larger or bolder than the body text, numbered.
    Text,
    /// The links of the contents pages.
    Toc,
}

/// What to make an outline from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GenerateFrom {
    /// The contents pages' links when they are clearly there, else the headings.
    #[default]
    Auto,
    /// The contents pages' links only.
    Toc,
    /// The headings only (tagged, else the text).
    Headings,
}

/// A generated outline, to show as a preview before it replaces the document's.
#[derive(Clone, Debug)]
pub struct Generated {
    pub items: Vec<OutlineItem>,
    pub source: OutlineSource,
}

/// One line of text on a page, with the style it is set in.
#[derive(Clone, Debug, Default)]
struct Line {
    page: usize,
    text: String,
    size: f32,
    /// Mean ink of its letters (see `RawGlyph::ink`), 0 when unmeasured.
    ink: f32,
    weight: u16,
    top: f32,
    bottom: f32,
    left: f32,
    right: f32,
    chars: usize,
    /// Characters set in a font that says it is bold.
    heavy: usize,
}

impl Line {
    fn bold(&self, body_ink: f32) -> bool {
        self.weight >= 600 || (self.weight == 0 && self.ink > 0.0 && body_ink > 0.0 && self.ink > body_ink * 1.18)
    }
}

/// A page's lines: glyphs in drawing order, a new line where the baseline moves, the size
/// changes a lot, or the text jumps back or far ahead (another column).
fn lines_of(page: usize, glyphs: &[crate::backend::RawGlyph]) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    // A line, its baseline, ink sum, letters, and its glyphs' texts each with its gap from the
    // line before it, size, width and place: its words are told once the line's letter spacing is
    // known, and fake bold's copies dropped (as the text layer does).
    type Cur = (Line, f32, f32, usize, Vec<(f32, f32, String, f32, f32, f32)>);
    let mut cur: Option<Cur> = None;
    let finish = |c: Option<Cur>, out: &mut Vec<Line>| {
        if let Some((mut l, _, ink, n, mut pieces)) = c {
            let mut copies = crate::text::fake_bold_copies(&pieces.iter().map(|p| (p.2.as_str(), p.4, p.5, p.1)).collect::<Vec<_>>()).into_iter();
            pieces.retain(|_| !copies.next().unwrap_or(false));
            l.ink = if n > 0 { ink / n as f32 } else { 0.0 };
            let blank = |s: &str| s.trim().is_empty();
            let spaced = pieces.windows(3).any(|w| !blank(&w[0].2) && blank(&w[1].2) && !blank(&w[2].2));
            let gaps = pieces.windows(2).filter(|w| !blank(&w[0].2) && !blank(&w[1].2)).map(|w| w[1].0 / w[0].1.max(w[1].1)).collect();
            let track = crate::text::tracking(spaced, gaps);
            for (k, (gap, size, t, width, ..)) in pieces.iter().enumerate() {
                if k > 0 && *gap > (crate::text::WORD_GAP + track) * size && !l.text.ends_with(' ') {
                    l.text.push(' ');
                }
                // A soft hyphen inside the line: drawn, a hyphen the reader sees (TeX's fonts map
                // theirs to U+00AD: the CV's "2022 - AWS Community Builder"); undrawn, nothing.
                if t == "\u{00AD}" && k + 1 < pieces.len() {
                    if *width > 0.15 * size {
                        l.text.push('-');
                    }
                    continue;
                }
                l.text.push_str(t);
            }
            l.text = l.text.split_whitespace().collect::<Vec<_>>().join(" ");
            // Bold when most of it is (a bold lead-in doesn't make a paragraph a heading).
            l.weight = if l.heavy * 2 > l.chars { 700 } else if l.weight >= 600 { 400 } else { l.weight };
            if !l.text.is_empty() {
                out.push(l);
            }
        }
    };
    for g in glyphs {
        if g.invisible || g.text.is_empty() || g.size < 1.0 || crate::text::glyph_name(&g.text) {
            continue;
        }
        let [tl, tr, _, bl] = g.quad.points;
        if (tr.y - tl.y).abs() > 0.2 * g.size || tr.x < tl.x {
            continue; // rotated or mirrored text: not a heading
        }
        let base = bl.y;
        let split = match &cur {
            None => true,
            Some((l, b, ..)) => {
                let s = l.size.max(g.size);
                (base - b).abs() > 0.4 * s || tl.x < l.right - 2.0 * s || tl.x > l.right + 2.5 * s || (g.size / l.size.max(0.1) - 1.0).abs() > 0.3
            }
        };
        if split {
            finish(cur.take(), &mut out);
            cur = Some((Line { page, size: g.size, top: tl.y, bottom: bl.y, left: tl.x, right: tl.x, weight: g.weight, ..Default::default() }, base, 0.0, 0, Vec::new()));
        }
        let (l, _, ink, n, pieces) = cur.as_mut().unwrap();
        pieces.push((tl.x - l.right, g.size, g.text.clone(), tr.x - tl.x, tl.x, base));
        let k = g.text.chars().count();
        l.size = (l.size * l.chars as f32 + g.size * k as f32) / (l.chars + k) as f32;
        l.chars += k;
        l.right = l.right.max(tr.x);
        l.top = l.top.min(tl.y);
        l.bottom = l.bottom.max(bl.y);
        if g.weight >= 600 {
            l.heavy += k;
        }
        if g.ink > 0.0 {
            *ink += g.ink;
            *n += 1;
        }
    }
    finish(cur, &mut out);
    out
}

/// "1", "1.2", "2.3.1", "A.1", "IV" at the start of a heading, and how deep it is.
fn numbering(text: &str) -> Option<(usize, usize)> {
    let first = text.split_whitespace().next()?;
    let rest = text[first.len()..].trim_start();
    for word in ["chapter", "part", "appendix", "section", "book"] {
        if first.eq_ignore_ascii_case(word) && !rest.is_empty() {
            return Some((1, first.len()));
        }
    }
    let t = first.trim_end_matches(['.', ':', ')']);
    if t.is_empty() || rest.is_empty() || !rest.chars().next().is_some_and(|c| c.is_alphabetic() || c == '“' || c == '"') {
        return None;
    }
    let parts: Vec<&str> = t.split('.').collect();
    let ok = parts.iter().enumerate().all(|(i, p)| {
        !p.is_empty() && p.len() <= 3 && (p.chars().all(|c| c.is_ascii_digit()) || (i == 0 && p.len() == 1 && p.chars().all(|c| c.is_ascii_uppercase())))
    });
    if ok && parts.iter().any(|p| p.chars().all(|c| c.is_ascii_digit())) {
        return Some((parts.len(), first.len()));
    }
    let roman = t.len() <= 5 && t.chars().all(|c| "IVXLC".contains(c)) && first.ends_with('.');
    roman.then_some((1, first.len()))
}

/// A copy of a line near a page's edge: its page, size, whether at the top, left, and whether a
/// title goes on from it (`goes_on`).
type EdgeCopy = (usize, f32, bool, f32, bool);

/// A title going on from line `l` to `n`, the line after it: the same size, right under it, lined
/// up at its left or centre.
fn goes_on(l: &Line, n: &Line) -> bool {
    let aligned = (n.left - l.left).abs() < 0.5 * l.size || ((n.left + n.right) - (l.left + l.right)).abs() < l.size;
    (n.size - l.size).abs() <= 0.15 * l.size && n.top >= l.bottom - 0.3 * l.size && n.top - l.bottom < 0.5 * l.size && aligned
}

/// Text normalised for telling repeated headers and footers: a page number at either end left out
/// when two words remain ("iii" after the title on one page, "iv" before it on the next, then "1";
/// not "Art 2", "Annex C" or a listing's "11 0 obj"), digits as `#`, lower case.
pub fn furniture_key(t: &str) -> String {
    let mut words: Vec<&str> = t.split_whitespace().collect();
    let number = |w: &str| w.len() <= 6 && (w.chars().all(|c| c.is_ascii_digit()) || w.chars().all(|c| "ivxlcdm".contains(c)));
    let wordy = |ws: &[&str]| ws.iter().filter(|w| w.chars().any(char::is_alphabetic)).count() >= 2;
    if words.len() > 1 && number(words[words.len() - 1]) && wordy(&words[..words.len() - 1]) {
        words.pop();
    }
    if words.len() > 1 && number(words[0]) && wordy(&words[1..]) {
        words.remove(0);
    }
    words.concat().chars().map(|c| if c.is_ascii_digit() { '#' } else { c.to_ascii_lowercase() }).collect()
}

fn median(mut v: Vec<f32>) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    v[v.len() / 2]
}

/// One page's lines as the heading heuristic reads them, for [`text_headings`].
#[derive(Clone)]
pub struct HeadingLines {
    page: usize,
    height: f32,
    lines: Vec<Line>,
}

impl HeadingLines {
    /// Page `page` (`height` points tall) from its glyphs read with styles
    /// ([`crate::Backend::content_styled`]).
    pub fn new(page: usize, height: f32, glyphs: &[crate::backend::RawGlyph]) -> Self {
        Self { page, height, lines: lines_of(page, glyphs) }
    }

    pub fn page(&self) -> usize {
        self.page
    }
}

/// A heading the heuristic found: its depth (1-6), page, where its lines are (page space), the
/// size it is set in, and its title (the lines of one heading joined).
#[derive(Clone, Debug, PartialEq)]
pub struct Heading {
    pub level: u8,
    pub page: usize,
    pub top: f32,
    pub bottom: f32,
    pub size: f32,
    pub title: String,
}

/// Lines that look like headings among `pages` (in page order), and the document's title when
/// it has one (the largest style, used once, on the first page it appears on; not a heading).
/// What [`generate`] builds its outline from.
pub fn text_headings(pages: &[HeadingLines]) -> (Vec<Heading>, Option<Heading>) {
    let all: Vec<&Line> = pages.iter().flat_map(|p| p.lines.iter()).collect();
    if all.is_empty() {
        return (Vec::new(), None);
    }
    // The body: the size most characters are set in (of two as many, the smaller: a map's order
    // isn't the same each run), and its ink.
    let mut by_size: std::collections::HashMap<i32, usize> = std::collections::HashMap::new();
    for l in &all {
        *by_size.entry((l.size * 2.0).round() as i32).or_default() += l.chars;
    }
    let body_size = by_size.iter().max_by_key(|(s, n)| (**n, -**s)).map(|(s, _)| *s as f32 / 2.0).unwrap_or(10.0);
    let body_ink = median(all.iter().filter(|l| (l.size - body_size).abs() < 0.6 && l.ink > 0.0 && l.weight < 600).map(|l| l.ink).collect());
    let body_bold = all.iter().filter(|l| (l.size - body_size).abs() < 0.6).filter(|l| l.bold(body_ink)).map(|l| l.chars).sum::<usize>() * 2
        > all.iter().filter(|l| (l.size - body_size).abs() < 0.6).map(|l| l.chars).sum::<usize>();
    // Headers and footers: the same line (numbers aside) near the top or bottom of many pages, set
    // alike or another size at its place (a journal's name larger over the paper). A title set
    // larger elsewhere isn't one (a section's label on its first page, a cover's title).
    let mut furniture: std::collections::HashMap<String, Vec<EdgeCopy>> = std::collections::HashMap::new();
    for HeadingLines { page: p, height: h, lines: ls } in pages {
        for (i, l) in ls.iter().enumerate() {
            if l.top < 0.1 * h || l.bottom > 0.9 * h {
                let opens = ls.get(i + 1).is_some_and(|n| goes_on(l, n));
                furniture.entry(furniture_key(&l.text)).or_default().push((*p, l.size, l.top < 0.1 * h, l.left, opens));
            }
        }
    }
    let repeated = |l: &Line, h: f32| {
        let alike = |&&(_, s, top, left, _): &&EdgeCopy| (s - l.size).abs() <= 0.15 * l.size || (top == (l.top < 0.1 * h) && (left - l.left).abs() <= 0.5 * l.size);
        let alike = furniture.get(&furniture_key(&l.text)).map_or(0, |v| v.iter().filter(alike).map(|e| e.0).collect::<std::collections::HashSet<usize>>().len());
        (l.top < 0.1 * h || l.bottom > 0.9 * h) && alike >= 3
    };
    // A title goes on from it on most of its pages (a deck's two-line titles, not a magazine's
    // running "NEWS" over the odd article's title).
    let title_line = |l: &Line| {
        let same: Vec<bool> = furniture.get(&furniture_key(&l.text)).map_or(Vec::new(), |v| v.iter().filter(|e| (e.1 - l.size).abs() <= 0.15 * l.size).map(|e| e.4).collect());
        same.iter().filter(|&&o| o).count() * 2 >= same.len()
    };

    struct Cand {
        page: usize,
        text: String,
        top: f32,
        size: f32,
        bold: bool,
        number: Option<usize>,
        bottom: f32,
        ratio: f32,
    }
    let mut cands: Vec<Cand> = Vec::new();
    for HeadingLines { height: h, lines: ls, .. } in pages {
        for (i, l) in ls.iter().enumerate() {
            let t = l.text.trim();
            let words = t.split_whitespace().count();
            // A repeated line a title goes on from (the next line not repeated), as on most of its
            // pages, is the title's first line, not a running head.
            let opens = ls.get(i + 1).is_some_and(|n| goes_on(l, n) && !repeated(n, *h)) && title_line(l);
            if !(2..=160).contains(&t.chars().count()) || words > 24 || !t.chars().any(|c| c.is_alphabetic()) || (repeated(l, *h) && !opens) {
                continue;
            }
            // A sentence (or a clause of one), not a title.
            if t.ends_with([',', ';']) || (t.ends_with('.') && !t.ends_with("..")) || t.starts_with(|c: char| c.is_lowercase() || c == '(' || c == '•') {
                continue;
            }
            // Table-of-contents lines: a title and a page number, often with leaders.
            if t.ends_with(|c: char| c.is_ascii_digit()) && (t.contains("..") || t.contains(". .") || t.contains("…")) {
                continue;
            }
            let letters = t.chars().filter(|c| c.is_alphabetic()).count();
            if letters * 10 < t.chars().count() * 4 {
                continue; // mostly figures: a table row
            }
            // A table cell: another line on the same baseline beside it. Not for a numbered
            // heading or an abstract's, which can have the other column's text beside it
            // ("2 Method", a two-column paper's "Abstract").
            if numbering(t).is_none() && !t.eq_ignore_ascii_case("abstract") && ls.iter().any(|o| !std::ptr::eq(o, l) && (o.top - l.top).abs() < 0.3 * l.size && (o.right < l.left - 0.5 * l.size || o.left > l.right + 0.5 * l.size)) {
                continue;
            }
            // A list of names ("Ada Lovelace, Alan Turing, Grace Hopper"): authors, not a title.
            let parts: Vec<&str> = t.split([',', '∗', '†', '‡']).map(str::trim).filter(|p| !p.is_empty()).collect();
            if parts.len() >= 3 && parts.iter().all(|p| (2..=4).contains(&p.split_whitespace().count()) && p.split_whitespace().all(|w| w.starts_with(char::is_uppercase))) {
                continue;
            }
            let lead = t.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
            if ["figure", "fig.", "table", "listing", "example", "algorithm"].contains(&lead.as_str()) {
                continue;
            }
            let ratio = l.size / body_size.max(1.0);
            let bold = l.bold(body_ink) && !body_bold;
            let number = numbering(t).map(|(d, _)| d);
            // Alone on its line: no line just before or after it in the same size within a line.
            let alone = |j: Option<&Line>| j.is_none_or(|o| (o.size - l.size).abs() > 0.5 || (o.top - l.top).abs() > 1.8 * l.size);
            let isolated = alone(i.checked_sub(1).and_then(|j| ls.get(j))) || alone(ls.get(i + 1));
            // Set a little larger and nothing else (not bold, not numbered), in a stack of three lines or
            // more of its size, one under another: an address or a callout ("Sessamestreet 32", an
            // invoice's "ATTN: …" over its street and town), not a heading.
            let stacked = || {
                let near = |a: &Line, b: &Line| (a.size - b.size).abs() < 0.5 && a.right.min(b.right) > a.left.max(b.left) && (b.top - a.bottom).abs() < 0.9 * a.size;
                let above = ls.iter().filter(|o| near(o, l) && o.top < l.top).count();
                let below = ls.iter().filter(|o| near(l, o) && o.top > l.top).count();
                let further = |dir: bool| {
                    ls.iter().filter(|o| if dir { near(o, l) && o.top < l.top } else { near(l, o) && o.top > l.top }).any(|o| ls.iter().any(|p| if dir { near(p, o) && p.top < o.top } else { near(o, p) && p.top > o.top }))
                };
                above + below >= 2 || (above == 1 && further(true)) || (below == 1 && further(false))
            };
            let heading = (ratio >= 1.15 && (bold || number.is_some() || ratio >= 1.5 || !stacked())) || (bold && ratio >= 0.9 && (number.is_some() || (isolated && words <= 12)));
            if heading {
                cands.push(Cand { page: l.page, text: t.to_string(), top: l.top, size: l.size, bold, number, bottom: l.bottom, ratio });
            }
        }
    }
    // A contents page: many lines ending in a page number.
    let mut numbered_end: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    let ends_in_number = |t: &str| t.rsplit_once(' ').is_some_and(|(_, n)| !n.is_empty() && n.len() <= 4 && n.chars().all(|c| c.is_ascii_digit() || "ivxlc".contains(c)));
    // Not a word and its number, the word the same on each ("Art 3", "Art 4" … in a law, "Section 5"):
    // numbered headings, not entries.
    let label = |t: &str| t.rsplit_once(' ').filter(|(w, _)| !w.contains(' ')).map(|(w, _)| w.to_string());
    let mut labels: std::collections::HashMap<usize, std::collections::HashSet<Option<String>>> = std::collections::HashMap::new();
    for c in &cands {
        if ends_in_number(&c.text) {
            *numbered_end.entry(c.page).or_default() += 1;
            labels.entry(c.page).or_default().insert(label(&c.text));
        }
    }
    let numbered_headings = |p: usize| labels.get(&p).is_some_and(|s| s.len() == 1 && s.iter().all(Option::is_some));
    cands.retain(|c| !(ends_in_number(&c.text) && numbered_end[&c.page] >= 4 && !numbered_headings(c.page)));
    // The same words twice on one page: labels in a figure, not headings.
    let mut seen: std::collections::HashMap<(usize, String), usize> = std::collections::HashMap::new();
    for c in &cands {
        *seen.entry((c.page, c.text.clone())).or_default() += 1;
    }
    cands.retain(|c| seen[&(c.page, c.text.clone())] == 1);
    // Body-size labels on many pages (a table's header row, "Example"): not headings.
    let mut pages_of: std::collections::HashMap<String, std::collections::HashSet<usize>> = std::collections::HashMap::new();
    for c in cands.iter().filter(|c| c.number.is_none()) {
        pages_of.entry(c.text.to_lowercase()).or_default().insert(c.page);
    }
    cands.retain(|c| c.number.is_some() || c.ratio >= 1.15 || pages_of[&c.text.to_lowercase()].len() < 3);
    // When most headings are numbered, unnumbered ones before the first numbered one are a
    // title page (title, authors, a notice).
    let numbered = cands.iter().filter(|c| c.number.is_some()).count();
    // An abstract's heading stays (a paper's "Abstract" before "1 Introduction").
    if numbered * 2 >= cands.len() && numbered > 0 {
        let first = cands.iter().position(|c| c.number.is_some()).unwrap_or(0);
        let mut k = 0;
        cands.retain(|c| {
            k += 1;
            k > first || c.text.trim().eq_ignore_ascii_case("abstract")
        });
    }
    // Lines of one heading set over two or more lines: one heading.
    let mut merged: Vec<Cand> = Vec::new();
    for c in cands {
        if let Some(p) = merged.last_mut()
            && p.page == c.page
            && (p.size - c.size).abs() < 0.5
            && p.bold == c.bold
            && c.top - p.bottom < 0.9 * c.size
            && c.top > p.top
            && c.number.is_none()
        {
            p.text = format!("{} {}", p.text, c.text);
            p.bottom = c.bottom;
            continue;
        }
        merged.push(c);
    }
    // Styles: what is set in one too often, on most pages, is emphasis, not headings.
    let key = |c: &Cand| ((c.size * 2.0).round() as i32, c.bold);
    let mut styles: std::collections::HashMap<(i32, bool), (usize, std::collections::HashSet<usize>)> = std::collections::HashMap::new();
    for c in &merged {
        let e = styles.entry(key(c)).or_default();
        e.0 += 1;
        e.1.insert(c.page);
    }
    let n_pages = pages.len().max(1);
    // Not a law's articles: most of the style's lines one word and a number, the word the same
    // ("Art 3", "Art 12a"), each its own.
    let articles = |k: &(i32, bool)| {
        let mut words: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
        let mut n = 0;
        for c in merged.iter().filter(|c| key(c) == *k) {
            n += 1;
            if let Some((w, num)) = c.text.rsplit_once(' ')
                && !w.contains(' ')
                && num.starts_with(|ch: char| ch.is_ascii_digit())
                && num.len() <= 5
            {
                *words.entry(w).or_default() += 1;
            }
        }
        words.values().max().is_some_and(|m| m * 2 > n)
    };
    styles.retain(|k, (n, ps)| articles(k) || !(*n > 3 * n_pages || (ps.len() * 10 > n_pages * 8 && n_pages > 4 && *n > 2 * n_pages)));
    merged.retain(|c| styles.contains_key(&key(c)));
    // A document title: the largest style, used once, on the first page it appears on. It
    // stands over everything rather than beside the first chapter, so it is left out. Of a bold
    // style and a plain one that size, the bold one, each run.
    let mut title = None;
    if let Some((&top_style, _)) = styles.iter().max_by_key(|(k, _)| **k) {
        let uses: Vec<usize> = merged.iter().enumerate().filter(|(_, c)| key(c) == top_style).map(|(i, _)| i).collect();
        if uses.len() == 1 && merged.len() > 3 && merged[uses[0]].page <= 1 {
            let c = merged.remove(uses[0]);
            title = Some(Heading { level: 1, page: c.page, top: c.top, bottom: c.bottom, size: c.size, title: c.text });
            styles.remove(&top_style);
        }
    }
    // Levels: larger first, then bold; at most four.
    let mut order: Vec<(i32, bool)> = styles.keys().copied().collect();
    order.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    let rank = |c: &Cand| order.iter().position(|s| *s == key(c)).unwrap_or(0);
    // Numbered headings say their own depth. Others go under the last heading set larger, or
    // beside one set alike; under a numbered one set alike when more of its numbered siblings
    // follow ("Line Width" between "4.3.2" and "4.3.3"), beside it when none do ("References"
    // after the last chapter).
    let ranks: Vec<usize> = merged.iter().map(rank).collect();
    let numbered_follows = |i: usize| {
        let r = ranks[i];
        merged[i + 1..].iter().zip(&ranks[i + 1..]).take_while(|(_, rj)| **rj >= r).any(|(c, rj)| *rj == r && c.number.is_some())
    };
    let mut flat: Vec<Heading> = Vec::new();
    let mut open: Vec<(usize, usize, bool)> = Vec::new(); // (style rank, level, numbered) above
    for (i, c) in merged.iter().enumerate() {
        let r = ranks[i];
        let level = match c.number {
            Some(d) => d,
            None => {
                while open.last().is_some_and(|(sr, ..)| *sr > r) {
                    open.pop();
                }
                match open.last() {
                    Some((sr, l, numbered)) if *sr == r => l + (*numbered && numbered_follows(i)) as usize,
                    Some((_, l, _)) => l + 1,
                    None => 1,
                }
            }
        }
        .clamp(1, 6);
        while open.last().is_some_and(|(_, l, _)| *l >= level) {
            open.pop();
        }
        open.push((r, level, c.number.is_some()));
        flat.push(Heading { level: level as u8, page: c.page, top: c.top, bottom: c.bottom, size: c.size, title: c.text.clone() });
    }
    (flat, title)
}

/// An outline from lines that look like headings.
fn from_text(pages: &[HeadingLines]) -> Vec<OutlineItem> {
    let flat = text_headings(pages).0.into_iter().map(|h| (h.level as usize, OutlineItem { title: h.title, page: Some(h.page), top: Some((h.top - 0.2 * h.size).max(0.0)), ..Default::default() })).collect();
    nest(flat)
}

/// A tree from (level, item) pairs in order.
fn nest(flat: Vec<(usize, OutlineItem)>) -> Vec<OutlineItem> {
    let mut root: Vec<OutlineItem> = Vec::new();
    let mut stack: Vec<(usize, OutlineItem)> = Vec::new();
    let pop = |stack: &mut Vec<(usize, OutlineItem)>, root: &mut Vec<OutlineItem>| {
        let (_, item) = stack.pop().unwrap();
        match stack.last_mut() {
            Some((_, parent)) => parent.children.push(item),
            None => root.push(item),
        }
    };
    for (level, item) in flat {
        while stack.last().is_some_and(|(l, _)| *l >= level) {
            pop(&mut stack, &mut root);
        }
        stack.push((level, item));
    }
    while !stack.is_empty() {
        pop(&mut stack, &mut root);
    }
    root
}

/// A title for a bookmark of the view from `top` of page `page` (page space), `height` tall:
/// the first line in it set larger or bolder than the page's text, as a heading is.
pub fn heading_near(doc: &crate::Document, page: usize, top: f32, height: f32) -> Option<String> {
    let glyphs = doc.backend().content_styled(page).ok()?.glyphs;
    let lines = lines_of(page, &glyphs);
    let mut by_size: std::collections::HashMap<i32, usize> = std::collections::HashMap::new();
    for l in &lines {
        *by_size.entry((l.size * 2.0).round() as i32).or_default() += l.chars;
    }
    let body = by_size.iter().max_by_key(|(s, n)| (**n, -**s)).map(|(s, _)| *s as f32 / 2.0)?;
    let body_ink = median(lines.iter().filter(|l| (l.size - body).abs() < 0.6 && l.ink > 0.0 && l.weight < 600).map(|l| l.ink).collect());
    lines
        .iter()
        .filter(|l| l.bottom >= top - 2.0 && l.top <= top + height)
        .filter(|l| {
            let t = l.text.trim();
            let n = t.chars().count();
            (2..=120).contains(&n) && t.split_whitespace().count() <= 16 && t.chars().any(|c| c.is_alphabetic()) && !t.ends_with(['.', ',', ';'])
        })
        .filter(|l| l.size >= body * 1.15 || (l.bold(body_ink) && (l.size - body).abs() < 0.6 && numbering(l.text.trim()).is_some()) || (l.bold(body_ink) && l.size > body))
        .min_by(|a, b| a.top.total_cmp(&b.top))
        .map(|l| l.text.trim().to_string())
}

/// The text of a heading's marked content on its page, and the box it covers (all its lines).
pub fn heading_text(glyphs: &[crate::backend::RawGlyph], mcids: &[i32]) -> Option<(String, crate::geom::Rect)> {
    let mine: Vec<&crate::backend::RawGlyph> = glyphs.iter().filter(|g| g.mcid.is_some_and(|m| mcids.contains(&m)) && !g.invisible).collect();
    let bbox = mine.iter().fold(crate::geom::Rect::EMPTY, |r, g| r.union(&g.quad.bbox()));
    let mut text = String::new();
    let mut right = f32::MIN;
    let mut base = f32::MIN;
    for g in &mine {
        let [tl, tr, _, bl] = g.quad.points;
        if !text.is_empty() && !text.ends_with(' ') && (tl.x > right + 0.2 * g.size || (bl.y - base).abs() > 0.5 * g.size) {
            text.push(' ');
        }
        text.push_str(&g.text);
        right = tr.x;
        base = bl.y;
    }
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then_some((text, bbox))
}

/// Generate an outline: from the structure tree's headings when the document is tagged, else
/// from lines that look like headings (larger or bolder than the body, numbered like "2.1",
/// not repeated as a header or footer). Reads every page; `cancel` stops it.
pub fn generate_from(doc: &crate::Document, from: GenerateFrom, cancel: &crate::CancelToken) -> crate::Result<Generated> {
    if from != GenerateFrom::Headings {
        let items = from_contents(doc, cancel)?;
        if from == GenerateFrom::Toc || clearly(&items) {
            return Ok(Generated { items, source: OutlineSource::Toc });
        }
    }
    generate(doc, cancel)
}

/// Enough entries, to enough places, to stand for the document's contents.
fn clearly(items: &[OutlineItem]) -> bool {
    let mut flat = Vec::new();
    OutlineItem::walk(items, &mut flat, 0);
    let pages: std::collections::HashSet<usize> = flat.iter().filter_map(|(_, i)| i.page).collect();
    flat.len() >= 8 && pages.len() >= 6
}

/// Tagged headings: level, page, top when found, title.
type TaggedFlat = Vec<(u8, usize, Option<f32>, String)>;

/// The tagged structure's headings (`H1`-`H6`), with their text from their marked content,
/// when it has at least two.
fn tagged_headings(doc: &crate::Document, cancel: &crate::CancelToken) -> crate::Result<Option<TaggedFlat>> {
    let n = doc.page_count();
    let tagged = doc.backend().structure_headings();
    if tagged.iter().filter(|h| h.page.is_some()).count() < 2 {
        return Ok(None);
    }
    let mut cache: std::collections::HashMap<usize, Vec<crate::backend::RawGlyph>> = std::collections::HashMap::new();
    let mut flat = Vec::new();
    for h in &tagged {
        if cancel.is_cancelled() {
            return Err(crate::Error::cancelled());
        }
        let Some(p) = h.page.filter(|p| *p < n) else { continue };
        let glyphs = cache.entry(p).or_insert_with(|| doc.backend().content_styled(p).map(|c| c.glyphs).unwrap_or_default());
        let found = heading_text(glyphs, &h.mcids);
        let Some((title, top)) = found.map(|(t, b)| (t, Some(b.y0))).or_else(|| h.text.clone().map(|t| (t, None))) else { continue };
        flat.push((h.level, p, top, title));
    }
    Ok((flat.len() >= 2).then_some(flat))
}

/// An outline from the headings only (see [`generate_from`]).
pub fn generate(doc: &crate::Document, cancel: &crate::CancelToken) -> crate::Result<Generated> {
    let n = doc.page_count();
    let styled = |p: usize| doc.backend().content_styled(p);
    if let Some(flat) = tagged_headings(doc, cancel)? {
        let flat = flat.into_iter().map(|(level, page, top, title)| (level as usize, OutlineItem { title, page: Some(page), top, ..Default::default() })).collect();
        return Ok(Generated { items: nest(flat), source: OutlineSource::Tagged });
    }
    // Every page's lines, on all cores.
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 16);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results: Vec<HeadingLines> = crate::par::scope(|sc| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                sc.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        let p = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if p >= n || cancel.is_cancelled() {
                            break;
                        }
                        let h = doc.page_size(p).map(|s| s.h).unwrap_or(792.0);
                        let lines = styled(p).map(|c| lines_of(p, &c.glyphs)).unwrap_or_default();
                        mine.push(HeadingLines { page: p, height: h, lines });
                    }
                    mine
                })
            })
            .collect();
        workers.into_iter().flat_map(|w| w.join().unwrap_or_default()).collect()
    });
    if cancel.is_cancelled() {
        return Err(crate::Error::cancelled());
    }
    let mut pages = results;
    pages.sort_by_key(|p| p.page);
    Ok(Generated { items: from_text(&pages), source: OutlineSource::Text })
}
// ---- An outline from the contents pages' links ----

/// Pages a contents page is looked for in: the front of the document.
fn front(n: usize) -> usize {
    n.min((n / 5).clamp(12, 60))
}

/// A link into the document: where it is, the page it goes to and the top there.
#[derive(Clone, Copy)]
struct Link {
    rect: [f32; 4],
    page: usize,
    top: Option<f32>,
}

/// A contents page's links: several, on separate lines, going forward through the document in
/// order (an index or a page of cross-references doesn't).
fn contents_links(doc: &crate::Document, p: usize, min: usize) -> Option<Vec<Link>> {
    let mut links: Vec<Link> = doc
        .links(p)
        .into_iter()
        .filter_map(|l| match l.target {
            LinkTarget::Page { page, top } if page != p => Some(Link { rect: l.rect, page, top }),
            _ => None,
        })
        .collect();
    if links.len() < min {
        return None;
    }
    links.sort_by(|a, b| a.rect[1].total_cmp(&b.rect[1]).then(a.rect[0].total_cmp(&b.rect[0])));
    let mut rows = 0;
    let mut last_y = f32::MIN;
    for l in &links {
        if l.rect[1] > last_y + 2.0 {
            rows += 1;
            last_y = l.rect[1];
        }
    }
    let forward = links.iter().filter(|l| l.page > p).count();
    let ordered = links.windows(2).filter(|w| w[1].page >= w[0].page).count();
    (rows >= min && forward * 10 >= links.len() * 8 && ordered * 10 >= (links.len() - 1) * 8).then_some(links)
}

/// The first words of a page, lower-cased, without spaces.
fn page_start(doc: &crate::Document, p: usize) -> String {
    doc.text_page(p).map(|t| t.chars.iter().filter(|c| !c.c.is_whitespace()).take(300).flat_map(|c| c.c.to_lowercase()).collect()).unwrap_or_default()
}

/// The text under a rectangle (page space), in reading order.
fn text_in(tp: &crate::text::TextPage, r: [f32; 4]) -> String {
    let mut s = String::new();
    let mut prev: Option<crate::geom::Rect> = None;
    for c in &tp.chars {
        let b = c.quad.bbox();
        let m = b.center();
        if m.x >= r[0] - 1.0 && m.x <= r[2] + 1.0 && m.y >= r[1] - 1.0 && m.y <= r[3] + 1.0 {
            // A gap or a new line between runs the page has no space for.
            if let Some(p) = prev
                && !s.ends_with(' ')
                && (b.x0 - p.x1 > 0.25 * c.size || (m.y - p.center().y).abs() > 0.5 * c.size)
            {
                s.push(' ');
            }
            s.push(c.c);
            prev = Some(b);
        }
    }
    s
}

/// A contents line as a title: dot leaders and the page number at its end taken off.
fn toc_title(s: &str) -> String {
    let leader = |c: char| matches!(c, '.' | '…' | '·' | ' ' | '\u{2002}' | '\u{2003}' | '_');
    let mut t: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    // Leaders inside (a link over the title, leaders and number): cut at the first run of dots.
    if let Some(i) = t.find(". . .").or_else(|| t.find("...")).or_else(|| t.find('…')) {
        t.truncate(i);
    }
    loop {
        let before = t.len();
        t = t.trim_end_matches(leader).to_string();
        match t.rsplit_once(' ') {
            Some((head, last)) if last.len() <= 5 && (last.chars().all(|c| c.is_ascii_digit()) || last.chars().all(|c| "ivxlcm".contains(c))) => t = head.to_string(),
            None if t.chars().all(|c| c.is_ascii_digit()) => t.clear(),
            _ => {}
        }
        if t.len() == before {
            break;
        }
    }
    t
}

fn letters(t: &str) -> usize {
    t.chars().filter(|c| c.is_alphabetic()).count()
}

/// An outline from the links of the contents pages near the front: one entry per entry line,
/// titled with the text under its link (leaders and page number off; the line's text when the
/// link covers only the number), nested by its numbering ("1.2.3") or, failing that, by how far
/// it is indented. Empty when there are no such pages.
pub fn from_contents(doc: &crate::Document, cancel: &crate::CancelToken) -> crate::Result<Vec<OutlineItem>> {
    let n = doc.page_count();
    let mut pages: Vec<(usize, Vec<Link>)> = Vec::new();
    for p in 0..front(n) {
        if cancel.is_cancelled() {
            return Err(crate::Error::cancelled());
        }
        let started = !pages.is_empty();
        let start = page_start(doc, p);
        let named = start.contains("contents");
        // A list of figures or tables after the contents isn't part of them.
        if started && !named && ["listof", "figures", "tables", "illustrations"].iter().any(|w| start.chars().take(40).collect::<String>().contains(w)) {
            break;
        }
        match contents_links(doc, p, if named || started { 3 } else { 8 }) {
            Some(links) => pages.push((p, links)),
            None if started => break,
            None => {}
        }
    }
    struct Line {
        title: String,
        x: f32,
        page: usize,
        top: Option<f32>,
    }
    let mut lines: Vec<Line> = Vec::new();
    for (p, links) in pages {
        let Ok(tp) = doc.text_page(p) else { continue };
        // Links of one entry (its title and its number, or a title over two lines) are one.
        let mut merged: Vec<Link> = Vec::new();
        for l in links {
            if let Some(m) = merged.last_mut()
                && m.page == l.page
                && m.top.zip(l.top).is_none_or(|(a, b)| (a - b).abs() < 1.0)
                && {
                    let h = (m.rect[3] - m.rect[1]).max(4.0);
                    // On one line, or the rest of a title the line above didn't finish (no page
                    // number at its end).
                    l.rect[1] < m.rect[3] - 0.3 * h
                        || (l.rect[1] < m.rect[3] + 0.8 * h && !text_in(&tp, m.rect).trim_end().ends_with(|c: char| c.is_ascii_digit()))
                }
            {
                m.rect = [m.rect[0].min(l.rect[0]), m.rect[1].min(l.rect[1]), m.rect[2].max(l.rect[2]), m.rect[3].max(l.rect[3])];
                continue;
            }
            merged.push(l);
        }
        let mut on_page: Vec<Line> = Vec::new();
        for l in &merged {
            let mut r = l.rect;
            let mut title = toc_title(&text_in(&tp, r));
            if letters(&title) < 2 {
                // The link covers only the page number: the entry is the text before it on its line.
                r = [0.0, l.rect[1], l.rect[2], l.rect[3]];
                title = toc_title(&text_in(&tp, r));
            }
            if letters(&title) < 2 {
                continue;
            }
            // Where its text starts.
            let x = tp
                .chars
                .iter()
                .filter(|c| !c.c.is_whitespace())
                .map(|c| c.quad.bbox())
                .filter(|b| {
                    let m = b.center();
                    m.y >= r[1] - 1.0 && m.y <= r[3] + 1.0 && m.x >= r[0] - 1.0 && m.x <= r[2] + 1.0
                })
                .map(|b| b.x0)
                .fold(f32::MAX, f32::min);
            on_page.push(Line { title, x: if x < f32::MAX { x } else { r[0] }, page: l.page, top: l.top });
        }
        // Indents from the page's own left edge (left and right pages are set apart).
        let edge = on_page.iter().map(|l| l.x).fold(f32::MAX, f32::min);
        lines.extend(on_page.into_iter().map(|l| Line { x: l.x - edge, ..l }));
    }
    if lines.is_empty() {
        return Ok(Vec::new());
    }
    // Indent levels: the starts, clustered.
    let mut xs: Vec<f32> = lines.iter().map(|l| l.x).collect();
    xs.sort_by(|a, b| a.total_cmp(b));
    let mut stops: Vec<f32> = Vec::new();
    for x in xs {
        if stops.last().is_none_or(|s| x - s > 6.0) {
            stops.push(x);
        }
    }
    let indent = |x: f32| stops.iter().rposition(|s| x >= s - 0.01).unwrap_or(0) + 1;
    let numbered = lines.iter().filter(|l| numbering(&l.title).is_some()).count();
    let by_number = numbered * 10 >= lines.len() * 6;
    let mut flat = Vec::new();
    let mut last = 1;
    for l in lines {
        let level = match (by_number, numbering(&l.title)) {
            (true, Some((d, _))) => d,
            // Unnumbered among numbered (a preface, an index): by its indent, at most one below.
            (true, None) => indent(l.x).min(last + 1),
            _ => indent(l.x),
        }
        .clamp(1, 6);
        last = level;
        flat.push((level, OutlineItem { title: l.title, page: Some(l.page), top: l.top, ..Default::default() }));
    }
    Ok(nest(flat))
}