//! Cropping and page sizes. A crop (`Op::Crop`, in `pages.rs`) sets the crop box: what's outside
//! is hidden, not removed (redaction removes). `Op::Uncrop` gives pages back their media box.
//! `Op::Resize` puts pages on other paper (Letter, A4, any size): a new media box and a `cm`
//! around the page's content streams as they are stored, the content scaled to fit or kept at its
//! size and centred, and the annotations moved with it. Content is never decoded or re-encoded.
//! `content_bounds` finds what a page draws, for cropping to it.

use super::stamp::new_stream;
use super::{EditDoc, PageGeom, real, rect_of, rect_obj};
use crate::pdf::Obj;
use crate::util::invalid;
use kurbo::Affine;
use reader_core::{CancelToken, Document, RenderRequest, Result};

/// How content meets its new paper.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Fit {
    /// Scaled up or down to the paper, centred.
    Scale,
    /// At its size, centred; what's past the paper is hidden.
    Centre,
}

/// Give pages (0-based) their whole media box again.
pub fn uncrop(d: &mut EditDoc, pages: &[usize]) -> Result<()> {
    for (i, &p) in pages.iter().enumerate() {
        d.relax(i);
        let pr = d.page(p)?;
        let mut pd = d.get_dict(pr).ok_or_else(|| invalid("page object missing"))?;
        let had = pd.remove(b"CropBox").is_some();
        pd.remove(b"TrimBox");
        pd.remove(b"ArtBox");
        // A crop box the page inherits from its parent: the media box stands in for it.
        let inherited = d.key(pr, b"Parent").and_then(|par| par.as_ref()).and_then(|par| d.inherited(par, b"CropBox")).is_some();
        if inherited {
            let g = PageGeom::of(d, pr);
            pd.set("CropBox", rect_obj(g.media));
        }
        if had || inherited {
            d.set(pr, Obj::Dict(pd));
        }
    }
    Ok(())
}

/// Put pages (0-based) on paper of `size` points (width, height; its orientation follows each
/// page's). The visible part of each page (its crop box) becomes the page.
pub fn resize(d: &mut EditDoc, pages: &[usize], size: [f64; 2], fit: Fit) -> Result<()> {
    if !(size[0] >= 18.0 && size[1] >= 18.0 && size[0] <= 14_400.0 && size[1] <= 14_400.0) {
        return Err(invalid("a page size must be between 18 and 14,400 points (¼ inch to 200 inches)"));
    }
    for (i, &p) in pages.iter().enumerate() {
        d.relax(i);
        let pr = d.page(p)?;
        let g = PageGeom::of(d, pr);
        let mut pd = d.get_dict(pr).ok_or_else(|| invalid("page object missing"))?;
        let unit = d.dget(&pd, b"UserUnit").and_then(|u| u.as_f64()).filter(|u| *u > 0.0).unwrap_or(1.0);
        let v = g.visible();
        let (w0, h0) = (v[2] - v[0], v[3] - v[1]);
        // The paper turned as the page shows, then in the page's own (unturned) units.
        let (dw, dh) = g.size();
        let (mut tw, mut th) = (size[0], size[1]);
        if (dw > dh) != (tw > th) && (tw - th).abs() > 0.5 && (dw - dh).abs() > 0.5 {
            std::mem::swap(&mut tw, &mut th);
        }
        let (uw, uh) = if g.rotate % 180 == 90 { (th / unit, tw / unit) } else { (tw / unit, th / unit) };
        let s = match fit {
            Fit::Scale => (uw / w0).min(uh / h0),
            Fit::Centre => 1.0,
        };
        let m = Affine::new([s, 0.0, 0.0, s, (uw - s * w0) / 2.0 - s * v[0], (uh - s * h0) / 2.0 - s * v[1]]);
        let c = m.as_coeffs();
        // What was hidden stays hidden: the old visible box clips.
        let head = format!(
            "q {} 0 0 {} {} {} cm {} {} {} {} re W n\n",
            real_s(c[0]),
            real_s(c[3]),
            real_s(c[4]),
            real_s(c[5]),
            real_s(v[0]),
            real_s(v[1]),
            real_s(w0),
            real_s(h0)
        );
        let mut contents = vec![Obj::Ref(new_stream(d, head.as_bytes()))];
        match pd.get(b"Contents").cloned() {
            Some(r @ Obj::Ref(_)) => match d.resolve(&r) {
                Obj::Array(a) => contents.extend(a),
                _ => contents.push(r),
            },
            Some(Obj::Array(a)) => contents.extend(a),
            _ => {}
        }
        contents.push(Obj::Ref(new_stream(d, b"\nQ\n")));
        pd.set("Contents", Obj::Array(contents));
        pd.set("MediaBox", rect_obj([0.0, 0.0, uw, uh]));
        for k in [b"CropBox".as_slice(), b"BleedBox", b"TrimBox", b"ArtBox", b"Thumb"] {
            pd.remove(k);
        }
        // Inherited boxes would otherwise come back from the parent.
        if d.key(pr, b"Parent").and_then(|par| par.as_ref()).and_then(|par| d.inherited(par, b"CropBox")).is_some() {
            pd.set("CropBox", rect_obj([0.0, 0.0, uw, uh]));
        }
        if !pd.has(b"Resources")
            && let Some(r) = d.inherited(pr, b"Resources")
        {
            pd.set("Resources", r);
        }
        let annots = d.dget(&pd, b"Annots").and_then(|a| a.as_array().cloned()).unwrap_or_default();
        d.set(pr, Obj::Dict(pd));
        for a in annots {
            move_annot(d, &a, &m);
        }
    }
    Ok(())
}

/// Expand page boxes by `add = [top, right, bottom, left]` in page points (0 or more).
/// Preserves crisp vectors, selectable text, and annotations; never rasterizes.
pub fn expand_pages(d: &mut EditDoc, pages: &[usize], add: [f64; 4], centre: bool) -> Result<()> {
    if !add.iter().all(|v| v.is_finite() && *v >= 0.0) {
        return Err(invalid("expanded margins must be finite and 0 or more"));
    }
    let [top, right, bottom, left] = add;
    for (i, &p) in pages.iter().enumerate() {
        d.relax(i);
        let pr = d.page(p)?;
        let g = PageGeom::of(d, pr);
        let mut pd = d.get_dict(pr).ok_or_else(|| invalid("page object missing"))?;
        let unit = d.dget(&pd, b"UserUnit").and_then(|u| u.as_f64()).filter(|u| *u > 0.0).unwrap_or(1.0);
        let v = g.visible();
        let (w0, h0) = (v[2] - v[0], v[3] - v[1]);
        let (dw, dh) = g.size();
        let new_dw = dw + (left + right) / unit;
        let new_dh = dh + (top + bottom) / unit;
        if !(new_dw * unit <= 14_400.0 && new_dh * unit <= 14_400.0) {
            return Err(invalid("a page size must be at most 14,400 points (200 inches)"));
        }
        let (new_uw, new_uh) = if g.rotate % 180 == 90 { (new_dh, new_dw) } else { (new_dw, new_dh) };
        // Where the old page sits in the expanded page, in displayed coordinates (origin
        // bottom-left, y up), then mapped through the page's rotation back into user space.
        let (dx_disp, dy_disp) = if centre {
            ((new_dw - dw) / 2.0, (new_dh - dh) / 2.0)
        } else {
            (left / unit, bottom / unit)
        };
        let offset_down = (dx_disp, (new_dh - dh) - dy_disp);
        let new_g = PageGeom { media: [0.0, 0.0, new_uw, new_uh], crop: [0.0, 0.0, new_uw, new_uh], rotate: g.rotate };
        let m = new_g.to_page().inverse() * Affine::translate(offset_down) * g.to_page();
        let c = m.as_coeffs();
        let t = Affine::translate((c[4], c[5]));
        let head = format!(
            "q 1 0 0 1 {} {} cm {} {} {} {} re W n\n",
            real_s(c[4]),
            real_s(c[5]),
            real_s(v[0]),
            real_s(v[1]),
            real_s(w0),
            real_s(h0)
        );
        let mut contents = vec![Obj::Ref(new_stream(d, head.as_bytes()))];
        match pd.get(b"Contents").cloned() {
            Some(r @ Obj::Ref(_)) => match d.resolve(&r) {
                Obj::Array(a) => contents.extend(a),
                _ => contents.push(r),
            },
            Some(Obj::Array(a)) => contents.extend(a),
            _ => {}
        }
        contents.push(Obj::Ref(new_stream(d, b"\nQ\n")));
        pd.set("Contents", Obj::Array(contents));
        pd.set("MediaBox", rect_obj([0.0, 0.0, new_uw, new_uh]));
        for k in [b"CropBox".as_slice(), b"BleedBox", b"TrimBox", b"ArtBox", b"Thumb"] {
            pd.remove(k);
        }
        // Inherited boxes would otherwise come back from the parent.
        if d.key(pr, b"Parent").and_then(|par| par.as_ref()).and_then(|par| d.inherited(par, b"CropBox")).is_some() {
            pd.set("CropBox", rect_obj([0.0, 0.0, new_uw, new_uh]));
        }
        if !pd.has(b"Resources")
            && let Some(r) = d.inherited(pr, b"Resources")
        {
            pd.set("Resources", r);
        }
        let annots = d.dget(&pd, b"Annots").and_then(|a| a.as_array().cloned()).unwrap_or_default();
        d.set(pr, Obj::Dict(pd));
        for a in annots {
            move_annot(d, &a, &t);
        }
    }
    Ok(())
}

fn real_s(v: f64) -> String {
    let mut b = Vec::new();
    crate::pdf::obj::write_real(&mut b, v);
    String::from_utf8(b).unwrap_or_else(|_| "0".into())
}

/// An annotation moved and scaled with its page's content (`m` keeps axes: scale and shift).
pub(super) fn move_annot(d: &mut EditDoc, a: &Obj, m: &Affine) {
    let Some(r) = a.as_ref() else { return };
    let Some(mut ad) = d.get_dict(r) else { return };
    let c = m.as_coeffs();
    let (s, tx, ty) = (c[0], c[4], c[5]);
    let pts = |d: &EditDoc, o: &Obj| -> Option<Obj> {
        let v: Vec<f64> = d.resolve(o).as_array()?.iter().filter_map(|x| d.resolve(x).as_f64()).collect();
        Some(Obj::Array(v.chunks(2).flat_map(|p| [real(s * p[0] + tx), real(s * p.get(1).copied().unwrap_or(0.0) + ty)]).collect()))
    };
    if let Some(rect) = ad.get(b"Rect").and_then(|o| rect_of(d, o)) {
        ad.set("Rect", rect_obj([s * rect[0] + tx, s * rect[1] + ty, s * rect[2] + tx, s * rect[3] + ty]));
    }
    for k in [b"QuadPoints".as_slice(), b"L", b"Vertices", b"CL"] {
        if let Some(v) = ad.get(k).and_then(|o| pts(d, o)) {
            ad.set(k, v);
        }
    }
    if let Some(Obj::Array(strokes)) = ad.get(b"InkList").map(|o| d.resolve(o)) {
        let moved: Vec<Obj> = strokes.iter().filter_map(|st| pts(d, st)).collect();
        ad.set("InkList", Obj::Array(moved));
    }
    if let Some(rd) = ad.get(b"RD").map(|o| d.resolve(o)).and_then(|o| o.as_array().cloned()) {
        ad.set("RD", Obj::Array(rd.iter().filter_map(|x| d.resolve(x).as_f64()).map(|x| real(s * x)).collect()));
    }
    d.set(r, Obj::Dict(ad));
}

/// What page `page` draws, as a page-space box (points from the shown page's top-left), found by
/// rendering it: anything darker than near-white counts. `None` for a blank page.
pub fn content_bounds(doc: &Document, page: usize) -> Result<Option<[f64; 4]>> {
    let size = doc.page_size(page)?;
    // One pixel a point, fewer for very large pages (a 1 m map stays under 16 M pixels).
    let scale = (16e6 / (size.w as f64 * size.h as f64).max(1.0)).sqrt().min(1.0) as f32;
    let b = doc.render(&RenderRequest::page(page, scale), &CancelToken::new())?;
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for y in 0..b.height {
        let row = &b.data[(y * b.width * 4) as usize..((y + 1) * b.width * 4) as usize];
        for (x, px) in row.as_chunks::<4>().0.iter().enumerate() {
            if px[0].min(px[1]).min(px[2]) < 245 {
                let x = x as u32;
                x0 = x0.min(x);
                x1 = x1.max(x + 1);
                y0 = y0.min(y);
                y1 = y1.max(y + 1);
            }
        }
    }
    if x0 == u32::MAX {
        return Ok(None);
    }
    let k = 1.0 / scale as f64;
    Ok(Some([x0 as f64 * k, y0 as f64 * k, (x1 as f64 * k).min(size.w as f64), (y1 as f64 * k).min(size.h as f64)]))
}
