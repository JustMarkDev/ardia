//! An open document being edited: operations are values applied to it (undoable), reads see
//! the edits through an overlay of changed and new objects, and saving writes either an
//! incremental update (only what changed, appended) or a full rewrite (every reachable object,
//! streamed from the source one at a time).

use super::crypt::{EncryptOptions, Encryptor};
use super::obj::{Data, Dict, Obj, Ref, RefMap, write_obj};
use super::source::Source;
use super::write::{PdfWriter, fixed, stream_dict_bytes};
use crate::edit::ops::Op;
use reader_core::{Error, ErrorKind, Result};
#[cfg(feature = "threads")]
use rayon::prelude::*;
use serde::Serialize;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;

/// The edits so far, as an overlay over the sources.
#[derive(Clone, Default)]
pub struct State {
    /// Changed objects of the sources, and new objects (`Ref::NEW`).
    pub objs: HashMap<Ref, Obj>,
    pub next: u32,
    /// A new page list (reorder, delete, duplicate, pages from other documents).
    pub pages: Option<Vec<crate::edit::Pick>>,
    /// Source 0's pages after pages were put into its own page tree (`Op::InsertImages`): what
    /// picks of source 0 index (see `EditDoc::source_pages`).
    pub base_pages: Option<Vec<Ref>>,
    /// Sources' pages followed by copies made of them (a page picked again gets an object of its
    /// own: `edit::pages::copy`): what picks of that source index once it has one.
    pub copied: HashMap<usize, Vec<Ref>>,
    /// The page each copy shows (the first, for a copy of a copy).
    pub copy_of: HashMap<Ref, Ref>,
    pub assemble: crate::edit::AssembleOptions,
    /// The trailer's /Info, when an edit replaced it.
    pub info: Option<Ref>,
    /// The catalog of a document made from nothing (images to PDF).
    pub root: Option<Ref>,
    /// Why this can only be saved by rewriting: the edits remove data, which an incremental
    /// update would leave recoverable in the file.
    pub removes_data: Vec<String>,
    /// The outline was replaced (`Op::SetOutline`): source 0's is the document's whole outline.
    pub outline_set: bool,
    /// Page text was changed (`Op::EditText`, `Op::EditBlock`): saved by rewriting, so the text
    /// replaced is gone from the file, but a signed document's appended to (its signatures kept,
    /// the text replaced recoverable, as the save report warns).
    pub text_changed: bool,
    /// An image was replaced or removed (`Op::ReplacePageImage`, `Op::RemovePageImage`,
    /// `Op::RemoveImage`): saved by rewriting like page text, so the old image's bytes are gone
    /// from the file; a signed document is appended to instead, as its signatures stay valid.
    pub images_changed: bool,
}

/// Cloning is cheap: sources are shared, the overlay holds only what changed.
#[derive(Clone)]
pub struct EditDoc {
    pub(crate) sources: Vec<Arc<Source>>,
    history: Vec<Op>,
    redo: Vec<(Op, u64)>,
    /// One mark per history entry, from `next_mark`: a state's name. A new operation always gets
    /// a fresh mark, so a state that comes back (undo, then redo) is recognised by its own mark,
    /// and a state reached by a new edit can never pass for one reached before. 0 names the
    /// document as opened, with nothing applied.
    marks: Vec<u64>,
    next_mark: u64,
    pub(crate) st: State,
    /// Baseline state for documents created from scratch (no source file), so undo replays from
    /// the generated catalog and pages instead of wiping them out.
    initial: Option<State>,
    /// Counts changes to the history (apply, undo, redo), so a journal knows when to write.
    rev: u64,
    /// A change was applied without a history entry (a script's timer tick), so the overlay is
    /// not empty even though the history is: what previews draw over the source.
    unrecorded: bool,
    /// The document's fonts by face, for text edits (shared by its copies: `crate::edit::faces`).
    pub(crate) faces: Arc<std::sync::Mutex<crate::edit::faces::Index>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SaveMode {
    /// Incremental when allowed and worthwhile, else a rewrite.
    #[default]
    Auto,
    /// Append an update; refused where the policy forbids it.
    Incremental,
    /// Rewrite everything reachable.
    Rewrite,
}

#[derive(Clone, Debug, Default)]
pub struct CompressOptions {
    /// Merge identical streams.
    pub dedupe: bool,
    /// Recompress Flate (and uncompressed) streams.
    pub recompress: bool,
    /// zlib level for recompressed streams.
    pub level: u32,
}

#[derive(Clone, Debug, Default)]
pub struct SaveOptions {
    pub mode: SaveMode,
    /// Pack small objects into object streams (default: when the source used them).
    pub object_streams: Option<bool>,
    pub compress: Option<CompressOptions>,
    pub encrypt: Option<EncryptOptions>,
    /// The output is a new file ("save as", export): rewrite unless told otherwise.
    pub new_file: bool,
    /// Refuse to replace an existing file at the destination (`durable::publish_new` instead of
    /// `durable::replace`). Used by MCP copy saves so concurrent writers cannot clobber each
    /// other (T11-002).
    pub no_overwrite: bool,
    /// The file as this document last left it, its length and modified time (nanoseconds since
    /// 1970, 0 when unknown): a document the app keeps editing after a save appends over its own
    /// earlier update, which the file's bytes after the document as opened are. `None`: the file
    /// must hold the document as opened, nothing more.
    pub saved_file: Option<(u64, i128)>,
    /// Write a linearized file (Fast Web View, ISO 32000-2 Annex F).
    pub linearize: bool,
    /// Write PDF/A: header 1.7 or later, uncompressed document metadata, no encryption.
    pub pdfa: bool,
}

/// How a save went.
#[derive(Clone, Debug, Default, Serialize, schemars::JsonSchema)]
pub struct SaveReport {
    /// `incremental` or `rewrite`.
    pub mode: String,
    /// Why that mode.
    pub reason: String,
    pub bytes: u64,
    /// Objects written.
    pub objects: usize,
    /// Signature fields with a value (an incremental save keeps them valid; a rewrite doesn't).
    pub signatures: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duplicates_merged: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub streams_recompressed: Option<usize>,
    /// What couldn't be carried over.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// Where each object went, by the reference the edits used: an object an edit made
    /// (`Ref::NEW`) is written under the number a save gives it, not the one it was made with.
    #[serde(skip)]
    #[schemars(skip)]
    pub ref_map: std::collections::HashMap<Ref, (u32, u16)>,
}

impl SaveReport {
    /// The number `r` was written under: the map's when it's in the saved file, else its own
    /// (an object of the source keeps its number in an incremental save).
    pub fn saved_ref(&self, r: Ref) -> (u32, u16) {
        self.ref_map.get(&r).copied().unwrap_or((r.num, r.gn))
    }
}

/// Compact (rewrite) instead of appending when earlier updates left this share of the file dead,
/// or this many update sections. A quarter caps the waste where one rewrite costs less than
/// carrying the dead bytes in every copy and every open; ten sections cap the chain a reader
/// walks on open.
pub const COMPACT_DEAD_SHARE: f64 = 0.25;
pub const COMPACT_SECTIONS: usize = 10;

fn changed(path: &Path) -> Error {
    Error::new(ErrorKind::Changed, format!("{} changed on disk since it was opened", path.display()))
}

/// Whether `file` on disk is still `data` (the source as it was opened), by length and its first
/// and last 64 KiB: a file another program saved over since must not be replaced by this one.
fn same_start(file: &Path, data: &[u8]) -> bool {
    std::fs::File::open(file).is_ok_and(|f| starts_with(&f, data))
}

/// Whether `file` begins with `data` (its first and last 64 KiB, and at least its length): it
/// may hold this document's own update after those bytes, but must not be another file.
fn begins_with(file: &Path, data: &[u8]) -> bool {
    std::fs::File::open(file).is_ok_and(|f| {
        if f.metadata().map(|m| m.len()).ok().is_none_or(|len| len < data.len() as u64) {
            return false;
        }
        prefix_ok(&f, data)
    })
}

/// The first and last 64 KiB of `data` where they are in `f` (which must be at least as long).
fn prefix_ok(mut f: &std::fs::File, data: &[u8]) -> bool {
    use std::io::{Seek, SeekFrom};
    let n = data.len().min(64 << 10);
    let mut buf = vec![0; n];
    if f.seek(SeekFrom::Start(0)).is_err() || f.read_exact(&mut buf).is_err() || buf != data[..n] {
        return false;
    }
    let tail = data.len() - n;
    f.seek(SeekFrom::Start(tail as u64)).is_ok() && f.read_exact(&mut buf).is_ok() && buf == data[tail..]
}

/// A file's modified time, nanoseconds since 1970 (0 when unknown).
fn modified(m: &std::fs::Metadata) -> i128 {
    m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos() as i128)
}

/// The same for a file already open (read from its start).
fn starts_with(f: &std::fs::File, data: &[u8]) -> bool {
    f.metadata().map(|m| m.len()).ok() == Some(data.len() as u64) && prefix_ok(f, data)
}

/// Stream bytes held without copying shared in-memory or mmap-backed buffers.
enum StreamBuf<'a> {
    Borrowed(&'a [u8]),
    Owned(Vec<u8>),
    Arc(Arc<[u8]>),
    Shared { bytes: Arc<crate::util::Bytes>, off: usize, len: usize },
}

impl StreamBuf<'_> {
    fn as_slice(&self) -> &[u8] {
        match self {
            StreamBuf::Borrowed(b) => b,
            StreamBuf::Owned(v) => v,
            StreamBuf::Arc(b) => b,
            StreamBuf::Shared { bytes, off, len } => &bytes.as_ref().as_ref()[*off..*off + *len],
        }
    }

    fn borrowed(&self) -> Option<&[u8]> {
        match self {
            StreamBuf::Borrowed(b) => Some(b),
            _ => None,
        }
    }

    fn owned_len(&self) -> usize {
        match self {
            StreamBuf::Owned(v) => v.len(),
            _ => 0,
        }
    }
}

/// Data written for one object: the body (non-stream) or dictionary and data (stream).
enum Prepared<'a> {
    Plain(Obj),
    Stream(Dict, StreamBuf<'a>, Option<u16>),
    Missing,
}

impl EditDoc {
    pub fn open(source: Arc<Source>) -> EditDoc {
        let mut d = EditDoc { sources: vec![source], history: vec![], redo: vec![], marks: vec![], next_mark: 0, st: State::default(), initial: None, rev: 0, unrecorded: false, faces: Default::default() };
        d.st = d.fresh_state();
        d
    }

    /// A document with no source (built from new objects only).
    pub fn blank() -> EditDoc {
        EditDoc { sources: vec![], history: vec![], redo: vec![], marks: vec![], next_mark: 0, st: State::default(), initial: None, rev: 0, unrecorded: false, faces: Default::default() }
    }

    /// Record the current state as the replay baseline for undo on a generated document.
    pub(crate) fn freeze_initial(&mut self) {
        self.initial = Some(self.st.clone());
    }

    fn fresh_state(&self) -> State {
        self.initial.clone().unwrap_or_else(|| State { next: 1, ..Default::default() })
    }

    /// Add another document pages can come from; returns its index for `Pick::source`.
    pub fn add_source(&mut self, s: Arc<Source>) -> usize {
        self.sources.push(s);
        self.sources.len() - 1
    }

    pub fn source(&self, i: usize) -> &Source {
        &self.sources[i]
    }

    /// Its file (the first source) renamed or moved to `path`: the same bytes by their new name,
    /// for a save that copies the file.
    pub fn moved(&mut self, path: &std::path::Path) {
        if let Some(first) = self.sources.first_mut() {
            let mut s = Source::clone(first);
            s.path = Some(path.to_path_buf());
            *first = Arc::new(s);
        }
    }

    /// Called in loops over pages: every 128 pages, hand the sources' mapped pages back to the
    /// system (reading dictionaries maps the file around them; on a huge scanned file that adds
    /// up to image data nobody needs).
    pub fn relax(&self, i: usize) {
        if i % 128 == 127 {
            for s in &self.sources {
                s.release_all();
            }
        }
    }

    pub fn source_count(&self) -> usize {
        self.sources.len()
    }

    /// Source `i`'s document as reader-core reads it, sharing what the editor parsed (not read
    /// again): the base a tab draws its edits over, and what a journal's restore shows.
    pub fn engine_document(&self, i: usize) -> Result<reader_core::Document> {
        let s = self.sources.get(i).ok_or_else(|| Error::new(ErrorKind::Unsupported, "the document has no such source"))?;
        reader_core::Document::from_engine(s.pdf.clone())
    }

    /// Source `s`'s pages, which `Pick::page` indexes: the file's, or for source 0 its page tree
    /// as edited in place (pages inserted into it).
    pub fn source_pages(&self, s: usize) -> &[Ref] {
        if let Some(p) = self.st.copied.get(&s) {
            return p;
        }
        if s == 0
            && let Some(p) = &self.st.base_pages
        {
            return p;
        }
        self.sources[s].page_refs()
    }

    /// Whether pages can go into source 0's own page tree (`Op::InsertImages`): the page list is
    /// the file's own (no reorder or pages from other documents yet), and its tree is sound.
    pub fn can_insert_pages_in_place(&self) -> bool {
        self.st.pages.is_none() && self.st.root.is_none() && self.sources.len() == 1 && self.page_tree_sound()
    }

    /// Whether source `i` has interactive form fields.
    pub fn has_form_fields(&self, i: usize) -> bool {
        let Some(cat) = self.get_dict(self.sources[i].root()) else { return false };
        matches!(self.dget(&cat, b"AcroForm").and_then(|a| a.as_dict().and_then(|d| d.get(b"Fields").cloned())).map(|f| self.resolve(&f)), Some(Obj::Array(a)) if !a.is_empty())
    }

    // ---- Operations, undo, redo ----

    pub fn apply(&mut self, op: Op) -> Result<crate::edit::OpResult> {
        let saved = self.st.clone();
        let saved_sources = self.sources.len();
        match op.apply(self) {
            Ok(r) => {
                self.history.push(op);
                self.next_mark += 1;
                self.marks.push(self.next_mark);
                self.redo.clear();
                self.rev += 1;
                Ok(r)
            }
            Err(e) => {
                self.st = saved;
                self.sources.truncate(saved_sources);
                Err(e)
            }
        }
    }

    /// Apply a sequence of operations atomically with a single state snapshot, avoiding O(N^2)
    /// state cloning when adding many per-page operations (such as scan OCR text layers).
    pub fn apply_batch(&mut self, ops: Vec<Op>) -> Result<()> {
        if ops.is_empty() {
            return Ok(());
        }
        let saved = self.st.clone();
        let saved_sources = self.sources.len();
        for op in &ops {
            if let Err(e) = op.apply(self) {
                self.st = saved;
                self.sources.truncate(saved_sources);
                return Err(e);
            }
        }
        for op in ops {
            self.history.push(op);
            self.next_mark += 1;
            self.marks.push(self.next_mark);
        }
        self.redo.clear();
        self.rev += 1;
        Ok(())
    }

    /// Apply `op` to the live document without pushing an undo step, advancing the clean-state
    /// mark, or clearing redo (for document script timer ticks updating live fields such as
    /// clocks).
    pub fn apply_unrecorded(&mut self, op: Op) -> Result<crate::edit::OpResult> {
        let saved = self.st.clone();
        let saved_sources = self.sources.len();
        match op.apply(self) {
            Ok(r) => {
                self.rev += 1;
                self.unrecorded = true;
                Ok(r)
            }
            Err(e) => {
                self.st = saved;
                self.sources.truncate(saved_sources);
                Err(e)
            }
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.history.is_empty()
    }

    /// Whether showing the document needs its overlay: recorded operations, an unrecorded write
    /// (a timer tick's), or pages from another document.
    pub fn has_overlay(&self) -> bool {
        !self.history.is_empty() || self.unrecorded || self.sources.len() > 1
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Replay `ops` into a state of their own: a failure leaves the document as it was.
    fn replay(&self, ops: &[Op]) -> Result<(State, Vec<Arc<Source>>)> {
        self.replay_from(self.fresh_state(), ops)
    }

    fn replay_from(&self, st: State, ops: &[Op]) -> Result<(State, Vec<Arc<Source>>)> {
        let mut tmp = EditDoc {
            sources: self.sources.clone(),
            history: Vec::new(),
            redo: Vec::new(),
            marks: Vec::new(),
            next_mark: 0,
            st,
            initial: self.initial.clone(),
            rev: 0,
            unrecorded: false,
            faces: self.faces.clone(),
        };
        for op in ops {
            op.apply(&mut tmp)?;
        }
        Ok((tmp.st, tmp.sources))
    }

    /// Take back the last operation (the state is rebuilt from the remaining ones).
    pub fn undo(&mut self) -> Result<()> {
        if self.history.is_empty() {
            return Ok(());
        }
        let keep = self.history.len() - 1;
        let (st, sources) = self.replay(&self.history[..keep])?;
        if let Some(op) = self.history.pop() {
            self.redo.push((op, self.marks.pop().unwrap_or(0)));
        }
        self.st = st;
        self.sources = sources;
        self.rev += 1;
        // The state was replayed from the history: the unrecorded writes are gone.
        self.unrecorded = false;
        Ok(())
    }

    /// Take back the last `n` operations at once (the state rebuilt once, not `n` times): one
    /// step the app made of several, as a scan run's pages.
    pub fn undo_many(&mut self, n: usize) -> Result<()> {
        let n = n.min(self.history.len());
        if n == 0 {
            return Ok(());
        }
        let keep = self.history.len() - n;
        let (st, sources) = self.replay(&self.history[..keep])?;
        let taken: Vec<(Op, u64)> = self.history.drain(keep..).zip(self.marks.drain(keep..)).rev().collect();
        self.redo.extend(taken);
        self.st = st;
        self.sources = sources;
        self.rev += 1;
        // The state was replayed from the history: the unrecorded writes are gone.
        self.unrecorded = false;
        Ok(())
    }

    pub fn redo(&mut self) -> Result<()> {
        let Some((op, mark)) = self.redo.last().cloned() else { return Ok(()) };
        let (st, sources) = self.replay_from(self.st.clone(), std::slice::from_ref(&op))?;
        self.redo.pop();
        self.history.push(op);
        self.marks.push(mark);
        self.st = st;
        self.sources = sources;
        self.rev += 1;
        Ok(())
    }

    /// Drop what could be redone (an operation taken back for good, as a redaction that didn't
    /// pass its check).
    pub fn forget_redo(&mut self) {
        self.redo.clear();
    }

    pub fn history(&self) -> &[Op] {
        &self.history
    }

    /// Names the history's state: 0 as the document was opened, else the mark of the operation
    /// last applied. A save records it as the clean point (`state_mark` again means the document
    /// is as saved), and going back to it must match exactly: undo, then a new edit, gets a mark
    /// no save was ever at.
    pub fn state_mark(&self) -> u64 {
        self.marks.last().copied().unwrap_or(0)
    }

    /// Each history entry's mark (`state_mark`): what a journal compares to tell what was undone and
    /// what added since it last wrote.
    pub fn marks(&self) -> &[u64] {
        &self.marks
    }

    /// Changes with every apply, undo and redo.
    pub fn revision(&self) -> u64 {
        self.rev
    }

    // ---- Reading through the overlay ----

    pub fn get(&self, r: Ref) -> Option<Obj> {
        if let Some(o) = self.st.objs.get(&r) {
            return Some(o.clone());
        }
        if r.is_new() {
            return None;
        }
        self.sources.get(r.src as usize)?.get(r.num, r.gn)
    }

    /// Follow references to a direct value.
    pub fn resolve(&self, o: &Obj) -> Obj {
        let mut cur = o.clone();
        for _ in 0..32 {
            match cur {
                Obj::Ref(r) => cur = self.get(r).unwrap_or(Obj::Null),
                other => return other,
            }
        }
        Obj::Null
    }

    pub fn get_dict(&self, r: Ref) -> Option<Dict> {
        match self.get(r)? {
            Obj::Dict(d) => Some(d),
            Obj::Stream(s) => Some(s.dict),
            _ => None,
        }
    }

    /// A dictionary entry with references followed.
    pub fn dget(&self, d: &Dict, k: &[u8]) -> Option<Obj> {
        d.get(k).map(|v| self.resolve(v)).filter(|v| !matches!(v, Obj::Null))
    }

    pub fn set(&mut self, r: Ref, o: Obj) {
        self.st.objs.insert(r, o);
    }

    pub fn add(&mut self, o: Obj) -> Ref {
        let r = Ref::new_obj(self.st.next);
        self.st.next += 1;
        self.st.objs.insert(r, o);
        r
    }

    /// A stream's bytes as stored, taking the data (a parallel prepare returns a value that must
    /// own in-memory bytes; a snapshot of the edits cloned only a refcount to get here).
    pub fn stream_take(&self, data: Data) -> Option<Cow<'_, [u8]>> {
        match data {
            Data::Bytes(b) => Some(Cow::Owned(b.as_ref().to_vec())),
            Data::Shared { bytes, off, len } => bytes.as_ref().as_ref().get(off..off + len).map(|s| Cow::Owned(s.to_vec())),
            Data::Source { src, num, gn } => self.sources.get(src as usize)?.raw(num, gn),
        }
    }

    /// Borrow shared in-memory/mmap stream buffers by refcount without copying their bytes.
    fn stream_buf(&self, data: Data) -> Option<StreamBuf<'_>> {
        match data {
            Data::Bytes(b) => Some(StreamBuf::Arc(b)),
            Data::Shared { bytes, off, len } => {
                let ok = bytes.as_ref().as_ref().get(off..off + len).is_some();
                ok.then_some(StreamBuf::Shared { bytes, off, len })
            }
            Data::Source { src, num, gn } => match self.sources.get(src as usize)?.raw(num, gn)? {
                Cow::Borrowed(b) => Some(StreamBuf::Borrowed(b)),
                Cow::Owned(v) => Some(StreamBuf::Owned(v)),
            },
        }
    }

    /// A stream's bytes as stored, borrowed where it can be (a write copies nothing).
    pub fn stream_raw<'a>(&'a self, data: &'a Data) -> Option<Cow<'a, [u8]>> {
        match data {
            Data::Bytes(b) => Some(Cow::Borrowed(b.as_ref())),
            Data::Shared { bytes, off, len } => bytes.as_ref().as_ref().get(*off..off + len).map(Cow::Borrowed),
            Data::Source { src, num, gn } => self.sources.get(*src as usize)?.raw(*num, *gn),
        }
    }

    /// A stream's bytes decoded (filters applied).
    pub fn stream_decoded(&self, s: &super::obj::StreamObj) -> Option<Vec<u8>> {
        match &s.data {
            Data::Source { src, num, gn } => self.sources.get(*src as usize)?.decoded(*num, *gn),
            Data::Bytes(_) | Data::Shared { .. } => {
                let b = self.stream_raw(&s.data)?;
                match s.dict.get(b"Filter") {
                    None => Some(b.into_owned()),
                    Some(Obj::Name(n)) if n == b"FlateDecode" || n == b"Fl" => inflate_bounded(&b, 1 << 31),
                    Some(Obj::Array(a)) if a.len() == 1 && matches!(a[0].as_name(), Some(b"FlateDecode") | Some(b"Fl")) => inflate_bounded(&b, 1 << 31),
                    _ => None,
                }
            }
        }
    }

    /// A stream's bytes decoded, but no more than `max_bytes`: a `/JS` or form-data stream that
    /// inflates past it is refused rather than read into memory. A source stream is decoded with
    /// hayro's own limit (`Source::decoded_bounded`); in-memory bytes go through the same bound.
    pub fn stream_decoded_bounded(&self, s: &super::obj::StreamObj, max_bytes: usize) -> Option<Vec<u8>> {
        match &s.data {
            Data::Source { src, num, gn } => self.sources.get(*src as usize)?.decoded_bounded(*num, *gn, max_bytes),
            Data::Bytes(_) | Data::Shared { .. } => {
                let b = self.stream_raw(&s.data)?;
                let flate = match s.dict.get(b"Filter") {
                    None => return (b.len() <= max_bytes).then(|| b.into_owned()),
                    Some(Obj::Name(n)) if n == b"FlateDecode" || n == b"Fl" => true,
                    Some(Obj::Array(a)) if a.len() == 1 && matches!(a[0].as_name(), Some(b"FlateDecode") | Some(b"Fl")) => true,
                    _ => false,
                };
                flate.then(|| inflate_bounded(&b, max_bytes)).flatten()
            }
        }
    }

    pub fn root(&self) -> Option<Ref> {
        self.st.root.or_else(|| self.sources.first().map(|s| s.root()))
    }

    pub fn catalog(&self) -> Option<Dict> {
        self.get_dict(self.root()?)
    }

    pub fn info_ref(&self) -> Option<Ref> {
        self.st.info.or_else(|| self.sources.first().and_then(|s| s.trailer.info))
    }

    /// The pages, in order: source page objects (a duplicated page appears twice).
    /// The document's own pages: source 0's, or those a document made from scratch (no source
    /// file: images, a scan) put in its page tree.
    fn own_pages(&self) -> &[Ref] {
        match (&self.st.base_pages, self.sources.first()) {
            (Some(p), _) => p,
            (None, Some(s)) => s.page_refs(),
            (None, None) => &[],
        }
    }

    pub fn pages(&self) -> Vec<Ref> {
        match &self.st.pages {
            Some(picks) => picks.iter().map(|p| self.source_pages(p.source)[p.page]).collect(),
            None => self.own_pages().to_vec(),
        }
    }

    pub fn page_count(&self) -> usize {
        match &self.st.pages {
            Some(p) => p.len(),
            None => self.own_pages().len(),
        }
    }

    pub fn page(&self, i: usize) -> Result<Ref> {
        let r = match &self.st.pages {
            Some(picks) => picks.get(i).and_then(|p| (p.source < self.sources.len()).then(|| self.source_pages(p.source).get(p.page).copied()).flatten()),
            None => self.own_pages().get(i).copied(),
        };
        r.ok_or_else(|| Error::page(i, self.page_count()))
    }

    /// One entry of a dictionary object (overlay first), without converting the rest.
    pub fn key(&self, r: Ref, key: &[u8]) -> Option<Obj> {
        if let Some(o) = self.st.objs.get(&r) {
            return o.as_dict()?.get(key).cloned();
        }
        if r.is_new() {
            return None;
        }
        self.sources.get(r.src as usize)?.get_key(r.num, r.gn, key)
    }

    /// A page attribute, inherited through /Parent when the page doesn't set it.
    pub fn inherited(&self, page: Ref, key: &[u8]) -> Option<Obj> {
        let mut cur = page;
        for _ in 0..64 {
            if let Some(v) = self.key(cur, key) {
                return Some(v);
            }
            cur = self.key(cur, b"Parent")?.as_ref()?;
        }
        None
    }

    /// Whether source 0's catalog and page tree, read as stored, give the pages the parser found
    /// (a damaged file's tree may be cyclic, hold non-pages or be missing; the parser recovers
    /// the pages anyway, and a rewrite must then build a fresh tree). Reads only page-tree nodes.
    pub fn page_tree_sound(&self) -> bool {
        let Some(s) = self.sources.first() else { return true };
        let root = s.root();
        if self.key(root, b"Type").and_then(|t| t.as_name().map(|n| n == b"Catalog")) != Some(true) {
            return false;
        }
        let Some(top) = self.key(root, b"Pages").and_then(|p| p.as_ref()) else { return false };
        let want = self.source_pages(0);
        let mut leaves = Vec::with_capacity(want.len());
        let mut seen = HashSet::new();
        // The root must be a tree node (not a page), and every node's /Count its pages: a tree
        // copied with wrong counts would need repairing again.
        self.key(top, b"Type").is_some_and(|t| t.as_name() == Some(b"Pages")) && self.tree_node(top, &mut leaves, &mut seen, 0, 4 * want.len() + 64).is_some() && leaves == want
    }

    /// The pages under page tree node `n`, added to `leaves`; `None` when the tree is malformed
    /// (a loop, a non-page, too deep) or a node's /Count isn't what's under it.
    fn tree_node(&self, n: Ref, leaves: &mut Vec<Ref>, seen: &mut HashSet<Ref>, depth: usize, limit: usize) -> Option<usize> {
        if depth > 64 || !seen.insert(n) || seen.len() > limit {
            return None;
        }
        match self.key(n, b"Type").and_then(|t| t.as_name().map(|x| x.to_vec())).as_deref() {
            Some(b"Page") => {
                leaves.push(n);
                Some(1)
            }
            Some(b"Pages") => {
                let Some(Obj::Array(kids)) = self.key(n, b"Kids").map(|k| self.resolve(&k)) else { return None };
                let mut under = 0;
                for k in &kids {
                    under += self.tree_node(k.as_ref()?, leaves, seen, depth + 1, limit)?;
                }
                let count = self.key(n, b"Count").map(|c| self.resolve(&c)).and_then(|c| c.as_f64())?;
                (count == under as f64).then_some(under)
            }
            _ => None,
        }
    }

    /// Signatures: signature fields that carry a value (their type their own or inherited from a
    /// parent), and a certification (/Perms /DocMDP) whose signature isn't one of those.
    pub fn signatures(&self) -> usize {
        let Some(cat) = self.catalog() else { return 0 };
        let mut n = 0;
        let mut values: HashSet<Ref> = HashSet::new();
        if let Some(Obj::Dict(af)) = self.dget(&cat, b"AcroForm") {
            let mut stack: Vec<(Obj, bool)> = self.dget(&af, b"Fields").and_then(|f| f.as_array().cloned()).unwrap_or_default().into_iter().map(|f| (f, false)).collect();
            let mut seen = HashSet::new();
            while let Some((f, parent_sig)) = stack.pop() {
                if let Obj::Ref(r) = f
                    && !seen.insert(r)
                {
                    continue;
                }
                if seen.len() > 100_000 {
                    break;
                }
                let Some(d) = self.resolve(&f).as_dict().cloned() else { continue };
                let sig = match d.name(b"FT") {
                    Some(ft) => ft == b"Sig",
                    None => parent_sig,
                };
                if sig && d.has(b"V") {
                    n += 1;
                    if let Some(Obj::Ref(v)) = d.get(b"V") {
                        values.insert(*v);
                    }
                }
                if let Some(Obj::Array(k)) = self.dget(&d, b"Kids") {
                    stack.extend(k.into_iter().map(|k| (k, sig)));
                }
            }
        }
        if let Some(Obj::Dict(perms)) = self.dget(&cat, b"Perms")
            && let Some(mdp) = perms.get(b"DocMDP")
            && !matches!(mdp, Obj::Ref(r) if values.contains(r))
        {
            n += 1;
        }
        n
    }

    // ---- Saving ----

    /// An appended update's warning, after page text edits or an image replacement: what they
    /// replaced is still in the file, where anyone can recover it.
    fn warn_appended(&self, report: &mut SaveReport) {
        if self.st.text_changed {
            report.warnings.push("the page text replaced is still in the file (appended to, not rewritten): anyone can recover it".into());
        }
        if self.st.images_changed {
            report.warnings.push("the image replaced or removed is still in the file (appended to, not rewritten): anyone can recover it".into());
        }
    }

    /// Decide incremental or rewrite, and why.
    fn decide(&self, o: &SaveOptions) -> (bool, String) {
        if o.linearize {
            return (false, "linearized".into());
        }
        if o.pdfa {
            return (false, "pdfa".into());
        }
        let base = self.sources.first();
        if !self.st.removes_data.is_empty() {
            return (false, format!("{}: an incremental update would leave the removed data in the file", self.st.removes_data.join(", ")));
        }
        // Before the signed rule: an update appended onto damage would keep the damage.
        if base.is_some_and(|b| !b.repairs().is_empty()) {
            return (false, "the file was damaged and is read repaired: it's written whole, never appended to".into());
        }
        if o.encrypt.is_some() {
            return (false, "encrypting: every object is written again".into());
        }
        if o.compress.is_some() {
            return (false, "compressing: every stream is written again".into());
        }
        let Some(base) = base else { return (false, "a new document".into()) };
        if base.trailer.encrypted {
            return (false, "the input is encrypted; the output is written decrypted".into());
        }
        if self.st.pages.is_some() || self.sources.len() > 1 {
            return (false, "the page list changed: only the kept pages are written".into());
        }
        if base.trailer.startxref.is_none() {
            return (false, "the file's cross-reference data is damaged, so nothing can be appended to it".into());
        }
        match o.mode {
            SaveMode::Rewrite => return (false, "a rewrite was asked for".into()),
            SaveMode::Incremental => return (true, "an incremental update was asked for".into()),
            SaveMode::Auto => {}
        }
        let signed = self.signatures() > 0;
        if self.st.text_changed {
            return if signed {
                (true, "the document is signed: appending keeps the signatures valid (the page text replaced stays in the file)".into())
            } else {
                (false, "page text changed: written whole, so the text replaced is gone from the file".into())
            };
        }
        if self.st.images_changed {
            return if signed {
                (true, "the document is signed: appending keeps the signatures valid (the image replaced or removed stays in the file)".into())
            } else {
                (false, "an image was replaced or removed: written whole, so the old image is gone from the file".into())
            };
        }
        if o.new_file && !signed {
            return (false, "a new file (save as): written compactly".into());
        }
        if signed {
            return (true, "the document is signed: appending keeps the signatures valid".into());
        }
        let sections = base.sections();
        let (dead, n) = super::parse::dead_bytes(base.data(), &sections);
        let share = dead as f64 / base.data().len().max(1) as f64;
        if n >= COMPACT_SECTIONS {
            return (false, format!("the file already has {n} update sections: compacted"));
        }
        if share >= COMPACT_DEAD_SHARE {
            return (false, format!("{:.0}% of the file is replaced objects from earlier updates: compacted", share * 100.0));
        }
        (true, "only the changed objects are appended".into())
    }

    /// Whether the file at `path` is still the one this document's edits are on: the source as
    /// it was opened, or the file its last save wrote (`saved_file`, its length and modified
    /// time). A file that isn't there fits (saving makes it again). Ask before writing the
    /// document's own file some other way than `save` (a redacted copy renamed over it).
    pub fn file_fits(&self, path: &Path, saved_file: Option<(u64, i128)>) -> bool {
        let ours = || saved_file.is_some_and(|(len, at)| std::fs::metadata(path).is_ok_and(|m| m.len() == len && (at == 0 || modified(&m) == at)));
        !path.exists() || same_start(path, self.sources[0].data()) || ours()
    }

    /// Save to `path` atomically. `in_place` means `path` is the base document's file.
    ///
    /// The new file is written beside `path` (an incremental update onto a copy of the file as it
    /// was opened), synced, read back (its
    /// cross-reference data must parse and give the pages the document has), and only then
    /// renamed over `path` (`durable::replace`). A crash or a kill at any moment leaves the
    /// old file or the new one, never a torn mix; a failure leaves `path` untouched.
    pub fn save(&self, path: &Path, in_place: bool, o: &SaveOptions) -> Result<SaveReport> {
        // Appended or written whole, a save over the document's own file never replaces what
        // another app wrote there since: the person chooses (save a copy, or over it, which is
        // `in_place` false).
        if in_place && !self.file_fits(path, o.saved_file) {
            return Err(changed(path));
        }
        let (incremental, reason) = self.decide(o);
        if matches!(o.mode, SaveMode::Incremental) && !incremental {
            return Err(Error::new(ErrorKind::Unsupported, format!("can't append an update: {reason}")));
        }
        let io = |e: std::io::Error| Error::new(ErrorKind::Io, format!("{}: {e}", path.display()));
        let mut report = SaveReport { reason, signatures: self.signatures(), ..Default::default() };
        super::durable::sweep(path);
        // Made new, 0600, under a random name: nothing planted beside the file is written through.
        let (tmp, f) = super::durable::create_beside(path, "save").map_err(io)?;
        let res = (|| -> Result<bool> {
            let mut f = f;
            let base_len = if incremental {
                let base = &self.sources[0];
                let len = base.data().len() as u64;
                // Appending to the file itself would leave it torn if the app died mid-write. The
                // copy is written from the file as mapped, not cloned: the new file's pages are then
                // in the page cache when it's opened again (a clone starts cold, and reopening a
                // 500-page book read its page tree from disk: 40 ms more).
                let src_path = if in_place { path.to_path_buf() } else { base.path.clone().ok_or_else(|| Error::new(ErrorKind::Io, "the input has no file to copy"))? };
                if !same_start(&src_path, base.data()) {
                    // The app kept editing after its own save: the file holds that update after
                    // these bytes, which this write supersedes. Any other file is refused.
                    let ours = o.saved_file.is_some_and(|(len, at)| {
                        std::fs::metadata(&src_path).is_ok_and(|m| m.len() == len && (at == 0 || modified(&m) == at))
                    });
                    if !ours || !begins_with(&src_path, base.data()) {
                        return Err(changed(&src_path));
                    }
                }
                f.write_all(base.data()).map_err(io)?;
                self.write_incremental(std::io::BufWriter::with_capacity(1 << 20, &mut f), len, &mut report)?;
                let end = f.metadata().map_err(io)?.len();
                report.mode = "incremental".into();
                self.warn_appended(&mut report);
                f.sync_all().map_err(io)?;
                // An empty update leaves a copy of the document as opened. Over the file itself
                // it's the document when a save before this one appended to it (undone since);
                // only a file holding just those bytes is left alone.
                if end == len && in_place && same_start(path, base.data()) {
                    drop(f);
                    return Ok(false);
                }
                (end > len).then_some(len)
            } else {
                self.write_full(std::io::BufWriter::with_capacity(1 << 20, &mut f), o, &mut report)?;
                f.sync_all().map_err(io)?;
                report.mode = "rewrite".into();
                None
            };
            // Closed before it's read back and renamed (Windows can't rename an open file).
            drop(f);
            self.check_written(&tmp, base_len, o.encrypt.as_ref().map(|e| e.user_password.as_str()))?;
            // T11-002: when no_overwrite is set, publish atomically without replacing a file that
            // appeared at path after any pre-flight existence check.
            if o.no_overwrite {
                super::durable::publish_new(&tmp, path).map_err(|e| {
                    if e.kind() == std::io::ErrorKind::AlreadyExists {
                        Error::new(ErrorKind::Io, format!("{} is there already; pick a new name", path.display()))
                    } else {
                        io(e)
                    }
                })?;
            } else {
                super::durable::replace(&tmp, path).map_err(io)?;
            }
            Ok(true)
        })();
        match res {
            Ok(true) => {}
            Ok(false) => {
                let _ = std::fs::remove_file(&tmp);
            }
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                // The writer's own errors don't name the file.
                let shown = path.display().to_string();
                return Err(if e.message.contains(&shown) { e } else { Error::new(e.kind, format!("{shown}: {}", e.message)) });
            }
        }
        report.bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        Ok(report)
    }

    /// Read back what a save wrote, before it replaces anything: the cross-reference data parses
    /// (an update's is the one at the end), and it gives the pages this document has.
    fn check_written(&self, file: &Path, appended_to: Option<u64>, password: Option<&str>) -> Result<()> {
        self.check_bytes(Arc::new(crate::util::Bytes::open(file)?), appended_to, password)
    }

    fn check_bytes(&self, bytes: Arc<crate::util::Bytes>, appended_to: Option<u64>, password: Option<&str>) -> Result<()> {
        let bad = |why: String| Error::new(ErrorKind::Io, format!("not saved: the written file {why}"));
        // With the page list unchanged, the pages the engine reads too: one that isn't an object of
        // its own, or is listed twice, isn't in `page_count`, and a save that would drop it is
        // refused.
        let unlisted = if self.st.pages.is_none() && self.sources.len() == 1 { self.sources[0].engine_pages().saturating_sub(self.source_pages(0).len()) } else { 0 };
        // A document made from nothing (images, a scan, blank pages) has no source to count its
        // pages from: the page tree the edits built is what must read back with them.
        let pages = if self.st.root.is_some() {
            Some(self.page_count())
        } else if !self.sources.is_empty() {
            Some(self.page_count() + unlisted)
        } else {
            None
        };
        let last = Source::check(bytes, password, pages).map_err(bad)?;
        if appended_to.is_some_and(|len| last < len) {
            return Err(bad("ends without the update's cross-reference data".into()));
        }
        Ok(())
    }

    /// Save into a file already open for reading and writing, in place: one another process
    /// handed over (Android's storage access framework gives a descriptor, not a path). With
    /// `holds_base` the file is the base document's: an incremental update is appended after its
    /// bytes, which stay as they were, read back, and cut off again if it doesn't read. Otherwise
    /// (a rewrite, or a new file) the whole result is made and read back in memory first, then
    /// written over the file from its start and the file cut to its length: not atomic as a rename
    /// is, so a caller keeps its recovery journal until this returns. Synced before it returns.
    ///
    /// Nothing may map `file` while this runs, this document's own sources included: a rewrite
    /// changes and may shorten it in place, and a mapping of a file changed underneath is
    /// undefined behaviour (shortened: SIGBUS). reader-ffi reads documents opened from a
    /// descriptor from private copies (`private`), never the descriptor's file itself.
    pub fn save_into(&self, file: &std::fs::File, holds_base: bool, o: &SaveOptions) -> Result<SaveReport> {
        use std::io::{Seek, SeekFrom};
        let (incremental, reason) = self.decide(o);
        if matches!(o.mode, SaveMode::Incremental) && !incremental {
            return Err(Error::new(ErrorKind::Unsupported, format!("can't append an update: {reason}")));
        }
        let io = |e: std::io::Error| Error::new(ErrorKind::Io, format!("the file: {e}"));
        let password = o.encrypt.as_ref().map(|e| e.user_password.as_str());
        let mut report = SaveReport { reason, signatures: self.signatures(), ..Default::default() };
        let mut f = file;
        if incremental && holds_base {
            let base = self.sources[0].data();
            let len = base.len() as u64;
            if !starts_with(f, base) {
                return Err(Error::new(ErrorKind::Io, "the file changed since it was opened"));
            }
            f.seek(SeekFrom::Start(len)).map_err(io)?;
            let mut w = std::io::BufWriter::with_capacity(1 << 20, f);
            self.write_incremental(&mut w, len, &mut report)?;
            w.flush().map_err(io)?;
            drop(w);
            let end = f.stream_position().map_err(io)?;
            f.set_len(end).map_err(io)?;
            f.sync_all().map_err(io)?;
            report.mode = "incremental".into();
            self.warn_appended(&mut report);
            report.bytes = end;
            if end == len {
                return Ok(report);
            }
            // Read back as written: an update that doesn't read, or can't be read, is taken off again.
            // SAFETY: read-only map of the file just written, not changed while it's read.
            #[allow(unsafe_code)]
            let back = match unsafe { memmap2::Mmap::map(file) } {
                Ok(m) => Ok(crate::util::Bytes::Mapped(m)),
                // A descriptor that can't be mapped (ENODEV from an Android document provider's): read.
                Err(_) => {
                    let mut v = Vec::with_capacity(end as usize);
                    f.seek(SeekFrom::Start(0)).and_then(|_| f.read_to_end(&mut v)).map(|_| crate::util::Bytes::Owned(v)).map_err(io)
                }
            };
            if let Err(e) = back.and_then(|b| self.check_bytes(Arc::new(b), Some(len), password)) {
                f.set_len(len).map_err(io)?;
                f.sync_all().map_err(io)?;
                return Err(e);
            }
            return Ok(report);
        }
        let mut buf = Vec::new();
        let base_len = if incremental {
            let base = self.sources[0].data();
            buf.extend_from_slice(base);
            let end = self.write_incremental(&mut buf, base.len() as u64, &mut report)?;
            report.mode = "incremental".into();
            self.warn_appended(&mut report);
            // Nothing changed appends no update: the document's bytes as they are, nothing after
            // them to check.
            (end > base.len() as u64).then_some(base.len() as u64)
        } else {
            self.write_full(&mut buf, o, &mut report)?;
            report.mode = "rewrite".into();
            None
        };
        let checked = Arc::new(crate::util::Bytes::Owned(buf));
        self.check_bytes(checked.clone(), base_len, password)?;
        let buf: &[u8] = checked.as_ref().as_ref();
        f.seek(SeekFrom::Start(0)).map_err(io)?;
        f.write_all(buf).map_err(io)?;
        f.set_len(buf.len() as u64).map_err(io)?;
        f.sync_all().map_err(io)?;
        // Read back before it counts as saved: written in place, so the document as it was is only
        // in the caller's keeping (its journal's copy) until the file holds exactly this.
        let mut back = Vec::with_capacity(buf.len());
        f.seek(SeekFrom::Start(0)).and_then(|_| f.read_to_end(&mut back)).map_err(io)?;
        if back != buf {
            return Err(Error::new(ErrorKind::Io, "not saved: the file doesn't read back as written"));
        }
        report.bytes = buf.len() as u64;
        Ok(report)
    }

    /// Write to any sink (stdout, memory, a counting sink for --dry-run).
    pub fn save_to(&self, w: impl Write, o: &SaveOptions) -> Result<SaveReport> {
        let (incremental, reason) = self.decide(o);
        if matches!(o.mode, SaveMode::Incremental) && !incremental {
            return Err(Error::new(ErrorKind::Unsupported, format!("can't append an update: {reason}")));
        }
        let mut report = SaveReport { reason, signatures: self.signatures(), ..Default::default() };
        if incremental {
            // A sink can't be appended to: copy the original first.
            let mut w = std::io::BufWriter::with_capacity(1 << 20, w);
            w.write_all(self.sources[0].data()).map_err(|e| Error::new(ErrorKind::Io, e.to_string()))?;
            let len = self.sources[0].data().len() as u64;
            report.bytes = self.write_incremental(w, len, &mut report)?;
            report.mode = "incremental".into();
            self.warn_appended(&mut report);
        } else {
            report.bytes = self.write_full(std::io::BufWriter::with_capacity(1 << 20, w), o, &mut report)?;
            report.mode = "rewrite".into();
        }
        Ok(report)
    }

    /// The update section: changed objects with their numbers, new and foreign objects
    /// reachable from them with fresh numbers. Returns the end position.
    fn write_incremental(&self, mut w: impl Write, start: u64, report: &mut SaveReport) -> Result<u64> {
        let base = &self.sources[0];
        let io = |e: std::io::Error| Error::new(ErrorKind::Io, e.to_string());
        let mut changed: Vec<Ref> = self.st.objs.keys().filter(|r| r.src == 0).copied().collect();
        // Nothing of the file changed: no update (a cross-reference section needs an entry).
        if changed.is_empty() && self.info_ref().is_none_or(|i| i.src == 0) {
            w.flush().map_err(io)?;
            return Ok(start);
        }
        let mut wr = PdfWriter::new(w, start);
        wr.raw(b"\n").map_err(io)?;
        // Above every object the file uses: a stale `/Size` below the highest object number used
        // would give a new appearance stream a number that already exists, shadowing a field.
        let next = base.trailer.size.max(base.max_object_number().saturating_add(1)).max(1);
        let mut m = IncMap { map: HashMap::new(), queue: VecDeque::new(), next };
        changed.sort();
        let info = self.info_ref();
        if let Some(i) = info {
            m.map(i);
        }
        let mut written = 0;
        for r in changed {
            let o = self.st.objs[&r].clone();
            self.emit(&mut wr, &mut m, r.num, r.gn, o, None)?;
            written += 1;
        }
        while let Some(r) = m.queue.pop_front() {
            let num = m.map[&r];
            let o = self.get(r).unwrap_or(Obj::Null);
            self.emit(&mut wr, &mut m, num, 0, o, None)?;
            written += 1;
        }
        let mut t = Dict::new();
        t.set("Root", fixed(base.root().num, base.root().gn));
        if let Some(i) = info {
            let (n, g) = m.map(i).unwrap_or((i.num, i.gn));
            t.set("Info", fixed(n, g));
        }
        if let Some(id) = &base.trailer.id
            && let Some(first) = id.first()
        {
            t.set("ID", Obj::Array(vec![Obj::Str(first.clone()), Obj::Str(random_id()?)]));
        }
        t.set("Prev", Obj::Int(base.trailer.startxref.unwrap_or(0) as i64));
        let next = m.next;
        let (end, mut w) = wr.finish(next, t, base.trailer.xref_stream, None).map_err(io)?;
        w.flush().map_err(io)?;
        drop(w);
        report.objects = written;
        report.ref_map = std::mem::take(&mut m.map).into_iter().map(|(r, n)| (r, (n, 0))).collect();
        Ok(end)
    }

    /// Serialise one object (stream data from wherever it lives) with references through `m`.
    fn emit<W: Write>(&self, wr: &mut PdfWriter<W>, m: &mut dyn RefMap, num: u32, gn: u16, o: Obj, crypt: Option<&Encryptor>) -> Result<()> {
        let io = |e: std::io::Error| Error::new(ErrorKind::Io, e.to_string());
        match o {
            Obj::Stream(s) => {
                let s = *s;
                let data = self.stream_raw(&s.data).unwrap_or(Cow::Borrowed(&[]));
                let data: Cow<[u8]> = match crypt {
                    Some(c) => Cow::Owned(c.encrypt(&data)),
                    None => data,
                };
                let mut d = s.dict;
                strip_crypt_filter(&mut d);
                let mut em = Enc { inner: m, crypt };
                let dict = stream_dict_bytes(&d, &mut em, data.len());
                wr.stream(num, gn, &dict, &data).map_err(io)
            }
            other => {
                let mut b = Vec::with_capacity(64);
                let mut em = Enc { inner: m, crypt };
                write_obj(&mut b, &other, &mut em);
                wr.object(num, gn, b, false).map_err(io)
            }
        }
    }

    /// Every reachable object, renumbered from 1 and streamed in breadth-first order.
    fn write_full(&self, w: impl Write, o: &SaveOptions, report: &mut SaveReport) -> Result<u64> {
        let io = |e: std::io::Error| Error::new(ErrorKind::Io, e.to_string());
        if o.pdfa && o.encrypt.is_some() {
            return Err(Error::new(ErrorKind::Unsupported, "PDF/A cannot be encrypted"));
        }
        if o.linearize {
            return self.write_linearized(w, o, report);
        }
        // The page list changed: a save-time overlay holds the new catalog and page tree.
        // A new page list, or a damaged page tree: a save-time overlay with a fresh catalog and tree.
        // A catalog the edits made (images to PDF, a print job) is written as it is: such an edit
        // builds its own page tree, since page reassembly is skipped.
        let plan = if self.st.root.is_none() && (self.st.pages.is_some() || self.sources.len() > 1 || !self.page_tree_sound()) { Some(crate::edit::assemble::plan(self)?) } else { None };
        if let Some(p) = &plan {
            report.warnings = p.warnings.clone();
        }
        let none_objs: HashMap<Ref, Obj> = HashMap::new();
        let none_refs: HashSet<Ref> = HashSet::new();
        let (extra, drop, pages, clamp, root, info) = match &plan {
            Some(p) => (&p.objs, &p.drop, &p.pages, p.clamp, p.root, p.info),
            None => (&none_objs, &none_refs, &none_refs, None, self.root().ok_or_else(|| Error::new(ErrorKind::InvalidPdf, "no catalog"))?, self.info_ref()),
        };
        let fetch = |r: Ref| -> Option<Obj> { extra.get(&r).cloned().or_else(|| self.get(r)) };
        let base = self.sources.first();
        // A new document's ID: random, or the save fails.
        let id0: Vec<u8> = match base.and_then(|b| b.trailer.id.as_ref()).and_then(|i| i.first().cloned()) {
            Some(id) => id,
            None => random_id()?,
        };
        let crypt = o.encrypt.as_ref().map(Encryptor::new).transpose()?;
        let mut version = self.sources.iter().map(|s| s.version()).max().unwrap_or_else(|| "1.7".into());
        if o.pdfa && version.as_str() < "1.7" {
            version = "1.7".into();
        }
        if let Some(c) = &crypt
            && version.as_str() < c.min_version()
        {
            version = c.min_version().into();
        }
        let packing = o.object_streams.unwrap_or_else(|| o.compress.is_some() || base.is_some_and(|b| b.trailer.xref_stream));
        if packing && version.as_str() < "1.5" {
            version = "1.5".into();
        }
        // Identical streams, found before writing so every reference can point at one copy.
        let dupes = match &o.compress {
            Some(c) if c.dedupe => self.find_duplicates(root, info, &fetch, drop),
            _ => HashMap::new(),
        };
        report.duplicates_merged = o.compress.as_ref().map(|_| dupes.len());
        // The XMP of each object is Flate-compressed like any other stream; the catalog's stays as
        // it is, so a tool that reads a file's metadata without parsing the PDF still finds it, and
        // none is touched where a filter would break the file (metadata_must_stay_plain).
        let doc_xmp = fetch(root).as_ref().and_then(|o| o.as_dict()).and_then(|d| d.get(b"Metadata")).and_then(|m| m.as_ref());
        let compress_metadata = !o.pdfa && !metadata_must_stay_plain(self, o, doc_xmp, &fetch);
        let mut wr = PdfWriter::new(w, 0);
        wr.object_streams = packing;
        wr.level = o.compress.as_ref().map_or(6, |c| c.level.clamp(1, 9));
        wr.header(&version).map_err(io)?;
        let mut m = FullMap { map: HashMap::new(), queue: VecDeque::new(), next: 1, drop, pages, clamp, dupes: &dupes };
        let root_n = m.map(root).expect("root");
        let info_n = info.and_then(|i| m.map(i));
        let mut written = 0usize;
        let recompressed = std::sync::atomic::AtomicUsize::new(0);
        let mut since_release = 0usize;
        // Batch size adapts to how much stream data a batch copies (decrypted, recompressed).
        let copies = o.compress.is_some() || crypt.is_some() || base.is_some_and(|b| b.trailer.encrypted);
        let mut per = if copies { 32usize } else { 512 };
        while !m.queue.is_empty() {
            let batch: Vec<Ref> = m.queue.drain(..m.queue.len().min(per)).collect();
            // Reading, (re)compressing and encrypting stream data run in parallel; numbering and
            // writing stay in order. Without `threads` (the browser) the same runs in this thread.
            #[cfg(feature = "threads")]
            let items = batch.par_iter();
            #[cfg(not(feature = "threads"))]
            let items = batch.iter();
            let prepared: Vec<Prepared> = items
                .map(|&r| {
                    let Some(obj) = fetch(r) else { return Prepared::Missing };
                    match obj {
                        Obj::Stream(s) => {
                            let mut d = s.dict;
                            strip_crypt_filter(&mut d);
                            let data = self.stream_buf(s.data.clone()).unwrap_or(StreamBuf::Borrowed(&[]));
                            if let (Data::Source { src, .. }, Some(b)) = (&s.data, data.borrowed()) {
                                self.sources[*src as usize].will_need(b);
                            }
                            if let Some(c) = &o.compress
                                && c.recompress
                                && let Some(packed) = recompress(&mut d, data.as_slice(), c.level, compress_metadata && Some(r) != doc_xmp, &fetch)
                            {
                                recompressed.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                if !d.has(b"Filter") {
                                    d.set("Filter", Obj::name(b"FlateDecode"));
                                }
                                if let (Data::Source { src, .. }, Some(b)) = (&s.data, data.borrowed()) {
                                    // The original was only read to recompress it.
                                    self.sources[*src as usize].release(b);
                                }
                                return encrypt_prepared(Prepared::Stream(d, StreamBuf::Owned(packed), None), crypt.as_ref(), o, self);
                            }
                            let src = if let Data::Source { src, .. } = s.data { Some(src) } else { None };
                            encrypt_prepared(Prepared::Stream(d, data, src), crypt.as_ref(), o, self)
                        }
                        other => Prepared::Plain(other),
                    }
                })
                .collect();
            let copied: usize = prepared.iter().map(|p| if let Prepared::Stream(_, buf, _) = p { buf.owned_len() } else { 0 }).sum();
            per = if copied > 16 << 20 { (per / 2).max(8) } else { (per * 2).min(512) };
            for (r, p) in batch.into_iter().zip(prepared) {
                let num = m.map[&r];
                written += 1;
                match p {
                    Prepared::Missing => wr.object(num, 0, b"null".to_vec(), true).map_err(io)?,
                    Prepared::Plain(obj) => {
                        let mut b = Vec::with_capacity(64);
                        // Inside an object stream strings aren't encrypted one by one (the
                        // whole stream is).
                        let mut em = Enc { inner: &mut m, crypt: if packing { None } else { crypt.as_ref() } };
                        write_obj(&mut b, &obj, &mut em);
                        wr.object(num, 0, b, true).map_err(io)?;
                    }
                    Prepared::Stream(d, data, src) => {
                        let slice = data.as_slice();
                        let mut em = Enc { inner: &mut m, crypt: crypt.as_ref() };
                        let dict = stream_dict_bytes(&d, &mut em, slice.len());
                        wr.stream(num, 0, &dict, slice).map_err(io)?;
                        if let (Some(src), Some(b)) = (src, data.borrowed()) {
                            self.sources[src as usize].release(b);
                        }
                        since_release += slice.len();
                    }
                }
            }
            if since_release > 32 << 20 {
                since_release = 0;
                for s in &self.sources {
                    s.release_all();
                }
            }
        }
        report.objects = written;
        report.streams_recompressed = o.compress.as_ref().map(|_| recompressed.into_inner());
        report.ref_map = std::mem::take(&mut m.map).into_iter().map(|(r, n)| (r, (n, 0))).collect();
        let mut t = Dict::new();
        t.set("Root", fixed(root_n.0, 0));
        if let Some((n, _)) = info_n {
            t.set("Info", fixed(n, 0));
        }
        let mut next = m.next;
        if let Some(c) = &crypt {
            let mut b = Vec::new();
            write_obj(&mut b, &Obj::Dict(c.dict().clone()), &mut super::obj::Identity);
            wr.object(next, 0, b, false).map_err(io)?;
            t.set("Encrypt", fixed(next, 0));
            next += 1;
        }
        t.set("ID", Obj::Array(vec![Obj::Str(id0), Obj::Str(random_id()?)]));
        let (end, mut w) = wr.finish(next, t, packing, crypt.as_ref()).map_err(io)?;
        w.flush().map_err(io)?;
        Ok(end)
    }

    /// Fast Web View linearization (ISO 32000-2 Annex F): a two-pass writer over one buffer.
    /// Object 1 is the linearization dictionary, followed by the first-page xref and trailer,
    /// the first-page objects (catalog, page 1 and what page 1 reaches), the primary hint stream,
    /// the remaining objects, and the main xref and trailer. Ten-digit placeholders are patched in
    /// place after everything is laid out, so no byte shifts can occur.
    fn write_linearized(&self, mut w: impl Write, o: &SaveOptions, report: &mut SaveReport) -> Result<u64> {
        let io = |e: std::io::Error| Error::new(ErrorKind::Io, e.to_string());
        if o.pdfa && o.encrypt.is_some() {
            return Err(Error::new(ErrorKind::Unsupported, "PDF/A cannot be encrypted"));
        }
        let plan = if self.st.root.is_none() && (self.st.pages.is_some() || self.sources.len() > 1 || !self.page_tree_sound()) { Some(crate::edit::assemble::plan(self)?) } else { None };
        if let Some(p) = &plan {
            report.warnings = p.warnings.clone();
        }
        let none_objs: HashMap<Ref, Obj> = HashMap::new();
        let none_refs: HashSet<Ref> = HashSet::new();
        let (extra, drop, pages, clamp, root, info) = match &plan {
            Some(p) => (&p.objs, &p.drop, &p.pages, p.clamp, p.root, p.info),
            None => (&none_objs, &none_refs, &none_refs, None, self.root().ok_or_else(|| Error::new(ErrorKind::InvalidPdf, "no catalog"))?, self.info_ref()),
        };
        let fetch = |r: Ref| -> Option<Obj> { extra.get(&r).cloned().or_else(|| self.get(r)) };
        let base = self.sources.first();
        let id0: Vec<u8> = match base.and_then(|b| b.trailer.id.as_ref()).and_then(|i| i.first().cloned()) {
            Some(id) => id,
            None => random_id()?,
        };
        let id1 = random_id()?;
        let crypt = o.encrypt.as_ref().map(Encryptor::new).transpose()?;
        let mut version = self.sources.iter().map(|s| s.version()).max().unwrap_or_else(|| "1.7".into());
        if o.pdfa && version.as_str() < "1.7" {
            version = "1.7".into();
        }
        if let Some(c) = &crypt
            && version.as_str() < c.min_version()
        {
            version = c.min_version().into();
        }
        let dupes = match &o.compress {
            Some(c) if c.dedupe => self.find_duplicates(root, info, &fetch, drop),
            _ => HashMap::new(),
        };
        report.duplicates_merged = o.compress.as_ref().map(|_| dupes.len());
        let doc_xmp = fetch(root).as_ref().and_then(|o| o.as_dict()).and_then(|d| d.get(b"Metadata")).and_then(|m| m.as_ref());
        let compress_metadata = !o.pdfa && !metadata_must_stay_plain(self, o, doc_xmp, &fetch);

        // Canonical targets after dropped/clamped references and stream deduplication.
        let canon = |r: Ref| -> Option<Ref> {
            let r = if drop.contains(&r) {
                if !pages.contains(&r) {
                    return None;
                }
                clamp?
            } else {
                *dupes.get(&r).unwrap_or(&r)
            };
            Some(r)
        };

        let doc_pages = self.pages();
        let page_count = doc_pages.len();
        if page_count == 0 {
            return Err(Error::new(ErrorKind::InvalidPdf, "cannot linearize a document with no pages"));
        }
        let page1_ref = doc_pages[0];
        let page1 = canon(page1_ref).unwrap_or(page1_ref);
        let root_c = canon(root).unwrap_or(root);
        let doc_page_set: HashSet<Ref> = doc_pages.iter().filter_map(|&p| canon(p)).collect();

        // First-page objects: catalog, page 1, and what page 1 reaches without the page tree or
        // its sibling pages. Catalog is first so object numbers 2.. and page 1's group are
        // contiguous.
        let mut first_refs: Vec<Ref> = Vec::new();
        let mut first_seen: HashSet<Ref> = HashSet::new();
        if first_seen.insert(root_c) {
            first_refs.push(root_c);
        }
        if first_seen.insert(page1) {
            first_refs.push(page1);
        }
        let mut first_queue: VecDeque<Ref> = VecDeque::from([page1]);
        while let Some(r) = first_queue.pop_front() {
            let Some(obj) = fetch(r) else { continue };
            let is_page = doc_page_set.contains(&r) || obj.as_dict().is_some_and(|d| d.name(b"Type") == Some(b"Page"));
            let mut refs = Vec::new();
            lin_refs(&obj, is_page, &mut refs);
            for raw in refs {
                let Some(c) = canon(raw) else { continue };
                if first_seen.contains(&c) {
                    continue;
                }
                if c != page1 && doc_page_set.contains(&c) {
                    continue;
                }
                if let Some(co) = fetch(c)
                    && co.as_dict().is_some_and(|d| d.name(b"Type") == Some(b"Pages"))
                {
                    continue;
                }
                first_seen.insert(c);
                first_refs.push(c);
                first_queue.push_back(c);
            }
        }

        let mut num_map: HashMap<Ref, u32> = HashMap::new();
        let mut next = 2u32;
        for &r in &first_refs {
            num_map.insert(r, next);
            next += 1;
        }
        let page1_num = *num_map.get(&page1).ok_or_else(|| Error::new(ErrorKind::InvalidPdf, "page 1 is not in the first page section"))?;
        let hint_num = next;
        next += 1;

        // Remaining reachable objects, numbered after the hint stream object.
        let info_c = info.and_then(canon);
        let mut queue: VecDeque<Ref> = VecDeque::new();
        for &r in &first_refs {
            queue.push_back(r);
        }
        let mut expanded: HashSet<Ref> = HashSet::new();
        let mut main_refs: Vec<(u32, Ref)> = Vec::new();
        let mut pending_info = info_c;
        loop {
            while let Some(r) = queue.pop_front() {
                if !expanded.insert(r) {
                    continue;
                }
                if let std::collections::hash_map::Entry::Vacant(e) = num_map.entry(r) {
                    let n = next;
                    next += 1;
                    e.insert(n);
                    main_refs.push((n, r));
                }
                let Some(obj) = fetch(r) else { continue };
                let mut refs = Vec::new();
                lin_refs(&obj, false, &mut refs);
                for raw in refs {
                    if let Some(c) = canon(raw)
                        && !expanded.contains(&c)
                    {
                        queue.push_back(c);
                    }
                }
            }
            // Info goes after the document's other remaining objects, just before Encrypt.
            match pending_info.take() {
                Some(i) if !expanded.contains(&i) => queue.push_back(i),
                _ => break,
            }
        }
        let mut encrypt_num: Option<u32> = None;
        if crypt.is_some() {
            encrypt_num = Some(next);
            next += 1;
        }
        let size = next;
        let root_num = *num_map.get(&root_c).expect("root");
        let info_num = info_c.and_then(|i| num_map.get(&i).copied());
        let page_nums: Vec<u32> = doc_pages.iter().filter_map(|&p| canon(p).and_then(|c| num_map.get(&c).copied())).collect();
        if page_nums.len() != page_count {
            return Err(Error::new(ErrorKind::InvalidPdf, "a page is not in the linearized file"));
        }

        // Hint table sizes are fixed by the fixed-width fields below, independent of the offset
        // values patched into the tables later.
        let page1_objects = first_refs.len().saturating_sub(1);
        let max_delta_objects = page1_objects.saturating_sub(1);
        let bits_objects = if max_delta_objects == 0 {
            1u32
        } else {
            let b = 64 - max_delta_objects.leading_zeros();
            if b > 32 {
                return Err(Error::new(ErrorKind::Unsupported, "too many first-page objects to linearize"));
            }
            b
        };
        let align_bytes = |bits: u64| bits.div_ceil(8);
        let n = page_count as u64;
        let item1_bytes = align_bytes(n * bits_objects as u64);
        let item2_bytes = align_bytes(n * 32);
        let item3_bytes = align_bytes(n);
        let item6_bytes = align_bytes(n);
        let item7_bytes = align_bytes(n);
        let page_table_len = 36 + item1_bytes + item2_bytes + item3_bytes + item6_bytes + item7_bytes;
        let shared_offset = page_table_len;
        if shared_offset > u32::MAX as u64 {
            return Err(Error::new(ErrorKind::Unsupported, "the hint table is too large to linearize"));
        }
        let shared_table_len = 24 + 4 * page1_objects as u64 + align_bytes(page1_objects as u64);
        let hint_data_len = shared_offset + shared_table_len;
        let hint_prefix = format!("{hint_num} 0 obj\n<< /Length {hint_data_len} /S {shared_offset} >>\nstream\n");
        let hint_suffix = b"\nendstream\nendobj\n";
        let hint_len = hint_prefix.len() as u64 + hint_data_len + hint_suffix.len() as u64;

        let mut buf: Vec<u8> = Vec::with_capacity((hint_len + 1024) as usize);
        buf.extend_from_slice(format!("%PDF-{version}\n%\u{e2}\u{e3}\u{cf}\u{d3}\n").as_bytes());
        let mut offsets = vec![0u64; size as usize];
        offsets[1] = buf.len() as u64;
        buf.extend_from_slice(b"1 0 obj\n<< /Linearized 1 /L ");
        let pos_len = push_dec10(&mut buf);
        buf.extend_from_slice(b" /H [ ");
        let pos_hint_off = push_dec10(&mut buf);
        buf.push(b' ');
        let pos_hint_len = push_dec10(&mut buf);
        buf.extend_from_slice(format!(" ] /O {page1_num} /E ").as_bytes());
        let pos_end = push_dec10(&mut buf);
        buf.extend_from_slice(format!(" /N {page_count} /T ").as_bytes());
        let pos_main = push_dec10(&mut buf);
        buf.extend_from_slice(b" >>\nendobj\n");

        let first_xref_off = buf.len() as u64;
        buf.extend_from_slice(format!("xref\n0 {}\n", hint_num + 1).as_bytes());
        buf.extend_from_slice(b"0000000000 65535 f\r\n");
        let mut first_xref_pos = vec![0usize; (hint_num + 1) as usize];
        for num in 1..=hint_num {
            first_xref_pos[num as usize] = buf.len();
            buf.extend_from_slice(b"0000000000 00000 n\r\n");
        }
        buf.extend_from_slice(format!("trailer\n<< /Size {size} /Root {root_num} 0 R").as_bytes());
        if let Some(n) = info_num {
            buf.extend_from_slice(format!(" /Info {n} 0 R").as_bytes());
        }
        if let Some(en) = encrypt_num {
            buf.extend_from_slice(format!(" /Encrypt {en} 0 R").as_bytes());
        }
        buf.extend_from_slice(format!(" /ID [<{}><{}>] /Prev ", hex_id(&id0), hex_id(&id1)).as_bytes());
        let pos_prev = push_dec10(&mut buf);
        buf.extend_from_slice(b" >>\nstartxref\n0\n%%EOF\n");

        let recompressed = std::sync::atomic::AtomicUsize::new(0);
        let mut lmap = LinRefMap { nums: &num_map, drop, pages, clamp, dupes: &dupes };
        for (i, &r) in first_refs.iter().enumerate() {
            let num = 2 + i as u32;
            offsets[num as usize] = buf.len() as u64;
            emit_lin_object(self, &mut buf, num, r, &fetch, &mut lmap, crypt.as_ref(), o, compress_metadata, doc_xmp, &recompressed)?;
        }
        let end_page1 = buf.len() as u64;
        let hint_off = buf.len() as u64;
        offsets[hint_num as usize] = hint_off;
        let hint_end = buf.len() + hint_len as usize;
        buf.resize(hint_end, 0);

        for &(num, r) in &main_refs {
            offsets[num as usize] = buf.len() as u64;
            emit_lin_object(self, &mut buf, num, r, &fetch, &mut lmap, crypt.as_ref(), o, compress_metadata, doc_xmp, &recompressed)?;
        }
        if let (Some(c), Some(en)) = (crypt.as_ref(), encrypt_num) {
            offsets[en as usize] = buf.len() as u64;
            let mut b = Vec::new();
            write_obj(&mut b, &Obj::Dict(c.dict().clone()), &mut super::obj::Identity);
            buf.extend_from_slice(format!("{en} 0 obj\n").as_bytes());
            buf.extend_from_slice(&b);
            buf.extend_from_slice(b"\nendobj\n");
        }
        let main_xref = buf.len() as u64;
        let main_start = hint_num + 1;
        let main_count = size.saturating_sub(main_start);
        if main_count == 0 {
            buf.extend_from_slice(b"xref\n0 1\n0000000000 65535 f\r\n");
        } else {
            buf.extend_from_slice(format!("xref\n{main_start} {main_count}\n").as_bytes());
            for num in main_start..size {
                let off = offsets[num as usize];
                if off > 9_999_999_999 {
                    return Err(Error::new(ErrorKind::Unsupported, "the file is too large for a classic cross-reference table"));
                }
                buf.extend_from_slice(format!("{off:010} 00000 n\r\n").as_bytes());
            }
        }
        buf.extend_from_slice(format!("trailer\n<< /Size {size} /Root {root_num} 0 R").as_bytes());
        if let Some(n) = info_num {
            buf.extend_from_slice(format!(" /Info {n} 0 R").as_bytes());
        }
        if let Some(en) = encrypt_num {
            buf.extend_from_slice(format!(" /Encrypt {en} 0 R").as_bytes());
        }
        buf.extend_from_slice(format!(" /ID [<{}><{}>] >>\nstartxref\n{first_xref_off}\n%%EOF\n", hex_id(&id0), hex_id(&id1)).as_bytes());

        // Fill in the reserved hint stream now that every offset and length is known.
        let page1_off = offsets[page1_num as usize];
        let mut page_lengths: Vec<u64> = Vec::with_capacity(page_count);
        page_lengths.push(end_page1.saturating_sub(page1_off).max(1));
        for i in 1..page_count {
            let start = offsets[page_nums[i] as usize];
            let end = if i + 1 < page_count { offsets[page_nums[i + 1] as usize] } else { main_xref };
            page_lengths.push(end.saturating_sub(start).max(1));
        }
        let min_page_length = page_lengths.iter().copied().min().unwrap_or(1).max(1);
        let mut shared_lengths: Vec<u64> = Vec::with_capacity(page1_objects);
        for j in 1..first_refs.len() {
            let num = 2 + j as u32;
            let start = offsets[num as usize];
            let end = if j + 1 < first_refs.len() { offsets[(num + 1) as usize] } else { end_page1 };
            shared_lengths.push(end.saturating_sub(start).max(1));
        }
        let min_shared_length = shared_lengths.iter().copied().min().unwrap_or(1).max(1);
        let first_shared_obj = main_refs.first().map(|&(num, _)| num).unwrap_or(page1_num);
        let first_main_off = main_refs.first().map(|&(num, _)| offsets[num as usize]).unwrap_or(page1_off);
        let first_shared_offset = lin_virtual(first_main_off, hint_off, hint_len);
        let first_page_offset = lin_virtual(page1_off, hint_off, hint_len);

        // Page offset hint table (Annex F.4, Table F.3/F.4), bit-packed most significant bit
        // first with byte alignment after each column.
        let mut pb = BitWriter::new();
        pb.push_bits(1, 32);
        pb.push_bits(first_page_offset, 32);
        pb.push_bits(bits_objects as u64, 16);
        pb.push_bits(min_page_length, 32);
        pb.push_bits(32, 16);
        pb.push_bits(0, 32);
        pb.push_bits(1, 16);
        pb.push_bits(0, 32);
        pb.push_bits(1, 16);
        pb.push_bits(1, 16);
        pb.push_bits(1, 16);
        pb.push_bits(1, 16);
        pb.push_bits(2, 16);
        for i in 0..page_count {
            let count = if i == 0 { page1_objects as u64 } else { 1 };
            pb.push_bits(count - 1, bits_objects);
        }
        pb.align();
        for &len in &page_lengths {
            if len - min_page_length > u32::MAX as u64 {
                return Err(Error::new(ErrorKind::Unsupported, "a page is too large to linearize"));
            }
            pb.push_bits(len - min_page_length, 32);
        }
        pb.align();
        for _ in 0..page_count {
            pb.push_bits(0, 1);
        }
        pb.align();
        pb.align();
        pb.align();
        for _ in 0..page_count {
            pb.push_bits(0, 1);
        }
        pb.align();
        for _ in 0..page_count {
            pb.push_bits(0, 1);
        }
        pb.align();
        let page_bytes = pb.into_bytes();

        // Shared object hint table (Table F.5/F.6): first-page objects, each its own group, no
        // signatures and one object per group.
        let mut sb = BitWriter::new();
        sb.push_bits(first_shared_obj as u64, 32);
        sb.push_bits(first_shared_offset, 32);
        sb.push_bits(page1_objects as u64, 32);
        sb.push_bits(page1_objects as u64, 32);
        sb.push_bits(0, 16);
        sb.push_bits(min_shared_length, 32);
        sb.push_bits(32, 16);
        for &len in &shared_lengths {
            if len - min_shared_length > u32::MAX as u64 {
                return Err(Error::new(ErrorKind::Unsupported, "a first-page object is too large to linearize"));
            }
            sb.push_bits(len - min_shared_length, 32);
        }
        sb.align();
        for _ in 0..page1_objects {
            sb.push_bits(0, 1);
        }
        sb.align();
        sb.align();
        let shared_bytes = sb.into_bytes();

        if page_bytes.len() as u64 != shared_offset || shared_bytes.len() as u64 != shared_table_len || page_bytes.len() + shared_bytes.len() != hint_data_len as usize {
            return Err(Error::new(ErrorKind::Io, "linearization hint table size mismatch"));
        }
        let mut hint_obj = Vec::with_capacity(hint_len as usize);
        hint_obj.extend_from_slice(hint_prefix.as_bytes());
        hint_obj.extend_from_slice(&page_bytes);
        hint_obj.extend_from_slice(&shared_bytes);
        hint_obj.extend_from_slice(hint_suffix);
        if hint_obj.len() as u64 != hint_len {
            return Err(Error::new(ErrorKind::Io, "linearization hint stream size mismatch"));
        }
        buf[hint_off as usize..hint_off as usize + hint_len as usize].copy_from_slice(&hint_obj);

        let file_len = buf.len() as u64;
        patch_dec10(&mut buf, pos_len, file_len)?;
        patch_dec10(&mut buf, pos_hint_off, hint_off)?;
        patch_dec10(&mut buf, pos_hint_len, hint_len)?;
        patch_dec10(&mut buf, pos_end, end_page1)?;
        patch_dec10(&mut buf, pos_main, main_xref)?;
        patch_dec10(&mut buf, pos_prev, main_xref)?;
        for num in 1..=hint_num {
            patch_dec10(&mut buf, first_xref_pos[num as usize], offsets[num as usize])?;
        }
        if buf.len() as u64 != file_len {
            return Err(Error::new(ErrorKind::Io, "linearization size changed while patching"));
        }
        report.objects = first_refs.len() + main_refs.len();
        report.streams_recompressed = o.compress.as_ref().map(|_| recompressed.load(std::sync::atomic::Ordering::Relaxed));
        report.ref_map = num_map.iter().map(|(&r, &n)| (r, (n, 0))).collect();
        w.write_all(&buf).map_err(io)?;
        w.flush().map_err(io)?;
        Ok(file_len)
    }

    /// Streams with the same dictionary and data, reachable from `root`: duplicate -> first.
    fn find_duplicates(&self, root: Ref, info: Option<Ref>, fetch: &(dyn Fn(Ref) -> Option<Obj> + Sync), drop: &HashSet<Ref>) -> HashMap<Ref, Ref> {
        let mut seen = HashSet::new();
        let mut queue: VecDeque<Ref> = VecDeque::from([root]);
        queue.extend(info);
        let mut streams = Vec::new();
        while let Some(r) = queue.pop_front() {
            if drop.contains(&r) || !seen.insert(r) {
                continue;
            }
            self.relax(seen.len());
            let Some(o) = fetch(r) else { continue };
            if matches!(o, Obj::Stream(_)) {
                streams.push(r);
            }
            let mut refs = Vec::new();
            o.refs(&mut refs);
            queue.extend(refs.into_iter().filter(|x| !seen.contains(x)));
        }
        let keyed: Vec<(Ref, u64, u64, usize)> = streams
            .chunks(256)
            .flat_map(|chunk| {
                #[cfg(feature = "threads")]
                let v: Vec<_> = chunk.par_iter().filter_map(|&r| self.stream_key(r, fetch)).collect();
                #[cfg(not(feature = "threads"))]
                let v: Vec<_> = chunk.iter().filter_map(|&r| self.stream_key(r, fetch)).collect();
                self.relax(127);
                v
            })
            .collect();
        let mut buckets: HashMap<(u64, u64, usize), Vec<Ref>> = HashMap::new();
        let mut out = HashMap::new();
        for (r, h1, h2, len) in keyed {
            let entry = buckets.entry((h1, h2, len)).or_default();
            if let Some(&f) = entry.iter().find(|&&f| self.streams_equal(f, r, fetch)) {
                out.insert(r, f);
            } else {
                entry.push(r);
            }
        }
        out
    }

    /// Exact structural equality of two streams (dictionary including `Ref::src`, minus `/Length`,
    /// and raw stream bytes), confirming hash matches before deduplication merges them.
    fn streams_equal(&self, a: Ref, b: Ref, fetch: &(dyn Fn(Ref) -> Option<Obj> + Sync)) -> bool {
        let (Some(Obj::Stream(sa)), Some(Obj::Stream(sb))) = (fetch(a), fetch(b)) else {
            return false;
        };
        let mut da = Vec::new();
        let mut db = Vec::new();
        write_dict_with_src(&mut da, &sa.dict, &[b"Length"]);
        write_dict_with_src(&mut db, &sb.dict, &[b"Length"]);
        if da != db {
            return false;
        }
        let (Some(ba), Some(bb)) = (self.stream_raw(&sa.data), self.stream_raw(&sb.data)) else {
            return false;
        };
        let eq = ba.as_ref() == bb.as_ref();
        if let (Data::Source { src, .. }, Cow::Borrowed(s)) = (&sa.data, &ba) {
            self.sources[*src as usize].release(s);
        }
        if let (Data::Source { src, .. }, Cow::Borrowed(s)) = (&sb.data, &bb) {
            self.sources[*src as usize].release(s);
        }
        eq
    }

    /// A stream's identity for deduplication: two hashes of its dictionary (with `Ref::src`) and
    /// data, and its length.
    fn stream_key(&self, r: Ref, fetch: &(dyn Fn(Ref) -> Option<Obj> + Sync)) -> Option<(Ref, u64, u64, usize)> {
        let Obj::Stream(s) = fetch(r)? else { return None };
        if s.dict.is_type(b"XRef") || s.dict.is_type(b"ObjStm") {
            return None;
        }
        let data = self.stream_raw(&s.data)?;
        let mut db = Vec::new();
        write_dict_with_src(&mut db, &s.dict, &[b"Length"]);
        let h1 = {
            let mut h = rustc_hash::FxHasher::default();
            std::hash::Hasher::write(&mut h, &db);
            std::hash::Hasher::write(&mut h, &data);
            std::hash::Hasher::finish(&h)
        };
        let h2 = {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            std::hash::Hasher::write(&mut h, &data);
            std::hash::Hasher::write(&mut h, &db);
            std::hash::Hasher::finish(&h)
        };
        if let (Data::Source { src, .. }, Cow::Borrowed(b)) = (&s.data, &data) {
            self.sources[*src as usize].release(b);
        }
        Some((r, h1, h2, data.len()))
    }

    /// The document as bytes (small documents and previews; files should use `save`).
    pub fn to_bytes(&self, o: &SaveOptions) -> Result<Vec<u8>> {
        let mut v = Vec::new();
        self.save_to(&mut v, o)?;
        Ok(v)
    }
}

/// Reject an object when a dropped reference has no clamp target; otherwise resolve through the
/// dropped set and stream deduplication to the object number assigned by the linearized writer.
struct LinRefMap<'a> {
    nums: &'a HashMap<Ref, u32>,
    drop: &'a HashSet<Ref>,
    pages: &'a HashSet<Ref>,
    clamp: Option<Ref>,
    dupes: &'a HashMap<Ref, Ref>,
}

impl RefMap for LinRefMap<'_> {
    fn map(&mut self, r: Ref) -> Option<(u32, u16)> {
        let r = if self.drop.contains(&r) {
            if !self.pages.contains(&r) {
                return None;
            }
            self.clamp?
        } else {
            *self.dupes.get(&r).unwrap_or(&r)
        };
        self.nums.get(&r).map(|&n| (n, 0))
    }
}

fn lin_refs(o: &Obj, skip_parent: bool, out: &mut Vec<Ref>) {
    match o {
        Obj::Ref(r) => out.push(*r),
        Obj::Array(a) => a.iter().for_each(|x| lin_refs(x, false, out)),
        Obj::Dict(d) => lin_dict_refs(d, skip_parent, out),
        Obj::Stream(s) => lin_dict_refs(&s.dict, skip_parent, out),
        _ => {}
    }
}

fn lin_dict_refs(d: &Dict, skip_parent: bool, out: &mut Vec<Ref>) {
    for (k, v) in &d.0 {
        if skip_parent && k.as_slice() == b"Parent" {
            continue;
        }
        lin_refs(v, false, out);
    }
}

/// Serialise one reachable object of a linearized file into the output buffer.
#[allow(clippy::too_many_arguments)]
fn emit_lin_object(
    doc: &EditDoc,
    buf: &mut Vec<u8>,
    num: u32,
    r: Ref,
    fetch: &dyn Fn(Ref) -> Option<Obj>,
    lmap: &mut LinRefMap,
    crypt: Option<&Encryptor>,
    o: &SaveOptions,
    compress_metadata: bool,
    doc_xmp: Option<Ref>,
    recompressed: &std::sync::atomic::AtomicUsize,
) -> Result<()> {
    let Some(obj) = fetch(r) else {
        buf.extend_from_slice(format!("{num} 0 obj\nnull\nendobj\n").as_bytes());
        return Ok(());
    };
    match obj {
        Obj::Stream(s) => {
            let s = *s;
            let mut d = s.dict;
            strip_crypt_filter(&mut d);
            let data = doc.stream_buf(s.data.clone()).unwrap_or(StreamBuf::Borrowed(&[]));
            let prepared: Prepared = if let Some(c) = &o.compress
                && c.recompress
                && let Some(packed) = recompress(&mut d, data.as_slice(), c.level, compress_metadata && Some(r) != doc_xmp, fetch)
            {
                recompressed.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if !d.has(b"Filter") {
                    d.set("Filter", Obj::name(b"FlateDecode"));
                }
                encrypt_prepared(Prepared::Stream(d, StreamBuf::Owned(packed), None), crypt, o, doc)
            } else {
                let src = if let Data::Source { src, .. } = s.data { Some(src) } else { None };
                encrypt_prepared(Prepared::Stream(d, data, src), crypt, o, doc)
            };
            let Prepared::Stream(d, data, src) = prepared else { unreachable!() };
            let slice = data.as_slice();
            let mut em = Enc { inner: &mut *lmap, crypt };
            let dict = stream_dict_bytes(&d, &mut em, slice.len());
            buf.extend_from_slice(format!("{num} 0 obj\n").as_bytes());
            buf.extend_from_slice(&dict);
            buf.extend_from_slice(b"\nstream\n");
            buf.extend_from_slice(slice);
            buf.extend_from_slice(b"\nendstream\nendobj\n");
            if let (Some(src), Some(b)) = (src, data.borrowed()) {
                doc.sources[src as usize].release(b);
            }
            Ok(())
        }
        other => {
            let mut b = Vec::with_capacity(64);
            let mut em = Enc { inner: &mut *lmap, crypt };
            write_obj(&mut b, &other, &mut em);
            buf.extend_from_slice(format!("{num} 0 obj\n").as_bytes());
            buf.extend_from_slice(&b);
            buf.extend_from_slice(b"\nendobj\n");
            Ok(())
        }
    }
}

/// A most-significant-bit-first bit writer for the Annex F hint tables.
struct BitWriter {
    buf: Vec<u8>,
    cur: u8,
    used: u8,
}

impl BitWriter {
    fn new() -> Self {
        BitWriter { buf: Vec::new(), cur: 0, used: 0 }
    }

    fn push_bits(&mut self, value: u64, bits: u32) {
        for i in (0..bits).rev() {
            let bit = ((value >> i) & 1) as u8;
            self.cur = (self.cur << 1) | bit;
            self.used += 1;
            if self.used == 8 {
                self.buf.push(self.cur);
                self.cur = 0;
                self.used = 0;
            }
        }
    }

    fn align(&mut self) {
        if self.used != 0 {
            self.cur <<= 8 - self.used;
            self.buf.push(self.cur);
            self.cur = 0;
            self.used = 0;
        }
    }

    fn into_bytes(mut self) -> Vec<u8> {
        self.align();
        self.buf
    }
}

fn push_dec10(buf: &mut Vec<u8>) -> usize {
    let pos = buf.len();
    buf.extend_from_slice(b"0000000000");
    pos
}

fn patch_dec10(buf: &mut [u8], pos: usize, value: u64) -> Result<()> {
    if value > 9_999_999_999 || pos + 10 > buf.len() {
        return Err(Error::new(ErrorKind::Unsupported, "a linearized offset does not fit in ten digits"));
    }
    let s = format!("{value:010}");
    buf[pos..pos + 10].copy_from_slice(s.as_bytes());
    Ok(())
}

fn hex_id(id: &[u8]) -> String {
    let mut s = String::with_capacity(id.len() * 2);
    for b in id {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

fn lin_virtual(off: u64, hint_off: u64, hint_len: u64) -> u64 {
    if off >= hint_off + hint_len {
        off.saturating_sub(hint_len)
    } else {
        off
    }
}

/// Serialise an object for stream deduplication, preserving `Ref::src` so identical object
/// numbers from different sources (or new objects) never collide.
fn write_obj_with_src(out: &mut Vec<u8>, o: &Obj) {
    match o {
        Obj::Array(a) => {
            out.push(b'[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(b' ');
                }
                write_obj_with_src(out, x);
            }
            out.push(b']');
        }
        Obj::Dict(d) => write_dict_with_src(out, d, &[]),
        Obj::Stream(s) => write_dict_with_src(out, &s.dict, &[]),
        Obj::Ref(r) => {
            let _ = write!(out, "{}:{} {} R", r.src, r.num, r.gn);
        }
        other => write_obj(out, other, &mut super::obj::Identity),
    }
}

fn write_dict_with_src(out: &mut Vec<u8>, d: &Dict, skip: &[&[u8]]) {
    out.extend_from_slice(b"<<");
    for (k, v) in &d.0 {
        if skip.contains(&k.as_slice()) {
            continue;
        }
        super::obj::write_name(out, k);
        if !matches!(v, Obj::Name(_) | Obj::Array(_) | Obj::Dict(_) | Obj::Str(_)) {
            out.push(b' ');
        }
        write_obj_with_src(out, v);
    }
    out.extend_from_slice(b">>");
}

/// Encrypt a prepared stream's data (in the parallel step), releasing the source pages read.
fn encrypt_prepared<'a>(p: Prepared<'a>, crypt: Option<&Encryptor>, o: &SaveOptions, doc: &EditDoc) -> Prepared<'a> {
    let (Some(c), Prepared::Stream(d, data, src)) = (crypt, &p) else { return p };
    if d.is_type(b"Metadata") && o.encrypt.as_ref().is_some_and(|e| !e.encrypt_metadata) {
        return p;
    }
    let enc = c.encrypt(data.as_slice());
    if let (Some(s), Some(b)) = (src, data.borrowed()) {
        doc.sources[*s as usize].release(b);
    }
    let Prepared::Stream(d, _, _) = p else { unreachable!() };
    Prepared::Stream(d, StreamBuf::Owned(enc), None)
}

/// 16 random bytes for a file ID, each with its top bit set so `write_string` always writes the
/// ID in hex (34 bytes): a draw that came out mostly printable was written as a shorter literal
/// string, so the same save's size changed from run to run. 112 random bits are still plenty.
fn random_id() -> Result<Vec<u8>> {
    let mut v = vec![0u8; 16];
    super::crypt::random(&mut v)?;
    v.iter_mut().for_each(|b| *b |= 0x80);
    Ok(v)
}

/// Inflate `b`, refusing anything past `max_bytes` (a small compressed stream can expand to
/// gigabytes): the output is read up to one byte past the cap, so a bomb is refused, not cut.
/// The buffer starts no larger than the cap (or the input's plausible expansion, 1 MiB at most).
fn inflate_bounded(b: &[u8], max_bytes: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(b.len().saturating_mul(2).min(max_bytes).min(1 << 20));
    flate2::read::ZlibDecoder::new(b).take(max_bytes.saturating_add(1) as u64).read_to_end(&mut out).ok()?;
    (out.len() <= max_bytes).then_some(out)
}

/// Drop a Crypt filter (the output is decrypted or encrypted as a whole) and its parameters.
/// Other filter arrays stay as they are: a one-entry array whose parameters are an array too
/// must not become a name, or readers lose the parameters (a PNG predictor, garbling images).
fn strip_crypt_filter(d: &mut Dict) {
    if let Some(Obj::Array(a)) = d.get_mut(b"Filter") {
        let Some(i) = a.iter().position(|f| f.as_name() == Some(b"Crypt")) else { return };
        a.remove(i);
        if let Some(Obj::Array(p)) = d.get_mut(b"DecodeParms")
            && i < p.len()
        {
            p.remove(i);
        }
    } else if d.name(b"Filter") == Some(b"Crypt") {
        d.remove(b"Filter");
        d.remove(b"DecodeParms");
    }
}

/// Whether no metadata stream may be compressed in this save, whatever it holds.
///
/// Two cases: an encrypted save that leaves the XMP readable (`EncryptMetadata false`) means a
/// reader finds it without the password, which a filter would undo; and a document that says it is
/// PDF/A, where ISO 19005-1 6.7.2 forbids a filter on a metadata stream (the prefix `pdfaid` is
/// only a convention, so the namespace itself is what's looked for).
fn metadata_must_stay_plain(doc: &EditDoc, o: &SaveOptions, doc_xmp: Option<Ref>, fetch: &dyn Fn(Ref) -> Option<Obj>) -> bool {
    if o.encrypt.as_ref().is_some_and(|e| !e.encrypt_metadata) {
        return true;
    }
    let Some(Obj::Stream(s)) = doc_xmp.and_then(fetch) else { return false };
    let Some(raw) = doc.stream_raw(&s.data) else { return false };
    let xmp = match s.dict.get(b"Filter") {
        None => Cow::Borrowed(&raw[..]),
        _ => match inflate_bounded(&raw, 64 << 20) {
            Some(v) => Cow::Owned(v),
            // Metadata we can't read: leave it, and every other metadata stream, alone.
            None => return true,
        },
    };
    xmp.windows(10).any(|w| w == b"pdfa/ns/id") || xmp.windows(11).any(|w| w == b"pdfaid:part")
}

/// Recompress a stream at `level` if that makes it smaller: Flate streams (predictor data
/// stays as it is, so DecodeParms holds) and uncompressed ones. `metadata` allows an XMP stream
/// to be one of them (`metadata_must_stay_plain` and the catalog's own say when it isn't). A
/// bi-level image goes to JBIG2 or G4 instead and a CCITT G4 one to JBIG2 (`super::bilevel`), an
/// eight-bit one is repacked with a PNG predictor where that is smaller (`super::predict`), and `d`
/// gets its filter.
///
/// An already-Flate stream is inflated a chunk at a time straight into the encoder, so a worker
/// holds the chunk and the packed result rather than the whole stream's samples. As many streams
/// are recompressed at once as the machine has cores, and an image's samples are many times its
/// stored bytes (a 500-page book's are 3.9 MB each, stored as 37 KB): holding them all took
/// 397 MB of resident memory for an 18.8 MB file, where a plain rewrite of it takes 27 MB.
fn recompress(d: &mut Dict, data: &[u8], level: u32, metadata: bool, fetch: &dyn Fn(Ref) -> Option<Obj>) -> Option<Vec<u8>> {
    if d.is_type(b"Metadata") && !metadata || d.is_type(b"XRef") || d.is_type(b"ObjStm") || data.len() < 64 {
        return None;
    }
    // A scan stored as G4 has its codec already, but JBIG2 packs the same pixels smaller again.
    if let Some((w, h, black_is_1)) = super::bilevel::ccitt_size(d)
        && let Some(re) = super::bilevel::ccitt_to_jbig2(data, w, h, black_is_1)
    {
        d.set("Filter", Obj::name(re.filter));
        d.remove(b"DecodeParms");
        return Some(re.data);
    }
    let flate = match d.get(b"Filter") {
        None => false,
        Some(Obj::Name(n)) if n == b"FlateDecode" || n == b"Fl" => true,
        Some(Obj::Array(a)) if a.len() == 1 && matches!(a[0].as_name(), Some(b"FlateDecode")) => true,
        _ => return None,
    };
    // An image's samples are packed the better of two ways, filtered against the row above or as
    // they are, and that is the copy's stream: packing the stream as it stands as well, to compare,
    // would be a third deflate of every image for a fraction of a percent (below).
    if let Some((packed, parms)) = super::predict::shape(d, fetch).and_then(|s| super::predict::repack(data, flate, &s, level)) {
        d.set("Filter", Obj::name(b"FlateDecode"));
        match parms {
            Some(p) => d.set("DecodeParms", Obj::Dict(p)),
            // The samples pack better with no predictor than the source's own gave them.
            None => {
                d.remove(b"DecodeParms");
            }
        }
        return Some(packed);
    }
    if let Some((w, h)) = super::bilevel::size(d)
        && let Some(re) = super::bilevel::reencode(data, flate, w, h)
    {
        d.set("Filter", Obj::name(re.filter));
        match re.parms {
            Some(p) => d.set("DecodeParms", Obj::Dict(p)),
            None => {
                d.remove(b"DecodeParms");
            }
        }
        return Some(re.data);
    }
    if flate {
        return recompress_flate(data, level, MAX_RECOMPRESS_DECODED);
    }
    let mut enc = flate2::write::ZlibEncoder::new(Vec::with_capacity(data.len() / 3 + 64), flate2::Compression::new(level.clamp(1, 9)));
    enc.write_all(data).ok()?;
    let packed = enc.finish().ok()?;
    (packed.len() + 16 < data.len()).then_some(packed)
}

/// Decoded byte limit for Flate recompression (2 GiB).
const MAX_RECOMPRESS_DECODED: u64 = 1 << 31;

/// Recompress a Flate stream at `level` if it inflates within `max_decoded` bytes and packs
/// smaller. Reads up to `max_decoded + 1` bytes so a stream past the cap is retained verbatim
/// rather than silently truncated.
fn recompress_flate(data: &[u8], level: u32, max_decoded: u64) -> Option<Vec<u8>> {
    let mut enc = flate2::write::ZlibEncoder::new(Vec::with_capacity(data.len() / 3 + 64), flate2::Compression::new(level.clamp(1, 9)));
    let copied = std::io::copy(&mut flate2::read::ZlibDecoder::new(data).take(max_decoded.saturating_add(1)), &mut enc).ok()?;
    if copied > max_decoded {
        return None;
    }
    let packed = enc.finish().ok()?;
    (packed.len() + 16 < data.len()).then_some(packed)
}

struct IncMap {
    map: HashMap<Ref, u32>,
    queue: VecDeque<Ref>,
    next: u32,
}

impl RefMap for IncMap {
    fn map(&mut self, r: Ref) -> Option<(u32, u16)> {
        if r.src == 0 {
            return Some((r.num, r.gn));
        }
        if let Some(&n) = self.map.get(&r) {
            return Some((n, 0));
        }
        let n = self.next;
        self.next += 1;
        self.map.insert(r, n);
        self.queue.push_back(r);
        Some((n, 0))
    }
}

struct FullMap<'a> {
    map: HashMap<Ref, u32>,
    queue: VecDeque<Ref>,
    next: u32,
    drop: &'a HashSet<Ref>,
    /// Every source page: one left out is clamped rather than dropped from an array.
    pages: &'a HashSet<Ref>,
    clamp: Option<Ref>,
    dupes: &'a HashMap<Ref, Ref>,
}

impl RefMap for FullMap<'_> {
    fn map(&mut self, r: Ref) -> Option<(u32, u16)> {
        let r = if self.drop.contains(&r) {
            // A destination into a page left out points at `clamp`: dropping the reference would
            // shift the array after it (`[page /Fit]` written as `[/Fit]`), which no reader can
            // follow. Other left-out objects (annotations, fields) go as they are.
            if !self.pages.contains(&r) {
                return None;
            }
            self.clamp?
        } else {
            *self.dupes.get(&r).unwrap_or(&r)
        };
        if let Some(&n) = self.map.get(&r) {
            return Some((n, 0));
        }
        let n = self.next;
        self.next += 1;
        self.map.insert(r, n);
        self.queue.push_back(r);
        Some((n, 0))
    }
}

/// A reference map that also encrypts the strings of the object being written.
struct Enc<'a, 'b> {
    inner: &'a mut (dyn RefMap + 'b),
    crypt: Option<&'a Encryptor>,
}

impl RefMap for Enc<'_, '_> {
    fn map(&mut self, r: Ref) -> Option<(u32, u16)> {
        self.inner.map(r)
    }
    fn string(&mut self, s: &[u8]) -> Option<Vec<u8>> {
        self.crypt.map(|c| c.encrypt(s))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flate_recompress_cap_retains_original_instead_of_truncating() {
        // Compress 2 KiB at level 1 so level 9 would pack it smaller if truncated.
        let payload: Vec<u8> = (0..2048).map(|i| ((i * 31) & 0xFF) as u8).collect();
        let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        enc.write_all(&payload).unwrap();
        let compressed = enc.finish().unwrap();
        assert!(recompress_flate(&compressed, 9, 1024).is_none(), "stream over decoded cap must not be silently truncated");
    }
}
