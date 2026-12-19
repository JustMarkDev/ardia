//! ISO 32000 §13.6.4.4 lighting schemes and §13.6.4.5 render modes.
//!
//! All lights except `Artwork` are infinite (distant) lights: a direction and a
//! colour, no position, no shadows. A direction of exactly `(0,0,0)` is the
//! spec's "attached to the camera" sentinel (`CAD`'s key light and `Headlamp`);
//! [`ResolvedLights::for_camera`] fills it with the camera's forward direction.

use crate::camera::Camera;
use crate::math::Vec3;

/// The twelve `/LS /Subtype` values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LightingScheme {
    /// Use the lights in the 3D payload.
    Artwork,
    /// No lighting (emissive/base colour only).
    None,
    /// Three neutral lights.
    White,
    /// Three bright neutral lights.
    Day,
    /// Three warm/cool lights.
    Night,
    /// Three lights plus a 0.5 ambient term.
    Hard,
    /// Three saturated primary lights.
    Primary,
    /// Three blue-grey lights.
    Blue,
    /// Three red lights.
    Red,
    /// Six axis-aligned lights.
    Cube,
    /// Four lights; the key light follows the camera.
    Cad,
    /// One light attached to the camera, plus ambient.
    Headlamp,
}

impl LightingScheme {
    /// The scheme named by a PDF `/Subtype` name.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "Artwork" => Self::Artwork,
            "None" => Self::None,
            "White" => Self::White,
            "Day" => Self::Day,
            "Night" => Self::Night,
            "Hard" => Self::Hard,
            "Primary" => Self::Primary,
            "Blue" => Self::Blue,
            "Red" => Self::Red,
            "Cube" => Self::Cube,
            "CAD" => Self::Cad,
            "Headlamp" => Self::Headlamp,
            _ => return None,
        })
    }

    /// The scheme's concrete lights.
    pub fn resolve(self) -> ResolvedLights {
        let mut out = ResolvedLights {
            ambient: Vec3::ZERO,
            lights: Vec::new(),
            from_artwork: false,
        };
        match self {
            Self::Artwork => out.from_artwork = true,
            Self::None => {}
            Self::White => {
                out.lights = lights(&[
                    (0.38, 0.38, 0.45, -2.0, -1.5, -0.5),
                    (0.60, 0.60, 0.67, 2.0, 1.1, -2.5),
                    (0.50, 0.50, 0.57, -0.5, 0.0, 2.0),
                ])
            }
            Self::Day => {
                out.lights = lights(&[
                    (0.50, 0.50, 0.50, -2.0, -1.5, -0.5),
                    (0.80, 0.80, 0.90, 2.0, 1.1, -2.5),
                    (0.90, 0.90, 0.90, 0.02, 0.01, 2.0),
                ])
            }
            Self::Night => {
                out.lights = lights(&[
                    (1.00, 0.75, 0.39, -2.0, -1.5, -0.5),
                    (0.31, 0.47, 0.55, 2.0, 1.1, -2.5),
                    (0.50, 0.50, 1.00, 0.0, 0.0, 2.0),
                ])
            }
            Self::Hard => {
                out.ambient = Vec3::new(0.5, 0.5, 0.5);
                out.lights = lights(&[
                    (0.50, 0.50, 0.50, -1.5, -1.5, -1.5),
                    (0.80, 0.80, 0.90, 1.5, 1.5, -1.5),
                    (0.90, 0.90, 0.90, -0.5, 0.0, 2.0),
                ]);
            }
            Self::Primary => {
                out.lights = lights(&[
                    (1.00, 0.20, 0.50, -2.0, -1.5, -0.5),
                    (0.20, 1.00, 0.50, 2.0, 1.1, -2.5),
                    (0.00, 0.00, 1.00, 0.0, 0.0, 2.0),
                ])
            }
            Self::Blue => {
                out.lights = lights(&[
                    (0.40, 0.40, 0.70, -2.0, -1.5, -0.5),
                    (0.75, 0.75, 0.95, 2.0, 1.1, -2.5),
                    (0.70, 0.70, 0.95, 0.0, 0.0, 2.0),
                ])
            }
            Self::Red => {
                out.lights = lights(&[
                    (0.80, 0.30, 0.40, -2.0, -1.5, -0.5),
                    (0.95, 0.50, 0.70, 2.0, 1.1, -2.5),
                    (0.95, 0.40, 0.50, 0.0, 0.0, 2.0),
                ])
            }
            Self::Cube => {
                let c = Vec3::new(0.4, 0.4, 0.4);
                let dirs = [
                    Vec3::new(1.0, 0.01, 0.01),
                    Vec3::new(0.01, 1.0, 0.01),
                    Vec3::new(0.01, 0.01, 1.0),
                    Vec3::new(-1.0, 0.01, 0.01),
                    Vec3::new(0.01, -1.0, 0.01),
                    Vec3::new(0.01, 0.01, -1.0),
                ];
                out.lights = dirs
                    .into_iter()
                    .map(|d| DirLight {
                        direction: d.normalize_or(Vec3::Z),
                        color: c,
                        camera_attached: false,
                    })
                    .collect();
            }
            Self::Cad => {
                out.lights = vec![
                    DirLight {
                        direction: Vec3::ZERO,
                        color: Vec3::new(0.72, 0.72, 0.81),
                        camera_attached: true,
                    },
                    DirLight {
                        direction: Vec3::new(-2.0, -1.5, -0.5).normalize_or(Vec3::Z),
                        color: Vec3::new(0.20, 0.20, 0.20),
                        camera_attached: false,
                    },
                    DirLight {
                        direction: Vec3::new(2.0, 1.1, -2.5).normalize_or(Vec3::Z),
                        color: Vec3::new(0.32, 0.32, 0.32),
                        camera_attached: false,
                    },
                    DirLight {
                        direction: Vec3::new(0.04, 0.01, 2.0).normalize_or(Vec3::Z),
                        color: Vec3::new(0.36, 0.36, 0.36),
                        camera_attached: false,
                    },
                ]
            }
            Self::Headlamp => {
                out.ambient = Vec3::new(0.1, 0.1, 0.1);
                out.lights = vec![DirLight {
                    direction: Vec3::ZERO,
                    color: Vec3::new(0.8, 0.8, 0.9),
                    camera_attached: true,
                }];
            }
        }
        out
    }
}

/// One distant light. `direction` is the direction the rays travel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DirLight {
    /// Travel direction in world space, or zero when camera-attached.
    pub direction: Vec3,
    /// RGB intensity.
    pub color: Vec3,
    /// The direction follows the camera.
    pub camera_attached: bool,
}

/// A resolved lighting rig.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedLights {
    /// Ambient RGB, added to the diffuse term.
    pub ambient: Vec3,
    /// Up to six lights (the `Cube` scheme has six).
    pub lights: Vec<DirLight>,
    /// `Artwork`: the viewer should use the payload's own lights.
    pub from_artwork: bool,
}

impl ResolvedLights {
    /// Directions resolved for a camera: camera-attached lights use its forward
    /// axis, so a surface facing the eye is lit.
    pub fn for_camera(&self, camera: &Camera) -> ResolvedLights {
        let forward = camera.forward();
        let mut out = self.clone();
        for light in &mut out.lights {
            if light.camera_attached {
                light.direction = forward;
            }
        }
        out
    }

    /// Evaluate the diffuse term for a unit normal, as the fragment shader and
    /// the CPU rasteriser do. `(A + Σ c·max(0, n·(−L)))`.
    pub fn shade(&self, normal: Vec3) -> Vec3 {
        let n = normal.normalize_or(Vec3::Y);
        let mut c = self.ambient;
        for light in &self.lights {
            let e = n.dot(-light.direction).max(0.0);
            c += light.color * e;
        }
        c
    }
}

fn lights(table: &[(f64, f64, f64, f64, f64, f64)]) -> Vec<DirLight> {
    table
        .iter()
        .map(|&(r, g, b, x, y, z)| DirLight {
            direction: Vec3::new(x, y, z).normalize_or(Vec3::Z),
            color: Vec3::new(r, g, b),
            camera_attached: false,
        })
        .collect()
}

/// The fifteen `/RM /Subtype` values.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum RenderMode {
    /// Lit, textured triangles.
    #[default]
    Solid,
    /// Solid plus every edge.
    SolidWireframe,
    /// Solid, blended with `/O`.
    Transparent,
    /// Transparent surfaces plus opaque edges.
    TransparentWireframe,
    /// Each node's local AABB edges.
    BoundingBox,
    /// Each node's AABB faces.
    TransparentBoundingBox,
    /// AABB faces plus edges.
    TransparentBoundingBoxOutline,
    /// Every edge, no hidden-line removal.
    Wireframe,
    /// Edges with per-vertex lighting.
    ShadedWireframe,
    /// Edges with hidden lines removed.
    HiddenWireframe,
    /// Points.
    Vertices,
    /// Points with per-vertex lighting.
    ShadedVertices,
    /// Flat surfaces with silhouette edges.
    Illustration,
    /// Lit surfaces with silhouette edges.
    SolidOutline,
    /// Lit surfaces, an emissive lift and silhouette edges.
    ShadedIllustration,
}

impl RenderMode {
    /// The mode named by a PDF `/Subtype` name.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "Solid" => Self::Solid,
            "SolidWireframe" => Self::SolidWireframe,
            "Transparent" => Self::Transparent,
            "TransparentWireframe" => Self::TransparentWireframe,
            "BoundingBox" => Self::BoundingBox,
            "TransparentBoundingBox" => Self::TransparentBoundingBox,
            "TransparentBoundingBoxOutline" => Self::TransparentBoundingBoxOutline,
            "Wireframe" => Self::Wireframe,
            "ShadedWireframe" => Self::ShadedWireframe,
            "HiddenWireframe" => Self::HiddenWireframe,
            "Vertices" => Self::Vertices,
            "ShadedVertices" => Self::ShadedVertices,
            "Illustration" => Self::Illustration,
            "SolidOutline" => Self::SolidOutline,
            "ShadedIllustration" => Self::ShadedIllustration,
            _ => return None,
        })
    }

    /// Draw filled triangles.
    pub fn faces(self) -> bool {
        !matches!(
            self,
            Self::BoundingBox
                | Self::Wireframe
                | Self::ShadedWireframe
                | Self::HiddenWireframe
                | Self::Vertices
                | Self::ShadedVertices
        )
    }

    /// Draw edges.
    pub fn edges(self) -> bool {
        matches!(
            self,
            Self::SolidWireframe
                | Self::TransparentWireframe
                | Self::BoundingBox
                | Self::TransparentBoundingBoxOutline
                | Self::Wireframe
                | Self::ShadedWireframe
                | Self::HiddenWireframe
                | Self::Illustration
                | Self::SolidOutline
                | Self::ShadedIllustration
        )
    }

    /// Draw points.
    pub fn points(self) -> bool {
        matches!(self, Self::Vertices | Self::ShadedVertices)
    }

    /// Surfaces are blended, not opaque.
    pub fn transparent(self) -> bool {
        matches!(
            self,
            Self::Transparent
                | Self::TransparentWireframe
                | Self::TransparentBoundingBox
                | Self::TransparentBoundingBoxOutline
        )
    }

    /// The mode uses `/AC` for its added lines.
    pub fn uses_aux_color(self) -> bool {
        self.edges() && !matches!(self, Self::ShadedWireframe | Self::ShadedVertices)
    }

    /// The mode uses `/FC` for its added faces.
    pub fn uses_face_color(self) -> bool {
        matches!(
            self,
            Self::TransparentBoundingBox | Self::TransparentBoundingBoxOutline | Self::Illustration
        )
    }

    /// AABB representations rather than the model's triangles.
    pub fn bounding_boxes(self) -> bool {
        matches!(
            self,
            Self::BoundingBox | Self::TransparentBoundingBox | Self::TransparentBoundingBoxOutline
        )
    }
}
