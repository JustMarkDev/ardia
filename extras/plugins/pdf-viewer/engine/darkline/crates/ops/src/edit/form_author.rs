//! Authoring AcroForm fields: adding text, check box, radio group, combo, list, push button and
//! signature fields to a document that has a form or none, editing them, deleting them, and
//! flattening their appearances into the page. Every appearance is written as a Form XObject in
//! `/AP /N` with the field's background and border, so every viewer draws what was authored
//! without regenerating it (and viewers that ignore `/NeedAppearances` still show it).
//!
//! Coordinates here, as everywhere the editor speaks, are page space: points from the displayed
//! page's top-left, y down. They are turned into PDF user space with [`PageGeom::user_rect`].

use super::annots;
use super::forms::{self, inherited};
use super::stamp::{add_content, add_resource};
use super::artwork::{self, Artwork};
use super::images::fmt;
use super::{EditDoc, PageGeom, put_sub, real, rect_obj, rect_of, sub_dict};
use crate::pdf::{Data, Dict, Obj, Ref, StreamObj};
use crate::util::{encode_text, invalid};
use reader_core::Result;
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::sync::Arc;

/// How a widget is drawn: a border, a background, the text's colour and size, its alignment and
/// turn. The defaults show a field on a blank page (`1 pt` grey border, white fill).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct WidgetLook {
    #[serde(default = "default_border_color")]
    pub border_color: Option<[f64; 3]>,
    #[serde(default = "default_background")]
    pub background: Option<[f64; 3]>,
    #[serde(default = "default_border_width")]
    pub border_width: f64,
    #[serde(default)]
    pub text_color: [f64; 3],
    /// Points; `0.0` fits the text to the box.
    #[serde(default = "default_font_size")]
    pub font_size: f64,
    /// `0` left, `1` centre, `2` right.
    #[serde(default)]
    pub align: u8,
    /// `0`, `90`, `180` or `270` degrees clockwise.
    #[serde(default)]
    pub rotate: i32,
    /// The font its text is set in; none is Helvetica. A standard font goes in the form's
    /// resources, an embedded or system one in the widget's own appearance (subsetted).
    #[serde(default)]
    pub font: Option<super::fonts::FontSpec>,
}

fn default_border_color() -> Option<[f64; 3]> {
    Some([0.4, 0.4, 0.4])
}
fn default_background() -> Option<[f64; 3]> {
    Some([1.0, 1.0, 1.0])
}
fn default_border_width() -> f64 {
    1.0
}
fn default_font_size() -> f64 {
    12.0
}

impl Default for WidgetLook {
    fn default() -> Self {
        Self { border_color: default_border_color(), background: default_background(), border_width: 1.0, text_color: [0.0; 3], font_size: 12.0, align: 0, rotate: 0, font: None }
    }
}

/// Changes to how a widget is drawn: only the parts set are changed, so `--font-size` alone
/// leaves the frame as it is and `--bg` alone leaves the border and the text settings alone.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LookPatch {
    /// `Some(None)` removes `/BC`; `Some(Some(c))` sets it.
    #[serde(default, deserialize_with = "double_option", skip_serializing_if = "Option::is_none")]
    pub border_color: Option<Option<[f64; 3]>>,
    /// `Some(None)` removes `/BG`; `Some(Some(c))` sets it.
    #[serde(default, deserialize_with = "double_option", skip_serializing_if = "Option::is_none")]
    pub background: Option<Option<[f64; 3]>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_color: Option<[f64; 3]>,
    /// Points; `0.0` fits the text to the box.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f64>,
    /// `0` left, `1` centre, `2` right.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<u8>,
    /// `0`, `90`, `180` or `270` degrees clockwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotate: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<super::fonts::FontSpec>,
}

/// `null` in a field that's there means `Some(None)` (a colour removed), not the field left out.
fn double_option<'de, T, D>(de: D) -> std::result::Result<Option<Option<T>>, D::Error>
where
    T: serde::Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    <Option<T> as serde::Deserialize>::deserialize(de).map(Some)
}

/// The mark inside a check box. Drawn as a vector path in the appearance, so no symbol font has
/// to be present for it to look right.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum CheckStyle {
    #[default]
    Check,
    Cross,
    Circle,
    Square,
    Diamond,
    Star,
}

impl CheckStyle {
    fn name(self) -> &'static [u8] {
        match self {
            CheckStyle::Check => b"Check",
            CheckStyle::Cross => b"Cross",
            CheckStyle::Circle => b"Circle",
            CheckStyle::Square => b"Square",
            CheckStyle::Diamond => b"Diamond",
            CheckStyle::Star => b"Star",
        }
    }
}

/// One button of a radio group: its page and where it sits (page space).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RadioOption {
    pub page: usize,
    pub rect: [f64; 4],
    pub value: String,
}

/// A choice: the value written to `/V` and the text shown (the export value when absent).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ChoiceOption {
    pub export: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<String>,
}

/// A picture on a push button: PNG, JPEG, SVG or a page of a PDF, drawn in the button's face.
#[derive(Clone, PartialEq, Eq)]
pub struct ButtonImage {
    pub name: String,
    pub bytes: Arc<Vec<u8>>,
    /// 0-based page index when `bytes` is a PDF (ignored for PNG/JPEG/SVG).
    pub src_page: usize,
}

impl std::fmt::Debug for ButtonImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ButtonImage({}, {} bytes, page {})", self.name, self.bytes.len(), self.src_page + 1)
    }
}

impl serde::Serialize for ButtonImage {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut st = s.serialize_struct("ButtonImage", 3)?;
        st.serialize_field("name", &self.name)?;
        st.serialize_field("bytes", &crate::util::b64::encode(&self.bytes))?;
        st.serialize_field("src_page", &self.src_page)?;
        st.end()
    }
}

impl<'de> serde::Deserialize<'de> for ButtonImage {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        #[derive(serde::Deserialize)]
        struct Repr {
            name: String,
            #[serde(with = "crate::util::b64")]
            bytes: Vec<u8>,
            #[serde(default)]
            src_page: usize,
        }
        let r = Repr::deserialize(d)?;
        Ok(ButtonImage { name: r.name, bytes: Arc::new(r.bytes), src_page: r.src_page })
    }
}

/// What kind of field to add, with the parts only that kind has.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldKindSpec {
    Text { #[serde(default)] multiline: bool, #[serde(default)] password: bool, #[serde(default)] comb: bool, #[serde(default)] max_len: Option<usize>, #[serde(default)] default: Option<String> },
    Check { on_state: String, #[serde(default)] checked: bool, #[serde(default)] style: CheckStyle },
    Radio { options: Vec<RadioOption>, #[serde(default)] selected: Option<String> },
    Combo { #[serde(default)] options: Vec<ChoiceOption>, #[serde(default)] editable: bool, #[serde(default)] selected: Option<String> },
    List { #[serde(default)] options: Vec<ChoiceOption>, #[serde(default)] multi: bool, #[serde(default)] selected: Vec<String>, #[serde(default)] top_index: usize },
    PushButton { #[serde(default)] caption: String, #[serde(default)] image: Option<ButtonImage> },
    Signature,
}

/// A field to add. `rect` is page space on page `page` (0-based); a radio group's buttons have
/// rects of their own and may be on different pages.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FieldSpec {
    pub name: String,
    #[serde(default)]
    pub label: Option<String>,
    pub page: usize,
    pub rect: [f64; 4],
    pub kind: FieldKindSpec,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub required: bool,
    /// Its widgets' `/F` hidden bit: they don't show, print or take input.
    #[serde(default)]
    pub hidden: bool,
    /// The field's `/Ff` no-export bit: a submit doesn't send its value.
    #[serde(default)]
    pub no_export: bool,
    #[serde(default)]
    pub look: WidgetLook,
}

/// Changes to an existing field: only the parts set are changed.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FieldPatch {
    #[serde(default)]
    pub rename: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub rect: Option<[f64; 4]>,
    #[serde(default)]
    pub read_only: Option<bool>,
    #[serde(default)]
    pub required: Option<bool>,
    /// `/Ff` bit 4: a submit doesn't send the value.
    #[serde(default)]
    pub no_export: Option<bool>,
    /// Its widgets' `/F` hidden bit.
    #[serde(default)]
    pub hidden: Option<bool>,
    #[serde(default)]
    pub options: Option<Vec<ChoiceOption>>,
    #[serde(default)]
    pub max_len: Option<usize>,
    #[serde(default)]
    pub look: Option<LookPatch>,
    /// A push button's picture: `Some(Some(image))` sets or replaces it, `Some(None)` clears it
    /// back to its caption, `None` leaves it as it is.
    #[serde(default)]
    pub image: Option<Option<ButtonImage>>,
}

// ---- helpers ----

fn text_obj(s: &str) -> Obj {
    Obj::Str(encode_text(s))
}

fn color_obj(c: [f64; 3]) -> Obj {
    Obj::Array(c.iter().map(|v| real(v.clamp(0.0, 1.0))).collect())
}

fn look(l: &WidgetLook) -> forms::Look {
    forms::Look {
        bg: l.background.map(|c| c.map(|v| v.clamp(0.0, 1.0))),
        bc: l.border_color.map(|c| c.map(|v| v.clamp(0.0, 1.0))),
        bw: l.border_width.clamp(0.0, 24.0),
        color: l.text_color.map(|v| v.clamp(0.0, 1.0)),
        paint: {
            let c = l.text_color.map(|v| v.clamp(0.0, 1.0));
            format!("{:.3} {:.3} {:.3} rg", c[0], c[1], c[2])
        },
        align: l.align.min(2) as i64,
        rotate: (l.rotate.rem_euclid(360) / 90 * 90) as i64,
        caption: None,
    }
}

fn da_obj(l: &WidgetLook, font: &str) -> Obj {
    let c = l.text_color;
    Obj::Str(format!("/{font} {:.2} Tf {:.3} {:.3} {:.3} rg", l.font_size.max(0.0), c[0], c[1], c[2]).into_bytes())
}

fn mk_obj(l: &WidgetLook, caption: Option<&str>) -> Dict {
    let mut mk = Dict::new();
    if let Some(bg) = l.background {
        mk.set("BG", color_obj(bg));
    }
    if let Some(bc) = l.border_color {
        mk.set("BC", color_obj(bc));
    }
    if l.rotate.rem_euclid(360) != 0 {
        mk.set("R", Obj::Int((l.rotate.rem_euclid(360) / 90 * 90) as i64));
    }
    if let Some(c) = caption {
        mk.set("CA", text_obj(c));
    }
    mk
}

fn bs_obj(l: &WidgetLook) -> Dict {
    let mut bs = Dict::new();
    bs.set("W", real(l.border_width.clamp(0.0, 24.0)));
    bs.set("S", Obj::name(b"S"));
    bs
}

/// A dictionary a widget draws with (`/MK`, `/BS`): its own, else its field's, resolved.
fn resolved_dict(d: &EditDoc, widget: Ref, field: Ref, key: &[u8]) -> Option<Dict> {
    let of = |r: Ref| d.get_dict(r).and_then(|dict| d.dget(&dict, key)).and_then(|v| v.as_dict().cloned());
    of(widget).or_else(|| of(field))
}

/// A button picture as its own XObject: an SVG's or a PDF page's vectors as a Form XObject, or a
/// PNG/JPEG's image wrapped in a Form XObject of its pixel size.
fn embed_button_icon(d: &mut EditDoc, img: &ButtonImage) -> Result<Ref> {
    match artwork::kind(&img.name, &img.bytes) {
        Some(Artwork::Svg) => Ok(artwork::form_of_svg(d, &img.bytes)?.0),
        Some(Artwork::Pdf) => Ok(artwork::form_of_pdf_page(d, img.bytes.clone(), img.src_page)?.0),
        None => {
            let (im, made) = super::images::image_object(d, &img.name, &img.bytes)?;
            let (w, h) = (f64::from(made.w), f64::from(made.h));
            let mut xobjects = Dict::new();
            xobjects.set("Im0", Obj::Ref(im));
            let mut resources = Dict::new();
            resources.set("XObject", Obj::Dict(xobjects));
            let mut dict = Dict::new();
            dict.set("Type", Obj::name(b"XObject"));
            dict.set("Subtype", Obj::name(b"Form"));
            dict.set("FormType", Obj::Int(1));
            dict.set("BBox", rect_obj([0.0, 0.0, w, h]));
            dict.set("Resources", Obj::Dict(resources));
            let content = format!("q {} 0 0 {} 0 0 cm /Im0 Do Q\n", fmt(w), fmt(h));
            Ok(d.add(Obj::Stream(Box::new(StreamObj { dict, data: Data::Bytes(content.into_bytes().into()) }))))
        }
    }
}

/// Show picture `icon` in a widget's `/MK`: icon only, always scaled proportionally and centred.
fn set_button_icon(d: &mut EditDoc, wd: &mut Dict, icon: Ref) {
    let (mk_ref, mut mk) = sub_dict(d, wd, b"MK");
    mk.set("I", Obj::Ref(icon));
    // ISO 32000-1 Table 189: 1 is the icon alone, without the caption.
    mk.set("TP", Obj::Int(1));
    // Table 247: always scale, proportional, centred at the middle, never fill the box.
    let mut fit = Dict::new();
    fit.set("SW", Obj::name(b"A"));
    fit.set("S", Obj::name(b"P"));
    fit.set("A", Obj::Array(vec![real(0.5), real(0.5)]));
    fit.set("FB", Obj::Bool(false));
    mk.set("IF", Obj::Dict(fit));
    put_sub(d, wd, b"MK", mk_ref, mk);
}

/// Remove a picture from a widget's `/MK`: its caption shows again.
fn clear_button_icon(d: &mut EditDoc, wd: &mut Dict) {
    let (mk_ref, mut mk) = sub_dict(d, wd, b"MK");
    for k in [b"I".as_slice(), b"TP", b"IF"] {
        mk.remove(k);
    }
    if mk.0.is_empty() {
        wd.remove(b"MK");
    } else {
        put_sub(d, wd, b"MK", mk_ref, mk);
    }
}

/// The widget entries every field shares: its page, rectangle, look and default appearance.
fn widget_base(page_ref: Ref, rect: [f64; 4], l: &WidgetLook, caption: Option<&str>, font: &str, hidden: bool) -> Dict {
    let mut w = Dict::new();
    w.set("Type", Obj::name(b"Annot"));
    w.set("Subtype", Obj::name(b"Widget"));
    w.set("Rect", rect_obj(rect));
    w.set("P", Obj::Ref(page_ref));
    w.set("F", Obj::Int(annot_flags(hidden)));
    w.set("MK", Obj::Dict(mk_obj(l, caption)));
    w.set("BS", Obj::Dict(bs_obj(l)));
    w.set("DA", da_obj(l, font));
    if l.align != 0 {
        w.set("Q", Obj::Int((l.align.min(2)) as i64));
    }
    w
}

fn flags(spec: &FieldSpec) -> i64 {
    (spec.read_only as i64) | ((spec.required as i64) << 1) | ((spec.no_export as i64) << 2)
}

/// A widget's `/F` (ISO 32000-1, Table 165) for a new one: printed (4), or hidden (2) — hidden
/// covers printing and input too, and `apply_display` keeps the two exclusive.
fn annot_flags(hidden: bool) -> i64 {
    if hidden { forms::F_HIDDEN as i64 } else { forms::F_PRINT as i64 }
}

fn opt_obj(o: &ChoiceOption) -> Obj {
    match &o.display {
        Some(d) if d != &o.export => Obj::Array(vec![text_obj(&o.export), text_obj(d)]),
        _ => text_obj(&o.export),
    }
}

fn options_obj(options: &[ChoiceOption]) -> Obj {
    Obj::Array(options.iter().map(opt_obj).collect())
}

fn selected_index(options: &[ChoiceOption], value: &str) -> Option<usize> {
    options.iter().position(|o| o.export == value)
}

fn valid_rect(r: [f64; 4]) -> bool {
    r[0].is_finite() && r[1].is_finite() && r[2].is_finite() && r[3].is_finite() && r[2] - r[0] > 0.01 && r[3] - r[1] > 0.01
}

/// A field's rectangle on its page in PDF user space.
fn user_rect(d: &EditDoc, page: usize, rect: [f64; 4]) -> Result<[f64; 4]> {
    let pr = d.page(page)?;
    Ok(PageGeom::of(d, pr).user_rect(rect))
}

/// The page's `/Annots` without the given widgets.
fn remove_annots(d: &mut EditDoc, pr: Ref, remove: &HashSet<Ref>) -> Result<()> {
    let Some(mut pd) = d.get_dict(pr) else { return Ok(()) };
    match pd.get(b"Annots").cloned() {
        Some(Obj::Ref(r)) => {
            let list = d.get(r).and_then(|o| o.as_array().cloned()).unwrap_or_default();
            let new: Vec<Obj> = list.into_iter().filter(|o| o.as_ref().is_none_or(|x| !remove.contains(&x))).collect();
            d.set(r, Obj::Array(new));
        }
        Some(Obj::Array(a)) => {
            let new: Vec<Obj> = a.into_iter().filter(|o| o.as_ref().is_none_or(|x| !remove.contains(&x))).collect();
            if new.is_empty() {
                pd.remove(b"Annots");
            } else {
                pd.set("Annots", Obj::Array(new));
            }
            d.set(pr, Obj::Dict(pd));
        }
        _ => {}
    }
    Ok(())
}

/// Open (or bootstrap) the catalog's `/AcroForm`, with `/DR /Font /Helv` and a `/DA`, and its
/// `/Fields` list.
/// The catalog, its `/AcroForm` (and the object holding it), and the form's `/Fields`.
type OpenedForm = (Ref, Dict, Option<Ref>, Dict, Option<Ref>, Vec<Obj>);

fn open_form(d: &mut EditDoc) -> Result<OpenedForm> {
    let cat_ref = d.root().ok_or_else(|| invalid("no catalog"))?;
    let cat = d.get_dict(cat_ref).ok_or_else(|| invalid("no catalog"))?;
    let (af_ref, mut af) = match cat.get(b"AcroForm").cloned() {
        Some(Obj::Ref(r)) => (Some(r), d.get_dict(r).unwrap_or_default()),
        Some(Obj::Dict(x)) => (None, x),
        _ => (None, Dict::new()),
    };
    ensure_helv(d, &mut af);
    let (fields_holder, fields) = match af.get(b"Fields").cloned() {
        Some(Obj::Ref(r)) => (Some(r), d.get(r).and_then(|o| o.as_array().cloned()).unwrap_or_default()),
        Some(Obj::Array(a)) => (None, a),
        _ => (None, Vec::new()),
    };
    if !af.has(b"Fields") {
        af.set("Fields", Obj::Array(Vec::new()));
    }
    Ok((cat_ref, cat, af_ref, af, fields_holder, fields))
}

/// Make sure the form has `/DR /Font /Helv` and a `/DA` naming it.
fn ensure_helv(d: &mut EditDoc, af: &mut Dict) {
    let (dr_holder, mut dr) = match af.get(b"DR").cloned() {
        Some(Obj::Ref(r)) => (Some(r), d.get_dict(r).unwrap_or_default()),
        Some(Obj::Dict(x)) => (None, x),
        _ => (None, Dict::new()),
    };
    let (font_holder, mut fonts) = match dr.get(b"Font").cloned() {
        Some(Obj::Ref(r)) => (Some(r), d.get_dict(r).unwrap_or_default()),
        Some(Obj::Dict(x)) => (None, x),
        _ => (None, Dict::new()),
    };
    if !fonts.has(b"Helv") {
        let mut f = Dict::new();
        f.set("Type", Obj::name(b"Font"));
        f.set("Subtype", Obj::name(b"Type1"));
        f.set("BaseFont", Obj::name(b"Helvetica"));
        f.set("Encoding", Obj::name(b"WinAnsiEncoding"));
        let r = d.add(Obj::Dict(f));
        fonts.set("Helv", Obj::Ref(r));
    }
    match font_holder {
        Some(r) => d.set(r, Obj::Dict(fonts)),
        None => dr.set("Font", Obj::Dict(fonts)),
    }
    match dr_holder {
        Some(r) => d.set(r, Obj::Dict(dr)),
        None => af.set("DR", Obj::Dict(dr)),
    }
    if !af.has(b"DA") {
        af.set("DA", Obj::Str(b"/Helv 12 Tf 0 g".to_vec()));
    }
}

/// The resource name a standard font gets in the form's `/DR /Font` (`Helv` is Helvetica, which
/// the form always has).
fn standard_resource(f: super::fonts::StandardFont) -> &'static str {
    use super::fonts::StandardFont as F;
    match f {
        F::Helvetica => "Helv",
        F::HelveticaBold => "HeBo",
        F::HelveticaOblique => "HeOb",
        F::HelveticaBoldOblique => "HeBO",
        F::TimesRoman => "TiRo",
        F::TimesBold => "TiBo",
        F::TimesItalic => "TiIt",
        F::TimesBoldItalic => "TiBI",
        F::Courier => "Cour",
        F::CourierBold => "CoBo",
        F::CourierOblique => "CoOb",
        F::CourierBoldOblique => "CoBO",
        F::Symbol => "Symb",
        F::ZapfDingbats => "Zapf",
    }
}

/// Register `spec`'s standard font in the form's resources and say what `DA` names it; an
/// embedded or system face is drawn in the widget's own appearance instead and names `Helv`.
fn ensure_font(d: &mut EditDoc, af: &mut Dict, spec: &Option<super::fonts::FontSpec>) -> Result<String> {
    let Some(super::fonts::FontSpec::Standard(f)) = spec else { return Ok("Helv".into()) };
    let name = standard_resource(*f);
    if name != "Helv" {
        let (dr_holder, mut dr) = match af.get(b"DR").cloned() {
            Some(Obj::Ref(r)) => (Some(r), d.get_dict(r).unwrap_or_default()),
            Some(Obj::Dict(x)) => (None, x),
            _ => (None, Dict::new()),
        };
        let (font_holder, mut fonts) = match dr.get(b"Font").cloned() {
            Some(Obj::Ref(r)) => (Some(r), d.get_dict(r).unwrap_or_default()),
            Some(Obj::Dict(x)) => (None, x),
            _ => (None, Dict::new()),
        };
        if !fonts.has(name.as_bytes()) {
            let r = super::fonts::write_standard_font(d, *f);
            fonts.set(name, Obj::Ref(r));
        }
        match font_holder {
            Some(r) => d.set(r, Obj::Dict(fonts)),
            None => dr.set("Font", Obj::Dict(fonts)),
        }
        match dr_holder {
            Some(r) => d.set(r, Obj::Dict(dr)),
            None => af.set("DR", Obj::Dict(dr)),
        }
    }
    Ok(name.into())
}

/// Register a standard font in the form from an edit, where only the catalog is in reach.
fn ensure_font_in_form(d: &mut EditDoc, spec: &Option<super::fonts::FontSpec>) -> Result<String> {
    if !matches!(spec, Some(super::fonts::FontSpec::Standard(_))) {
        return Ok("Helv".into());
    }
    let Some(root) = d.root() else { return Ok("Helv".into()) };
    let mut cat = d.get_dict(root).unwrap_or_default();
    let (af_ref, mut af) = match cat.get(b"AcroForm").cloned() {
        Some(Obj::Ref(r)) => (Some(r), d.get_dict(r).unwrap_or_default()),
        Some(Obj::Dict(x)) => (None, x),
        _ => (None, Dict::new()),
    };
    let name = ensure_font(d, &mut af, spec)?;
    match af_ref {
        Some(r) => d.set(r, Obj::Dict(af)),
        None => {
            cat.set("AcroForm", Obj::Dict(af));
            d.set(root, Obj::Dict(cat));
        }
    }
    Ok(name)
}

/// Keep an embedded or system face with the field, so every appearance drawn later (a fill, an
/// edit) sets the text in it: the program as a stream, its face index, or the family's name.
fn keep_font(d: &mut EditDoc, dict: &mut Dict, spec: &Option<super::fonts::FontSpec>) -> Result<()> {
    match spec {
        Some(super::fonts::FontSpec::Embedded { bytes, index, .. }) => {
            let mut s = Dict::new();
            s.set("Filter", Obj::name(b"FlateDecode"));
            s.set("Length1", Obj::Int(bytes.len() as i64));
            let data = crate::pdf::write::deflate(bytes, 6);
            let r = d.add(Obj::Stream(Box::new(StreamObj { dict: s, data: Data::Bytes(data.into()) })));
            dict.set("ReaderFontFile", Obj::Ref(r));
            dict.set("ReaderFontIndex", Obj::Int(i64::from(*index)));
        }
        Some(super::fonts::FontSpec::System(family)) => {
            dict.set("ReaderFontFamily", Obj::Str(encode_text(family)));
        }
        _ => {
            for k in [b"ReaderFontFile".as_slice(), b"ReaderFontIndex", b"ReaderFontFamily"] {
                dict.remove(k);
            }
        }
    }
    Ok(())
}

/// Put the form's pieces back: its fields (where they were), its `/AcroForm` and the catalog.
fn store(d: &mut EditDoc, cat_ref: Ref, mut cat: Dict, af_ref: Option<Ref>, mut af: Dict, fields_holder: Option<Ref>, fields: Vec<Obj>) {
    match fields_holder {
        Some(r) => d.set(r, Obj::Array(fields)),
        None => af.set("Fields", Obj::Array(fields)),
    }
    if let Some(r) = af_ref {
        d.set(r, Obj::Dict(af.clone()));
        cat.set("AcroForm", Obj::Ref(r));
    } else {
        cat.set("AcroForm", Obj::Dict(af.clone()));
    }
    d.set(cat_ref, Obj::Dict(cat));
}

/// `/AcroForm /SigFlags`: `0` while no signature field is signed, and bit 1 (signatures exist)
/// kept when one is; whatever a signer wrote for the rest (append only) stays. Fields in `gone`
/// are about to be removed and don't count.
fn update_sig_flags(d: &EditDoc, af: &mut Dict, gone: &HashSet<Ref>) -> Result<()> {
    let all = forms::fields(d);
    let mut sig = false;
    let mut signed = false;
    for f in all.iter().filter(|f| !gone.contains(&f.field)) {
        let ft = inherited(d, f.field, b"FT").and_then(|o| o.as_name().map(|n| n.to_vec()));
        if ft.as_deref() == Some(b"Sig") {
            sig = true;
            signed |= inherited(d, f.field, b"V").is_some();
        }
    }
    if !sig {
        return Ok(());
    }
    let existing = af.get(b"SigFlags").and_then(|o| o.as_f64()).unwrap_or(0.0) as i64;
    let value = if signed { existing | 1 } else { 0 };
    af.set("SigFlags", Obj::Int(value));
    Ok(())
}

// ---- add ----

/// Add `specs` to the document's form (bootstrapping `/AcroForm` when it has none), as a field
/// and its widget(s) in both `/AcroForm /Fields` and the pages' `/Annots`. Their appearances are
/// written at once, so `forms::fields` sees them and `forms::set` can fill them.
pub fn add_fields(d: &mut EditDoc, specs: &[FieldSpec]) -> Result<Vec<Ref>> {
    if specs.is_empty() {
        return Err(invalid("no fields to add"));
    }
    if d.page_count() == 0 {
        return Err(invalid("the document has no pages"));
    }
    let existing: HashSet<String> = forms::fields(d).into_iter().map(|f| f.name).collect();
    let mut seen = HashSet::new();
    for s in specs {
        if s.name.trim().is_empty() {
            return Err(invalid("a field needs a name"));
        }
        if !seen.insert(s.name.clone()) || existing.contains(&s.name) {
            return Err(invalid(format!("there's already a field named {:?}", s.name)));
        }
        // A radio group's buttons carry their own pages and boxes; its field has no page of its own.
        if !matches!(s.kind, FieldKindSpec::Radio { .. }) {
            if s.page >= d.page_count() {
                return Err(invalid(format!("page {} isn't in the document ({} pages)", s.page + 1, d.page_count())));
            }
            if !valid_rect(s.rect) {
                return Err(invalid(format!("{}: the box needs a positive width and height", s.name)));
            }
        }
        if let FieldKindSpec::Radio { options, .. } = &s.kind {
            if options.is_empty() {
                return Err(invalid(format!("{}: a radio group needs at least one option", s.name)));
            }
            let mut vals = HashSet::new();
            for o in options {
                if o.value.is_empty() || o.value == "Off" || !vals.insert(o.value.clone()) {
                    return Err(invalid(format!("{}: radio options need distinct, non-empty values other than Off", s.name)));
                }
                if o.page >= d.page_count() {
                    return Err(invalid(format!("{}: page {} isn't in the document ({} pages)", s.name, o.page + 1, d.page_count())));
                }
                if !valid_rect(o.rect) {
                    return Err(invalid(format!("{}: option {} needs a positive box", s.name, o.value)));
                }
            }
            if let Some(sel) = &s.kind.selected_value()
                && !options.iter().any(|o| &o.value == sel)
            {
                return Err(invalid(format!("{}: no option {sel:?}", s.name)));
            }
        }
        if let FieldKindSpec::Combo { options, selected, editable } = &s.kind
            && let Some(sel) = selected
            && !editable
            && selected_index(options, sel).is_none()
        {
            return Err(invalid(format!("{}: no choice {sel:?}", s.name)));
        }
        if let FieldKindSpec::List { options, selected, .. } = &s.kind
            && selected.iter().any(|v| selected_index(options, v).is_none())
        {
            return Err(invalid(format!("{}: a selected value isn't among its choices", s.name)));
        }
    }

    let (cat_ref, cat, af_ref, mut af, fields_holder, mut fields) = open_form(d)?;
    let mut added = Vec::new();
    for spec in specs {
        // A radio group works from its buttons; the other kinds need the field's own page and box.
        let radio = matches!(&spec.kind, FieldKindSpec::Radio { .. });
        let pr = d.page(if radio { 0 } else { spec.page })?;
        let rect = if radio { [0.0; 4] } else { user_rect(d, spec.page, spec.rect)? };
        let font_name = ensure_font(d, &mut af, &spec.look.font)?;
        let l = look(&spec.look);
        let first = added.len();
        match &spec.kind {
            FieldKindSpec::Text { multiline, password, comb, max_len, default } => {
                let mut w = widget_base(pr, rect, &spec.look, None, &font_name, spec.hidden);
                w.set("FT", Obj::name(b"Tx"));
                w.set("T", text_obj(&spec.name));
                let mut ff = flags(spec) | ((*multiline as i64) << 12) | ((*password as i64) << 13) | ((*comb as i64) << 24);
                if *comb && max_len.is_none() {
                    ff |= 1 << 24;
                }
                w.set("Ff", Obj::Int(ff));
                if let Some(n) = max_len.or_else(|| (*comb).then(|| default.as_deref().map(|s| s.chars().count()).unwrap_or(1))) {
                    w.set("MaxLen", Obj::Int(n as i64));
                }
                if let Some(t) = default
                    && !t.is_empty()
                {
                    w.set("V", text_obj(t));
                    w.set("DV", text_obj(t));
                }
                if let Some(lbl) = &spec.label {
                    w.set("TU", text_obj(lbl));
                }
                let r = d.add(Obj::Dict(w));
                annots::append(d, pr, r)?;
                added.push(r);
                fields.push(Obj::Ref(r));
            }
            FieldKindSpec::Check { on_state, checked, style } => {
                if on_state == "Off" {
                    return Err(invalid(format!("{}: Off can't be a check box's on-state", spec.name)));
                }
                let on = if on_state.trim().is_empty() { "Yes" } else { on_state.as_str() };
                let mut w = widget_base(pr, rect, &spec.look, None, &font_name, spec.hidden);
                w.set("FT", Obj::name(b"Btn"));
                w.set("T", text_obj(&spec.name));
                w.set("Ff", Obj::Int(flags(spec)));
                w.set("V", Obj::name(if *checked { on.as_bytes() } else { b"Off" }));
                w.set("AS", Obj::name(if *checked { on.as_bytes() } else { b"Off" }));
                w.set("CStyle", Obj::name(style.name()));
                if let Some(lbl) = &spec.label {
                    w.set("TU", text_obj(lbl));
                }
                let (bw, bh) = (rect[2] - rect[0], rect[3] - rect[1]);
                let ap = forms::check_states(d, on, false, *style, &l, bw, bh);
                w.set("AP", ap);
                let r = d.add(Obj::Dict(w));
                annots::append(d, pr, r)?;
                added.push(r);
                fields.push(Obj::Ref(r));
            }
            FieldKindSpec::Radio { options, selected } => {
                let mut p = Dict::new();
                p.set("FT", Obj::name(b"Btn"));
                p.set("T", text_obj(&spec.name));
                // Radio (bit 15) and NoToggleToOff (bit 14): one of the group, or none, not toggled off.
                p.set("Ff", Obj::Int(flags(spec) | (1 << 15) | (1 << 14)));
                p.set("DA", da_obj(&spec.look, &font_name));
                if spec.look.align != 0 {
                    p.set("Q", Obj::Int(spec.look.align.min(2) as i64));
                }
                if let Some(lbl) = &spec.label {
                    p.set("TU", text_obj(lbl));
                }
                let sel = selected.as_deref();
                p.set("V", Obj::name(sel.unwrap_or("Off").as_bytes()));
                let parent = d.add(Obj::Dict(p));
                let mut kids = Vec::new();
                for o in options {
                    let opr = d.page(o.page)?;
                    let orect = user_rect(d, o.page, o.rect)?;
                    let mut w = widget_base(opr, orect, &spec.look, None, &font_name, spec.hidden);
                    w.set("Parent", Obj::Ref(parent));
                    w.set("Ff", Obj::Int(flags(spec)));
                    w.set("AS", Obj::name(if sel == Some(o.value.as_str()) { o.value.as_bytes() } else { b"Off" }));
                    let (bw, bh) = (orect[2] - orect[0], orect[3] - orect[1]);
                    let ap = forms::check_states(d, &o.value, true, CheckStyle::Check, &l, bw, bh);
                    w.set("AP", ap);
                    let r = d.add(Obj::Dict(w));
                    annots::append(d, opr, r)?;
                    kids.push(Obj::Ref(r));
                }
                let mut pd = d.get_dict(parent).unwrap_or_default();
                pd.set("Kids", Obj::Array(kids));
                d.set(parent, Obj::Dict(pd));
                added.push(parent);
                fields.push(Obj::Ref(parent));
            }
            FieldKindSpec::Combo { options, editable, selected } => {
                let mut w = widget_base(pr, rect, &spec.look, None, &font_name, spec.hidden);
                w.set("FT", Obj::name(b"Ch"));
                w.set("T", text_obj(&spec.name));
                w.set("Ff", Obj::Int(flags(spec) | (1 << 17) | ((*editable as i64) << 18)));
                w.set("Opt", options_obj(options));
                if let Some(sel) = selected {
                    w.set("V", text_obj(sel));
                    if let Some(i) = selected_index(options, sel) {
                        w.set("I", Obj::Array(vec![Obj::Int(i as i64)]));
                    }
                }
                if let Some(lbl) = &spec.label {
                    w.set("TU", text_obj(lbl));
                }
                let r = d.add(Obj::Dict(w));
                annots::append(d, pr, r)?;
                added.push(r);
                fields.push(Obj::Ref(r));
            }
            FieldKindSpec::List { options, multi, selected, top_index } => {
                let mut w = widget_base(pr, rect, &spec.look, None, &font_name, spec.hidden);
                w.set("FT", Obj::name(b"Ch"));
                w.set("T", text_obj(&spec.name));
                w.set("Ff", Obj::Int(flags(spec) | ((*multi as i64) << 21)));
                w.set("Opt", options_obj(options));
                match selected.as_slice() {
                    [] => {}
                    [one] => w.set("V", text_obj(one)),
                    many => w.set("V", Obj::Array(many.iter().map(|s| text_obj(s)).collect())),
                }
                let idx: Vec<Obj> = options.iter().enumerate().filter(|(_, o)| selected.contains(&o.export)).map(|(i, _)| Obj::Int(i as i64)).collect();
                if !idx.is_empty() {
                    w.set("I", Obj::Array(idx));
                }
                if *top_index > 0 {
                    w.set("TI", Obj::Int(*top_index as i64));
                }
                if let Some(lbl) = &spec.label {
                    w.set("TU", text_obj(lbl));
                }
                let r = d.add(Obj::Dict(w));
                annots::append(d, pr, r)?;
                added.push(r);
                fields.push(Obj::Ref(r));
            }
            FieldKindSpec::PushButton { caption, image } => {
                let mut w = widget_base(pr, rect, &spec.look, Some(caption), &font_name, spec.hidden);
                w.set("FT", Obj::name(b"Btn"));
                w.set("T", text_obj(&spec.name));
                w.set("Ff", Obj::Int(flags(spec) | (1 << 16)));
                if let Some(lbl) = &spec.label {
                    w.set("TU", text_obj(lbl));
                }
                if let Some(img) = image {
                    let icon = embed_button_icon(d, img)?;
                    set_button_icon(d, &mut w, icon);
                }
                let r = d.add(Obj::Dict(w));
                annots::append(d, pr, r)?;
                added.push(r);
                fields.push(Obj::Ref(r));
            }
            FieldKindSpec::Signature => {
                let mut w = widget_base(pr, rect, &spec.look, None, &font_name, spec.hidden);
                w.set("FT", Obj::name(b"Sig"));
                w.set("T", text_obj(&spec.name));
                w.set("Ff", Obj::Int(flags(spec)));
                if let Some(lbl) = &spec.label {
                    w.set("TU", text_obj(lbl));
                }
                let r = d.add(Obj::Dict(w));
                annots::append(d, pr, r)?;
                added.push(r);
                fields.push(Obj::Ref(r));
            }
        }
        // Keep an embedded or system face with its field, for appearances drawn after this one.
        for r in &added[first..] {
            if let Some(mut fd) = d.get_dict(*r) {
                keep_font(d, &mut fd, &spec.look.font)?;
                d.set(*r, Obj::Dict(fd));
            }
        }
    }
    update_sig_flags(d, &mut af, &HashSet::new())?;
    store(d, cat_ref, cat, af_ref, af, fields_holder, fields);
    let names: Vec<String> = specs.iter().map(|s| s.name.clone()).collect();
    forms::redraw(d, Some(&names))?;
    forms::clear_need_appearances(d)?;
    Ok(added)
}

impl FieldKindSpec {
    fn selected_value(&self) -> Option<String> {
        match self {
            FieldKindSpec::Radio { selected, .. } => selected.clone(),
            _ => None,
        }
    }
}

// ---- edit ----

/// Change an existing field's name, label, box, flags, choices and look, then redraw its
/// appearances (still measured from the field's own value).
pub fn edit_field(d: &mut EditDoc, name: &str, patch: &FieldPatch) -> Result<()> {
    let all = forms::fields(d);
    let f = all.iter().find(|f| f.name == name).ok_or_else(|| invalid(format!("no form field named {name:?}")))?;
    let field_ref = f.field;
    if patch.image.is_some() && !matches!(f.kind, forms::Kind::PushButton) {
        return Err(invalid(format!("{name} isn't a push button: only a button shows a picture")));
    }
    let mut fd = d.get_dict(field_ref).ok_or_else(|| invalid("field object missing"))?;

    if let Some(new) = &patch.rename {
        if new.trim().is_empty() {
            return Err(invalid("a field needs a name"));
        }
        if all.iter().any(|o| o.field != field_ref && o.name == *new) {
            return Err(invalid(format!("there's already a field named {new:?}")));
        }
        fd.set("T", text_obj(new));
    }
    if let Some(lbl) = &patch.label {
        if lbl.is_empty() {
            fd.remove(b"TU");
        } else {
            fd.set("TU", text_obj(lbl));
        }
    }
    let mut ff = inherited(d, field_ref, b"Ff").and_then(|o| o.as_f64()).unwrap_or(0.0) as i64;
    let mut flags_changed = false;
    if let Some(ro) = patch.read_only {
        ff = (ff & !1) | (ro as i64);
        flags_changed = true;
    }
    if let Some(req) = patch.required {
        ff = (ff & !2) | ((req as i64) << 1);
        flags_changed = true;
    }
    if let Some(ne) = patch.no_export {
        ff = (ff & !4) | ((ne as i64) << 2);
        flags_changed = true;
    }
    if flags_changed {
        fd.set("Ff", Obj::Int(ff));
    }
    if let Some(opts) = &patch.options {
        if !matches!(f.kind, forms::Kind::Combo { .. } | forms::Kind::List { .. }) {
            return Err(invalid(format!("{name} isn't a choice field")));
        }
        fd.set("Opt", options_obj(opts));
    }
    if let Some(n) = patch.max_len {
        fd.set("MaxLen", Obj::Int(n as i64));
    }
    d.set(field_ref, Obj::Dict(fd));
    if let Some(r) = patch.rect {
        if !valid_rect(r) {
            return Err(invalid("the box needs a positive width and height"));
        }
        let w = f.widgets.first().ok_or_else(|| invalid(format!("{name} has no widget")))?;
        let page = w.page.ok_or_else(|| invalid(format!("{name} isn't on a page")))?;
        let pr = d.page(page)?;
        let mut wd = d.get_dict(w.annot).ok_or_else(|| invalid("widget object missing"))?;
        wd.set("Rect", rect_obj(PageGeom::of(d, pr).user_rect(r)));
        d.set(w.annot, Obj::Dict(wd));
    }

    if let Some(hidden) = patch.hidden {
        for w in &f.widgets {
            let mut wd = d.get_dict(w.annot).unwrap_or_default();
            let flags = d.dget(&wd, b"F").and_then(|o| o.as_f64()).unwrap_or(0.0) as i64;
            // As `apply_display`: hidden rules out Print, and showing one rules out Hidden and
            // NoView and prints it, so the flag is never left at 0.
            let flags = if hidden {
                (flags | forms::F_HIDDEN as i64) & !(forms::F_PRINT as i64)
            } else {
                (flags & !((forms::F_HIDDEN | forms::F_NO_VIEW) as i64)) | forms::F_PRINT as i64
            };
            wd.set("F", Obj::Int(flags));
            d.set(w.annot, Obj::Dict(wd));
        }
    }

    if let Some(lp) = &patch.look {
        // Each widget starts from its own frame and text settings (or its field's, which it
        // inherits), so only what the patch names changes.
        let font_name = if lp.font.is_some() { Some(ensure_font_in_form(d, &lp.font)?) } else { None };
        for w in &f.widgets {
            let mut wd = d.get_dict(w.annot).unwrap_or_default();
            let mut changed = false;
            if lp.background.is_some() || lp.border_color.is_some() || lp.rotate.is_some() {
                let mut mk = resolved_dict(d, w.annot, field_ref, b"MK").unwrap_or_default();
                if let Some(bg) = lp.background {
                    match bg {
                        Some(c) => mk.set("BG", color_obj(c)),
                        None => {
                            mk.remove(b"BG");
                        }
                    }
                }
                if let Some(bc) = lp.border_color {
                    match bc {
                        Some(c) => mk.set("BC", color_obj(c)),
                        None => {
                            mk.remove(b"BC");
                        }
                    }
                }
                if let Some(r) = lp.rotate {
                    let r = r.rem_euclid(360) / 90 * 90;
                    if r == 0 {
                        mk.remove(b"R");
                    } else {
                        mk.set("R", Obj::Int(i64::from(r)));
                    }
                }
                wd.set("MK", Obj::Dict(mk));
                changed = true;
            }
            if let Some(bw) = lp.border_width {
                let mut bs = resolved_dict(d, w.annot, field_ref, b"BS").unwrap_or_default();
                bs.set("W", real(bw.clamp(0.0, 24.0)));
                if !bs.has(b"S") {
                    bs.set("S", Obj::name(b"S"));
                }
                wd.set("BS", Obj::Dict(bs));
                changed = true;
            }
            if let Some(al) = lp.align {
                wd.set("Q", Obj::Int(i64::from(al.min(2))));
                changed = true;
            }
            if lp.font.is_some() || lp.font_size.is_some() || lp.text_color.is_some() {
                // The widget's own /DA (or the one it inherits) keeps its other parts: a size set
                // here, a face there. It's written on the widget so every appearance this redraw
                // makes is at the new size, not only the field's.
                let base = forms::inherited(d, w.annot, b"DA").and_then(|x| forms::text_of(d, &x)).unwrap_or_default();
                let da = forms::parse_da(&base).patched(font_name.as_deref(), lp.font_size, lp.text_color);
                wd.set("DA", Obj::Str(da.into_bytes()));
                changed = true;
                // The field's face is what every appearance is drawn in; a per-widget one would
                // shadow what was just asked for.
                if lp.font.is_some() {
                    for k in [b"ReaderFontFile".as_slice(), b"ReaderFontIndex", b"ReaderFontFamily"] {
                        if wd.has(k) {
                            wd.remove(k);
                            changed = true;
                        }
                    }
                }
            }
            if changed {
                d.set(w.annot, Obj::Dict(wd));
            }
        }
        let mut fd = d.get_dict(field_ref).unwrap_or_default();
        let mut field_changed = false;
        if lp.font.is_some() || lp.font_size.is_some() || lp.text_color.is_some() {
            let base = forms::inherited(d, field_ref, b"DA").and_then(|x| forms::text_of(d, &x)).unwrap_or_default();
            let da = forms::parse_da(&base).patched(font_name.as_deref(), lp.font_size, lp.text_color);
            fd.set("DA", Obj::Str(da.into_bytes()));
            field_changed = true;
        }
        if lp.font.is_some() {
            keep_font(d, &mut fd, &lp.font)?;
        }
        if let Some(al) = lp.align {
            fd.set("Q", Obj::Int(i64::from(al.min(2))));
            field_changed = true;
        }
        if field_changed {
            d.set(field_ref, Obj::Dict(fd));
        }
    }

    if let Some(img) = &patch.image {
        let icon = match img {
            Some(img) => Some(embed_button_icon(d, img)?),
            None => None,
        };
        for w in &f.widgets {
            let mut wd = d.get_dict(w.annot).ok_or_else(|| invalid("widget object missing"))?;
            match icon {
                Some(r) => set_button_icon(d, &mut wd, r),
                None => clear_button_icon(d, &mut wd),
            }
            d.set(w.annot, Obj::Dict(wd));
        }
    }

    let new_name = patch.rename.clone().unwrap_or_else(|| name.to_string());
    forms::redraw(d, Some(&[new_name]))?;
    forms::clear_need_appearances(d)?;
    Ok(())
}

// ---- more widgets and tab order ----

/// How Tab moves through a page's widgets (`/Tabs`): in rows, in columns, or by the page's
/// structure order (`/S`, its content's order).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TabOrder {
    Row,
    Column,
    Structure,
}

impl TabOrder {
    fn name(self) -> &'static [u8] {
        match self {
            TabOrder::Row => b"R",
            TabOrder::Column => b"C",
            TabOrder::Structure => b"S",
        }
    }
}

/// Write `/Tabs` on each page: the order its viewer moves through its widgets.
pub fn set_tab_order(d: &mut EditDoc, pages: &[usize], order: TabOrder) -> Result<()> {
    if pages.is_empty() {
        return Err(invalid("no pages to set a tab order on"));
    }
    for &p in pages {
        if p >= d.page_count() {
            return Err(invalid(format!("page {} isn't in the document ({} pages)", p + 1, d.page_count())));
        }
        let pr = d.page(p)?;
        let mut pd = d.get_dict(pr).ok_or_else(|| invalid("page object missing"))?;
        pd.set("Tabs", Obj::name(order.name()));
        d.set(pr, Obj::Dict(pd));
    }
    Ok(())
}

/// Point every reference to `old` in a field tree (or another object's arrays and dicts) at
/// `new`, so a promoted field stays where `/Fields` and its parents' `/Kids` say it is.
fn replace_ref(obj: &mut Obj, old: Ref, new: Ref) -> bool {
    match obj {
        Obj::Ref(r) if *r == old => {
            *r = new;
            true
        }
        Obj::Array(a) => a.iter_mut().any(|o| replace_ref(o, old, new)),
        Obj::Dict(d) => d.0.iter_mut().any(|(_, o)| replace_ref(o, old, new)),
        _ => false,
    }
}

/// Add another widget for field `name` on `page` (0-based), filling `rect` (page space): a
/// merged field-and-widget is promoted to a parent with its original widget as its first kid,
/// the new one is appended to its `/Kids` and the page's `/Annots`, and both are drawn again so
/// they show the field's value at once. A radio group's new widget carries its first option's
/// state (a synchronized duplicate); a check box's its on-state.
pub fn add_widget(d: &mut EditDoc, name: &str, page: usize, rect: [f64; 4], look: Option<&LookPatch>, hidden: Option<bool>) -> Result<Ref> {
    if page >= d.page_count() {
        return Err(invalid(format!("page {} isn't in the document ({} pages)", page + 1, d.page_count())));
    }
    if !valid_rect(rect) {
        return Err(invalid(format!("{name}: the box needs a positive width and height")));
    }
    let all = forms::fields(d);
    let f = all.iter().find(|f| f.name == name).ok_or_else(|| invalid(format!("no form field named {name:?}")))?;
    let field_ref = f.field;
    let pr = d.page(page)?;
    let user = user_rect(d, page, rect)?;
    let (cat_ref, cat, af_ref, mut af, fields_holder, mut fields) = open_form(d)?;
    let font_name = match look.and_then(|p| p.font.clone()) {
        Some(spec) => Some(ensure_font(d, &mut af, &Some(spec))?),
        None => None,
    };
    let old = d.get_dict(field_ref).ok_or_else(|| invalid("field object missing"))?;
    let merged = old.name(b"Subtype") == Some(b"Widget") && !old.has(b"Kids");
    let old_ref = f.widgets.first().map(|w| w.annot).unwrap_or(field_ref);
    let old_widget = d.get_dict(old_ref);
    // The new widget starts from the field's first widget: its frame, border and text settings,
    // so it looks and prints like the ones already there; the look then changes only what it names.
    let mut w = Dict::new();
    w.set("Type", Obj::name(b"Annot"));
    w.set("Subtype", Obj::name(b"Widget"));
    w.set("Rect", rect_obj(user));
    w.set("P", Obj::Ref(pr));
    if let Some(mk) = resolved_dict(d, old_ref, field_ref, b"MK") {
        w.set("MK", Obj::Dict(mk));
    }
    if let Some(bs) = resolved_dict(d, old_ref, field_ref, b"BS") {
        w.set("BS", Obj::Dict(bs));
    }
    let mut da = forms::inherited(d, old_ref, b"DA").and_then(|x| forms::text_of(d, &x)).unwrap_or_default();
    if !da.is_empty() {
        w.set("DA", Obj::Str(da.clone().into_bytes()));
    }
    if let Some(v) = forms::inherited(d, old_ref, b"Q") {
        w.set("Q", v);
    }
    if let Some(ow) = &old_widget {
        for k in [b"AS".as_slice(), b"AP"] {
            if let Some(v) = ow.get(k) {
                w.set(k, v.clone());
            }
        }
    }
    // Hidden unless the field's own first widget is, so a field hides or shows as one.
    let base_flags = old_widget.as_ref().and_then(|ow| d.dget(ow, b"F")).and_then(|o| o.as_f64()).unwrap_or(forms::F_PRINT as f64) as i64;
    // As `apply_display`: hidden rules out Print, and showing one rules out Hidden and NoView.
    let flags = match hidden {
        Some(true) => (base_flags | forms::F_HIDDEN as i64) & !(forms::F_PRINT as i64),
        Some(false) => (base_flags & !((forms::F_HIDDEN | forms::F_NO_VIEW) as i64)) | forms::F_PRINT as i64,
        None => base_flags,
    };
    w.set("F", Obj::Int(flags));
    if let Some(lp) = look {
        if lp.background.is_some() || lp.border_color.is_some() || lp.rotate.is_some() {
            let mut mk = w.get(b"MK").and_then(|o| o.as_dict().cloned()).unwrap_or_default();
            if let Some(bg) = lp.background {
                match bg {
                    Some(c) => mk.set("BG", color_obj(c)),
                    None => {
                        mk.remove(b"BG");
                    }
                }
            }
            if let Some(bc) = lp.border_color {
                match bc {
                    Some(c) => mk.set("BC", color_obj(c)),
                    None => {
                        mk.remove(b"BC");
                    }
                }
            }
            if let Some(r) = lp.rotate {
                let r = r.rem_euclid(360) / 90 * 90;
                if r == 0 {
                    mk.remove(b"R");
                } else {
                    mk.set("R", Obj::Int(i64::from(r)));
                }
            }
            w.set("MK", Obj::Dict(mk));
        }
        if let Some(bw) = lp.border_width {
            let mut bs = w.get(b"BS").and_then(|o| o.as_dict().cloned()).unwrap_or_default();
            bs.set("W", real(bw.clamp(0.0, 24.0)));
            if !bs.has(b"S") {
                bs.set("S", Obj::name(b"S"));
            }
            w.set("BS", Obj::Dict(bs));
        }
        if lp.font.is_some() || lp.font_size.is_some() || lp.text_color.is_some() {
            da = forms::parse_da(&da).patched(font_name.as_deref(), lp.font_size, lp.text_color);
            w.set("DA", Obj::Str(da.into_bytes()));
        }
        if let Some(al) = lp.align {
            w.set("Q", Obj::Int(i64::from(al.min(2))));
        }
    }
    let caption = resolved_dict(d, old_ref, field_ref, b"MK").and_then(|mk| mk.get(b"CA").and_then(|c| forms::text_of(d, c)));
    if let Some(c) = &caption {
        let mut mk = w.get(b"MK").and_then(|o| o.as_dict().cloned()).unwrap_or_default();
        if !mk.has(b"CA") {
            mk.set("CA", text_obj(c));
            w.set("MK", Obj::Dict(mk));
        }
    }
    let (_parent, new_ref) = if merged {
        // The merged object becomes the first kid; its field entries move to a new parent.
        let field_keys: &[&[u8]] = &[b"FT", b"T", b"TU", b"TM", b"Ff", b"V", b"DV", b"Opt", b"MaxLen", b"Q", b"DA", b"I", b"TI", b"ReaderFontFile", b"ReaderFontIndex", b"ReaderFontFamily"];
        let parent_ref = d.add(Obj::Null);
        // A nested field is in its group's /Kids, not in the top-level /Fields list: the group's
        // entry moves to the new parent, and the new parent keeps the group.
        let grandparent = old.get(b"Parent").and_then(|o| o.as_ref());
        let mut parent = Dict::new();
        for k in field_keys {
            if let Some(v) = old.get(k) {
                parent.set(k, v.clone());
            }
        }
        if let Some(gp) = grandparent {
            parent.set("Parent", Obj::Ref(gp));
        }
        let mut kid = old.clone();
        for k in field_keys {
            kid.remove(k);
        }
        kid.set("Type", Obj::name(b"Annot"));
        kid.set("Subtype", Obj::name(b"Widget"));
        kid.set("Parent", Obj::Ref(parent_ref));
        if !kid.has(b"F") {
            kid.set("F", Obj::Int(4));
        }
        w.set("Parent", Obj::Ref(parent_ref));
        let new_ref = d.add(Obj::Dict(w));
        parent.set("Kids", Obj::Array(vec![Obj::Ref(field_ref), Obj::Ref(new_ref)]));
        d.set(field_ref, Obj::Dict(kid));
        d.set(parent_ref, Obj::Dict(parent));
        match grandparent {
            Some(gp) => {
                if let Some(mut gd) = d.get_dict(gp) {
                    match gd.get(b"Kids").cloned() {
                        // The group's /Kids may live in an object of its own.
                        Some(Obj::Ref(r)) => {
                            if let Some(mut kids) = d.get(r).and_then(|o| o.as_array().cloned()) {
                                for o in &mut kids {
                                    if o.as_ref() == Some(field_ref) {
                                        *o = Obj::Ref(parent_ref);
                                    }
                                }
                                d.set(r, Obj::Array(kids));
                            }
                        }
                        Some(Obj::Array(mut kids)) => {
                            for o in &mut kids {
                                if o.as_ref() == Some(field_ref) {
                                    *o = Obj::Ref(parent_ref);
                                }
                            }
                            gd.set("Kids", Obj::Array(kids));
                            d.set(gp, Obj::Dict(gd));
                        }
                        _ => {}
                    }
                }
            }
            None => {
                for o in &mut fields {
                    replace_ref(o, field_ref, parent_ref);
                }
            }
        }
        annots::append(d, pr, new_ref)?;
        (parent_ref, new_ref)
    } else {
        let mut parent = d.get_dict(field_ref).unwrap_or_default();
        let mut kids: Vec<Obj> = d.dget(&parent, b"Kids").and_then(|k| k.as_array().cloned()).unwrap_or_default();
        w.set("Parent", Obj::Ref(field_ref));
        let new_ref = d.add(Obj::Dict(w));
        kids.push(Obj::Ref(new_ref));
        parent.set("Kids", Obj::Array(kids));
        d.set(field_ref, Obj::Dict(parent));
        annots::append(d, pr, new_ref)?;
        (field_ref, new_ref)
    };
    store(d, cat_ref, cat, af_ref, af, fields_holder, fields);
    forms::redraw(d, Some(&[name.to_string()]))?;
    forms::clear_need_appearances(d)?;
    Ok(new_ref)
}

// ---- delete ----

fn prune_removed(d: &mut EditDoc, obj: &Obj, remove: &HashSet<Ref>) -> Option<Obj> {
    let Obj::Ref(r) = obj else { return Some(obj.clone()) };
    if remove.contains(r) {
        return None;
    }
    let Some(mut dict) = d.get_dict(*r) else { return Some(obj.clone()) };
    if let Some(Obj::Array(kids)) = dict.get(b"Kids").cloned() {
        let mut kept = Vec::new();
        for k in &kids {
            if let Some(o) = prune_removed(d, k, remove) {
                kept.push(o);
            }
        }
        if kept.is_empty() {
            return None;
        }
        if kept.len() != kids.len() {
            dict.set("Kids", Obj::Array(kept));
            d.set(*r, Obj::Dict(dict));
        }
    }
    Some(obj.clone())
}

/// Remove fields by name from `/AcroForm /Fields` (and their parents' `/Kids`) and all their
/// widgets from every page's `/Annots`. Returns how many fields were removed.
pub fn delete_fields(d: &mut EditDoc, names: &[String]) -> Result<usize> {
    if names.is_empty() {
        return Err(invalid("no fields to delete"));
    }
    let all = forms::fields(d);
    let mut targets = Vec::new();
    for name in names {
        let f = all.iter().find(|f| &f.name == name).ok_or_else(|| invalid(format!("no form field named {name:?}")))?;
        targets.push(f.clone());
    }
    let remove: HashSet<Ref> = targets.iter().map(|f| f.field).collect();
    // Widgets leave their pages first, while the fields still say where they are.
    let mut by_page: HashMap<usize, HashSet<Ref>> = HashMap::new();
    for f in &targets {
        for w in &f.widgets {
            if let Some(p) = w.page {
                by_page.entry(p).or_default().insert(w.annot);
            }
        }
    }
    for (p, refs) in by_page {
        let pr = d.page(p)?;
        remove_annots(d, pr, &refs)?;
    }
    let (cat_ref, cat, af_ref, mut af, fields_holder, fields) = open_form(d)?;
    let pruned: Vec<Obj> = fields.iter().filter_map(|o| prune_removed(d, o, &remove)).collect();
    update_sig_flags(d, &mut af, &remove)?;
    store(d, cat_ref, cat, af_ref, af, fields_holder, pruned);
    Ok(targets.len())
}

// ---- flatten ----

/// The normal appearance to bake for widget `wd`: its `/AP /N` stream (or the one `/AS` names).
fn normal_appearance(d: &mut EditDoc, wd: &Dict) -> Option<Ref> {
    let n = d.dget(wd, b"AP").and_then(|a| a.as_dict().and_then(|ad| d.dget(ad, b"N")))?;
    let chosen = match n {
        Obj::Dict(states) => {
            // The state the widget is in, Off included: an unchecked box must flatten as
            // unchecked, never fall back to its on state.
            let key = wd.name(b"AS").unwrap_or(b"Off").to_vec();
            states.get(&key)?.clone()
        }
        other => other,
    };
    match chosen {
        Obj::Ref(r) => Some(r),
        Obj::Stream(s) => Some(d.add(Obj::Stream(s))),
        _ => None,
    }
}

fn numbers(d: &EditDoc, o: &Obj) -> Vec<f64> {
    d.resolve(o).as_array().map(|a| a.iter().filter_map(|x| d.resolve(x).as_f64()).collect()).unwrap_or_default()
}

/// Bake every widget on `pages` (all pages when `None`) into its page's content as a Form XObject
/// `Do`, remove its annotation and its field from the form, and drop `/AcroForm` when nothing is
/// left. Returns how many widgets were baked.
pub fn flatten(d: &mut EditDoc, pages: Option<&[usize]>) -> Result<usize> {
    let list: Vec<usize> = match pages {
        Some(p) => p.to_vec(),
        None => (0..d.page_count()).collect(),
    };
    for &p in &list {
        if p >= d.page_count() {
            return Err(invalid(format!("page {} isn't in the document ({} pages)", p + 1, d.page_count())));
        }
    }
    let all = forms::fields(d);
    let mut field_widgets: HashMap<Ref, Vec<Ref>> = HashMap::new();
    for f in &all {
        field_widgets.insert(f.field, f.widgets.iter().map(|w| w.annot).collect());
    }
    let mut baked: HashSet<Ref> = HashSet::new();
    for &page in &list {
        let pr = d.page(page)?;
        // Every widget the page shows, in the form or left over from one.
        let targets: Vec<Ref> = d
            .dget(&d.get_dict(pr).unwrap_or_default(), b"Annots")
            .and_then(|a| a.as_array().cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|o| o.as_ref())
            .filter(|r| d.get_dict(*r).is_some_and(|wd| wd.name(b"Subtype") == Some(b"Widget")))
            .collect();
        if targets.is_empty() {
            continue;
        }
        let mut pd = d.get_dict(pr).ok_or_else(|| invalid("page object missing"))?;
        let mut content = String::new();
        for wref in &targets {
            let Some(wd) = d.get_dict(*wref) else { continue };
            let Some(rect) = wd.get(b"Rect").and_then(|r| rect_of(d, r)) else { continue };
            let Some(ap) = normal_appearance(d, &wd) else { continue };
            let Some(sd) = d.get_dict(ap) else { continue };
            let bbox = d.dget(&sd, b"BBox").map(|o| numbers(d, &o)).filter(|v| v.len() >= 4).map(|v| [v[0].min(v[2]), v[1].min(v[3]), v[0].max(v[2]), v[1].max(v[3])]).unwrap_or([0.0, 0.0, rect[2] - rect[0], rect[3] - rect[1]]);
            let m = d.dget(&sd, b"Matrix").map(|o| numbers(d, &o)).filter(|v| v.len() >= 6).unwrap_or(vec![1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
            let corners = [(bbox[0], bbox[1]), (bbox[2], bbox[1]), (bbox[2], bbox[3]), (bbox[0], bbox[3])].map(|(x, y)| (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]));
            let xs = corners.map(|c| c.0);
            let ys = corners.map(|c| c.1);
            let (x0, y0) = (xs.iter().cloned().fold(f64::INFINITY, f64::min), ys.iter().cloned().fold(f64::INFINITY, f64::min));
            let (x1, y1) = (xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max), ys.iter().cloned().fold(f64::NEG_INFINITY, f64::max));
            if x1 - x0 < 1e-6 || y1 - y0 < 1e-6 {
                continue;
            }
            let sx = (rect[2] - rect[0]) / (x1 - x0);
            let sy = (rect[3] - rect[1]) / (y1 - y0);
            let tx = rect[0] - x0 * sx;
            let ty = rect[1] - y0 * sy;
            let name = add_resource(d, pr, &mut pd, b"XObject", "Fm", ap);
            let _ = writeln!(content, "q {sx:.4} 0 0 {sy:.4} {tx:.4} {ty:.4} cm /{name} Do Q");
        }
        if !content.is_empty() {
            add_content(d, &mut pd, content.as_bytes(), false);
            d.set(pr, Obj::Dict(pd));
        }
        let refs: HashSet<Ref> = targets.iter().copied().collect();
        remove_annots(d, pr, &refs)?;
        baked.extend(targets);
    }
    if baked.is_empty() {
        return Ok(0);
    }

    // Drop the fields whose widgets all went; keep a radio group's other buttons.
    let (cat_ref, mut cat, af_ref, mut af, fields_holder, fields) = open_form(d)?;
    let mut pruned = Vec::new();
    for obj in &fields {
        let Some(fr) = obj.as_ref() else {
            pruned.push(obj.clone());
            continue;
        };
        if let Some(widgets) = field_widgets.get(&fr) {
            if widgets.iter().all(|w| baked.contains(w)) {
                continue;
            }
            if widgets.iter().any(|w| baked.contains(w))
                && let Some(mut fd) = d.get_dict(fr)
                && let Some(Obj::Array(kids)) = fd.get(b"Kids").cloned()
            {
                let kept: Vec<Obj> = kids.into_iter().filter(|k| k.as_ref().is_none_or(|r| !baked.contains(&r))).collect();
                fd.set("Kids", Obj::Array(kept));
                d.set(fr, Obj::Dict(fd));
            }
        }
        pruned.push(obj.clone());
    }
    let empty = pruned.is_empty();
    let gone: HashSet<Ref> = field_widgets.iter().filter(|(_, w)| w.iter().all(|x| baked.contains(x))).map(|(f, _)| *f).collect();
    update_sig_flags(d, &mut af, &gone)?;
    store(d, cat_ref, cat.clone(), af_ref, af, fields_holder, pruned);
    if empty {
        cat.remove(b"AcroForm");
        d.set(cat_ref, Obj::Dict(cat));
    }
    Ok(baked.len())
}

/// Whether annotation dictionary `a` has a subtype that `flatten_annotations` bakes: not a
/// widget, link or popup.
fn is_flattenable_subtype(a: &Dict) -> bool {
    let st = a.name(b"Subtype");
    st != Some(b"Widget") && st != Some(b"Link") && st != Some(b"Popup")
}

/// Bake every non-widget, non-link, non-popup annotation on `pages` (all pages when `None`) into
/// their page content and remove them, along with any popups linked from or to them. Hidden and
/// never-viewed annotations are removed without painting their appearance. Returns how many
/// annotations were flattened (excluding removed helper popups).
pub fn flatten_annotations(d: &mut EditDoc, pages: Option<&[usize]>) -> Result<usize> {
    let list: Vec<usize> = match pages {
        Some(p) => p.to_vec(),
        None => (0..d.page_count()).collect(),
    };
    for &p in &list {
        if p >= d.page_count() {
            return Err(invalid(format!("page {} isn't in the document ({} pages)", p + 1, d.page_count())));
        }
    }
    let mut flattened = 0usize;
    for &page in &list {
        let pr = d.page(page)?;
        let annots: Vec<Ref> = d
            .dget(&d.get_dict(pr).unwrap_or_default(), b"Annots")
            .and_then(|a| a.as_array().cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|o| o.as_ref())
            .collect();
        let targets: Vec<Ref> = annots
            .iter()
            .copied()
            .filter(|r| d.get_dict(*r).is_some_and(|a| is_flattenable_subtype(&a)))
            .collect();
        if targets.is_empty() {
            continue;
        }
        let target_set: HashSet<Ref> = targets.iter().copied().collect();
        let mut remove: HashSet<Ref> = target_set.clone();
        for &r in &targets {
            if let Some(popup) = d.get_dict(r).and_then(|a| a.get(b"Popup").and_then(Obj::as_ref)) {
                remove.insert(popup);
            }
        }
        for &r in &annots {
            if let Some(a) = d.get_dict(r)
                && a.name(b"Subtype") == Some(b"Popup")
                && a.get(b"Parent").and_then(Obj::as_ref).is_some_and(|p| target_set.contains(&p))
            {
                remove.insert(r);
            }
        }
        let mut pd = d.get_dict(pr).ok_or_else(|| invalid("page object missing"))?;
        let mut content = String::new();
        for aref in &targets {
            let Some(ad) = d.get_dict(*aref) else { continue };
            let flags = ad.get(b"F").and_then(|o| d.resolve(o).as_f64()).unwrap_or(0.0) as u32;
            if flags & (forms::F_HIDDEN | forms::F_NO_VIEW) != 0 {
                flattened += 1;
                continue;
            }
            let Some(rect) = ad.get(b"Rect").and_then(|r| rect_of(d, r)) else {
                flattened += 1;
                continue;
            };
            let Some(ap) = normal_appearance(d, &ad) else {
                flattened += 1;
                continue;
            };
            let Some(sd) = d.get_dict(ap) else {
                flattened += 1;
                continue;
            };
            let bbox = d.dget(&sd, b"BBox").map(|o| numbers(d, &o)).filter(|v| v.len() >= 4).map(|v| [v[0].min(v[2]), v[1].min(v[3]), v[0].max(v[2]), v[1].max(v[3])]).unwrap_or([0.0, 0.0, rect[2] - rect[0], rect[3] - rect[1]]);
            let m = d.dget(&sd, b"Matrix").map(|o| numbers(d, &o)).filter(|v| v.len() >= 6).unwrap_or(vec![1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
            let corners = [(bbox[0], bbox[1]), (bbox[2], bbox[1]), (bbox[2], bbox[3]), (bbox[0], bbox[3])].map(|(x, y)| (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]));
            let xs = corners.map(|c| c.0);
            let ys = corners.map(|c| c.1);
            let (x0, y0) = (xs.iter().cloned().fold(f64::INFINITY, f64::min), ys.iter().cloned().fold(f64::INFINITY, f64::min));
            let (x1, y1) = (xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max), ys.iter().cloned().fold(f64::NEG_INFINITY, f64::max));
            if x1 - x0 < 1e-6 || y1 - y0 < 1e-6 {
                flattened += 1;
                continue;
            }
            let sx = (rect[2] - rect[0]) / (x1 - x0);
            let sy = (rect[3] - rect[1]) / (y1 - y0);
            let tx = rect[0] - x0 * sx;
            let ty = rect[1] - y0 * sy;
            let name = add_resource(d, pr, &mut pd, b"XObject", "An", ap);
            let _ = writeln!(content, "q {sx:.4} 0 0 {sy:.4} {tx:.4} {ty:.4} cm /{name} Do Q");
            flattened += 1;
        }
        if !content.is_empty() {
            add_content(d, &mut pd, content.as_bytes(), false);
            d.set(pr, Obj::Dict(pd));
        }
        remove_annots(d, pr, &remove)?;
    }
    Ok(flattened)
}

/// Bake form widgets and/or annotations into page content. With `forms`, field appearances are
/// brought up to date first so filled values are shown. Returns `(widgets, annotations)`.
pub fn flatten_doc(d: &mut EditDoc, forms: bool, annotations: bool, pages: Option<&[usize]>) -> Result<(usize, usize)> {
    let f_count = if forms {
        let _ = forms::ensure_appearances(d);
        flatten(d, pages)?
    } else {
        0
    };
    let a_count = if annotations {
        flatten_annotations(d, pages)?
    } else {
        0
    };
    Ok((f_count, a_count))
}

/// Total number of `/Widget` annotations across all pages.
pub fn count_form_widgets(d: &EditDoc) -> usize {
    let mut n = 0;
    for p in 0..d.page_count() {
        let Some(pd) = d.page(p).ok().and_then(|pr| d.get_dict(pr)) else { continue };
        let Some(list) = d.dget(&pd, b"Annots").and_then(|a| a.as_array().cloned()) else { continue };
        for r in list.iter().filter_map(|o| o.as_ref()) {
            if d.get_dict(r).is_some_and(|a| a.name(b"Subtype") == Some(b"Widget")) {
                n += 1;
            }
        }
    }
    n
}

/// Total number of non-widget, non-link, non-popup annotations across all pages.
pub fn count_flattenable_annotations(d: &EditDoc) -> usize {
    let mut n = 0;
    for p in 0..d.page_count() {
        let Some(pd) = d.page(p).ok().and_then(|pr| d.get_dict(pr)) else { continue };
        let Some(list) = d.dget(&pd, b"Annots").and_then(|a| a.as_array().cloned()) else { continue };
        for r in list.iter().filter_map(|o| o.as_ref()) {
            if d.get_dict(r).is_some_and(|a| is_flattenable_subtype(&a)) {
                n += 1;
            }
        }
    }
    n
}