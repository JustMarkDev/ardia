use crate::ids::{DownloadId, ProfileId, WindowId};
use crate::json::{self, Fields};
use crate::macros::string_enum;
use crate::state::BrowserState;
use crate::windows::WindowKind;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

#[cfg(unix)]
#[path = "downloads/unix.rs"]
mod platform;
#[cfg(windows)]
#[path = "downloads/windows.rs"]
mod platform;

string_enum!(DownloadState { Downloading = "downloading", Finished = "finished", Failed = "failed", Cancelled = "cancelled" } default Downloading);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DownloadFailureReason {
    AccessDenied,
    DiskFull,
    PathTooLong,
    InvalidPath,
    FileTooLarge,
    File,
    Blocked,
    Network,
    Server,
    Transient,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Download {
    pub id: DownloadId,
    #[serde(default, deserialize_with = "json::lenient")]
    pub url: String,
    #[serde(default, deserialize_with = "json::lenient")]
    pub filename: String,
    #[serde(default, deserialize_with = "json::lenient")]
    pub path: String,
    pub state: DownloadState,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient_option"
    )]
    pub failure_reason: Option<DownloadFailureReason>,
    #[serde(default, deserialize_with = "json::lenient")]
    pub paused: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient"
    )]
    pub dangerous: Option<bool>,
    #[serde(
        default,
        deserialize_with = "json::finite_f64",
        serialize_with = "json::serialize_f64"
    )]
    pub received: f64,
    #[serde(
        default,
        deserialize_with = "json::finite_f64",
        serialize_with = "json::serialize_f64"
    )]
    pub total: f64,
    #[serde(
        default,
        deserialize_with = "json::finite_f64",
        serialize_with = "json::serialize_f64"
    )]
    pub speed: f64,
    #[serde(default, deserialize_with = "json::lenient")]
    pub mime_type: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient"
    )]
    pub profile: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient"
    )]
    pub off_the_record: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient"
    )]
    pub staging: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient",
        serialize_with = "json::serialize_option_f64"
    )]
    pub start_time: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient_option"
    )]
    pub file: Option<FileIdentity>,
    #[serde(flatten)]
    pub extra: Fields,
}

impl Download {
    pub fn row_is_valid(row: &Value) -> bool {
        row.as_object().is_some_and(|f| {
            json::string(f.get("id"))
                && json::string(f.get("state"))
                && DownloadState::from_key(f["state"].as_str().unwrap_or("")).is_some()
                && f.get("profile")
                    .is_none_or(|p| p.is_null() || p.is_string())
        })
    }

    fn progress_bytes(&self) -> Option<(f64, f64)> {
        if !self.total.is_finite() || self.total <= 0.0 {
            return None;
        }
        let received = if self.received.is_finite() {
            self.received.clamp(0.0, self.total)
        } else {
            0.0
        };
        Some((received, self.total))
    }

    pub fn progress(&self) -> Option<f64> {
        let (received, total) = self.progress_bytes()?;
        Some(received / total)
    }

    pub fn is_private(&self) -> bool {
        self.off_the_record == Some(true)
            || self
                .profile
                .as_deref()
                .is_some_and(|p| p.starts_with(crate::ids::INCOGNITO_PREFIX))
    }

    pub fn is_active(&self) -> bool {
        self.state == DownloadState::Downloading
    }

    pub(crate) fn differs_only_in_progress(&self, next: &Download) -> bool {
        let Download {
            id,
            url,
            filename,
            path,
            state,
            failure_reason,
            paused,
            dangerous,
            received: _,
            total,
            speed: _,
            mime_type,
            profile,
            off_the_record,
            staging,
            start_time,
            file,
            extra,
        } = next;
        self.state == DownloadState::Downloading
            && *state == DownloadState::Downloading
            && self.id == *id
            && self.url == *url
            && self.filename == *filename
            && self.path == *path
            && self.failure_reason == *failure_reason
            && self.paused == *paused
            && self.dangerous == *dangerous
            && self.total == *total
            && self.mime_type == *mime_type
            && self.profile == *profile
            && self.off_the_record == *off_the_record
            && self.staging == *staging
            && self.start_time == *start_time
            && self.file == *file
            && self.extra == *extra
    }

    pub fn saved(&self) -> Download {
        let mut out = self.clone();
        if out.state == DownloadState::Downloading {
            out.state = DownloadState::Failed;
            out.failure_reason = None;
        }
        out.extra.shift_remove("failureReason");
        out.extra.shift_remove("stagingId");
        out.extra.shift_remove("destination");
        out
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileIdentity {
    device: u64,
    inode: u64,
    #[serde(rename = "size")]
    len: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    modified_ns: Option<u64>,
}

impl FileIdentity {
    fn with_id(device: u64, inode: u64, found: &std::fs::Metadata) -> FileIdentity {
        FileIdentity {
            device,
            inode,
            len: found.len(),
            modified_ns: found
                .modified()
                .ok()
                .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
                .and_then(|since| u64::try_from(since.as_nanos()).ok()),
        }
    }

    pub fn of_regular_file_without_following(path: &str) -> Option<FileIdentity> {
        if path.is_empty() {
            return None;
        }
        let file = platform::open_without_following(path).ok()?;
        let found = file.metadata().ok()?;
        if !found.file_type().is_file() {
            return None;
        }
        Self::of_file(&file)
    }

    pub fn same_file(&self, other: &FileIdentity) -> bool {
        self.device == other.device && self.inode == other.inode
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TrashRequest {
    pub download: Download,
}

impl TrashRequest {
    pub fn path(&self) -> &str {
        &self.download.path
    }

    pub fn still_names(&self, current: Option<&Download>) -> bool {
        let chosen = &self.download;
        current.is_some_and(|row| {
            row.id == chosen.id
                && row.state == DownloadState::Finished
                && chosen.state == DownloadState::Finished
                && !row.path.is_empty()
                && row.path == chosen.path
                && row.start_time == chosen.start_time
        })
    }

    pub fn may_move(
        &self,
        current: Option<&Download>,
        downloaded: Option<FileIdentity>,
        on_disk: Option<FileIdentity>,
    ) -> bool {
        self.still_names(current) && downloaded.is_some() && on_disk == downloaded
    }
}

fn canonical_profile_folder(raw: &str) -> String {
    if raw.is_empty() {
        "Default".to_owned()
    } else if raw == "Default" || raw.starts_with("Profile ") {
        raw.to_owned()
    } else {
        format!("Profile {raw}")
    }
}

fn saved_profile_folder(profile: &str) -> Option<String> {
    if profile == "." || profile == ".." || profile.contains(['/', '\\', '\0']) {
        return None;
    }
    Some(canonical_profile_folder(profile))
}

fn download_profile_folder(download: &Download) -> String {
    profile_folder_of(download.profile.as_deref().unwrap_or(""))
}

pub fn profile_folder_of(raw: &str) -> String {
    let trimmed = raw.trim_end_matches(['/', '\\']);
    let folder = trimmed
        .rsplit_once(['/', '\\'])
        .map_or(trimmed, |(_, folder)| folder);
    canonical_profile_folder(folder)
}

fn strip_profile_prefix(folder: &str) -> &str {
    match folder.strip_prefix("Profile ") {
        Some(rest) if !rest.is_empty() => rest,
        _ => folder,
    }
}

pub fn private_session(state: &BrowserState, profile: &ProfileId) -> Option<String> {
    profile
        .is_incognito()
        .then(|| saved_profile_folder(&state.engine_profile(&profile.incognito_original())))?
}

pub fn engine_profile_of_folder(profile: &str) -> &str {
    let trimmed = profile.trim_end_matches(['/', '\\']);
    let folder = trimmed
        .rsplit_once(['/', '\\'])
        .map_or(trimmed, |(_, folder)| folder);
    match folder {
        "Default" => "",
        _ => strip_profile_prefix(folder),
    }
}

pub fn download_engine_profile(download: &Download) -> &str {
    engine_profile_of_folder(download.profile.as_deref().unwrap_or(""))
}

pub fn download_session(state: &BrowserState, download: &Download) -> Option<String> {
    if download.off_the_record == Some(true) {
        return Some(download_profile_folder(download));
    }
    let profile = ProfileId::new(download.profile.as_deref()?);
    private_session(state, &profile)
}

pub fn private_session_open(state: &BrowserState, session: &str) -> bool {
    state.windows.values().any(|w| {
        w.kind == WindowKind::Incognito
            && private_session(state, &w.profile_id).as_deref() == Some(session)
    })
}

pub fn download_belongs_to(state: &BrowserState, download: &Download, profile: &ProfileId) -> bool {
    saved_profile_folder(&state.engine_profile(profile)).as_deref()
        == Some(download_profile_folder(download).as_str())
}

pub fn download_visible_in(state: &BrowserState, download: &Download, window: &WindowId) -> bool {
    let Some(shown) = state.window(window.as_str()) else {
        return false;
    };
    let session = download_session(state, download);
    if shown.kind == WindowKind::Incognito {
        return session.is_some() && session == private_session(state, &shown.profile_id);
    }
    session.is_none() && download_belongs_to(state, download, &shown.profile_id)
}

fn finite_start(download: &Download) -> Option<f64> {
    download.start_time.filter(|t| t.is_finite())
}

pub type DownloadIter<'a> =
    std::iter::Map<std::slice::Iter<'a, Arc<Download>>, fn(&Arc<Download>) -> &Download>;

#[derive(Clone, Copy, Debug)]
pub struct DownloadRows<'a>(&'a [Arc<Download>]);

impl<'a> DownloadRows<'a> {
    pub fn iter(self) -> DownloadIter<'a> {
        self.0.iter().map(Arc::as_ref as _)
    }

    pub fn len(self) -> usize {
        self.0.len()
    }

    pub fn is_empty(self) -> bool {
        self.0.is_empty()
    }

    pub fn first(self) -> Option<&'a Download> {
        self.0.first().map(Arc::as_ref)
    }
}

impl<'a> IntoIterator for DownloadRows<'a> {
    type Item = &'a Download;
    type IntoIter = DownloadIter<'a>;

    fn into_iter(self) -> DownloadIter<'a> {
        self.iter()
    }
}

impl std::ops::Index<usize> for DownloadRows<'_> {
    type Output = Download;

    fn index(&self, index: usize) -> &Download {
        &self.0[index]
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EngineListing {
    pub profile: String,
    pub through: Option<f64>,
    pub heard: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DownloadList {
    items: Vec<Arc<Download>>,
    ended: HashSet<DownloadId>,
    removed: HashSet<DownloadId>,
    pub(crate) engine_listed: BTreeMap<String, f64>,
    pub(crate) engine_history_legacy: bool,
    pub(crate) loaded_at: Option<f64>,
    pub(crate) engine_removals: BTreeMap<String, String>,
    restored_unheard: HashSet<DownloadId>,
}

pub fn is_engine_download_id(id: &str) -> bool {
    id.len() == 36
        && id.char_indices().all(|(at, c)| match at {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

impl DownloadList {
    pub fn from_saved(rows: Vec<Download>) -> Self {
        let mut seen = std::collections::HashSet::new();
        let mut kept_ids = HashSet::new();
        let mut restored_unheard = HashSet::new();
        let items = rows
            .into_iter()
            .filter(|d| !d.is_private())
            .filter(|d| {
                let Some(start) = d.start_time.filter(|_| !d.path.is_empty()) else {
                    return true;
                };
                seen.insert((
                    download_profile_folder(d),
                    d.url.clone(),
                    d.path.clone(),
                    start.to_bits(),
                ))
            })
            .enumerate()
            .map(|(i, mut d)| {
                if !is_engine_download_id(d.id.as_str()) || !kept_ids.insert(d.id.clone()) {
                    d.id = DownloadId::from(format!("saved-{i}"));
                }
                if d.state == DownloadState::Downloading {
                    d.state = DownloadState::Failed;
                    d.failure_reason = None;
                    d.staging = None;
                }
                restored_unheard.insert(d.id.clone());
                Arc::new(d)
            })
            .collect();
        DownloadList {
            items,
            restored_unheard,
            ..DownloadList::default()
        }
    }

    pub fn restored_unheard(&self, id: &str) -> bool {
        self.restored_unheard.contains(id)
    }

    pub fn heard(&mut self, id: &str) {
        self.restored_unheard.remove(id);
    }

    pub fn engine_listed(&self) -> &BTreeMap<String, f64> {
        &self.engine_listed
    }

    pub fn engine_history_legacy(&self) -> bool {
        self.engine_history_legacy
    }

    pub fn engine_removals(&self) -> &BTreeMap<String, String> {
        &self.engine_removals
    }

    pub fn adopts_from_engine(&self, download: &Download) -> bool {
        let id = download.id.as_str();
        if self.get(id).is_some() {
            return true;
        }
        if self.was_removed(id) || self.has_ended(id) || self.engine_removals.contains_key(id) {
            return false;
        }
        if download.is_private() || download.is_active() {
            return true;
        }
        let Some(start) = finite_start(download) else {
            return true;
        };
        match self.engine_listed.get(&download_profile_folder(download)) {
            Some(through) => start > *through,
            None => !self.engine_history_legacy || self.loaded_at.is_some_and(|at| start >= at),
        }
    }

    pub fn moves_engine_mark(&self, profile: &str, through: f64) -> bool {
        through.is_finite()
            && self
                .engine_listed
                .get(&profile_folder_of(profile))
                .is_none_or(|marked| through > *marked)
    }

    pub fn note_engine_listed(&mut self, profile: &str, through: f64) {
        if self.moves_engine_mark(profile, through) {
            self.engine_listed
                .insert(profile_folder_of(profile), through);
        }
    }

    pub fn items(&self) -> DownloadRows<'_> {
        DownloadRows(&self.items)
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn get(&self, id: &str) -> Option<&Download> {
        self.items.iter().find(|d| d.id == id).map(Arc::as_ref)
    }

    pub fn upsert(&mut self, download: Download) {
        self.restored_unheard.remove(&download.id);
        if let Some(index) = self.items.iter().position(|d| d.id == download.id) {
            if finite_start(&self.items[index]) == finite_start(&download) {
                self.items[index] = Arc::new(download);
                return;
            }
            self.items.remove(index);
        }
        let at = match finite_start(&download) {
            Some(start) => self
                .items
                .iter()
                .rposition(|d| finite_start(d).is_some_and(|other| other > start))
                .map_or(0, |last_newer| last_newer + 1),
            None => 0,
        };
        self.items.insert(at, Arc::new(download));
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.items.len();
        let ended = &mut self.ended;
        let removed = &mut self.removed;
        self.items.retain(|d| {
            let kept = d.id != id;
            if !kept {
                removed.insert(d.id.clone());
                if d.is_private() {
                    ended.insert(d.id.clone());
                }
            }
            kept
        });
        before != self.items.len()
    }

    pub fn clear_inactive(&mut self) -> usize {
        self.clear_inactive_where(|_| true)
    }

    pub fn clear_inactive_where(&mut self, cleared: impl Fn(&Download) -> bool) -> usize {
        let before = self.items.len();
        let ended = &mut self.ended;
        let removed = &mut self.removed;
        self.items.retain(|d| {
            let kept = d.is_active() || !cleared(d);
            if !kept {
                removed.insert(d.id.clone());
                if d.is_private() {
                    ended.insert(d.id.clone());
                }
            }
            kept
        });
        before - self.items.len()
    }

    pub fn has_ended(&self, id: &str) -> bool {
        self.ended.contains(id)
    }

    pub fn was_removed(&self, id: &str) -> bool {
        self.removed.contains(id)
    }

    pub fn end(&mut self, id: DownloadId) {
        self.ended.insert(id);
    }

    pub fn forget_ended(&mut self, gone: impl Fn(&Download) -> bool) -> Vec<Download> {
        let (forgotten, kept): (Vec<Arc<Download>>, Vec<Arc<Download>>) =
            std::mem::take(&mut self.items)
                .into_iter()
                .partition(|d| gone(d));
        self.items = kept;
        self.ended.extend(forgotten.iter().map(|d| d.id.clone()));
        forgotten.into_iter().map(Arc::unwrap_or_clone).collect()
    }

    pub fn active_progress(&self) -> Option<f64> {
        let active = self
            .items()
            .iter()
            .filter(|d| d.is_active() && !d.paused)
            .filter_map(Download::progress_bytes);
        let scale = active.clone().map(|(_, total)| total).reduce(f64::max)?;
        let mut received = 0.0;
        let mut total = 0.0;
        for (bytes, size) in active {
            received += bytes / scale;
            total += size / scale;
        }
        Some((received / total).clamp(0.0, 1.0))
    }

    pub fn saved(&self) -> Vec<Download> {
        self.items
            .iter()
            .filter(|d| !d.is_private())
            .map(|d| d.saved())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn real_row() -> Value {
        json!({"offTheRecord": false, "id": "saved-0", "startTime": 1795614276481.391, "filename": "clip.mp4", "dangerous": false, "total": 6315552, "sha256": "dd6b", "mimeType": "video/mp4", "path": "/Users/me/Downloads/clip.mp4", "paused": false, "state": "finished", "url": "https://x.example/clip.mp4", "error": null, "profile": "", "speed": 0, "received": 6315552})
    }

    #[test]
    fn active_progress_counts_only_known_sizes_and_bounds_each_download() {
        let mut list = DownloadList::default();
        let row = |id: &str, received, total| {
            let mut d: Download = serde_json::from_value(real_row()).unwrap();
            d.id = DownloadId::new(id);
            d.state = DownloadState::Downloading;
            d.received = received;
            d.total = total;
            d
        };
        list.upsert(row("unknown", 240.0, 0.0));
        assert_eq!(list.active_progress(), None);
        list.upsert(row("known", 208.0, 208.0));
        assert_eq!(list.active_progress(), Some(1.0));
        list.upsert(row("known", 104.0, 208.0));
        assert_eq!(list.active_progress(), Some(0.5));
        list.upsert(row("over", 500.0, 104.0));
        assert_eq!(list.active_progress(), Some(2.0 / 3.0));
        list.upsert(row("known", f64::MAX, f64::MAX));
        list.upsert(row("over", f64::NAN, f64::MAX));
        assert_eq!(list.active_progress(), Some(0.5));
    }

    #[test]
    fn progress_bounds_invalid_byte_counts() {
        let mut d: Download = serde_json::from_value(real_row()).unwrap();
        d.total = 100.0;
        for received in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0] {
            d.received = received;
            assert_eq!(d.progress(), Some(0.0));
        }
        d.received = 101.0;
        assert_eq!(d.progress(), Some(1.0));
        for total in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            d.total = total;
            assert_eq!(d.progress(), None);
        }
    }

    #[test]
    fn real_download_rows_round_trip_with_extra_fields() {
        assert!(Download::row_is_valid(&real_row()));
        let d: Download = serde_json::from_value(real_row()).unwrap();
        assert_eq!(d.progress(), Some(1.0));
        let out = serde_json::to_value(&d).unwrap();
        assert_eq!(out["sha256"], json!("dd6b"));
        assert_eq!(out["total"], json!(6315552));
        assert_eq!(out["startTime"], json!(1795614276481.391));
        assert!(!Download::row_is_valid(
            &json!({"id": "x", "state": "exploded"})
        ));
        assert!(!Download::row_is_valid(
            &json!({"id": "x", "state": "failed", "profile": 3})
        ));
    }

    #[test]
    fn failed_downloads_round_trip_only_known_reasons() {
        let mut row = json!({"id": "d", "state": "failed"});
        for (reason, expected) in [
            (None, None),
            (Some("diskFull"), Some(DownloadFailureReason::DiskFull)),
            (Some("unknown /private/path"), None),
        ] {
            if let Some(reason) = reason {
                row["failureReason"] = json!(reason);
            }
            assert!(Download::row_is_valid(&row));
            let download: Download = serde_json::from_value(row.clone()).unwrap();
            assert_eq!(download.failure_reason, expected);
            let saved = serde_json::to_value(download.saved()).unwrap();
            assert_eq!(
                saved.get("failureReason"),
                expected.map(|_| json!("diskFull")).as_ref()
            );
            assert_eq!(serde_json::from_value::<Download>(saved).unwrap(), download);
        }
    }

    #[test]
    fn saved_lists_drop_private_rows_and_fail_unfinished_ones() {
        let mut active: Download = serde_json::from_value(real_row()).unwrap();
        active.state = DownloadState::Downloading;
        active.failure_reason = Some(DownloadFailureReason::Network);
        assert_eq!(active.saved().failure_reason, None);
        active.url = "https://x.example/b".into();
        let mut private = active.clone();
        private.off_the_record = Some(true);
        private.url = "https://x.example/c".into();
        let finished: Download = serde_json::from_value(real_row()).unwrap();
        let list = DownloadList::from_saved(vec![finished.clone(), finished, active, private]);
        assert_eq!(list.len(), 2);
        assert_eq!(list.items()[1].state, DownloadState::Failed);
        assert_eq!(list.items()[1].failure_reason, None);
        assert_eq!(list.items()[1].id.as_str(), "saved-1");
        let mut list = list;
        let mut live: Download = serde_json::from_value(real_row()).unwrap();
        live.id = DownloadId::new("live");
        live.state = DownloadState::Downloading;
        live.received = 1.0;
        live.total = 4.0;
        list.upsert(live);
        assert_eq!(list.active_progress(), Some(0.25));
        assert_eq!(list.saved()[0].state, DownloadState::Failed);
        assert_eq!(list.clear_inactive(), 2);
        assert!(list.remove("live"));
        assert!(list.is_empty());
    }

    #[test]
    fn move_to_trash_only_moves_the_row_and_file_the_user_chose() {
        let dir = std::env::temp_dir().join(format!("ardia-trash-choice-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let file = dir.join("clip.mp4");
        std::fs::write(&file, b"first").expect("file");
        let mut chosen: Download = serde_json::from_value(real_row()).unwrap();
        chosen.path = file.to_string_lossy().into_owned();
        let downloaded = FileIdentity::of(&chosen.path);
        assert!(downloaded.is_some());
        let request = TrashRequest {
            download: chosen.clone(),
        };
        assert!(request.may_move(Some(&chosen), downloaded, FileIdentity::of(&chosen.path)));
        assert!(
            !request.may_move(Some(&chosen), None, FileIdentity::of(&chosen.path)),
            "nothing recorded which file was downloaded"
        );
        assert!(
            !request.may_move(None, downloaded, downloaded),
            "the row was removed"
        );
        let mut again = chosen.clone();
        again.state = DownloadState::Downloading;
        assert!(
            !request.may_move(Some(&again), downloaded, downloaded),
            "the same id is downloading again"
        );
        let mut redone = chosen.clone();
        redone.start_time = Some(1.0);
        assert!(
            !request.may_move(Some(&redone), downloaded, downloaded),
            "the same id finished a new download"
        );
        let mut moved = chosen.clone();
        moved.path = dir.join("other.mp4").to_string_lossy().into_owned();
        assert!(
            !request.may_move(Some(&moved), downloaded, downloaded),
            "a new path"
        );
        std::fs::rename(&file, dir.join("aside.mp4")).expect("gone");
        assert!(
            !request.may_move(Some(&chosen), downloaded, FileIdentity::of(&chosen.path)),
            "the file is gone"
        );
        std::fs::write(&file, b"another file").expect("replaced");
        let replacement = FileIdentity::of(&chosen.path);
        assert!(
            !request.may_move(Some(&chosen), downloaded, replacement),
            "a different file sits at the path"
        );
        assert!(
            !downloaded
                .expect("downloaded")
                .same_file(&replacement.expect("replacement"))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saved_history_keeps_the_same_file_from_another_profile_and_rows_without_a_time() {
        let mine: Download = serde_json::from_value(real_row()).unwrap();
        let mut theirs = mine.clone();
        theirs.profile = Some("work".into());
        let mut untimed = mine.clone();
        untimed.start_time = None;
        let list =
            DownloadList::from_saved(vec![mine.clone(), theirs, untimed.clone(), untimed, mine]);
        assert_eq!(list.len(), 4);
    }

    #[test]
    fn upsert_prepends_newest_and_from_saved_preserves_newest_first_order() {
        let row = |id: &str, name: &str, start_time: f64| {
            let mut d: Download = serde_json::from_value(real_row()).unwrap();
            d.id = DownloadId::new(id);
            d.filename = name.into();
            d.path = format!("/Users/me/Downloads/{name}");
            d.url = format!("https://x.example/{name}");
            d.start_time = Some(start_time);
            d
        };
        let oldest = row("d1", "oldest.zip", 1_000.0);
        let newer = row("d2", "newer.zip", 2_000.0);
        let newest = row("d3", "newest.zip", 3_000.0);
        let mut list = DownloadList::default();
        list.upsert(oldest.clone());
        list.upsert(newer);
        list.upsert(newest);
        let mut updated_oldest = oldest;
        updated_oldest.received = 123.0;
        list.upsert(updated_oldest);
        fn names<'a>(items: impl IntoIterator<Item = &'a Download>) -> Vec<&'a str> {
            items.into_iter().map(|d| d.filename.as_str()).collect()
        }
        assert_eq!(
            names(list.items()),
            ["newest.zip", "newer.zip", "oldest.zip"]
        );
        let saved = list.saved();
        assert_eq!(names(&saved), ["newest.zip", "newer.zip", "oldest.zip"]);
        let reloaded = DownloadList::from_saved(saved);
        assert_eq!(
            names(reloaded.items()),
            ["newest.zip", "newer.zip", "oldest.zip"]
        );
    }

    #[test]
    fn upsert_keeps_newest_first_when_older_download_arrives_after_newer_one() {
        let row = |id: &str, start_time: f64| {
            let mut d: Download = serde_json::from_value(real_row()).unwrap();
            d.id = DownloadId::new(id);
            d.filename = format!("{id}.zip");
            d.path = format!("/Users/me/Downloads/{id}.zip");
            d.url = format!("https://x.example/{id}.zip");
            d.start_time = Some(start_time);
            d
        };
        let mut list = DownloadList::default();
        list.upsert(row("newest", 3_000.0));
        list.upsert(row("oldest", 1_000.0));
        list.upsert(row("middle", 2_000.0));
        list.upsert(row("newest", 3_000.0));
        let ids: Vec<&str> = list.items().iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, ["newest", "middle", "oldest"]);
    }

    #[test]
    fn upsert_skips_untimed_rows_when_ordering_timed_downloads() {
        let row = |id: &str, start_time: Option<f64>| {
            let mut d: Download = serde_json::from_value(real_row()).unwrap();
            d.id = DownloadId::new(id);
            d.filename = format!("{id}.zip");
            d.path = format!("/Users/me/Downloads/{id}.zip");
            d.url = format!("https://x.example/{id}.zip");
            d.start_time = start_time;
            d
        };
        let mut list = DownloadList::default();
        list.upsert(row("a", Some(3_000.0)));
        list.upsert(row("u", None));
        list.upsert(row("b", Some(1_000.0)));
        list.upsert(row("m", Some(2_000.0)));
        let ids: Vec<&str> = list.items().iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, ["u", "a", "m", "b"]);
    }

    #[test]
    fn upsert_places_new_timed_downloads_above_untimed_history() {
        let row = |id: &str, start_time: Option<f64>| {
            let mut d: Download = serde_json::from_value(real_row()).unwrap();
            d.id = DownloadId::new(id);
            d.filename = format!("{id}.zip");
            d.path = format!("/Users/me/Downloads/{id}.zip");
            d.url = format!("https://x.example/{id}.zip");
            d.start_time = start_time;
            d
        };
        let mut list = DownloadList::from_saved(vec![row("u1", None), row("u2", None)]);
        list.upsert(row("fresh", Some(3_000.0)));
        list.upsert(row("older", Some(1_000.0)));
        let ids: Vec<&str> = list.items().iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, ["fresh", "older", "saved-0", "saved-1"]);
    }

    #[test]
    fn upsert_repositions_existing_download_when_start_time_changes() {
        let row = |id: &str, start_time: Option<f64>| {
            let mut d: Download = serde_json::from_value(real_row()).unwrap();
            d.id = DownloadId::new(id);
            d.filename = format!("{id}.zip");
            d.path = format!("/Users/me/Downloads/{id}.zip");
            d.url = format!("https://x.example/{id}.zip");
            d.start_time = start_time;
            d
        };
        let mut list = DownloadList::default();
        list.upsert(row("a", Some(1_000.0)));
        list.upsert(row("b", Some(2_000.0)));
        fn ids(list: &DownloadList) -> Vec<&str> {
            list.items().iter().map(|d| d.id.as_str()).collect()
        }
        assert_eq!(ids(&list), ["b", "a"]);
        list.upsert(row("a", Some(3_000.0)));
        assert_eq!(ids(&list), ["a", "b"]);
        list.upsert(row("a", Some(500.0)));
        assert_eq!(ids(&list), ["b", "a"]);
    }

    const G1: &str = "3f2504e0-4f89-41d3-9a0c-0305e82c3301";
    const G2: &str = "3f2504e0-4f89-41d3-9a0c-0305e82c3302";
    const DEFAULT: &str = "/home/me/.config/ardia/Chromium/Default";

    fn engine_row(id: &str, profile: &str, n: u32) -> Download {
        let mut d: Download = serde_json::from_value(real_row()).unwrap();
        d.id = DownloadId::new(id);
        d.profile = Some(profile.to_owned());
        d.start_time = Some(1_000.0 + f64::from(n));
        d.url = format!("https://x.example/{n}.bin");
        d
    }

    #[test]
    fn saved_rows_keep_their_engine_ids_and_rename_the_rest() {
        let ids = [G1, "not-an-engine-id", G1, "saved-9"];
        let list = DownloadList::from_saved(
            ids.iter()
                .zip(0..)
                .map(|(id, n)| engine_row(id, DEFAULT, n))
                .collect(),
        );
        let ids: Vec<&str> = list.items().iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, [G1, "saved-1", "saved-2", "saved-3"]);
        assert!(is_engine_download_id(&G1.to_uppercase()));
        for id in [
            "",
            "3f2504e0-4f89-41d3-9a0c-0305e82c330",
            "3f2504e0x4f89-41d3-9a0c-0305e82c3301",
            "3f2504e0-4f89-41d3-9a0c-0305e82c330g",
        ] {
            assert!(!is_engine_download_id(id), "{id}");
        }
    }

    #[test]
    fn a_pending_engine_removal_is_never_adopted_again() {
        let mut list = DownloadList::default();
        assert!(list.adopts_from_engine(&engine_row(G1, DEFAULT, 1)));
        list.engine_removals.insert(G1.into(), DEFAULT.into());
        assert!(!list.adopts_from_engine(&engine_row(G1, DEFAULT, 1)));
        assert!(list.adopts_from_engine(&engine_row(G2, DEFAULT, 2)));
    }

    #[test]
    fn a_legacy_list_still_adopts_what_started_after_it_loaded() {
        let mut legacy = DownloadList::from_saved(vec![engine_row(G2, DEFAULT, 2)]);
        legacy.engine_history_legacy = true;
        legacy.loaded_at = Some(1_004.0);
        assert!(
            !legacy.adopts_from_engine(&engine_row(G1, DEFAULT, 3)),
            "history from before the launch it lacks stays hidden"
        );
        assert!(
            legacy.adopts_from_engine(&engine_row(G1, DEFAULT, 4)),
            "a download started this session is never removed history"
        );
        legacy.loaded_at = None;
        assert!(!legacy.adopts_from_engine(&engine_row(G1, DEFAULT, 9)));
    }

    #[test]
    fn engine_history_is_adopted_by_its_profile_mark_or_the_legacy_flag() {
        let work = "/home/me/.config/ardia/Chromium/Profile 2";
        let fresh = DownloadList::default();
        assert!(
            fresh.adopts_from_engine(&engine_row(G1, DEFAULT, 1)),
            "with no saved list every row comes"
        );
        let mut legacy = DownloadList::from_saved(vec![engine_row(G2, DEFAULT, 2)]);
        legacy.engine_history_legacy = true;
        assert!(
            !legacy.adopts_from_engine(&engine_row(G1, DEFAULT, 1)),
            "a list saved before marks hides what it lacks"
        );
        assert!(
            legacy.adopts_from_engine(&engine_row(G2, DEFAULT, 2)),
            "a row it holds still updates"
        );
        let mut private = engine_row(G1, DEFAULT, 1);
        private.off_the_record = Some(true);
        assert!(
            legacy.adopts_from_engine(&private),
            "a private session's row is never history"
        );
        let mut running = engine_row(G1, DEFAULT, 1);
        running.state = DownloadState::Downloading;
        assert!(
            legacy.adopts_from_engine(&running),
            "a running download was never removed"
        );
        let mut unstarted = engine_row(G1, DEFAULT, 1);
        unstarted.start_time = None;
        assert!(
            legacy.adopts_from_engine(&unstarted),
            "a row without a start time can't be placed by a mark"
        );
        legacy.note_engine_listed(&format!("{DEFAULT}/"), 1_005.0);
        assert!(
            !legacy.moves_engine_mark("Default", 1_005.0)
                && !legacy.moves_engine_mark("", f64::NAN)
        );
        assert!(
            !legacy.adopts_from_engine(&engine_row(G1, DEFAULT, 5)),
            "at the mark it was already listed"
        );
        assert!(
            legacy.adopts_from_engine(&engine_row(G1, DEFAULT, 6)),
            "after the mark it was missed"
        );
        assert!(
            !legacy.adopts_from_engine(&engine_row(G1, work, 9)),
            "an unmarked legacy profile still hides"
        );
        assert!(legacy.remove(G2));
        assert!(
            !legacy.adopts_from_engine(&engine_row(G2, DEFAULT, 7)),
            "a removed row never comes back"
        );
        legacy.end(DownloadId::new(G1));
        assert!(
            !legacy.adopts_from_engine(&engine_row(G1, DEFAULT, 8)),
            "nor an ended one"
        );
    }
}

#[cfg(kani)]
mod proofs;
