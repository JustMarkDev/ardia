//! A source document, read lazily: objects are parsed when asked for, straight from the
//! memory-mapped file (hayro's parser, the one reader-core uses), and stream data is handed out
//! as stored, without decoding.

use super::obj::{Dict, Obj, Ref, dict_from_hayro, from_hayro};
use super::parse;
use crate::util::{Bytes, bad_pdf};
use hayro_interpret::hayro_syntax::object::{Dict as HDict, Object, ObjectIdentifier, Stream};
use hayro_interpret::hayro_syntax::{DecryptionError, LoadPdfError, Pdf, PdfData};
use reader_core::{Error, ErrorKind, Result};
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

/// What the last trailer says (hayro keeps it private, so it is read here).
#[derive(Clone, Debug, Default)]
pub struct Trailer {
    /// Offset of the last cross-reference section; `None` when it can't be found (the file was
    /// repaired on open), which rules out incremental updates.
    pub startxref: Option<u64>,
    pub size: u32,
    pub info: Option<Ref>,
    pub id: Option<Vec<Vec<u8>>>,
    pub encrypted: bool,
    /// The encryption's permission flags (/P), when encrypted.
    pub permissions: Option<i64>,
    /// The last section is a cross-reference stream (an update should be one too).
    pub xref_stream: bool,
}

#[derive(Clone)]
pub struct Source {
    pub(crate) pdf: Arc<Pdf>,
    pub bytes: Arc<Bytes>,
    pub index: u16,
    pub trailer: Trailer,
    /// The file it was read from (an incremental save to another path copies it).
    pub path: Option<std::path::PathBuf>,
    /// The password it was opened with: what reads it again (the inspector a redaction asks for
    /// image pixels) and what keeps a save encrypted ([`super::crypt::kept`]) need it.
    pub(crate) password: Option<String>,
    pub(crate) pages: Vec<Ref>,
    root: Ref,
    /// Pages as a viewer shows them (`engine_pages`).
    view_pages: usize,
    /// The highest object number the cross-reference data uses, read when an appended update
    /// first needs it (`max_object_number`).
    max_obj: OnceLock<u32>,
    /// Unmodified source annotation -> owning page index, built lazily once and shared across
    /// clones (so `split` into N parts walks the source pages once instead of N times).
    annot_pages: OnceLock<Arc<HashMap<Ref, Ref>>>,
}

impl Source {
    pub fn open(bytes: Arc<Bytes>, password: Option<&str>, index: u16) -> Result<Source> {
        let data: PdfData = bytes.clone().into();
        let pdf = Pdf::new_with_password(data, password.unwrap_or("")).map_err(|e| match e {
            LoadPdfError::Decryption(DecryptionError::PasswordProtected) => Error::new(ErrorKind::Encrypted, "the document is password-protected"),
            LoadPdfError::Decryption(e) => Error::new(ErrorKind::Encrypted, format!("cannot decrypt the document: {e:?}")),
            LoadPdfError::Invalid => bad_pdf("not a PDF the engine can read"),
        })?;
        Self::read(Arc::new(pdf), bytes, password, index)
    }

    /// The file reader-core has open (`reader_core::Document::engine_file`): its bytes, and what
    /// it has parsed and decrypted, shared, so editing doesn't read the file again (17–49 ms for
    /// a 756- to 1,310-page file, up to 1.75 s cold). `password` is the one it was opened with.
    pub fn from_engine(pdf: Arc<Pdf>, password: Option<&str>, index: u16) -> Result<Source> {
        let bytes = Arc::new(Bytes::Shared(pdf.data().clone()));
        Self::read(pdf, bytes, password, index)
    }

    fn read(pdf: Arc<Pdf>, bytes: Arc<Bytes>, password: Option<&str>, index: u16) -> Result<Source> {
        // The pages as a viewer shows them (as reader-core counts: the lazy lookup, its last page
        // read so a tree whose counts lie is found out), before the walk below, which reads a page
        // listed twice once.
        let all = pdf.pages();
        let _ = all.get(0);
        let _ = all.get(all.len().saturating_sub(1));
        let view_pages = all.len();
        let pages: Vec<Ref> = pdf.pages().iter().filter_map(|p| p.raw().obj_id()).map(|id| Ref { src: index, num: id.obj_number, gn: id.gen_number as u16 }).collect();
        if pages.is_empty() {
            return Err(bad_pdf("the document has no pages the engine can read"));
        }
        let rid = pdf.xref().root_id();
        let root = Ref { src: index, num: rid.obj_number, gn: rid.gen_number as u16 };
        let password = password.filter(|p| !p.is_empty()).map(str::to_owned);
        let mut s = Source { pdf, bytes, index, trailer: Trailer::default(), path: None, password, pages, root, view_pages, max_obj: OnceLock::new(), annot_pages: OnceLock::new() };
        s.trailer = s.read_trailer();
        Ok(s)
    }

    /// Whether `bytes` (a file just written) read back whole, without walking the page tree: the
    /// cross-reference chain parses from the last `startxref` through every `/Prev`, the last
    /// trailer's `/Root` is the catalog in use, its `/Pages` resolves to a page tree node, and that
    /// node's `/Count` is `pages` (only when it isn't are the pages walked and counted). It must end
    /// with `%%EOF`: a torn append or a truncated rewrite fails. Returns the last section's offset.
    pub fn check(bytes: Arc<Bytes>, password: Option<&str>, pages: Option<usize>) -> std::result::Result<u64, String> {
        let data: PdfData = bytes.clone().into();
        let pdf = Pdf::new_with_password(data, password.unwrap_or("")).map_err(|e| format!("doesn't read back ({e:?})"))?;
        let b = bytes.as_ref().as_ref();
        let decode = |n: u32, g: u16| pdf.xref().get::<Stream<'_>>(Self::oid(n, g)).and_then(|s| s.decoded().ok().map(|d| d.into_owned()));
        if !b.trim_ascii_end().ends_with(b"%%EOF") {
            return Err("doesn't end with %%EOF".into());
        }
        let last = parse::startxref(b).ok_or("ends without startxref")?;
        let mut trailer = None;
        let (mut next, mut seen) = (Some(last), std::collections::HashSet::new());
        while let Some(off) = next {
            if !seen.insert(off) || seen.len() > 10_000 {
                return Err("has a cross-reference chain that loops".into());
            }
            let s = parse::section(b, off, &decode).ok_or_else(|| format!("has cross-reference data at {off} that doesn't parse"))?;
            next = s.trailer.get(b"Prev").and_then(|p| p.as_f64()).map(|p| p as u64);
            trailer.get_or_insert(s.trailer);
        }
        let trailer = trailer.ok_or("has no cross-reference data")?;
        let rid = pdf.xref().root_id();
        if trailer.get(b"Root").and_then(|r| r.as_ref()).is_none_or(|r| r.num != rid.obj_number) {
            return Err("has a trailer whose /Root isn't the catalog in use".into());
        }
        let key = |id: ObjectIdentifier, k: &[u8]| pdf.xref().get::<HDict<'_>>(id).and_then(|d| d.get_raw::<Object<'_>>(k).map(|m| super::obj::maybe(&m, 0)));
        let is = |o: Option<Obj>, n: &[u8]| o.is_some_and(|o| o.as_name() == Some(n));
        if !is(key(rid, b"Type"), b"Catalog") {
            return Err("has no catalog".into());
        }
        let top = key(rid, b"Pages").and_then(|p| p.as_ref()).ok_or("has no page tree")?;
        let top = Self::oid(top.num, top.gn);
        if !is(key(top, b"Type"), b"Pages") {
            return Err("has a page tree root that isn't one".into());
        }
        if let Some(n) = pages {
            let count = key(top, b"Count").and_then(|c| c.as_f64()).map(|c| c as usize);
            if count != Some(n) {
                let walked = pdf.pages().len();
                if walked != n {
                    return Err(format!("has {walked} pages instead of {n}"));
                }
            }
        }
        Ok(last)
    }

    fn read_trailer(&self) -> Trailer {
        let b = self.data();
        let mut t = Trailer { encrypted: false, ..Default::default() };
        let decode = |n: u32, g: u16| self.decoded(n, g);
        if let Some(off) = parse::startxref(b)
            && let Some(sec) = parse::section(b, off, &decode)
        {
            t.startxref = Some(off);
            t.xref_stream = sec.stream;
            let d = &sec.trailer;
            t.size = d.get(b"Size").and_then(|s| s.as_f64()).unwrap_or(0.0) as u32;
            t.info = d.get(b"Info").and_then(|r| r.as_ref()).map(|r| Ref { src: self.index, ..r });
            t.id = d.get(b"ID").and_then(|a| a.as_array()).map(|a| a.iter().filter_map(|s| if let Obj::Str(s) = s { Some(s.clone()) } else { None }).collect());
            t.encrypted = d.has(b"Encrypt");
            t.permissions = match d.get(b"Encrypt") {
                Some(Obj::Ref(r)) => self.get_key(r.num, r.gn, b"P"),
                Some(Obj::Dict(e)) => e.get(b"P").cloned(),
                _ => None,
            }
            .and_then(|p| p.as_f64())
            .map(|p| p as i64);
            // A root that disagrees with what was parsed means the trailer isn't the one in use.
            if d.get(b"Root").and_then(|r| r.as_ref()).is_none_or(|r| r.num != self.root.num) {
                t.startxref = None;
            }
        }
        if t.size == 0 {
            t.size = self.pdf.objects().into_iter().count() as u32 + 1;
        }
        // The engine knows even when the trailer above couldn't be read (a file read repaired).
        t.encrypted |= self.pdf.is_encrypted();
        // Then the permissions come from the encryption dictionary the file names, as `info` finds
        // it: without them a copy kept encrypted (`crypt::kept`) allowed everything.
        if t.encrypted
            && t.permissions.is_none()
            && let Some(id) = crate::inspect::find_encrypt_ref(b)
            && let Ok(gn) = u16::try_from(id.gen_number)
        {
            t.permissions = self.get_key(id.obj_number, gn, b"P").and_then(|p| p.as_f64()).map(|p| p as i64);
        }
        t
    }

    /// Pages as a viewer shows them (reader-core's count), a page that isn't an object of its own
    /// or one listed twice included: `page_refs` has only pages that are objects, each once.
    pub fn engine_pages(&self) -> usize {
        self.view_pages
    }

    /// Each page as the engine reads it: its decoded content's length. Decodes every page's
    /// content (one at a time, nothing kept): for checking a repaired copy, not for opening.
    pub fn content_sizes(&self) -> Vec<usize> {
        let pages = self.pdf.pages();
        (0..pages.len()).map(|i| pages.get(i).and_then(|p| p.detached().page_stream().map(<[u8]>::len)).unwrap_or(0)).collect()
    }

    /// What reading the file has needed repairing so far, in memory (none for a sound file).
    pub fn repairs(&self) -> Vec<reader_core::Repair> {
        reader_core::Repair::from_engine(&self.pdf.repairs())
    }

    pub fn data(&self) -> &[u8] {
        self.bytes.as_ref().as_ref()
    }

    /// The password it was opened with, if any.
    pub fn password(&self) -> Option<&str> {
        self.password.as_deref()
    }

    /// Whether it was opened with its owner password (told for AES-256; older encryption opens
    /// with the user password only).
    pub fn opened_with_owner_password(&self) -> bool {
        self.pdf.opened_with_owner_password()
    }

    /// Its file encryption key (none when it isn't encrypted): the same whichever password opened
    /// it, and what nobody without one has.
    pub fn file_key(&self) -> Option<&[u8]> {
        self.pdf.file_key()
    }

    /// Whether it opens without a password (an empty user password: encrypted only to restrict).
    pub fn opens_without_password(&self) -> bool {
        Pdf::new_with_password(PdfData::from(self.bytes.clone()), "").is_ok()
    }

    pub fn root(&self) -> Ref {
        self.root
    }

    pub fn page_refs(&self) -> &[Ref] {
        &self.pages
    }

    /// Map of indirect annotation references to their owning page in this unmodified source.
    pub(crate) fn annot_pages(&self) -> &HashMap<Ref, Ref> {
        self.annot_pages
            .get_or_init(|| {
                let mut map = HashMap::new();
                for (i, &p) in self.pages.iter().enumerate() {
                    if i % 128 == 127 {
                        self.release_all();
                    }
                    let annots = match self.get_key(p.num, p.gn, b"Annots") {
                        Some(Obj::Array(a)) => Some(a),
                        Some(Obj::Ref(ar)) => match self.get(ar.num, ar.gn) {
                            Some(Obj::Array(a)) => Some(a),
                            _ => None,
                        },
                        _ => None,
                    };
                    if let Some(a) = annots {
                        for r in a.iter().filter_map(|x| x.as_ref()) {
                            map.insert(r, p);
                        }
                    }
                }
                Arc::new(map)
            })
            .as_ref()
    }

    fn oid(num: u32, gn: u16) -> ObjectIdentifier {
        ObjectIdentifier::new(num, gn as i32)
    }

    /// The object, owned (stream data left in the file).
    pub fn get(&self, num: u32, gn: u16) -> Option<Obj> {
        self.pdf.xref().get::<Object<'_>>(Self::oid(num, gn)).map(|o| from_hayro(&o, self.index))
    }

    /// The dictionary as the parser holds it (for reading it with hayro's own font loader).
    pub(crate) fn hayro_dict(&self, num: u32, gn: u16) -> Option<HDict<'_>> {
        self.pdf.xref().get::<HDict<'_>>(Self::oid(num, gn))
    }

    pub fn get_dict(&self, num: u32, gn: u16) -> Option<Dict> {
        self.pdf.xref().get::<HDict<'_>>(Self::oid(num, gn)).map(|d| dict_from_hayro(&d, self.index))
    }

    /// One entry of a dictionary object, without converting the rest (page tree nodes can hold
    /// thousands of kids).
    pub fn get_key(&self, num: u32, gn: u16, key: &[u8]) -> Option<Obj> {
        let d = self.pdf.xref().get::<HDict<'_>>(Self::oid(num, gn))?;
        d.get_raw::<Object<'_>>(key).map(|m| super::obj::maybe(&m, self.index))
    }

    /// A stream's bytes as stored (still filtered, decrypted): borrowed from the map when the
    /// file isn't encrypted.
    pub fn raw(&self, num: u32, gn: u16) -> Option<Cow<'_, [u8]>> {
        let s = self.pdf.xref().get::<Stream<'_>>(Self::oid(num, gn))?;
        Some(s.raw_data())
    }

    /// Give the pages of `part` (data this source handed out) back to the system.
    pub fn release(&self, part: &[u8]) {
        self.bytes.release(part);
    }

    pub fn will_need(&self, part: &[u8]) {
        self.bytes.will_need(part);
    }

    pub fn release_all(&self) {
        self.bytes.release_all();
    }

    /// A stream's bytes with its filters applied.
    pub fn decoded(&self, num: u32, gn: u16) -> Option<Vec<u8>> {
        let s = self.pdf.xref().get::<Stream<'_>>(Self::oid(num, gn))?;
        s.decoded().ok().map(|d| d.into_owned())
    }

    /// A stream's bytes with its filters applied, refusing anything past `max_bytes`: without a
    /// limit a 100-byte Flate stream may decode to a gigabyte (the filter's default cap). The
    /// limit is one byte past `max_bytes`, so a stream that would decode larger is refused
    /// cleanly instead of being silently cut.
    pub fn decoded_bounded(&self, num: u32, gn: u16, max_bytes: usize) -> Option<Vec<u8>> {
        let s = self.pdf.xref().get::<Stream<'_>>(Self::oid(num, gn))?;
        let data = hayro_interpret::hayro_syntax::with_max_decoded_len(max_bytes.saturating_add(1), || s.decoded().ok())?;
        (data.len() <= max_bytes).then(|| data.into_owned())
    }

    /// The highest object number in the cross-reference data (the trailer's `/Size` is not
    /// reliable: a stale one may be lower than objects that exist). An appended update numbers
    /// its new objects above it, so a new appearance stream can't shadow a field or a page.
    pub fn max_object_number(&self) -> u32 {
        *self.max_obj.get_or_init(|| {
            let mut max = self.trailer.size.saturating_sub(1);
            for section in self.sections() {
                for (num, _, _) in section.entries {
                    max = max.max(num);
                }
            }
            max
        })
    }

    /// The xref chain, for the compaction decision.
    pub fn sections(&self) -> Vec<parse::Section> {
        let decode = |n: u32, g: u16| self.decoded(n, g);
        parse::chain(self.data(), &decode)
    }

    pub fn version(&self) -> String {
        let v = format!("{:?}", self.pdf.version());
        let d: String = v.chars().filter(|c| c.is_ascii_digit()).collect();
        if d.len() == 2 { format!("{}.{}", &d[..1], &d[1..]) } else { "1.7".into() }
    }
}
