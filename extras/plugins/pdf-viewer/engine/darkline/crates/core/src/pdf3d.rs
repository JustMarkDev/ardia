//! PDF 3D annotations: ISO 32000 §13.6 metadata, lazy decoding and the viewer.
//!
//! Nothing here runs when a document is opened, and a page without `/Subtype /3D` pays one
//! `/Annots` scan at most: the dictionaries are read only when a caller asks for a page's
//! models, and the artwork stream only when it asks to decode one. The decoded scene is an
//! `Arc` behind a `Weak` cache on the document (see `hayro::pdf3d`), so a viewer never owns the
//! only copy and `trim_caches(true)` lets it go.

pub use reader_3d;

use std::sync::Arc;

/// The 3D stream's declared format (`/Subtype`), checked against the payload's magic when it is
/// decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model3DFormat {
    /// ECMA-363 U3D (`/Subtype /U3D`).
    U3d,
    /// ISO 14739-1 PRC (`/Subtype /PRC`, PDF 2.0).
    Prc,
    /// Missing or unrecognised: shown by its poster, never decoded.
    Unknown,
}

impl Model3DFormat {
    /// The name for reports: `"U3D"`, `"PRC"` or `"unknown"`.
    pub fn name(self) -> &'static str {
        match self {
            Self::U3d => "U3D",
            Self::Prc => "PRC",
            Self::Unknown => "unknown",
        }
    }
}

/// The 3D units dictionary's effective display units (`/3DU`, Table 325/§13.6.7.2):
/// `displayed = (m / n) * model`.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelUnits {
    /// The label shown (`/TU`, `/UU` or `/DU`), else `"Model Units"`.
    pub label: String,
    /// Multiplier numerator.
    pub m: f64,
    /// Multiplier denominator, never zero.
    pub n: f64,
}

impl ModelUnits {
    /// Displayed value per model unit.
    pub fn scale(&self) -> f64 {
        self.m / self.n
    }
}

/// When a 3D annotation activates (`/3DA /A`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivationWhen {
    /// `/PO`: when its page opens.
    PageOpen,
    /// `/PV`: when its page becomes visible.
    PageVisible,
    /// `/XA` (the default): only when a person or script asks.
    Explicit,
}

/// When it deactivates (`/3DA /D`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeactivationWhen {
    /// `/PC`: when its page closes.
    PageClose,
    /// `/PI` (the default): when its page becomes invisible.
    PageInvisible,
    /// `/XD`: only on an explicit request.
    Explicit,
}

/// The state an annotation enters or leaves (`/AIS` and `/DIS`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivationState {
    /// The artwork is not instantiated.
    Uninstantiated,
    /// Instantiated, without scripts.
    Instantiated,
    /// Live (the default for `/AIS`).
    Live,
}

/// The `/3DA` activation dictionary, with Table 299/310 defaults applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Activation3D {
    /// `/A`, default `/XA`.
    pub activate: ActivationWhen,
    /// `/D`, default `/PI`.
    pub deactivate: DeactivationWhen,
    /// `/AIS`, default `/L`.
    pub on_activate: ActivationState,
    /// `/DIS`, default `/U`.
    pub on_deactivate: ActivationState,
    /// `/TB`, default true: show the toolbar.
    pub toolbar: bool,
    /// `/NP`, default false: show the model-tree panel.
    pub navigation_panel: bool,
    /// `/Transparent` (PDF 2.0), default false.
    pub transparent: bool,
}

impl Default for Activation3D {
    fn default() -> Self {
        Self {
            activate: ActivationWhen::Explicit,
            deactivate: DeactivationWhen::PageInvisible,
            on_activate: ActivationState::Live,
            on_deactivate: ActivationState::Uninstantiated,
            toolbar: true,
            navigation_panel: false,
            transparent: false,
        }
    }
}

/// What one page's `/Subtype /3D` annotation says about its model. Cheap: dictionaries only,
/// no stream decoded, no camera built.
#[derive(Clone, Debug, PartialEq)]
pub struct Model3DInfo {
    /// 0-based page index.
    pub page: usize,
    /// Place in the page's `/Annots`.
    pub annot_index: usize,
    /// The annotation's object id (`"186 0"`), when it is an indirect object.
    pub obj_id: Option<String>,
    /// `/Rect` in page space, y down.
    pub rect: [f32; 4],
    /// `/3DB`: the 3D view box in target coordinates, centred on the annotation's rectangle
    /// (default `[-w/2 -h/2 w/2 h/2]`), never outside `/Rect`.
    pub view_box: [f64; 4],
    /// The stream's declared format.
    pub format: Model3DFormat,
    /// The `/3DD` stream's object id, when it is an indirect object.
    pub stream_id: Option<String>,
    /// The stream's encoded (still filtered) byte length.
    pub stream_bytes: usize,
    /// `/3DA`.
    pub activation: Activation3D,
    /// `/3DI`, default true: the author intended interactive use (orbit UI), not a security
    /// boundary; a non-interactive viewer still shows the model.
    pub interactive: bool,
    /// `/3DU`: measurement display units, when the annotation defines usable ones.
    pub units: Option<ModelUnits>,
    /// `/AP /N` is a usable appearance stream: the poster is drawn exactly as it is.
    pub has_poster: bool,
    /// `/VA` in file order, positions preserved. An entry that does not resolve is a view with
    /// the artwork's own camera, so `/DV 3` still means the fourth entry.
    pub views: Vec<reader_3d::ViewSpec>,
    /// The resolved `/3DV`, then the stream's `/DV`, then `/VA[0]`.
    pub default_view: Option<usize>,
    /// The resolved view when `/3DV` or `/DV` is an inline view dictionary (not in `/VA`).
    pub default_view_spec: Option<reader_3d::ViewSpec>,
}

impl Model3DInfo {
    /// Whether the annotation has views to navigate (for a UI's controls).
    pub fn has_views(&self) -> bool {
        !self.views.is_empty() || self.default_view_spec.is_some()
    }
}

/// A viewer for `info`'s scene, opening on the annotation's resolved default view. The direct
/// view dictionary, when there is one, is applied as the action's own view so `Next`/`Previous`
/// keep the ISO behaviour (a direct view's next is the default).
pub fn viewer_for(scene: Arc<reader_3d::Scene>, info: &Model3DInfo) -> reader_3d::Viewer3D {
    let mut viewer = reader_3d::Viewer3D::new(scene, info.views.clone(), info.default_view);
    if let Some(spec) = &info.default_view_spec {
        viewer.goto_3d_view(&reader_3d::GoTo3DViewTarget::Direct(Box::new(spec.clone())));
    }
    viewer
}

/// The decoder's error as this crate's.
pub(crate) fn error(e: reader_3d::Error) -> crate::Error {
    use crate::ErrorKind;
    match e {
        reader_3d::Error::Invalid(message) => crate::Error::new(ErrorKind::InvalidPdf, message),
        reader_3d::Error::Unsupported(message) => crate::Error::new(ErrorKind::Unsupported, message),
        reader_3d::Error::Limit(message) => crate::Error::new(ErrorKind::Limit, message),
        reader_3d::Error::Cancelled => crate::Error::cancelled(),
    }
}
