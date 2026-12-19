//! Vector shapes drawn on pages: rectangles (square or rounded), lines, ellipses, polygons,
//! polylines and free paths, filled and/or stroked, with dashes, caps and joins, constant opacity,
//! an optional clip and rotation about the shape's own centre, over or beneath the page's content.
//!
//! Coordinates are page space: points from the displayed page's top-left, y down. A path is
//! converted to user space through [`PageGeom::of`], so shapes sit the same way on rotated and
//! cropped pages.

use super::images::fmt;
use super::stamp::{add_content, add_resource};
use super::{EditDoc, PageGeom};
use crate::pdf::{Dict, Obj, Ref};
use crate::util::invalid;
use kurbo::{Affine, Point};
use reader_core::Result;
use std::fmt::Write as _;

/// The circle-to-Bézier constant: a quarter circle's control points at this share of the radius.
const KAPPA: f64 = 0.5522847498;

/// One step of a path, in page space.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum PathOp {
    MoveTo([f64; 2]),
    LineTo([f64; 2]),
    CubicTo([f64; 2], [f64; 2], [f64; 2]),
    Close,
}

/// A shape, in page space; points are `[x, y]`, rectangles `[x0, y0, x1, y1]`.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum ShapeCmd {
    /// A rectangle, its corners rounded by `radius` points (a cubic at each when above 0).
    Rect { rect: [f64; 4], #[serde(default)] radius: f64 },
    Line { from: [f64; 2], to: [f64; 2] },
    /// An ellipse filling `rect`.
    Ellipse { rect: [f64; 4] },
    /// A closed polygon.
    Polygon { points: Vec<[f64; 2]> },
    /// An open polyline.
    PolyLine { points: Vec<[f64; 2]> },
    /// A path of segments; `even_odd` fills by the even-odd rule.
    Path { ops: Vec<PathOp>, #[serde(default)] even_odd: bool },
}

impl ShapeCmd {
    /// The shape as path steps (a rect, ellipse and polygon closed).
    pub fn path(&self) -> Vec<PathOp> {
        match self {
            ShapeCmd::Rect { rect, radius } => rect_path(*rect, *radius),
            ShapeCmd::Line { from, to } => vec![PathOp::MoveTo(*from), PathOp::LineTo(*to)],
            ShapeCmd::Ellipse { rect } => ellipse_path(*rect),
            ShapeCmd::Polygon { points } | ShapeCmd::PolyLine { points } => {
                let mut out = Vec::with_capacity(points.len() + 1);
                if let Some((first, rest)) = points.split_first() {
                    out.push(PathOp::MoveTo(*first));
                    out.extend(rest.iter().map(|p| PathOp::LineTo(*p)));
                    if matches!(self, ShapeCmd::Polygon { .. }) {
                        out.push(PathOp::Close);
                    }
                }
                out
            }
            ShapeCmd::Path { ops, .. } => ops.clone(),
        }
    }

    /// Whether a fill uses the even-odd rule.
    pub fn even_odd(&self) -> bool {
        matches!(self, ShapeCmd::Path { even_odd: true, .. })
    }

    /// A box around the shape (control points included), in page space.
    pub fn bounds(&self) -> [f64; 4] {
        match self {
            ShapeCmd::Rect { rect, .. } | ShapeCmd::Ellipse { rect } => norm(*rect),
            ShapeCmd::Line { from, to } => {
                let [a, b] = [*from, *to];
                [a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1])]
            }
            ShapeCmd::Polygon { points } | ShapeCmd::PolyLine { points } => points_bounds(points),
            ShapeCmd::Path { ops, .. } => {
                let mut points = Vec::new();
                for op in ops {
                    match op {
                        PathOp::MoveTo(p) | PathOp::LineTo(p) => points.push(*p),
                        PathOp::CubicTo(a, b, c) => points.extend([*a, *b, *c]),
                        PathOp::Close => {}
                    }
                }
                points_bounds(&points)
            }
        }
    }
}

fn norm([x0, y0, x1, y1]: [f64; 4]) -> [f64; 4] {
    [x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)]
}

fn points_bounds(points: &[[f64; 2]]) -> [f64; 4] {
    if points.is_empty() {
        return [0.0; 4];
    }
    [
        points.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min),
        points.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min),
        points.iter().map(|p| p[0]).fold(f64::NEG_INFINITY, f64::max),
        points.iter().map(|p| p[1]).fold(f64::NEG_INFINITY, f64::max),
    ]
}

fn rect_path(rect: [f64; 4], radius: f64) -> Vec<PathOp> {
    let [x0, y0, x1, y1] = norm(rect);
    let (w, h) = (x1 - x0, y1 - y0);
    let r = radius.clamp(0.0, w.min(h) / 2.0);
    if r <= 0.0 {
        return vec![PathOp::MoveTo([x0, y0]), PathOp::LineTo([x1, y0]), PathOp::LineTo([x1, y1]), PathOp::LineTo([x0, y1]), PathOp::Close];
    }
    let k = KAPPA * r;
    vec![
        PathOp::MoveTo([x0 + r, y0]),
        PathOp::LineTo([x1 - r, y0]),
        PathOp::CubicTo([x1 - r + k, y0], [x1, y0 + r - k], [x1, y0 + r]),
        PathOp::LineTo([x1, y1 - r]),
        PathOp::CubicTo([x1, y1 - r + k], [x1 - r + k, y1], [x1 - r, y1]),
        PathOp::LineTo([x0 + r, y1]),
        PathOp::CubicTo([x0 + r - k, y1], [x0, y1 - r + k], [x0, y1 - r]),
        PathOp::LineTo([x0, y0 + r]),
        PathOp::CubicTo([x0, y0 + r - k], [x0 + r - k, y0], [x0 + r, y0]),
        PathOp::Close,
    ]
}

fn ellipse_path(rect: [f64; 4]) -> Vec<PathOp> {
    let [x0, y0, x1, y1] = norm(rect);
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let (rx, ry) = ((x1 - x0) / 2.0, (y1 - y0) / 2.0);
    let (kx, ky) = (KAPPA * rx, KAPPA * ry);
    vec![
        PathOp::MoveTo([cx + rx, cy]),
        PathOp::CubicTo([cx + rx, cy + ky], [cx + kx, cy + ry], [cx, cy + ry]),
        PathOp::CubicTo([cx - kx, cy + ry], [cx - rx, cy + ky], [cx - rx, cy]),
        PathOp::CubicTo([cx - rx, cy - ky], [cx - kx, cy - ry], [cx, cy - ry]),
        PathOp::CubicTo([cx + kx, cy - ry], [cx + rx, cy - ky], [cx + rx, cy]),
        PathOp::Close,
    ]
}

/// How a shape is painted: a fill, a stroke, or both, with constant opacity (`/ca` and `/CA`, not
/// a soft mask).
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PaintStyle {
    /// RGB, 0..1; none: not filled.
    pub fill: Option<[f64; 3]>,
    /// RGB, 0..1; none: not stroked.
    pub stroke: Option<[f64; 3]>,
    /// Points.
    pub stroke_width: f64,
    /// Dash pattern, points; each entry is above 0 (others are dropped).
    pub dash: Vec<f64>,
    pub dash_phase: f64,
    /// 0 butt, 1 round, 2 projecting square.
    pub line_cap: u8,
    /// 0 miter, 1 round, 2 bevel.
    pub line_join: u8,
    pub fill_opacity: f64,
    pub stroke_opacity: f64,
}

impl Default for PaintStyle {
    fn default() -> Self {
        PaintStyle { fill: None, stroke: Some([0.0, 0.0, 0.0]), stroke_width: 1.0, dash: Vec::new(), dash_phase: 0.0, line_cap: 0, line_join: 0, fill_opacity: 1.0, stroke_opacity: 1.0 }
    }
}

/// One shape drawn on a page, as page space.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct DrawItem {
    pub shape: ShapeCmd,
    #[serde(default)]
    pub style: PaintStyle,
    /// Degrees counter-clockwise, about the shape's box centre.
    #[serde(default)]
    pub rotate_deg: f64,
    /// A page-space box the shape is clipped to.
    #[serde(default)]
    pub clip_rect: Option<[f64; 4]>,
    /// Draw beneath the page's own content.
    #[serde(default)]
    pub under: bool,
    /// An optional content group (layer) the shape belongs to.
    #[serde(default)]
    pub ocg: Option<Ref>,
}

/// A path from concise SVG-like tokens: `M x y`, `L x y`, `C x1 y1 x2 y2 x y`, `Z` (or their
/// lower-case relative forms), numbers separated by spaces or commas. Repeat the coordinates
/// after a command to repeat it (`M` then pairs are line-to's, as SVG does).
pub fn parse_path(spec: &str) -> Result<Vec<PathOp>> {
    #[derive(Clone, Copy, PartialEq)]
    enum T {
        Cmd(char),
        Num(f64),
    }
    let mut toks = Vec::new();
    let mut cur = String::new();
    let flush = |cur: &mut String, toks: &mut Vec<T>| -> Result<()> {
        if !cur.is_empty() {
            let v: f64 = cur.parse().map_err(|_| invalid(format!("\"{cur}\" isn't a number in the path")))?;
            if !v.is_finite() {
                return Err(invalid("a path coordinate isn't finite"));
            }
            toks.push(T::Num(v));
            cur.clear();
        }
        Ok(())
    };
    for ch in spec.chars() {
        if ch.is_ascii_alphabetic() {
            flush(&mut cur, &mut toks)?;
            toks.push(T::Cmd(ch));
        } else if ch == ',' || ch.is_whitespace() {
            flush(&mut cur, &mut toks)?;
        } else {
            cur.push(ch);
        }
    }
    flush(&mut cur, &mut toks)?;
    let mut ops = Vec::new();
    let mut i = 0;
    let mut at = [0.0f64; 2];
    let mut last: Option<(char, bool)> = None;
    let num = |i: &mut usize| -> Result<f64> {
        match toks.get(*i) {
            Some(T::Num(v)) => {
                *i += 1;
                Ok(*v)
            }
            _ => Err(invalid("the path ends before its coordinates")),
        }
    };
    while i < toks.len() {
        if let T::Cmd(c) = toks[i] {
            i += 1;
            let rel = c.is_ascii_lowercase();
            let c = c.to_ascii_uppercase();
            if c == 'Z' {
                ops.push(PathOp::Close);
                last = None;
                continue;
            }
            if !matches!(c, 'M' | 'L' | 'C') {
                return Err(invalid(format!("no command \"{c}\" in a path: M, L, C or Z")));
            }
            last = Some((c, rel));
            continue;
        }
        let Some((c, rel)) = last else { return Err(invalid("a path starts with a number: give M x y first")) };
        fn abs(rel: bool, at: [f64; 2], x: f64, y: f64) -> [f64; 2] {
            if rel { [x + at[0], y + at[1]] } else { [x, y] }
        }
        match c {
            'M' => {
                let (x, y) = (num(&mut i)?, num(&mut i)?);
                at = abs(rel, at, x, y);
                ops.push(PathOp::MoveTo(at));
                last = Some(('L', rel));
            }
            'L' => {
                let (x, y) = (num(&mut i)?, num(&mut i)?);
                at = abs(rel, at, x, y);
                ops.push(PathOp::LineTo(at));
            }
            'C' => {
                let a = abs(rel, at, num(&mut i)?, num(&mut i)?);
                let b = abs(rel, at, num(&mut i)?, num(&mut i)?);
                at = abs(rel, at, num(&mut i)?, num(&mut i)?);
                ops.push(PathOp::CubicTo(a, b, at));
            }
            _ => unreachable!(),
        }
    }
    if ops.is_empty() {
        return Err(invalid("a path needs at least one point"));
    }
    Ok(ops)
}

fn pivot(b: [f64; 4], rotate: f64) -> Affine {
    if rotate == 0.0 {
        return Affine::IDENTITY;
    }
    let (cx, cy) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
    Affine::translate((cx, cy)) * Affine::rotate(-rotate.to_radians()) * Affine::translate((-cx, -cy))
}

/// Draw `items` on page `page` (0-based), in order, each over or beneath the page's content.
pub fn draw(d: &mut EditDoc, page: usize, items: &[DrawItem]) -> Result<()> {
    if items.is_empty() {
        return Ok(());
    }
    let pid = d.page(page)?;
    let g = PageGeom::of(d, pid);
    let mut pd = d.get_dict(pid).ok_or_else(|| invalid("page object missing"))?;
    let mut over = String::new();
    let mut under = String::new();
    for (i, item) in items.iter().enumerate() {
        d.relax(i);
        let content = item_ops(d, pid, &mut pd, &g, item)?;
        if item.under {
            under.push_str(&content);
        } else {
            over.push_str(&content);
        }
    }
    if !under.is_empty() {
        add_content(d, &mut pd, under.as_bytes(), true);
    }
    if !over.is_empty() {
        add_content(d, &mut pd, over.as_bytes(), false);
    }
    d.set(pid, Obj::Dict(pd));
    Ok(())
}

/// One item's operators, in a `q … Q` of its own, its resources added to the page's `pd`.
fn item_ops(d: &mut EditDoc, pid: Ref, pd: &mut Dict, g: &PageGeom, item: &DrawItem) -> Result<String> {
    let style = &item.style;
    let b = item.shape.bounds();
    let p = pivot(b, item.rotate_deg);
    let to_user = g.to_page().inverse() * p;
    let point = |q: [f64; 2]| to_user * Point::new(q[0], q[1]);
    let mut s = String::from("q\n");
    // Constant alpha, not a soft mask: one /ExtGState holds both the fill's and the stroke's.
    let (fo, so) = (style.fill_opacity.clamp(0.0, 1.0), style.stroke_opacity.clamp(0.0, 1.0));
    if fo < 1.0 || so < 1.0 {
        let mut gs = Dict::new();
        gs.set("Type", Obj::name(b"ExtGState"));
        gs.set("ca", super::real(fo));
        gs.set("CA", super::real(so));
        let r = d.add(Obj::Dict(gs));
        let name = add_resource(d, pid, pd, b"ExtGState", "RdrGS", r);
        let _ = writeln!(s, "/{name} gs");
    }
    if let Some(c) = item.clip_rect {
        // The clip turns with the shape (a bare re would be axis-aligned in user space).
        let [x0, y0, x1, y1] = norm(c);
        let corners = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]].map(point);
        for (i, q) in corners.iter().enumerate() {
            let _ = writeln!(s, "{} {} {}", fmt(q.x), fmt(q.y), if i == 0 { "m" } else { "l" });
        }
        s.push_str("h W n\n");
    }
    let oc = item.ocg.map(|r| add_resource(d, pid, pd, b"Properties", "RdrOC", r));
    if let Some(name) = &oc {
        let _ = writeln!(s, "/OC /{name} BDC");
    }
    // The path, its points in user space.
    for op in item.shape.path() {
        match op {
            PathOp::MoveTo(q) => {
                let q = point(q);
                let _ = writeln!(s, "{} {} m", fmt(q.x), fmt(q.y));
            }
            PathOp::LineTo(q) => {
                let q = point(q);
                let _ = writeln!(s, "{} {} l", fmt(q.x), fmt(q.y));
            }
            PathOp::CubicTo(a, b, c) => {
                let (a, b, c) = (point(a), point(b), point(c));
                let _ = writeln!(s, "{} {} {} {} {} {} c", fmt(a.x), fmt(a.y), fmt(b.x), fmt(b.y), fmt(c.x), fmt(c.y));
            }
            PathOp::Close => s.push_str("h\n"),
        }
    }
    // Paint: the colours and stroke state first, then the operator.
    let mut paints = false;
    if let Some(c) = style.fill {
        let _ = writeln!(s, "{} {} {} rg", fmt(c[0]), fmt(c[1]), fmt(c[2]));
        paints = true;
    }
    if let Some(c) = style.stroke {
        let _ = writeln!(s, "{} {} {} RG", fmt(c[0]), fmt(c[1]), fmt(c[2]));
        let width = if style.stroke_width.is_finite() && style.stroke_width > 0.0 { style.stroke_width } else { 1.0 };
        let _ = writeln!(s, "{} w", fmt(width));
        let _ = writeln!(s, "{} J {} j", style.line_cap.min(2), style.line_join.min(2));
        let dash: Vec<f64> = style.dash.iter().copied().filter(|d| d.is_finite() && *d > 0.0).take(32).collect();
        if dash.is_empty() {
            s.push_str("[] 0 d\n");
        } else {
            let list = dash.iter().map(|v| fmt(*v)).collect::<Vec<_>>().join(" ");
            let phase = if style.dash_phase.is_finite() { style.dash_phase } else { 0.0 };
            let _ = writeln!(s, "[{list}] {} d", fmt(phase));
        }
        paints = true;
    }
    if !paints {
        return Err(invalid("a shape needs a fill or a stroke to draw"));
    }
    let even = item.shape.even_odd();
    match (style.fill.is_some(), style.stroke.is_some()) {
        (true, true) => s.push_str(if even { "B*\n" } else { "B\n" }),
        (true, false) => s.push_str(if even { "f*\n" } else { "f\n" }),
        (false, true) => s.push_str("S\n"),
        (false, false) => unreachable!("a shape needs a fill or a stroke"),
    }
    if oc.is_some() {
        s.push_str("EMC\n");
    }
    s.push_str("Q\n");
    Ok(s)
}