//! Blocks and reading order.
//!
//! Lines are deskewed by the page's dominant text angle, grouped into blocks
//! (paragraphs, labels), and blocks are ordered by a recursive XY-cut that
//! prefers column splits when both sides hold running text, so multi-column
//! pages read column by column while tables and figure labels read by rows.

use crate::types::{Block, Direction, Line, Point, Quad, Rect};

fn rotate(p: Point, c: f32, s: f32) -> Point {
    Point::new(p.x * c - p.y * s, p.x * s + p.y * c)
}

fn median(mut v: Vec<f32>) -> Option<f32> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    Some(v[v.len() / 2])
}

struct Item {
    rect: Rect,
    lines: usize,
}

pub(crate) fn build_blocks(lines: Vec<Line>) -> Vec<Block> {
    if lines.is_empty() {
        return Vec::new();
    }
    // Dominant angle of horizontal-script lines (vertical lines count as -90).
    let angles: Vec<f32> = lines
        .iter()
        .filter(|l| l.quad.length() > 1.5 * l.quad.thickness() || l.direction == Direction::Ttb)
        .map(|l| {
            let a = l.quad.angle();
            if l.direction == Direction::Ttb { a - std::f32::consts::FRAC_PI_2 } else { a }
        })
        .collect();
    let theta = median(angles).unwrap_or(0.0);
    let (c, s) = ((-theta).cos(), (-theta).sin());
    let lines = merge_fragments(lines, c, s);
    let vertical = lines.iter().filter(|l| l.direction == Direction::Ttb).count() * 2 > lines.len();
    let rtl = lines.iter().filter(|l| l.direction == Direction::Rtl).count() * 2 > lines.len();

    // Deskewed rect per line; for vertical pages transpose so columns become rows.
    // Each line's own length and thickness around its deskewed centre, so
    // residual slant (perspective, curl) does not inflate the boxes.
    let rects: Vec<Rect> = lines
        .iter()
        .map(|l| {
            let cen = rotate(l.quad.center(), c, s);
            let (len, th) = (l.quad.length(), l.quad.thickness());
            let r = if l.direction == Direction::Ttb {
                Rect::new(cen.x - th / 2.0, cen.y - len / 2.0, th, len)
            } else {
                Rect::new(cen.x - len / 2.0, cen.y - th / 2.0, len, th)
            };
            if vertical { Rect::new(r.y, -r.right(), r.height, r.width) } else { r }
        })
        .collect();
    let med_h = median(rects.iter().map(|r| r.height).collect()).unwrap_or(10.0).max(1.0);

    // Group lines into blocks, top to bottom.
    let mut order: Vec<usize> = (0..lines.len()).collect();
    order.sort_by(|&a, &b| rects[a].y.partial_cmp(&rects[b].y).unwrap());
    let mut blocks: Vec<Vec<usize>> = Vec::new();
    for &i in &order {
        let ri = rects[i];
        let mut best: Option<(usize, f32)> = None;
        for (bi, b) in blocks.iter().enumerate() {
            let j = *b.last().unwrap();
            let rj = rects[j];
            if lines[i].direction != lines[j].direction {
                continue;
            }
            let (hi, hj) = (ri.height, rj.height);
            if hi.max(hj) / hi.min(hj).max(0.1) > 1.7 {
                continue;
            }
            let h = hi.min(hj);
            let gap = ri.y - rj.bottom();
            if gap < -0.4 * h || gap > 1.0 * h {
                continue;
            }
            let overlap = ri.right().min(rj.right()) - ri.x.max(rj.x);
            let aligned = (ri.x - rj.x).abs() < 1.5 * h || (ri.right() - rj.right()).abs() < 1.5 * h;
            if overlap < 0.3 * ri.width.min(rj.width) && !aligned {
                continue;
            }
            if overlap <= 0.0 {
                continue;
            }
            if best.is_none_or(|(_, g)| gap < g) {
                best = Some((bi, gap));
            }
        }
        match best {
            Some((bi, _)) => blocks[bi].push(i),
            None => blocks.push(vec![i]),
        }
    }

    let items: Vec<Item> = blocks
        .iter()
        .map(|b| Item { rect: b.iter().skip(1).fold(rects[b[0]], |r, &i| r.union(&rects[i])), lines: b.len() })
        .collect();
    let mut idx: Vec<usize> = (0..items.len()).collect();
    let mut ordered = Vec::with_capacity(items.len());
    xy_cut(&items, &mut idx, rtl, med_h, &mut ordered);

    let mut lines: Vec<Option<Line>> = lines.into_iter().map(Some).collect();
    let (ci, si) = (theta.cos(), theta.sin());
    ordered
        .into_iter()
        .map(|bi| {
            let mut members = blocks[bi].clone();
            let cy = |i: usize| rects[i].y + rects[i].height / 2.0;
            members.sort_by(|&a, &b| cy(a).partial_cmp(&cy(b)).unwrap());
            // Block quad: deskewed bounds of its lines' corners.
            let pts: Vec<Point> = members.iter().flat_map(|&i| lines[i].as_ref().unwrap().quad.0).map(|p| rotate(p, c, s)).collect();
            let r = Quad([pts[0], pts[0], pts[0], pts[0]]).bounds();
            let r = pts.iter().fold(r, |r, p| r.union(&Rect::new(p.x, p.y, 0.0, 0.0)));
            let quad = Quad::from_rect(r).map(|p| rotate(p, ci, si));
            let mut block_lines: Vec<Line> = members.into_iter().map(|i| lines[i].take().unwrap()).collect();
            mark_hyphens(&mut block_lines);
            let direction = block_lines[0].direction;
            Block { quad, direction, lines: block_lines }
        })
        .collect()
}

/// Join pieces of one visual line that an engine reported separately (wide
/// justified gaps): same row, similar height, a gap narrower than a column
/// gutter.
fn merge_fragments(mut lines: Vec<Line>, c: f32, s: f32) -> Vec<Line> {
    if lines.len() < 2 {
        return lines;
    }
    let frame = |l: &Line| {
        let cen = rotate(l.quad.center(), c, s);
        let (len, th) = (l.quad.length(), l.quad.thickness());
        (cen.x - len / 2.0, cen.x + len / 2.0, cen.y, th)
    };
    loop {
        let mut merged = false;
        let mut order: Vec<usize> = (0..lines.len()).collect();
        order.sort_by(|&a, &b| frame(&lines[a]).0.partial_cmp(&frame(&lines[b]).0).unwrap());
        'outer: for (k, &i) in order.iter().enumerate() {
            if lines[i].direction == Direction::Ttb {
                continue;
            }
            let (_, r0, y0, h0) = frame(&lines[i]);
            for &j in &order[k + 1..] {
                if lines[j].direction != lines[i].direction {
                    continue;
                }
                let (l1, _, y1, h1) = frame(&lines[j]);
                let h = h0.min(h1);
                let gap = l1 - r0;
                if (y0 - y1).abs() < 0.35 * h && h0.max(h1) / h.max(0.1) < 1.4 && gap > -0.3 * h && gap < 1.2 * h {
                    let right = lines.remove(j.max(i));
                    let left = lines.remove(j.min(i));
                    let (first, second) = if left.direction == Direction::Rtl { (right, left) } else { (left, right) };
                    lines.push(join_lines(first, second));
                    merged = true;
                    break 'outer;
                }
            }
        }
        if !merged {
            return lines;
        }
    }
}

/// `a` then `b` in reading order (for RTL, `a` is the right-hand piece).
fn join_lines(a: Line, b: Line) -> Line {
    let rtl = a.direction == Direction::Rtl;
    let off = a.text.chars().count() as u32 + 1;
    let n = (a.text.chars().count() + b.text.chars().count()) as f32;
    let conf = (a.confidence * a.text.chars().count() as f32 + b.confidence * b.text.chars().count() as f32) / n.max(1.0);
    let quad = if rtl {
        Quad([b.quad.0[0], a.quad.0[1], a.quad.0[2], b.quad.0[3]])
    } else {
        Quad([a.quad.0[0], b.quad.0[1], b.quad.0[2], a.quad.0[3]])
    };
    let mut words = a.words;
    words.extend(b.words.into_iter().map(|mut w| {
        w.range = [w.range[0] + off, w.range[1] + off];
        w
    }));
    Line { text: format!("{} {}", a.text, b.text), quad, confidence: conf, direction: a.direction, hyphenated: false, words }
}

fn mark_hyphens(lines: &mut [Line]) {
    for k in 0..lines.len().saturating_sub(1) {
        let mut it = lines[k].text.chars().rev();
        let (last, before) = (it.next(), it.next());
        let next_first = lines[k + 1].text.chars().next();
        if let (Some(h), Some(b), Some(n)) = (last, before, next_first)
            && matches!(h, '-' | '\u{2010}' | '\u{00AD}') && b.is_alphabetic() && n.is_lowercase() {
                lines[k].hyphenated = true;
            }
    }
}

/// Split `idx` into groups along one axis wherever there is a gap wider than `min_gap`.
fn split(items: &[Item], idx: &[usize], x_axis: bool, min_gap: f32) -> Vec<Vec<usize>> {
    let span = |i: usize| {
        let r = items[i].rect;
        if x_axis { (r.x, r.right()) } else { (r.y, r.bottom()) }
    };
    let mut sorted = idx.to_vec();
    sorted.sort_by(|&a, &b| span(a).0.partial_cmp(&span(b).0).unwrap());
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut end = f32::MIN;
    for i in sorted {
        let (a, b) = span(i);
        if groups.is_empty() || a - end > min_gap {
            groups.push(vec![i]);
            end = b;
        } else {
            groups.last_mut().unwrap().push(i);
            end = end.max(b);
        }
    }
    groups
}

fn xy_cut(items: &[Item], idx: &mut [usize], rtl: bool, med_h: f32, out: &mut Vec<usize>) {
    if idx.len() <= 1 {
        out.extend_from_slice(idx);
        return;
    }
    let cols = split(items, idx, true, 0.5 * med_h);
    let rows = split(items, idx, false, 0.0);
    let running_text = |g: &Vec<usize>| {
        let lines: usize = g.iter().map(|&i| items[i].lines).sum();
        lines >= 2 * g.len().min(3) && lines >= 3
    };
    let prefer_cols = cols.len() > 1 && cols.iter().filter(|g| running_text(g)).count() >= 2;
    let groups = if prefer_cols {
        cols
    } else if rows.len() > 1 {
        rows
    } else if cols.len() > 1 {
        cols
    } else {
        let mut v = idx.to_vec();
        v.sort_by(|&a, &b| {
            let (ra, rb) = (items[a].rect, items[b].rect);
            let ka = (ra.y / med_h).round();
            let kb = (rb.y / med_h).round();
            ka.partial_cmp(&kb).unwrap().then(if rtl {
                rb.x.partial_cmp(&ra.x).unwrap()
            } else {
                ra.x.partial_cmp(&rb.x).unwrap()
            })
        });
        out.extend(v);
        return;
    };
    let is_cols = groups.len() > 1 && {
        // Column groups are sorted by x; reverse them for right-to-left pages.
        let a = items[groups[0][0]].rect;
        let b = items[groups[1][0]].rect;
        a.right() <= b.x + 0.01 || prefer_cols
    };
    let mut groups = groups;
    if rtl && is_cols && groups.len() > 1 && items[groups[0][0]].rect.x < items[groups[1][0]].rect.x {
        groups.reverse();
    }
    for mut g in groups {
        xy_cut(items, &mut g, rtl, med_h, out);
    }
}
