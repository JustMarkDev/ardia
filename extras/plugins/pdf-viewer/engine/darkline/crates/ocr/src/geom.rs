use serde::{Deserialize, Serialize};

use crate::types::Point;

/// A 2D affine transform in PDF matrix order `[a b c d e f]`:
/// `x' = a*x + c*y + e`, `y' = b*x + d*y + f`.
///
/// Used to map image pixels (origin top-left, y down) to page space.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "[f32; 6]", into = "[f32; 6]")]
pub struct Affine {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub e: f32,
    pub f: f32,
}

impl From<[f32; 6]> for Affine {
    fn from(m: [f32; 6]) -> Self {
        Affine { a: m[0], b: m[1], c: m[2], d: m[3], e: m[4], f: m[5] }
    }
}

impl From<Affine> for [f32; 6] {
    fn from(m: Affine) -> Self {
        [m.a, m.b, m.c, m.d, m.e, m.f]
    }
}

impl Affine {
    pub const IDENTITY: Affine = Affine { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };

    pub fn scale(sx: f32, sy: f32) -> Affine {
        Affine { a: sx, d: sy, ..Self::IDENTITY }
    }

    /// Map pixels of an image rendered from a PDF page to PDF user space
    /// (origin bottom-left, y up), given the page box `[x0, y0, x1, y1]` the
    /// image shows. Page rotation is not applied: for a rotated page, compose
    /// with the page's rotation matrix.
    pub fn image_to_pdf(img_w: u32, img_h: u32, page_box: [f32; 4]) -> Affine {
        let [x0, y0, x1, y1] = page_box;
        let sx = (x1 - x0) / img_w as f32;
        let sy = (y1 - y0) / img_h as f32;
        Affine { a: sx, b: 0.0, c: 0.0, d: -sy, e: x0, f: y1 }
    }

    /// Map pixels to a top-left-origin page space in points (as most viewers
    /// use for layout), e.g. `image_to_page_top_left(w, h, 612.0, 792.0)`.
    pub fn image_to_page_top_left(img_w: u32, img_h: u32, page_w: f32, page_h: f32) -> Affine {
        Affine::scale(page_w / img_w as f32, page_h / img_h as f32)
    }

    /// `self` then `other`.
    pub fn then(&self, o: &Affine) -> Affine {
        Affine {
            a: self.a * o.a + self.b * o.c,
            b: self.a * o.b + self.b * o.d,
            c: self.c * o.a + self.d * o.c,
            d: self.c * o.b + self.d * o.d,
            e: self.e * o.a + self.f * o.c + o.e,
            f: self.e * o.b + self.f * o.d + o.f,
        }
    }

    pub fn apply(&self, p: Point) -> Point {
        Point::new(self.a * p.x + self.c * p.y + self.e, self.b * p.x + self.d * p.y + self.f)
    }
}
