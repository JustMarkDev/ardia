use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ardia_ui::host::{OfficialPlugin, OfficialPluginState};

use super::manager::Manager;
use super::official::tests::{Served, approve_v2, archive, entry};
use super::official::{FOLDER_TAKEN, Installed, read_receipts, receipts_path};
use super::programs::{LinkState, SPOOFED_OFFICIAL};
use super::programs_tests::{Bench, bench};
use crate::plugins::official::{CANCELLED, Download, FetchFailure, Limits};

fn listed(manager: &Manager, state: OfficialPluginState) -> OfficialPlugin {
    let mut shown = vec![OfficialPlugin {
        name: "cli".into(),
        title: "Command Line".into(),
        blurb: String::new(),
        icon: String::new(),
        state,
        version: None,
        update: None,
        example: None,
    }];
    manager.show_officials(&mut shown);
    shown.remove(0)
}

fn names_in(root: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(root)
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .collect();
    names.sort();
    names
}

fn installed_cli() -> (Bench, Served, Installed) {
    let bench = bench();
    let download = Served(archive("1.0.0", ""));
    bench
        .manager
        .set_official_catalog(vec![entry(&download.0, None)]);
    let installed = bench.manager.install_official("cli", &download).unwrap();
    (bench, download, installed)
}

#[test]
fn interrupted_install_recovers_the_receipt_in_place_after_restart() {
    let (bench, download, first) = installed_cli();
    let catalog = bench.manager.official_catalog();
    let receipts = read_receipts(&bench.data);
    let inode = first.folder.metadata().unwrap().ino();
    bench.manager.shutdown();
    std::fs::remove_file(receipts_path(&bench.data)).unwrap();

    let fresh = Manager::new(
        super::manager::ManagerConfig::isolated(&bench.data, &bench.config, true),
        Arc::new(super::test_support::NoBrowser),
        Arc::new(super::test_support::Quiet),
    );
    fresh.set_official_catalog(catalog);
    fresh.start();
    assert!(!fresh.is_verified_official("cli"));
    let recovered = fresh.deliver_official("cli", &download).unwrap().unwrap();
    assert_eq!(recovered, first);
    assert_eq!(first.folder.metadata().unwrap().ino(), inode);
    assert_eq!(read_receipts(&bench.data), receipts);
    assert!(fresh.is_verified_official("cli"));
    assert_eq!(names_in(&fresh.official_root()), ["cli"]);
    fresh.shutdown();
}

#[test]
fn interrupted_install_refuses_modified_trees_and_symlinks() {
    let (bench, download, first) = installed_cli();
    let folder = first.folder;
    std::fs::remove_file(receipts_path(&bench.data)).unwrap();
    let refuse = || {
        assert_eq!(
            bench
                .manager
                .install_official("cli", &download)
                .unwrap_err(),
            FOLDER_TAKEN
        );
        assert!(!receipts_path(&bench.data).exists());
        assert_eq!(names_in(&bench.manager.official_root()), ["cli"]);
    };
    let binary = folder.join("bin/ardia");
    let original = std::fs::read(&binary).unwrap();
    std::fs::write(&binary, "edited").unwrap();
    refuse();
    assert_eq!(std::fs::read(&binary).unwrap(), b"edited");
    std::fs::write(&binary, &original).unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o644)).unwrap();
    refuse();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
    let notes = folder.join("notes");
    std::fs::write(&notes, "mine").unwrap();
    refuse();
    assert_eq!(std::fs::read(&notes).unwrap(), b"mine");
    std::fs::remove_file(&notes).unwrap();
    std::fs::create_dir(&notes).unwrap();
    refuse();
    std::fs::remove_dir(notes).unwrap();
    let outside = bench.data.join("outside");
    std::fs::rename(&binary, &outside).unwrap();
    symlink(&outside, &binary).unwrap();
    refuse();
    assert_eq!(std::fs::read_link(&binary).unwrap(), outside);
    std::fs::remove_file(&binary).unwrap();
    std::fs::rename(&outside, &binary).unwrap();
    std::fs::rename(&folder, &outside).unwrap();
    symlink(&outside, &folder).unwrap();
    refuse();
    assert_eq!(std::fs::read_link(&folder).unwrap(), outside);
    assert_eq!(std::fs::read(&binary).unwrap(), original);
}

#[test]
fn interrupted_install_keeps_the_folder_if_recording_fails() {
    let (bench, download, first) = installed_cli();
    let path = receipts_path(&bench.data);
    std::fs::remove_file(&path).unwrap();
    let blocker = path.with_extension(format!("json.{}.tmp", std::process::id()));
    std::fs::create_dir(&blocker).unwrap();
    let problem = bench
        .manager
        .install_official("cli", &download)
        .unwrap_err();
    assert!(problem.contains("couldn't record"), "{problem}");
    assert!(first.folder.join("bin/ardia").is_file());
    assert!(!path.exists());
    assert_eq!(names_in(&bench.manager.official_root()), ["cli"]);
}

#[test]
fn a_v2_install_whose_catalog_moves_to_manifest_3_is_offered_and_moved_at_start() {
    let bench = bench();
    let good = archive("1.0.0", "");
    let mut legacy_only = entry(&good, None);
    legacy_only.v3 = false;
    bench.manager.set_official_catalog(vec![legacy_only]);
    approve_v2(&bench);
    assert!(bench.manager.legacy_upgrades_due().is_empty());
    let mut moved = bench.manager.official_catalog();
    for pinned in &mut moved {
        pinned.v3 = true;
    }
    bench.manager.set_official_catalog(moved);
    let shown = listed(&bench.manager, OfficialPluginState::Installed);
    assert_eq!(shown.state, OfficialPluginState::Installed);
    assert_eq!(shown.update.as_deref(), Some("1.0.0"), "Settings offers it");
    assert_eq!(bench.manager.legacy_upgrades_due(), vec!["cli".to_owned()]);
    bench
        .manager
        .set_official_transport(Some(Arc::new(Served(good))));
    bench.manager.start();
    assert!(read_receipts(&bench.data).contains_key("cli"));
    assert!(bench.manager.is_verified_official("cli"));
    assert!(
        bench.manager.is_running("cli"),
        "its v2 approval carried over"
    );
    assert!(bench.manager.legacy_upgrades_due().is_empty());
    assert_eq!(
        listed(&bench.manager, OfficialPluginState::Installed).update,
        None
    );
    bench.manager.shutdown();
}

#[test]
fn a_missing_or_changed_current_copy_shows_as_not_installed_and_delivery_repairs_it() {
    let bench = bench();
    let good = archive("1.0.0", "");
    bench.manager.set_official_catalog(vec![entry(&good, None)]);
    bench
        .manager
        .update_official("cli", &Served(good.clone()))
        .unwrap()
        .unwrap();
    let folder = bench.manager.official_root().join("cli");
    let damages: [&dyn Fn(); 2] = [&|| std::fs::remove_dir_all(&folder).unwrap(), &|| {
        std::fs::write(folder.join("bin/ardia"), "#!/bin/sh\necho changed\n").unwrap()
    }];
    for damage in damages {
        assert_eq!(
            listed(&bench.manager, OfficialPluginState::Available).state,
            OfficialPluginState::Installed
        );
        damage();
        assert_eq!(
            listed(&bench.manager, OfficialPluginState::Installed).state,
            OfficialPluginState::Available,
            "a damaged copy offers Install again"
        );
        let repaired = bench
            .manager
            .update_official("cli", &Served(good.clone()))
            .unwrap();
        assert!(repaired.is_some(), "the same version installs again");
        assert!(bench.manager.is_verified_official("cli"));
        assert_eq!(names_in(&bench.manager.official_root()), vec!["cli"]);
    }
}

struct SkippedMidway {
    manager: Arc<Manager>,
    bytes: Vec<u8>,
    asked: AtomicBool,
}

impl Download for SkippedMidway {
    fn download(
        &self,
        _url: &str,
        to: &Path,
        cancel: &Arc<AtomicBool>,
        _progress: &mut dyn FnMut(u64, u64),
        _limits: &Limits,
    ) -> Result<(), FetchFailure> {
        self.asked.store(
            self.manager.cancel_official_install("cli"),
            Ordering::Release,
        );
        assert!(cancel.load(Ordering::Acquire), "the transport sees it too");
        std::fs::write(to, &self.bytes).unwrap();
        Ok(())
    }
}

#[test]
fn skipping_an_install_in_flight_commits_nothing() {
    let bench = bench();
    let good = archive("1.0.0", "");
    bench.manager.set_official_catalog(vec![entry(&good, None)]);
    let skipped = SkippedMidway {
        manager: Arc::clone(&bench.manager),
        bytes: good.clone(),
        asked: AtomicBool::new(false),
    };
    assert_eq!(
        bench.manager.deliver_official("cli", &skipped),
        Err(CANCELLED.to_owned())
    );
    assert!(skipped.asked.load(Ordering::Acquire));
    let root = bench.manager.official_root();
    assert!(!root.join("cli").exists());
    assert!(read_receipts(&bench.data).is_empty());
    assert!(!bench.manager.installing_official("cli"));
    assert!(!bench.manager.cancel_official_install("cli"));
    bench
        .manager
        .deliver_official("cli", &Served(good))
        .unwrap();
    assert!(bench.manager.is_verified_official("cli"));
}

struct SupersededMidway {
    manager: Arc<Manager>,
    bytes: Vec<u8>,
}

impl Download for SupersededMidway {
    fn download(
        &self,
        _url: &str,
        to: &Path,
        cancel: &Arc<AtomicBool>,
        _progress: &mut dyn FnMut(u64, u64),
        _limits: &Limits,
    ) -> Result<(), FetchFailure> {
        let newer = to.with_file_name("newer.tar.gz");
        std::fs::write(&newer, &self.bytes).unwrap();
        self.manager
            .install_official_archive("cli", &newer)
            .unwrap();
        assert!(
            cancel.load(Ordering::Acquire),
            "the newer install cancelled this one"
        );
        std::fs::write(to, &self.bytes).unwrap();
        Ok(())
    }
}

#[test]
fn a_newer_install_of_the_same_plugin_cancels_the_earlier_one() {
    let bench = bench();
    let good = archive("1.0.0", "");
    bench.manager.set_official_catalog(vec![entry(&good, None)]);
    let superseded = SupersededMidway {
        manager: Arc::clone(&bench.manager),
        bytes: good,
    };
    assert_eq!(
        bench.manager.install_official("cli", &superseded),
        Err(CANCELLED.to_owned())
    );
    assert!(bench.manager.is_verified_official("cli"));
    assert!(!bench.manager.installing_official("cli"));
}

#[test]
fn removing_a_migrated_official_plugin_clears_its_legacy_copy_and_secrets_so_it_stays_gone() {
    let bench = bench();
    let good = archive("1.0.0", "");
    bench.manager.set_official_catalog(vec![entry(&good, None)]);
    approve_v2(&bench);
    let secrets = crate::plugins::secrets::PluginSecrets::isolated(bench.data.clone());
    secrets.set("cli", "token", "legacy-secret").unwrap();
    secrets.set("v3.cli", "token", "v3-secret").unwrap();
    secrets.set("other", "token", "keep").unwrap();
    bench
        .manager
        .set_official_transport(Some(Arc::new(Served(good))));
    bench.manager.start();
    assert!(bench.manager.is_verified_official("cli"));
    assert!(bench.manager.is_running("cli"));

    let identity = bench.manager.removal_identity("cli").unwrap();
    let removal = bench.manager.remove_confirmed_official("cli", &identity);
    assert!(removal.removed);
    assert_eq!(removal.reason, None);
    assert!(bench.manager.legacy_upgrades_due().is_empty());
    assert!(
        !bench
            .data
            .join(crate::plugins::folders::OFFICIAL_FOLDER)
            .join("cli")
            .exists()
    );
    assert!(!crate::plugins::records::read_records(&bench.data).contains_key("cli"));
    assert_eq!(secrets.get("cli", "token").unwrap(), None);
    assert_eq!(secrets.get("v3.cli", "token").unwrap(), None);
    assert_eq!(
        secrets.get("other", "token").unwrap().as_deref(),
        Some("keep")
    );

    bench.manager.upgrade_legacy_officials();
    assert!(!bench.manager.is_verified_official("cli"));
    assert!(!bench.manager.is_running("cli"));
    bench.manager.shutdown();
}

#[test]
fn repeated_official_queries_reuse_cached_verification_and_still_detect_tampering() {
    let bench = bench();
    let good = archive("1.0.0", "");
    bench.manager.set_official_catalog(vec![entry(&good, None)]);
    bench
        .manager
        .install_official_archive("cli", &super::official::tests::saved(&bench, &good))
        .unwrap();
    let catalog = bench.manager.official_catalog();
    bench.manager.shutdown();

    let fresh = Manager::new(
        super::manager::ManagerConfig::isolated(&bench.data, &bench.config, true),
        Arc::new(super::test_support::NoBrowser),
        Arc::new(super::test_support::Quiet),
    );
    fresh.set_official_catalog(catalog);
    fresh.discover();

    let first = fresh.official_plugins();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].state, OfficialPluginState::Installed);
    assert_eq!(fresh.intact_hash_passes(), 1);

    for _ in 0..10 {
        let listed = fresh.official_plugins();
        assert_eq!(listed[0].state, OfficialPluginState::Installed);
    }
    for _ in 0..5 {
        let detail = fresh.official_detail("cli").expect("v3 detail");
        assert!(
            !detail
                .problems
                .iter()
                .any(|p| p == super::official::TAMPERED_OFFICIAL)
        );
    }
    assert_eq!(
        fresh.intact_hash_passes(),
        1,
        "steady-state UI queries must reuse the cached verification"
    );

    let binary = fresh.official_root().join("cli/bin/ardia");
    std::fs::write(&binary, "#!/bin/sh\necho tampered\n").unwrap();

    let after_tamper = fresh.official_plugins();
    assert_eq!(after_tamper[0].state, OfficialPluginState::Available);
    assert_eq!(fresh.intact_hash_passes(), 2);

    let detail = fresh.official_detail("cli").expect("v3 detail");
    assert!(
        detail
            .problems
            .iter()
            .any(|p| p == super::official::TAMPERED_OFFICIAL)
    );
    for _ in 0..5 {
        let listed = fresh.official_plugins();
        assert_eq!(listed[0].state, OfficialPluginState::Available);
    }
    assert_eq!(fresh.intact_hash_passes(), 2);

    std::fs::remove_dir_all(fresh.official_root().join("cli")).unwrap();
    let after_remove = fresh.official_plugins();
    assert_eq!(after_remove[0].state, OfficialPluginState::Available);
    assert_eq!(fresh.intact_hash_passes(), 2);
}

#[test]
fn start_hashes_an_enabled_official_plugin_once_and_serves_the_ui_from_that_verification() {
    let bench = bench();
    let good = archive("1.0.0", "");
    bench.manager.set_official_catalog(vec![entry(&good, None)]);
    bench
        .manager
        .install_official_archive("cli", &super::official::tests::saved(&bench, &good))
        .unwrap();
    bench.manager.discover();
    assert_eq!(
        bench.manager.set_grant(
            "cli",
            ardia_ui::plugins::disclosure::AccessToggle::Enabled,
            true
        ),
        Ok(true)
    );
    assert!(!bench.manager.is_running("cli"));
    bench.manager.reset_intact_hash_passes();

    bench.manager.start();
    assert!(bench.manager.is_running("cli"));
    assert_eq!(
        bench.manager.intact_hash_passes_during_discovery(),
        0,
        "the Discovery timing never pays for a package hash"
    );
    assert_eq!(
        bench.manager.intact_hash_passes(),
        1,
        "launching, linking programs and warming the cache share one hash of the package"
    );

    let listed = bench.manager.official_plugins();
    assert_eq!(listed[0].state, OfficialPluginState::Installed);
    let detail = bench.manager.official_detail("cli").expect("v3 detail");
    assert!(
        !detail
            .problems
            .iter()
            .any(|p| p == super::official::TAMPERED_OFFICIAL)
    );
    assert_eq!(bench.manager.intact_hash_passes(), 1);
    bench.manager.shutdown();
}

#[test]
fn start_verifies_an_installed_official_plugin_that_will_not_launch_before_the_ui_asks() {
    let bench = bench();
    let good = archive("1.0.0", "");
    bench.manager.set_official_catalog(vec![entry(&good, None)]);
    bench
        .manager
        .install_official_archive("cli", &super::official::tests::saved(&bench, &good))
        .unwrap();
    let catalog = bench.manager.official_catalog();
    bench.manager.shutdown();

    let fresh = Manager::new(
        super::manager::ManagerConfig::isolated(&bench.data, &bench.config, true),
        Arc::new(super::test_support::NoBrowser),
        Arc::new(super::test_support::Quiet),
    );
    fresh.set_official_catalog(catalog);
    fresh.start();
    assert!(!fresh.is_running("cli"));
    assert_eq!(fresh.intact_hash_passes_during_discovery(), 0);
    assert_eq!(fresh.intact_hash_passes(), 1);

    assert_eq!(
        fresh.official_plugins()[0].state,
        OfficialPluginState::Installed
    );
    assert_eq!(
        fresh.intact_hash_passes(),
        1,
        "the UI query reuses the launch warm-up"
    );
    fresh.shutdown();
}

#[test]
fn safe_mode_start_still_verifies_an_enabled_official_plugin_it_will_not_launch() {
    let bench = bench();
    let good = archive("1.0.0", "");
    bench.manager.set_official_catalog(vec![entry(&good, None)]);
    bench
        .manager
        .install_official_archive("cli", &super::official::tests::saved(&bench, &good))
        .unwrap();
    bench.manager.discover();
    assert_eq!(
        bench.manager.set_grant(
            "cli",
            ardia_ui::plugins::disclosure::AccessToggle::Enabled,
            true
        ),
        Ok(true)
    );
    assert!(
        bench
            .manager
            .enter_safe_mode(super::safe_mode::SafeModeReason::Inspector)
    );
    bench.manager.reset_intact_hash_passes();

    bench.manager.start();
    assert!(!bench.manager.is_running("cli"));
    assert_eq!(bench.manager.intact_hash_passes_during_discovery(), 0);
    assert_eq!(bench.manager.intact_hash_passes(), 1);

    assert_eq!(
        bench.manager.official_plugins()[0].state,
        OfficialPluginState::Installed
    );
    assert_eq!(bench.manager.intact_hash_passes(), 1);
    bench.manager.shutdown();
}

#[test]
fn programs_link_from_a_fresh_hash_when_the_folder_changes_after_launch_verification() {
    let bench = bench();
    let good = archive("1.0.0", "");
    bench.manager.set_official_catalog(vec![entry(&good, None)]);
    bench
        .manager
        .install_official_archive("cli", &super::official::tests::saved(&bench, &good))
        .unwrap();
    bench.manager.discover();
    assert_eq!(
        bench.manager.set_grant(
            "cli",
            ardia_ui::plugins::disclosure::AccessToggle::Enabled,
            true
        ),
        Ok(true)
    );
    bench.manager.start();
    assert!(bench.manager.is_running("cli"));

    bench.manager.reset_intact_hash_passes();
    let untouched = bench.manager.link_programs_after_launch_check("cli", || {});
    assert!(
        matches!(&untouched, Some(LinkState::Linked { failed, .. }) if failed.is_empty()),
        "{untouched:?}"
    );
    assert_eq!(
        bench.manager.intact_hash_passes(),
        1,
        "an unchanged folder links from the launch hash"
    );

    let program = bench.manager.official_root().join("cli/bin/ardia");
    bench.manager.reset_intact_hash_passes();
    let changed = bench.manager.link_programs_after_launch_check("cli", || {
        std::fs::write(&program, "#!/bin/sh\necho changed after the launch check\n").unwrap();
    });
    assert_eq!(
        changed,
        Some(LinkState::Failed(SPOOFED_OFFICIAL.to_owned())),
        "a folder that changed after the launch check is hashed again and refused"
    );
    assert_eq!(bench.manager.intact_hash_passes(), 2);
    bench.manager.shutdown();
}
