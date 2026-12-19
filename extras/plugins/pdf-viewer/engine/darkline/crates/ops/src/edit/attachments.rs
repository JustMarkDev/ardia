//! Embedded files (ISO 32000-1 7.11): a file in the document's `/Names /EmbeddedFiles` list, or
//! attached to a page as a `/FileAttachment` annotation with a paperclip appearance.

use super::{PageGeom, catalog_of, names_child, put_names_child, rect_obj};
use crate::pdf::{Data, Dict, EditDoc, Obj, Ref, StreamObj};
use crate::util::{decode_text, encode_text, invalid};
use reader_core::Result;
use std::sync::Arc;

/// A file to embed. `name` is the key of the document's list and the file's name.
#[derive(Clone, Debug)]
pub struct AttachmentSpec {
    pub name: String,
    pub bytes: Arc<Vec<u8>>,
    /// `/Subtype` of the embedded stream (`text/plain`), so a reader opens it with the right app.
    pub mime: Option<String>,
    pub description: Option<String>,
    /// `/AFRelationship`: `Source`, `Data`, `Alternative`, `Supplement` or `Unspecified`.
    pub relationship: Option<String>,
    /// On a page (0-based): a paperclip annotation instead of an entry in the document's list.
    pub page: Option<usize>,
    /// Its page-space rectangle (top-left origin, y down) when it is on a page.
    pub rect: Option<[f64; 4]>,
}

impl Default for AttachmentSpec {
    fn default() -> Self {
        Self { name: String::new(), bytes: Arc::new(Vec::new()), mime: None, description: None, relationship: None, page: None, rect: None }
    }
}

impl serde::Serialize for AttachmentSpec {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut st = s.serialize_struct("AttachmentSpec", 7)?;
        st.serialize_field("name", &self.name)?;
        st.serialize_field("bytes", &crate::util::b64::encode(&self.bytes))?;
        st.serialize_field("mime", &self.mime)?;
        st.serialize_field("description", &self.description)?;
        st.serialize_field("relationship", &self.relationship)?;
        st.serialize_field("page", &self.page)?;
        st.serialize_field("rect", &self.rect)?;
        st.end()
    }
}

impl<'de> serde::Deserialize<'de> for AttachmentSpec {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        #[derive(serde::Deserialize)]
        struct Repr {
            #[serde(default)]
            name: String,
            #[serde(default, with = "crate::util::b64")]
            bytes: Vec<u8>,
            #[serde(default)]
            mime: Option<String>,
            #[serde(default)]
            description: Option<String>,
            #[serde(default)]
            relationship: Option<String>,
            #[serde(default)]
            page: Option<usize>,
            #[serde(default)]
            rect: Option<[f64; 4]>,
        }
        let r = Repr::deserialize(d)?;
        Ok(AttachmentSpec {
            name: r.name,
            bytes: Arc::new(r.bytes),
            mime: r.mime,
            description: r.description,
            relationship: r.relationship,
            page: r.page,
            rect: r.rect,
        })
    }
}

/// The file's name as `/F` takes it: ASCII, no folder part (a name with a slash is one string but
/// `/UF` carries the name itself).
fn ascii_name(name: &str) -> Vec<u8> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let s: String = base.chars().map(|c| if c.is_ascii() && !c.is_control() { c } else { '_' }).collect();
    let s = s.trim().trim_matches('.');
    if s.is_empty() { b"attachment".to_vec() } else { s.as_bytes().to_vec() }
}

fn relationship(value: &str) -> Result<Vec<u8>> {
    let ok = matches!(value, "Source" | "Data" | "Alternative" | "Supplement" | "Unspecified");
    if !ok {
        return Err(invalid(format!("`{value}` isn't a relationship: Source, Data, Alternative, Supplement or Unspecified")));
    }
    Ok(value.as_bytes().to_vec())
}

/// A paperclip, drawn in an 18 by 18 box: two nested rounded loops, so it reads at any size.
const PAPERCLIP: &[u8] = b"q 0.35 G 1.2 w 5 15 m 5 4 5 2.5 6.5 2.5 c 8 2.5 8 4 8 15 c 8 16.5 8 17 9.5 17 c 11 17 11 16 11 14 l 11 5 l S Q\n";

fn icon(d: &mut EditDoc) -> Ref {
    let mut dict = Dict::new();
    dict.set("Type", Obj::name(b"XObject"));
    dict.set("Subtype", Obj::name(b"Form"));
    dict.set("BBox", Obj::Array(vec![Obj::Int(0), Obj::Int(0), Obj::Int(18), Obj::Int(18)]));
    dict.set("Resources", Obj::Dict(Dict::new()));
    dict.set("Filter", Obj::name(b"FlateDecode"));
    d.add(Obj::Stream(Box::new(StreamObj { dict, data: Data::Bytes(crate::pdf::write::deflate(PAPERCLIP, 6).into()) })))
}

fn file_spec(d: &mut EditDoc, spec: &AttachmentSpec) -> Result<Ref> {
    let mut params = Dict::new();
    params.set("Size", Obj::Int(spec.bytes.len() as i64));
    let mut sd = Dict::new();
    sd.set("Type", Obj::name(b"EmbeddedFile"));
    if let Some(mime) = spec.mime.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
        sd.set("Subtype", Obj::name(mime.as_bytes()));
    }
    sd.set("Params", Obj::Dict(params));
    sd.set("Filter", Obj::name(b"FlateDecode"));
    let stream = d.add(Obj::Stream(Box::new(StreamObj { dict: sd, data: Data::Bytes(crate::pdf::write::deflate(&spec.bytes, 6).into()) })));
    let mut fs = Dict::new();
    fs.set("Type", Obj::name(b"Filespec"));
    fs.set("F", Obj::Str(ascii_name(&spec.name)));
    fs.set("UF", Obj::Str(encode_text(&spec.name)));
    let mut ef = Dict::new();
    ef.set("F", Obj::Ref(stream));
    ef.set("UF", Obj::Ref(stream));
    fs.set("EF", Obj::Dict(ef));
    if let Some(desc) = spec.description.as_deref().filter(|d| !d.is_empty()) {
        fs.set("Desc", Obj::Str(encode_text(desc)));
    }
    if let Some(rel) = &spec.relationship {
        fs.set("AFRelationship", Obj::name(&relationship(rel)?));
    }
    Ok(d.add(Obj::Dict(fs)))
}

/// Embed `spec`, in the document's list or as a page's icon. Returns the file specification.
pub fn add_attachment(d: &mut EditDoc, spec: &AttachmentSpec) -> Result<Ref> {
    let name = spec.name.trim();
    if name.is_empty() {
        return Err(invalid("an attachment needs a name"));
    }
    let mut spec = spec.clone();
    spec.name = name.to_string();
    let fs = file_spec(d, &spec)?;
    match spec.page {
        None => {
            let (root, mut cat) = catalog_of(d)?;
            let mut entries = names_child(d, &cat, b"EmbeddedFiles");
            entries.retain(|(k, _)| decode_text(k) != spec.name);
            entries.push((encode_text(&spec.name), Obj::Ref(fs)));
            put_names_child(d, &mut cat, b"EmbeddedFiles", entries);
            d.set(root, Obj::Dict(cat));
        }
        Some(p) => {
            let page = d.page(p)?;
            let box_page = spec.rect.unwrap_or([0.0, 0.0, 18.0, 18.0]);
            let (x0, y0, x1, y1) = (box_page[0].min(box_page[2]), box_page[1].min(box_page[3]), box_page[0].max(box_page[2]), box_page[1].max(box_page[3]));
            if x1 - x0 < 1.0 || y1 - y0 < 1.0 {
                return Err(invalid("an attachment's box needs a positive width and height"));
            }
            let geom = PageGeom::of(d, page);
            let user = geom.user_rect([x0, y0, x1, y1]);
            let mut a = Dict::new();
            a.set("Type", Obj::name(b"Annot"));
            a.set("Subtype", Obj::name(b"FileAttachment"));
            a.set("Rect", rect_obj(user));
            a.set("FS", Obj::Ref(fs));
            a.set("Name", Obj::name(b"Paperclip"));
            a.set("F", Obj::Int(4));
            a.set("P", Obj::Ref(page));
            a.set("Contents", Obj::Str(encode_text(spec.description.as_deref().unwrap_or(&spec.name))));
            let mut ap = Dict::new();
            ap.set("N", Obj::Ref(icon(d)));
            a.set("AP", Obj::Dict(ap));
            let annot = d.add(Obj::Dict(a));
            // Appended through the page's list, so an /Annots array written as its own object
            // stays one (another page may share it).
            super::annots::append(d, page, annot)?;
        }
    }
    Ok(fs)
}

fn spec_name(fs: &Dict) -> Option<String> {
    for key in [b"UF".as_slice(), b"F"] {
        if let Some(Obj::Str(s)) = fs.get(key) {
            let text = decode_text(s);
            if !text.is_empty() {
                return Some(text);
            }
        }
    }
    None
}

/// Remove an attachment by the key it was listed under or its file name; file attachment
/// annotations naming it go too. Returns whether anything was removed.
pub fn remove_attachment(d: &mut EditDoc, key_or_name: &str) -> Result<bool> {
    let mut removed = false;
    let (root, mut cat) = catalog_of(d)?;
    let entries = names_child(d, &cat, b"EmbeddedFiles");
    if !entries.is_empty() {
        let mut keep = Vec::with_capacity(entries.len());
        for (key, value) in entries {
            let matches = decode_text(&key) == key_or_name
                || d.resolve(&value).as_dict().and_then(spec_name).is_some_and(|n| n == key_or_name);
            if matches {
                removed = true;
            } else {
                keep.push((key, value));
            }
        }
        if removed {
            put_names_child(d, &mut cat, b"EmbeddedFiles", keep);
        }
    }
    for p in 0..d.page_count() {
        d.relax(p);
        let page = d.page(p)?;
        let Some(pd) = d.get_dict(page) else { continue };
        let Some(annots) = d.dget(&pd, b"Annots").and_then(|o| o.as_array().cloned()) else { continue };
        let mut keep = Vec::with_capacity(annots.len());
        let mut changed = false;
        for a in annots {
            let hit = d.resolve(&a)
                .as_dict()
                .filter(|ad| ad.name(b"Subtype") == Some(b"FileAttachment"))
                .and_then(|ad| d.dget(ad, b"FS"))
                .and_then(|fs| fs.as_dict().and_then(spec_name))
                .is_some_and(|n| n == key_or_name);
            if hit {
                changed = true;
                removed = true;
            } else {
                keep.push(a);
            }
        }
        if changed {
            let mut pd = pd;
            if keep.is_empty() {
                pd.remove(b"Annots");
            } else {
                pd.set("Annots", Obj::Array(keep));
            }
            d.set(page, Obj::Dict(pd));
        }
    }
    if removed {
        d.set(root, Obj::Dict(cat));
    }
    Ok(removed)
}
