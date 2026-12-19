//! Authoring sound and screen media: a WAV file's samples as a `/Sound` stream
//! (ISO 32000-1 §13.3 Table 294), a `/Sound` annotation (§12.5.6.16), and a `/Screen`
//! annotation (§12.5.6.18) playing an embedded audio file through a Media Rendition
//! (§13.2, Tables 266-283).
//!
//! What a `/Sound` stream says about its samples is the whole format: the stream is not a
//! container (see `reader_core::sound`), so a WAV file is unpacked here into the pieces its
//! `fmt ` and `data` chunks describe. A Screen's clip is a real container, kept as it came,
//! so a player reads the same bytes the file had.

use super::images::image_object;
use super::picture::ImageData;
use super::{EditDoc, PageGeom};
use crate::pdf::{Data, Dict, Obj, Ref, StreamObj};
use crate::util::{encode_text, invalid};
use reader_core::Result;
use reader_core::media::{MAX_MEDIA_BYTES, MediaKind, Sniff, sniff};
use reader_core::sound::{self, MAX_SOUND_BYTES, SoundEncoding, SoundParams};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// A WAV file's samples as the `/R`, `/C`, `/B` and `/E` a `/Sound` stream needs.
///
/// Standard RIFF/WAVE chunks are walked (`fmt `, `data`, and past `LIST`, `JUNK`, `fact` and
/// anything else), each padded to an even length. PCM 8-bit is unsigned and stays as it is;
/// PCM 16-bit is two's complement little-endian in the file and big-endian in the stream
/// (Table 294), so its bytes are swapped; μ-law and A-law are 8-bit code bytes and stay as
/// they are.
pub fn parse_wav(bytes: &[u8]) -> Result<(SoundParams, Vec<u8>)> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(invalid("not a WAV file: it starts with neither RIFF nor WAVE"));
    }
    // `tag`, channels, rate and bits per sample from `fmt `.
    let mut fmt: Option<(u16, u16, u32, u16)> = None;
    let mut data: Option<&[u8]> = None;
    let mut pos = 12usize;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let len = u32::from_le_bytes([bytes[pos + 4], bytes[pos + 5], bytes[pos + 6], bytes[pos + 7]]) as usize;
        let body = pos + 8;
        let end = body.saturating_add(len).min(bytes.len());
        match id {
            b"fmt " => {
                if len < 16 || end - body < 16 {
                    return Err(invalid("the WAV's fmt chunk is shorter than its 16 bytes"));
                }
                let b = &bytes[body..body + 16];
                fmt = Some((
                    u16::from_le_bytes([b[0], b[1]]),
                    u16::from_le_bytes([b[2], b[3]]),
                    u32::from_le_bytes([b[4], b[5], b[6], b[7]]),
                    u16::from_le_bytes([b[14], b[15]]),
                ));
            }
            b"data" => data = Some(&bytes[body..end]),
            _ => {}
        }
        // Every chunk is padded to an even length (the pad byte is not part of `len`).
        pos = end.saturating_add(len & 1);
    }
    let (tag, channels, rate, bits) = fmt.ok_or_else(|| invalid("the WAV has no fmt chunk"))?;
    let data = data.ok_or_else(|| invalid("the WAV has no data chunk"))?;
    if data.is_empty() {
        return Err(invalid("the WAV has no samples"));
    }
    let encoding = match (tag, bits) {
        (1, 8) => SoundEncoding::Raw,
        (1, 16) => SoundEncoding::Signed,
        (7, 8) => SoundEncoding::MuLaw,
        (6, 8) => SoundEncoding::ALaw,
        (1, b) => return Err(invalid(format!("PCM WAV at {b} bits is not supported: 8 or 16"))),
        (7, _) => return Err(invalid("mu-law WAV is 8 bits")),
        (6, _) => return Err(invalid("A-law WAV is 8 bits")),
        (t, _) => return Err(invalid(format!("WAV format tag {t} is not PCM, mu-law or A-law"))),
    };
    let channels = u8::try_from(channels).ok().filter(|c| (1..=8).contains(c)).ok_or_else(|| invalid(format!("the WAV has {channels} channels; 1 to 8 are supported")))?;
    let params = SoundParams { rate, channels, bits: bits as u8, encoding };
    sound::validate(params)?;
    if data.len() > MAX_SOUND_BYTES {
        return Err(invalid(format!("the WAV has {} bytes of samples; at most {MAX_SOUND_BYTES} are supported", data.len())));
    }
    let samples = match encoding {
        // Big-endian words in the stream, little-endian in the file: swap each 16-bit pair.
        SoundEncoding::Signed if bits == 16 => data.as_chunks::<2>().0.iter().flat_map(|c| [c[1], c[0]]).collect(),
        _ => data.to_vec(),
    };
    Ok((params, samples))
}

/// Write a `/Sound` stream for a WAV file's samples and return it. Deflated, since samples
/// cost more than their entropy.
pub fn write_sound_stream(d: &mut EditDoc, wav_bytes: &[u8]) -> Result<Ref> {
    let (params, samples) = parse_wav(wav_bytes)?;
    let mut dict = Dict::new();
    dict.set("Type", Obj::name(b"Sound"));
    dict.set("R", Obj::Int(params.rate as i64));
    dict.set("C", Obj::Int(params.channels as i64));
    dict.set("B", Obj::Int(params.bits as i64));
    dict.set("E", Obj::name(params.encoding.name().as_bytes()));
    dict.set("Filter", Obj::name(b"FlateDecode"));
    let data = crate::pdf::write::deflate(&samples, 6);
    Ok(d.add(Obj::Stream(Box::new(StreamObj { dict, data: Data::Bytes(data.into()) }))))
}

/// A poster image as a Form XObject filling `rect_user` (PDF user space), for
/// `/AP << /N ref >>`. Its `BBox` is the box's size and its content draws the image across it,
/// so the renderer scales the poster with the annotation.
pub fn poster_ap(d: &mut EditDoc, rect_user: [f64; 4], poster: &ImageData) -> Result<Ref> {
    let (im, _) = image_object(d, &poster.name, &poster.bytes)?;
    let w = (rect_user[2] - rect_user[0]).abs().max(0.01);
    let h = (rect_user[3] - rect_user[1]).abs().max(0.01);
    let content = format!("q {w:.3} 0 0 {h:.3} 0 0 cm /Im0 Do Q");
    let mut dict = Dict::new();
    dict.set("Type", Obj::name(b"XObject"));
    dict.set("Subtype", Obj::name(b"Form"));
    dict.set("BBox", Obj::Array(vec![Obj::from(0.0), Obj::from(0.0), Obj::from(w), Obj::from(h)]));
    let mut xobjects = Dict::new();
    xobjects.set("Im0", Obj::Ref(im));
    let mut resources = Dict::new();
    resources.set("XObject", Obj::Dict(xobjects));
    dict.set("Resources", Obj::Dict(resources));
    dict.set("Filter", Obj::name(b"FlateDecode"));
    let data = crate::pdf::write::deflate(content.as_bytes(), 6);
    Ok(d.add(Obj::Stream(Box::new(StreamObj { dict, data: Data::Bytes(data.into()) }))))
}

/// A page-space box made finite and non-empty, as an annotation's `/Rect` must be.
fn checked_rect(r: [f64; 4]) -> Result<[f64; 4]> {
    if !r.iter().all(|v| v.is_finite()) {
        return Err(invalid("an annotation's area needs finite coordinates"));
    }
    let r = [r[0].min(r[2]), r[1].min(r[3]), r[0].max(r[2]), r[1].max(r[3])];
    if r[2] - r[0] < 0.01 || r[3] - r[1] < 0.01 {
        return Err(invalid("an annotation's area is empty: give a box with a positive size"));
    }
    Ok(r)
}

/// A `/Sound` annotation to add: its WAV file, where it goes (page space), and its look.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SoundAnnotSpec {
    /// 0-based.
    pub page: usize,
    /// Page space: points from the displayed page's top-left, y down.
    pub rect: [f64; 4],
    /// The WAV file's bytes.
    #[serde(with = "crate::util::b64_arc")]
    pub bytes: Arc<Vec<u8>>,
    #[serde(default)]
    pub title: Option<String>,
    /// `/Name`: a speaker icon unless another is named.
    #[serde(default)]
    pub icon: Option<String>,
    /// `/F` 2 (hidden), else 4 (print).
    #[serde(default)]
    pub hidden: bool,
    /// `/C`: RGB 0..1.
    #[serde(default)]
    pub color: Option<[f64; 3]>,
    /// `/OC`.
    #[serde(default)]
    pub ocg: Option<Ref>,
    /// A poster image for `/AP << /N ref >>`.
    #[serde(default)]
    pub poster: Option<ImageData>,
}

/// Add a `/Sound` annotation to `spec.page` (0-based) and return it.
pub fn add_sound(d: &mut EditDoc, spec: &SoundAnnotSpec) -> Result<Ref> {
    let pr = d.page(spec.page)?;
    let rect = PageGeom::of(d, pr).user_rect(checked_rect(spec.rect)?);
    let sound = write_sound_stream(d, &spec.bytes)?;
    let mut a = Dict::new();
    a.set("Type", Obj::name(b"Annot"));
    a.set("Subtype", Obj::name(b"Sound"));
    a.set("Rect", super::rect_obj(rect));
    a.set("P", Obj::Ref(pr));
    a.set("Sound", Obj::Ref(sound));
    let icon = spec.icon.as_deref().filter(|i| !i.is_empty()).unwrap_or("Speaker");
    a.set("Name", Obj::name(icon.as_bytes()));
    a.set("F", Obj::Int(if spec.hidden { 2 } else { 4 }));
    if let Some(t) = &spec.title {
        a.set("T", Obj::Str(encode_text(t)));
        a.set("Contents", Obj::Str(encode_text(t)));
    }
    if let Some(c) = spec.color {
        a.set("C", Obj::Array(c.iter().map(|v| Obj::from(v.clamp(0.0, 1.0))).collect()));
    }
    if let Some(r) = spec.ocg {
        a.set("OC", Obj::Ref(r));
    }
    if let Some(p) = &spec.poster {
        let ap = poster_ap(d, rect, p)?;
        let mut d_ap = Dict::new();
        d_ap.set("N", Obj::Ref(ap));
        a.set("AP", Obj::Dict(d_ap));
    }
    a.set("NM", Obj::Str(encode_text(&super::annots::stamp().0)));
    let r = d.add(Obj::Dict(a));
    super::annots::append(d, pr, r)?;
    Ok(r)
}

/// A `/Screen` annotation playing an embedded audio file: its clip, where it goes (page space),
/// and its play and look settings.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScreenMediaSpec {
    /// 0-based.
    pub page: usize,
    /// Page space: points from the displayed page's top-left, y down.
    pub rect: [f64; 4],
    /// What the file specification and the clip call it.
    pub file_name: String,
    /// The audio file's bytes, as they came (MP3, M4A, OGG, WAV, FLAC, WebM...).
    #[serde(with = "crate::util::b64_arc")]
    pub bytes: Arc<Vec<u8>>,
    #[serde(default)]
    pub title: Option<String>,
    /// `/F` 2 (hidden), else 4 (print).
    #[serde(default)]
    pub hidden: bool,
    /// `/P /BE /C`.
    #[serde(default)]
    pub show_controls: bool,
    /// 0 (silent) to 1.
    #[serde(default)]
    pub volume: Option<f64>,
    /// `/P /BE /RC`: 0 repeats forever.
    #[serde(default)]
    pub repeat: bool,
    /// `/P /BE /A`.
    #[serde(default)]
    pub auto_play: bool,
    #[serde(default)]
    pub ocg: Option<Ref>,
    #[serde(default)]
    pub poster: Option<ImageData>,
}

/// The MIME type a clip's bytes are, or a refusal. Only containers a player opens are accepted;
/// active or executable bytes are never written into a document.
fn clip_format(file_name: &str, bytes: &[u8]) -> Result<&'static str> {
    match sniff(bytes) {
        Sniff::Media(f) if matches!(f.kind, MediaKind::Audio | MediaKind::Video) => Ok(f.mime),
        Sniff::Media(f) => Err(invalid(format!("{file_name} is {} content, not audio", f.mime))),
        Sniff::Denied(why) => Err(invalid(format!("{file_name} is {why}, not audio"))),
        Sniff::Unknown => Err(invalid(format!("{file_name} is not an audio container this reader plays (MP3, M4A, OGG, WAV, FLAC or WebM)"))),
    }
}

/// Add a `/Screen` annotation playing the embedded audio `spec.bytes`, with its rendition
/// action, and return the Screen's object. The media clip's graph is built as §13.2 lays it
/// out: an EmbeddedFile stream, a FileSpec, a MediaClip, the play parameters, a Media
/// Rendition, a Rendition action, and the annotation whose `/A` is that action.
pub fn add_screen_media(d: &mut EditDoc, spec: &ScreenMediaSpec) -> Result<Ref> {
    let pr = d.page(spec.page)?;
    let rect = PageGeom::of(d, pr).user_rect(checked_rect(spec.rect)?);
    let size = spec.bytes.len() as u64;
    if size == 0 {
        return Err(invalid(format!("{} is empty", spec.file_name)));
    }
    if size > MAX_MEDIA_BYTES {
        return Err(invalid(format!("{} is {size} bytes; at most {MAX_MEDIA_BYTES} are supported", spec.file_name)));
    }
    let mime = clip_format(&spec.file_name, &spec.bytes)?;
    let title = spec.title.clone().filter(|t| !t.is_empty()).unwrap_or_else(|| spec.file_name.clone());
    // A compressed audio file is stored as it is: reader-core's zero-copy tier hands the
    // player a window into the PDF's own bytes. WAV is uncompressed, so it pays to deflate it.
    let (filter, data): (Option<&[u8]>, Vec<u8>) = if mime == "audio/wav" {
        (Some(b"FlateDecode"), crate::pdf::write::deflate(&spec.bytes, 6))
    } else {
        (None, spec.bytes.as_ref().clone())
    };
    let mut ef = Dict::new();
    ef.set("Type", Obj::name(b"EmbeddedFile"));
    ef.set("Subtype", Obj::Name(mime.as_bytes().to_vec()));
    let mut params = Dict::new();
    params.set("Size", Obj::Int(size as i64));
    ef.set("Params", Obj::Dict(params));
    if let Some(f) = filter {
        ef.set("Filter", Obj::name(f));
    }
    let ef = d.add(Obj::Stream(Box::new(StreamObj { dict: ef, data: Data::Bytes(data.into()) })));
    let mut fs = Dict::new();
    fs.set("Type", Obj::name(b"Filespec"));
    fs.set("F", Obj::Str(encode_text(&spec.file_name)));
    fs.set("UF", Obj::Str(encode_text(&spec.file_name)));
    let mut efref = Dict::new();
    efref.set("F", Obj::Ref(ef));
    efref.set("UF", Obj::Ref(ef));
    fs.set("EF", Obj::Dict(efref));
    let fs = d.add(Obj::Dict(fs));
    let mut clip = Dict::new();
    clip.set("Type", Obj::name(b"MediaClip"));
    clip.set("S", Obj::name(b"MCD"));
    clip.set("CT", Obj::Str(mime.as_bytes().to_vec()));
    clip.set("N", Obj::Str(encode_text(&title)));
    clip.set("D", Obj::Ref(fs));
    let mut clip_p = Dict::new();
    clip_p.set("TF", Obj::name(b"TEMPACCESS"));
    clip.set("P", Obj::Dict(clip_p));
    let clip = d.add(Obj::Dict(clip));
    let mut be = Dict::new();
    be.set("C", Obj::Bool(spec.show_controls));
    if let Some(v) = spec.volume {
        let v = (v.clamp(0.0, 1.0) * 100.0).round() as i64;
        be.set("V", Obj::Int(v));
    }
    be.set("RC", Obj::Int(if spec.repeat { 0 } else { 1 }));
    be.set("A", Obj::Bool(spec.auto_play));
    let mut play = Dict::new();
    play.set("BE", Obj::Dict(be));
    let play = d.add(Obj::Dict(play));
    let mut rend = Dict::new();
    rend.set("Type", Obj::name(b"Rendition"));
    rend.set("S", Obj::name(b"MR"));
    rend.set("N", Obj::Str(encode_text(&title)));
    rend.set("C", Obj::Ref(clip));
    rend.set("P", Obj::Ref(play));
    let rend = d.add(Obj::Dict(rend));
    // The Screen's own object, so the action can name it before it is written.
    let screen = d.add(Obj::Null);
    let mut act = Dict::new();
    act.set("Type", Obj::name(b"Action"));
    act.set("S", Obj::name(b"Rendition"));
    act.set("OP", Obj::Int(0));
    act.set("AN", Obj::Ref(screen));
    act.set("R", Obj::Ref(rend));
    let act = d.add(Obj::Dict(act));
    let mut a = Dict::new();
    a.set("Type", Obj::name(b"Annot"));
    a.set("Subtype", Obj::name(b"Screen"));
    a.set("Rect", super::rect_obj(rect));
    a.set("P", Obj::Ref(pr));
    a.set("T", Obj::Str(encode_text(&title)));
    a.set("Contents", Obj::Str(encode_text(&title)));
    a.set("F", Obj::Int(if spec.hidden { 2 } else { 4 }));
    a.set("A", Obj::Ref(act));
    a.set("MK", Obj::Dict(Dict::new()));
    if let Some(r) = spec.ocg {
        a.set("OC", Obj::Ref(r));
    }
    if let Some(p) = &spec.poster {
        let ap = poster_ap(d, rect, p)?;
        let mut d_ap = Dict::new();
        d_ap.set("N", Obj::Ref(ap));
        a.set("AP", Obj::Dict(d_ap));
    }
    a.set("NM", Obj::Str(encode_text(&super::annots::stamp().0)));
    d.set(screen, Obj::Dict(a));
    super::annots::append(d, pr, screen)?;
    Ok(screen)
}