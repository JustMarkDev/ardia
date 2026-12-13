use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
#[cfg(windows)]
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use ardia_omnibox::safety::{UrlSource, clean_title, is_clean_id, validate_external_url};

use crate::error::{StoreError, StoreResult};

pub const OUTBOX_DIR: &str = "Outbox";
pub const SET_ASIDE_DIR: &str = "SetAside";
pub const OUTBOX_VERSION: u32 = 1;
pub const LONGEST_ITEM: u64 = 64 * 1024;
pub const MOST_ITEMS: usize = 100;
pub const ITEM_LIFETIME_MS: i64 = 7 * 24 * 3_600_000;
const STALE_TEMP_MS: i64 = 3_600_000;
pub const MOST_SET_ASIDE: usize = 50;
pub const SET_ASIDE_LIFETIME_MS: i64 = 30 * 24 * 3_600_000;
const FUTURE_SLACK_MS: i64 = 24 * 3_600_000;
const TEMP_PREFIX: &str = ".tmp-";
const EXTENSION: &str = ".json";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum OutboxAction {
    #[serde(rename_all = "camelCase")]
    Open { url: String },
    #[serde(rename_all = "camelCase")]
    AddTab {
        url: String,
        title: String,
        space_id: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    SendToMac {
        url: String,
        title: String,
        device_id: String,
        space_id: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    SaveBookmark {
        url: String,
        title: String,
        space_id: Option<String>,
    },
}

impl OutboxAction {
    fn url(&self) -> &str {
        match self {
            Self::Open { url }
            | Self::AddTab { url, .. }
            | Self::SendToMac { url, .. }
            | Self::SaveBookmark { url, .. } => url,
        }
    }

    fn validated(self) -> Option<Self> {
        let url = validate_external_url(self.url(), UrlSource::Outbox)
            .ok()?
            .url;
        let space = |space: Option<String>| -> Option<Option<String>> {
            match space {
                Some(id) if !is_clean_id(&id) => None,
                other => Some(other),
            }
        };
        Some(match self {
            Self::Open { .. } => Self::Open { url },
            Self::AddTab {
                title, space_id, ..
            } => Self::AddTab {
                url,
                title: clean_title(&title),
                space_id: space(space_id)?,
            },
            Self::SendToMac {
                title,
                device_id,
                space_id,
                ..
            } => {
                if !is_clean_id(&device_id) {
                    return None;
                }
                Self::SendToMac {
                    url,
                    title: clean_title(&title),
                    device_id,
                    space_id: space(space_id)?,
                }
            }
            Self::SaveBookmark {
                title, space_id, ..
            } => Self::SaveBookmark {
                url,
                title: clean_title(&title),
                space_id: space(space_id)?,
            },
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Envelope {
    v: u32,
    id: String,
    created_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    send_key: Option<String>,
    #[serde(flatten)]
    action: OutboxAction,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutboxItem {
    pub id: String,
    pub created_ms: i64,
    pub send_key: Option<String>,
    pub action: OutboxAction,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Drained {
    pub items: Vec<OutboxItem>,
    pub set_aside: u32,
    pub expired: u32,
}

#[must_use]
pub fn outbox_dir(app_group_dir: &Path) -> PathBuf {
    app_group_dir.join(OUTBOX_DIR)
}

fn is_item_id(stem: &str) -> bool {
    let Some((millis, uuid)) = stem.split_once('-') else {
        return false;
    };
    millis.len() == 13
        && millis.bytes().all(|b| b.is_ascii_digit())
        && uuid::Uuid::parse_str(uuid).is_ok_and(|u| u.hyphenated().to_string() == uuid)
}

fn is_send_key(key: &str) -> bool {
    uuid::Uuid::parse_str(key).is_ok_and(|u| u.hyphenated().to_string() == key)
}

fn item_id(created_ms: i64) -> String {
    format!(
        "{:013}-{}",
        created_ms.clamp(0, 9_999_999_999_999),
        uuid::Uuid::new_v4().hyphenated()
    )
}

fn sync_dir(dir: &Path) {
    if let Ok(handle) = File::open(dir) {
        let _ = handle.sync_all();
    }
}

pub fn enqueue(app_group_dir: &Path, action: OutboxAction, now_ms: i64) -> StoreResult<String> {
    let action = action
        .validated()
        .ok_or(StoreError::Invalid("outbox item"))?;
    let dir = outbox_dir(app_group_dir);
    fs::create_dir_all(&dir)?;
    let waiting = fs::read_dir(&dir)?
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|n| n.ends_with(EXTENSION) && !n.starts_with('.'))
        })
        .count();
    if waiting >= MOST_ITEMS {
        return Err(StoreError::OutboxFull {
            limit: u64::try_from(MOST_ITEMS).unwrap_or(u64::MAX),
        });
    }
    let id = item_id(now_ms);
    let envelope = Envelope {
        v: OUTBOX_VERSION,
        id: id.clone(),
        created_ms: now_ms,
        send_key: None,
        action,
    };
    let bytes = serde_json::to_vec(&envelope).map_err(|_| StoreError::Invalid("outbox item"))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > LONGEST_ITEM {
        return Err(StoreError::TooLarge {
            field: "outbox item",
            limit: LONGEST_ITEM,
        });
    }
    let temp = dir.join(format!("{TEMP_PREFIX}{id}{EXTENSION}"));
    let written = (|| -> StoreResult<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        fs::rename(&temp, dir.join(format!("{id}{EXTENSION}")))?;
        Ok(())
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temp);
    }
    written?;
    sync_dir(&dir);
    Ok(id)
}

fn prune_set_aside(dir: &Path, now_ms: i64) {
    let Ok(entries) = fs::read_dir(dir.join(SET_ASIDE_DIR)) else {
        return;
    };
    let mut kept: Vec<(i64, PathBuf)> = Vec::new();
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        if metadata.is_dir() {
            continue;
        }
        let at = metadata
            .modified()
            .ok()
            .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|d| i64::try_from(d.as_millis()).ok())
            .unwrap_or(0);
        if now_ms.saturating_sub(at) > SET_ASIDE_LIFETIME_MS {
            let _ = fs::remove_file(&path);
        } else {
            kept.push((at, path));
        }
    }
    if kept.len() > MOST_SET_ASIDE {
        kept.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
        for (_, path) in kept.split_off(MOST_SET_ASIDE) {
            let _ = fs::remove_file(path);
        }
    }
}

fn set_aside(dir: &Path, path: &Path, name: &str) {
    let aside = dir.join(SET_ASIDE_DIR);
    if fs::create_dir_all(&aside).is_ok() && fs::rename(path, aside.join(name)).is_ok() {
        return;
    }
    let _ = fs::remove_file(path);
}

enum Verdict {
    Keep(OutboxItem),
    SetAside,
    Expired,
}

#[cfg(unix)]
const ITEM_OPEN_FLAGS: i32 = libc::O_NOFOLLOW | libc::O_NONBLOCK;
#[cfg(windows)]
const ITEM_OPEN_FLAGS: u32 = windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;

#[cfg(unix)]
fn is_reparse_point(_metadata: &fs::Metadata) -> bool {
    false
}

#[cfg(windows)]
fn is_reparse_point(metadata: &fs::Metadata) -> bool {
    metadata.file_attributes()
        & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
        != 0
}

fn open_item(path: &Path) -> Option<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(ITEM_OPEN_FLAGS)
        .open(path)
        .ok()?;
    let metadata = file.metadata().ok()?;
    (metadata.is_file() && !is_reparse_point(&metadata) && metadata.len() <= LONGEST_ITEM)
        .then_some(file)
}

fn judge(path: &Path, stem: &str, now_ms: i64) -> Verdict {
    let Some(file) = open_item(path) else {
        return Verdict::SetAside;
    };
    let mut bytes = Vec::new();
    if file
        .take(LONGEST_ITEM.saturating_add(1))
        .read_to_end(&mut bytes)
        .is_err()
        || u64::try_from(bytes.len()).unwrap_or(u64::MAX) > LONGEST_ITEM
    {
        return Verdict::SetAside;
    }
    let Ok(envelope) = serde_json::from_slice::<Envelope>(&bytes) else {
        return Verdict::SetAside;
    };
    if envelope.v != OUTBOX_VERSION || envelope.id != stem {
        return Verdict::SetAside;
    }
    if envelope.created_ms > now_ms.saturating_add(FUTURE_SLACK_MS)
        || now_ms.saturating_sub(envelope.created_ms) > ITEM_LIFETIME_MS
    {
        return Verdict::Expired;
    }
    let carries_send_key = matches!(envelope.action, OutboxAction::SendToMac { .. });
    match (&envelope.send_key, carries_send_key) {
        (None, _) => {}
        (Some(key), true) if is_send_key(key) => {}
        (Some(_), _) => return Verdict::SetAside,
    }
    match envelope.action.validated() {
        Some(action) => Verdict::Keep(OutboxItem {
            id: envelope.id,
            created_ms: envelope.created_ms,
            send_key: envelope.send_key,
            action,
        }),
        None => Verdict::SetAside,
    }
}

fn modified_ms(path: &Path) -> Option<i64> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    let since = modified.duration_since(std::time::UNIX_EPOCH).ok()?;
    i64::try_from(since.as_millis()).ok()
}

pub fn read_pending(app_group_dir: &Path, now_ms: i64) -> StoreResult<Drained> {
    let dir = outbox_dir(app_group_dir);
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Drained::default()),
        Err(error) => return Err(error.into()),
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    names.sort();
    let mut drained = Drained::default();
    for name in names {
        let path = dir.join(&name);
        if name.starts_with(TEMP_PREFIX) {
            if modified_ms(&path).is_none_or(|at| now_ms.saturating_sub(at) > STALE_TEMP_MS) {
                let _ = fs::remove_file(&path);
            }
            continue;
        }
        let Some(stem) = name.strip_suffix(EXTENSION).filter(|stem| is_item_id(stem)) else {
            set_aside(&dir, &path, &name);
            drained.set_aside = drained.set_aside.saturating_add(1);
            continue;
        };
        if drained.items.len() >= MOST_ITEMS {
            break;
        }
        match judge(&path, stem, now_ms) {
            Verdict::Keep(item) => drained.items.push(item),
            Verdict::SetAside => {
                set_aside(&dir, &path, &name);
                drained.set_aside = drained.set_aside.saturating_add(1);
            }
            Verdict::Expired => {
                let _ = fs::remove_file(&path);
                drained.expired = drained.expired.saturating_add(1);
            }
        }
    }
    prune_set_aside(&dir, now_ms);
    Ok(drained)
}

pub fn finish(app_group_dir: &Path, id: &str) -> StoreResult<()> {
    if !is_item_id(id) {
        return Err(StoreError::Invalid("outbox id"));
    }
    let dir = outbox_dir(app_group_dir);
    match fs::remove_file(dir.join(format!("{id}{EXTENSION}"))) {
        Ok(()) => {
            sync_dir(&dir);
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

pub fn was_applied(conn: &Connection, id: &str) -> StoreResult<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM outbox_applied WHERE id = ?1",
            params![id],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

pub fn mark_applied(tx: &Transaction<'_>, id: &str, now_ms: i64) -> StoreResult<()> {
    tx.prepare_cached("INSERT OR IGNORE INTO outbox_applied (id, applied_ms) VALUES (?1, ?2)")?
        .execute(params![id, now_ms])?;
    tx.prepare_cached("DELETE FROM outbox_applied WHERE applied_ms < ?1")?
        .execute(params![
            now_ms.saturating_sub(ITEM_LIFETIME_MS.saturating_mul(2))
        ])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_700_000_000_000;

    fn stem() -> String {
        format!("{NOW:013}-{}", uuid::Uuid::new_v4().hyphenated())
    }

    #[cfg(unix)]
    fn judged_within(path: PathBuf, stem: String) -> Option<bool> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let kept = matches!(judge(&path, &stem, NOW), Verdict::Keep(_));
            let _ = tx.send(kept);
        });
        rx.recv_timeout(std::time::Duration::from_secs(5)).ok()
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_swapped_in_after_listing_is_set_aside_without_blocking() {
        let dir = tempfile::tempdir().unwrap();
        let stem = stem();
        let path = dir.path().join(format!("{stem}{EXTENSION}"));
        let made = std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap();
        assert!(made.success());
        assert_eq!(judged_within(path, stem), Some(false));
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_swapped_in_after_listing_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let group = dir.path().join("group");
        let id = enqueue(
            &group,
            OutboxAction::Open {
                url: "https://a.example/".into(),
            },
            NOW,
        )
        .unwrap();
        let real = outbox_dir(&group).join(format!("{id}{EXTENSION}"));
        let link = dir.path().join(format!("{id}{EXTENSION}"));
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert_eq!(judged_within(real, id.clone()), Some(true));
        assert_eq!(judged_within(link, id), Some(false));
    }

    fn write_send(group: &Path, send_key: Option<&str>, kind: &str) -> String {
        let stem = stem();
        let dir = outbox_dir(group);
        fs::create_dir_all(&dir).unwrap();
        let mut envelope = serde_json::json!({
            "v": 1, "id": stem, "createdMs": NOW, "kind": kind,
            "url": "https://a.example/", "title": "A", "deviceId": "maca", "spaceId": null,
        });
        if let Some(key) = send_key {
            envelope["sendKey"] = key.into();
        }
        fs::write(
            dir.join(format!("{stem}{EXTENSION}")),
            serde_json::to_vec(&envelope).unwrap(),
        )
        .unwrap();
        stem
    }

    #[test]
    fn a_send_keeps_the_wire_key_it_was_handed_and_rejects_a_forged_one() {
        let dir = tempfile::tempdir().unwrap();
        let group = dir.path();
        let wire = "0b6f6f4e-8a3b-4e0e-9c55-6f1f7c1f0b2a";
        let kept = write_send(group, Some(wire), "sendToMac");
        let plain = write_send(group, None, "sendToMac");
        write_send(group, Some(&wire.to_uppercase()), "sendToMac");
        write_send(group, Some("send:x"), "sendToMac");
        write_send(group, Some(wire), "addTab");
        let drained = read_pending(group, NOW).unwrap();
        assert_eq!(drained.set_aside, 3);
        let mut keys: Vec<(String, Option<String>)> = drained
            .items
            .iter()
            .map(|item| (item.id.clone(), item.send_key.clone()))
            .collect();
        keys.sort();
        let mut expected = vec![(kept, Some(wire.to_owned())), (plain, None)];
        expected.sort();
        assert_eq!(keys, expected);
    }

    #[test]
    fn the_set_aside_folder_keeps_only_recent_and_bounded_items() {
        let dir = tempfile::tempdir().unwrap();
        let group = dir.path();
        let outbox = outbox_dir(group);
        fs::create_dir_all(&outbox).unwrap();
        for n in 0..(MOST_SET_ASIDE + 10) {
            fs::write(outbox.join(format!("junk-{n:03}")), b"x").unwrap();
        }
        let drained = read_pending(group, NOW).unwrap();
        assert_eq!(
            drained.set_aside,
            u32::try_from(MOST_SET_ASIDE + 10).unwrap()
        );
        read_pending(group, NOW).unwrap();
        let aside = outbox.join(SET_ASIDE_DIR);
        assert_eq!(fs::read_dir(&aside).unwrap().count(), MOST_SET_ASIDE);
        let later = NOW + 1_000 + SET_ASIDE_LIFETIME_MS;
        let now_real = i64::try_from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis(),
        )
        .unwrap();
        read_pending(group, later.max(now_real + SET_ASIDE_LIFETIME_MS + 1_000)).unwrap();
        assert_eq!(fs::read_dir(&aside).unwrap().count(), 0);
    }
}
