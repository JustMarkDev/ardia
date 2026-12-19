//! Text set in a standard font or an embedded one (a caller's TTF/OTF, a system family): the
//! fourteen standard PDF fonts by name, and any face shaped, subsetted and embedded as a Type0
//! font (see `edit::scripts`) so non-Latin text extracts and searches as typed.
//!
//! Public coordinates here are page space: points from the displayed page's top-left, y down.
//! Standard fonts use WinAnsi codes and the character set's own fallback (the system's fonts, as
//! `edit::scripts` finds them) where a character isn't WinAnsi; an embedded face sets everything
//! and falls back the same way for characters it lacks.

use super::images::fmt;
use super::scripts::Setter;
use super::stamp::{add_content, add_resource, win_ansi_code};
use super::{EditDoc, PageGeom};
use crate::pdf::{Dict, Obj, Ref};
use crate::util::invalid;
use kurbo::Affine;
use reader_core::{Error, Result};
use std::fmt::Write as _;
use std::sync::Arc;

/// One of the fourteen fonts every reader has (ISO 32000-2, 9.6.2.2): no program is embedded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StandardFont {
    Helvetica,
    HelveticaBold,
    HelveticaOblique,
    HelveticaBoldOblique,
    TimesRoman,
    TimesBold,
    TimesItalic,
    TimesBoldItalic,
    Courier,
    CourierBold,
    CourierOblique,
    CourierBoldOblique,
    Symbol,
    ZapfDingbats,
}

impl StandardFont {
    /// A font by its PDF name (`Helvetica-Bold`), its PostScript spelling (`Times-Roman`), its
    /// lower-case or underscored form (`helvetica_bold`, `times italic`), or a common family
    /// alias (`Arial`, `Times New Roman`, `Courier New`).
    pub fn from_name(name: &str) -> Option<StandardFont> {
        let k: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).flat_map(char::to_lowercase).collect();
        Some(match k.as_str() {
            "helvetica" | "helveticaregular" | "arial" | "arialmt" | "sans" | "sansserif" => StandardFont::Helvetica,
            "helveticabold" | "arialbold" | "arialboldmt" => StandardFont::HelveticaBold,
            "helveticaoblique" | "helveticaitalic" | "arialitalic" => StandardFont::HelveticaOblique,
            "helveticaboldoblique" | "helveticabolditalic" | "arialbolditalic" => StandardFont::HelveticaBoldOblique,
            "times" | "timesroman" | "timesnewroman" | "timesnewromanpsmt" | "serif" => StandardFont::TimesRoman,
            "timesbold" | "timesnewromanbold" | "timesnewromanpsboldmt" => StandardFont::TimesBold,
            "timesitalic" | "timesnewromanitalic" | "timesnewromanpsitalicmt" => StandardFont::TimesItalic,
            "timesbolditalic" | "timesnewromanbolditalic" | "timesnewromanpsbolditalicmt" => StandardFont::TimesBoldItalic,
            "courier" | "couriernew" | "couriernewpsmt" | "mono" | "monospace" => StandardFont::Courier,
            "courierbold" | "couriernewbold" | "couriernewpsboldmt" => StandardFont::CourierBold,
            "courieroblique" | "courieritalic" | "couriernewitalic" | "couriernewpsitalicmt" => StandardFont::CourierOblique,
            "courierboldoblique" | "courierbolditalic" | "couriernewbolditalic" | "couriernewpsbolditalicmt" => StandardFont::CourierBoldOblique,
            "symbol" => StandardFont::Symbol,
            "zapfdingbats" | "zapfdingbat" => StandardFont::ZapfDingbats,
            _ => return None,
        })
    }

    /// Its name in a PDF's /BaseFont.
    pub fn pdf_name(&self) -> &'static [u8] {
        match self {
            StandardFont::Helvetica => b"Helvetica",
            StandardFont::HelveticaBold => b"Helvetica-Bold",
            StandardFont::HelveticaOblique => b"Helvetica-Oblique",
            StandardFont::HelveticaBoldOblique => b"Helvetica-BoldOblique",
            StandardFont::TimesRoman => b"Times-Roman",
            StandardFont::TimesBold => b"Times-Bold",
            StandardFont::TimesItalic => b"Times-Italic",
            StandardFont::TimesBoldItalic => b"Times-BoldItalic",
            StandardFont::Courier => b"Courier",
            StandardFont::CourierBold => b"Courier-Bold",
            StandardFont::CourierOblique => b"Courier-Oblique",
            StandardFont::CourierBoldOblique => b"Courier-BoldOblique",
            StandardFont::Symbol => b"Symbol",
            StandardFont::ZapfDingbats => b"ZapfDingbats",
        }
    }

    /// The name as people write it (`Helvetica-Bold`).
    pub fn name(self) -> &'static str {
        // The names are ASCII.
        std::str::from_utf8(self.pdf_name()).unwrap_or("Helvetica")
    }

    /// Symbol and ZapfDingbats carry their own encodings: no /Encoding entry, and a code is the
    /// character itself in their set.
    pub fn own_encoding(self) -> bool {
        matches!(self, StandardFont::Symbol | StandardFont::ZapfDingbats)
    }

    fn hayro(self) -> hayro_font::StandardFont {
        use hayro_font::StandardFont as H;
        match self {
            StandardFont::Helvetica => H::Helvetica,
            StandardFont::HelveticaBold => H::HelveticaBold,
            StandardFont::HelveticaOblique => H::HelveticaOblique,
            StandardFont::HelveticaBoldOblique => H::HelveticaBoldOblique,
            StandardFont::TimesRoman => H::TimesRoman,
            StandardFont::TimesBold => H::TimesBold,
            StandardFont::TimesItalic => H::TimesItalic,
            StandardFont::TimesBoldItalic => H::TimesBoldItalic,
            StandardFont::Courier => H::Courier,
            StandardFont::CourierBold => H::CourierBold,
            StandardFont::CourierOblique => H::CourierOblique,
            StandardFont::CourierBoldOblique => H::CourierBoldOblique,
            StandardFont::Symbol => H::Symbol,
            StandardFont::ZapfDingbats => H::ZapfDingBats,
        }
    }

    /// The advance of a WinAnsi code, in thousandths of an em (0 for a code the font lacks).
    pub(crate) fn width(self, code: u8) -> f64 {
        self.hayro().win_ansi_width(code).unwrap_or(0.0) as f64
    }

    /// The code `c` is drawn with (Symbol's and ZapfDingbats' own encodings: the character's code).
    fn code(self, c: char) -> Option<u8> {
        if self.own_encoding() {
            (('\u{20}'..='\u{ff}').contains(&c)).then_some(c as u8)
        } else {
            win_ansi_code(c)
        }
    }
}

/// A block of text's horizontal alignment in its box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

/// The font a piece of text is set in.
#[derive(Clone, Debug, PartialEq)]
pub enum FontSpec {
    /// One every reader has.
    Standard(StandardFont),
    /// A caller's font file (TTF, OTF, a collection): its bytes, the face's index in them, and an
    /// optional name for reports.
    Embedded { bytes: Arc<Vec<u8>>, index: u32, name: Option<String> },
    /// A family installed on the system (`reader_core::fonts`), regular weight.
    System(String),
}

impl FontSpec {
    /// A font file's face.
    pub fn embedded(bytes: impl Into<Arc<Vec<u8>>>, index: u32) -> FontSpec {
        FontSpec::Embedded { bytes: bytes.into(), index, name: None }
    }

    /// How a report names it.
    pub fn describe(&self) -> String {
        match self {
            FontSpec::Standard(f) => f.name().to_string(),
            FontSpec::Embedded { name, index, .. } => match name {
                Some(n) => n.clone(),
                None if *index == 0 => "the font file".into(),
                None => format!("the font file (face {index})"),
            },
            FontSpec::System(n) => n.clone(),
        }
    }
}

impl serde::Serialize for FontSpec {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        #[derive(serde::Serialize)]
        #[serde(rename_all = "snake_case")]
        enum Repr<'a> {
            Standard(StandardFont),
            Embedded {
                #[serde(with = "crate::util::b64")]
                bytes: &'a [u8],
                index: u32,
                name: Option<&'a str>,
            },
            System(&'a str),
        }
        match self {
            FontSpec::Standard(f) => Repr::Standard(*f).serialize(s),
            FontSpec::Embedded { bytes, index, name } => Repr::Embedded { bytes, index: *index, name: name.as_deref() }.serialize(s),
            FontSpec::System(n) => Repr::System(n).serialize(s),
        }
    }
}

impl<'de> serde::Deserialize<'de> for FontSpec {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "snake_case")]
        enum Repr {
            Standard(StandardFont),
            Embedded {
                #[serde(with = "crate::util::b64")]
                bytes: Vec<u8>,
                #[serde(default)]
                index: u32,
                #[serde(default)]
                name: Option<String>,
            },
            System(String),
        }
        Ok(match Repr::deserialize(d)? {
            Repr::Standard(f) => FontSpec::Standard(f),
            Repr::Embedded { bytes, index, name } => FontSpec::Embedded { bytes: Arc::new(bytes), index, name },
            Repr::System(n) => FontSpec::System(n),
        })
    }
}

/// A standard font's dictionary, as a page resource.
pub fn write_standard_font(d: &mut EditDoc, font: StandardFont) -> Ref {
    let mut f = Dict::new();
    f.set("Type", Obj::name(b"Font"));
    f.set("Subtype", Obj::name(b"Type1"));
    f.set("BaseFont", Obj::name(font.pdf_name()));
    if !font.own_encoding() {
        f.set("Encoding", Obj::name(b"WinAnsiEncoding"));
    }
    d.add(Obj::Dict(f))
}

/// A box of text set on a page: page space, `[x0, y0, x1, y1]` from the displayed top-left, y down.
/// A box with no width (`x1 <= x0`) sets each paragraph on one line; one with no height
/// (`y1 <= y0`) draws every line.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct TextBox {
    pub text: String,
    pub rect: [f64; 4],
    pub font: FontSpec,
    pub size: f64,
    /// A line's height in multiples of the size (1.2 when 0 or less).
    #[serde(default)]
    pub line_height: f64,
    /// RGB, 0..1.
    #[serde(default)]
    pub color: [f64; 3],
    /// 0 (invisible) to 1.
    #[serde(default = "one")]
    pub opacity: f64,
    #[serde(default)]
    pub align: Align,
    /// Degrees counter-clockwise, about the box's centre.
    #[serde(default)]
    pub rotate_deg: f64,
    /// Draw beneath the page's own content.
    #[serde(default)]
    pub under: bool,
    /// An optional content group (layer) the text belongs to.
    #[serde(default)]
    pub ocg: Option<Ref>,
    /// Invisible text (`3 Tr`): found, searched and selected, drawing nothing (a text layer over
    /// a picture).
    #[serde(default)]
    pub invisible: bool,
    /// Extra space between characters, points (`Tc`), counted in a line's width and its wrapping.
    #[serde(default)]
    pub letter_spacing: f64,
}

fn one() -> f64 {
    1.0
}

impl Default for TextBox {
    fn default() -> Self {
        TextBox {
            text: String::new(),
            rect: [0.0; 4],
            font: FontSpec::Standard(StandardFont::Helvetica),
            size: 12.0,
            line_height: 1.2,
            color: [0.0; 3],
            opacity: 1.0,
            align: Align::Left,
            rotate_deg: 0.0,
            under: false,
            ocg: None,
            invisible: false,
            letter_spacing: 0.0,
        }
    }
}

/// What an embedded or system face's line is measured with when a standard font isn't the one
/// setting it (the name the operators switch back to, never used for a glyph).
fn standard_base(font: &FontSpec) -> StandardFont {
    match font {
        FontSpec::Standard(f) => *f,
        _ => StandardFont::Helvetica,
    }
}

fn seed(setter: &mut Setter, font: &FontSpec) -> Result<()> {
    match font {
        FontSpec::Standard(_) => Ok(()),
        FontSpec::Embedded { bytes, index, .. } => {
            let data: Arc<dyn AsRef<[u8]> + Send + Sync> = bytes.clone();
            if setter.seed(data, *index) {
                Ok(())
            } else {
                Err(invalid("that font can't be embedded: its licence forbids it, or it has no outlines"))
            }
        }
        FontSpec::System(name) => {
            let (data, index) = reader_core::fonts::family(name, false, false)
                .ok_or_else(|| invalid(format!("no font family {name:?} is installed here, or this build has no system fonts: give a font file instead")))?;
            if setter.seed(data, index) {
                Ok(())
            } else {
                Err(invalid(format!("the system font {name:?} can't be embedded")))
            }
        }
    }
}

/// The standard-font code a character is set in: none when the text is set entirely in an
/// embedded face or a system family (every character goes through it).
fn encoder(font: &FontSpec, base: StandardFont) -> impl Fn(char) -> Option<u8> {
    let standard = matches!(font, FontSpec::Standard(_));
    move |c: char| if standard { base.code(c) } else { None }
}

fn unreadable(font: &FontSpec, c: char) -> Error {
    invalid(format!("`{c}` isn't in {} or in any fallback font this build has", font.describe()))
}

/// How many characters a text box sets at most (a page of prose many times over; a guard against
/// a call that would take minutes).
const MAX_CHARS: usize = 200_000;

/// Break `para` into lines no wider than `max` points (0: one line), measured in `setter` at
/// `size`; spaces at a break are dropped. A word longer than the box is left whole (it can't be
/// broken), and the error is a character no font has. `spacing` is the extra space between
/// characters (`Tc`), counted in each line's width.
fn wrap(setter: &mut Setter, para: &str, max: f64, size: f64, spacing: f64) -> std::result::Result<Vec<String>, char> {
    if max <= 0.0 {
        return Ok(vec![para.to_string()]);
    }
    let mut ends: Vec<usize> = unicode_linebreak::linebreaks(para).map(|(i, _)| i).filter(|&i| i > 0).collect();
    if ends.last().copied() != Some(para.len()) {
        ends.push(para.len());
    }
    ends.dedup();
    let mut lines = Vec::new();
    let mut start = 0usize;
    while start < para.len() {
        let mut last = None;
        for &at in ends.iter().filter(|&&at| at > start) {
            let line = para[start..at].trim_end();
            let gaps = line.chars().count().saturating_sub(1) as f64 * spacing;
            if setter.measure(line)? * size / 1000.0 + gaps <= max {
                last = Some(at);
            } else {
                break;
            }
        }
        // Nothing fits (a word longer than the box, or a break opportunity past it): take the
        // first one, and let the line run over rather than splitting a character cluster.
        let Some(at) = last.or_else(|| ends.iter().copied().find(|&at| at > start)) else { break };
        lines.push(para[start..at].trim_end().to_string());
        start = at;
        while let Some(c) = para[start..].chars().next() {
            if !c.is_whitespace() {
                break;
            }
            start += c.len_utf8();
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    Ok(lines)
}

/// A line's width in points, as [`add_text`] sets it (`text` is one line).
pub fn measure(font: &FontSpec, text: &str, size: f64) -> Result<f64> {
    let base = standard_base(font);
    let encode = encoder(font, base);
    let width = |b: u8| base.width(b);
    let mut setter = Setter::new(text, &encode, &width, None);
    seed(&mut setter, font)?;
    let line = setter.line(text).map_err(|c| unreadable(font, c))?;
    Ok(line.width * size / 1000.0)
}

/// A font's ascent and descent at `size` points (ascent above the baseline, descent below).
pub fn vertical_metrics(font: &FontSpec, size: f64) -> (f64, f64) {
    match font {
        FontSpec::Standard(StandardFont::Courier | StandardFont::CourierBold | StandardFont::CourierOblique | StandardFont::CourierBoldOblique) => (0.629 * size, 0.157 * size),
        FontSpec::Standard(_) => (0.718 * size, 0.207 * size),
        _ => (0.8 * size, 0.2 * size),
    }
}

/// Where a line is set and how it's painted, for [`draw_line`].
pub(crate) struct LinePlace {
    /// Page space, on the baseline.
    pub origin: [f64; 2],
    /// Degrees counter-clockwise about the origin.
    pub rotate: f64,
    pub color: [f64; 3],
    pub opacity: f64,
    pub under: bool,
    /// `3 Tr`: drawn by nothing, read and searched the same.
    pub invisible: bool,
    /// Extra space between characters, points (`Tc`).
    pub letter_spacing: f64,
    /// An optional content group (layer) the line belongs to.
    pub ocg: Option<Ref>,
}

/// Rename the font resources the setter wrote (`/RdrU0 …`) to the page's names, in two phases: a
/// name that becomes another's old name must not then be renamed by that one (on a page with a
/// text box already, every subset shifts up, so `RdrU1 -> RdrU2` follows `RdrU0 -> RdrU1`).
fn apply_renames(ops: &mut String, renames: &[(String, String)]) {
    if renames.is_empty() {
        return;
    }
    for (i, (old, _)) in renames.iter().enumerate() {
        *ops = ops.replace(&format!("/{old} "), &format!("/__RdrSwap{i}__ "));
    }
    for (i, (_, used)) in renames.iter().enumerate() {
        *ops = ops.replace(&format!("/__RdrSwap{i}__ "), &format!("/{used} "));
    }
}

/// One line set in `font` and embedded (or in a standard font), at `at` (the baseline's origin,
/// and its turn): the operators, the page's resources for its fonts, and nothing else on the page.
#[allow(clippy::too_many_arguments)]
fn line_ops(d: &mut EditDoc, pid: Ref, g: &PageGeom, font: &FontSpec, line: &str, size: f64, at: ([f64; 2], f64), invisible: bool, spacing: f64) -> Result<String> {
    let (origin, rotate) = at;
    let base = standard_base(font);
    let encode = encoder(font, base);
    let width = |b: u8| base.width(b);
    let mut setter = Setter::new(line, &encode, &width, None);
    seed(&mut setter, font)?;
    let l = setter.line(line).map_err(|c| unreadable(font, c))?;
    let base_ref = write_standard_font(d, base);
    let mut pd = d.get_dict(pid).ok_or_else(|| invalid("page object missing"))?;
    let base_name = add_resource(d, pid, &mut pd, b"Font", "RdrF", base_ref);
    // The subset's fonts, under the names their operators use (renamed only if the page already
    // has a resource of that name).
    let mut renames = Vec::new();
    for (name, r) in setter.fonts(d) {
        let used = add_resource(d, pid, &mut pd, b"Font", "RdrU", r);
        let old = String::from_utf8_lossy(&name).into_owned();
        if old != used {
            renames.push((old, used));
        }
    }
    d.set(pid, Obj::Dict(pd));
    let place = Affine::translate((origin[0], origin[1])) * Affine::rotate(-rotate.to_radians()) * Affine::new([size, 0.0, 0.0, -size, 0.0, 0.0]);
    let m = (g.to_page().inverse() * place).as_coeffs();
    let mut ops = setter.show(&l, &base_name, 1.0);
    apply_renames(&mut ops, &renames);
    // `Tc` is in unscaled text space: the size baked into `Tm` multiplies it, so the value here
    // is a point of spacing divided by that size (ISO 32000-1 9.3.2).
    let tc = if spacing.is_finite() && spacing != 0.0 && size > 0.0 { format!("{} Tc ", fmt(spacing / size)) } else { String::new() };
    let tr = if invisible { "3 Tr " } else { "" };
    let tr_end = if invisible { " 0 Tr" } else { "" };
    Ok(format!("BT /{base_name} 1.00 Tf {tc}{tr}{:.4} {:.4} {:.4} {:.4} {:.4} {:.4} Tm {ops}{tr_end} ET", m[0], m[1], m[2], m[3], m[4], m[5]))
}

/// A single line for a stamp, drawn where `place` says. Returns the line's width in points.
pub(crate) fn draw_line(d: &mut EditDoc, pid: Ref, font: &FontSpec, text: &str, size: f64, place: &LinePlace) -> Result<f64> {
    let g = PageGeom::of(d, pid);
    let spacing = if place.letter_spacing.is_finite() { place.letter_spacing } else { 0.0 };
    let w = measure(font, text, size)? + text.chars().count().saturating_sub(1) as f64 * spacing;
    // The line's own fonts go on the page first; the resources below are added to what it made.
    let content = line_ops(d, pid, &g, font, text, size, (place.origin, place.rotate), place.invisible, spacing)?;
    let mut pd = d.get_dict(pid).ok_or_else(|| invalid("page object missing"))?;
    let gs = global_state(d, pid, &mut pd, place.opacity.clamp(0.0, 1.0), place.opacity.clamp(0.0, 1.0));
    let oc = place.ocg.map(|r| ocg_name(d, pid, &mut pd, r));
    let mut body = String::from("q\n");
    if let Some(name) = &oc {
        let _ = writeln!(body, "/OC /{name} BDC");
    }
    if let Some(name) = gs {
        let _ = writeln!(body, "/{name} gs");
    }
    let _ = writeln!(body, "{} {} {} rg", fmt(place.color[0]), fmt(place.color[1]), fmt(place.color[2]));
    body.push_str(&content);
    if oc.is_some() {
        body.push_str("\nEMC");
    }
    body.push_str("\nQ\n");
    add_content(d, &mut pd, body.as_bytes(), place.under);
    d.set(pid, Obj::Dict(pd));
    Ok(w)
}

/// The /ExtGState for an opacity below 1 (none at 1), as the page's resource.
fn global_state(d: &mut EditDoc, pid: Ref, pd: &mut Dict, fill: f64, stroke: f64) -> Option<String> {
    if fill >= 1.0 && stroke >= 1.0 {
        return None;
    }
    let mut gs = Dict::new();
    gs.set("Type", Obj::name(b"ExtGState"));
    gs.set("ca", super::real(fill.clamp(0.0, 1.0)));
    gs.set("CA", super::real(stroke.clamp(0.0, 1.0)));
    let r = d.add(Obj::Dict(gs));
    Some(add_resource(d, pid, pd, b"ExtGState", "RdrGS", r))
}

/// The /Properties name of an optional content group.
fn ocg_name(d: &mut EditDoc, pid: Ref, pd: &mut Dict, ocg: Ref) -> String {
    add_resource(d, pid, pd, b"Properties", "RdrOC", ocg)
}

/// Set `item`'s text on page `page` (0-based).
pub fn add_text(d: &mut EditDoc, page: usize, item: &TextBox) -> Result<()> {
    if !(item.size > 0.0 && item.size <= 2000.0) {
        return Err(invalid("the font size must be between 0 and 2000 points"));
    }
    if item.text.is_empty() {
        return Ok(());
    }
    if item.text.chars().count() > MAX_CHARS {
        return Err(invalid(format!("a text box sets at most {MAX_CHARS} characters")));
    }
    let pid = d.page(page)?;
    let mut pd = d.get_dict(pid).ok_or_else(|| invalid("page object missing"))?;
    let g = PageGeom::of(d, pid);
    let [x0, y0, x1, y1] = item.rect;
    let box_w = if x1 > x0 { x1 - x0 } else { 0.0 };
    let box_h = if y1 > y0 { y1 - y0 } else { 0.0 };
    let size = item.size;
    let spacing = if item.letter_spacing.is_finite() { item.letter_spacing } else { 0.0 };
    // The `Tc` an operator sets, between the characters of a line: in unscaled text space, so the
    // size in `Tm` multiplies it (ISO 32000-1 9.3.2); `spacing` is in points.
    let tc = if spacing != 0.0 && size > 0.0 { format!("{} Tc ", fmt(spacing / size)) } else { String::new() };
    let tr = if item.invisible { "3 Tr " } else { "" };
    let tr_end = if item.invisible { " 0 Tr" } else { "" };
    let lh = if item.line_height > 0.0 { item.line_height } else { 1.2 };
    let base = standard_base(&item.font);
    let encode = encoder(&item.font, base);
    let width = |b: u8| base.width(b);
    let mut setter = Setter::new(&item.text, &encode, &width, None);
    seed(&mut setter, &item.font)?;
    let mut lines = Vec::new();
    for para in item.text.split('\n') {
        lines.extend(wrap(&mut setter, para, box_w, size, spacing).map_err(|c| unreadable(&item.font, c))?);
    }
    // The base font's dictionary (the standard one, or the name embedded runs switch back to).
    let base_ref = write_standard_font(d, base);
    let base_name = add_resource(d, pid, &mut pd, b"Font", "RdrF", base_ref);
    let ascent = vertical_metrics(&item.font, size).0;
    // Rotation about the box's centre; a box with no width or height starts at (x0, y0), so that
    // is its pivot (an unconstrained box is a point, not a box from the origin).
    let cx = if x1 > x0 { (x0 + x1) / 2.0 } else { x0 };
    let cy = if y1 > y0 { (y0 + y1) / 2.0 } else { y0 };
    let pivot = Affine::translate((cx, cy)) * Affine::rotate(-item.rotate_deg.to_radians()) * Affine::translate((-cx, -cy));
    let mut ops = String::new();
    let mut rendered = 0usize;
    for (k, text) in lines.iter().enumerate() {
        let baseline = y0 + ascent + k as f64 * lh * size;
        // A box with a bottom keeps its text in it.
        if box_h > 0.0 && baseline > y1 + 0.01 && k > 0 {
            break;
        }
        let line = setter.line(text).map_err(|c| unreadable(&item.font, c))?;
        let w = line.width * size / 1000.0 + text.chars().count().saturating_sub(1) as f64 * spacing;
        let dx = match item.align {
            Align::Left => 0.0,
            Align::Center => (box_w - w) / 2.0,
            Align::Right => box_w - w,
        };
        let place = pivot
            * Affine::translate((x0 + dx, baseline))
            * Affine::new([size, 0.0, 0.0, -size, 0.0, 0.0]);
        let m = (g.to_page().inverse() * place).as_coeffs();
        let shown = setter.show(&line, &base_name, 1.0);
        let _ = writeln!(ops, "BT /{base_name} 1.00 Tf {tc}{tr}{:.4} {:.4} {:.4} {:.4} {:.4} {:.4} Tm {shown}{tr_end} ET", m[0], m[1], m[2], m[3], m[4], m[5]);
        rendered += 1;
    }
    if rendered == 0 {
        return Ok(());
    }
    // The subset's fonts, named as their operators use them.
    let mut renames = Vec::new();
    for (name, r) in setter.fonts(d) {
        let used = add_resource(d, pid, &mut pd, b"Font", "RdrU", r);
        let old = String::from_utf8_lossy(&name).into_owned();
        if old != used {
            renames.push((old, used));
        }
    }
    apply_renames(&mut ops, &renames);
    let mut body = String::from("q\n");
    if let Some(gs) = global_state(d, pid, &mut pd, item.opacity, item.opacity) {
        let _ = writeln!(body, "/{gs} gs");
    }
    let oc = item.ocg.map(|r| ocg_name(d, pid, &mut pd, r));
    if let Some(name) = &oc {
        let _ = writeln!(body, "/OC /{name} BDC");
    }
    let _ = writeln!(body, "{} {} {} rg", fmt(item.color[0]), fmt(item.color[1]), fmt(item.color[2]));
    body.push_str(&ops);
    if oc.is_some() {
        body.push_str("EMC\n");
    }
    body.push_str("Q\n");
    add_content(d, &mut pd, body.as_bytes(), item.under);
    d.set(pid, Obj::Dict(pd));
    Ok(())
}
