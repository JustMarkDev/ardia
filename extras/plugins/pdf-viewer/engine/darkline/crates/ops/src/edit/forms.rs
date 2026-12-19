//! Filling AcroForm fields: text (one line or several, comb, password), check boxes, radio groups,
//! combo and list boxes. Values are written where readers look for them (`/V`, `/AS`, `/I`) with
//! an appearance stream for each widget, generated from the field's `/DA` and the form's own fonts, so
//! every reader (and printing) shows the values without regenerating anything. `ensure_appearances`
//! draws the fields that have a value but no appearance (they print blank otherwise).
//!
//! The model reads the whole field tree, inheriting every field attribute through `/Parent`, and
//! keeps terminal fields with no widget of their own so scripts and `/CO` can address them. A
//! script's changes arrive as one [`FieldChange`] batch ([`update_form`]): raw `/V` with a
//! formatted `/AP /N`, visibility, flags, colours and choices, one undo step. [`strip_scripts`]
//! removes every script a document carries, so a save rewrites the file without them.

use super::scripts::{Line, Setter};
use super::{EditDoc, PageGeom, put_sub, rect_of, real, sub_dict};
use crate::pdf::{Data, Dict, Obj, Ref, StreamObj};
use crate::util::{decode_text, encode_text, invalid};
use reader_core::Result;
use reader_core::action::ActionChain;
use std::collections::{HashMap, HashSet};
use std::fmt::Write;

/// Annotation flags (ISO 32000-1, Table 165) a form's visibility turns on.
pub const F_HIDDEN: u32 = 1 << 1;
pub const F_PRINT: u32 = 1 << 2;
pub const F_NO_VIEW: u32 = 1 << 5;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Text { multiline: bool, password: bool, comb: bool },
    Check,
    Radio,
    Combo { editable: bool },
    List { multi: bool },
    /// A push button: it runs its action, it takes no value.
    PushButton,
    /// A signature field: where a signature goes.
    Signature,
    /// A field with no `/FT`, or one this model doesn't name.
    Unknown,
}

impl Kind {
    /// Whether a value can be written to a field of this kind.
    pub fn is_fillable(&self) -> bool {
        matches!(self, Kind::Text { .. } | Kind::Check | Kind::Radio | Kind::Combo { .. } | Kind::List { .. })
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Value {
    Text(String),
    /// Check boxes and radio groups: the on-state set, or none (`/Off`).
    On(Option<String>),
    /// Combo and list boxes: the export values chosen.
    Choice(Vec<String>),
}

/// A colour as a form field takes it: no paint (`Transparent`), grey, RGB or CMYK, 0..1.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum ColorSpec {
    Transparent,
    Gray(f32),
    Rgb(f32, f32, f32),
    Cmyk(f32, f32, f32, f32),
}

impl ColorSpec {
    /// The components a `/MK` array holds, or none for no paint.
    fn array(self) -> Option<Vec<Obj>> {
        let v = |x: f32| real(f64::from(x.clamp(0.0, 1.0)));
        match self {
            ColorSpec::Transparent => None,
            ColorSpec::Gray(g) => Some(vec![v(g)]),
            ColorSpec::Rgb(r, g, b) => Some(vec![v(r), v(g), v(b)]),
            ColorSpec::Cmyk(c, m, y, k) => Some(vec![v(c), v(m), v(y), v(k)]),
        }
    }

    /// The operator setting this colour for text (none for no paint).
    fn text_ops(self) -> Option<String> {
        let v = |x: f32| format!("{:.3}", x.clamp(0.0, 1.0));
        match self {
            ColorSpec::Transparent => None,
            ColorSpec::Gray(g) => Some(format!("{} g", v(g))),
            ColorSpec::Rgb(r, g, b) => Some(format!("{} {} {} rg", v(r), v(g), v(b))),
            ColorSpec::Cmyk(c, m, y, k) => Some(format!("{} {} {} {} k", v(c), v(m), v(y), v(k))),
        }
    }
}

/// One change to a form field, as a script or an editing session makes it: `None` leaves an
/// entry alone, and `Some(None)` clears it.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct FieldChange {
    pub field: Ref,
    /// The raw `/V` (and, for check boxes and radio groups, `/AS`).
    #[serde(default)]
    pub value: Option<Value>,
    /// The text drawn in `/AP /N` while `/V` keeps the raw value: `Some(Some(text))` draws
    /// `text`, `Some(None)` draws the raw value again.
    #[serde(default)]
    pub formatted: Option<Option<String>>,
    /// `/F`: 0 visible, 1 hidden, 2 not printed, 3 not shown.
    #[serde(default)]
    pub display: Option<u8>,
    #[serde(default)]
    pub readonly: Option<bool>,
    #[serde(default)]
    pub required: Option<bool>,
    /// The text colour (`/DA`).
    #[serde(default)]
    pub text_color: Option<Option<ColorSpec>>,
    /// The box's fill (`/MK /BG`).
    #[serde(default)]
    pub fill_color: Option<Option<ColorSpec>>,
    /// The box's border colour (`/MK /BC`).
    #[serde(default)]
    pub stroke_color: Option<Option<ColorSpec>>,
    /// Points; 0 fits the text to the box.
    #[serde(default)]
    pub text_size: Option<f64>,
    /// A push button's caption (`/MK /CA`).
    #[serde(default)]
    pub caption: Option<String>,
    /// Choices (`/Opt`), as (export value, text shown) pairs.
    #[serde(default)]
    pub options: Option<Vec<(String, String)>>,
}

#[derive(Clone, Debug)]
pub struct Widget {
    pub annot: Ref,
    /// 0-based page, when the widget is on one.
    pub page: Option<usize>,
    /// Page space.
    pub rect: [f64; 4],
    /// The on-state this widget sets (check boxes, radio buttons).
    pub on: Option<String>,
    /// Not editable: the field's `/Ff` bit 1, or the widget's own (a widget can be locked while the
    /// rest of its field isn't). Tab skips it, and the apps don't type in or toggle it.
    pub read_only: bool,
    /// `/F`: the annotation flags.
    pub annot_flags: u32,
    /// `/AS`: the appearance state this widget shows.
    pub state: Option<String>,
    /// `/MK /BG`.
    pub background: Option<[f64; 3]>,
    /// `/MK /BC`.
    pub border: Option<[f64; 3]>,
    /// `/MK /CA`.
    pub caption: Option<String>,
    /// `/MK /R`: the box's turn, in degrees clockwise.
    pub rotate: i64,
    /// `/BS /W`.
    pub border_width: f64,
}

impl Widget {
    /// Whether it is drawn or hit: neither Hidden nor NoView.
    pub fn is_visible(&self) -> bool {
        self.annot_flags & (F_HIDDEN | F_NO_VIEW) == 0
    }

    /// Whether it is printed: not Hidden, and Print.
    pub fn is_printable(&self) -> bool {
        self.annot_flags & F_HIDDEN == 0 && self.annot_flags & F_PRINT != 0
    }
}

#[derive(Clone, Debug)]
pub struct FormField {
    pub field: Ref,
    /// Fully qualified name.
    pub name: String,
    /// `/TU`, inherited: the name shown to people.
    pub label: Option<String>,
    pub kind: Kind,
    pub value: Value,
    /// `/DV`, inherited: the value a reset brings back.
    pub default: Option<Value>,
    /// Combo and list boxes: (export value, text shown).
    pub options: Vec<(String, String)>,
    pub read_only: bool,
    pub required: bool,
    /// `/Ff` bit 4: a submit doesn't send its value.
    pub no_export: bool,
    /// `/MaxLen`, inherited: the characters a text field takes.
    pub max_len: Option<usize>,
    /// `/DA`, inherited: the font, size and colour its text is drawn in.
    pub default_appearance: Option<String>,
    /// `/Q`, inherited: 0 left, 1 centred, 2 right.
    pub align: i64,
    /// `/I`, inherited: the chosen choices' indices.
    pub selected: Vec<usize>,
    /// `/TI`, inherited: the first option a list box shows.
    pub top_index: Option<usize>,
    /// `/AA`, inherited: its triggers and action chains.
    pub actions: Vec<(String, ActionChain)>,
    pub widgets: Vec<Widget>,
}

#[derive(Clone, Default)]
struct Inherit {
    name: String,
    ft: Option<Vec<u8>>,
    ff: i64,
}

pub(crate) fn text_of(d: &EditDoc, o: &Obj) -> Option<String> {
    match d.resolve(o) {
        Obj::Str(s) => Some(decode_text(&s)),
        Obj::Name(n) => Some(String::from_utf8_lossy(&n).into_owned()),
        Obj::Stream(s) => d.stream_decoded(&s).map(|b| decode_text(&b)),
        _ => None,
    }
}

/// An inheritable entry: the dictionary's own, else its parents'. A field tree can loop; a
/// dictionary seen twice ends the walk.
pub(crate) fn inherited(d: &EditDoc, r: Ref, key: &[u8]) -> Option<Obj> {
    let mut cur = Some(r);
    let mut seen = HashSet::new();
    for _ in 0..32 {
        let r = cur?;
        if !seen.insert(r) {
            return None;
        }
        let dict = d.get_dict(r)?;
        if let Some(v) = dict.get(key) {
            return Some(d.resolve(v));
        }
        cur = dict.get(b"Parent").and_then(|p| p.as_ref());
    }
    None
}

/// The on-state a button widget sets: the first state its `/AP /N` names besides `/Off`, in
/// name order so that readers agree. A stream-valued `/AP /N` names none.
fn on_state(d: &EditDoc, w: &Dict) -> Option<String> {
    let ap = d.dget(w, b"AP")?;
    let n = d.dget(ap.as_dict()?, b"N")?;
    let dict = n.as_dict()?;
    let mut names: Vec<&[u8]> = dict.iter().map(|(k, _)| k.as_slice()).filter(|k| *k != b"Off" && !k.is_empty()).collect();
    names.sort();
    names.first().map(|k| String::from_utf8_lossy(k).into_owned())
}

/// A value read from `/V` or `/DV` in a field of `kind`.
fn value_of(d: &EditDoc, kind: &Kind, o: Option<Obj>) -> Value {
    match kind {
        Kind::Check | Kind::Radio => Value::On(o.and_then(|v| v.as_name().map(|n| String::from_utf8_lossy(n).into_owned())).filter(|n| n != "Off")),
        Kind::Combo { .. } | Kind::List { .. } => Value::Choice(match o {
            Some(Obj::Array(a)) => a.iter().filter_map(|x| text_of(d, x)).collect(),
            Some(o) => text_of(d, &o).into_iter().collect(),
            None => vec![],
        }),
        _ => Value::Text(o.and_then(|v| text_of(d, &v)).unwrap_or_default()),
    }
}

/// A field's own and its child widgets' actions, as their `/AA` keys (and `/A` as `A`) and
/// chains. Real forms often put `/A` and `/AA` on the widget annotation, not the field: a split
/// field's widget carries the mouse, focus and push-button actions the field itself lacks.
fn actions_of(d: &EditDoc, r: Ref, widgets: &[Ref]) -> Vec<(String, ActionChain)> {
    let mut out: Vec<(String, ActionChain)> = Vec::new();
    let mut add = |key: String, object: &Obj| {
        let Some(chain) = crate::action::action_chain(d, object) else { return };
        if !out.iter().any(|(k, c)| *k == key && *c == chain) {
            out.push((key, chain));
        }
    };
    // The field's own `/A`, and its `/AA` (inherited, as a field's triggers are).
    if let Some(dict) = d.get_dict(r)
        && let Some(action) = dict.get(b"A")
    {
        add("A".into(), action);
    }
    if let Some(Obj::Dict(aa)) = inherited(d, r, b"AA") {
        for (k, v) in aa.iter() {
            add(String::from_utf8_lossy(k).into_owned(), v);
        }
    }
    // Each widget's own `/A` and `/AA`, including a terminal widget that is the field itself.
    for &widget in widgets {
        let Some(wd) = d.get_dict(widget) else { continue };
        if let Some(action) = wd.get(b"A") {
            add("A".into(), action);
        }
        let Some(Obj::Dict(aa)) = d.dget(&wd, b"AA") else { continue };
        for (k, v) in aa.iter() {
            add(String::from_utf8_lossy(k).into_owned(), v);
        }
    }
    out
}

/// Where a widget is: its page from the page's `/Annots` list, and each page object's index for
/// the widgets whose own `/P` names theirs.
#[derive(Default)]
struct PageMap {
    annot: HashMap<Ref, usize>,
    page: HashMap<Ref, usize>,
}

/// The form's fields (terminal ones, in the order of `/Fields`), with their widgets in page space.
pub fn fields(d: &EditDoc) -> Vec<FormField> {
    let Some(cat) = d.catalog() else { return vec![] };
    let Some(Obj::Dict(af)) = d.dget(&cat, b"AcroForm") else { return vec![] };
    let top: Vec<Ref> = d.dget(&af, b"Fields").and_then(|f| f.as_array().cloned()).unwrap_or_default().iter().filter_map(|x| x.as_ref()).collect();
    let mut pages = PageMap::default();
    for i in 0..d.page_count() {
        d.relax(i);
        let Ok(p) = d.page(i) else { continue };
        pages.page.insert(p, i);
        if let Some(a) = d.key(p, b"Annots").map(|a| d.resolve(&a)).and_then(|a| a.as_array().cloned()) {
            for r in a.iter().filter_map(|x| x.as_ref()) {
                pages.annot.entry(r).or_insert(i);
            }
        }
    }
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for f in top {
        walk(d, f, &Inherit::default(), &pages, &mut seen, &mut out, 0);
    }
    out
}

fn walk(d: &EditDoc, r: Ref, parent: &Inherit, pages: &PageMap, seen: &mut HashSet<Ref>, out: &mut Vec<FormField>, depth: usize) {
    if depth > 32 || !seen.insert(r) {
        return;
    }
    let Some(dict) = d.get_dict(r) else { return };
    let mut inh = parent.clone();
    if let Some(t) = dict.get(b"T").and_then(|t| text_of(d, t)) {
        inh.name = if inh.name.is_empty() { t } else { format!("{}.{t}", inh.name) };
    }
    if let Some(ft) = d.dget(&dict, b"FT").and_then(|f| f.as_name().map(|n| n.to_vec())) {
        inh.ft = Some(ft);
    }
    if let Some(ff) = d.dget(&dict, b"Ff").and_then(|f| f.as_f64()) {
        inh.ff = ff as i64;
    }
    let kids: Vec<Ref> = d.dget(&dict, b"Kids").and_then(|k| k.as_array().cloned()).unwrap_or_default().iter().filter_map(|x| x.as_ref()).collect();
    let (children, mut widgets): (Vec<Ref>, Vec<Ref>) = kids.into_iter().partition(|k| d.get_dict(*k).is_some_and(|kd| kd.has(b"T")));
    for c in &children {
        walk(d, *c, &inh, pages, seen, out, depth + 1);
    }
    if dict.name(b"Subtype") == Some(b"Widget") {
        widgets.insert(0, r);
    }
    // A parent field is not a field of its own; a terminal one with no widget (a calculated
    // total, a field scripts read and write) is, and scripts and /CO address it all the same.
    if widgets.is_empty() && !children.is_empty() {
        return;
    }
    let ff = inh.ff;
    let kind = match inh.ft.as_deref() {
        Some(b"Tx") => Kind::Text { multiline: ff & (1 << 12) != 0, password: ff & (1 << 13) != 0, comb: ff & (1 << 24) != 0 },
        Some(b"Btn") if ff & (1 << 16) != 0 => Kind::PushButton,
        Some(b"Btn") if ff & (1 << 15) != 0 => Kind::Radio,
        Some(b"Btn") => Kind::Check,
        Some(b"Ch") if ff & (1 << 17) != 0 => Kind::Combo { editable: ff & (1 << 18) != 0 },
        Some(b"Ch") => Kind::List { multi: ff & (1 << 21) != 0 },
        Some(b"Sig") => Kind::Signature,
        _ => Kind::Unknown,
    };
    // A field with no /V is at its /DV (ISO 32000-1 §12.7.3.1: the value before the user changes
    // it); an /V there, even an empty string, is the value someone gave it.
    let value = value_of(d, &kind, inherited(d, r, b"V").or_else(|| inherited(d, r, b"DV")));
    let default = Some(value_of(d, &kind, inherited(d, r, b"DV"))).filter(|v| !matches!(v, Value::Text(t) if t.is_empty()) && !matches!(v, Value::Choice(c) if c.is_empty()) && !matches!(v, Value::On(None)));
    let options = inherited(d, r, b"Opt")
        .and_then(|o| o.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|o| match d.resolve(o) {
            Obj::Array(pair) if pair.len() >= 2 => Some((text_of(d, &pair[0])?, text_of(d, &pair[1])?)),
            other => text_of(d, &other).map(|t| (t.clone(), t)),
        })
        .collect();
    let selected = inherited(d, r, b"I")
        .and_then(|o| o.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|o| d.resolve(o).as_f64())
        .filter(|i| *i >= 0.0)
        .map(|i| i as usize)
        .collect();
    let mut widgets: Vec<Widget> = widgets
        .into_iter()
        .filter_map(|w| {
            let wd = d.get_dict(w)?;
            let page = pages.annot.get(&w).copied().or_else(|| wd.get(b"P").and_then(|p| p.as_ref()).and_then(|p| pages.page.get(&p).copied()));
            let user = rect_of(d, wd.get(b"Rect")?)?;
            let rect = match page.and_then(|p| d.page(p).ok()) {
                Some(pr) => super::annots::page_rect(&PageGeom::of(d, pr), user),
                None => user,
            };
            // The annotation's own /F ReadOnly (bit 7) is ignored for widgets (Table 165): a
            // widget's /Ff bit 1 is the flag that counts, beside the field's.
            let own_ff = d.dget(&wd, b"Ff").and_then(|f| f.as_f64()).unwrap_or(0.0) as i64;
            let read_only = ff & 1 != 0 || own_ff & 1 != 0;
            let state = wd.name(b"AS").map(|n| String::from_utf8_lossy(n).into_owned());
            let on = matches!(kind, Kind::Check | Kind::Radio).then(|| {
                on_state(d, &wd).or_else(|| state.clone().filter(|s| s != "Off")).unwrap_or_else(|| if kind == Kind::Radio { String::new() } else { "Yes".into() })
            });
            let mk = d.dget(&wd, b"MK").and_then(|m| m.as_dict().cloned()).unwrap_or_default();
            let caption = mk.get(b"CA").and_then(|c| text_of(d, c));
            let rotate = mk.get(b"R").and_then(|r| d.resolve(r).as_f64()).unwrap_or(0.0) as i64;
            let border_width = d.dget(&wd, b"BS").and_then(|b| b.as_dict().and_then(|bd| d.dget(bd, b"W"))).and_then(|w| w.as_f64()).unwrap_or(1.0).clamp(0.0, 24.0);
            let annot_flags = wd.get(b"F").and_then(|f| d.resolve(f).as_f64()).unwrap_or(0.0) as u32;
            Some(Widget {
                annot: w,
                page,
                rect,
                on,
                read_only,
                annot_flags,
                state,
                background: mk.get(b"BG").and_then(|o| color_arr(d, o)),
                border: mk.get(b"BC").and_then(|o| color_arr(d, o)),
                caption,
                rotate: rotate.rem_euclid(360) / 90 * 90,
                border_width,
            })
        })
        .collect();
    // A radio button with no appearance names no state of its own: derive a unique one from its
    // place in the group, so choosing it writes a /V and /AS its generated appearance has.
    if kind == Kind::Radio {
        for (i, w) in widgets.iter_mut().enumerate() {
            if w.on.as_deref().is_none_or(str::is_empty) {
                w.on = Some(format!("Opt{i}"));
            }
        }
    }
    let action_widgets: Vec<Ref> = widgets.iter().map(|w| w.annot).collect();
    out.push(FormField {
        field: r,
        name: inh.name,
        label: inherited(d, r, b"TU").and_then(|t| text_of(d, &t)),
        kind,
        value,
        default,
        options,
        read_only: ff & 1 != 0,
        required: ff & 2 != 0,
        no_export: ff & 4 != 0,
        max_len: inherited(d, r, b"MaxLen").and_then(|m| m.as_f64()).map(|m| m.max(0.0) as usize),
        default_appearance: inherited(d, r, b"DA").and_then(|x| text_of(d, &x)),
        align: inherited(d, r, b"Q").and_then(|x| x.as_f64()).unwrap_or(0.0) as i64,
        selected,
        top_index: inherited(d, r, b"TI").and_then(|m| m.as_f64()).filter(|i| *i >= 0.0).map(|i| i as usize),
        actions: actions_of(d, r, &action_widgets),
        widgets,
    });
}

/// The order Tab goes through the fields' widgets: page by page, each page's annotation order
/// (radio groups once, at their first visible button). Read-only fields, read-only widgets and
/// buttons are skipped, and so are fields whose widgets are hidden or not shown, so a script that
/// hides a field takes it out of the keyboard's way.
pub fn tab_order(fields: &[FormField]) -> Vec<(usize, usize)> {
    let mut order: Vec<(usize, usize, usize, usize)> = Vec::new();
    for (fi, f) in fields.iter().enumerate() {
        if f.read_only || !f.kind.is_fillable() {
            continue;
        }
        for (wi, w) in f.widgets.iter().enumerate() {
            if w.read_only || !w.is_visible() {
                continue;
            }
            if f.kind == Kind::Radio && order.iter().any(|o| o.2 == fi) {
                break;
            }
            order.push((w.page.unwrap_or(usize::MAX), order.len(), fi, wi));
        }
    }
    order.sort_by_key(|o| (o.0, o.1));
    order.into_iter().map(|o| (o.2, o.3)).collect()
}

/// The fields that calculate, in the order `/AcroForm /CO` sets: the field refs exactly as the
/// form lists them. Without one, the fields whose `/AA` has a `/C` action, in field order.
pub fn calculation_order(d: &EditDoc) -> Vec<Ref> {
    let Some(af) = d.catalog().and_then(|c| d.dget(&c, b"AcroForm")).and_then(|a| a.as_dict().cloned()) else { return vec![] };
    let listed: Vec<Ref> = d.dget(&af, b"CO").and_then(|c| c.as_array().cloned()).unwrap_or_default().iter().filter_map(|x| x.as_ref()).collect();
    if !listed.is_empty() {
        return listed;
    }
    fields(d).into_iter().filter(|f| f.actions.iter().any(|(k, _)| k == "C")).map(|f| f.field).collect()
}

// ---- Appearances ----

/// A field's default appearance, parsed operator by operator: its font resource name, size (0:
/// fit), colour (`g`, `rg`, `k`, `sc`, `scn` and the `cs` that names their space) and the text
/// state operators (`Tc`, `Tw`, `Tz`, `TL`, `Ts`) a generated appearance must repeat.
#[derive(Clone, Debug)]
pub(crate) struct Da {
    font: Vec<u8>,
    size: f64,
    /// The colour space, as its `cs` operator.
    space: Option<String>,
    /// The non-stroking colour, as its operator.
    color: String,
    /// `Tc`, `Tw`, `Tz`, `TL` and `Ts`, in the order they were set.
    state: String,
}

impl Da {
    /// The operators that set up text drawing after `Tf`: the text state and the colour.
    fn text_state(&self) -> String {
        let mut s = self.state.clone();
        if let Some(space) = &self.space {
            s.push(' ');
            s.push_str(space);
        }
        if !self.color.is_empty() {
            s.push(' ');
            s.push_str(&self.color);
        }
        s.trim_start().to_string()
    }

    /// The `/DA` string these settings make.
    pub(crate) fn string(&self) -> String {
        let mut s = format!("/{} {:.2} Tf", String::from_utf8_lossy(&self.font), self.size);
        let state = self.text_state();
        if !state.is_empty() {
            s.push(' ');
            s.push_str(&state);
        }
        s
    }

    /// This appearance with a different font resource name, size or colour: each left as it is
    /// when none is given, so setting one part of a `/DA` keeps the others.
    pub(crate) fn patched(&self, font: Option<&str>, size: Option<f64>, color: Option<[f64; 3]>) -> String {
        let mut da = self.clone();
        if let Some(f) = font {
            da.font = f.trim_start_matches('/').as_bytes().to_vec();
        }
        if let Some(s) = size {
            da.size = s.max(0.0);
        }
        if let Some(c) = color {
            let c = c.map(|v| v.clamp(0.0, 1.0));
            da.color = format!("{:.3} {:.3} {:.3} rg", c[0], c[1], c[2]);
            da.space = None;
        }
        da.string()
    }
}

/// Whether a `/DA` token is an operand rather than an operator: a number or a name.
fn operand(tok: &str) -> bool {
    tok.starts_with('/') || tok.parse::<f64>().is_ok()
}

pub(crate) fn parse_da(s: &str) -> Da {
    let mut da = Da { font: b"Helv".to_vec(), size: 0.0, space: None, color: "0 g".into(), state: String::new() };
    let mut ops: Vec<&str> = Vec::new();
    for tok in s.split_whitespace() {
        if operand(tok) {
            ops.push(tok);
            continue;
        }
        match (tok, ops.as_slice()) {
            ("Tf", [name, size, ..]) => {
                da.font = name.trim_start_matches('/').as_bytes().to_vec();
                da.size = size.parse().unwrap_or(0.0);
            }
            ("Tc" | "Tw" | "Tz" | "TL" | "Ts", [v]) => {
                if !da.state.is_empty() {
                    da.state.push(' ');
                }
                let _ = write!(da.state, "{v} {tok}");
            }
            ("g" | "k", [v]) => da.color = format!("{v} {tok}"),
            ("rg", [r, g, b]) => da.color = format!("{r} {g} {b} rg"),
            ("sc" | "scn", [.., _]) if !ops.is_empty() => da.color = format!("{} {tok}", ops.join(" ")),
            ("cs", [name]) => da.space = Some(format!("{name} cs")),
            _ => {}
        }
        ops.clear();
    }
    da
}

/// How a widget is drawn: `/MK`'s background and border colours, `/BS`'s border width, the `/DA`'s
/// text colour and size (and its `Tc`/`Tw`/`Tz`/`TL`/`Ts`), `/Q`'s alignment, and `/MK /R`'s
/// turn. What an editable form and a freshly authored one share, so a field looks the same
/// whichever made it.
#[derive(Clone, Debug)]
pub(crate) struct Look {
    pub bg: Option<[f64; 3]>,
    pub bc: Option<[f64; 3]>,
    pub bw: f64,
    /// The text's colour, RGB 0..1 (for marks and on-screen typing).
    pub color: [f64; 3],
    /// The operators that paint text, kept as written (`sc`/`scn` and a colour space included).
    pub paint: String,
    pub align: i64,
    pub rotate: i64,
    /// `/MK /CA`: a push button's caption.
    pub caption: Option<String>,
}

/// A widget's look, from its own dictionary and the field's (and the form's `/DA` and `/Q`). A
/// widget's own `/DA` and `/Q` win over its field's: one field's widgets may be set at different
/// sizes (a form made by another tool puts them there), and each shows its text at its own.
pub(crate) fn look_of(d: &EditDoc, af: &Dict, field: Ref, w: Ref) -> Look {
    let wd = d.get_dict(w).unwrap_or_default();
    let mk = |key: &[u8]| -> Option<Obj> {
        let in_dict = |dict: &Dict| d.dget(dict, b"MK").and_then(|m| m.as_dict().and_then(|md| d.dget(md, key)));
        in_dict(&wd).or_else(|| d.get_dict(field).and_then(|fd| in_dict(&fd)))
    };
    let bg = mk(b"BG").and_then(|o| color_arr(d, &o));
    let bc = mk(b"BC").and_then(|o| color_arr(d, &o));
    let bs_w = |dict: &Dict| d.dget(dict, b"BS").and_then(|b| b.as_dict().and_then(|bd| d.dget(bd, b"W"))).and_then(|w| w.as_f64());
    let bw = bs_w(&wd).or_else(|| d.get_dict(field).and_then(|fd| bs_w(&fd))).unwrap_or(1.0).clamp(0.0, 24.0);
    let da = parse_da(&inherited(d, w, b"DA").or_else(|| d.dget(af, b"DA")).and_then(|x| text_of(d, &x)).unwrap_or_default());
    let align = inherited(d, w, b"Q").and_then(|x| x.as_f64()).or_else(|| d.dget(af, b"Q").and_then(|x| x.as_f64())).unwrap_or(0.0) as i64;
    let rotate = mk(b"R").and_then(|r| r.as_f64()).unwrap_or(0.0) as i64;
    let caption = mk(b"CA").and_then(|o| text_of(d, &o));
    Look { bg, bc, bw, color: rgb(&da.color), paint: da.text_state(), align: align.clamp(0, 2), rotate: rotate.rem_euclid(360) / 90 * 90, caption }
}

/// `/MK /BG` or `/BC`: grey, RGB or CMYK converted, 0..1.
fn color_arr(d: &EditDoc, o: &Obj) -> Option<[f64; 3]> {
    let v: Vec<f64> = d.resolve(o).as_array()?.iter().filter_map(|x| d.resolve(x).as_f64()).map(|v| v.clamp(0.0, 1.0)).collect();
    match v.as_slice() {
        [g] => Some([*g; 3]),
        [r, g, b] => Some([*r, *g, *b]),
        [c, m, y, k] => Some([(1.0 - c) * (1.0 - k), (1.0 - m) * (1.0 - k), (1.0 - y) * (1.0 - k)]),
        _ => None,
    }
}

/// The font a field's appearance uses, and its widths (1/1000 em) by WinAnsi code; `simple`
/// unless it's a Type0 font (which WinAnsi codes don't address).
pub(crate) struct Font {
    name: Vec<u8>,
    obj: Obj,
    widths: Vec<f64>,
    simple: bool,
}

fn font_for(d: &EditDoc, af: &Dict, field: Ref, da: &Da) -> Font {
    let dr = inherited(d, field, b"DR").or_else(|| d.dget(af, b"DR"));
    let entry = dr.and_then(|dr| dr.as_dict().and_then(|x| d.dget(x, b"Font"))).and_then(|f| f.as_dict().and_then(|x| x.get(&da.font).cloned()));
    let (name, obj) = match entry {
        Some(o) => (da.font.clone(), o),
        None => {
            // No such font in the form's resources: Helvetica.
            let mut f = Dict::new();
            f.set("Type", Obj::name(b"Font"));
            f.set("Subtype", Obj::name(b"Type1"));
            f.set("BaseFont", Obj::name(b"Helvetica"));
            f.set("Encoding", Obj::name(b"WinAnsiEncoding"));
            (b"Helv".to_vec(), Obj::Dict(f))
        }
    };
    let fd = d.resolve(&obj).as_dict().cloned().unwrap_or_default();
    let base = fd.name(b"BaseFont").unwrap_or(b"Helvetica").to_vec();
    let simple = fd.name(b"Subtype") != Some(b"Type0");
    let first = d.dget(&fd, b"FirstChar").and_then(|x| x.as_f64()).unwrap_or(0.0) as usize;
    let given: Vec<f64> = d.dget(&fd, b"Widths").and_then(|w| w.as_array().cloned()).unwrap_or_default().iter().filter_map(|x| d.resolve(x).as_f64()).collect();
    let widths = (0..256usize)
        .map(|c| {
            given.get(c.wrapping_sub(first)).copied().filter(|_| c >= first).or_else(|| super::stamp::standard_width(&base, c as u8)).unwrap_or(556.0)
        })
        .collect();
    Font { name, obj, widths, simple }
}

/// A character's WinAnsi code in a field's font (none for a Type0 font, or one WinAnsi lacks:
/// those are set in a fallback font, `scripts`).
fn code(f: &Font, c: char) -> Option<u8> {
    if !f.simple {
        return None;
    }
    super::stamp::win_ansi(&c.to_string()).ok().and_then(|b| b.first().copied())
}

fn width(l: &Line, size: f64) -> f64 {
    l.width / 1000.0 * size
}

/// Lines of at most `max` points: by words, a word alone on its line when it doesn't fit.
fn wrap(f: &Font, set: &mut Setter, text: &str, size: f64, max: f64) -> Vec<String> {
    let mut lines = Vec::new();
    for para in text.split('\n') {
        let mut line = String::new();
        let mut lw = 0.0;
        for word in para.split(' ') {
            let mut cw = if line.is_empty() { 0.0 } else { lw + f.widths[b' ' as usize] };
            if word.chars().all(|c| code(f, c).is_some()) {
                for c in word.chars() {
                    cw += f.widths[code(f, c).unwrap_or(b'?') as usize];
                }
            } else {
                cw += set.measure(word).unwrap_or(0.0);
            }
            if cw / 1000.0 * size <= max || line.is_empty() {
                if !line.is_empty() {
                    line.push(' ');
                }
                line.push_str(word);
                lw = cw;
            } else {
                lines.push(std::mem::take(&mut line));
                line = word.to_string();
                lw = if word.chars().all(|c| code(f, c).is_some()) {
                    word.chars().map(|c| f.widths[code(f, c).unwrap_or(b'?') as usize]).sum()
                } else {
                    set.measure(word).unwrap_or(0.0)
                };
            }
        }
        lines.push(line);
    }
    lines
}

/// `text` as a line of a field's appearance ('?' for what no font has).
fn line(set: &mut Setter, text: &str) -> Line {
    set.line(text).unwrap_or_else(|_| unreachable!("a missing character is drawn as ?"))
}

/// Points kept inside the border before text starts.
fn pad(look: &Look) -> f64 {
    2.0f64.max(look.bw + 1.0)
}

/// The start of a text field's appearance: marked content, clipped to inside the border.
fn clip(w: f64, h: f64, look: &Look) -> String {
    let p = pad(look);
    format!("/Tx BMC q {p:.2} {p:.2} {:.2} {:.2} re W n\n", (w - 2.0 * p).max(0.0), (h - 2.0 * p).max(0.0))
}

/// `/MK /BG` and `/MK /BC` (at `/BS /W`) inside the appearance, so every viewer shows the field
/// on a blank page, not only the one that generated it.
fn frame(w: f64, h: f64, look: &Look) -> String {
    let mut s = String::new();
    if let Some(bg) = look.bg {
        let _ = writeln!(s, "{:.3} {:.3} {:.3} rg 0 0 {w:.2} {h:.2} re f", bg[0], bg[1], bg[2]);
    }
    if look.bw > 0.0
        && let Some(bc) = look.bc
    {
        let b = look.bw;
        let _ = writeln!(s, "{:.3} {:.3} {:.3} RG {b:.2} w {:.2} {:.2} {:.2} {:.2} re S", bc[0], bc[1], bc[2], b / 2.0, b / 2.0, (w - b).max(0.0), (h - b).max(0.0));
    }
    s
}

/// A circle's path (`m` and four `c` segments), for radio buttons and round marks.
fn circle_path(cx: f64, cy: f64, r: f64) -> String {
    let k = r * 0.5523;
    let pts = [
        (cx + r, cy),
        (cx + r, cy + k),
        (cx + k, cy + r),
        (cx, cy + r),
        (cx - k, cy + r),
        (cx - r, cy + k),
        (cx - r, cy),
        (cx - r, cy - k),
        (cx - k, cy - r),
        (cx, cy - r),
        (cx + k, cy - r),
        (cx + r, cy - k),
        (cx + r, cy),
    ];
    let mut s = format!("{:.3} {:.3} m", pts[0].0, pts[0].1);
    for c in pts[1..].chunks(3) {
        let _ = write!(s, " {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c", c[0].0, c[0].1, c[1].0, c[1].1, c[2].0, c[2].1);
    }
    s
}

/// A radio button's round background and border.
fn circle_frame(w: f64, h: f64, look: &Look) -> String {
    let (cx, cy) = (w / 2.0, h / 2.0);
    let r = (w.min(h) / 2.0 - look.bw / 2.0).max(0.5);
    let mut s = String::new();
    if let Some(bg) = look.bg {
        let _ = writeln!(s, "{:.3} {:.3} {:.3} rg {} f", bg[0], bg[1], bg[2], circle_path(cx, cy, r));
    }
    if look.bw > 0.0
        && let Some(bc) = look.bc
    {
        let _ = writeln!(s, "{:.3} {:.3} {:.3} RG {:.2} w {} S", bc[0], bc[1], bc[2], look.bw, circle_path(cx, cy, r));
    }
    s
}

/// The mark inside a checked box or a selected radio button: vector paths, so no font has to match
/// (a check set in a symbol font showed as the wrong glyph in viewers without it).
fn mark_content(style: super::form_author::CheckStyle, radio: bool, look: &Look, w: f64, h: f64) -> String {
    use super::form_author::CheckStyle;
    let s = w.min(h);
    let c = look.color;
    let lw = (s * 0.11).max(0.8);
    if radio {
        let r = s * 0.24;
        return format!("{:.3} {:.3} {:.3} rg {} f\n", c[0], c[1], c[2], circle_path(w / 2.0, h / 2.0, r));
    }
    let mut out = format!("{:.3} {:.3} {:.3} rg {:.3} {:.3} {:.3} RG {lw:.2} w 1 J 1 j\n", c[0], c[1], c[2], c[0], c[1], c[2]);
    match style {
        CheckStyle::Check => {
            let _ = writeln!(out, "{:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l S", w * 0.2, h * 0.5, w * 0.42, h * 0.25, w * 0.8, h * 0.78);
        }
        CheckStyle::Cross => {
            let _ = writeln!(out, "{:.2} {:.2} m {:.2} {:.2} l S", w * 0.22, h * 0.22, w * 0.78, h * 0.78);
            let _ = writeln!(out, "{:.2} {:.2} m {:.2} {:.2} l S", w * 0.78, h * 0.22, w * 0.22, h * 0.78);
        }
        CheckStyle::Circle => {
            let _ = writeln!(out, "{} f", circle_path(w / 2.0, h / 2.0, s * 0.22));
        }
        CheckStyle::Square => {
            let _ = writeln!(out, "{:.2} {:.2} {:.2} {:.2} re f", w * 0.28, h * 0.28, w * 0.44, h * 0.44);
        }
        CheckStyle::Diamond => {
            let _ = writeln!(out, "{:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l {:.2} {:.2} l h f", w * 0.5, h * 0.22, w * 0.78, h * 0.5, w * 0.5, h * 0.78, w * 0.22, h * 0.5);
        }
        CheckStyle::Star => {
            let (cx, cy, ro, ri) = (w / 2.0, h / 2.0, s * 0.3, s * 0.13);
            out.push_str(&format!("{cx:.2} {:.2} m", cy + ro));
            for i in 1..10 {
                let r = if i % 2 == 0 { ro } else { ri };
                let a = std::f64::consts::FRAC_PI_2 + i as f64 * std::f64::consts::PI / 5.0;
                let _ = write!(out, " {:.2} {:.2} l", cx + r * a.cos(), cy + r * a.sin());
            }
            out.push_str(" h f\n");
        }
    }
    out
}

/// The style a check box was authored with (`/CStyle`; a check when absent, as other tools draw).
pub(crate) fn style_of(d: &EditDoc, field: Ref, wd: &Dict) -> super::form_author::CheckStyle {
    use super::form_author::CheckStyle;
    let n = d.dget(wd, b"CStyle").or_else(|| d.get_dict(field).and_then(|fd| d.dget(&fd, b"CStyle"))).and_then(|o| o.as_name().map(|n| n.to_vec()));
    match n.as_deref() {
        Some(b"Cross") => CheckStyle::Cross,
        Some(b"Circle") => CheckStyle::Circle,
        Some(b"Square") => CheckStyle::Square,
        Some(b"Diamond") => CheckStyle::Diamond,
        Some(b"Star") => CheckStyle::Star,
        _ => CheckStyle::Check,
    }
}

/// What a list box shows: its options, the chosen ones and the first one shown.
struct ListView<'a> {
    opts: &'a [(String, String)],
    chosen: &'a [String],
    top: usize,
}

/// A list box's normal appearance: its options from the top index, the chosen ones marked.
fn list_content(f: &Font, set: &mut Setter, da: &Da, view: ListView<'_>, look: &Look, (w, h): (f64, f64)) -> String {
    let ListView { opts, chosen, top } = view;
    let mut s = frame(w, h, look);
    s.push_str(&clip(w, h, look));
    let p = pad(look);
    let fname = String::from_utf8_lossy(&f.name).into_owned();
    let size = if da.size > 0.0 { da.size } else { 12f64.min((h - 2.0 * p).max(4.0)) };
    let lead = size * 1.25;
    let mut y = h - p;
    for (export, label) in opts.iter().skip(top.min(opts.len())) {
        if y - lead < 0.0 {
            break;
        }
        if chosen.contains(export) {
            let _ = writeln!(s, "0.72 0.82 0.95 rg {p:.2} {:.2} {:.2} {:.2} re f", y - lead, (w - 2.0 * p).max(0.0), lead);
        }
        let l = line(set, label);
        let x = match look.align {
            1 => (w - width(&l, size)) / 2.0,
            2 => w - p - width(&l, size),
            _ => p,
        };
        let _ = writeln!(s, "BT /{fname} {size:.2} Tf {} {x:.2} {:.2} Td {} ET", look.paint, y - size * 0.95, set.show(&l, &fname, size));
        y -= lead;
    }
    s.push_str("Q EMC\n");
    s
}

/// The size a text field's `text` is set at in a `w` x `h` box: the `/DA` size, else fitted (several
/// lines: the largest up to 12 pt whose wrapped lines fit the height; one line: 85% of the box
/// inside, 4 to 12 pt, smaller to fit the width but for a comb's cells).
fn fit(f: &Font, set: &mut Setter, da: &Da, kind: &Kind, text: &str, (w, h): (f64, f64), look: &Look) -> f64 {
    if da.size > 0.0 {
        return da.size;
    }
    let p = pad(look);
    let avail = (w - 2.0 * p).max(1.0);
    let (multiline, comb) = match kind {
        Kind::Text { multiline, comb, .. } => (*multiline, *comb),
        _ => (false, false),
    };
    if multiline {
        let mut size = 12.0;
        while size > 4.0 && wrap(f, set, text, size, avail).len() as f64 * size * 1.15 > h - 2.0 * p {
            size -= 0.5;
        }
        return size;
    }
    let size = ((h - 2.0 * p) * 0.85).clamp(4.0, 12.0);
    let tw = width(&line(set, text), size);
    if !comb && tw > avail { (size * avail / tw).max(4.0) } else { size }
}

/// The normal appearance of a text field or combo box showing `shown`, in a `w` x `h` box.
fn text_content(f: &Font, set: &mut Setter, da: &Da, field: &FormField, shown: &str, (w, h): (f64, f64), look: &Look) -> String {
    let mut s = frame(w, h, look);
    s.push_str(&clip(w, h, look));
    let p = pad(look);
    let fname = String::from_utf8_lossy(&f.name).into_owned();
    let (multiline, comb, password) = match &field.kind {
        Kind::Text { multiline, comb, password } => (*multiline, *comb, *password),
        _ => (false, false, false),
    };
    let max_len = field.max_len;
    let text: String = if password {
        let mask = if set.can('\u{2022}') { '\u{2022}' } else { '*' };
        std::iter::repeat_n(mask, shown.chars().count()).collect()
    } else {
        shown.to_string()
    };
    let color = &look.paint;
    let avail = (w - 2.0 * p).max(1.0);
    if multiline {
        let size = fit(f, set, da, &field.kind, &text, (w, h), look);
        let lines = wrap(f, set, &text, size, avail);
        let _ = writeln!(s, "BT /{fname} {size:.2} Tf {color}");
        let (mut lx, mut ly) = (0.0, 0.0);
        for (i, text) in lines.iter().enumerate() {
            let l = line(set, text);
            let x = match look.align {
                1 => (w - width(&l, size)) / 2.0,
                2 => w - p - width(&l, size),
                _ => p,
            };
            let y = if i == 0 { h - p - size * 0.95 } else { ly - size * 1.15 };
            let _ = writeln!(s, "{:.2} {:.2} Td {}", x - lx, y - ly, set.show(&l, &fname, size));
            (lx, ly) = (x, y);
        }
        s.push_str("ET Q EMC\n");
        return s;
    }
    let b = line(set, &text);
    let size = fit(f, set, da, &field.kind, &text, (w, h), look);
    let y = (h - size * 0.7) / 2.0;
    match (comb, max_len) {
        (true, Some(n)) if n > 0 => {
            // One character per cell, centred, with the cells' rules.
            let cell = w / n as f64;
            let widest = text.chars().map(|c| f.widths[code(f, c).unwrap_or(b'0') as usize]).fold(1.0, f64::max);
            let size = size.min((cell * 0.78) / (widest / 1000.0).max(0.01)).max(2.0);
            if let Some(line_color) = look.bc {
                let _ = writeln!(s, "{:.3} {:.3} {:.3} RG 0.5 w", line_color[0], line_color[1], line_color[2]);
                for i in 1..n {
                    let x = cell * i as f64;
                    let _ = writeln!(s, "{x:.2} {:.2} m {x:.2} {:.2} l S", p, h - p);
                }
            }
            let _ = writeln!(s, "BT /{fname} {size:.2} Tf {color}");
            let mut last = 0.0;
            for (i, c) in text.chars().take(n).enumerate() {
                let c = line(set, &c.to_string());
                let x = cell * i as f64 + (cell - width(&c, size)) / 2.0;
                let _ = writeln!(s, "{:.2} {:.2} Td {}", x - last, if i == 0 { y } else { 0.0 }, set.show(&c, &fname, size));
                last = x;
            }
            s.push_str("ET Q EMC\n");
        }
        _ => {
            let tw = width(&b, size);
            let x = match look.align {
                1 => (w - tw) / 2.0,
                2 => w - p - tw,
                _ => p,
            };
            let _ = writeln!(s, "BT /{fname} {size:.2} Tf {color} {x:.2} {y:.2} Td {} ET Q EMC", set.show(&b, &fname, size));
        }
    }
    s
}

/// A push button's `/MK /I`: the picture it shows, its natural box and whether it is an Image
/// XObject (whose unit square the appearance has to scale) rather than a Form XObject.
fn button_icon(d: &mut EditDoc, wd: &Dict, caption: &str) -> Option<(Ref, [f64; 4], bool)> {
    let mk = d.dget(wd, b"MK")?.as_dict()?.clone();
    let icon = mk.get(b"I")?.clone();
    let tp = mk.get(b"TP").and_then(|o| d.resolve(o).as_f64()).unwrap_or(0.0) as i64;
    // /TP 1 is the icon alone; an older button may leave the caption empty instead.
    if tp != 1 && !caption.is_empty() {
        return None;
    }
    let icon_ref = match icon {
        Obj::Ref(r) if d.get(r).is_some() => r,
        other => d.add(d.resolve(&other)),
    };
    let dict = match d.get(icon_ref)? {
        Obj::Stream(s) => s.dict,
        _ => return None,
    };
    match dict.name(b"Subtype").map(|n| n.to_vec()).as_deref() {
        Some(b"Image") => {
            let w = d.dget(&dict, b"Width").and_then(|o| o.as_f64())?;
            let h = d.dget(&dict, b"Height").and_then(|o| o.as_f64())?;
            (w > 0.0 && h > 0.0).then_some((icon_ref, [0.0, 0.0, w, h], true))
        }
        Some(b"Form") => {
            let v: Vec<f64> = d.dget(&dict, b"BBox").and_then(|o| o.as_array().cloned()).unwrap_or_default().iter().filter_map(|x| d.resolve(x).as_f64()).collect();
            if v.len() < 4 {
                return None;
            }
            let bb = [v[0].min(v[2]), v[1].min(v[3]), v[0].max(v[2]), v[1].max(v[3])];
            (bb[2] - bb[0] > 0.0 && bb[3] - bb[1] > 0.0).then_some((icon_ref, bb, false))
        }
        _ => None,
    }
}

/// A push button's appearance with a picture: its fill, the icon scaled proportionally and centred
/// inside the border, then the border over it. `is_image` scales the unit square an Image XObject
/// paints by the icon's pixel size.
fn icon_content(bbox: [f64; 4], is_image: bool, (w, h): (f64, f64), look: &Look) -> String {
    let mut s = String::new();
    if let Some(bg) = look.bg {
        let _ = writeln!(s, "{:.3} {:.3} {:.3} rg 0 0 {w:.2} {h:.2} re f", bg[0], bg[1], bg[2]);
    }
    let inset = if look.bc.is_some() { look.bw.min(w / 4.0).min(h / 4.0) } else { 0.0 };
    let (iw, ih) = ((w - 2.0 * inset).max(0.01), (h - 2.0 * inset).max(0.01));
    let (icon_w, icon_h) = ((bbox[2] - bbox[0]).max(0.01), (bbox[3] - bbox[1]).max(0.01));
    let k = (iw / icon_w).min(ih / icon_h);
    let ox = inset + (iw - icon_w * k) / 2.0 - bbox[0] * k;
    let oy = inset + (ih - icon_h * k) / 2.0 - bbox[1] * k;
    if is_image {
        let _ = writeln!(s, "q {:.4} 0 0 {:.4} {ox:.4} {oy:.4} cm /I0 Do Q", icon_w * k, icon_h * k);
    } else {
        let _ = writeln!(s, "q {k:.4} 0 0 {k:.4} {ox:.4} {oy:.4} cm /I0 Do Q");
    }
    if look.bw > 0.0
        && let Some(bc) = look.bc
    {
        let b = look.bw;
        let _ = writeln!(s, "{:.3} {:.3} {:.3} RG {b:.2} w {:.2} {:.2} {:.2} {:.2} re S", bc[0], bc[1], bc[2], b / 2.0, b / 2.0, (w - b).max(0.0), (h - b).max(0.0));
    }
    s
}

/// A push button's appearance: its frame and its `/MK /CA` caption, centred and wrapped.
fn push_content(f: &Font, set: &mut Setter, da: &Da, caption: &str, (w, h): (f64, f64), look: &Look) -> String {
    let mut s = frame(w, h, look);
    if caption.is_empty() {
        return s;
    }
    let p = pad(look);
    let fname = String::from_utf8_lossy(&f.name).into_owned();
    let size = if da.size > 0.0 { da.size } else { ((h - 2.0 * p) * 0.5).clamp(4.0, 12.0) };
    let lines = wrap(f, set, caption, size, (w - 2.0 * p).max(1.0));
    let lead = size * 1.2;
    let top = h / 2.0 + (lines.len() as f64 - 1.0) * lead / 2.0 - size * 0.7;
    let _ = writeln!(s, "/Tx BMC q {p:.2} {p:.2} {:.2} {:.2} re W n BT /{fname} {size:.2} Tf {}", (w - 2.0 * p).max(0.0), (h - 2.0 * p).max(0.0), look.paint);
    // Each Td moves from the previous line's start, not from the text origin.
    let (mut lx, mut ly) = (0.0, 0.0);
    for (i, text) in lines.iter().enumerate() {
        let l = line(set, text);
        let x = (w - width(&l, size)) / 2.0;
        let y = top - i as f64 * lead;
        let _ = writeln!(s, "{:.2} {:.2} Td {}", x - lx, y - ly, set.show(&l, &fname, size));
        (lx, ly) = (x, y);
    }
    s.push_str("ET Q EMC\n");
    s
}

/// A signature field's appearance: its frame and a faint line to sign on.
fn sig_content(f: &Font, set: &mut Setter, da: &Da, (w, h): (f64, f64), look: &Look) -> String {
    let mut s = frame(w, h, look);
    let p = pad(look);
    let fname = String::from_utf8_lossy(&f.name).into_owned();
    let size = if da.size > 0.0 { da.size } else { (h * 0.2).clamp(5.0, 9.0) };
    let color = "0.55 0.55 0.55";
    let _ = writeln!(s, "{color} RG 0.7 w {p:.2} {:.2} m {:.2} {:.2} l S", (h * 0.3).max(p), (w - p).max(p), (h * 0.3).max(p));
    let label = line(set, "Signature");
    let _ = writeln!(s, "BT /{fname} {size:.2} Tf {color} rg {p:.2} {:.2} Td {} ET", h - p - size, set.show(&label, &fname, size));
    s
}

pub(crate) fn form_xobject(w: f64, h: f64, content: String, font: Option<&Font>, fallbacks: &[(Vec<u8>, Ref)]) -> Obj {
    let mut f = Dict::new();
    f.set("Type", Obj::name(b"XObject"));
    f.set("Subtype", Obj::name(b"Form"));
    f.set("BBox", Obj::Array(vec![Obj::Int(0), Obj::Int(0), real(w), real(h)]));
    let mut res = Dict::new();
    if let Some(font) = font {
        let mut fonts = Dict::new();
        fonts.set(font.name.clone(), font.obj.clone());
        for (name, r) in fallbacks {
            fonts.set(name.clone(), Obj::Ref(*r));
        }
        res.set("Font", Obj::Dict(fonts));
    }
    f.set("Resources", Obj::Dict(res));
    Obj::Stream(Box::new(StreamObj { dict: f, data: Data::Bytes(content.into_bytes().into()) }))
}

/// A check box or radio button's appearances: both states, each with the box (or circle) and its
/// background, and the mark in the on state. Viewers that ignore `/NeedAppearances` still show an
/// unchecked box, and no symbol font is needed for the mark.
pub(crate) fn check_states(d: &mut EditDoc, on: &str, radio: bool, style: super::form_author::CheckStyle, look: &Look, w: f64, h: f64) -> Obj {
    let mut base = look.clone();
    if base.bg.is_none() && base.bc.is_none() {
        base.bg = Some([1.0; 3]);
        base.bc = Some([0.4; 3]);
    }
    let boxed = if radio { circle_frame(w, h, &base) } else { frame(w, h, &base) };
    let on_ref = d.add(form_xobject(w, h, format!("{boxed}{}", mark_content(style, radio, &base, w, h)), None, &[]));
    let off_ref = d.add(form_xobject(w, h, boxed, None, &[]));
    let mut n = Dict::new();
    n.set(on.as_bytes(), on_ref);
    n.set("Off", off_ref);
    let mut ap = Dict::new();
    ap.set("N", Obj::Dict(n));
    Obj::Dict(ap)
}

pub fn certification(d: &EditDoc) -> Option<u8> {
    // Security invariant: only a structurally signed signature dictionary may certify this
    // document. A /DocMDP with no /ByteRange, or with an empty or all-zero /Contents, is an
    // unsigned or placeholder dictionary (a forgery attempt) and is refused. /P is still not
    // cryptographically authenticated until full PKCS#7 signature and /ByteRange file-coverage
    // digest verification lands, so callers must treat the level as structural/advisory and
    // never as verified certification.
    let perms = d.catalog()?.get(b"Perms").map(|p| d.resolve(p))?.as_dict().cloned()?;
    let sig = d.resolve(perms.get(b"DocMDP")?).as_dict().cloned()?;
    if !structurally_signed(d, &sig) {
        return None;
    }
    let refs = sig.get(b"Reference").map(|r| d.resolve(r)).and_then(|r| r.as_array().cloned()).unwrap_or_default();
    let params = refs
        .iter()
        .filter_map(|r| d.resolve(r).as_dict().cloned())
        .find(|r| r.name(b"TransformMethod") == Some(b"DocMDP"))?
        .get(b"TransformParams")
        .map(|t| d.resolve(t))
        .and_then(|t| t.as_dict().cloned())?;
    let p = params
        .get(b"P")
        .map(|p| d.resolve(p))
        .and_then(|p| p.as_f64())
        .filter(|p| p.is_finite())
        .unwrap_or(2.0);
    Some(p.clamp(1.0, 3.0) as u8)
}

/// Whether `sig` looks like a real signature: a `/ByteRange` of four non-negative integers whose
/// two ranges are non-empty and do not overlap, and a `/Contents` string with at least one
/// non-zero byte (hex strings are zero-padded, so unsigned placeholders are all zero).
fn structurally_signed(d: &EditDoc, sig: &Dict) -> bool {
    let Some(range) = sig.get(b"ByteRange").map(|r| d.resolve(r)).and_then(|r| r.as_array().cloned()) else {
        return false;
    };
    if range.len() != 4 {
        return false;
    }
    let mut n = [0i64; 4];
    for (slot, o) in n.iter_mut().zip(&range) {
        match d.resolve(o) {
            Obj::Int(i) if i >= 0 => *slot = i,
            _ => return false,
        }
    }
    let [a, b, c, after] = n;
    if b == 0 || after == 0 {
        return false;
    }
    if a.checked_add(b).is_none_or(|end| c < end) {
        return false;
    }
    let Some(Obj::Str(contents)) = sig.get(b"Contents").map(|c| d.resolve(c)) else {
        return false;
    };
    !contents.is_empty() && contents.iter().any(|&byte| byte != 0)
}

/// Write `values` to their fields, with fresh appearances for their widgets. The form's XFA (which
/// would show other values in readers that prefer it) and usage-rights signatures (which filling
/// breaks) go: the AcroForm is what's filled. A certification (/Perms /DocMDP) stays: whether filling
/// keeps it valid is the signer's choice (`certification`), never this one's.
pub fn set(d: &mut EditDoc, values: &[(Ref, Value)]) -> Result<()> {
    let all = fields(d);
    let cat_ref = d.root().ok_or_else(|| invalid("no catalog"))?;
    let mut cat = d.get_dict(cat_ref).ok_or_else(|| invalid("no catalog"))?;
    let af_obj = cat.get(b"AcroForm").cloned().ok_or_else(|| invalid("the document has no form"))?;
    let mut af = d.resolve(&af_obj).as_dict().cloned().unwrap_or_default();
    for (r, v) in values {
        let f = all.iter().find(|f| f.field == *r).ok_or_else(|| invalid("no such form field"))?;
        if f.read_only {
            return Err(invalid(format!("{} is read-only", f.name)));
        }
        fill(d, &af, f, v)?;
    }
    if af.remove(b"XFA").is_some() {
        match af_obj {
            Obj::Ref(ar) => d.set(ar, Obj::Dict(af)),
            _ => cat.set("AcroForm", Obj::Dict(af)),
        }
    }
    if let Some(p) = cat.get(b"Perms").cloned() {
        let mut perms = d.resolve(&p).as_dict().cloned().unwrap_or_default();
        let had = perms.remove(b"UR3").is_some() | perms.remove(b"UR").is_some();
        match (had, perms.0.is_empty(), p) {
            (false, _, _) => {}
            (true, true, _) => {
                cat.remove(b"Perms");
            }
            (true, false, Obj::Ref(r)) => d.set(r, Obj::Dict(perms)),
            (true, false, _) => cat.set("Perms", Obj::Dict(perms)),
        }
    }
    if d.get_dict(cat_ref).as_ref() != Some(&cat) {
        d.set(cat_ref, Obj::Dict(cat));
    }
    Ok(())
}

/// Whether a field above `r` carries `key`: then a cleared value must be written empty here,
/// not removed, or the parent's value would show through.
fn ancestor_has(d: &EditDoc, r: Ref, key: &[u8]) -> bool {
    let mut cur = d.get_dict(r).and_then(|x| x.get(b"Parent").and_then(|p| p.as_ref()));
    let mut seen = HashSet::new();
    for _ in 0..32 {
        let Some(r) = cur else { return false };
        if !seen.insert(r) {
            return false;
        }
        let Some(dict) = d.get_dict(r) else { return false };
        if dict.has(key) {
            return true;
        }
        cur = dict.get(b"Parent").and_then(|p| p.as_ref());
    }
    false
}

/// Write a value to a field's `/V` (and `/AS`, `/I`). `plain` keeps filling's older behaviour,
/// which a replayed journal expects; a script's change also clears `/RV`, so a rich-text reader
/// doesn't keep showing the old content.
fn write_value(d: &mut EditDoc, f: &FormField, v: &Value, plain: bool) -> Result<()> {
    let mut field = d.get_dict(f.field).ok_or_else(|| invalid("field object missing"))?;
    match (&f.kind, v) {
        (Kind::Check | Kind::Radio, Value::On(on)) => {
            if let Some(on) = on
                && !f.widgets.iter().any(|w| w.on.as_ref() == Some(on))
            {
                return Err(invalid(format!("{} has no state {on}", f.name)));
            }
            field.set("V", Obj::name(on.as_deref().unwrap_or("Off").as_bytes()));
        }
        (Kind::Text { .. }, Value::Text(t)) => {
            // Cleared, a field with a /DV gets an empty /V: dropping /V would leave the field
            // showing its default as its value, which isn't what clearing it means. So does one
            // whose parent holds /V, or the parent's value would show through.
            if t.is_empty() && inherited(d, f.field, b"DV").is_none() && (plain || !ancestor_has(d, f.field, b"V")) {
                field.remove(b"V");
            } else {
                field.set("V", Obj::Str(encode_text(t)));
            }
        }
        (Kind::Combo { .. } | Kind::List { .. }, Value::Choice(c)) => {
            match c.as_slice() {
                [] if inherited(d, f.field, b"DV").is_none() && (plain || !ancestor_has(d, f.field, b"V")) => {
                    field.remove(b"V");
                }
                [] => field.set("V", Obj::Str(encode_text(""))),
                [one] => field.set("V", Obj::Str(encode_text(one))),
                many => field.set("V", Obj::Array(many.iter().map(|x| Obj::Str(encode_text(x))).collect())),
            }
            if matches!(f.kind, Kind::List { .. }) {
                let idx: Vec<Obj> = f.options.iter().enumerate().filter(|(_, (e, _))| c.contains(e)).map(|(i, _)| Obj::Int(i as i64)).collect();
                field.set("I", Obj::Array(idx));
            }
        }
        _ => return Err(invalid(format!("{} can't take that value", f.name))),
    }
    if !plain {
        field.remove(b"RV");
        if ancestor_has(d, f.field, b"RV") {
            field.set("RV", Obj::Str(Vec::new()));
        }
    }
    d.set(f.field, Obj::Dict(field));
    Ok(())
}

fn fill(d: &mut EditDoc, af: &Dict, f: &FormField, v: &Value) -> Result<()> {
    write_value(d, f, v, true)?;
    for w in &f.widgets {
        appear(d, af, f, w, v, None, true)?;
    }
    Ok(())
}

/// How a text widget shows its text, for typing over it in place: the size its appearance uses in
/// points (0: fitted to the box), its alignment (`/Q`: 0 left, 1 centred, 2 right), its colour
/// (RGB, 0..1), and the text's turn on the page as shown, clockwise in degrees (0, 90, 180 or 270:
/// the page's `/Rotate` less the widget's `/MK /R`). `PAD` points inside the box, as drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextLook {
    pub size: f64,
    pub align: i64,
    pub color: [f64; 3],
    pub turn: i32,
}

/// A text widget's look (`TextLook`).
pub fn text_look(d: &EditDoc, w: &Widget) -> TextLook {
    let af = d.catalog().and_then(|c| d.dget(&c, b"AcroForm")).and_then(|a| a.as_dict().cloned()).unwrap_or_default();
    let da = parse_da(&inherited(d, w.annot, b"DA").or_else(|| d.dget(&af, b"DA")).and_then(|x| text_of(d, &x)).unwrap_or_default());
    let align = inherited(d, w.annot, b"Q").and_then(|x| x.as_f64()).or_else(|| d.dget(&af, b"Q").and_then(|x| x.as_f64())).unwrap_or(0.0) as i64;
    let mk = d.get_dict(w.annot).and_then(|wd| d.dget(&wd, b"MK")).and_then(|mk| mk.as_dict().and_then(|m| d.dget(m, b"R")).and_then(|r| r.as_f64())).unwrap_or(0.0) as i32;
    let rotate = w.page.and_then(|p| d.page(p).ok()).map_or(0, |pr| super::PageGeom::of(d, pr).rotate);
    TextLook { size: da.size.max(0.0), align: align.clamp(0, 2), color: rgb(&da.color), turn: (rotate - mk).rem_euclid(360) / 90 * 90 }
}

/// The size in points text widget `w` of field `f` shows `text` at, as its appearance sets it: the
/// widget's `/DA` size, else its field's, else fitted to the box (`fit`, with the field's font).
/// What every app types over a widget at, so the text keeps its size as it's committed.
pub fn text_size(d: &EditDoc, f: &FormField, w: &Widget, text: &str) -> f64 {
    let af = d.catalog().and_then(|c| d.dget(&c, b"AcroForm")).and_then(|a| a.as_dict().cloned()).unwrap_or_default();
    let da = parse_da(&inherited(d, w.annot, b"DA").or_else(|| d.dget(&af, b"DA")).and_then(|x| text_of(d, &x)).unwrap_or_default());
    if da.size > 0.0 {
        return da.size;
    }
    // The appearance's box, as `appear` takes it: the widget's, turned with it (/MK /R).
    let wd = d.get_dict(w.annot).unwrap_or_default();
    let look = look_of(d, &af, f.field, w.annot);
    let user = wd.get(b"Rect").and_then(|r| rect_of(d, r)).unwrap_or(w.rect);
    let turn = look.rotate;
    let (mut bw, mut bh) = (user[2] - user[0], user[3] - user[1]);
    if turn.rem_euclid(180) == 90 {
        std::mem::swap(&mut bw, &mut bh);
    }
    let font = font_for(d, &af, f.field, &da);
    let shown = if matches!(f.kind, Kind::Text { password: true, .. }) { "*".repeat(text.chars().count()) } else { text.to_string() };
    let own = field_has_own_font(d, f.field);
    let (encode, widths) = (|c: char| if own { None } else { code(&font, c) }, |c: u8| font.widths[c as usize]);
    let mut set = Setter::new(&shown, &encode, &widths, Some(b'?'));
    seed_field_font(d, f.field, &mut set);
    fit(&font, &mut set, &da, &f.kind, &shown, (bw, bh), &look)
}

/// A `/DA` colour's operators (`g`, `rg`, `k`, or `sc`/`scn` with 1, 3 or 4 components) as
/// RGB, 0..1; black when unreadable.
pub(crate) fn rgb(ops: &str) -> [f64; 3] {
    let n: Vec<f64> = ops.split_whitespace().filter_map(|t| t.parse().ok()).map(|v: f64| v.clamp(0.0, 1.0)).collect();
    match (ops.split_whitespace().last(), n.as_slice()) {
        (Some("g" | "sc" | "scn"), [g]) => [*g; 3],
        (Some("rg" | "sc" | "scn"), [r, g, b]) => [*r, *g, *b],
        (Some("k" | "sc" | "scn"), [c, m, y, k]) => [(1.0 - c) * (1.0 - k), (1.0 - m) * (1.0 - k), (1.0 - y) * (1.0 - k)],
        _ => [0.0; 3],
    }
}

/// Whether a field sets its text entirely in its own face (so the base font's codes aren't used,
/// and every character is shaped by the embedded one).
fn field_has_own_font(d: &EditDoc, field: Ref) -> bool {
    d.get_dict(field).is_some_and(|fd| fd.has(b"ReaderFontFile") || fd.has(b"ReaderFontFamily"))
}

/// Offer a field's own face (an embedded font file or a system family, kept beside its
/// dictionary by `form_author`) to a text setter, so a fill draws the text in it again.
fn seed_field_font(d: &EditDoc, field: Ref, set: &mut Setter) {
    let Some(fd) = d.get_dict(field) else { return };
    if let Some(name) = fd.get(b"ReaderFontFamily").and_then(|o| text_of(d, o)) {
        if let Some((data, index)) = reader_core::fonts::family(&name, false, false) {
            let _ = set.seed(data, index);
        }
        return;
    }
    let Some(file) = fd.get(b"ReaderFontFile") else { return };
    let Obj::Stream(sd) = d.resolve(file) else { return };
    let Some(bytes) = d.stream_decoded(&sd) else { return };
    if bytes.is_empty() {
        return;
    }
    let index = fd.get(b"ReaderFontIndex").and_then(|o| d.resolve(o).as_f64()).unwrap_or(0.0).max(0.0) as u32;
    let _ = set.seed(std::sync::Arc::new(bytes), index);
}

/// Merge `generated`'s normal states into widget `wd`'s appearance, keeping the states the
/// widget already had (a radio group keeps every button's) and its down/rollover appearances.
fn merge_states(d: &mut EditDoc, wd: &mut Dict, generated: Obj) {
    let Obj::Dict(made) = generated else { return };
    let Some(Obj::Dict(states)) = made.get(b"N") else { return };
    let (ap_ref, mut ap) = sub_dict(d, wd, b"AP");
    let n_ref = ap.get(b"N").and_then(|n| n.as_ref());
    let mut n = match ap.get(b"N").map(|o| d.resolve(o)) {
        Some(Obj::Dict(n)) => n,
        _ => Dict::new(),
    };
    for (k, v) in states.iter() {
        n.set(k.clone(), v.clone());
    }
    put_sub(d, &mut ap, b"N", n_ref, n);
    match ap_ref {
        Some(r) => d.set(r, Obj::Dict(ap)),
        None => wd.set("AP", Obj::Dict(ap)),
    }
}

/// Give widget `w` of field `f` the appearance of value `v`, showing `shown` when that's given
/// (a Format script's text) while `/V` keeps the raw value. `force` writes it even when the
/// widget already has one for its state (authoring and edits do; filling only when needed).
fn appear(d: &mut EditDoc, af: &Dict, f: &FormField, w: &Widget, v: &Value, shown: Option<&str>, force: bool) -> Result<()> {
    let mut wd = d.get_dict(w.annot).ok_or_else(|| invalid("widget object missing"))?;
    let user = wd.get(b"Rect").and_then(|r| rect_of(d, r)).unwrap_or([0.0; 4]);
    let look = look_of(d, af, f.field, w.annot);
    // The appearance's box: the widget's, turned with it (/MK /R).
    let (mut bw, mut bh) = (user[2] - user[0], user[3] - user[1]);
    if look.rotate.rem_euclid(180) == 90 {
        std::mem::swap(&mut bw, &mut bh);
    }
    match (&f.kind, v) {
        (Kind::Check | Kind::Radio, Value::On(on)) => {
            let mine = w.on.clone().unwrap_or_else(|| "Yes".into());
            let has = d.dget(&wd, b"AP").and_then(|ap| ap.as_dict().and_then(|a| d.dget(a, b"N"))).and_then(|n| n.as_dict().map(|n| n.has(mine.as_bytes()))).unwrap_or(false);
            if force || !has {
                let style = style_of(d, f.field, &wd);
                let generated = check_states(d, &mine, f.kind == Kind::Radio, style, &look, bw, bh);
                merge_states(d, &mut wd, generated);
            }
            wd.set("AS", Obj::name(if on.as_deref() == Some(mine.as_str()) { mine.as_bytes() } else { b"Off" }));
        }
        (Kind::Text { .. } | Kind::Combo { .. } | Kind::List { .. }, _) => {
            let da = parse_da(&inherited(d, w.annot, b"DA").or_else(|| d.dget(af, b"DA")).and_then(|x| text_of(d, &x)).unwrap_or_default());
            let font = font_for(d, af, f.field, &da);
            let shown = shown.map(str::to_string).unwrap_or_else(|| match v {
                Value::Text(t) => t.clone(),
                Value::Choice(_) if matches!(f.kind, Kind::List { .. }) => f.options.iter().map(|(_, l)| l.as_str()).collect::<Vec<_>>().join("\n"),
                Value::Choice(c) => c.first().map(|e| f.options.iter().find(|(x, _)| x == e).map_or(e.clone(), |(_, s)| s.clone())).unwrap_or_default(),
                Value::On(_) => String::new(),
            });
            // What the field's font lacks is set in a font of the system's that has it, embedded.
            let own = field_has_own_font(d, f.field);
            let (encode, widths) = (|c: char| if own { None } else { code(&font, c) }, |c: u8| font.widths[c as usize]);
            let mut set = Setter::new(&shown, &encode, &widths, Some(b'?'));
            seed_field_font(d, f.field, &mut set);
            let content = match v {
                Value::Choice(c) if matches!(f.kind, Kind::List { .. }) => {
                    let top = f.top_index.unwrap_or(0);
                    list_content(&font, &mut set, &da, ListView { opts: &f.options, chosen: c, top }, &look, (bw, bh))
                }
                _ => text_content(&font, &mut set, &da, f, &shown, (bw, bh), &look),
            };
            let fallbacks = set.fonts(d);
            let mut xo = form_xobject(bw, bh, content, Some(&font), &fallbacks);
            if look.rotate != 0
                && let Obj::Stream(s) = &mut xo
            {
                let m = match look.rotate.rem_euclid(360) {
                    90 => [0.0, 1.0, -1.0, 0.0, bh, 0.0],
                    180 => [-1.0, 0.0, 0.0, -1.0, bw, bh],
                    _ => [0.0, -1.0, 1.0, 0.0, 0.0, bw],
                };
                s.dict.set("Matrix", Obj::Array(m.iter().map(|x| real(*x)).collect()));
            }
            let r = d.add(xo);
            let (ap_ref, mut ap) = sub_dict(d, &wd, b"AP");
            ap.set("N", r);
            match ap_ref {
                Some(ar) => d.set(ar, Obj::Dict(ap)),
                None => wd.set("AP", Obj::Dict(ap)),
            }
        }
        (Kind::PushButton, _) | (Kind::Signature, _) => {
            // Push buttons draw their caption; signature fields a faint line to sign on.
            let da = parse_da(&inherited(d, w.annot, b"DA").or_else(|| d.dget(af, b"DA")).and_then(|x| text_of(d, &x)).unwrap_or_default());
            let font = font_for(d, af, f.field, &da);
            let caption = look.caption.clone().unwrap_or_default();
            let own = field_has_own_font(d, f.field);
            let (encode, widths) = (|c: char| if own { None } else { code(&font, c) }, |c: u8| font.widths[c as usize]);
            let mut set = Setter::new(&caption, &encode, &widths, Some(b'?'));
            seed_field_font(d, f.field, &mut set);
            let icon = if f.kind == Kind::PushButton { button_icon(d, &wd, &caption) } else { None };
            let mut xo = if let Some((icon_ref, bbox, is_image)) = icon {
                // The picture is the button's face: fill, the icon scaled and centred, border.
                let content = icon_content(bbox, is_image, (bw, bh), &look);
                let mut dict = Dict::new();
                dict.set("Type", Obj::name(b"XObject"));
                dict.set("Subtype", Obj::name(b"Form"));
                dict.set("BBox", Obj::Array(vec![Obj::Int(0), Obj::Int(0), real(bw), real(bh)]));
                let mut xobjects = Dict::new();
                xobjects.set("I0", Obj::Ref(icon_ref));
                let mut res = Dict::new();
                res.set("XObject", Obj::Dict(xobjects));
                dict.set("Resources", Obj::Dict(res));
                Obj::Stream(Box::new(StreamObj { dict, data: Data::Bytes(content.into_bytes().into()) }))
            } else {
                let content = if f.kind == Kind::Signature { sig_content(&font, &mut set, &da, (bw, bh), &look) } else { push_content(&font, &mut set, &da, &caption, (bw, bh), &look) };
                let fallbacks = set.fonts(d);
                form_xobject(bw, bh, content, Some(&font), &fallbacks)
            };
            if look.rotate != 0
                && let Obj::Stream(s) = &mut xo
            {
                let m = match look.rotate.rem_euclid(360) {
                    90 => [0.0, 1.0, -1.0, 0.0, bh, 0.0],
                    180 => [-1.0, 0.0, 0.0, -1.0, bw, bh],
                    _ => [0.0, -1.0, 1.0, 0.0, 0.0, bw],
                };
                s.dict.set("Matrix", Obj::Array(m.iter().map(|x| real(*x)).collect()));
            }
            let r = d.add(xo);
            let (ap_ref, mut ap) = sub_dict(d, &wd, b"AP");
            ap.set("N", r);
            match ap_ref {
                Some(ar) => d.set(ar, Obj::Dict(ap)),
                None => wd.set("AP", Obj::Dict(ap)),
            }
        }
        (Kind::Check | Kind::Radio, _) | (Kind::Unknown, _) => {}
    }
    d.set(w.annot, Obj::Dict(wd));
    Ok(())
}

/// Draw every field that has a value but no appearance for it (text and choice fields and push
/// buttons without `/AP /N`; check boxes without an appearance for their state), as printing
/// needs. A field with no `/V` is at its `/DV`, drawn like a value: the default value shows if
/// nothing is set. An appearance that exists is left as it is, even when `/NeedAppearances` is
/// set: it may be a Format script's, and redrawing it from the raw `/V` would lose that. Returns
/// how many widgets were drawn.
pub fn ensure_appearances(d: &mut EditDoc) -> Result<usize> {
    let Some(af) = d.catalog().and_then(|c| d.dget(&c, b"AcroForm")).and_then(|a| a.as_dict().cloned()) else { return Ok(0) };
    let mut n = 0;
    for f in fields(d) {
        if matches!(f.kind, Kind::Signature | Kind::Unknown) {
            continue;
        }
        for w in &f.widgets {
            let wd = d.get_dict(w.annot).unwrap_or_default();
            let normal = d.dget(&wd, b"AP").and_then(|ap| ap.as_dict().and_then(|a| d.dget(a, b"N")));
            let missing = match (&f.kind, &normal) {
                (_, None) => true,
                (Kind::Check | Kind::Radio, Some(Obj::Dict(states))) => w.on.as_ref().is_some_and(|on| !states.has(on.as_bytes())),
                _ => false,
            };
            if missing {
                appear(d, &af, &f, w, &f.value, None, false)?;
                n += 1;
            }
        }
    }
    Ok(n)
}

/// Redraw the appearances of the named fields (all when `only` is None) from their values and
/// look, as authoring and edits do: both states of a check box, the caption of a push button, the
/// frame of a signature field. Returns how many widgets were drawn.
pub(crate) fn redraw(d: &mut EditDoc, only: Option<&[String]>) -> Result<usize> {
    let Some(af) = d.catalog().and_then(|c| d.dget(&c, b"AcroForm")).and_then(|a| a.as_dict().cloned()) else { return Ok(0) };
    let mut n = 0;
    for f in fields(d) {
        if only.is_some_and(|names| !names.contains(&f.name)) {
            continue;
        }
        for w in &f.widgets {
            appear(d, &af, &f, w, &f.value, None, true)?;
            n += 1;
        }
    }
    Ok(n)
}

/// Apply a batch of field changes as one edit: values, formatted appearances, visibility,
/// flags, colours, size, caption and choices, all written before any appearance is redrawn, so
/// the batch is one undo step, one journal entry and one overlay rebuild. A read-only field is
/// written (a script's set does that; the read-only flag is advice to the person filling it).
/// `clear_need_appearances` removes the flag once every appearance the change needs is written.
pub fn update_form(d: &mut EditDoc, changes: &[FieldChange], clear_flag: bool) -> Result<()> {
    if changes.is_empty() {
        if clear_flag {
            clear_need_appearances(d)?;
        }
        return Ok(());
    }
    let all = fields(d);
    // The fields whose appearance must be redrawn, with the text to show (a Format script's).
    let mut redraw: Vec<(Ref, Option<String>)> = Vec::new();
    for change in changes {
        let f = all.iter().find(|f| f.field == change.field).ok_or_else(|| invalid("no such form field"))?;
        apply_change(d, f, change)?;
        let redraws = change.value.is_some()
            || change.formatted.is_some()
            || change.text_color.is_some()
            || change.text_size.is_some()
            || change.fill_color.is_some()
            || change.stroke_color.is_some()
            || change.caption.is_some()
            || change.options.is_some();
        if redraws {
            redraw.push((change.field, change.formatted.clone().flatten()));
        }
    }
    if !redraw.is_empty() {
        let af = d.catalog().and_then(|c| d.dget(&c, b"AcroForm")).and_then(|a| a.as_dict().cloned()).unwrap_or_default();
        let now = fields(d);
        for (r, formatted) in redraw {
            let Some(f) = now.iter().find(|f| f.field == r) else { continue };
            for w in &f.widgets {
                appear(d, &af, f, w, &f.value, formatted.as_deref(), true)?;
            }
        }
    }
    if clear_flag {
        clear_need_appearances(d)?;
    }
    Ok(())
}

/// `/Opt` as the pairs it holds.
fn options_obj(options: &[(String, String)]) -> Obj {
    Obj::Array(options.iter().map(|(export, display)| Obj::Array(vec![Obj::Str(encode_text(export)), Obj::Str(encode_text(display))])).collect())
}

/// `current`, a `/DA`, with the change's text colour and size: `None` when nothing is left to
/// say (the field falls back to the form's `/DA`).
fn changed_da(current: &str, change: &FieldChange) -> Option<String> {
    let mut da = parse_da(current);
    if let Some(size) = change.text_size {
        da.size = size.max(0.0);
    }
    if let Some(color) = change.text_color {
        match color {
            Some(spec) => {
                da.color = spec.text_ops().unwrap_or_else(|| "0 g".into());
                da.space = None;
            }
            None if change.text_size.is_none() => return None,
            None => {
                da.color = "0 g".into();
                da.space = None;
            }
        }
    }
    Some(da.string())
}

/// `/DA` for a text field, keeping the font and text state and changing only what `change` sets.
fn apply_da(d: &EditDoc, f: &FormField, fd: &mut Dict, change: &FieldChange) {
    let current = inherited(d, f.field, b"DA")
        .or_else(|| f.widgets.first().and_then(|w| d.get_dict(w.annot)).and_then(|wd| d.dget(&wd, b"DA")))
        .or_else(|| d.catalog().and_then(|c| d.dget(&c, b"AcroForm")).and_then(|a| a.as_dict().and_then(|af| d.dget(af, b"DA"))))
        .and_then(|x| text_of(d, &x))
        .unwrap_or_default();
    match changed_da(&current, change) {
        Some(da) => fd.set("DA", Obj::Str(da.into_bytes())),
        None => {
            fd.remove(b"DA");
        }
    }
}

/// A widget that is its own object and carries its own `/DA` keeps that `/DA`'s font: the
/// change goes there too, so each widget of a split field shows its text in the look it had.
fn apply_widget_da(d: &mut EditDoc, f: &FormField, change: &FieldChange) -> Result<()> {
    for w in &f.widgets {
        if w.annot == f.field {
            continue;
        }
        let Some(mut wd) = d.get_dict(w.annot) else { continue };
        let Some(own) = d.dget(&wd, b"DA").and_then(|x| text_of(d, &x)) else { continue };
        match changed_da(&own, change) {
            Some(da) => wd.set("DA", Obj::Str(da.into_bytes())),
            None => {
                wd.remove(b"DA");
            }
        }
        d.set(w.annot, Obj::Dict(wd));
    }
    Ok(())
}

/// `/MK` for a widget: the fill, the border and the caption, the other entries kept.
fn apply_mk(d: &mut EditDoc, wd: &mut Dict, change: &FieldChange) {
    let (mk_ref, mut mk) = sub_dict(d, wd, b"MK");
    for (key, spec) in [(b"BG".as_slice(), change.fill_color), (b"BC".as_slice(), change.stroke_color)] {
        let Some(spec) = spec else { continue };
        match spec.and_then(|s| s.array()) {
            Some(parts) => mk.set(key, Obj::Array(parts)),
            None => {
                mk.remove(key);
            }
        }
    }
    if let Some(caption) = &change.caption {
        if caption.is_empty() {
            mk.remove(b"CA");
        } else {
            mk.set("CA", Obj::Str(encode_text(caption)));
        }
    }
    if mk.0.is_empty() {
        wd.remove(b"MK");
    } else {
        put_sub(d, wd, b"MK", mk_ref, mk);
    }
}

/// A widget's `/F` for a display mode: 0 visible, 1 hidden, 2 not printed, 3 not shown.
fn apply_display(wd: &mut Dict, mode: u8) -> Result<()> {
    let mut flags = wd.get(b"F").and_then(|o| o.as_f64()).unwrap_or(0.0) as u32;
    match mode {
        0 => flags = (flags & !(F_HIDDEN | F_NO_VIEW)) | F_PRINT,
        1 => flags = (flags | F_HIDDEN) & !F_PRINT,
        2 => flags &= !(F_HIDDEN | F_NO_VIEW | F_PRINT),
        3 => flags = (flags | F_NO_VIEW | F_PRINT) & !F_HIDDEN,
        _ => return Err(invalid("display is 0 (visible), 1 (hidden), 2 (not printed) or 3 (not shown)")),
    }
    wd.set("F", Obj::Int(i64::from(flags)));
    Ok(())
}

fn apply_change(d: &mut EditDoc, f: &FormField, change: &FieldChange) -> Result<()> {
    if let Some(value) = &change.value {
        write_value(d, f, value, false)?;
    }
    let mut fd = d.get_dict(f.field).ok_or_else(|| invalid("field object missing"))?;
    if change.readonly.is_some() || change.required.is_some() {
        let mut ff = inherited(d, f.field, b"Ff").and_then(|o| o.as_f64()).unwrap_or(0.0) as i64;
        if let Some(read_only) = change.readonly {
            ff = (ff & !1) | i64::from(read_only);
        }
        if let Some(required) = change.required {
            ff = (ff & !2) | (i64::from(required) << 1);
        }
        fd.set("Ff", Obj::Int(ff));
    }
    if change.text_color.is_some() || change.text_size.is_some() {
        apply_da(d, f, &mut fd, change);
    }
    if let Some(options) = &change.options {
        fd.set("Opt", options_obj(options));
    }
    d.set(f.field, Obj::Dict(fd));
    if change.text_color.is_some() || change.text_size.is_some() {
        apply_widget_da(d, f, change)?;
    }
    if change.display.is_none() && change.fill_color.is_none() && change.stroke_color.is_none() && change.caption.is_none() {
        return Ok(());
    }
    for w in &f.widgets {
        let mut wd = d.get_dict(w.annot).ok_or_else(|| invalid("widget object missing"))?;
        if let Some(mode) = change.display {
            apply_display(&mut wd, mode)?;
        }
        apply_mk(d, &mut wd, change);
        d.set(w.annot, Obj::Dict(wd));
    }
    Ok(())
}

/// Remove every script from the document: `/Names /JavaScript`, a JavaScript open action, the
/// additional actions of the catalog, pages, annotations, fields and outline entries (and their
/// `/A` JavaScript actions), the calculation order and the XFA form. Saved by rewriting, so the
/// scripts don't remain recoverable in the file.
pub fn strip_scripts(d: &mut EditDoc) -> Result<()> {
    let cat_ref = d.root().ok_or_else(|| invalid("no catalog"))?;
    let mut cat = d.get_dict(cat_ref).ok_or_else(|| invalid("no catalog"))?;
    crate::edit::put_names_child(d, &mut cat, b"JavaScript", Vec::new());
    strip_action_entry(d, &mut cat, b"OpenAction");
    strip_owner(d, &mut cat);
    if let Some(af_obj) = cat.get(b"AcroForm").cloned() {
        let af_ref = af_obj.as_ref();
        let mut af = d.resolve(&af_obj).as_dict().cloned().unwrap_or_default();
        af.remove(b"CO");
        af.remove(b"XFA");
        strip_owner(d, &mut af);
        if let Some(Obj::Array(fields)) = d.dget(&af, b"Fields") {
            af.set("Fields", Obj::Array(fields.iter().filter_map(|f| strip_field(d, f, 0, &mut HashSet::new())).collect()));
        }
        match af_ref {
            Some(r) => d.set(r, Obj::Dict(af)),
            None => cat.set("AcroForm", Obj::Dict(af)),
        }
    }
    if cat.get(b"Outlines").is_some() {
        let (out_ref, mut out) = sub_dict(d, &cat, b"Outlines");
        strip_owner(d, &mut out);
        if let Some(first) = out.get(b"First").cloned() {
            match strip_outline(d, &first, 0, &mut HashSet::new()) {
                Some(f) => {
                    out.set("First", f);
                }
                None => {
                    out.remove(b"First");
                }
            }
        }
        put_sub(d, &mut cat, b"Outlines", out_ref, out);
    }
    d.set(cat_ref, Obj::Dict(cat));
    for page in d.pages() {
        let Some(mut pd) = d.get_dict(page) else { continue };
        strip_owner(d, &mut pd);
        if let Some(Obj::Array(annots)) = d.dget(&pd, b"Annots") {
            let mut kept = Vec::with_capacity(annots.len());
            for a in annots {
                match a.as_ref() {
                    Some(r) => {
                        if let Some(mut ad) = d.get_dict(r) {
                            strip_owner(d, &mut ad);
                            d.set(r, Obj::Dict(ad));
                        }
                        kept.push(a);
                    }
                    None => match d.resolve(&a).as_dict().cloned() {
                        Some(mut ad) => {
                            strip_owner(d, &mut ad);
                            kept.push(Obj::Dict(ad));
                        }
                        None => kept.push(a),
                    },
                }
            }
            pd.set("Annots", Obj::Array(kept));
        }
        d.set(page, Obj::Dict(pd));
    }
    Ok(())
}

/// How deep an action's `/Next` chain (or its arrays) may go before it's treated as hostile.
const ACTION_DEPTH: usize = 16;

/// Strip JavaScript from one action (and its `/Next`): `None` when nothing is left of it. A
/// `/Next` chain that loops back on itself, or nests deeper than `ACTION_DEPTH`, stops the walk:
/// a hostile file must not be able to overflow the stack.
fn strip_action(d: &mut EditDoc, o: &Obj, depth: usize, seen: &mut HashSet<Ref>) -> Option<Obj> {
    if depth > ACTION_DEPTH {
        return Some(o.clone());
    }
    if let Some(r) = o.as_ref()
        && !seen.insert(r)
    {
        // An action already on this walk: the chain loops. Drop it if it is itself a script.
        return match d.resolve(o) {
            Obj::Dict(dict) if dict.name(b"S") == Some(b"JavaScript") => None,
            _ => Some(o.clone()),
        };
    }
    match d.resolve(o) {
        Obj::Array(items) => {
            let kept: Vec<Obj> = items.iter().filter_map(|x| strip_action(d, x, depth + 1, seen)).collect();
            if kept.is_empty() {
                return None;
            }
            let obj = if kept.len() == 1 { kept.into_iter().next()? } else { Obj::Array(kept) };
            match o.as_ref() {
                Some(r) => {
                    d.set(r, obj);
                    Some(o.clone())
                }
                None => Some(obj),
            }
        }
        Obj::Dict(mut dict) => {
            if dict.name(b"S") == Some(b"JavaScript") {
                return None;
            }
            if let Some(next) = dict.get(b"Next").cloned() {
                match strip_action(d, &next, depth + 1, seen) {
                    Some(n) => dict.set("Next", n),
                    None => {
                        dict.remove(b"Next");
                    }
                }
            }
            let obj = Obj::Dict(dict);
            match o.as_ref() {
                Some(r) => {
                    d.set(r, obj);
                    Some(o.clone())
                }
                None => Some(obj),
            }
        }
        _ => Some(o.clone()),
    }
}

/// Strip one dictionary entry that holds an action (`/A`, `/OpenAction`), removing it when none
/// is left.
fn strip_action_entry(d: &mut EditDoc, owner: &mut Dict, key: &[u8]) {
    let Some(action) = owner.get(key).cloned() else { return };
    match strip_action(d, &action, 0, &mut HashSet::new()) {
        Some(kept) => {
            if kept != action {
                owner.set(key, kept);
            }
        }
        None => {
            owner.remove(key);
        }
    }
}

/// Strip the JavaScript of a dictionary's `/A` and `/AA` entries.
fn strip_owner(d: &mut EditDoc, owner: &mut Dict) {
    strip_action_entry(d, owner, b"A");
    if owner.get(b"AA").is_none() {
        return;
    }
    let (aa_ref, mut actions) = sub_dict(d, owner, b"AA");
    let keys: Vec<Vec<u8>> = actions.iter().map(|(k, _)| k.clone()).collect();
    for key in keys {
        let Some(action) = actions.get(&key).cloned() else { continue };
        match strip_action(d, &action, 0, &mut HashSet::new()) {
            Some(kept) => {
                if kept != action {
                    actions.set(key, kept);
                }
            }
            None => {
                actions.remove(&key);
            }
        }
    }
    if actions.0.is_empty() {
        owner.remove(b"AA");
    } else {
        put_sub(d, owner, b"AA", aa_ref, actions);
    }
}

/// Strip a field (and its kids) of JavaScript actions. Returns the field to keep.
fn strip_field(d: &mut EditDoc, node: &Obj, depth: usize, seen: &mut HashSet<Ref>) -> Option<Obj> {
    if depth > 32 {
        return Some(node.clone());
    }
    if let Some(r) = node.as_ref()
        && !seen.insert(r)
    {
        return Some(node.clone());
    }
    let Some(mut fd) = d.resolve(node).as_dict().cloned() else { return Some(node.clone()) };
    strip_owner(d, &mut fd);
    if let Some(Obj::Array(kids)) = fd.get(b"Kids").cloned() {
        fd.set("Kids", Obj::Array(kids.iter().filter_map(|k| strip_field(d, k, depth + 1, seen)).collect()));
    }
    let obj = Obj::Dict(fd);
    match node.as_ref() {
        Some(r) => {
            d.set(r, obj);
            Some(node.clone())
        }
        None => Some(obj),
    }
}

/// Strip an outline item, its siblings and its children of JavaScript actions.
fn strip_outline(d: &mut EditDoc, node: &Obj, depth: usize, seen: &mut HashSet<Ref>) -> Option<Obj> {
    if depth > 64 {
        return Some(node.clone());
    }
    if let Some(r) = node.as_ref()
        && !seen.insert(r)
    {
        return Some(node.clone());
    }
    let Some(mut od) = d.resolve(node).as_dict().cloned() else { return Some(node.clone()) };
    strip_owner(d, &mut od);
    if let Some(next) = od.get(b"Next").cloned() {
        match strip_outline(d, &next, depth + 1, seen) {
            Some(n) => od.set("Next", n),
            None => {
                od.remove(b"Next");
            }
        }
    }
    if let Some(first) = od.get(b"First").cloned() {
        match strip_outline(d, &first, depth + 1, seen) {
            Some(f) => od.set("First", f),
            None => {
                od.remove(b"First");
            }
        }
    }
    let obj = Obj::Dict(od);
    match node.as_ref() {
        Some(r) => {
            d.set(r, obj);
            Some(node.clone())
        }
        None => Some(obj),
    }
}

/// Remove `/NeedAppearances`: every appearance this document needs was just written, so viewers
/// show ours rather than regenerating them from `/DA` (which needs a font they may not have).
pub(crate) fn clear_need_appearances(d: &mut EditDoc) -> Result<()> {
    let Some(cat_ref) = d.root() else { return Ok(()) };
    let mut cat = d.get_dict(cat_ref).ok_or_else(|| invalid("no catalog"))?;
    let Some(af_obj) = cat.get(b"AcroForm").cloned() else { return Ok(()) };
    let mut af = d.resolve(&af_obj).as_dict().cloned().unwrap_or_default();
    if af.remove(b"NeedAppearances").is_none() {
        return Ok(());
    }
    match af_obj {
        Obj::Ref(ar) => d.set(ar, Obj::Dict(af)),
        _ => {
            cat.set("AcroForm", Obj::Dict(af));
            d.set(cat_ref, Obj::Dict(cat));
        }
    }
    Ok(())
}
