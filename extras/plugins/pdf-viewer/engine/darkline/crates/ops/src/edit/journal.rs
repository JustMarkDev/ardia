//! The recovery journal: a document's unsaved edits,
//! the operations undo replays, in a small file, so a crash or a kill loses none of them.
//!
//! A journal names the file the edits apply to by its identity (path, size, modified time and a
//! hash of its first and last 64 KiB), and the other documents pages came from. Its first record
//! is the journal whole, written atomically (`durable::write`: a temporary file, synced, renamed
//! over the last one); the phones' sessions then append each change as a record of its own
//! (`Log`), synced before the change returns, so a change costs one small write, not the whole
//! history again. Every record has its checksum, and a read stops at the first that isn't whole (a
//! write a crash or a full disk cut short) with everything before it. Restoring opens the file as
//! it is and replays the operations into a fresh history: they can be reviewed, undone or saved,
//! and the file itself is never written until they are.
//!
//! The phones' sessions also keep the base, the document's bytes the edits were made on, beside
//! the journal (`keep_base`), so the edits replay onto it whatever happened to the file since. An
//! encrypted document's journal is sealed (`Seal`): its records are encrypted with a key made from
//! the document's own file key, which only its password gives, and the base is the encrypted file.

use super::EditDoc;
use super::ops::Op;
use super::sign::Ink;
use crate::pdf::Source;
use crate::util::Bytes;
use reader_core::{Error, ErrorKind, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The first line's tag (the format's name and version).
const MAGIC: &str = "reader.journal/1";
/// The tags of the records after the first: a `Change` as JSON, or sealed.
const PLAIN: u8 = b'+';
const SEALED: u8 = b'*';
/// What a journal file's name ends with.
pub const EXT: &str = "journal";

/// Which file, exactly.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub path: PathBuf,
    pub size: u64,
    /// Modified time, nanoseconds since 1970 (0 when unknown).
    pub mtime: i128,
    /// SHA-256 (hex) of the size and the first and last 64 KiB.
    pub hash: String,
}

impl Identity {
    /// The file open as `f` as it is now (a descriptor's, which has no path), named `path`.
    pub fn of_open(path: &Path, f: &std::fs::File) -> std::io::Result<Identity> {
        let size = f.metadata()?.len();
        let n = size.min(64 << 10) as usize;
        let mut head = vec![0; n];
        let mut tail = vec![0; n];
        read_at(f, &mut head, 0)?;
        read_at(f, &mut tail, size - n as u64)?;
        let mut h = Sha256::new();
        h.update(size.to_le_bytes());
        h.update(&head);
        h.update(&tail);
        Ok(Identity { path: path.to_path_buf(), size, mtime: 0, hash: hex(&h.finalize()[..16]) })
    }

    /// Whether `other` holds the same bytes, as far as an identity tells (its size and hash; the
    /// modified time aside).
    pub fn same(&self, other: &Identity) -> bool {
        self.size == other.size && self.hash == other.hash
    }

    /// The file at `path` as it is on disk now.
    pub fn of(path: &Path) -> std::io::Result<Identity> {
        let bytes = Bytes::open(path).map_err(|e| std::io::Error::other(e.to_string()))?;
        Ok(Identity::from_bytes(path, bytes.as_ref(), mtime(path)))
    }

    /// The file `path` whose content is `data` (as it was opened).
    pub fn from_bytes(path: &Path, data: &[u8], mtime: i128) -> Identity {
        let n = data.len().min(64 << 10);
        let mut h = Sha256::new();
        h.update((data.len() as u64).to_le_bytes());
        h.update(&data[..n]);
        h.update(&data[data.len() - n..]);
        Identity { path: path.to_path_buf(), size: data.len() as u64, mtime, hash: hex(&h.finalize()[..16]) }
    }
}

fn read_at(f: &std::fs::File, buf: &mut [u8], at: u64) -> std::io::Result<()> {
    #[cfg(unix)]
    return std::os::unix::fs::FileExt::read_exact_at(f, buf, at);
    #[cfg(not(unix))]
    {
        use std::io::{Read, Seek, SeekFrom};
        let mut f = f;
        f.seek(SeekFrom::Start(at))?;
        f.read_exact(buf)
    }
}

fn mtime(path: &Path) -> i128 {
    std::fs::metadata(path).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos() as i128)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// A document pages came from, after the first (inserted from a file, or a blank page made in
/// memory).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Extra {
    File(Identity),
    Bytes(#[serde(with = "crate::util::b64")] Vec<u8>),
}

/// What a record after the first does (`Log`), folded onto what came before it in order:
/// operations applied, the last ones undone, a document pages came from added.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Change {
    Ops(#[serde(serialize_with = "ser_ops", deserialize_with = "de_ops")] Vec<Op>),
    Undo(usize),
    Source(Extra),
}

/// A sealed journal's salt, from which with the document's file key its records' keys are made.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Seal {
    #[serde(with = "crate::util::b64")]
    salt: Vec<u8>,
}

/// One operation, with what serde leaves out of it: an imported signature's PNG.
#[derive(Serialize, Deserialize)]
struct Entry {
    op: Op,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    png: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Journal {
    pub file: Identity,
    pub sources: Vec<Extra>,
    #[serde(serialize_with = "ser_ops", deserialize_with = "de_ops")]
    pub ops: Vec<Op>,
    /// When it was written, seconds since 1970.
    pub written: u64,
    /// The process that wrote it (one still running is another window's, not a crash's).
    pub pid: u32,
    /// The file the edits belong to, when it isn't `file.path`: a save wrote the document to
    /// another file, or over it whole, so the bytes the operations replay on are kept there or
    /// beside this journal (`remove`). None: the file at `file.path` is the document.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    /// The file still begins with the document as opened, for this many bytes: the base is their
    /// beginning (a save appended its update). None: `file` is the base whole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appended: Option<u64>,
    /// The document's file as it was left, when `path` is some: what a restore checks is still
    /// there (the base itself is ours, a copy or the file from before a save).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk: Option<Identity>,
    /// Sealed: the first record holds no operations or sources, the records after it hold them
    /// encrypted (`unseal`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seal: Option<Seal>,
    /// A sealed journal's records not yet opened.
    #[serde(skip)]
    sealed: Vec<Vec<u8>>,
}

fn ser_ops<S: serde::Serializer>(ops: &[Op], s: S) -> std::result::Result<S::Ok, S::Error> {
    use serde::ser::SerializeSeq;
    let mut seq = s.serialize_seq(Some(ops.len()))?;
    for op in ops {
        let png = match op {
            Op::AddSignature { sig, .. } => match &sig.ink {
                Ink::Image { png } => Some(crate::util::b64::encode(png)),
                _ => None,
            },
            Op::AddStamp { look: super::stamps::Look::Image { png, .. }, .. } => Some(crate::util::b64::encode(png)),
            _ => None,
        };
        seq.serialize_element(&Entry { op: op.clone(), png })?;
    }
    seq.end()
}

fn de_ops<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Vec<Op>, D::Error> {
    let entries = Vec::<Entry>::deserialize(d)?;
    entries
        .into_iter()
        .map(|mut e| {
            if let (Some(p), Op::AddSignature { sig, .. }) = (&e.png, &mut e.op)
                && let Ink::Image { png } = &mut sig.ink
            {
                *png = crate::util::b64::decode(p).ok_or_else(|| serde::de::Error::custom("a signature's image isn't base64"))?;
            }
            if let (Some(p), Op::AddStamp { look: super::stamps::Look::Image { png, .. }, .. }) = (&e.png, &mut e.op) {
                *png = crate::util::b64::decode(p).ok_or_else(|| serde::de::Error::custom("a stamp's image isn't base64"))?;
            }
            Ok(e.op)
        })
        .collect()
}

/// Whether the files a journal names are still the ones its edits were made on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fit {
    Same,
    /// It's there but different: what changed, in words.
    Changed(String),
    Missing,
}

fn bad(why: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidPdf, format!("recovery journal: {}", why.into()))
}

/// Whether the desktop may journal `doc`'s edits (its journals are written whole, in the clear,
/// with no base kept): not when any of its documents is encrypted (read repaired too), since the
/// journal would keep in clear what was typed into it (form values, text, notes); nor while a
/// redaction is waiting to be saved over images, since it holds their pixels as they were,
/// unredacted (the journal written before it stays until the save). The phones' sessions journal
/// both (`Log`): sealed, and beside a base that holds those pixels anyway.
pub fn allowed(doc: &EditDoc) -> bool {
    (0..doc.source_count()).all(|i| !doc.source(i).trailer.encrypted) && !doc.history().iter().any(|o| matches!(o, Op::Redact { images, .. } if !images.is_empty()))
}

// A browser tab has no process id (std::process::id panics on wasm); its storage
// key, not this field, separates a live tab's journal from another tab's.
fn writer_pid() -> u32 {
    #[cfg(target_arch = "wasm32")]
    { 0 }
    #[cfg(not(target_arch = "wasm32"))]
    { std::process::id() }
}

impl Journal {
    /// The journal of `doc`'s edits so far. Its file is source 0's, as it was opened (`mtime`:
    /// the file's when opened, so a later change on disk shows).
    pub fn of(doc: &EditDoc, mtime: i128) -> Result<Journal> {
        if !allowed(doc) {
            return Err(bad("an encrypted document's edits, and a redaction waiting to be saved, aren't journaled"));
        }
        let path = |s: &Source| s.path.clone().ok_or_else(|| bad("a document without a file can't be journaled"));
        let first = doc.source(0);
        let file = Identity::from_bytes(&path(first)?, first.data(), mtime);
        let sources = (1..doc.source_count())
            .map(|i| {
                let s = doc.source(i);
                match &s.path {
                    Some(p) => Extra::File(Identity::from_bytes(p, s.data(), self::mtime(p))),
                    None => Extra::Bytes(s.data().to_vec()),
                }
            })
            .collect();
        let written = reader_core::par::SystemTime::now().duration_since(reader_core::par::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        Ok(Journal { file, sources, ops: doc.history().to_vec(), written, pid: writer_pid(), path: None, appended: None, disk: None, seal: None, sealed: Vec::new() })
    }

    /// The journal of `doc`'s edits made on `file` (its base's identity, by the name the app knows
    /// the document by): every document pages came from after the first as its bytes (on a phone,
    /// another app's file, which may not be there again). Any document's: whether it may be kept
    /// in the clear is the caller's to tell (`Log::create` seals it).
    pub fn of_edits(doc: &EditDoc, file: Identity) -> Journal {
        let sources = (1..doc.source_count()).map(|i| Extra::Bytes(doc.source(i).data().to_vec())).collect();
        let written = reader_core::par::SystemTime::now().duration_since(reader_core::par::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        Journal { file, sources, ops: doc.history().to_vec(), written, pid: writer_pid(), path: None, appended: None, disk: None, seal: None, sealed: Vec::new() }
    }

    /// The journal of `doc`'s edits as the file at `path` now stands after a save: the operations
    /// still replay on the document as it was opened, so `appended` tells that the file begins
    /// with those bytes (the save appended its update to a copy of them), and otherwise the base
    /// is kept where it still is (the file opened, which a Save As leaves) or beside the journal
    /// (a save that wrote over it). `dir` is the journal's folder.
    pub fn of_saved(doc: &EditDoc, path: &Path, appended: bool, dir: &Path) -> Result<Journal> {
        let mut j = Self::of(doc, 0)?;
        let base = doc.source(0).data();
        if appended {
            j.file = Identity::from_bytes(path, base, mtime(path));
            j.appended = Some(base.len() as u64);
            j.path = None;
            j.disk = Some(Identity::of(path).map_err(|e| bad(format!("{}: {e}", path.display())))?);
            return Ok(j);
        }
        // The file no longer begins with the document as opened: its bytes as they were, from the
        // file it was opened from (a Save As leaves it) or a copy kept with the journal.
        let was = doc.source(0).path.clone().filter(|p| p.is_file());
        let intact = was.as_deref().filter(|p| Identity::of(p).is_ok_and(|id| id.hash == Identity::from_bytes(p, base, 0).hash));
        let base_path = match intact {
            Some(p) => p.to_path_buf(),
            None => {
                ensure_dir(dir).map_err(|e| bad(format!("{}: {e}", dir.display())))?;
                let copy = dir.join(format!("{}.base", file_name(path)));
                // Written once per document, not once per journal: a big one is not copied again
                // every quiet second. (Its hash is its bytes'; the journal's writes are atomic.)
                if !Identity::of(&copy).is_ok_and(|id| id.hash == Identity::from_bytes(&copy, base, 0).hash) {
                    crate::pdf::durable::write(&copy, base).map_err(|e| bad(format!("keeping the document's bytes: {e}")))?;
                }
                copy
            }
        };
        j.file = Identity::from_bytes(&base_path, base, mtime(&base_path));
        j.path = Some(path.to_path_buf());
        j.disk = Some(Identity::of(path).map_err(|e| bad(format!("{}: {e}", path.display())))?);
        Ok(j)
    }

    /// The document's file: where a restored tab points, and its saves go.
    pub fn document_path(&self) -> &Path {
        self.path.as_deref().unwrap_or(&self.file.path)
    }

    /// `reader.journal/1 <sha256 of the body> <its length>\n` then the body (JSON).
    pub fn encode(&self) -> Vec<u8> {
        let body = serde_json::to_vec(self).unwrap_or_default();
        let mut out = format!("{MAGIC} {} {}\n", hex(&Sha256::digest(&body)), body.len()).into_bytes();
        out.extend_from_slice(&body);
        out
    }

    /// The first record, then each record after it (`Log`) folded on, up to the first that isn't
    /// whole: a write a crash or a full disk cut short, which loses only what it would have added.
    /// A sealed journal's records are kept for `unseal`.
    pub fn decode(bytes: &[u8]) -> Result<Journal> {
        let nl = bytes.iter().position(|b| *b == b'\n').ok_or_else(|| bad("no header"))?;
        let head = std::str::from_utf8(&bytes[..nl]).map_err(|_| bad("a header that isn't text"))?;
        let mut parts = head.split(' ');
        if parts.next() != Some(MAGIC) {
            return Err(bad(format!("not a journal this version reads ({head:.40})")));
        }
        let (Some(sum), Some(len)) = (parts.next(), parts.next().and_then(|l| l.parse::<usize>().ok())) else { return Err(bad("a damaged header")) };
        let body = bytes[nl + 1..].get(..len).filter(|b| hex(&Sha256::digest(b)) == sum).ok_or_else(|| bad("its checksum doesn't match (a damaged file)"))?;
        let mut j: Journal = serde_json::from_slice(body).map_err(|e| bad(format!("doesn't read ({e})")))?;
        let mut rest = &bytes[nl + 1 + len..];
        while let Some((tag, body, next)) = next_record(rest) {
            match tag {
                PLAIN if j.seal.is_none() => {
                    if serde_json::from_slice(body).map_err(|e| bad(e.to_string())).and_then(|c| j.fold(c)).is_err() {
                        break;
                    }
                }
                SEALED if j.seal.is_some() => j.sealed.push(body.to_vec()),
                _ => break,
            }
            rest = next;
        }
        Ok(j)
    }

    fn fold(&mut self, c: Change) -> Result<()> {
        match c {
            Change::Ops(ops) => self.ops.extend(ops),
            Change::Undo(n) if n <= self.ops.len() => self.ops.truncate(self.ops.len() - n),
            Change::Undo(_) => return Err(bad("a record undoes more than there is")),
            Change::Source(s) => self.sources.push(s),
        }
        Ok(())
    }

    /// Open a sealed journal's records with `file_key`, its base's (`Source::file_key`). Nothing to
    /// do for one that isn't sealed.
    pub fn unseal(&mut self, file_key: &[u8]) -> Result<()> {
        let Some(seal) = &self.seal else { return Ok(()) };
        let key = SealKey::new(file_key, &seal.salt);
        let mut j = Journal { sealed: Vec::new(), ..self.clone() };
        for (i, r) in self.sealed.iter().enumerate() {
            let plain = key.open(i as u64, r).ok_or_else(|| bad("its edits don't open with this document's key (opened with another password, or damaged)"))?;
            j.fold(serde_json::from_slice(&plain).map_err(|e| bad(format!("a sealed record doesn't read ({e})")))?)?;
        }
        *self = j;
        Ok(())
    }

    /// Whether it holds records still sealed (`unseal`).
    pub fn sealed(&self) -> bool {
        !self.sealed.is_empty()
    }

    /// How many edits it holds: its operations, or while sealed its records (one at least when it
    /// holds any).
    pub fn edits(&self) -> usize {
        self.ops.len() + self.sealed.len()
    }

    pub fn read(file: &Path) -> Result<Journal> {
        let bytes = std::fs::read(file).map_err(|e| Error::new(ErrorKind::Io, format!("{}: {e}", file.display())))?;
        Journal::decode(&bytes)
    }

    /// Write it to `dir` atomically, as `file_name` of the document's path. The folder and the
    /// file are this user's only: a journal holds what was typed into the document.
    pub fn write(&self, dir: &Path) -> std::io::Result<PathBuf> {
        ensure_dir(dir)?;
        let file = dir.join(file_name(self.document_path()));
        crate::pdf::durable::write(&file, &self.encode())?;
        Ok(file)
    }

    /// Whether the document (and every file pages came from) is still as it was.
    pub fn fit(&self) -> Fit {
        match self.document_fit() {
            Fit::Same => {}
            other => return other,
        }
        let files = self.sources.iter().filter_map(|s| match s {
            Extra::File(id) => Some(id),
            Extra::Bytes(_) => None,
        });
        for id in files {
            match Identity::of(&id.path) {
                Err(_) => return Fit::Missing,
                Ok(now) if now.size != id.size || now.hash != id.hash => {
                    return Fit::Changed(format!("{} changed on disk since these edits were made", id.path.display()));
                }
                Ok(now) if id.mtime != 0 && now.mtime != id.mtime => {
                    return Fit::Changed(format!("{} was modified since these edits were made (its content looks the same)", id.path.display()));
                }
                Ok(_) => {}
            }
        }
        Fit::Same
    }

    /// The document itself: its file as it was left (`disk`), and the replay base (`file`)
    /// when it is a separate file (Save As from another file, or a kept `.base` copy).
    fn document_fit(&self) -> Fit {
        let check = |id: &Identity| match Identity::of(&id.path) {
            Err(_) => Fit::Missing,
            Ok(now) if now.size != id.size || now.hash != id.hash => Fit::Changed(format!("{} changed on disk since these edits were made", id.path.display())),
            Ok(now) if id.mtime != 0 && now.mtime != id.mtime => Fit::Changed(format!("{} was modified since these edits were made (its content looks the same)", id.path.display())),
            Ok(_) => Fit::Same,
        };
        if let Some(disk) = &self.disk {
            match check(disk) {
                Fit::Same => {}
                other => return other,
            }
        }
        // When `appended` is set, `file` is the prefix of `disk` already checked above.
        if self.appended.is_none() && self.disk.as_ref().is_none_or(|d| d.path != self.file.path) {
            return check(&self.file);
        }
        Fit::Same
    }

    /// The document as the edits were made on it, with the other sources added, ready for
    /// `replay`: its bytes as opened, which are the beginning of the file when a save appended
    /// to it (`appended`), or the file `file` names.
    pub fn open(&self, password: Option<&str>) -> Result<EditDoc> {
        let bytes = match self.appended {
            Some(len) => Arc::new(Bytes::prefix(&self.file.path, len)?),
            None => Arc::new(Bytes::open(&self.file.path)?),
        };
        let mut doc = super::open(bytes, password, Some(self.document_path()))?;
        for (i, s) in self.sources.iter().enumerate() {
            let (bytes, path) = match s {
                Extra::File(id) => (Arc::new(Bytes::open(&id.path)?), Some(id.path.as_path())),
                Extra::Bytes(b) => (Arc::new(Bytes::Owned(b.clone())), None),
            };
            doc.add_source(Arc::new(super::source(bytes, None, path, (i + 1) as u16)?));
        }
        Ok(doc)
    }

    /// Apply the operations to `doc` (from `open`), into its history. Stops at the first that
    /// no longer applies (the file changed under it): returns how many did, and why it stopped.
    pub fn replay(&self, doc: &mut EditDoc) -> (usize, Option<Error>) {
        for (i, op) in self.ops.iter().enumerate() {
            if let Err(e) = doc.apply(op.clone()) {
                return (i, Some(e));
            }
        }
        (self.ops.len(), None)
    }
}

/// A record after the first: `<tag> <sha256 of the body> <its length>\n` then the body.
fn record(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut out = format!("{} {} {}\n", tag as char, hex(&Sha256::digest(body)), body.len()).into_bytes();
    out.extend_from_slice(body);
    out
}

/// The record `bytes` begin with, whole (its checksum matches), and what follows it.
fn next_record(bytes: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let nl = bytes.iter().take(128).position(|b| *b == b'\n')?;
    let head = std::str::from_utf8(&bytes[..nl]).ok()?;
    let mut parts = head.split(' ');
    let tag = parts.next().filter(|t| t.len() == 1)?.as_bytes()[0];
    let (sum, len) = (parts.next()?, parts.next()?.parse::<usize>().ok()?);
    let body = bytes[nl + 1..].get(..len)?;
    (hex(&Sha256::digest(body)) == sum).then(|| (tag, body, &bytes[nl + 1 + len..]))
}

/// A sealed journal's keys, made from the document's file key and the journal's salt: its records
/// are encrypted (AES-256 in counter mode, a random counter each) then authenticated (HMAC-SHA-256
/// over the record's place, counter and ciphertext, so none can be swapped or moved).
struct SealKey {
    enc: zeroize::Zeroizing<[u8; 32]>,
    mac: zeroize::Zeroizing<[u8; 32]>,
}

impl SealKey {
    fn new(file_key: &[u8], salt: &[u8]) -> SealKey {
        use crate::pdf::crypt::hmac;
        let derive = |what: &[u8]| zeroize::Zeroizing::new(hmac(file_key, &[b"reader.journal seal ", what, salt]));
        SealKey { enc: derive(b"enc"), mac: derive(b"mac") }
    }

    /// Record `i` sealed: its counter, ciphertext and tag.
    fn seal(&self, i: u64, plain: &[u8]) -> std::io::Result<Vec<u8>> {
        let mut iv = [0u8; 16];
        crate::pdf::crypt::random(&mut iv).map_err(|e| std::io::Error::other(e.message))?;
        let mut out = iv.to_vec();
        out.extend_from_slice(plain);
        crate::pdf::crypt::ctr(&self.enc, iv, &mut out[16..]);
        let tag = crate::pdf::crypt::hmac(self.mac.as_slice(), &[&i.to_le_bytes(), &out]);
        out.extend_from_slice(&tag);
        Ok(out)
    }

    fn open(&self, i: u64, sealed: &[u8]) -> Option<Vec<u8>> {
        let (body, tag) = sealed.split_at_checked(sealed.len().checked_sub(32).filter(|&n| n >= 16)?)?;
        let want = crate::pdf::crypt::hmac(self.mac.as_slice(), &[&i.to_le_bytes(), body]);
        // Compared in constant time: a forged tag learns nothing from how far it matched.
        if want.iter().zip(tag).fold(0u8, |a, (x, y)| a | (x ^ y)) != 0 {
            return None;
        }
        let mut plain = body[16..].to_vec();
        crate::pdf::crypt::ctr(&self.enc, body[..16].try_into().ok()?, &mut plain);
        Some(plain)
    }
}

/// A journal kept open to append each change to: the phones' sessions journal every change before
/// it returns. Its first record is the journal whole, written atomically; each change after appends
/// what it did as one record (the operations undone, documents added, operations applied), synced.
/// A record cut short (a crash, a full disk) is cut off again, and failing that is ignored when
/// read: the file always reads as the last change that was synced.
pub struct Log {
    file: std::fs::File,
    len: u64,
    /// What it holds: its operations' marks (`EditDoc::marks`) and how many documents pages came
    /// from after the first.
    marks: Vec<u64>,
    sources: usize,
    /// Operations it holds that were undone since: what writing it whole again would drop.
    dead: usize,
    /// A sealed one's key, and its next record's place.
    seal: Option<(SealKey, u64)>,
}

impl Log {
    /// Write `head` (`Journal::of_edits` of a document whose history has `marks`) to `file`
    /// atomically, then keep it open to append to. With `file_key` (an encrypted document's), sealed:
    /// its operations and documents go encrypted in the records after the first.
    pub fn create(file: &Path, head: &Journal, marks: &[u64], file_key: Option<&[u8]>) -> std::io::Result<Log> {
        let (bytes, seal) = match file_key {
            None => (head.encode(), None),
            Some(fk) => {
                let mut salt = [0u8; 16];
                crate::pdf::crypt::random(&mut salt).map_err(|e| std::io::Error::other(e.message))?;
                let key = SealKey::new(fk, &salt);
                let first = Journal { ops: Vec::new(), sources: Vec::new(), seal: Some(Seal { salt: salt.to_vec() }), ..head.clone() };
                let mut out = first.encode();
                let changes = head.sources.iter().cloned().map(Change::Source).chain((!head.ops.is_empty()).then(|| Change::Ops(head.ops.clone())));
                let mut n = 0;
                for c in changes {
                    out.extend(record(SEALED, &key.seal(n, &serde_json::to_vec(&c)?)?));
                    n += 1;
                }
                (out, Some((key, n)))
            }
        };
        ensure_dir(file.parent().unwrap_or(Path::new(".")))?;
        crate::pdf::durable::write(file, &bytes)?;
        let f = std::fs::OpenOptions::new().append(true).open(file)?;
        Ok(Log { file: f, len: bytes.len() as u64, marks: marks.to_vec(), sources: head.sources.len(), dead: 0, seal })
    }

    /// Append what `doc` did since the log last wrote, synced; nothing when it did nothing. On an
    /// error the log is as it was (or holds a record cut short, which a read ignores): the caller
    /// writes it whole again next (`create`).
    pub fn sync(&mut self, doc: &EditDoc) -> std::io::Result<()> {
        use std::io::Write;
        let marks = doc.marks();
        let keep = self.marks.iter().zip(marks).take_while(|(a, b)| a == b).count();
        let mut changes = Vec::new();
        if keep < self.marks.len() {
            changes.push(Change::Undo(self.marks.len() - keep));
        }
        changes.extend((self.sources + 1..doc.source_count()).map(|i| Change::Source(Extra::Bytes(doc.source(i).data().to_vec()))));
        if keep < marks.len() {
            changes.push(Change::Ops(doc.history()[keep..].to_vec()));
        }
        if changes.is_empty() {
            return Ok(());
        }
        let mut out = Vec::new();
        let mut n = self.seal.as_ref().map_or(0, |s| s.1);
        for c in &changes {
            let body = serde_json::to_vec(c)?;
            out.extend(match &self.seal {
                Some((key, _)) => record(SEALED, &key.seal(n, &body)?),
                None => record(PLAIN, &body),
            });
            n += 1;
        }
        // Synced before the change returns (`sync_data` is F_FULLFSYNC on Apple's systems): one write
        // and one flush, the folder untouched.
        if let Err(e) = self.file.write_all(&out).and_then(|_| self.file.sync_data()) {
            let _ = self.file.set_len(self.len).and_then(|_| self.file.sync_data());
            return Err(e);
        }
        self.len += out.len() as u64;
        self.dead += self.marks.len() - keep;
        self.marks = marks.to_vec();
        self.sources = doc.source_count() - 1;
        if let Some(s) = &mut self.seal {
            s.1 = n;
        }
        Ok(())
    }

    /// Whether it holds more undone operations than live ones (undo and redo back and forth): worth
    /// writing whole again.
    pub fn worth_rewriting(&self) -> bool {
        self.dead > 64 && self.dead > self.marks.len()
    }
}

/// The file the base of the journal `file` is kept in, beside it.
pub fn base_of(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(".base");
    PathBuf::from(name)
}

/// Keep `data`, the document as the edits were made on it, at `base`, unless it's there already:
/// once per document, not once per change. Copied from the file at `from` when it still holds
/// those bytes (APFS clones it, for nothing), else written from `data`; synced and renamed into
/// place either way, so a base that's there is whole.
pub fn keep_base(base: &Path, data: &[u8], from: Option<&Path>) -> std::io::Result<()> {
    let want = Identity::from_bytes(base, data, 0);
    if Identity::of(base).is_ok_and(|id| id.same(&want)) {
        return Ok(());
    }
    ensure_dir(base.parent().unwrap_or(Path::new(".")))?;
    // In the journal folder, this user's only: nothing is planted at the temporary name.
    let tmp = crate::pdf::durable::temp_beside(base, "base");
    let copied = (|| {
        std::fs::copy(from?, &tmp).ok()?;
        Identity::of(&tmp).is_ok_and(|id| id.same(&want)).then_some(())
    })()
    .is_some();
    if !copied {
        let _ = std::fs::remove_file(&tmp);
        return crate::pdf::durable::write(base, data);
    }
    let r = std::fs::File::open(&tmp).and_then(|f| f.sync_all()).and_then(|_| std::fs::rename(&tmp, base)).and_then(|_| crate::pdf::durable::sync_dir(base));
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

/// The journal file's name for the document at `path`.
pub fn file_name(path: &Path) -> String {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    format!("{}.{EXT}", hex(&Sha256::digest(abs.as_os_str().as_encoded_bytes())[..12]))
}

/// The journals in `dir`.
pub fn list(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == EXT)).collect()
}

/// Delete the journal of the document at `path` (saved, or its changes discarded), and the
/// bytes of the document as opened it may keep beside it (`base_of`, the same file).
pub fn remove(dir: &Path, path: &Path) -> std::io::Result<()> {
    let name = file_name(path);
    // The journal before its base, so none is left without the bytes its edits are on. A folder
    // that can't be written (chmod, a full disk) still lets its files be emptied: an empty journal
    // doesn't read, so it's gone all the same, and never offers again edits a save just wrote.
    let gone = |f: PathBuf| match std::fs::remove_file(&f) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => std::fs::OpenOptions::new().write(true).open(&f).and_then(|h| h.set_len(0).and_then(|_| h.sync_all())).map_err(|_| e),
        r => r,
    };
    gone(dir.join(&name))?;
    gone(dir.join(format!("{name}.base")))?;
    crate::pdf::durable::sync_dir(&dir.join("x"))
}

/// The bytes of the document as opened kept beside its journal (`Journal::of_saved`).
pub fn base_file(dir: &Path, path: &Path) -> PathBuf {
    dir.join(format!("{}.base", file_name(path)))
}

/// The journal folder, made if it isn't there, this user's only (a journal holds what was typed
/// into the document).
fn ensure_dir(dir: &Path) -> std::io::Result<()> {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(dir)
}
