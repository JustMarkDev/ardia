//! The camera: ISO 32000 §13.6.5's camera-to-world form ⇄ a gimbal-free orbit.
//!
//! The PDF stores `/C2W` as a 4×3 row-vector matrix:
//!
//! ```text
//! [ a b c 0 ]        x' = a·x + d·y + g·z + tx
//! [ d e f 0 ]   =>   y' = b·x + e·y + h·z + ty
//! [ g h i 0 ]        z' = c·x + f·y + i·z + tz
//! [ tx ty tz 1 ]
//! ```
//!
//! so in the 12-number array `[a b c d e f g h i tx ty tz]`, `(a,b,c)` is the
//! camera's right axis, `(d,e,f)` its up axis, `(g,h,i)` its forward axis and
//! `(tx,ty,tz)` the eye. The camera looks along **+Z** (left-handed, like
//! Direct3D), which is why the projection below uses `w = z`; feeding these
//! vectors to a right-handed look-at is the single most common 3D-PDF bug.

use crate::math::{Mat3, Mat4, Quat, Vec3};
use crate::scene::Bounds;

/// How `/PS` (perspective) or `/OB` (orthographic) binds the projection to the
/// annotation's box. `Absolute` means no additional fit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrthoBinding {
    /// No fit; use the scale or FOV as given.
    Absolute,
    /// Fit the annotation's width.
    Width,
    /// Fit the annotation's height.
    Height,
    /// Fit the smaller of width and height.
    Min,
    /// Fit the larger of width and height.
    Max,
}

/// A projection from ISO 32000 Table 305/316.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Projection {
    /// `/Subtype /P`: a perspective cone with a full vertical-or-horizontal
    /// angle depending on the binding.
    Perspective {
        /// Full cone angle in degrees, 0..180.
        fov_deg: f64,
        /// Which box dimension the cone's near-plane circle is fitted to.
        binding: OrthoBinding,
    },
    /// `/Subtype /O`: an orthographic view with `/OS` as its scale.
    Orthographic {
        /// Target units per camera unit (`/OS`); 1 is 1:1.
        scale: f64,
    },
}

impl Default for Projection {
    fn default() -> Self {
        // Table 305's default when /P is absent: perspective, 90°.
        Self::Perspective {
            fov_deg: 90.0,
            binding: OrthoBinding::Width,
        }
    }
}

impl Projection {
    /// The 45° cone a viewer uses for an artwork that defines no view.
    pub fn fit_default() -> Self {
        Self::Perspective {
            fov_deg: 45.0,
            binding: OrthoBinding::Absolute,
        }
    }

    /// Clamp a file's values into a usable range.
    pub fn sanitized(self) -> Self {
        match self {
            Self::Perspective { fov_deg, binding } => {
                let fov = if fov_deg.is_finite() {
                    fov_deg.clamp(0.1, 179.9)
                } else {
                    90.0
                };
                Self::Perspective {
                    fov_deg: fov,
                    binding,
                }
            }
            Self::Orthographic { scale } => {
                let scale = if scale.is_finite() && scale > 1e-6 {
                    scale
                } else {
                    1.0
                };
                Self::Orthographic { scale }
            }
        }
    }

    /// The vertical full angle for a viewport of `aspect = width / height`.
    pub fn fov_y_deg(self, aspect: f64) -> f64 {
        let aspect = if aspect.is_finite() && aspect > 1e-6 {
            aspect
        } else {
            1.0
        };
        let Self::Perspective { fov_deg, binding } = self else {
            return 45.0;
        };
        let half = (fov_deg.to_radians() * 0.5).tan();
        let half_y = match binding {
            OrthoBinding::Absolute | OrthoBinding::Height => half,
            OrthoBinding::Width => half / aspect,
            OrthoBinding::Min => {
                if aspect >= 1.0 {
                    half
                } else {
                    half / aspect
                }
            }
            OrthoBinding::Max => {
                if aspect >= 1.0 {
                    half / aspect
                } else {
                    half
                }
            }
        };
        2.0 * half_y.atan().to_degrees()
    }
}

/// Near and far clip policy from `/CS`.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Clipping {
    /// `/ANF` (the default): derive both from the projected artwork.
    #[default]
    Auto,
    /// `/XNF`: use `/N` and `/F` verbatim; a non-finite far means no far clip.
    Explicit {
        /// Near plane in camera units.
        near: f64,
        /// Far plane in camera units; `INFINITY` for none.
        far: f64,
    },
}

/// A camera in orbit form: the pivot is on the view axis by construction, so
/// `eye = target − distance·forward` and orbit/pan/zoom are exact.
#[derive(Clone, Debug)]
pub struct Camera {
    /// Orbit pivot in world space.
    pub target: Vec3,
    /// Eye-to-pivot distance.
    pub distance: f64,
    /// Camera-to-world rotation.
    pub orientation: Quat,
    /// Projection.
    pub projection: Projection,
    /// Clip policy.
    pub clipping: Clipping,
    /// The file's camera frame was mirrored (`det(a,b,c) < 0`); the projection
    /// negates x to reproduce it.
    pub mirror_x: bool,
    /// World up used for the turntable's yaw axis.
    pub up_hint: Vec3,
    /// Effective near plane from the last [`Self::near_far`].
    pub near: f64,
    /// Effective far plane from the last [`Self::near_far`].
    pub far: f64,
}

impl Camera {
    /// A camera fitted to `bounds` with the given projection.
    pub fn fit(bounds: &Bounds, projection: Projection) -> Self {
        let mut camera = Self {
            target: bounds.center,
            distance: bounds.safe_radius() * 3.0,
            orientation: Quat::IDENTITY,
            projection: projection.sanitized(),
            clipping: Clipping::Auto,
            mirror_x: false,
            up_hint: Vec3::Y,
            near: 0.01,
            far: 1000.0,
        };
        camera.fit_bounds(bounds);
        camera
    }

    /// A camera from the PDF's 12-number `/C2W` and `/CO`. Invalid input is
    /// repaired (normalised, projected pivot) rather than rejected, because a
    /// saved view with one bad number should still show the model; the decoder
    /// rejects non-finite arrays before they reach here.
    pub fn from_c2w(c2w: &[f64; 12], co: Option<f64>, bounds: &Bounds) -> Self {
        let a = Vec3::new(c2w[0], c2w[1], c2w[2]);
        let b = Vec3::new(c2w[3], c2w[4], c2w[5]);
        let c = Vec3::new(c2w[6], c2w[7], c2w[8]);
        let t = Vec3::new(c2w[9], c2w[10], c2w[11]);
        if !a.is_finite() || !b.is_finite() || !c.is_finite() || !t.is_finite() {
            return Self::fit(bounds, Projection::fit_default());
        }
        let f = c.try_normalize().unwrap_or(Vec3::Z);
        let u = (b - f * b.dot(f))
            .try_normalize()
            .unwrap_or_else(|| f.any_perpendicular());
        let r = u.cross(f);
        let mirror_x = a.dot(r) < 0.0;
        let orientation = Quat::from_mat3(Mat3::from_cols(r, u, f)).unwrap_or(Quat::IDENTITY);
        let d = match co {
            Some(d) if d.is_finite() && d >= 0.0 => d,
            _ => (bounds.center - t).dot(f).max(0.0),
        };
        Self {
            target: t + f * d,
            distance: d.max(1e-6),
            orientation,
            projection: Projection::default(),
            clipping: Clipping::Auto,
            mirror_x,
            up_hint: Vec3::Y,
            near: 0.01,
            far: 1000.0,
        }
    }

    /// A camera from an eye, target and up hint.
    pub fn from_pose(eye: Vec3, target: Vec3, up_hint: Vec3, projection: Projection) -> Self {
        let f = (target - eye).try_normalize().unwrap_or(Vec3::Z);
        let up_hint = up_hint.try_normalize().unwrap_or(Vec3::Y);
        let u = (up_hint - f * up_hint.dot(f))
            .try_normalize()
            .unwrap_or_else(|| f.any_perpendicular());
        let r = u.cross(f);
        Self {
            target,
            distance: (target - eye).length().max(1e-6),
            orientation: Quat::from_mat3(Mat3::from_cols(r, u, f)).unwrap_or(Quat::IDENTITY),
            projection: projection.sanitized(),
            clipping: Clipping::Auto,
            mirror_x: true,
            up_hint,
            near: 0.01,
            far: 1000.0,
        }
    }

    /// Forward (the camera's +Z) in world space.
    pub fn forward(&self) -> Vec3 {
        self.orientation.rotate_vec3(Vec3::Z)
    }

    /// Right (the camera's +X).
    pub fn right(&self) -> Vec3 {
        self.orientation.rotate_vec3(Vec3::X)
    }

    /// Up (the camera's +Y).
    pub fn up(&self) -> Vec3 {
        self.orientation.rotate_vec3(Vec3::Y)
    }

    /// The world direction of screen right (camera +X, mirrored when the
    /// projection flips x).
    pub fn screen_right(&self) -> Vec3 {
        let right = self.right();
        if self.mirror_x { -right } else { right }
    }

    /// The eye.
    pub fn eye(&self) -> Vec3 {
        self.target - self.forward() * self.distance
    }

    /// The camera-to-world 12-number array, in the PDF's layout.
    pub fn to_c2w(&self) -> [f64; 12] {
        let mut r = self.right();
        if self.mirror_x {
            r = -r;
        }
        let u = self.up();
        let f = self.forward();
        let e = self.eye();
        [r.x, r.y, r.z, u.x, u.y, u.z, f.x, f.y, f.z, e.x, e.y, e.z]
    }

    /// The U3D/column-major 4×4 form of [`Self::to_c2w`].
    pub fn to_c2w_matrix(&self) -> Mat4 {
        let m = self.to_c2w();
        Mat4::from_cols(
            Vec3::new(m[0], m[1], m[2]),
            Vec3::new(m[3], m[4], m[5]),
            Vec3::new(m[6], m[7], m[8]),
            Vec3::new(m[9], m[10], m[11]),
        )
    }

    /// Reframe so the whole bounding sphere is visible, keeping `up_hint`.
    pub fn fit_bounds(&mut self, bounds: &Bounds) {
        let radius = bounds.safe_radius();
        self.target = bounds.center;
        let dir = Vec3::new(1.0, 1.0, 1.0).normalize_or(Vec3::Z);
        let forward = -dir;
        let up_hint = self.up_hint.try_normalize().unwrap_or(Vec3::Y);
        let up = (up_hint - forward * up_hint.dot(forward))
            .try_normalize()
            .unwrap_or_else(|| forward.any_perpendicular());
        let right = up.cross(forward);
        if let Some(q) = Quat::from_mat3(Mat3::from_cols(right, up, forward)) {
            self.orientation = q;
        }
        self.distance = match self.projection {
            Projection::Perspective { fov_deg, .. } => {
                let fov = fov_deg
                    .to_radians()
                    .clamp(0.1f64.to_radians(), 179.0f64.to_radians());
                let d = radius / (fov * 0.5).sin().max(1e-6) * 1.05;
                d.max(radius * 1.05).max(1e-3)
            }
            Projection::Orthographic { scale } => {
                let _ = scale;
                (radius * 4.0).max(1e-3)
            }
        };
        // The fitted basis is a proper rotation (right = up x forward); the
        // projection flips x so screen-right is forward x up, the physical
        // right of a right-handed world. Leaving this false is what made a
        // model seen from behind read mirrored.
        self.mirror_x = true;
    }

    /// Orbit by a yaw about [`Self::up_hint`] and a pitch about the camera's
    /// local X. The pivot and distance stay fixed.
    pub fn orbit(&mut self, dyaw_rad: f64, dpitch_rad: f64) {
        if !dyaw_rad.is_finite() || !dpitch_rad.is_finite() {
            return;
        }
        let yaw = Quat::from_axis_angle(self.up_hint, dyaw_rad);
        let pitch = Quat::from_axis_angle(Vec3::X, dpitch_rad);
        let q = yaw.mul(self.orientation).mul(pitch).normalized();
        let forward = q.rotate_vec3(Vec3::Z);
        // A turntable has one singularity: looking straight along the world up.
        if forward.dot(self.up_hint).abs() > 1.0 - 1e-4 {
            return;
        }
        self.orientation = q;
    }

    /// Pan at the pivot's depth: the point under the cursor follows the pointer.
    pub fn pan(&mut self, dx_px: f64, dy_px: f64, viewport_w: f64, viewport_h: f64) {
        let h = viewport_h.max(1.0);
        let _ = viewport_w;
        let world_per_px = match self.projection {
            Projection::Perspective { fov_deg, .. } => {
                let t = (self.projection.fov_y_deg(viewport_w / h).to_radians() * 0.5).tan();
                let _ = fov_deg;
                2.0 * self.distance * t / h
            }
            Projection::Orthographic { scale } => 2.0 / (scale.max(1e-6) * h),
        };
        if !world_per_px.is_finite() {
            return;
        }
        self.target +=
            self.screen_right() * (-dx_px * world_per_px) + self.up() * (dy_px * world_per_px);
    }

    /// Dolly: `factor > 1` moves closer. Multiplicative, never additive.
    pub fn zoom(&mut self, factor: f64) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let d = self.distance / factor;
        if d.is_finite() {
            self.distance = d.clamp(1e-9, 1e15);
        }
    }

    /// The viewport aspect (width / height).
    pub fn projection_matrix(&self, aspect: f64, bounds: &Bounds) -> Mat4 {
        self.projection_matrix_for(aspect, bounds, self.clipping)
    }

    /// The projection matrix for an explicit clip policy (used by the software
    /// rasteriser and by exporters that need a reverse-Z variant).
    pub fn projection_matrix_for(&self, aspect: f64, bounds: &Bounds, clipping: Clipping) -> Mat4 {
        let aspect = if aspect.is_finite() && aspect > 1e-6 {
            aspect
        } else {
            1.0
        };
        let (mut near, mut far) = self.near_far(aspect, bounds, clipping);
        if !near.is_finite() || near <= 0.0 {
            near = 1e-6;
        }
        if !far.is_finite() || far <= near {
            far = near * 1.0001 + 1.0;
        }
        let mut m = match self.projection {
            Projection::Perspective { .. } => {
                let fov_y = self.projection.fov_y_deg(aspect).to_radians();
                let t = (fov_y * 0.5).tan().max(1e-6);
                let mut m = Mat4::IDENTITY;
                m.set(0, 0, 1.0 / (aspect * t));
                m.set(1, 1, 1.0 / t);
                m.set(2, 2, far / (far - near));
                m.set(3, 2, 1.0);
                m.set(2, 3, -(far * near) / (far - near));
                m
            }
            Projection::Orthographic { scale } => {
                let scale = if scale.is_finite() && scale > 1e-6 {
                    scale
                } else {
                    1.0
                };
                let half_h = 1.0 / scale;
                let mut m = Mat4::IDENTITY;
                m.set(0, 0, 1.0 / (aspect * half_h));
                m.set(1, 1, 1.0 / half_h);
                m.set(2, 2, 1.0 / (far - near));
                m.set(2, 3, -near / (far - near));
                m
            }
        };
        if self.mirror_x {
            m.set(0, 0, -m.get(0, 0));
        }
        m
    }

    /// The near and far planes: `/ANF` projects the AABB onto the view axis and
    /// pads by 2% of its depth; `/XNF` uses the file's values.
    pub fn near_far(&self, aspect: f64, bounds: &Bounds, clipping: Clipping) -> (f64, f64) {
        let dir = self.forward();
        let eye = self.eye();
        let (zmin, zmax) = bounds_aabb(bounds).project_interval(eye, dir);
        let extent = (zmax - zmin).max(1e-6);
        let pad = 0.02 * extent;
        let (mut near, mut far) = match clipping {
            Clipping::Auto => (zmin - pad, zmax + pad),
            Clipping::Explicit { near, far } => (
                near,
                if far.is_finite() && far > near {
                    far
                } else {
                    zmax + pad
                },
            ),
        };
        if matches!(self.projection, Projection::Perspective { .. }) {
            let floor = (far.max(1.0) * 1e-6).max(1e-5);
            let _ = aspect;
            near = near.max(floor);
        } else {
            near = near.max(0.0);
        }
        if far <= near {
            far = near * 1.0001 + 1e-3;
        }
        (near, far)
    }

    /// The full world-to-camera matrix (rotation and eye translation).
    pub fn view_matrix(&self) -> Mat4 {
        let (r, u, f) = (self.right(), self.up(), self.forward());
        let e = self.eye();
        Mat4::from_cols(
            Vec3::new(r.x, u.x, f.x),
            Vec3::new(r.y, u.y, f.y),
            Vec3::new(r.z, u.z, f.z),
            Vec3::new(-r.dot(e), -u.dot(e), -f.dot(e)),
        )
    }

    /// The rotation-only view matrix used with camera-relative model matrices
    /// (the eye translation is already subtracted from each node's world).
    pub fn view_rotation(&self) -> Mat4 {
        let (r, u, f) = (self.right(), self.up(), self.forward());
        Mat4::from_cols(
            Vec3::new(r.x, u.x, f.x),
            Vec3::new(r.y, u.y, f.y),
            Vec3::new(r.z, u.z, f.z),
            Vec3::ZERO,
        )
    }

    /// A world-space ray through a pixel, in the usual top-left pixel origin.
    pub fn ray(&self, px: f64, py: f64, width: f64, height: f64) -> (Vec3, Vec3) {
        let width = width.max(1.0);
        let height = height.max(1.0);
        let aspect = width / height;
        let origin = self.eye();
        match self.projection {
            Projection::Perspective { .. } => {
                let t = (self.projection.fov_y_deg(aspect).to_radians() * 0.5).tan();
                let mut xc = (2.0 * px / width - 1.0) * aspect * t;
                if self.mirror_x {
                    xc = -xc;
                }
                let yc = (1.0 - 2.0 * py / height) * t;
                let dir = self
                    .orientation
                    .rotate_vec3(Vec3::new(xc, yc, 1.0))
                    .normalize_or(self.forward());
                (origin, dir)
            }
            Projection::Orthographic { scale } => {
                let scale = if scale.is_finite() && scale > 1e-6 {
                    scale
                } else {
                    1.0
                };
                let half_h = 1.0 / scale;
                let mut xc = (2.0 * px / width - 1.0) * aspect * half_h;
                if self.mirror_x {
                    xc = -xc;
                }
                let yc = (1.0 - 2.0 * py / height) * half_h;
                let origin = origin + self.screen_right() * xc + self.up() * yc;
                (origin, self.forward())
            }
        }
    }
}

fn bounds_aabb(bounds: &Bounds) -> crate::math::Aabb {
    if bounds.radius <= 0.0 && bounds.max.x < bounds.min.x {
        return crate::math::Aabb::EMPTY;
    }
    crate::math::Aabb::new(bounds.min, bounds.max)
}
