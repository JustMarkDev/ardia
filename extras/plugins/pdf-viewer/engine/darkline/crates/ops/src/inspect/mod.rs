//! Read-only reports on a document's structure.
//!
//! [`Inspector`] opens the bytes with hayro's lazy parser (the one reader-core renders with), so
//! a report reads only the objects it needs: listing the fonts of a 1000-page book reads the
//! pages' resource dictionaries, not their content.

mod annots;
mod color;
mod files;
mod forms;
mod images;
mod labels;
pub mod media;
mod models;
mod resources;
mod sizes;

pub use annots::{Action, Annotation, Dest, Link, OutlineEntry, ViewName};
#[allow(unused_imports)]
pub use models::{error_code, Activation, ModelMeta, ModelReport, SceneStats, Units, ViewSummary};
pub use files::Attachment;
pub use media::{MAX_MEDIA, MediaClip, MediaItem, MediaReport, MoviePlay, PlayParams, SoundInfo};
pub use forms::{Field, Form, Widget};
pub use images::{ExtractMode, ImageInfo, ImagePlacement, PageImageHit, PageImages, PixelData, hit_in};
pub use labels::{NamedDestInfo, PageLabelInfo, PageLabelRangeInfo};
pub use color::{AnnotTypeCount, ColorInventory, ColorSpaceEntry};
pub use resources::{FontInfo, Layer, LayerConfig, LayerOrderNode};
pub use sizes::{SizeBreakdown, SizeCategory};

use crate::util::{Bytes, bad_pdf, decode_text, pdf_date};
use hayro_interpret::hayro_syntax::object::{Array, Dict, MaybeRef, Name, Object, ObjectIdentifier, String as PdfString};
use hayro_interpret::hayro_syntax::page::Page;
use hayro_interpret::hayro_syntax::{DecryptionError, LoadPdfError, Pdf, PdfData};
use hayro_interpret::util::TransformExt;
use kurbo::Affine;
use reader_core::{Error, ErrorKind, Point, Quad, Rect, Result};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, OnceLock};

/// An open document, for structure reports.
pub struct Inspector {
    pdf: Arc<Pdf>,
    bytes: Arc<Bytes>,
    page_ids: HashMap<ObjectIdentifier, usize>,
    dests: OnceLock<HashMap<Vec<u8>, Dest>>,
    password: bool,
    ocg_visibility: Option<Arc<hayro_interpret::OcgVisibility>>,
}

/// How the document is encrypted.
#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
pub struct Security {
    /// Security handler (`Standard`, or a public-key handler).
    pub filter: String,
    /// `RC4-40`, `RC4-128`, `AES-128`, `AES-256`, or `unknown`.
    pub method: String,
    pub version: i32,
    pub revision: i32,
    pub key_bits: u32,
    /// What the permission flags allow (readers enforce these, not the encryption).
    pub permissions: Permissions,
    pub encrypt_metadata: bool,
    /// A password was needed to open the document.
    pub user_password: bool,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
pub struct Permissions {
    pub print: bool,
    pub print_high_quality: bool,
    pub modify: bool,
    pub copy: bool,
    pub annotate: bool,
    pub fill_forms: bool,
    pub accessibility: bool,
    pub assemble: bool,
}

/// Document-wide facts and counts for `info`.
#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
pub struct Summary {
    pub file_size: u64,
    /// Objects in the cross-reference table.
    pub objects: usize,
    /// Saved with fast web view (linearized). A later incremental update can make the hints stale.
    pub linearized: bool,
    /// Incremental updates appended after the first save.
    pub incremental_updates: usize,
    /// Has a structure tree (tagged PDF, for accessibility and reflow).
    pub tagged: bool,
    pub page_labels: bool,
    /// JavaScript anywhere a viewer would run it: the document's names, its open action, additional
    /// actions (/AA) of the catalog, pages and annotations, or an annotation's action. Reported,
    /// never run.
    pub javascript: bool,
    /// Size in bytes of the XMP metadata stream, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub xmp_bytes: Option<usize>,
    /// PDF/A conformance claimed in the XMP metadata, e.g. `2B`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pdfa: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page_layout: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page_mode: Option<String>,
    /// The order pages are read in: `/ViewerPreferences /Direction`, `L2R` or `R2L`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direction: Option<String>,
    /// Which mode full screen exits into: `/ViewerPreferences /NonFullScreenPageMode`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub non_full_screen_page_mode: Option<String>,
    /// What opening the document does (`/OpenAction`), if anything.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open_action: Option<Action>,
    pub fonts: usize,
    /// Distinct image objects referenced from page resources.
    pub images: usize,
    pub annotations: usize,
    /// Annotations by subtype (`Link`, `Widget`, `Highlight`...).
    pub annotation_types: BTreeMap<String, usize>,
    /// Media annotations (`Screen`, `RichMedia`, `Movie`, `Sound`, `3D`), counted in the same
    /// page scan: a video or a sound a reader may have to play.
    pub media: usize,
    /// Annotations with `/Subtype /3D` (one 3D model each; `models` describes them).
    #[serde(skip_serializing_if = "is_zero")]
    pub models_3d: usize,
    pub links: usize,
    pub form_fields: usize,
    /// The form is (also) an XFA form, which this tool doesn't fill or render.
    pub xfa: bool,
    pub signatures: usize,
    pub attachments: usize,
    pub layers: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub security: Option<Security>,
}

/// Per-page facts that need no interpretation.
#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
pub struct PageFacts {
    pub rotation: i32,
    pub annotations: usize,
    /// `[x0, y0, x1, y1]` in PDF user space (y up), as written in the file.
    pub media_box: [f32; 4],
    pub crop_box: [f32; 4],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trim_box: Option<[f32; 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bleed_box: Option<[f32; 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub art_box: Option<[f32; 4]>,
    /// `/Tabs`: the order Tab moves through its widgets (`row`, `column` or `structure`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tabs: Option<String>,
    /// `/Dur`, seconds: how long the page stays up before an automatic advance.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration: Option<f32>,
    /// `/Trans`: the effect played on arrival at the page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transition: Option<TransitionFacts>,
}

/// The `/Trans` dictionary of a page (ISO 32000-2 Table 164), as written.
#[derive(Clone, Debug, PartialEq, Serialize, schemars::JsonSchema)]
pub struct TransitionFacts {
    /// `/S`: `Split`, `Blinds`, `Box`, `Wipe`, `Dissolve`, `Glitter`, `Replace`, `Fly`,
    /// `Push`, `Cover`, `Uncover` or `Fade`.
    pub style: String,
    /// `/D`, seconds (absent for `Replace`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration: Option<f32>,
    /// `/Dm`: `H` or `V`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dimension: Option<String>,
    /// `/M`: `I` or `O`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub motion: Option<String>,
    /// `/Di`: `0`, `90`, `180`, `270`, `315` or `None`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direction: Option<String>,
    /// `/SS`: Fly's start or end scale.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scale: Option<f32>,
    /// `/B`: Fly's opaque patch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opaque: Option<bool>,
}

impl Inspector {
    /// A panic reading the file (a bug in the engine) is an error, not the end of the caller (the
    /// CLI, the MCP server); the panic hook has logged it.
    pub fn open(bytes: Arc<Bytes>, password: Option<&str>) -> Result<Self> {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| Self::read(bytes, password))).unwrap_or_else(|_| Err(bad_pdf("reading the document failed: an engine bug")))
    }

    fn read(bytes: Arc<Bytes>, password: Option<&str>) -> Result<Self> {
        let data: PdfData = bytes.clone().into();
        let pdf = Pdf::new_with_password(data, password.unwrap_or("")).map_err(|e| match e {
            LoadPdfError::Decryption(DecryptionError::PasswordProtected) => Error::new(ErrorKind::Encrypted, "the document is password-protected"),
            LoadPdfError::Decryption(e) => Error::new(ErrorKind::Encrypted, format!("cannot decrypt the document: {e:?}")),
            LoadPdfError::Invalid => bad_pdf("not a PDF the engine can read"),
        })?;
        if pdf.pages().is_empty() {
            return Err(bad_pdf("the document has no pages the engine can read"));
        }
        // The pages where reader-core's open puts them: the first and last looked up, then kept in
        // their places (`Pages::settle`), not the full walk's when a page between can't be read.
        let pages = pdf.pages();
        let _ = (pages.get(0), pages.get(pages.len() - 1));
        pages.settle();
        let page_ids = pdf.pages().iter().enumerate().filter_map(|(i, p)| p.raw().obj_id().map(|id| (id, i))).collect();
        Ok(Self { pdf: Arc::new(pdf), bytes, page_ids, dests: OnceLock::new(), password: password.is_some_and(|p| !p.is_empty()), ocg_visibility: None })
    }

    /// The parsed PDF shared by this inspector (for opening a `reader_core::Document` without
    /// parsing the file a second time).
    pub fn engine_pdf(&self) -> Arc<Pdf> {
        self.pdf.clone()
    }

    /// Reading the file reader-core has open (`reader_core::Document::engine_pdf`): nothing read
    /// or decrypted again, the pages those it draws, edits included. Whether it took a password
    /// isn't known here (`Security::user_password` says no).
    pub fn from_engine(pdf: Arc<Pdf>) -> Self {
        let bytes = Arc::new(Bytes::Shared(pdf.data().clone()));
        let page_ids = pdf.pages().iter().enumerate().filter_map(|(i, p)| p.raw().obj_id().map(|id| (id, i))).collect();
        Self { pdf, bytes, page_ids, dests: OnceLock::new(), password: false, ocg_visibility: None }
    }

    /// Reading an open `reader_core::Document` with its current layer visibility: edits and
    /// toggled layers match what the document currently renders.
    pub fn from_document(doc: &reader_core::Document) -> Option<Self> {
        let mut insp = Self::from_engine(doc.engine_pdf()?);
        insp.ocg_visibility = doc.engine_ocg_visibility();
        Some(insp)
    }

    pub fn page_count(&self) -> usize {
        self.pdf.pages().len()
    }

    /// What [`reader_core::compare`] compares beyond the pages' content: form values by full
    /// name, and with `annotations` the annotations that aren't widgets or popups.
    pub fn compare_data(&self, annotations: bool) -> reader_core::compare::Data {
        use reader_core::compare::{Annotation as Note, Data, FormValue};
        let rect = |r: [f32; 4]| reader_core::Rect::new(r[0], r[1], r[2], r[3]);
        let value = |v: &Option<serde_json::Value>| match v {
            None => String::new(),
            Some(serde_json::Value::String(s)) => s.clone(),
            Some(serde_json::Value::Array(a)) => a.iter().map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string)).collect::<Vec<_>>().join(", "),
            Some(v) => v.to_string(),
        };
        let forms = self
            .form()
            .fields
            .iter()
            .filter(|f| f.kind != "signature")
            .map(|f| FormValue { name: f.name.clone(), value: value(&f.value), widgets: f.widgets.iter().filter_map(|w| Some((w.page? - 1, rect(w.rect)))).collect() })
            .collect();
        let mut notes = Vec::new();
        if annotations {
            for p in 0..self.page_count() {
                for n in self.annotations(p).unwrap_or_default() {
                    if n.subtype != "Widget" && n.subtype != "Popup" {
                        notes.push(Note { page: p, subtype: n.subtype, rect: rect(n.rect), contents: n.contents.unwrap_or_default() });
                    }
                }
            }
        }
        Data { forms, annotations: notes }
    }

    pub(crate) fn page(&self, i: usize) -> Result<&Page<'_>> {
        self.pdf.pages().get(i).ok_or_else(|| Error::page(i, self.page_count()))
    }

    pub(crate) fn catalog(&self) -> Option<Dict<'_>> {
        self.pdf.xref().get::<Dict<'_>>(self.pdf.xref().root_id())
    }

    pub(crate) fn get<'a>(&'a self, m: MaybeRef<Object<'a>>) -> Option<Object<'a>> {
        match m {
            MaybeRef::Ref(r) => self.pdf.xref().get::<Object<'_>>(r.into()),
            MaybeRef::NotRef(o) => Some(o),
        }
    }

    /// Every 128 pages of a walk, hand mapped file pages back (see `EditDoc::relax`).
    pub(crate) fn relax(&self, i: usize) {
        if i % 128 == 127 {
            self.bytes.release_all();
        }
    }

    pub(crate) fn page_index(&self, id: ObjectIdentifier) -> Option<usize> {
        self.page_ids.get(&id).copied()
    }

    /// Facts about a page that need no interpretation.
    pub fn page_facts(&self, i: usize) -> Result<PageFacts> {
        let p = self.page(i)?;
        let b = |r: hayro_interpret::hayro_syntax::object::Rect| [r.x0.min(r.x1) as f32, r.y0.min(r.y1) as f32, r.x0.max(r.x1) as f32, r.y0.max(r.y1) as f32].map(|v| crate::util::r2(v as f64));
        // /Dur and /Trans belong to the page object itself (ISO 32000-2 Table 30): a parent's
        // entries are another page's timing and are not inherited.
        let raw = p.raw();
        let duration = raw.get::<f32>(b"Dur").filter(|d| d.is_finite());
        let transition = raw.get::<Dict<'_>>(b"Trans").map(|t| {
            let style = t.get::<Name<'_>>(b"S").map(|n| n.as_str().to_string());
            let style = match style.as_deref() {
                Some("R") | None => "Replace".to_string(),
                Some(other) => other.to_string(),
            };
            let direction = match t.get::<Object<'_>>(b"Di") {
                Some(Object::Number(n)) => Some(format!("{}", n.as_f64() as i64)),
                Some(Object::Name(n)) => Some(n.as_str().to_string()),
                _ => None,
            };
            TransitionFacts {
                style,
                duration: t.get::<f32>(b"D").filter(|d| d.is_finite()),
                dimension: t.get::<Name<'_>>(b"Dm").map(|n| n.as_str().to_string()),
                motion: t.get::<Name<'_>>(b"M").map(|n| n.as_str().to_string()),
                direction,
                scale: t.get::<f32>(b"SS").filter(|s| s.is_finite()),
                opaque: t.get::<bool>(b"B"),
            }
        });
        Ok(PageFacts {
            rotation: p.raw().get::<i32>(b"Rotate").unwrap_or(0).rem_euclid(360),
            annotations: p.raw().get::<Array<'_>>(b"Annots").map(|a| a.raw_iter().count()).unwrap_or(0),
            media_box: b(p.media_box()),
            crop_box: b(p.crop_box()),
            trim_box: raw.get::<hayro_interpret::hayro_syntax::object::Rect>(b"TrimBox").map(b),
            bleed_box: raw.get::<hayro_interpret::hayro_syntax::object::Rect>(b"BleedBox").map(b),
            art_box: raw.get::<hayro_interpret::hayro_syntax::object::Rect>(b"ArtBox").map(b),
            tabs: name(p.raw(), b"Tabs").map(|t| match t.as_str() {
                "R" => "row".to_string(),
                "C" => "column".to_string(),
                "S" => "structure".to_string(),
                other => other.to_string(),
            }),
            duration,
            transition,
        })
    }

    /// How the document is encrypted, if it is.
    pub fn security(&self) -> Option<Security> {
        let data = self.bytes.as_ref().as_ref();
        let id = find_encrypt_ref(data)?;
        let d = self.pdf.xref().get::<Dict<'_>>(id)?;
        let filter = name(&d, b"Filter").unwrap_or_else(|| "Standard".into());
        let v = d.get::<i32>(b"V").unwrap_or(0);
        let r = d.get::<i32>(b"R").unwrap_or(0);
        let cfm = d.get::<Dict<'_>>(b"CF").and_then(|cf| {
            let stm = name(&d, b"StmF").unwrap_or_else(|| "StdCF".into());
            cf.get::<Dict<'_>>(stm.as_bytes()).and_then(|f| name(&f, b"CFM"))
        });
        let len = d.get::<i32>(b"Length").unwrap_or(40) as u32;
        let (method, key_bits) = match (v, cfm.as_deref()) {
            (1, _) => ("RC4-40", 40),
            (2 | 3, _) => ("RC4-128", len),
            (4, Some("AESV2")) => ("AES-128", 128),
            (4, Some("V2")) => ("RC4-128", 128),
            (5 | 6, _) => ("AES-256", 256),
            _ => ("unknown", len),
        };
        let p = d.get::<i32>(b"P").unwrap_or(-1) as u32;
        let bit = |n: u32| p & (1 << (n - 1)) != 0;
        Some(Security {
            filter,
            method: method.into(),
            version: v,
            revision: r,
            key_bits,
            permissions: Permissions {
                print: bit(3),
                print_high_quality: bit(3) && (r < 3 || bit(12)),
                modify: bit(4),
                copy: bit(5),
                annotate: bit(6),
                fill_forms: bit(9) || bit(6),
                accessibility: bit(10) || bit(5),
                assemble: bit(11) || bit(4),
            },
            encrypt_metadata: d.get::<bool>(b"EncryptMetadata").unwrap_or(true),
            user_password: self.password,
        })
    }

    /// Document-wide facts and counts. Reads the catalog, page dictionaries and resources;
    /// interprets no content.
    pub fn summary(&self) -> Summary {
        let data = self.bytes.as_ref().as_ref();
        let cat = self.catalog();
        let xmp = cat.as_ref().and_then(|c| c.get::<hayro_interpret::hayro_syntax::object::Stream<'_>>(b"Metadata")).and_then(|s| s.decoded().ok().map(|d| d.into_owned()));
        let pdfa = xmp.as_deref().and_then(pdfa_claim);
        // Reported, never run: the document's names (non-empty, not just present), its opening
        // action, its additional actions, the form's and outline's, and (in the page pass below)
        // pages', annotations' and links' actions.
        let mut js = cat.as_ref().is_some_and(|c| self.names_js(c))
            || cat.as_ref().and_then(|c| c.get::<Dict<'_>>(b"OpenAction")).is_some_and(|a| js_action(&a, 0))
            || cat.as_ref().is_some_and(aa_js);
        js |= self.form_aa_js() || self.outline_aa_js();
        let res = self.resource_summary();
        let mut annotation_types = BTreeMap::new();
        let mut annotations = 0;
        let per = par_pages(self.page_count(), |i| {
            let Some(p) = self.pdf.pages().get(i) else { return (Vec::new(), false) };
            let annots: Vec<Dict<'_>> = p.raw().get::<Array<'_>>(b"Annots").map(|a| a.iter::<Dict<'_>>().collect()).unwrap_or_default();
            let js = aa_js(p.raw()) || annots.iter().any(|d| aa_js(d) || d.get::<Dict<'_>>(b"A").is_some_and(|a| js_action(&a, 0)));
            (annots.iter().map(|d| name(d, b"Subtype").unwrap_or_else(|| "Unknown".into())).collect::<Vec<_>>(), js)
        });
        js |= per.iter().any(|(_, j)| *j);
        let mut media = 0;
        for t in per.into_iter().flat_map(|(t, _)| t) {
            annotations += 1;
            if reader_core::media::is_media_subtype(&t) {
                media += 1;
            }
            *annotation_types.entry(t).or_insert(0) += 1;
        }
        let models_3d = annotation_types.get("3D").copied().unwrap_or(0);
        let form = self.form_summary();
        Summary {
            file_size: data.len() as u64,
            objects: self.pdf.len(),
            linearized: is_linearized(data),
            incremental_updates: self.update_sections().saturating_sub(1 + is_linearized(data) as usize),
            tagged: cat.as_ref().is_some_and(|c| c.contains_key(b"StructTreeRoot") || c.get::<Dict<'_>>(b"MarkInfo").and_then(|m| m.get::<bool>(b"Marked")).unwrap_or(false)),
            page_labels: cat.as_ref().is_some_and(|c| c.contains_key(b"PageLabels")),
            javascript: js,
            xmp_bytes: xmp.as_ref().map(|x| x.len()),
            pdfa,
            lang: cat.as_ref().and_then(|c| text(c, b"Lang")),
            page_layout: cat.as_ref().and_then(|c| name(c, b"PageLayout")),
            page_mode: cat.as_ref().and_then(|c| name(c, b"PageMode")),
            direction: cat.as_ref().and_then(|c| c.get::<Dict<'_>>(b"ViewerPreferences")).and_then(|v| name(&v, b"Direction")),
            non_full_screen_page_mode: cat.as_ref().and_then(|c| c.get::<Dict<'_>>(b"ViewerPreferences")).and_then(|v| name(&v, b"NonFullScreenPageMode")),
            open_action: self.open_action(),
            fonts: res.fonts,
            images: res.images,
            links: annotation_types.get("Link").copied().unwrap_or(0),
            annotations,
            annotation_types,
            media,
            models_3d,
            form_fields: form.0,
            xfa: form.1,
            signatures: form.2,
            attachments: self.attachments().len(),
            layers: self.layers().len(),
            security: self.security(),
        }
    }

    /// Whether the catalog's `/Names /JavaScript` tree holds an entry (a `/JavaScript` key with
    /// an empty tree runs nothing).
    fn names_js(&self, cat: &Dict<'_>) -> bool {
        let Some(names) = cat.get::<Dict<'_>>(b"Names") else { return false };
        let Some(tree) = names.get_raw::<Object<'_>>(b"JavaScript") else { return false };
        !crate::pdf::names::walk_hayro(&self.pdf, tree).is_empty()
    }

    /// Whether the form's own `/AA`, or any node in its `/Fields` tree (a split parent as well as
    /// a widget, a field with no widget), runs JavaScript. The old check read only widget
    /// dictionaries and missed the rest.
    fn form_aa_js(&self) -> bool {
        let Some(form) = self.catalog().and_then(|c| c.get::<Dict<'_>>(b"AcroForm")) else { return false };
        if aa_js(&form) {
            return true;
        }
        let Some(fields) = form.get::<Array<'_>>(b"Fields") else { return false };
        let mut stack: Vec<(Dict<'_>, usize)> = fields.iter::<Dict<'_>>().map(|d| (d, 0)).collect();
        let mut seen = HashSet::new();
        let mut budget = 100_000usize;
        while let Some((d, depth)) = stack.pop() {
            if depth > 32 || budget == 0 {
                break;
            }
            budget -= 1;
            if let Some(id) = d.obj_id()
                && !seen.insert(id)
            {
                continue;
            }
            if aa_js(&d) {
                return true;
            }
            if let Some(kids) = d.get::<Array<'_>>(b"Kids") {
                stack.extend(kids.iter::<Dict<'_>>().map(|k| (k, depth + 1)));
            }
        }
        false
    }

    /// Whether an outline item's `/A` or `/AA` runs JavaScript.
    fn outline_aa_js(&self) -> bool {
        let Some(first) = self.catalog().and_then(|c| c.get::<Dict<'_>>(b"Outlines")).and_then(|o| o.get::<Dict<'_>>(b"First")) else { return false };
        let mut stack = vec![(first, 0usize)];
        let mut seen = HashSet::new();
        let mut budget = 100_000usize;
        while let Some((d, depth)) = stack.pop() {
            if depth > 64 || budget == 0 {
                break;
            }
            budget -= 1;
            if let Some(id) = d.obj_id()
                && !seen.insert(id)
            {
                continue;
            }
            if d.get::<Dict<'_>>(b"A").is_some_and(|a| js_action(&a, 0)) || aa_js(&d) {
                return true;
            }
            if let Some(next) = d.get::<Dict<'_>>(b"Next") {
                stack.push((next, depth + 1));
            }
            if let Some(kid) = d.get::<Dict<'_>>(b"First") {
                stack.push((kid, depth + 1));
            }
        }
        false
    }
}

/// Count words and non-whitespace characters across every page of `doc`.
/// Returns `None` if cancelled before finishing.
pub fn document_text_stats(doc: &reader_core::Document, cancel: &reader_core::CancelToken) -> reader_core::Result<Option<(usize, usize)>> {
    let mut words = 0;
    let mut chars = 0;
    for page in 0..doc.page_count() {
        if cancel.is_cancelled() {
            return Ok(None);
        }
        let tp = doc.text_page(page)?;
        words += tp.words.len();
        chars += tp.chars.iter().filter(|c| !c.synthetic && !c.c.is_whitespace()).count();
    }
    Ok(Some((words, chars)))
}

fn is_zero(v: &usize) -> bool {
    *v == 0
}

/// `f` for pages `0..n` on all cores, results in page order.
pub(crate) fn par_pages<R: Send>(n: usize, f: impl Fn(usize) -> R + Sync) -> Vec<R> {
    let threads = std::thread::available_parallelism().map(|t| t.get()).unwrap_or(4).min(n.div_ceil(32)).max(1);
    if threads == 1 {
        return (0..n).map(f).collect();
    }
    let chunk = n.div_ceil(threads);
    reader_core::par::scope(|s| {
        let handles: Vec<_> = (0..threads).map(|t| {
            let f = &f;
            s.spawn(move || (t * chunk..((t + 1) * chunk).min(n)).map(f).collect::<Vec<R>>())
        }).collect();
        handles.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    })
}

/// The page-space transform of a page: PDF user space to the displayed page, y down.
pub(crate) fn page_transform(p: &Page<'_>) -> Affine {
    p.initial_transform(true).to_kurbo()
}

pub(crate) fn apply(t: Affine, x: f64, y: f64) -> Point {
    let q = t * kurbo::Point::new(x, y);
    Point::new(q.x as f32, q.y as f32)
}

/// A user-space rectangle in page space.
pub(crate) fn user_rect(t: Affine, r: [f64; 4]) -> Rect {
    let mut out = Rect::EMPTY;
    for (x, y) in [(r[0], r[1]), (r[2], r[1]), (r[2], r[3]), (r[0], r[3])] {
        out.add_point(apply(t, x, y));
    }
    out
}

pub(crate) fn rect_of(d: &Dict<'_>, key: &[u8]) -> Option<[f64; 4]> {
    let a = d.get::<Array<'_>>(key)?;
    let v: Vec<f64> = a.iter::<f64>().collect();
    if v.len() < 4 {
        return None;
    }
    Some([v[0].min(v[2]), v[1].min(v[3]), v[0].max(v[2]), v[1].max(v[3])])
}

/// QuadPoints (8 numbers per quad, in the order the spec's writers use: top-left, top-right,
/// bottom-left, bottom-right) as page-space quads.
pub(crate) fn quads_of(t: Affine, d: &Dict<'_>) -> Vec<Quad> {
    let Some(a) = d.get::<Array<'_>>(b"QuadPoints") else { return vec![] };
    let v: Vec<f64> = a.iter::<f64>().collect();
    v.as_chunks::<8>().0.iter().map(|c| Quad { points: [apply(t, c[0], c[1]), apply(t, c[2], c[3]), apply(t, c[6], c[7]), apply(t, c[4], c[5])] }).collect()
}

/// Whether action `a`, or one it chains to with /Next, runs JavaScript.
fn js_action(a: &Dict<'_>, depth: usize) -> bool {
    // A `/JS` entry is script whatever the action's `/S` says: a rendition action can carry
    // one (ISO 32000-2 Table 218), and the summary must not report such a file as script-free.
    // A rendition action's /JS replaces its /OP (ISO 32000-1 12.6.4.13): presence is enough,
    // and it's never run here.
    if name(a, b"S").as_deref() == Some("JavaScript") || a.contains_key(b"JS") {
        return true;
    }
    depth < 8
        && (a.get::<Dict<'_>>(b"Next").is_some_and(|n| js_action(&n, depth + 1))
            || a.get::<Array<'_>>(b"Next").is_some_and(|n| n.iter::<Dict<'_>>().any(|n| js_action(&n, depth + 1))))
}

/// Whether `owner`'s additional actions (/AA, on the catalog, a page, a field or an annotation)
/// run JavaScript.
fn aa_js(owner: &Dict<'_>) -> bool {
    const TRIGGERS: &[&[u8]] = &[b"E", b"X", b"D", b"U", b"Fo", b"Bl", b"PO", b"PC", b"PV", b"PI", b"O", b"C", b"K", b"F", b"V", b"WC", b"WS", b"DS", b"WP", b"DP"];
    owner.get::<Dict<'_>>(b"AA").is_some_and(|aa| TRIGGERS.iter().any(|k| aa.get::<Dict<'_>>(*k).is_some_and(|a| js_action(&a, 0))))
}

pub(crate) fn name(d: &Dict<'_>, key: &[u8]) -> Option<String> {
    d.get::<Name<'_>>(key).map(|n| String::from_utf8_lossy(&n).into_owned())
}

pub(crate) fn text(d: &Dict<'_>, key: &[u8]) -> Option<String> {
    d.get::<PdfString<'_>>(key).map(|s| decode_text(&s)).filter(|s| !s.is_empty())
}

pub(crate) fn date(d: &Dict<'_>, key: &[u8]) -> Option<String> {
    d.get::<PdfString<'_>>(key).map(|s| pdf_date(&String::from_utf8_lossy(&s)))
}

pub(crate) fn id_str(id: ObjectIdentifier) -> String {
    format!("{} {}", id.obj_number, id.gen_number)
}

/// A PDF object as JSON, for raw dumps: names as `/Name`, references as `{"ref": "12 0"}`
/// (not followed), streams as their dictionary plus `length`.
pub(crate) fn to_json(o: &Object<'_>, depth: usize) -> serde_json::Value {
    use serde_json::Value;
    if depth > 8 {
        return Value::String("…".into());
    }
    match o {
        Object::Null(_) => Value::Null,
        Object::Boolean(b) => Value::Bool(*b),
        Object::Number(n) => {
            let f = n.as_f64();
            if f.fract() == 0.0 && f.abs() < 1e15 { Value::from(f as i64) } else { serde_json::Number::from_f64((f * 1e4).round() / 1e4).map(Value::Number).unwrap_or(Value::Null) }
        }
        Object::String(s) => {
            let b: &[u8] = s;
            let printable = b.starts_with(&[0xFE, 0xFF]) || b.iter().all(|&c| c >= 0x20 || matches!(c, b'\n' | b'\r' | b'\t'));
            if printable { Value::String(decode_text(b)) } else { serde_json::json!({ "hex": b.iter().map(|c| format!("{c:02x}")).collect::<String>() }) }
        }
        Object::Name(n) => Value::String(format!("/{}", String::from_utf8_lossy(n))),
        Object::Array(a) => Value::Array(a.raw_iter().map(|m| maybe_json(&m, depth + 1)).collect()),
        Object::Dict(d) => dict_json(d, depth),
        Object::Stream(s) => {
            let mut v = dict_json(s.dict(), depth);
            if let Value::Object(m) = &mut v {
                m.insert("stream_length".into(), Value::from(s.raw_data().len()));
            }
            v
        }
    }
}

pub(crate) fn dict_json(d: &Dict<'_>, depth: usize) -> serde_json::Value {
    let mut m = serde_json::Map::new();
    for (k, v) in d.entries() {
        m.insert(String::from_utf8_lossy(&k).into_owned(), maybe_json(&v, depth + 1));
    }
    serde_json::Value::Object(m)
}

fn maybe_json(m: &MaybeRef<Object<'_>>, depth: usize) -> serde_json::Value {
    match m {
        MaybeRef::Ref(r) => serde_json::json!({ "ref": format!("{} {}", r.obj_number, r.gen_number) }),
        MaybeRef::NotRef(o) => to_json(o, depth),
    }
}

/// The trailer's `/Encrypt N G R` (the parser keeps the trailer private; trailers and
/// cross-reference stream dictionaries sit at the end of the file).
/// Linearized files carry a full trailer near the start instead.
pub(crate) fn find_encrypt_ref(data: &[u8]) -> Option<ObjectIdentifier> {
    let find = |region: &[u8]| -> Option<ObjectIdentifier> {
        let pos = region.windows(8).rposition(|w| w == b"/Encrypt")?;
        let after = &region[pos + 8..];
        let end = after.iter().take(48).position(|&c| c == b'R')?;
        let rest = String::from_utf8_lossy(&after[..end]);
        let mut it = rest.split_whitespace();
        let n: u32 = it.next()?.parse().ok()?;
        let g: i32 = it.next()?.parse().ok()?;
        Some(ObjectIdentifier::new(n, g))
    };
    find(&data[data.len().saturating_sub(256 * 1024)..]).or_else(|| find(&data[..data.len().min(64 * 1024)]))
}

fn is_linearized(data: &[u8]) -> bool {
    let head = &data[..data.len().min(1024)];
    head.windows(11).any(|w| w == b"/Linearized")
}

impl Inspector {
    /// Cross-reference sections in the update chain (1 for a file never updated).
    fn update_sections(&self) -> usize {
        let decode = |n: u32, g: u16| self.pdf.xref().get::<hayro_interpret::hayro_syntax::object::Stream<'_>>(ObjectIdentifier::new(n, g as i32)).and_then(|s| s.decoded().ok().map(|d| d.into_owned()));
        crate::pdf::parse::chain(self.bytes.as_ref().as_ref(), &decode).len().max(1)
    }
}

fn pdfa_claim(xmp: &[u8]) -> Option<String> {
    let s = String::from_utf8_lossy(xmp);
    let grab = |key: &str| -> Option<String> {
        let i = s.find(key)?;
        let rest = &s[i + key.len()..];
        let rest = rest.trim_start_matches(['=', '"', '\'', '>', ' ']);
        let v: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
        (!v.is_empty()).then_some(v)
    };
    let part = grab("pdfaid:part")?;
    Some(format!("{part}{}", grab("pdfaid:conformance").unwrap_or_default()))
}