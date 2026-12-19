//! `reader-core`: everything PDF behind a small, UI-free API.
//!
//! - [`Document`]: open (lazily), page count and sizes, metadata, outline, render a page region
//!   into an RGBA buffer, the text layer of a page, search, the OCR hook.
//! - [`TextPage`]: characters, words and lines with quads in page space, plus hit-testing.
//! - [`Selection`]: caret ranges across pages by character, word or line.
//! - [`PageRenderer`]: background, cancellable tile rendering into a byte-bounded LRU cache.
//! - [`backend`]: the engine boundary (document model and rasteriser are separate traits).
//!
//! Coordinates are in page space: points, origin top-left of the displayed page, y down.

pub mod action;
pub mod backend;
pub mod compare;
pub mod display;
pub mod document;
pub mod error;
pub mod fonts;
pub mod geom;
pub mod gotor;
pub mod layers;
pub mod media;
pub mod memtag;
mod hayro;
pub mod notes;
pub mod ocr;
pub mod outline;
pub mod pdf3d;
pub mod pages;
pub mod par;
pub mod patterns;
pub mod presentation;
pub mod private;
pub mod render;
pub mod search;
#[cfg(feature = "store")]
pub mod store;
pub mod selection;
pub mod sound;
pub mod tabs;
pub mod text;
pub mod text_index;
pub mod tiles;
pub mod transition;
pub mod url;

pub use action::{ActionChain, ActionOwner, ActionTrigger, DocumentAction, HideTarget, JsProbe, NamedAction, OcgStateChange};
pub use backend::{Backend, DocInfo, FontInfo, Overlay, PageContent, Rasterizer, RawGlyph, Repair, StructHeading};
// The 3D scene types, for callers that drive a viewer themselves (`pdf3d::Viewer3D`).
pub use reader_3d;
pub use document::{Document, OcrParams, PageAnalysis, PageKind};
pub use error::{Error, ErrorKind, Result};
pub use hayro::raster::{display_list_usage, fill_paths, fill_paths_each, set_display_list_budget, trim_caches, trim_thread_caches};
pub use hayro::strings::{decode_js_bytes, decode_text_raw};
pub use hayro::render::set_glyph_budget;

/// The browser build: installs the standard fonts and cmaps the page fetched beside
/// app_bg.wasm (`assets/standard-fonts.bin`, `assets/cmaps.brotli`), so a PDF without its own
/// fonts or CJK cmap draws as it does natively. Returns whether what was given could be read;
/// never panics, and a failed install leaves the engine without them (no text drawn, no crash).
#[cfg(target_arch = "wasm32")]
pub fn install_web_cmaps(bytes: &[u8]) -> bool {
    hayro_interpret::hayro_cmap::install_embedded_bundle(bytes)
}

/// See [`install_web_cmaps`]: the fourteen standard fonts.
#[cfg(target_arch = "wasm32")]
pub fn install_web_standard_fonts(bytes: &[u8]) -> bool {
    hayro_interpret::hayro_font::install_standard_fonts(bytes)
}

/// Documents open in this process (parsed and not yet dropped).
pub fn live_documents() -> u64 {
    hayro::LIVE.load(std::sync::atomic::Ordering::Relaxed)
}
pub use geom::{PixelRect, Point, Quad, Rect, Size, Transform};
pub use gotor::{FileSpec, Outside, Refusal, RemoteDest, RemotePath, Resolution, Root};
#[cfg(feature = "ocr")]
pub use ocr::{OcrCache, OcrEngine};
pub use ocr::{OcrLine, OcrPage, OcrRegion, OcrWord, Recognizer};
pub use outline::{LinkTarget, OutlineItem, PageLink};
pub use pages::parse_page_range;
pub use presentation::{Presentation, PresentationConfig, PresentationEffect, PresentationEvent, PresentationPhase};
pub use render::{Bitmap, CancelToken, RenderRequest};
pub use patterns::Pattern;
pub use search::{Query, SearchHit, SearchOptions, TextMatch, pages_from, pages_outward};
pub use selection::{Granularity, Selection, TextPos};
pub use text::{CharStyle, TextChar, TextLine, TextPage, TextSource, TextWord};
pub use text_index::{FindEvent, FindProgress, FindRequest, FindSummary, PageMatches, SearchOrder, set_default_text_index_budget};
pub use tiles::{CacheStats, PageRenderer, TILE, Tile, TileJob, TileKey, TileKind};
pub use transition::{LayerPlan, LayerSource, MaskMode, NonFullScreenPageMode, PageMode, PagePresentation, PageTransition, RectF, TransitionDimension, TransitionDirection, TransitionFrame, TransitionMask, TransitionMotion, TransitionPlan, TransitionStyle, MAX_CLIPS};
