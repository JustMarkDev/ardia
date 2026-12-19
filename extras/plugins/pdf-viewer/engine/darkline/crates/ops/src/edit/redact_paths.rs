//! Redaction of vector graphics (paths: drawings, signatures, text turned to outlines). What a path
//! draws under an area is removed from the file, not covered: a subpath that touches an area is
//! flattened and clipped to the outside of the areas, so the page looks the same around them and
//! none of its geometry is left inside. Fills and clipping paths are clipped as polygons
//! (Sutherland-Hodgman) against the outside of each area, taken as four disjoint convex regions, so
//! the fill rule gives the same coverage outside the areas; strokes keep the parts of each segment
//! outside the areas, joined into runs. Subpaths that don't touch an area are written as they were.

use super::content::Operation;
use crate::pdf::Obj;
use kurbo::{Affine, BezPath, PathEl, Point, Shape};

/// How far a flattened curve may stray from the curve, in page space (points).
const FLATTEN: f64 = 0.05;

/// One subpath: the operators that built it, and its geometry (user space).
struct Sub {
    ops: Vec<Operation>,
    geom: BezPath,
}

/// The path being built, until the operator that paints (or discards) it.
#[derive(Default)]
pub(super) struct PathBuild {
    subs: Vec<Sub>,
    /// `W` or `W*`: the path also clips.
    clip: Option<Operation>,
    cur: Point,
}

fn num(o: &Operation, i: usize) -> f64 {
    o.operands.get(i).and_then(|x| x.as_f64()).unwrap_or(0.0)
}

fn pt(o: &Operation, i: usize) -> Point {
    Point::new(num(o, i), num(o, i + 1))
}

impl PathBuild {
    pub(super) fn is_empty(&self) -> bool {
        self.subs.is_empty() && self.clip.is_none()
    }

    /// A path construction or clipping operator.
    pub(super) fn push(&mut self, op: Operation) {
        let start = matches!(op.operator.as_str(), "m" | "re") || self.subs.is_empty();
        if matches!(op.operator.as_str(), "W" | "W*") {
            self.clip = Some(op);
            return;
        }
        if start {
            self.subs.push(Sub { ops: Vec::new(), geom: BezPath::new() });
        }
        let s = self.subs.last_mut().expect("a subpath");
        match op.operator.as_str() {
            "m" => {
                self.cur = pt(&op, 0);
                s.geom.move_to(self.cur);
            }
            "l" => {
                self.cur = pt(&op, 0);
                s.geom.line_to(self.cur);
            }
            "c" => {
                let (a, b, c) = (pt(&op, 0), pt(&op, 2), pt(&op, 4));
                s.geom.curve_to(a, b, c);
                self.cur = c;
            }
            "v" => {
                let (b, c) = (pt(&op, 0), pt(&op, 2));
                s.geom.curve_to(self.cur, b, c);
                self.cur = c;
            }
            "y" => {
                let (a, c) = (pt(&op, 0), pt(&op, 2));
                s.geom.curve_to(a, c, c);
                self.cur = c;
            }
            "h" => s.geom.close_path(),
            "re" => {
                let (x, y, w, h) = (num(&op, 0), num(&op, 1), num(&op, 2), num(&op, 3));
                s.geom.move_to((x, y));
                s.geom.line_to((x + w, y));
                s.geom.line_to((x + w, y + h));
                s.geom.line_to((x, y + h));
                s.geom.close_path();
                self.cur = Point::new(x, y);
            }
            _ => {}
        }
        s.ops.push(op);
    }

    /// The path's bounds in the space `ctm` maps to (control points included), if it has any.
    pub(super) fn bbox(&self, ctm: Affine) -> Option<kurbo::Rect> {
        self.subs.iter().map(|s| (ctm * s.geom.clone()).bounding_box()).reduce(|a, b| a.union(b))
    }

    /// Whether any subpath reaches into `rects`.
    pub(super) fn touches(&self, ctm: Affine, rects: &[[f64; 4]]) -> bool {
        self.subs.iter().any(|s| {
            let b = (ctm * s.geom.clone()).bounding_box();
            rects.iter().any(|r| b.x0 <= r[2] && b.x1 >= r[0] && b.y0 <= r[3] && b.y1 >= r[1])
        })
    }

    /// Whether the path also clips (`W`, `W*`).
    pub(super) fn clips(&self) -> bool {
        self.clip.is_some()
    }

    /// The operators as they were (for a path left alone).
    pub(super) fn take_ops(&mut self) -> Vec<Operation> {
        let mut out: Vec<Operation> = std::mem::take(&mut self.subs).into_iter().flat_map(|s| s.ops).collect();
        out.extend(self.clip.take());
        out
    }

    /// The operators that draw the path with `paint` under `ctm`, with what lies in `rects` (the
    /// space `ctm` maps to) removed; and whether anything was.
    pub(super) fn finish(&mut self, paint: Operation, ctm: Affine, rects: &[[f64; 4]]) -> (Vec<Operation>, bool) {
        let touches = |s: &Sub| {
            let b = (ctm * s.geom.clone()).bounding_box();
            rects.iter().any(|r| b.x0 <= r[2] && b.x1 >= r[0] && b.y0 <= r[3] && b.y1 >= r[1])
        };
        if !self.subs.iter().any(touches) {
            let mut out = self.take_ops();
            out.push(paint);
            return (out, false);
        }
        let subs = std::mem::take(&mut self.subs);
        let clip = self.clip.take();
        // A path that can't be drawn back in user space draws nothing visible: it goes.
        if ctm.determinant().abs() < 1e-12 {
            return (clip.map(|_| empty_clip()).unwrap_or_default(), true);
        }
        let back = ctm.inverse();
        let p = paint.operator.as_str();
        let (fills, strokes) = match p {
            "f" | "F" | "f*" => (true, false),
            "S" | "s" => (false, true),
            "B" | "B*" | "b" | "b*" => (true, true),
            _ => (false, false),
        };
        let closes = matches!(p, "s" | "b" | "b*");
        let even_odd = matches!(p, "f*" | "B*" | "b*");
        let mut polys: Vec<Operation> = Vec::new();
        let mut lines: Vec<Operation> = Vec::new();
        for s in &subs {
            if !touches(s) {
                polys.extend(s.ops.iter().cloned());
                lines.extend(s.ops.iter().cloned());
                if closes {
                    lines.push(Operation::new("h", vec![]));
                }
                continue;
            }
            let contours = flatten(&(ctm * s.geom.clone()));
            if fills || clip.is_some() {
                let mut pieces: Vec<Vec<Point>> = contours.iter().map(|(c, _)| c.clone()).collect();
                for r in rects {
                    pieces = pieces.iter().flat_map(|c| outside_polygon(c, r)).collect();
                }
                for c in pieces.iter().filter(|c| c.len() >= 3) {
                    polys.extend(contour_ops(c, true, back));
                }
            }
            if strokes {
                for (c, closed) in &contours {
                    let closed = *closed || closes;
                    match outside_polyline(c, closed, rects) {
                        Kept::All => lines.extend(contour_ops(c, closed, back)),
                        Kept::Runs(runs) => runs.iter().filter(|r| r.len() >= 2).for_each(|r| lines.extend(contour_ops(r, false, back))),
                    }
                }
            }
        }
        let mut out = Vec::new();
        if let Some(w) = clip {
            if polys.is_empty() {
                out.extend(empty_clip());
            } else {
                out.extend(polys.iter().cloned());
                out.push(w);
                out.push(Operation::new("n", vec![]));
            }
        }
        if fills && !polys.is_empty() {
            out.extend(polys);
            out.push(Operation::new(if even_odd { "f*" } else { "f" }, vec![]));
        }
        if strokes && !lines.is_empty() {
            out.extend(lines);
            out.push(Operation::new("S", vec![]));
        }
        (out, true)
    }
}

/// A clip to nothing: what a clipping path entirely under the areas leaves.
fn empty_clip() -> Vec<Operation> {
    vec![Operation::new("re", vec![Obj::Int(0), Obj::Int(0), Obj::Int(0), Obj::Int(0)]), Operation::new("W", vec![]), Operation::new("n", vec![])]
}

/// A path's contours as polylines, each with whether it's closed.
fn flatten(p: &BezPath) -> Vec<(Vec<Point>, bool)> {
    let mut out: Vec<(Vec<Point>, bool)> = Vec::new();
    kurbo::flatten(p.iter(), FLATTEN, |el| match el {
        PathEl::MoveTo(q) => out.push((vec![q], false)),
        PathEl::LineTo(q) => {
            if let Some((c, _)) = out.last_mut() {
                c.push(q);
            }
        }
        PathEl::ClosePath => {
            if let Some(last) = out.last_mut() {
                last.1 = true;
            }
        }
        _ => {}
    });
    out
}

/// Operators drawing `c` (page space) back in user space.
fn contour_ops(c: &[Point], closed: bool, back: Affine) -> Vec<Operation> {
    let n = |v: f64| Obj::Real((v * 1000.0).round() / 1000.0);
    let mut out = Vec::with_capacity(c.len() + 1);
    for (i, p) in c.iter().enumerate() {
        let q = back * *p;
        out.push(Operation::new(if i == 0 { "m" } else { "l" }, vec![n(q.x), n(q.y)]));
    }
    if closed {
        out.push(Operation::new("h", vec![]));
    }
    out
}

/// A half-plane: a x + b y + c >= 0.
type Half = (f64, f64, f64);

/// The outside of `r` as four disjoint convex regions: left, right, below and above it.
fn regions(r: &[f64; 4]) -> [Vec<Half>; 4] {
    let [x0, y0, x1, y1] = *r;
    [
        vec![(-1.0, 0.0, x0)],
        vec![(1.0, 0.0, -x1)],
        vec![(1.0, 0.0, -x0), (-1.0, 0.0, x1), (0.0, -1.0, y0)],
        vec![(1.0, 0.0, -x0), (-1.0, 0.0, x1), (0.0, 1.0, -y1)],
    ]
}

/// The parts of polygon `c` outside `r`, one per region it reaches.
fn outside_polygon(c: &[Point], r: &[f64; 4]) -> Vec<Vec<Point>> {
    regions(r).iter().map(|reg| reg.iter().fold(c.to_vec(), |poly, h| clip_half(&poly, *h))).filter(|p| p.len() >= 3).collect()
}

/// Sutherland-Hodgman: polygon `poly` cut to half-plane `h`.
fn clip_half(poly: &[Point], h: Half) -> Vec<Point> {
    let side = |p: Point| h.0 * p.x + h.1 * p.y + h.2;
    let mut out = Vec::with_capacity(poly.len() + 4);
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        let (sa, sb) = (side(a), side(b));
        if sa >= 0.0 {
            out.push(a);
        }
        if (sa >= 0.0) != (sb >= 0.0) {
            let t = sa / (sa - sb);
            out.push(a + (b - a) * t);
        }
    }
    out
}

enum Kept {
    All,
    Runs(Vec<Vec<Point>>),
}

/// The parts of polyline `c` (with its closing segment when `closed`) outside every rectangle.
fn outside_polyline(c: &[Point], closed: bool, rects: &[[f64; 4]]) -> Kept {
    let mut segs: Vec<(Point, Point)> = c.windows(2).map(|w| (w[0], w[1])).collect();
    if closed && c.len() > 2 {
        segs.push((c[c.len() - 1], c[0]));
    }
    let mut runs: Vec<Vec<Point>> = Vec::new();
    let mut all = true;
    // Whether the last run ends where the next segment starts (kept through to its end).
    let mut open = false;
    for (a, b) in segs {
        let mut kept = vec![(0.0, 1.0)];
        for r in rects {
            if let Some((t0, t1)) = inside(a, b, r) {
                kept = kept.into_iter().flat_map(|(s, e): (f64, f64)| [(s, e.min(t0)), (s.max(t1), e)]).filter(|(s, e)| e - s > 1e-9).collect();
            }
        }
        if kept != [(0.0, 1.0)] {
            all = false;
        }
        for (s, e) in kept {
            let (p, q) = (a + (b - a) * s, a + (b - a) * e);
            if open && s == 0.0 {
                runs.last_mut().expect("an open run").push(q);
            } else {
                runs.push(vec![p, q]);
            }
            open = e == 1.0;
        }
    }
    if all { Kept::All } else { Kept::Runs(runs) }
}

/// Liang-Barsky: where segment a-b is inside `r`, as parameters, if it is anywhere.
fn inside(a: Point, b: Point, r: &[f64; 4]) -> Option<(f64, f64)> {
    let d = b - a;
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (p, q) in [(-d.x, a.x - r[0]), (d.x, r[2] - a.x), (-d.y, a.y - r[1]), (d.y, r[3] - a.y)] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                t0 = t0.max(t);
            } else {
                t1 = t1.min(t);
            }
        }
    }
    (t0 < t1).then_some((t0, t1))
}
