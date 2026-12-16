use std::collections::{BTreeMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use futures::AsyncReadExt as _;
use http_client::{AsyncBody, HttpClient, HttpRequestExt as _, Method, RedirectPolicy, Request};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::beneath::{Folder, file_stamp};
use super::folders::is_name;
use super::folders::{OFFICIAL_PREFIX, PinEntry};
use super::os_fs::{EntryKind, EntryStamp, FileLock, is_real_folder, is_reparse, pointer};
use super::v3::manifest::MANIFEST_FILE;
use crate::fs_modes::{
    KEEPS_EXECUTE_BITS, NO_FOLLOW, NO_WAIT, OpenFlags, UnixMode, mode_of, pinned_executable,
    set_file_mode, set_mode,
};

pub const IDLE_TIMEOUT: Duration = Duration::from_secs(60);
pub const DEADLINE: Duration = Duration::from_secs(900);
pub const ACTIVE: &str = "active";
pub const ARCHIVE_SUFFIX: &str = ".tar.gz";
pub const SOURCE_KEY: &str = "officialPluginsFrom";
const BLOCK: usize = 512;
const CHUNK: usize = 1 << 20;
const STEP: usize = 4 << 10;
const MANIFEST_LIMIT: u64 = 256 * 1024;
const MAX_REDIRECTS: usize = 10;
const CACHES: &str = "__pycache__";
const RESERVED: [&str; 3] = [".leases", ".after-update", ".after-update-claim"];
const INSTANCE_KEYS: [&str; 15] = [
    "jsLocation",
    "chromiumSwitches",
    "downloadsDir",
    "updateFeed",
    "allowAudio",
    "allowOcclusion",
    "releaseNotes",
    "cliHome",
    "cliBinDir",
    "cliUrl",
    "syncFolder",
    "sharedFolders",
    "importSourceDir",
    "importSafariHome",
    SOURCE_KEY,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub download: u64,
    pub expanded: u64,
    pub entries: usize,
    pub depth: usize,
    pub ratio: u64,
    pub entry_ratio: u64,
    pub ratio_floor: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            download: 512 << 20,
            expanded: 1 << 30,
            entries: 20_000,
            depth: 32,
            ratio: 100,
            entry_ratio: 200,
            ratio_floor: 4 << 20,
        }
    }
}

impl Limits {
    fn expanded_allowed(&self, compressed: u64) -> u64 {
        self.expanded
            .min(self.ratio_floor.max(compressed.saturating_mul(self.ratio)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FetchCode {
    Offline,
    Failed,
    Verify,
    Cancelled,
    Unsupported,
}

impl FetchCode {
    pub fn reason(self) -> &'static str {
        match self {
            FetchCode::Offline => {
                "Couldn't download it. Check your internet connection, then try again."
            }
            FetchCode::Failed => "Couldn't download it. Try again.",
            FetchCode::Verify => {
                "The download didn't match the copy this version of Ardia trusts, so it wasn't installed."
            }
            FetchCode::Cancelled => "Cancelled.",
            FetchCode::Unsupported => "Not available in this version of Ardia.",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FetchCause {
    Permission,
    Disk,
    Folder,
    Mismatch,
    Unpack,
    Server,
    Network,
    Timeout,
    Io,
    Other,
}

impl FetchCause {
    pub fn count_field(self) -> &'static str {
        match self {
            FetchCause::Permission => "official_fetch_cause_permission",
            FetchCause::Disk => "official_fetch_cause_disk",
            FetchCause::Folder => "official_fetch_cause_folder",
            FetchCause::Mismatch => "official_fetch_cause_mismatch",
            FetchCause::Unpack => "official_fetch_cause_unpack",
            FetchCause::Server => "official_fetch_cause_server",
            FetchCause::Network => "official_fetch_cause_network",
            FetchCause::Timeout => "official_fetch_cause_timeout",
            FetchCause::Io => "official_fetch_cause_io",
            FetchCause::Other => "official_fetch_cause_other",
        }
    }

    #[cfg(windows)]
    pub fn of_errno(code: i32) -> Self {
        const ACCESS_DENIED: i32 = 5;
        const NOT_SAME_DEVICE: i32 = 17;
        const HANDLE_DISK_FULL: i32 = 39;
        const FILE_EXISTS: i32 = 80;
        const DISK_FULL: i32 = 112;
        const WRITE_PROTECT: i32 = 19;
        const DIR_NOT_EMPTY: i32 = 145;
        const ALREADY_EXISTS: i32 = 183;
        const DIRECTORY: i32 = 267;
        match code {
            ACCESS_DENIED => FetchCause::Permission,
            HANDLE_DISK_FULL | DISK_FULL | WRITE_PROTECT => FetchCause::Disk,
            NOT_SAME_DEVICE | FILE_EXISTS | DIR_NOT_EMPTY | ALREADY_EXISTS | DIRECTORY => {
                FetchCause::Folder
            }
            _ => FetchCause::Io,
        }
    }

    #[cfg(unix)]
    pub fn of_errno(code: i32) -> Self {
        match code {
            libc::EACCES | libc::EPERM => FetchCause::Permission,
            libc::ENOSPC | libc::EDQUOT | libc::EROFS => FetchCause::Disk,
            libc::EXDEV | libc::ENOTDIR | libc::ELOOP | libc::EEXIST | libc::ENOTEMPTY => {
                FetchCause::Folder
            }
            _ => FetchCause::Io,
        }
    }

    pub fn of_file(error: &std::io::Error) -> Self {
        match error.raw_os_error() {
            Some(code) => Self::of_errno(code),
            None if error.kind() == std::io::ErrorKind::PermissionDenied => FetchCause::Permission,
            None => FetchCause::Io,
        }
    }

    pub fn of_transfer(error: &(dyn std::error::Error + 'static)) -> Self {
        if let Some(http) = error.downcast_ref::<reqwest::Error>() {
            return if http.is_timeout() {
                FetchCause::Timeout
            } else {
                FetchCause::Network
            };
        }
        if let Some(io) = error.downcast_ref::<std::io::Error>() {
            if io.kind() == std::io::ErrorKind::TimedOut {
                return FetchCause::Timeout;
            }
            if let Some(inner) = io.get_ref() {
                return Self::of_transfer(inner);
            }
        }
        error
            .source()
            .map_or(FetchCause::Network, Self::of_transfer)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FetchFailure {
    pub code: FetchCode,
    pub cause: FetchCause,
    pub detail: String,
}

impl FetchFailure {
    pub fn cause_count(&self) -> Option<&'static str> {
        (self.code != FetchCode::Cancelled).then(|| self.cause.count_field())
    }
}

fn failed(code: FetchCode, cause: FetchCause, detail: impl Into<String>) -> FetchFailure {
    FetchFailure {
        code,
        cause,
        detail: detail.into(),
    }
}

pub fn is_sha(text: &str) -> bool {
    text.len() == 64
        && text
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
}

pub fn folder_id(sha: &str) -> String {
    format!("{OFFICIAL_PREFIX}{sha}")
}

pub fn sha_of_folder_id(id: &str) -> Option<&str> {
    id.strip_prefix(OFFICIAL_PREFIX).filter(|s| is_sha(s))
}

const COMMA_KEYS: [&str; 11] = [
    "chromiumSwitches",
    "downloadsDir",
    "updateFeed",
    "cliHome",
    "cliBinDir",
    "cliUrl",
    "syncFolder",
    "sharedFolders",
    "importSourceDir",
    "importSafariHome",
    SOURCE_KEY,
];

pub fn instance_value(text: &str, key: &str) -> Option<String> {
    let mut pieces: Vec<String> = Vec::new();
    let mut previous: Option<String> = None;
    for piece in text.split(',') {
        let head = piece.split('=').next().unwrap_or("").trim().to_owned();
        if !INSTANCE_KEYS.contains(&head.as_str())
            && previous.as_deref().is_some_and(|p| COMMA_KEYS.contains(&p))
        {
            if let Some(last) = pieces.last_mut() {
                last.push(',');
                last.push_str(piece);
            }
            continue;
        }
        pieces.push(piece.to_owned());
        previous = Some(head);
    }
    pieces.iter().find_map(|piece| {
        let (name, value) = piece.split_once('=')?;
        let value = value.trim();
        (name.trim() == key && !value.is_empty()).then(|| value.to_owned())
    })
}

pub fn instance_source(text: &str) -> Option<PathBuf> {
    instance_value(text, SOURCE_KEY)
        .map(|value| PathBuf::from(value.strip_prefix("file://").unwrap_or(&value)))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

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

fn random_suffix() -> String {
    format!("{}-{}", std::process::id(), uuid::Uuid::new_v4().simple())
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

#[derive(Default)]
pub struct Inflation {
    produced: Vec<u64>,
    consumed: Vec<u64>,
}

impl Inflation {
    fn new() -> Self {
        Inflation {
            produced: vec![0],
            consumed: vec![0],
        }
    }

    fn mark(&mut self, produced: u64, consumed: u64) {
        self.produced.push(produced);
        self.consumed.push(consumed);
    }

    fn compressed(&self, start: u64, end: u64) -> u64 {
        let low = self
            .produced
            .partition_point(|p| *p <= start)
            .saturating_sub(1);
        let first = self
            .produced
            .partition_point(|p| *p < end)
            .min(self.produced.len() - 1);
        self.consumed[first]
            .saturating_sub(self.consumed[low])
            .max(1)
    }
}

struct Counted<R> {
    inner: R,
    consumed: u64,
}

impl<R: BufRead> Read for Counted<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let count = self.inner.read(buf)?;
        self.consumed += count as u64;
        Ok(count)
    }
}

impl<R: BufRead> BufRead for Counted<R> {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        self.inner.fill_buf()
    }

    fn consume(&mut self, amount: usize) {
        self.consumed += amount as u64;
        self.inner.consume(amount);
    }
}

pub fn gunzip(input: &mut File, output: &mut File, limits: &Limits) -> Result<Inflation, String> {
    input
        .seek(SeekFrom::Start(0))
        .map_err(|_| "the download couldn't be read".to_owned())?;
    let size = input
        .metadata()
        .map_err(|_| "the download couldn't be read".to_owned())?
        .len();
    let mut magic = [0u8; 3];
    if input.read_exact(&mut magic).is_err() || magic != [0x1f, 0x8b, 8] {
        return Err("the download isn't a gzip file".into());
    }
    input
        .seek(SeekFrom::Start(0))
        .map_err(|_| "the download couldn't be read".to_owned())?;
    let allowed = limits.expanded_allowed(size);
    let counted = Counted {
        inner: BufReader::with_capacity(CHUNK, &*input),
        consumed: 0,
    };
    let mut decoder = flate2::bufread::GzDecoder::new(counted);
    let mut inflation = Inflation::new();
    let mut buffer = vec![0u8; STEP];
    let mut written = 0u64;
    loop {
        let count = match decoder.read(&mut buffer) {
            Ok(count) => count,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                return Err("the download ends too soon".into());
            }
            Err(_) => return Err("the download is damaged".into()),
        };
        if count == 0 {
            break;
        }
        written += count as u64;
        inflation.mark(written, decoder.get_ref().consumed);
        if written > limits.expanded {
            return Err(format!(
                "the download unpacks to more than {} MB",
                limits.expanded >> 20
            ));
        }
        if written > allowed {
            return Err(format!(
                "the download unpacks to more than {} times its size",
                limits.ratio
            ));
        }
        output
            .write_all(&buffer[..count])
            .map_err(|e| format!("the download couldn't be unpacked ({e})"))?;
    }
    let mut rest = decoder.into_inner();
    let trailing = rest.fill_buf().map(|b| !b.is_empty()).unwrap_or(true);
    if trailing || rest.consumed != size {
        return Err("the download has data after its archive".into());
    }
    Ok(inflation)
}

struct Header {
    path: String,
    kind: u8,
    mode: u64,
    size: u64,
}

fn octal(bytes: &[u8]) -> Option<u64> {
    let mut value = 0u64;
    let mut seen = false;
    for &byte in bytes {
        if byte == 0 || byte == b' ' {
            if seen {
                break;
            }
            continue;
        }
        if !(b'0'..=b'7').contains(&byte) {
            return None;
        }
        seen = true;
        value = value * 8 + u64::from(byte - b'0');
        if value >= 1 << 40 {
            return None;
        }
    }
    Some(value)
}

fn text(bytes: &[u8]) -> Option<String> {
    let used = bytes.split(|b| *b == 0).next().unwrap_or(&[]);
    String::from_utf8(used.to_vec()).ok()
}

fn header(raw: &[u8]) -> Option<Option<Header>> {
    if raw.iter().all(|b| *b == 0) {
        return Some(None);
    }
    let sum = octal(&raw[148..156])?;
    let computed: u64 = raw
        .iter()
        .enumerate()
        .map(|(i, b)| {
            if (148..156).contains(&i) {
                0x20
            } else {
                u64::from(*b)
            }
        })
        .sum();
    if computed != sum {
        return None;
    }
    let name = text(&raw[0..100])?;
    let mode = octal(&raw[100..108])?;
    let size = octal(&raw[124..136])?;
    let mut path = name;
    if &raw[257..262] == b"ustar"
        && let Some(prefix) = text(&raw[345..500]).filter(|p| !p.is_empty())
    {
        path = format!("{prefix}/{path}");
    }
    Some(Some(Header {
        path,
        kind: raw[156],
        mode,
        size,
    }))
}

fn parts(path: &str, top: &str, depth: usize) -> Option<Vec<String>> {
    let trimmed = path.trim_end_matches('/');
    let pieces: Vec<&str> = trimmed.split('/').collect();
    if pieces.first() != Some(&top) || pieces.len() > depth {
        return None;
    }
    if !pieces.iter().all(|piece| portable_piece(piece)) {
        return None;
    }
    Some(pieces[1..].iter().map(|s| (*s).to_owned()).collect())
}

const WINDOWS_DEVICES: [&str; 4] = ["con", "prn", "aux", "nul"];

fn windows_device(piece: &str) -> bool {
    let stem = folded(piece.split('.').next().unwrap_or_default().trim_end());
    WINDOWS_DEVICES.contains(&stem.as_str())
        || ["com", "lpt"].iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|rest| {
                rest.chars().count() == 1
                    && rest
                        .chars()
                        .all(|c| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³'))
            })
        })
}

fn portable_piece(piece: &str) -> bool {
    let mut components = Path::new(piece).components();
    !piece.is_empty()
        && piece != "."
        && piece != ".."
        && piece.len() <= 255
        && !piece
            .chars()
            .any(|c| (c as u32) < 0x20 || c as u32 == 0x7f || c == '\\' || c == ':')
        && !piece.ends_with(['.', ' '])
        && !windows_device(piece)
        && matches!(components.next(), Some(std::path::Component::Normal(_)))
        && components.next().is_none()
}

fn pax_path(bytes: &[u8]) -> Option<Option<String>> {
    let mut path = None;
    let mut at = 0;
    while at < bytes.len() {
        let space = at + bytes[at..].iter().position(|b| *b == b' ')?;
        let length: usize = std::str::from_utf8(&bytes[at..space]).ok()?.parse().ok()?;
        if length <= space - at + 1 || length > bytes.len() - at || bytes[at + length - 1] != b'\n'
        {
            return None;
        }
        let record = &bytes[space + 1..at + length - 1];
        let equals = record.iter().position(|b| *b == b'=')?;
        let key = std::str::from_utf8(&record[..equals]).ok()?;
        if key == "size" || key == "linkpath" {
            return None;
        }
        if key == "path" {
            path = Some(String::from_utf8(record[equals + 1..].to_vec()).ok()?);
        }
        at += length;
    }
    Some(path)
}

fn folded(name: &str) -> String {
    name.to_lowercase()
}

trait Sink {
    fn folder(&mut self, path: &str) -> Result<(), String>;
    fn file(&mut self, path: &str) -> Result<(), String>;
    fn bytes(&mut self, path: &str, chunk: &[u8]) -> Result<(), String>;
    fn done(&mut self, path: &str, executable: bool) -> Result<(), String>;
}

fn read_exactly(tar: &mut File, count: usize, position: &mut u64) -> Option<Vec<u8>> {
    let mut bytes = vec![0u8; count];
    tar.read_exact(&mut bytes).ok()?;
    *position += count as u64;
    Some(bytes)
}

fn walk(
    tar: &mut File,
    top: &str,
    limits: &Limits,
    inflation: &Inflation,
    sink: &mut dyn Sink,
) -> Result<(), String> {
    tar.seek(SeekFrom::Start(0))
        .map_err(|_| "the download couldn't be unpacked".to_owned())?;
    let mut position = 0u64;
    let mut seen: HashSet<String> = HashSet::new();
    let mut folders: HashSet<String> = HashSet::from([String::new()]);
    let mut files: HashSet<String> = HashSet::new();
    let mut total = 0u64;
    let mut entries = 0usize;
    let mut next_path: Option<String> = None;
    let too_many = || format!("the archive has more than {} entries", limits.entries);
    loop {
        let raw = read_exactly(tar, BLOCK, &mut position).ok_or("the archive ends too soon")?;
        let entry = match header(&raw).ok_or("the archive is damaged")? {
            Some(entry) => entry,
            None => break,
        };
        entries += 1;
        if entries > limits.entries {
            return Err(too_many());
        }
        let padded = entry.size.div_ceil(BLOCK as u64) as usize * BLOCK;
        if entry.kind == b'x' {
            if next_path.is_some() || entry.size > 64 * 1024 {
                return Err("the archive is damaged".into());
            }
            let body = read_exactly(tar, padded, &mut position).ok_or("the archive is damaged")?;
            let path = pax_path(&body[..entry.size as usize])
                .ok_or("the archive has an extended header Ardia doesn't accept")?;
            next_path = Some(path.unwrap_or_default());
            continue;
        }
        let path = next_path
            .take()
            .filter(|p| !p.is_empty())
            .unwrap_or(entry.path.clone());
        let relative = parts(&path, top, limits.depth).ok_or_else(|| {
            format!(
                "{path} isn't inside {top}/ or is more than {} folders deep",
                limits.depth
            )
        })?;
        if relative.iter().any(|p| folded(p) == CACHES)
            || relative
                .first()
                .is_some_and(|p| RESERVED.contains(&folded(p).as_str()))
        {
            return Err(format!("{path} is a name Ardia keeps for itself"));
        }
        let joined = relative.join("/");
        if !seen.insert(joined.clone()) {
            return Err(format!("{path} is in the archive twice"));
        }
        let mut make_folders = |parts: &[String], sink: &mut dyn Sink| -> Result<(), String> {
            let mut current = String::new();
            for part in parts {
                current = if current.is_empty() {
                    part.clone()
                } else {
                    format!("{current}/{part}")
                };
                if folders.contains(&current) {
                    continue;
                }
                if files.contains(&current) {
                    return Err(format!("{current} is both a file and a folder"));
                }
                if folders.len() + files.len() > limits.entries {
                    return Err(too_many());
                }
                sink.folder(&current)?;
                folders.insert(current.clone());
            }
            Ok(())
        };
        match entry.kind {
            b'5' => {
                if entry.size != 0 {
                    return Err("the archive is damaged".into());
                }
                if relative.is_empty() {
                    continue;
                }
                make_folders(&relative, sink)?;
            }
            b'0' | 0 => {
                if relative.is_empty() {
                    return Err(format!("{path} isn't inside {top}/"));
                }
                total += entry.size;
                if total > limits.expanded {
                    return Err(format!(
                        "the archive unpacks to more than {} MB",
                        limits.expanded >> 20
                    ));
                }
                if relative.len() > 1 {
                    make_folders(&relative[..relative.len() - 1], sink)?;
                }
                if folders.contains(&joined) {
                    return Err(format!("{path} is both a file and a folder"));
                }
                if folders.len() + files.len() > limits.entries {
                    return Err(too_many());
                }
                let start = position;
                if entry.size >= limits.ratio_floor
                    && entry.size / inflation.compressed(start, start + entry.size)
                        > limits.entry_ratio
                {
                    return Err(format!(
                        "{path} unpacks to more than {} times its compressed size",
                        limits.entry_ratio
                    ));
                }
                sink.file(&joined)?;
                files.insert(joined.clone());
                let mut left = entry.size;
                while left > 0 {
                    let take = left.min(CHUNK as u64) as usize;
                    let chunk = read_exactly(tar, take, &mut position)
                        .ok_or("the archive ends too soon")?;
                    sink.bytes(&joined, &chunk)?;
                    left -= take as u64;
                }
                sink.done(&joined, entry.mode & 0o111 != 0)?;
                let skip = padded - entry.size as usize;
                if skip > 0 && read_exactly(tar, skip, &mut position).is_none() {
                    return Err("the archive ends too soon".into());
                }
            }
            _ => {
                return Err(format!(
                    "{path} is a link or a special file; an official plugin has only files and folders"
                ));
            }
        }
    }
    if !files.contains(MANIFEST_FILE) {
        return Err(format!("the archive has no {top}/{MANIFEST_FILE}"));
    }
    Ok(())
}

struct Extract<'a> {
    stage: &'a Path,
    out: Option<File>,
    canonical: Option<PathBuf>,
}

impl<'a> Extract<'a> {
    fn new(stage: &'a Path) -> Self {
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
    payload: String,
    files: BTreeMap<String, PinnedFile>,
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

fn digest_lines(mut lines: Vec<(String, String)>) -> String {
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

fn archive_payload(
    archive: &mut File,
    top: &str,
    scratch: &Path,
    limits: &Limits,
) -> Option<Pinned> {
    archive_payload_as(archive, top, scratch, limits, KEEPS_EXECUTE_BITS)
}

fn archive_payload_as(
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeStamp {
    entries: Vec<TreeEntryStamp>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TreeEntryStamp {
    name: String,
    kind: TreeEntryKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum TreeEntryKind {
    Dir,
    File {
        len: u64,
        modified: Option<std::time::SystemTime>,
        executable: bool,
        #[cfg(unix)]
        unix: (u64, u64, i64, i64, i64, i64),
        #[cfg(windows)]
        windows: (u64, u64, u32),
    },
}

fn file_stamp_kind(meta: &std::fs::Metadata, executable: bool) -> TreeEntryKind {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        TreeEntryKind::File {
            len: meta.len(),
            modified: meta.modified().ok(),
            executable,
            unix: (
                meta.dev(),
                meta.ino(),
                meta.ctime(),
                meta.ctime_nsec(),
                meta.mtime(),
                meta.mtime_nsec(),
            ),
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        TreeEntryKind::File {
            len: meta.len(),
            modified: meta.modified().ok(),
            executable,
            windows: (
                meta.creation_time(),
                meta.last_write_time(),
                meta.file_attributes(),
            ),
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        TreeEntryKind::File {
            len: meta.len(),
            modified: meta.modified().ok(),
            executable,
        }
    }
}

pub fn tree_stamp(root: &Path) -> Option<TreeStamp> {
    let root_meta = std::fs::symlink_metadata(root).ok()?;
    if !root_meta.is_dir() || is_reparse(&root_meta) {
        return None;
    }
    let mut entries = Vec::new();
    let mut pending = vec![String::new()];
    while let Some(relative) = pending.pop() {
        for entry in std::fs::read_dir(root.join(&relative)).ok()? {
            let entry = entry.ok()?;
            let file_name = entry.file_name();
            let leaf = file_name.to_str()?;
            let name = if relative.is_empty() {
                leaf.to_owned()
            } else {
                format!("{relative}/{leaf}")
            };
            let path = root.join(&name);
            let meta = std::fs::symlink_metadata(&path).ok()?;
            if meta.is_dir() && !is_reparse(&meta) {
                entries.push(TreeEntryStamp {
                    name: name.clone(),
                    kind: TreeEntryKind::Dir,
                });
                pending.push(name);
            } else if meta.is_file() && !is_reparse(&meta) {
                let executable = pinned_executable(u64::from(mode_of(&meta)), KEEPS_EXECUTE_BITS);
                entries.push(TreeEntryStamp {
                    name,
                    kind: file_stamp_kind(&meta, executable),
                });
            } else {
                return None;
            }
        }
    }
    entries.sort_by(|left, right| left.name.cmp(&right.name));
    Some(TreeStamp { entries })
}

#[cfg(test)]
static TREE_HASHES: std::sync::Mutex<BTreeMap<PathBuf, usize>> =
    std::sync::Mutex::new(BTreeMap::new());

#[cfg(test)]
pub fn tree_hashes_beneath(root: &Path) -> usize {
    TREE_HASHES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .filter(|(hashed, _)| hashed.starts_with(root))
        .map(|(_, passes)| passes)
        .sum()
}

pub fn tree_pinned(root: &Path) -> Option<Pinned> {
    #[cfg(test)]
    {
        *TREE_HASHES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entry(root.to_path_buf())
            .or_default() += 1;
    }
    tree_pinned_as(root, KEEPS_EXECUTE_BITS)
}

fn tree_pinned_as(root: &Path, keeps_execute_bits: bool) -> Option<Pinned> {
    let mut lines = Vec::new();
    let mut files = BTreeMap::new();
    let mut pending = vec![String::new()];
    while let Some(relative) = pending.pop() {
        for entry in std::fs::read_dir(root.join(&relative)).ok()? {
            let entry = entry.ok()?;
            let file_name = entry.file_name();
            let leaf = file_name.to_str()?;
            let name = if relative.is_empty() {
                leaf.to_owned()
            } else {
                format!("{relative}/{leaf}")
            };
            let path = root.join(&name);
            let meta = std::fs::symlink_metadata(&path).ok()?;
            if meta.is_dir() {
                lines.push((name.clone(), format!("d {name}\n")));
                pending.push(name);
            } else if meta.is_file() {
                let digest = sha256_file(&path)?;
                let executable = pinned_executable(u64::from(mode_of(&meta)), keeps_execute_bits);
                let mode = if executable { "755" } else { "644" };
                lines.push((name.clone(), format!("f {mode} {digest} {name}\n")));
                files.insert(name, PinnedFile { digest, executable });
            } else {
                return None;
            }
        }
    }
    Some(Pinned {
        payload: digest_lines(lines),
        files,
    })
}

fn walk_tree(root: &Path, visit: &mut dyn FnMut(&Path, &std::fs::Metadata) -> bool) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(root) else {
        return false;
    };
    if meta.is_dir() && !is_reparse(&meta) {
        let Ok(entries) = std::fs::read_dir(root) else {
            return false;
        };
        for entry in entries {
            let Ok(entry) = entry else {
                return false;
            };
            if !walk_tree(&entry.path(), visit) {
                return false;
            }
        }
    }
    visit(root, &meta)
}

pub fn seal(root: &Path) -> bool {
    walk_tree(root, &mut |path, meta| {
        if is_reparse(meta) {
            return false;
        }
        let mode = mode_of(meta) & 0o777;
        let sealed = if meta.is_dir() || mode & 0o111 != 0 {
            0o555
        } else {
            0o444
        };
        set_mode(path, sealed).is_ok()
    })
}

pub fn is_sealed(root: &Path) -> bool {
    walk_tree(root, &mut |_, meta| {
        !is_reparse(meta) && mode_of(meta) & 0o222 == 0
    })
}

fn unseal(root: &Path) {
    let Ok(meta) = std::fs::symlink_metadata(root) else {
        return;
    };
    if is_reparse(&meta) {
        return;
    }
    if meta.is_dir() {
        let _ = set_mode(root, 0o700);
        if let Ok(entries) = std::fs::read_dir(root) {
            for entry in entries.flatten() {
                unseal(&entry.path());
            }
        }
    } else if cfg!(windows) && meta.is_file() {
        let _ = set_mode(root, 0o600);
    }
}

fn remove_sealed_file(path: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        let Some((parent, name)) = path
            .parent()
            .zip(path.file_name().and_then(|name| name.to_str()))
        else {
            return Err(std::io::ErrorKind::InvalidInput.into());
        };
        Folder::open_read_only(parent)?.delete_sealed(name)
    }
    #[cfg(unix)]
    {
        std::fs::remove_file(path)
    }
}

pub fn discard(path: &Path) {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return;
    };
    if !meta.is_dir() {
        let _ = remove_sealed_file(path);
        return;
    }
    unseal(path);
    let trash = path.with_file_name(format!(".trash-{}", random_suffix()));
    let doomed = if std::fs::rename(path, &trash).is_ok() {
        trash
    } else {
        path.to_path_buf()
    };
    let _ = std::fs::remove_dir_all(doomed);
}

fn real_folder(path: &Path) -> Option<PathBuf> {
    if !is_real_folder(path) {
        std::fs::DirBuilder::new()
            .recursive(true)
            .unix_mode(0o700)
            .create(path)
            .ok()?;
    }
    is_real_folder(path).then(|| path.to_path_buf())
}

pub fn read_manifest_text(folder: &Path) -> Option<String> {
    super::folders::read_regular_capped(&folder.join(MANIFEST_FILE), MANIFEST_LIMIT).ok()
}

pub fn claimed_programs(text: &str) -> Vec<String> {
    let Ok(doc) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    doc.get("contributes")
        .and_then(|c| c.get("programs"))
        .or_else(|| doc.get("programs"))
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter(|p| p.get("claim") == Some(&Value::Bool(true)))
                .filter_map(|p| p.get("name").and_then(Value::as_str).map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

pub fn refusal(text: &str, entry: &PinEntry, pin: &[PinEntry]) -> Option<String> {
    let doc = serde_json::from_str::<Value>(text).ok();
    let field = |key: &str| {
        doc.as_ref()
            .and_then(|d| d.get(key))
            .and_then(Value::as_str)
    };
    if field("name") != Some(entry.name.as_str()) {
        return Some(format!("its plugin.json isn't the {} plugin", entry.name));
    }
    if field("version") != Some(entry.version.as_str()) {
        return Some(format!(
            "its plugin.json isn't version {}, the one this Ardia pins",
            entry.version
        ));
    }
    for program in claimed_programs(text) {
        if !entry.reserved_programs.contains(&program) {
            return Some(format!(
                "it claims {program}, which this Ardia doesn't reserve for it"
            ));
        }
        let owner = pin
            .iter()
            .find(|e| e.reserved_programs.contains(&program))
            .map(|e| e.name.as_str());
        if owner != Some(entry.name.as_str()) {
            return Some(format!(
                "it claims {program}, which Ardia's signed list doesn't give it"
            ));
        }
    }
    None
}

#[derive(Clone, Debug)]
pub struct Store {
    pub root: PathBuf,
    pub limits: Limits,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyProblem {
    Gone,
    Changed,
    Unreadable,
}

pub struct VerifiedCopy {
    pub path: PathBuf,
}

pub struct PinnedCopy {
    pub path: PathBuf,
    pub pinned: Arc<Pinned>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Check {
    Stamp,
    Tree,
    Full,
}

type Stamp = Vec<(String, [u64; 9])>;

#[derive(Default)]
struct Known {
    stamp: Option<Stamp>,
    pinned: Option<Arc<Pinned>>,
    limits: Option<Limits>,
}

impl Known {
    fn under(&mut self, limits: Limits) -> &mut Self {
        if self.limits != Some(limits) {
            *self = Known {
                limits: Some(limits),
                ..Known::default()
            };
        }
        self
    }
}

static VERIFIED_STAMPS: parking_lot::Mutex<BTreeMap<PathBuf, Known>> =
    parking_lot::Mutex::new(BTreeMap::new());

const ARCHIVE_STAMP: &str = "\0archive";

#[derive(Default)]
struct WalkedCopy {
    stamp: Stamp,
    lines: Vec<(String, String)>,
}

fn folder_beneath(root: &Folder, relative: &str) -> Result<Folder, CopyProblem> {
    let mut parts = relative.split('/');
    let first = parts.next().ok_or(CopyProblem::Changed)?;
    let mut folder = root.folder_at(first).map_err(|_| CopyProblem::Changed)?;
    for part in parts {
        folder = folder.folder_at(part).map_err(|_| CopyProblem::Changed)?;
    }
    Ok(folder)
}

fn hash_at(
    folder: &Folder,
    name: &str,
    seen: &EntryStamp,
    limits: &Limits,
) -> Result<String, CopyProblem> {
    let mut file = folder
        .open_regular(name)
        .map_err(|_| CopyProblem::Unreadable)?;
    let before = file_stamp(&file).map_err(|_| CopyProblem::Unreadable)?;
    if !before.same_object(seen) {
        return Err(CopyProblem::Changed);
    }
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; CHUNK];
    let mut read = 0u64;
    loop {
        let count = file
            .read(&mut buffer)
            .map_err(|_| CopyProblem::Unreadable)?;
        if count == 0 {
            break;
        }
        read += count as u64;
        if read > limits.expanded {
            return Err(CopyProblem::Changed);
        }
        hasher.update(&buffer[..count]);
    }
    if file_stamp(&file).map_err(|_| CopyProblem::Unreadable)? != before {
        return Err(CopyProblem::Changed);
    }
    Ok(hex(&hasher.finalize()))
}

fn walk_copy(
    root: &Folder,
    limits: &Limits,
    pinned: Option<&Pinned>,
) -> Result<WalkedCopy, CopyProblem> {
    let top = root.stamp().map_err(|_| CopyProblem::Unreadable)?;
    if top.writable || top.kind != EntryKind::Folder {
        return Err(CopyProblem::Changed);
    }
    let mut walked = WalkedCopy {
        stamp: vec![(String::new(), top.stamp)],
        lines: Vec::new(),
    };
    let mut pending = vec![(String::new(), top)];
    while let Some((relative, expected)) = pending.pop() {
        let inner;
        let folder = if relative.is_empty() {
            root
        } else {
            inner = folder_beneath(root, &relative)?;
            &inner
        };
        let opened = folder.stamp().map_err(|_| CopyProblem::Unreadable)?;
        if !opened.same_object(&expected) {
            return Err(CopyProblem::Changed);
        }
        for name in folder.all_names().map_err(|_| CopyProblem::Unreadable)? {
            let child = if relative.is_empty() {
                name.clone()
            } else {
                format!("{relative}/{name}")
            };
            if walked.stamp.len() > limits.entries || child.split('/').count() >= limits.depth {
                return Err(CopyProblem::Changed);
            }
            let entry = folder
                .entry_stamp(&name)
                .map_err(|_| CopyProblem::Unreadable)?
                .ok_or(CopyProblem::Changed)?;
            if entry.writable {
                return Err(CopyProblem::Changed);
            }
            match (entry.kind, pinned) {
                (EntryKind::Folder, _) => {
                    walked.lines.push((child.clone(), format!("d {child}\n")));
                    pending.push((child.clone(), entry));
                }
                (EntryKind::File, Some(pinned)) => {
                    let digest = hash_at(folder, &name, &entry, limits)?;
                    let executable = match entry.executable {
                        Some(executable) => executable,
                        None => pinned.file(&child).ok_or(CopyProblem::Changed)?.executable,
                    };
                    let mode = if executable { "755" } else { "644" };
                    walked
                        .lines
                        .push((child.clone(), format!("f {mode} {digest} {child}\n")));
                }
                (EntryKind::File, None) => {}
                (EntryKind::Other, _) => return Err(CopyProblem::Changed),
            }
            walked.stamp.push((child, entry.stamp));
        }
    }
    Ok(walked)
}

fn archive_gone(problem: &std::io::Error) -> bool {
    #[cfg(unix)]
    if problem.raw_os_error() == Some(libc::ELOOP) {
        return true;
    }
    matches!(
        problem.kind(),
        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
    )
}

fn archive_present(archive: &Path) -> Result<(), CopyProblem> {
    match std::fs::symlink_metadata(archive) {
        Ok(meta) if meta.is_file() && !is_reparse(&meta) => Ok(()),
        Ok(_) => Err(CopyProblem::Gone),
        Err(problem) if archive_gone(&problem) => Err(CopyProblem::Gone),
        Err(_) => Err(CopyProblem::Unreadable),
    }
}

fn archive_stamp(archive: &Path) -> Result<[u64; 9], CopyProblem> {
    let file = OpenOptions::new()
        .read(true)
        .open_flags(NO_FOLLOW | NO_WAIT)
        .open(archive)
        .map_err(|problem| {
            if archive_gone(&problem) {
                CopyProblem::Gone
            } else {
                CopyProblem::Unreadable
            }
        })?;
    let stamp = file_stamp(&file).map_err(|_| CopyProblem::Unreadable)?;
    if stamp.kind != EntryKind::File {
        return Err(CopyProblem::Gone);
    }
    Ok(stamp.stamp)
}

impl Store {
    pub fn new(root: PathBuf) -> Self {
        Store {
            root,
            limits: Limits::default(),
        }
    }

    pub fn plugin_folder(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    pub fn copy_path(&self, name: &str, sha: &str) -> PathBuf {
        self.plugin_folder(name).join(sha)
    }

    pub fn archive_path(&self, name: &str, sha: &str) -> PathBuf {
        self.plugin_folder(name)
            .join(format!("{sha}{ARCHIVE_SUFFIX}"))
    }

    fn lock(&self, name: &str) -> Option<FileLock> {
        if !is_name(name) {
            return None;
        }
        real_folder(&self.root)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .unix_mode(0o600)
            .open_flags(NO_FOLLOW)
            .open(self.root.join(format!(".{name}.lock")))
            .ok()?;
        FileLock::acquire(file)
    }

    pub fn make_scratch(&self, name: &str, prefix: &str) -> Option<PathBuf> {
        if !is_name(name) {
            return None;
        }
        let folder = real_folder(&self.plugin_folder(name))?;
        let path = folder.join(format!("{prefix}{}", random_suffix()));
        std::fs::DirBuilder::new()
            .unix_mode(0o700)
            .create(&path)
            .ok()?;
        Some(path)
    }

    pub fn copy(&self, name: &str, sha: &str) -> Option<PathBuf> {
        self.checked_copy(name, sha).ok()
    }

    pub fn checked_copy(&self, name: &str, sha: &str) -> Result<PathBuf, CopyProblem> {
        self.verified_copy(name, sha, true).map(|copy| copy.path)
    }

    pub fn verified_copy(
        &self,
        name: &str,
        sha: &str,
        fresh: bool,
    ) -> Result<VerifiedCopy, CopyProblem> {
        self.verify(name, sha, if fresh { Check::Full } else { Check::Stamp })
    }

    pub fn launch_copy(&self, name: &str, sha: &str) -> Result<VerifiedCopy, CopyProblem> {
        self.verify(name, sha, Check::Tree)
    }

    fn verify(&self, name: &str, sha: &str, check: Check) -> Result<VerifiedCopy, CopyProblem> {
        if !is_name(name) || !is_sha(sha) {
            return Err(CopyProblem::Gone);
        }
        let path = self.copy_path(name, sha);
        let archive = self.archive_path(name, sha);
        archive_present(&archive)?;
        let archive_stamp = archive_stamp(&archive)?;
        let folder = Folder::open(&path).map_err(|_| CopyProblem::Gone)?;
        folder.id().map_err(|_| CopyProblem::Unreadable)?;
        let mut stamp = walk_copy(&folder, &self.limits, None)?.stamp;
        stamp.push((ARCHIVE_STAMP.to_owned(), archive_stamp));
        let known = VERIFIED_STAMPS
            .lock()
            .get(&path)
            .filter(|known| known.limits == Some(self.limits))
            .filter(|known| check == Check::Stamp && known.stamp.as_ref() == Some(&stamp))
            .and_then(|known| known.pinned.clone());
        let verified = match known {
            Some(pinned) => Ok(pinned),
            None => self.matches_archive(name, sha, &folder, check != Check::Tree),
        };
        let mut stamps = VERIFIED_STAMPS.lock();
        let kept = stamps.entry(path.clone()).or_default().under(self.limits);
        match verified {
            Ok(_) => {
                if check != Check::Tree {
                    kept.stamp = Some(stamp);
                }
                Ok(VerifiedCopy { path })
            }
            Err(problem) => {
                kept.stamp = None;
                Err(problem)
            }
        }
    }

    fn cached(&self, name: &str, sha: &str) -> Option<Arc<Pinned>> {
        VERIFIED_STAMPS
            .lock()
            .get(&self.copy_path(name, sha))
            .filter(|known| known.limits == Some(self.limits))
            .and_then(|known| known.pinned.clone())
    }

    fn pinned(&self, name: &str, sha: &str, recheck: bool) -> Result<Arc<Pinned>, CopyProblem> {
        let cached = self.cached(name, sha);
        if let Some(pinned) = cached.as_ref().filter(|_| !recheck) {
            return Ok(Arc::clone(pinned));
        }
        let scratch = self.plugin_folder(name);
        let archive = self.archive_path(name, sha);
        let held = snapshot(&archive, &scratch, &self.limits).ok_or(CopyProblem::Unreadable)?;
        if held.sha != sha {
            return Err(CopyProblem::Changed);
        }
        if let Some(pinned) = cached {
            return Ok(pinned);
        }
        let mut file = held.file;
        let pinned = Arc::new(
            archive_payload(&mut file, name, &scratch, &self.limits).ok_or(CopyProblem::Changed)?,
        );
        VERIFIED_STAMPS
            .lock()
            .entry(self.copy_path(name, sha))
            .or_default()
            .under(self.limits)
            .pinned = Some(Arc::clone(&pinned));
        Ok(pinned)
    }

    pub fn pinned_copy(&self, name: &str, sha: &str) -> Result<PinnedCopy, CopyProblem> {
        if !is_name(name) || !is_sha(sha) {
            return Err(CopyProblem::Gone);
        }
        archive_present(&self.archive_path(name, sha))?;
        let path = self.copy_path(name, sha);
        Folder::open(&path).map_err(|_| CopyProblem::Gone)?;
        let pinned = self.pinned(name, sha, false)?;
        Ok(PinnedCopy { path, pinned })
    }

    fn matches_archive(
        &self,
        name: &str,
        sha: &str,
        folder: &Folder,
        recheck: bool,
    ) -> Result<Arc<Pinned>, CopyProblem> {
        let pinned = self.pinned(name, sha, recheck)?;
        let found = digest_lines(walk_copy(folder, &self.limits, Some(&pinned))?.lines);
        if found == pinned.payload {
            Ok(pinned)
        } else {
            Err(CopyProblem::Changed)
        }
    }

    pub fn active_sha(&self, name: &str) -> Option<String> {
        if !is_name(name) {
            return None;
        }
        pointer::read(&self.plugin_folder(name), ACTIVE).filter(|sha| is_sha(sha))
    }

    pub fn publish(
        &self,
        name: &str,
        staged: &Path,
        archive: &mut File,
        sha: &str,
    ) -> Result<PathBuf, FetchFailure> {
        let refused = |cause: FetchCause, reason: String| failed(FetchCode::Failed, cause, reason);
        let Some(_held) = self.lock(name) else {
            discard(staged);
            return Err(refused(
                FetchCause::Folder,
                "its folder couldn't be locked".into(),
            ));
        };
        if let Some(existing) = self.copy(name, sha) {
            discard(staged);
            return Ok(existing);
        }
        let copy = self.copy_path(name, sha);
        let archive_path = self.archive_path(name, sha);
        if is_real_folder(&copy) {
            discard(&copy);
        }
        let _ = remove_sealed_file(&archive_path);
        let Some(folder) = real_folder(&self.plugin_folder(name)) else {
            discard(staged);
            return Err(refused(
                FetchCause::Folder,
                "its folder isn't one you own".into(),
            ));
        };
        let kept = folder.join(format!(".download-{}", random_suffix()));
        let written = (|| -> std::io::Result<()> {
            let mut out = OpenOptions::new()
                .write(true)
                .create_new(true)
                .unix_mode(0o600)
                .open_flags(NO_FOLLOW)
                .open(&kept)?;
            archive.seek(SeekFrom::Start(0))?;
            std::io::copy(archive, &mut out)?;
            set_file_mode(&out, 0o444)
        })();
        if let Err(e) = written.and_then(|_| std::fs::rename(&kept, &archive_path)) {
            let _ = std::fs::remove_file(&kept);
            discard(staged);
            return Err(refused(
                FetchCause::of_file(&e),
                format!("its download couldn't be kept ({e})"),
            ));
        }
        let placed = if copy.exists() {
            Err(FetchCause::Folder)
        } else {
            std::fs::rename(staged, &copy).map_err(|e| FetchCause::of_file(&e))
        };
        if let Err(cause) = placed {
            let _ = std::fs::remove_file(&archive_path);
            discard(staged);
            return Err(refused(cause, "its copy couldn't be put in place".into()));
        }
        if !seal(&copy) {
            discard(&copy);
            let _ = std::fs::remove_file(&archive_path);
            return Err(refused(
                FetchCause::Permission,
                "its copy couldn't be made read-only".into(),
            ));
        }
        if self.copy(name, sha).is_none() {
            discard(&copy);
            let _ = std::fs::remove_file(&archive_path);
            return Err(refused(
                FetchCause::Mismatch,
                "its copy doesn't match its download".into(),
            ));
        }
        Ok(copy)
    }

    pub fn remove(&self, name: &str) -> bool {
        let Some(_held) = self.lock(name) else {
            return false;
        };
        let folder = self.plugin_folder(name);
        if std::fs::symlink_metadata(&folder).is_err() {
            return true;
        }
        if !is_real_folder(&folder) {
            return false;
        }
        discard(&folder);
        std::fs::symlink_metadata(&folder).is_err()
    }

    pub fn activate(&self, name: &str, sha: &str) -> bool {
        let Some(_held) = self.lock(name) else {
            return false;
        };
        self.copy(name, sha).is_some() && pointer::swap(&self.plugin_folder(name), ACTIVE, sha)
    }
}

pub struct Fetched {
    pub copy: PathBuf,
    pub manifest: String,
    pub reused: bool,
}

pub trait Download: Send + Sync {
    fn download(
        &self,
        url: &str,
        to: &Path,
        cancel: &Arc<AtomicBool>,
        progress: &mut dyn FnMut(u64, u64),
        limits: &Limits,
    ) -> Result<(), FetchFailure>;
}

pub fn fetch(
    entry: &PinEntry,
    pin: &[PinEntry],
    store: &Store,
    source: Option<&Path>,
    transport: &dyn Download,
    cancel: &Arc<AtomicBool>,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<Fetched, FetchFailure> {
    let (Some(url), Some(file)) = (entry.url.as_deref(), entry.file.as_deref()) else {
        return Err(failed(
            FetchCode::Unsupported,
            FetchCause::Other,
            format!("this Ardia doesn't pin an official {} plugin", entry.name),
        ));
    };
    if let Some(copy) = store.copy(&entry.name, &entry.sha256)
        && let Some(manifest) = read_manifest_text(&copy)
    {
        return Ok(Fetched {
            copy,
            manifest,
            reused: true,
        });
    }
    let scratch = store.make_scratch(&entry.name, ".fetch-").ok_or_else(|| {
        failed(
            FetchCode::Failed,
            FetchCause::Folder,
            "its download folder couldn't be made",
        )
    })?;
    let archive = scratch.join(file);
    let fetched = match source {
        Some(folder) => copy_local(folder, file, &archive, &store.limits),
        None => transport.download(url, &archive, cancel, progress, &store.limits),
    };
    let outcome = fetched.and_then(|()| {
        if cancel.load(Ordering::SeqCst) {
            return Err(failed(
                FetchCode::Cancelled,
                FetchCause::Other,
                "Cancelled.",
            ));
        }
        verify_and_publish(entry, pin, &archive, &scratch, store)
    });
    discard(&scratch);
    outcome
}

#[cfg(unix)]
fn is_missing_local_error(error: &std::io::Error) -> bool {
    matches!(error.raw_os_error(), Some(libc::ELOOP | libc::ENOTDIR))
}

#[cfg(not(unix))]
fn is_missing_local_error(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::NotADirectory
        || error.raw_os_error() == Some(267)
        || crate::opened_file::is_link_error(error)
}

pub(crate) fn copy_local(
    folder: &Path,
    file: &str,
    archive: &Path,
    limits: &Limits,
) -> Result<(), FetchFailure> {
    let path = folder.join(file);
    let missing = || {
        failed(
            FetchCode::Offline,
            FetchCause::Network,
            format!("{file} isn't in {}", folder.display()),
        )
    };
    let copy_failed = |e: std::io::Error| {
        failed(
            FetchCode::Failed,
            FetchCause::of_file(&e),
            format!("{file} couldn't be copied ({e})"),
        )
    };
    let (source, meta) = match crate::opened_file::open(&path, crate::opened_file::Links::Refuse) {
        crate::opened_file::Opened::File(source, meta) => (source, meta),
        crate::opened_file::Opened::Missing => return Err(missing()),
        crate::opened_file::Opened::Failed(e) if is_missing_local_error(&e) => {
            return Err(missing());
        }
        crate::opened_file::Opened::Failed(e) => return Err(copy_failed(e)),
    };
    if !meta.is_file() {
        return Err(missing());
    }
    let too_big = || {
        failed(
            FetchCode::Verify,
            FetchCause::Mismatch,
            format!("{file} is over {} MB", limits.download >> 20),
        )
    };
    if meta.len() > limits.download {
        return Err(too_big());
    }
    let mut out = std::fs::File::create(archive).map_err(copy_failed)?;
    let copied = std::io::copy(
        &mut std::io::Read::take(source, limits.download.saturating_add(1)),
        &mut out,
    )
    .map_err(copy_failed)?;
    if copied > limits.download {
        return Err(too_big());
    }
    Ok(())
}

pub fn verify_and_publish(
    entry: &PinEntry,
    pin: &[PinEntry],
    archive: &Path,
    scratch: &Path,
    store: &Store,
) -> Result<Fetched, FetchFailure> {
    let held = snapshot(archive, scratch, &store.limits).ok_or_else(|| {
        failed(
            FetchCode::Failed,
            FetchCause::Io,
            "the download couldn't be read",
        )
    })?;
    if held.sha != entry.sha256 {
        return Err(failed(
            FetchCode::Verify,
            FetchCause::Mismatch,
            format!(
                "the download doesn't match the copy this Ardia pins (SHA-256 {}…, not {}…)",
                &held.sha[..12],
                &entry.sha256[..12]
            ),
        ));
    }
    let mut file = held.file;
    let stage = store.make_scratch(&entry.name, ".stage-").ok_or_else(|| {
        failed(
            FetchCode::Failed,
            FetchCause::Folder,
            "its folder couldn't be made",
        )
    })?;
    let refuse = |failure: FetchFailure| {
        discard(&stage);
        Err(failure)
    };
    if let Err(problem) = unpack(&mut file, &entry.name, &stage, scratch, &store.limits) {
        return refuse(failed(FetchCode::Verify, FetchCause::Unpack, problem));
    }
    let Some(text) = read_manifest_text(&stage) else {
        return refuse(failed(
            FetchCode::Verify,
            FetchCause::Unpack,
            "its plugin.json can't be read",
        ));
    };
    if let Some(problem) = refusal(&text, entry, pin) {
        return refuse(failed(FetchCode::Verify, FetchCause::Unpack, problem));
    }
    let copy = store.publish(&entry.name, &stage, &mut file, &entry.sha256)?;
    Ok(Fetched {
        copy,
        manifest: text,
        reused: false,
    })
}

pub struct HttpDownload;

fn http_client() -> Option<Arc<dyn HttpClient>> {
    static CLIENT: OnceLock<Option<Arc<dyn HttpClient>>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest_client::ReqwestClient::user_agent("Ardia")
                .ok()
                .map(|c| Arc::new(c) as Arc<dyn HttpClient>)
        })
        .clone()
}

fn offline_error(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    [
        "dns",
        "connect",
        "timed out",
        "timeout",
        "network",
        "unreachable",
        "resolve",
        "tls",
        "certificate",
    ]
    .iter()
    .any(|needle| text.contains(needle))
}

impl Download for HttpDownload {
    fn download(
        &self,
        url: &str,
        to: &Path,
        cancel: &Arc<AtomicBool>,
        progress: &mut dyn FnMut(u64, u64),
        limits: &Limits,
    ) -> Result<(), FetchFailure> {
        let client = http_client()
            .ok_or_else(|| failed(FetchCode::Failed, FetchCause::Other, "no network client"))?;
        let started = Instant::now();
        let last = Arc::new(AtomicU64::new(0));
        let finished = Arc::new(AtomicBool::new(false));
        let (stop, stopped) = futures::channel::oneshot::channel::<FetchFailure>();
        let watchdog = {
            let last = last.clone();
            let finished = finished.clone();
            let cancel = cancel.clone();
            std::thread::spawn(move || {
                loop {
                    std::thread::sleep(Duration::from_millis(50));
                    if finished.load(Ordering::SeqCst) {
                        return;
                    }
                    let idle = started.elapsed().as_millis() as u64 - last.load(Ordering::SeqCst);
                    let reason = if cancel.load(Ordering::SeqCst) {
                        Some(failed(
                            FetchCode::Cancelled,
                            FetchCause::Other,
                            "Cancelled.",
                        ))
                    } else if started.elapsed() > DEADLINE + Duration::from_secs(30)
                        || Duration::from_millis(idle) > IDLE_TIMEOUT
                    {
                        Some(failed(
                            FetchCode::Offline,
                            FetchCause::Timeout,
                            "the download took too long",
                        ))
                    } else {
                        None
                    };
                    if let Some(reason) = reason {
                        let _ = stop.send(reason);
                        return;
                    }
                }
            })
        };
        let touch =
            |last: &AtomicU64| last.store(started.elapsed().as_millis() as u64, Ordering::SeqCst);
        let transfer = async {
            let mut current = url::Url::parse(url)
                .map_err(|e| failed(FetchCode::Failed, FetchCause::Other, e.to_string()))?;
            let mut redirects = 0;
            let response = loop {
                let request = Request::builder()
                    .method(Method::GET)
                    .uri(current.as_str())
                    .follow_redirects(RedirectPolicy::NoFollow)
                    .body(AsyncBody::empty())
                    .map_err(|e| failed(FetchCode::Failed, FetchCause::Other, e.to_string()))?;
                let response = client.send(request).await.map_err(|e| {
                    let text = format!("{e:#}");
                    failed(
                        if offline_error(&text) {
                            FetchCode::Offline
                        } else {
                            FetchCode::Failed
                        },
                        FetchCause::of_transfer(e.as_ref()),
                        text,
                    )
                })?;
                touch(&last);
                let status = response.status().as_u16();
                let location = response
                    .headers()
                    .get("location")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|l| current.join(l).ok());
                match location {
                    Some(next)
                        if matches!(status, 301 | 302 | 303 | 307 | 308)
                            && next.scheme() == "https"
                            && redirects < MAX_REDIRECTS =>
                    {
                        redirects += 1;
                        current = next;
                    }
                    _ if status != 200 => {
                        return Err(failed(
                            FetchCode::Failed,
                            FetchCause::Server,
                            format!("the server answered {status}"),
                        ));
                    }
                    _ => break response,
                }
            };
            let expected: u64 = response
                .headers()
                .get("content-length")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            if expected > limits.download {
                return Err(failed(
                    FetchCode::Verify,
                    FetchCause::Mismatch,
                    format!("the download is over {} MB", limits.download >> 20),
                ));
            }
            let mut out = OpenOptions::new()
                .write(true)
                .create_new(true)
                .unix_mode(0o600)
                .open_flags(NO_FOLLOW)
                .open(to)
                .map_err(|e| {
                    failed(
                        FetchCode::Failed,
                        FetchCause::of_file(&e),
                        format!("the download couldn't be kept ({e})"),
                    )
                })?;
            let mut body = response.into_body();
            let mut buffer = vec![0u8; 64 * 1024];
            let mut received = 0u64;
            let mut reported = 0u64;
            let step = (expected / 50).max(1 << 20);
            loop {
                let count = body.read(&mut buffer).await.map_err(|e| {
                    let text = e.to_string();
                    failed(
                        if offline_error(&text) {
                            FetchCode::Offline
                        } else {
                            FetchCode::Failed
                        },
                        FetchCause::of_transfer(&e),
                        text,
                    )
                })?;
                touch(&last);
                if count == 0 {
                    break;
                }
                received += count as u64;
                if received > limits.download {
                    return Err(failed(
                        FetchCode::Verify,
                        FetchCause::Mismatch,
                        format!("the download is over {} MB", limits.download >> 20),
                    ));
                }
                out.write_all(&buffer[..count]).map_err(|e| {
                    failed(
                        FetchCode::Failed,
                        FetchCause::of_file(&e),
                        format!("the download couldn't be kept ({e})"),
                    )
                })?;
                if received - reported >= step {
                    reported = received;
                    progress(received, expected);
                }
            }
            Ok(())
        };
        let outcome = futures::executor::block_on(async {
            futures::pin_mut!(transfer);
            match futures::future::select(transfer, stopped).await {
                futures::future::Either::Left((result, _)) => result,
                futures::future::Either::Right((Ok(reason), _)) => Err(reason),
                futures::future::Either::Right((Err(_), _)) => Err(failed(
                    FetchCode::Failed,
                    FetchCause::Other,
                    "the download didn't finish",
                )),
            }
        });
        finished.store(true, Ordering::SeqCst);
        let _ = watchdog.join();
        if outcome.is_err() {
            let _ = std::fs::remove_file(to);
        }
        outcome
    }
}

#[cfg(all(test, unix))]
pub mod tests;

#[cfg(all(test, unix))]
#[path = "official/portable_tests.rs"]
mod portable_tests;
