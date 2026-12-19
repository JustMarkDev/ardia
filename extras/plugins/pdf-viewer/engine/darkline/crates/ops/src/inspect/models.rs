//! The 3D models a document's pages carry: metadata from the dictionaries, and, on request,
//! what each payload decodes to.

use super::Inspector;
use crate::util::r2;
use reader_core::pdf3d::{
    Activation3D, ActivationState, ActivationWhen, DeactivationWhen, Model3DInfo, Model3DFormat,
};
use reader_core::reader_3d;
use reader_core::{CancelToken, ErrorKind};
use serde::Serialize;

/// One 3D annotation's model metadata, cheap enough for a listing of every annotation.
#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
pub struct ModelMeta {
    /// `"U3D"` or `"PRC"`; absent when the stream declares neither.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// The `/3DD` stream's object id (`"186 0"`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream: Option<String>,
    /// Encoded (still filtered) bytes of `stream`.
    pub bytes: usize,
    /// Number of `/VA` views, or 1 for an inline `/3DV` view.
    pub view_count: usize,
    /// The resolved default view's name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_view: Option<String>,
    /// `/3DA`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub activation: Option<Activation>,
    /// `/3DI`: the author intended interactive use (no orbit UI when false; still drawn).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interactive: Option<bool>,
    /// `/3DU` measurement units, when the annotation defines them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub units: Option<Units>,
    /// Whether `/AP /N` gives the annotation a usable poster.
    pub has_poster: bool,
    /// Decoded scene counts, only with `--decode`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scene: Option<SceneStats>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// The annotation's `/3DU` display units: displayed = scale × model.
#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
pub struct Units {
    /// The label shown (`mm`, `in`...).
    pub label: String,
    /// Displayed units per model unit.
    pub scale: f64,
}

/// `/3DA`: when the model activates, what it becomes, and the toolbar policy.
#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
pub struct Activation {
    /// `page_open`, `page_visible` or `explicit`.
    pub activate: String,
    /// `page_close`, `page_invisible` or `explicit`.
    pub deactivate: String,
    /// `uninstantiated`, `instantiated` or `live`.
    pub on_activate: String,
    /// `uninstantiated`, `instantiated` or `live`.
    pub on_deactivate: String,
    pub toolbar: bool,
    pub navigation_panel: bool,
    /// PDF 2.0 `/Transparent`.
    pub transparent: bool,
}

impl Activation {
    fn of(a: Activation3D) -> Self {
        let state = |s: ActivationState| match s {
            ActivationState::Uninstantiated => "uninstantiated",
            ActivationState::Instantiated => "instantiated",
            ActivationState::Live => "live",
        };
        Self {
            activate: match a.activate {
                ActivationWhen::PageOpen => "page_open",
                ActivationWhen::PageVisible => "page_visible",
                ActivationWhen::Explicit => "explicit",
            }
            .into(),
            deactivate: match a.deactivate {
                DeactivationWhen::PageClose => "page_close",
                DeactivationWhen::PageInvisible => "page_invisible",
                DeactivationWhen::Explicit => "explicit",
            }
            .into(),
            on_activate: state(a.on_activate).into(),
            on_deactivate: state(a.on_deactivate).into(),
            toolbar: a.toolbar,
            navigation_panel: a.navigation_panel,
            transparent: a.transparent,
        }
    }
}

/// A view's camera and display settings, without the geometry.
#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
pub struct ViewSummary {
    pub index: usize,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub internal_name: Option<String>,
    /// `perspective` or `orthographic`; absent when the view uses the artwork's camera.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub projection: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub render_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lighting: Option<String>,
    /// Has an explicit `/C2W` camera (otherwise the payload's own view).
    pub camera: bool,
    pub cross_sections: usize,
    pub node_overrides: usize,
    pub reset_nodes: bool,
}

/// What a decoded scene holds, for `models --decode`.
#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
pub struct SceneStats {
    pub meshes: usize,
    pub vertices: usize,
    pub triangles: usize,
    /// Line segments.
    pub lines: usize,
    pub points: usize,
    pub nodes: usize,
    pub materials: usize,
    pub textures: usize,
    /// `[min_x, min_y, min_z, max_x, max_y, max_z]` in model units, finite.
    pub bounds: [f64; 6],
    /// Metres per model unit (1.0 when the payload does not say).
    pub units: f64,
}

/// One 3D annotation, for `darkline models` (`reader.models/1`).
#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
pub struct ModelReport {
    /// 1-based page, as every page in the CLI's output.
    pub page: usize,
    /// Place in the page's `/Annots`, from 0 (as `annotations` lists it).
    pub index: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// `[x0, y0, x1, y1]` in page space (y down).
    pub rect: [f32; 4],
    #[serde(flatten)]
    pub model: ModelMeta,
    pub views: Vec<ViewSummary>,
}

fn default_view_name(info: &Model3DInfo) -> Option<String> {
    if let Some(spec) = &info.default_view_spec {
        return Some(spec.name.clone());
    }
    info.default_view.and_then(|i| info.views.get(i).map(|v| v.name.clone()))
}

fn views(info: &Model3DInfo) -> Vec<ViewSummary> {
    info.views
        .iter()
        .enumerate()
        .map(|(index, v)| ViewSummary {
            index,
            name: v.name.clone(),
            internal_name: v.internal_name.clone(),
            projection: v.projection.map(|p| match p {
                reader_3d::Projection::Perspective { .. } => "perspective".to_string(),
                reader_3d::Projection::Orthographic { .. } => "orthographic".to_string(),
            }),
            render_mode: v.render_mode.map(|m| format!("{m:?}")),
            lighting: v.lighting.map(|l| format!("{l:?}")),
            camera: v.c2w.is_some(),
            cross_sections: v.cross_sections.len(),
            node_overrides: v.node_overrides.len(),
            reset_nodes: v.reset_nodes,
        })
        .collect()
}

impl ModelMeta {
    /// Dictionaries only: no stream decoded.
    pub fn of(info: &Model3DInfo) -> Self {
        Self {
            format: (info.format != Model3DFormat::Unknown).then(|| info.format.name().to_string()),
            stream: info.stream_id.clone(),
            bytes: info.stream_bytes,
            view_count: info.views.len().max(usize::from(info.default_view_spec.is_some())),
            default_view: default_view_name(info),
            activation: Some(Activation::of(info.activation)),
            interactive: Some(info.interactive),
            units: info.units.as_ref().map(|u| Units { label: u.label.clone(), scale: u.scale() }),
            has_poster: info.has_poster,
            scene: None,
            warnings: Vec::new(),
            error: None,
        }
    }
}

impl ModelReport {
    fn of(info: &Model3DInfo, scene: Option<SceneStats>, warnings: Vec<String>, error: Option<String>) -> Self {
        Self {
            page: info.page + 1,
            index: info.annot_index,
            id: info.obj_id.clone(),
            rect: [r2(info.rect[0] as f64), r2(info.rect[1] as f64), r2(info.rect[2] as f64), r2(info.rect[3] as f64)],
            model: ModelMeta {
                scene,
                warnings,
                error,
                ..ModelMeta::of(info)
            },
            views: views(info),
        }
    }
}

fn scene_stats(scene: &reader_3d::Scene) -> SceneStats {
    let b = scene.bounds;
    SceneStats {
        meshes: scene.parts.len(),
        vertices: scene.vertices.len(),
        triangles: scene.triangle_indices.len() / 3,
        lines: scene.line_indices.len() / 2,
        points: scene.point_indices.len(),
        nodes: scene.nodes.len(),
        materials: scene.materials.len(),
        textures: scene.textures.len(),
        bounds: [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z],
        units: scene.units,
    }
}

impl Inspector {
    /// The page's 3D models. `decode` reads and decodes each payload under `Limits::DESKTOP`,
    /// catching a panic so one hostile model reports an `error` instead of ending the command.
    pub fn models_3d(&self, page: usize, decode: bool) -> reader_core::Result<Vec<ModelReport>> {
        // A page without an /Annots entry of subtype 3D pays no document construction.
        let p = self.page(page)?;
        let Some(annots) = p.raw().get::<hayro_interpret::hayro_syntax::object::Array<'_>>(b"Annots") else { return Ok(Vec::new()) };
        let has = annots.iter::<hayro_interpret::hayro_syntax::object::Dict<'_>>().any(|a| {
            a.get::<hayro_interpret::hayro_syntax::object::Name<'_>>(b"Subtype").is_some_and(|s| s.as_str() == "3D")
        });
        if !has {
            return Ok(Vec::new());
        }
        let doc = reader_core::Document::from_engine(self.pdf.clone())?;
        let infos = doc.models_3d(page);
        let mut out = Vec::with_capacity(infos.len());
        for info in infos {
            if !decode {
                out.push(ModelReport::of(&info, None, Vec::new(), None));
                continue;
            }
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                doc.decode_model_3d(page, info.annot_index, &reader_3d::Limits::DESKTOP, &CancelToken::new())
            }));
            match result {
                Ok(Ok((scene, _))) => out.push(ModelReport::of(&info, Some(scene_stats(&scene)), scene.warnings.clone(), None)),
                Ok(Err(e)) => out.push(ModelReport::of(&info, None, Vec::new(), Some(format!("{}: {}", e.code(), e.message)))),
                Err(_) => out.push(ModelReport::of(&info, None, Vec::new(), Some("decoding the model failed: an engine bug".into()))),
            }
        }
        Ok(out)
    }
}

impl crate::pdf::EditDoc {
    /// A page's 3D annotation metadata, for a document tool listing: dictionaries only, so no
    /// artwork stream is read. `None` when the annotation is not 3D.
    pub fn model_meta(&self, page: usize, annot: crate::pdf::Ref) -> Option<ModelMeta> {
        let index = crate::edit::annots::place(self, page, annot)?;
        let insp = Inspector::from_engine(self.source(0).pdf.clone());
        insp.models_3d(page, false).ok()?.into_iter().find(|m| m.index == index).map(|m| m.model)
    }
}

/// The error code a failed model decode reports (`limit`, `invalid_pdf`, `unsupported`).
pub fn error_code(e: &reader_core::Error) -> &'static str {
    match e.kind {
        ErrorKind::Limit => "limit",
        other => other.code(),
    }
}
