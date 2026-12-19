//! `reader-ops`: a PDF's structure, and new PDFs made from old ones.
//!
//! - [`inspect`]: read-only reports on what a document holds (fonts, images with their
//!   placements, annotations, links, outline, form fields, attachments, layers, security),
//!   through hayro's lazy parser, so a report on a 1000-page file touches only the objects it
//!   needs.
//! - [`edit`]: operations on an open document ([`edit::EditDoc`]): pick and reorder pages from
//!   one or more files, rotate, crop, set metadata, stamp text, redact, replace images, with undo
//!   and redo; saved as an incremental update or a streaming rewrite (compressed or encrypted).
//! - [`pdf`]: the engine under `edit`: lazy sources, the owned object model, the writer.
//! - [`print`]: the print-ready PDF a print job sends (pages, annotations by their Print flag,
//!   form values, layers in their print state, layout on the paper, pages as images).
//!
//! Reports are serialisable as they are: page numbers in reports are 1-based and coordinates
//! are page space (points, origin top-left of the displayed page, y down), rounded to 0.01.

// A file is closed before it's renamed (drop(f)); in the browser build std's File has no Drop.
#![cfg_attr(target_arch = "wasm32", allow(clippy::drop_non_drop))]

pub mod action;
pub mod edit;
pub mod inspect;
pub mod pdf;
pub mod print;
mod util;

pub use reader_core::{Error, ErrorKind, Result};
pub use util::{Bytes, par_map, set_default_threads};
