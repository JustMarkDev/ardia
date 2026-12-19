//! Media annotations and their streams, read lazily per page.
//!
//! Listing rereads only dictionaries (and, for a RichMedia asset, the first 64 bytes needed to
//! recognise its container). Opening a stream chooses the cheapest of the three tiers in
//! `crate::media::stream`: a zero-copy window into the PDF's own bytes, a bounded in-memory
//! decode, or a private spill file when `/P /TF` allows it.

use super::strings::{decode_text_string, decode_text_lines};
use crate::error::{Error, ErrorKind, Result};
use crate::media::rendition::{self, Capabilities};
use crate::media::{
    DocRights, MediaAction, MediaKind, MediaMeta, MediaOrigin, MediaPlayParams, MediaRepeat, MediaSource, MediaStream, MediaTarget, MediaWindow, ObjId,
    PageMedia, TempFile, IN_MEMORY_CAP, MAX_MEDIA_BYTES, MAX_MEDIA_PER_PAGE,
};
use crate::sound::{decode_sound, wav_bytes};
use hayro_interpret::hayro_syntax::Pdf;
use hayro_interpret::hayro_syntax::object::{Array, Dict, MaybeRef, Name, Object, ObjRef, Stream, String as PdfString};
use hayro_interpret::util::TransformExt;
use std::collections::HashMap;
use std::sync::Arc;

const MAX_ANNOTS: usize = 20_000;

/// The page whose object is `r`, for a cross-annotation `/AN`/`/TA` target's `/P`. A scan,
/// not a map: actions with a target from another page are rare, and a 17,150-page manual
/// must not pay for a map on every page.
pub(crate) fn page_index_of(pdf: &Pdf, r: ObjRef) -> Option<usize> {
    pdf.pages().iter().position(|p| p.raw().obj_id().map(ObjRef::from) == Some(r))
}

fn obj_id(d: &Dict<'_>) -> Option<ObjId> {
    d.obj_id().map(|id| ObjId::new(id.obj_number, id.gen_number.max(0) as u16))
}

/// A page's media annotations, in `/Annots` order. Dictionaries only; no clip is decoded.
pub(crate) fn read(pdf: &Arc<Pdf>, page: usize) -> Vec<PageMedia> {
    let Some(p) = pdf.pages().get(page) else { return Vec::new() };
    let Some(list) = p.raw().get::<Array<'_>>(b"Annots") else { return Vec::new() };
    let tr = p.initial_transform(true).to_kurbo();
    let user_unit = p.raw().get::<f32>(b"UserUnit").filter(|u| u.is_finite() && (1.0..=75_000.0).contains(u)).unwrap_or(1.0);
    let rotation = p.rotation();
    let mut places: HashMap<ObjId, usize> = HashMap::new();
    for (i, item) in list.raw_iter().take(MAX_ANNOTS).enumerate() {
        if let MaybeRef::Ref(r) = item {
            places.insert(ObjId::new(r.obj_number, r.gen_number.max(0) as u16), i);
        }
    }
    let caps = Capabilities::default();
    let mut out = Vec::new();
    for (index, item) in list.raw_iter().take(MAX_ANNOTS).enumerate() {
        if out.len() >= MAX_MEDIA_PER_PAGE {
            break;
        }
        let d = match item {
            MaybeRef::Ref(r) => pdf.xref().get::<Dict<'_>>(r.into()),
            MaybeRef::NotRef(Object::Dict(d)) => Some(d),
            _ => None,
        };
        let Some(d) = d else { continue };
        let Some(subtype) = d.get::<Name<'_>>(b"Subtype").map(|n| n.as_str().to_string()) else { continue };
        if !crate::media::is_media_subtype(&subtype) {
            continue;
        }
        // An annotation written inline in /Annots has no object number of its own; it is still
        // a media annotation to list and play, at the default id.
        let owner = obj_id(&d);
        let obj = owner.unwrap_or_default();
        let Some(rect) = media_rect(&tr, &d, user_unit, rotation) else { continue };
        let flags = d.get::<i64>(b"F").unwrap_or(0);
        // Annotation flags: 2 Hidden, 6 NoView, 4 NoZoom, 5 NoRotate.
        let hidden = flags & 2 != 0 || flags & 32 != 0;
        let no_zoom = flags & 8 != 0;
        let no_rotate = flags & 16 != 0;
        let poster = d.get::<Dict<'_>>(b"AP").is_some_and(|ap| ap.contains_key(b"N"));
        let title = d.get::<PdfString<'_>>(b"T").map(|s| decode_text_string(s.as_bytes())).filter(|s| !s.is_empty())
            .or_else(|| d.get::<PdfString<'_>>(b"Contents").map(|s| decode_text_lines(s.as_bytes())).filter(|s| !s.is_empty()));
        let mut activate = rendition::activation(pdf, &d, owner, &caps);
        if activate.is_none() && subtype == "Screen" && owner.is_some() {
            // A writer often leaves the Screen bare and puts the click on a Link laid over it:
            // take the rendition action that names this Screen in its /AN.
            activate = aimed_at(pdf, &list, &caps, obj);
        }
        if let Some(a) = &mut activate {
            resolve_target(a, &places, page);
        }
        let entry = match subtype.as_str() {
            "Screen" => screen(page, index, obj, rect, title, activate, poster),
            "RichMedia" => richmedia(pdf, page, index, obj, rect, d, title, activate, poster, &caps),
            "Movie" => movie(pdf, page, index, obj, rect, d, title, activate, poster),
            "Sound" => sound(page, index, obj, rect, d, title, activate, poster),
            // `/3D` annotations are never RichMedia and never played; listed for inspection only.
            _ => Some(PageMedia {
                page,
                index,
                obj,
                origin: MediaOrigin::RichMedia,
                kind: MediaKind::ThreeD,
                rect,
                title,
                source: MediaSource::Unsupported { reason: "a 3D annotation".into() },
                play: MediaPlayParams::default(),
                window: MediaWindow::Inline,
                temp_file: TempFile::Never,
                instance: None,
                activate: activate.map(Box::new),
                hidden,
                no_zoom,
                no_rotate,
                user_unit,
                poster,
                reason: Some("3D content isn't played".into()),
                wrapper: None,
                native: true,
            }),
        };
        if let Some(mut e) = entry {
            e.hidden = hidden;
            e.no_zoom = no_zoom;
            e.no_rotate = no_rotate;
            e.user_unit = user_unit;
            out.push(e);
        }
    }
    out
}

/// The first media action on this page whose `/AN` names the Screen `screen`: a Link, a Widget,
/// or another Screen carrying the click. Only called for a Screen with no action of its own.
fn aimed_at(pdf: &Pdf, list: &Array<'_>, caps: &Capabilities, screen: ObjId) -> Option<MediaAction> {
    for item in list.raw_iter().take(MAX_ANNOTS) {
        let d = match item {
            MaybeRef::Ref(r) => pdf.xref().get::<Dict<'_>>(r.into()),
            MaybeRef::NotRef(Object::Dict(d)) => Some(d),
            _ => None,
        };
        let Some(d) = d else { continue };
        let owner = obj_id(&d);
        if owner == Some(screen) {
            continue;
        }
        let Some(action) = rendition::activation(pdf, &d, owner, caps) else { continue };
        if let MediaAction::Rendition { target: MediaTarget::Annot { obj, .. }, .. } = &action && *obj == screen {
            return Some(action);
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn screen(
    page: usize,
    index: usize,
    obj: ObjId,
    rect: [f32; 4],
    title: Option<String>,
    activate: Option<MediaAction>,
    poster: bool,
) -> Option<PageMedia> {
    let (source, kind, play, window, temp_file, reason) = match &activate {
        Some(MediaAction::Rendition { op: Some(_), rendition: Some(r), .. }) => (r.source.clone(), r.kind, r.play, r.window.clone(), r.temp_file, None),
        Some(MediaAction::Rendition { op: None, .. }) => (MediaSource::Unsupported { reason: "a rendition run by a script".into() }, MediaKind::Unsupported, MediaPlayParams::default(), MediaWindow::Inline, TempFile::Never, Some("this clip plays from a script, which isn't run".into())),
        Some(MediaAction::Rendition { rendition: None, .. }) => (MediaSource::Unsupported { reason: "no viable rendition".into() }, MediaKind::Unsupported, MediaPlayParams::default(), MediaWindow::Inline, TempFile::Never, Some("no rendition is viable here".into())),
        _ => (MediaSource::Unsupported { reason: "no rendition action".into() }, MediaKind::Unsupported, MediaPlayParams::default(), MediaWindow::Inline, TempFile::Never, Some("this screen has no rendition action".into())),
    };
    Some(PageMedia {
        page,
        index,
        obj,
        origin: MediaOrigin::Screen,
        kind,
        rect,
        title,
        source,
        play,
        window,
        temp_file,
        instance: None,
        activate: activate.map(Box::new),
        hidden: false,
        no_zoom: false,
        no_rotate: false,
        user_unit: 1.0,
        poster,
        reason,
        wrapper: None,
        native: true,
    })
}

#[allow(clippy::too_many_arguments)]
fn richmedia(
    pdf: &Pdf,
    page: usize,
    index: usize,
    obj: ObjId,
    rect: [f32; 4],
    d: Dict<'_>,
    title: Option<String>,
    activate: Option<MediaAction>,
    poster: bool,
    caps: &Capabilities,
) -> Option<PageMedia> {
    let class = rendition::classify_richmedia(pdf, &d, caps);
    let (kind, source, reason, wrapper, native) = match &class {
        rendition::RichMediaClass::Video { source, wrapper, .. } | rendition::RichMediaClass::Audio { source, wrapper, .. } => {
            (class.kind(), source.clone(), None, wrapper.clone(), wrapper.is_none())
        }
        rendition::RichMediaClass::ThreeD => (MediaKind::ThreeD, MediaSource::Unsupported { reason: "3D content".into() }, Some("3D content isn't played".into()), None, true),
        rendition::RichMediaClass::Flash { .. } => (MediaKind::Unsupported, MediaSource::Unsupported { reason: "Flash content".into() }, Some("Flash content isn't supported".into()), None, false),
        rendition::RichMediaClass::Unsupported { reason } => (MediaKind::Unsupported, MediaSource::Unsupported { reason: reason.clone() }, Some(reason.clone()), None, true),
    };
    let mut play = MediaPlayParams::default();
    let window = richmedia_presentation(&d, &mut play).unwrap_or(MediaWindow::Inline);
    Some(PageMedia {
        page,
        index,
        obj,
        origin: MediaOrigin::RichMedia,
        kind,
        rect,
        title,
        source,
        play,
        window,
        temp_file: TempFile::Never,
        instance: rendition::selected_instance_id(pdf, &d),
        activate: activate.map(Box::new),
        hidden: false,
        no_zoom: false,
        no_rotate: false,
        user_unit: 1.0,
        poster,
        reason,
        wrapper,
        native,
    })
}

#[allow(clippy::too_many_arguments)]
fn movie(
    _pdf: &Pdf,
    page: usize,
    index: usize,
    obj: ObjId,
    rect: [f32; 4],
    d: Dict<'_>,
    title: Option<String>,
    activate: Option<MediaAction>,
    poster: bool,
) -> Option<PageMedia> {
    let mv = d.get::<Dict<'_>>(b"Movie")?;
    let (source, kind, reason) = match mv.get::<Object<'_>>(b"F") {
        Some(Object::Dict(fs)) => {
            let (source, kind) = filespec_source(&fs)?;
            (source, kind, None)
        }
        Some(Object::String(s)) => {
            let path = decode_text_string(s.as_bytes());
            let kind = crate::media::format_from_extension(&path).map(|f| f.kind).unwrap_or(MediaKind::Unsupported);
            (MediaSource::ExternalFile { path }, kind, Some("this movie isn't in the document".into()))
        }
        _ => (MediaSource::Unsupported { reason: "a movie with no file".into() }, MediaKind::Unsupported, Some("this movie has no file".into())),
    };
    // `/Aspect` absent means audio only (ISO 32000-1 Table 295), not a broken movie.
    let kind = if kind != MediaKind::Unsupported && mv.get::<Array<'_>>(b"Aspect").is_none() { MediaKind::Audio } else { kind };
    let poster = poster || mv.get::<Object<'_>>(b"Poster").is_some_and(|p| !matches!(p, Object::Boolean(false) | Object::Null(_)));
    let play = movie_activation(&mv);
    Some(PageMedia {
        page,
        index,
        obj,
        origin: MediaOrigin::Movie,
        kind,
        rect,
        title,
        source,
        play,
        window: MediaWindow::Inline,
        temp_file: TempFile::Never,
        instance: None,
        activate: activate.map(Box::new),
        hidden: false,
        no_zoom: false,
        no_rotate: false,
        user_unit: 1.0,
        poster,
        reason,
        wrapper: None,
        native: true,
    })
}

/// `/RichMediaSettings` (§13.7.3): a `/Windowed` presentation plays in a floating window, and a
/// `/Toolbar` asks the player for its controls.
fn richmedia_presentation(d: &Dict<'_>, play: &mut MediaPlayParams) -> Option<MediaWindow> {
    let presentation = d.get::<Dict<'_>>(b"RichMediaSettings")?.get::<Dict<'_>>(b"Activation")?.get::<Dict<'_>>(b"Presentation")?;
    if presentation.get::<Dict<'_>>(b"Toolbar").is_some() {
        play.show_controls = true;
    }
    if !presentation.get::<Name<'_>>(b"Style").is_some_and(|n| n.as_str() == "Windowed") {
        return None;
    }
    let window = presentation.get::<Dict<'_>>(b"Window");
    let size = |key: &[u8]| window.as_ref().and_then(|w| w.get::<f32>(key)).filter(|v| v.is_finite() && *v > 0.0);
    Some(MediaWindow::Floating { width: size(b"Width").unwrap_or(288.0), height: size(b"Height").unwrap_or(216.0), title: None })
}

/// A movie's `/A` Movie Activation dictionary (ISO 32000-1 Table 209): `/Volume`, `/ShowControls`,
/// `/Mode` (`Repeat` loops) and `/Rate` (frames per second, 1 normal).
fn movie_activation(mv: &Dict<'_>) -> MediaPlayParams {
    let mut play = MediaPlayParams::default();
    let Some(a) = mv.get::<Dict<'_>>(b"A") else { return play };
    if let Some(v) = a.get::<f64>(b"Volume").filter(|v| v.is_finite()) {
        play.volume = (v as f32).clamp(0.0, 1.0);
    }
    play.show_controls = a.get::<bool>(b"ShowControls").unwrap_or(false);
    if a.get::<Name<'_>>(b"Mode").is_some_and(|n| n.as_str() == "Repeat") {
        play.repeat = MediaRepeat::Forever;
    }
    if let Some(r) = a.get::<f64>(b"Rate").filter(|v| v.is_finite() && *v != 0.0) {
        play.rate = r as f32;
    }
    play
}

#[allow(clippy::too_many_arguments)]
fn sound(
    page: usize,
    index: usize,
    obj: ObjId,
    rect: [f32; 4],
    d: Dict<'_>,
    title: Option<String>,
    activate: Option<MediaAction>,
    poster: bool,
) -> Option<PageMedia> {
    let Some(sound_stream) = d.get::<Stream<'_>>(b"Sound") else {
        return Some(PageMedia {
            page,
            index,
            obj,
            origin: MediaOrigin::Sound,
            kind: MediaKind::Unsupported,
            rect,
            title,
            source: MediaSource::Unsupported { reason: "a sound annotation with no sound".into() },
            play: MediaPlayParams::default(),
            window: MediaWindow::Inline,
            temp_file: TempFile::Never,
            instance: None,
            activate: activate.map(Box::new),
            hidden: false,
            no_zoom: false,
            no_rotate: false,
            user_unit: 1.0,
            poster,
            reason: Some("this note has no sound".into()),
            wrapper: None,
            native: true,
        });
    };
    let sound = sound_stream.dict();
    let id = sound.obj_id().map(|i| ObjId::new(i.obj_number, i.gen_number.max(0) as u16));
    let params = rendition::sound_from_dict(sound, id.unwrap_or(obj)).map(|(_, p)| p);
    let (source, kind, reason) = match params {
        Some(params) => {
            let id = id.unwrap_or(obj);
            (MediaSource::LegacySound { obj: id, params }, MediaKind::Audio, None)
        }
        None => (MediaSource::Unsupported { reason: "an unsupported sound encoding".into() }, MediaKind::Unsupported, Some("this sound's format isn't supported".into())),
    };
    Some(PageMedia {
        page,
        index,
        obj,
        origin: MediaOrigin::Sound,
        kind,
        rect,
        title,
        source,
        play: MediaPlayParams::default(),
        window: MediaWindow::Inline,
        temp_file: TempFile::Never,
        instance: None,
        activate: activate.map(Box::new),
        hidden: false,
        no_zoom: false,
        no_rotate: false,
        user_unit: 1.0,
        poster,
        reason,
        wrapper: None,
        native: true,
    })
}

/// A FileSpec's clip: an embedded stream, a remote URL, or a local path (reported, never
/// opened). Only the first 64 bytes are decoded, to recognise the container.
fn filespec_source(fs: &Dict<'_>) -> Option<(MediaSource, MediaKind)> {
    let name = fs.get::<PdfString<'_>>(b"UF").map(|s| decode_text_string(s.as_bytes())).or_else(|| fs.get::<PdfString<'_>>(b"F").map(|s| decode_text_string(s.as_bytes())));
    let embedded = fs.get::<Dict<'_>>(b"EF").and_then(|ef| {
        [b"UF".as_slice(), b"F".as_slice(), b"Unix".as_slice(), b"DOS".as_slice(), b"Mac".as_slice()].iter().find_map(|k| ef.get::<Stream<'_>>(*k))
    });
    if let Some(s) = embedded {
        let id = s.obj_id();
        let obj = ObjId::new(id.obj_number, id.gen_number.max(0) as u16);
        let mime = s.dict().get::<Name<'_>>(b"Subtype").map(|n| String::from_utf8_lossy(n.as_ref()).replace("#2F", "/").replace("#2f", "/"));
        let size = s.dict().get::<Dict<'_>>(b"Params").and_then(|p| p.get::<i64>(b"Size")).filter(|v| *v >= 0).map(|v| v as u64).or_else(|| s.dict().get::<i64>(b"DL").filter(|v| *v >= 0).map(|v| v as u64));
        let head = hayro_interpret::hayro_syntax::with_max_decoded_len(crate::media::MAX_SNIFF_BYTES, || s.decoded_data().ok().map(|d| d[..d.len().min(crate::media::MAX_SNIFF_BYTES)].to_vec())).unwrap_or_default();
        let sniffed = crate::media::sniff(&head);
        let kind = match sniffed {
            crate::media::Sniff::Media(f) => f.kind,
            crate::media::Sniff::Denied(_) => MediaKind::Unsupported,
            // The bytes are what decides an embedded clip: `/CT` and the filename are the
            // writer's claims, never a way to make unrecognised bytes play.
            crate::media::Sniff::Unknown => MediaKind::Unsupported,
        };
        let format = match sniffed {
            crate::media::Sniff::Media(f) => Some(f),
            _ => None,
        };
        return Some((MediaSource::Embedded { obj, filename: name.map(|n| crate::media::safe_file_name(Some(&n), format, "media")), mime, size }, kind));
    }
    if let Some(fs_name) = fs.get::<Name<'_>>(b"FS") {
        if fs_name.as_str() != "URL" {
            return Some((MediaSource::Unsupported { reason: "a file specification with an unrecognised /FS".into() }, MediaKind::Unsupported));
        }
        let uri = name?;
        let kind = crate::media::format_from_extension(&uri).map(|f| f.kind).unwrap_or(MediaKind::Unsupported);
        return Some((MediaSource::ExternalUrl { uri, mime: None }, kind));
    }
    match name {
        Some(path) => {
            let kind = crate::media::format_from_extension(&path).map(|f| f.kind).unwrap_or(MediaKind::Unsupported);
            Some((MediaSource::ExternalFile { path }, kind))
        }
        None => Some((MediaSource::Unsupported { reason: "a file specification with no file".into() }, MediaKind::Unsupported)),
    }
}

/// Fill in a target's place in this page's `/Annots`, when the action named the annotation
/// that has it (the cached map is lazy: only an action with a target builds it).
fn resolve_target(action: &mut MediaAction, places: &HashMap<ObjId, usize>, page: usize) {
    let target = match action {
        MediaAction::Rendition { target, .. } | MediaAction::RichMediaExecute { target, .. } | MediaAction::Movie { target, .. } => target,
        MediaAction::Sound { .. } => return,
    };
    if let MediaTarget::Annot { obj, page: Some(p), index } = target && *p == page {
        *index = places.get(obj).copied();
    }
}

/// Page-space rectangle: `/Rect` through the page's initial transform, `/UserUnit`, and, for a
/// NoRotate annotation, back upright about its displayed upper-left corner.
fn media_rect(tr: &kurbo::Affine, d: &Dict<'_>, user_unit: f32, rotation: hayro_interpret::hayro_syntax::page::Rotation) -> Option<[f32; 4]> {
    let r: Vec<f64> = d.get::<Array<'_>>(b"Rect")?.iter::<f64>().collect();
    if r.len() != 4 || r.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let (x0, x1) = (r[0].min(r[2]), r[0].max(r[2]));
    let (y0, y1) = (r[1].min(r[3]), r[1].max(r[3]));
    if (x1 - x0).abs() < 1e-9 || (y1 - y0).abs() < 1e-9 {
        return None;
    }
    let mut pts: Vec<kurbo::Point> = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].iter().map(|&(x, y)| *tr * kurbo::Point::new(x, y)).collect();
    let u = user_unit as f64;
    for p in &mut pts {
        *p = kurbo::Point::new(p.x * u, p.y * u);
    }
    let flags = d.get::<i64>(b"F").unwrap_or(0);
    if flags & 16 != 0 && !matches!(rotation, hayro_interpret::hayro_syntax::page::Rotation::None) {
        let pivot = pts.iter().copied().reduce(|a, b| if a.x + a.y <= b.x + b.y { a } else { b })?;
        let angle = match rotation {
            hayro_interpret::hayro_syntax::page::Rotation::Horizontal => 90.0,
            hayro_interpret::hayro_syntax::page::Rotation::Flipped => 180.0,
            hayro_interpret::hayro_syntax::page::Rotation::FlippedHorizontal => 270.0,
            hayro_interpret::hayro_syntax::page::Rotation::None => 0.0,
        };
        for p in &mut pts {
            *p = unrotate(*p, pivot, angle);
        }
    }
    let xs = pts.iter().map(|p| p.x as f32);
    let ys = pts.iter().map(|p| p.y as f32);
    let rect = [xs.clone().fold(f32::MAX, f32::min), ys.clone().fold(f32::MAX, f32::min), xs.fold(f32::MIN, f32::max), ys.fold(f32::MIN, f32::max)];
    if rect.iter().any(|v| !v.is_finite()) {
        return None;
    }
    Some(rect)
}

/// Rotate `p` by `-angle` degrees about `pivot` (90/180/270 exactly).
fn unrotate(p: kurbo::Point, pivot: kurbo::Point, angle: f64) -> kurbo::Point {
    let (dx, dy) = (p.x - pivot.x, p.y - pivot.y);
    let (x, y) = match angle as i64 {
        90 => (dy, -dx),
        180 => (-dx, -dy),
        270 => (-dy, dx),
        _ => (dx, dy),
    };
    kurbo::Point::new(pivot.x + x, pivot.y + y)
}

/// Open one embedded or legacy sound source as a random-access stream, choosing a tier.
pub(crate) fn open_stream(pdf: &Arc<Pdf>, source: &MediaSource, rights: DocRights, temp_file: TempFile) -> Result<MediaStream> {
    match source {
        MediaSource::Embedded { obj, filename, mime, .. } => {
            let stream = stream_of(pdf, *obj)?;
            let name = filename.clone();
            let declared = mime.clone();
            if stream.filters().is_empty() && !pdf.is_encrypted() {
                let raw = stream.raw_data();
                if let std::borrow::Cow::Borrowed(b) = &raw {
                    let data = pdf.data().as_ref();
                    let base = data.as_ptr() as usize;
                    let start = b.as_ptr() as usize;
                    if start >= base && start.checked_add(b.len()).is_some_and(|end| end <= base + data.len()) {
                        let offset = start - base;
                        if b.is_empty() {
                            return Err(Error::new(ErrorKind::Unsupported, "the media stream is empty"));
                        }
                        let head = &b[..b.len().min(crate::media::MAX_SNIFF_BYTES)];
                        refuse_denied(head)?;
                        let meta = MediaMeta::from(head, declared.as_deref(), name.as_deref(), b.len() as u64);
                        return MediaStream::from_pdf(pdf.clone(), offset, b.len(), meta);
                    }
                }
            }
            // A spilling file is allowed only as far as `/P /TF` says; without it a stream over
            // the RAM cap fails rather than writing anything.
            // The browser has no third tier: over its RAM cap a stream is refused, never decoded
            // into a heap that has no file to fall back on.
            let spill_ok = !cfg!(target_arch = "wasm32") && temp_file.allows_temp_file(rights);
            let cap = if spill_ok { MAX_MEDIA_BYTES as usize } else { IN_MEMORY_CAP };
            let decoded = hayro_interpret::hayro_syntax::with_max_decoded_len(cap.saturating_add(1), || stream.decoded_data())
                .map_err(|e| Error::new(ErrorKind::Unsupported, format!("the media stream doesn't decode: {e:?}")))?;
            let bytes = decoded.as_ref();
            if bytes.is_empty() && pdf.is_encrypted() {
                return Err(Error::new(ErrorKind::Encrypted, "the media stream needs the document's password"));
            }
            if bytes.is_empty() {
                return Err(Error::new(ErrorKind::Unsupported, "the media stream is empty"));
            }
            let head = &bytes[..bytes.len().min(crate::media::MAX_SNIFF_BYTES)];
            refuse_denied(head)?;
            let meta = MediaMeta::from(head, declared.as_deref(), name.as_deref(), bytes.len() as u64);
            if bytes.len() > IN_MEMORY_CAP {
                if !spill_ok {
                    return Err(Error::new(ErrorKind::Unsupported, "the media stream is larger than memory and the document doesn't allow a temporary file"));
                }
                if bytes.len() as u64 > MAX_MEDIA_BYTES {
                    return Err(Error::new(ErrorKind::Unsupported, format!("the media stream is more than {MAX_MEDIA_BYTES} bytes")));
                }
                MediaStream::spill(bytes, meta)
            } else {
                Ok(MediaStream::from_vec(bytes.to_vec(), meta))
            }
        }
        MediaSource::LegacySound { obj, params } => {
            let stream = stream_of(pdf, *obj)?;
            let cap = (crate::sound::MAX_SOUND_BYTES + 1).min(crate::media::MAX_MEDIA_BYTES as usize);
            let raw = hayro_interpret::hayro_syntax::with_max_decoded_len(cap, || stream.decoded_data())
                .map_err(|e| Error::new(ErrorKind::Unsupported, format!("the sound doesn't decode: {e:?}")))?;
            if raw.len() >= cap {
                return Err(Error::new(ErrorKind::Unsupported, "the sound stream is too large"));
            }
            let decoded = decode_sound(*params, &raw)?;
            let wav = wav_bytes(&decoded)?;
            let meta = MediaMeta { mime: "audio/wav".into(), extension: "wav".into(), kind: MediaKind::Audio, size: wav.len() as u64 };
            Ok(MediaStream::from_vec(wav, meta))
        }
        MediaSource::ExternalUrl { .. } => Err(Error::new(ErrorKind::Unsupported, "a remote clip isn't fetched")),
        MediaSource::ExternalFile { .. } => Err(Error::new(ErrorKind::Unsupported, "a clip outside the document isn't opened")),
        MediaSource::Unsupported { reason } => Err(Error::new(ErrorKind::Unsupported, reason.clone())),
    }
}

/// Active or executable bytes are refused whatever `/CT` or the filename says.
fn refuse_denied(head: &[u8]) -> Result<()> {
    match crate::media::sniff(head) {
        crate::media::Sniff::Denied(why) => Err(Error::new(ErrorKind::Unsupported, format!("the clip is {why}, not media"))),
        _ => Ok(()),
    }
}

fn stream_of<'a>(pdf: &'a Pdf, obj: ObjId) -> Result<Stream<'a>> {
    pdf.xref()
        .get::<Stream<'a>>(hayro_interpret::hayro_syntax::object::ObjectIdentifier::new(obj.num, obj.generation as i32))
        .ok_or_else(|| Error::new(ErrorKind::InvalidPdf, format!("media stream {obj} is missing")))
}

/// Write a source's bytes to `w`, filters applied (legacy sound as WAV).
pub(crate) fn write(pdf: &Arc<Pdf>, source: &MediaSource, w: &mut dyn std::io::Write, rights: DocRights, temp_file: TempFile) -> Result<u64> {
    let stream = open_stream(pdf, source, rights, temp_file)?;
    stream.write_to(w)
}

/// Whether an action dictionary (or anything in its `/Next` chain) carries playable audio/video.
fn action_has_playable_media(pdf: &Pdf, action: &Dict<'_>, caps: &Capabilities) -> bool {
    let mut actions = Vec::new();
    let mut seen = std::collections::HashSet::new();
    rendition::walk_next(pdf, action, None, caps, 0, &mut seen, &mut actions);
    actions.iter().any(MediaAction::is_playable)
}

/// Whether an `/AA` (additional actions) dictionary carries any playable audio/video action.
fn aa_has_playable_media(pdf: &Pdf, aa: &Dict<'_>, caps: &Capabilities) -> bool {
    for key in aa.keys() {
        if let Some(act) = aa.get::<Dict<'_>>(key.as_ref())
            && action_has_playable_media(pdf, &act, caps)
        {
            return true;
        }
    }
    false
}

/// Whether the document contains any playable audio or video: Sound, Movie, Screen or RichMedia
/// annotations with a playable clip, or sound/rendition actions on links, annotations, pages or
/// the catalog (`/OpenAction`, `/AA`). Computed once at open and cached on `Document`.
pub(crate) fn has_playable_media(pdf: &Arc<Pdf>) -> bool {
    let caps = Capabilities::default();
    let xref = pdf.xref();
    if let Some(root) = xref.get::<Dict<'_>>(xref.root_id()) {
        if root.contains_key(b"OpenAction")
            && let Some(open) = root.get::<Dict<'_>>(b"OpenAction")
            && action_has_playable_media(pdf, &open, &caps)
        {
            return true;
        }
        if root.contains_key(b"AA")
            && let Some(aa) = root.get::<Dict<'_>>(b"AA")
            && aa_has_playable_media(pdf, &aa, &caps)
        {
            return true;
        }
    }
    for (page, p) in pdf.pages().iter().enumerate() {
        let raw = p.raw();
        if raw.contains_key(b"AA")
            && let Some(aa) = raw.get::<Dict<'_>>(b"AA")
            && aa_has_playable_media(pdf, &aa, &caps)
        {
            return true;
        }
        let Some(list) = raw.get::<Array<'_>>(b"Annots") else { continue };
        let mut checked_media_annots = false;
        for item in list.raw_iter().take(MAX_ANNOTS) {
            let d = match item {
                MaybeRef::Ref(r) => xref.get::<Dict<'_>>(r.into()),
                MaybeRef::NotRef(Object::Dict(d)) => Some(d),
                _ => None,
            };
            let Some(d) = d else { continue };
            let subtype = d.get::<Name<'_>>(b"Subtype");
            if matches!(subtype.as_ref().map(|n| n.as_str()), Some("Screen" | "RichMedia" | "Movie" | "Sound")) {
                if !checked_media_annots {
                    checked_media_annots = true;
                    if read(pdf, page).iter().any(PageMedia::playable) {
                        return true;
                    }
                }
                continue;
            }
            if d.contains_key(b"A")
                && let Some(a) = d.get::<Dict<'_>>(b"A")
                && action_has_playable_media(pdf, &a, &caps)
            {
                return true;
            }
            if d.contains_key(b"AA")
                && let Some(aa) = d.get::<Dict<'_>>(b"AA")
                && aa_has_playable_media(pdf, &aa, &caps)
            {
                return true;
            }
        }
    }
    false
}


