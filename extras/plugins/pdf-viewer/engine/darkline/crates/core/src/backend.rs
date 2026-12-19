//! The engine boundary.
//!
//! A backend is split in two so either half can be swapped:
//!
//! - [`Backend`] is the document model: pages, sizes, metadata, outline and the positioned
//!   glyphs and images of a page (what text extraction, selection and search are built on).
//! - [`Rasterizer`] turns a page region into pixels. Today that is a CPU rasteriser writing
//!   an RGBA buffer. A GPU rasteriser (drawing into a wgpu texture or render pass) lives in its
//!   own crate that depends on `wgpu`, takes the same document, and is handed to the app
//!   instead; the core never names a GPU type.

use crate::action::JsProbe;
use crate::error::{Error, ErrorKind, Result};
use crate::geom::{Quad, Size};
use crate::layers::{LayerCatalog, LayerId, LayerSnapshot, LayerToggleResult, SetOcgStateAction};
use crate::outline::OutlineItem;
use crate::render::{Bitmap, CancelToken, RenderRequest};
use std::sync::Arc;

/// What a damaged file needed for it to be read. The engine repairs it in memory; the file on
/// disk is untouched. Repairs found by reading an object (a stream) are known once it has been
/// read, so the list can grow as more of the file is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(tag = "kind", rename_all = "snake_case"))]
pub enum Repair {
    /// The cross-reference table didn't lead to the objects: `objects` were found by scanning.
    XrefRebuilt { objects: usize },
    /// Streams whose `/Length` was wrong (their data was taken up to `endstream`).
    StreamLength { count: usize },
    /// The page tree's counts were wrong: the pages were found by walking it, or, when
    /// `searched`, by searching the file for page objects.
    PageTree { searched: bool },
    /// Object streams that couldn't be read: the objects in them are missing.
    ObjectStream { count: usize },
    /// The file's end is missing: it was read from an earlier cross-reference section (no
    /// `startxref` near its end), or it's cut short (no `%%EOF` near its end either) and its
    /// objects were found by scanning. Later changes, or pages, may be missing.
    Truncated,
}

impl Repair {
    /// The engine's repairs as ours (for crates that read a file with the engine themselves).
    #[doc(hidden)]
    pub fn from_engine(list: &[hayro_interpret::hayro_syntax::Repair]) -> Vec<Repair> {
        use hayro_interpret::hayro_syntax::Repair as R;
        list.iter()
            .filter_map(|r| match *r {
                R::XrefRebuilt { objects } => Some(Repair::XrefRebuilt { objects }),
                R::StreamLength { count } => Some(Repair::StreamLength { count }),
                R::PageTree { searched } => Some(Repair::PageTree { searched }),
                R::ObjectStream { count } => Some(Repair::ObjectStream { count }),
                R::Truncated => Some(Repair::Truncated),
                _ => None,
            })
            .collect()
    }
}

/// Document metadata from the info dictionary.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct DocInfo {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub keywords: Option<String>,
    pub creator: Option<String>,
    pub producer: Option<String>,
    pub creation_date: Option<String>,
    pub modification_date: Option<String>,
    /// `"1.7"`, `"2.0"`...
    pub pdf_version: String,
    pub encrypted: bool,
    /// The catalog's `/PageLayout` (`"SinglePage"`, `"TwoPageRight"`...): how the file asks to be
    /// shown.
    pub page_layout: Option<String>,
    /// `/ViewerPreferences /Direction`: `"L2R"` or `"R2L"`, the order pages are read in.
    pub direction: Option<String>,
    /// The catalog's `/PageMode`: how the file asks to be shown on open (panels, full screen).
    pub page_mode: Option<crate::transition::PageMode>,
    /// `/ViewerPreferences /NonFullScreenPageMode`: the panels to restore on leaving full screen.
    /// Only meaningful alongside `/PageMode /FullScreen`.
    pub non_full_screen_page_mode: Option<crate::transition::NonFullScreenPageMode>,
    /// The catalog has an interactive form with fields (`/AcroForm /Fields` not empty).
    pub has_form: bool,
}

impl DocInfo {
    /// Two pages side by side with page 1 alone, as the file asks (`/PageLayout TwoPageRight`
    /// or `TwoColumnRight`).
    pub fn cover_alone(&self) -> bool {
        matches!(self.page_layout.as_deref(), Some("TwoPageRight" | "TwoColumnRight"))
    }
    /// Pages read right to left (`/Direction /R2L`).
    pub fn right_to_left(&self) -> bool {
        self.direction.as_deref() == Some("R2L")
    }
}

/// One glyph as the engine positioned it, in content-stream order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RawGlyph {
    /// The Unicode text the glyph stands for (empty when the font has no mapping; can be
    /// several characters for a ligature).
    pub text: String,
    /// The glyph's advance box (font ascent to descent, origin to advance) in page space.
    pub quad: Quad,
    /// The effective font size in page-space points.
    pub size: f32,
    /// Drawn in render mode 3 (invisible, e.g. an OCR layer under a scan).
    pub invisible: bool,
    /// Only from [`Backend::content_styled`]: painted over by an opaque fill drawn after it (PLOS
    /// ONE's "Check for updates" badge over its placeholder text, "a1111111111").
    pub covered: bool,
    /// The marked-content id it was drawn in (tagged PDFs), innermost first.
    pub mcid: Option<i32>,
    /// Only from [`Backend::content_styled`] (0 otherwise): a key for the glyph's font (equal
    /// for glyphs of one font; its [`FontInfo`] in `PageContent::fonts`), its weight when the
    /// font says (100-900), and its ink, the share of the glyph's advance box its outline
    /// covers (bold type covers more).
    pub font: u32,
    pub weight: u16,
    pub ink: f32,
}

/// A font a page shows text in, as [`Backend::content_styled`] reads it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FontInfo {
    /// `RawGlyph::font` of the glyphs set in it.
    pub key: u32,
    /// `/BaseFont` without a subset prefix (`ABCDEF+`).
    pub name: String,
    /// The name says bold ("Bold", "Semibold"...). `RawGlyph::weight` says it only for fonts
    /// whose program has a weight (not Type 1), so the outline's heuristic reads Type 1 by ink.
    pub bold: bool,
    /// Italic or oblique: the descriptor's `/Flags` or `/ItalicAngle`, else the name.
    pub italic: bool,
    /// Fixed pitch (every glyph as wide): the descriptor's `/Flags`, else the name.
    pub mono: bool,
}

/// A heading in a tagged PDF's structure tree (`H1`-`H6`, or `H`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StructHeading {
    /// 1-6 (`H` counts as 1).
    pub level: u8,
    pub page: Option<usize>,
    /// The marked-content ids of its text on `page`.
    pub mcids: Vec<i32>,
    /// Its `/ActualText`, `/Alt` or `/T`, when it has one.
    pub text: Option<String>,
}

/// What a page draws, for text extraction and for telling text pages from image-only ones.
#[derive(Clone, Debug, Default)]
pub struct PageContent {
    pub glyphs: Vec<RawGlyph>,
    /// Each drawn image's unit square in page space.
    pub images: Vec<Quad>,
    /// Vector paths filled or stroked.
    pub paths: usize,
    /// Only from [`Backend::content_styled`]: the fonts `glyphs` are set in.
    pub fonts: Vec<FontInfo>,
    /// Only from [`Backend::content_styled`]: ruling lines in page space (table borders, rules
    /// under headers): straight horizontal and vertical strokes, and filled bars at most 3 pt
    /// thick, each at least 4 pt long.
    pub rules: Vec<crate::geom::Rect>,
}

/// Objects that replace or add to a document's own: an edit, shown without writing the file.
/// `data` holds them as `N G obj ... endobj`, one after another and unencrypted; `objects`
/// gives each one's number, generation and offset in `data`. `reader-ops` makes them
/// (`EditDoc::overlay`); a changed catalog (a new page list) is one of them.
#[derive(Clone, Debug, Default)]
pub struct Overlay {
    pub data: Vec<u8>,
    pub objects: Vec<(u32, u16, usize)>,
}

/// The document model half of an engine.
pub trait Backend: Send + Sync {
    /// A short engine name (`"hayro"`).
    fn name(&self) -> &'static str;
    fn page_count(&self) -> usize;
    /// The page's displayed size in points (after rotation and the crop box).
    fn page_size(&self, page: usize) -> Result<Size>;
    /// Every page's size. May read every page (tens of milliseconds for 10k pages).
    fn page_sizes(&self) -> Vec<Size> {
        (0..self.page_count()).map(|i| self.page_size(i).unwrap_or_default()).collect()
    }
    /// Whether `page_sizes` is free (already read, or supplied by `seed_page_sizes`).
    fn page_sizes_known(&self) -> bool {
        true
    }
    /// Supply every page's size from elsewhere (a cache of an earlier open), so they need not
    /// be read. Ignored (`false`) when the count doesn't match or sizes are already known.
    fn seed_page_sizes(&self, _sizes: Vec<Size>) -> bool {
        false
    }
    fn info(&self) -> DocInfo;
    /// What the catalog says about scripts (see [`JsProbe`]): a few dictionary lookups at open,
    /// no page and no stream read. An engine that doesn't say claims none.
    fn js_probe(&self) -> JsProbe {
        JsProbe::EMPTY
    }
    /// Whether the file is encrypted (opened with a password, or the empty one): what's read
    /// from it then never goes to disk in clear (the OCR cache).
    fn is_encrypted(&self) -> bool {
        self.info().encrypted
    }
    /// Whether the document has optional content (layers) at all.
    fn has_ocgs(&self) -> bool {
        false
    }
    /// Whether the layers panel has anything to show (a group in `/Order`).
    fn has_layers(&self) -> bool {
        false
    }
    /// Bumped on every change to the layer state, for cache keys.
    fn layer_generation(&self) -> u64 {
        0
    }
    /// The document's layers, or none.
    fn layers(&self) -> Option<Arc<LayerCatalog>> {
        None
    }
    /// The layer state at one moment, for a panel that draws it.
    fn layer_snapshot(&self) -> Option<LayerSnapshot> {
        None
    }
    /// Turn a layer on or off from the layers UI.
    fn set_layer_visible(&self, _id: LayerId, _visible: bool) -> LayerToggleResult {
        LayerToggleResult::NotFound
    }
    /// Back to the document's default layer state.
    fn reset_layers(&self) -> bool {
        false
    }
    /// Run a `SetOCGState` action.
    fn apply_set_ocg_state(&self, _action: &SetOcgStateAction) -> bool {
        false
    }
    /// Rasterise a page region with `turn_on` then `turn_off` applied to the default layer
    /// state, without changing the document's own state.
    fn render_with_layers(&self, req: &RenderRequest, turn_on: &[LayerId], turn_off: &[LayerId], preserve_rb: bool, cancel: &CancelToken) -> Result<Bitmap> {
        self.rasterizer().render_with_layers(req, turn_on, turn_off, preserve_rb, cancel)
    }
    /// What reading the file has needed repairing so far (none for a sound file).
    fn repairs(&self) -> Vec<Repair> {
        Vec::new()
    }
    fn outline(&self) -> Vec<OutlineItem>;
    /// The page's `/Trans` and `/Dur`, read from its own dictionary (neither is inheritable).
    /// An engine that doesn't say has neither.
    fn page_presentation(&self, _page: usize) -> crate::transition::PagePresentation {
        crate::transition::PagePresentation::default()
    }
    /// A named destination (`/Names /Dests`, then the catalog's `/Dests`) as a page and the
    /// destination's top in page space.
    fn resolve_named_dest(&self, _name: &str) -> Option<(usize, Option<f32>)> {
        None
    }
    /// Resolve a `RemoteDest` against this document: a named dest via `resolve_named_dest`,
    /// or an explicit 0-based page (clamped) with its user-space `top` converted to page space.
    fn resolve_remote_dest(&self, dest: &crate::gotor::RemoteDest) -> Option<(usize, Option<f32>)> {
        match dest {
            crate::gotor::RemoteDest::Named(name) => self.resolve_named_dest(name),
            crate::gotor::RemoteDest::Explicit { page, .. } => {
                let n = self.page_count();
                (n > 0).then_some(((*page).min(n - 1), None))
            }
        }
    }
    /// The page's links to places in the document and to URIs.
    fn links(&self, _page: usize) -> Vec<crate::outline::PageLink> {
        Vec::new()
    }
    /// The actions of the form widget whose annotation object is `annot_obj` on `page`: its
    /// `/A`, else its `/AA /U`, with each `/Next` target. A push button with no script still
    /// acts through these.
    fn widget_actions(&self, _page: usize, _annot_obj: u32) -> Vec<crate::outline::LinkTarget> {
        Vec::new()
    }
    /// The page's annotations a click could pick, bottom to top.
    fn annots(&self, _page: usize) -> Vec<crate::outline::PageAnnot> {
        Vec::new()
    }
    /// Whether the page has annotations other than links, form fields and popups.
    fn has_markup(&self, _page: usize) -> bool {
        false
    }
    /// How many form fields' boxes (widget annotations) the page has.
    fn form_fields(&self, _page: usize) -> usize {
        0
    }
    /// Whether the document contains any playable audio or video (Sound, Movie, Screen or
    /// RichMedia annotations, or sound/rendition actions). Called once at open and cached.
    fn has_media(&self) -> bool {
        false
    }

    /// Media targets on `page`: Screen, RichMedia, Movie and Sound annotations, with their
    /// clip, play and window parameters. Dictionaries only; no stream is read or decoded.
    fn media(&self, _page: usize) -> Vec<crate::media::PageMedia> {
        Vec::new()
    }
    /// The page's `/Subtype /3D` annotations, in `/Annots` order. Dictionaries only: no stream
    /// decoded. One `/Annots` read; a page without 3D is empty.
    fn models_3d(&self, _page: usize) -> Vec<crate::pdf3d::Model3DInfo> {
        Vec::new()
    }
    /// Decode the 3D annotation at `index` on `page`, bounded by `limits`, cancellable at
    /// `cancel`. The scene is cached weakly on the document (cleared by `trim_cache(true)`).
    fn decode_model_3d(&self, _page: usize, _index: usize, _limits: &reader_3d::Limits, _cancel: &CancelToken) -> Result<(std::sync::Arc<reader_3d::Scene>, crate::pdf3d::Model3DInfo)> {
        Err(Error::new(ErrorKind::Unsupported, "the engine has no 3D models"))
    }
    /// A viewer on `page`'s annotation at `index`, opening on its resolved default view.
    fn open_viewer_3d(&self, page: usize, index: usize, limits: &reader_3d::Limits, cancel: &CancelToken) -> Result<reader_3d::Viewer3D> {
        let (scene, info) = self.decode_model_3d(page, index, limits, cancel)?;
        Ok(crate::pdf3d::viewer_for(scene, &info))
    }
    /// The standard security handler's permissions integer (`/P`), `None` when unencrypted.
    fn permissions(&self) -> Option<u32> {
        None
    }
    /// Whether the document was opened with its owner password (which lifts its restrictions).
    fn is_owner_authenticated(&self) -> bool {
        false
    }
    /// Open one embedded or legacy sound source as a random-access stream, without touching the
    /// filesystem unless `temp_file` (and `rights`) allow a private spill file.
    fn open_media_stream(&self, _source: &crate::media::MediaSource, _rights: crate::media::DocRights, _temp_file: crate::media::TempFile) -> Result<crate::media::MediaStream> {
        Err(Error::new(ErrorKind::Unsupported, "the engine has no media"))
    }
    /// Write one source's bytes to `w` (filters applied, legacy sound as WAV), under the same
    /// temporary-file policy as `open_media_stream`.
    fn write_media(&self, _source: &crate::media::MediaSource, _w: &mut dyn std::io::Write, _rights: crate::media::DocRights, _temp_file: crate::media::TempFile) -> Result<u64> {
        Err(Error::new(ErrorKind::Unsupported, "the engine has no media"))
    }
    /// Interpret the page and collect its glyphs and images (no pixels).
    fn content(&self, page: usize) -> Result<PageContent>;
    /// [`Backend::content`] with each glyph's font, weight and ink (`RawGlyph::font`), for
    /// telling headings from body text. Slower: it measures glyph outlines.
    fn content_styled(&self, page: usize) -> Result<PageContent> {
        self.content(page)
    }
    /// The headings of the document's structure tree, in document order (none when untagged).
    fn structure_headings(&self) -> Vec<StructHeading> {
        Vec::new()
    }
    /// The structure tree's headings on page `page`, found from its marked content (none when
    /// untagged): one page's without walking the whole tree.
    fn page_headings(&self, _page: usize) -> Vec<StructHeading> {
        Vec::new()
    }
    /// The rasteriser for this document.
    fn rasterizer(&self) -> &dyn Rasterizer;
    /// The file's bytes, when the engine holds them (to recognise the file, e.g. for caches).
    fn bytes(&self) -> Option<&[u8]> {
        None
    }
    /// The engine's open file (see [`crate::Document::engine_pdf`]).
    fn engine_pdf(&self) -> Option<std::sync::Arc<hayro_interpret::hayro_syntax::Pdf>> {
        None
    }
    /// The engine's current optional-content visibility (see [`crate::Document::engine_ocg_visibility`]).
    fn engine_ocg_visibility(&self) -> Option<std::sync::Arc<hayro_interpret::OcgVisibility>> {
        None
    }
    /// The page's display list at `scale`, for a rasteriser outside the core
    /// (`crate::display`). `None` when the engine has none or the page can't be recorded.
    fn display_list(&self, _page: usize, _scale: f32, _opts: crate::display::ListOptions) -> Option<crate::display::PageList> {
        None
    }
    /// Forget the display lists of `pages` with glyphs as outlines (`vector`) or bitmaps.
    fn forget_lists(&self, _pages: std::ops::Range<usize>, _vector: bool) {}
    /// This document with `overlay`'s objects in place of (or beside) its own, sharing the
    /// file's bytes and parsed structure. `None` when the engine can't.
    fn with_overlay(&self, _overlay: Overlay) -> Option<Result<Box<dyn Backend>>> {
        None
    }
}

/// The pixel half of an engine: rasterise a page region on the CPU.
pub trait Rasterizer: Send + Sync {
    /// Render `req` into an RGBA8 bitmap. Check `cancel` as often as the engine allows; a
    /// cancelled render returns `ErrorKind::Cancelled`.
    fn render(&self, req: &RenderRequest, cancel: &CancelToken) -> Result<Bitmap>;

    /// Render with `turn_on` then `turn_off` applied to the document's default layer state.
    /// An engine without layers draws the page as it is.
    fn render_with_layers(&self, req: &RenderRequest, _turn_on: &[LayerId], _turn_off: &[LayerId], _preserve_rb: bool, cancel: &CancelToken) -> Result<Bitmap> {
        self.render(req, cancel)
    }

    /// Render `req` straight into the caller's `pixels`: premultiplied RGBA8, rows `stride` pixels
    /// apart (at least the region's width), room for the region's rows (`stride * h * 4` bytes);
    /// each row's padding past the region is cleared to the background too. The bitmap returned
    /// describes the region drawn (clipped to the page) with no `data`. By default a render and a
    /// copy; an engine that can draws into them directly.
    fn render_into(&self, req: &RenderRequest, pixels: &mut [u8], stride: u32, cancel: &CancelToken) -> Result<Bitmap> {
        let mut bm = self.render(req, cancel)?;
        let (w, h, s) = (bm.width as usize * 4, bm.height as usize, stride as usize * 4);
        if s < w || pixels.len() < s * h {
            return Err(Error::new(ErrorKind::InvalidArgument, format!("{} bytes at a stride of {stride} pixels can't hold {}x{}", pixels.len(), bm.width, bm.height)));
        }
        for (y, row) in bm.data.chunks_exact(w).enumerate() {
            let dst = &mut pixels[y * s..y * s + w];
            dst.copy_from_slice(row);
            for p in dst.as_chunks_mut::<4>().0 {
                let a = p[3] as u32;
                if a != 255 {
                    for c in &mut p[..3] {
                        *c = ((*c as u32 * a + 127) / 255) as u8;
                    }
                }
            }
        }
        bm.data = Vec::new();
        Ok(bm)
    }
}
