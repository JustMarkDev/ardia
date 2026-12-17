use super::system::app_bundle_of;
use super::{
    MANAGED_DIGESTS, MANAGED_LIST, Places, Probe, SYNC_STAMP, hosts_dir, is_executable,
    manifest_path, open_capped, parse_managed_bytes, read_capped_file, write_atomically_private,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[cfg(any(target_os = "macos", test))]
pub(super) mod warm;

const STAMP_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct FileStamp {
    dev: u64,
    ino: u64,
    mode: u32,
    uid: u32,
    gid: u32,
    size: u64,
    mtime_sec: i64,
    mtime_nsec: i64,
    ctime_sec: i64,
    ctime_nsec: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct HelperStamp {
    pub(super) path: String,
    stat: Option<FileStamp>,
    pub(super) executable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SourceFingerprint {
    system_dir: Option<FileStamp>,
    pub(super) system_manifests: BTreeMap<String, Option<FileStamp>>,
    pub(super) known_helpers: Vec<HelperStamp>,
    pub(super) known_bundles: Vec<Option<FileStamp>>,
    pub(super) referenced_helpers: Vec<HelperStamp>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TargetFingerprint {
    hosts_dir: FileStamp,
    managed_list: Option<FileStamp>,
    managed_digests: Option<FileStamp>,
    target_manifests: BTreeMap<String, Option<FileStamp>>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct LaunchFingerprint {
    system_dir: Option<FileStamp>,
    system_manifests: BTreeMap<String, Option<FileStamp>>,
    known_helpers: Vec<HelperStamp>,
    known_bundles: Vec<Option<FileStamp>>,
    referenced_helpers: Vec<HelperStamp>,
    hosts_dir: FileStamp,
    managed_list: Option<FileStamp>,
    managed_digests: Option<FileStamp>,
    target_manifests: BTreeMap<String, Option<FileStamp>>,
}

impl LaunchFingerprint {
    fn from_parts(source: SourceFingerprint, target: TargetFingerprint) -> Self {
        Self {
            system_dir: source.system_dir,
            system_manifests: source.system_manifests,
            known_helpers: source.known_helpers,
            known_bundles: source.known_bundles,
            referenced_helpers: source.referenced_helpers,
            hosts_dir: target.hosts_dir,
            managed_list: target.managed_list,
            managed_digests: target.managed_digests,
            target_manifests: target.target_manifests,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct SyncStamp {
    version: u32,
    places_digest: String,
    fingerprint: LaunchFingerprint,
    probe: Probe,
}

fn stamp_path(user_data_dir: &Path) -> PathBuf {
    user_data_dir.join(SYNC_STAMP)
}

pub(super) fn file_stamp(meta: &std::fs::Metadata) -> FileStamp {
    use std::os::unix::fs::MetadataExt;
    FileStamp {
        dev: meta.dev(),
        ino: meta.ino(),
        mode: meta.mode(),
        uid: meta.uid(),
        gid: meta.gid(),
        size: meta.size(),
        mtime_sec: meta.mtime(),
        mtime_nsec: meta.mtime_nsec(),
        ctime_sec: meta.ctime(),
        ctime_nsec: meta.ctime_nsec(),
    }
}

fn stat_followed(path: &Path) -> Option<FileStamp> {
    std::fs::metadata(path).ok().as_ref().map(file_stamp)
}

fn stat_entry(path: &Path) -> Option<FileStamp> {
    std::fs::symlink_metadata(path)
        .ok()
        .as_ref()
        .map(file_stamp)
}

pub(super) fn helper_stamp(path: &str) -> HelperStamp {
    HelperStamp {
        path: path.to_owned(),
        stat: stat_followed(Path::new(path)),
        executable: is_executable(path),
    }
}

fn private_hosts_dir_stamp(dir: &Path) -> Option<FileStamp> {
    let meta = std::fs::symlink_metadata(dir).ok()?;
    if !meta.file_type().is_dir() {
        return None;
    }
    let stamp = file_stamp(&meta);
    let uid = unsafe { libc::geteuid() };
    (stamp.uid == uid && stamp.mode & 0o022 == 0).then_some(stamp)
}

pub(super) fn watched_host_names(places: &Places) -> BTreeSet<String> {
    places
        .known
        .iter()
        .map(|host| host.name.clone())
        .chain(places.system_registered.iter().cloned())
        .collect()
}

fn places_digest(places: &Places) -> String {
    use sha2::Digest;
    use std::os::unix::ffi::OsStrExt;

    let mut hasher = sha2::Sha256::new();
    let push_bytes = |hasher: &mut sha2::Sha256, bytes: &[u8]| {
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    };
    hasher.update(STAMP_VERSION.to_le_bytes());
    push_bytes(&mut hasher, places.system_dir.as_os_str().as_bytes());
    hasher.update((places.known.len() as u64).to_le_bytes());
    for host in &places.known {
        push_bytes(&mut hasher, host.name.as_bytes());
        push_bytes(&mut hasher, host.description.as_bytes());
        push_bytes(&mut hasher, host.path.as_bytes());
        hasher.update((host.origins.len() as u64).to_le_bytes());
        for origin in &host.origins {
            push_bytes(&mut hasher, origin.as_bytes());
        }
    }
    hasher.update((places.system_registered.len() as u64).to_le_bytes());
    for name in &places.system_registered {
        push_bytes(&mut hasher, name.as_bytes());
    }
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub(super) fn capture_source_fingerprint(
    places: &Places,
    watched: &BTreeSet<String>,
    referenced_helper_paths: &[String],
) -> SourceFingerprint {
    let system_dir = stat_followed(&places.system_dir);
    let system_manifests = if system_dir.is_some() {
        watched
            .iter()
            .map(|name| {
                let stat = stat_followed(&manifest_path(&places.system_dir, name));
                (name.clone(), stat)
            })
            .collect()
    } else {
        BTreeMap::new()
    };
    let known_helpers = places
        .known
        .iter()
        .map(|host| helper_stamp(&host.path))
        .collect();
    let known_bundles = places
        .known
        .iter()
        .map(|host| app_bundle_of(&host.path).and_then(|bundle| stat_followed(Path::new(bundle))))
        .collect();
    let referenced_helpers = referenced_helper_paths
        .iter()
        .map(|path| helper_stamp(path))
        .collect();
    SourceFingerprint {
        system_dir,
        system_manifests,
        known_helpers,
        known_bundles,
        referenced_helpers,
    }
}

fn capture_target_fingerprint(
    user_data_dir: &Path,
    watched: &BTreeSet<String>,
) -> Option<TargetFingerprint> {
    let dir = hosts_dir(user_data_dir);
    let hosts_dir = private_hosts_dir_stamp(&dir)?;
    let managed_list = stat_entry(&dir.join(MANAGED_LIST));
    let managed_digests = stat_entry(&dir.join(MANAGED_DIGESTS));
    let target_manifests = watched
        .iter()
        .map(|name| {
            let stat = stat_entry(&manifest_path(&dir, name));
            (name.clone(), stat)
        })
        .collect();
    Some(TargetFingerprint {
        hosts_dir,
        managed_list,
        managed_digests,
        target_manifests,
    })
}

pub(super) fn clear_sync_stamp(user_data_dir: &Path) {
    let _ = std::fs::remove_file(stamp_path(user_data_dir));
}

pub(super) fn save_sync_stamp_if_consistent(
    user_data_dir: &Path,
    places: &Places,
    watched: &BTreeSet<String>,
    pre_source: &SourceFingerprint,
    observed_target: &TargetFingerprint,
    probe: Probe,
) {
    let referenced_paths: Vec<String> = pre_source
        .referenced_helpers
        .iter()
        .map(|entry| entry.path.clone())
        .collect();
    let post_source = capture_source_fingerprint(places, watched, &referenced_paths);
    if post_source != *pre_source {
        clear_sync_stamp(user_data_dir);
        return;
    }
    let Some(post_target) = capture_target_fingerprint(user_data_dir, watched) else {
        clear_sync_stamp(user_data_dir);
        return;
    };
    if post_target != *observed_target {
        clear_sync_stamp(user_data_dir);
        return;
    }
    let stamp = SyncStamp {
        version: STAMP_VERSION,
        places_digest: places_digest(places),
        fingerprint: LaunchFingerprint::from_parts(post_source, post_target),
        probe,
    };
    let saved = serde_json::to_vec(&stamp)
        .is_ok_and(|bytes| write_atomically_private(&stamp_path(user_data_dir), &bytes));
    if !saved {
        clear_sync_stamp(user_data_dir);
    }
}

fn read_managed_with_stamp(dir: &Path) -> (BTreeSet<String>, Option<FileStamp>) {
    let path = dir.join(MANAGED_LIST);
    match open_capped(&path, false) {
        Ok(Some((file, meta))) => {
            let stamp = Some(file_stamp(&meta));
            let names = read_capped_file(file)
                .ok()
                .flatten()
                .map(|bytes| parse_managed_bytes(&bytes))
                .unwrap_or_default();
            (names, stamp)
        }
        _ => (BTreeSet::new(), stat_entry(&path)),
    }
}

fn stat_manifest_entry(path: &Path) -> (Option<FileStamp>, bool) {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return (None, false);
    };
    let stamp = file_stamp(&meta);
    let present = if meta.file_type().is_symlink() {
        path.exists()
    } else {
        true
    };
    (Some(stamp), present)
}

pub(super) fn observe_target(
    dir: &Path,
    watched: &BTreeSet<String>,
    hosts: &BTreeMap<String, Vec<u8>>,
    unusable: usize,
) -> (Probe, Option<TargetFingerprint>) {
    let hosts_dir = private_hosts_dir_stamp(dir);
    let (managed, managed_list) = read_managed_with_stamp(dir);
    let managed_digests = stat_entry(&dir.join(MANAGED_DIGESTS));
    let mut target_manifests = BTreeMap::new();
    let mut observed_present = BTreeMap::new();
    for name in watched {
        let (stat, present) = stat_manifest_entry(&manifest_path(dir, name));
        target_manifests.insert(name.clone(), stat);
        observed_present.insert(name.as_str(), present);
    }
    let mut probe = Probe {
        found: hosts.len(),
        unusable,
        ..Probe::default()
    };
    let mut all_required_recorded = true;
    for name in hosts.keys() {
        let present = match observed_present.get(name.as_str()) {
            Some(&present) => present,
            None => {
                all_required_recorded = false;
                manifest_path(dir, name).exists()
            }
        };
        if present && managed.contains(name) {
            probe.registered += 1;
        } else if present {
            probe.kept_theirs += 1;
        } else {
            probe.missing += 1;
        }
    }
    let target = if let Some(hosts_dir) = hosts_dir
        && all_required_recorded
        && probe.missing == 0
        && hosts
            .keys()
            .all(|name| target_manifests.get(name).is_some_and(Option::is_some))
    {
        Some(TargetFingerprint {
            hosts_dir,
            managed_list,
            managed_digests,
            target_manifests,
        })
    } else {
        None
    };
    (probe, target)
}
