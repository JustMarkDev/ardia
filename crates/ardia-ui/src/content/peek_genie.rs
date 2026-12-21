use crate::window::layout::Rect;

pub const GENIE_ROWS: usize = 36;
pub const GENIE_COLUMNS: usize = 4;
pub const GENIE_POINTS: usize = (GENIE_ROWS + 1) * (GENIE_COLUMNS + 1);
pub const GENIE_RESPONSE: f64 = 0.2;
pub const GENIE_CLOSE_RESPONSE: f64 = 0.17;
pub const GENIE_REST_WITHIN: f64 = 1.0;
pub const GENIE_NECK_WIDTH: f32 = 0.12;
pub const BOTTOM_LINK_STAGGER: f64 = 0.75;
pub const CLOSE_FADE_SPAN: f64 = 0.4;
pub const CHROME_REVEAL_PX: f32 = 12.0;
pub const CHROME_FLUSH_PX: f32 = 1.0;
pub const CHROME_CLOSE_FADE: f64 = 0.032;
pub const PAGE_MESH_ROWS: usize = 36;
pub const PAGE_MESH_COLUMNS: usize = 4;

pub type RowAways = [f64; GENIE_ROWS + 1];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GenieMesh {
    pub card: Rect,
    pub points: [[f32; 2]; GENIE_POINTS],
}

fn lerp32(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn unit(v: f64) -> f64 {
    if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) }
}

pub fn smooth(v: f64) -> f64 {
    let x = unit(v);
    x * x * (3.0 - 2.0 * x)
}

pub fn remaining(t: f64, response: f64) -> f64 {
    if t <= 0.0 || response <= 0.0 {
        return 1.0;
    }
    let w = 2.0 * std::f64::consts::PI / ardia_theme::plugin_style::response(response);
    let wt = w * t;
    (1.0 + wt) * (-wt).exp()
}

pub fn chrome_reveal(mesh: &GenieMesh) -> f64 {
    let rest = rest_grid(mesh.card);
    let off = mesh
        .points
        .iter()
        .zip(rest.points.iter())
        .map(|(p, r)| (p[0] - r[0]).abs().max((p[1] - r[1]).abs()))
        .fold(0.0f32, f32::max);
    1.0 - smooth(f64::from(
        (off - CHROME_FLUSH_PX) / (CHROME_REVEAL_PX - CHROME_FLUSH_PX),
    ))
}

pub fn chrome_close_fade(start: f64, t: f64) -> f64 {
    start * (1.0 - smooth(t / CHROME_CLOSE_FADE))
}

pub fn rest_point(card: Rect, row: usize, column: usize) -> [f32; 2] {
    [
        card.x + card.w * column as f32 / GENIE_COLUMNS as f32,
        card.y + card.h * row as f32 / GENIE_ROWS as f32,
    ]
}

pub fn row_response(k: f64, stagger: f64, base: f64) -> f64 {
    let up = 1.0 - k;
    let n = if stagger < 0.0 {
        1.0 - (1.0 - up).max(0.0).sqrt()
    } else {
        up.max(0.0).sqrt()
    };
    base * (1.0 - 0.5 * stagger + stagger * n)
}

pub fn stagger(card: Rect, source: Rect) -> f64 {
    let mid = f64::from(source.y + source.h / 2.0);
    let lift = 1.0 - 2.0 * unit((mid - f64::from(card.y)) / f64::from(card.h.max(1.0)));
    if lift >= 0.0 {
        lift
    } else {
        BOTTOM_LINK_STAGGER * lift
    }
}

pub fn neck(card: Rect, source: Rect) -> Rect {
    let w = source.w.max(card.w * GENIE_NECK_WIDTH);
    Rect::new(source.x + source.w / 2.0 - w / 2.0, source.y, w, source.h)
}

pub fn row_aways(card: Rect, source: Rect, t: f64, opening: bool) -> RowAways {
    let g = stagger(card, source) * if opening { 1.0 } else { -1.0 };
    let base = if opening {
        GENIE_RESPONSE
    } else {
        GENIE_CLOSE_RESPONSE
    };
    let mut aways = [0.0; GENIE_ROWS + 1];
    for (r, away) in aways.iter_mut().enumerate() {
        let k = r as f64 / GENIE_ROWS as f64;
        let left = remaining(t, row_response(k, g, base));
        *away = if opening { left } else { 1.0 - left };
    }
    aways
}

pub fn genie_settled(card: Rect, source: Rect, t: f64, opening: bool) -> bool {
    let rows = row_aways(card, source, t, opening);
    let span = f64::from(card.w.max(card.h).max(1.0));
    if opening {
        rows.iter().copied().fold(0.0, f64::max) * span <= GENIE_REST_WITHIN
    } else {
        (1.0 - rows.iter().copied().fold(1.0, f64::min)) * span <= GENIE_REST_WITHIN
    }
}

pub fn genie_grid(card: Rect, source: Rect, aways: &RowAways) -> GenieMesh {
    let target = neck(card, source);
    let mut ys = [0.0f32; GENIE_ROWS + 1];
    for (r, y) in ys.iter_mut().enumerate() {
        let k = r as f32 / GENIE_ROWS as f32;
        *y = lerp32(
            card.y + k * card.h,
            target.y + k * target.h,
            aways[r] as f32,
        );
    }
    for r in 1..ys.len() {
        ys[r] = ys[r].max(ys[r - 1]);
    }
    let mut points = [[0.0f32; 2]; GENIE_POINTS];
    for r in 0..=GENIE_ROWS {
        for c in 0..=GENIE_COLUMNS {
            let j = c as f32 / GENIE_COLUMNS as f32;
            points[r * (GENIE_COLUMNS + 1) + c] = [
                lerp32(
                    card.x + j * card.w,
                    target.x + j * target.w,
                    aways[r] as f32,
                ),
                ys[r],
            ];
        }
    }
    GenieMesh { card, points }
}

pub fn hold_rows_in_order(mesh: &mut GenieMesh) {
    let stride = GENIE_COLUMNS + 1;
    for r in 1..=GENIE_ROWS {
        let above = (0..stride)
            .map(|c| mesh.points[(r - 1) * stride + c][1])
            .fold(f32::MIN, f32::max);
        for c in 0..stride {
            let y = &mut mesh.points[r * stride + c][1];
            *y = y.max(above);
        }
    }
}

pub fn rest_grid(card: Rect) -> GenieMesh {
    let mut points = [[0.0f32; 2]; GENIE_POINTS];
    for r in 0..=GENIE_ROWS {
        for c in 0..=GENIE_COLUMNS {
            points[r * (GENIE_COLUMNS + 1) + c] = rest_point(card, r, c);
        }
    }
    GenieMesh { card, points }
}

impl GenieMesh {
    pub fn at(&self, row: usize, column: usize) -> [f32; 2] {
        self.points[row.min(GENIE_ROWS) * (GENIE_COLUMNS + 1) + column.min(GENIE_COLUMNS)]
    }

    pub fn sample(&self, k: f32, j: f32) -> [f32; 2] {
        let k = if k.is_finite() {
            k.clamp(-1.0, 2.0)
        } else {
            0.0
        };
        let j = if j.is_finite() {
            j.clamp(-1.0, 2.0)
        } else {
            0.0
        };
        let (kc, jc) = (k.clamp(0.0, 1.0), j.clamp(0.0, 1.0));
        let edge = self.interpolate(kc, jc);
        if kc == k && jc == j {
            return edge;
        }
        let across = {
            let (left, right) = (self.interpolate(kc, 0.0), self.interpolate(kc, 1.0));
            ((right[0] - left[0]).abs() / self.card.w.max(1e-3)).min(1.0)
        };
        let down = {
            let step = 1.0 / GENIE_ROWS as f32;
            let inner = self.interpolate(if kc >= 1.0 { 1.0 - step } else { kc + step }, jc);
            let gap = (edge[0] - inner[0]).hypot(edge[1] - inner[1]);
            (gap / (step * self.card.h).max(1e-3)).min(1.0)
        };
        [
            edge[0] + (j - jc) * self.card.w * across,
            edge[1] + (k - kc) * self.card.h * down,
        ]
    }

    fn interpolate(&self, k: f32, j: f32) -> [f32; 2] {
        let rk = k * GENIE_ROWS as f32;
        let cj = j * GENIE_COLUMNS as f32;
        let r0 = (rk.floor().max(0.0) as usize).min(GENIE_ROWS - 1);
        let c0 = (cj.floor().max(0.0) as usize).min(GENIE_COLUMNS - 1);
        let (fr, fc) = (rk - r0 as f32, cj - c0 as f32);
        let mix = |a: [f32; 2], b: [f32; 2], t: f32| [lerp32(a[0], b[0], t), lerp32(a[1], b[1], t)];
        let top = mix(self.at(r0, c0), self.at(r0, c0 + 1), fc);
        let bottom = mix(self.at(r0 + 1, c0), self.at(r0 + 1, c0 + 1), fc);
        mix(top, bottom, fr)
    }

    pub fn bounds(&self) -> Rect {
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for [x, y] in self.points {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
        Rect::new(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
    }

    pub fn page_mesh(&self, page: Rect) -> Vec<[f32; 2]> {
        let card = self.card;
        let (cw, ch) = (card.w.max(1e-3), card.h.max(1e-3));
        let mut out = Vec::with_capacity((PAGE_MESH_ROWS + 1) * (PAGE_MESH_COLUMNS + 1));
        for r in 0..=PAGE_MESH_ROWS {
            let y = page.y + page.h * r as f32 / PAGE_MESH_ROWS as f32;
            for c in 0..=PAGE_MESH_COLUMNS {
                let x = page.x + page.w * c as f32 / PAGE_MESH_COLUMNS as f32;
                out.push(self.sample((y - card.y) / ch, (x - card.x) / cw));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card() -> Rect {
        Rect::new(66.0, 84.0, 1068.0, 672.0)
    }

    fn source_at(x: f32, y: f32) -> Rect {
        Rect::new(x - 14.0, y - 9.0, 28.0, 18.0)
    }

    fn sources() -> Vec<Rect> {
        let mut out = Vec::new();
        for xi in 0..=6 {
            for yi in 0..=6 {
                out.push(source_at(
                    10.0 + 1180.0 * xi as f32 / 6.0,
                    10.0 + 780.0 * yi as f32 / 6.0,
                ));
            }
        }
        out
    }

    fn times() -> impl Iterator<Item = f64> {
        (0..=80).map(|i| f64::from(i) / 120.0)
    }

    fn rows_never_cross(mesh: &GenieMesh) -> bool {
        (1..=GENIE_ROWS).all(|r| mesh.at(r, 0)[1] >= mesh.at(r - 1, 0)[1] - 1e-3)
    }

    #[test]
    fn the_margin_never_turns_inside_out_however_the_card_folds() {
        let c = card();
        for source in [
            source_at(120.0, 70.0),
            source_at(900.0, 640.0),
            source_at(600.0, 20.0),
        ] {
            for closing in [false, true] {
                for step in 0..=60 {
                    let t = f64::from(step) / 100.0;
                    let aways = row_aways(c, source, t, !closing);
                    let mesh = genie_grid(c, source, &aways);
                    for j in [-0.2f32, 0.0, 0.5, 1.0, 1.2] {
                        let (top, bottom) = (
                            mesh.sample(0.0, j.clamp(0.0, 1.0)),
                            mesh.sample(1.0, j.clamp(0.0, 1.0)),
                        );
                        let (above, below) = (mesh.sample(-0.15, j), mesh.sample(1.15, j));
                        assert!(
                            above[1] <= top[1] + 1e-3,
                            "{t} {j}: the top margin crossed its edge"
                        );
                        assert!(
                            below[1] >= bottom[1] - 1e-3,
                            "{t} {j}: the bottom margin crossed its edge"
                        );
                        assert!((above[1] - top[1]).abs() <= 0.15 * c.h + 1e-2);
                        assert!((below[1] - bottom[1]).abs() <= 0.15 * c.h + 1e-2);
                    }
                    for k in [0.0f32, 0.5, 1.0] {
                        let (left, right) = (mesh.sample(k, 0.0), mesh.sample(k, 1.0));
                        assert!(mesh.sample(k, -0.1)[0] <= left[0] + 1e-3);
                        assert!(mesh.sample(k, 1.1)[0] >= right[0] - 1e-3);
                    }
                }
            }
        }
    }

    #[test]
    fn the_margin_around_the_card_follows_its_edge_but_never_stretches() {
        let c = card();
        let rest = rest_grid(c);
        let below = rest.sample(1.1, 0.5);
        assert!((below[1] - (c.bottom() + 0.1 * c.h)).abs() < 1e-2);
        let mut stretched = rest;
        for p in stretched.points.iter_mut() {
            p[1] = c.y + (p[1] - c.y) * 6.0;
            p[0] = c.x + (p[0] - c.x) * 0.25;
        }
        let edge = stretched.sample(1.0, 0.5);
        let past = stretched.sample(1.1, 0.5);
        let gap = (past[0] - edge[0]).hypot(past[1] - edge[1]);
        assert!(gap <= 0.1 * c.h + 1e-2, "the margin stretched to {gap}");
        let side = stretched.sample(0.5, -0.05);
        let inner = stretched.sample(0.5, 0.0);
        assert!(
            ((inner[0] - side[0]) - 0.05 * c.w * 0.25).abs() < 1e-2,
            "a squeezed margin shrinks with the card"
        );
        for k in [-0.2f32, 0.0, 0.4, 1.0, 1.3] {
            for j in [-0.3f32, 0.0, 0.5, 1.0, 1.2] {
                let [x, y] = stretched.sample(k, j);
                assert!(x.is_finite() && y.is_finite());
            }
        }
    }

    #[test]
    fn the_grid_starts_in_the_link_and_lands_on_the_card() {
        let source = source_at(200.0, 150.0);
        let start = genie_grid(card(), source, &row_aways(card(), source, 0.0, true));
        let neck = neck(card(), source);
        for p in start.points {
            assert!(p[0] >= neck.x - 1e-3 && p[0] <= neck.right() + 1e-3);
            assert!(p[1] >= neck.y - 1e-3 && p[1] <= neck.bottom() + 1e-3);
        }
        let end = genie_grid(card(), source, &row_aways(card(), source, 2.0, true));
        let rest = rest_grid(card());
        for (a, b) in end.points.iter().zip(rest.points.iter()) {
            assert!((a[0] - b[0]).abs() < 0.01 && (a[1] - b[1]).abs() < 0.01);
        }
    }

    #[test]
    fn every_link_and_moment_keeps_the_rows_in_order_and_the_neck_wide() {
        for source in sources() {
            for opening in [true, false] {
                for t in times() {
                    let aways = row_aways(card(), source, t, opening);
                    let mesh = genie_grid(card(), source, &aways);
                    assert!(rows_never_cross(&mesh), "{source:?} {t} {opening}");
                    for r in 0..=GENIE_ROWS {
                        let width = mesh.at(r, GENIE_COLUMNS)[0] - mesh.at(r, 0)[0];
                        assert!(width >= card().w * GENIE_NECK_WIDTH - 1e-2);
                    }
                    assert!(
                        mesh.points
                            .iter()
                            .all(|p| p[0].is_finite() && p[1].is_finite())
                    );
                }
            }
        }
    }

    #[test]
    fn the_warp_settles_within_half_a_second_both_ways() {
        for source in sources() {
            assert!(genie_settled(card(), source, 0.5, true), "{source:?}");
            assert!(genie_settled(card(), source, 0.5, false), "{source:?}");
            assert!(!genie_settled(card(), source, 0.05, true));
        }
    }

    #[test]
    fn an_edge_link_bends_the_card_and_a_centred_one_zooms_straight() {
        let c = card();
        let top = source_at(600.0, c.y + 20.0);
        let middle = source_at(600.0, c.y + c.h / 2.0);
        assert!(stagger(c, middle).abs() < 0.01);
        let flat = row_aways(c, middle, 0.08, true);
        assert!(flat.iter().all(|a| (a - flat[0]).abs() < 1e-9));
        let bent = row_aways(c, top, 0.08, true);
        assert!(bent[0] > bent[GENIE_ROWS] + 0.05);
        let bottom = source_at(600.0, c.bottom() - 20.0);
        assert!(stagger(c, bottom) < 0.0 && stagger(c, bottom) >= -BOTTOM_LINK_STAGGER);
    }

    #[test]
    fn the_page_mesh_follows_the_card_grid_inside_the_page() {
        let source = source_at(900.0, 600.0);
        let mesh = genie_grid(card(), source, &row_aways(card(), source, 0.06, true));
        let page = Rect::new(
            card().x + 6.0,
            card().y + 38.0,
            card().w - 12.0,
            card().h - 44.0,
        );
        let points = mesh.page_mesh(page);
        assert_eq!(points.len(), (PAGE_MESH_ROWS + 1) * (PAGE_MESH_COLUMNS + 1));
        for r in 1..=PAGE_MESH_ROWS {
            let i = r * (PAGE_MESH_COLUMNS + 1);
            assert!(points[i][1] >= points[i - PAGE_MESH_COLUMNS - 1][1] - 1e-3);
        }
        let rest = rest_grid(card()).page_mesh(page);
        assert!((rest[0][0] - page.x).abs() < 1e-3 && (rest[0][1] - page.y).abs() < 1e-3);
        let last = rest[rest.len() - 1];
        assert!((last[0] - page.right()).abs() < 1e-2 && (last[1] - page.bottom()).abs() < 1e-2);
    }
}
