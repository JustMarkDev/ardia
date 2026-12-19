//! Compact `f64` CPU math and the `f32` conversion the GPU boundary needs.
//!
//! Nothing here allocates or depends on a UI/GPU crate. Matrices are column-major
//! and multiply column vectors (`M * v`), which is what U3D stores and what wgpu
//! and Metal expect; the PDF camera's row-vector 12-number form is converted once
//! in [`crate::camera`], with the layout written down there.

/// A 2D vector.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2 {
    pub x: f64,
    pub y: f64,
}

impl Vec2 {
    /// A vector from its parts.
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
    /// Both components finite.
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
    /// This vector as an array.
    pub const fn to_array(self) -> [f64; 2] {
        [self.x, self.y]
    }
}

/// A 3D vector in world or object space.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Vec3 {
    /// The origin.
    pub const ZERO: Self = Self::new(0.0, 0.0, 0.0);
    /// The +X axis.
    pub const X: Self = Self::new(1.0, 0.0, 0.0);
    /// The +Y axis.
    pub const Y: Self = Self::new(0.0, 1.0, 0.0);
    /// The +Z axis.
    pub const Z: Self = Self::new(0.0, 0.0, 1.0);

    /// A vector from its parts.
    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }

    /// A vector from an array.
    pub const fn from_array(v: [f64; 3]) -> Self {
        Self::new(v[0], v[1], v[2])
    }

    /// This vector as an array.
    pub const fn to_array(self) -> [f64; 3] {
        [self.x, self.y, self.z]
    }

    /// Dot product.
    pub fn dot(self, rhs: Self) -> f64 {
        self.x * rhs.x + self.y * rhs.y + self.z * rhs.z
    }

    /// Right-handed cross product.
    pub fn cross(self, rhs: Self) -> Self {
        Self::new(
            self.y * rhs.z - self.z * rhs.y,
            self.z * rhs.x - self.x * rhs.z,
            self.x * rhs.y - self.y * rhs.x,
        )
    }

    /// Squared length.
    pub fn length_sq(self) -> f64 {
        self.dot(self)
    }

    /// Length.
    pub fn length(self) -> f64 {
        self.length_sq().sqrt()
    }

    /// Unit length, or `None` when this vector is zero, tiny or non-finite.
    pub fn try_normalize(self) -> Option<Self> {
        let len = self.length();
        if !len.is_finite() || len < 1e-24 {
            return None;
        }
        let inv = 1.0 / len;
        let out = Self::new(self.x * inv, self.y * inv, self.z * inv);
        out.is_finite().then_some(out)
    }

    /// Unit length, falling back to `fallback`.
    pub fn normalize_or(self, fallback: Self) -> Self {
        self.try_normalize().unwrap_or(fallback)
    }

    /// Any unit vector perpendicular to this one.
    pub fn any_perpendicular(self) -> Self {
        let axis = if self.x.abs() < 0.9 { Self::X } else { Self::Y };
        self.cross(axis).normalize_or(Self::Z)
    }

    /// Component-wise minimum.
    pub fn min(self, rhs: Self) -> Self {
        Self::new(self.x.min(rhs.x), self.y.min(rhs.y), self.z.min(rhs.z))
    }

    /// Component-wise maximum.
    pub fn max(self, rhs: Self) -> Self {
        Self::new(self.x.max(rhs.x), self.y.max(rhs.y), self.z.max(rhs.z))
    }

    /// Component-wise absolute value.
    pub fn abs(self) -> Self {
        Self::new(self.x.abs(), self.y.abs(), self.z.abs())
    }

    /// Linear interpolation.
    pub fn lerp(self, rhs: Self, t: f64) -> Self {
        self + (rhs - self) * t
    }

    /// Every component finite.
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }
}

impl core::ops::Add for Vec3 {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self::new(self.x + rhs.x, self.y + rhs.y, self.z + rhs.z)
    }
}

impl core::ops::Sub for Vec3 {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        Self::new(self.x - rhs.x, self.y - rhs.y, self.z - rhs.z)
    }
}

impl core::ops::Mul<f64> for Vec3 {
    type Output = Self;
    fn mul(self, rhs: f64) -> Self {
        Self::new(self.x * rhs, self.y * rhs, self.z * rhs)
    }
}

impl core::ops::MulAssign<f64> for Vec3 {
    fn mul_assign(&mut self, rhs: f64) {
        *self = *self * rhs;
    }
}

impl core::ops::AddAssign for Vec3 {
    fn add_assign(&mut self, rhs: Self) {
        *self = *self + rhs;
    }
}

impl core::ops::SubAssign for Vec3 {
    fn sub_assign(&mut self, rhs: Self) {
        *self = *self - rhs;
    }
}

impl core::ops::Neg for Vec3 {
    type Output = Self;
    fn neg(self) -> Self {
        Self::new(-self.x, -self.y, -self.z)
    }
}

/// A 4D vector (homogeneous coordinates, colours with alpha).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec4 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub w: f64,
}

impl Vec4 {
    /// A vector from its parts.
    pub const fn new(x: f64, y: f64, z: f64, w: f64) -> Self {
        Self { x, y, z, w }
    }

    /// The first three components.
    pub fn xyz(self) -> Vec3 {
        Vec3::new(self.x, self.y, self.z)
    }

    /// One component of this vector.
    pub fn component(self, i: usize) -> f64 {
        match i {
            0 => self.x,
            1 => self.y,
            2 => self.z,
            _ => self.w,
        }
    }

    /// Every component finite.
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite() && self.w.is_finite()
    }
}

/// The two indices other than `i`, in ascending order.
const fn others(i: usize) -> (usize, usize) {
    match i {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    }
}

/// A 3×3 matrix stored column-major (`m[col * 3 + row]`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat3(pub [f64; 9]);

impl Default for Mat3 {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Mat3 {
    /// The identity.
    pub const IDENTITY: Self = Self([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);

    /// A matrix from three columns.
    pub const fn from_cols(c0: Vec3, c1: Vec3, c2: Vec3) -> Self {
        Self([c0.x, c0.y, c0.z, c1.x, c1.y, c1.z, c2.x, c2.y, c2.z])
    }

    /// Column `i`.
    pub fn col(self, i: usize) -> Vec3 {
        Vec3::new(self.0[i * 3], self.0[i * 3 + 1], self.0[i * 3 + 2])
    }

    /// Row `i`.
    pub fn row(self, i: usize) -> Vec3 {
        Vec3::new(self.0[i], self.0[3 + i], self.0[6 + i])
    }

    /// Element at row `r`, column `c`.
    pub fn get(self, r: usize, c: usize) -> f64 {
        self.0[c * 3 + r]
    }

    /// Matrix times column vector.
    pub fn mul_vec3(self, v: Vec3) -> Vec3 {
        Vec3::new(
            self.0[0] * v.x + self.0[3] * v.y + self.0[6] * v.z,
            self.0[1] * v.x + self.0[4] * v.y + self.0[7] * v.z,
            self.0[2] * v.x + self.0[5] * v.y + self.0[8] * v.z,
        )
    }

    /// Matrix product `self * rhs`.
    #[allow(clippy::should_implement_trait)]
    pub fn mul(self, rhs: Self) -> Self {
        let mut out = [0.0; 9];
        for c in 0..3 {
            for r in 0..3 {
                out[c * 3 + r] = self.get(r, 0) * rhs.get(0, c)
                    + self.get(r, 1) * rhs.get(1, c)
                    + self.get(r, 2) * rhs.get(2, c);
            }
        }
        Self(out)
    }

    /// Determinant.
    pub fn determinant(self) -> f64 {
        self.col(0).dot(self.col(1).cross(self.col(2)))
    }

    /// Transpose.
    pub fn transpose(self) -> Self {
        let mut out = [0.0; 9];
        for c in 0..3 {
            for r in 0..3 {
                out[c * 3 + r] = self.get(c, r);
            }
        }
        Self(out)
    }

    /// A rotation about `axis` by `rad` radians (right-handed).
    pub fn from_axis_angle(axis: Vec3, rad: f64) -> Self {
        let (s, c) = rad.sin_cos();
        let axis = axis.normalize_or(Vec3::Z);
        let t = 1.0 - c;
        let (x, y, z) = (axis.x, axis.y, axis.z);
        Self([
            t * x * x + c,
            t * x * y + s * z,
            t * x * z - s * y,
            t * x * y - s * z,
            t * y * y + c,
            t * y * z + s * x,
            t * x * z + s * y,
            t * y * z - s * x,
            t * z * z + c,
        ])
    }

    /// The upper-left 3×3 block of a 4×4 matrix.
    pub fn from_mat4_upper(m: &Mat4) -> Self {
        Self::from_cols(
            Vec3::new(m.0[0], m.0[1], m.0[2]),
            Vec3::new(m.0[4], m.0[5], m.0[6]),
            Vec3::new(m.0[8], m.0[9], m.0[10]),
        )
    }

    /// The inverse transpose, for transforming normals.
    pub fn inverse_transpose(self) -> Option<Self> {
        let det = self.determinant();
        if !det.is_finite() || det.abs() < 1e-18 {
            return None;
        }
        let mut out = [0.0; 9];
        for c in 0..3 {
            for r in 0..3 {
                let (ra, rb) = others(r);
                let (ca, cb) = others(c);
                let minor =
                    self.get(ra, ca) * self.get(rb, cb) - self.get(ra, cb) * self.get(rb, ca);
                let sign = if (c + r) % 2 == 0 { 1.0 } else { -1.0 };
                out[c * 3 + r] = sign * minor / det;
            }
        }
        Some(Self(out))
    }

    /// Every element finite.
    pub fn is_finite(self) -> bool {
        self.0.iter().all(|v| v.is_finite())
    }

    /// Reject non-finite elements.
    pub fn sanitize(self) -> Option<Self> {
        self.is_finite().then_some(self)
    }

    /// The matrix as columns of `f32` for a GPU uniform.
    pub fn to_cols_f32(self) -> [[f32; 3]; 3] {
        let mut out = [[0.0; 3]; 3];
        for (c, col) in out.iter_mut().enumerate() {
            for (r, slot) in col.iter_mut().enumerate() {
                *slot = self.0[c * 3 + r] as f32;
            }
        }
        out
    }
}

/// A 4×4 affine matrix stored column-major (`m[col * 4 + row]`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat4(pub [f64; 16]);

impl Default for Mat4 {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Mat4 {
    /// The identity.
    pub const IDENTITY: Self = Self([
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]);

    /// A matrix from four columns.
    pub const fn from_cols(c0: Vec3, c1: Vec3, c2: Vec3, c3: Vec3) -> Self {
        Self([
            c0.x, c0.y, c0.z, 0.0, c1.x, c1.y, c1.z, 0.0, c2.x, c2.y, c2.z, 0.0, c3.x, c3.y, c3.z,
            1.0,
        ])
    }

    /// A translation.
    pub fn translation(t: Vec3) -> Self {
        let mut m = Self::IDENTITY;
        m.0[12] = t.x;
        m.0[13] = t.y;
        m.0[14] = t.z;
        m
    }

    /// A scale.
    pub fn scale(s: Vec3) -> Self {
        let mut m = Self::IDENTITY;
        m.0[0] = s.x;
        m.0[5] = s.y;
        m.0[10] = s.z;
        m
    }

    /// Translation × rotation × scale, column-vector order (`S` applied first).
    pub fn from_trs(t: Vec3, r: Quat, s: Vec3) -> Self {
        let r = r.to_mat4();
        let sc = Self::scale(s);
        let mut m = r.mul(&sc);
        m.0[12] = t.x;
        m.0[13] = t.y;
        m.0[14] = t.z;
        m
    }

    /// The matrix from a column-major array as stored in a U3D node block.
    pub const fn from_cols_array(m: [f64; 16]) -> Self {
        Self(m)
    }

    /// Column `i` as a vector (the fourth column is the translation).
    pub fn col(self, i: usize) -> Vec3 {
        Vec3::new(self.0[i * 4], self.0[i * 4 + 1], self.0[i * 4 + 2])
    }

    /// Column `i` including its homogeneous component.
    pub fn col4(self, i: usize) -> Vec4 {
        Vec4::new(
            self.0[i * 4],
            self.0[i * 4 + 1],
            self.0[i * 4 + 2],
            self.0[i * 4 + 3],
        )
    }

    /// Element at row `r`, column `c`.
    pub fn get(self, r: usize, c: usize) -> f64 {
        self.0[c * 4 + r]
    }

    /// Set element at row `r`, column `c`.
    pub fn set(&mut self, r: usize, c: usize, v: f64) {
        self.0[c * 4 + r] = v;
    }

    /// Matrix product `self * rhs` (rhs applied first to a column vector).
    #[allow(clippy::should_implement_trait)]
    pub fn mul(&self, rhs: &Self) -> Self {
        let mut out = [0.0; 16];
        for c in 0..4 {
            for r in 0..4 {
                let mut sum = 0.0;
                for k in 0..4 {
                    sum += self.get(r, k) * rhs.get(k, c);
                }
                out[c * 4 + r] = sum;
            }
        }
        Self(out)
    }

    /// Transform a point (`w = 1`), assuming an affine matrix.
    pub fn transform_point(self, p: Vec3) -> Vec3 {
        Vec3::new(
            self.0[0] * p.x + self.0[4] * p.y + self.0[8] * p.z + self.0[12],
            self.0[1] * p.x + self.0[5] * p.y + self.0[9] * p.z + self.0[13],
            self.0[2] * p.x + self.0[6] * p.y + self.0[10] * p.z + self.0[14],
        )
    }

    /// Transform a direction (`w = 0`).
    pub fn transform_vector(self, v: Vec3) -> Vec3 {
        Vec3::new(
            self.0[0] * v.x + self.0[4] * v.y + self.0[8] * v.z,
            self.0[1] * v.x + self.0[5] * v.y + self.0[9] * v.z,
            self.0[2] * v.x + self.0[6] * v.y + self.0[10] * v.z,
        )
    }

    /// The translation.
    pub fn translation_of(self) -> Vec3 {
        Vec3::new(self.0[12], self.0[13], self.0[14])
    }

    /// The transpose.
    pub fn transpose(self) -> Self {
        let mut out = [0.0; 16];
        for c in 0..4 {
            for r in 0..4 {
                out[c * 4 + r] = self.get(r, c);
            }
        }
        Self(out)
    }

    /// Inverse of a rigid transform (rotation + translation): `Rᵀ` and `−Rᵀt`.
    /// For a matrix with scale this is the inverse only when the columns are
    /// orthogonal; use [`Self::inverse_affine`] for a general affine matrix.
    pub fn inverse_rigid(self) -> Option<Self> {
        if !self.is_finite() {
            return None;
        }
        let r = Mat3::from_mat4_upper(&self);
        let rt = r.transpose();
        let t = self.translation_of();
        let nt = rt.mul_vec3(t) * -1.0;
        let mut out = Self::from_cols(rt.col(0), rt.col(1), rt.col(2), nt);
        for c in 0..3 {
            out.0[c * 4 + 3] = 0.0;
        }
        out.0[15] = 1.0;
        Some(out)
    }

    /// Inverse of a general affine matrix (3×3 cofactors), or `None` when the
    /// determinant is singular or not finite.
    pub fn inverse_affine(self) -> Option<Self> {
        if !self.is_finite() {
            return None;
        }
        let a = Mat3::from_mat4_upper(&self);
        let det = a.determinant();
        if !det.is_finite() || det.abs() < 1e-18 {
            return None;
        }
        let mut inv = [0.0; 9];
        for c in 0..3 {
            for r in 0..3 {
                let (ra, rb) = others(c);
                let (ca, cb) = others(r);
                let minor = a.get(ra, ca) * a.get(rb, cb) - a.get(ra, cb) * a.get(rb, ca);
                let sign = if (r + c) % 2 == 0 { 1.0 } else { -1.0 };
                inv[c * 3 + r] = sign * minor / det;
            }
        }
        let inv = Mat3(inv);
        let t = self.translation_of();
        let nt = inv.mul_vec3(t) * -1.0;
        let mut out = Self::from_cols(inv.col(0), inv.col(1), inv.col(2), nt);
        for c in 0..3 {
            out.0[c * 4 + 3] = 0.0;
        }
        out.0[15] = 1.0;
        Some(out)
    }

    /// The normal matrix: inverse transpose of the upper 3×3.
    pub fn normal_matrix(self) -> Mat3 {
        Mat3::from_mat4_upper(&self)
            .inverse_transpose()
            .filter(|m| m.is_finite())
            .unwrap_or(Mat3::IDENTITY)
    }

    /// Every element finite.
    pub fn is_finite(self) -> bool {
        self.0.iter().all(|v| v.is_finite())
    }

    /// Reject non-finite elements.
    pub fn sanitize(self) -> Option<Self> {
        self.is_finite().then_some(self)
    }

    /// The matrix as columns of `f32` for a GPU uniform.
    pub fn to_cols_f32(self) -> [[f32; 4]; 4] {
        let mut out = [[0.0; 4]; 4];
        for (c, col) in out.iter_mut().enumerate() {
            for (r, slot) in col.iter_mut().enumerate() {
                *slot = self.0[c * 4 + r] as f32;
            }
        }
        out
    }
}

impl core::ops::Mul for Mat4 {
    type Output = Self;
    fn mul(self, rhs: Self) -> Self {
        Self::mul(&self, &rhs)
    }
}

/// A unit quaternion, camera-to-world when stored in a [`crate::camera::Camera`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quat {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub w: f64,
}

impl Default for Quat {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Quat {
    /// The identity rotation.
    pub const IDENTITY: Self = Self {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        w: 1.0,
    };

    /// A rotation about `axis` by `rad` radians.
    pub fn from_axis_angle(axis: Vec3, rad: f64) -> Self {
        let axis = axis.normalize_or(Vec3::Z);
        let (s, c) = (rad * 0.5).sin_cos();
        Self {
            x: axis.x * s,
            y: axis.y * s,
            z: axis.z * s,
            w: c,
        }
    }

    /// Normalise, falling back to the identity.
    pub fn normalized(self) -> Self {
        let len = (self.x * self.x + self.y * self.y + self.z * self.z + self.w * self.w).sqrt();
        if !len.is_finite() || len < 1e-24 {
            return Self::IDENTITY;
        }
        let inv = 1.0 / len;
        Self {
            x: self.x * inv,
            y: self.y * inv,
            z: self.z * inv,
            w: self.w * inv,
        }
    }

    /// Hamilton product `self * rhs` (rhs applied first).
    #[allow(clippy::should_implement_trait)]
    pub fn mul(self, rhs: Self) -> Self {
        Self {
            w: self.w * rhs.w - self.x * rhs.x - self.y * rhs.y - self.z * rhs.z,
            x: self.w * rhs.x + self.x * rhs.w + self.y * rhs.z - self.z * rhs.y,
            y: self.w * rhs.y - self.x * rhs.z + self.y * rhs.w + self.z * rhs.x,
            z: self.w * rhs.z + self.x * rhs.y - self.y * rhs.x + self.z * rhs.w,
        }
    }

    /// Rotate a vector.
    pub fn rotate_vec3(self, v: Vec3) -> Vec3 {
        let u = Vec3::new(self.x, self.y, self.z);
        let uv = u.cross(v);
        let uuv = u.cross(uv);
        v + (uv * self.w + uuv) * 2.0
    }

    /// The rotation as a 3×3 matrix.
    pub fn to_mat3(self) -> Mat3 {
        let q = self.normalized();
        let (x, y, z, w) = (q.x, q.y, q.z, q.w);
        let (xx, yy, zz) = (x * x, y * y, z * z);
        let (xy, xz, yz) = (x * y, x * z, y * z);
        let (wx, wy, wz) = (w * x, w * y, w * z);
        Mat3([
            1.0 - 2.0 * (yy + zz),
            2.0 * (xy + wz),
            2.0 * (xz - wy),
            2.0 * (xy - wz),
            1.0 - 2.0 * (xx + zz),
            2.0 * (yz + wx),
            2.0 * (xz + wy),
            2.0 * (yz - wx),
            1.0 - 2.0 * (xx + yy),
        ])
    }

    /// The rotation as a 4×4 affine matrix.
    pub fn to_mat4(self) -> Mat4 {
        let m = self.to_mat3();
        Mat4::from_cols(
            Vec3::new(m.0[0], m.0[1], m.0[2]),
            Vec3::new(m.0[3], m.0[4], m.0[5]),
            Vec3::new(m.0[6], m.0[7], m.0[8]),
            Vec3::ZERO,
        )
    }

    /// The quaternion of a rotation matrix (Shepperd's method). Returns `None`
    /// for a non-finite matrix or one that is not a rotation (determinant ≤ 0).
    pub fn from_mat3(m: Mat3) -> Option<Self> {
        if !m.is_finite() {
            return None;
        }
        let det = m.determinant();
        if !det.is_finite() || det <= 0.0 {
            return None;
        }
        let trace = m.get(0, 0) + m.get(1, 1) + m.get(2, 2);
        let q = if trace > 0.0 {
            let s = (trace + 1.0).sqrt() * 2.0;
            Self {
                w: 0.25 * s,
                x: (m.get(2, 1) - m.get(1, 2)) / s,
                y: (m.get(0, 2) - m.get(2, 0)) / s,
                z: (m.get(1, 0) - m.get(0, 1)) / s,
            }
        } else if m.get(0, 0) > m.get(1, 1) && m.get(0, 0) > m.get(2, 2) {
            let s = (1.0 + m.get(0, 0) - m.get(1, 1) - m.get(2, 2)).sqrt() * 2.0;
            Self {
                w: (m.get(2, 1) - m.get(1, 2)) / s,
                x: 0.25 * s,
                y: (m.get(0, 1) + m.get(1, 0)) / s,
                z: (m.get(0, 2) + m.get(2, 0)) / s,
            }
        } else if m.get(1, 1) > m.get(2, 2) {
            let s = (1.0 + m.get(1, 1) - m.get(0, 0) - m.get(2, 2)).sqrt() * 2.0;
            Self {
                w: (m.get(0, 2) - m.get(2, 0)) / s,
                x: (m.get(0, 1) + m.get(1, 0)) / s,
                y: 0.25 * s,
                z: (m.get(1, 2) + m.get(2, 1)) / s,
            }
        } else {
            let s = (1.0 + m.get(2, 2) - m.get(0, 0) - m.get(1, 1)).sqrt() * 2.0;
            Self {
                w: (m.get(1, 0) - m.get(0, 1)) / s,
                x: (m.get(0, 2) + m.get(2, 0)) / s,
                y: (m.get(1, 2) + m.get(2, 1)) / s,
                z: 0.25 * s,
            }
        };
        Some(q.normalized())
    }

    /// Shortest-arc spherical interpolation.
    pub fn slerp(a: Self, b: Self, t: f64) -> Self {
        let t = t.clamp(0.0, 1.0);
        let mut b = b;
        let mut dot = a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w;
        if dot < 0.0 {
            b = Self {
                x: -b.x,
                y: -b.y,
                z: -b.z,
                w: -b.w,
            };
            dot = -dot;
        }
        if dot > 0.9995 {
            return Self {
                x: a.x + (b.x - a.x) * t,
                y: a.y + (b.y - a.y) * t,
                z: a.z + (b.z - a.z) * t,
                w: a.w + (b.w - a.w) * t,
            }
            .normalized();
        }
        let theta = dot.clamp(-1.0, 1.0).acos();
        let sin_theta = theta.sin();
        if sin_theta.abs() < 1e-12 {
            return a;
        }
        let s0 = ((1.0 - t) * theta).sin() / sin_theta;
        let s1 = (t * theta).sin() / sin_theta;
        Self {
            x: a.x * s0 + b.x * s1,
            y: a.y * s0 + b.y * s1,
            z: a.z * s0 + b.z * s1,
            w: a.w * s0 + b.w * s1,
        }
        .normalized()
    }
}

/// An axis-aligned bounding box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    pub min: Vec3,
    pub max: Vec3,
}

impl Default for Aabb {
    fn default() -> Self {
        Self::EMPTY
    }
}

impl Aabb {
    /// The empty box (inverted corners).
    pub const EMPTY: Self = Self {
        min: Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY),
        max: Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY),
    };

    /// A box from two corners, ordering each component.
    pub fn new(a: Vec3, b: Vec3) -> Self {
        Self {
            min: a.min(b),
            max: a.max(b),
        }
    }

    /// A box from its centre and half-extents.
    pub fn from_center_half(center: Vec3, half: Vec3) -> Self {
        Self {
            min: center - half,
            max: center + half,
        }
    }

    /// A box enclosing a set of points.
    pub fn from_points(points: impl IntoIterator<Item = Vec3>) -> Self {
        let mut out = Self::EMPTY;
        for p in points {
            out.add_point(p);
        }
        out
    }

    /// Grow to include a point. Non-finite points are ignored.
    pub fn add_point(&mut self, p: Vec3) {
        if !p.is_finite() {
            return;
        }
        self.min = self.min.min(p);
        self.max = self.max.max(p);
    }

    /// Grow to include another box.
    pub fn union(&mut self, rhs: Self) {
        if rhs.is_empty() {
            return;
        }
        self.min = self.min.min(rhs.min);
        self.max = self.max.max(rhs.max);
    }

    /// No points.
    pub fn is_empty(self) -> bool {
        self.min.x > self.max.x || self.min.y > self.max.y || self.min.z > self.max.z
    }

    /// Centre.
    pub fn center(self) -> Vec3 {
        if self.is_empty() {
            return Vec3::ZERO;
        }
        (self.min + self.max) * 0.5
    }

    /// Full size along each axis.
    pub fn size(self) -> Vec3 {
        if self.is_empty() {
            return Vec3::ZERO;
        }
        self.max - self.min
    }

    /// Half size along each axis.
    pub fn half_extent(self) -> Vec3 {
        self.size() * 0.5
    }

    /// Radius of the sphere that contains the box at every orientation.
    pub fn radius(self) -> f64 {
        self.half_extent().length()
    }

    /// The eight corners.
    pub fn corners(self) -> [Vec3; 8] {
        let (a, b) = (self.min, self.max);
        [
            Vec3::new(a.x, a.y, a.z),
            Vec3::new(b.x, a.y, a.z),
            Vec3::new(a.x, b.y, a.z),
            Vec3::new(b.x, b.y, a.z),
            Vec3::new(a.x, a.y, b.z),
            Vec3::new(b.x, a.y, b.z),
            Vec3::new(a.x, b.y, b.z),
            Vec3::new(b.x, b.y, b.z),
        ]
    }

    /// Transform the box and take the AABB of the result.
    pub fn transform(self, m: &Mat4) -> Self {
        if self.is_empty() {
            return self;
        }
        let mut out = Self::EMPTY;
        for c in self.corners() {
            out.add_point(m.transform_point(c));
        }
        out
    }

    /// The interval of this box along the ray `eye + t * dir`, where `dir` is a
    /// unit vector: `(zmin, zmax)`. This is the closed form used for near/far.
    pub fn project_interval(self, eye: Vec3, dir: Vec3) -> (f64, f64) {
        if self.is_empty() {
            return (0.0, 0.0);
        }
        let c = self.center();
        let h = self.half_extent();
        let d = dir.abs();
        let zc = (c - eye).dot(dir);
        let zr = h.x * d.x + h.y * d.y + h.z * d.z;
        (zc - zr, zc + zr)
    }
}

/// A plane `normal · p + d = 0`. The decoder keeps the side where
/// `normal · p + d <= 0`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plane {
    pub normal: Vec3,
    pub d: f64,
}

impl Plane {
    /// A plane through `point` facing `normal`.
    pub fn from_point_normal(point: Vec3, normal: Vec3) -> Option<Self> {
        let normal = normal.try_normalize()?;
        Some(Self {
            normal,
            d: -normal.dot(point),
        })
    }

    /// Signed distance (negative on the kept side).
    pub fn signed_distance(self, p: Vec3) -> f64 {
        self.normal.dot(p) + self.d
    }

    /// This plane with a unit normal.
    pub fn normalized(self) -> Option<Self> {
        let len = self.normal.length();
        if !len.is_finite() || len < 1e-24 {
            return None;
        }
        Some(Self {
            normal: self.normal * (1.0 / len),
            d: self.d / len,
        })
    }
}

/// A finite value, or `fallback`.
pub fn finite_or(v: f64, fallback: f64) -> f64 {
    if v.is_finite() { v } else { fallback }
}

/// Clamp a non-finite value to `fallback`, then to `[lo, hi]`.
pub fn clamp_finite(v: f64, lo: f64, hi: f64, fallback: f64) -> f64 {
    finite_or(v, fallback).clamp(lo, hi)
}
