use std::fs;
use std::io::{ErrorKind, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use super::{EXPO_SCHEMA_VERSION, SETTLED_SHARES, STAGING_PREFIX};
use crate::error::{StoreError, StoreResult};

pub(super) enum Entry {
    Missing,
    File,
    Other,
}

pub(super) fn entry(path: &Path) -> StoreResult<Entry> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_file() => Ok(Entry::File),
        Ok(_) => Ok(Entry::Other),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Entry::Missing),
        Err(error) => Err(error.into()),
    }
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

pub(super) enum Copied {
    Copy(PathBuf),
    NotAFile,
}

pub(super) fn copy_family(source: &Path, into: &Path) -> StoreResult<Copied> {
    for suffix in ["", "-wal", "-journal"] {
        if let Entry::Other = entry(&sibling(source, suffix))? {
            return Ok(Copied::NotAFile);
        }
    }
    fs::create_dir_all(into)?;
    let target = into.join("browser.db");
    for suffix in ["", "-wal", "-journal"] {
        let from = sibling(source, suffix);
        if let Entry::File = entry(&from)? {
            fs::copy(&from, sibling(&target, suffix))?;
        }
    }
    Ok(Copied::Copy(target))
}

pub(super) fn clear_staging(scratch: &Path) {
    let Ok(entries) = fs::read_dir(scratch) else {
        return;
    };
    for found in entries.flatten() {
        if found
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with(STAGING_PREFIX))
        {
            let _ = fs::remove_dir_all(found.path());
        }
    }
}

fn write_durably(file: &Path, contents: &[u8]) -> StoreResult<()> {
    let temporary = sibling(file, ".tmp");
    let written = (|| -> std::io::Result<()> {
        let mut out = fs::File::create(&temporary)?;
        out.write_all(contents)?;
        out.sync_all()?;
        fs::rename(&temporary, file)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    Ok(written?)
}

pub(super) fn write_receipt(receipt: &Path, marker: &str) {
    let _ = write_durably(receipt, marker.as_bytes());
}

pub(super) fn read_receipt(receipt: &Path) -> String {
    fs::read_to_string(receipt)
        .ok()
        .filter(|marker| !marker.is_empty() && marker.len() <= 4096)
        .unwrap_or_else(|| "carried".to_owned())
}

pub(super) fn write_settled_shares(scratch: &Path, ids: &[String]) -> StoreResult<()> {
    let json = serde_json::to_vec(ids).map_err(|_| StoreError::Invalid("settled shares"))?;
    write_durably(&scratch.join(SETTLED_SHARES), &json)
}

pub(super) fn read_settled_shares(scratch: &Path) -> Vec<String> {
    let file = scratch.join(SETTLED_SHARES);
    if !matches!(entry(&file), Ok(Entry::File)) {
        return Vec::new();
    }
    fs::read(&file)
        .ok()
        .filter(|bytes| bytes.len() <= 1024 * 1024)
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn since_epoch(time: SystemTime) -> Option<u128> {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .map(|since| since.as_nanos())
}

pub(super) fn modified_ms(path: &Path) -> Option<i64> {
    let meta = fs::symlink_metadata(path).ok()?;
    let nanos = since_epoch(meta.modified().ok()?)?;
    i64::try_from(nanos / 1_000_000).ok()
}

#[cfg(unix)]
fn identity(meta: &fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    meta.ino()
}

#[cfg(not(unix))]
fn identity(_meta: &fs::Metadata) -> u64 {
    0
}

fn header_stamp(path: &Path, limit: usize) -> Option<u64> {
    let mut file = fs::File::open(path).ok()?;
    let mut buffer = [0u8; 100];
    let wanted = limit.min(buffer.len());
    let mut total = 0;
    while total < wanted {
        let Some(slice) = buffer.get_mut(total..wanted) else {
            break;
        };
        match file.read(slice) {
            Ok(0) => break,
            Ok(read) => total += read,
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in buffer.get(..total)? {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    Some(hash)
}

pub(super) fn family_stamp(source: &Path) -> Option<String> {
    let mut parts = vec![
        format!("v{EXPO_SCHEMA_VERSION}"),
        source.to_string_lossy().into_owned(),
    ];
    for (suffix, header_bytes) in [("", 100usize), ("-wal", 32usize), ("-journal", 0usize)] {
        let path = sibling(source, suffix);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_file() => {
                let header = if header_bytes > 0 {
                    format!(":{:016x}", header_stamp(&path, header_bytes)?)
                } else {
                    String::new()
                };
                parts.push(format!(
                    "{suffix}:{}:{}:{}{header}",
                    meta.len(),
                    since_epoch(meta.modified().ok()?)?,
                    identity(&meta)
                ));
            }
            Err(error) if error.kind() == ErrorKind::NotFound => parts.push(format!("{suffix}:-")),
            Ok(_) | Err(_) => return None,
        }
    }
    Some(parts.join("|"))
}
