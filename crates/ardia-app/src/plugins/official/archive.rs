use std::collections::HashSet;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::Path;

use super::{CHUNK, MANIFEST_FILE};

pub(super) const BLOCK: usize = 512;
const STEP: usize = 4 << 10;
const CACHES: &str = "__pycache__";
const RESERVED: [&str; 3] = [".leases", ".after-update", ".after-update-claim"];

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

pub(super) fn parts(path: &str, top: &str, depth: usize) -> Option<Vec<String>> {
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

pub(super) fn portable_piece(piece: &str) -> bool {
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

pub(super) trait Sink {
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

pub(super) fn walk(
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
