use crate::bundle_icon::*;

#[test]
fn a_bare_flag_repair_clears_only_the_flag_and_never_while_an_icon_file_exists() {
    let dir = tempfile::tempdir().unwrap();
    let bundle = dir.path().join("Bare.app");
    std::fs::create_dir_all(&bundle).unwrap();
    set_custom_icon_flag(&bundle);
    std::fs::write(custom_icon_path(&bundle), []).unwrap();
    assert!(!clear_bare_custom_icon_flag(&bundle));
    assert!(has_custom_icon_flag(&bundle));
    assert!(has_custom_icon(&bundle));
    std::fs::remove_file(custom_icon_path(&bundle)).unwrap();
    assert!(clear_bare_custom_icon_flag(&bundle));
    assert!(!has_custom_icon_flag(&bundle));
    assert!(clear_bare_custom_icon_flag(&bundle));
}

#[test]
fn a_bare_flag_that_cant_be_read_is_never_reported_cleared() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let sealed = dir.path().join("Sealed");
    let bundle = sealed.join("Bare.app");
    std::fs::create_dir_all(&bundle).unwrap();
    set_custom_icon_flag(&bundle);
    std::fs::set_permissions(&sealed, std::fs::Permissions::from_mode(0o000)).unwrap();
    let cleared = clear_bare_custom_icon_flag(&bundle);
    std::fs::set_permissions(&sealed, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(!cleared);
    assert!(has_custom_icon_flag(&bundle));
}

#[test]
fn a_custom_icon_flag_without_its_icon_file_is_damaged() {
    let dir = tempfile::tempdir().unwrap();
    let bundle = dir.path().join("Flagged.app");
    std::fs::create_dir_all(&bundle).unwrap();
    let decodes = |_: &[u8]| true;
    assert_eq!(probe_icon(&bundle, decodes), IconProbe::None);
    assert!(!has_custom_icon_flag(&bundle));
    set_custom_icon_flag(&bundle);
    assert!(has_custom_icon_flag(&bundle));
    assert_eq!(probe_icon(&bundle, decodes), IconProbe::BareFlag);
    assert_eq!(disk_of_probe(&IconProbe::BareFlag, &[]), Disk::Damaged);
    std::fs::write(custom_icon_path(&bundle), []).unwrap();
    assert_eq!(probe_icon(&bundle, decodes), IconProbe::Damaged);
}

#[test]
fn an_icon_fork_that_cant_be_read_is_someone_elses() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let bundle = dir.path().join("Locked.app");
    std::fs::create_dir_all(&bundle).unwrap();
    let icon = custom_icon_path(&bundle);
    std::fs::write(&icon, []).unwrap();
    let mut fork = icon.clone().into_os_string();
    fork.push("/..namedfork/rsrc");
    std::fs::write(fork, b"....icnsGOOD....").unwrap();
    std::fs::set_permissions(&icon, std::fs::Permissions::from_mode(0o000)).unwrap();
    let probed = probe_icon(&bundle, |_| true);
    let identity = icon_identity(&bundle);
    std::fs::set_permissions(&icon, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(probed, IconProbe::Unreadable);
    assert!(matches!(identity, IconIdentity::Known(_)));
    assert_eq!(
        foreign_seen(&probed, &disk_of_probe(&probed, &[]), identity),
        Some(UNREADABLE_ICON.into())
    );
    assert_eq!(
        step("plum", &disk_of_probe(&probed, &[]), false),
        Step::Keep
    );
    assert_eq!(
        step("default", &disk_of_probe(&probed, &[]), false),
        Step::Keep
    );
}

#[test]
fn the_probe_tells_damaged_forks_from_icons() {
    let dir = tempfile::tempdir().unwrap();
    let decodes = |icns: &[u8]| icns.starts_with(b"icnsGOOD");
    let with_fork = |name: &str, fork: Option<&[u8]>| {
        let bundle = dir.path().join(name);
        std::fs::create_dir_all(&bundle).unwrap();
        let icon = custom_icon_path(&bundle);
        std::fs::write(&icon, []).unwrap();
        if let Some(fork) = fork {
            let mut path = icon.into_os_string();
            path.push("/..namedfork/rsrc");
            std::fs::write(path, fork).unwrap();
        }
        probe_icon(&bundle, decodes)
    };
    let mut empty_map = vec![0u8; 286];
    empty_map[0..4].copy_from_slice(&256u32.to_be_bytes());
    empty_map[4..8].copy_from_slice(&256u32.to_be_bytes());
    empty_map[12..16].copy_from_slice(&30u32.to_be_bytes());
    assert_eq!(with_fork("NoFork.app", None), IconProbe::Damaged);
    assert_eq!(
        with_fork("EmptyMap.app", Some(&empty_map)),
        IconProbe::Damaged
    );
    assert_eq!(
        with_fork("BadIcns.app", Some(b"....icnsBAD.....icns")),
        IconProbe::Damaged
    );
    assert!(matches!(
        with_fork("Icns.app", Some(b"....icnsGOOD....icns")),
        IconProbe::Valid(_)
    ));
    assert!(matches!(
        with_fork("Legacy.app", Some(b"....ICN#........")),
        IconProbe::Valid(_)
    ));

    let plain = dir.path().join("Plain.app");
    std::fs::create_dir_all(&plain).unwrap();
    assert_eq!(probe_icon(&plain, decodes), IconProbe::None);

    let target = dir.path().join("outside");
    std::fs::write(&target, b"not-an-icon").unwrap();
    let linked = dir.path().join("Linked.app");
    std::fs::create_dir_all(&linked).unwrap();
    std::os::unix::fs::symlink(&target, custom_icon_path(&linked)).unwrap();
    assert!(has_custom_icon(&linked));
    assert!(!has_regular_custom_icon(&linked));
    assert_eq!(probe_icon(&linked, decodes), IconProbe::Foreign);
}
