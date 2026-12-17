use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::{Map, Value, json};

#[cfg(any(target_os = "linux", test))]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(not(target_os = "linux"))]
mod private_folder;
mod stamp;
mod system;

#[cfg(target_os = "linux")]
pub use linux::watch::{LinuxHostWatch, sync_at_launch};
#[cfg(target_os = "macos")]
pub use macos::sync_at_launch;
use stamp::{TargetFingerprint, observe_target};
pub use system::{
    CHROME_SYSTEM_DIR, KnownHost, Places, SYSTEM_REGISTERED, built_in_manifest, known_hosts,
    sync_hosts,
};

pub const HOSTS_DIR: &str = "NativeMessagingHosts";
pub const MANAGED_LIST: &str = ".ardia-managed.json";
pub const MANAGED_DIGESTS: &str = ".ardia-managed-digests.json";
pub const SYNC_STAMP: &str = ".ardia-native-messaging-stamp.json";
pub const ACTIVATION_RESYNC_DELAY: Duration = Duration::from_secs(2);
const MAX_MANIFEST_BYTES: u64 = 64 * 1024;
const MAX_COUNTED: usize = 16;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Probe {
    pub found: usize,
    pub registered: usize,
    pub kept_theirs: usize,
    pub missing: usize,
    pub unusable: usize,
}

impl Probe {
    pub fn props(&self) -> Map<String, Value> {
        let count = |n: usize| json!(n.min(MAX_COUNTED));
        Map::from_iter([
            ("native_messaging_hosts".to_owned(), count(self.found)),
            (
                "native_messaging_registered".to_owned(),
                count(self.registered),
            ),
            (
                "native_messaging_kept_theirs".to_owned(),
                count(self.kept_theirs),
            ),
            ("native_messaging_missing".to_owned(), count(self.missing)),
            ("native_messaging_unusable".to_owned(), count(self.unusable)),
        ])
    }
}

pub fn host_name_is_valid(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.ends_with('.')
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'.')
}

fn manifest_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.json"))
}

fn is_executable(path: &str) -> bool {
    let Ok(c_path) = std::ffi::CString::new(path) else {
        return false;
    };
    Path::new(path).is_file() && unsafe { libc::access(c_path.as_ptr(), libc::X_OK) == 0 }
}

pub fn is_usable(manifest: &Value, name: &str) -> bool {
    is_usable_with(manifest, name, is_executable)
}

fn is_usable_with(
    manifest: &Value,
    name: &str,
    check_executable: impl FnOnce(&str) -> bool,
) -> bool {
    let Some(fields) = manifest.as_object() else {
        return false;
    };
    let path = fields.get("path").and_then(Value::as_str);
    fields.get("name").and_then(Value::as_str) == Some(name)
        && fields.get("type").and_then(Value::as_str) == Some("stdio")
        && fields.get("allowed_origins").is_some_and(Value::is_array)
        && path.is_some_and(|path| Path::new(path).is_absolute() && check_executable(path))
}

fn open_capped(
    path: &Path,
    follow: bool,
) -> std::io::Result<Option<(std::fs::File, std::fs::Metadata)>> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    options.custom_flags(if follow {
        libc::O_NONBLOCK
    } else {
        libc::O_NONBLOCK | libc::O_NOFOLLOW
    });
    let file = options.open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > MAX_MANIFEST_BYTES {
        return Ok(None);
    }
    Ok(Some((file, meta)))
}

fn read_capped_file(file: std::fs::File) -> std::io::Result<Option<Vec<u8>>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    file.take(MAX_MANIFEST_BYTES + 1).read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= MAX_MANIFEST_BYTES).then_some(bytes))
}

fn read_capped_with(path: &Path, follow: bool) -> std::io::Result<Option<Vec<u8>>> {
    let Some((file, _)) = open_capped(path, follow)? else {
        return Ok(None);
    };
    read_capped_file(file)
}

fn read_own(path: &Path) -> Option<Vec<u8>> {
    read_capped_with(path, false).ok().flatten()
}

fn digest(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

type Digests = BTreeMap<String, BTreeSet<String>>;

fn read_digests(dir: &Path) -> Digests {
    let Some(doc) = read_own(&dir.join(MANAGED_DIGESTS))
        .and_then(|bytes| serde_json::from_slice::<Map<String, Value>>(&bytes).ok())
    else {
        return Digests::new();
    };
    doc.into_iter()
        .filter(|(name, _)| host_name_is_valid(name))
        .filter_map(|(name, value)| {
            let accepted: BTreeSet<String> = match value {
                Value::String(one) => BTreeSet::from([one]),
                Value::Array(many) => many
                    .into_iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect(),
                _ => return None,
            };
            (!accepted.is_empty()).then_some((name, accepted))
        })
        .collect()
}

fn save_digests(dir: &Path, digests: &Digests) -> bool {
    serde_json::to_vec(digests)
        .is_ok_and(|bytes| write_atomically(&dir.join(MANAGED_DIGESTS), &bytes))
}

fn parse_managed_bytes(bytes: &[u8]) -> BTreeSet<String> {
    serde_json::from_slice::<Value>(bytes)
        .ok()
        .and_then(|list| {
            list.as_array().map(|names| {
                names
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|name| host_name_is_valid(name))
                    .map(str::to_owned)
                    .collect()
            })
        })
        .unwrap_or_default()
}

fn read_managed(dir: &Path) -> BTreeSet<String> {
    read_own(&dir.join(MANAGED_LIST))
        .map(|bytes| parse_managed_bytes(&bytes))
        .unwrap_or_default()
}

#[cfg(test)]
type SyncHook = Box<dyn FnOnce()>;

#[cfg(test)]
thread_local! {
    static FAILING_DIGEST_SAVES: std::cell::RefCell<Vec<bool>> = const { std::cell::RefCell::new(Vec::new()) };
    static FAILING_MANIFEST_CHANGES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static FAILING_SYSTEM_READS: std::cell::RefCell<BTreeSet<String>> = const { std::cell::RefCell::new(BTreeSet::new()) };
    static AFTER_DISCOVERY_HOOK: std::cell::RefCell<Option<SyncHook>> = const { std::cell::RefCell::new(None) };
    static BEFORE_OBSERVE_TARGET_HOOK: std::cell::RefCell<Option<SyncHook>> = const { std::cell::RefCell::new(None) };
    static BEFORE_STAMP_SAVE_HOOK: std::cell::RefCell<Option<SyncHook>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn run_sync_hook(slot: &'static std::thread::LocalKey<std::cell::RefCell<Option<SyncHook>>>) {
    let hook = slot.with(|cell| cell.borrow_mut().take());
    if let Some(hook) = hook {
        hook();
    }
}

fn write_atomically(path: &Path, bytes: &[u8]) -> bool {
    write_atomically_with_mode(path, bytes, 0o644)
}

fn write_atomically_private(path: &Path, bytes: &[u8]) -> bool {
    write_atomically_with_mode(path, bytes, 0o600)
}

fn write_atomically_with_mode(path: &Path, bytes: &[u8], mode: u32) -> bool {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    #[cfg(test)]
    if FAILING_MANIFEST_CHANGES.with(std::cell::Cell::get)
        && path
            .file_name()
            .is_some_and(|n| n != MANAGED_DIGESTS && n != MANAGED_LIST)
    {
        return false;
    }
    #[cfg(test)]
    if path.file_name().is_some_and(|n| n == MANAGED_DIGESTS)
        && FAILING_DIGEST_SAVES.with(|plan| {
            let mut plan = plan.borrow_mut();
            (!plan.is_empty()) && plan.remove(0)
        })
    {
        return false;
    }
    let temp = path.with_file_name(format!(
        ".nm-{}-{}.tmp",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    let created = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&temp);
    let Ok(mut file) = created else {
        return false;
    };
    let permissions_ok = mode & 0o077 != 0
        || file
            .set_permissions(std::fs::Permissions::from_mode(mode))
            .is_ok();
    let written =
        permissions_ok && file.write_all(bytes).is_ok() && std::fs::rename(&temp, path).is_ok();
    if !written {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

pub fn hosts_dir(user_data_dir: &Path) -> PathBuf {
    user_data_dir.join(HOSTS_DIR)
}

fn remove_own(path: &Path) -> bool {
    #[cfg(test)]
    if FAILING_MANIFEST_CHANGES.with(std::cell::Cell::get) {
        return false;
    }
    std::fs::remove_file(path).is_ok() || std::fs::symlink_metadata(path).is_err()
}

fn current_digests(path: &Path, recorded: Option<&BTreeSet<String>>) -> BTreeSet<String> {
    let mut kept = recorded.cloned().unwrap_or_default();
    if let Some(current) = read_own(path) {
        kept.insert(digest(&current));
    }
    kept
}

fn still_ours(path: &Path, recorded: Option<&BTreeSet<String>>, legacy: bool) -> bool {
    match std::fs::symlink_metadata(path) {
        Err(_) => true,
        Ok(meta) if !meta.file_type().is_file() => false,
        Ok(_) => match recorded {
            Some(recorded) => {
                read_own(path).is_some_and(|current| recorded.contains(&digest(&current)))
            }
            None => legacy,
        },
    }
}

struct TargetDirectory {
    path: PathBuf,
    #[cfg(target_os = "linux")]
    _dir_fd: std::fs::File,
}

fn sync_manifests(
    user_data_dir: &Path,
    hosts: BTreeMap<String, Vec<u8>>,
    unusable: usize,
    unreadable: &BTreeSet<String>,
    watched: Option<&BTreeSet<String>>,
) -> (Probe, bool, Option<TargetFingerprint>) {
    let target_dir = hosts_dir(user_data_dir);
    let target = match TargetDirectory::open(&target_dir, &hosts, unusable) {
        Ok(target) => target,
        Err(probe) => return (probe, false, None),
    };
    let dir = &target.path;
    let managed = read_managed(dir);
    let digests = read_digests(dir);
    let legacy = std::fs::symlink_metadata(dir.join(MANAGED_DIGESTS)).is_err();
    let mut now_managed = BTreeSet::new();
    let mut now_digests = Digests::new();
    let mut to_write: Vec<(&String, &Vec<u8>, bool)> = Vec::new();
    let mut complete = true;
    for (name, bytes) in &hosts {
        let path = manifest_path(dir, name);
        let recorded = digests.get(name);
        let ours = (managed.contains(name) || recorded.is_some())
            && (still_ours(&path, recorded, legacy)
                || (recorded.is_none()
                    && read_own(&path).is_some_and(|current| current == *bytes)));
        if !ours && std::fs::symlink_metadata(&path).is_ok() {
            continue;
        }
        if read_own(&path).is_some_and(|current| current == *bytes) {
            now_managed.insert(name.clone());
            now_digests.insert(name.clone(), BTreeSet::from([digest(bytes)]));
        } else {
            to_write.push((name, bytes, ours));
        }
    }
    let mut ahead = digests.clone();
    for (name, bytes, ours) in &to_write {
        let accepted = ahead.entry((*name).clone()).or_default();
        if *ours && let Some(current) = read_own(&manifest_path(dir, name)) {
            accepted.insert(digest(&current));
        }
        accepted.insert(digest(bytes));
    }
    let saved_ahead = !to_write.is_empty() && ahead != digests && save_digests(dir, &ahead);
    let recorded_ahead = to_write.is_empty() || ahead == digests || saved_ahead;
    if !recorded_ahead {
        complete = false;
    }
    let on_disk = if saved_ahead { &ahead } else { &digests };
    for (name, bytes, ours) in to_write {
        if recorded_ahead && write_atomically(&manifest_path(dir, name), bytes) {
            now_managed.insert(name.clone());
            now_digests.insert(name.clone(), BTreeSet::from([digest(bytes)]));
        } else {
            complete = false;
            if ours {
                now_managed.insert(name.clone());
                let kept = current_digests(&manifest_path(dir, name), digests.get(name));
                if !kept.is_empty() {
                    now_digests.insert(name.clone(), kept);
                }
            }
        }
    }
    let listed: BTreeSet<String> = managed
        .union(&digests.keys().cloned().collect::<BTreeSet<String>>())
        .cloned()
        .collect();
    let gone: Vec<String> = listed.difference(&now_managed).cloned().collect();
    for name in gone {
        let path = manifest_path(dir, &name);
        if !hosts.contains_key(&name)
            && still_ours(&path, digests.get(&name), legacy)
            && (unreadable.contains(&name) || !remove_own(&path))
        {
            complete = false;
            let kept = current_digests(&path, digests.get(&name));
            now_managed.insert(name.clone());
            if !kept.is_empty() {
                now_digests.insert(name, kept);
            }
        }
    }
    let digests_saved = now_digests == *on_disk || save_digests(dir, &now_digests);
    if !digests_saved {
        complete = false;
    }
    if digests_saved && now_managed != managed {
        let names: Vec<&String> = now_managed.iter().collect();
        let managed_saved = serde_json::to_vec(&names)
            .is_ok_and(|bytes| write_atomically(&dir.join(MANAGED_LIST), &bytes));
        if !managed_saved {
            complete = false;
        }
    }
    #[cfg(test)]
    run_sync_hook(&BEFORE_OBSERVE_TARGET_HOOK);
    match watched {
        Some(watched) => {
            let (probe, target) = observe_target(&target_dir, watched, &hosts, unusable);
            (probe, complete, target)
        }
        None => (probe(dir, &hosts, unusable), complete, None),
    }
}

fn probe(dir: &Path, hosts: &BTreeMap<String, Vec<u8>>, unusable: usize) -> Probe {
    let managed = read_managed(dir);
    let mut probe = Probe {
        found: hosts.len(),
        unusable,
        ..Probe::default()
    };
    for name in hosts.keys() {
        let present = manifest_path(dir, name).exists();
        if present && managed.contains(name) {
            probe.registered += 1;
        } else if present {
            probe.kept_theirs += 1;
        } else {
            probe.missing += 1;
        }
    }
    probe
}

static LAUNCH_PROBE: Mutex<Option<Probe>> = Mutex::new(None);

pub fn launch_props() -> Map<String, Value> {
    LAUNCH_PROBE
        .lock()
        .map(|probe| probe.props())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
