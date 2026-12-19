//! Rendition and RichMedia viability (ISO 32000-2 §13.2.2–§13.2.7 and §13.7).
//!
//! A rendition tree is chosen without playing anything: a Media Rendition (`/S /MR`) is
//! viable when its own `/MH`/`/BE` entries and media criteria pass, its clip, play and screen
//! parameters are viable, and this platform can play its container; a Selector Rendition
//! (`/S /SR`) returns the first viable child in `/R` order. Nothing is cached and no stream is
//! decoded beyond the bytes needed to recognise a container.
//!
//! The same care covers the legacy `media9` wrapper: an allowlisted player SWF with a
//! `FlashVars` source naming exactly one embedded clip is unwrapped to that clip. A plain SWF
//! is reported, never run or inflated, and anything 3D is stopped at the gate.

use super::{
    MediaAction, MediaFit, MediaKind, MediaPlayParams, MediaRepeat, MediaRendition, MediaSource, MediaTarget, MediaWindow, ObjId, RichMediaArg,
    Sniff, TempFile, MAX_ASSETS, MAX_FLASHVARS_BYTES, MAX_SELECTOR_DEPTH, MAX_SELECTOR_NODES, MAX_SNIFF_BYTES, sniff, temp_file_from_name,
};
use crate::hayro::strings::decode_text_string;
use crate::sound::SoundParams;
use hayro_interpret::hayro_syntax::Pdf;
use hayro_interpret::hayro_syntax::object::{Array, Dict, MaybeRef, Name, Object, ObjRef, Stream, String as PdfString};
use std::collections::HashSet;

/// What this platform can play. The defaults are a desktop class machine: a 32-bit display,
/// audio and video, PDF 1.5 multimedia, and no declared language preferences.
#[derive(Clone, Debug, PartialEq)]
pub struct Capabilities {
    /// The PDF version whose multimedia this platform implements (`(1, 5)` here; all of §13.2
    /// dates from PDF 1.5, so declaring 1.7 would needlessly fail `[/1.5 /1.6]`).
    pub pdf_version: (u8, u8),
    /// BCP-47 tags this platform's user reads (`["en"]` matches `en` and `en-US`).
    pub languages: Vec<String>,
    pub audio_descriptions: bool,
    pub captions: bool,
    pub overdubs: bool,
    pub subtitles: bool,
    /// Available bandwidth in bits per second; `None` is a local file (unlimited).
    pub bandwidth: Option<u64>,
    /// Display colour depth in bits per pixel.
    pub display_depth: u32,
    /// Display size in physical pixels.
    pub display_size: (u32, u32),
    pub has_audio: bool,
    pub has_video: bool,
}

impl Default for Capabilities {
    fn default() -> Self {
        Self {
            pdf_version: (1, 5),
            languages: Vec::new(),
            audio_descriptions: false,
            captions: false,
            overdubs: false,
            subtitles: false,
            bandwidth: None,
            display_depth: 32,
            display_size: (1920, 1080),
            has_audio: true,
            has_video: true,
        }
    }
}

/// A rendition that may be played, with its folded clip range.
#[derive(Clone, Debug, PartialEq)]
pub struct ViableRendition {
    pub source: MediaSource,
    pub kind: MediaKind,
    pub play: MediaPlayParams,
    pub window: MediaWindow,
    pub temp_file: TempFile,
    /// The `media9` wrapper this was unwrapped from, when it was.
    pub wrapper: Option<String>,
}

/// How a RichMedia annotation's content classified.
#[derive(Clone, Debug, PartialEq)]
pub enum RichMediaClass {
    Video { source: MediaSource, wrapper: Option<String>, mime: Option<String> },
    Audio { source: MediaSource, wrapper: Option<String>, mime: Option<String> },
    /// A SWF that isn't an allowlisted wrapper around one embedded clip: reported, never run.
    Flash { asset: Option<ObjId>, title: Option<String> },
    /// The hard 3D gate: no player, no extraction, no poster suppression.
    ThreeD,
    Unsupported { reason: String },
}

impl RichMediaClass {
    pub fn kind(&self) -> MediaKind {
        match self {
            Self::Video { .. } => MediaKind::Video,
            Self::Audio { .. } => MediaKind::Audio,
            Self::Flash { .. } => MediaKind::Unsupported,
            Self::ThreeD => MediaKind::ThreeD,
            Self::Unsupported { .. } => MediaKind::Unsupported,
        }
    }
    pub fn source(&self) -> Option<&MediaSource> {
        match self {
            Self::Video { source, .. } | Self::Audio { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// A clip as the evaluator sees it, with its section's folded range.
#[derive(Clone, Debug)]
struct Clip {
    source: MediaSource,
    kind: MediaKind,
    temp_file: TempFile,
    start: Option<f64>,
    end: Option<f64>,
}

struct Ctx<'a> {
    pdf: &'a Pdf,
    caps: &'a Capabilities,
    nodes: usize,
    max_depth: usize,
}

fn dict_name(d: &Dict<'_>, key: &[u8]) -> Option<String> {
    d.get::<Name<'_>>(key).map(|n| n.as_str().to_string())
}

fn dict_text(d: &Dict<'_>, key: &[u8]) -> Option<String> {
    d.get::<PdfString<'_>>(key).map(|s| decode_text_string(s.as_bytes())).filter(|s| !s.is_empty())
}

fn finite(v: f64) -> Option<f64> {
    v.is_finite().then_some(v)
}

/// A number a writer made integral (`3.0`), or `None` for `2.5`.
fn integral(d: &Dict<'_>, key: &[u8]) -> Option<i64> {
    let v = d.get::<f64>(key)?;
    (v.is_finite() && v.fract() == 0.0 && v >= i64::MIN as f64 && v <= i64::MAX as f64).then_some(v as i64)
}

fn version_number(v: (u8, u8)) -> u32 {
    v.0 as u32 * 100 + v.1 as u32
}

/// `/MH`'s keys must all be ones this evaluator honours; an unknown key makes the object
/// non-viable (ISO 32000-2 §13.2.2 rule 2). `/BE`'s are not checked here.
fn mh_keys(d: &Dict<'_>, allowed: &[&[u8]]) -> bool {
    let Some(mh) = d.get::<Dict<'_>>(b"MH") else { return true };
    mh.keys().all(|k| allowed.iter().any(|a| *a == k.as_ref()))
}

/// A criterion's value: `true`/`false` when recognised, `None` when this reader doesn't
/// implement it (ignored in `/BE`, non-viable in `/MH`).
fn criterion(d: &Dict<'_>, key: &[u8], caps: &Capabilities) -> Option<bool> {
    match key {
        b"A" => d.get::<bool>(b"A").map(|v| v == caps.audio_descriptions),
        b"C" => d.get::<bool>(b"C").map(|v| v == caps.captions),
        b"O" => d.get::<bool>(b"O").map(|v| v == caps.overdubs),
        b"S" => d.get::<bool>(b"S").map(|v| v == caps.subtitles),
        b"R" => d.get::<f64>(b"R").filter(|v| *v >= 0.0 && v.is_finite()).map(|v| caps.bandwidth.is_none_or(|b| v <= b as f64)),
        b"D" => Some(screen_depth(d, caps)),
        b"Z" => Some(screen_size(d, caps)),
        b"P" => Some(versions(d, caps)),
        b"L" => Some(languages(d, caps)),
        // `/V` (software identifiers) is deliberately not implemented: it can only make fewer
        // renditions viable, and leaving it out is spec-exact (ignored in `/BE`, fails `/MH`).
        b"V" => None,
        _ => None,
    }
}

/// `/D`: `<< /V <bits> /M <monitor 0..=6> >>`.
fn screen_depth(d: &Dict<'_>, caps: &Capabilities) -> bool {
    let Some(v) = d.get::<Dict<'_>>(b"D") else { return false };
    if v.keys().any(|k| !matches!(k.as_ref(), b"V" | b"M")) {
        return false;
    }
    let Some(depth) = integral(&v, b"V").filter(|v| *v >= 0) else { return false };
    if v.get::<Object<'_>>(b"M").is_some() && !matches!(integral(&v, b"M"), Some(m) if (0..=6).contains(&m)) {
        return false;
    }
    depth <= caps.display_depth as i64
}

/// `/Z`: `<< /V [w h] /M <monitor 0..=6> >>` in physical pixels.
fn screen_size(d: &Dict<'_>, caps: &Capabilities) -> bool {
    let Some(v) = d.get::<Dict<'_>>(b"Z") else { return false };
    if v.keys().any(|k| !matches!(k.as_ref(), b"V" | b"M")) {
        return false;
    }
    let Some(size) = v.get::<Array<'_>>(b"V") else { return false };
    let n: Vec<i64> = size.iter::<f64>().filter(|f| f.is_finite()).map(|f| f as i64).collect();
    if n.len() != 2 || n.iter().any(|x| *x < 0) {
        return false;
    }
    if v.get::<Object<'_>>(b"M").is_some() {
        match integral(&v, b"M") {
            Some(m) if (0..=6).contains(&m) => {}
            _ => return false,
        }
    }
    n[0] as u32 <= caps.display_size.0 && n[1] as u32 <= caps.display_size.1
}

/// `/P`: one PDF version (exact) or two (an inclusive range).
fn versions(d: &Dict<'_>, caps: &Capabilities) -> bool {
    let Some(a) = d.get::<Array<'_>>(b"P") else { return false };
    let vs: Vec<(u8, u8)> = a.iter::<Object<'_>>().filter_map(|o| match o {
        Object::Name(n) => {
            let s = n.as_str().to_string();
            let (maj, min) = s.split_once('.')?;
            Some((maj.parse().ok()?, min.parse().ok()?))
        }
        Object::String(s) => {
            let s = decode_text_string(s.as_bytes());
            let (maj, min) = s.split_once('.')?;
            Some((maj.parse().ok()?, min.parse().ok()?))
        }
        _ => None,
    }).collect();
    let ours = version_number(caps.pdf_version);
    match vs.as_slice() {
        [v] => version_number(*v) == ours,
        [a, b] => version_number(*a) <= ours && ours <= version_number(*b),
        _ => false,
    }
}

/// `/L`: a language tag matches exactly, or its primary subtag does. No English fallback.
fn languages(d: &Dict<'_>, caps: &Capabilities) -> bool {
    let Some(a) = d.get::<Array<'_>>(b"L") else { return false };
    a.iter::<PdfString<'_>>().any(|want| {
        let want = decode_text_string(want.as_bytes()).to_ascii_lowercase();
        let primary = want.split('-').next().unwrap_or("");
        caps.languages.iter().any(|have| {
            let have = have.to_ascii_lowercase();
            have == want || have.split('-').next() == Some(primary)
        })
    })
}

/// The media criteria dictionary `/C`, in `/MH` and `/BE`. Every recognised criterion must
/// pass wherever it sits; `/MH` wins over `/BE` for the same key; unknown keys are ignored in
/// `/BE` and fail in `/MH`.
fn criteria(ctx: &Ctx<'_>, d: &Dict<'_>) -> bool {
    let mh = d.get::<Dict<'_>>(b"MH").and_then(|m| m.get::<Dict<'_>>(b"C"));
    let be = d.get::<Dict<'_>>(b"BE").and_then(|m| m.get::<Dict<'_>>(b"C"));
    if let Some(mh) = &mh {
        for k in mh.keys() {
            match criterion(mh, k.as_ref(), ctx.caps) {
                Some(true) => {}
                // An unknown criterion in `/MH` is a value this reader can't honour.
                Some(false) | None => return false,
            }
        }
    }
    if let Some(be) = &be {
        for k in be.keys() {
            if mh.as_ref().is_some_and(|m| m.contains_key(k.as_ref())) {
                continue;
            }
            if criterion(be, k.as_ref(), ctx.caps) == Some(false) {
                return false;
            }
        }
    }
    true
}

/// A layer of play parameters (`/MH` strictly, `/BE` leniently).
fn play_layer(d: &Dict<'_>, strict: bool, out: &mut MediaPlayParams) -> bool {
    for k in d.keys() {
        let key = k.as_ref();
        let known = matches!(key, b"V" | b"C" | b"F" | b"D" | b"A" | b"RC");
        if !known {
            if strict {
                return false;
            }
            continue;
        }
        match key {
            b"V" => match d.get::<f64>(b"V").filter(|v| v.is_finite()) {
                Some(v) if v >= 0.0 => out.volume = (v as f32 / 100.0).clamp(0.0, 1.0),
                _ if strict => return false,
                _ => {}
            },
            b"C" => match d.get::<bool>(b"C") {
                Some(v) => out.show_controls = v,
                None if strict => return false,
                None => {}
            },
            b"F" => match integral(d, b"F").and_then(MediaFit::from_int) {
                Some(v) => out.fit = v,
                None if strict => return false,
                None => {}
            },
            b"A" => match d.get::<bool>(b"A") {
                Some(v) => out.auto_play = v,
                None if strict => return false,
                None => {}
            },
            b"RC" => match d.get::<f64>(b"RC").filter(|v| v.is_finite() && *v >= 0.0) {
                Some(0.0) => out.repeat = MediaRepeat::Forever,
                Some(v) => out.repeat = MediaRepeat::Times(v as f32),
                None if strict => return false,
                None => {}
            },
            b"D" => match d.get::<Dict<'_>>(b"D") {
                Some(dur) => match dict_name(&dur, b"S").as_deref() {
                    Some("I") => out.duration_sec = None,
                    Some("F") => out.duration_sec = Some(f64::INFINITY),
                    Some("T") => {
                        let t = dur.get::<Dict<'_>>(b"T").and_then(|t| t.get::<f64>(b"V")).or_else(|| dur.get::<f64>(b"T"));
                        match t.filter(|v| v.is_finite() && *v >= 0.0) {
                            Some(v) => out.duration_sec = Some(v),
                            None if strict => return false,
                            None => {}
                        }
                    }
                    _ if strict => return false,
                    _ => {}
                },
                None if strict => return false,
                None => {}
            },
            _ => {}
        }
    }
    true
}

fn play(_ctx: &Ctx<'_>, d: &Dict<'_>) -> Option<MediaPlayParams> {
    if !mh_keys(d, &[b"V", b"C", b"F", b"D", b"A", b"RC"]) {
        return None;
    }
    let mut out = MediaPlayParams::default();
    if let Some(be) = d.get::<Dict<'_>>(b"BE") && !play_layer(&be, false, &mut out) {
        return None;
    }
    if let Some(mh) = d.get::<Dict<'_>>(b"MH") && !play_layer(&mh, true, &mut out) {
        return None;
    }
    // Stray top-level keys are a writer bug: honoured as best effort, never as must-honour.
    if !play_layer(d, false, &mut out) {
        return None;
    }
    Some(out)
}

/// A layer of screen parameters (`/SP`).
fn screen_layer(d: &Dict<'_>, strict: bool, out: &mut MediaWindow) -> bool {
    for k in d.keys() {
        let key = k.as_ref();
        let known = matches!(key, b"W" | b"B" | b"O" | b"F");
        if !known {
            if strict {
                return false;
            }
            continue;
        }
        match key {
            b"W" => match integral(d, b"W") {
                Some(0) => *out = MediaWindow::Floating { width: 288.0, height: 216.0, title: dict_text(d, b"TT") },
                Some(1) => *out = MediaWindow::Fullscreen,
                Some(2) => *out = MediaWindow::Hidden,
                Some(3) => *out = MediaWindow::Inline,
                Some(_) if strict => return false,
                Some(_) => {}
                None if strict => return false,
                None => {}
            },
            b"B" => {
                let Some(a) = d.get::<Array<'_>>(b"B") else {
                    if strict {
                        return false;
                    }
                    continue;
                };
                let n: Vec<f64> = a.iter::<f64>().collect();
                if strict && (!matches!(n.len(), 1 | 3 | 4) || n.iter().any(|v| !(0.0..=1.0).contains(v))) {
                    return false;
                }
            }
            b"O" => {
                if !matches!(d.get::<f64>(b"O"), Some(v) if (0.0..=1.0).contains(&v)) && strict {
                    return false;
                }
            }
            b"F" => match d.get::<Dict<'_>>(b"F") {
                None if strict => return false,
                _ => {}
            },
            _ => {}
        }
    }
    true
}

fn screen(_ctx: &Ctx<'_>, d: &Dict<'_>) -> Option<MediaWindow> {
    if !mh_keys(d, &[b"W", b"B", b"O", b"F"]) {
        return None;
    }
    let mut out = MediaWindow::Inline;
    if let Some(be) = d.get::<Dict<'_>>(b"BE") && !screen_layer(&be, false, &mut out) {
        return None;
    }
    if let Some(mh) = d.get::<Dict<'_>>(b"MH") && !screen_layer(&mh, true, &mut out) {
        return None;
    }
    if !screen_layer(d, false, &mut out) {
        return None;
    }
    Some(out)
}

/// A one- or two-component offset (`/B`/`/E` of a clip section).
#[allow(dead_code)]
enum Offset {
    Time(f64),
    Frame(i64),
    Marker(String),
}

fn offset(object: Object<'_>) -> Option<Offset> {
    match object {
        Object::Dict(d) => match dict_name(&d, b"S")?.as_str() {
            "T" => {
                let v = d.get::<Dict<'_>>(b"T").and_then(|t| t.get::<f64>(b"V")).or_else(|| d.get::<f64>(b"T"))?;
                finite(v).filter(|v| *v >= 0.0).map(Offset::Time)
            }
            "F" => {
                let f = integral(&d, b"F")?;
                (f >= 0).then_some(Offset::Frame(f))
            }
            "M" => dict_text(&d, b"M").filter(|s| !s.is_empty()).map(Offset::Marker),
            _ => None,
        },
        // A bare number is how some writers put a time offset: honoured as best effort only by
        // the caller (`strict` is decided there).
        Object::Number(n) => finite(n.as_f64()).filter(|v| *v >= 0.0).map(Offset::Time),
        _ => None,
    }
}

/// A FileSpec's clip as a source: an embedded stream, a remote URL, or a local path (reported,
/// never opened).
fn filespec_source(fs: &Dict<'_>, ct: Option<&str>) -> Option<(MediaSource, MediaKind)> {
    let (name, mime, size, obj, head) = filespec_parts_ctx(fs);
    let declared = ct.or(mime.as_deref());
    let kind = |fmt: Option<super::MediaFormat>| fmt.map(|f| f.kind);
    if let Some(obj) = obj {
        let sniffed = sniff(&head);
        let kind = match sniffed {
            Sniff::Media(f) => f.kind,
            Sniff::Denied(_) => MediaKind::Unsupported,
            Sniff::Unknown => MediaKind::Unsupported,
        };
        return Some((MediaSource::Embedded { obj, filename: name.map(|n| crate::media::safe_file_name(Some(&n), match sniffed { Sniff::Media(f) => Some(f), _ => None }, "media")), mime: declared.map(str::to_string), size }, kind));
    }
    if fs.get::<Name<'_>>(b"FS").is_some_and(|n| n.as_str() == "URL") {
        let uri = name?;
        let kind = kind(declared.and_then(super::format_from_mime)).unwrap_or(MediaKind::Unsupported);
        return Some((MediaSource::ExternalUrl { uri, mime: declared.map(str::to_string) }, kind));
    }
    match name {
        Some(path) => {
            let kind = kind(declared.and_then(super::format_from_mime)).or_else(|| kind(super::format_from_extension(&path))).unwrap_or(MediaKind::Unsupported);
            Some((MediaSource::ExternalFile { path }, kind))
        }
        None => Some((MediaSource::Unsupported { reason: "a file specification with no file".into() }, MediaKind::Unsupported)),
    }
}

/// `filespec_parts` without needing the document's bytes (the stream's own object is enough).
type FilespecParts = (Option<String>, Option<String>, Option<u64>, Option<ObjId>, Vec<u8>);

fn filespec_parts_ctx(fs: &Dict<'_>) -> FilespecParts {
    let name = dict_text(fs, b"UF").or_else(|| dict_text(fs, b"F"));
    let mut mime = None;
    let mut size = None;
    let mut obj = None;
    let mut head = Vec::new();
    if let Some(ef) = fs.get::<Dict<'_>>(b"EF") {
        let stream = [b"UF".as_slice(), b"F".as_slice(), b"Unix".as_slice(), b"DOS".as_slice(), b"Mac".as_slice()].iter().find_map(|k| ef.get::<Stream<'_>>(*k));
        if let Some(s) = stream {
            let id = s.obj_id();
            obj = Some(ObjId::new(id.obj_number, id.gen_number.max(0) as u16));
            mime = s.dict().get::<Name<'_>>(b"Subtype").map(|n| String::from_utf8_lossy(n.as_ref()).replace("#2F", "/").replace("#2f", "/"));
            size = s.dict().get::<Dict<'_>>(b"Params").and_then(|p| p.get::<i64>(b"Size")).filter(|v| *v >= 0).map(|v| v as u64).or_else(|| s.dict().get::<i64>(b"DL").filter(|v| *v >= 0).map(|v| v as u64)).or_else(|| s.dict().get::<i64>(b"Length").filter(|v| *v >= 0).map(|v| v as u64));
            head = hayro_interpret::hayro_syntax::with_max_decoded_len(MAX_SNIFF_BYTES, || s.decoded_data().ok().map(|d| d[..d.len().min(MAX_SNIFF_BYTES)].to_vec())).unwrap_or_default();
        }
    }
    (name, mime, size, obj, head)
}

/// The media clip data dictionary (`/S /MCD`, ISO 32000-1 Table 274 / ISO 32000-2 Table 285).
fn eval_mcd(ctx: &Ctx<'_>, d: &Dict<'_>) -> Option<Clip> {
    if !mh_keys(d, &[b"BU"]) {
        return None;
    }
    let ct = match d.get::<Object<'_>>(b"CT") {
        None => None,
        Some(Object::String(s)) => Some(decode_text_string(s.as_bytes())),
        Some(Object::Name(n)) => Some(String::from_utf8_lossy(n.as_ref()).replace("#2F", "/").replace("#2f", "/")),
        Some(_) => return None,
    };
    if ct.as_ref().is_some_and(|ct| !ct.is_ascii() || ct.bytes().any(|b| b < 0x20 || b == 0x7F) || ct.len() > 255) {
        return None;
    }
    let temp_file = match d.get::<Dict<'_>>(b"P") {
        None => TempFile::Never,
        Some(p) => {
            if p.keys().any(|k| k.as_ref() != b"TF") {
                return None;
            }
            match p.get::<Object<'_>>(b"TF") {
                None => TempFile::Never,
                Some(Object::Name(n)) => temp_file_from_name(n.as_ref()),
                // Some writers (movie15) put the name in a string; the spec's value is a name.
                Some(Object::String(s)) => temp_file_from_name(s.as_bytes()),
                Some(_) => return None,
            }
        }
    };
    let (source, kind) = match d.get::<Object<'_>>(b"D")? {
        Object::Stream(s) => {
            let sub = s.dict().get::<Name<'_>>(b"Subtype").map(|n| n.as_str().to_string());
            let reason = match sub.as_deref() {
                Some("Form") => "a form XObject clip, drawn rather than played",
                Some("Image") => "an image clip, drawn rather than played",
                _ => "a stream that is not a form or an image",
            };
            (MediaSource::Unsupported { reason: reason.into() }, MediaKind::Unsupported)
        }
        Object::Dict(fs) => {
            let (source, kind) = filespec_source_ctx(&fs, ct.as_deref())?;
            // A base URL can't be honoured and must not be handed to a decoder: a must-honour
            // one makes the clip non-viable; a best-effort one is ignored.
            if let Some(mh) = d.get::<Dict<'_>>(b"MH")
                && mh.get::<PdfString<'_>>(b"BU").is_some_and(|s| !s.as_bytes().is_empty())
                && matches!(source, MediaSource::ExternalUrl { .. })
            {
                return None;
            }
            (source, kind)
        }
        _ => return None,
    };
    if !ctx.caps.has_video && kind == MediaKind::Video {
        return None;
    }
    if !ctx.caps.has_audio && kind == MediaKind::Audio {
        return None;
    }
    Some(Clip { source, kind, temp_file, start: Some(0.0), end: None })
}

/// `filespec_source` over a dict already resolved.
fn filespec_source_ctx(fs: &Dict<'_>, ct: Option<&str>) -> Option<(MediaSource, MediaKind)> {
    filespec_source(fs, ct)
}

fn remove_cycle(active: &mut HashSet<ObjId>, id: Option<ObjId>) {
    if let Some(id) = id {
        active.remove(&id);
    }
}

/// A media clip section (`/S /MCS`, ISO 32000-1 Table 277 / ISO 32000-2 Table 288). Ranges
/// fold innermost first: `/B` is added to the inner start, `/E` to the inner start too and
/// clamped to the inner end (the spec's wording, not the intuitive one).
fn eval_mcs(ctx: &mut Ctx<'_>, d: &Dict<'_>, depth: usize, active: &mut HashSet<ObjId>, begin_required: bool, end_required: bool) -> Option<Clip> {
    if depth > MAX_SELECTOR_DEPTH || ctx.nodes > MAX_SELECTOR_NODES {
        return None;
    }
    ctx.nodes += 1;
    ctx.max_depth = ctx.max_depth.max(depth);
    if !mh_keys(d, &[b"B", b"E"]) {
        return None;
    }
    let mh = d.get::<Dict<'_>>(b"MH");
    let begin_required = begin_required || mh.as_ref().is_some_and(|m| m.contains_key(b"B"));
    let end_required = end_required || mh.as_ref().is_some_and(|m| m.contains_key(b"E"));
    // `/MH` values are strict: an invalid one must not fall through to `/BE`.
    let mh_b = mh.as_ref().and_then(|m| m.get::<Object<'_>>(b"B"));
    let mh_e = mh.as_ref().and_then(|m| m.get::<Object<'_>>(b"E"));
    let (b_required, e_required) = (mh_b.is_some(), mh_e.is_some());
    let b_obj = match mh_b {
        Some(o) => Some(offset(o)),
        None => d.get::<Dict<'_>>(b"BE").and_then(|be| be.get::<Object<'_>>(b"B")).map(offset),
    };
    let e_obj = match mh_e {
        Some(o) => Some(offset(o)),
        None => d.get::<Dict<'_>>(b"BE").and_then(|be| be.get::<Object<'_>>(b"E")).map(offset),
    };
    // Frame and marker offsets need a demuxer's frame rate or marker table: a must-honour one
    // can't be honoured here (non-viable); a best-effort one is ignored.
    let b = match (offset_or_never(b_obj, begin_required)?, b_required) {
        (Some(Offset::Frame(_) | Offset::Marker(_)), true) => return None,
        (v, _) => v,
    };
    let e = match (offset_or_never(e_obj, end_required)?, e_required) {
        (Some(Offset::Frame(_) | Offset::Marker(_)), true) => return None,
        (v, _) => v,
    };

    // The inner clip must be a dictionary (another clip data or section); a stream is non-viable.
    let (id, inner) = match d.get_raw::<Object<'_>>(b"D") {
        Some(MaybeRef::Ref(r)) => {
            let id = ObjId::new(r.obj_number, r.gen_number.max(0) as u16);
            match ctx.pdf.xref().get::<Object<'_>>(r.into())? {
                Object::Dict(dict) => (Some(id), dict),
                _ => return None,
            }
        }
        Some(MaybeRef::NotRef(Object::Dict(inner))) => (None, inner),
        _ => return None,
    };
    if let Some(id) = id && !active.insert(id) {
        return None;
    }
    let got = eval_clip(ctx, &inner, depth + 1, active, begin_required, end_required);
    remove_cycle(active, id);
    let mut clip = got?;
    // Fold this section's bounds into the inner range.
    let base = clip.start.unwrap_or(0.0);
    if let Some(off) = b {
        match off {
            Offset::Time(t) => clip.start = Some(base + t),
            // Frame and marker offsets need the media's frame rate or marker table, which only
            // a demuxer knows: a must-honour one is non-viable, a best-effort one is ignored.
            Offset::Frame(_) | Offset::Marker(_) => {}
        }
    }
    if let Some(off) = e {
        match off {
            Offset::Time(t) => {
                let end = base + t;
                clip.end = Some(match clip.end {
                    Some(inner_end) => end.min(inner_end),
                    None => end,
                });
            }
            Offset::Frame(_) | Offset::Marker(_) => {}
        }
    }
    if let (Some(s), Some(e)) = (clip.start, clip.end)
        && s >= e
    {
        // An empty range is legal: it plays for no time.
        clip.end = Some(s);
    }
    Some(clip)
}

/// `None` when the offset failed and was required, `Some(None)` when absent or ignored.
fn offset_or_never(o: Option<Option<Offset>>, required: bool) -> Option<Option<Offset>> {
    match o {
        Some(Some(v)) => Some(Some(v)),
        Some(None) if required => None,
        _ if required => None,
        _ => Some(None),
    }
}

fn eval_clip(ctx: &mut Ctx<'_>, d: &Dict<'_>, depth: usize, active: &mut HashSet<ObjId>, begin_required: bool, end_required: bool) -> Option<Clip> {
    let s = dict_name(d, b"S")?;
    match s.as_str() {
        "MCD" => eval_mcd(ctx, d),
        "MCS" => eval_mcs(ctx, d, depth, active, begin_required, end_required),
        _ => None,
    }
}

/// A Media Rendition (`/S /MR`).
fn eval_mr(ctx: &mut Ctx<'_>, d: &Dict<'_>, depth: usize, active: &mut HashSet<ObjId>) -> Option<ViableRendition> {
    if depth > MAX_SELECTOR_DEPTH || ctx.nodes > MAX_SELECTOR_NODES {
        return None;
    }
    ctx.nodes += 1;
    ctx.max_depth = ctx.max_depth.max(depth);
    if !mh_keys(d, &[b"C", b"P", b"SP"]) || !criteria(ctx, d) {
        return None;
    }
    let clip_dict = d.get::<Dict<'_>>(b"C")?;
    let clip = eval_clip(ctx, &clip_dict, depth + 1, active, false, false)?;
    // A local player can only play an embedded clip; remote and form clips aren't selected.
    if !clip.source.is_playable() || matches!(clip.kind, MediaKind::Unsupported | MediaKind::ThreeD) {
        return None;
    }
    let play = match d.get::<Dict<'_>>(b"P") {
        Some(p) => play(ctx, &p)?,
        None => MediaPlayParams::default(),
    };
    let window = match d.get::<Dict<'_>>(b"SP") {
        Some(sp) => screen(ctx, &sp)?,
        None => MediaWindow::Inline,
    };
    let mut play = play;
    play.start_sec = clip.start;
    play.end_sec = clip.end;
    Some(ViableRendition { source: clip.source, kind: clip.kind, play, window, temp_file: clip.temp_file, wrapper: None })
}

/// A Selector Rendition (`/S /SR`): depth-first, first viable child, cycle-guarded.
fn eval_sr(ctx: &mut Ctx<'_>, d: &Dict<'_>, depth: usize, active: &mut HashSet<ObjId>) -> Option<ViableRendition> {
    if depth > MAX_SELECTOR_DEPTH || ctx.nodes > MAX_SELECTOR_NODES {
        return None;
    }
    ctx.nodes += 1;
    ctx.max_depth = ctx.max_depth.max(depth);
    if !mh_keys(d, &[b"R"]) || !criteria(ctx, d) {
        return None;
    }
    let list = d.get::<Array<'_>>(b"R")?;
    for item in list.raw_iter() {
        let (id, child) = match item {
            MaybeRef::Ref(r) => (Some(ObjId::new(r.obj_number, r.gen_number.max(0) as u16)), ctx.pdf.xref().get::<Dict<'_>>(r.into())?),
            MaybeRef::NotRef(Object::Dict(child)) => (None, child),
            _ => continue,
        };
        if let Some(id) = id && !active.insert(id) {
            continue;
        }
        let got = eval_rendition(ctx, &child, depth + 1, active);
        remove_cycle(active, id);
        if let Some(v) = got {
            return Some(v);
        }
    }
    None
}

/// Choose the rendition a rendition dictionary names.
pub(crate) fn evaluate(pdf: &Pdf, d: &Dict<'_>, caps: &Capabilities) -> Option<ViableRendition> {
    let mut ctx = Ctx { pdf, caps, nodes: 0, max_depth: 0 };
    let mut active = HashSet::new();
    eval_rendition(&mut ctx, d, 0, &mut active)
}

/// The answer a rendition tree gives for one platform, with what reading it cost: the chosen
/// leaf or none, the nodes visited and the deepest nesting reached. Public so a headless surface
/// (the CLI, `tear`) can ask what this platform would play without opening a stream. Nothing is
/// cached: the same bytes under another [`Capabilities`] are evaluated afresh.
pub fn select(pdf: &Pdf, obj: ObjId, caps: &Capabilities) -> Option<Selection> {
    let r = hayro_interpret::hayro_syntax::object::ObjectIdentifier::new(obj.num, obj.generation as i32);
    let d = pdf.xref().get::<Dict<'_>>(r)?;
    let mut ctx = Ctx { pdf, caps, nodes: 0, max_depth: 0 };
    let mut active = HashSet::new();
    let rendition = eval_rendition(&mut ctx, &d, 0, &mut active);
    Some(Selection { rendition, visited: ctx.nodes, max_depth: ctx.max_depth })
}

/// A rendition tree read once: the leaf this platform would play, and the walk's bounds.
#[derive(Clone, Debug, PartialEq)]
pub struct Selection {
    pub rendition: Option<ViableRendition>,
    pub visited: usize,
    pub max_depth: usize,
}

fn eval_rendition(ctx: &mut Ctx<'_>, d: &Dict<'_>, depth: usize, active: &mut HashSet<ObjId>) -> Option<ViableRendition> {
    match dict_name(d, b"S")?.as_str() {
        "MR" => eval_mr(ctx, d, depth, active),
        "SR" => eval_sr(ctx, d, depth, active),
        _ => None,
    }
}

// ---- RichMedia (§13.7) ----

/// The wrapper SWFs legacy `media9` documents use, lowercased basenames. Never a generic
/// player name.
const WRAPPERS: [&str; 8] = [
    "vplayer.swf",
    "vplayer9.swf",
    "aplayer.swf",
    "aplayer9.swf",
    "videoplayer.swf",
    "audioplayer.swf",
    "strobemediaplayback.swf",
    "strobe media playback.swf",
];

fn basename(name: &str) -> String {
    name.rsplit(['/', '\\']).next().unwrap_or(name).to_ascii_lowercase()
}

fn annot_asset<'a>(pdf: &'a Pdf, inst: &Dict<'a>) -> Option<(Option<ObjId>, Dict<'a>)> {
    match inst.get_raw::<Object<'_>>(b"Asset")? {
        MaybeRef::Ref(r) => {
            let id = ObjId::new(r.obj_number, r.gen_number.max(0) as u16);
            pdf.xref().get::<Dict<'_>>(r.into()).map(|d| (Some(id), d))
        }
        MaybeRef::NotRef(o) => asset_dict_lifetime(o).map(|d| (None, d)),
    }
}

struct AssetInfo {
    key: Vec<u8>,
    filename: Option<String>,
    head: Vec<u8>,
    source: MediaSource,
    kind: MediaKind,
    swf: bool,
    three_d: bool,
}

fn asset_info(key: &[u8], value: Object<'_>) -> Option<AssetInfo> {
    let d = asset_dict_lifetime(value)?;
    let (name, mime, size, obj, head) = filespec_parts_ctx(&d);
    let sniffed = sniff(&head);
    let swf = matches!(sniffed, Sniff::Denied("Flash (SWF)"));
    let filename = name.clone();
    let three_d = crate::media::is_3d_type(mime.as_deref(), filename.as_deref());
    let source = match obj {
        Some(obj) => MediaSource::Embedded { obj, filename: filename.clone(), mime: mime.clone(), size },
        None => match &filename {
            Some(path) => MediaSource::ExternalFile { path: path.clone() },
            None => MediaSource::Unsupported { reason: "an asset with no file".into() },
        },
    };
    let kind = match sniffed {
        Sniff::Media(f) => f.kind,
        _ if three_d => MediaKind::ThreeD,
        _ => MediaKind::Unsupported,
    };
    Some(AssetInfo { key: key.to_vec(), filename, head, source, kind, swf, three_d })
}

/// A direct dict only: an asset's value through a reference is resolved by the caller.
fn asset_dict_lifetime<'a>(value: Object<'a>) -> Option<Dict<'a>> {
    match value {
        Object::Dict(d) => Some(d),
        Object::Stream(s) => Some(s.dict().clone()),
        _ => None,
    }
}

fn collect_assets<'a>(pdf: &'a Pdf, tree: &Dict<'a>, out: &mut Vec<AssetInfo>, depth: usize) {
    if depth > 32 || out.len() >= MAX_ASSETS {
        return;
    }
    if let Some(names) = tree.get::<Array<'_>>(b"Names") {
        let mut it = names.flex_iter();
        while out.len() < MAX_ASSETS {
            let (Some(key), Some(value)) = (it.next::<PdfString<'_>>(), it.next::<Object<'_>>()) else {
                break;
            };
            let value = match value {
                Object::Dict(d) => Some(Object::Dict(d)),
                Object::Stream(s) => Some(Object::Stream(s)),
                _ => None,
            };
            if let Some(value) = value && let Some(info) = asset_info(key.as_bytes(), value) {
                out.push(info);
            }
        }
    }
    if let Some(kids) = tree.get::<Array<'_>>(b"Kids") {
        for kid in kids.raw_iter() {
            match kid {
                MaybeRef::Ref(r) => {
                    if let Some(d) = pdf.xref().get::<Dict<'a>>(r.into()) {
                        collect_assets(pdf, &d, out, depth + 1);
                    }
                }
                MaybeRef::NotRef(Object::Dict(d)) => collect_assets(pdf, &d, out, depth + 1),
                _ => {}
            }
        }
    }
}

/// Percent-decode a FlashVars value, `+` as space; malformed escapes stay literal.
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < b.len() && b[i + 1].is_ascii_hexdigit() && b[i + 2].is_ascii_hexdigit() => {
                let v = u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap_or(b'%');
                out.push(v);
                i += 3;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn vars(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for pair in text.split('&') {
        let pair = pair.strip_prefix("amp;").unwrap_or(pair);
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let k = k.trim().to_ascii_lowercase();
        if k.is_empty() {
            continue;
        }
        let v = percent_decode(v.trim()).trim_matches(['"', '\'']).trim().to_string();
        out.push((k, v));
    }
    out
}

/// The media source a wrapper's FlashVars names, and whether it was ambiguous.
fn flash_source(vars: &[(String, String)], strobe: bool) -> std::result::Result<Option<String>, ()> {
    let primary = if strobe { ["src"] } else { ["source"] };
    let aliases = [primary[0], "file", "url", "movie", "asset", "video", "audio", "media"];
    let mut found: Vec<String> = Vec::new();
    for (k, v) in vars {
        if v.is_empty() {
            continue;
        }
        if aliases.contains(&k.as_str()) {
            found.push(v.clone());
        }
    }
    // `source` and `src` both present with different values is ambiguous.
    let distinct: Vec<&String> = found.iter().fold(Vec::new(), |mut acc, v| {
        if !acc.contains(&v) {
            acc.push(v);
        }
        acc
    });
    match distinct.as_slice() {
        [] => Ok(None),
        [one] => Ok(Some((*one).clone())),
        _ => Err(()),
    }
}

fn normalize_asset_key(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '.' && chars.peek() == Some(&'/') {
            chars.next();
            continue;
        }
        if c == '/' && chars.peek() == Some(&'/') {
            continue;
        }
        out.push(c);
    }
    out
}

fn source_is_refused(value: &str) -> bool {
    let v = value.trim();
    v.contains("..")
        || v.starts_with("//")
        || v.starts_with("data:")
        || v.starts_with("mailto:")
        || v.starts_with("javascript:")
        || v.starts_with("rtmp:")
        || v.starts_with("rtsp:")
        || v.to_ascii_lowercase().starts_with("http://")
        || v.to_ascii_lowercase().starts_with("https://")
        || v.chars().any(|c| c.is_control())
}

/// The one embedded clip a wrapper's source names, from this annotation's own `/Assets`.
fn resolve_wrapped<'a>(assets: &'a [AssetInfo], source: &str) -> Option<&'a AssetInfo> {
    let want = normalize_asset_key(source);
    let exact: Vec<&AssetInfo> = assets.iter().filter(|a| normalize_asset_key(&String::from_utf8_lossy(&a.key)) == want).collect();
    if exact.len() == 1 {
        return exact.into_iter().next().filter(|a| !a.swf && !a.three_d);
    }
    let by_name: Vec<&AssetInfo> = assets.iter().filter(|a| a.filename.as_deref().is_some_and(|n| normalize_asset_key(n) == want)).collect();
    if by_name.len() == 1 {
        return by_name.into_iter().next().filter(|a| !a.swf && !a.three_d);
    }
    let ci: Vec<&AssetInfo> = assets.iter().filter(|a| a.filename.as_deref().is_some_and(|n| normalize_asset_key(n).eq_ignore_ascii_case(&want))).collect();
    if ci.len() == 1 {
        return ci.into_iter().next().filter(|a| !a.swf && !a.three_d);
    }
    let base = basename(&want);
    let bn: Vec<&AssetInfo> = assets.iter().filter(|a| a.filename.as_deref().is_some_and(|n| basename(n) == base)).collect();
    if bn.len() == 1 {
        return bn.into_iter().next().filter(|a| !a.swf && !a.three_d);
    }
    None
}

fn flash_vars(_pdf: &Pdf, inst: &Dict<'_>) -> Option<String> {
    let params = inst.get::<Dict<'_>>(b"Params")?;
    match params.get::<Object<'_>>(b"FlashVars")? {
        Object::String(s) => Some(decode_text_string(s.as_bytes())),
        Object::Stream(s) => {
            let data = hayro_interpret::hayro_syntax::with_max_decoded_len(MAX_FLASHVARS_BYTES + 1, || s.decoded_data().ok().map(|d| d.to_vec()))?;
            if data.len() > MAX_FLASHVARS_BYTES {
                return None;
            }
            Some(decode_text_string(&data))
        }
        _ => None,
    }
}

fn params_binding_material(inst: &Dict<'_>) -> bool {
    let Some(params) = inst.get::<Dict<'_>>(b"Params") else { return false };
    if params.get::<Name<'_>>(b"Binding").is_some_and(|n| n.as_str() == "Material") {
        return true;
    }
    params.get::<PdfString<'_>>(b"BindingMaterialName").is_some_and(|s| !s.as_bytes().is_empty())
        || params.get::<Name<'_>>(b"BindingMaterialName").is_some_and(|n| !n.as_ref().is_empty())
}

/// The instance a configuration plays: one of its own subtype that has an asset, else the
/// first one with an asset.
fn selected_instance<'a>(config: &Dict<'a>) -> Option<Dict<'a>> {
    let instances: Vec<Dict<'a>> = config.get::<Array<'_>>(b"Instances").map(|a| a.iter::<Dict<'_>>().collect()).unwrap_or_default();
    let subtype = dict_name(config, b"Subtype");
    instances
        .iter()
        .find(|i| subtype.is_some() && dict_name(i, b"Subtype") == subtype && i.contains_key(b"Asset"))
        .or_else(|| instances.iter().find(|i| i.contains_key(b"Asset")))
        .cloned()
}

/// The object number of the instance `classify_richmedia` plays, for the annotation's `/TI` and
/// an action's `/TA`. `None` when the instance is written inline (it has no number).
pub(crate) fn selected_instance_id(pdf: &Pdf, annot: &Dict<'_>) -> Option<ObjId> {
    let content = annot.get::<Dict<'_>>(b"RichMediaContent")?;
    let config = config_selected(pdf, annot, &content)?;
    selected_instance(&config)?.obj_id().map(|id| ObjId::new(id.obj_number, id.gen_number.max(0) as u16))
}

fn config_selected<'a>(pdf: &'a Pdf, annot: &Dict<'a>, content: &Dict<'a>) -> Option<Dict<'a>> {
    let configs = content.get::<Array<'_>>(b"Configurations")?;
    let mut list: Vec<Dict<'_>> = configs.iter::<Dict<'_>>().collect();
    if list.is_empty() {
        return None;
    }
    if let Some(wanted) = annot.get::<Dict<'_>>(b"RichMediaSettings").and_then(|s| s.get::<Dict<'_>>(b"Activation")).and_then(|a| a.get_raw::<Dict<'_>>(b"Configuration"))
    {
        if let MaybeRef::Ref(r) = wanted
            && let Some(d) = pdf.xref().get::<Dict<'_>>(r.into())
            && configs.raw_iter().any(|c| matches!(c, MaybeRef::Ref(x) if x == r))
        {
            return Some(d);
        }
        if let MaybeRef::NotRef(d) = wanted {
            return Some(d);
        }
    }
    if list.len() > 1 {
        list.truncate(1);
    }
    list.into_iter().next()
}

/// Classify a `/RichMedia` annotation (ISO 32000-2 §13.7.2), applying the hard 3D gate and the
/// strict `media9` unwrap. Never executes or inflates anything.
pub(crate) fn classify_richmedia(pdf: &Pdf, annot: &Dict<'_>, _caps: &Capabilities) -> RichMediaClass {
    let title = dict_text(annot, b"T").or_else(|| dict_text(annot, b"Contents"));
    if annot.contains_key(b"3DU") || annot.contains_key(b"GEO") {
        return RichMediaClass::ThreeD;
    }
    let Some(content) = annot.get::<Dict<'_>>(b"RichMediaContent") else {
        return RichMediaClass::Unsupported { reason: "no /RichMediaContent".into() };
    };
    let Some(config) = config_selected(pdf, annot, &content) else {
        return RichMediaClass::Unsupported { reason: "no configurations".into() };
    };
    if config.get::<Name<'_>>(b"Subtype").is_some_and(|n| n.as_str() == "3D") {
        return RichMediaClass::ThreeD;
    }
    let Some(inst) = selected_instance(&config) else {
        return RichMediaClass::Unsupported { reason: "no usable instance".into() };
    };
    if inst.get::<Name<'_>>(b"Subtype").is_some_and(|n| n.as_str() == "3D") || params_binding_material(&inst) {
        return RichMediaClass::ThreeD;
    }
    let Some((asset_id, asset)) = annot_asset(pdf, &inst) else {
        return RichMediaClass::Unsupported { reason: "the instance has no asset".into() };
    };
    let (name, mime, size, obj, head) = filespec_parts_ctx(&asset);
    if crate::media::is_3d_type(mime.as_deref(), name.as_deref()) {
        return RichMediaClass::ThreeD;
    }
    let sniffed = sniff(&head);
    let swf = matches!(sniffed, Sniff::Denied("Flash (SWF)"));
    let source = |obj: Option<ObjId>, name: &Option<String>, mime: &Option<String>, size: Option<u64>, head: &[u8]| {
        let f = match sniff(head) {
            Sniff::Media(f) => Some(f),
            _ => None,
        };
        match obj {
            Some(obj) => MediaSource::Embedded { obj, filename: name.as_ref().map(|n| crate::media::safe_file_name(Some(n), f, "media")), mime: mime.clone(), size },
            None => match name {
                Some(path) => MediaSource::ExternalFile { path: path.clone() },
                None => MediaSource::Unsupported { reason: "an asset with no embedded file".into() },
            },
        }
    };
    if !swf {
        let (kind, mime) = match sniffed {
            Sniff::Media(f) => (f.kind, Some(f.mime.to_string())),
            _ => (MediaKind::Unsupported, mime.clone()),
        };
        return match kind {
            MediaKind::Video => RichMediaClass::Video { source: source(obj, &name, &mime, size, &head), wrapper: None, mime },
            MediaKind::Audio => RichMediaClass::Audio { source: source(obj, &name, &mime, size, &head), wrapper: None, mime },
            MediaKind::ThreeD => RichMediaClass::ThreeD,
            MediaKind::Unsupported => RichMediaClass::Unsupported { reason: "the asset isn't a media container".into() },
        };
    }
    // A SWF: only an allowlisted wrapper around exactly one embedded clip unwraps.
    let Some(file) = name.as_deref() else {
        return RichMediaClass::Flash { asset: asset_id.or(obj), title };
    };
    let file_name = basename(file);
    if !WRAPPERS.contains(&file_name.as_str()) || !matches!(&head[..head.len().min(3)], b"FWS" | b"CWS" | b"ZWS") {
        return RichMediaClass::Flash { asset: asset_id.or(obj), title };
    }
    let Some(text) = flash_vars(pdf, &inst) else {
        return RichMediaClass::Flash { asset: asset_id.or(obj), title };
    };
    let vars = vars(&text);
    let strobe = file_name.contains("strobe");
    let Ok(Some(want)) = flash_source(&vars, strobe) else {
        return RichMediaClass::Flash { asset: asset_id.or(obj), title };
    };
    if source_is_refused(&want) {
        return RichMediaClass::Flash { asset: asset_id.or(obj), title };
    }
    let Some(assets_list) = content.get::<Dict<'_>>(b"Assets") else {
        return RichMediaClass::Flash { asset: asset_id.or(obj), title };
    };
    let mut assets = Vec::new();
    collect_assets(pdf, &assets_list, &mut assets, 0);
    let Some(found) = resolve_wrapped(&assets, &want) else {
        return RichMediaClass::Flash { asset: asset_id.or(obj), title };
    };
    // Never chain SWFs, never reach 3D or markup through FlashVars.
    if found.swf || found.three_d || matches!(sniff(&found.head), Sniff::Denied(_)) {
        return RichMediaClass::Flash { asset: asset_id.or(obj), title };
    }
    let mime = Some(match sniff(&found.head) {
        Sniff::Media(f) => f.mime.to_string(),
        _ => found.filename.as_deref().and_then(super::format_from_extension).map(|f| f.mime.to_string()).unwrap_or_else(|| "application/octet-stream".into()),
    });
    let source = match &found.source {
        MediaSource::Embedded { obj, filename, size, .. } => MediaSource::Embedded { obj: *obj, filename: filename.clone(), mime: mime.clone(), size: *size },
        other => other.clone(),
    };
    match found.kind {
        MediaKind::Video => RichMediaClass::Video { source, wrapper: Some(file_name), mime },
        MediaKind::Audio => RichMediaClass::Audio { source, wrapper: Some(file_name), mime },
        _ => RichMediaClass::Flash { asset: asset_id.or(obj), title },
    }
}

// ---- Media action decoding ----

/// The target of `/AN` or `/TA`, resolved against the page whose annotation list is `owner`.
fn annot_target(pdf: &Pdf, action: &Dict<'_>, key: &[u8], owner: Option<ObjId>) -> MediaTarget {
    match action.get_raw::<Dict<'_>>(key) {
        Some(MaybeRef::Ref(r)) => {
            let obj = ObjId::new(r.obj_number, r.gen_number.max(0) as u16);
            let page = pdf.xref().get::<Dict<'_>>(r.into()).and_then(|d| d.get_ref(b"P")).and_then(|p| crate::hayro::media::page_index_of(pdf, p));
            MediaTarget::Annot { obj, page, index: None }
        }
        _ => match owner {
            Some(obj) => MediaTarget::Annot { obj, page: None, index: None },
            None => MediaTarget::Owner,
        },
    }
}

/// Decode one action dictionary that carries media (a `/Rendition`, `/RichMediaExecute`,
/// `/Movie` or `/Sound`). `owner` is the annotation the action sits on.
pub(crate) fn action_of(pdf: &Pdf, action: &Dict<'_>, owner: Option<ObjId>, caps: &Capabilities) -> Option<MediaAction> {
    match dict_name(action, b"S")?.as_str() {
        "Rendition" => {
            let op = match integral(action, b"OP") {
                Some(n) => Some(crate::media::RenditionOp::from_int(n)?),
                None => None,
            };
            let target = annot_target(pdf, action, b"AN", owner);
            let rendition = action.get::<Dict<'_>>(b"R").and_then(|r| evaluate(pdf, &r, caps)).map(|v| {
                Box::new(MediaRendition { source: v.source, kind: v.kind, play: v.play, window: v.window, temp_file: v.temp_file })
            });
            Some(MediaAction::Rendition { op, target, rendition })
        }
        "RichMediaExecute" => {
            let target = annot_target(pdf, action, b"TA", owner);
            let instance = action.get_ref(b"TI").map(|r| ObjId::new(r.obj_number, r.gen_number.max(0) as u16));
            let cmd = action.get::<Dict<'_>>(b"CMD");
            let command = cmd.as_ref().and_then(|c| dict_text(c, b"C")).unwrap_or_default();
            let args = cmd.as_ref().map(|c| rich_args(c)).unwrap_or_default();
            Some(MediaAction::RichMediaExecute { target, instance, command, args })
        }
        "Movie" => {
            let target = match action.get_ref(b"Annotation") {
                Some(r) => MediaTarget::Annot { obj: ObjId::new(r.obj_number, r.gen_number.max(0) as u16), page: None, index: None },
                None => match dict_text(action, b"T") {
                    Some(t) => MediaTarget::Title(t),
                    None => MediaTarget::Owner,
                },
            };
            let op = match dict_name(action, b"Operation").as_deref() {
                Some("Stop") => crate::media::MovieOp::Stop,
                Some("Pause") => crate::media::MovieOp::Pause,
                Some("Resume") => crate::media::MovieOp::Resume,
                _ => crate::media::MovieOp::Play,
            };
            Some(MediaAction::Movie { target, op, title: dict_text(action, b"T") })
        }
        "Sound" => {
            let stream = action.get::<Stream<'_>>(b"Sound")?;
            let id = stream.obj_id();
            let sound = ObjId::new(id.obj_number, id.gen_number.max(0) as u16);
            let params = sound_from_dict(stream.dict(), sound)?.1;
            let volume = action.get::<f64>(b"Volume").unwrap_or(1.0).clamp(-1.0, 1.0) as f32;
            Some(MediaAction::Sound { sound, params, volume, repeat: action.get::<bool>(b"Repeat").unwrap_or(false), mix: action.get::<bool>(b"Mix").unwrap_or(false) })
        }
        _ => None,
    }
}

fn rich_args(cmd: &Dict<'_>) -> Vec<RichMediaArg> {
    let Some(a) = cmd.get::<Object<'_>>(b"A") else { return Vec::new() };
    let items: Vec<Object<'_>> = match a {
        Object::Array(arr) => arr.iter::<Object<'_>>().collect(),
        other => vec![other],
    };
    items
        .into_iter()
        .filter_map(|o| match o {
            Object::String(s) => Some(RichMediaArg::String(decode_text_string(s.as_bytes()))),
            Object::Number(n) => Some(RichMediaArg::Number(n.as_f64())),
            Object::Boolean(b) => Some(RichMediaArg::Bool(b)),
            _ => None,
        })
        .collect()
}

/// A Sound stream's parameters (ISO 32000-1 Table 294 / ISO 32000-2 Table 305).
pub(crate) fn sound_from_dict(d: &Dict<'_>, obj: ObjId) -> Option<(ObjId, SoundParams)> {
    if d.contains_key(b"CO") || d.contains_key(b"F") {
        return None;
    }
    let rate = d.get::<f64>(b"R").filter(|v| v.is_finite() && v.fract() == 0.0 && (8_000.0..=192_000.0).contains(v))? as u32;
    let channels = d.get::<i64>(b"C").unwrap_or(1);
    let bits = d.get::<i64>(b"B").unwrap_or(8);
    let encoding = match d.get::<Name<'_>>(b"E") {
        None => crate::sound::SoundEncoding::Raw,
        Some(n) => crate::sound::SoundEncoding::from_name(n.as_ref())?,
    };
    let params = SoundParams { rate, channels: u8::try_from(channels).ok().filter(|c| (1..=8).contains(c))?, bits: u8::try_from(bits).ok()?, encoding };
    crate::sound::validate(params).ok()?;
    Some((obj, params))
}

/// The `/Next` chain's actions, skipping scripts, depth- and cycle-guarded.
pub(crate) fn walk_next(pdf: &Pdf, action: &Dict<'_>, owner: Option<ObjId>, caps: &Capabilities, depth: usize, seen: &mut HashSet<ObjRef>, out: &mut Vec<MediaAction>) {
    if depth > crate::media::MAX_NEXT_DEPTH {
        return;
    }
    if let Some(id) = action.obj_id() {
        let r = ObjRef::from(id);
        if !seen.insert(r) {
            return;
        }
    }
    if let Some(a) = action_of(pdf, action, owner, caps) {
        out.push(a);
    }
    match action.get_raw::<Object<'_>>(b"Next") {
        Some(MaybeRef::Ref(r)) => {
            if let Some(d) = pdf.xref().get::<Dict<'_>>(r.into()) {
                walk_next(pdf, &d, owner, caps, depth + 1, seen, out);
            }
        }
        Some(MaybeRef::NotRef(Object::Dict(d))) => walk_next(pdf, &d, owner, caps, depth + 1, seen, out),
        Some(MaybeRef::NotRef(Object::Array(a))) => {
            for item in a.raw_iter() {
                match item {
                    MaybeRef::Ref(r) => {
                        if let Some(d) = pdf.xref().get::<Dict<'_>>(r.into()) {
                            walk_next(pdf, &d, owner, caps, depth + 1, seen, out);
                        }
                    }
                    MaybeRef::NotRef(Object::Dict(d)) => walk_next(pdf, &d, owner, caps, depth + 1, seen, out),
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

/// The first media action an annotation's `/A` (else `/AA /U`) carries, walking `/Next` past
/// scripts.
pub(crate) fn activation(pdf: &Pdf, annot: &Dict<'_>, owner: Option<ObjId>, caps: &Capabilities) -> Option<MediaAction> {
    let mut actions = Vec::new();
    let mut seen = HashSet::new();
    if let Some(a) = annot.get::<Dict<'_>>(b"A") {
        walk_next(pdf, &a, owner, caps, 0, &mut seen, &mut actions);
    } else if let Some(a) = annot.get::<Dict<'_>>(b"AA").and_then(|aa| aa.get::<Dict<'_>>(b"U")) {
        walk_next(pdf, &a, owner, caps, 0, &mut seen, &mut actions);
    }
    actions.into_iter().next()
}