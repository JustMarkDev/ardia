//! Page text being edited ([`Editing`]): the page walked and its fonts loaded once when editing
//! starts, so each keystroke's preview sets only the edited text, as the edit will (the same
//! setting, drawn straight from it: no copy of the document, nothing written, nothing walked or
//! loaded again).

use super::block::Prep;
use super::*;

/// A run or a block of page text being edited, worked out once.
pub struct Editing {
    page: usize,
    scale: f64,
    what: What,
    /// Its copy of the document, and the fonts loaded from it.
    fonts: Fonts,
}

enum What {
    /// A run (as the walk found it), and its font's dictionary.
    Run { show: Box<Show>, dict: Option<Dict> },
    Block(Box<Prep>),
}

/// The fonts an edit sets its text in, loaded once: each style's face (a run's one), what loading
/// them read (their programs), and the outlines hinted for the screen so far.
pub(super) struct Loaded<'a> {
    pub(super) cache: FontCache<'a>,
    pub(super) faces: Vec<Face<'a>>,
    pub(super) hinting: hayro_font::HintingCache,
}

impl<'a> Loaded<'a> {
    fn new(d: &'a EditDoc, entries: &[Obj]) -> Loaded<'a> {
        let cache = FontCache::new();
        let faces = entries.iter().map(|e| Face::load(d, &cache, e)).collect();
        Loaded { cache, faces, hinting: hayro_font::HintingCache::new() }
    }
}

self_cell::self_cell!(
    struct Fonts {
        owner: EditDoc,
        #[not_covariant]
        dependent: Loaded,
    }
);

impl Editing {
    /// Run `index` of page `page` of `d`, its previews drawn for a screen at `scale` device pixels
    /// per point. Refused, with the reason, where the run can't be edited.
    pub fn run(d: &EditDoc, page: usize, index: usize, scale: f64) -> Result<Editing> {
        let cache = FontCache::new();
        let mut faces = HashMap::new();
        let w = walk_runs(d, page, &cache, &mut faces)?;
        let s = w.shows.get(index).ok_or_else(|| invalid("there's no such text on the page"))?;
        if let Some(b) = &s.blocked {
            return Err(invalid(b.clone()));
        }
        if !w.complete {
            return Err(invalid("This page's content can't be read to its end, so its text can't be changed without losing what follows."));
        }
        let entry = w.fonts.get(&s.font).cloned().unwrap_or(Obj::Null);
        let dict = d.resolve(&entry).as_dict().cloned();
        let mut entries = Vec::with_capacity(1 + s.extra_fonts.len());
        entries.push(entry);
        for ef in &s.extra_fonts {
            entries.push(w.fonts.get(ef).cloned().unwrap_or(Obj::Null));
        }
        let fonts = Fonts::new(d.clone(), |d| Loaded::new(d, &entries));
        Ok(Editing { page, scale, what: What::Run { show: Box::new(s.clone()), dict }, fonts })
    }

    /// Block `lines` (its lines' boxes, [`super::blocks`]) of page `page` of `d` as a paragraph,
    /// its previews drawn for a screen at `scale`. Refused, with the reason, where it can't be
    /// edited as one.
    pub fn block(d: &EditDoc, page: usize, lines: &[[f64; 4]], scale: f64) -> Result<Editing> {
        let p = Prep::open(d, page, lines)?;
        let fonts = Fonts::new(d.clone(), |d| Loaded::new(d, &p.entries()));
        Ok(Editing { page, scale, what: What::Block(Box::new(p)), fonts })
    }

    /// The text editing starts from (a paragraph's as [`super::block_text`] gives it).
    pub fn text(&self) -> String {
        match &self.what {
            What::Run { show, .. } => show.pieces.iter().map(|p| p.ch.as_str()).collect(),
            What::Block(p) => p.text().to_string(),
        }
    }

    /// How much of its size a paragraph needs to be set at to fit `text` in the room it can make
    /// below it ([`Grow::Fit`]: half a point smaller at a time, a tenth at most), and the type's size
    /// so (page space points): all of it where it fits as it is; none where a tenth isn't enough,
    /// or for a run.
    pub fn fit(&mut self, text: &str, search: Search) -> Result<Option<(f64, f64)>> {
        let Editing { page, what, fonts, .. } = self;
        let page = *page;
        fonts.with_dependent(|d, l| match what {
            What::Block(p) => super::block::fit(p, d, page, text, search, l),
            What::Run { .. } => Ok(None),
        })
    }

    /// What its previews take first done now, for nothing (its fonts' glyphs placed and hinted at its
    /// scale, the layout's work), so the first keys typed are as quick as the rest: editing's start,
    /// off the thread that draws.
    pub fn warm_up(&mut self) -> Result<()> {
        let Editing { page, scale, what, fonts } = self;
        let (page, scale) = (*page, *scale);
        fonts.with_dependent(|d, l| match what {
            What::Block(p) => super::block::warmed_up(p, d, page, scale, l),
            What::Run { .. } => Ok(()),
        })?;
        if self.is_line() {
            let t = self.text();
            self.preview(&t, Search::Indexed)?;
        }
        Ok(())
    }

    /// Whether it's a run (a line edited alone), not a paragraph.
    pub fn is_line(&self) -> bool {
        matches!(self.what, What::Run { .. })
    }

    /// The paragraph drawn as an edit setting `text` at `fit` of its size ([`Grow::Fit`], as
    /// [`fit`](Self::fit) gave) would draw it: what stays drawn while that edit's page is drawn
    /// anew. A run isn't set smaller.
    pub fn preview_fit(&mut self, text: &str, fit: f64, search: Search) -> Result<Preview> {
        let Editing { page, scale, what, fonts } = self;
        let (page, scale) = (*page, *scale);
        fonts.with_dependent(|d, l| match what {
            What::Block(p) => super::block::preview(&mut p.scaled(fit), d, page, text, scale, search, l),
            What::Run { .. } => Err(invalid("a line isn't set smaller to fit")),
        })
    }

    /// The edited text drawn as an edit to `text` would draw it (looking as far as `search` goes for
    /// what its font lacks); refused, with the reason, as the edit would be.
    pub fn preview(&mut self, text: &str, search: Search) -> Result<Preview> {
        let Editing { page, scale, what, fonts } = self;
        let (page, scale) = (*page, *scale);
        fonts.with_dependent(|d, l| match what {
            What::Block(p) => super::block::preview(p, d, page, text, scale, search, l),
            What::Run { show, dict } => {
                let s: &Show = show;
                let f = &l.faces[0];
                let extra = &l.faces[1..];
                let (lines, kept, lack) = split_run_lines(s, text);
                let raw_lines: Vec<&str> = text.split('\n').collect();
                let mut sources = Sources::new(d, page, &l.cache, dict.clone(), word_gap(s), s.tw, f, text, &lack, search);
                let origin = s.origin;
                let step = run_line_step(s);
                let em = s.page_size;
                let (mut glyphs, mut all_carets, mut all_baselines) = (Vec::new(), Vec::new(), Vec::new());
                let mut rect = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
                for ((k, &raw_line), (&line, kept_k)) in raw_lines.iter().enumerate().zip(lines.iter().zip(kept)) {
                    let segs = run_segs(d, f, &mut sources, s, line, kept_k)?;
                    let line_origin = Point::new(origin.x + k as f64 * step.0, origin.y + k as f64 * step.1);
                    let pen = Pen::of(s, line_origin.x, line_origin.y);
                    let mut at = Vec::new();
                    let end = place(&pen, &segs, f, extra, &mut sources, scale, &l.hinting, &mut glyphs, &mut at)?;
                    let drawn: Vec<(char, f64, f64)> = at.into_iter().map(|(c, p)| (c, p.x, p.y)).collect();
                    let (mut lc, mut lb) = carets(line, &drawn, (end.x, end.y));
                    if raw_line.ends_with('\r') {
                        lc.push(end.x);
                        lb.push(end.y);
                    }
                    all_carets.extend(lc);
                    all_baselines.extend(lb);
                    // Its box (page space): from each line's start to its end, an ascent above the
                    // baseline and a descent below it, along the line's own up (a page turned a
                    // quarter turn puts that to the right).
                    let (ux, uy) = (pen.dir.1, -pen.dir.0);
                    let corner = |p: Point, up: f64| Point::new(p.x + ux * up, p.y + uy * up);
                    let pts = [corner(line_origin, f.info.ascent * em), corner(end, f.info.ascent * em), corner(line_origin, f.info.descent * em), corner(end, f.info.descent * em)];
                    rect = pts.iter().fold(rect, |r, p| [r[0].min(p.x), r[1].min(p.y), r[2].max(p.x), r[3].max(p.y)]);
                }
                Ok(Preview { glyphs, colors: Vec::new(), carets: all_carets, baselines: all_baselines, rect, color: s.color, setting: sources.setting, overflow: false })
            }
        })
    }
}
