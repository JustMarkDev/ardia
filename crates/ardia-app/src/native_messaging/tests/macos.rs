use super::*;
use crate::platform::native_messaging::sync_at_launch_with;

#[test]
fn mac_sync_repairs_an_owned_group_writable_hosts_directory() {
    let s = scratch();
    install(&s.places.known[0].path, 0o755);
    let dir = hosts_dir(&s.data);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o775)).unwrap();

    assert_eq!(sync_hosts(&s.data, &s.places).registered, 1);
    assert_eq!(
        std::fs::metadata(dir).unwrap().permissions().mode() & 0o777,
        0o755
    );
}

#[test]
fn launch_sync_writes_manifests_synchronously_before_returning_and_hits_warm_stamp() {
    static TEST_SERIAL: Mutex<()> = Mutex::new(());
    let _serial = TEST_SERIAL.lock();

    let s = scratch();
    install(&s.places.known[0].path, 0o755);
    *LAUNCH_PROBE.lock() = None;
    assert!(launch_props().is_empty());

    assert_eq!(
        sync_at_launch_with(&s.data, &s.places, false),
        LaunchSyncOutcome::Synced
    );
    assert_eq!(
        manifest(&s, "com.vault.one"),
        Some(built_in_manifest(&s.places.known[0])),
        "manifest must be on disk before sync_at_launch returns"
    );
    assert!(s.data.join(SYNC_STAMP).is_file());
    let cold_props = launch_props();
    assert_eq!(cold_props["native_messaging_hosts"], 1);
    assert_eq!(cold_props["native_messaging_registered"], 1);

    let manifest_file = hosts_dir(&s.data).join("com.vault.one.json");
    let before = std::fs::metadata(&manifest_file).expect("meta");
    *LAUNCH_PROBE.lock() = None;

    assert_eq!(
        sync_at_launch_with(&s.data, &s.places, false),
        LaunchSyncOutcome::WarmStampHit
    );
    let after = std::fs::metadata(&manifest_file).expect("meta");
    assert_eq!(
        std::os::unix::fs::MetadataExt::ino(&before),
        std::os::unix::fs::MetadataExt::ino(&after),
        "warm hit leaves manifest untouched on disk"
    );
    assert_eq!(
        manifest(&s, "com.vault.one"),
        Some(built_in_manifest(&s.places.known[0]))
    );
    let warm_props = launch_props();
    assert_eq!(warm_props["native_messaging_hosts"], 1);
    assert_eq!(warm_props["native_messaging_registered"], 1);

    let dir = hosts_dir(&s.data);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o775)).unwrap();
    assert_eq!(
        sync_at_launch_with(&s.data, &s.places, false),
        LaunchSyncOutcome::Synced
    );
    assert_eq!(
        std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
        0o755
    );
    assert_eq!(
        sync_at_launch_with(&s.data, &s.places, false),
        LaunchSyncOutcome::WarmStampHit
    );
}
