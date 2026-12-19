//! Engine-neutral media: what a page's `/Screen`, `/RichMedia`, `/Movie` and `/Sound`
//! annotations carry, how a clip's bytes are classified, and the permissions that decide
//! whether they may be spilled to a temporary file.
//!
//! This module holds no PDF parsing: `crate::hayro::media` reads dictionaries into these
//! types. Nothing here touches the network or a path the document names.

pub mod machine;
pub mod rendition;
pub mod stream;

use crate::error::{Error, ErrorKind, Result};
use crate::sound::SoundParams;
use std::sync::Arc;

pub use stream::{Backing, MediaStream};

/// An indirect object's number and generation, engine-neutral.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct ObjId {
    pub num: u32,
    pub generation: u16,
}

impl ObjId {
    pub fn new(num: u32, generation: u16) -> Self {
        Self { num, generation }
    }
}

impl std::fmt::Display for ObjId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.num, self.generation)
    }
}

/// The mechanism a page's media came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum MediaOrigin {
    /// `/Screen` + `/S /Rendition` (ISO 32000-1 §12.5.6.18, §12.6.4.13).
    Screen,
    /// `/RichMedia` (ISO 32000-2 §13.7; PDF 1.7 ExtensionLevel 3).
    RichMedia,
    /// `/Movie` (ISO 32000-1 §12.5.6.17, deprecated in 2.0).
    Movie,
    /// `/Sound` (ISO 32000-1 §12.5.6.16, deprecated in 2.0).
    Sound,
}

/// What a clip plays as. `ThreeD` is isolated on purpose: it is never handed to a player.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum MediaKind {
    Video,
    Audio,
    ThreeD,
    /// A container or mechanism that isn't played (Form XObjects, Flash, external files,
    /// remote URLs, damaged or over-size clips).
    Unsupported,
}

/// A clip's bytes may be spilled to a temporary file only as far as `/P /TF` allows
/// (ISO 32000-1 Table 275, ISO 32000-2 Table 286). Absent or unrecognised is `Never`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum TempFile {
    #[default]
    Never,
    Extract,
    Access,
    Always,
}

/// What the standard security handler says about its document, for `/P /TF` and copy
/// decisions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DocRights {
    pub encrypted: bool,
    /// Opened with the owner password (which lifts the restrictions it can).
    pub owner: bool,
    /// The `/P` bits, when the file is encrypted and they were read.
    pub permissions: Option<u32>,
}

impl DocRights {
    pub fn unrestricted(self) -> bool {
        !self.encrypted || self.owner
    }
    pub fn can_copy(self) -> bool {
        self.unrestricted() || self.permissions.is_some_and(|p| p & 16 != 0)
    }
    pub fn can_access(self) -> bool {
        self.unrestricted() || self.permissions.is_some_and(|p| p & 512 != 0)
    }
}

impl TempFile {
    /// Whether a clip with this permission may be written to a private temporary file.
    /// `TEMPNEVER` never may, even in an unencrypted document or one opened as its owner.
    /// An encrypted document whose `/P` wasn't read fails closed to `TEMPNEVER`.
    pub fn allows_temp_file(self, rights: DocRights) -> bool {
        match self {
            Self::Never => false,
            Self::Always => true,
            Self::Extract => rights.can_copy(),
            Self::Access => rights.can_copy() || rights.can_access(),
        }
    }
}

/// `/P /TF`'s name, and what a writer's unrecognised value means (never).
pub fn temp_file_from_name(name: &[u8]) -> TempFile {
    match name {
        b"TEMPEXTRACT" => TempFile::Extract,
        b"TEMPACCESS" => TempFile::Access,
        b"TEMPALWAYS" => TempFile::Always,
        _ => TempFile::Never,
    }
}

/// Where a clip's bytes would come from. Only `Embedded` and `LegacySound` can be opened.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum MediaSource {
    Embedded {
        obj: ObjId,
        filename: Option<String>,
        mime: Option<String>,
        size: Option<u64>,
    },
    ExternalUrl {
        uri: String,
        mime: Option<String>,
    },
    /// A path the document names. Reported, never opened, stat'ed or joined.
    ExternalFile {
        path: String,
    },
    LegacySound {
        obj: ObjId,
        params: SoundParams,
    },
    Unsupported {
        reason: String,
    },
}

impl MediaSource {
    pub fn obj(&self) -> Option<ObjId> {
        match self {
            Self::Embedded { obj, .. } | Self::LegacySound { obj, .. } => Some(*obj),
            _ => None,
        }
    }
    pub fn is_playable(&self) -> bool {
        matches!(self, Self::Embedded { .. } | Self::LegacySound { .. })
    }
}

/// `/F` of media play parameters (ISO 32000-1 Table 280 / ISO 32000-2 Table 291).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum MediaFit {
    Meet,
    Slice,
    Fill,
    Scroll,
    Hidden,
    #[default]
    PlayerDefault,
}

impl MediaFit {
    pub fn from_int(n: i64) -> Option<Self> {
        match n {
            0 => Some(Self::Meet),
            1 => Some(Self::Slice),
            2 => Some(Self::Fill),
            3 => Some(Self::Scroll),
            4 => Some(Self::Hidden),
            5 => Some(Self::PlayerDefault),
            _ => None,
        }
    }
}

/// `/RC`: 0 repeats forever, otherwise the number of iterations (fractions are legal).
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum MediaRepeat {
    Forever,
    Times(f32),
}

impl Default for MediaRepeat {
    fn default() -> Self {
        Self::Times(1.0)
    }
}

/// Play parameters, defaulted as the spec's (`/V 100`, `/C false`, `/F 5`, `/A true`,
/// `/RC 1`). No autoplay policy is applied here; that belongs to the player.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct MediaPlayParams {
    pub volume: f32,
    pub show_controls: bool,
    pub fit: MediaFit,
    pub auto_play: bool,
    pub repeat: MediaRepeat,
    /// A Movie Activation's `/Rate`: frames per second, 1 being normal speed.
    pub rate: f32,
    pub start_sec: Option<f64>,
    pub end_sec: Option<f64>,
    pub duration_sec: Option<f64>,
}

impl Default for MediaPlayParams {
    fn default() -> Self {
        Self { volume: 1.0, show_controls: false, fit: MediaFit::PlayerDefault, auto_play: true, repeat: MediaRepeat::Times(1.0), rate: 1.0, start_sec: None, end_sec: None, duration_sec: None }
    }
}

/// Where a clip plays (`/SP /W`, ISO 32000-1 Table 283 / ISO 32000-2 Table 294).
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(tag = "kind", rename_all = "snake_case"))]
pub enum MediaWindow {
    #[default]
    Inline,
    Floating {
        width: f32,
        height: f32,
        title: Option<String>,
    },
    Fullscreen,
    /// `/W 2`: no window of its own (an audio clip gets the app's audio bar).
    Hidden,
}

/// A media rendition: its clip, play and screen parameters.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct MediaRendition {
    pub source: MediaSource,
    pub kind: MediaKind,
    pub play: MediaPlayParams,
    pub window: MediaWindow,
    pub temp_file: TempFile,
}

/// A rendition action's `/OP` (ISO 32000-1 Table 214 / ISO 32000-2 Table 218).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum RenditionOp {
    /// 0: play, replacing an associated rendition, from its start.
    Play,
    Stop,
    Pause,
    Resume,
    /// 4: play unless one is associated (then resume what's paused, else do nothing).
    PlayOrResume,
}

impl RenditionOp {
    pub fn from_int(n: i64) -> Option<Self> {
        match n {
            0 => Some(Self::Play),
            1 => Some(Self::Stop),
            2 => Some(Self::Pause),
            3 => Some(Self::Resume),
            4 => Some(Self::PlayOrResume),
            _ => None,
        }
    }
}

/// A movie action's `/Operation` (ISO 32000-1 Table 209).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum MovieOp {
    Play,
    Stop,
    Pause,
    Resume,
}

/// Which annotation a rendition or RichMediaExecute action addresses. `Owner` is the action's
/// own annotation (`/AN` absent on a Screen's action).
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(tag = "kind", rename_all = "snake_case"))]
pub enum MediaTarget {
    Owner,
    Annot {
        obj: ObjId,
        /// The page the target's `/P` names, when it names one.
        page: Option<usize>,
        /// Its place in that page's `/Annots`, when it's there.
        index: Option<usize>,
    },
    /// A movie action that names its target by title (`/T`).
    Title(String),
}

/// One `/CMD /A` argument (ISO 32000-2 Table 223). Data, never script.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(untagged))]
pub enum RichMediaArg {
    String(String),
    Number(f64),
    Bool(bool),
}

/// A media action, decoded but never executed by the core.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(tag = "kind", rename_all = "snake_case"))]
pub enum MediaAction {
    /// `/S /Rendition`. `op: None` means `/OP` was absent (a scripted path): exposed for
    /// diagnosis and never played.
    Rendition {
        op: Option<RenditionOp>,
        target: MediaTarget,
        rendition: Option<Box<MediaRendition>>,
    },
    /// `/S /RichMediaExecute` (ISO 32000-2 §12.6.4.18).
    RichMediaExecute {
        target: MediaTarget,
        instance: Option<ObjId>,
        command: String,
        args: Vec<RichMediaArg>,
    },
    /// `/S /Movie` (ISO 32000-1 §12.6.4.9, ISO 32000-2 Table 213).
    Movie {
        target: MediaTarget,
        op: MovieOp,
        title: Option<String>,
    },
    /// `/S /Sound` (ISO 32000-1 §12.6.4.8, ISO 32000-2 Table 212).
    Sound {
        sound: ObjId,
        params: SoundParams,
        volume: f32,
        repeat: bool,
        mix: bool,
    },
}

/// One media annotation on a page. Dictionaries only: no stream is decoded to list it.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct PageMedia {
    pub page: usize,
    /// Its place in the page's `/Annots` (the editor's convention).
    pub index: usize,
    pub obj: ObjId,
    pub origin: MediaOrigin,
    pub kind: MediaKind,
    /// `[x0, y0, x1, y1]` in page space (y down, crop and rotation applied).
    pub rect: [f32; 4],
    pub title: Option<String>,
    pub source: MediaSource,
    pub play: MediaPlayParams,
    pub window: MediaWindow,
    pub temp_file: TempFile,
    /// The selected RichMedia instance, for `/TI`.
    pub instance: Option<ObjId>,
    /// The click action, when the annotation has one.
    pub activate: Option<Box<MediaAction>>,
    /// Hidden or NoView: it may still be an action's target, but takes no clicks.
    pub hidden: bool,
    /// `/F` bit 4: its on-screen size doesn't scale with zoom.
    pub no_zoom: bool,
    /// `/F` bit 5: it keeps its orientation on a rotated page.
    pub no_rotate: bool,
    /// The page's `/UserUnit`, applied to `rect`.
    pub user_unit: f32,
    /// It has a normal appearance (a poster the renderer already draws).
    pub poster: bool,
    /// Why it isn't playable, when it isn't.
    pub reason: Option<String>,
    /// The allowlisted legacy wrapper this was unwrapped from, when it was.
    pub wrapper: Option<String>,
    /// True for a mechanism PDF 2.0 defines; false for an unwrapped legacy wrapper.
    pub native: bool,
}

impl PageMedia {
    /// A playable audio or video clip (not 3D, not a Flash wrapper, not external).
    pub fn playable(&self) -> bool {
        self.kind != MediaKind::Unsupported && self.kind != MediaKind::ThreeD && self.source.is_playable()
    }
}

impl MediaAction {
    /// Whether this action itself carries a playable audio or video clip (a Sound action with a
    /// valid stream, or a Rendition action with a playable audio/video rendition).
    pub fn is_playable(&self) -> bool {
        match self {
            Self::Sound { .. } => true,
            Self::Rendition { op: Some(_), rendition: Some(r), .. } => {
                r.kind != MediaKind::Unsupported && r.kind != MediaKind::ThreeD && r.source.is_playable()
            }
            _ => false,
        }
    }
}

/// Per-tab / per-document audio indicator state shared by `media::machine`, the desktop/web tab
/// strip, `reader_core::tabs` (tablet tabs), and the C/JNI FFI (`READER_TAB_AUDIO_*`).
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum TabAudio {
    /// No audio is playing and the tab is not muted (no icon on the tab).
    #[default]
    None = 0,
    /// Audio is playing and the tab is not muted (speaker icon on the tab).
    Playing = 1,
    /// The tab is muted (crossed-out speaker icon on the tab, even while idle or paused).
    Muted = 2,
}

impl TabAudio {
    /// Shared tab-audio indicator rule: muted wins (stays crossed out even when idle/paused),
    /// otherwise playing shows the speaker icon, else none.
    pub const fn from_playback(playing: bool, muted: bool) -> Self {
        if muted {
            Self::Muted
        } else if playing {
            Self::Playing
        } else {
            Self::None
        }
    }

    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::None),
            1 => Some(Self::Playing),
            2 => Some(Self::Muted),
            _ => None,
        }
    }
}

/// The annotation subtypes that are media, never markup or notes.
pub const MEDIA_SUBTYPES: [&str; 5] = ["Screen", "RichMedia", "Movie", "Sound", "3D"];

/// Whether an annotation's `/Subtype` is media (which the notes and edit lists must skip).
pub fn is_media_subtype(subtype: &str) -> bool {
    MEDIA_SUBTYPES.contains(&subtype)
}

/// Whether a declared MIME type or filename extension is a 3D model (the hard isolation gate).
pub fn is_3d_type(mime: Option<&str>, name: Option<&str>) -> bool {
    let mime = mime.unwrap_or("").to_ascii_lowercase();
    if mime.starts_with("model/u3d") || mime.starts_with("model/prc") || mime.starts_with("model/step") {
        return true;
    }
    let ext = name.and_then(|n| n.rsplit_once('.')).map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    matches!(ext.as_str(), "u3d" | "prc" | "step" | "stp" | "ifc" | "x3d" | "3ds" | "dae")
}

/// What the first bytes of a clip say it is, independent of `/CT` and the filename.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaFormat {
    pub mime: &'static str,
    /// The extension handed to players that need one (no dot).
    pub extension: &'static str,
    pub kind: MediaKind,
}

/// The result of sniffing a clip's leading bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sniff {
    /// An allowlisted media container.
    Media(MediaFormat),
    /// Active or executable content: always refused, whatever the metadata says.
    Denied(&'static str),
    /// Nothing recognisable in the sampled bytes.
    Unknown,
}

/// Bytes sampled for sniffing.
pub const MAX_SNIFF_BYTES: usize = 64;

/// Media streams up to this many bytes may be read (a `/Sound` synthesised WAV included).
pub const MAX_MEDIA_BYTES: u64 = 256 << 20;

/// Compressed or encrypted streams at most this large are decoded into RAM; larger ones need
/// a spill file. Half on the browser, where the heap is smaller.
#[cfg(target_arch = "wasm32")]
pub const IN_MEMORY_CAP: usize = 32 << 20;
#[cfg(not(target_arch = "wasm32"))]
pub const IN_MEMORY_CAP: usize = 64 << 20;

/// Media annotations read on one page (the rest are ignored).
pub const MAX_MEDIA_PER_PAGE: usize = 64;
/// `/Next` chains walked past skipped actions.
pub const MAX_NEXT_DEPTH: usize = 8;
/// Selector renditions' nesting.
pub const MAX_SELECTOR_DEPTH: usize = 32;
/// Selector renditions and clip sections read for one choice.
pub const MAX_SELECTOR_NODES: usize = 1000;
/// A legacy RichMedia `/FlashVars` value (or stream) larger than this is refused, not cut.
pub const MAX_FLASHVARS_BYTES: usize = 64 << 10;
/// Entries read from one `/Assets` name tree.
pub const MAX_ASSETS: usize = 256;

fn starts(bytes: &[u8], sig: &[u8]) -> bool {
    bytes.len() >= sig.len() && &bytes[..sig.len()] == sig
}

fn ftyp_format(brand: &[u8]) -> MediaFormat {
    match brand {
        b"qt  " => MediaFormat { mime: "video/quicktime", extension: "mov", kind: MediaKind::Video },
        b"M4A " | b"M4B " => MediaFormat { mime: "audio/mp4", extension: "m4a", kind: MediaKind::Audio },
        b"M4V " => MediaFormat { mime: "video/mp4", extension: "m4v", kind: MediaKind::Video },
        b"3gp4" | b"3gp5" | b"3gp6" | b"3g2a" => MediaFormat { mime: "video/3gpp", extension: "3gp", kind: MediaKind::Video },
        b"heic" | b"heix" | b"mif1" => MediaFormat { mime: "image/heic", extension: "heic", kind: MediaKind::Unsupported },
        _ => MediaFormat { mime: "video/mp4", extension: "mp4", kind: MediaKind::Video },
    }
}

/// Classify a clip by its leading bytes (at most [`MAX_SNIFF_BYTES`]). The hard denylist wins
/// over everything: SWF, HTML/XML/SVG, PDF, ZIP, and native executables are never media.
pub fn sniff(bytes: &[u8]) -> Sniff {
    let mut b = &bytes[..bytes.len().min(MAX_SNIFF_BYTES)];
    // Markup often starts after a byte-order mark or a line of whitespace: look past both, so
    // a text file can't pass for media by where its first '<' sits.
    if starts(b, b"\xEF\xBB\xBF") {
        b = &b[3..];
    }
    while matches!(b.first(), Some(b' ' | b'\t' | b'\r' | b'\n' | 0x0C)) {
        b = &b[1..];
    }
    if b.is_empty() {
        return Sniff::Unknown;
    }
    // Active or executable content. `CWS`/`ZWS` are compressed SWF: refused on their magic,
    // never decompressed.
    if starts(b, b"FWS") || starts(b, b"CWS") || starts(b, b"ZWS") {
        return Sniff::Denied("Flash (SWF)");
    }
    if b[0] == b'<' {
        return Sniff::Denied("markup (HTML, XML or SVG)");
    }
    if starts(b, b"%PDF-") {
        return Sniff::Denied("a PDF");
    }
    if starts(b, b"PK\x03\x04") || starts(b, b"PK\x05\x06") {
        return Sniff::Denied("a ZIP archive");
    }
    if starts(b, b"MZ") {
        return Sniff::Denied("a Windows executable");
    }
    if starts(b, b"\x7fELF") {
        return Sniff::Denied("a native executable");
    }
    // Mach-O, both byte orders, thin and fat.
    if matches!(&b[..b.len().min(4)], [0xFE, 0xED, 0xFA, 0xCE] | [0xCE, 0xFA, 0xED, 0xFE] | [0xFE, 0xED, 0xFA, 0xCF] | [0xCF, 0xFA, 0xED, 0xFE] | [0xCA, 0xFE, 0xBA, 0xBE] | [0xBE, 0xBA, 0xFE, 0xCA]) {
        return Sniff::Denied("a Mach-O executable");
    }
    // An OLE compound file (a Windows installer or document, not media).
    if starts(b, b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1") {
        return Sniff::Denied("an OLE compound file");
    }

    if b.len() >= 12 && &b[4..8] == b"ftyp" {
        return Sniff::Media(ftyp_format(&b[8..12]));
    }
    if starts(b, b"moov") || starts(b, b"mdat") || starts(b, b"wide") || starts(b, b"free") {
        return Sniff::Media(MediaFormat { mime: "video/quicktime", extension: "mov", kind: MediaKind::Video });
    }
    if starts(b, b"\x1A\x45\xDF\xA3") {
        let head = &b[..b.len().min(1024)];
        return Sniff::Media(if head.windows(8).any(|w| w == b"matroska") {
            MediaFormat { mime: "video/x-matroska", extension: "mkv", kind: MediaKind::Video }
        } else {
            MediaFormat { mime: "video/webm", extension: "webm", kind: MediaKind::Video }
        });
    }
    if starts(b, b"OggS") {
        return Sniff::Media(MediaFormat { mime: "audio/ogg", extension: "ogg", kind: MediaKind::Audio });
    }
    if starts(b, b"RIFF") && b.len() >= 12 {
        match &b[8..12] {
            b"WAVE" => return Sniff::Media(MediaFormat { mime: "audio/wav", extension: "wav", kind: MediaKind::Audio }),
            b"AVI " => return Sniff::Media(MediaFormat { mime: "video/x-msvideo", extension: "avi", kind: MediaKind::Video }),
            _ => {}
        }
    }
    if starts(b, b"FORM") && b.len() >= 12 && (&b[8..12] == b"AIFF" || &b[8..12] == b"AIFC") {
        return Sniff::Media(MediaFormat { mime: "audio/aiff", extension: "aiff", kind: MediaKind::Audio });
    }
    if starts(b, b"fLaC") {
        return Sniff::Media(MediaFormat { mime: "audio/flac", extension: "flac", kind: MediaKind::Audio });
    }
    if starts(b, b"ID3") {
        return Sniff::Media(MediaFormat { mime: "audio/mpeg", extension: "mp3", kind: MediaKind::Audio });
    }
    if b.len() >= 2 && b[0] == 0xFF && b[1] & 0xE0 == 0xE0 {
        // ADTS AAC has layer bits 00; MPEG audio layers I-III have 01..11.
        if b[1] & 0xF6 == 0xF0 {
            return Sniff::Media(MediaFormat { mime: "audio/aac", extension: "aac", kind: MediaKind::Audio });
        }
        return Sniff::Media(MediaFormat { mime: "audio/mpeg", extension: "mp3", kind: MediaKind::Audio });
    }
    if starts(b, b"\x30\x26\xB2\x75\x8E\x66\xCF\x11") {
        return Sniff::Media(MediaFormat { mime: "video/x-ms-asf", extension: "wmv", kind: MediaKind::Video });
    }
    if starts(b, b"\x00\x00\x01\xBA") {
        return Sniff::Media(MediaFormat { mime: "video/mpeg", extension: "mpg", kind: MediaKind::Video });
    }
    // MPEG-TS: sync bytes 188 apart, in the bytes as they came, not the 64-byte sample: a lone
    // leading 'G' is any text ("GIF89a", "GET / HTTP/1.1"), so one sync byte proves nothing.
    if bytes.len() >= 377 && bytes[0] == 0x47 && bytes[188] == 0x47 && bytes[376] == 0x47 {
        return Sniff::Media(MediaFormat { mime: "video/mp2t", extension: "ts", kind: MediaKind::Video });
    }
    if starts(b, b"MThd") {
        return Sniff::Media(MediaFormat { mime: "audio/midi", extension: "mid", kind: MediaKind::Audio });
    }
    Sniff::Unknown
}

/// A declared MIME type that must never be honoured (active or executable content).
pub fn mime_is_denied(mime: &str) -> bool {
    let m = mime.trim().to_ascii_lowercase();
    let base = m.split(';').next().unwrap_or("").trim();
    matches!(base, "text/html" | "application/xhtml+xml" | "image/svg+xml" | "application/pdf" | "application/javascript" | "text/javascript" | "application/x-shockwave-flash" | "application/ecmascript" | "text/ecmascript")
}

/// A media MIME type from a declared name, for the fallback when sniffing finds nothing.
pub fn format_from_mime(mime: &str) -> Option<MediaFormat> {
    let m = mime.trim().to_ascii_lowercase();
    let base = m.split(';').next().unwrap_or("").trim();
    Some(match base {
        "audio/wav" | "audio/wave" | "audio/x-wav" | "audio/vnd.wave" => MediaFormat { mime: "audio/wav", extension: "wav", kind: MediaKind::Audio },
        "audio/mpeg" | "audio/mp3" | "audio/x-mp3" => MediaFormat { mime: "audio/mpeg", extension: "mp3", kind: MediaKind::Audio },
        "audio/mp4" | "audio/x-m4a" => MediaFormat { mime: "audio/mp4", extension: "m4a", kind: MediaKind::Audio },
        "audio/aac" => MediaFormat { mime: "audio/aac", extension: "aac", kind: MediaKind::Audio },
        "audio/ogg" => MediaFormat { mime: "audio/ogg", extension: "ogg", kind: MediaKind::Audio },
        "audio/flac" | "audio/x-flac" => MediaFormat { mime: "audio/flac", extension: "flac", kind: MediaKind::Audio },
        "audio/aiff" | "audio/x-aiff" => MediaFormat { mime: "audio/aiff", extension: "aiff", kind: MediaKind::Audio },
        "video/mp4" | "application/mp4" => MediaFormat { mime: "video/mp4", extension: "mp4", kind: MediaKind::Video },
        "video/quicktime" => MediaFormat { mime: "video/quicktime", extension: "mov", kind: MediaKind::Video },
        "video/x-m4v" => MediaFormat { mime: "video/mp4", extension: "m4v", kind: MediaKind::Video },
        "video/webm" => MediaFormat { mime: "video/webm", extension: "webm", kind: MediaKind::Video },
        "video/x-matroska" => MediaFormat { mime: "video/x-matroska", extension: "mkv", kind: MediaKind::Video },
        "video/ogg" => MediaFormat { mime: "video/ogg", extension: "ogv", kind: MediaKind::Video },
        "video/x-msvideo" | "video/avi" => MediaFormat { mime: "video/x-msvideo", extension: "avi", kind: MediaKind::Video },
        "video/x-ms-wmv" | "video/x-ms-asf" => MediaFormat { mime: "video/x-ms-asf", extension: "wmv", kind: MediaKind::Video },
        "video/mpeg" | "video/mpg" => MediaFormat { mime: "video/mpeg", extension: "mpg", kind: MediaKind::Video },
        _ => return None,
    })
}

/// A media format from a filename's extension (the last resort).
pub fn format_from_extension(name: &str) -> Option<MediaFormat> {
    let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
    format_from_mime(match ext.as_str() {
        "wav" => "audio/wav",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "ogg" | "oga" => "audio/ogg",
        "flac" => "audio/flac",
        "aif" | "aiff" => "audio/aiff",
        "mp4" => "video/mp4",
        "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "ogv" => "video/ogg",
        "avi" => "video/x-msvideo",
        "wmv" => "video/x-ms-wmv",
        "mpg" | "mpeg" => "video/mpeg",
        _ => return None,
    })
}

/// A filename safe to hand a filesystem: the document's own name reduced to a basename, with
/// no path separators, control characters, Windows device names or reserved characters, and
/// the extension the sniffed container needs. Never empty, at most 120 bytes.
pub fn safe_file_name(declared: Option<&str>, format: Option<MediaFormat>, fallback: &str) -> String {
    let base = declared.map(|n| n.rsplit(['/', '\\']).next().unwrap_or("")).unwrap_or("");
    let mut stem: String = base.chars().filter(|c| !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '\\' | '/')).collect();
    stem = stem.trim_matches(['.', ' ']).to_string();
    if stem.is_empty() || stem == "." || stem == ".." {
        stem = fallback.to_string();
    }
    let (mut name, ext) = match stem.rsplit_once('.') {
        Some((n, e)) if !n.is_empty() => (n.to_string(), Some(e.to_ascii_lowercase())),
        _ => (stem, None),
    };
    let ext = match (format, ext) {
        (Some(f), _) => f.extension.to_string(),
        (None, Some(e)) if !e.is_empty() && e.len() <= 8 && e.chars().all(|c| c.is_ascii_alphanumeric()) => e,
        _ => "bin".to_string(),
    };
    // Windows reserves the name before the *first* dot for every extension spelling, so
    // `CON.foo.bar` names the console just as `CON` does (the same rule as gotor::is_reserved).
    let devices = ["con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9"];
    let reserved = devices.contains(
        &name.split('.').next().unwrap_or(&name).trim_end_matches(' ').to_ascii_lowercase().as_str(),
    );
    // The cap counts bytes, not characters: truncate at a char boundary so `{name}.{ext}` (and
    // the `_` a device name needs) always fits, leaving room for the dot and extension.
    let budget = 120usize.saturating_sub(1 + ext.len() + usize::from(reserved));
    if name.len() > budget {
        let mut cut = budget;
        while cut > 0 && !name.is_char_boundary(cut) {
            cut -= 1;
        }
        name.truncate(cut);
    }
    if name.is_empty() {
        name = "clip".chars().take(budget).collect();
    }
    if reserved {
        name.insert(0, '_');
    }
    format!("{name}.{ext}")
}

/// A magic-byte and declared-metadata classification of a clip, for the UI and the CLI.
#[derive(Clone, Debug)]
pub struct MediaMeta {
    pub mime: String,
    pub extension: String,
    pub kind: MediaKind,
    pub size: u64,
}

impl MediaMeta {
    pub fn from(bytes: &[u8], _declared_mime: Option<&str>, _name: Option<&str>, size: u64) -> Self {
        let (mime, extension, kind) = match sniff(bytes) {
            Sniff::Media(f) => (f.mime.to_string(), f.extension.to_string(), f.kind),
            Sniff::Denied(_) => ("application/octet-stream".to_string(), "bin".to_string(), MediaKind::Unsupported),
            // Unrecognised leading bytes stay unrecognised: a declared `/CT` or filename is
            // writer-supplied data and must not turn arbitrary bytes into media.
            Sniff::Unknown => ("application/octet-stream".to_string(), "bin".to_string(), MediaKind::Unsupported),
        };
        Self { mime, extension, kind, size }
    }
}

/// A random-access source of a clip's bytes, as native and browser players read it.
pub trait MediaByteSource: Send + Sync + std::fmt::Debug {
    fn len(&self) -> u64;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Copy at most `dst.len()` bytes from `offset`; 0 at or past the end.
    fn read_at(&self, offset: u64, dst: &mut [u8]) -> usize;
    /// When the bytes are a window into the PDF's own buffer, its `(offset, len)`: a player
    /// that can map the file reads them with no copy at all.
    fn raw_pdf_span(&self) -> Option<(u64, u64)> {
        None
    }
    /// The bytes as one slice, when they are contiguous in memory (`None` for a spill file).
    fn as_slice(&self) -> Option<&[u8]> {
        None
    }
}

impl MediaByteSource for Arc<[u8]> {
    fn len(&self) -> u64 {
        (**self).len() as u64
    }
    fn read_at(&self, offset: u64, dst: &mut [u8]) -> usize {
        let Ok(off) = usize::try_from(offset) else { return 0 };
        let Some(src) = (**self).get(off..) else { return 0 };
        let n = src.len().min(dst.len());
        dst[..n].copy_from_slice(&src[..n]);
        n
    }
    fn as_slice(&self) -> Option<&[u8]> {
        Some(self)
    }
}

impl MediaByteSource for Vec<u8> {
    fn len(&self) -> u64 {
        self.len() as u64
    }
    fn read_at(&self, offset: u64, dst: &mut [u8]) -> usize {
        let Ok(off) = usize::try_from(offset) else { return 0 };
        let Some(src) = self.get(off..) else { return 0 };
        let n = src.len().min(dst.len());
        dst[..n].copy_from_slice(&src[..n]);
        n
    }
    fn as_slice(&self) -> Option<&[u8]> {
        Some(self)
    }
}

impl MediaByteSource for [u8] {
    fn len(&self) -> u64 {
        <[u8]>::len(self) as u64
    }
    fn read_at(&self, offset: u64, dst: &mut [u8]) -> usize {
        let Ok(off) = usize::try_from(offset) else { return 0 };
        let Some(src) = self.get(off..) else { return 0 };
        let n = src.len().min(dst.len());
        dst[..n].copy_from_slice(&src[..n]);
        n
    }
    fn as_slice(&self) -> Option<&[u8]> {
        Some(self)
    }
}

/// Read exactly `buf.len()` bytes at `offset`, or fail with what was missing.
pub fn read_exact_at(source: &dyn MediaByteSource, offset: u64, buf: &mut [u8]) -> Result<()> {
    let n = source.read_at(offset, buf);
    if n == buf.len() {
        Ok(())
    } else {
        Err(Error::new(ErrorKind::Io, format!("media stream ends at {} bytes, {} read from {offset}", source.len(), n)))
    }
}