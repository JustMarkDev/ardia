use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, Instant};

use ardia_state::sync_engine::sync_core::SyncKeys;
use serde_json::{Map, Value};

use crate::{CYCLE_MS, FOLDER_WATCH_DEBOUNCE_MS};

const LEGACY_PREFIX: &str = "pw:";
const LEGACY_MARKER: &[u8] = b"\"pw:";

pub(crate) const MOST_CHANGED: usize = 20_000;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NextWake {
    #[default]
    None,
    Immediate,
}

#[derive(Default)]
pub(crate) struct Changed {
    pub(crate) paths: HashSet<String>,
    pub(crate) unnamed: bool,
}

impl Changed {
    pub(crate) fn add(&mut self, paths: &[String]) {
        self.paths.extend(paths.iter().cloned());
        if paths.is_empty() || self.paths.len() > MOST_CHANGED {
            self.unnamed = true;
            self.paths.clear();
        }
    }
}

pub(crate) enum NextStep {
    Cycle,
    LookAtFolder(Changed),
    Wait(Option<Instant>),
}

#[derive(Default)]
pub(crate) struct Schedule {
    pub(crate) due: Option<Instant>,
    pub(crate) next_wake: NextWake,
    pub(crate) force_passwords: bool,
    pub(crate) stop: bool,
    pub(crate) running: bool,
    look_due: Option<Instant>,
    changed: Changed,
}

impl Schedule {
    pub(crate) fn next_step(&mut self, now: Instant) -> NextStep {
        if self.due.is_some_and(|due| due <= now) {
            return NextStep::Cycle;
        }
        if self.look_due.is_some_and(|due| due <= now) {
            return NextStep::LookAtFolder(self.take_changed());
        }
        NextStep::Wait(self.due.into_iter().chain(self.look_due).min())
    }

    fn take_changed(&mut self) -> Changed {
        self.look_due = None;
        std::mem::take(&mut self.changed)
    }

    pub(crate) fn begin_run(&mut self) -> (bool, Changed) {
        self.due = None;
        self.next_wake = NextWake::None;
        self.running = true;
        (
            std::mem::take(&mut self.force_passwords),
            self.take_changed(),
        )
    }

    pub(crate) fn forget_wakes(&mut self) {
        self.due = None;
        self.next_wake = NextWake::None;
        self.take_changed();
    }

    pub(crate) fn finish_run(&mut self, enabled: bool, now: Instant, schedule_default: bool) {
        self.running = false;
        let next_wake = std::mem::take(&mut self.next_wake);
        if !enabled || self.stop {
            self.take_changed();
            return;
        }
        if self.look_due.is_some() {
            self.look_due = Some(now + Duration::from_millis(FOLDER_WATCH_DEBOUNCE_MS));
        }
        let next_due = match next_wake {
            NextWake::Immediate => Some(now),
            NextWake::None => (schedule_default && self.due.is_none())
                .then(|| now + Duration::from_millis(CYCLE_MS)),
        };
        if let Some(due) = next_due {
            self.due = Some(self.due.map_or(due, |known| known.min(due)));
        }
    }

    pub(crate) fn note_folder_changed(&mut self, now: Instant, paths: &[String]) -> bool {
        if self.stop {
            return false;
        }
        self.changed.add(paths);
        let due = now + Duration::from_millis(FOLDER_WATCH_DEBOUNCE_MS);
        self.look_due = Some(self.look_due.map_or(due, |known| known.min(due)));
        true
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    let Some((&first, rest)) = needle.split_first() else {
        return true;
    };
    if haystack.len() < needle.len() {
        return false;
    }
    let last = haystack.len() - needle.len();
    let mut index = 0;
    while index <= last {
        if haystack[index] == first && haystack[index + 1..index + needle.len()] == *rest {
            return true;
        }
        index += 1;
    }
    false
}

pub fn hide_legacy_passwords(json: &[u8], keys: &SyncKeys) -> Option<String> {
    if !contains(json, LEGACY_MARKER) {
        return Some(match std::str::from_utf8(json) {
            Ok(text) => text.to_owned(),
            Err(_) => String::from_utf8_lossy(json).into_owned(),
        });
    }
    rewrite(json, keys, true).ok()
}

pub fn restore_legacy_passwords(json: &[u8], keys: &SyncKeys) -> Result<Vec<u8>, String> {
    if !contains(json, LEGACY_MARKER) {
        return Ok(json.to_vec());
    }
    rewrite(json, keys, false).map(String::into_bytes)
}

fn without_lone_surrogates(json: &[u8]) -> Vec<u8> {
    let unit = |i: usize| -> Option<u32> {
        if i + 5 < json.len() && json[i] == b'\\' && json[i + 1] == b'u' {
            u32::from_str_radix(std::str::from_utf8(&json[i + 2..i + 6]).ok()?, 16).ok()
        } else {
            None
        }
    };
    let mut out = Vec::with_capacity(json.len());
    let mut i = 0;
    while i < json.len() {
        if json[i] != b'\\' || i + 1 >= json.len() {
            out.push(json[i]);
            i += 1;
            continue;
        }
        match unit(i) {
            Some(value) if (0xD800..=0xDFFF).contains(&value) => {
                if value <= 0xDBFF
                    && unit(i + 6).is_some_and(|next| (0xDC00..=0xDFFF).contains(&next))
                {
                    out.extend_from_slice(&json[i..i + 12]);
                    i += 12;
                } else {
                    out.extend_from_slice(b"\\ufffd");
                    i += 6;
                }
            }
            _ => {
                out.extend_from_slice(&json[i..i + 2]);
                i += 2;
            }
        }
    }
    out
}

fn rewrite(json: &[u8], keys: &SyncKeys, hiding: bool) -> Result<String, String> {
    let tree: Value = serde_json::from_slice(json)
        .or_else(|_| serde_json::from_slice(&without_lone_surrogates(json)))
        .map_err(|e| e.to_string())?;
    let walked = walk(tree, keys, hiding)?;
    serde_json::to_string(&walked).map_err(|e| e.to_string())
}

fn walk(node: Value, keys: &SyncKeys, hiding: bool) -> Result<Value, String> {
    match node {
        Value::Array(list) => list
            .into_iter()
            .map(|v| walk(v, keys, hiding))
            .collect::<Result<Vec<_>, _>>()
            .map(Value::Array),
        Value::Object(mut object) => {
            let legacy_op = object
                .get("k")
                .and_then(Value::as_str)
                .is_some_and(|k| k.starts_with(LEGACY_PREFIX))
                && object.contains_key("v");
            if legacy_op {
                let value = object.remove("v").unwrap_or(Value::Null);
                object.insert("v".into(), password(value, keys, hiding)?);
                return Ok(Value::Object(object));
            }
            let mut out = Map::new();
            for (key, value) in object {
                if !key.starts_with(LEGACY_PREFIX) {
                    out.insert(key, walk(value, keys, hiding)?);
                } else if value.is_string() {
                    continue;
                } else if let Value::Object(mut record) = value {
                    if let Some(inner) = record.remove("v") {
                        record.insert("v".into(), password(inner, keys, hiding)?);
                    }
                    out.insert(key, Value::Object(record));
                } else {
                    out.insert(key, value);
                }
            }
            Ok(Value::Object(out))
        }
        other => Ok(other),
    }
}

fn password(value: Value, keys: &SyncKeys, hiding: bool) -> Result<Value, String> {
    let Value::Object(mut login) = value else {
        return Ok(value);
    };
    let (Some(origin), Some(username)) = (
        login.get("o").and_then(Value::as_str).map(str::to_owned),
        login.get("u").and_then(Value::as_str).map(str::to_owned),
    ) else {
        return Ok(Value::Object(login));
    };
    if hiding {
        if let Some(plain) = login
            .get("p")
            .and_then(Value::as_str)
            .map(|p| zeroize::Zeroizing::new(p.to_owned()))
        {
            login.remove("p");
            let sealed = keys
                .seal_password(&plain, &origin, &username)
                .map_err(|e| e.code().to_owned())?;
            login.insert("s".into(), Value::String(sealed));
        }
    } else if let Some(sealed) = login.get("s").and_then(Value::as_str).map(str::to_owned) {
        login.remove("s");
        let plain = keys
            .open_password(&sealed, &origin, &username)
            .map_err(|e| e.code().to_owned())?;
        login.insert("p".into(), Value::String(plain.to_string()));
    }
    Ok(Value::Object(login))
}

pub(crate) fn map_parallel_until<T, R, F, P>(
    items: &[T],
    threshold: usize,
    max_workers: usize,
    f: F,
    stop_on: P,
) -> Vec<R>
where
    T: Sync,
    R: Send,
    F: Fn(&T) -> R + Sync,
    P: Fn(&R) -> bool + Sync,
{
    if max_workers < 2 || items.len() < threshold.max(2) {
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            let outcome = f(item);
            let stop = stop_on(&outcome);
            out.push(outcome);
            if stop {
                break;
            }
        }
        return out;
    }
    let workers = std::thread::available_parallelism()
        .map_or(2, usize::from)
        .clamp(2, max_workers)
        .min(items.len());
    let chunk_size = items.len().div_ceil(workers);
    let cancelled = std::sync::atomic::AtomicBool::new(false);
    let mut merged = Vec::with_capacity(items.len());
    std::thread::scope(|scope| {
        let handles: Vec<_> = items
            .chunks(chunk_size)
            .map(|chunk| {
                let f_ref = &f;
                let stop_ref = &stop_on;
                let cancel_ref = &cancelled;
                scope.spawn(move || {
                    let mut part = Vec::with_capacity(chunk.len());
                    for item in chunk {
                        if cancel_ref.load(std::sync::atomic::Ordering::Relaxed) {
                            break;
                        }
                        let outcome = f_ref(item);
                        let stop = stop_ref(&outcome);
                        part.push(outcome);
                        if stop {
                            cancel_ref.store(true, std::sync::atomic::Ordering::Relaxed);
                            break;
                        }
                    }
                    part
                })
            })
            .collect();
        let mut panic_payload = None;
        for handle in handles {
            match handle.join() {
                Ok(part) => merged.extend(part),
                Err(payload) => {
                    if panic_payload.is_none() {
                        panic_payload = Some(payload);
                    }
                }
            }
        }
        if let Some(payload) = panic_payload {
            std::panic::resume_unwind(payload);
        }
    });
    merged
}

pub(crate) fn only_known_vault_paths(scopes: &crate::store::Scopes, paths: &[String]) -> bool {
    !paths.is_empty()
        && paths.iter().all(|path| {
            let parsed = Path::new(path);
            if parsed.components().any(|part| {
                part.as_os_str()
                    .to_str()
                    .is_some_and(|s| s.starts_with(".ardia-sync-staging-"))
            }) {
                return true;
            }
            let Some(name) = parsed.file_name().and_then(|n| n.to_str()) else {
                return false;
            };
            let Some(id) = name.strip_suffix(".nns") else {
                return false;
            };
            scopes.values().any(|scope| scope.files.contains_key(id))
        })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::{map_parallel_until, only_known_vault_paths};

    #[test]
    fn vault_paths_and_parallel_map_behave_as_expected() {
        let mut scopes = crate::store::Scopes::new();
        let mut state = ardia_state::sync_engine::scope::ScopeState::default();
        state.files.insert(
            "ownfile123".into(),
            ardia_state::sync_engine::scope::FileMeta {
                d: "dev".into(),
                k: ardia_state::sync_engine::scope::FileKind::Log,
                s: Some(1),
                vv: None,
                at: 1,
                b: None,
            },
        );
        scopes.insert("app".into(), state);
        assert!(only_known_vault_paths(
            &scopes,
            &[
                "/tmp/sync/chain/scope/ownfile123.nns".into(),
                "/tmp/sync/.ardia-sync-staging-abc/ownfile123".into(),
            ]
        ));
        assert!(!only_known_vault_paths(
            &scopes,
            &["/tmp/sync/chain/scope/remote999.nns".into()]
        ));
        assert!(!only_known_vault_paths(&scopes, &[]));
        assert!(!only_known_vault_paths(&scopes, &["/tmp/sync".into()]));

        let seen = AtomicUsize::new(0);
        let serial = map_parallel_until(
            &[1, 2, 3, 4, 5],
            8,
            4,
            |&v| {
                seen.fetch_add(1, Ordering::Relaxed);
                v
            },
            |&v| v == 2,
        );
        assert_eq!((serial, seen.load(Ordering::Relaxed)), (vec![1, 2], 2));

        let seen = AtomicUsize::new(0);
        let items: Vec<usize> = (0..64).collect();
        let par = map_parallel_until(
            &items,
            4,
            4,
            |&v| {
                seen.fetch_add(1, Ordering::Relaxed);
                if v > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                v
            },
            |&v| v == 0,
        );
        assert!(par.contains(&0) && seen.load(Ordering::Relaxed) < items.len());

        let caught = std::panic::catch_unwind(|| {
            map_parallel_until(
                &[1, 2, 3, 4, 5, 6, 7, 8],
                2,
                2,
                |&v| if v == 3 { panic!("boom") } else { v },
                |_| false,
            )
        });
        assert!(caught.is_err());
    }
}
