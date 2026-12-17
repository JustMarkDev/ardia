use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::archive::{Sink, portable_piece, walk};
use super::{CHUNK, Folder, Limits, MANIFEST_FILE, MANIFEST_LIMIT, gunzip, hex, random_suffix};
use crate::fs_modes::{KEEPS_EXECUTE_BITS, NO_FOLLOW, NO_WAIT, OpenFlags, UnixMode, set_file_mode};

pub fn sha256_file(path: &Path) -> Option<String> {
    let mut file = OpenOptions::new()
        .read(true)
        .open_flags(NO_FOLLOW | NO_WAIT)
        .open(path)
        .ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; CHUNK];
    loop {
        let count = file.read(&mut buffer).ok()?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Some(hex(&hasher.finalize()))
}

fn anonymous_file(folder: &Path) -> Option<File> {
    let path = folder.join(format!(".snapshot-{}", random_suffix()));
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .unix_mode(0o600)
        .open_flags(NO_FOLLOW)
        .open(&path)
        .ok()?;
    std::fs::remove_file(&path).ok()?;
    Some(file)
}

pub struct Snapshot {
    pub file: File,
    pub sha: String,
}

pub fn snapshot(path: &Path, scratch: &Path, limits: &Limits) -> Option<Snapshot> {
    let mut input = OpenOptions::new()
        .read(true)
        .open_flags(NO_FOLLOW | NO_WAIT)
        .open(path)
        .ok()?;
    let meta = input.metadata().ok()?;
    if !meta.is_file() || meta.len() > limits.download {
        return None;
    }
    let mut output = anonymous_file(scratch)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; CHUNK];
    let mut total = 0u64;
    loop {
        let count = input.read(&mut buffer).ok()?;
        if count == 0 {
            break;
        }
        total += count as u64;
        if total > limits.download {
            return None;
        }
        output.write_all(&buffer[..count]).ok()?;
        hasher.update(&buffer[..count]);
    }
    output.seek(SeekFrom::Start(0)).ok()?;
    Some(Snapshot {
        file: output,
        sha: hex(&hasher.finalize()),
    })
}

pub(super) struct Extract<'a> {
    stage: &'a Path,
    out: Option<File>,
    canonical: Option<PathBuf>,
}

impl<'a> Extract<'a> {
    pub(super) fn new(stage: &'a Path) -> Self {
        Extract {
            stage,
            out: None,
            canonical: None,
        }
    }

    fn beneath(&mut self, path: &str) -> Result<PathBuf, String> {
        let escapes = || format!("{path} would land outside its folder");
        if !path.split('/').all(portable_piece) {
            return Err(escapes());
        }
        let root = match &self.canonical {
            Some(root) => root.clone(),
            None => {
                let root = std::fs::canonicalize(self.stage).map_err(|_| escapes())?;
                self.canonical = Some(root.clone());
                root
            }
        };
        let target = self.stage.join(path);
        let parent = target
            .parent()
            .and_then(|parent| std::fs::canonicalize(parent).ok())
            .ok_or_else(escapes)?;
        if parent != root && !parent.starts_with(&root) {
            return Err(escapes());
        }
        let leaf = target.file_name().ok_or_else(escapes)?;
        Ok(parent.join(leaf))
    }
}

impl Sink for Extract<'_> {
    fn folder(&mut self, path: &str) -> Result<(), String> {
        let target = self.beneath(path)?;
        std::fs::DirBuilder::new()
            .unix_mode(0o755)
            .create(target)
            .map_err(|e| format!("{path} couldn't be made ({e})"))
    }

    fn file(&mut self, path: &str) -> Result<(), String> {
        let target = self.beneath(path)?;
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .unix_mode(0o600)
            .open_flags(NO_FOLLOW)
            .open(target)
            .map_err(|e| format!("{path} couldn't be written ({e})"))?;
        self.out = Some(file);
        Ok(())
    }

    fn bytes(&mut self, path: &str, chunk: &[u8]) -> Result<(), String> {
        self.out
            .as_mut()
            .ok_or_else(|| format!("{path} couldn't be written"))?
            .write_all(chunk)
            .map_err(|e| format!("{path} couldn't be written ({e})"))
    }

    fn done(&mut self, path: &str, executable: bool) -> Result<(), String> {
        let file = self
            .out
            .take()
            .ok_or_else(|| format!("{path} couldn't be written"))?;
        set_file_mode(&file, if executable { 0o755 } else { 0o644 })
            .map_err(|_| format!("{path} couldn't be written"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinnedFile {
    pub digest: String,
    pub executable: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Pinned {
    pub(super) payload: String,
    pub(super) files: BTreeMap<String, PinnedFile>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PinnedRead {
    File(Vec<u8>),
    Missing,
    Refused,
    Mismatched,
}

impl Pinned {
    pub fn payload(&self) -> &str {
        &self.payload
    }

    pub fn file(&self, relative: &str) -> Option<&PinnedFile> {
        self.files.get(relative)
    }

    pub fn files(&self) -> impl Iterator<Item = (&String, &PinnedFile)> {
        self.files.iter()
    }

    pub fn matches(&self, relative: &str, bytes: &[u8]) -> bool {
        self.file(relative)
            .is_some_and(|pinned| pinned.digest == hex(&Sha256::digest(bytes)))
    }

    pub fn read(&self, folder: &Folder, relative: &str, limit: usize) -> PinnedRead {
        match folder.read_path_bounded(relative, limit) {
            Ok(Some(bytes)) if self.matches(relative, &bytes) => PinnedRead::File(bytes),
            Ok(Some(_)) => PinnedRead::Mismatched,
            Ok(None) if self.file(relative).is_some() => PinnedRead::Mismatched,
            Ok(None) => PinnedRead::Missing,
            Err(_) => PinnedRead::Refused,
        }
    }
}

pub struct PinnedHasher<'a, W> {
    inner: W,
    hasher: Sha256,
    expected: &'a PinnedFile,
}

impl<'a, W: Write> PinnedHasher<'a, W> {
    pub fn new(inner: W, expected: &'a PinnedFile) -> Self {
        PinnedHasher {
            inner,
            hasher: Sha256::new(),
            expected,
        }
    }

    pub fn matched(self) -> bool {
        hex(&self.hasher.finalize()) == self.expected.digest
    }
}

impl<W: Write> Write for PinnedHasher<'_, W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let count = self.inner.write(buf)?;
        self.hasher.update(&buf[..count]);
        Ok(count)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

struct DigestSink {
    lines: Vec<(String, String)>,
    files: BTreeMap<String, PinnedFile>,
    hasher: Sha256,
    keeps_execute_bits: bool,
}

impl DigestSink {
    fn new(keeps_execute_bits: bool) -> Self {
        DigestSink {
            lines: Vec::new(),
            files: BTreeMap::new(),
            hasher: Sha256::new(),
            keeps_execute_bits,
        }
    }
}

impl Sink for DigestSink {
    fn folder(&mut self, path: &str) -> Result<(), String> {
        self.lines.push((path.to_owned(), format!("d {path}\n")));
        Ok(())
    }

    fn file(&mut self, _: &str) -> Result<(), String> {
        self.hasher = Sha256::new();
        Ok(())
    }

    fn bytes(&mut self, _: &str, chunk: &[u8]) -> Result<(), String> {
        self.hasher.update(chunk);
        Ok(())
    }

    fn done(&mut self, path: &str, executable: bool) -> Result<(), String> {
        let digest = hex(&std::mem::take(&mut self.hasher).finalize());
        let executable = executable && self.keeps_execute_bits;
        let mode = if executable { "755" } else { "644" };
        self.lines
            .push((path.to_owned(), format!("f {mode} {digest} {path}\n")));
        self.files
            .insert(path.to_owned(), PinnedFile { digest, executable });
        Ok(())
    }
}

pub(super) fn digest_lines(mut lines: Vec<(String, String)>) -> String {
    lines.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    let mut hasher = Sha256::new();
    for (_, line) in lines {
        hasher.update(line.as_bytes());
    }
    hex(&hasher.finalize())
}

pub fn unpack(
    archive: &mut File,
    top: &str,
    stage: &Path,
    scratch: &Path,
    limits: &Limits,
) -> Result<(), String> {
    let mut tar = anonymous_file(scratch).ok_or("the download couldn't be unpacked")?;
    let inflation = gunzip(archive, &mut tar, limits)?;
    let mut sink = Extract::new(stage);
    walk(&mut tar, top, limits, &inflation, &mut sink)
}

pub const CANCELLED: &str = "Cancelled";

struct PinningExtract<'a> {
    extract: Extract<'a>,
    digest: DigestSink,
    manifest: Vec<u8>,
    cancelled: &'a dyn Fn() -> bool,
}

impl PinningExtract<'_> {
    fn go_on(&self) -> Result<(), String> {
        if (self.cancelled)() {
            return Err(CANCELLED.to_owned());
        }
        Ok(())
    }
}

impl Sink for PinningExtract<'_> {
    fn folder(&mut self, path: &str) -> Result<(), String> {
        self.go_on()?;
        self.extract.folder(path)?;
        self.digest.folder(path)
    }

    fn file(&mut self, path: &str) -> Result<(), String> {
        self.go_on()?;
        self.extract.file(path)?;
        self.digest.file(path)
    }

    fn bytes(&mut self, path: &str, chunk: &[u8]) -> Result<(), String> {
        if path == MANIFEST_FILE {
            if self.manifest.len() + chunk.len() > MANIFEST_LIMIT as usize {
                return Err(format!("its {MANIFEST_FILE} is too big"));
            }
            self.manifest.extend_from_slice(chunk);
        }
        self.extract.bytes(path, chunk)?;
        self.digest.bytes(path, chunk)
    }

    fn done(&mut self, path: &str, executable: bool) -> Result<(), String> {
        self.extract.done(path, executable)?;
        self.digest.done(path, executable)
    }
}

pub struct Unpacked {
    pub pinned: Pinned,
    pub manifest: Vec<u8>,
}

pub fn unpack_pinned(
    archive: &mut File,
    top: &str,
    stage: &Path,
    scratch: &Path,
    limits: &Limits,
    cancelled: &dyn Fn() -> bool,
) -> Result<Unpacked, String> {
    let mut tar = anonymous_file(scratch).ok_or("the download couldn't be unpacked")?;
    let inflation = gunzip(archive, &mut tar, limits)?;
    let mut sink = PinningExtract {
        extract: Extract::new(stage),
        digest: DigestSink::new(KEEPS_EXECUTE_BITS),
        manifest: Vec::new(),
        cancelled,
    };
    walk(&mut tar, top, limits, &inflation, &mut sink)?;
    Ok(Unpacked {
        pinned: Pinned {
            payload: digest_lines(sink.digest.lines),
            files: sink.digest.files,
        },
        manifest: sink.manifest,
    })
}

pub(super) fn archive_payload(
    archive: &mut File,
    top: &str,
    scratch: &Path,
    limits: &Limits,
) -> Option<Pinned> {
    archive_payload_as(archive, top, scratch, limits, KEEPS_EXECUTE_BITS)
}

pub(super) fn archive_payload_as(
    archive: &mut File,
    top: &str,
    scratch: &Path,
    limits: &Limits,
    keeps_execute_bits: bool,
) -> Option<Pinned> {
    let mut tar = anonymous_file(scratch)?;
    let inflation = gunzip(archive, &mut tar, limits).ok()?;
    let mut sink = DigestSink::new(keeps_execute_bits);
    walk(&mut tar, top, limits, &inflation, &mut sink).ok()?;
    Some(Pinned {
        payload: digest_lines(sink.lines),
        files: sink.files,
    })
}
