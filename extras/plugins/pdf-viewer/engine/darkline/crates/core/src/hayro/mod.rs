//! The hayro backend: a pure-Rust PDF parser, interpreter and CPU rasteriser.
//!
//! hayro because it's pure Rust (the core builds for iOS and Android as it is) and close to PDFium:
//! SSIM 0.954-0.997 against PDFium at 2x on our corpus pages.

mod layers;
pub(crate) mod media;
pub(crate) mod pdf3d;
mod outline;
pub(crate) mod raster;
pub(crate) mod render;
pub(crate) mod strings;
mod structure;
#[cfg(feature = "system-fonts")]
pub(crate) mod system_fonts;
mod text;

use crate::action::JsProbe;
use crate::backend::{Backend, DocInfo, PageContent, Rasterizer};
use crate::error::{Error, ErrorKind, Result};
use crate::geom::Size;
use crate::outline::OutlineItem;
use crate::render::{Bitmap, CancelToken, RenderRequest};
use hayro_interpret::{InterpreterSettings, OcgVisibility};
use hayro_interpret::hayro_syntax::{DecryptionError, LoadPdfError, Pdf, PdfData};
use std::sync::{Arc, OnceLock};
use std::sync::atomic::{AtomicU64, Ordering};

/// The bytes of an open file: memory-mapped when the platform allows, else read.
pub(crate) enum Bytes {
    Mapped(memmap2::Mmap),
    Owned(Vec<u8>),
}

impl AsRef<[u8]> for Bytes {
    fn as_ref(&self) -> &[u8] {
        match self {
            Bytes::Mapped(m) => m,
            Bytes::Owned(v) => v,
        }
    }
}

pub struct HayroBackend {
    pub(crate) id: u64,
    pub(crate) pdf: Arc<Pdf>,
    pub(crate) settings: InterpreterSettings,
    /// `/Count` pages (pages are read on demand: `Pdf` resolves its page tree lazily).
    count: usize,
    /// Every page's size, once something asked for all of them (or an index supplied them).
    sizes: OnceLock<Vec<Size>>,
    /// Threads' render caches of this document hold a `Weak` of it: dropped with the backend.
    pub(crate) alive: Arc<()>,
    /// Shows an edit (`with_overlay`): the file's bytes no longer say what it holds.
    edited: bool,
    /// Each page's object, for destinations (outline, links): read once, on first need.
    page_refs: OnceLock<Arc<std::collections::HashMap<hayro_interpret::hayro_syntax::object::ObjRef, usize>>>,
    /// What the catalog says about scripts, read when it opens: the fast path that keeps a
    /// scriptless document from ever reaching a script engine (`Backend::js_probe`).
    js_probe: JsProbe,
    /// Posterless 3D annotations by page: one `/Annots` read, none at all for a page without 3D
    /// after its first render.
    posterless: std::sync::Mutex<std::collections::HashMap<usize, Arc<[crate::pdf3d::Model3DInfo]>>>,
    /// The document's optional content (layers): none when it declares no `/OCProperties`.
    layers: Option<Arc<crate::layers::LayerRuntime>>,
}

fn page_dims(p: &hayro_interpret::hayro_syntax::page::Page<'_>) -> Size {
    let (w, h) = p.render_dimensions();
    Size::new(w, h)
}

/// The interpreter's settings: hayro's, with the system's fonts for non-embedded CJK fonts
/// when built with them.
fn settings() -> InterpreterSettings {
    #[allow(unused_mut)]
    let mut s = InterpreterSettings::default();
    #[cfg(feature = "system-fonts")]
    {
        s.font_resolver = system_fonts::resolver(s.font_resolver.clone());
    }
    s
}

impl HayroBackend {
    pub(crate) fn open(bytes: Bytes, password: Option<&str>) -> Result<Self> {
        let data: PdfData = Arc::new(bytes).into();
        let cut = cut_with_objects(data.as_ref());
        let pdf = Pdf::new_with_password(data, password.unwrap_or("")).map_err(|e| match e {
            LoadPdfError::Decryption(DecryptionError::PasswordProtected) => {
                Error::new(ErrorKind::Encrypted, "the document is password-protected")
            }
            LoadPdfError::Decryption(e) => Error::new(ErrorKind::Encrypted, format!("cannot decrypt the document: {e:?}")),
            LoadPdfError::Invalid if cut => Error::new(ErrorKind::Truncated, CUT),
            LoadPdfError::Invalid => Error::new(ErrorKind::InvalidPdf, "not a PDF the engine can read"),
        })?;
        Self::from_pdf(Arc::new(pdf), false)
    }

    /// A file already parsed (an editor's), shared rather than read again.
    pub(crate) fn from_engine(pdf: Arc<Pdf>) -> Result<Self> {
        Self::from_pdf(pdf, false)
    }

    fn from_pdf(pdf: Arc<Pdf>, edited: bool) -> Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let pages = pdf.pages();
        if pages.is_empty() || pages.get(0).is_none() {
            if cut_with_objects(pdf.data().as_ref()) {
                return Err(Error::new(ErrorKind::Truncated, CUT));
            }
            return Err(Error::new(ErrorKind::InvalidPdf, "the document has no pages the engine can read"));
        }
        // A tree whose counts lie (a node listing itself as a kid) is walked in full by the first
        // lookup that finds out. Looking up the last page too makes the count the one the pages
        // resolve to. Then the pages keep their places: a lie found later, by whichever thread
        // reads its page first, would renumber the pages the others read after.
        let _ = pages.get(pages.len() - 1);
        pages.settle();
        let count = pages.len();
        let js_probe = probe(&pdf);
        let catalog = layers::parse_layers(&pdf);
        let mut settings = settings();
        if catalog.is_none() {
            // A document without layers is drawn as one with every group on, so the interpreter
            // never looks its catalog up (and finds nothing) page after page.
            settings.ocg_visibility = Some(OcgVisibility::all_visible());
        }
        let layers = catalog.map(|catalog| Arc::new(crate::layers::LayerRuntime::new(catalog)));
        LIVE.fetch_add(1, Ordering::Relaxed);
        Ok(Self { id: NEXT.fetch_add(1, Ordering::Relaxed), pdf, settings, count, sizes: OnceLock::new(), alive: Arc::new(()), edited, page_refs: OnceLock::new(), js_probe, posterless: Default::default(), layers })
    }

    fn check(&self, page: usize) -> Result<()> {
        if page < self.count { Ok(()) } else { Err(Error::page(page, self.count)) }
    }

    /// Every page's size: one walk of the page tree the first time (30-40 ms for 10k pages).
    fn all_sizes(&self) -> &Vec<Size> {
        self.sizes.get_or_init(|| {
            let mut sizes: Vec<Size> = self.pdf.pages().iter().map(page_dims).collect();
            // A tree that contradicted its `/Count` has fewer pages than promised: those show
            // as blank A4 and fail to render.
            sizes.resize(self.count, Size::new(595.0, 842.0));
            sizes.truncate(self.count);
            sizes
        })
    }
}

/// Whether the trailer names an encryption dictionary (the engine keeps the trailer private, so
/// look at the file's tail, where trailers and xref streams live).
/// Whether `data` is a PDF cut short: its header near the start, no `%%EOF` near the end.
fn cut_short(data: &[u8]) -> bool {
    let (head, tail) = (&data[..data.len().min(1024)], &data[data.len().saturating_sub(1024)..]);
    head.windows(5).any(|w| w == b"%PDF-") && !tail.windows(5).any(|w| w == b"%%EOF")
}

/// Whether `data` is a PDF cut short that held objects (one at least, ended): a header and a line
/// of text, say, isn't.
fn cut_with_objects(data: &[u8]) -> bool {
    cut_short(data) && data.windows(6).any(|w| w == b"endobj")
}

/// Opening a PDF cut short before any of its pages (the Attention paper's first 300 KB holds
/// only page contents: pdfTeX writes the pages, their tree and the catalog last).
const CUT: &str = "the file is cut short: none of its pages are in the part that's there";

fn has_encrypt_key(data: &[u8]) -> bool {
    let tail = &data[data.len().saturating_sub(64 * 1024)..];
    tail.windows(8).any(|w| w == b"/Encrypt")
}

impl HayroBackend {
    fn page_refs(&self) -> Arc<std::collections::HashMap<hayro_interpret::hayro_syntax::object::ObjRef, usize>> {
        self.page_refs.get_or_init(|| Arc::new(outline::page_refs(&self.pdf))).clone()
    }

    /// The page's posterless `/Subtype /3D` annotations: one `/Annots` read, then kept. A page
    /// without 3D costs that read once, on its first render.
    pub(crate) fn posterless(&self, page: usize) -> Arc<[crate::pdf3d::Model3DInfo]> {
        if let Some(list) = self.posterless.lock().unwrap_or_else(|e| e.into_inner()).get(&page) {
            return list.clone();
        }
        let list: Arc<[crate::pdf3d::Model3DInfo]> = if self.check(page).is_ok() { pdf3d::posterless(&self.pdf, page).into() } else { Arc::new([]) };
        let mut map = self.posterless.lock().unwrap_or_else(|e| e.into_inner());
        // Only pages that reached here are in the map: it is the pages drawn so far, and a page
        // with 3D annotates itself. Bound it for a document scrolled through end to end.
        if map.len() >= 256 && !map.contains_key(&page) {
            map.retain(|_, v| v.iter().any(|m| !m.has_poster));
        }
        map.insert(page, list.clone());
        list
    }

    /// The layer state to draw with: the document's own when it has layers, else every group on.
    pub(crate) fn current_visibility(&self) -> Arc<OcgVisibility> {
        match &self.layers {
            Some(layers) => layers.visibility(),
            None => OcgVisibility::all_visible(),
        }
    }
}

/// A name in the catalog, down `path` (`/ViewerPreferences /Direction`).
fn catalog_name(pdf: &Pdf, path: &[&[u8]]) -> Option<String> {
    use hayro_interpret::hayro_syntax::object::{Dict, Name};
    let xref = pdf.xref();
    let mut dict = xref.get::<Dict<'_>>(xref.root_id())?;
    let (last, within) = path.split_last()?;
    for key in within {
        dict = dict.get::<Dict<'_>>(*key)?;
    }
    dict.get::<Name<'_>>(*last).map(|n| n.as_str().to_string())
}

fn has_form(pdf: &Pdf) -> bool {
    use hayro_interpret::hayro_syntax::object::{Array, Dict, Object};
    let xref = pdf.xref();
    let fields = xref.get::<Dict<'_>>(xref.root_id()).and_then(|c| c.get::<Dict<'_>>(b"AcroForm")).and_then(|f| f.get::<Array<'_>>(b"Fields"));
    fields.is_some_and(|a| a.iter::<Object<'_>>().next().is_some())
}

/// What the catalog says about scripts, from the catalog and the one `/AcroForm` dictionary it
/// names: a handful of dictionary lookups (~2-6 us), no page, no string, no stream decoded.
/// `with_overlay` opens a new backend and probes the edited catalog again.
fn probe(pdf: &Pdf) -> JsProbe {
    use hayro_interpret::hayro_syntax::object::Dict;
    let xref = pdf.xref();
    let Some(cat) = xref.get::<Dict<'_>>(xref.root_id()) else { return JsProbe::EMPTY };
    let mut probe = JsProbe::EMPTY;
    if cat.get::<Dict<'_>>(b"Names").is_some_and(|n| n.contains_key(b"JavaScript")) {
        probe.insert(JsProbe::HAS_NAMES_JS);
    }
    if cat.contains_key(b"OpenAction") {
        probe.insert(JsProbe::HAS_OPEN_ACTION);
        if let Some(open) = cat.get::<Dict<'_>>(b"OpenAction")
            && chain_js(&open, 0)
        {
            probe.insert(JsProbe::HAS_OPEN_ACTION_JS);
        }
    }
    if cat.contains_key(b"AA") {
        probe.insert(JsProbe::HAS_DOC_AA);
    }
    if let Some(form) = cat.get::<Dict<'_>>(b"AcroForm") {
        probe.insert(JsProbe::HAS_ACROFORM);
        if form.contains_key(b"CO") {
            probe.insert(JsProbe::HAS_CO);
        }
        if form.contains_key(b"XFA") {
            probe.insert(JsProbe::HAS_XFA);
        }
    }
    probe
}

/// Whether an action, or one its `/Next` chains to (a dictionary or an array), is JavaScript:
/// 16 links deep, so a chain that loops ends.
fn chain_js(action: &hayro_interpret::hayro_syntax::object::Dict<'_>, depth: usize) -> bool {
    use hayro_interpret::hayro_syntax::object::{Array, Dict, Name};
    if depth > 16 {
        return false;
    }
    if action.get::<Name<'_>>(b"S").is_some_and(|s| s.as_str() == "JavaScript") {
        return true;
    }
    if action.get::<Dict<'_>>(b"Next").is_some_and(|n| chain_js(&n, depth + 1)) {
        return true;
    }
    action.get::<Array<'_>>(b"Next").is_some_and(|a| a.iter::<Dict<'_>>().any(|n| chain_js(&n, depth + 1)))
}

/// Open documents (backends alive), for checking that closed ones go.
pub(crate) static LIVE: AtomicU64 = AtomicU64::new(0);

impl Drop for HayroBackend {
    fn drop(&mut self) {
        LIVE.fetch_sub(1, Ordering::Relaxed);
        raster::forget_lists(self.id);
        pdf3d::forget_scenes(self.id);
        pdf3d::forget_posters(self.id);
    }
}

impl Backend for HayroBackend {
    fn name(&self) -> &'static str {
        "hayro"
    }

    fn page_count(&self) -> usize {
        self.count
    }

    fn page_size(&self, page: usize) -> Result<Size> {
        self.check(page)?;
        if let Some(s) = self.sizes.get() {
            return Ok(s[page]);
        }
        self.pdf.pages().get(page).map(page_dims).ok_or_else(|| Error::page(page, self.pdf.pages().len()))
    }

    fn page_sizes(&self) -> Vec<Size> {
        self.all_sizes().clone()
    }

    fn page_sizes_known(&self) -> bool {
        self.sizes.get().is_some() || self.pdf.pages().is_resolved()
    }

    fn seed_page_sizes(&self, sizes: Vec<Size>) -> bool {
        sizes.len() == self.count && self.sizes.set(sizes).is_ok()
    }

    fn is_encrypted(&self) -> bool {
        // The engine's own answer holds for a file read repaired too; the trailer's `/Encrypt`
        // is asked as well, so a file only one of them calls encrypted counts as encrypted.
        self.pdf.is_encrypted() || has_encrypt_key(self.pdf.data().as_ref())
    }

    fn repairs(&self) -> Vec<crate::backend::Repair> {
        use crate::backend::Repair;
        let mut out = Repair::from_engine(&self.pdf.repairs());
        // Read by scanning a file that's cut short: said as such too (the engine says only how).
        if out.iter().any(|r| matches!(r, Repair::XrefRebuilt { .. })) && !out.contains(&Repair::Truncated) && cut_short(self.pdf.data().as_ref()) {
            out.insert(1, Repair::Truncated);
        }
        out
    }

    fn info(&self) -> DocInfo {
        let m = self.pdf.metadata();
        let s = |v: &Option<Box<[u8]>>| v.as_deref().map(strings::decode_text_string).filter(|s| !s.is_empty());
        let date = |d: &Option<hayro_interpret::hayro_syntax::object::DateTime>| d.as_ref().map(strings::format_date);
        DocInfo {
            title: s(&m.title),
            author: s(&m.author),
            subject: s(&m.subject),
            keywords: s(&m.keywords),
            creator: s(&m.creator),
            producer: s(&m.producer),
            creation_date: date(&m.creation_date),
            modification_date: date(&m.modification_date),
            pdf_version: strings::version(self.pdf.version()),
            encrypted: has_encrypt_key(self.pdf.data().as_ref()),
            page_layout: catalog_name(&self.pdf, &[b"PageLayout"]),
            direction: catalog_name(&self.pdf, &[b"ViewerPreferences", b"Direction"]),
            page_mode: catalog_name(&self.pdf, &[b"PageMode"]).map(|s| crate::transition::PageMode::from_pdf_name(&s)),
            non_full_screen_page_mode: catalog_name(&self.pdf, &[b"ViewerPreferences", b"NonFullScreenPageMode"]).map(|s| crate::transition::NonFullScreenPageMode::from_pdf_name(&s)),
            has_form: has_form(&self.pdf),
        }
    }

    fn js_probe(&self) -> JsProbe {
        self.js_probe
    }

    fn has_layers(&self) -> bool {
        self.layers.as_ref().is_some_and(|l| l.has_ui_layers())
    }

    fn has_ocgs(&self) -> bool {
        self.layers.is_some()
    }

    fn layer_generation(&self) -> u64 {
        self.layers.as_ref().map_or(0, |l| l.generation())
    }

    fn layers(&self) -> Option<Arc<crate::layers::LayerCatalog>> {
        self.layers.as_ref().map(|l| l.catalog())
    }

    fn layer_snapshot(&self) -> Option<crate::layers::LayerSnapshot> {
        self.layers.as_ref().map(|l| l.snapshot())
    }

    fn set_layer_visible(&self, id: crate::layers::LayerId, visible: bool) -> crate::layers::LayerToggleResult {
        match &self.layers {
            Some(layers) => layers.set_visible(id, visible),
            None => crate::layers::LayerToggleResult::NotFound,
        }
    }

    fn reset_layers(&self) -> bool {
        self.layers.as_ref().is_some_and(|l| l.reset())
    }

    fn apply_set_ocg_state(&self, action: &crate::layers::SetOcgStateAction) -> bool {
        self.layers.as_ref().is_some_and(|l| l.apply_set_ocg_state(action))
    }

    fn outline(&self) -> Vec<OutlineItem> {
        outline::read(&self.pdf, self.page_refs())
    }

    fn links(&self, page: usize) -> Vec<crate::outline::PageLink> {
        outline::links(&self.pdf, page, self.page_refs.get().cloned(), &self.current_visibility())
    }

    fn widget_actions(&self, page: usize, annot_obj: u32) -> Vec<crate::outline::LinkTarget> {
        outline::widget_actions(&self.pdf, page, annot_obj, self.page_refs.get().cloned(), &self.current_visibility())
    }

    fn page_presentation(&self, page: usize) -> crate::transition::PagePresentation {
        use crate::transition::{PageTransition, TransitionDimension, TransitionDirection, TransitionMotion, TransitionStyle};
        use hayro_interpret::hayro_syntax::object::{Dict, Name, Object};
        let Some(p) = self.pdf.pages().get(page) else { return Default::default() };
        // The page's own dictionary: /Trans and /Dur are not inheritable, so a parent's is a
        // different page's timing and must be ignored.
        let raw = p.raw();
        let transition = raw.get::<Dict<'_>>(b"Trans").map(|t| {
            let style = t.get::<Name<'_>>(b"S").map_or(TransitionStyle::Replace, |n| TransitionStyle::from_pdf_name(n.as_str()));
            let duration = t.get::<f32>(b"D").unwrap_or(1.0);
            let dimension = t.get::<Name<'_>>(b"Dm").map_or(TransitionDimension::Horizontal, |n| TransitionDimension::from_pdf_name(n.as_str()));
            let motion = t.get::<Name<'_>>(b"M").map_or(TransitionMotion::Inward, |n| TransitionMotion::from_pdf_name(n.as_str()));
            let direction = match t.get::<Object<'_>>(b"Di") {
                Some(Object::Number(n)) => TransitionDirection::from_degrees(n.as_f64() as f32),
                Some(Object::Name(n)) if n.as_str() == "None" => TransitionDirection::None,
                _ => TransitionDirection::Degrees(0),
            };
            let scale = t.get::<f32>(b"SS").filter(|s| s.is_finite() && *s > 0.0).unwrap_or(1.0);
            let opaque = t.get::<bool>(b"B").unwrap_or(false);
            PageTransition { style, duration, dimension, motion, direction, scale, opaque }.normalized()
        });
        // Absent means no auto-advance; a present 0 is a 0-second hold, not "absent".
        let duration = raw.get::<f32>(b"Dur").filter(|d| d.is_finite() && *d >= 0.0);
        crate::transition::PagePresentation { transition, duration }
    }

    fn resolve_named_dest(&self, name: &str) -> Option<(usize, Option<f32>)> {
        outline::resolve_named(&self.pdf, name, self.page_refs())
    }

    fn resolve_remote_dest(&self, dest: &crate::gotor::RemoteDest) -> Option<(usize, Option<f32>)> {
        outline::resolve_remote(&self.pdf, dest, self.page_refs())
    }

    fn annots(&self, page: usize) -> Vec<crate::outline::PageAnnot> {
        outline::annots(&self.pdf, page, &self.current_visibility())
    }

    fn has_markup(&self, page: usize) -> bool {
        outline::has_markup(&self.pdf, page)
    }

    fn form_fields(&self, page: usize) -> usize {
        outline::form_fields(&self.pdf, page)
    }

    fn has_media(&self) -> bool {
        crate::error::contained(ErrorKind::InvalidPdf, "checking the document's media", || Ok(media::has_playable_media(&self.pdf))).unwrap_or(false)
    }

    fn media(&self, page: usize) -> Vec<crate::media::PageMedia> {
        if self.check(page).is_err() {
            return Vec::new();
        }
        crate::error::contained(ErrorKind::InvalidPdf, "reading the page's media", || Ok(media::read(&self.pdf, page))).unwrap_or_default()
    }

    fn models_3d(&self, page: usize) -> Vec<crate::pdf3d::Model3DInfo> {
        if self.check(page).is_err() {
            return Vec::new();
        }
        crate::error::contained(ErrorKind::InvalidPdf, "reading the page's 3D annotations", || Ok(pdf3d::models(&self.pdf, page))).unwrap_or_default()
    }

    fn decode_model_3d(&self, page: usize, index: usize, limits: &reader_3d::Limits, cancel: &crate::render::CancelToken) -> Result<(std::sync::Arc<reader_3d::Scene>, crate::pdf3d::Model3DInfo)> {
        self.check(page)?;
        pdf3d::decode_scene(self.id, &self.pdf, page, index, limits, cancel)
    }

    fn permissions(&self) -> Option<u32> {
        self.pdf.permissions()
    }

    fn is_owner_authenticated(&self) -> bool {
        self.pdf.is_owner_authenticated()
    }

    fn open_media_stream(&self, source: &crate::media::MediaSource, rights: crate::media::DocRights, temp_file: crate::media::TempFile) -> Result<crate::media::MediaStream> {
        crate::error::contained(ErrorKind::InvalidPdf, "opening the media stream", || media::open_stream(&self.pdf, source, rights, temp_file))
    }

    fn write_media(&self, source: &crate::media::MediaSource, w: &mut dyn std::io::Write, rights: crate::media::DocRights, temp_file: crate::media::TempFile) -> Result<u64> {
        crate::error::contained(ErrorKind::InvalidPdf, "writing the media stream", || media::write(&self.pdf, source, w, rights, temp_file))
    }

    fn content(&self, page: usize) -> Result<PageContent> {
        self.check(page)?;
        crate::error::contained(ErrorKind::InvalidPdf, "reading the page", || Ok(text::content(self, page)))
    }

    fn content_styled(&self, page: usize) -> Result<PageContent> {
        self.check(page)?;
        crate::error::contained(ErrorKind::InvalidPdf, "reading the page", || Ok(text::content_styled(self, page)))
    }

    fn structure_headings(&self) -> Vec<crate::backend::StructHeading> {
        structure::headings(&self.pdf)
    }

    fn page_headings(&self, page: usize) -> Vec<crate::backend::StructHeading> {
        structure::page_headings(&self.pdf, page)
    }

    fn rasterizer(&self) -> &dyn Rasterizer {
        self
    }

    fn bytes(&self) -> Option<&[u8]> {
        (!self.edited).then(|| self.pdf.data().as_ref())
    }

    fn engine_pdf(&self) -> Option<Arc<hayro_interpret::hayro_syntax::Pdf>> {
        Some(self.pdf.clone())
    }

    fn engine_ocg_visibility(&self) -> Option<Arc<hayro_interpret::OcgVisibility>> {
        Some(self.current_visibility())
    }

    fn with_overlay(&self, o: crate::backend::Overlay) -> Option<Result<Box<dyn Backend>>> {
        use hayro_interpret::hayro_syntax::object::ObjectIdentifier;
        let objects = o.objects.into_iter().map(|(n, g, at)| (ObjectIdentifier::new(n, g as i32), at)).collect();
        let overlay = hayro_interpret::hayro_syntax::xref::Overlay { data: o.data, objects };
        Some(match self.pdf.with_overlay(overlay) {
            Ok(pdf) => Self::from_pdf(Arc::new(pdf), true).map(|mut b| {
                // Switching a layer is view state, not an edit: share the open document's layer
                // runtime across edit overlays so form fills, scripts, and edits keep OCG state.
                if let Some(layers) = &self.layers {
                    b.layers = Some(layers.clone());
                    b.settings.ocg_visibility = None;
                }
                Box::new(b) as Box<dyn Backend>
            }),
            Err(_) => Err(Error::new(ErrorKind::InvalidPdf, "the edited document can't be read")),
        })
    }

    fn display_list(&self, page: usize, scale: f32, opts: crate::display::ListOptions) -> Option<crate::display::PageList> {
        if self.check(page).is_err() || !(scale.is_finite() && scale > 0.0 && scale <= 64.0) {
            return None;
        }
        // Pages with posterless 3D models draw their cached 3D default view through the CPU
        // raster path (composite_posters); returning None here keeps GPU pages from hiding them.
        if opts.annotations && !self.posterless(page).is_empty() {
            return None;
        }
        let layers = self.current_visibility();
        raster::page_list(self, page, scale, opts, layers.clone()).map(|list| crate::display::PageList { list, scale, layers: layers.fingerprint() })
    }

    fn render_with_layers(&self, req: &RenderRequest, turn_on: &[crate::layers::LayerId], turn_off: &[crate::layers::LayerId], preserve_rb: bool, cancel: &CancelToken) -> Result<Bitmap> {
        self.check(req.page)?;
        if !(req.scale.is_finite() && req.scale > 0.0 && req.scale <= 64.0) {
            return Err(Error::new(ErrorKind::InvalidArgument, format!("scale {} is outside 0..64", req.scale)));
        }
        let visibility = match &self.layers {
            Some(layers) => layers.compute_override(turn_on, turn_off, preserve_rb),
            None => OcgVisibility::all_visible(),
        };
        raster::render(self, req, cancel, None, Some(visibility))
    }

    fn forget_lists(&self, pages: std::ops::Range<usize>, vector: bool) {
        raster::forget_page_lists(self.id, pages, vector);
    }
}

impl Rasterizer for HayroBackend {
    fn render(&self, req: &RenderRequest, cancel: &CancelToken) -> Result<Bitmap> {
        self.check(req.page)?;
        if !(req.scale.is_finite() && req.scale > 0.0 && req.scale <= 64.0) {
            return Err(Error::new(ErrorKind::InvalidArgument, format!("scale {} is outside 0..64", req.scale)));
        }
        raster::render(self, req, cancel, None, None)
    }

    fn render_into(&self, req: &RenderRequest, pixels: &mut [u8], stride: u32, cancel: &CancelToken) -> Result<Bitmap> {
        self.check(req.page)?;
        if !(req.scale.is_finite() && req.scale > 0.0 && req.scale <= 64.0) {
            return Err(Error::new(ErrorKind::InvalidArgument, format!("scale {} is outside 0..64", req.scale)));
        }
        raster::render(self, req, cancel, Some((pixels, stride)), None)
    }
}