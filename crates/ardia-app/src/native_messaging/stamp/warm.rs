use super::{
    LaunchFingerprint, STAMP_VERSION, SyncStamp, capture_source_fingerprint,
    capture_target_fingerprint, places_digest, stamp_path, watched_host_names,
};
use crate::native_messaging::{Places, Probe, open_capped, read_capped_file, sync_hosts};
use std::path::Path;

fn read_private_own(path: &Path) -> Option<Vec<u8>> {
    use std::os::unix::fs::MetadataExt;
    let (file, meta) = open_capped(path, false).ok().flatten()?;
    if meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o077 != 0 {
        return None;
    }
    read_capped_file(file).ok().flatten()
}

fn capture_fingerprint(
    user_data_dir: &Path,
    places: &Places,
    referenced_helper_paths: &[String],
) -> Option<LaunchFingerprint> {
    let watched = watched_host_names(places);
    let target = capture_target_fingerprint(user_data_dir, &watched)?;
    let source = capture_source_fingerprint(places, &watched, referenced_helper_paths);
    Some(LaunchFingerprint::from_parts(source, target))
}

pub(in crate::native_messaging) fn warm_launch_probe(
    user_data_dir: &Path,
    places: &Places,
) -> Option<Probe> {
    let bytes = read_private_own(&stamp_path(user_data_dir))?;
    let stamp: SyncStamp = serde_json::from_slice(&bytes).ok()?;
    if stamp.version != STAMP_VERSION || stamp.places_digest != places_digest(places) {
        return None;
    }
    let max_refs = watched_host_names(places).len();
    if stamp.fingerprint.referenced_helpers.len() > max_refs {
        return None;
    }
    let referenced_paths: Vec<String> = stamp
        .fingerprint
        .referenced_helpers
        .iter()
        .map(|entry| entry.path.clone())
        .collect();
    if referenced_paths
        .iter()
        .any(|path| !Path::new(path).is_absolute())
    {
        return None;
    }
    let current = capture_fingerprint(user_data_dir, places, &referenced_paths)?;
    (current == stamp.fingerprint).then_some(stamp.probe)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::native_messaging) enum LaunchSyncOutcome {
    WarmStampHit,
    Synced,
}

pub(in crate::native_messaging) fn sync_hosts_if_stale(
    user_data_dir: &Path,
    places: &Places,
) -> (Probe, LaunchSyncOutcome) {
    if let Some(probe) = warm_launch_probe(user_data_dir, places) {
        return (probe, LaunchSyncOutcome::WarmStampHit);
    }
    (sync_hosts(user_data_dir, places), LaunchSyncOutcome::Synced)
}
