use std::os::fd::AsRawFd;
use std::os::unix::fs::{PermissionsExt, symlink};

use super::*;
use crate::plugins::programs::tests::{plugin_folder, programs_of, scratch};
use crate::plugins::programs::{CURRENT, LEASES, install_adopting, link_target};
use crate::plugins::records::approval_hash;

fn old_home(root: &Path, versions: &[&str], current: Option<&str>) -> LegacyInstall {
    let home = root.join("cli-home");
    for version in versions {
        let bin = home.join(version).join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("ardia"), "#!/bin/sh\necho old\n").unwrap();
        std::fs::set_permissions(bin.join("ardia"), std::fs::Permissions::from_mode(0o755))
            .unwrap();
    }
    std::fs::create_dir_all(&home).unwrap();
    if let Some(current) = current {
        symlink(current, home.join("current")).unwrap();
    }
    resolve(
        "cli",
        &LegacySpec {
            program: "ardia".into(),
            root: KNOWN_ROOTS[0].into(),
            current: "current".into(),
        },
        None,
        true,
        home.to_str(),
    )
    .unwrap()
}

fn link_old_launcher(s: &crate::plugins::programs::tests::Scratch, entry: &LegacyInstall) {
    std::fs::create_dir_all(&s.places.bin_dir).unwrap();
    symlink(entry.launcher(), s.places.bin_dir.join("ardia")).unwrap();
}

fn install_cli(
    s: &crate::plugins::programs::tests::Scratch,
    entry: &LegacyInstall,
) -> crate::plugins::programs::Linked {
    let (folder, text) = plugin_folder(&s.root, "cli", "0.7.0", &["ardia"]);
    install_adopting(
        "cli",
        &folder,
        "id-cli",
        &approval_hash(&text, "id-cli"),
        Some("0.7.0"),
        &programs_of(&["ardia"]),
        &s.places,
        Some(entry),
        None,
    )
    .unwrap()
}

#[test]
fn only_the_old_installers_version_names_count() {
    for good in [
        "0.6.0",
        "1.2.3-nightly.4",
        "0.6.0.partial",
        "10.0.12-beta.1.partial",
    ] {
        assert!(is_legacy_version(good), "{good}");
    }
    for bad in [
        "current",
        "0.6",
        "0.6.0-Nightly.1",
        "0.6.0-nightly",
        "../0.6.0",
        "0.6.0.x",
        "",
    ] {
        assert!(!is_legacy_version(bad), "{bad}");
    }
    let reserved = vec!["ardia".to_owned()];
    let spec =
        serde_json::json!({"program": "ardia", "root": KNOWN_ROOTS[0], "current": "current"});
    assert!(parse_spec(&spec, &reserved).is_some());
    let elsewhere =
        serde_json::json!({"program": "ardia", "root": "Library/Other", "current": "current"});
    assert!(parse_spec(&elsewhere, &reserved).is_none());
    assert!(
        parse_spec(&spec, &[]).is_none(),
        "the program must be reserved"
    );
    assert!(
        resolve(
            "cli",
            &parse_spec(&spec, &reserved).unwrap(),
            None,
            true,
            None
        )
        .is_none()
    );
    assert!(
        resolve(
            "cli",
            &parse_spec(&spec, &reserved).unwrap(),
            None,
            true,
            Some("rel")
        )
        .is_none()
    );
}

#[test]
fn a_lock_a_forked_child_still_shares_is_waited_for_not_reported_busy() {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::process::CommandExt;
    let s = scratch();
    let entry = old_home(&s.root, &["0.6.0"], Some("0.6.0"));
    let root = os::open_root(&entry).unwrap();
    let LockState::Acquired(lock) = lock_exclusive(&root) else {
        panic!("the first lock is free");
    };
    let mut ends = [0; 2];
    assert_eq!(unsafe { libc::pipe(ends.as_mut_ptr()) }, 0);
    let (forked, signal) =
        unsafe { (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) };
    let signal_fd = signal.as_raw_fd();
    let spawner = std::thread::spawn(move || {
        let mut child = unsafe {
            std::process::Command::new("/usr/bin/true")
                .pre_exec(move || {
                    libc::write(signal_fd, b"x".as_ptr().cast(), 1);
                    libc::usleep(200_000);
                    Ok(())
                })
                .spawn()
                .unwrap()
        };
        child.wait().unwrap();
        drop(signal);
    });
    let mut byte = [0u8; 1];
    assert_eq!(
        unsafe { libc::read(forked.as_raw_fd(), byte.as_mut_ptr().cast(), 1) },
        1
    );
    drop(lock);
    let again = lock_exclusive(&root);
    spawner.join().unwrap();
    assert!(matches!(again, LockState::Acquired(_)));
}

#[test]
fn the_old_install_is_taken_over_its_old_versions_go_and_its_launcher_link_follows() {
    let _started = crate::telemetry::test_client::start(true);
    let s = scratch();
    let entry = old_home(&s.root, &["0.5.0", "0.6.0"], Some("0.6.0"));
    let backup = entry.folder().join("0.4.0");
    std::fs::create_dir_all(backup.join("data")).unwrap();
    let kept = entry.folder().join("notes.txt");
    std::fs::write(&kept, "mine").unwrap();
    link_old_launcher(&s, &entry);
    assert!(installed(&entry));
    let linked = install_cli(&s, &entry);
    assert_eq!(linked.adoption, Adoption::Adopted);
    assert_eq!(linked.linked, vec!["ardia".to_owned()]);
    let managed = s.places.plugin_store("cli").join(CURRENT);
    assert_eq!(
        link_target(&entry.folder().join("current")).map(PathBuf::from),
        Some(managed)
    );
    assert!(!entry.folder().join("0.5.0").exists());
    assert!(!entry.folder().join("0.6.0").exists());
    assert!(kept.exists(), "its other files stay");
    assert!(
        backup.exists(),
        "a version-named folder without the installer's launcher stays"
    );
    let target = link_target(&s.places.bin_dir.join("ardia")).unwrap();
    assert!(
        target.starts_with(s.places.store.to_str().unwrap()),
        "{target}"
    );
    assert!(!installed(&entry), "nothing left to adopt");
    assert_eq!(install_cli(&s, &entry).adoption, Adoption::Already);
}

#[cfg(target_os = "linux")]
#[test]
fn the_old_install_is_taken_over_and_left_to_ardias_own_launcher_in_a_system_folder() {
    use crate::plugins::programs::tests::launcher_fixtures::runtime;
    let _started = crate::telemetry::test_client::start(true);
    let mut s = scratch();
    s.places.confined = None;
    let launch = runtime(&s.root.join("usr"));
    std::fs::create_dir_all(s.root.join("system")).unwrap();
    symlink(&launch, s.root.join("system/ardia")).unwrap();
    let entry = old_home(&s.root, &["0.2.50"], Some("0.2.50"));
    link_old_launcher(&s, &entry);
    let linked = install_cli(&s, &entry);
    assert!(linked.refused.is_empty(), "{:?}", linked.refused);
    assert_eq!(linked.linked, vec!["ardia".to_owned()]);
    assert_eq!(linked.adoption, Adoption::Adopted);
    assert_eq!(
        link_target(&entry.folder().join("current")).map(PathBuf::from),
        Some(s.places.plugin_store("cli").join(CURRENT))
    );
    assert!(!entry.folder().join("0.2.50").exists());
    assert_eq!(
        std::fs::canonicalize(s.places.bin_dir.join("ardia")).unwrap(),
        launch
    );
    assert!(
        std::fs::read_to_string(entry.launcher())
            .unwrap()
            .contains("ardia 0.7.0"),
        "the launcher reaches the plugin's ardia through the old install's current link"
    );
}

#[test]
fn while_the_old_installer_holds_its_lock_nothing_changes() {
    let s = scratch();
    let entry = old_home(&s.root, &["0.6.0"], Some("0.6.0"));
    link_old_launcher(&s, &entry);
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(entry.folder().join(LOCK))
        .unwrap();
    assert_eq!(unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) }, 0);
    let linked = install_cli(&s, &entry);
    assert_eq!(linked.adoption, Adoption::Busy);
    assert!(linked.linked.is_empty());
    assert_eq!(
        link_target(&entry.folder().join("current")).as_deref(),
        Some("0.6.0")
    );
    assert_eq!(
        link_target(&s.places.bin_dir.join("ardia")).map(PathBuf::from),
        Some(entry.launcher())
    );
    assert!(link_target(&s.places.plugin_store("cli").join(CURRENT)).is_none());
    drop(lock);
    assert_eq!(install_cli(&s, &entry).adoption, Adoption::Adopted);
}

#[test]
fn a_version_a_running_program_leases_is_kept() {
    let s = scratch();
    let entry = old_home(&s.root, &["0.5.0", "0.6.0"], Some("0.6.0"));
    let leases = entry.folder().join("0.5.0").join(LEASES);
    std::fs::create_dir_all(&leases).unwrap();
    std::fs::write(leases.join(std::process::id().to_string()), "").unwrap();
    assert_eq!(install_cli(&s, &entry).adoption, Adoption::Adopted);
    assert!(entry.folder().join("0.5.0").exists());
    assert!(!entry.folder().join("0.6.0").exists());
}

#[test]
fn a_link_to_a_gone_old_launcher_is_replaced_but_anything_else_is_kept() {
    let s = scratch();
    let entry = old_home(&s.root, &[], None);
    link_old_launcher(&s, &entry);
    let linked = install_cli(&s, &entry);
    assert_eq!(linked.adoption, Adoption::None);
    assert_eq!(linked.linked, vec!["ardia".to_owned()]);
    let other = scratch();
    let entry = old_home(&other.root, &["0.6.0"], Some("0.6.0"));
    std::fs::create_dir_all(&other.places.bin_dir).unwrap();
    symlink("/usr/bin/true", other.places.bin_dir.join("ardia")).unwrap();
    let linked = install_cli(&other, &entry);
    assert!(linked.linked.is_empty(), "someone else's link stays");
    assert_eq!(linked.adoption, Adoption::None);
    assert_eq!(
        link_target(&entry.folder().join("current")).as_deref(),
        Some("0.6.0")
    );
}

#[test]
fn a_home_reached_through_a_link_isnt_adopted() {
    let s = scratch();
    let entry = old_home(&s.root, &["0.6.0"], Some("0.6.0"));
    let linked_home = s.root.join("linked-home");
    symlink(entry.folder(), &linked_home).unwrap();
    let through = LegacyInstall {
        base: linked_home,
        ..entry
    };
    assert!(!installed(&through));
    assert_eq!(lock(&through, Path::new("/x")).outcome, Adoption::None);
}

#[test]
fn each_platform_adopts_the_folder_its_old_installer_used() {
    let home = Path::new("/home/someone");
    assert_eq!(
        legacy_root_for("macos", Some(home), None),
        Some((
            home.to_path_buf(),
            "Library/Application Support/Ardia/CLI".to_owned()
        ))
    );
    assert_eq!(legacy_root_for("windows", Some(home), None), None);
    assert_eq!(
        legacy_root_for("linux", Some(home), None),
        Some((home.to_path_buf(), ".local/share/ardia/cli".to_owned()))
    );
    assert_eq!(
        legacy_root_for("linux", Some(home), Some(Path::new("/data/someone"))),
        Some((PathBuf::from("/data/someone"), "ardia/cli".to_owned()))
    );
    assert_eq!(
        legacy_root_for("linux", None, Some(Path::new("/data/someone"))),
        Some((PathBuf::from("/data/someone"), "ardia/cli".to_owned()))
    );
    assert_eq!(
        legacy_root_for("linux", Some(home), Some(Path::new("relative"))),
        Some((home.to_path_buf(), ".local/share/ardia/cli".to_owned()))
    );
    assert_eq!(
        legacy_root_for("linux", None, Some(Path::new("relative"))),
        None
    );
    assert_eq!(legacy_root_for("linux", None, None), None);
    assert_eq!(
        legacy_root_for("macos", None, Some(Path::new("/data/someone"))),
        None
    );
    let spec = LegacySpec {
        program: "ardia".into(),
        root: KNOWN_ROOTS[0].into(),
        current: "current".into(),
    };
    let resolved = resolve("cli", &spec, Some(home), false, None).unwrap();
    let xdg = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
    let (base, relative) =
        legacy_root_for(std::env::consts::OS, Some(home), xdg.as_deref()).unwrap();
    assert_eq!(resolved.folder(), base.join(relative));
}
