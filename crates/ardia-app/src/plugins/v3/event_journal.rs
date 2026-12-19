use crate::plugins::v3::host::storage::set_private_dir;
use crate::plugins::v3::host::storage::set_private_file;
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::io::{BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use ardia_state::windows::WindowKind;
use ardia_state::{BrowserState, ProfileId};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const JOURNAL_FILE: &str = "event-journal.jsonl";
pub const MAX_JOURNAL_EVENTS: usize = 10_000;
pub const MAX_JOURNAL_FILE_BYTES: u64 = 8 * 1024 * 1024;
pub const MAX_JOURNAL_LINE_BYTES: usize = 256 * 1024;
const MAX_NAV_TITLE_BYTES: usize = 4 * 1024;
const MAX_NAV_URL_BYTES: usize = 32 * 1024;
const PURGE_FLUSH_TIMEOUT: Duration = Duration::from_secs(2);
pub const DEFAULT_SINCE_LIMIT: usize = 500;
pub const MAX_SINCE_LIMIT: usize = 2_000;
static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn clip_utf8(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn read_bounded_line<R: std::io::BufRead>(
    reader: &mut R,
    out: &mut Vec<u8>,
    max_bytes: usize,
) -> std::io::Result<Option<bool>> {
    out.clear();
    let mut oversized = false;
    let mut saw_any = false;
    loop {
        let chunk = reader.fill_buf()?;
        if chunk.is_empty() {
            return Ok(saw_any.then_some(oversized));
        }
        saw_any = true;
        if let Some(pos) = chunk.iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            if !oversized && out.len().saturating_add(take) <= max_bytes {
                out.extend_from_slice(&chunk[..take]);
            } else {
                oversized = true;
                out.clear();
            }
            reader.consume(take);
            return Ok(Some(oversized));
        }
        let len = chunk.len();
        if !oversized && out.len().saturating_add(len) <= max_bytes {
            out.extend_from_slice(chunk);
        } else {
            oversized = true;
            out.clear();
        }
        reader.consume(len);
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalEvent {
    pub seq: u64,
    pub at_ms: u64,
    #[serde(rename = "type")]
    pub kind: String,
    pub payload: Value,
}

#[derive(Default)]
struct DiffState {
    last: Option<Arc<BrowserState>>,
    tab_urls: HashMap<String, String>,
    history_counts: HashMap<String, usize>,
    profiles: BTreeSet<String>,
}

#[derive(Default)]
struct DiskWriter {
    path: Option<PathBuf>,
    file: Option<std::fs::File>,
}

impl DiskWriter {
    fn reset(&mut self) {
        self.file = None;
        self.path = None;
    }

    fn append(&mut self, path: &Path, lines: &[String]) {
        if self.path.as_deref() != Some(path) || self.file.is_none() {
            self.reset();
            if let Some(parent) = path.parent() {
                if std::fs::create_dir_all(parent).is_err() {
                    return;
                }
                set_private_dir(parent);
            }
            let Ok(file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
            else {
                return;
            };
            set_private_file(path);
            self.path = Some(path.to_path_buf());
            self.file = Some(file);
        }
        let Some(file) = self.file.as_mut() else {
            return;
        };
        for line in lines {
            if writeln!(file, "{line}").is_err() {
                self.reset();
                return;
            }
        }
    }
}

enum DiskOp {
    Append {
        path: PathBuf,
        lines: Vec<String>,
    },
    Rewrite {
        path: PathBuf,
        lines: std::vec::IntoIter<String>,
        for_purge: bool,
    },
    WipeProfile {
        data_dir: PathBuf,
        profile: String,
    },
    Flush(mpsc::Sender<()>),
}

struct Inner {
    path: Option<PathBuf>,
    disk_bytes: u64,
    next_seq: u64,
    earliest_seq: u64,
    events: VecDeque<JournalEvent>,
    diff: DiffState,
}

pub struct EventJournal {
    inner: Mutex<Inner>,
    disk_tx: Mutex<Option<mpsc::Sender<DiskOp>>>,
    rewrite_dirty: Arc<AtomicBool>,
    pending_wipes: Arc<Mutex<Vec<(PathBuf, String)>>>,
}

fn non_private_window(state: &BrowserState, window: &ardia_state::WindowId) -> bool {
    state.window(window.as_str()).is_some_and(|listed| {
        let private = listed.kind == WindowKind::Incognito || listed.profile_id.is_incognito();
        !private && matches!(listed.kind, WindowKind::Main | WindowKind::LittleArdia)
    })
}

impl EventJournal {
    pub fn open(data_dir: &Path, persist: bool) -> Self {
        let path = persist.then(|| {
            data_dir
                .join(super::grants::GRANTS_FOLDER)
                .join(JOURNAL_FILE)
        });
        let mut events = VecDeque::new();
        let mut next_seq = 1u64;
        let mut disk_bytes = 0u64;
        if let Some(path) = path.as_ref()
            && let Ok(file) = std::fs::File::open(path)
        {
            disk_bytes = file.metadata().map(|meta| meta.len()).unwrap_or(0);
            let mut reader = BufReader::new(file);
            let mut buf = Vec::new();
            while let Ok(Some(oversized)) =
                read_bounded_line(&mut reader, &mut buf, MAX_JOURNAL_LINE_BYTES)
            {
                if oversized {
                    continue;
                }
                if let Ok(line) = std::str::from_utf8(&buf)
                    && let Ok(entry) = serde_json::from_str::<JournalEvent>(line.trim_end())
                {
                    next_seq = next_seq.max(entry.seq.saturating_add(1));
                    if events.len() >= MAX_JOURNAL_EVENTS {
                        events.pop_front();
                    }
                    events.push_back(entry);
                }
            }
        }
        let earliest_seq = events.front().map_or(next_seq, |e| e.seq);
        Self {
            inner: Mutex::new(Inner {
                path,
                disk_bytes,
                next_seq,
                earliest_seq,
                events,
                diff: DiffState::default(),
            }),
            disk_tx: Mutex::new(None),
            rewrite_dirty: Arc::new(AtomicBool::new(false)),
            pending_wipes: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn in_memory() -> Self {
        Self {
            inner: Mutex::new(Inner {
                path: None,
                disk_bytes: 0,
                next_seq: 1,
                earliest_seq: 1,
                events: VecDeque::new(),
                diff: DiffState::default(),
            }),
            disk_tx: Mutex::new(None),
            rewrite_dirty: Arc::new(AtomicBool::new(false)),
            pending_wipes: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn send_disk(&self, op: DiskOp) {
        let mut slot = self.disk_tx.lock();
        if slot.is_none() {
            let (tx, rx) = mpsc::channel::<DiskOp>();
            let dirty = Arc::clone(&self.rewrite_dirty);
            let pending_wipes = Arc::clone(&self.pending_wipes);
            if crate::counted::thread_under(
                "ardia-plugin-journal",
                crate::counted::token(),
                move || {
                    let mut writer = DiskWriter::default();
                    while let Ok(op) = rx.recv() {
                        run_disk_op(op, &dirty, &pending_wipes, &mut writer);
                    }
                },
            )
            .is_ok()
            {
                *slot = Some(tx);
            }
        }
        if let Some(tx) = slot.as_ref() {
            let _ = tx.send(op);
        } else {
            let mut writer = DiskWriter::default();
            run_disk_op(op, &self.rewrite_dirty, &self.pending_wipes, &mut writer);
        }
    }

    pub fn enqueue_wipe_profile(&self, data_dir: PathBuf, profile: String) {
        self.send_disk(DiskOp::WipeProfile { data_dir, profile });
        self.flush_until(Instant::now() + PURGE_FLUSH_TIMEOUT);
    }

    #[cfg(test)]
    pub fn flush(&self) {
        self.flush_until(Instant::now() + Duration::from_secs(30));
    }

    pub fn flush_until(&self, deadline: Instant) {
        let tx = self.disk_tx.lock().clone();
        if let Some(tx) = tx {
            let (done_tx, done_rx) = mpsc::channel();
            if tx.send(DiskOp::Flush(done_tx)).is_ok() {
                let wait = deadline.saturating_duration_since(Instant::now());
                let _ = done_rx.recv_timeout(wait);
            }
        }
    }

    pub fn prime(&self, state: &Arc<BrowserState>) {
        let mut inner = self.inner.lock();
        prime_diff(&mut inner.diff, state);
    }

    pub fn latest_cursor(&self) -> u64 {
        self.inner.lock().next_seq.saturating_sub(1)
    }

    pub fn record(&self, kind: &str, payload: Value) -> u64 {
        let dirty = self.rewrite_dirty.load(Ordering::Acquire);
        let (seq, disk_op) = {
            let mut inner = self.inner.lock();
            let entry = push_event(&mut inner, kind, payload);
            let op = prepare_persist_batch(&mut inner, std::slice::from_ref(&entry), dirty);
            (entry.seq, op)
        };
        if let Some(op) = disk_op {
            self.send_disk(op);
        }
        seq
    }

    pub fn observe(&self, state: &Arc<BrowserState>) -> Vec<String> {
        self.observe_update(state, &[])
    }

    pub fn observe_update(
        &self,
        state: &Arc<BrowserState>,
        history_deleted_profiles: &[ProfileId],
    ) -> Vec<String> {
        let dirty = self.rewrite_dirty.load(Ordering::Acquire);
        let (deleted_profiles, disk_op, flush_purge) = {
            let mut inner = self.inner.lock();
            let Some(previous) = inner.diff.last.replace(Arc::clone(state)) else {
                prime_diff(&mut inner.diff, state);
                return Vec::new();
            };
            let mut produced: Vec<(&'static str, Value)> = Vec::new();
            let mut deleted_profiles = Vec::new();
            let mut purged_profile_ids: BTreeSet<String> = BTreeSet::new();
            let mut purged_engine_profiles: BTreeSet<String> = BTreeSet::new();
            let mut topics: Vec<&'static str> = Vec::new();
            let mut changed_tabs = Vec::new();
            let mut removed_tabs = Vec::new();
            if !Arc::ptr_eq(&previous.tabs, &state.tabs) {
                for (id, tab) in state.tabs.iter() {
                    if previous
                        .tabs
                        .get(id)
                        .is_some_and(|old| Arc::ptr_eq(old, tab))
                    {
                        continue;
                    }
                    if !non_private_window(state, &tab.window_id) {
                        inner.diff.tab_urls.remove(id.as_str());
                        continue;
                    }
                    let tab_id = id.to_string();
                    changed_tabs.push(tab_id.clone());
                    let prev_url = inner.diff.tab_urls.get(&tab_id).map(String::as_str);
                    if prev_url != Some(tab.url.as_str()) {
                        if !tab.url.is_empty() {
                            produced.push((
                                "navigation",
                                json!({
                                    "tabId": tab_id,
                                    "windowId": tab.window_id.to_string(),
                                    "profileId": tab.profile_id.to_string(),
                                    "engineProfile": state.engine_profile(&tab.profile_id),
                                    "url": clip_utf8(&tab.url, MAX_NAV_URL_BYTES),
                                    "title": clip_utf8(
                                        tab.custom_title.as_deref().unwrap_or(tab.title.as_str()),
                                        MAX_NAV_TITLE_BYTES,
                                    ),
                                }),
                            ));
                        }
                        inner.diff.tab_urls.insert(tab_id, tab.url.clone());
                    }
                }
                for (id, old) in previous.tabs.iter() {
                    if !state.tabs.contains_key(id) {
                        if non_private_window(&previous, &old.window_id) {
                            removed_tabs.push(id.to_string());
                        }
                        inner.diff.tab_urls.remove(id.as_str());
                    }
                }
                if !changed_tabs.is_empty() || !removed_tabs.is_empty() {
                    topics.push("tabs");
                }
            }
            let mut changed_windows = Vec::new();
            if !Arc::ptr_eq(&previous.windows, &state.windows)
                || !Arc::ptr_eq(&previous.window_order, &state.window_order)
                || !Arc::ptr_eq(&previous.focus_order, &state.focus_order)
            {
                for (id, window) in state.windows.iter() {
                    if !non_private_window(state, id) {
                        continue;
                    }
                    if previous
                        .windows
                        .get(id)
                        .is_none_or(|old| !Arc::ptr_eq(old, window))
                    {
                        changed_windows.push(id.to_string());
                    }
                }
                let removed_public_window = previous
                    .windows
                    .keys()
                    .any(|id| non_private_window(&previous, id) && !state.windows.contains_key(id));
                let public_order_changed = !previous
                    .window_order
                    .iter()
                    .filter(|id| non_private_window(&previous, id))
                    .eq(state
                        .window_order
                        .iter()
                        .filter(|id| non_private_window(state, id)));
                let public_focus_changed = !previous
                    .focus_order
                    .iter()
                    .filter(|id| non_private_window(&previous, id))
                    .eq(state
                        .focus_order
                        .iter()
                        .filter(|id| non_private_window(state, id)));
                if !changed_windows.is_empty()
                    || removed_public_window
                    || public_order_changed
                    || public_focus_changed
                {
                    topics.push("windows");
                }
            }
            let groups_changed = !Arc::ptr_eq(&previous.groups, &state.groups);
            if groups_changed {
                topics.push("groups");
            }
            let splits_changed = !Arc::ptr_eq(&previous.splits, &state.splits);
            if splits_changed {
                topics.push("splits");
            }
            let profiles_changed = !Arc::ptr_eq(&previous.profiles, &state.profiles)
                || !Arc::ptr_eq(&previous.profile_order, &state.profile_order);
            if profiles_changed {
                topics.push("profiles");
            }
            let settings_changed = !Arc::ptr_eq(&previous.settings, &state.settings);
            if settings_changed {
                topics.push("settings");
            }
            let history_changed = !Arc::ptr_eq(&previous.history, &state.history)
                || !history_deleted_profiles.is_empty();
            if history_changed {
                topics.push("history");
            }
            let bookmarks_changed = !Arc::ptr_eq(&previous.bookmarks, &state.bookmarks);
            if bookmarks_changed {
                topics.push("bookmarks");
            }
            let downloads_changed = !Arc::ptr_eq(&previous.downloads, &state.downloads);
            if downloads_changed {
                topics.push("downloads");
            }
            let closed_changed = !Arc::ptr_eq(&previous.closed, &state.closed);
            if closed_changed {
                topics.push("closed");
            }
            if !topics.is_empty() {
                produced.push((
                    "changed",
                    json!({
                        "topics": topics,
                        "changedTabs": changed_tabs,
                        "removedTabs": removed_tabs,
                        "changedWindows": changed_windows,
                        "groupsChanged": groups_changed,
                        "splitsChanged": splits_changed,
                        "profilesChanged": profiles_changed,
                        "settingsChanged": settings_changed,
                        "historyChanged": history_changed,
                        "bookmarksChanged": bookmarks_changed,
                        "downloadsChanged": downloads_changed,
                        "closedChanged": closed_changed,
                    }),
                ));
            }
            if history_changed {
                let mut emitted_engine: BTreeSet<String> = BTreeSet::new();
                for profile in history_deleted_profiles {
                    if profile.is_incognito() {
                        continue;
                    }
                    purged_profile_ids.insert(profile.to_string());
                    let engine = state.engine_profile(profile);
                    purged_engine_profiles.insert(engine.clone());
                    if emitted_engine.insert(engine.clone()) {
                        let before = inner.diff.history_counts.get(&engine).copied().unwrap_or(0);
                        let now = state
                            .history
                            .get(&engine)
                            .map_or(0, |history| history.len());
                        produced.push((
                            "historyDeleted",
                            json!({
                                "profile": engine,
                                "beforeCount": before,
                                "afterCount": now,
                                "cleared": now == 0,
                            }),
                        ));
                    }
                }
                for (profile, history) in state.history.iter() {
                    if emitted_engine.contains(profile) {
                        continue;
                    }
                    if previous
                        .history
                        .get(profile)
                        .is_some_and(|old| Arc::ptr_eq(old, history))
                    {
                        continue;
                    }
                    let before = inner.diff.history_counts.get(profile).copied().unwrap_or(0);
                    let now = history.len();
                    if now < before {
                        purged_engine_profiles.insert(profile.clone());
                        produced.push((
                            "historyDeleted",
                            json!({
                                "profile": profile,
                                "beforeCount": before,
                                "afterCount": now,
                                "cleared": now == 0,
                            }),
                        ));
                    }
                }
                for (profile, before) in &inner.diff.history_counts {
                    if emitted_engine.contains(profile) {
                        continue;
                    }
                    if *before > 0 && !state.history.contains_key(profile) {
                        purged_engine_profiles.insert(profile.clone());
                        produced.push((
                            "historyDeleted",
                            json!({
                                "profile": profile,
                                "beforeCount": before,
                                "afterCount": 0,
                                "cleared": true,
                            }),
                        ));
                    }
                }
                inner.diff.history_counts = state
                    .history
                    .iter()
                    .map(|(profile, history)| (profile.clone(), history.len()))
                    .collect();
            }
            if profiles_changed {
                let current: BTreeSet<String> = state
                    .profiles
                    .keys()
                    .filter(|id| !id.is_incognito())
                    .map(|id| id.to_string())
                    .collect();
                for removed in inner.diff.profiles.difference(&current) {
                    deleted_profiles.push(removed.clone());
                    purged_profile_ids.insert(removed.clone());
                    let removed_engine = previous.engine_profile(&ProfileId::new(removed));
                    let still_used = state
                        .profiles
                        .keys()
                        .any(|id| !id.is_incognito() && state.engine_profile(id) == removed_engine);
                    if !still_used {
                        purged_engine_profiles.insert(removed_engine);
                    }
                    produced.push(("profileDeleted", json!({ "profileId": removed })));
                }
                inner.diff.profiles = current;
            }
            let purge_requested =
                !purged_profile_ids.is_empty() || !purged_engine_profiles.is_empty();
            if purge_requested {
                let _ = purge_navigations(&mut inner, &purged_profile_ids, &purged_engine_profiles);
            }
            let disk_op = if !produced.is_empty() {
                let mut appended = Vec::with_capacity(produced.len());
                for (kind, payload) in produced {
                    appended.push(push_event(&mut inner, kind, payload));
                }
                if purge_requested || dirty {
                    prepare_rewrite_journal(&mut inner, purge_requested)
                } else {
                    prepare_persist_batch(&mut inner, &appended, false)
                }
            } else if purge_requested {
                prepare_rewrite_journal(&mut inner, true)
            } else {
                None
            };
            (deleted_profiles, disk_op, purge_requested)
        };
        if let Some(op) = disk_op {
            self.send_disk(op);
            if flush_purge {
                self.flush_until(Instant::now() + PURGE_FLUSH_TIMEOUT);
            }
        }
        deleted_profiles
    }

    pub fn since(&self, cursor: u64, limit: usize, types: Option<&BTreeSet<String>>) -> Value {
        let inner = self.inner.lock();
        let limit = limit.clamp(1, MAX_SINCE_LIMIT);
        let latest = inner.next_seq.saturating_sub(1);
        let truncated = cursor > 0 && inner.earliest_seq > cursor.saturating_add(1);
        let mut events = Vec::new();
        let mut next_cursor = cursor;
        for entry in &inner.events {
            if entry.seq <= cursor {
                continue;
            }
            if let Some(allowed) = types
                && !allowed.contains(&entry.kind)
            {
                next_cursor = entry.seq;
                continue;
            }
            next_cursor = entry.seq;
            events.push(serde_json::to_value(entry).unwrap_or(Value::Null));
            if events.len() >= limit {
                break;
            }
        }
        if events.is_empty() && next_cursor < latest {
            next_cursor = latest;
        }
        json!({
            "events": events,
            "nextCursor": next_cursor,
            "latestCursor": latest,
            "truncated": truncated,
        })
    }
}

fn prime_diff(diff: &mut DiffState, state: &Arc<BrowserState>) {
    diff.tab_urls = state
        .tabs
        .iter()
        .filter(|(_, tab)| non_private_window(state, &tab.window_id))
        .map(|(id, tab)| (id.to_string(), tab.url.clone()))
        .collect();
    diff.history_counts = state
        .history
        .iter()
        .map(|(profile, history)| (profile.clone(), history.len()))
        .collect();
    diff.profiles = state
        .profiles
        .keys()
        .filter(|id| !id.is_incognito())
        .map(|id| id.to_string())
        .collect();
    diff.last = Some(Arc::clone(state));
}

fn push_event(inner: &mut Inner, kind: &str, payload: Value) -> JournalEvent {
    let seq = inner.next_seq;
    inner.next_seq = inner.next_seq.saturating_add(1);
    let mut entry = JournalEvent {
        seq,
        at_ms: ardia_shell::diagnostics::now_ms(),
        kind: kind.to_owned(),
        payload,
    };
    if serde_json::to_string(&entry).is_ok_and(|line| line.len() + 1 > MAX_JOURNAL_LINE_BYTES) {
        entry.payload = json!({ "truncated": true });
    }
    if inner.events.len() >= MAX_JOURNAL_EVENTS {
        inner.events.pop_front();
    }
    inner.events.push_back(entry.clone());
    if let Some(first) = inner.events.front() {
        inner.earliest_seq = first.seq;
    }
    entry
}

fn purge_navigations(
    inner: &mut Inner,
    profile_ids: &BTreeSet<String>,
    engine_profiles: &BTreeSet<String>,
) -> bool {
    let before = inner.events.len();
    inner.events.retain(|entry| {
        if entry.kind != "navigation" {
            return true;
        }
        let profile_id = entry
            .payload
            .get("profileId")
            .and_then(Value::as_str)
            .unwrap_or("");
        if profile_ids.contains(profile_id) {
            return false;
        }
        let engine_profile = entry
            .payload
            .get("engineProfile")
            .and_then(Value::as_str)
            .unwrap_or(if profile_id == ardia_state::ids::DEFAULT_PROFILE_ID {
                ""
            } else {
                profile_id
            });
        !engine_profiles.contains(engine_profile)
    });
    if inner.events.len() == before {
        return false;
    }
    inner.earliest_seq = inner.events.front().map_or(inner.next_seq, |e| e.seq);
    true
}

fn serialize_lines<'a>(events: impl Iterator<Item = &'a JournalEvent>) -> (Vec<String>, u64) {
    let mut lines = Vec::new();
    let mut bytes = 0u64;
    for entry in events {
        if let Ok(line) = serde_json::to_string(entry) {
            bytes = bytes.saturating_add(line.len() as u64 + 1);
            lines.push(line);
        }
    }
    (lines, bytes)
}

fn prepare_rewrite_journal(inner: &mut Inner, for_purge: bool) -> Option<DiskOp> {
    let path = inner.path.clone()?;
    let target_bytes = MAX_JOURNAL_FILE_BYTES / 2;
    let (lines, mut total) = serialize_lines(inner.events.iter());
    let mut lines = lines.into_iter();
    while total > target_bytes && inner.events.len() > 1 {
        inner.events.pop_front();
        if let Some(removed) = lines.next() {
            total = total.saturating_sub(removed.len() as u64 + 1);
        }
    }
    inner.earliest_seq = inner.events.front().map_or(inner.next_seq, |e| e.seq);
    inner.disk_bytes = total;
    Some(DiskOp::Rewrite {
        path,
        lines,
        for_purge,
    })
}

fn prepare_persist_batch(
    inner: &mut Inner,
    batch: &[JournalEvent],
    force_rewrite: bool,
) -> Option<DiskOp> {
    let path = inner.path.clone()?;
    if force_rewrite {
        return prepare_rewrite_journal(inner, true);
    }
    let (lines, batch_bytes) = serialize_lines(batch.iter());
    if inner.disk_bytes.saturating_add(batch_bytes) > MAX_JOURNAL_FILE_BYTES {
        return prepare_rewrite_journal(inner, false);
    }
    inner.disk_bytes = inner.disk_bytes.saturating_add(batch_bytes);
    Some(DiskOp::Append { path, lines })
}

fn retry_pending_wipes(pending_wipes: &Mutex<Vec<(PathBuf, String)>>) {
    let queued = {
        let mut guard = pending_wipes.lock();
        if guard.is_empty() {
            return;
        }
        std::mem::take(&mut *guard)
    };
    let mut remaining = Vec::new();
    for (data_dir, profile) in queued {
        let (_, complete) = super::host::storage::wipe_profile_storage(&data_dir, &profile);
        if !complete {
            remaining.push((data_dir, profile));
        }
    }
    if !remaining.is_empty() {
        let mut guard = pending_wipes.lock();
        for item in remaining {
            if !guard.contains(&item) {
                guard.push(item);
            }
        }
    }
}

fn run_disk_op(
    op: DiskOp,
    rewrite_dirty: &AtomicBool,
    pending_wipes: &Mutex<Vec<(PathBuf, String)>>,
    writer: &mut DiskWriter,
) {
    retry_pending_wipes(pending_wipes);
    match op {
        DiskOp::Append { path, lines } => {
            writer.append(&path, &lines);
        }
        DiskOp::Rewrite {
            path,
            lines,
            for_purge,
        } => {
            writer.reset();
            let mut succeeded = false;
            if let Some(parent) = path.parent()
                && std::fs::create_dir_all(parent).is_ok()
            {
                set_private_dir(parent);
                let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
                let pid = std::process::id();
                let staged = parent.join(format!(".event-journal.tmp-{pid}-{seq}"));
                if let Ok(mut file) = std::fs::File::create(&staged) {
                    set_private_file(&staged);
                    let mut ok = true;
                    for line in lines {
                        if writeln!(file, "{line}").is_err() {
                            ok = false;
                            break;
                        }
                    }
                    if ok && std::fs::rename(&staged, &path).is_ok() {
                        succeeded = true;
                    } else {
                        let _ = std::fs::remove_file(&staged);
                    }
                }
            }
            if succeeded {
                rewrite_dirty.store(false, Ordering::Release);
            } else {
                rewrite_dirty.store(true, Ordering::Release);
                if for_purge {
                    let _ = std::fs::remove_file(&path);
                }
            }
        }
        DiskOp::WipeProfile { data_dir, profile } => {
            let (_, complete) = super::host::storage::wipe_profile_storage(&data_dir, &profile);
            if !complete {
                let item = (data_dir, profile);
                let mut guard = pending_wipes.lock();
                if !guard.contains(&item) {
                    guard.push(item);
                }
            }
        }
        DiskOp::Flush(done) => {
            let _ = done.send(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::v3::test_support::{open_tab, open_window, profile_store};

    #[test]
    fn durable_journal_persists_across_reopen_and_serves_cursor_catchup() {
        let dir = tempfile::tempdir().unwrap();
        let journal = EventJournal::open(dir.path(), true);
        let first = journal.record("navigation", json!({ "url": "https://a.example" }));
        let second = journal.record("changed", json!({ "topics": ["tabs"] }));
        let third = journal.record(
            "historyDeleted",
            json!({ "profile": "p1", "cleared": true }),
        );
        assert_eq!((first, second, third), (1, 2, 3));
        journal.flush();

        let reopened = EventJournal::open(dir.path(), true);
        assert_eq!(reopened.latest_cursor(), 3);
        let caught_up = reopened.since(1, 10, None);
        assert_eq!(caught_up["nextCursor"], json!(3));
        assert_eq!(caught_up["truncated"], json!(false));
        let events = caught_up["events"].as_array().unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0]["type"], json!("changed"));
        assert_eq!(events[1]["type"], json!("historyDeleted"));

        let fourth = reopened.record("navigation", json!({ "url": "https://b.example" }));
        assert_eq!(fourth, 4);
        let mut only_nav = BTreeSet::new();
        only_nav.insert("navigation".to_owned());
        let filtered = reopened.since(0, 10, Some(&only_nav));
        assert_eq!(filtered["events"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn clearing_history_purges_prior_navigations_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let journal = EventJournal::open(dir.path(), true);
        let profile = ardia_state::ProfileId::new("p1");
        let store = profile_store("journal", &profile);
        let window = open_window(&store, WindowKind::Main, Some(profile.clone()));
        let tab = open_tab(&store, window, "https://keep.example");
        store
            .dispatch(ardia_state::Action::RecordVisit {
                profile: profile.clone(),
                url: "https://secret.example".into(),
                title: "Secret".into(),
                favicon: None,
            })
            .unwrap();
        journal.prime(&store.snapshot());
        store
            .dispatch(ardia_state::Action::UpdatePage {
                tab,
                update: ardia_state::actions::PageUpdate {
                    url: Some("https://secret.example".into()),
                    ..Default::default()
                },
            })
            .unwrap();
        journal.observe(&store.snapshot());
        assert!(
            journal.since(0, 50, None)["events"]
                .as_array()
                .unwrap()
                .iter()
                .any(|event| event["type"] == json!("navigation")
                    && event["payload"]["url"] == json!("https://secret.example")
                    && event["payload"]["profileId"] == json!("p1"))
        );
        let cleared = store
            .dispatch(ardia_state::Action::ClearHistory {
                profile,
                since: None,
                until: i64::MAX,
            })
            .unwrap();
        journal.observe_update(&store.snapshot(), &cleared.changes.history_deleted_profiles);
        journal.flush();

        let reopened = EventJournal::open(dir.path(), true);
        let all = reopened.since(0, 50, None);
        let events = all["events"].as_array().unwrap();
        assert!(
            events
                .iter()
                .all(|event| event["type"] != json!("navigation")),
            "navigations for cleared profile must be purged: {events:?}"
        );
        assert!(
            events
                .iter()
                .any(|event| event["type"] == json!("historyDeleted")),
            "deletion event stays recorded: {events:?}"
        );
    }

    #[test]
    fn removing_a_single_history_entry_purges_prior_navigations_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let journal = EventJournal::open(dir.path(), true);
        let profile = ardia_state::ProfileId::new("p1");
        let store = profile_store("journal-single", &profile);
        let window = open_window(&store, WindowKind::Main, Some(profile.clone()));
        let tab = open_tab(&store, window, "https://keep.example");
        store
            .dispatch(ardia_state::Action::RecordVisit {
                profile: profile.clone(),
                url: "https://keep.example".into(),
                title: "Keep".into(),
                favicon: None,
            })
            .unwrap();
        store
            .dispatch(ardia_state::Action::RecordVisit {
                profile: profile.clone(),
                url: "https://secret.example".into(),
                title: "Secret".into(),
                favicon: None,
            })
            .unwrap();
        journal.prime(&store.snapshot());
        store
            .dispatch(ardia_state::Action::UpdatePage {
                tab,
                update: ardia_state::actions::PageUpdate {
                    url: Some("https://secret.example".into()),
                    ..Default::default()
                },
            })
            .unwrap();
        journal.observe(&store.snapshot());
        assert!(
            journal.since(0, 50, None)["events"]
                .as_array()
                .unwrap()
                .iter()
                .any(|event| event["type"] == json!("navigation")
                    && event["payload"]["url"] == json!("https://secret.example")
                    && event["payload"]["profileId"] == json!("p1"))
        );
        let removed = store
            .dispatch(ardia_state::Action::RemoveHistory {
                profile,
                url: "https://secret.example".into(),
            })
            .unwrap();
        journal.observe_update(&store.snapshot(), &removed.changes.history_deleted_profiles);
        journal.flush();

        let reopened = EventJournal::open(dir.path(), true);
        let all = reopened.since(0, 50, None);
        let events = all["events"].as_array().unwrap();
        assert!(
            events
                .iter()
                .all(|event| event["type"] != json!("navigation")),
            "navigations must be purged even on partial history deletion: {events:?}"
        );
        assert!(
            events.iter().any(|event| {
                event["type"] == json!("historyDeleted")
                    && event["payload"]["cleared"] == json!(false)
            }),
            "partial historyDeleted event should stay recorded: {events:?}"
        );
    }

    #[test]
    fn clearing_default_profile_history_purges_navigations_keyed_by_default_id() {
        let dir = tempfile::tempdir().unwrap();
        let journal = EventJournal::open(dir.path(), true);
        let profile = ProfileId::default_profile();
        let store = profile_store("journal-default", &profile);
        let window = open_window(&store, WindowKind::Main, Some(profile.clone()));
        let tab = open_tab(&store, window, "https://start.example");
        store
            .dispatch(ardia_state::Action::RecordVisit {
                profile: profile.clone(),
                url: "https://default-secret.example".into(),
                title: "Secret".into(),
                favicon: None,
            })
            .unwrap();
        journal.prime(&store.snapshot());
        store
            .dispatch(ardia_state::Action::UpdatePage {
                tab,
                update: ardia_state::actions::PageUpdate {
                    url: Some("https://default-secret.example".into()),
                    ..Default::default()
                },
            })
            .unwrap();
        journal.observe(&store.snapshot());
        assert!(
            journal.since(0, 50, None)["events"]
                .as_array()
                .unwrap()
                .iter()
                .any(|event| event["type"] == json!("navigation")
                    && event["payload"]["url"] == json!("https://default-secret.example")
                    && event["payload"]["profileId"] == json!("default"))
        );
        let cleared = store
            .dispatch(ardia_state::Action::ClearHistory {
                profile,
                since: None,
                until: i64::MAX,
            })
            .unwrap();
        journal.observe_update(&store.snapshot(), &cleared.changes.history_deleted_profiles);
        journal.flush();

        let reopened = EventJournal::open(dir.path(), true);
        let all = reopened.since(0, 50, None);
        let events = all["events"].as_array().unwrap();
        assert!(
            events
                .iter()
                .all(|event| event["type"] != json!("navigation")),
            "default profile navigations must be purged when history key is empty string: {events:?}"
        );
    }

    #[test]
    fn opening_an_oversized_journal_preserves_cursor_and_recent_events() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir
            .path()
            .join(super::super::grants::GRANTS_FOLDER)
            .join(JOURNAL_FILE);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let pad = "x".repeat(4096);
        let mut file = std::fs::File::create(&path).unwrap();
        for seq in 1..=2200u64 {
            let line = serde_json::to_string(&JournalEvent {
                seq,
                at_ms: seq,
                kind: "changed".into(),
                payload: json!({ "pad": pad }),
            })
            .unwrap();
            writeln!(file, "{line}").unwrap();
        }
        assert!(std::fs::metadata(&path).unwrap().len() > MAX_JOURNAL_FILE_BYTES);

        let reopened = EventJournal::open(dir.path(), true);
        assert_eq!(reopened.latest_cursor(), 2200);
        let next = reopened.record("changed", json!({ "topics": ["tabs"] }));
        assert_eq!(next, 2201);
        reopened.flush();
        assert!(std::fs::metadata(&path).unwrap().len() <= MAX_JOURNAL_FILE_BYTES);
    }

    #[test]
    fn clearing_empty_history_still_purges_journaled_file_navigation_and_evicted_disk_entries() {
        let dir = tempfile::tempdir().unwrap();
        let journal = EventJournal::open(dir.path(), true);
        let profile = ProfileId::default_profile();
        let store = profile_store("journal-empty-clear", &profile);
        let window = open_window(&store, WindowKind::Main, Some(profile.clone()));
        let tab = open_tab(&store, window, "https://start.example");
        journal.prime(&store.snapshot());
        store
            .dispatch(ardia_state::Action::UpdatePage {
                tab,
                update: ardia_state::actions::PageUpdate {
                    url: Some("file:///tmp/private-note.html".into()),
                    ..Default::default()
                },
            })
            .unwrap();
        journal.observe(&store.snapshot());
        assert!(
            journal.since(0, 50, None)["events"]
                .as_array()
                .unwrap()
                .iter()
                .any(|event| event["payload"]["url"] == json!("file:///tmp/private-note.html"))
        );
        journal.flush();
        let cleared = store
            .dispatch(ardia_state::Action::ClearHistory {
                profile,
                since: None,
                until: i64::MAX,
            })
            .unwrap();
        journal.observe_update(&store.snapshot(), &cleared.changes.history_deleted_profiles);
        journal.flush();

        let disk = std::fs::read_to_string(
            dir.path()
                .join(super::super::grants::GRANTS_FOLDER)
                .join(JOURNAL_FILE),
        )
        .unwrap();
        assert!(
            !disk.contains("private-note.html"),
            "cleared profile navigation must be rewritten off disk even with 0 HTTP history rows: {disk}"
        );
    }

    #[test]
    fn incognito_only_focus_changes_do_not_persist_windows_events() {
        let journal = EventJournal::in_memory();
        let profile = ProfileId::default_profile();
        let store = profile_store("journal-incog-focus", &profile);
        let _public = open_window(&store, WindowKind::Main, Some(profile));
        let incog_a = open_window(&store, WindowKind::Incognito, None);
        let incog_b = open_window(&store, WindowKind::Incognito, None);
        journal.prime(&store.snapshot());
        let cursor_before = journal.latest_cursor();
        store
            .dispatch(ardia_state::Action::FocusWindow { window: incog_a })
            .unwrap();
        journal.observe(&store.snapshot());
        store
            .dispatch(ardia_state::Action::FocusWindow { window: incog_b })
            .unwrap();
        journal.observe(&store.snapshot());
        assert_eq!(
            journal.latest_cursor(),
            cursor_before,
            "incognito-only focus switches must not emit durable windows events"
        );
    }

    #[test]
    fn huge_tab_title_is_bounded_and_survives_journal_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let journal = EventJournal::open(dir.path(), true);
        let profile = ProfileId::default_profile();
        let store = profile_store("journal-huge-title", &profile);
        let window = open_window(&store, WindowKind::Main, Some(profile));
        let tab = open_tab(&store, window, "https://start.example");
        journal.prime(&store.snapshot());
        let huge_title = "é".repeat(200_000);
        store
            .dispatch(ardia_state::Action::UpdatePage {
                tab,
                update: ardia_state::actions::PageUpdate {
                    url: Some("https://big-title.example".into()),
                    title: Some(huge_title),
                    ..Default::default()
                },
            })
            .unwrap();
        journal.observe(&store.snapshot());
        journal.flush();

        let reopened = EventJournal::open(dir.path(), true);
        let events = reopened.since(0, 50, None)["events"]
            .as_array()
            .unwrap()
            .clone();
        let nav = events
            .iter()
            .find(|e| e["type"] == json!("navigation"))
            .expect("navigation with oversized title must survive reopen");
        assert_eq!(nav["payload"]["url"], json!("https://big-title.example"));
        assert!(nav["payload"]["title"].as_str().unwrap().len() <= MAX_NAV_TITLE_BYTES);
    }

    #[test]
    fn bounded_line_reader_skips_oversized_corrupt_line_and_keeps_valid_records() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir
            .path()
            .join(super::super::grants::GRANTS_FOLDER)
            .join(JOURNAL_FILE);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let valid_before = serde_json::to_string(&JournalEvent {
            seq: 1,
            at_ms: 1,
            kind: "changed".into(),
            payload: json!({ "ok": 1 }),
        })
        .unwrap();
        let huge_corrupt = "x".repeat(MAX_JOURNAL_LINE_BYTES + 4096);
        let valid_after = serde_json::to_string(&JournalEvent {
            seq: 2,
            at_ms: 2,
            kind: "changed".into(),
            payload: json!({ "ok": 2 }),
        })
        .unwrap();
        std::fs::write(
            &path,
            format!("{valid_before}\n{huge_corrupt}\n{valid_after}\n"),
        )
        .unwrap();

        let reopened = EventJournal::open(dir.path(), true);
        assert_eq!(reopened.latest_cursor(), 2);
        let events = reopened.since(0, 10, None)["events"]
            .as_array()
            .unwrap()
            .clone();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0]["seq"], json!(1));
        assert_eq!(events[1]["seq"], json!(2));
    }

    #[test]
    fn failed_profile_storage_wipe_stays_pending_and_retries_on_flush() {
        let dir = tempfile::tempdir().unwrap();
        let storage_root = dir.path().join(super::super::host::storage::STORAGE_FOLDER);
        std::fs::write(&storage_root, b"blocking-file").unwrap();

        let journal = EventJournal::open(dir.path(), true);
        journal.enqueue_wipe_profile(dir.path().to_path_buf(), "work".into());
        assert_eq!(
            journal.pending_wipes.lock().as_slice(),
            &[(dir.path().to_path_buf(), "work".to_owned())]
        );

        std::fs::remove_file(&storage_root).unwrap();
        let profile_dir = storage_root
            .join("alpha")
            .join(super::super::host::storage::PROFILES_FOLDER)
            .join("work");
        std::fs::create_dir_all(&profile_dir).unwrap();
        std::fs::write(profile_dir.join("kv.json"), "{}").unwrap();

        journal.flush();
        assert!(!profile_dir.exists());
        assert!(journal.pending_wipes.lock().is_empty());
    }

    #[test]
    fn in_place_tab_url_diff_tracks_navigations_and_reuses_append_writer() {
        let dir = tempfile::tempdir().unwrap();
        let journal = EventJournal::open(dir.path(), true);
        let profile = ardia_state::ProfileId::new("p1");
        let store = profile_store("journal-inplace", &profile);
        let window = open_window(&store, WindowKind::Main, Some(profile));
        journal.prime(&store.snapshot());

        let tab = open_tab(&store, window, "https://one.example/");
        journal.observe(&store.snapshot());

        store
            .dispatch(ardia_state::Action::UpdatePage {
                tab: tab.clone(),
                update: ardia_state::actions::PageUpdate {
                    title: Some("Title One".into()),
                    ..Default::default()
                },
            })
            .unwrap();
        journal.observe(&store.snapshot());

        store
            .dispatch(ardia_state::Action::UpdatePage {
                tab: tab.clone(),
                update: ardia_state::actions::PageUpdate {
                    url: Some("https://two.example/".into()),
                    title: Some("Title Two".into()),
                    ..Default::default()
                },
            })
            .unwrap();
        journal.observe(&store.snapshot());

        store
            .dispatch(ardia_state::Action::CloseTabs {
                tabs: vec![tab.clone()],
                last_closes_window: false,
            })
            .unwrap();
        journal.observe(&store.snapshot());
        journal.flush();

        let reopened = EventJournal::open(dir.path(), true);
        let mut only_nav = BTreeSet::new();
        only_nav.insert("navigation".to_owned());
        let navs = reopened.since(0, 10, Some(&only_nav))["events"]
            .as_array()
            .unwrap()
            .clone();
        let urls: Vec<&str> = navs
            .iter()
            .filter_map(|e| e["payload"]["url"].as_str())
            .collect();
        assert_eq!(urls, vec!["https://one.example/", "https://two.example/"]);
        assert!(
            !journal
                .inner
                .lock()
                .diff
                .tab_urls
                .contains_key(tab.as_str())
        );
    }
}
