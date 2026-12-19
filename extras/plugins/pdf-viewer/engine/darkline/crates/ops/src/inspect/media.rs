//! Media annotations as data: what each `/Screen`, `/RichMedia`, `/Movie`, `/Sound` and `/3D`
//! annotation on a page would play, and its clip's bytes on request.
//!
//! Listing reads dictionaries only: no stream is decoded, so a 24 MB video costs the same as a
//! 24-byte sound. Extraction re-reads the listing (as `attachments --extract` does) and decodes
//! just the one clip, under a byte cap, through the allowlist in `reader_core::media::sniff`:
//! active or executable content, external URLs and paths a document names are refused, never
//! fetched or opened. A legacy `/Sound` stream is no container at all, so it's turned into a
//! 44-byte-header WAV of its samples by the same decoder that plays it.

use super::annots::FLAGS;
use super::{Action, Inspector, id_str, name, page_transform, rect_of, text, user_rect};
use crate::util::{decode_text, rect4};
use hayro_interpret::hayro_syntax::object::{Array, Dict, MaybeRef, Name, Object, ObjectIdentifier, Stream, String as PdfString};
use reader_core::media::{MAX_MEDIA_BYTES, MediaKind, MediaMeta, Sniff, sniff};
use reader_core::sound::{SoundEncoding, SoundParams, decode_sound};
use reader_core::{Error, ErrorKind, Result};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::io::Write;

/// Media items a listing carries; `count` stays exact, so a hostile file with a million
/// annotations can't make the report (or the JSON) that large.
pub const MAX_MEDIA: usize = 5_000;

/// A media clip: the data an annotation plays, as its dictionary describes it. No stream is
/// decoded to build one.
#[derive(Clone, Debug, Default, Serialize, schemars::JsonSchema)]
pub struct MediaClip {
    /// `/CT` of a media clip (Table 274), or the embedded stream's `/Subtype`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    /// `/N` of the clip or rendition, or the file specification's name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `/UF`, else `/F`: the file's name as the document gives it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// The key it has in a RichMedia `/Assets` name tree, or in `/Names /EmbeddedFiles`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// The clip is embedded in the document.
    pub embedded: bool,
    /// The clip is a URL or a path outside the document: reported, never fetched or opened.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub external: bool,
    /// `/D` is a form XObject drawn by the page, not a file to extract.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub form: bool,
    /// The clip's bytes are also in `/Names /EmbeddedFiles` or `/AF`: a separate channel a
    /// redaction report must mention, since removing the annotation alone leaves them.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub shared: bool,
    /// `/Params /Size` (decoded bytes), or `/DL`, when the document declares it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// The stream's stored length (`/Length`), which needs no decode.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stored_bytes: Option<u64>,
    /// Stream filters in order (`FlateDecode`, `DCTDecode`...).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub filters: Vec<String>,
    /// `/P /TF`: `TEMPNEVER`, `TEMPEXTRACT`, `TEMPACCESS` or `TEMPALWAYS`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permissions: Option<String>,
    /// `/Alt[0]` (Table 274): the clip's description.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alt: Option<String>,
}

/// One clip a RichMedia annotation's configuration offers.
#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
pub struct MediaInstance {
    /// `3D`, `Movie`, `Sound` or `Video` (Table 343).
    pub subtype: String,
    /// The RichMediaConfiguration's `/Name`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config: Option<String>,
    pub clip: MediaClip,
}

/// A movie's `/A` Movie Activation dictionary (Table 296): settings, not an action.
#[derive(Clone, Debug, Default, Serialize, schemars::JsonSchema)]
pub struct MoviePlay {
    /// `/Start` (seconds into the movie).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<f32>,
    /// `/Duration` (seconds).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration: Option<f32>,
    /// `/Rate`: frames per second, 1 being normal speed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rate: Option<f32>,
    /// `/Volume` (0 to 1).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub show_controls: Option<bool>,
    /// `/Mode`: `Once` or `Repeat`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub synchronous: Option<bool>,
}

/// A sound object's samples (Table 294), and a Sound action's settings (Table 208).
#[derive(Clone, Debug, Default, Serialize, schemars::JsonSchema)]
pub struct SoundInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rate: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channels: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bits: Option<u8>,
    /// `Raw`, `Signed`, `muLaw` or `ALaw`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub encoding: Option<String>,
    /// `/CO`: sound compression (`None`, `CCITT`, `RunLength`...).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compression: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub synchronous: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repeat: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mix: Option<bool>,
}

/// Play and window parameters, when the annotation's rendition or activation dictionary has
/// them (Tables 280 and 283).
#[derive(Clone, Debug, Default, Serialize, schemars::JsonSchema)]
pub struct PlayParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub show_controls: Option<bool>,
    /// `/F`: `Meet`, `Slice`, `Fill`, `Scroll`, `Hidden` or `PlayerDefault`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fit: Option<String>,
    /// `/A`: play as soon as it's loaded (the player's policy still decides).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_play: Option<bool>,
    /// `/RC`: `Forever`, or a count.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repeat: Option<String>,
    /// `/D`: a floating window's size `[width, height]`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<[f32; 2]>,
}

/// One media annotation on a page.
#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
pub struct MediaItem {
    /// 1-based over the whole document, in page order then `/Annots` order: what extraction takes.
    pub index: usize,
    /// 1-based page.
    pub page: usize,
    /// Its place in the page's `/Annots`, from 0.
    pub annot_index: usize,
    /// Object id (`"12 0"`), when the annotation is an indirect object.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// `screen`, `rich_media`, `movie`, `sound` or `3d`.
    pub kind: String,
    /// The annotation's `/Subtype`.
    pub subtype: String,
    /// `[x0, y0, x1, y1]` in page space (as annotations report theirs).
    pub rect: [f32; 4],
    /// Flag names, as annotations report them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub flags: Vec<String>,
    /// `/T` of the annotation, or the sound's `/Name`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// What starts it: `activate` (`/A`), `enter`, `exit`, `page_open`, `page_close`,
    /// `down`, `up`, `focus`, `blur`, `visible`, `invisible` (an `/AA` trigger), or `none`.
    pub trigger: String,
    /// The action activating it runs, decoded; never run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<Action>,
    /// The clip its action plays.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clip: Option<MediaClip>,
    /// A RichMedia annotation's instances.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub instances: Vec<MediaInstance>,
    /// It has a normal appearance (a poster, drawn by the renderer).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub poster: bool,
    /// Its play parameters, when it has them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub play: Option<PlayParams>,
}

/// Every media annotation on the pages asked for. `count` counts them all; `items` stops at
/// [`MAX_MEDIA`], and `truncated` says so.
#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
pub struct MediaReport {
    pub count: usize,
    pub items: Vec<MediaItem>,
    pub truncated: bool,
}

/// Where a listed clip's bytes are, for extraction. Rebuilt with the listing, so an index never
/// drifts (the `attachments` convention).
#[derive(Clone, Debug)]
pub(crate) enum ClipTarget {
    /// A stream stored in the document.
    Stream { obj: ObjectIdentifier },
    /// A `/Sound` stream: samples, exported as WAV.
    Sound { obj: ObjectIdentifier, params: SoundParams },
    /// A URL or a path outside the document: refused.
    External,
    /// A form XObject drawn by the page: nothing to extract.
    Form,
    /// Nothing playable (3D, a broken file specification).
    None,
}

/// A listed item and where its clip is.
#[derive(Clone, Debug)]
pub(crate) struct Found {
    pub(crate) item: MediaItem,
    pub(crate) target: ClipTarget,
}

/// File specifications in `/Names /EmbeddedFiles` and `/AF`: the clips that stay reachable
/// when their annotation goes.
#[derive(Default)]
struct Shared {
    specs: HashSet<ObjectIdentifier>,
    streams: HashSet<ObjectIdentifier>,
}

impl Inspector {
    /// Media annotations on `pages` (0-based; all pages when empty). Reads dictionaries only:
    /// no stream is decoded.
    pub fn media(&self, pages: &[usize]) -> Result<MediaReport> {
        let (count, found) = self.media_found()?;
        let listed = found.len();
        let wanted: Option<HashSet<usize>> = (!pages.is_empty()).then(|| pages.iter().copied().collect());
        let mut items = Vec::new();
        for f in found {
            let page = f.item.page - 1;
            if wanted.as_ref().is_some_and(|w| !w.contains(&page)) {
                continue;
            }
            if items.len() >= MAX_MEDIA {
                break;
            }
            items.push(f.item);
        }
        // Not the pages filter: only the 5000-item cap truncates.
        let truncated = count > listed;
        Ok(MediaReport { count, items, truncated })
    }

    /// The decoded bytes of item `index` (1-based, as [`Inspector::media`] numbers them), with
    /// what the bytes are. Refused past [`MAX_MEDIA_BYTES`], and for active or executable
    /// content, external files and form XObjects.
    pub fn media_bytes(&self, index: usize) -> Result<(MediaMeta, Vec<u8>)> {
        let mut out = Vec::new();
        let meta = self.write_media(index, &mut out)?;
        Ok((meta, out))
    }

    /// Writes item `index` to `w` (a stored stream is copied, not held whole when it can be);
    /// returns what the bytes are.
    pub fn write_media(&self, index: usize, w: &mut dyn Write) -> Result<MediaMeta> {
        let (count, found) = self.media_found()?;
        let f = found.into_iter().find(|f| f.item.index == index).ok_or_else(|| {
            let more = if count > MAX_MEDIA { format!("; only the first {MAX_MEDIA} are listed") } else { String::new() };
            Error::new(ErrorKind::InvalidArgument, format!("media {index} doesn't exist (the document has {count}{more})"))
        })?;
        match f.target {
            ClipTarget::Stream { obj } => self.write_stream_clip(index, obj, &f.item.clip, w),
            ClipTarget::Sound { obj, params } => {
                let stream = self.stream_of(obj, index)?;
                let cap = reader_core::sound::MAX_SOUND_BYTES.min(MAX_MEDIA_BYTES as usize);
                let raw = hayro_interpret::hayro_syntax::with_max_decoded_len(cap, || stream.decoded_data()).map_err(|e| Error::new(ErrorKind::Unsupported, format!("media {index} doesn't decode: {e:?}")))?;
                if raw.len() >= cap {
                    return Err(Error::new(ErrorKind::Unsupported, format!("media {index} is over {} MiB, the most extracted", cap >> 20)));
                }
                let sound = decode_sound(params, &raw).map_err(|e| Error::new(e.kind, format!("media {index}: {}", e.message)))?;
                let n = reader_core::sound::write_wav(&sound, w)?;
                Ok(MediaMeta { mime: "audio/wav".into(), extension: "wav".into(), kind: MediaKind::Audio, size: n })
            }
            ClipTarget::External => Err(Error::new(ErrorKind::Unsupported, format!("media {index} is an external file; nothing is embedded"))),
            ClipTarget::Form => Err(Error::new(ErrorKind::Unsupported, format!("media {index} is a form XObject drawn from the page, not a file"))),
            ClipTarget::None => Err(Error::new(ErrorKind::Unsupported, format!("media {index} has no clip to extract"))),
        }
    }

    /// A structural digest of every media annotation in the document, for a save or a rewrite
    /// to compare with the copy's: page, place, subtype, page-space rectangle, title and the
    /// clip's declared size and name. Object numbers are left out, since a rewrite renumbers
    /// them; nothing is decoded, so it's one `/Annots` walk.
    pub fn media_digest(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let (count, found) = self.media_found().unwrap_or_default();
        count.hash(&mut h);
        for f in &found {
            let i = &f.item;
            i.page.hash(&mut h);
            i.annot_index.hash(&mut h);
            i.subtype.hash(&mut h);
            i.kind.hash(&mut h);
            i.rect.map(|v| (v * 100.0).round() as i64).hash(&mut h);
            i.title.hash(&mut h);
            // Identity, not the bytes: a compressing rewrite may re-encode a stream (its /Filter
            // and stored length change) without losing the annotation, and this digest is the
            // check that it didn't.
            if let Some(c) = &i.clip {
                c.file.hash(&mut h);
                c.embedded.hash(&mut h);
                c.form.hash(&mut h);
            }
            for inst in &i.instances {
                inst.subtype.hash(&mut h);
                inst.clip.file.hash(&mut h);
            }
        }
        h.finish()
    }

    /// Every media item in the document, and exact count.
    pub(crate) fn media_found(&self) -> Result<(usize, Vec<Found>)> {
        let shared = self.shared_media();
        let per = super::par_pages(self.page_count(), |i| self.page_media(i, &shared));
        let mut count = 0;
        let mut found = Vec::new();
        for page in per {
            for mut f in page {
                count += 1;
                f.item.index = count;
                if found.len() < MAX_MEDIA {
                    found.push(f);
                }
            }
        }
        Ok((count, found))
    }

    /// The file specifications that are also attachments, by object and by stream.
    fn shared_media(&self) -> Shared {
        let mut s = Shared::default();
        let mut add_spec = |d: &Dict<'_>| {
            if let Some(id) = d.obj_id() {
                s.specs.insert(id);
            }
            if let Some(ef) = d.get::<Dict<'_>>(b"EF") {
                for k in [b"UF".as_slice(), b"F", b"Unix", b"DOS", b"Mac"] {
                    if let Some(st) = ef.get::<Stream<'_>>(k) {
                        s.streams.insert(st.obj_id());
                    }
                }
            }
        };
        let Some(cat) = self.catalog() else { return s };
        if let Some(files) = cat.get::<Dict<'_>>(b"Names").and_then(|n| n.get::<Dict<'_>>(b"EmbeddedFiles")) {
            let mut seen = HashSet::new();
            self.name_tree(&files, 0, &mut seen, &mut |_, v| {
                if let Object::Dict(d) = v {
                    add_spec(&d);
                }
            });
        }
        if let Some(af) = cat.get::<Array<'_>>(b"AF") {
            for d in af.iter::<Dict<'_>>() {
                add_spec(&d);
            }
        }
        s
    }

    /// One page's media annotations, in `/Annots` order.
    fn page_media(&self, page: usize, shared: &Shared) -> Vec<Found> {
        // 20,000 annotations on one page is past any viewer's own listing (the core's cap): a
        // crafted page must not turn a listing into a minute of work.
        const MAX_ANNOTS: usize = 20_000;
        let Ok(p) = self.page(page) else { return Vec::new() };
        let Some(annots) = p.raw().get::<Array<'_>>(b"Annots") else { return Vec::new() };
        let t = page_transform(p);
        // Screens often carry no action of their own: a link laid over one does, naming it in
        // /AN. One pass collects those, so a Screen's item still says what it plays.
        let mut aimed: HashMap<ObjectIdentifier, (Action, ClipTarget)> = HashMap::new();
        for m in annots.raw_iter().take(MAX_ANNOTS) {
            let Some(Object::Dict(d)) = self.get(m) else { continue };
            let Some(a) = d.get::<Dict<'_>>(b"A") else { continue };
            if name(&a, b"S").as_deref() != Some("Rendition") {
                continue;
            }
            let Some(owner) = ref_id(&a, b"AN") else { continue };
            if let Some(action) = self.action_of(&d) {
                let target = rendition_clip(&a).map(|(_, t)| t).unwrap_or(ClipTarget::None);
                aimed.insert(owner, (action, target));
            }
        }
        let mut out = Vec::new();
        for (index, m) in annots.raw_iter().take(MAX_ANNOTS).enumerate() {
            let id = m.as_obj_ref().map(ObjectIdentifier::from);
            let Some(Object::Dict(d)) = self.get(m) else { continue };
            let Some(subtype) = name(&d, b"Subtype") else { continue };
            if !reader_core::media::is_media_subtype(&subtype) {
                continue;
            }
            let flags = d.get::<i32>(b"F").unwrap_or(0);
            let rect = rect_of(&d, b"Rect").map(|r| rect4(user_rect(t, r))).unwrap_or_default();
            let mut action = self.action_of_annot(&d, &subtype);
            let mut aimed_here = None;
            if action.is_none() && subtype == "Screen" {
                aimed_here = id.and_then(|id| aimed.get(&id).cloned());
                action = aimed_here.as_ref().map(|(a, _)| a.clone());
            }
            let mut clip = None;
            let mut instances = Vec::new();
            let mut target = ClipTarget::None;
            let mut play = None;
            match subtype.as_str() {
                "Screen" => {
                    if let Some(a) = &action {
                        clip = a.clip.clone();
                        play = a.play.clone();
                    }
                    // A click on a link laid over the screen (its /AN names the screen) is as
                    // good as the screen's own action.
                    target = match aimed_here {
                        Some((_, t)) => t,
                        None => self.target_of_action(&d),
                    };
                }
                "Movie" => {
                    if let Some(mv) = d.get::<Dict<'_>>(b"Movie") {
                        let (c, tg) = self.clip_of_file_spec(mv.get::<Object<'_>>(b"F"), shared);
                        clip = c;
                        target = tg;
                        play = self.movie_play(&mv);
                    }
                }
                "Sound" => {
                    if let Some(sound) = sound_dict(&d) {
                        clip = sound_clip(&sound);
                        target = sound_target(&sound);
                    }
                }
                "RichMedia" => {
                    if let Some(rmc) = d.get::<Dict<'_>>(b"RichMediaContent") {
                        let assets = assets_by_id(self, &rmc);
                        let (list, first, first_target) = self.rich_media_instances(&rmc, &assets, shared);
                        instances = list;
                        clip = first;
                        target = first_target;
                        play = richmedia_play(&d);
                    }
                }
                _ => {}
            }
            // A clip also attached to the document stays reachable when the annotation goes.
            let mut is_shared = clip.as_ref().is_some_and(|c| c.shared);
            if let ClipTarget::Stream { obj } = &target {
                is_shared |= shared.streams.contains(obj);
            }
            if let Some(c) = &mut clip {
                c.shared |= is_shared;
            }
            let item = MediaItem {
                index: 0,
                page: page + 1,
                annot_index: index,
                id: id.map(id_str),
                kind: kind_name(&subtype).into(),
                subtype,
                rect,
                flags: FLAGS.iter().enumerate().filter(|(i, _)| flags & (1 << i) != 0).map(|(_, n)| n.to_string()).collect(),
                title: text(&d, b"T").or_else(|| name(&d, b"Name")),
                trigger: trigger_of(&d),
                action,
                clip,
                instances,
                poster: d.get::<Dict<'_>>(b"AP").is_some_and(|ap| ap.contains_key(b"N")),
                play,
            };
            out.push(Found { item, target });
        }
        out
    }

    /// The clip `action` plays, from its rendition (`/R`).
    fn target_of_action(&self, d: &Dict<'_>) -> ClipTarget {
        let Some(a) = d.get::<Dict<'_>>(b"A") else { return ClipTarget::None };
        rendition_clip(&a).map(|(_, t)| t).unwrap_or(ClipTarget::None)
    }

    /// A RichMedia annotation's instances, and the first one with a clip.
    fn rich_media_instances(&self, rmc: &Dict<'_>, assets: &HashMap<ObjectIdentifier, String>, shared: &Shared) -> (Vec<MediaInstance>, Option<MediaClip>, ClipTarget) {
        let mut out = Vec::new();
        let mut first: Option<(MediaClip, ClipTarget)> = None;
        let configs = rmc.get::<Array<'_>>(b"Configurations").map(|a| a.iter::<Dict<'_>>().collect::<Vec<_>>()).unwrap_or_default();
        for config in configs.iter().take(64) {
            let cname = text(config, b"Name");
            let list = config.get::<Array<'_>>(b"Instances").map(|a| a.iter::<Dict<'_>>().collect::<Vec<_>>()).unwrap_or_default();
            for inst in list.iter().take(64) {
                let subtype = name(inst, b"Subtype").unwrap_or_else(|| "Video".into());
                let (clip, target) = self.clip_of_file_spec(inst.get::<Object<'_>>(b"Asset"), shared);
                let Some(mut clip) = clip else { continue };
                if let Some(id) = inst.get::<Dict<'_>>(b"Asset").and_then(|d| d.obj_id()) {
                    clip.key = assets.get(&id).cloned();
                }
                out.push(MediaInstance { subtype, config: cname.clone(), clip: clip.clone() });
                if first.is_none() {
                    first = Some((clip, target));
                }
            }
        }
        // No configurations: the assets themselves are the clips (a writer's minimal file).
        if first.is_none() && !assets.is_empty() {
            let mut entries: Vec<(&ObjectIdentifier, &String)> = assets.iter().collect();
            entries.sort_by(|a, b| a.1.cmp(b.1));
            for (id, key) in entries.into_iter().take(64) {
                let Some(d) = self.pdf.xref().get::<Dict<'_>>(*id) else { continue };
                let (clip, target) = self.clip_of_file_spec(Some(Object::Dict(d)), shared);
                if let Some(mut c) = clip {
                    c.key = Some(key.clone());
                    out.push(MediaInstance { subtype: "Video".into(), config: None, clip: c.clone() });
                    if first.is_none() {
                        first = Some((c, target));
                    }
                }
            }
        }
        let target = first.as_ref().map(|(_, t)| t.clone()).unwrap_or(ClipTarget::None);
        (out, first.map(|(c, _)| c), target)
    }

    /// A clip from a file specification (Table 43), or from `None`.
    fn clip_of_file_spec(&self, o: Option<Object<'_>>, shared: &Shared) -> (Option<MediaClip>, ClipTarget) {
        let Some(o) = o else { return (None, ClipTarget::None) };
        let spec = match o {
            Object::Dict(d) => d,
            Object::String(s) => {
                let path = decode_text(&s);
                let c = MediaClip { file: Some(path), external: true, ..Default::default() };
                return (Some(c), ClipTarget::External);
            }
            _ => return (None, ClipTarget::None),
        };
        let file = text(&spec, b"UF").or_else(|| text(&spec, b"F"));
        let fs = name(&spec, b"FS");
        let stream = spec.get::<Dict<'_>>(b"EF").and_then(|ef| [b"UF".as_slice(), b"F", b"Unix", b"DOS", b"Mac"].iter().find_map(|k| ef.get::<Stream<'_>>(*k)));
        let Some(stream) = stream else {
            // No embedded stream: a URL (/FS /URL) or a path, reported but never opened.
            let mut c = MediaClip { name: file.clone(), file, external: true, ..Default::default() };
            if fs.as_deref() != Some("URL") && fs.is_some() {
                c.alt = Some(format!("unrecognised /FS {}", fs.unwrap_or_default()));
            }
            return (Some(c), ClipTarget::External);
        };
        let id = stream.obj_id();
        let mime = stream.dict().get::<Name<'_>>(b"Subtype").map(|n| String::from_utf8_lossy(n.as_ref()).replace("#2F", "/").replace("#2f", "/"));
        let (size, stored, filters, perms) = stream_facts(&stream);
        let spec_id = spec.obj_id();
        let shared_here = spec_id.is_some_and(|id| shared.specs.contains(&id)) || shared.streams.contains(&id);
        let clip = MediaClip {
            mime,
            name: file.clone(),
            file,
            key: None,
            embedded: true,
            external: false,
            form: false,
            shared: shared_here,
            size,
            stored_bytes: stored,
            filters,
            permissions: perms,
            alt: None,
        };
        (Some(clip), ClipTarget::Stream { obj: id })
    }

    fn write_stream_clip(&self, index: usize, obj: ObjectIdentifier, clip: &Option<MediaClip>, w: &mut dyn Write) -> Result<MediaMeta> {
        let cap = MAX_MEDIA_BYTES;
        if let Some(declared) = clip.as_ref().and_then(|c| c.size).filter(|n| *n > cap) {
            return Err(Error::new(ErrorKind::Unsupported, format!("media {index} is over {} MiB ({declared} bytes)", cap >> 20)));
        }
        let stream = self.stream_of(obj, index)?;
        let filters = filters_of(stream.dict());
        // A JPEG or JPEG 2000 stream is a file as stored: decoding it would turn it into pixels.
        let stored_file = matches!(filters.iter().map(String::as_str).collect::<Vec<_>>()[..], ["DCTDecode"] | ["DCT"] | ["JPXDecode"]);
        let data = if stored_file {
            stream.raw_data()
        } else {
            hayro_interpret::hayro_syntax::with_max_decoded_len(cap as usize, || stream.decoded_data()).map_err(|e| Error::new(ErrorKind::Unsupported, format!("media {index} doesn't decode: {e:?}")))?
        };
        if data.len() as u64 > cap {
            return Err(Error::new(ErrorKind::Unsupported, format!("media {index} is over {} MiB, the most extracted", cap >> 20)));
        }
        let declared = clip.as_ref().and_then(|c| c.mime.clone());
        let name = clip.as_ref().and_then(|c| c.file.clone());
        let head = &data[..data.len().min(reader_core::media::MAX_SNIFF_BYTES)];
        if let Sniff::Denied(why) = sniff(head) {
            return Err(Error::new(ErrorKind::Unsupported, format!("media {index} is {why}, not media")));
        }
        let meta = MediaMeta::from(head, declared.as_deref(), name.as_deref(), data.len() as u64);
        w.write_all(&data).map_err(|e| Error::new(ErrorKind::Io, format!("writing media {index}: {e}")))?;
        Ok(meta)
    }

    fn stream_of<'a>(&'a self, obj: ObjectIdentifier, index: usize) -> Result<Stream<'a>> {
        self.pdf.xref().get::<Stream<'a>>(obj).ok_or_else(|| Error::new(ErrorKind::InvalidArgument, format!("media {index}: its stream is missing")))
    }

    /// A movie's play settings, from `/A` of the Movie dictionary (Table 296: settings, not an
    /// action) and its `/Poster`.
    fn movie_play(&self, mv: &Dict<'_>) -> Option<PlayParams> {
        let a = mv.get::<Dict<'_>>(b"A")?;
        let get = |k: &[u8]| a.get::<f64>(k).filter(|v| v.is_finite()).map(|v| v as f32);
        let mode = name(&a, b"Mode");
        Some(PlayParams {
            volume: get(b"Volume").map(|v| v.clamp(0.0, 1.0)),
            show_controls: a.get::<bool>(b"ShowControls"),
            fit: None,
            auto_play: None,
            repeat: mode.as_deref().map(|m| if m == "Repeat" { "Forever".into() } else { "Once".into() }),
            window: None,
        })
    }
}

/// The name alone for each media subtype.
fn kind_name(subtype: &str) -> &'static str {
    match subtype {
        "Movie" => "movie",
        "Sound" => "sound",
        "RichMedia" => "rich_media",
        "3D" => "3d",
        _ => "screen",
    }
}

/// The object id `key` refers to.
pub(crate) fn ref_id(d: &Dict<'_>, key: &[u8]) -> Option<ObjectIdentifier> {
    d.get_raw::<Dict<'_>>(key)?.as_obj_ref().map(ObjectIdentifier::from)
}

/// What starts an annotation: its `/A`, else the first `/AA` trigger (Table 194).
fn trigger_of(d: &Dict<'_>) -> String {
    if d.contains_key(b"A") {
        return "activate".into();
    }
    if let Some(aa) = d.get::<Dict<'_>>(b"AA") {
        for (k, t) in [(b"E".as_slice(), "enter"), (b"X", "exit"), (b"D", "down"), (b"U", "up"), (b"Fo", "focus"), (b"Bl", "blur"), (b"PO", "page_open"), (b"PC", "page_close"), (b"PV", "visible"), (b"PI", "invisible")] {
            if aa.contains_key(k) {
                return t.into();
            }
        }
    }
    "none".into()
}

/// A sound annotation's `/Sound` stream or dictionary.
fn sound_dict<'a>(d: &'a Dict<'a>) -> Option<Dict<'a>> {
    match d.get::<Object<'_>>(b"Sound")? {
        Object::Stream(s) => Some(s.dict().clone()),
        Object::Dict(x) => Some(x),
        _ => None,
    }
}

/// The sound's samples (Table 294), as parameters.
pub(crate) fn sound_params_of(d: &Dict<'_>) -> Option<SoundParams> {
    let rate = d.get::<f64>(b"R")?;
    if !(rate.is_finite() && (1.0..=192_000.0).contains(&rate)) {
        return None;
    }
    let channels = d.get::<f64>(b"C").unwrap_or(1.0);
    let bits = d.get::<f64>(b"B").unwrap_or(8.0);
    if !(channels.is_finite() && (1.0..=8.0).contains(&channels) && bits.is_finite() && matches!(bits as i64, 8 | 16)) {
        return None;
    }
    let encoding = d.get::<Name<'_>>(b"E").and_then(|n| SoundEncoding::from_name(&n)).unwrap_or_default();
    if matches!(encoding, SoundEncoding::MuLaw | SoundEncoding::ALaw) && bits as i64 != 8 {
        return None;
    }
    Some(SoundParams { rate: rate as u32, channels: channels as u8, bits: bits as u8, encoding })
}

/// A legacy sound's clip: its samples are a WAV after decoding, so its size is the stream's
/// frames at 16 bits a sample.
fn sound_clip(d: &Dict<'_>) -> Option<MediaClip> {
    let params = sound_params_of(d)?;
    let stored = d.get::<i64>(b"Length").filter(|n| *n >= 0).map(|n| n as u64);
    let size = stored.filter(|_| filters_of(d).is_empty()).map(|len| {
        let frame = params.frame_bytes().max(1) as u64;
        44 + len.div_ceil(frame) * params.channels as u64 * 2
    });
    Some(MediaClip {
        mime: Some("audio/wav".into()),
        name: text(d, b"Name"),
        file: None,
        key: None,
        embedded: true,
        external: false,
        form: false,
        shared: false,
        size,
        stored_bytes: stored,
        filters: filters_of(d),
        permissions: None,
        alt: None,
    })
}

fn sound_target(d: &Dict<'_>) -> ClipTarget {
    let Some(params) = sound_params_of(d) else { return ClipTarget::None };
    // The annotation's /Sound holds the stream, usually by reference: its dictionary's object
    // id is the stream's. A stream written inline has no object of its own to extract.
    d.obj_id().map(|id| ClipTarget::Sound { obj: id, params }).unwrap_or(ClipTarget::None)
}

/// Stream facts that need no decode: declared and stored size, filters, and `/P /TF`.
fn stream_facts(s: &Stream<'_>) -> (Option<u64>, Option<u64>, Vec<String>, Option<String>) {
    let d = s.dict();
    let size = d.get::<Dict<'_>>(b"Params").and_then(|p| p.get::<i64>(b"Size")).filter(|n| *n >= 0).map(|n| n as u64).or_else(|| d.get::<i64>(b"DL").filter(|n| *n >= 0).map(|n| n as u64));
    let stored = d.get::<i64>(b"Length").filter(|n| *n >= 0).map(|n| n as u64);
    let perms = d.get::<Dict<'_>>(b"P").and_then(|p| name(&p, b"TF"));
    (size, stored, filters_of(d), perms)
}

/// A stream's or clip dictionary's filters.
fn filters_of(d: &Dict<'_>) -> Vec<String> {
    match d.get::<Object<'_>>(b"Filter") {
        Some(Object::Name(n)) => vec![String::from_utf8_lossy(&n).into_owned()],
        Some(Object::Array(a)) => a.iter::<Name<'_>>().map(|n| String::from_utf8_lossy(&n).into_owned()).collect(),
        _ => Vec::new(),
    }
}

/// The `Assets` name tree of a RichMediaContent, inverted to key by object.
fn assets_by_id(insp: &Inspector, rmc: &Dict<'_>) -> HashMap<ObjectIdentifier, String> {
    let mut out = HashMap::new();
    let Some(tree) = rmc.get::<Dict<'_>>(b"Assets") else { return out };
    let mut seen = HashSet::new();
    insp.name_tree(&tree, 0, &mut seen, &mut |k, v| {
        if let Object::Dict(d) = v
            && let Some(id) = d.obj_id()
        {
            out.entry(id).or_insert_with(|| decode_text(&k));
        }
    });
    out
}

/// A rendition action's usable clip: its first `/MR` rendition's `/C`, or the first of an
/// `/SR` selector's renditions that has one (Tables 266, 271, 272).
pub(crate) fn rendition_clip(a: &Dict<'_>) -> Option<(MediaClip, ClipTarget)> {
    let mut seen = HashSet::new();
    rendition_of(a.get::<Object<'_>>(b"R")?, 0, &mut seen)
}

fn rendition_of(o: Object<'_>, depth: usize, seen: &mut HashSet<ObjectIdentifier>) -> Option<(MediaClip, ClipTarget)> {
    if depth > 8 {
        return None;
    }
    let d = match o {
        Object::Dict(d) => d,
        _ => return None,
    };
    if let Some(id) = d.obj_id()
        && !seen.insert(id)
    {
        return None;
    }
    match name(&d, b"S").as_deref() {
        Some("MR") => clip_dict(d.get::<Object<'_>>(b"C")?),
        Some("SR") => {
            for r in d.get::<Array<'_>>(b"R")?.iter::<Object<'_>>() {
                if let Some(found) = rendition_of(r, depth + 1, seen) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

/// A media clip dictionary (Table 273/274): `/D` is the data, a form XObject or a stream.
pub(crate) fn clip_dict(c: Object<'_>) -> Option<(MediaClip, ClipTarget)> {
    let d = match c {
        Object::Dict(d) => d,
        Object::Stream(s) => s.dict().clone(),
        _ => return None,
    };
    let mime = name(&d, b"CT");
    let cname = text(&d, b"N");
    let alt = d.get::<Array<'_>>(b"Alt").and_then(|a| a.iter::<PdfString<'_>>().next()).map(|s| decode_text(&s)).filter(|s| !s.is_empty());
    let perms = d.get::<Dict<'_>>(b"P").and_then(|p| name(&p, b"TF"));
    match d.get::<Object<'_>>(b"D") {
        Some(Object::Stream(s)) => {
            let form = name(s.dict(), b"Subtype").as_deref() == Some("Form");
            let (size, stored, filters, _) = stream_facts(&s);
            let clip = MediaClip {
                mime: mime.or_else(|| name(s.dict(), b"Subtype")),
                name: cname,
                file: None,
                key: None,
                embedded: !form,
                external: false,
                form,
                shared: false,
                size,
                stored_bytes: stored,
                filters,
                permissions: perms,
                alt,
            };
            let target = if form { ClipTarget::Form } else { ClipTarget::Stream { obj: s.obj_id() } };
            Some((clip, target))
        }
        Some(Object::Dict(spec)) => {
            // A file specification: the clip's name and MIME are in the clip, the data in /EF.
            let file = text(&spec, b"UF").or_else(|| text(&spec, b"F"));
            let stream = spec.get::<Dict<'_>>(b"EF").and_then(|ef| [b"UF".as_slice(), b"F", b"Unix", b"DOS", b"Mac"].iter().find_map(|k| ef.get::<Stream<'_>>(*k)));
            match stream {
                Some(s) => {
                    let (size, stored, filters, _) = stream_facts(&s);
                    let clip = MediaClip {
                        mime: mime.or_else(|| name(s.dict(), b"Subtype")),
                        name: cname.or_else(|| file.clone()),
                        file,
                        key: None,
                        embedded: true,
                        external: false,
                        form: false,
                        shared: false,
                        size,
                        stored_bytes: stored,
                        filters,
                        permissions: perms,
                        alt,
                    };
                    Some((clip, ClipTarget::Stream { obj: s.obj_id() }))
                }
                None => {
                    let clip = MediaClip { mime, name: cname.or_else(|| file.clone()), file, key: None, embedded: false, external: true, form: false, shared: false, size: None, stored_bytes: None, filters: vec![], permissions: perms, alt };
                    Some((clip, ClipTarget::External))
                }
            }
        }
        Some(Object::String(p)) => {
            let clip = MediaClip { mime, name: cname, file: Some(decode_text(&p)), key: None, embedded: false, external: true, form: false, shared: false, size: None, stored_bytes: None, filters: vec![], permissions: perms, alt };
            Some((clip, ClipTarget::External))
        }
        _ => {
            let clip = MediaClip { mime, name: cname, file: None, key: None, embedded: false, external: false, form: false, shared: false, size: None, stored_bytes: None, filters: vec![], permissions: perms, alt };
            Some((clip, ClipTarget::None))
        }
    }
}

/// A RichMediaSettings' presentation (Table 335), as play parameters.
fn richmedia_play(d: &Dict<'_>) -> Option<PlayParams> {
    let p = d.get::<Dict<'_>>(b"RichMediaSettings")?.get::<Dict<'_>>(b"Activation")?.get::<Dict<'_>>(b"Presentation")?;
    let style = name(&p, b"Style");
    let window = p.get::<Dict<'_>>(b"Window").map(|w| [w.get::<f32>(b"Width").unwrap_or(288.0), w.get::<f32>(b"Height").unwrap_or(216.0)]);
    Some(PlayParams { volume: None, show_controls: p.get::<Dict<'_>>(b"Toolbar").map(|t| !t.is_empty()), fit: style, auto_play: None, repeat: None, window })
}

/// A sound action's settings (Table 208) with its sound's parameters.
pub(crate) fn sound_action_info(a: &Dict<'_>, sound: &Dict<'_>) -> SoundInfo {
    let params = sound_params_of(sound);
    SoundInfo {
        rate: params.map(|p| p.rate),
        channels: params.map(|p| p.channels),
        bits: params.map(|p| p.bits),
        encoding: params.map(|p| p.encoding.name().to_string()),
        compression: name(sound, b"CO"),
        volume: a.get::<f64>(b"Volume").filter(|v| v.is_finite()).map(|v| v as f32),
        synchronous: a.get::<bool>(b"Synchronous"),
        repeat: a.get::<bool>(b"Repeat"),
        mix: a.get::<bool>(b"Mix"),
    }
}

/// A Movie Action's target and title (Table 209).
pub(crate) fn movie_action_target(a: &Dict<'_>) -> (Option<String>, Option<String>) {
    (ref_id(a, b"Annotation").map(id_str), text(a, b"T"))
}

/// A Movie Annotation's activation dictionary, decoded (Table 296).
pub(crate) fn movie_activation(a: &Dict<'_>) -> MoviePlay {
    MoviePlay {
        start: a.get::<f64>(b"Start").filter(|v| v.is_finite()).map(|v| v as f32),
        duration: a.get::<f64>(b"Duration").filter(|v| v.is_finite()).map(|v| v as f32),
        rate: a.get::<f64>(b"Rate").filter(|v| v.is_finite()).map(|v| v as f32),
        volume: a.get::<f64>(b"Volume").filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 1.0) as f32),
        show_controls: a.get::<bool>(b"ShowControls"),
        mode: name(a, b"Mode"),
        synchronous: a.get::<bool>(b"Synchronous"),
    }
}

/// Media Play Parameters (Table 280): volume as 0..1, controls, fit, autoplay, repeat, and a
/// floating window's size.
pub(crate) fn play_params(p: &Dict<'_>) -> PlayParams {
    let fit = p.get::<i64>(b"F").and_then(|n| match n {
        0 => Some("Meet"),
        1 => Some("Slice"),
        2 => Some("Fill"),
        3 => Some("Scroll"),
        4 => Some("Hidden"),
        5 => Some("PlayerDefault"),
        _ => None,
    });
    let repeat = match p.get::<Object<'_>>(b"RC") {
        Some(Object::Number(n)) => Some(if n.as_f64() == 0.0 { "Forever".into() } else { format!("{}", n.as_f64()) }),
        Some(Object::Name(n)) => Some(String::from_utf8_lossy(&n).into_owned()),
        _ => None,
    };
    PlayParams {
        volume: p.get::<f64>(b"V").filter(|v| v.is_finite()).map(|v| (v / 100.0).clamp(0.0, 1.0) as f32),
        show_controls: p.get::<bool>(b"C"),
        fit: fit.map(str::to_string),
        auto_play: p.get::<bool>(b"A"),
        repeat,
        window: p.get::<Dict<'_>>(b"W").map(|w| [w.get::<f32>(b"Width").unwrap_or(288.0), w.get::<f32>(b"Height").unwrap_or(216.0)]),
    }
}

/// A RichMediaExecute action's command arguments (Table 223), as text.
pub(crate) fn command_args(a: &Dict<'_>) -> Option<Vec<String>> {
    let args = a.get::<Array<'_>>(b"A")?;
    Some(args.raw_iter().take(64).map(|m| match m {
        MaybeRef::NotRef(Object::String(s)) => decode_text(&s),
        MaybeRef::NotRef(Object::Name(n)) => String::from_utf8_lossy(&n).into_owned(),
        MaybeRef::NotRef(Object::Number(n)) => {
            let v = n.as_f64();
            if v.fract() == 0.0 { format!("{}", v as i64) } else { format!("{v}") }
        }
        MaybeRef::NotRef(Object::Boolean(b)) => b.to_string(),
        _ => String::new(),
    }).filter(|s| !s.is_empty()).collect())
}