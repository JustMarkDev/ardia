//! Cross-section planes (`/SA`) and CPU triangle clipping.
//!
//! A cross section keeps the half-space `n · p + d <= 0` and removes the
//! positive side. The same plane is uploaded as a `vec4(n, d)` for a fragment
//! `discard`, and used here to produce clipped polygons for section caps and
//! intersection outlines on the CPU rasteriser.

use crate::math::{Plane, Vec3};

/// One `/SA` entry. All entries apply simultaneously (an intersection of
/// half-spaces); an empty array means none.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrossSection {
    /// `/C`: a point on the plane.
    pub center: Vec3,
    /// The plane normal (unit after construction).
    pub normal: Vec3,
    /// `/PO`-style signed plane constant: keep `n·p + offset <= 0`.
    pub offset: f64,
    /// Whether the section participates in clipping.
    pub enabled: bool,
    /// `/IV`: draw the plane/geometry intersection outline.
    pub intersection_visible: bool,
    /// `/IC`: RGB of that outline.
    pub intersection_color: [f32; 3],
}

impl CrossSection {
    /// A disabled section through `center`, discarding the side `normal` faces.
    pub fn new(center: Vec3, normal: Vec3) -> Self {
        let normal = normal.normalize_or(Vec3::Z);
        Self {
            center,
            normal,
            offset: -normal.dot(center),
            enabled: true,
            intersection_visible: false,
            intersection_color: [0.0, 1.0, 0.0],
        }
    }

    /// A section from `/O`: exactly one entry is `None` and marks the axis the
    /// plane is perpendicular to; the other two are degrees about the world
    /// axes, applied in array order. The positive side of the axis is removed.
    pub fn from_orientation(center: Vec3, o: [Option<f64>; 3]) -> Option<Self> {
        let axis = o.iter().position(Option::is_none)?;
        let mut n = [Vec3::X, Vec3::Y, Vec3::Z][axis];
        for (i, angle) in o.iter().enumerate() {
            let Some(deg) = angle else { continue };
            if !deg.is_finite() {
                return None;
            }
            let axis = [Vec3::X, Vec3::Y, Vec3::Z][i];
            n = crate::math::Mat3::from_axis_angle(axis, deg.to_radians()).mul_vec3(n);
        }
        let n = n.try_normalize()?;
        Some(Self::new(center, n))
    }

    /// The plane equation.
    pub fn plane(&self) -> Option<Plane> {
        if !self.normal.is_finite() || !self.offset.is_finite() {
            return None;
        }
        let p = Plane {
            normal: self.normal,
            d: self.offset,
        }
        .normalized()?;
        Some(p)
    }

    /// Upload form `[nx, ny, nz, d]`.
    pub fn plane_vec4(&self) -> [f32; 4] {
        match self.plane() {
            Some(p) => [
                p.normal.x as f32,
                p.normal.y as f32,
                p.normal.z as f32,
                p.d as f32,
            ],
            None => [0.0, 0.0, 0.0, 1.0],
        }
    }

    /// The side a point is on: negative kept, positive removed.
    pub fn distance(&self, p: Vec3) -> f64 {
        self.normal.dot(p) + self.offset
    }
}

/// A convex polygon of at most four vertices (a triangle clipped by one plane).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Polygon {
    /// The vertices, in winding order.
    pub vertices: [Vec3; 4],
    /// How many of `vertices` are valid (3 or 4).
    pub len: usize,
}

impl Polygon {
    /// The vertices as a slice.
    pub fn as_slice(&self) -> &[Vec3] {
        &self.vertices[..self.len]
    }
}

/// Clip a triangle to the kept side of `plane`. Returns the part inside (a
/// triangle or a quad) and the part outside (for a cap outline). A triangle
/// that is entirely outside returns `None`.
pub fn clip_triangle(plane: &Plane, tri: [Vec3; 3]) -> Option<(Polygon, Option<Polygon>)> {
    let dist = [
        plane.signed_distance(tri[0]),
        plane.signed_distance(tri[1]),
        plane.signed_distance(tri[2]),
    ];
    let inside = [dist[0] <= 0.0, dist[1] <= 0.0, dist[2] <= 0.0];
    if inside.iter().all(|&b| b) {
        return Some((
            Polygon {
                vertices: [tri[0], tri[1], tri[2], Vec3::ZERO],
                len: 3,
            },
            None,
        ));
    }
    if inside.iter().all(|&b| !b) {
        return None;
    }

    let mut kept = [Vec3::ZERO; 4];
    let mut kept_len = 0usize;
    let mut cut = [Vec3::ZERO; 4];
    let mut cut_len = 0usize;

    for i in 0..3 {
        let j = (i + 1) % 3;
        let (a, b) = (tri[i], tri[j]);
        let (da, db) = (dist[i], dist[j]);
        let a_in = inside[i];
        let b_in = inside[j];

        if a_in {
            kept[kept_len] = a;
            kept_len += 1;
        } else {
            cut[cut_len] = a;
            cut_len += 1;
        }

        if a_in != b_in {
            let denom = da - db;
            if denom.abs() > 1e-18 {
                let t = da / denom;
                let p = a.lerp(b, t);
                if kept_len < 4 {
                    kept[kept_len] = p;
                    kept_len += 1;
                }
                if cut_len < 4 {
                    cut[cut_len] = p;
                    cut_len += 1;
                }
            }
        }
    }

    if kept_len < 3 {
        return None;
    }
    let kept = Polygon {
        vertices: kept,
        len: kept_len.min(4),
    };
    let cut = (cut_len >= 3).then_some(Polygon {
        vertices: cut,
        len: cut_len.min(4),
    });
    Some((kept, cut))
}

/// Clip a triangle against every enabled section, returning the surviving
/// polygon (a triangle or quad). Sections apply in array order.
pub fn clip_triangle_all(sections: &[CrossSection], tri: [Vec3; 3]) -> Option<Polygon> {
    let mut poly = Polygon {
        vertices: [tri[0], tri[1], tri[2], Vec3::ZERO],
        len: 3,
    };
    for section in sections.iter().filter(|s| s.enabled) {
        let Some(plane) = section.plane() else {
            continue;
        };
        let mut next = [Vec3::ZERO; 4];
        let mut next_len = 0usize;
        let verts = poly.as_slice();
        for i in 0..verts.len() {
            let j = (i + 1) % verts.len();
            let (a, b) = (verts[i], verts[j]);
            let (da, db) = (plane.signed_distance(a), plane.signed_distance(b));
            if da <= 0.0 && next_len < 4 {
                next[next_len] = a;
                next_len += 1;
            }
            if (da <= 0.0) != (db <= 0.0) {
                let denom = da - db;
                if denom.abs() > 1e-18 && next_len < 4 {
                    next[next_len] = a.lerp(b, da / denom);
                    next_len += 1;
                }
            }
        }
        if next_len < 3 {
            return None;
        }
        poly = Polygon {
            vertices: next,
            len: next_len,
        };
    }
    Some(poly)
}
