//! Reading 3D annotations: §13.6 dictionaries, lazy stream decode, the scene Weak cache,
//! and the posterless render fallback.
//!
//! Only a caller that saw `/Subtype /3D` reaches this module. `/OnInstantiate`, `/Resources`
//! and U3D metadata external data are never read, executed or fetched.

use super::strings::decode_text_string;
use super::HayroBackend;
use crate::error::{Error, ErrorKind, Result};
use crate::geom::Transform;
use crate::pdf3d::{
    Activation3D, ActivationState, ActivationWhen, DeactivationWhen, Model3DInfo, Model3DFormat,
};
use crate::render::{CancelToken, RenderRequest};
use hayro_interpret::hayro_syntax::object::{
    Array, Dict, MaybeRef, Name, Object, ObjectIdentifier, Rect, Stream, String as PdfString,
};
use hayro_interpret::hayro_syntax::Pdf;
use hayro_interpret::util::TransformExt;
use reader_3d::{
    CrossSection, LightingScheme, Limits, NodeOverride, OrthoBinding, Projection, RenderMode, Scene,
    Vec3, ViewSpec,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, Weak};

/// `/VA`, `/SA`, `/NA` and the `/3DD` reference chain are attacker-controlled; these bound the
/// dictionaries a listing reads. Not the scene: `Limits` bounds that at decode.
const MAX_VIEWS: usize = 4096;
const MAX_SECTIONS: usize = 32;
const MAX_NODES: usize = 65_536;
const MAX_ANNOTS: usize = 100_000;

fn resolve<'a>(pdf: &'a Pdf, m: MaybeRef<Object<'a>>) -> Option<Object<'a>> {
    match m {
        MaybeRef::Ref(r) => pdf.xref().get::<Object<'a>>(r.into()),
        MaybeRef::NotRef(o) => Some(o),
    }
}

fn name_of(d: &Dict<'_>, key: &[u8]) -> Option<String> {
    d.get::<Name<'_>>(key).map(|n| n.as_str().to_string())
}

fn text_of(d: &Dict<'_>, key: &[u8]) -> Option<String> {
    d.get::<PdfString<'_>>(key).map(|s| decode_text_string(s.as_bytes())).filter(|s| !s.is_empty())
}

fn obj_id(id: ObjectIdentifier) -> Option<String> {
    (id.obj_number != 0).then(|| format!("{} {}", id.obj_number, id.gen_number))
}

fn numbers(d: &Dict<'_>, key: &[u8], n: usize) -> Option<Vec<f64>> {
    let a = d.get::<Array<'_>>(key)?;
    let v: Vec<f64> = a.iter::<f64>().take(n).collect();
    (v.len() == n).then_some(v)
}

fn finite12(v: &[f64]) -> Option<[f64; 12]> {
    let a: [f64; 12] = v.try_into().ok()?;
    a.iter().all(|x| x.is_finite()).then_some(a)
}

/// The 3D stream `/3DD` names, following a `/3DRef` dictionary (bounded; a cycle is no stream).
fn stream_of<'a>(pdf: &'a Pdf, annot: &Dict<'a>) -> Option<Stream<'a>> {
    let mut obj = resolve(pdf, annot.get_raw::<Object<'a>>(b"3DD")?)?;
    for _ in 0..8 {
        match obj {
            Object::Stream(s) => return Some(s),
            Object::Dict(d) => obj = resolve(pdf, d.get_raw::<Object<'a>>(b"3DD")?)?,
            _ => return None,
        }
    }
    None
}

fn usable_appearance(s: &Stream<'_>) -> bool {
    s.dict().get::<Rect>(b"BBox").is_some_and(|b| b.width() > 0.0 && b.height() > 0.0)
}

/// The poster `/AP /N` resolves to a usable Form XObject: the key, and what the file draws when
/// the model is inactive.
fn poster_stream<'a>(pdf: &'a Pdf, annot: &Dict<'a>) -> Option<Stream<'a>> {
    let ap = annot.get::<Dict<'a>>(b"AP")?;
    match resolve(pdf, ap.get_raw::<Object<'a>>(b"N")?)? {
        Object::Stream(s) if usable_appearance(&s) => Some(s),
        Object::Dict(states) => {
            let selected = annot.get::<Name<'a>>(b"AS").map(|n| n.as_str().to_string());
            let mut entries: Vec<(String, Object<'a>)> = Vec::new();
            for (k, v) in states.entries() {
                if let Some(o) = resolve(pdf, v) {
                    entries.push((String::from_utf8_lossy(&k).into_owned(), o));
                }
            }
            let pick = selected
                .and_then(|s| entries.iter().find(|(k, _)| *k == s))
                .or_else(|| entries.iter().find(|(k, _)| k == "Off"))
                .or_else(|| entries.first());
            match &pick?.1 {
                Object::Stream(s) if usable_appearance(s) => Some(s.clone()),
                _ => None,
            }
        }
        _ => None,
    }
}

fn projection_of(p: &Dict<'_>) -> Option<Projection> {
    let subtype = name_of(p, b"Subtype")?;
    let projection = match subtype.as_str() {
        "P" => {
            let fov = p.get::<f64>(b"FOV").unwrap_or(90.0);
            let binding = match name_of(p, b"PS").as_deref() {
                Some("H") => OrthoBinding::Height,
                Some("Min") => OrthoBinding::Min,
                Some("Max") => OrthoBinding::Max,
                // A numeric /PS is a diameter in points; the view's binding is its nearest
                // representation until the box fit carries the diameter.
                _ => OrthoBinding::Width,
            };
            Projection::Perspective { fov_deg: fov, binding }
        }
        "O" => {
            let scale = p.get::<f64>(b"OS").unwrap_or(1.0);
            Projection::Orthographic { scale }
        }
        _ => return None,
    };
    Some(projection.sanitized())
}

fn clipping_of(p: &Dict<'_>) -> reader_3d::Clipping {
    if name_of(p, b"CS").as_deref() != Some("XNF") {
        return reader_3d::Clipping::Auto;
    }
    let near = p.get::<f64>(b"N").or_else(|| p.get::<f64>(b"Near"));
    let far = p.get::<f64>(b"F").or_else(|| p.get::<f64>(b"Far"));
    match near {
        Some(n) if n.is_finite() && n >= 0.0 => reader_3d::Clipping::Explicit {
            near: n,
            far: far.filter(|f| f.is_finite() && *f > n).unwrap_or(f64::INFINITY),
        },
        _ => reader_3d::Clipping::Auto,
    }
}

fn color3(d: &Dict<'_>, key: &[u8], default: [f32; 3]) -> [f32; 3] {
    let Some(a) = d.get::<Array<'_>>(key) else { return default };
    let c: Vec<f32> = a.iter::<f32>().take(3).collect();
    if c.len() == 3 {
        [c[0].clamp(0.0, 1.0), c[1].clamp(0.0, 1.0), c[2].clamp(0.0, 1.0)]
    } else {
        default
    }
}

/// The view's `/BG`, or `None` when it names none: white then means "no ground", which is not
/// the same as an explicit white.
fn background_of(v: &Dict<'_>) -> Option<[f32; 3]> {
    let bg = v.get::<Dict<'_>>(b"BG")?;
    if name_of(&bg, b"Subtype").as_deref().is_some_and(|s| s != "SC") {
        return None;
    }
    Some(color3(&bg, b"C", [1.0; 3]))
}

fn cross_sections_of(pdf: &Pdf, v: &Dict<'_>) -> Vec<CrossSection> {
    let Some(a) = v.get::<Array<'_>>(b"SA") else { return Vec::new() };
    let mut out = Vec::new();
    for m in a.raw_iter().take(MAX_SECTIONS) {
        let Some(Object::Dict(d)) = resolve(pdf, m) else {
            continue;
        };
        let center = {
            let c = numbers(&d, b"C", 3).unwrap_or_else(|| vec![0.0, 0.0, 0.0]);
            Vec3::new(c[0], c[1], c[2])
        };
        let Some(o) = d.get::<Array<'_>>(b"O") else { continue };
        let mut orientation = [None; 3];
        let mut nulls = 0;
        for (i, item) in o.raw_iter().take(3).enumerate() {
            match item {
                MaybeRef::NotRef(Object::Null(_)) => nulls += 1,
                MaybeRef::NotRef(Object::Number(n)) => orientation[i] = Some(n.as_f64()),
                _ => {}
            }
        }
        if nulls != 1 {
            continue;
        }
        let Some(mut section) = CrossSection::from_orientation(center, orientation) else {
            continue;
        };
        section.intersection_visible = d.get::<bool>(b"IV").unwrap_or(false);
        section.intersection_color = color3(&d, b"IC", [0.0, 1.0, 0.0]);
        out.push(section);
    }
    out
}

fn node_overrides_of(pdf: &Pdf, v: &Dict<'_>) -> Vec<NodeOverride> {
    let Some(a) = v.get::<Array<'_>>(b"NA") else { return Vec::new() };
    let mut out: Vec<NodeOverride> = Vec::new();
    for m in a.raw_iter().take(MAX_NODES) {
        let Some(Object::Dict(d)) = resolve(pdf, m) else {
            continue;
        };
        let Some(name) = text_of(&d, b"N") else { continue };
        let override_ = NodeOverride {
            name,
            visible: d.get::<bool>(b"V"),
            opacity: d.get::<f64>(b"O").map(|o| o.clamp(0.0, 1.0) as f32),
            matrix: numbers(&d, b"M", 12).and_then(|v| finite12(&v)),
        };
        // A duplicate /N: the last dictionary wins (Table 312).
        if let Some(existing) = out.iter_mut().find(|x| x.name == override_.name) {
            *existing = override_;
        } else {
            out.push(override_);
        }
    }
    out
}

/// One `/3DView` dictionary as reader-3d's viewer state. `index` names an unnamed view.
pub(crate) fn read_view(pdf: &Pdf, d: &Dict<'_>, index: usize) -> ViewSpec {
    let name = text_of(d, b"XN").unwrap_or_else(|| format!("View {}", index + 1));
    let mut view = ViewSpec::new(name);
    view.internal_name = text_of(d, b"IN");
    // /MS /M uses /C2W. Absent, /U3D or an unknown mode means the artwork's own camera; the
    // U3D view-node path cannot be resolved by a PDF dictionary alone.
    if name_of(d, b"MS").as_deref() == Some("M")
        && let Some(c2w) = numbers(d, b"C2W", 12).and_then(|v| finite12(&v))
    {
        view.c2w = Some(c2w);
    }
    view.co = d.get::<f64>(b"CO").filter(|c| c.is_finite() && *c >= 0.0);
    if let Some(p) = d.get::<Dict<'_>>(b"P") {
        view.projection = projection_of(&p);
        view.clipping = clipping_of(&p);
    }
    if let Some(bg) = background_of(d) {
        view.background = bg;
        view.has_background = true;
    }
    view.lighting = d.get::<Dict<'_>>(b"LS").and_then(|ls| name_of(&ls, b"Subtype")).and_then(|s| LightingScheme::from_name(&s));
    view.render_mode = d.get::<Dict<'_>>(b"RM").and_then(|rm| name_of(&rm, b"Subtype")).and_then(|s| RenderMode::from_name(&s));
    view.cross_sections = cross_sections_of(pdf, d);
    view.node_overrides = node_overrides_of(pdf, d);
    view.reset_nodes = d.get::<bool>(b"NR").unwrap_or(false);
    view
}

fn read_views(pdf: &Pdf, stream: &Dict<'_>) -> Vec<ViewSpec> {
    let Some(a) = stream.get::<Array<'_>>(b"VA") else { return Vec::new() };
    let mut out = Vec::new();
    for (i, m) in a.raw_iter().take(MAX_VIEWS).enumerate() {
        let view = match m {
            MaybeRef::Ref(r) => pdf.xref().get::<Dict<'_>>(r.into()).map(|d| read_view(pdf, &d, i)),
            MaybeRef::NotRef(Object::Dict(d)) => Some(read_view(pdf, &d, i)),
            _ => None,
        };
        // Positions are preserved: a broken entry still holds its place.
        out.push(view.unwrap_or_else(|| ViewSpec::new(format!("View {}", i + 1))));
    }
    out
}

enum Choice {
    Index(i64),
    Name(String),
    First,
    Last,
    Default,
    Direct(Box<ViewSpec>),
}

fn read_choice(pdf: &Pdf, d: &Dict<'_>, key: &[u8]) -> Option<Choice> {
    match d.get::<Object<'_>>(key)? {
        Object::Number(n) => {
            let v = n.as_f64();
            (v.is_finite() && v.fract() == 0.0 && v >= i64::MIN as f64 && v <= i64::MAX as f64).then_some(Choice::Index(v as i64))
        }
        Object::String(s) => Some(Choice::Name(decode_text_string(s.as_bytes()))),
        Object::Name(n) => Some(match n.as_str() {
            "F" => Choice::First,
            "L" => Choice::Last,
            "D" => Choice::Default,
            // The remaining names are GoTo3DView's; a view dictionary has no such choice.
            _ => return None,
        }),
        Object::Dict(d) => Some(Choice::Direct(Box::new(read_view(pdf, &d, 0)))),
        _ => None,
    }
}

/// Resolve a view selector. `stream_dv` is the stream's `/DV` (for `/D`); `allow_default` is
/// false while resolving `/DV` itself, where `/D` is not a valid value.
fn resolve_choice(
    choice: &Choice,
    stream_dv: Option<&Choice>,
    views: &[ViewSpec],
    allow_default: bool,
) -> Option<(Option<usize>, Option<ViewSpec>)> {
    match choice {
        Choice::Direct(v) => Some((None, Some((**v).clone()))),
        Choice::Index(i) => (*i >= 0 && (*i as usize) < views.len()).then_some((Some(*i as usize), None)),
        Choice::First => (!views.is_empty()).then_some((Some(0), None)),
        Choice::Last => views.len().checked_sub(1).map(|i| (Some(i), None)),
        Choice::Name(s) => {
            let found = views.iter().position(|v| v.internal_name.as_deref().unwrap_or(&v.name) == s).or_else(|| views.iter().position(|v| &v.name == s));
            found.map(|i| (Some(i), None))
        }
        Choice::Default => {
            if !allow_default {
                return (!views.is_empty()).then_some((Some(0), None));
            }
            match stream_dv {
                Some(dv) => resolve_choice(dv, None, views, false),
                None => (!views.is_empty()).then_some((Some(0), None)),
            }
        }
    }
}

/// Resolve `/3DV` (annotation first), then `/DV`, then `/VA[0]`.
fn default_view(pdf: &Pdf, annot: &Dict<'_>, stream: &Dict<'_>, views: &[ViewSpec]) -> (Option<usize>, Option<ViewSpec>) {
    let dv = read_choice(pdf, stream, b"DV");
    let annot_choice = read_choice(pdf, annot, b"3DV");
    let mut resolved = annot_choice.as_ref().and_then(|c| resolve_choice(c, dv.as_ref(), views, true));
    if resolved.is_none() && annot_choice.is_some() {
        resolved = dv.as_ref().and_then(|c| resolve_choice(c, None, views, false));
    }
    if resolved.is_none() {
        resolved = dv.as_ref().and_then(|c| resolve_choice(c, None, views, false));
    }
    if resolved.is_none() && !views.is_empty() {
        resolved = Some((Some(0), None));
    }
    resolved.unwrap_or((None, None))
}

/// `/3DU`: Table 325's three specifiers, applied in the standard's order. A specifier whose
/// label is missing is undefined and ignored (its numbers are not half-applied).
fn units_of(annot: &Dict<'_>) -> Option<crate::pdf3d::ModelUnits> {
    let d = annot.get::<Dict<'_>>(b"3DU")?;
    let mut m = 1.0;
    let mut n = 1.0;
    let mut label = "Model Units".to_string();
    let finite = |v: f64| v.is_finite();
    if let Some(tu) = text_of(&d, b"TU") {
        label = tu;
        if let Some(v) = d.get::<f64>(b"TSm").filter(|v| finite(*v)) {
            m = v;
        }
        if let Some(v) = d.get::<f64>(b"TSn").filter(|v| finite(*v)) {
            n = v;
        }
    }
    if let Some(uu) = text_of(&d, b"UU") {
        label = uu;
        if let Some(v) = d.get::<f64>(b"USm").filter(|v| finite(*v)) {
            m = v;
        }
        if let Some(v) = d.get::<f64>(b"USn").filter(|v| finite(*v)) {
            n = v;
        }
    }
    if let Some(du) = text_of(&d, b"DU") {
        label = du;
        if let Some(v) = d.get::<f64>(b"DSm").filter(|v| finite(*v)) {
            m *= v;
        }
        if let Some(v) = d.get::<f64>(b"DSn").filter(|v| finite(*v)) {
            n *= v;
        }
    }
    if !m.is_finite() || !n.is_finite() || n == 0.0 {
        return None;
    }
    Some(crate::pdf3d::ModelUnits { label, m, n })
}

fn activation_of(annot: &Dict<'_>) -> Activation3D {
    let Some(a) = annot.get::<Dict<'_>>(b"3DA") else { return Activation3D::default() };
    Activation3D {
        activate: match name_of(&a, b"A").as_deref() {
            Some("PO") => ActivationWhen::PageOpen,
            Some("PV") => ActivationWhen::PageVisible,
            _ => ActivationWhen::Explicit,
        },
        deactivate: match name_of(&a, b"D").as_deref() {
            Some("PC") => DeactivationWhen::PageClose,
            Some("XD") => DeactivationWhen::Explicit,
            _ => DeactivationWhen::PageInvisible,
        },
        on_activate: match name_of(&a, b"AIS").as_deref() {
            Some("I") => ActivationState::Instantiated,
            _ => ActivationState::Live,
        },
        on_deactivate: match name_of(&a, b"DIS").as_deref() {
            Some("I") => ActivationState::Instantiated,
            Some("L") => ActivationState::Live,
            _ => ActivationState::Uninstantiated,
        },
        toolbar: a.get::<bool>(b"TB").unwrap_or(true),
        navigation_panel: a.get::<bool>(b"NP").unwrap_or(false),
        transparent: a.get::<bool>(b"Transparent").unwrap_or(false),
    }
}

fn view_box(annot: &Dict<'_>, rect: &Rect) -> [f64; 4] {
    let w = (rect.x1 - rect.x0).abs();
    let h = (rect.y1 - rect.y0).abs();
    let default = [-w / 2.0, -h / 2.0, w / 2.0, h / 2.0];
    let Some(vb) = annot.get::<Rect>(b"3DB") else { return default };
    let mut out = [vb.x0.max(-w / 2.0), vb.y0.max(-h / 2.0), vb.x1.min(w / 2.0), vb.y1.min(h / 2.0)];
    if !out.iter().all(|v| v.is_finite()) || out[0] >= out[2] || out[1] >= out[3] {
        out = default;
    }
    out
}

fn page_rect(pdf: &Pdf, page: usize, r: Rect) -> [f32; 4] {
    let Some(p) = pdf.pages().get(page) else { return [0.0; 4] };
    let tr = p.initial_transform(true).to_kurbo();
    let pts = [kurbo::Point::new(r.x0, r.y0), kurbo::Point::new(r.x1, r.y0), kurbo::Point::new(r.x1, r.y1), kurbo::Point::new(r.x0, r.y1)].map(|p| tr * p);
    let xs = pts.map(|p| p.x as f32);
    let ys = pts.map(|p| p.y as f32);
    [
        xs.iter().copied().fold(f32::MAX, f32::min),
        ys.iter().copied().fold(f32::MAX, f32::min),
        xs.iter().copied().fold(f32::MIN, f32::max),
        ys.iter().copied().fold(f32::MIN, f32::max),
    ]
}

/// Read one annotation's 3D dictionaries. `None` when it is not a 3D annotation or has no usable
/// `/Rect` and `/3DD`.
fn read_model<'a>(pdf: &'a Pdf, page: usize, index: usize, annot: &Dict<'a>) -> Option<Model3DInfo> {
    if name_of(annot, b"Subtype").as_deref() != Some("3D") {
        return None;
    }
    let rect = annot.get::<Rect>(b"Rect")?;
    let stream = stream_of(pdf, annot)?;
    let dict = stream.dict();
    let format = match name_of(dict, b"Subtype").as_deref() {
        Some("U3D") => Model3DFormat::U3d,
        Some("PRC") => Model3DFormat::Prc,
        _ => Model3DFormat::Unknown,
    };
    let views = read_views(pdf, dict);
    let (default_view, default_view_spec) = default_view(pdf, annot, dict, &views);
    let id = annot.obj_id();
    Some(Model3DInfo {
        page,
        annot_index: index,
        obj_id: id.and_then(obj_id),
        rect: page_rect(pdf, page, rect),
        view_box: view_box(annot, &rect),
        format,
        stream_id: obj_id(stream.obj_id()),
        stream_bytes: stream.raw_data().len(),
        activation: activation_of(annot),
        interactive: annot.get::<bool>(b"3DI").unwrap_or(true),
        units: units_of(annot),
        has_poster: poster_stream(pdf, annot).is_some(),
        views,
        default_view,
        default_view_spec,
    })
}

/// Every 3D annotation on `page`, in `/Annots` order.
pub(crate) fn models(pdf: &Pdf, page: usize) -> Vec<Model3DInfo> {
    let Some(p) = pdf.pages().get(page) else { return Vec::new() };
    let Some(list) = p.raw().get::<Array<'_>>(b"Annots") else { return Vec::new() };
    let mut out = Vec::new();
    for (index, m) in list.raw_iter().take(MAX_ANNOTS).enumerate() {
        let Some(Object::Dict(d)) = resolve(pdf, m) else { continue };
        if let Some(info) = read_model(pdf, page, index, &d) {
            out.push(info);
        }
    }
    out
}

/// One annotation's metadata and stream, for the decode path.
fn model_and_stream<'a>(pdf: &'a Pdf, page: usize, index: usize) -> Option<(Model3DInfo, Stream<'a>)> {
    let p = pdf.pages().get(page)?;
    let list = p.raw().get::<Array<'_>>(b"Annots")?;
    let m = list.raw_iter().take(MAX_ANNOTS).nth(index)?;
    let Object::Dict(d) = resolve(pdf, m)? else { return None };
    let info = read_model(pdf, page, index, &d)?;
    let stream = stream_of(pdf, &d)?;
    Some((info, stream))
}

/// One page's posterless 3D annotations (no usable `/AP /N`): what the render fallback draws.
pub(crate) fn posterless(pdf: &Pdf, page: usize) -> Vec<Model3DInfo> {
    models(pdf, page).into_iter().filter(|m| !m.has_poster && m.format != Model3DFormat::Unknown).collect()
}

type SceneKey = (u64, usize, usize);
type SceneCache = HashMap<SceneKey, Weak<Scene>>;

fn scene_cache() -> &'static Mutex<SceneCache> {
    static CACHE: OnceLock<Mutex<SceneCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Let go of every decoded 3D scene (`trim_caches(true)`): a viewer's `Arc` keeps what it shows.
pub(crate) fn trim_scenes() {
    scene_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
}

/// A document's scenes, gone with it.
pub(crate) fn forget_scenes(doc: u64) {
    scene_cache().lock().unwrap_or_else(|e| e.into_inner()).retain(|k, _| k.0 != doc);
}

/// Decode one annotation once: a `Weak` on the document's cache, cleared by `trim_caches(true)`
/// and by the document dropping.
pub(crate) fn decode_scene(doc: u64, pdf: &Pdf, page: usize, index: usize, limits: &Limits, cancel: &CancelToken) -> Result<(Arc<Scene>, Model3DInfo)> {
    let (mut info, stream) = model_and_stream(pdf, page, index).ok_or_else(|| Error::new(ErrorKind::InvalidPdf, format!("page {page} annotation {index} is not a 3D annotation")))?;
    let key = (doc, page, index);
    if let Some(scene) = scene_cache().lock().unwrap_or_else(|e| e.into_inner()).get(&key).and_then(Weak::upgrade) {
        return Ok((scene, info));
    }
    let bytes = hayro_interpret::hayro_syntax::with_max_decoded_len(limits.max_input, || stream.decoded_data().map(|d| d.into_owned()))
        .map_err(|e| Error::new(ErrorKind::InvalidPdf, format!("3D stream doesn't decode: {e:?}")))?;
    // The declared subtype and the payload magic must agree: never hand PRC bytes to the U3D
    // parser because the dictionary named one.
    let magic = if bytes.starts_with(b"U3D\0") {
        Model3DFormat::U3d
    } else if bytes.starts_with(b"PRC") {
        Model3DFormat::Prc
    } else {
        return Err(Error::new(ErrorKind::Unsupported, "3D stream has neither U3D nor PRC magic"));
    };
    if info.format != Model3DFormat::Unknown && info.format != magic {
        return Err(Error::new(ErrorKind::InvalidPdf, format!("3D stream declares {} but carries {}", info.format.name(), magic.name())));
    }
    info.format = magic;
    let scene = reader_3d::decode(&bytes, limits, Some(&|| cancel.is_cancelled())).map_err(crate::pdf3d::error)?;
    let scene = Arc::new(scene);
    {
        let mut cache = scene_cache().lock().unwrap_or_else(|e| e.into_inner());
        cache.retain(|_, w| w.strong_count() > 0);
        cache.insert(key, Arc::downgrade(&scene));
    }
    Ok((scene, info))
}

// ---- Poster cache and the posterless fallback ----

struct Poster {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

type PosterKey = (u64, usize, usize, usize, u32, u32);
type PosterCache = HashMap<PosterKey, Arc<Poster>>;

/// 48 MiB of rendered posters: enough for several annotations at print resolution, bounded.
const POSTER_BUDGET: usize = 48 << 20;

fn poster_cache() -> &'static Mutex<PosterCache> {
    static CACHE: OnceLock<Mutex<PosterCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn trim_posters(all: bool) {
    if all {
        poster_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

pub(crate) fn forget_posters(doc: u64) {
    poster_cache().lock().unwrap_or_else(|e| e.into_inner()).retain(|k, _| k.0 != doc);
}

fn poster_of(doc: u64, pdf: &Pdf, info: &Model3DInfo, width: u32, height: u32, cancel: &CancelToken) -> Result<Arc<Poster>> {
    let view = info.default_view.unwrap_or(usize::MAX);
    let key = (doc, info.page, info.annot_index, view, width, height);
    if let Some(p) = poster_cache().lock().unwrap_or_else(|e| e.into_inner()).get(&key).cloned() {
        return Ok(p);
    }
    let (scene, _) = decode_scene(doc, pdf, info.page, info.annot_index, &Limits::DESKTOP, cancel)?;
    let mut viewer = crate::pdf3d::viewer_for(scene, info);
    // A `/3DA /Transparent` annotation lets the page show through; otherwise the artwork and
    // its background are one opaque group (ISO 32000-2 §13.6.4.3).
    viewer.set_background_alpha(if info.activation.transparent { 0.0 } else { 1.0 });
    let (rgba, _) = reader_3d::rasterize_rgba(&mut viewer, width, height, Some(&|| cancel.is_cancelled())).map_err(crate::pdf3d::error)?;
    let poster = Arc::new(Poster { width, height, rgba });
    let mut cache = poster_cache().lock().unwrap_or_else(|e| e.into_inner());
    let used: usize = cache.values().map(|p| p.rgba.len()).sum();
    if used + poster.rgba.len() > POSTER_BUDGET {
        cache.clear();
    }
    cache.insert(key, poster.clone());
    Ok(poster)
}

fn blend(dst: &mut [u8], src: [u8; 4]) {
    let sa = u32::from(src[3]);
    if sa == 0 {
        return;
    }
    if sa == 255 {
        dst[..3].copy_from_slice(&src[..3]);
        dst[3] = 255;
        return;
    }
    let da = u32::from(dst[3]);
    let out_a = sa + (da * (255 - sa) + 127) / 255;
    if out_a == 0 {
        dst.copy_from_slice(&[0; 4]);
        return;
    }
    for c in 0..3 {
        let s = u32::from(src[c]) * sa;
        let d = u32::from(dst[c]) * da * (255 - sa) / 255;
        dst[c] = ((s + d + out_a / 2) / out_a).min(255) as u8;
    }
    dst[3] = out_a as u8;
}

/// Draw the default view of every posterless 3D annotation the region covers. Called after the
/// page's own pixels exist, only when `req.annotations`; a page with no 3D annotation pays one
/// cached `/Annots` scan.
pub(crate) fn composite_posters(b: &HayroBackend, req: &RenderRequest, region: crate::PixelRect, data: &mut [u8], page_to_pixel: Transform, cancel: &CancelToken) -> Result<()> {
    if !req.annotations {
        return Ok(());
    }
    let models = b.posterless(req.page);
    if models.is_empty() {
        return Ok(());
    }
    let (w, h) = (region.w as i64, region.h as i64);
    let stride = region.w as usize * 4;
    for info in models.iter() {
        if req.hidden_annot == Some(info.annot_index) || cancel.is_cancelled() {
            continue;
        }
        // `/3DB` is in target coordinates: its origin is the centre of `/Rect`, y up.
        let cx = f64::from(info.rect[0] + info.rect[2]) / 2.0;
        let cy = f64::from(info.rect[1] + info.rect[3]) / 2.0;
        let box_ = [cx + info.view_box[0], cy - info.view_box[3], cx + info.view_box[2], cy - info.view_box[1]];
        let p0 = page_to_pixel.apply(crate::Point::new(box_[0] as f32, box_[1] as f32));
        let p1 = page_to_pixel.apply(crate::Point::new(box_[2] as f32, box_[3] as f32));
        let (fx0, fy0) = (f64::from(p0.x.min(p1.x).floor()), f64::from(p0.y.min(p1.y).floor()));
        let (fx1, fy1) = (f64::from(p0.x.max(p1.x).ceil()), f64::from(p0.y.max(p1.y).ceil()));
        if fx1 <= fx0 || fy1 <= fy0 {
            continue;
        }
        let full_w = (fx1 - fx0).clamp(1.0, 4096.0) as u32;
        let full_h = (fy1 - fy0).clamp(1.0, 4096.0) as u32;
        let x0 = (fx0 as i64).clamp(0, w);
        let y0 = (fy0 as i64).clamp(0, h);
        let x1 = (fx1 as i64).clamp(0, w);
        let y1 = (fy1 as i64).clamp(0, h);
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        let poster = match poster_of(b.id, &b.pdf, info, full_w, full_h, cancel) {
            Ok(p) => p,
            Err(_) => continue,
        };
        let sx = f64::from(poster.width) / (fx1 - fx0).max(1.0);
        let sy = f64::from(poster.height) / (fy1 - fy0).max(1.0);
        for py in y0..y1 {
            let v = (((py as f64 - fy0) + 0.5) * sy) as u32;
            let v = v.min(poster.height - 1) as usize;
            for px in x0..x1 {
                let u = (((px as f64 - fx0) + 0.5) * sx) as u32;
                let u = u.min(poster.width - 1) as usize;
                let at = (v * poster.width as usize + u) * 4;
                let src = [poster.rgba[at], poster.rgba[at + 1], poster.rgba[at + 2], poster.rgba[at + 3]];
                // `page_to_pixel` already translated by the region's origin: px/py are
                // local to this bitmap's rows.
                let dst_at = py as usize * stride + px as usize * 4;
                if dst_at + 4 <= data.len() {
                    blend(&mut data[dst_at..dst_at + 4], src);
                }
            }
        }
    }
    Ok(())
}
