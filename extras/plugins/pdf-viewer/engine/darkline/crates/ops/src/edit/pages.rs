//! Page and document edits: rotation, crop boxes, metadata.

use super::{EditDoc, PageGeom, Pick, rect_obj};
use crate::pdf::{Dict, Obj, Ref};
use crate::util::{decode_text, encode_text, invalid, pdf_date, to_pdf_date};
use reader_core::Result;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};

/// Rotate pages by `degrees` (a multiple of 90), or set their rotation with `absolute`.
pub fn rotate(d: &mut EditDoc, pages: &[usize], degrees: i32, absolute: bool) -> Result<()> {
    if degrees % 90 != 0 {
        return Err(invalid(format!("rotation must be a multiple of 90, not {degrees}")));
    }
    // With a new page list, rotation belongs to the picked page (duplicates turn separately).
    // `pick.rotate` is a delta added to the source page's inherited /Rotate on assembly/overlay,
    // so an absolute angle subtracts the source page's own angle.
    if let Some(picks) = d.st.pages.as_ref() {
        let n = picks.len();
        let bases: Vec<i32> = if absolute {
            pages
                .iter()
                .map(|&p| {
                    let pick = picks.get(p).ok_or_else(|| reader_core::Error::page(p, n))?;
                    let r = d.source_pages(pick.source)[pick.page];
                    Ok(PageGeom::of(d, r).rotate)
                })
                .collect::<Result<_>>()?
        } else {
            Vec::new()
        };
        if let Some(picks) = d.st.pages.as_mut() {
            for (i, &p) in pages.iter().enumerate() {
                let pick = picks.get_mut(p).ok_or_else(|| reader_core::Error::page(p, n))?;
                pick.rotate = if absolute { (degrees - bases[i]).rem_euclid(360) } else { (pick.rotate + degrees).rem_euclid(360) };
            }
        }
        return Ok(());
    }
    for (i, &p) in pages.iter().enumerate() {
        d.relax(i);
        let r = d.page(p)?;
        let cur = PageGeom::of(d, r).rotate;
        let mut page = d.get_dict(r).ok_or_else(|| invalid("page object missing"))?;
        page.set("Rotate", Obj::Int((if absolute { degrees } else { cur + degrees }).rem_euclid(360) as i64));
        d.set(r, Obj::Dict(page));
    }
    Ok(())
}

/// A copy of page `page` of source `source` for a page list that picks it again: an object of its
/// own, so what's added to one copy stays on it, with its own copies of the annotations (form
/// widgets stay with the first, as a rewrite does). Returns its index among the source's pages.
pub(crate) fn copy(d: &mut EditDoc, source: usize, page: usize) -> usize {
    let from = d.source_pages(source)[page];
    let mut pd = d.get_dict(from).unwrap_or_default();
    let me = d.add(Obj::Null);
    let mut own = Vec::new();
    let annots = d.dget(&pd, b"Annots").and_then(|a| a.as_array().cloned()).unwrap_or_default();
    // Old annotation -> its copy, so a reply's /IRT follows its annotation instead of pointing
    // into the page it came from (which may not be kept at all).
    let mut copies: std::collections::HashMap<Ref, Ref> = std::collections::HashMap::new();
    for a in annots {
        let Some(mut ad) = d.resolve(&a).as_dict().cloned() else { continue };
        if is_widget(d, &a) || ad.name(b"Subtype") == Some(b"Popup") {
            continue;
        }
        ad.remove(b"Popup");
        ad.remove(b"Parent");
        ad.set("P", me);
        // Its own name: two copies with one /NM confuse readers and link targets.
        let (nm, _) = super::annots::stamp();
        ad.set("NM", Obj::Str(nm.into_bytes()));
        let new = d.add(Obj::Dict(ad));
        if let Some(old) = a.as_ref() {
            copies.insert(old, new);
        }
        own.push(Obj::Ref(new));
    }
    for (_, new) in copies.clone() {
        let Some(mut nd) = d.get_dict(new) else { continue };
        let mut changed = false;
        if let Some(Obj::Ref(t)) = nd.get(b"IRT") {
            match copies.get(t) {
                Some(r) => nd.set("IRT", Obj::Ref(*r)),
                None => {
                    nd.remove(b"IRT");
                }
            }
            changed = true;
        }
        if let Some(mut act) = d.dget(&nd, b"A").and_then(|x| x.as_dict().cloned()) {
            let key = match act.name(b"S") {
                Some(b"Rendition") => Some("AN"),
                Some(b"GoTo3DView") => Some("TA"),
                _ => None,
            };
            if let Some(key) = key
                && let Some(target) = act.get(key.as_bytes()).and_then(|o| o.as_ref())
                && let Some(&remapped) = copies.get(&target)
            {
                act.set(key, Obj::Ref(remapped));
                nd.set("A", Obj::Dict(act));
                changed = true;
            }
        }
        if changed {
            d.set(new, Obj::Dict(nd));
        }
    }
    if own.is_empty() {
        pd.remove(b"Annots");
    } else {
        pd.set("Annots", Obj::Array(own));
    }
    d.set(me, Obj::Dict(pd));
    let file_page = d.st.copy_of.get(&from).copied().unwrap_or(from);
    d.st.copy_of.insert(me, file_page);
    if !d.st.copied.contains_key(&source) {
        let base = d.source_pages(source).to_vec();
        d.st.copied.insert(source, base);
    }
    let list = d.st.copied.get_mut(&source).expect("inserted above");
    list.push(me);
    list.len() - 1
}

pub(crate) fn is_widget(d: &EditDoc, a: &Obj) -> bool {
    d.resolve(a).as_dict().is_some_and(|ad| ad.name(b"Subtype") == Some(b"Widget"))
}

/// Puts the widgets of a page picked more than once on whichever of its copies comes first in
/// `picks`, where a rewrite keeps them (a widget is on one page).
pub(crate) fn widgets_to_first(d: &mut EditDoc, picks: &[Pick]) {
    if d.st.copy_of.is_empty() {
        return;
    }
    let mut first: HashMap<Ref, Ref> = HashMap::new();
    for p in picks {
        let r = d.source_pages(p.source)[p.page];
        first.entry(d.st.copy_of.get(&r).copied().unwrap_or(r)).or_insert(r);
    }
    let mut members: Vec<(Ref, Ref)> = d.st.copy_of.iter().flat_map(|(&c, &o)| [(o, c), (o, o)]).collect();
    members.sort();
    members.dedup();
    for (orig, m) in members {
        let Some(&to) = first.get(&orig).filter(|&&to| to != m) else { continue };
        let Some(mut md) = d.get_dict(m) else { continue };
        let Some(Obj::Array(list)) = d.dget(&md, b"Annots") else { continue };
        let (widgets, rest): (Vec<Obj>, Vec<Obj>) = list.into_iter().partition(|a| is_widget(d, a));
        if widgets.is_empty() {
            continue;
        }
        if rest.is_empty() {
            md.remove(b"Annots");
        } else {
            md.set("Annots", Obj::Array(rest));
        }
        d.set(m, Obj::Dict(md));
        let mut td = d.get_dict(to).unwrap_or_default();
        let mut list = widgets.clone();
        list.extend(d.dget(&td, b"Annots").and_then(|a| a.as_array().cloned()).unwrap_or_default());
        td.set("Annots", Obj::Array(list));
        d.set(to, Obj::Dict(td));
        for w in widgets.iter().filter_map(|w| w.as_ref()) {
            if let Some(mut wd) = d.get_dict(w) {
                wd.set("P", to);
                d.set(w, Obj::Dict(wd));
            }
        }
    }
}

/// Set each page's crop box to a page-space rectangle. Returns the boxes in user space.
pub fn crop(d: &mut EditDoc, boxes: &[(usize, [f64; 4])]) -> Result<Vec<[f64; 4]>> {
    let mut out = Vec::new();
    for (i, &(p, r)) in boxes.iter().enumerate() {
        d.relax(i);
        let pr = d.page(p)?;
        let g = PageGeom::of(d, pr);
        let u = g.user_rect(r);
        let m = g.media;
        let b = [u[0].max(m[0]), u[1].max(m[1]), u[2].min(m[2]), u[3].min(m[3])];
        if b[2] - b[0] < 1.0 || b[3] - b[1] < 1.0 {
            return Err(invalid(format!("the crop box for page {} is empty or outside the page", p + 1)));
        }
        let mut page = d.get_dict(pr).ok_or_else(|| invalid("page object missing"))?;
        page.set("CropBox", rect_obj(b));
        // A trim or art box larger than the new crop box would contradict it.
        page.remove(b"TrimBox");
        page.remove(b"ArtBox");
        d.set(pr, Obj::Dict(page));
        out.push(b);
    }
    Ok(out)
}

/// Document metadata: the info dictionary, plus XMP when asked for.
#[derive(Clone, Debug, Default, Serialize, schemars::JsonSchema)]
pub struct Metadata {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub keywords: Option<String>,
    pub creator: Option<String>,
    pub producer: Option<String>,
    /// ISO 8601.
    pub creation_date: Option<String>,
    pub modification_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trapped: Option<String>,
    /// Other info dictionary entries.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub custom: BTreeMap<String, String>,
    /// The XMP packet (with --xmp).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub xmp: Option<String>,
    /// The document has an XMP packet (which viewers may prefer over the info dictionary).
    pub has_xmp: bool,
}

const KEYS: [(&str, &str); 8] = [
    ("title", "Title"),
    ("author", "Author"),
    ("subject", "Subject"),
    ("keywords", "Keywords"),
    ("creator", "Creator"),
    ("producer", "Producer"),
    ("creation_date", "CreationDate"),
    ("modification_date", "ModDate"),
];

fn xmp(d: &EditDoc) -> Option<Vec<u8>> {
    let cat = d.catalog()?;
    match d.dget(&cat, b"Metadata")? {
        Obj::Stream(s) => d.stream_decoded(&s),
        _ => None,
    }
}

pub fn get_metadata(d: &EditDoc, with_xmp: bool) -> Metadata {
    let mut m = Metadata::default();
    let x = xmp(d);
    m.has_xmp = x.is_some();
    if with_xmp {
        m.xmp = x.map(|b| String::from_utf8_lossy(&b).into_owned());
    }
    let Some(info) = d.info_ref().and_then(|r| d.get_dict(r)) else { return m };
    for (k, v) in info.iter() {
        let text = match d.resolve(v) {
            Obj::Str(s) => decode_text(&s),
            Obj::Name(n) => String::from_utf8_lossy(&n).into_owned(),
            Obj::Int(i) => i.to_string(),
            Obj::Real(r) => r.to_string(),
            Obj::Bool(b) => b.to_string(),
            _ => continue,
        };
        match k.as_slice() {
            b"Title" => m.title = Some(text),
            b"Author" => m.author = Some(text),
            b"Subject" => m.subject = Some(text),
            b"Keywords" => m.keywords = Some(text),
            b"Creator" => m.creator = Some(text),
            b"Producer" => m.producer = Some(text),
            b"CreationDate" => m.creation_date = Some(pdf_date(&text)),
            b"ModDate" => m.modification_date = Some(pdf_date(&text)),
            b"Trapped" => m.trapped = Some(text),
            other => {
                m.custom.insert(String::from_utf8_lossy(other).into_owned(), text);
            }
        }
    }
    m
}

/// Apply changes to the info dictionary (see [`super::Op::SetMetadata`]).
pub fn set_metadata(d: &mut EditDoc, changes: &[(String, Option<String>)], clear: bool, strip_xmp: bool) -> Result<()> {
    let cur = d.info_ref();
    let mut info = if clear { Dict::new() } else { cur.and_then(|r| d.get_dict(r)).unwrap_or_default() };
    for (field, value) in changes {
        let key = KEYS.iter().find(|(f, k)| f.eq_ignore_ascii_case(field) || k.eq_ignore_ascii_case(field)).map(|(_, k)| k.to_string()).unwrap_or_else(|| field.clone());
        if key.is_empty() || key.contains(['/', ' ', '(', ')', '<', '>', '[', ']', '{', '}', '%']) {
            return Err(invalid(format!("`{field}` is not a usable metadata key")));
        }
        match value {
            None => {
                info.remove(key.as_bytes());
            }
            Some(v) => {
                let bytes = if key == "CreationDate" || key == "ModDate" {
                    let s = if v == "now" { now_pdf_date() } else { to_pdf_date(v).ok_or_else(|| invalid(format!("`{v}` is not a date (use ISO 8601, e.g. 2024-05-01T12:00:00Z, or now)")))? };
                    s.into_bytes()
                } else {
                    encode_text(v)
                };
                info.set(key.as_bytes(), Obj::Str(bytes));
            }
        }
    }
    match cur.filter(|r| !matches!(d.get(*r), None | Some(Obj::Null))) {
        Some(r) => d.set(r, Obj::Dict(info.clone())),
        None => {
            let r = d.add(Obj::Dict(info.clone()));
            d.st.info = Some(r);
        }
    }
    // XMP readers prefer: the same changes there.
    if !strip_xmp
        && let Some(packet) = xmp(d)
        && let Some(Obj::Ref(mr)) = d.catalog().and_then(|c| c.get(b"Metadata").cloned())
    {
        let keys: Vec<&str> = changes.iter().filter_map(|(f, _)| KEYS.iter().find(|(a, b)| a.eq_ignore_ascii_case(f) || b.eq_ignore_ascii_case(f)).map(|(_, k)| *k)).collect();
        let values: Vec<(&str, Option<String>)> = keys
            .iter()
            .map(|&k| {
                let v = match info.get(k.as_bytes()).map(|o| d.resolve(o)) {
                    Some(Obj::Str(s)) => Some(decode_text(&s)),
                    _ => None,
                };
                (k, if k.ends_with("Date") { v.map(|v| pdf_date(&v)) } else { v })
            })
            .collect();
        let refs: Vec<(&str, Option<&str>)> = values.iter().map(|(k, v)| (*k, v.as_deref())).collect();
        if let Some(new) = super::xmp::update(&String::from_utf8_lossy(&packet), &refs) {
            let mut sd = Dict::new();
            sd.set("Type", Obj::name(b"Metadata"));
            sd.set("Subtype", Obj::name(b"XML"));
            d.set(mr, Obj::Stream(Box::new(crate::pdf::StreamObj { dict: sd, data: crate::pdf::Data::Bytes(new.into_bytes().into()) })));
        }
    }
    if strip_xmp
        && let Some(root) = d.root()
        && let Some(mut cat) = d.get_dict(root)
        && cat.remove(b"Metadata").is_some()
    {
        d.set(root, Obj::Dict(cat));
    }
    Ok(())
}

pub(crate) fn now_pdf_date() -> String {
    let secs = reader_core::par::SystemTime::now().duration_since(reader_core::par::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let dd = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("D:{y:04}{m:02}{dd:02}{:02}{:02}{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}
