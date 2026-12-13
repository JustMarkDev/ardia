use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ardia_state::sync::{DOCUMENT_VERSION, SyncDoc};
use ardia_state::sync_engine::scope::{LogFile, ScopeState, start_rebase};
use ardia_state::sync_engine::sync_core::SyncKeys;
use ardia_state::sync_engine::{Clock, IndexMap, apply_batches, restore_journal};
use ardia_telemetry::{Consent, counts};
use base64::Engine;
use serde_json::{Map, Value, json};

use super::super::{APP_SCOPE, history_scope, profile_scope};
use super::durable::{Barrier, Durable, MAX_READ, flush_dir_barrier, write_atomic};
use super::model::{
    CommitError, Effect, Generation, HeadId, OpenError, Scopes, Txn, new_setup, new_sgen,
};
use super::writer::store_root;
use super::{StoreHandle, SyncStore, shared};

pub const LEGACY_DOC: &str = "sync.json";
pub const LEGACY_STATE: &str = "sync-state.nns";
pub const LEGACY_JOURNAL: &str = "sync-journal.nns";
pub const MOVED_TO: &str = "movedTo";
pub const MIGRATIONS: &str = "sync_store_migrations";
pub const MIGRATION_FAILURES: &str = "sync_store_migration_failures";
pub const MIGRATION_OVERSIZED: &str = "sync_store_migration_oversized";
pub const MAX_LEGACY_JOURNAL: u64 = 1_000_000_000;
const LOCAL_FILE_ID: &str = "state";
const CHECKPOINT_VERSION: u64 = 1;
const PART_VERSION: u64 = 1;
const SCOPE_GEN: &str = "scopeGen";
const REBASE_SCOPES: &str = "rebaseScopes";
const SEQS: &str = "seqs";
pub const LEGACY_INPUT: &str = "legacyInput";
pub const LEGACY_STOPPED: &str = "legacyStopped";
pub const KEYS_HELD: &str = "KEYS-HELD";
pub const FOLDED: &str = "FOLDED";
const MAX_FOLDED: u64 = 1024 * 1024;
pub const LEGACY_KEYS_HELD: &str = "sync_store_legacy_keys_held";
pub const LEGACY_PARTS_LEFT: &str = "sync_store_legacy_parts_left";
pub const LEGACY_DISCARDS: &str = "sync_store_legacy_discards";
pub const STOPS_UNRECORDED_BESIDE_OLD_FILES: &str = "sync_store_stops_unrecorded_beside_old_files";
const KEPT_COPY: &str = "sync-legacy-";
pub const MARKER: &str = "LEGACY";

pub type InputSet = BTreeMap<String, String>;

pub type KeyFor<'a> = &'a dyn Fn(&str) -> Option<Arc<SyncKeys>>;

fn legacy_part(n: usize) -> String {
    format!("sync-journal-{n}.nns")
}

fn is_legacy_part(name: &str) -> bool {
    name.strip_prefix("sync-journal-")
        .and_then(|rest| rest.strip_suffix(".nns"))
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

pub fn stub_bytes() -> Vec<u8> {
    format!(
        "{{\"v\":{},\"{MOVED_TO}\":\"sync/\"}}",
        DOCUMENT_VERSION + 1
    )
    .into_bytes()
}

pub fn legacy_aside(data_dir: &Path, generation: u64) -> PathBuf {
    store_root(data_dir).join(format!("legacy-g{generation}"))
}

#[derive(Clone, Debug, PartialEq)]
pub enum LegacyDoc {
    Missing,
    Stub,
    Unreadable,
    Unsupported,
    Doc(Box<SyncDoc>),
}

fn parse_legacy_doc(bytes: &[u8]) -> LegacyDoc {
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return LegacyDoc::Missing;
    }
    let Ok(Value::Object(map)) = serde_json::from_slice::<Value>(bytes) else {
        return LegacyDoc::Unreadable;
    };
    let version = match map.get("v") {
        None => 0,
        Some(v) => match v.as_u64() {
            Some(v) => v,
            None => return LegacyDoc::Unreadable,
        },
    };
    if let Some(path) = map.get(MOVED_TO) {
        return if version == DOCUMENT_VERSION + 1
            && map.len() == 2
            && path.as_str() == Some("sync/")
        {
            LegacyDoc::Stub
        } else {
            LegacyDoc::Unreadable
        };
    }
    if version > DOCUMENT_VERSION {
        return LegacyDoc::Unsupported;
    }
    LegacyDoc::Doc(Box::new(SyncDoc::from_legacy_value(&Value::Object(map))))
}

pub fn read_legacy_doc(fs: &dyn Durable, data_dir: &Path) -> io::Result<LegacyDoc> {
    Ok(match fs.read(&data_dir.join(LEGACY_DOC))? {
        None => LegacyDoc::Missing,
        Some(bytes) => parse_legacy_doc(&bytes),
    })
}

pub fn legacy_doc(fs: &dyn Durable, data_dir: &Path) -> Option<SyncDoc> {
    match read_legacy_doc(fs, data_dir) {
        Ok(LegacyDoc::Doc(doc)) => Some(*doc),
        _ => None,
    }
}

pub fn deferred(fs: &dyn Durable, data_dir: &Path) -> bool {
    still_deferred(fs, data_dir).unwrap_or(false)
}

pub fn still_deferred(fs: &dyn Durable, data_dir: &Path) -> io::Result<bool> {
    let Some(bytes) = fs.read(&data_dir.join(LEGACY_DOC))? else {
        return Ok(false);
    };
    let legacy = parse_legacy_doc(&bytes);
    match &legacy {
        LegacyDoc::Doc(_) => {}
        LegacyDoc::Unsupported => {
            return Err(io::Error::other(
                "sync.json is from a newer version of Ardia",
            ));
        }
        LegacyDoc::Unreadable => {
            return Err(io::Error::other("sync.json is unreadable"));
        }
        LegacyDoc::Missing | LegacyDoc::Stub => return Ok(false),
    }
    let head = super::read_head_doc(fs, data_dir)
        .map_err(|problem| io::Error::other(problem.to_string()))?;
    Ok(!consumed(fs, data_dir, &legacy, &bytes, head.as_ref())?)
}

fn object_subset(raw: &Value, decoded: &Value) -> bool {
    match (raw, decoded) {
        (Value::Object(raw_map), Value::Object(dec_map)) => raw_map
            .iter()
            .all(|(k, v)| dec_map.get(k).is_some_and(|dv| object_subset(v, dv))),
        _ => raw == decoded,
    }
}

fn legacy_preserved(raw: &Value, decoded: &Value) -> bool {
    let (Some(raw_map), Some(dec_map)) = (raw.as_object(), decoded.as_object()) else {
        return false;
    };
    raw_map.iter().all(|(name, raw_val)| match name.as_str() {
        "v" => true,
        "lastSyncedAt" | "setupAt" => {
            if raw_val.is_null() {
                dec_map.get(name).is_none_or(Value::is_null)
            } else {
                ardia_state::json::as_millis(raw_val).is_some()
                    && ardia_state::json::as_millis(raw_val)
                        == dec_map.get(name).and_then(Value::as_i64)
            }
        }
        "types" => match (raw_val, dec_map.get(name)) {
            (Value::Null, _) => true,
            (Value::Object(rm), Some(Value::Object(dm))) => {
                rm.iter().all(|(k, v)| dm.get(k) == Some(v))
            }
            _ => false,
        },
        "profiles" => match (raw_val, dec_map.get(name)) {
            (Value::Object(rm), Some(Value::Object(dm))) => rm
                .iter()
                .all(|(k, rv)| dm.get(k).is_some_and(|dv| object_subset(rv, dv))),
            _ => false,
        },
        _ => dec_map.get(name) == Some(raw_val),
    })
}

fn patch_value(
    raw: &mut Map<String, Value>,
    before: &Map<String, Value>,
    after: &Map<String, Value>,
    path: &mut Vec<String>,
) -> Result<(), String> {
    for key in before
        .keys()
        .chain(after.keys().filter(|key| !before.contains_key(*key)))
    {
        let (was, next) = (before.get(key), after.get(key));
        if was == next {
            continue;
        }
        path.push(key.clone());
        let problem = |why| format!("sync.json {} {why}", path.join("."));
        let remove_queue = path.len() == 1 && key == "tabCloses" && next.is_none();
        let empty_queue = Map::new();
        let updated_object = next
            .and_then(Value::as_object)
            .or_else(|| remove_queue.then_some(&empty_queue));
        if path.len() == 2
            && path[0] == "tabCloses"
            && was.is_none_or(Value::is_array)
            && next.is_none_or(Value::is_array)
        {
            let previous = was.and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
            let updated = next
                .and_then(Value::as_array)
                .map_or(&[][..], Vec::as_slice);
            let saved = raw
                .entry(key.clone())
                .or_insert_with(|| Value::Array(Vec::new()));
            let list = saved
                .as_array_mut()
                .ok_or_else(|| problem("isn't an array"))?;
            list.retain(|value| !previous.contains(value) || updated.contains(value));
            for value in updated.iter().filter(|value| !previous.contains(value)) {
                if !list.contains(value) {
                    list.push(value.clone());
                }
            }
            if list.is_empty() && next.is_none() {
                raw.remove(key);
            }
        } else if let Some(updated) = updated_object
            && was.is_none_or(Value::is_object)
        {
            let previous = was.and_then(Value::as_object).cloned().unwrap_or_default();
            let saved = raw
                .entry(key.clone())
                .or_insert_with(|| Value::Object(Map::new()));
            if path.len() == 1 && key == "types" && saved.is_null() {
                *saved = Value::Object(Map::new());
            }
            let saved = saved
                .as_object_mut()
                .ok_or_else(|| problem("isn't an object"))?;
            if path.len() == 2
                && path[0] == "profiles"
                && saved.get("syncId") != previous.get("syncId")
            {
                return Err(problem("was linked again by another writer"));
            }
            patch_value(saved, &previous, updated, path)?;
            if remove_queue && saved.is_empty() {
                raw.remove(key);
            }
        } else {
            let saved = raw.get(key);
            let same = saved == was
                || (saved.is_none()
                    && was.is_some_and(|value| {
                        value.is_null()
                            || value == &Value::Bool(false)
                            || (path.len() == 2
                                && path[0] == "types"
                                && value == &Value::Bool(true))
                    }))
                || (path.len() == 2
                    && path[0] == "profiles"
                    && matches!((saved, was), (Some(saved), Some(was))
                        if saved.get("syncId").is_some() && saved.get("syncId") == was.get("syncId")
                        && legacy_preserved_profile(saved, was)));
            if !same && saved != next {
                return Err(problem("changed before this edit could be saved"));
            }
            if let Some(value) = next {
                raw.insert(key.clone(), value.clone());
            } else {
                raw.remove(key);
            }
        }
        path.pop();
    }
    Ok(())
}

fn legacy_preserved_profile(saved: &Value, was: &Value) -> bool {
    object_subset(saved, was) && object_subset(was, saved)
        || (saved.get("enabled").is_none()
            && was.get("enabled") == Some(&Value::Bool(false))
            && saved
                .as_object()
                .zip(was.as_object())
                .is_some_and(|(saved, was)| {
                    was.len() == saved.len() + 1
                        && saved.iter().all(|(key, val)| was.get(key) == Some(val))
                }))
}

pub fn replay_tab_closes(
    baseline: &SyncDoc,
    local: &SyncDoc,
    migrated: &SyncDoc,
) -> Result<Option<Value>, String> {
    let queue = |doc: &SyncDoc| {
        doc.extra.get("tabCloses").map_or_else(Map::new, |value| {
            Map::from_iter([("tabCloses".to_owned(), value.clone())])
        })
    };
    let mut result = queue(migrated);
    patch_value(
        &mut result,
        &queue(baseline),
        &queue(local),
        &mut Vec::new(),
    )?;
    Ok(result.shift_remove("tabCloses"))
}

pub fn waiting_legacy_doc(fs: &dyn Durable, data_dir: &Path) -> Result<SyncDoc, String> {
    match read_legacy_doc(fs, data_dir) {
        Ok(LegacyDoc::Doc(doc)) => Ok(*doc),
        Ok(_) => Err("sync.json isn't waiting to move anymore".into()),
        Err(problem) => Err(format!("sync.json couldn't be read: {problem}")),
    }
}

pub fn check_absent_legacy_profile(
    fs: &dyn Durable,
    data_dir: &Path,
    profile: &str,
) -> Result<(), String> {
    let bytes = fs
        .read(&data_dir.join(LEGACY_DOC))
        .map_err(|problem| format!("sync.json couldn't be read: {problem}"))?
        .ok_or_else(|| "sync.json is gone".to_owned())?;
    if !matches!(parse_legacy_doc(&bytes), LegacyDoc::Doc(_)) {
        return Err("sync.json isn't waiting to move anymore".into());
    }
    let raw: Value = serde_json::from_slice(&bytes)
        .map_err(|problem| format!("sync.json couldn't be read: {problem}"))?;
    if raw.get("profiles").is_some_and(|profiles| {
        profiles
            .as_object()
            .is_none_or(|profiles| profiles.contains_key(profile))
    }) {
        return Err("the profile link in sync.json couldn't be read".into());
    }
    Ok(())
}

pub fn patch_legacy_doc(
    fs: &dyn Durable,
    data_dir: &Path,
    before: &SyncDoc,
    after: &SyncDoc,
) -> Result<(), String> {
    let bytes = fs
        .read(&data_dir.join(LEGACY_DOC))
        .map_err(|problem| format!("sync.json couldn't be read: {problem}"))?
        .ok_or_else(|| "sync.json is gone".to_owned())?;
    if !matches!(parse_legacy_doc(&bytes), LegacyDoc::Doc(_)) {
        return Err("sync.json isn't waiting to move anymore".into());
    }
    let mut raw: Map<String, Value> = serde_json::from_slice(&bytes)
        .map_err(|problem| format!("sync.json couldn't be read: {problem}"))?;
    let before = before.to_value();
    let after = after.to_value();
    patch_value(
        &mut raw,
        before.as_object().expect("sync doc is an object"),
        after.as_object().expect("sync doc is an object"),
        &mut Vec::new(),
    )?;
    let next = serde_json::to_vec(&raw).map_err(|problem| problem.to_string())?;
    if next != bytes {
        write_atomic(fs, data_dir, LEGACY_DOC, &next).map_err(|problem| problem.to_string())?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Checkpoint {
    Absent,
    Accepted,
    Discarded,
}

pub struct Migration {
    pub generation: Generation,
    pub checkpoint: Checkpoint,
    pub folded: HashSet<String>,
}

pub enum Plan {
    Current,
    RepairStub,
    Locked,
    Migrate(Box<Migration>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Current,
    Deferred,
    Migrated(Checkpoint),
}

fn hlc_device(h: &str) -> &str {
    h.splitn(3, '.').nth(2).unwrap_or("")
}

fn names_device(scopes: &Scopes, device: &str) -> bool {
    scopes.values().any(|scope| {
        scope
            .journal
            .iter()
            .flatten()
            .any(|file| file.device == device)
            || scope.outbox.iter().any(|op| hlc_device(&op.h) == device)
    })
}

fn checkpoint_belongs(checkpoint: &Map<String, Value>, scopes: &Scopes, device: &str) -> bool {
    if let Some(owner) = checkpoint.get("device").and_then(Value::as_str) {
        return owner == device;
    }
    let suffix = checkpoint
        .get("clock")
        .and_then(Value::as_str)
        .map_or("", hlc_device);
    if !suffix.is_empty() {
        return suffix == device;
    }
    names_device(scopes, device)
}

fn upgraded(value: Value, field: &str, version: u64) -> Option<Map<String, Value>> {
    let Value::Object(map) = value else {
        return None;
    };
    let at = match map.get(field) {
        None => 0,
        Some(v) => v.as_u64()?,
    };
    (at <= version).then_some(map)
}

fn read_text(fs: &dyn Durable, dir: &Path, name: &str) -> Result<Option<String>, String> {
    match fs.read_regular(&dir.join(name)) {
        Ok(bytes) => Ok(bytes
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .filter(|t| !t.is_empty())),
        Err(problem) => Err(format!("{name} couldn't be read: {problem}")),
    }
}

fn open_sealed(keys: &SyncKeys, sealed: Option<&str>) -> Result<Option<String>, String> {
    let Some(sealed) = sealed else {
        return Ok(None);
    };
    let Ok(data) = base64::engine::general_purpose::STANDARD.decode(sealed.trim()) else {
        return Ok(None);
    };
    let Ok(plain) = keys.open_local(&data, LOCAL_FILE_ID) else {
        return Ok(None);
    };
    crate::vault::hide_legacy_passwords(&plain, keys)
        .map(Some)
        .ok_or_else(|| "a legacy sync file couldn't be read safely".to_owned())
}

fn over_journal(bytes: u64) -> String {
    format!("the old sync journal is {bytes} bytes, over the {MAX_LEGACY_JOURNAL} Ardia reads")
}

fn each_part(
    fs: &dyn Durable,
    dir: &Path,
    keys: &SyncKeys,
    mut fold: impl FnMut(&Map<String, Value>),
) -> Result<HashSet<String>, String> {
    let listed = journal_bytes(fs, dir);
    if listed > MAX_LEGACY_JOURNAL {
        return Err(over_journal(listed));
    }
    let mut read = 0u64;
    let mut decrypted = HashSet::new();
    let mut take = |name: &str, first: bool| -> Result<bool, String> {
        let ahead = read.saturating_add(size_on_disk(&dir.join(name)));
        if ahead > MAX_LEGACY_JOURNAL {
            return Err(over_journal(ahead));
        }
        let sealed = read_text(fs, dir, name)?;
        if sealed.is_none() && !first {
            return Ok(false);
        }
        read = read.saturating_add(sealed.as_ref().map_or(0, |sealed| sealed.len() as u64));
        if read > MAX_LEGACY_JOURNAL {
            return Err(over_journal(read));
        }
        let opened = open_sealed(keys, sealed.as_deref())?
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| upgraded(v, "version", PART_VERSION));
        if opened.is_some() {
            decrypted.insert(name.to_owned());
        }
        fold(&opened.unwrap_or_default());
        Ok(true)
    };
    take(LEGACY_JOURNAL, true)?;
    let mut n = 1;
    while take(&legacy_part(n), false)? {
        n += 1;
    }
    Ok(decrypted)
}

fn live_scopes(doc: &SyncDoc) -> HashSet<String> {
    std::iter::once(APP_SCOPE.to_owned())
        .chain(
            doc.profiles
                .values()
                .flat_map(|l| [profile_scope(&l.sync_id), history_scope(&l.sync_id)]),
        )
        .collect()
}

pub fn fold_legacy(
    fs: &dyn Durable,
    dir: &Path,
    doc: &mut SyncDoc,
    keys: &SyncKeys,
) -> Result<(Scopes, Checkpoint, HashSet<String>), String> {
    let device = doc.device_id.clone().unwrap_or_default();
    let sealed = read_text(fs, dir, LEGACY_STATE)?;
    let on_disk = sealed.is_some();
    let opened = open_sealed(keys, sealed.as_deref())?
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| upgraded(v, "version", CHECKPOINT_VERSION))
        .map(|mut map| {
            if !map.get("covers").is_some_and(Value::is_number) {
                let scopes = Value::Object(map.clone());
                map = Map::new();
                map.insert("covers".into(), json!(-1));
                map.insert("scopes".into(), scopes);
            }
            map
        });
    let read_scopes = |checkpoint: &Map<String, Value>| -> Scopes {
        checkpoint
            .get("scopes")
            .and_then(Value::as_object)
            .map(|all| {
                all.iter()
                    .filter_map(|(name, scope)| {
                        ScopeState::from_value(scope).map(|s| (name.clone(), s))
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let (checkpoint, mut scopes, verdict) = match opened {
        None if on_disk => (Map::new(), Scopes::new(), Checkpoint::Discarded),
        None => (Map::new(), Scopes::new(), Checkpoint::Absent),
        Some(map) => {
            let scopes = read_scopes(&map);
            if checkpoint_belongs(&map, &scopes, &device) {
                (map, scopes, Checkpoint::Accepted)
            } else {
                (Map::new(), Scopes::new(), Checkpoint::Discarded)
            }
        }
    };
    let covers = checkpoint
        .get("covers")
        .and_then(Value::as_i64)
        .unwrap_or(-1);
    let live = live_scopes(doc);
    let mut clock = Clock::new(&device, doc.clock.as_deref());
    if let Some(saved) = checkpoint.get("clock").and_then(Value::as_str) {
        clock.observe(saved);
    }
    let mut batches: BTreeMap<String, Vec<LogFile>> = BTreeMap::new();
    let mut added: HashMap<String, HashSet<String>> = HashMap::new();
    let mut assembly = apply_batches::Assembly::default();
    let mut folded = each_part(fs, dir, keys, |part| {
        let id = part.get("id").and_then(Value::as_i64).unwrap_or(0);
        if id <= covers {
            return;
        }
        if let Some(journal) = part.get("journal").and_then(Value::as_object) {
            for (scope, files) in journal {
                let list = batches.entry(scope.clone()).or_default();
                let ids = added.entry(scope.clone()).or_default();
                for file in files.as_array().into_iter().flatten() {
                    let Ok(file) = serde_json::from_value::<LogFile>(file.clone()) else {
                        continue;
                    };
                    if ids.insert(format!("{}:{}", file.device, file.seq)) {
                        list.push(file);
                    }
                }
            }
        }
        if (part.get("changes").is_none() && part.get("applying").is_none())
            || part.get("device").and_then(Value::as_str) != doc.device_id.as_deref()
        {
            return;
        }
        if let Some(c) = part.get("clock").and_then(Value::as_str) {
            clock.observe(c);
        }
        if let Some(changes) = part.get("changes").and_then(Value::as_object) {
            replay_changes(&mut scopes, changes, &live);
        }
        if let Some(applying) = part.get("applying") {
            apply_batches::replay_applying(&mut scopes, applying, &live, &mut assembly);
        }
    })?;
    let batches: BTreeMap<String, Vec<LogFile>> = batches
        .into_iter()
        .filter_map(|(scope, files)| {
            let mine: Vec<LogFile> = files
                .into_iter()
                .filter(|f| Some(&f.device) == doc.device_id.as_ref())
                .collect();
            (!mine.is_empty()).then_some((scope, mine))
        })
        .collect();
    let seqs: BTreeMap<String, u64> = doc
        .extra
        .get(SEQS)
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| v.as_u64().map(|n| (k.clone(), n)))
                .collect()
        })
        .unwrap_or_default();
    let names: std::collections::BTreeSet<String> =
        seqs.keys().chain(batches.keys()).cloned().collect();
    for scope in names {
        let state = scopes.entry(scope.clone()).or_default();
        let files = batches.get(&scope).cloned().unwrap_or_default();
        restore_journal(
            state,
            &files,
            &mut clock,
            seqs.get(&scope).copied().unwrap_or(0),
        );
    }
    for scoped in scopes.values() {
        for record in scoped.records.values() {
            clock.observe(&record.h);
        }
    }
    if doc.device_id.is_some() {
        doc.clock = Some(clock.last());
    }
    if verdict == Checkpoint::Accepted {
        folded.insert(LEGACY_STATE.to_owned());
    }
    Ok((scopes, verdict, folded))
}

fn replay_changes(scopes: &mut Scopes, changes: &Map<String, Value>, live: &HashSet<String>) {
    for (scope, change) in changes {
        if !live.contains(scope) {
            continue;
        }
        let replaced = change.get("replace") == Some(&Value::Bool(true));
        let before = scopes.shift_remove(scope).unwrap_or_default();
        let (mut records, mut base) = if replaced {
            (IndexMap::new(), IndexMap::new())
        } else {
            (before.records.clone(), before.base.clone())
        };
        for (key, record) in change
            .get("records")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            match serde_json::from_value(record.clone()) {
                Ok(parsed) if !record.is_null() => {
                    records.insert(key.clone(), parsed);
                }
                _ => {
                    records.shift_remove(key);
                }
            }
        }
        for (key, json) in change
            .get("base")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            match json.as_str() {
                Some(text) => {
                    base.insert(key.clone(), text.to_owned());
                }
                None => {
                    base.shift_remove(key);
                }
            }
        }
        let mut rest = change
            .get("rest")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let applying = apply_batches::batches_from_rest(&rest, before.applying.as_ref());
        rest.shift_remove("applying");
        rest.shift_remove("applyingIds");
        rest.shift_remove("applyingTrimmed");
        rest.insert("records".into(), json!({}));
        rest.insert("base".into(), json!({}));
        let mut scoped = ScopeState::from_value(&Value::Object(rest)).unwrap_or_default();
        scoped.records = records;
        scoped.base = base;
        scoped.applying = applying;
        scopes.insert(scope.clone(), scoped);
    }
}

fn disabled_generation(doc: SyncDoc, effects: Vec<Effect>, input: Option<&InputSet>) -> Generation {
    let mut doc = doc;
    doc.enabled = false;
    mark_input(&mut doc, input);
    doc.extra.shift_remove(SEQS);
    doc.extra.shift_remove(REBASE_SCOPES);
    Generation {
        setup: None,
        device: None,
        doc,
        scopes: Scopes::new(),
        sgens: BTreeMap::new(),
        clock: None,
        effects,
        carry_effects: false,
        keys: None,
    }
}

pub fn enabled_generation(
    mut doc: SyncDoc,
    mut scopes: Scopes,
    keys: Arc<SyncKeys>,
    input: Option<&InputSet>,
) -> Generation {
    let device = doc.device_id.clone().unwrap_or_default();
    doc.extra.shift_remove(SEQS);
    mark_input(&mut doc, input);
    let live = live_scopes(&doc);
    scopes.retain(|name, _| live.contains(name));
    if !scopes.contains_key(APP_SCOPE) {
        scopes.insert(APP_SCOPE.to_owned(), ScopeState::default());
    }
    for link in doc.profiles.values() {
        let name = profile_scope(&link.sync_id);
        if !scopes.contains_key(&name) {
            let fresh = crate::links::fresh_scope_after(None, &device);
            scopes.insert(name, fresh);
        }
    }
    let recovery = format!("rb-{}", uuid::Uuid::new_v4().simple());
    let mut sgens = BTreeMap::new();
    let names: Vec<String> = scopes.keys().cloned().collect();
    for name in &names {
        let link = doc.profiles.values_mut().find(|link| {
            profile_scope(&link.sync_id) == *name || history_scope(&link.sync_id) == *name
        });
        let sgen = match link {
            Some(link) => {
                let named = link
                    .extra
                    .get(SCOPE_GEN)
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let sgen = named.clone().unwrap_or_else(new_sgen);
                link.extra
                    .insert(SCOPE_GEN.to_owned(), Value::String(sgen.clone()));
                let scope = scopes.get_mut(name);
                let stale = scope.as_ref().is_some_and(|scope| {
                    named.is_some()
                        && scope.other.get(SCOPE_GEN).and_then(Value::as_str) != named.as_deref()
                });
                if stale {
                    let before = scopes.shift_remove(name);
                    let fresh = crate::links::fresh_scope_after(before, &device);
                    scopes.insert(name.clone(), fresh);
                }
                if let Some(scope) = scopes.get_mut(name) {
                    scope
                        .other
                        .insert(SCOPE_GEN.to_owned(), Value::String(sgen.clone()));
                }
                sgen
            }
            None => new_sgen(),
        };
        sgens.insert(name.clone(), sgen);
    }
    for scope in scopes.values_mut() {
        start_rebase(scope, Some(recovery.clone()));
    }
    if scopes.is_empty() {
        doc.extra.shift_remove(REBASE_SCOPES);
    } else {
        let owed: Map<String, Value> = scopes
            .keys()
            .map(|name| (name.clone(), Value::String(recovery.clone())))
            .collect();
        doc.extra
            .insert(REBASE_SCOPES.to_owned(), Value::Object(owed));
    }
    Generation {
        setup: Some(new_setup()),
        device: Some(device),
        clock: doc.clock.clone(),
        doc,
        scopes,
        sgens,
        effects: Vec::new(),
        carry_effects: false,
        keys: Some(keys),
    }
}

fn mark_input(doc: &mut SyncDoc, input: Option<&InputSet>) {
    match input {
        Some(set) => {
            doc.extra.insert(LEGACY_INPUT.to_owned(), input_value(set));
        }
        None => {
            doc.extra.shift_remove(LEGACY_INPUT);
        }
    }
}

fn is_kept_copy(name: &str) -> bool {
    name.starts_with(KEPT_COPY) && name.ends_with(".json")
}

fn unread_identity(path: &Path) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    let changed = meta
        .modified()
        .ok()
        .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_nanos());
    Some(format!("unread:{}:{changed}", meta.len()))
}

fn legacy_input(fs: &dyn Durable, data_dir: &Path, doc: &[u8]) -> io::Result<InputSet> {
    let mut set = InputSet::new();
    set.insert(LEGACY_DOC.to_owned(), super::codec::hash_hex(doc));
    let unread = oversized_legacy(fs, data_dir).is_some();
    for name in fs.list(data_dir)? {
        if name != LEGACY_STATE && name != LEGACY_JOURNAL && !is_legacy_part(&name) {
            continue;
        }
        let path = data_dir.join(&name);
        let identity = if unread {
            unread_identity(&path)
        } else {
            fs.read_regular(&path)?
                .map(|bytes| super::codec::hash_hex(&bytes))
        };
        if let Some(identity) = identity {
            set.insert(name, identity);
        }
    }
    Ok(set)
}

fn input_value(set: &InputSet) -> Value {
    Value::Object(
        set.iter()
            .map(|(name, hash)| (name.clone(), Value::String(hash.clone())))
            .collect(),
    )
}

fn input_of(value: Option<&Value>) -> Option<InputSet> {
    value?.as_object().map(|set| {
        set.iter()
            .filter_map(|(name, hash)| Some((name.clone(), hash.as_str()?.to_owned())))
            .collect()
    })
}

#[derive(Default)]
struct Marks {
    inputs: Vec<InputSet>,
    stopped: Vec<String>,
}

fn add_marks(found: &mut Marks, fields: &Map<String, Value>) {
    found.inputs.extend(input_of(fields.get(LEGACY_INPUT)));
    if let Some(device) = fields.get(LEGACY_STOPPED).and_then(Value::as_str) {
        found.stopped.push(device.to_owned());
    }
}

fn consumed(
    fs: &dyn Durable,
    data_dir: &Path,
    legacy: &LegacyDoc,
    bytes: &[u8],
    head: Option<&SyncDoc>,
) -> io::Result<bool> {
    let mut marks = Marks::default();
    if let Some(head) = head {
        add_marks(&mut marks, &head.extra);
    }
    if legacy_consumed(fs, data_dir, legacy, bytes, &marks)? {
        return Ok(true);
    }
    match committed_marker(fs, data_dir)? {
        Some(marks) => legacy_consumed(fs, data_dir, legacy, bytes, &marks),
        None => Ok(false),
    }
}

fn committed_marker(fs: &dyn Durable, data_dir: &Path) -> io::Result<Option<Marks>> {
    let root = store_root(data_dir);
    let Some(marker) = fs.read(&root.join(MARKER))? else {
        return Ok(None);
    };
    let marker: Map<String, Value> = serde_json::from_slice(&marker).map_err(io::Error::other)?;
    if marker.get("v").and_then(Value::as_u64) != Some(1) {
        return Err(io::Error::other("LEGACY marker has an unsupported version"));
    }
    let generation = marker
        .get("generation")
        .and_then(Value::as_u64)
        .ok_or_else(|| io::Error::other("LEGACY marker has no generation"))?;
    if marker
        .get(LEGACY_STOPPED)
        .is_some_and(|device| device.as_str().is_none_or(str::is_empty))
        || marker.get(LEGACY_INPUT).is_some_and(|input| {
            input.as_object().is_none_or(|input| {
                input
                    .values()
                    .any(|hash| hash.as_str().is_none_or(str::is_empty))
            })
        })
    {
        return Err(io::Error::other(
            "LEGACY marker has invalid input or device",
        ));
    }
    if current_generation(fs, data_dir)?.is_some_and(|current| current >= generation) {
        let mut marks = Marks::default();
        add_marks(&mut marks, &marker);
        Ok(Some(marks))
    } else {
        Ok(None)
    }
}

fn current_generation(fs: &dyn Durable, data_dir: &Path) -> io::Result<Option<u64>> {
    super::writer::current_bytes(fs, &store_root(data_dir))?
        .as_deref()
        .map(|bytes| {
            super::codec::decode_current(bytes)
                .ok_or_else(|| io::Error::other("CURRENT has an invalid generation"))
        })
        .transpose()
}

fn verified_torn_stub(
    fs: &dyn Durable,
    data_dir: &Path,
    bytes: &[u8],
    head: &SyncDoc,
) -> io::Result<bool> {
    let stub = stub_bytes();
    let prefix = format!("{{\"v\":{},\"move", DOCUMENT_VERSION + 1);
    if !bytes.starts_with(prefix.as_bytes()) || !stub.starts_with(bytes) {
        return Ok(false);
    }
    let Some(current) = current_generation(fs, data_dir)? else {
        return Ok(false);
    };
    let mut head_marks = Marks::default();
    add_marks(&mut head_marks, &head.extra);
    let head_proof = archived_input_matches(fs, data_dir, current, &head_marks.inputs);
    if matches!(head_proof, Ok(true)) {
        return Ok(true);
    }
    let marker_proof = committed_marker(fs, data_dir).and_then(|marks| match marks {
        Some(marks) => archived_input_matches(fs, data_dir, current, &marks.inputs),
        None => Ok(false),
    });
    match marker_proof {
        Ok(true) => Ok(true),
        result => head_proof.and(result),
    }
}

fn archived_input_matches(
    fs: &dyn Durable,
    data_dir: &Path,
    current: u64,
    inputs: &[InputSet],
) -> io::Result<bool> {
    if inputs.is_empty() {
        return Ok(false);
    }
    let root = store_root(data_dir);
    let (names, mut failure) = match fs.list(&root) {
        Ok(names) => (names, None),
        Err(problem) => (Vec::new(), Some(problem)),
    };
    let mut archives: Vec<PathBuf> = names
        .into_iter()
        .filter(|name| legacy_copy_generation(name).is_some_and(|generation| generation <= current))
        .map(|name| root.join(name))
        .collect();
    archives.sort();
    let mut copies = Vec::new();
    let mut archived_fallbacks = Vec::new();
    for input in inputs {
        let Some(hash) = input
            .get(LEGACY_DOC)
            .and_then(|hash| hash.get(..12))
            .filter(|hash| hash.bytes().all(|b| b.is_ascii_hexdigit()))
        else {
            continue;
        };
        let name = format!("{KEPT_COPY}{hash}.json");
        copies.push(data_dir.join(&name));
        let hash_named = format!("{LEGACY_DOC}.{hash}");
        for dir in &archives {
            archived_fallbacks.push(dir.join(&hash_named));
            archived_fallbacks.push(dir.join(&name));
        }
    }
    copies.extend(archives.iter().map(|dir| dir.join(LEGACY_DOC)));
    copies.extend(archived_fallbacks);
    for path in copies {
        let archived = match fs.read_regular(&path) {
            Ok(Some(archived)) => archived,
            Ok(None) => continue,
            Err(problem) => {
                failure.get_or_insert(problem);
                continue;
            }
        };
        if matches!(parse_legacy_doc(&archived), LegacyDoc::Doc(_))
            && matches_recorded_inputs(fs, data_dir, &archived, inputs)?
        {
            return Ok(true);
        }
    }
    failure.map_or(Ok(false), Err)
}

fn write_marker(
    fs: &dyn Durable,
    data_dir: &Path,
    generation: u64,
    input: Option<&InputSet>,
    stopped: Option<&str>,
) -> io::Result<()> {
    let mut marker = Map::new();
    marker.insert("v".into(), json!(1));
    marker.insert("generation".into(), json!(generation));
    if let Some(input) = input {
        marker.insert(LEGACY_INPUT.into(), input_value(input));
    }
    if let Some(device) = stopped {
        marker.insert(LEGACY_STOPPED.into(), json!(device));
    }
    let bytes = serde_json::to_vec(&Value::Object(marker)).map_err(io::Error::other)?;
    write_atomic(fs, &store_root(data_dir), MARKER, &bytes)
}

fn legacy_consumed(
    fs: &dyn Durable,
    data_dir: &Path,
    legacy: &LegacyDoc,
    doc: &[u8],
    marks: &Marks,
) -> io::Result<bool> {
    if let LegacyDoc::Doc(legacy) = legacy
        && let Some(device) = &legacy.device_id
        && marks.stopped.contains(device)
    {
        return Ok(true);
    }
    matches_recorded_inputs(fs, data_dir, doc, &marks.inputs)
}

fn matches_recorded_inputs(
    fs: &dyn Durable,
    data_dir: &Path,
    doc: &[u8],
    inputs: &[InputSet],
) -> io::Result<bool> {
    if inputs.is_empty() {
        return Ok(false);
    }
    let present = legacy_input(fs, data_dir, doc)?;
    Ok(inputs.iter().any(|recorded| {
        present
            .iter()
            .all(|(name, hash)| recorded.get(name) == Some(hash))
    }))
}

pub fn plan(
    fs: &dyn Durable,
    data_dir: &Path,
    head: Option<&SyncDoc>,
    key_for: KeyFor<'_>,
) -> Result<Plan, String> {
    let bytes = fs
        .read(&data_dir.join(LEGACY_DOC))
        .map_err(|e| format!("sync.json couldn't be read: {e}"))?;
    let initialized = head.is_some();
    let legacy = bytes
        .as_deref()
        .map_or(LegacyDoc::Missing, parse_legacy_doc);
    if let Some(raw) = bytes.as_deref()
        && matches!(legacy, LegacyDoc::Doc(_))
        && consumed(fs, data_dir, &legacy, raw, head)
            .map_err(|e| format!("the legacy sync files couldn't be checked: {e}"))?
    {
        return Ok(Plan::Current);
    }
    let input = match bytes.as_deref() {
        Some(doc) => Some(
            legacy_input(fs, data_dir, doc)
                .map_err(|e| format!("the legacy sync files couldn't be read: {e}"))?,
        ),
        None => None,
    };
    let doc = match legacy {
        LegacyDoc::Unsupported => {
            return Err("sync.json is from a newer version of Ardia".into());
        }
        LegacyDoc::Unreadable => {
            if let (Some(head), Some(bytes)) = (head, bytes.as_deref())
                && verified_torn_stub(fs, data_dir, bytes, head)
                    .map_err(|e| format!("the migration stub couldn't be checked: {e}"))?
            {
                return Ok(Plan::RepairStub);
            }
            return Err("sync.json couldn't be decoded".into());
        }
        LegacyDoc::Stub | LegacyDoc::Missing if initialized => {
            return Ok(Plan::Current);
        }
        LegacyDoc::Stub | LegacyDoc::Missing => SyncDoc::default(),
        LegacyDoc::Doc(doc) => *doc,
    };
    if let Some(raw) = bytes
        .as_deref()
        .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok())
        && matches!(
            parse_legacy_doc(bytes.as_deref().unwrap_or_default()),
            LegacyDoc::Doc(_)
        )
        && !legacy_preserved(&raw, &doc.to_value())
    {
        return Ok(Plan::Locked);
    }
    let device = doc.device_id.clone().filter(|_| doc.enabled);
    let Some(device) = device else {
        return Ok(Plan::Migrate(Box::new(Migration {
            generation: disabled_generation(doc, Vec::new(), input.as_ref()),
            checkpoint: Checkpoint::Absent,
            folded: HashSet::new(),
        })));
    };
    let Some(keys) = key_for(&device) else {
        return Ok(Plan::Locked);
    };
    let mut doc = doc;
    let (scopes, checkpoint, folded) = fold_legacy(fs, data_dir, &mut doc, &keys)?;
    Ok(Plan::Migrate(Box::new(Migration {
        generation: enabled_generation(doc, scopes, keys, input.as_ref()),
        checkpoint,
        folded,
    })))
}

fn is_stub(bytes: &[u8]) -> bool {
    parse_legacy_doc(bytes) == LegacyDoc::Stub
}

fn keep_aside(fs: &dyn Durable, aside: &Path, name: &str, bytes: &[u8]) -> io::Result<String> {
    let name = match fs.read(&aside.join(name))? {
        None => name.to_owned(),
        Some(earlier) if earlier == bytes => return Ok(name.to_owned()),
        Some(_) => format!("{name}.{}", &super::codec::hash_hex(bytes)[..12]),
    };
    if fs.read(&aside.join(&name))?.as_deref() == Some(bytes) {
        return Ok(name);
    }
    let temp = aside.join(super::durable::tmp_name(&name));
    fs.write_tmp(&temp, bytes)?;
    fs.fsync(&temp)?;
    fs.rename(&temp, &aside.join(&name))?;
    Ok(name)
}

fn parse_folded(bytes: &[u8]) -> Option<HashSet<String>> {
    serde_json::from_slice::<Vec<String>>(bytes)
        .ok()
        .map(|names| names.into_iter().collect())
}

fn folded_in(fs: &dyn Durable, copy: &Path) -> Option<HashSet<String>> {
    fs.read_regular(&copy.join(FOLDED))
        .ok()
        .flatten()
        .filter(|bytes| bytes.len() as u64 <= MAX_FOLDED)
        .and_then(|bytes| parse_folded(&bytes))
}

fn unread_in_copy(
    names: &[String],
    folded: Option<&HashSet<String>>,
    holds_data: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    let mut unread: Vec<String> = names
        .iter()
        .filter(|name| {
            sealed_name(name)
                && !folded.is_some_and(|folded| folded.contains(name.as_str()))
                && holds_data(name)
        })
        .cloned()
        .collect();
    unread.sort();
    unread
}

fn unread_copy(fs: &dyn Durable, copy: &Path) -> io::Result<Vec<String>> {
    let names = fs.list(copy)?;
    Ok(unread_in_copy(
        &names,
        folded_in(fs, copy).as_ref(),
        &|name| may_hold_data(fs, &copy.join(name)),
    ))
}

fn stub_in_place(fs: &dyn Durable, data_dir: &Path, doc: &[u8]) -> io::Result<()> {
    if fs
        .read(&data_dir.join(LEGACY_DOC))?
        .as_deref()
        .is_some_and(is_stub)
    {
        return Ok(());
    }
    let copy = format!("{KEPT_COPY}{}.json", &super::codec::hash_hex(doc)[..12]);
    write_atomic(fs, data_dir, &copy, doc)?;
    write_atomic(fs, data_dir, LEGACY_DOC, &stub_bytes())
}

#[derive(Debug, PartialEq, Eq)]
enum Retired {
    Done,
    OverBudget(String),
}

fn part_number(name: &str) -> Option<usize> {
    let n = name
        .strip_prefix("sync-journal-")?
        .strip_suffix(".nns")?
        .parse()
        .ok()?;
    (legacy_part(n) == name).then_some(n)
}

fn sealed_name(name: &str) -> bool {
    let base = name
        .rsplit_once('.')
        .filter(|(_, tail)| tail.len() == 12 && tail.bytes().all(|b| b.is_ascii_hexdigit()))
        .map_or(name, |(base, _)| base);
    base == LEGACY_STATE || base == LEGACY_JOURNAL || is_legacy_part(base)
}

fn read_as_a_part(fs: &dyn Durable, path: &Path) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => meta.is_file() && meta.len() > 0,
        Err(_) => fs
            .read_regular(path)
            .ok()
            .flatten()
            .is_some_and(|bytes| !bytes.is_empty()),
    }
}

fn may_hold_data(fs: &dyn Durable, path: &Path) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => !meta.is_file() || meta.len() > 0,
        Err(_) => fs
            .read(path)
            .map_or(true, |bytes| bytes.is_some_and(|bytes| !bytes.is_empty())),
    }
}

fn unread_among(
    names: &[String],
    read_as_part: &dyn Fn(&str) -> bool,
    holds_data: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    let present: HashSet<&str> = names.iter().map(String::as_str).collect();
    let mut run = 0;
    while present.contains(legacy_part(run + 1).as_str()) && read_as_part(&legacy_part(run + 1)) {
        run += 1;
    }
    let mut unread: Vec<String> = names
        .iter()
        .filter(|name| {
            let read = *name == LEGACY_STATE
                || *name == LEGACY_JOURNAL
                || part_number(name).is_some_and(|n| (1..=run).contains(&n));
            sealed_name(name) && !read && holds_data(name)
        })
        .cloned()
        .collect();
    unread.sort();
    unread
}

fn unread_parts(fs: &dyn Durable, dir: &Path) -> io::Result<Vec<String>> {
    let names = fs.list(dir)?;
    Ok(unread_among(
        &names,
        &|name| read_as_a_part(fs, &dir.join(name)),
        &|name| may_hold_data(fs, &dir.join(name)),
    ))
}

#[cfg(unix)]
mod kept_at {
    use std::ffi::CString;
    use std::io;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
    use std::path::Path;

    fn c_name(name: &str) -> io::Result<CString> {
        CString::new(name)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "a name holds a NUL byte"))
    }

    fn adopt(fd: libc::c_int) -> io::Result<OwnedFd> {
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }

    const DIR_FLAGS: libc::c_int =
        libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;

    pub fn open_dir(path: &Path) -> io::Result<OwnedFd> {
        let path = c_name(&path.to_string_lossy())?;
        adopt(unsafe { libc::open(path.as_ptr(), DIR_FLAGS) })
    }

    pub fn open_child(dir: RawFd, name: &str) -> io::Result<OwnedFd> {
        let name = c_name(name)?;
        adopt(unsafe { libc::openat(dir, name.as_ptr(), DIR_FLAGS) })
    }

    pub fn names(dir: RawFd) -> io::Result<Vec<String>> {
        let copy = ardia_fs::posix::listing_copy(dir);
        if copy < 0 {
            return Err(io::Error::last_os_error());
        }
        let listing = unsafe { libc::fdopendir(copy) };
        if listing.is_null() {
            unsafe { libc::close(copy) };
            return Err(io::Error::last_os_error());
        }
        let mut names = Vec::new();
        loop {
            let entry = unsafe { libc::readdir(listing) };
            if entry.is_null() {
                break;
            }
            let name = unsafe { std::ffi::CStr::from_ptr((*entry).d_name.as_ptr()) };
            if let Ok(name) = name.to_str()
                && name != "."
                && name != ".."
            {
                names.push(name.to_owned());
            }
        }
        unsafe { libc::closedir(listing) };
        Ok(names)
    }

    pub fn stat(dir: RawFd, name: &str) -> Option<libc::stat> {
        let name = c_name(name).ok()?;
        let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
        let found = unsafe {
            libc::fstatat(
                dir,
                name.as_ptr(),
                stat.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        (found == 0).then(|| unsafe { stat.assume_init() })
    }

    pub fn is_file(stat: &libc::stat) -> bool {
        stat.st_mode & libc::S_IFMT == libc::S_IFREG
    }

    pub fn unlink(dir: RawFd, name: &str) -> io::Result<()> {
        let name = c_name(name)?;
        if unsafe { libc::unlinkat(dir, name.as_ptr(), 0) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn read_small(dir: RawFd, name: &str, cap: u64) -> Option<Vec<u8>> {
        use std::io::Read;
        let name = c_name(name).ok()?;
        let fd = unsafe {
            libc::openat(
                dir,
                name.as_ptr(),
                libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
            )
        };
        let file = std::fs::File::from(adopt(fd).ok()?);
        let meta = file.metadata().ok()?;
        if !meta.is_file() || meta.len() > cap {
            return None;
        }
        let mut bytes = Vec::new();
        (&file).take(cap + 1).read_to_end(&mut bytes).ok()?;
        (bytes.len() as u64 <= cap).then_some(bytes)
    }

    pub fn sync(dir: &OwnedFd) -> io::Result<()> {
        if unsafe { libc::fsync(dir.as_raw_fd()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

#[cfg(unix)]
fn discard_unread_kept(_: &dyn Durable, data_dir: &Path) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let root = match kept_at::open_dir(&store_root(data_dir)) {
        Ok(root) => root,
        Err(problem) if problem.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(problem) => return Err(problem),
    };
    for name in kept_at::names(root.as_raw_fd())? {
        if !is_legacy_copy(&name) {
            continue;
        }
        let copy = match kept_at::open_child(root.as_raw_fd(), &name) {
            Ok(copy) => copy,
            Err(problem)
                if matches!(
                    problem.raw_os_error(),
                    Some(libc::ELOOP) | Some(libc::ENOTDIR)
                ) =>
            {
                continue;
            }
            Err(problem) => return Err(problem),
        };
        let at = copy.as_raw_fd();
        let names = kept_at::names(at)?;
        let folded =
            kept_at::read_small(at, FOLDED, MAX_FOLDED).and_then(|bytes| parse_folded(&bytes));
        let unread = unread_in_copy(&names, folded.as_ref(), &|part| {
            kept_at::stat(at, part).is_none_or(|stat| !kept_at::is_file(&stat) || stat.st_size > 0)
        });
        for part in &unread {
            kept_at::unlink(at, part)?;
        }
        if !unread.is_empty() {
            kept_at::sync(&copy)?;
        }
    }
    Ok(())
}

#[cfg(not(unix))]
fn discard_unread_kept(fs: &dyn Durable, data_dir: &Path) -> io::Result<()> {
    let mut copies = std::collections::BTreeSet::new();
    for path in unread_kept_parts(fs, data_dir)? {
        let linked = path
            .parent()
            .and_then(|copy| std::fs::symlink_metadata(copy).ok())
            .is_none_or(|meta| !meta.file_type().is_dir());
        if linked {
            continue;
        }
        fs.remove(&path)?;
        copies.extend(path.parent().map(Path::to_path_buf));
    }
    for copy in &copies {
        fs.fsync_dir(copy)?;
    }
    Ok(())
}

fn is_legacy_copy(name: &str) -> bool {
    legacy_copy_generation(name).is_some()
}

fn legacy_copy_generation(name: &str) -> Option<u64> {
    name.strip_prefix("legacy-g").and_then(|n| n.parse().ok())
}

pub fn holds_unread_parts(fs: &dyn Durable, dir: &Path) -> bool {
    unread_copy(fs, dir).map_or(true, |unread| !unread.is_empty())
}

fn unread_kept_parts(fs: &dyn Durable, data_dir: &Path) -> io::Result<Vec<PathBuf>> {
    let root = store_root(data_dir);
    let mut found = Vec::new();
    for name in fs.list(&root)? {
        if is_legacy_copy(&name) {
            let copy = root.join(&name);
            found.extend(
                unread_copy(fs, &copy)?
                    .into_iter()
                    .map(|part| copy.join(part)),
            );
        }
    }
    Ok(found)
}

fn sealed_in_place(fs: &dyn Durable, data_dir: &Path) -> bool {
    fs.list(data_dir).map_or(true, |names| {
        names
            .iter()
            .any(|name| sealed_name(name) && may_hold_data(fs, &data_dir.join(name)))
    })
}

pub fn sealed_legacy_left(fs: &dyn Durable, data_dir: &Path) -> bool {
    sealed_in_place(fs, data_dir)
        || unread_kept_parts(fs, data_dir).map_or(true, |unread| !unread.is_empty())
}

fn retire_legacy(
    fs: &dyn Durable,
    data_dir: &Path,
    generation: u64,
    folded: &HashSet<String>,
) -> io::Result<Retired> {
    if let Some(over) = oversized_legacy(fs, data_dir) {
        return Ok(Retired::OverBudget(over));
    }
    let aside = legacy_aside(data_dir, generation);
    let doc = fs.read(&data_dir.join(LEGACY_DOC))?;
    let stubbed = doc.as_deref().is_some_and(is_stub);
    let replace_doc = doc
        .as_deref()
        .is_some_and(|bytes| !bytes.iter().all(u8::is_ascii_whitespace));
    let present: HashSet<String> = fs.list(data_dir)?.into_iter().collect();
    let mut root = None;
    let mut archived = Vec::new();
    let mut keep = |name: &str, bytes: &[u8]| -> io::Result<()> {
        if root.is_none() {
            fs.create_dir(&aside)?;
            root = Some(flush_dir_barrier(fs, &store_root(data_dir))?);
        }
        let stored = keep_aside(fs, &aside, name, bytes)?;
        if sealed_name(&stored) && folded.contains(name) {
            archived.push(stored);
        }
        Ok(())
    };
    if let Some(bytes) = doc.filter(|_| !stubbed && replace_doc) {
        keep(LEGACY_DOC, &bytes)?;
    }
    let mut leftovers = Vec::new();
    for name in [LEGACY_STATE, LEGACY_JOURNAL] {
        if present.contains(name) {
            if let Some(bytes) = fs.read_regular(&data_dir.join(name))? {
                keep(name, &bytes)?;
            }
            leftovers.push(name.to_owned());
        }
    }
    let mut n = 1;
    while present.contains(&legacy_part(n)) {
        let name = legacy_part(n);
        let Some(bytes) = fs.read_regular(&data_dir.join(&name))? else {
            break;
        };
        keep(&name, &bytes)?;
        leftovers.push(name);
        if bytes.is_empty() {
            break;
        }
        n += 1;
    }
    let mut copies: Vec<&String> = present.iter().filter(|name| is_kept_copy(name)).collect();
    copies.sort();
    for name in copies {
        if let Some(bytes) = fs.read_regular(&data_dir.join(name))? {
            keep(name, &bytes)?;
        }
        leftovers.push(name.clone());
    }
    let mut kept = Barrier::Strong;
    if let Some(root) = root {
        let mut manifest = folded_in(fs, &aside).unwrap_or_default();
        manifest.extend(archived);
        let mut manifest: Vec<String> = manifest.into_iter().collect();
        manifest.sort();
        let bytes = serde_json::to_vec(&manifest).map_err(io::Error::other)?;
        let temp = aside.join(super::durable::tmp_name(FOLDED));
        fs.write_tmp(&temp, &bytes)?;
        fs.fsync(&temp)?;
        fs.rename(&temp, &aside.join(FOLDED))?;
        let copies = flush_dir_barrier(fs, &aside)?;
        if root == Barrier::Weak || copies == Barrier::Weak {
            kept = Barrier::Weak;
        }
    }
    let stub = if stubbed || !replace_doc {
        if leftovers.is_empty() {
            return Ok(Retired::Done);
        }
        flush_dir_barrier(fs, data_dir)?
    } else {
        let temp = data_dir.join(super::durable::tmp_name(LEGACY_DOC));
        fs.write_tmp(&temp, &stub_bytes())?;
        fs.fsync(&temp)?;
        fs.rename(&temp, &data_dir.join(LEGACY_DOC))?;
        flush_dir_barrier(fs, data_dir)?
    };
    if leftovers.is_empty() || stub == Barrier::Weak || kept == Barrier::Weak {
        return Ok(Retired::Done);
    }
    for name in leftovers.iter().rev() {
        fs.remove(&data_dir.join(name))?;
    }
    fs.fsync_dir(data_dir).map(|()| Retired::Done)
}

fn superseded_key(store: &SyncStore, next: &Generation) -> Option<Effect> {
    let head = store.head();
    let stale = head.device.clone().filter(|_| head.setup.is_some())?;
    (next.device.as_deref() != Some(stale.as_str())).then_some(Effect::ForgetKey { device: stale })
}

fn size_on_disk(path: &Path) -> u64 {
    std::fs::symlink_metadata(path).map_or(0, |meta| meta.len())
}

fn journal_bytes(fs: &dyn Durable, data_dir: &Path) -> u64 {
    fs.list(data_dir)
        .unwrap_or_default()
        .iter()
        .filter(|name| *name == LEGACY_JOURNAL || is_legacy_part(name))
        .fold(0u64, |total, name| {
            total.saturating_add(size_on_disk(&data_dir.join(name)))
        })
}

fn oversized_legacy(fs: &dyn Durable, data_dir: &Path) -> Option<String> {
    for name in fs.list(data_dir).ok()? {
        let legacy = name == LEGACY_DOC
            || name == LEGACY_STATE
            || name == LEGACY_JOURNAL
            || is_legacy_part(&name);
        if !legacy {
            continue;
        }
        let size = size_on_disk(&data_dir.join(&name));
        if size > MAX_READ {
            return Some(format!(
                "{name} is {size} bytes, over the {MAX_READ} Ardia reads"
            ));
        }
    }
    let journal = journal_bytes(fs, data_dir);
    (journal > MAX_LEGACY_JOURNAL).then(|| over_journal(journal))
}

fn left_unmoved(consent: Option<&Consent>, over: &str) {
    counts::add_for(consent, MIGRATION_OVERSIZED, 1);
    log::warn!("[sync] the old sync files are left as they are because {over}");
}

fn failed(consent: Option<&Consent>, problem: OpenError) -> OpenError {
    counts::add_for(consent, MIGRATION_FAILURES, 1);
    problem
}

pub fn read_held_keys(fs: &dyn Durable, data_dir: &Path) -> io::Result<Vec<String>> {
    fs.read(&store_root(data_dir).join(KEYS_HELD))?
        .map(|bytes| serde_json::from_slice(&bytes).map_err(io::Error::other))
        .transpose()
        .map(Option::unwrap_or_default)
}

pub fn held_keys(fs: &dyn Durable, data_dir: &Path) -> Vec<String> {
    read_held_keys(fs, data_dir).unwrap_or_default()
}

pub fn hold_key(fs: &dyn Durable, data_dir: &Path, device: &str) -> io::Result<()> {
    let mut held = read_held_keys(fs, data_dir)?;
    if held.iter().any(|known| known == device) {
        return Ok(());
    }
    held.push(device.to_owned());
    let bytes = serde_json::to_vec(&held).map_err(io::Error::other)?;
    write_atomic(fs, &store_root(data_dir), KEYS_HELD, &bytes)
}

fn release_held_keys(
    store: &mut SyncStore,
    fs: &dyn Durable,
    data_dir: &Path,
) -> Result<Option<HeadId>, CommitError> {
    let held =
        read_held_keys(fs, data_dir).map_err(|problem| CommitError::Io(problem.to_string()))?;
    if held.is_empty() || !store.initialized() || sealed_legacy_left(fs, data_dir) {
        return Ok(None);
    }
    let head = store.head();
    let effects: Vec<Effect> = held
        .into_iter()
        .filter(|device| head.device.as_deref() != Some(device.as_str()))
        .map(|device| Effect::ForgetKey { device })
        .collect();
    let released = if effects.is_empty() {
        None
    } else {
        let base = head.id;
        let setup = head.setup.clone();
        Some(store.commit(
            base,
            Txn {
                setup,
                effects,
                ..Txn::default()
            },
        )?)
    };
    let root = store_root(data_dir);
    fs.remove(&root.join(KEYS_HELD))
        .and_then(|()| fs.fsync_dir(&root))
        .map_err(|problem| CommitError::Io(problem.to_string()))?;
    Ok(released)
}

fn release_or_log(store: &mut SyncStore, fs: &dyn Durable, data_dir: &Path) {
    if let Err(problem) = release_held_keys(store, fs, data_dir) {
        log::warn!(
            "[sync] the old sync files are gone, but their key wasn't let go yet: {problem}"
        );
    }
}

fn commit_generation(store: &mut SyncStore, mut next: Generation) -> Result<HeadId, CommitError> {
    if store.initialized() {
        next.effects.extend(superseded_key(store, &next));
        let base = store.head().id;
        store.regenerate(base, next)
    } else {
        store.install(next)
    }
}

fn commit_migration(store: &mut SyncStore, next: Generation) -> Result<(HeadId, bool), OpenError> {
    match commit_generation(store, next) {
        Ok(head) => Ok((head, true)),
        Err(CommitError::Unsynced(problem)) => {
            log::warn!(
                "[sync] the moved sync state is in place, but the disk hasn't confirmed it yet, so the old files stay until it does: {problem}"
            );
            Ok((store.head().id, false))
        }
        Err(problem) => Err(OpenError::Io(problem.to_string())),
    }
}

pub fn settle(
    store: &mut SyncStore,
    data_dir: &Path,
    fs: &dyn Durable,
    key_for: KeyFor<'_>,
) -> Result<Outcome, OpenError> {
    let consent = counts::consent_in_scope();
    let consent = consent.as_ref();
    let head = store.initialized().then(|| store.head().doc.clone());
    let planned = plan(fs, data_dir, head.as_deref(), key_for).map_err(|problem| {
        if let Some(over) = oversized_legacy(fs, data_dir) {
            counts::add_for(consent, MIGRATION_OVERSIZED, 1);
            log::warn!(
                "[sync] the old sync state isn't moved because {over}; sync stays paused and the old files are left as they are"
            );
        }
        failed(consent, OpenError::Damaged(problem))
    })?;
    let mut folded = HashSet::new();
    let mut confirmed = true;
    let outcome = match planned {
        Plan::Locked => return Ok(Outcome::Deferred),
        Plan::Current => Outcome::Current,
        Plan::RepairStub => {
            if !store.durable() {
                return Err(failed(
                    consent,
                    OpenError::Io("the migrated Sync head isn't durable yet".into()),
                ));
            }
            write_atomic(fs, data_dir, LEGACY_DOC, &stub_bytes())
                .map_err(|problem| failed(consent, OpenError::Io(problem.to_string())))?;
            Outcome::Current
        }
        Plan::Migrate(migration) => {
            let Migration {
                mut generation,
                checkpoint,
                folded: fold_ran,
            } = *migration;
            folded = fold_ran;
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            let mut dropped = 0u64;
            for state in generation.scopes.values_mut() {
                dropped +=
                    ardia_state::sync_engine::apply_batches::compact_earlier_applying(state, now);
            }
            let input = input_of(generation.doc.extra.get(LEGACY_INPUT));
            let (head, landed) =
                commit_migration(store, generation).map_err(|problem| failed(consent, problem))?;
            confirmed = landed;
            counts::add_for(consent, MIGRATIONS, 1);
            if dropped > 0 {
                counts::add_for(consent, "sync_apply_steps_dropped", dropped);
            }
            let left = unread_parts(fs, data_dir).unwrap_or_default();
            if !left.is_empty() {
                counts::add_for(consent, LEGACY_PARTS_LEFT, 1);
                log::warn!(
                    "[sync] {} old sync journal parts after a gap or an empty part weren't read, so they stay where they are",
                    left.len()
                );
            }
            if let Err(problem) = write_marker(fs, data_dir, head.generation, input.as_ref(), None)
            {
                log::warn!("[sync] the moved sync state's marker wasn't saved: {problem}");
            }
            Outcome::Migrated(checkpoint)
        }
    };
    if !confirmed || !store.durable() {
        return Ok(outcome);
    }
    let retired = retire_legacy(fs, data_dir, store.head().id.generation, &folded)
        .map_err(|problem| failed(consent, OpenError::Io(problem.to_string())))?;
    match retired {
        Retired::OverBudget(over) => left_unmoved(consent, &over),
        Retired::Done => release_or_log(store, fs, data_dir),
    }
    Ok(outcome)
}

pub fn open(
    data_dir: &Path,
    fs: Arc<dyn Durable>,
    key_for: KeyFor<'_>,
) -> Result<StoreHandle, OpenError> {
    open_with_outcome(data_dir, fs, key_for).map(|(handle, _)| handle)
}

pub fn open_with_outcome(
    data_dir: &Path,
    fs: Arc<dyn Durable>,
    key_for: KeyFor<'_>,
) -> Result<(StoreHandle, Outcome), OpenError> {
    let handle = shared(data_dir, fs.clone())?;
    let outcome = settle(&mut handle.lock(), data_dir, fs.as_ref(), key_for)?;
    Ok((handle, outcome))
}

pub fn complete(
    handle: &StoreHandle,
    data_dir: &Path,
    fs: &dyn Durable,
    keys: Arc<SyncKeys>,
) -> Result<Outcome, OpenError> {
    let key_for = move |_: &str| Some(keys.clone());
    settle(&mut handle.lock(), data_dir, fs, &key_for)
}

pub fn stop_unmigrated(
    handle: &StoreHandle,
    data_dir: &Path,
    fs: &dyn Durable,
    doc: SyncDoc,
    delete_chain: Option<String>,
) -> Result<HeadId, CommitError> {
    let consent = counts::consent_in_scope();
    let consent = consent.as_ref();
    let io_failed = |problem: String| {
        counts::add_for(consent, MIGRATION_FAILURES, 1);
        CommitError::Io(problem)
    };
    let mut store = handle.lock();
    let bytes = fs
        .read(&data_dir.join(LEGACY_DOC))
        .map_err(|problem| io_failed(problem.to_string()))?;
    let legacy = bytes
        .as_deref()
        .map_or(LegacyDoc::Missing, parse_legacy_doc);
    let LegacyDoc::Doc(legacy) = legacy else {
        return Err(CommitError::Invalid(
            "sync.json isn't waiting to move, so there's nothing to stop here".into(),
        ));
    };
    let raw = bytes
        .as_deref()
        .expect("a parsed legacy document has bytes");
    let head = store.initialized().then(|| store.head().doc.clone());
    if consumed(
        fs,
        data_dir,
        &LegacyDoc::Doc(legacy.clone()),
        raw,
        head.as_deref(),
    )
    .map_err(|problem| io_failed(problem.to_string()))?
    {
        return Err(CommitError::Stale);
    }
    let mut effects = Vec::new();
    let stopped = legacy.device_id.clone();
    if let Some(device) = &stopped {
        hold_key(fs, data_dir, device).map_err(|problem| io_failed(problem.to_string()))?;
        if let Some(folder) = delete_chain {
            effects.push(Effect::DeleteChain {
                folder,
                device: device.clone(),
            });
        }
    }
    let input = match bytes.as_deref() {
        Some(doc) => Some(
            legacy_input(fs, data_dir, doc).map_err(|problem| io_failed(problem.to_string()))?,
        ),
        None => None,
    };
    let mut off = disabled_generation(doc, effects, input.as_ref());
    if let Some(device) = &stopped {
        off.doc
            .extra
            .insert(LEGACY_STOPPED.to_owned(), Value::String(device.clone()));
    }
    let unconfirmed = match commit_generation(&mut store, off) {
        Ok(_) => None,
        Err(CommitError::Unsynced(problem)) => Some(problem),
        Err(problem) => {
            counts::add_for(consent, MIGRATION_FAILURES, 1);
            return Err(problem);
        }
    };
    let head = store.head().id;
    if let Some(problem) = unconfirmed {
        let _ = write_marker(
            fs,
            data_dir,
            head.generation,
            input.as_ref(),
            stopped.as_deref(),
        );
        log::warn!(
            "[sync] sync is off, but the disk hasn't confirmed it yet, so its old files stay as they are: {problem}"
        );
        return Err(CommitError::Unsynced(problem));
    }
    let marked = write_marker(
        fs,
        data_dir,
        head.generation,
        input.as_ref(),
        stopped.as_deref(),
    )
    .is_ok();
    let unmoved = match retire_legacy(fs, data_dir, head.generation, &HashSet::new()) {
        Ok(Retired::Done) => None,
        Ok(Retired::OverBudget(over)) => {
            left_unmoved(consent, &over);
            Some(over)
        }
        Err(problem) => {
            counts::add_for(consent, MIGRATION_FAILURES, 1);
            log::warn!(
                "[sync] sync was turned off, but its old files weren't moved yet: {problem}"
            );
            Some(problem.to_string())
        }
    };
    if let Some(problem) = unmoved {
        let stubbed = bytes
            .as_deref()
            .is_some_and(|doc| stub_in_place(fs, data_dir, doc).is_ok());
        if !marked && !stubbed {
            counts::add_for(consent, STOPS_UNRECORDED_BESIDE_OLD_FILES, 1);
            log::warn!(
                "[sync] sync is off, but that couldn't be recorded beside its old files, so an older Ardia may read them again: {problem}"
            );
        }
    }
    release_or_log(&mut store, fs, data_dir);
    if !held_keys(fs, data_dir).is_empty() {
        counts::add_for(consent, LEGACY_KEYS_HELD, 1);
        log::warn!(
            "[sync] sync was turned off, and its key is kept because its old files are still here"
        );
    }
    Ok(store.head().id)
}

pub fn discard_held_legacy(
    handle: &StoreHandle,
    data_dir: &Path,
    fs: &dyn Durable,
) -> Result<Option<HeadId>, OpenError> {
    let consent = counts::consent_in_scope();
    let consent = consent.as_ref();
    let mut store = handle.lock();
    let io_error = |problem: io::Error| failed(consent, OpenError::Io(problem.to_string()));
    if !store.initialized() || read_held_keys(fs, data_dir).map_err(io_error)?.is_empty() {
        return Ok(None);
    }
    if still_deferred(fs, data_dir).map_err(io_error)? {
        return Err(OpenError::Damaged(
            "the old sync files are still waiting to move, so they can't be discarded".into(),
        ));
    }
    let mut sealed: Vec<String> = fs
        .list(data_dir)
        .map_err(io_error)?
        .into_iter()
        .filter(|name| sealed_name(name))
        .collect();
    sealed.sort_by_key(|name| std::cmp::Reverse(part_number(name)));
    for name in &sealed {
        fs.remove(&data_dir.join(name)).map_err(io_error)?;
    }
    fs.fsync_dir(data_dir).map_err(io_error)?;
    discard_unread_kept(fs, data_dir).map_err(io_error)?;
    let released = match release_held_keys(&mut store, fs, data_dir) {
        Ok(released) => released,
        Err(CommitError::Unsynced(problem)) => {
            log::warn!(
                "[sync] the old sync files are gone; letting go of their key isn't confirmed on disk yet: {problem}"
            );
            Some(store.head().id)
        }
        Err(problem) => return Err(failed(consent, OpenError::Io(problem.to_string()))),
    };
    counts::add_for(consent, LEGACY_DISCARDS, 1);
    Ok(released)
}

pub fn current_doc(fs: &dyn Durable, data_dir: &Path) -> Result<Option<SyncDoc>, OpenError> {
    let legacy =
        read_legacy_doc(fs, data_dir).map_err(|problem| OpenError::Io(problem.to_string()))?;
    if legacy == LegacyDoc::Unsupported {
        return Err(OpenError::Damaged(
            "sync.json is from a newer version of Ardia".into(),
        ));
    }
    if still_deferred(fs, data_dir).map_err(|problem| OpenError::Io(problem.to_string()))?
        && let LegacyDoc::Doc(doc) = legacy
    {
        return Ok(Some(*doc));
    }
    super::read_head_doc(fs, data_dir)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::fs;
    use std::ops::Deref;
    use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

    use super::super::codec::{CURRENT, hash_hex};
    use super::super::durable::RealFs;
    use super::super::effects::{EffectOutcome, Outside};
    use super::super::harness::recording::{Image, Op as FsOp, Recorder, RecordingFs, Variant};
    use super::super::{invariants, read_head_doc};
    use super::*;

    const ENTROPY: [u8; 32] = [9u8; 32];
    const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/store/fixtures");
    const ROOT: &str = "/w82-in-memory/data";

    struct Dir(tempfile::TempDir);

    impl Deref for Dir {
        type Target = Path;
        fn deref(&self) -> &Path {
            self.0.path()
        }
    }

    fn temp_dir() -> Dir {
        Dir(tempfile::tempdir().unwrap())
    }

    fn keys() -> Arc<SyncKeys> {
        Arc::new(SyncKeys::new(&ENTROPY))
    }

    fn key_for_dev(device: &str) -> Option<Arc<SyncKeys>> {
        (!device.is_empty()).then(keys)
    }

    fn quiet() -> Option<ardia_telemetry::counts::CountingNothing> {
        ardia_telemetry::test_client::quiet_unless_counting()
    }

    fn taken() -> Map<String, Value> {
        ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref())
    }

    fn count_of(counts: &Map<String, Value>, key: &str) -> Option<u64> {
        counts.get(key).and_then(Value::as_u64)
    }

    fn fixture(shape: &str, dir: &Path) {
        for entry in fs::read_dir(Path::new(FIXTURES).join(shape)).unwrap() {
            let e = entry.unwrap();
            fs::copy(e.path(), dir.join(e.file_name())).unwrap();
        }
    }

    fn temp_fixture(shape: &str) -> Dir {
        let dir = temp_dir();
        fixture(shape, &dir);
        dir
    }

    fn with_device() -> Dir {
        temp_fixture("with-device")
    }

    fn copy_fixture(shape: &str, src: &str, dst_dir: &Path, dst: &str) {
        fs::copy(Path::new(FIXTURES).join(shape).join(src), dst_dir.join(dst)).unwrap();
    }

    fn read_bytes(path: &Path) -> Vec<u8> {
        fs::read(path).unwrap()
    }

    fn doc_bytes(dir: &Path) -> Vec<u8> {
        read_bytes(&dir.join(LEGACY_DOC))
    }

    fn list_real(dir: &Path) -> Vec<String> {
        RealFs.list(dir).unwrap()
    }

    fn assert_stub(dir: &Path) {
        assert_eq!(doc_bytes(dir), stub_bytes());
    }

    fn write_torn_stub(dir: &Path) {
        let stub = stub_bytes();
        fs::write(dir.join(LEGACY_DOC), &stub[..stub.len() / 2]).unwrap();
    }

    fn mutate_legacy_doc(dir: &Path, edit: impl FnOnce(&mut Value)) -> Vec<u8> {
        let mut doc: Value = serde_json::from_slice(&doc_bytes(dir)).unwrap();
        edit(&mut doc);
        let bytes = serde_json::to_vec(&doc).unwrap();
        fs::write(dir.join(LEGACY_DOC), &bytes).unwrap();
        bytes
    }

    fn block_aside(dir: &Path, g: u64) -> PathBuf {
        let blocked = legacy_aside(dir, g);
        fs::create_dir_all(blocked.parent().unwrap()).unwrap();
        fs::write(&blocked, b"not a dir").unwrap();
        blocked
    }

    fn open_real(dir: &Path) -> SyncStore {
        SyncStore::open(dir, Arc::new(RealFs)).unwrap()
    }

    fn open_migrated(dir: &Path) -> Result<StoreHandle, OpenError> {
        open(dir, Arc::new(RealFs), &key_for_dev)
    }

    fn reopen_fs(dir: &Path, durable: Arc<dyn Durable>) -> SyncStore {
        let mut s = SyncStore::open(dir, durable).unwrap();
        if s.head().setup.is_some() {
            s.unlock(keys()).unwrap();
        }
        s
    }

    fn reopen(dir: &Path) -> SyncStore {
        reopen_fs(dir, Arc::new(RealFs))
    }

    fn settle_real(dir: &Path) -> Result<Outcome, OpenError> {
        settle(&mut open_real(dir), dir, &RealFs, &key_for_dev)
    }

    fn migrate(dir: &Path) -> Outcome {
        settle_real(dir).unwrap()
    }

    fn migrated_device() -> Dir {
        let d = with_device();
        migrate(&d);
        d
    }

    fn migrated(shape: &str) -> (Dir, Outcome, SyncStore) {
        let d = temp_fixture(shape);
        let out = migrate(&d);
        let s = reopen(&d);
        (d, out, s)
    }

    fn compact_head(s: &mut SyncStore) -> HeadId {
        let base = s.head().id;
        s.compact(base).unwrap()
    }

    fn reopen_stopped(dir: &Path, folder: Option<&str>) -> SyncStore {
        let mut s = reopen(dir);
        let base = s.head().id;
        s.stop(base, SyncDoc::default(), folder.map(str::to_owned))
            .unwrap();
        s
    }

    fn turned_off(dir: &Path) -> SyncDoc {
        let mut off = legacy_doc(&RealFs, dir).unwrap();
        off.enabled = false;
        off
    }

    fn stop_on(
        fs: &dyn Durable,
        dir: &Path,
        folder: Option<&str>,
    ) -> (StoreHandle, Result<HeadId, CommitError>) {
        let h = shared(dir, Arc::new(RealFs)).unwrap();
        let res = stop_unmigrated(&h, dir, fs, turned_off(dir), folder.map(str::to_owned));
        (h, res)
    }

    fn stop_dir(dir: &Path, folder: Option<&str>) -> StoreHandle {
        let (h, res) = stop_on(&RealFs, dir, folder);
        res.unwrap();
        h
    }

    fn is_deferred(dir: &Path) -> bool {
        deferred(&RealFs, dir)
    }

    fn doc_enabled(dir: &Path) -> bool {
        current_doc(&RealFs, dir).unwrap().unwrap().enabled
    }

    fn held(dir: &Path) -> Vec<String> {
        held_keys(&RealFs, dir)
    }

    fn is_legacy_file(n: &str) -> bool {
        n == LEGACY_STATE || n == LEGACY_JOURNAL || is_legacy_part(n)
    }

    fn legacy_names(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = list_real(dir)
            .into_iter()
            .filter(|n| is_legacy_file(n))
            .collect();
        names.sort();
        names
    }

    fn forgets(s: &SyncStore) -> Vec<String> {
        let fx = &s.head().effects;
        fx.iter()
            .filter_map(|l| match &l.effect {
                Effect::ForgetKey { device } => Some(device.clone()),
                _ => None,
            })
            .collect()
    }

    fn has_delete_chain(s: &SyncStore, dev: &str) -> bool {
        let fx = &s.head().effects;
        fx.iter()
            .any(|l| matches!(&l.effect, Effect::DeleteChain { device, .. } if device == dev))
    }

    fn has_app_rec(s: &SyncStore, key: &str) -> bool {
        s.head().scopes[APP_SCOPE].records.contains_key(key)
    }

    fn assert_damaged<T: std::fmt::Debug>(res: Result<T, OpenError>) {
        assert!(matches!(res, Err(OpenError::Damaged(_))), "{res:?}");
    }

    fn terabyte_state(dir: &Path) {
        let file = fs::File::create(dir.join(LEGACY_STATE)).unwrap();
        ardia_fs::sparse_files::grow(&file, 1 << 40).unwrap();
    }

    fn setup_terabyte(shape: &str) -> (Dir, PathBuf, (u64, u64, i64, i64), Vec<u8>) {
        let d = temp_fixture(shape);
        terabyte_state(&d);
        let state = d.join(LEGACY_STATE);
        let (before, doc) = (identity(&state), doc_bytes(&d));
        (d, state, before, doc)
    }

    fn stalled_terabyte() -> Dir {
        let d = with_device();
        terabyte_state(&d);
        assert!(open_migrated(&d).is_err());
        d
    }

    fn part_after_a_gap(dir: &Path) -> String {
        let skipped = legacy_part(5);
        copy_fixture("replace-part", &legacy_part(4), dir, &skipped);
        skipped
    }

    fn older_retirement_past_an_empty_part(dir: &Path) -> (PathBuf, Vec<u8>) {
        fixture("with-device", dir);
        fs::write(dir.join(legacy_part(2)), b"").unwrap();
        let unread = read_bytes(&dir.join(legacy_part(3)));
        assert!(matches!(migrate(dir), Outcome::Migrated(_)));
        assert_eq!(legacy_names(dir), [legacy_part(3)]);
        let aside = legacy_aside(dir, 1);
        assert!(aside.join(legacy_part(1)).exists());
        fs::rename(dir.join(legacy_part(3)), aside.join(legacy_part(3))).unwrap();
        (aside, unread)
    }

    fn owes_rebase_everywhere(s: &SyncStore) {
        let h = s.head();
        let owed = h.doc.extra.get(REBASE_SCOPES).and_then(Value::as_object);
        let owed = owed.cloned().unwrap_or_default();
        let ids: HashSet<&str> = owed.values().filter_map(Value::as_str).collect();
        assert!(!h.scopes.is_empty() && ids.len() == 1, "{owed:?}");
        for (name, scope) in h.scopes.iter() {
            let want = owed.get(name).and_then(Value::as_str);
            assert!(scope.rebase.is_some() && scope.rebase_id.as_deref() == want);
        }
    }

    #[cfg(unix)]
    fn identity(path: &Path) -> (u64, u64, i64, i64) {
        use std::os::unix::fs::MetadataExt;
        let m = fs::metadata(path).unwrap();
        (m.ino(), m.len(), m.mtime(), m.mtime_nsec())
    }

    #[cfg(not(unix))]
    fn identity(path: &Path) -> (u64, u64, i64, i64) {
        let m = fs::metadata(path).unwrap();
        let d = m
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        (0, m.len(), d.as_secs() as i64, i64::from(d.subsec_nanos()))
    }

    type PathPred = Box<dyn Fn(&Path) -> bool + Send + Sync>;

    #[derive(Default)]
    struct TestFs {
        inner: Option<Arc<dyn Durable>>,
        refuse: Option<PathPred>,
        weak_dir: Option<PathBuf>,
        weak_after_rename: Option<(PathBuf, AtomicBool)>,
        budget: Option<AtomicI64>,
        log: Option<parking_lot::Mutex<Vec<String>>>,
    }

    impl TestFs {
        fn base(&self) -> &dyn Durable {
            self.inner.as_deref().unwrap_or(&RealFs)
        }

        fn weak_after_current(dir: &Path) -> Arc<dyn Durable> {
            let root = store_root(dir);
            let moved = (root.join(CURRENT), AtomicBool::new(false));
            Arc::new(Self {
                weak_after_rename: Some(moved),
                weak_dir: Some(root),
                ..Default::default()
            })
        }

        fn reads() -> Self {
            Self {
                log: Some(parking_lot::Mutex::new(Vec::new())),
                ..Default::default()
            }
        }

        fn gate(&self, path: Option<&Path>) -> io::Result<()> {
            if let Some(p) = path
                && self.refuse.as_ref().is_some_and(|r| r(p))
            {
                return Err(io::Error::other("refused"));
            }
            if let Some(b) = &self.budget
                && b.fetch_sub(1, Ordering::SeqCst) <= 0
            {
                return Err(io::Error::other("power cut"));
            }
            Ok(())
        }

        fn note(&self, p: &Path, read: io::Result<Option<Vec<u8>>>) -> io::Result<Option<Vec<u8>>> {
            if let (Some(log), Ok(Some(_))) = (&self.log, &read) {
                log.lock()
                    .push(format!("read {}", p.file_name().unwrap().to_string_lossy()));
            }
            read
        }
    }

    impl Durable for TestFs {
        fn read(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
            self.note(path, self.base().read(path))
        }
        fn read_regular(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
            self.note(path, self.base().read_regular(path))
        }
        fn list(&self, dir: &Path) -> io::Result<Vec<String>> {
            self.base().list(dir)
        }
        fn exists(&self, path: &Path) -> bool {
            self.base().exists(path)
        }
        fn create_dir(&self, path: &Path) -> io::Result<()> {
            self.gate(Some(path))?;
            self.base().create_dir(path)
        }
        fn write_tmp(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
            self.gate(Some(path))?;
            self.base().write_tmp(path, bytes)
        }
        fn fsync(&self, path: &Path) -> io::Result<()> {
            self.gate(None)?;
            self.base().fsync(path)
        }
        fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
            self.gate(None)?;
            self.base().rename(from, to)?;
            if let Some((target, moved)) = &self.weak_after_rename
                && to == target
            {
                moved.store(true, Ordering::SeqCst);
            }
            Ok(())
        }
        fn fsync_dir(&self, dir: &Path) -> io::Result<()> {
            self.gate(None)?;
            let armed = self
                .weak_after_rename
                .as_ref()
                .is_none_or(|(_, m)| m.load(Ordering::SeqCst));
            if self.weak_dir.as_deref() == Some(dir) && armed {
                return Err(io::Error::from(io::ErrorKind::Unsupported));
            }
            self.base().fsync_dir(dir)
        }
        fn remove(&self, path: &Path) -> io::Result<()> {
            self.gate(None)?;
            self.base().remove(path)
        }
        fn remove_dir_all(&self, path: &Path) -> io::Result<()> {
            self.gate(None)?;
            self.base().remove_dir_all(path)
        }
        fn lock(&self, path: &Path) -> io::Result<Box<dyn Send + Sync>> {
            self.base().lock(path)
        }
        fn ubiquitous(&self, dir: &Path) -> bool {
            self.inner.as_ref().is_some_and(|i| i.ubiquitous(dir))
        }
    }

    fn cleanup_fails(data_dir: &Path, marker_too: bool) -> TestFs {
        let dir = data_dir.to_path_buf();
        let root = store_root(&dir);
        let refuse = move |p: &Path| {
            let s = p.to_string_lossy();
            (p.parent() == Some(dir.as_path()) && p != root)
                || s.contains("legacy-g")
                || (marker_too && p.parent() == Some(root.as_path()) && s.contains(MARKER))
        };
        TestFs {
            refuse: Some(Box::new(refuse)),
            ..Default::default()
        }
    }

    #[derive(Default)]
    struct Chains {
        reachable: AtomicBool,
        ran: parking_lot::Mutex<Vec<Effect>>,
    }

    impl Outside for Chains {
        fn quitting(&self) -> bool {
            false
        }

        fn run(&self, effect: &Effect, _at_launch: bool) -> EffectOutcome {
            self.ran.lock().push(effect.clone());
            let blocked = matches!(effect, Effect::DeleteChain { .. })
                && !self.reachable.load(Ordering::SeqCst);
            if blocked {
                EffectOutcome::Later
            } else {
                EffectOutcome::Done
            }
        }
    }

    fn run_chains(s: &mut SyncStore, reachable: bool, at_launch: bool) -> Vec<Effect> {
        let out = Chains::default();
        out.reachable.store(reachable, Ordering::SeqCst);
        s.run_effects(&out, at_launch);
        out.ran.into_inner()
    }

    fn has_forget(ran: &[Effect]) -> bool {
        ran.iter().any(|e| matches!(e, Effect::ForgetKey { .. }))
    }

    fn summary(s: &SyncStore) -> Value {
        let h = s.head();
        let scopes: Map<String, Value> = h
            .scopes
            .iter()
            .map(|(n, st)| {
                let r: Vec<_> = st.records.keys().collect();
                let b: Vec<_> = st.base.keys().collect();
                let v = json!({"records": r, "base": b, "journal": st.journal.as_ref().map(Vec::len), "seq": st.seq, "rebase": st.rebase.is_some()});
                (n.clone(), v)
            })
            .collect();
        let profs: Vec<_> = h.doc.profiles.keys().collect();
        json!({"device": h.device, "enabled": h.enabled(), "profiles": profs, "mark": h.doc.extra.get("sessionMark"), "scopes": scopes})
    }

    fn image_of(build: impl FnOnce(&Path)) -> Image {
        let real = temp_dir();
        build(&real);
        let (mut files, mut dirs, root) = (BTreeMap::new(), BTreeSet::new(), Path::new(ROOT));
        dirs.insert(root.to_path_buf());
        let mut stack = vec![real.to_path_buf()];
        while let Some(at) = stack.pop() {
            for entry in fs::read_dir(&at).unwrap() {
                let e = entry.unwrap();
                let mapped = root.join(e.path().strip_prefix(&*real).unwrap());
                if e.file_type().unwrap().is_dir() {
                    dirs.insert(mapped);
                    stack.push(e.path());
                } else if !e.file_name().to_string_lossy().ends_with("LOCK") {
                    files.insert(mapped, read_bytes(&e.path()));
                }
            }
        }
        Image { files, dirs }
    }

    fn fs_from(image: &Image, recorder: Recorder) -> Arc<RecordingFs> {
        Arc::new(RecordingFs::from_image(Path::new(ROOT), image, recorder))
    }

    fn crashed_fs(base: &Image, k: usize) -> Arc<RecordingFs> {
        let rec = Recorder::default();
        rec.crash_at(k);
        fs_from(base, rec)
    }

    fn settle_on(f: &Arc<RecordingFs>) -> Result<Outcome, OpenError> {
        let root = Path::new(ROOT);
        let mut s = SyncStore::open(root, f.clone())?;
        settle(&mut s, root, f.as_ref(), &key_for_dev)
    }

    fn reopen_on(f: &Arc<RecordingFs>) -> SyncStore {
        reopen_fs(Path::new(ROOT), f.clone())
    }

    struct CrashOracle {
        reference: Value,
        inputs: Vec<(String, Vec<u8>)>,
    }

    impl CrashOracle {
        fn new(base: &Image) -> (Self, usize) {
            let root = Path::new(ROOT);
            let mut inputs = Vec::new();
            for (p, b) in &base.files {
                if p.parent() == Some(root) {
                    let n = p.file_name().unwrap().to_string_lossy().into_owned();
                    if (n == LEGACY_DOC && !is_stub(b)) || is_legacy_file(&n) {
                        inputs.push((n, b.clone()));
                    }
                }
            }
            let clean = fs_from(base, Recorder::default());
            assert!(settle_on(&clean).is_ok());
            let total = clean.recorder.boundaries();
            let reference = summary(&reopen_on(&clean));
            (Self { reference, inputs }, total)
        }

        fn converged(&self, f: &Arc<RecordingFs>, at: &str) {
            let root = Path::new(ROOT);
            let s = reopen_on(f);
            assert_eq!(&summary(&s), &self.reference, "{at}");
            invariants::after_commit(s.head()).unwrap();
            let has_doc = self
                .inputs
                .iter()
                .any(|(n, b)| n == LEGACY_DOC && !b.iter().all(u8::is_ascii_whitespace));
            let got = f.read(&root.join(LEGACY_DOC)).unwrap();
            assert_eq!(got, has_doc.then(stub_bytes), "{at}");
            assert!(
                f.list(root).unwrap().iter().all(|n| !is_legacy_file(n)),
                "{at}"
            );
            let aside = legacy_aside(root, s.head().id.generation);
            let kept: Vec<_> = f
                .list(&aside)
                .unwrap()
                .into_iter()
                .filter_map(|n| f.read(&aside.join(n)).ok().flatten())
                .collect();
            for (name, bytes) in &self.inputs {
                assert!(kept.contains(bytes), "{at}: {name}");
            }
            drop(s);
            let before = f.recorder.log().len();
            assert_eq!(settle_on(f), Ok(Outcome::Current), "{at}");
            let mutates = |op: &FsOp| {
                matches!(
                    op,
                    FsOp::WriteTmp(_) | FsOp::Rename(..) | FsOp::Remove(_) | FsOp::RemoveDirAll(_)
                )
            };
            assert!(!f.recorder.log()[before..].iter().any(mutates), "{at}");
        }

        fn check(
            &self,
            crashed: &Arc<RecordingFs>,
            label: &str,
            torn: bool,
            max_g: Option<u64>,
        ) -> usize {
            let mut checked = 0;
            for variant in crashed.variants() {
                let at = format!("{label}, {variant:?}");
                let img = crashed.image(variant);
                let rel = fs_from(&img, Recorder::default());
                match settle_on(&rel) {
                    Ok(_) => self.converged(&rel, &at),
                    Err(OpenError::Damaged(_)) if variant == Variant::TornLast => {
                        if torn {
                            let all: Vec<_> = img.files.values().collect();
                            for (name, bytes) in &self.inputs {
                                assert!(all.contains(&bytes), "{at}: {name}");
                            }
                        }
                    }
                    Err(problem) => panic!("{at}: {problem}"),
                }
                if let Some(limit) = max_g {
                    assert!(reopen_on(&rel).head().id.generation <= limit, "{at}");
                }
                checked += 1;
            }
            checked
        }
    }

    fn recorded_crashes(base: Image) -> usize {
        let (oracle, total) = CrashOracle::new(&base);
        let mut checked = 0;
        for k in 0..total {
            let crashed = crashed_fs(&base, k);
            let _ = settle_on(&crashed);
            checked += oracle.check(&crashed, &format!("crash {k}/{total}"), true, None);
            let rec = Recorder::default();
            rec.fail_at(k);
            let failing = fs_from(&base, rec);
            let _ = settle_on(&failing);
            assert!(matches!(
                settle_on(&failing),
                Ok(Outcome::Migrated(_) | Outcome::Current)
            ));
            oracle.converged(&failing, &format!("I/O fail {k}"));
            checked += 1 + oracle.check(&failing, &format!("retry {k}"), false, None);
        }
        checked
    }

    fn assert_held_until_discarded(dir: &Path, expected_legacy: &[String]) {
        assert!(held(dir) == ["DEV"] && migrate(dir) == Outcome::Current);
        assert!(forgets(&reopen(dir)).is_empty() && held(dir) == ["DEV"]);
        assert_eq!(legacy_names(dir), expected_legacy);
        let h = shared(dir, Arc::new(RealFs)).unwrap();
        let discarded = discard_held_legacy(&h, dir, &RealFs).unwrap();
        drop(h);
        assert!(discarded.is_some() && legacy_names(dir).is_empty() && held(dir).is_empty());
        assert_eq!(forgets(&reopen(dir)), ["DEV"]);
    }

    #[test]
    fn a_legacy_setup_with_a_device_moves_into_one_generation_and_writes_a_newer_stub() {
        let _quiet = quiet();
        let d = with_device();
        let before = legacy_names(&d);
        assert!(before.contains(&LEGACY_STATE.to_owned()) && before.len() >= 3);
        assert_eq!(migrate(&d), Outcome::Migrated(Checkpoint::Accepted));
        let s = reopen(&d);
        let h = s.head();
        assert_eq!((h.id.generation, h.id.n), (1, 0));
        assert_eq!(h.device.as_deref(), Some("DEV"));
        assert!(h.setup.as_deref().is_some_and(|id| id.starts_with("su-")));
        let app = &h.scopes[APP_SCOPE];
        assert!(app.records.contains_key("pin:t:a") && app.records.contains_key("pin:t:b"));
        assert_eq!(app.base["pin:t:a"], "{\"u\":\"https://a.example/\"}");
        assert_eq!(app.journal.as_ref().map(Vec::len), Some(1));
        assert!(
            h.scopes["p:s1"].records.contains_key("pin:t:c") && h.doc.extra.get(SEQS).is_none()
        );
        assert_eq!(h.doc.extra.get("sessionMark"), Some(&json!("sm-1")));
        let link_gen = h.doc.profiles["default"].extra[SCOPE_GEN].as_str().unwrap();
        assert_eq!(h.sgens.get("p:s1").map(String::as_str), Some(link_gen));
        owes_rebase_everywhere(&s);
        invariants::after_commit(h).unwrap();
        assert!(legacy_names(&d).is_empty());
        let aside = legacy_aside(&d, 1);
        let src = Path::new(FIXTURES).join("with-device");
        for name in &before {
            assert_eq!(
                read_bytes(&aside.join(name)),
                read_bytes(&src.join(name)),
                "{name}"
            );
        }
        assert!(aside.join(LEGACY_DOC).exists());
        assert_stub(&d);
        let stub: Value = serde_json::from_slice(&doc_bytes(&d)).unwrap();
        assert!(upgraded(stub.clone(), "v", DOCUMENT_VERSION).is_none());
        assert!(stub["v"].as_u64().unwrap() > DOCUMENT_VERSION);
        assert!(stub.get("enabled").is_none() && stub.get("deviceId").is_none());
    }

    #[test]
    fn deviceless_checkpoints_keep_local_and_discard_replicated_or_foreign() {
        let _quiet = quiet();
        let (_d, out, s) = migrated("main-deviceless-local");
        let app = &s.head().scopes[APP_SCOPE];
        assert_eq!(out, Outcome::Migrated(Checkpoint::Accepted));
        assert_eq!(app.base["pin:t:a"], "{\"u\":\"https://a.example/\"}");
        assert_eq!(app.journal.as_ref().map(Vec::len), Some(1));
        owes_rebase_everywhere(&s);

        for device in ["DEV", "PEER"] {
            let d = temp_fixture("main-deviceless");
            mutate_legacy_doc(&d, |doc| doc["deviceId"] = json!(device));
            assert_eq!(
                migrate(&d),
                Outcome::Migrated(Checkpoint::Discarded),
                "{device}"
            );
            let s = reopen(&d);
            assert!(
                s.head()
                    .scopes
                    .values()
                    .all(|sc| !sc.base.contains_key("pin:t:a"))
            );
        }

        let (_d, out, s) = migrated("foreign-deviceless");
        let h = s.head();
        assert!(
            out == Outcome::Migrated(Checkpoint::Discarded) && h.device.as_deref() == Some("NEW")
        );
        for sc in h.scopes.values() {
            assert!(!sc.records.contains_key("pin:t:a") && !sc.base.contains_key("pin:t:a"));
            assert!(sc.records.values().all(|r| r.o.0 != "DEV") && sc.journal.is_none());
        }
        invariants::after_commit(h).unwrap();

        let mut scopes = Scopes::new();
        scopes.insert(APP_SCOPE.into(), ScopeState::default());
        for (clock, dev, who, want) in [
            ("00000000a.0000.DEV", None, "DEV", true),
            ("00000000a.0000.DEV", None, "NEW", false),
            ("00000000a.0000.", None, "DEV", false),
            ("00000000a.0000.", Some("NEW"), "NEW", true),
            ("00000000a.0000.", Some("NEW"), "DEV", false),
        ] {
            let mut map = Map::new();
            map.insert("clock".into(), json!(clock));
            if let Some(d) = dev {
                map.insert("device".into(), json!(d));
            }
            assert_eq!(checkpoint_belongs(&map, &scopes, who), want);
        }

        let p = Path::new(FIXTURES)
            .join("main-deviceless")
            .join(LEGACY_STATE);
        let raw = fs::read_to_string(p).ok();
        let text = open_sealed(&keys(), raw.as_deref()).unwrap().unwrap();
        let cp: Value = serde_json::from_str(&text).unwrap();
        assert!(cp.get("device").is_none() && hlc_device(cp["clock"].as_str().unwrap()).is_empty());
    }

    #[test]
    fn legacy_fixture_shapes_replay_parts_and_fresh_scopes() {
        let _quiet = quiet();
        let (_d, out, s) = migrated("rejoin-crash");
        assert!(out == Outcome::Migrated(Checkpoint::Discarded));
        assert!(s.head().scopes[APP_SCOPE].journal.is_none());
        assert!(
            has_app_rec(&s, "pin:t:n")
                && !has_app_rec(&s, "pin:t:a")
                && !has_app_rec(&s, "pin:t:b")
        );

        let (_d, _, s) = migrated("replace-part");
        assert!(has_app_rec(&s, "pin:t:new") && !has_app_rec(&s, "pin:t:a"));
        assert!(!s.head().scopes[APP_SCOPE].base.contains_key("pin:t:a"));

        let (_d, _, s) = migrated("unmarked");
        assert!(s.head().doc.extra.get("sessionMark").is_none());
        owes_rebase_everywhere(&s);

        let (_d, _, s) = migrated("scope-gen-moved");
        let h = s.head();
        assert!(h.sgens["p:s1"] == "sg-readded" && h.scopes["p:s1"].records.is_empty());
        invariants::after_commit(h).unwrap();

        for disabled in [false, true] {
            let d = temp_dir();
            if disabled {
                fixture("disabled", &d);
            }
            assert_eq!(migrate(&d), Outcome::Migrated(Checkpoint::Absent));
            let s = reopen(&d);
            let h = s.head();
            assert!(!h.enabled() && h.setup.is_none() && h.doc.folder.is_some() == disabled);
            invariants::after_commit(h).unwrap();
            drop(s);
            assert_eq!(migrate(&d), Outcome::Current);
            let id = reopen(&d).head().id;
            assert_eq!((id.generation, id.n), (1, 0));
        }

        let d = with_device();
        let p3 = json!({"syncId": "s3", "enabled": true, "scopeGen": "sg-third"});
        mutate_legacy_doc(&d, |doc| doc["profiles"]["third"] = p3);
        migrate(&d);
        let s = reopen(&d);
        let h = s.head();
        assert_eq!(h.sgens.get("p:s3").map(String::as_str), Some("sg-third"));
        assert_eq!(h.scopes["p:s3"].await_remote, Some(true));
        owes_rebase_everywhere(&s);
        invariants::after_commit(h).unwrap();

        let d = with_device();
        mutate_legacy_doc(&d, |doc| {
            doc["profiles"]["fourth"] = json!({"syncId": "s4", "enabled": true})
        });
        let other = |_: &str| Some(Arc::new(SyncKeys::new(&[1u8; 32])));
        let mut s = open_real(&d);
        assert_eq!(
            settle(&mut s, &d, &RealFs, &other).unwrap(),
            Outcome::Migrated(Checkpoint::Discarded)
        );
        let h = s.head();
        assert!(
            [APP_SCOPE, "p:s1", "p:s4"]
                .iter()
                .all(|n| h.scopes[*n].rebase.is_some())
        );
        let link_gen = h.doc.profiles["fourth"].extra[SCOPE_GEN].as_str().unwrap();
        assert!(h.sgens["p:s4"] == link_gen && h.scopes["p:s4"].await_remote == Some(true));
        invariants::after_commit(h).unwrap();
    }

    #[test]
    fn locked_launches_defer_complete_or_stop_cleanly() {
        let _quiet = quiet();
        let d = with_device();
        let before = legacy_names(&d);
        let h = shared(&d, Arc::new(RealFs)).unwrap();
        let res = settle(&mut h.lock(), &d, &RealFs, &|_| None).unwrap();
        assert!(res == Outcome::Deferred && !h.lock().initialized() && is_deferred(&d));
        assert_eq!(legacy_names(&d), before);
        let dev = legacy_doc(&RealFs, &d).and_then(|doc| doc.device_id);
        assert_eq!(dev.as_deref(), Some("DEV"));
        assert!(matches!(
            complete(&h, &d, &RealFs, keys()),
            Ok(Outcome::Migrated(_))
        ));
        assert!(!is_deferred(&d) && has_app_rec(&h.lock(), "pin:t:a"));

        let d = with_device();
        for name in legacy_names(&d) {
            fs::remove_file(d.join(name)).unwrap();
        }
        let h = stop_dir(&d, Some("/tmp/w82-chain"));
        let s = h.lock();
        let fx: Vec<&Effect> = s.head().effects.iter().map(|l| &l.effect).collect();
        let ok = matches!(
            fx.as_slice(),
            [Effect::DeleteChain { device: a, .. }, Effect::ForgetKey { device: b }]
            if a == "DEV" && b == "DEV"
        );
        assert!(s.head().id.generation == 1 && ok, "{fx:?}");
        assert!(!is_deferred(&d) && legacy_names(&d).is_empty() && held(&d).is_empty());

        let d = migrated_device();
        let h = Arc::new(parking_lot::Mutex::new(reopen(&d)));
        let refused = stop_unmigrated(&h, &d, &RealFs, SyncDoc::default(), None);
        assert!(matches!(refused, Err(CommitError::Invalid(_))) && h.lock().head().enabled());

        let d = migrated_device();
        fixture("downgrade-turned-on", &d);
        let mut s = open_real(&d);
        assert_eq!(
            settle(&mut s, &d, &RealFs, &|_| None).unwrap(),
            Outcome::Deferred
        );
        drop(s);
        let cur = current_doc(&RealFs, &d).unwrap().unwrap();
        let stale = read_head_doc(&RealFs, &d).unwrap().unwrap();
        assert!(is_deferred(&d) && cur.device_id.as_deref() == Some("EVE"));
        assert_eq!(stale.device_id.as_deref(), Some("DEV"));
    }

    #[test]
    fn downgrades_and_torn_stubs_migrate_or_repair_cleanly() {
        let _quiet = quiet();
        let d = migrated_device();
        fixture("downgrade-turned-on", &d);
        assert_eq!(migrate(&d), Outcome::Migrated(Checkpoint::Absent));
        let s = reopen(&d);
        let h = s.head();
        assert!(h.id.generation == 2 && h.device.as_deref() == Some("EVE"));
        assert!(has_app_rec(&s, "pin:t:e") && !has_app_rec(&s, "pin:t:a"));
        assert!(forgets(&s) == ["DEV"] && !store_root(&d).join("g1").exists());
        assert!(legacy_aside(&d, 2).join(LEGACY_DOC).exists());
        assert!(legacy_aside(&d, 1).join(LEGACY_STATE).exists());
        owes_rebase_everywhere(&s);
        drop(s);
        assert_eq!(migrate(&d), Outcome::Current);

        let d = migrated_device();
        fixture("downgrade-left-off", &d);
        assert!(migrate(&d) == Outcome::Current && legacy_names(&d).is_empty());
        let s = reopen(&d);
        assert!(s.head().id.generation == 1 && s.head().device.as_deref() == Some("DEV"));

        for mode in ["archive", "no-marker", "hash-named", "older-unreadable"] {
            let d = with_device();
            let orig = doc_bytes(&d);
            migrate(&d);
            let archive = legacy_aside(&d, 1);
            let mut verify = archive.join(LEGACY_DOC);
            let mut unreadable = None;
            match mode {
                "no-marker" => fs::remove_file(store_root(&d).join(MARKER)).unwrap(),
                "hash-named" => {
                    let hashed = archive.join(format!("{LEGACY_DOC}.{}", &hash_hex(&orig)[..12]));
                    fs::rename(&verify, &hashed).unwrap();
                    let mut diff = orig.clone();
                    diff.push(b'\n');
                    fs::write(&verify, &diff).unwrap();
                    verify = hashed;
                }
                "older-unreadable" => {
                    let bad = legacy_aside(&d, 0).join(LEGACY_DOC);
                    fs::create_dir_all(&bad).unwrap();
                    unreadable = Some(bad);
                }
                _ => {}
            }
            write_torn_stub(&d);
            assert_eq!(migrate(&d), Outcome::Current, "{mode}");
            assert_stub(&d);
            assert!(unreadable.map_or_else(|| read_bytes(&verify) == orig, |b| b.is_dir()));
        }

        let d = with_device();
        terabyte_state(&d);
        drop(stop_dir(&d, None));
        write_torn_stub(&d);
        assert!(migrate(&d) == Outcome::Current && !doc_enabled(&d));
        assert_stub(&d);
        assert_eq!(fs::metadata(d.join(LEGACY_STATE)).unwrap().len(), 1 << 40);

        let d = with_device();
        let orig = doc_bytes(&d);
        let blocked = block_aside(&d, 1);
        drop(stop_dir(&d, None));
        fs::remove_file(blocked).unwrap();
        let name = format!("{KEPT_COPY}{}.json", &hash_hex(&orig)[..12]);
        assert_eq!(read_bytes(&d.join(&name)), orig);
        for _ in 0..2 {
            write_torn_stub(&d);
            assert_eq!(migrate(&d), Outcome::Current);
            assert_stub(&d);
        }
    }

    #[test]
    fn failed_move_aside_pauses_counts_and_recovers_with_added_parts_or_stops() {
        let _started = ardia_telemetry::test_client::start(true);
        taken();
        let d = with_device();
        let blocked = block_aside(&d, 1);
        assert!(matches!(settle_real(&d), Err(OpenError::Io(_))) && !is_deferred(&d));
        let c = taken();
        assert!(count_of(&c, MIGRATION_FAILURES) >= Some(1) && count_of(&c, MIGRATIONS) >= Some(1));
        fs::remove_file(&blocked).unwrap();
        assert_eq!(migrate(&d), Outcome::Current);
        assert_stub(&d);
        let s = reopen(&d);
        assert!(s.head().id.generation == 1 && has_app_rec(&s, "pin:t:a"));

        let d = temp_dir();
        assert!(open_migrated(&d).is_ok() && !d.join(LEGACY_DOC).exists());
        assert!(migrate(&d) == Outcome::Current && !d.join(LEGACY_DOC).exists());

        let d = with_device();
        let orig = doc_bytes(&d);
        let blocked = block_aside(&d, 1);
        let h = stop_dir(&d, None);
        assert!(!is_deferred(&d));
        assert_stub(&d);
        let kept: Vec<_> = list_real(&d)
            .into_iter()
            .filter(|n| is_kept_copy(n))
            .map(|n| read_bytes(&d.join(n)))
            .collect();
        assert_eq!(kept, std::slice::from_ref(&orig));
        drop(h);
        fs::remove_file(&blocked).unwrap();
        assert!(migrate(&d) == Outcome::Current && list_real(&d).iter().all(|n| !is_kept_copy(n)));
        let aside = legacy_aside(&d, 1);
        assert!(
            list_real(&aside)
                .iter()
                .any(|n| read_bytes(&aside.join(n)) == orig)
        );
        assert!(!reopen(&d).head().enabled());

        let d = with_device();
        let before = doc_bytes(&d);
        drop(stop_dir(&d, None));
        let mut doc: Value = serde_json::from_slice(&before).unwrap();
        doc["lastSyncedAt"] = json!(1_790_000_123_456_i64);
        fs::write(d.join(LEGACY_DOC), serde_json::to_vec(&doc).unwrap()).unwrap();
        assert!(!is_deferred(&d) && migrate(&d) == Outcome::Current);
        assert!(!reopen(&d).head().enabled());
        assert_stub(&d);

        let d = with_device();
        let blocked = block_aside(&d, 1);
        assert!(settle_real(&d).is_err());
        fs::remove_file(&blocked).unwrap();
        let added = legacy_part(4);
        copy_fixture("replace-part", &added, &d, &added);
        assert!(is_deferred(&d) && matches!(migrate(&d), Outcome::Migrated(_)));
        let s = reopen(&d);
        assert!(has_app_rec(&s, "pin:t:new") && s.head().id.generation == 2);

        let d = migrated_device();
        let part1 = legacy_part(1);
        for name in [LEGACY_DOC, LEGACY_STATE, part1.as_str()] {
            copy_fixture("with-device", name, &d, name);
        }
        assert!(!is_deferred(&d) && migrate(&d) == Outcome::Current);
        assert!(reopen(&d).head().id.generation == 1 && legacy_names(&d).is_empty());
        assert_stub(&d);
    }

    #[test]
    fn newer_malformed_and_unreadable_legacy_files_pause_and_stay_intact() {
        let _quiet = quiet();
        let still = |d: &Path| still_deferred(&RealFs, d);
        let plan_dev = |d: &Path| plan(&RealFs, d, None, &key_for_dev);

        let d = with_device();
        let newer = mutate_legacy_doc(&d, |doc| doc["v"] = json!(DOCUMENT_VERSION + 1));
        let mut s = open_real(&d);
        assert_damaged(settle(&mut s, &d, &RealFs, &key_for_dev));
        assert!(!s.initialized() && doc_bytes(&d) == newer && !legacy_names(&d).is_empty());
        assert!(still(&d).is_err());
        assert_damaged(current_doc(&RealFs, &d));

        let d = migrated_device();
        fs::write(d.join(LEGACY_DOC), &newer).unwrap();
        assert_damaged(current_doc(&RealFs, &d));

        let stub = stub_bytes();
        for bad in [
            br#"{"v":"2"}"#.as_slice(),
            b"[",
            br#"{"v":2,"movedTo":false}"#,
            &stub[..stub.len() / 2],
        ] {
            let d = temp_dir();
            assert!(open_migrated(&d).is_ok());
            let cur = store_root(&d).join(CURRENT);
            let head = read_bytes(&cur);
            fs::write(d.join(LEGACY_DOC), bad).unwrap();
            assert!(open_migrated(&d).is_err() && doc_bytes(&d) == bad && read_bytes(&cur) == head);
        }

        let d = with_device();
        fs::create_dir_all(store_root(&d).join(MARKER)).unwrap();
        assert!(still(&d).is_err() && plan(&RealFs, &d, None, &|_| None).is_err());

        let d = with_device();
        let root = store_root(&d);
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join(MARKER),
            br#"{"v":1,"generation":1,"legacyInput":[]}"#,
        )
        .unwrap();
        assert!(plan_dev(&d).is_err() && still(&d).is_err());

        let d = with_device();
        assert_eq!(still(&d).ok(), Some(true));
        let doc_path = d.join(LEGACY_DOC);
        fs::remove_file(&doc_path).unwrap();
        fs::create_dir(&doc_path).unwrap();
        assert!(still(&d).is_err() && !is_deferred(&d));

        for types in [None, Some(Value::Null)] {
            let d = with_device();
            mutate_legacy_doc(&d, |doc| {
                let obj = doc.as_object_mut().unwrap();
                obj.remove("types");
                if let Some(val) = types {
                    obj.insert("types".into(), val);
                }
            });
            assert!(matches!(plan_dev(&d), Ok(Plan::Migrate(_))));
        }
    }

    #[test]
    fn committed_stops_and_weak_flushes_respect_durability_and_cleanup_failures() {
        let _started = ardia_telemetry::test_client::start(true);
        taken();
        let d = with_device();
        let (h, stopped) = stop_on(&cleanup_fails(&d, false), &d, None);
        let head = stopped.unwrap();
        assert!(!is_stub(&doc_bytes(&d)));
        let doc = SyncDoc {
            folder: Some("/tmp/w82-another-folder".into()),
            ..SyncDoc::default()
        };
        let t = Txn {
            doc: Some(doc),
            ..Txn::default()
        };
        assert!(h.lock().commit(head, t).is_ok());
        assert!(!h.lock().head().doc.extra.contains_key(LEGACY_STOPPED));
        drop(h);
        assert!(!is_deferred(&d) && !doc_enabled(&d) && migrate(&d) == Outcome::Current);
        let s = reopen(&d);
        let folder = s.head().doc.folder.as_deref();
        assert!(!s.head().enabled() && folder == Some("/tmp/w82-another-folder"));
        assert_stub(&d);

        let d = with_device();
        let (h, stopped) = stop_on(&cleanup_fails(&d, true), &d, None);
        {
            let s = h.lock();
            assert!(stopped.ok() == Some(s.head().id) && !s.head().enabled());
            assert!(s.head().doc.extra.contains_key(LEGACY_STOPPED));
        }
        drop(h);
        let unrec = count_of(&taken(), STOPS_UNRECORDED_BESIDE_OLD_FILES);
        assert!(!is_deferred(&d) && unrec == Some(1));

        let d = with_device();
        let (h, stopped) = stop_on(&cleanup_fails(&d, false), &d, None);
        stopped.unwrap();
        drop(h);
        let part = d.join(legacy_part(1));
        fs::remove_file(&part).unwrap();
        fs::create_dir(&part).unwrap();
        assert!(RealFs.read(&part).is_err() && !is_deferred(&d) && !doc_enabled(&d));

        let d = with_device();
        let weak = TestFs::weak_after_current(&d);
        let h = shared(&d, weak.clone()).unwrap();
        let stopped = stop_unmigrated(&h, &d, weak.as_ref(), turned_off(&d), None);
        assert!(matches!(stopped, Err(CommitError::Unsynced(_))) && !h.lock().head().enabled());
        drop(h);
        assert!(!doc_enabled(&d) && !is_stub(&doc_bytes(&d)) && d.join(LEGACY_STATE).exists());

        let d = with_device();
        let before = legacy_names(&d);
        let weak = TestFs::weak_after_current(&d);
        let mut s = SyncStore::open(&d, weak.clone()).unwrap();
        let res = settle(&mut s, &d, weak.as_ref(), &key_for_dev).unwrap();
        assert!(matches!(res, Outcome::Migrated(_)) && s.head().enabled());
        drop(s);
        assert!(!is_stub(&doc_bytes(&d)) && legacy_names(&d) == before);
        let mut again = SyncStore::open(&d, weak.clone()).unwrap();
        let res = settle(&mut again, &d, weak.as_ref(), &key_for_dev).unwrap();
        drop(again);
        assert!(res == Outcome::Current && legacy_names(&d) == before);
        assert!(migrate(&d) == Outcome::Current && legacy_names(&d).is_empty());

        let d = with_device();
        let before = legacy_names(&d);
        let weak = TestFs {
            weak_dir: Some(d.to_path_buf()),
            ..Default::default()
        };
        let res = settle(&mut open_real(&d), &d, &weak, &key_for_dev);
        assert!(matches!(res, Ok(Outcome::Migrated(_))) && legacy_names(&d) == before);
        assert!(migrate(&d) == Outcome::Current && legacy_names(&d).is_empty());
    }

    #[test]
    fn a_crash_at_every_step_of_a_stop_never_turns_sync_back_on_against_its_own_cleanup() {
        let _quiet = quiet();
        let root = Path::new(ROOT);
        let base = image_of(|dir| fixture("with-device", dir));
        let rewrite = |img: &Image| -> Option<Image> {
            let p = root.join(LEGACY_DOC);
            let b = img.files.get(&p)?;
            if !matches!(parse_legacy_doc(b), LegacyDoc::Doc(_)) {
                return None;
            }
            let mut doc: Value = serde_json::from_slice(b).ok()?;
            doc["lastSyncedAt"] = json!(1_790_000_123_456_i64);
            let mut files = img.files.clone();
            files.insert(p, serde_json::to_vec(&doc).ok()?);
            Some(Image {
                files,
                dirs: img.dirs.clone(),
            })
        };
        let stop = |f: &Arc<RecordingFs>| {
            let s = SyncStore::open(root, f.clone()).map_err(|p| CommitError::Io(p.to_string()))?;
            let h = Arc::new(parking_lot::Mutex::new(s));
            let Some(mut off) = legacy_doc(f.as_ref(), root) else {
                return Err(CommitError::Io("crashed before stop".into()));
            };
            off.enabled = false;
            stop_unmigrated(&h, root, f.as_ref(), off, None)
        };
        let clean = fs_from(&base, Recorder::default());
        stop(&clean).unwrap();
        let total = clean.recorder.boundaries();
        let mut checked = 0;
        for k in 0..total {
            let crashed = crashed_fs(&base, k);
            let _ = stop(&crashed);
            for variant in crashed.variants() {
                let img = crashed.image(variant);
                let rw = rewrite(&img);
                let pair = std::iter::once((img, "as left")).chain(rw.map(|i| (i, "rewritten")));
                for (image, how) in pair {
                    let at = format!("crash {k}/{total}, {variant:?}, {how}");
                    let rel = fs_from(&image, Recorder::default());
                    let stopped = read_head_doc(rel.as_ref(), root)
                        .ok()
                        .flatten()
                        .is_some_and(|doc| doc.extra.contains_key(LEGACY_STOPPED));
                    if settle_on(&rel).is_err() {
                        assert_eq!(variant, Variant::TornLast, "{at}");
                        continue;
                    }
                    let s = reopen_on(&rel);
                    let h = s.head();
                    let forgetting = forgets(&s).iter().any(|dev| dev == "DEV");
                    assert!(
                        !(h.enabled() && h.device.as_deref() == Some("DEV") && forgetting),
                        "{at}"
                    );
                    if stopped {
                        assert!(!h.enabled() && !deferred(rel.as_ref(), root), "{at}");
                    }
                    invariants::after_commit(h).unwrap();
                    checked += 1;
                }
            }
        }
        assert!(checked >= 10, "{checked}");
    }

    #[test]
    fn every_recorded_crash_under_a_weak_data_dir_flush_and_real_fs_cut_converges() {
        let _quiet = quiet();
        let root = Path::new(ROOT);
        let base = image_of(|dir| fixture("with-device", dir));
        let (oracle, total) = CrashOracle::new(&base);
        let mut checked = 0;
        for k in 0..total + 4 {
            let crashed = crashed_fs(&base, k);
            let weak = TestFs {
                inner: Some(crashed.clone()),
                weak_dir: Some(root.to_path_buf()),
                ..Default::default()
            };
            if let Ok(mut s) = SyncStore::open(root, crashed.clone()) {
                let _ = settle(&mut s, root, &weak, &key_for_dev);
            }
            checked += oracle.check(&crashed, &format!("weak {k}"), false, Some(2));
        }
        assert!(checked >= 10, "{checked}");

        let mut cuts = 0;
        for k in 0.. {
            let d = with_device();
            let cut = Arc::new(TestFs {
                budget: Some(AtomicI64::new(k)),
                ..Default::default()
            });
            let ok = SyncStore::open(&d, cut.clone())
                .ok()
                .and_then(|mut s| settle(&mut s, &d, cut.as_ref(), &key_for_dev).ok())
                .is_some();
            if ok && cut.budget.as_ref().unwrap().load(Ordering::SeqCst) >= 0 {
                break;
            }
            cuts += 1;
            assert!(
                matches!(migrate(&d), Outcome::Migrated(_) | Outcome::Current),
                "cut {k}"
            );
            assert_eq!(summary(&reopen(&d)), oracle.reference, "cut {k}");
            assert_stub(&d);
            assert!(legacy_names(&d).is_empty());
        }
        assert!(cuts >= 10, "{cuts}");
    }

    #[test]
    fn every_recorded_crash_and_failure_in_migrations_re_upgrades_and_leftovers_converges() {
        let _quiet = quiet();
        for shape in [
            "with-device",
            "main-deviceless",
            "main-deviceless-local",
            "foreign-deviceless",
            "disabled",
        ] {
            assert!(
                recorded_crashes(image_of(|dir| fixture(shape, dir))) >= 10,
                "{shape}"
            );
        }
        let re_upgrade = image_of(|dir| {
            fixture("with-device", dir);
            migrate(dir);
            fixture("downgrade-turned-on", dir);
        });
        assert!(recorded_crashes(re_upgrade) >= 10);
        let from = Path::new(FIXTURES).join("with-device");
        let leftovers = image_of(|dir| {
            fixture("with-device", dir);
            migrate(dir);
            fs::remove_file(dir.join(LEGACY_DOC)).unwrap();
            for name in list_real(&from) {
                if is_legacy_part(&name) || name == LEGACY_STATE {
                    let mut bytes = read_bytes(&from.join(&name));
                    bytes.push(0x5a);
                    fs::write(dir.join(&name), bytes).unwrap();
                }
            }
        });
        assert!(recorded_crashes(leftovers) >= 10);
    }

    #[test]
    fn oversized_legacy_states_and_journals_are_refused_or_stopped_without_reading() {
        let _started = ardia_telemetry::test_client::start(true);

        taken();
        let (d, state, before, doc) = setup_terabyte("with-device");
        let clock = std::time::Instant::now();
        assert_damaged(settle_real(&d));
        assert!(clock.elapsed() < std::time::Duration::from_secs(30));
        assert!(identity(&state) == before && doc_bytes(&d) == doc);
        assert!(!legacy_aside(&d, 1).exists() && is_deferred(&d));
        let c = taken();
        assert!(
            count_of(&c, MIGRATION_OVERSIZED) == Some(1)
                && count_of(&c, MIGRATION_FAILURES) >= Some(1)
        );
        assert!(open_migrated(&d).is_err());

        taken();
        let d = with_device();
        for n in 4..9 {
            let f = fs::File::create(d.join(legacy_part(n))).unwrap();
            f.set_len(MAX_LEGACY_JOURNAL / 4).unwrap();
        }
        assert!(oversized_legacy(&RealFs, &d).is_some_and(|o| o.contains("journal")));
        let f = TestFs::reads();
        let clock = std::time::Instant::now();
        assert_damaged(settle(&mut open_real(&d), &d, &f, &key_for_dev));
        let log = f.log.as_ref().unwrap().lock();
        let read_j = log
            .iter()
            .filter_map(|e| e.strip_prefix("read "))
            .any(|n| n == LEGACY_JOURNAL || is_legacy_part(n));
        assert!(!read_j && clock.elapsed() < std::time::Duration::from_secs(30));
        assert!(is_deferred(&d) && count_of(&taken(), MIGRATION_OVERSIZED) == Some(1));

        taken();
        let (d, state, before, doc) = setup_terabyte("disabled");
        let mut s = open_real(&d);
        let res = settle(&mut s, &d, &RealFs, &key_for_dev);
        assert!(matches!(res, Ok(Outcome::Migrated(_))) && !s.head().doc.enabled);
        drop(s);
        assert!(
            identity(&state) == before && doc_bytes(&d) == doc && !legacy_aside(&d, 1).exists()
        );
        assert!(count_of(&taken(), MIGRATION_OVERSIZED) == Some(1) && open_migrated(&d).is_ok());
        assert!(!is_deferred(&d) && identity(&state) == before);

        taken();
        let (d, state, before, _) = setup_terabyte("with-device");
        assert!(open_migrated(&d).is_err());
        drop(stop_dir(&d, None));
        assert!(identity(&state) == before && is_stub(&doc_bytes(&d)) && !is_deferred(&d));
        let re = open_migrated(&d).unwrap();
        {
            let guard = re.lock();
            assert!(!guard.head().doc.enabled && forgets(&guard).is_empty());
        }
        drop(re);
        let c = taken();
        assert!(identity(&state) == before && count_of(&c, MIGRATION_OVERSIZED) >= Some(1));
        assert_eq!(count_of(&c, LEGACY_KEYS_HELD), Some(1));
    }

    #[test]
    fn legacy_journal_parts_fold_one_at_a_time_and_respect_numbering_and_gaps() {
        let _started = ardia_telemetry::test_client::start(true);
        type LegacyJournalCase<'a> = (&'a [(&'a str, &'a [u8])], &'a [&'a str]);
        let cases: &[LegacyJournalCase<'_>] = &[
            (
                &[
                    (LEGACY_STATE, b"s"),
                    (LEGACY_JOURNAL, b"j"),
                    ("sync-journal-0.nns", b"z"),
                    ("sync-journal-1.nns", b"a"),
                    ("sync-journal-2.nns", b"b"),
                    ("sync-journal-4.nns", b"d"),
                    ("sync-journal-01.nns", b"e"),
                    ("sync-journal-4.nns.0123456789ab", b"f"),
                    ("sync-legacy-0123456789ab.json", b"{}"),
                ],
                &[
                    "sync-journal-0.nns",
                    "sync-journal-01.nns",
                    "sync-journal-4.nns",
                    "sync-journal-4.nns.0123456789ab",
                ],
            ),
            (
                &[("sync-journal-1.nns", b"a"), ("sync-journal-2.nns", b"b")],
                &[],
            ),
            (&[("sync-journal-2.nns", b"b")], &["sync-journal-2.nns"]),
            (
                &[
                    ("sync-journal-1.nns", b"a"),
                    ("sync-journal-2.nns", b""),
                    ("sync-journal-3.nns", b"c"),
                    ("sync-journal-4.nns", b""),
                ],
                &["sync-journal-3.nns"],
            ),
        ];
        for &(files, want) in cases {
            let d = temp_dir();
            for &(name, bytes) in files {
                fs::write(d.join(name), bytes).unwrap();
            }
            assert_eq!(unread_parts(&RealFs, &d).unwrap(), want);
        }

        let d = with_device();
        let f = TestFs::reads();
        each_part(&f, &d, &keys(), |_| {
            f.log.as_ref().unwrap().lock().push("fold".into())
        })
        .unwrap();
        let mut want = vec!["fold".to_owned()];
        for n in 1..4 {
            want.push(format!("read {}", legacy_part(n)));
            want.push("fold".into());
        }
        assert_eq!(*f.log.as_ref().unwrap().lock(), want);

        taken();
        let d = with_device();
        let skipped = part_after_a_gap(&d);
        let orig = read_bytes(&d.join(&skipped));
        assert!(matches!(migrate(&d), Outcome::Migrated(_)));
        assert!(legacy_names(&d) == [skipped.clone()] && read_bytes(&d.join(&skipped)) == orig);
        let aside = legacy_aside(&d, 1);
        let folded_ok = (1..4).all(|n| aside.join(legacy_part(n)).exists());
        assert!(
            folded_ok && !aside.join(&skipped).exists() && !has_app_rec(&reopen(&d), "pin:t:new")
        );
        assert_eq!(count_of(&taken(), LEGACY_PARTS_LEFT), Some(1));
        assert!(
            migrate(&d) == Outcome::Current
                && compact_head(&mut reopen(&d)).generation > 1
                && !aside.exists()
        );
        assert!(legacy_names(&d) == [skipped.clone()] && read_bytes(&d.join(&skipped)) == orig);
        assert!(migrate(&d) == Outcome::Current && read_bytes(&d.join(&skipped)) == orig);
    }

    #[test]
    fn waiting_legacy_doc_edits_and_deferred_tab_closes_preserve_unknown_and_concurrent_data() {
        let _quiet = quiet();
        let wait_doc = |d: &Path| waiting_legacy_doc(&RealFs, d).unwrap();
        let d = with_device();
        let raw = mutate_legacy_doc(&d, |doc| {
            doc["types"] = json!({"history": false, "future": "a value from a newer build"});
            doc["profiles"]["broken"] = json!(5);
        });
        let doc: Value = serde_json::from_slice(&raw).unwrap();
        let before = wait_doc(&d);
        let mut after = before.clone();
        after.types.insert("tabs".into(), false);
        patch_legacy_doc(&RealFs, &d, &before, &after).unwrap();
        let saved: Value = serde_json::from_slice(&doc_bytes(&d)).unwrap();
        let (st, dt) = (&saved["types"], &doc["types"]);
        assert!(st["history"] == json!(false) && st["tabs"] == json!(false));
        assert!(st["future"] == dt["future"] && saved["profiles"] == doc["profiles"]);
        assert_eq!(saved["deviceId"], doc["deviceId"]);
        let bt = wait_doc(&d).types;
        assert!(bt.get("tabs") == Some(&false) && bt.get("history") == Some(&false));
        assert!(matches!(
            plan(&RealFs, &d, None, &key_for_dev),
            Ok(Plan::Locked)
        ));

        let with = |v| {
            let mut doc = SyncDoc::default();
            doc.extra.insert("tabCloses".into(), v);
            doc
        };
        let a = with(json!({"p:1":["sent", "old"]}));
        let b = with(json!({"p:1":["old", "mine"]}));
        let c = with(json!({"p:1":["sent", "old", "another writer"]}));
        let want1 = json!({"p:1":["old", "another writer", "mine"]});
        assert_eq!(replay_tab_closes(&a, &b, &c).unwrap(), Some(want1));
        let (base, local) = (with(json!({"p:1":["sent"]})), SyncDoc::default());
        let mig = with(json!({"p:1":["sent", "concurrent"], "p:2":["other"]}));
        let want2 = json!({"p:1":["concurrent"], "p:2":["other"]});
        assert_eq!(
            replay_tab_closes(&base, &local, &mig).unwrap(),
            Some(want2.clone())
        );
        assert_eq!(replay_tab_closes(&base, &local, &base).unwrap(), None);
        let d = temp_dir();
        let bytes = serde_json::to_vec(&mig.to_value()).unwrap();
        fs::write(d.join(LEGACY_DOC), bytes).unwrap();
        patch_legacy_doc(&RealFs, &d, &base, &local).unwrap();
        assert_eq!(wait_doc(&d).extra["tabCloses"], want2);
    }

    #[test]
    fn held_keys_wait_for_discard_across_oversized_gapped_empty_and_deferred_stops() {
        let _started = ardia_telemetry::test_client::start(true);

        let d = stalled_terabyte();
        let h = stop_dir(&d, Some("/tmp/w120d-chain"));
        {
            let s = h.lock();
            assert!(!s.head().enabled() && forgets(&s).is_empty() && has_delete_chain(&s, "DEV"));
            assert_eq!(held(&d), ["DEV"]);
        }
        drop(h);
        let parts = legacy_names(&d);
        assert!(parts.contains(&LEGACY_STATE.to_owned()) && parts.len() >= 4);
        let again = open_migrated(&d).unwrap();
        assert!(forgets(&again.lock()).is_empty() && held(&d) == ["DEV"]);
        drop(again);
        assert_eq!(legacy_names(&d), parts);
        copy_fixture("with-device", LEGACY_STATE, &d, LEGACY_STATE);
        assert!(migrate(&d) == Outcome::Current && legacy_names(&d).is_empty());
        let s = reopen(&d);
        assert!(forgets(&s).is_empty() && !s.head().enabled() && held(&d) == ["DEV"]);
        let aside = legacy_aside(&d, s.head().id.generation);
        assert!(aside.join(LEGACY_STATE).exists());
        invariants::after_commit(s.head()).unwrap();
        drop(s);
        let id = reopen(&d).head().id;
        assert!(migrate(&d) == Outcome::Current && reopen(&d).head().id == id);

        taken();
        let d = stalled_terabyte();
        let w = shared(&d, Arc::new(RealFs)).unwrap();
        let disc = || discard_held_legacy(&w, &d, &RealFs).unwrap();
        assert!(disc().is_none() && is_deferred(&d) && RealFs.exists(&d.join(LEGACY_STATE)));
        stop_unmigrated(&w, &d, &RealFs, turned_off(&d), None).unwrap();
        assert!(forgets(&w.lock()).is_empty());
        assert!(disc().is_some());
        assert!(legacy_names(&d).is_empty() && held(&d).is_empty());
        assert_eq!(forgets(&w.lock()), ["DEV"]);
        assert!(disc().is_none());
        drop(w);
        assert!(count_of(&taken(), LEGACY_DISCARDS) == Some(1) && !reopen(&d).head().enabled());

        for after_move in [false, true] {
            taken();
            let d = with_device();
            let skipped = part_after_a_gap(&d);
            if after_move {
                assert!(matches!(migrate(&d), Outcome::Migrated(_)));
                let s = reopen_stopped(&d, Some("/tmp/w120e-chain"));
                assert!(forgets(&s).is_empty() && has_delete_chain(&s, "DEV"));
                drop(s);
                assert_eq!(count_of(&taken(), LEGACY_KEYS_HELD), Some(1));
            } else {
                let h = stop_dir(&d, None);
                assert!(legacy_names(&d) == [skipped.clone()] && forgets(&h.lock()).is_empty());
            }
            assert_held_until_discarded(&d, &[skipped]);
        }

        let d = with_device();
        assert!(matches!(migrate(&d), Outcome::Migrated(_)));
        let s = reopen_stopped(&d, None);
        assert!(forgets(&s) == ["DEV"] && held(&d).is_empty());

        taken();
        let d = temp_dir();
        let (aside, unread) = older_retirement_past_an_empty_part(&d);
        assert!(compact_head(&mut reopen(&d)).generation > 1);
        assert_eq!(fs::read(aside.join(legacy_part(3))).ok(), Some(unread));
        assert_eq!(count_of(&taken(), LEGACY_PARTS_LEFT), Some(1));

        let d = temp_dir();
        let (aside, _) = older_retirement_past_an_empty_part(&d);
        assert!(forgets(&reopen_stopped(&d, None)).is_empty());
        assert_held_until_discarded(&d, &[]);
        assert!(!aside.join(legacy_part(3)).exists());
        compact_head(&mut reopen(&d));
        assert!(!aside.exists());

        let d = with_device();
        let h = stop_dir(&d, None);
        assert!(legacy_names(&d).is_empty() && forgets(&h.lock()).is_empty());
        assert!(held(&d) == ["DEV"] && !has_forget(&run_chains(&mut h.lock(), false, false)));
        discard_held_legacy(&h, &d, &RealFs).unwrap();
        assert_eq!(forgets(&h.lock()), ["DEV"]);
    }

    #[test]
    fn forgetting_keys_waits_for_chain_deletion_and_released_holds() {
        let _quiet = quiet();
        let d = with_device();
        for name in legacy_names(&d) {
            fs::remove_file(d.join(name)).unwrap();
        }
        let chain = "/tmp/w120e-unreachable-chain";
        let h = stop_dir(&d, Some(chain));
        assert!(legacy_names(&d).is_empty() && forgets(&h.lock()) == ["DEV"]);
        assert!(!has_forget(&run_chains(&mut h.lock(), false, false)));
        h.lock().flush_acks().unwrap();
        drop(h);
        let mut s = reopen(&d);
        let del = Effect::DeleteChain {
            folder: chain.into(),
            device: "DEV".into(),
        };
        let fkey = Effect::ForgetKey {
            device: "DEV".into(),
        };
        assert_eq!(run_chains(&mut s, false, true), std::slice::from_ref(&del));
        assert_eq!(run_chains(&mut s, true, true), [del, fkey.clone()]);

        let d = migrated_device();
        let mut s = reopen(&d);
        hold_key(&RealFs, &d, "DEV").unwrap();
        copy_fixture("with-device", LEGACY_STATE, &d, LEGACY_STATE);
        let (base, setup) = (s.head().id, s.head().setup.clone());
        let t = Txn {
            setup,
            effects: vec![fkey],
            ..Txn::default()
        };
        s.commit(base, t).unwrap();
        assert!(!has_forget(&run_chains(&mut s, false, false)) && forgets(&s) == ["DEV"]);
        fs::remove_file(d.join(LEGACY_STATE)).unwrap();
        fs::remove_file(store_root(&d).join(KEYS_HELD)).unwrap();
        assert!(has_forget(&run_chains(&mut s, false, false)));
    }

    #[cfg(unix)]
    #[test]
    fn discarding_never_follows_a_linked_legacy_copy() {
        let _quiet = quiet();
        let d = migrated_device();
        let elsewhere = temp_dir();
        let theirs = elsewhere.join(legacy_part(3));
        fs::write(&theirs, b"not ours").unwrap();
        std::os::unix::fs::symlink(&*elsewhere, legacy_aside(&d, 7)).unwrap();
        hold_key(&RealFs, &d, "DEV").unwrap();
        let _ = discard_held_legacy(&shared(&d, Arc::new(RealFs)).unwrap(), &d, &RealFs);
        assert!(theirs.exists() && read_bytes(&theirs) == b"not ours");
    }

    #[test]
    fn files_a_wrong_phrase_could_not_open_stay_unread_and_survive_compaction() {
        let _quiet = quiet();
        let d = with_device();
        let wrong = Arc::new(SyncKeys::new(&[1u8; 32]));
        let other = move |_: &str| Some(wrong.clone());
        let mut s = open_real(&d);
        let res = settle(&mut s, &d, &RealFs, &other).unwrap();
        assert_eq!(res, Outcome::Migrated(Checkpoint::Discarded));
        let aside = legacy_aside(&d, s.head().id.generation);
        assert!(aside.join(LEGACY_STATE).exists());
        assert!(folded_in(&RealFs, &aside).unwrap_or_default().is_empty());
        assert!(holds_unread_parts(&RealFs, &aside) && sealed_legacy_left(&RealFs, &d));
        compact_head(&mut s);
        drop(s);
        assert!(aside.join(LEGACY_STATE).exists());
    }
}
