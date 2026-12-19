//! A clip's bytes, with the three ways the core serves them:
//!
//! 1. **Zero copy.** An unfiltered, unencrypted stream is a window into the PDF's own buffer
//!    (memory-mapped or read into an `Arc`). Nothing is allocated, and `raw_pdf_span` tells a
//!    native player where to map it.
//! 2. **Bounded RAM.** A filtered or encrypted stream at most [`IN_MEMORY_CAP`] decoded, or a
//!    legacy `/Sound` turned into WAV: one `Arc<[u8]>`, decoded once with a hard byte cap.
//! 3. **A private spill file.** Only a filtered or encrypted stream larger than the RAM cap,
//!    only up to [`MAX_MEDIA_BYTES`], and only when `/P /TF` allows it. The file is 0600, its
//!    name random, and on Unix it is unlinked the moment it is created: the open descriptor
//!    is the only handle, gone when this stream is dropped. When spilling isn't allowed, a
//!    stream too large for RAM fails with `Unsupported` rather than writing anything.
//!
//! The browser has no third tier: over its RAM cap a stream is refused.

use super::{IN_MEMORY_CAP, MAX_MEDIA_BYTES, MediaByteSource, MediaKind, MediaMeta};
use crate::error::{Error, ErrorKind, Result};
use hayro_interpret::hayro_syntax::Pdf;
use std::sync::Arc;

/// Where a stream's bytes live.
#[derive(Clone)]
pub enum Backing {
    /// Tier 1: `len` bytes at `offset` of the PDF's own buffer.
    Pdf { pdf: Arc<Pdf>, offset: usize, len: usize },
    /// Tier 1: `len` bytes at `offset` of an in-memory PDF.
    Slice { data: Arc<[u8]>, offset: usize, len: usize },
    /// Tier 2: decoded bytes owned by the stream.
    Owned(Arc<[u8]>),
    /// Tier 3: a private file, unlinked on Unix, removed on drop elsewhere.
    #[cfg(not(target_arch = "wasm32"))]
    Spill(Arc<SpillFile>),
}

impl std::fmt::Debug for Backing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Pdf { offset, len, .. } => write!(f, "Pdf({offset}..{})", offset + len),
            Self::Slice { offset, len, .. } => write!(f, "Slice({offset}..{})", offset + len),
            Self::Owned(b) => write!(f, "Owned({} bytes)", b.len()),
            #[cfg(not(target_arch = "wasm32"))]
            Self::Spill(s) => write!(f, "Spill({} bytes)", s.len),
        }
    }
}

/// A spill file and the path to remove when the last stream using it drops (Unix unlinks it
/// at once and keeps no path).
#[cfg(not(target_arch = "wasm32"))]
pub struct SpillFile {
    file: std::fs::File,
    len: u64,
    path: Option<std::path::PathBuf>,
}

#[cfg(not(target_arch = "wasm32"))]
impl SpillFile {
    fn remove(&self) {
        if let Some(p) = &self.path {
            let _ = std::fs::remove_file(p);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for SpillFile {
    fn drop(&mut self) {
        // Windows: the open handle may keep the name busy; the stream is gone either way, and
        // the startup sweep removes what a crash left. Unix removed it already.
        self.remove();
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl std::fmt::Debug for SpillFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SpillFile({} bytes)", self.len)
    }
}

/// A media stream: its classified metadata and backing bytes.
#[derive(Clone, Debug)]
pub struct MediaStream {
    meta: MediaMeta,
    backing: Backing,
}

impl MediaStream {
    /// A stream over `len` bytes of `pdf`'s buffer at `offset` (Tier 1). The range is checked
    /// against the buffer, so it can never read another object's bytes.
    pub fn from_pdf(pdf: Arc<Pdf>, offset: usize, len: usize, meta: MediaMeta) -> Result<Self> {
        let end = offset.checked_add(len).ok_or_else(|| Error::new(ErrorKind::InvalidArgument, "media span overflows"))?;
        if end > pdf.data().as_ref().len() {
            return Err(Error::new(ErrorKind::InvalidPdf, "media span is outside the PDF's bytes"));
        }
        Ok(Self { meta, backing: Backing::Pdf { pdf, offset, len } })
    }

    /// A stream over `len` bytes of an in-memory PDF at `offset` (Tier 1).
    pub fn from_slice(data: Arc<[u8]>, offset: usize, len: usize, meta: MediaMeta) -> Result<Self> {
        let end = offset.checked_add(len).ok_or_else(|| Error::new(ErrorKind::InvalidArgument, "media span overflows"))?;
        let bytes: &[u8] = &data;
        if end > bytes.len() {
            return Err(Error::new(ErrorKind::InvalidPdf, "media span is outside the document's bytes"));
        }
        Ok(Self { meta, backing: Backing::Slice { data, offset, len } })
    }

    /// A stream over decoded bytes (Tier 2).
    pub fn from_arc(bytes: Arc<[u8]>, meta: MediaMeta) -> Self {
        Self { meta, backing: Backing::Owned(bytes) }
    }

    pub fn from_vec(bytes: Vec<u8>, meta: MediaMeta) -> Self {
        Self::from_arc(Arc::from(bytes.into_boxed_slice()), meta)
    }

    /// A stream over a private spill file (Tier 3). Refused on the browser.
    pub fn spill(bytes: &[u8], _meta: MediaMeta) -> Result<Self> {
        if bytes.len() as u64 > MAX_MEDIA_BYTES {
            return Err(Error::new(ErrorKind::Unsupported, format!("media is {} bytes; at most {} may be spilled", bytes.len(), MAX_MEDIA_BYTES)));
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = bytes;
            Err(Error::new(ErrorKind::Unsupported, "the browser can't spill a media stream to disk"))
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            use std::io::Write;
            let dir = std::env::temp_dir();
            // Read and write: the bytes are written once, then served by `read_at`, which a
            // write-only descriptor answers with EBADF (a silent, empty stream).
            let (path, mut file) = crate::private::create_rw_in(&dir, "reader-media-", ".bin").map_err(|e| Error::new(ErrorKind::Io, format!("no private temp file: {e}")))?;
            if let Err(e) = file.write_all(bytes) {
                let _ = std::fs::remove_file(&path);
                return Err(Error::new(ErrorKind::Io, format!("writing the media spill file: {e}")));
            }
            // Unix: the descriptor is the whole handle; no path can be found (or replaced).
            #[cfg(unix)]
            let path = {
                let _ = std::fs::remove_file(&path);
                None
            };
            #[cfg(not(unix))]
            let path = Some(path);
            Ok(Self { meta: _meta, backing: Backing::Spill(Arc::new(SpillFile { file, len: bytes.len() as u64, path })) })
        }
    }

    pub fn meta(&self) -> &MediaMeta {
        &self.meta
    }

    /// Whether the bytes are the PDF's own (Tier 1): no copy, no allocation.
    pub fn zero_copy(&self) -> bool {
        matches!(self.backing, Backing::Pdf { .. } | Backing::Slice { .. })
    }

    /// Whether the bytes are in a spill file (Tier 3).
    pub fn spilled(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            matches!(self.backing, Backing::Spill(_))
        }
        #[cfg(target_arch = "wasm32")]
        {
            false
        }
    }

    /// The bytes as one slice, when they are in memory.
    pub fn as_slice(&self) -> Option<&[u8]> {
        match &self.backing {
            Backing::Pdf { pdf, offset, len } => pdf.data().as_ref().get(*offset..*offset + *len),
            Backing::Slice { data, offset, len } => data.get(*offset..*offset + *len),
            Backing::Owned(b) => Some(b),
            #[cfg(not(target_arch = "wasm32"))]
            Backing::Spill(_) => None,
        }
    }

    /// Copy the whole stream to `w`, in chunks for a spill file. Returns the bytes written.
    pub fn write_to(&self, w: &mut dyn std::io::Write) -> Result<u64> {
        if let Some(b) = self.as_slice() {
            w.write_all(b).map_err(|e| Error::new(ErrorKind::Io, e.to_string()))?;
            return Ok(b.len() as u64);
        }
        let mut buf = vec![0u8; 64 << 10];
        let mut at = 0u64;
        loop {
            let n = self.read_at(at, &mut buf);
            if n == 0 {
                break;
            }
            w.write_all(&buf[..n]).map_err(|e| Error::new(ErrorKind::Io, e.to_string()))?;
            at += n as u64;
        }
        Ok(at)
    }
}

impl MediaByteSource for MediaStream {
    fn len(&self) -> u64 {
        match &self.backing {
            Backing::Pdf { len, .. } | Backing::Slice { len, .. } => *len as u64,
            Backing::Owned(b) => b.len(),
            #[cfg(not(target_arch = "wasm32"))]
            Backing::Spill(s) => s.len,
        }
    }

    fn read_at(&self, offset: u64, dst: &mut [u8]) -> usize {
        let total = self.len();
        if offset >= total || dst.is_empty() {
            return 0;
        }
        let want = ((total - offset) as usize).min(dst.len());
        match &self.backing {
            Backing::Pdf { pdf, offset: base, .. } => {
                let start = *base + offset as usize;
                let src = &pdf.data().as_ref()[start..start + want];
                dst[..want].copy_from_slice(src);
                want
            }
            Backing::Slice { data, offset: base, .. } => {
                let start = *base + offset as usize;
                dst[..want].copy_from_slice(&data[start..start + want]);
                want
            }
            Backing::Owned(b) => {
                let start = offset as usize;
                dst[..want].copy_from_slice(&b[start..start + want]);
                want
            }
            #[cfg(not(target_arch = "wasm32"))]
            Backing::Spill(s) => read_file_at(&s.file, offset, &mut dst[..want]),
        }
    }

    fn raw_pdf_span(&self) -> Option<(u64, u64)> {
        match &self.backing {
            Backing::Pdf { offset, len, .. } | Backing::Slice { offset, len, .. } => Some((*offset as u64, *len as u64)),
            _ => None,
        }
    }

    fn as_slice(&self) -> Option<&[u8]> {
        MediaStream::as_slice(self)
    }
}

#[cfg(unix)]
fn read_file_at(file: &std::fs::File, offset: u64, dst: &mut [u8]) -> usize {
    use std::os::unix::fs::FileExt;
    let mut done = 0;
    while done < dst.len() {
        match file.read_at(&mut dst[done..], offset + done as u64) {
            Ok(0) | Err(_) => break,
            Ok(n) => done += n,
        }
    }
    done
}

#[cfg(windows)]
fn read_file_at(file: &std::fs::File, offset: u64, dst: &mut [u8]) -> usize {
    use std::os::windows::fs::FileExt;
    let mut done = 0;
    while done < dst.len() {
        match file.seek_read(&mut dst[done..], offset + done as u64) {
            Ok(0) | Err(_) => break,
            Ok(n) => done += n,
        }
    }
    done
}

/// The in-RAM cap, re-exported where the backend decides a tier.
pub const RAM_CAP: usize = IN_MEMORY_CAP;

/// A format the stream's bytes were classified as, when only its kind is needed.
pub fn kind_of(meta: &MediaMeta) -> MediaKind {
    meta.kind
}