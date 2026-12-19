//! Bytes of an input file, PDF text strings, rounding.

use reader_core::{Error, ErrorKind, Result};
use std::io::Read;
use std::path::Path;

/// The bytes of an input: memory-mapped when the platform allows, else read.
pub enum Bytes {
    Mapped(memmap2::Mmap),
    /// The first `len` bytes of a file mapped whole: a document as it was before an appended
    /// save (the recovery journal's base), cut where the appended update begins.
    Prefix(memmap2::Mmap, usize),
    Owned(Vec<u8>),
    /// What the engine holds already (a document reader-core opened: `Inspector::from_engine`).
    Shared(hayro_interpret::hayro_syntax::PdfData),
}

impl Bytes {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let file = std::fs::File::open(path).map_err(|e| Error::new(ErrorKind::Io, format!("{}: {e}", path.display())))?;
        Self::from_file(file, &path.display().to_string())
    }

    /// The first `len` bytes of the file at `path` (a document before an appended save). A big
    /// file is mapped once and cut at `len`: its appended update is never read.
    pub fn prefix(path: impl AsRef<Path>, len: u64) -> Result<Self> {
        let path = path.as_ref();
        let mut file = std::fs::File::open(path).map_err(|e| Error::new(ErrorKind::Io, format!("{}: {e}", path.display())))?;
        if file.metadata().map(|m| m.len()).unwrap_or(0) < len {
            return Err(Error::new(ErrorKind::Io, format!("{}: shorter than the document it held", path.display())));
        }
        if len <= reader_core::document::MAP_ABOVE {
            let mut v = Vec::with_capacity(len as usize);
            std::io::Read::take(&mut file, len).read_to_end(&mut v).map_err(|e| Error::new(ErrorKind::Io, format!("{}: {e}", path.display())))?;
            return Ok(Bytes::Owned(v));
        }
        // SAFETY: read-only map of a file the caller keeps (an appended save never shortens it).
        #[allow(unsafe_code)]
        match unsafe { memmap2::Mmap::map(&file) } {
            // A file cut short between the stat and the map: the shorter length, never a panic.
            Ok(m) => {
                let len = (len as usize).min(m.len());
                Ok(Bytes::Prefix(m, len))
            }
            Err(_) => {
                let mut v = Vec::with_capacity(len as usize);
                std::io::Read::take(&mut file, len).read_to_end(&mut v).map_err(|e| Error::new(ErrorKind::Io, format!("{}: {e}", path.display())))?;
                Ok(Bytes::Owned(v))
            }
        }
    }

    /// A file already open (a descriptor another process handed over), from its start; `name` is
    /// for messages.
    pub fn from_file(mut file: std::fs::File, name: &str) -> Result<Self> {
        let io = |e: std::io::Error| Error::new(ErrorKind::Io, format!("{name}: {e}"));
        std::io::Seek::seek(&mut file, std::io::SeekFrom::Start(0)).map_err(io)?;
        // Small files are read, as reader-core reads them (`MAP_ABOVE`): a file cut short
        // underneath a mapping faults.
        let len = file.metadata().map(|m| m.len()).unwrap_or(u64::MAX);
        if len <= reader_core::document::MAP_ABOVE {
            let mut v = Vec::with_capacity(len as usize);
            std::io::Read::read_to_end(&mut file, &mut v).map_err(io)?;
            return Ok(Bytes::Owned(v));
        }
        // SAFETY: read-only map; a big file truncated underneath can fault, as with every
        // mmap-based reader (reader-core makes the same trade).
        #[allow(unsafe_code)]
        match unsafe { memmap2::Mmap::map(&file) } {
            Ok(m) => {
                // Objects are read where they are, not in file order: without this the kernel's
                // readahead, seeing dictionaries read in increasing offsets, pulls in whole
                // images nobody asked for. Copies ask for their range explicitly (`will_need`).
                #[cfg(unix)]
                let _ = m.advise(memmap2::Advice::Random);
                Ok(Bytes::Mapped(m))
            }
            Err(_) => {
                let mut v = Vec::new();
                std::io::Read::read_to_end(&mut file, &mut v).map_err(io)?;
                Ok(Bytes::Owned(v))
            }
        }
    }
}

impl Bytes {
    /// Hand the pages under `part` (a slice of these bytes) back to the system once they have
    /// been read: a file streamed through a write is then never resident all at once. Harmless if
    /// they are needed again (they are read back from the file).
    pub fn release(&self, part: &[u8]) {
        #[cfg(unix)]
        if let Bytes::Mapped(m) = self {
            const PAGE: usize = 16 << 10; // a multiple of every platform's page size
            let (base, p) = (m.as_ptr() as usize, part.as_ptr() as usize);
            if part.len() < PAGE || p < base || p + part.len() > base + m.len() {
                return;
            }
            let start = (p - base) / PAGE * PAGE;
            let end = ((p - base + part.len()) / PAGE * PAGE).min(m.len());
            if end > start {
                // SAFETY: a read-only file mapping; dropped pages are read back on access.
                #[allow(unsafe_code)]
                unsafe {
                    let _ = m.unchecked_advise_range(memmap2::UncheckedAdvice::DontNeed, start, end - start);
                }
            }
        }
        let _ = part;
    }
}

impl Bytes {
    /// About to read `part` front to back: let the system read it ahead.
    pub fn will_need(&self, part: &[u8]) {
        #[cfg(unix)]
        if let Bytes::Mapped(m) = self {
            let (base, p) = (m.as_ptr() as usize, part.as_ptr() as usize);
            if part.len() < 64 << 10 || p < base || p + part.len() > base + m.len() {
                return;
            }
            const PAGE: usize = 16 << 10;
            let start = (p - base) / PAGE * PAGE;
            let end = (p - base + part.len()).min(m.len());
            let _ = m.advise_range(memmap2::Advice::WillNeed, start, end - start);
        }
        let _ = part;
    }

    /// Hand every mapped page back to the system (they are read back on access). Used every so
    /// often during a streaming write, for data we can't release piece by piece (decrypted or
    /// decoded copies hide where they came from).
    pub fn release_all(&self) {
        if let Bytes::Mapped(m) = self {
            self.release(&m[..]);
        }
    }
}

impl AsRef<[u8]> for Bytes {
    fn as_ref(&self) -> &[u8] {
        match self {
            Bytes::Mapped(m) => m,
            Bytes::Prefix(m, len) => &m[..*len],
            Bytes::Owned(v) => v,
            Bytes::Shared(d) => d.as_ref(),
        }
    }
}

/// Round to 1/100 so output doesn't churn on float noise.
pub(crate) fn r2(v: f64) -> f32 {
    ((v * 100.0).round() / 100.0) as f32 + 0.0
}

pub(crate) fn rect4(r: reader_core::Rect) -> [f32; 4] {
    [r2(r.x0 as f64), r2(r.y0 as f64), r2(r.x1 as f64), r2(r.y1 as f64)]
}

// One decoder for the core and the editor: a text string's bytes are the same in both, and the
// two copies of Annex D had already drifted (the editor's dropped 0x18-0x1F).
pub use reader_core::{decode_js_bytes, decode_text_raw};

/// Decode a PDF text string for display: [`decode_text_raw`], then blank-line and control
/// characters out, as a label or a title wants it. Values and scripts use the raw decoder.
pub(crate) fn decode_text(b: &[u8]) -> String {
    let s = decode_text_raw(b);
    s.chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).collect::<String>().trim().to_string()
}

/// Encode text as a PDF text string: PDFDocEncoding when it is printable ASCII, else UTF-16BE.
pub(crate) fn encode_text(s: &str) -> Vec<u8> {
    if s.chars().all(|c| (' '..='~').contains(&c)) {
        s.as_bytes().to_vec()
    } else {
        let mut out = vec![0xFE, 0xFF];
        for u in s.encode_utf16() {
            out.extend_from_slice(&u.to_be_bytes());
        }
        out
    }
}

/// A PDF date (`D:YYYYMMDDHHmmSSOHH'mm`) as ISO 8601, or the string as it is when it doesn't parse.
pub(crate) fn pdf_date(raw: &str) -> String {
    let s = raw.trim().trim_start_matches("D:");
    let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.len() < 4 {
        return raw.to_string();
    }
    let part = |a: usize, b: usize, d: &str| digits.get(a..b).unwrap_or(d).to_string();
    let mut out = format!("{}-{}-{}T{}:{}:{}", part(0, 4, "0000"), part(4, 6, "01"), part(6, 8, "01"), part(8, 10, "00"), part(10, 12, "00"), part(12, 14, "00"));
    let rest = &s[digits.len()..];
    match rest.chars().next() {
        Some('Z') | None => out.push('Z'),
        Some(sign @ ('+' | '-')) => {
            let tz: String = rest[1..].chars().filter(|c| c.is_ascii_digit()).collect();
            out.push(sign);
            out.push_str(&format!("{}:{}", tz.get(0..2).unwrap_or("00"), tz.get(2..4).unwrap_or("00")));
        }
        _ => out.push('Z'),
    }
    out
}

/// An ISO 8601 date (or `now`) as a PDF date string.
pub(crate) fn to_pdf_date(iso: &str) -> Option<String> {
    let s = iso.trim();
    if s.starts_with("D:") {
        return Some(s.to_string());
    }
    let digits: String = s.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() < 4 {
        return None;
    }
    let main = &digits[..digits.len().min(14)];
    let tz = if s.ends_with('Z') || s.len() <= 19 {
        "Z".to_string()
    } else {
        let t = &s[s.len() - 6..];
        let sign = &t[..1];
        if sign == "+" || sign == "-" { format!("{sign}{}'{}'", &t[1..3], &t[4..6]) } else { "Z".to_string() }
    };
    Some(format!("D:{main}{tz}"))
}

pub(crate) fn invalid(m: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidArgument, m)
}

pub(crate) fn bad_pdf(m: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidPdf, m)
}

/// How many workers to use when the caller doesn't say: the CLI's `--threads`, set once at
/// startup, so work that passes no count of its own (Reduce File Size's image step) follows it
/// too. 0: one per core.
static DEFAULT_THREADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub fn set_default_threads(n: usize) {
    DEFAULT_THREADS.store(n, std::sync::atomic::Ordering::Relaxed);
}

/// The worker count for `threads`: its own, else the process's default, else one per core.
pub fn threads_or_default(threads: usize) -> usize {
    let n = if threads == 0 { DEFAULT_THREADS.load(std::sync::atomic::Ordering::Relaxed) } else { threads };
    if n == 0 { std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4) } else { n }
}

/// Run `f` over `items` on `threads` workers, results in input order.
pub fn par_map<T: Sync, R: Send>(items: &[T], threads: usize, f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let n = threads_or_default(threads);
    let n = n.min(items.len()).max(1);
    if n == 1 {
        return items.iter().map(&f).collect();
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let slots: Vec<std::sync::Mutex<Option<R>>> = items.iter().map(|_| std::sync::Mutex::new(None)).collect();
    reader_core::par::scope(|s| {
        for _ in 0..n {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if i >= items.len() {
                        break;
                    }
                    *slots[i].lock().unwrap() = Some(f(&items[i]));
                }
            });
        }
    });
    slots.into_iter().map(|m| m.into_inner().unwrap().expect("every slot filled")).collect()
}

/// Base64 (standard alphabet, padded), for bytes kept in JSON (`#[serde(with = "crate::util::b64")]`).
pub mod b64 {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    pub fn encode(b: &[u8]) -> String {
        let mut s = String::with_capacity(b.len().div_ceil(3) * 4);
        for c in b.chunks(3) {
            let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
            s.push(T[(n >> 18) as usize & 63] as char);
            s.push(T[(n >> 12) as usize & 63] as char);
            s.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
            s.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
        }
        s
    }

    pub fn decode(s: &str) -> Option<Vec<u8>> {
        let s = s.trim_end_matches('=').as_bytes();
        let val = |c: u8| T.iter().position(|&t| t == c).map(|v| v as u32);
        let mut out = Vec::with_capacity(s.len() * 3 / 4);
        for c in s.chunks(4) {
            if c.len() == 1 {
                return None;
            }
            let mut n = 0;
            for (i, &x) in c.iter().enumerate() {
                n |= val(x)? << (18 - 6 * i);
            }
            out.push((n >> 16) as u8);
            if c.len() > 2 {
                out.push((n >> 8) as u8);
            }
            if c.len() > 3 {
                out.push(n as u8);
            }
        }
        Some(out)
    }

    pub fn serialize<S: serde::Serializer>(b: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&encode(b))
    }

    pub fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let s = <String as serde::Deserialize>::deserialize(d)?;
        decode(&s).ok_or_else(|| serde::de::Error::custom("not base64"))
    }
}

/// Base64 for bytes an operation shares (`Arc<Vec<u8>>`, as artwork is carried).
pub mod b64_arc {
    use std::sync::Arc;

    pub fn serialize<S: serde::Serializer>(b: &Arc<Vec<u8>>, s: S) -> Result<S::Ok, S::Error> {
        super::b64::serialize(b.as_slice(), s)
    }

    pub fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Arc<Vec<u8>>, D::Error> {
        super::b64::deserialize(d).map(Arc::new)
    }
}
