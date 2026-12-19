//! An edit of page text is checked before it's kept, and undone otherwise (`text::edit`): what
//! it wrote reads back as typed, in glyphs its fonts draw (`text` checks that), and beyond the
//! text it changed nothing: the page's marked content (the structure tree's hold on it) and its
//! nesting are as they were, and the page renders the same outside the edited area.

use super::content::Operation;
use crate::pdf::{EditDoc, Obj};
use reader_core::{CancelToken, Document, Point, RenderRequest, Result};

/// What a page's operators hold that an edit of its text must leave as it was: the marked-content
/// ids they open, in order, and how far `q`/`Q` and `BT`/`ET` are left open at the end.
#[derive(Debug, PartialEq)]
pub(crate) struct Structure {
    mcids: Vec<i64>,
    q: i64,
    bt: i64,
}

pub(crate) fn structure(ops: &[Operation]) -> Structure {
    let mut s = Structure { mcids: Vec::new(), q: 0, bt: 0 };
    for o in ops {
        match o.operator.as_str() {
            "q" => s.q += 1,
            "Q" => s.q -= 1,
            "BT" => s.bt += 1,
            "ET" => s.bt -= 1,
            "BDC" => {
                if let Some(Obj::Dict(p)) = o.operands.get(1)
                    && let Some(id) = p.get(b"MCID").and_then(|x| x.as_f64())
                {
                    s.mcids.push(id as i64);
                }
            }
            _ => {}
        }
    }
    s
}

/// How many pixels of page `page` differ between two states of a document outside `area` (page
/// space from the displayed top-left: x0, y0, x1, y1), drawn at 72 dpi as the reader draws it.
/// None when the page doesn't render before the edit (nothing to compare with).
pub(crate) fn changed_outside(before: &EditDoc, after: &EditDoc, page: usize, area: [f64; 4]) -> Result<Option<usize>> {
    let base = Document::from_engine(after.source(0).pdf.clone())?;
    let draw = |d: &EditDoc| -> Result<reader_core::Bitmap> {
        // (Its changes so far, whether an operation's recorded yet or not: one checking itself
        // isn't till it's done.)
        let doc = base.with_overlay(d.overlay()?)?;
        doc.render(&RenderRequest::page(page, 1.0), &CancelToken::new())
    };
    let Ok(a) = draw(before) else { return Ok(None) };
    let b = draw(after)?;
    if (a.width, a.height) != (b.width, b.height) {
        return Ok(Some((a.width * a.height) as usize));
    }
    let (w, h) = (a.width as usize, a.height as usize);
    let inside = within(&a, area);
    let mut n = 0;
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 4;
            if a.data[i..i + 4] != b.data[i..i + 4] && !inside(x, y) {
                n += 1;
            }
        }
    }
    Ok(Some(n))
}

/// Whether a bitmap's pixel (x, y) is in `area` (page space): every corner mapped (a page turned
/// maps x to y).
fn within(a: &reader_core::Bitmap, area: [f64; 4]) -> impl Fn(usize, usize) -> bool + use<> {
    let t = a.page_to_pixel;
    let corners = [(area[0], area[1]), (area[2], area[1]), (area[0], area[3]), (area[2], area[3])].map(|(x, y)| t.apply(Point::new(x as f32, y as f32)));
    let (x0, x1) = corners.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| (lo.min(p.x), hi.max(p.x)));
    let (y0, y1) = corners.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| (lo.min(p.y), hi.max(p.y)));
    move |x: usize, y: usize| (x as f32 + 1.0) > x0 && (x as f32) < x1 && (y as f32 + 1.0) > y0 && (y as f32) < y1
}

/// How far down from `top` of page `page` it's blank between `x0` and `x1` (page space, as
/// [`changed_outside`] takes it): one colour throughout and on the page, drawn at 72 dpi; `most`
/// at most.
pub(crate) fn blank_below(d: &EditDoc, page: usize, [x0, top, x1, _]: [f64; 4], most: f64) -> Result<f64> {
    let base = Document::from_engine(d.source(0).pdf.clone())?;
    let doc = base.with_overlay(d.overlay()?)?;
    let a = doc.render(&RenderRequest::page(page, 1.0), &CancelToken::new())?;
    let (w, h) = (a.width as i64, a.height as i64);
    let t = a.page_to_pixel;
    let px = |x: f64, y: f64| {
        let p = t.apply(Point::new(x as f32, y as f32));
        let (i, j) = (p.x.floor() as i64, p.y.floor() as i64);
        ((0..w).contains(&i) && (0..h).contains(&j)).then(|| &a.data[((j * w + i) * 4) as usize..((j * w + i) * 4 + 4) as usize])
    };
    let first = px(x0, top);
    let step = 0.5;
    let mut y = top;
    while y - top < most {
        let mut x = x0;
        while x <= x1 {
            if px(x, y).is_none() || px(x, y) != first {
                return Ok(y - top);
            }
            x += step;
        }
        y += step;
    }
    Ok(most)
}

/// Where, going down page `page` between `x0` and `x1` from `top` to `bottom` (page space, as
/// [`changed_outside`] takes it), something is first drawn that isn't text in `text`'s boxes (a
/// picture, a rule, text that moves with nothing): drawn at 72 dpi, its colour other than at the
/// region's top-left.
pub(crate) fn obstacle(d: &EditDoc, page: usize, [x0, top, x1, bottom]: [f64; 4], text: &[[f64; 4]]) -> Result<Option<f64>> {
    let base = Document::from_engine(d.source(0).pdf.clone())?;
    let doc = base.with_overlay(d.overlay()?)?;
    let a = doc.render(&RenderRequest::page(page, 1.0), &CancelToken::new())?;
    let (w, h) = (a.width as i64, a.height as i64);
    let t = a.page_to_pixel;
    let px = |x: f64, y: f64| {
        let p = t.apply(Point::new(x as f32, y as f32));
        let (i, j) = (p.x.floor() as i64, p.y.floor() as i64);
        ((0..w).contains(&i) && (0..h).contains(&j)).then(|| &a.data[((j * w + i) * 4) as usize..((j * w + i) * 4 + 4) as usize])
    };
    let ground = px(x0, top);
    let covered = |x: f64, y: f64| text.iter().any(|r| x >= r[0] - 1.0 && x <= r[2] + 1.0 && y >= r[1] - 2.0 && y <= r[3] + 2.0);
    let step = 0.5;
    let mut y = top;
    while y <= bottom {
        let mut x = x0;
        while x <= x1 {
            if let Some(p) = px(x, y)
                && Some(p) != ground
                && !covered(x, y)
            {
                return Ok(Some(y));
            }
            x += step;
        }
        y += step;
    }
    Ok(None)
}
