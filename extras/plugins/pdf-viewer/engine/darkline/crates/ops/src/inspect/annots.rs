//! Annotations, links, destinations, actions and the outline.

use super::media::{MediaClip, MoviePlay, SoundInfo, command_args, movie_activation, movie_action_target, rendition_clip, sound_action_info};
use super::{Inspector, ModelMeta, apply, date, dict_json, id_str, name, page_transform, quads_of, rect_of, text, user_rect};
use crate::util::{r2, rect4};
use hayro_interpret::hayro_syntax::object::{Array, Dict, MaybeRef, Object, ObjectIdentifier, ObjRef};
use serde::Serialize;
use std::collections::{HashMap, HashSet};

/// Where a link or outline entry goes inside the document.
#[derive(Clone, Debug, Default, Serialize, schemars::JsonSchema)]
pub struct Dest {
    /// 1-based target page (absent when the target page isn't in the document).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<usize>,
    /// How the viewer fits the page: `XYZ`, `Fit`, `FitH`, `FitV`, `FitR`, `FitB`, `FitBH`, `FitBV`.
    pub fit: String,
    /// Target point in page space, when the destination names one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub zoom: Option<f32>,
    /// The named destination it was resolved from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// What activating a link, outline entry or media annotation does.
#[derive(Clone, Debug, Default, Serialize, schemars::JsonSchema)]
pub struct Action {
    /// `goto`, `uri`, `goto_remote`, `launch`, `named`, `javascript`, `submit_form`, `reset_form`, `rendition`, `movie`, `sound`, `rich_media_execute`, `hide`, `goto_3d_view`, or the action's own name.
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uri: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dest: Option<Dest>,
    /// The other file, for `goto_remote` and `launch`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// The named action (`NextPage`, `Print`...), or a Movie Action's `/Operation`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// A rendition action's `/OP`: 0 play, 1 stop, 2 pause, 3 resume, 4 play or resume.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub op: Option<i64>,
    /// The annotation a media action addresses (`/AN`, `/TA`, `/Annotation`), as an object id,
    /// or a movie's `/T` title.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// A RichMediaExecute action's `/TI`: the instance it addresses.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instance: Option<String>,
    /// A RichMediaExecute action's `/CMD /C`: the command's name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// A RichMediaExecute action's `/CMD /A`: its arguments (data, never script).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arguments: Option<Vec<String>>,
    /// The rendition's clip: what playing it would open.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clip: Option<MediaClip>,
    /// A Movie Annotation's activation dictionary (how it plays, not an action).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub movie: Option<MoviePlay>,
    /// A Sound action's or annotation's samples and settings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sound: Option<SoundInfo>,
    /// The action carries `/JS`: JavaScript a viewer would run. Reported, never run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub javascript: Option<bool>,
    /// A rendition action's play and window parameters (`/P`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub play: Option<super::media::PlayParams>,
    /// `goto_3d_view`: the annotation it drives (`/TA`), by object id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub annot: Option<String>,
    /// `goto_3d_view`: the view `/V` selects.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view: Option<ViewName>,
    /// A `SetOCGState` action's steps, left to right.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ocg_state: Option<Vec<OcgStateStep>>,
    /// A `SetOCGState` action's `/PreserveRB` (true when absent).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preserve_rb: Option<bool>,
}

/// One step of a `SetOCGState` action: the layers it turns on, off or toggles.
#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
pub struct OcgStateStep {
    /// `on`, `off` or `toggle`.
    pub op: String,
    /// Each group's name (its id when it has none).
    pub layers: Vec<String>,
    /// Each group's object id (`"12 0"`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ids: Vec<String>,
}

/// A `GoTo3DView` action's `/V` (Table 220).
#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ViewName {
    /// A text string matching a view's `/IN`, else `/XN`.
    Name(String),
    /// A 0-based index into the stream's `/VA`.
    Index(usize),
    /// `/F`: the first view.
    First,
    /// `/L`: the last view.
    Last,
    /// `/N`: the next view (or the default, after a view not from `/VA`).
    Next,
    /// `/P`: the previous view (same default rule as `Next`).
    Previous,
    /// `/D`: the annotation's default view.
    Default,
    /// A view dictionary written in the action itself (not added to `/VA`).
    Inline,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
pub struct Link {
    pub page: usize,
    /// The object id (`"12 0"`), as annotations report theirs: what `link edit` and
    /// `link delete` take.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The clickable area, `[x0, y0, x1, y1]` in page space.
    pub rect: [f32; 4],
    #[serde(flatten)]
    pub action: Action,
    /// How a press shows: `none`, `invert`, `outline` or `push` (`/H`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub highlight: Option<String>,
    /// The border's width in points (`/BS /W`, else `/Border`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border_width: Option<f32>,
    /// The text under the link area, when the caller fills it in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
pub struct Annotation {
    pub page: usize,
    /// Position in the page's annotation list, from 0.
    pub index: usize,
    /// Object id (`"12 0"`), when the annotation is an indirect object.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// `/NM`: its unique name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nm: Option<String>,
    /// `/CA`: how opaque it is drawn, 0..1.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f32>,
    pub subtype: String,
    pub rect: [f32; 4],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contents: Option<String>,
    /// `/T`: the author, for markup annotations (a media annotation's `/T` is its title).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// `/T` of a media annotation, or a sound's `/Name`: what it is called.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modified: Option<String>,
    /// `/CreationDate`, as written (a PDF date string).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created: Option<String>,
    /// `/Open`: a note's popup is open.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open: Option<bool>,
    /// `/IRT`: the annotation this one replies to, by its id (`"12 0"`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub in_reply_to: Option<String>,
    /// Flag names: `invisible`, `hidden`, `print`, `no_zoom`, `no_rotate`, `no_view`, `read_only`, `locked`, `toggle_no_view`, `locked_contents`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub flags: Vec<String>,
    /// Colour components (0..1): 1 gray, 3 RGB, 4 CMYK.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<Vec<f32>>,
    /// Highlighted or marked areas (text markup), corners top-left, top-right, bottom-right, bottom-left.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub quads: Vec<[[f32; 2]; 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<Action>,
    /// Full name of the form field, for widgets.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    /// The text under a markup annotation's quads, when the caller fills it in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Has an appearance stream (how it is drawn).
    pub appearance: bool,
    /// A 3D model's metadata (`/Subtype /3D`): format, stream, views, default view and
    /// activation. Decoded counts only with `annotations --decode`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<ModelMeta>,
    /// The annotation dictionary itself: names as `"/Name"`, references as `{"ref": "12 0"}`.
    pub raw: serde_json::Value,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
pub struct OutlineEntry {
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<Action>,
    /// Shown expanded.
    pub open: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub bold: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub italic: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<[f32; 3]>,
    #[schemars(with = "Vec<serde_json::Value>")]
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<OutlineEntry>,
}

pub(crate) const FLAGS: [&str; 10] = ["invisible", "hidden", "print", "no_zoom", "no_rotate", "no_view", "read_only", "locked", "toggle_no_view", "locked_contents"];

impl Inspector {
    pub(crate) fn named_dests(&self) -> &HashMap<Vec<u8>, Dest> {
        self.dests.get_or_init(|| {
            let mut out = HashMap::new();
            let Some(cat) = self.catalog() else { return out };
            if let Some(d) = cat.get::<Dict<'_>>(b"Dests") {
                for (k, v) in d.entries() {
                    if let Some(dest) = self.get(v).and_then(|o| self.dest_of(&o, 0)) {
                        out.insert(k.to_vec(), dest);
                    }
                }
            }
            if let Some(tree) = cat.get::<Dict<'_>>(b"Names").and_then(|n| n.get::<Dict<'_>>(b"Dests")) {
                let mut seen = HashSet::new();
                self.name_tree(&tree, 0, &mut seen, &mut |k, v| {
                    if let Some(dest) = self.dest_of(&v, 0) {
                        out.insert(k, dest);
                    }
                });
            }
            out
        })
    }

    /// Walk a name tree, calling `f` with each key and its value.
    pub(crate) fn name_tree<'a>(&'a self, node: &Dict<'a>, depth: usize, seen: &mut HashSet<ObjectIdentifier>, f: &mut dyn FnMut(Vec<u8>, Object<'a>)) {
        if depth > 32 {
            return;
        }
        if let Some(id) = node.obj_id()
            && !seen.insert(id)
        {
            return;
        }
        if let Some(names) = node.get::<Array<'_>>(b"Names") {
            let mut it = names.raw_iter();
            while let (Some(k), Some(v)) = (it.next(), it.next()) {
                let key = match self.get(k) {
                    Some(Object::String(s)) => s.to_vec(),
                    Some(Object::Name(n)) => n.to_vec(),
                    _ => continue,
                };
                if let Some(v) = self.get(v) {
                    f(key, v);
                }
            }
        }
        if let Some(kids) = node.get::<Array<'_>>(b"Kids") {
            for kid in kids.iter::<Dict<'_>>() {
                self.name_tree(&kid, depth + 1, seen, f);
            }
        }
    }

    /// A destination: an explicit array, a name or string to look up, or a dict with `/D`.
    fn dest_of(&self, o: &Object<'_>, depth: usize) -> Option<Dest> {
        if depth > 4 {
            return None;
        }
        match o {
            Object::Array(a) => Some(self.explicit_dest(a)),
            Object::Dict(d) => d.get::<Object<'_>>(b"D").and_then(|o| self.dest_of(&o, depth + 1)),
            Object::Name(n) => self.named_dests().get(&n.to_vec()).cloned().map(|d| Dest { name: Some(String::from_utf8_lossy(n).into_owned()), ..d }),
            Object::String(s) => self.named_dests().get(&s.to_vec()).cloned().map(|d| Dest { name: Some(crate::util::decode_text(s)), ..d }),
            _ => None,
        }
    }

    fn explicit_dest(&self, a: &Array<'_>) -> Dest {
        let mut it = a.raw_iter();
        let page = match it.next() {
            Some(MaybeRef::Ref(r)) => self.page_index(r.into()),
            Some(MaybeRef::NotRef(Object::Number(n))) => Some(n.as_f64().max(0.0) as usize).filter(|&i| i < self.page_count()),
            _ => None,
        };
        let fit = match it.next() {
            Some(MaybeRef::NotRef(Object::Name(n))) => String::from_utf8_lossy(&n).into_owned(),
            _ => "XYZ".into(),
        };
        let nums: Vec<Option<f64>> = it
            .map(|m| match m {
                MaybeRef::NotRef(Object::Number(n)) => Some(n.as_f64()),
                _ => None,
            })
            .collect();
        let mut dest = Dest { page: page.map(|p| p + 1), fit: fit.clone(), ..Default::default() };
        if let Some(p) = page.and_then(|p| self.pdf.pages().get(p)) {
            let t = page_transform(p);
            let mb = p.crop_box();
            let n = |i: usize| nums.get(i).copied().flatten();
            let point = match fit.as_str() {
                "XYZ" => Some((n(0), n(1))),
                "FitH" | "FitBH" => Some((None, n(0))),
                "FitV" | "FitBV" => Some((n(0), None)),
                "FitR" => Some((n(0), n(3))),
                _ => None,
            };
            if let Some((x, y)) = point
                && (x.is_some() || y.is_some())
            {
                let q = apply(t, x.unwrap_or(mb.x0), y.unwrap_or(mb.y1));
                dest.x = x.map(|_| r2(q.x as f64));
                dest.y = y.map(|_| r2(q.y as f64));
            }
            if fit == "XYZ" {
                dest.zoom = n(2).filter(|z| *z > 0.0).map(r2);
            }
        }
        dest
    }

    /// What opening the document does (`/Catalog /OpenAction`), if anything.
    pub fn open_action(&self) -> Option<Action> {
        let o = self.catalog()?.get::<Object<'_>>(b"OpenAction")?;
        match o {
            // The action's own dictionary (an /S with its operands), not an annotation's.
            Object::Dict(d) if d.contains_key(b"S") => self.action_dict(&d),
            Object::Dict(d) => self.action_of(&d),
            other => Some(Action { kind: "goto".into(), dest: self.dest_of(&other, 0), ..Default::default() }),
        }
    }

    /// The action `/A` of `d` runs, decoded but never run. `/A` is polymorphic: an annotation's
    /// owner decides whether it is an action at all, which is what [`Self::action_of_annot`]
    /// settles first.
    pub(crate) fn action_of(&self, d: &Dict<'_>) -> Option<Action> {
        if let Some(o) = d.get::<Object<'_>>(b"Dest") {
            return Some(Action { kind: "goto".into(), dest: self.dest_of(&o, 0), ..Default::default() });
        }
        let a = d.get::<Dict<'_>>(b"A")?;
        self.action_dict(&a)
    }

    /// An annotation's action, by its subtype: a Movie's `/A` is a Movie Activation dictionary
    /// (Table 296) and a Sound's `/Sound` is the clip, so neither is ever read as an action.
    pub(crate) fn action_of_annot(&self, d: &Dict<'_>, subtype: &str) -> Option<Action> {
        match subtype {
            "Movie" => {
                let mv = d.get::<Dict<'_>>(b"Movie")?;
                let activation = mv.get::<Dict<'_>>(b"A").map(|a| movie_activation(&a)).unwrap_or_default();
                Some(Action {
                    kind: "movie".into(),
                    target: text(d, b"T"),
                    movie: Some(activation),
                    ..Default::default()
                })
            }
            "Sound" => {
                let sound = match d.get::<Object<'_>>(b"Sound")? {
                    Object::Stream(s) => s.dict().clone(),
                    Object::Dict(x) => x,
                    _ => return None,
                };
                Some(Action { kind: "sound".into(), sound: Some(sound_action_info(d, &sound)), ..Default::default() })
            }
            _ => self.action_of(d),
        }
    }

    /// An action dictionary's kind and fields (Tables 199-223).
    fn action_dict(&self, a: &Dict<'_>) -> Option<Action> {
        let s = name(a, b"S").unwrap_or_default();
        let file = || match a.get::<Object<'_>>(b"F") {
            Some(Object::String(s)) => Some(crate::util::decode_text(&s)),
            Some(Object::Dict(fs)) => text(&fs, b"UF").or_else(|| text(&fs, b"F")),
            _ => None,
        };
        Some(match s.as_str() {
            "GoTo" => Action { kind: "goto".into(), dest: a.get::<Object<'_>>(b"D").and_then(|o| self.dest_of(&o, 0)), ..Default::default() },
            "URI" => Action { kind: "uri".into(), uri: a.get::<hayro_interpret::hayro_syntax::object::String<'_>>(b"URI").map(|u| String::from_utf8_lossy(&u).trim().to_string()), ..Default::default() },
            "GoToR" => {
                // In another document, /D is a destination there: a page number or a name, never
                // this document's page.
                let dest = match a.get::<Object<'_>>(b"D") {
                    Some(Object::Array(arr)) => {
                        let mut it = arr.iter::<Object<'_>>();
                        let page = match it.next() {
                            Some(Object::Number(n)) => Some(n.as_f64().max(0.0) as usize + 1),
                            _ => None,
                        };
                        Some(Dest { page, fit: "XYZ".into(), ..Default::default() })
                    }
                    Some(Object::Name(n)) => Some(Dest { name: Some(String::from_utf8_lossy(&n).into_owned()), fit: "XYZ".into(), ..Default::default() }),
                    Some(Object::String(n)) => Some(Dest { name: Some(crate::util::decode_text(&n)), fit: "XYZ".into(), ..Default::default() }),
                    _ => None,
                };
                Action { kind: "goto_remote".into(), file: file(), dest, ..Default::default() }
            }
            "GoToE" => {
                // An embedded file: /D is a destination inside it, reported as a named one.
                let dest = match a.get::<Object<'_>>(b"D") {
                    Some(Object::Name(n)) => Some(Dest { name: Some(String::from_utf8_lossy(&n).into_owned()), fit: "XYZ".into(), ..Default::default() }),
                    Some(Object::String(n)) => Some(Dest { name: Some(crate::util::decode_text(&n)), fit: "XYZ".into(), ..Default::default() }),
                    _ => None,
                };
                Action { kind: "goto_remote".into(), file: file(), dest, ..Default::default() }
            }
            "Launch" => Action { kind: "launch".into(), file: file(), ..Default::default() },
            "Named" => Action { kind: "named".into(), name: name(a, b"N"), ..Default::default() },
            "JavaScript" => Action { kind: "javascript".into(), javascript: Some(true), ..Default::default() },
            "SubmitForm" => Action { kind: "submit_form".into(), uri: match a.get::<Object<'_>>(b"F") {
                Some(Object::Dict(fs)) => text(&fs, b"F"),
                Some(Object::String(s)) => Some(crate::util::decode_text(&s)),
                _ => None,
            }, ..Default::default() },
            "ResetForm" => Action { kind: "reset_form".into(), ..Default::default() },
            "Rendition" => {
                let clip = rendition_clip(a).map(|(clip, _)| clip);
                let play = a.get::<Dict<'_>>(b"P").map(|p| super::media::play_params(&p));
                Action {
                    kind: "rendition".into(),
                    op: a.get::<i64>(b"OP"),
                    target: super::media::ref_id(a, b"AN").map(id_str),
                    clip,
                    play,
                    javascript: a.contains_key(b"JS").then_some(true),
                    ..Default::default()
                }
            }
            "Movie" => {
                let (target, title) = movie_action_target(a);
                Action { kind: "movie".into(), target: target.or(title), name: name(a, b"Operation"), ..Default::default() }
            }
            "Sound" => {
                let sound = match a.get::<Object<'_>>(b"Sound") {
                    Some(Object::Stream(s)) => s.dict().clone(),
                    Some(Object::Dict(d)) => d,
                    _ => Dict::empty(),
                };
                Action { kind: "sound".into(), sound: Some(sound_action_info(a, &sound)), ..Default::default() }
            }
            "RichMediaExecute" => {
                let cmd = a.get::<Dict<'_>>(b"CMD");
                Action {
                    kind: "rich_media_execute".into(),
                    target: super::media::ref_id(a, b"TA").map(id_str),
                    instance: super::media::ref_id(a, b"TI").map(id_str),
                    command: cmd.as_ref().and_then(|c| text(c, b"C")).or_else(|| cmd.as_ref().and_then(|c| name(c, b"C"))),
                    arguments: cmd.as_ref().and_then(command_args),
                    ..Default::default()
                }
            }
            "Hide" => {
                let target = a.get::<Array<'_>>(b"H").and_then(|h| h.raw_iter().find_map(|m| m.as_obj_ref())).map(|r| id_str(ObjectIdentifier::from(r)));
                Action { kind: "hide".into(), target, ..Default::default() }
            }
            "SetOCGState" => {
                let (steps, preserve_rb) = self.ocg_state(a);
                Action {
                    kind: "set_ocg_state".into(),
                    ocg_state: (!steps.is_empty()).then_some(steps),
                    preserve_rb: Some(preserve_rb),
                    ..Default::default()
                }
            }
            "GoTo3DView" => {
                let annot = super::media::ref_id(a, b"TA").map(id_str);
                let view = match a.get::<Object<'_>>(b"V") {
                    Some(Object::Number(n)) => {
                        let v = n.as_f64();
                        (v.is_finite() && v >= 0.0 && v.fract() == 0.0).then_some(ViewName::Index(v as usize))
                    }
                    Some(Object::String(s)) => Some(ViewName::Name(crate::util::decode_text(&s))),
                    Some(Object::Name(n)) => match n.as_str() {
                        "F" => Some(ViewName::First),
                        "L" => Some(ViewName::Last),
                        "N" => Some(ViewName::Next),
                        "P" => Some(ViewName::Previous),
                        "D" => Some(ViewName::Default),
                        _ => None,
                    },
                    Some(Object::Dict(_)) => Some(ViewName::Inline),
                    _ => None,
                };
                Action { kind: "goto_3d_view".into(), target: annot.clone(), annot, view, ..Default::default() }
            }
            other => Action { kind: other.to_lowercase(), ..Default::default() },
        })
    }

    /// A `SetOCGState` action's steps and `/PreserveRB` (ISO 32000-1 12.6.4.12 Table 216):
    /// `/State` is operation names each followed by indirect group references.
    fn ocg_state(&self, a: &Dict<'_>) -> (Vec<OcgStateStep>, bool) {
        let mut steps: Vec<OcgStateStep> = Vec::new();
        if let Some(state) = a.get::<Array<'_>>(b"State") {
            for m in state.raw_iter() {
                match m {
                    MaybeRef::NotRef(Object::Name(n)) => {
                        if let Some(op) = match n.as_str() {
                            "ON" => Some("on"),
                            "OFF" => Some("off"),
                            "Toggle" => Some("toggle"),
                            _ => None,
                        } {
                            steps.push(OcgStateStep { op: op.into(), layers: Vec::new(), ids: Vec::new() });
                        }
                    }
                    MaybeRef::Ref(r) => self.push_ocg(r, &mut steps),
                    MaybeRef::NotRef(Object::Array(inner)) => {
                        for sub in inner.raw_iter() {
                            if let MaybeRef::Ref(r) = sub {
                                self.push_ocg(r, &mut steps);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        steps.retain(|s| !s.ids.is_empty());
        (steps, a.get::<bool>(b"PreserveRB").unwrap_or(true))
    }

    /// Add group `r` to the last step: its `/Name` (or id), and its id.
    fn push_ocg(&self, r: ObjRef, steps: &mut [OcgStateStep]) {
        let Some(step) = steps.last_mut() else { return };
        let id = id_str(ObjectIdentifier::from(r));
        let name = self
            .get(MaybeRef::Ref(r))
            .and_then(|o| match o {
                Object::Dict(g) => text(&g, b"Name"),
                _ => None,
            })
            .unwrap_or_else(|| id.clone());
        step.layers.push(name);
        step.ids.push(id);
    }

    /// The page's annotations, in the page's order. Popups are listed too (they are
    /// annotations), with their parent in `raw.Parent`.
    pub fn annotations(&self, page: usize) -> reader_core::Result<Vec<Annotation>> {
        let p = self.page(page)?;
        let t = page_transform(p);
        let mut out = Vec::new();
        let Some(annots) = p.raw().get::<Array<'_>>(b"Annots") else { return Ok(out) };
        // One metadata pass for the page's models, only when it lists a 3D annotation.
        let has_3d = annots.iter::<Dict<'_>>().any(|a| name(&a, b"Subtype").as_deref() == Some("3D"));
        let models = if has_3d { self.models_3d(page, false).unwrap_or_default() } else { Vec::new() };
        for (index, m) in annots.raw_iter().enumerate() {
            let id = m.as_obj_ref().map(ObjectIdentifier::from);
            let Some(Object::Dict(d)) = self.get(m) else { continue };
            let subtype = name(&d, b"Subtype").unwrap_or_else(|| "Unknown".into());
            let flags = d.get::<i32>(b"F").unwrap_or(0);
            let color = d.get::<Array<'_>>(b"C").map(|a| a.iter::<f64>().map(r2).collect::<Vec<_>>()).filter(|c| !c.is_empty());
            let field = (subtype == "Widget").then(|| self.field_name(&d)).flatten();
            out.push(Annotation {
                page: page + 1,
                index,
                id: id.map(id_str),
                nm: text(&d, b"NM"),
                opacity: d.get::<f64>(b"CA").map(r2),
                rect: rect_of(&d, b"Rect").map(|r| rect4(user_rect(t, r))).unwrap_or_default(),
                contents: text(&d, b"Contents"),
                // A media annotation's /T is its title ("Intro"), not the author of a comment.
                author: text(&d, b"T").filter(|_| subtype != "Widget" && !reader_core::media::is_media_subtype(&subtype)),
                title: reader_core::media::is_media_subtype(&subtype).then(|| text(&d, b"T")).flatten(),
                subject: text(&d, b"Subj"),
                modified: date(&d, b"M"),
                created: date(&d, b"CreationDate"),
                open: d.get::<bool>(b"Open"),
                in_reply_to: match d.get_raw::<Object<'_>>(b"IRT") {
                    Some(MaybeRef::Ref(r)) => Some(id_str(ObjectIdentifier::from(r))),
                    _ => None,
                },
                flags: FLAGS.iter().enumerate().filter(|(i, _)| flags & (1 << i) != 0).map(|(_, n)| n.to_string()).collect(),
                color,
                quads: quads_of(t, &d).iter().map(|q| q.points.map(|p| [r2(p.x as f64), r2(p.y as f64)])).collect(),
                action: if matches!(subtype.as_str(), "Link" | "Widget" | "Screen" | "Movie" | "Sound" | "RichMedia" | "3D") { self.action_of_annot(&d, &subtype) } else { None },
                field,
                text: None,
                appearance: d.get::<Dict<'_>>(b"AP").is_some_and(|ap| ap.contains_key(b"N")),
                model: models.iter().find(|x| x.index == index).map(|x| x.model.clone()),
                raw: dict_json(&d, 0),
                subtype,
            });
        }
        Ok(out)
    }

    /// The page's link annotations with what they do, and the id `link edit` and `link delete`
    /// take.
    pub fn links(&self, page: usize) -> reader_core::Result<Vec<Link>> {
        let p = self.page(page)?;
        let t = page_transform(p);
        let mut out = Vec::new();
        let Some(annots) = p.raw().get::<Array<'_>>(b"Annots") else { return Ok(out) };
        for m in annots.raw_iter() {
            let id = m.as_obj_ref().map(ObjectIdentifier::from);
            let Some(Object::Dict(d)) = self.get(m) else { continue };
            if name(&d, b"Subtype").as_deref() != Some("Link") {
                continue;
            }
            let action = self.action_of(&d).unwrap_or(Action { kind: "none".into(), ..Default::default() });
            let highlight = name(&d, b"H").map(|h| match h.as_str() {
                "I" => "invert",
                "O" => "outline",
                "P" => "push",
                _ => "none",
            }.to_string());
            let border_width = d
                .get::<Dict<'_>>(b"BS")
                .and_then(|bs| bs.get::<f64>(b"W"))
                .or_else(|| d.get::<Array<'_>>(b"Border").and_then(|b| b.iter::<f64>().nth(2)))
                .map(r2);
            out.push(Link { page: page + 1, id: id.map(id_str), rect: rect_of(&d, b"Rect").map(|r| rect4(user_rect(t, r))).unwrap_or_default(), action, highlight, border_width, text: None });
        }
        Ok(out)
    }

    /// The outline (bookmarks), as a tree.
    pub fn outline(&self) -> Vec<OutlineEntry> {
        let Some(outlines) = self.catalog().and_then(|c| c.get::<Dict<'_>>(b"Outlines")) else { return vec![] };
        let Some(first) = outlines.get::<Dict<'_>>(b"First") else { return vec![] };
        let mut seen = HashSet::new();
        let mut budget = 100_000usize;
        self.outline_level(first, reference(&outlines, b"First"), 0, &mut seen, &mut budget)
    }

    /// Entries from `first` on (reached by reference `first_ref`). Only a reference can lead back
    /// to an entry, so only references are remembered: entries written inline have their
    /// container's object number, and remembering that cut an inline chain after its first entry.
    fn outline_level(&self, first: Dict<'_>, first_ref: Option<ObjectIdentifier>, depth: usize, seen: &mut HashSet<ObjectIdentifier>, budget: &mut usize) -> Vec<OutlineEntry> {
        let mut out = Vec::new();
        let mut cur = Some((first, first_ref));
        while let Some((d, via)) = cur {
            if *budget == 0 || depth > 64 {
                break;
            }
            *budget -= 1;
            if let Some(id) = via
                && !seen.insert(id)
            {
                break;
            }
            let action = self.action_of(&d);
            let page = action.as_ref().and_then(|a| a.dest.as_ref()).filter(|_| action.as_ref().is_some_and(|a| a.kind == "goto")).and_then(|d| d.page);
            let flags = d.get::<i32>(b"F").unwrap_or(0);
            let color = d.get::<Array<'_>>(b"C").map(|a| a.iter::<f64>().map(r2).collect::<Vec<_>>()).filter(|c| c.len() == 3 && c.iter().any(|v| *v != 0.0)).map(|c| [c[0], c[1], c[2]]);
            let children = self.outline_step(&d, b"First").map(|(f, r)| self.outline_level(f, r, depth + 1, seen, budget)).unwrap_or_default();
            out.push(OutlineEntry {
                title: text(&d, b"Title").unwrap_or_default(),
                page,
                action: action.filter(|a| a.kind != "goto" || a.dest.as_ref().is_some_and(|d| d.y.is_some() || d.name.is_some())),
                open: d.get::<i32>(b"Count").unwrap_or(0) > 0,
                italic: flags & 1 != 0,
                bold: flags & 2 != 0,
                color,
                children,
            });
            cur = self.outline_step(&d, b"Next");
        }
        out
    }

    /// Resolve an outline link (`/First` or `/Next`) with a fresh context so long sibling lists
    /// don't chain prior siblings into hayro-syntax's `parent_chain` (`seen` already stops cycles).
    fn outline_step<'a>(&'a self, dict: &Dict<'a>, key: &[u8]) -> Option<(Dict<'a>, Option<ObjectIdentifier>)> {
        match dict.get_raw::<Dict<'a>>(key)? {
            MaybeRef::Ref(r) => {
                let id = ObjectIdentifier::from(r);
                Some((self.pdf.xref().get::<Dict<'a>>(id)?, Some(id)))
            }
            MaybeRef::NotRef(d) => Some((d, None)),
        }
    }
}

/// The object `d`'s `key` refers to, when it's a reference (not written inline).
pub(crate) fn reference(d: &Dict<'_>, key: &[u8]) -> Option<ObjectIdentifier> {
    match d.get_raw::<Dict<'_>>(key) {
        Some(MaybeRef::Ref(r)) => Some(ObjectIdentifier::from(r)),
        _ => None,
    }
}
