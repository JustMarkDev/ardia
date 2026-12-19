//! Links: a page area that opens a URI, a place in this document, a named destination, another
//! file, or runs a named action. They're written as standard link annotations (`/Subtype /Link`)
//! with a `/Dest` or an action, so every reader follows them, and read back, changed and removed.
//! Page space throughout (points from the displayed page's top-left, y down), as everywhere in the
//! editor.

use super::annots;
use super::media_author;
use super::{EditDoc, PageGeom, real, rect_obj};
use crate::pdf::{Dict, Obj, Ref};
use crate::util::{decode_text, encode_text, invalid};
use kurbo::Point;
use reader_core::Result;
use std::sync::Arc;

/// How a viewer fits the target page when a link goes to it. The coordinates are page space
/// (points from the displayed page's top-left); writing converts them to PDF user space.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum DestFit {
    /// The page at `left`, `top` and `zoom` (1 is 100%); `None` leaves the viewer's own.
    XYZ {
        #[serde(default)]
        left: Option<f64>,
        #[serde(default)]
        top: Option<f64>,
        #[serde(default)]
        zoom: Option<f64>,
    },
    /// The whole page.
    #[default]
    Fit,
    /// The page's width fitted to the window, positioned at `top`.
    FitH {
        #[serde(default)]
        top: Option<f64>,
    },
    /// The page's height fitted to the window, positioned at `left`.
    FitV {
        #[serde(default)]
        left: Option<f64>,
    },
    /// A page-space rectangle fitted to the window.
    FitR { rect: [f64; 4] },
    /// The page's visible content fitted to the window.
    FitB,
}

/// What activating a link does.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum LinkTarget {
    /// Open a URI (`/A << /S /URI /URI (...) >>`).
    Uri(String),
    /// Go to a page of this document (0-based): `/Dest [ pageRef ... ]`.
    GoTo { page: usize, fit: DestFit },
    /// Go to a named destination (`/Dest (name)`).
    GoToNamed(String),
    /// Go to a place in another file (`/A << /S /GoToR /F (file) /D ... >>`); its `page` is
    /// 0-based, as PDF remote destinations number pages (ISO 32000-1 12.3.2.2), or its named
    /// destination.
    GoToR {
        file: String,
        #[serde(default)]
        page: Option<usize>,
        #[serde(default)]
        dest: Option<String>,
        #[serde(default)]
        new_window: Option<bool>,
    },
    /// Open another file (`/A << /S /Launch /F (file) >>`).
    Launch { file: String },
    /// Run a named action (`NextPage`, `PrevPage`, `FirstPage`, `LastPage`, `Print`...):
    /// `/A << /S /Named /N /<name> >>`.
    Named(String),
    /// Switch optional content groups (layers) on, off or toggle them
    /// (`/A << /S /SetOCGState /State [...] >>`).
    SetOcgState {
        ops: Vec<OcgStateOp>,
        #[serde(default = "default_true")]
        preserve_rb: bool,
    },
    /// Play a WAV file (`/A << /S /Sound /Sound ref >>`, Table 208). The file's samples become a
    /// `/Sound` stream each time the link is written.
    Sound {
        #[serde(with = "crate::util::b64_arc")]
        bytes: Arc<Vec<u8>>,
        /// `/Volume`, -1 to 1 (% of the default); left out at 1.
        #[serde(default)]
        volume: Option<f64>,
        /// `/Synchronous`: play before the viewer continues.
        #[serde(default)]
        synchronous: bool,
        /// `/Repeat`: play on every activation.
        #[serde(default)]
        repeat: bool,
        /// `/Mix`: play alongside other sounds.
        #[serde(default)]
        mix: bool,
    },
    /// A `/Sound` action over a stream that's already in the document (read back from a link,
    /// so changing its area or border keeps its samples).
    SoundRef {
        sound: Ref,
        #[serde(default)]
        volume: Option<f64>,
        #[serde(default)]
        synchronous: bool,
        #[serde(default)]
        repeat: bool,
        #[serde(default)]
        mix: bool,
    },
    /// Run a rendition action on an existing `/Screen` annotation (`/A << /S /Rendition >>`).
    Rendition {
        screen: Ref,
        /// `/OP`: 0 play, 1 stop, 2 pause, 3 resume, 4 play or resume.
        #[serde(default)]
        op: i32,
    },
    /// An audio file the link plays through a hidden `/Screen` + rendition made beside it.
    RenditionAudio {
        file_name: String,
        #[serde(with = "crate::util::b64_arc")]
        bytes: Arc<Vec<u8>>,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        op: i32,
        #[serde(default)]
        show_controls: bool,
        #[serde(default)]
        volume: Option<f64>,
        #[serde(default)]
        repeat: bool,
    },
}

/// Switch layers: each step names the groups it turns on, off or toggles, and steps run left to
/// right (`/State`, ISO 32000-1 12.6.4.12 Table 216).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OcgStateOp {
    On(Vec<Ref>),
    Off(Vec<Ref>),
    Toggle(Vec<Ref>),
}

impl OcgStateOp {
    fn refs(&self) -> &[Ref] {
        match self {
            Self::On(v) | Self::Off(v) | Self::Toggle(v) => v,
        }
    }

    /// Its name in `/State` (`/ON`, `/OFF`, `/Toggle`).
    fn name(&self) -> &'static [u8] {
        match self {
            Self::On(_) => b"ON",
            Self::Off(_) => b"OFF",
            Self::Toggle(_) => b"Toggle",
        }
    }

    /// Its name in a report (`on`, `off`, `toggle`).
    fn view_op(&self) -> &'static str {
        match self {
            Self::On(_) => "on",
            Self::Off(_) => "off",
            Self::Toggle(_) => "toggle",
        }
    }
}

fn default_true() -> bool {
    true
}

/// A link to add or change: its page-space area (top-left origin, y down) and what it does.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LinkSpec {
    pub rect: [f64; 4],
    pub target: LinkTarget,
    /// The border's width in points (`/Border [0 0 w]`, `/BS << /W w >>`); 0 draws none.
    #[serde(default)]
    pub border_width: f64,
    /// RGB 0..1 (`/C`), when the border is drawn in a colour of its own.
    #[serde(default)]
    pub border_color: Option<[f64; 3]>,
    /// How a press shows: `none`, `invert`, `outline` or `push` (`/H`).
    #[serde(default)]
    pub highlight: Option<String>,
    /// A layer the link belongs to (`/OC`).
    #[serde(default)]
    pub ocg: Option<Ref>,
}

impl LinkSpec {
    /// A link over `rect` (page space) to `target`, with no visible border (as readers draw
    /// links in a page's own style).
    pub fn new(rect: [f64; 4], target: LinkTarget) -> LinkSpec {
        LinkSpec { rect, target, border_width: 0.0, border_color: None, highlight: None, ocg: None }
    }
}

/// A link as the editor reads it back, for reports.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct LinkView {
    #[serde(skip)]
    pub annot: Ref,
    /// Its area in page space.
    pub rect: [f64; 4],
    /// `uri`, `goto`, `goto_named`, `goto_remote`, `launch`, `named` or `none`.
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uri: Option<String>,
    /// The target page of this document, 1-based (`target_page`: not the page the link is on).
    #[serde(rename = "target_page", skip_serializing_if = "Option::is_none")]
    pub page: Option<usize>,
    /// The named destination, or the remote destination's name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dest: Option<String>,
    /// The other file, for `goto_remote` and `launch`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// The named action.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub highlight: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border_width: Option<f64>,
    /// A `set_ocg_state` link's steps, left to right.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ocg_state: Option<Vec<OcgStateStepView>>,
    /// A `set_ocg_state` link's `/PreserveRB`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preserve_rb: Option<bool>,
}

/// One step of a link's layer switch, as `links` reports it.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct OcgStateStepView {
    /// `on`, `off` or `toggle`.
    pub op: String,
    /// Each group's `/Name`, or its id (`"12 0"`) when it has none.
    pub layers: Vec<String>,
}

/// A rectangle made non-empty and ordered top-left to bottom-right.
fn checked(r: [f64; 4]) -> Result<[f64; 4]> {
    if !r.iter().all(|v| v.is_finite()) {
        return Err(invalid("a link's area needs finite coordinates"));
    }
    let r = [r[0].min(r[2]), r[1].min(r[3]), r[0].max(r[2]), r[1].max(r[3])];
    if r[2] - r[0] < 0.01 || r[3] - r[1] < 0.01 {
        return Err(invalid("a link's area is empty: give x,y,w,h with a positive size"));
    }
    Ok(r)
}

/// The file a file specification names. `/F` may itself be a dictionary (a full file spec with
/// `/UF`, the platform names and an embedded-file reference); reading only a string lost the name.
fn read_file_spec_name(d: &EditDoc, obj: Option<Obj>) -> Option<String> {
    let string = |v: Obj| match v {
        Obj::Str(s) => Some(decode_text(&s)),
        _ => None,
    };
    match obj? {
        Obj::Str(s) => Some(decode_text(&s)),
        Obj::Dict(spec) => [b"UF".as_slice(), b"F", b"Unix", b"Mac", b"DOS"].iter().find_map(|k| d.dget(&spec, k).and_then(string)),
        _ => None,
    }
}

fn action(s: &[u8]) -> Dict {
    let mut a = Dict::new();
    a.set("Type", Obj::name(b"Action"));
    a.set("S", Obj::name(s));
    a
}

/// `[ pageRef /XYZ left top zoom ]` and the other fits, coordinates converted from page space to
/// the page's user space. Fails when `page` isn't in the document.
pub fn dest_array(d: &EditDoc, page: usize, fit: &DestFit) -> Result<Obj> {
    let pr = d.page(page)?;
    let g = PageGeom::of(d, pr);
    let inv = g.to_page().inverse();
    let at = |p: [f64; 2]| {
        let q = inv * Point::new(p[0], p[1]);
        [q.x, q.y]
    };
    let mut a = vec![Obj::Ref(pr)];
    match fit {
        DestFit::XYZ { left, top, zoom } => {
            a.push(Obj::name(b"XYZ"));
            let x = left.map_or(Obj::Null, |v| real(at([v, top.unwrap_or(0.0)])[0]));
            let y = top.map_or(Obj::Null, |v| real(at([left.unwrap_or(0.0), v])[1]));
            a.push(x);
            a.push(y);
            a.push(zoom.filter(|z| *z > 0.0).map_or(Obj::Null, real));
        }
        DestFit::Fit => a.push(Obj::name(b"Fit")),
        DestFit::FitH { top } => {
            a.push(Obj::name(b"FitH"));
            a.push(top.map_or(Obj::Null, |v| real(at([0.0, v])[1])));
        }
        DestFit::FitV { left } => {
            a.push(Obj::name(b"FitV"));
            a.push(left.map_or(Obj::Null, |v| real(at([v, 0.0])[0])));
        }
        DestFit::FitR { rect } => {
            let r = g.user_rect(checked(*rect)?);
            a.push(Obj::name(b"FitR"));
            a.extend([r[0], r[1], r[2], r[3]].map(real));
        }
        DestFit::FitB => a.push(Obj::name(b"FitB")),
    }
    Ok(Obj::Array(a))
}

/// The `/Dest` or action for `target`, set on `dict` (its old one already removed). A sound or
/// rendition target writes objects of its own (a `/Sound` stream, a hidden Screen), so this
/// needs the document and the page the link is on.
fn put_target(d: &mut EditDoc, page: usize, dict: &mut Dict, target: &LinkTarget) -> Result<()> {
    match target {
        LinkTarget::Uri(u) => {
            let mut a = action(b"URI");
            a.set("URI", Obj::Str(u.as_bytes().to_vec()));
            dict.set("A", Obj::Dict(a));
        }
        LinkTarget::GoTo { page, fit } => dict.set("Dest", dest_array(d, *page, fit)?),
        LinkTarget::GoToNamed(name) => dict.set("Dest", Obj::Str(encode_text(name))),
        LinkTarget::GoToR { file, page, dest, new_window } => {
            let mut a = action(b"GoToR");
            a.set("F", Obj::Str(encode_text(file)));
            match (dest, page) {
                (Some(name), _) => a.set("D", Obj::Str(encode_text(name))),
                (None, Some(p)) => a.set("D", Obj::Array(vec![Obj::Int(*p as i64), Obj::name(b"Fit")])),
                (None, None) => a.set("D", Obj::Array(vec![Obj::Int(0), Obj::name(b"Fit")])),
            }
            if let Some(w) = new_window {
                a.set("NewWindow", Obj::Bool(*w));
            }
            dict.set("A", Obj::Dict(a));
        }
        LinkTarget::Launch { file } => {
            let mut a = action(b"Launch");
            a.set("F", Obj::Str(encode_text(file)));
            dict.set("A", Obj::Dict(a));
        }
        LinkTarget::Named(name) => {
            let mut a = action(b"Named");
            a.set("N", Obj::name(name.as_bytes()));
            dict.set("A", Obj::Dict(a));
        }
        LinkTarget::SetOcgState { ops, preserve_rb } => {
            if ops.iter().all(|op| op.refs().is_empty()) {
                return Err(invalid("a layer-switch link needs at least one layer: --layer-on, --layer-off or --layer-toggle"));
            }
            let mut state = Vec::new();
            for op in ops.iter().filter(|op| !op.refs().is_empty()) {
                for r in op.refs() {
                    if d.get_dict(*r).is_none() {
                        return Err(invalid(format!("the link switches layer {} {}, which isn't in the document", r.num, r.gn)));
                    }
                }
                state.push(Obj::name(op.name()));
                state.extend(op.refs().iter().map(|r| Obj::Ref(*r)));
            }
            let mut a = action(b"SetOCGState");
            a.set("State", Obj::Array(state));
            // ISO 32000-1's default is true; written either way so an edit says what it means.
            a.set("PreserveRB", Obj::Bool(*preserve_rb));
            dict.set("A", Obj::Dict(a));
        }
        LinkTarget::Sound { bytes, volume, synchronous, repeat, mix } => {
            let sound = media_author::write_sound_stream(d, bytes)?;
            let mut a = action(b"Sound");
            a.set("Sound", Obj::Ref(sound));
            put_sound_settings(&mut a, *volume, *synchronous, *repeat, *mix);
            dict.set("A", Obj::Dict(a));
        }
        LinkTarget::SoundRef { sound, volume, synchronous, repeat, mix } => {
            let mut a = action(b"Sound");
            a.set("Sound", Obj::Ref(*sound));
            put_sound_settings(&mut a, *volume, *synchronous, *repeat, *mix);
            dict.set("A", Obj::Dict(a));
        }
        LinkTarget::Rendition { screen, op } => {
            if !(0..=4).contains(op) {
                return Err(invalid("a rendition's op is 0 (play), 1 (stop), 2 (pause), 3 (resume) or 4 (play or resume)"));
            }
            let rend = screen_rendition(d, *screen)?;
            let mut a = action(b"Rendition");
            a.set("OP", Obj::Int(*op as i64));
            a.set("AN", Obj::Ref(*screen));
            a.set("R", Obj::Ref(rend));
            dict.set("A", Obj::Dict(a));
        }
        LinkTarget::RenditionAudio { file_name, bytes, title, op, show_controls, volume, repeat } => {
            if !(0..=4).contains(op) {
                return Err(invalid("a rendition's op is 0 (play), 1 (stop), 2 (pause), 3 (resume) or 4 (play or resume)"));
            }
            let spec = media_author::ScreenMediaSpec {
                page,
                // A hidden screen needs a box to exist in; it is never drawn.
                rect: [2.0, 2.0, 3.0, 3.0],
                file_name: file_name.clone(),
                bytes: bytes.clone(),
                title: title.clone().or_else(|| Some(file_name.clone())),
                hidden: true,
                show_controls: *show_controls,
                volume: *volume,
                repeat: *repeat,
                auto_play: false,
                ocg: None,
                poster: None,
            };
            let screen = media_author::add_screen_media(d, &spec)?;
            let rend = screen_rendition(d, screen)?;
            let mut a = action(b"Rendition");
            a.set("OP", Obj::Int(*op as i64));
            a.set("AN", Obj::Ref(screen));
            a.set("R", Obj::Ref(rend));
            dict.set("A", Obj::Dict(a));
        }
    }
    Ok(())
}

/// A `/SetOCGState` action's `/State`: operation names each followed by the groups they apply
/// to (a flat array; a nested array is read too).
fn read_state(d: &EditDoc, act: &Dict) -> Vec<OcgStateOp> {
    fn push(ops: &mut [OcgStateOp], r: Ref) {
        match ops.last_mut() {
            Some(OcgStateOp::On(v)) | Some(OcgStateOp::Off(v)) | Some(OcgStateOp::Toggle(v)) => v.push(r),
            None => {}
        }
    }
    fn walk(ops: &mut Vec<OcgStateOp>, items: &[Obj]) {
        for item in items {
            match item {
                Obj::Name(n) => match n.as_slice() {
                    b"ON" => ops.push(OcgStateOp::On(Vec::new())),
                    b"OFF" => ops.push(OcgStateOp::Off(Vec::new())),
                    b"Toggle" => ops.push(OcgStateOp::Toggle(Vec::new())),
                    _ => {}
                },
                Obj::Ref(r) => push(ops, *r),
                Obj::Array(inner) => walk(ops, inner),
                _ => {}
            }
        }
    }
    let mut ops = Vec::new();
    if let Some(Obj::Array(items)) = d.dget(act, b"State") {
        walk(&mut ops, &items);
    }
    ops.retain(|op| !op.refs().is_empty());
    ops
}

/// A group's `/Name`, or its id when it has none.
fn ocg_name(d: &EditDoc, r: Ref) -> String {
    match d.get_dict(r).and_then(|g| d.dget(&g, b"Name")) {
        Some(Obj::Str(s)) => decode_text(&s),
        _ => format!("{} {}", r.num, r.gn),
    }
}

/// `/Volume`, `/Synchronous`, `/Repeat` and `/Mix` of a Sound action (Table 208).
fn put_sound_settings(a: &mut Dict, volume: Option<f64>, synchronous: bool, repeat: bool, mix: bool) {
    if let Some(v) = volume {
        a.set("Volume", real(v.clamp(-1.0, 1.0)));
    }
    if synchronous {
        a.set("Synchronous", Obj::Bool(true));
    }
    if repeat {
        a.set("Repeat", Obj::Bool(true));
    }
    if mix {
        a.set("Mix", Obj::Bool(true));
    }
}

/// The rendition a Screen annotation's own `/A` names, refusing anything else.
fn screen_rendition(d: &EditDoc, screen: Ref) -> Result<Ref> {
    let a = d.get_dict(screen).ok_or_else(|| invalid(format!("there is no object {} {}", screen.num, screen.gn)))?;
    if a.name(b"Subtype") != Some(b"Screen") {
        return Err(invalid(format!("annotation {} is not a screen", screen.num)));
    }
    let action = match a.get(b"A") {
        Some(Obj::Ref(r)) => d.get_dict(*r),
        Some(Obj::Dict(x)) => Some(x.clone()),
        _ => None,
    }
    .ok_or_else(|| invalid(format!("screen {} has no action", screen.num)))?;
    if action.name(b"S") != Some(b"Rendition") {
        return Err(invalid(format!("screen {} does not run a rendition", screen.num)));
    }
    action.get(b"R").and_then(|o| o.as_ref()).ok_or_else(|| invalid(format!("screen {} names no rendition", screen.num)))
}
/// `/H`'s value for a highlight name (`none`, `invert`, `outline`, `push`, or the letter).
fn highlight_name(s: &str) -> Option<&'static [u8]> {
    Some(match s.to_ascii_lowercase().as_str() {
        "n" | "none" => b"N",
        "i" | "invert" => b"I",
        "o" | "outline" => b"O",
        "p" | "push" => b"P",
        _ => return None,
    })
}

/// The border, colour, highlight and layer (`/Border`, `/BS`, `/C`, `/H`, `/OC`).
fn put_style(spec: &LinkSpec, dict: &mut Dict) -> Result<()> {
    if !spec.border_width.is_finite() || spec.border_width < 0.0 {
        return Err(invalid("a link's border width is a number of points, 0 or more"));
    }
    let w = real(spec.border_width.clamp(0.0, 48.0));
    dict.set("Border", Obj::Array(vec![real(0.0), real(0.0), w.clone()]));
    let mut bs = Dict::new();
    bs.set("W", w);
    bs.set("S", Obj::name(b"S"));
    dict.set("BS", Obj::Dict(bs));
    match spec.border_color.map(|c| c.map(|v| v.clamp(0.0, 1.0))) {
        Some(c) => dict.set("C", Obj::Array(c.iter().map(|v| real(*v)).collect())),
        None => {
            dict.remove(b"C");
        }
    }
    match spec.highlight.as_deref().map(highlight_name) {
        Some(Some(h)) => dict.set("H", Obj::name(h)),
        Some(None) => return Err(invalid(format!("no highlight {:?}: none, invert, outline or push", spec.highlight.as_deref().unwrap_or("")))),
        None => {
            dict.remove(b"H");
        }
    }
    match spec.ocg {
        Some(r) => dict.set("OC", Obj::Ref(r)),
        None => {
            dict.remove(b"OC");
        }
    }
    Ok(())
}

/// Add a link to page `page` (0-based). Returns it.
pub fn add(d: &mut EditDoc, page: usize, spec: &LinkSpec) -> Result<Ref> {
    let pr = d.page(page)?;
    let rect = PageGeom::of(d, pr).user_rect(checked(spec.rect)?);
    let mut a = Dict::new();
    a.set("Type", Obj::name(b"Annot"));
    a.set("Subtype", Obj::name(b"Link"));
    a.set("Rect", rect_obj(rect));
    a.set("P", Obj::Ref(pr));
    a.set("F", Obj::Int(4));
    let (id, _) = annots::stamp();
    a.set("NM", Obj::Str(encode_text(&id)));
    put_style(spec, &mut a)?;
    put_target(d, page, &mut a, &spec.target)?;
    let r = d.add(Obj::Dict(a));
    annots::append(d, pr, r)?;
    Ok(r)
}

/// Whether `annot` is a `/Link` on page `page` (0-based).
fn is_link_on(d: &EditDoc, page: usize, annot: Ref) -> Result<()> {
    d.page(page)?;
    if annots::place(d, page, annot).is_none() {
        return Err(invalid(format!("that link isn't on page {}", page + 1)));
    }
    let a = d.get_dict(annot).ok_or_else(|| invalid("link object missing"))?;
    if a.name(b"Subtype") != Some(b"Link") {
        return Err(invalid(format!("annotation {} on page {} isn't a link", annot.num, page + 1)));
    }
    Ok(())
}

/// Change link `annot` on page `page` to `spec`: its area and what it does (its name, flags and
/// layer stay).
pub fn edit(d: &mut EditDoc, page: usize, annot: Ref, spec: &LinkSpec) -> Result<()> {
    is_link_on(d, page, annot)?;
    let pr = d.page(page)?;
    let mut a = d.get_dict(annot).ok_or_else(|| invalid("link object missing"))?;
    a.remove(b"A");
    a.remove(b"Dest");
    a.set("Rect", rect_obj(PageGeom::of(d, pr).user_rect(checked(spec.rect)?)));
    a.set("P", Obj::Ref(pr));
    if !a.has(b"F") {
        a.set("F", Obj::Int(4));
    }
    put_style(spec, &mut a)?;
    put_target(d, page, &mut a, &spec.target)?;
    d.set(annot, Obj::Dict(a));
    Ok(())
}

/// Remove links from their pages (0-based page, object). Fails on one that isn't a link there.
pub fn delete(d: &mut EditDoc, items: &[(usize, Ref)]) -> Result<usize> {
    for &(page, annot) in items {
        is_link_on(d, page, annot)?;
    }
    for &(page, annot) in items {
        let pr = d.page(page)?;
        let (holder, mut list) = annots::annots_on(d, pr);
        list.retain(|o| o.as_ref() != Some(annot));
        annots::set_annots_on(d, pr, holder, list)?;
    }
    Ok(items.len())
}

/// The page's links as the editor reads them back.
pub fn list(d: &EditDoc, page: usize) -> Result<Vec<LinkView>> {
    let pr = d.page(page)?;
    let g = PageGeom::of(d, pr);
    let pages = d.pages();
    let mut out = Vec::new();
    for o in annots::annots_on(d, pr).1 {
        let Obj::Ref(r) = o else { continue };
        let Some(a) = d.get_dict(r) else { continue };
        if a.name(b"Subtype") != Some(b"Link") {
            continue;
        }
        let rect = a.get(b"Rect").and_then(|x| super::rect_of(d, x)).map(|x| annots::page_rect(&g, x)).unwrap_or_default();
        let mut v = LinkView { annot: r, rect, kind: "none".into(), uri: None, page: None, dest: None, file: None, name: None, highlight: None, border_width: None, ocg_state: None, preserve_rb: None };
        v.highlight = a.name(b"H").map(|h| match h {
            b"I" => "invert",
            b"O" => "outline",
            b"P" => "push",
            _ => "none",
        }.to_string());
        v.border_width = d
            .dget(&a, b"BS")
            .and_then(|b| b.as_dict().and_then(|b| d.dget(b, b"W")))
            .and_then(|w| w.as_f64())
            .or_else(|| d.dget(&a, b"Border").and_then(|b| b.as_array().and_then(|x| x.get(2)).and_then(|w| d.resolve(w).as_f64())));
        match (d.dget(&a, b"A"), d.dget(&a, b"Dest")) {
            (Some(Obj::Dict(act)), _) => {
                let s = act.name(b"S").map(|n| String::from_utf8_lossy(n).into_owned()).unwrap_or_default();
                v.kind = match s.as_str() {
                    "URI" => "uri".into(),
                    "GoTo" => "goto".into(),
                    "GoToR" | "GoToE" => "goto_remote".into(),
                    "Launch" => "launch".into(),
                    "Named" => "named".into(),
                    "SetOCGState" => "set_ocg_state".into(),
                    other => other.to_lowercase(),
                };
                if s == "SetOCGState" {
                    v.ocg_state = Some(
                        read_state(d, &act)
                            .iter()
                            .map(|op| OcgStateStepView { op: op.view_op().into(), layers: op.refs().iter().map(|r| ocg_name(d, *r)).collect() })
                            .collect(),
                    );
                    v.preserve_rb = Some(match d.dget(&act, b"PreserveRB") {
                        Some(Obj::Bool(b)) => b,
                        _ => true,
                    });
                }
                if let Some(Obj::Str(u)) = d.dget(&act, b"URI") {
                    v.uri = Some(String::from_utf8_lossy(&u).into_owned());
                }
                v.file = read_file_spec_name(d, d.dget(&act, b"F"));
                v.name = act.name(b"N").map(|n| String::from_utf8_lossy(n).into_owned());
                if let Some(dest) = d.dget(&act, b"D") {
                    read_dest(d, &pages, &dest, &mut v);
                }
            }
            (_, Some(dest)) => read_dest(d, &pages, &dest, &mut v),
            _ => {}
        }
        out.push(v);
    }
    Ok(out)
}

fn read_dest(_d: &EditDoc, pages: &[Ref], dest: &Obj, v: &mut LinkView) {
    match dest {
        Obj::Array(a) => {
            if let Some(page) = a.first().and_then(|x| x.as_ref()).and_then(|r| pages.iter().position(|p| *p == r)) {
                if v.kind == "none" {
                    v.kind = "goto".into();
                }
                v.page = Some(page + 1);
            }
        }
        Obj::Str(s) => {
            if v.kind == "none" {
                v.kind = "goto_named".into();
            }
            v.dest = Some(crate::util::decode_text(s));
        }
        Obj::Name(n) => {
            if v.kind == "none" {
                v.kind = "goto_named".into();
            }
            v.dest = Some(String::from_utf8_lossy(n).into_owned());
        }
        // A remote destination's first number is a 0-based page (ISO 32000-1 12.3.2.2); reports
        // show pages 1-based, as everywhere in the CLI and the tools.
        Obj::Int(i) => v.page = Some((*i).max(0) as usize + 1),
        _ => {}
    }
}
/// The link `annot` on page `page` as a spec: what `link edit` changes field by field.
pub fn spec_of(d: &EditDoc, page: usize, annot: Ref) -> Result<LinkSpec> {
    is_link_on(d, page, annot)?;
    let pr = d.page(page)?;
    let g = PageGeom::of(d, pr);
    let a = d.get_dict(annot).ok_or_else(|| invalid("link object missing"))?;
    let rect = a.get(b"Rect").and_then(|x| super::rect_of(d, x)).map(|x| annots::page_rect(&g, x)).unwrap_or([0.0, 0.0, 1.0, 1.0]);
    let pages = d.pages();
    let target = match (d.dget(&a, b"A"), d.dget(&a, b"Dest")) {
        (Some(Obj::Dict(act)), _) => match act.name(b"S").unwrap_or(b"") {
            b"URI" => LinkTarget::Uri(match d.dget(&act, b"URI") {
                Some(Obj::Str(u)) => String::from_utf8_lossy(&u).into_owned(),
                _ => String::new(),
            }),
            b"GoTo" => dest_target(d, &g, &pages, d.dget(&act, b"D"))?,
            b"GoToR" => {
                let file = read_file_spec_name(d, d.dget(&act, b"F")).unwrap_or_default();
                let (page, dest) = match d.dget(&act, b"D") {
                    Some(Obj::Array(x)) => (x.first().and_then(|v| d.resolve(v).as_f64()).map(|p| p.max(0.0) as usize), None),
                    Some(Obj::Str(s)) => (None, Some(crate::util::decode_text(&s))),
                    Some(Obj::Name(n)) => (None, Some(String::from_utf8_lossy(&n).into_owned())),
                    _ => (None, None),
                };
                LinkTarget::GoToR { file, page, dest, new_window: match d.dget(&act, b"NewWindow") {
                    Some(Obj::Bool(b)) => Some(b),
                    _ => None,
                } }
            }
            b"Launch" => LinkTarget::Launch { file: read_file_spec_name(d, d.dget(&act, b"F")).unwrap_or_default() },
            b"Named" => LinkTarget::Named(act.name(b"N").map(|n| String::from_utf8_lossy(n).into_owned()).unwrap_or_default()),
            b"SetOCGState" => LinkTarget::SetOcgState {
                ops: read_state(d, &act),
                preserve_rb: match d.dget(&act, b"PreserveRB") {
                    Some(Obj::Bool(b)) => b,
                    _ => true,
                },
            },
            // The samples stay where they are: an edit keeps the stream's ref rather than
            // turning the action back into a WAV file it can no longer see.
            b"Sound" => LinkTarget::SoundRef {
                sound: act.get(b"Sound").and_then(|o| o.as_ref()).ok_or_else(|| invalid("that link's sound action names no sound stream"))?,
                volume: act.get(b"Volume").and_then(|o| o.as_f64()),
                synchronous: matches!(act.get(b"Synchronous"), Some(Obj::Bool(true))),
                repeat: matches!(act.get(b"Repeat"), Some(Obj::Bool(true))),
                mix: matches!(act.get(b"Mix"), Some(Obj::Bool(true))),
            },
            b"Rendition" => {
                let screen = act.get(b"AN").and_then(|o| o.as_ref()).ok_or_else(|| invalid("that rendition action names no screen"))?;
                let op = act.get(b"OP").and_then(|o| o.as_f64()).unwrap_or(0.0) as i32;
                LinkTarget::Rendition { screen, op }
            }
            _ => return Err(invalid("that link runs an action this editor doesn't change (a script or a form action)")),
        },
        (_, Some(dest)) => dest_target(d, &g, &pages, Some(dest))?,
        _ => LinkTarget::GoToNamed(String::new()),
    };
    let mut spec = LinkSpec::new(rect, target);
    spec.border_width = d
        .dget(&a, b"BS")
        .and_then(|b| b.as_dict().and_then(|b| d.dget(b, b"W")))
        .and_then(|w| w.as_f64())
        .or_else(|| d.dget(&a, b"Border").and_then(|b| b.as_array().and_then(|x| x.get(2)).and_then(|w| d.resolve(w).as_f64())))
        .unwrap_or(0.0)
        .clamp(0.0, 48.0);
    spec.border_color = d.dget(&a, b"C").and_then(|o| {
        let v: Vec<f64> = o.as_array()?.iter().filter_map(|x| d.resolve(x).as_f64()).collect();
        match v.as_slice() {
            [g] => Some([*g; 3]),
            [r, g, b] => Some([*r, *g, *b]),
            _ => None,
        }
    });
    spec.highlight = a.name(b"H").map(|h| match h {
        b"I" => "invert",
        b"O" => "outline",
        b"P" => "push",
        _ => "none",
    }.to_string());
    // `/OC` is an indirect reference, and `dget` follows references: read the raw entry, or an
    // edit would drop the link's layer whenever it doesn't name one again.
    spec.ocg = a.get(b"OC").and_then(|o| o.as_ref());
    Ok(spec)
}

/// A `/Dest` value (or an explicit destination in an action) as a target.
fn dest_target(d: &EditDoc, g: &PageGeom, pages: &[Ref], dest: Option<Obj>) -> Result<LinkTarget> {
    let Some(dest) = dest else { return Ok(LinkTarget::GoToNamed(String::new())) };
    Ok(match dest {
        Obj::Array(a) => {
            let page = a.first().and_then(|x| x.as_ref()).and_then(|r| pages.iter().position(|p| *p == r)).ok_or_else(|| invalid("that link's destination isn't a page of this document"))?;
            let name = a.get(1).and_then(|n| d.resolve(n).as_name().map(|n| n.to_vec()));
            let num = |i: usize| a.get(i).and_then(|o| d.resolve(o).as_f64());
            let at = |x: f64, y: f64| {
                let q = g.to_page() * Point::new(x, y);
                [q.x, q.y]
            };
            let fit = match name.as_deref() {
                Some(b"XYZ") => DestFit::XYZ {
                    left: num(2).map(|x| at(x, num(3).unwrap_or(0.0))[0]),
                    top: num(3).map(|y| at(num(2).unwrap_or(0.0), y)[1]),
                    zoom: num(4).filter(|z| *z > 0.0),
                },
                Some(b"FitH" | b"FitBH") => DestFit::FitH { top: num(2).map(|y| at(0.0, y)[1]) },
                Some(b"FitV" | b"FitBV") => DestFit::FitV { left: num(2).map(|x| at(x, 0.0)[0]) },
                Some(b"FitR") => {
                    let r = [num(2).unwrap_or(0.0), num(3).unwrap_or(0.0), num(4).unwrap_or(0.0), num(5).unwrap_or(0.0)];
                    DestFit::FitR { rect: annots::page_rect(g, [r[0].min(r[2]), r[1].min(r[3]), r[0].max(r[2]), r[1].max(r[3])]) }
                }
                Some(b"FitB") => DestFit::FitB,
                _ => DestFit::Fit,
            };
            LinkTarget::GoTo { page, fit }
        }
        Obj::Str(s) => LinkTarget::GoToNamed(crate::util::decode_text(&s)),
        Obj::Name(n) => LinkTarget::GoToNamed(String::from_utf8_lossy(&n).into_owned()),
        _ => return Err(invalid("that link's destination isn't one this editor changes")),
    })
}