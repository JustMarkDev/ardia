use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use super::super::migrate::Migration;
use super::super::programs_tests::{Bench, bench, launcher};
use super::*;
use crate::plugins::folders::OFFICIAL_FOLDER;
use crate::plugins::folders::PinEntry;
use crate::plugins::legacy_install::{KNOWN_ROOTS, LegacySpec};
use crate::plugins::official::tests::{Entry, file, gz, pin_entry, sha, tar};
use crate::plugins::official::{FetchFailure, Limits, Store, folder_id, verify_and_publish};
use crate::plugins::records::approval_hash;

pub fn cli_manifest(version: &str, extra_caps: &str) -> String {
    format!(
        r#"{{"manifest":3,"id":"cli","name":"Command Line","version":"{version}","official":true,"capabilities":{{"programs":true{extra_caps}}},"contributes":{{"programs":[{{"name":"ardia","path":"bin/ardia","claim":true}}]}}}}"#
    )
}

pub fn archive(version: &str, extra_caps: &str) -> Vec<u8> {
    let text = cli_manifest(version, extra_caps);
    gz(&tar(&[
        Entry {
            path: "cli/",
            body: b"",
            mode: 0o755,
            kind: b'5',
        },
        Entry {
            path: "cli/bin/",
            body: b"",
            mode: 0o755,
            kind: b'5',
        },
        file("cli/plugin.json", text.as_bytes()),
        Entry {
            path: "cli/bin/ardia",
            body: b"#!/bin/sh\necho new\n",
            mode: 0o755,
            kind: b'0',
        },
    ]))
}

pub fn entry(bytes: &[u8], legacy: Option<LegacySpec>) -> PinEntry {
    PinEntry {
        name: "cli".into(),
        title: "Command Line".into(),
        icon: "terminal.fill".into(),
        version: "1.0.0".into(),
        sha256: sha(bytes),
        trusted: Vec::new(),
        preselected: true,
        blurb: "Drive Ardia from your terminal.".into(),
        file: Some("cli.tar.gz".into()),
        url: Some("https://example.invalid/cli.tar.gz".into()),
        reserved_programs: vec!["ardia".into()],
        example: None,
        legacy_install: legacy,
        v3: true,
    }
}

pub fn saved(bench: &Bench, bytes: &[u8]) -> PathBuf {
    let path = bench
        .scratch
        .root
        .join(format!("cli-{}.tar.gz", sha(bytes)));
    std::fs::write(&path, bytes).unwrap();
    path
}

pub struct Served(pub Vec<u8>);

impl Download for Served {
    fn download(
        &self,
        _url: &str,
        to: &Path,
        _cancel: &Arc<AtomicBool>,
        _progress: &mut dyn FnMut(u64, u64),
        _limits: &Limits,
    ) -> Result<(), FetchFailure> {
        std::fs::write(to, &self.0).unwrap();
        Ok(())
    }
}

pub fn record_v2(data: &Path, approved: &str) {
    let record = serde_json::json!({
        "version": 1,
        "plugins": { "cli": { "enabled": true, "approved": approved } }
    });
    std::fs::write(data.join("plugins.json"), record.to_string()).unwrap();
}

pub fn install_v2(bench: &Bench) -> String {
    install_v2_with_control(bench, true)
}

fn install_v2_with_control(bench: &Bench, control: bool) -> String {
    let text = serde_json::json!({
        "manifest": 2, "name": "cli", "version": "0.7.0", "official": true,
        "permissions": {"control": control},
        "contributes": {"programs": [{"name": "ardia"}]}
    })
    .to_string();
    let bytes = gz(&tar(&[
        Entry {
            path: "cli/",
            body: b"",
            mode: 0o755,
            kind: b'5',
        },
        file("cli/plugin.json", text.as_bytes()),
    ]));
    let legacy = PinEntry {
        version: "0.7.0".into(),
        ..pin_entry("cli", &bytes)
    };
    let archive = bench.scratch.root.join("cli-v2.tar.gz");
    std::fs::write(&archive, &bytes).unwrap();
    let store = Store::new(bench.data.join(OFFICIAL_FOLDER));
    let scratch = store.make_scratch("cli", ".fetch-").unwrap();
    verify_and_publish(
        &legacy,
        std::slice::from_ref(&legacy),
        &archive,
        &scratch,
        &store,
    )
    .unwrap();
    assert!(store.activate("cli", &legacy.sha256));
    let mut catalog = bench.manager.official_catalog();
    for pinned in catalog.iter_mut().filter(|pinned| pinned.name == "cli") {
        pinned.trusted.push(legacy.sha256.clone());
    }
    bench.manager.set_official_catalog(catalog);
    approval_hash(&text, &folder_id(&legacy.sha256))
}

pub fn approve_v2(bench: &Bench) {
    let approved = install_v2(bench);
    record_v2(&bench.data, &approved);
}

#[test]
fn a_matching_archive_installs_and_a_mismatched_one_never_touches_the_plugins_folder() {
    let bench = bench();
    let good = archive("1.0.0", "");
    let other = archive("9.9.9", "");
    bench.manager.set_official_catalog(vec![entry(&good, None)]);
    let wrong = bench
        .manager
        .install_official_archive("cli", &saved(&bench, &other))
        .unwrap_err();
    assert!(wrong.contains("doesn't match"), "{wrong}");
    let root = bench.manager.official_root();
    assert!(!root.exists(), "nothing was written before the check");
    assert!(read_receipts(&bench.data).is_empty());
    let installed = bench
        .manager
        .install_official_archive("cli", &saved(&bench, &good))
        .unwrap();
    assert_eq!(installed.version, "1.0.0");
    assert_eq!(installed.previous, None);
    assert_eq!(installed.folder, root.join("cli"));
    assert!(root.join("cli/bin/ardia").is_file());
    let leftovers: Vec<String> = std::fs::read_dir(&root)
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .collect();
    assert_eq!(leftovers, vec!["cli"]);
    assert_eq!(read_receipts(&bench.data)["cli"].sha256, sha(&good));
    assert!(bench.manager.is_verified_official("cli"));
    std::fs::write(root.join("cli/bin/ardia"), "#!/bin/sh\necho tampered\n").unwrap();
    assert!(
        !bench.manager.is_verified_official("cli"),
        "a changed copy isn't trusted"
    );
    assert!(bench.manager.uninstall_official("cli").is_ok());
    assert!(!root.join("cli").exists());
    assert!(read_receipts(&bench.data).is_empty());
}

#[test]
fn a_standalone_command_tarball_never_installs_as_the_plugin_even_with_its_sha_pinned() {
    let bench = bench();
    let standalone = gz(&tar(&[
        Entry {
            path: "ardia-cli-1.0.0/",
            body: b"",
            mode: 0o755,
            kind: b'5',
        },
        Entry {
            path: "ardia-cli-1.0.0/bin/ardia",
            body: b"#!/bin/sh\necho standalone\n",
            mode: 0o755,
            kind: b'0',
        },
    ]));
    bench
        .manager
        .set_official_catalog(vec![entry(&standalone, None)]);
    let refused = bench
        .manager
        .install_official_archive("cli", &saved(&bench, &standalone))
        .unwrap_err();
    assert!(refused.contains("isn't inside cli/"), "{refused}");
    let root = bench.manager.official_root();
    assert!(!root.join("cli").exists());
    assert!(read_receipts(&bench.data).is_empty());

    let plugin = archive("1.0.0", "");
    bench
        .manager
        .set_official_catalog(vec![entry(&plugin, None)]);
    let installed = bench
        .manager
        .install_official_archive("cli", &saved(&bench, &plugin))
        .unwrap();
    assert_eq!(installed.folder, root.join("cli"));
    assert!(root.join("cli/plugin.json").is_file());
    assert!(bench.manager.is_verified_official("cli"));
}

#[test]
fn a_users_own_folder_by_that_name_is_left_alone() {
    let bench = bench();
    let good = archive("1.0.0", "");
    bench.manager.set_official_catalog(vec![entry(&good, None)]);
    let mine = bench.manager.official_root().join("cli");
    std::fs::create_dir_all(&mine).unwrap();
    std::fs::write(mine.join("notes.txt"), "mine").unwrap();
    let refused = bench
        .manager
        .install_official_archive("cli", &saved(&bench, &good))
        .unwrap_err();
    assert_eq!(refused, FOLDER_TAKEN);
    assert_eq!(
        std::fs::read_to_string(mine.join("notes.txt")).unwrap(),
        "mine"
    );
    let unknown = bench
        .manager
        .install_official_archive("nope", &mine)
        .unwrap_err();
    assert_eq!(unknown, NOT_IN_CATALOG);
}

#[test]
fn a_first_install_never_replaces_a_folder_that_appeared_meanwhile() {
    let dir = tempfile::tempdir().unwrap();
    let stage = dir.path().join(".cli.staging");
    let target = dir.path().join("cli");
    std::fs::create_dir_all(&stage).unwrap();
    std::fs::write(stage.join("plugin.json"), "{}").unwrap();
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(target.join("notes.txt"), "mine").unwrap();
    assert_eq!(place_first(&stage, &target), Err(FOLDER_TAKEN.to_owned()));
    assert_eq!(
        std::fs::read_to_string(target.join("notes.txt")).unwrap(),
        "mine"
    );
    assert!(stage.join("plugin.json").is_file());
    std::fs::remove_dir_all(&target).unwrap();
    assert_eq!(place_first(&stage, &target), Ok(()));
    assert!(target.join("plugin.json").is_file());
}

#[test]
fn updates_download_only_when_the_catalog_moves_and_verify_every_time() {
    let bench = bench();
    let first = archive("1.0.0", "");
    bench
        .manager
        .set_official_catalog(vec![entry(&first, None)]);
    let installed = bench
        .manager
        .update_official("cli", &Served(first.clone()))
        .unwrap()
        .unwrap();
    assert_eq!(installed.version, "1.0.0");
    assert_eq!(
        bench
            .manager
            .update_official("cli", &Served(first))
            .unwrap(),
        None
    );
    let second = archive("1.1.0", "");
    bench
        .manager
        .set_official_catalog(vec![entry(&second, None)]);
    let tampered = bench
        .manager
        .update_official("cli", &Served(archive("6.6.6", "")))
        .unwrap_err();
    assert!(tampered.contains("doesn't match"), "{tampered}");
    let updated = bench
        .manager
        .update_official("cli", &Served(second))
        .unwrap()
        .unwrap();
    assert_eq!(updated.version, "1.1.0");
    assert_eq!(updated.previous.as_deref(), Some("1.0.0"));
    assert!(bench.manager.is_verified_official("cli"));
}

pub fn migration_app(bench: &mut Bench) -> Arc<crate::coordinator::AppCoordinator> {
    let (store, _) =
        ardia_state::BrowserStore::open(ardia_state::DataDir::new(&bench.data), Default::default())
            .unwrap();
    let app = crate::coordinator::AppCoordinator::new(
        Arc::new(store),
        Arc::new(ardia_engine::MockBrowserEngine::started()),
        crate::CoordinatorConfig::default(),
    );
    let catalog = bench.manager.official_catalog();
    bench.manager = super::super::create(&app, &bench.data, true);
    bench
        .manager
        .set_program_places(Ok(super::super::programs::v3_places(
            bench.scratch.places.clone(),
        )));
    bench.manager.set_official_catalog(catalog);
    *app.plugins_v3.lock() = Some(Arc::clone(&bench.manager));
    app
}

fn migration_bench(control: bool) -> (Bench, Arc<crate::coordinator::AppCoordinator>) {
    let mut bench = bench();
    let app = migration_app(&mut bench);
    app.set_control_by_app(false);
    let good = archive("1.0.0", "");
    bench.manager.set_official_catalog(vec![entry(&good, None)]);
    let approval = install_v2_with_control(&bench, control);
    record_v2(&bench.data, &approval);
    bench
        .manager
        .set_official_transport(Some(Arc::new(Served(good))));
    (bench, app)
}

#[test]
fn command_line_relaunch_recovers_the_old_default_and_saves_it_without_overriding_stop() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let save = |app: Arc<crate::coordinator::AppCoordinator>| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        assert!(app.store().save_and_close_by(deadline).succeeded);
        app.retire_plugins_v3();
    };
    let (mut bench, app) = migration_bench(true);
    bench.manager.start();
    assert!(bench.manager.is_running("cli"));
    save(app);
    std::fs::write(
        bench.data.join("session.json"),
        r#"{"version":11,"settings":{"cliControl":false}}"#,
    )
    .unwrap();

    let app = migration_app(&mut bench);
    assert!(!app.program_control_on());
    bench.manager.start();
    assert!(bench.manager.is_running("cli"));
    assert!(app.program_control_on());
    save(app);

    let app = migration_app(&mut bench);
    assert!(app.program_control_on());
    app.stop_program_control_now();
    save(app);

    let app = migration_app(&mut bench);
    bench.manager.start();
    assert!(bench.manager.is_running("cli"));
    assert!(!app.program_control_on());
    app.retire_plugins_v3();
}

#[test]
fn command_line_updates_restore_an_automatic_off_but_respect_stop() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (bench, app) = migration_bench(true);
    bench.manager.start();
    assert!(app.program_control_on());
    for (version, stopped, automatic) in [
        ("1.1.0", false, false),
        ("1.2.0", true, false),
        ("1.3.0", false, true),
        ("1.4.0", true, true),
    ] {
        if stopped {
            app.stop_program_control_now();
        } else {
            app.set_control_by_app(false);
        }
        let update = archive(version, "");
        bench.manager.set_official_catalog(vec![PinEntry {
            version: version.into(),
            ..entry(&update, None)
        }]);
        if automatic {
            bench
                .manager
                .set_official_transport(Some(Arc::new(Served(update))));
            assert_eq!(
                bench.manager.update_officials_at_start().get("cli"),
                Some(&Ok(()))
            );
        } else {
            bench
                .manager
                .deliver_official("cli", &Served(update))
                .unwrap()
                .unwrap();
        }
        assert_eq!(
            bench.manager.running("cli").unwrap().manifest.version,
            version
        );
        assert!(bench.manager.is_running("cli"));
        assert_eq!(app.program_control_on(), !stopped);
    }
    app.retire_plugins_v3();
}

#[test]
fn command_line_migration_waits_for_safe_mode_and_respects_stop_while_paused() {
    for stopped in [true, false] {
        let _scope = crate::control_scope::ControlScope::isolated();
        let (bench, app) = migration_bench(true);
        bench
            .manager
            .enter_safe_mode(super::super::safe_mode::SafeModeReason::Inspector);
        bench.manager.start();
        assert!(!bench.manager.is_running("cli"));
        assert!(!app.program_control_on());
        if stopped {
            app.stop_program_control_now();
        }
        bench.manager.exit_safe_mode().unwrap();
        assert!(bench.manager.is_running("cli"));
        assert_eq!(app.program_control_on(), !stopped);
        let book = super::super::grants::GrantBook::load(&bench.data);
        let cli = manifest::parse(&cli_manifest("1.0.0", "")).unwrap();
        assert!(book.pending_control_grant(&cli).is_none());
        app.retire_plugins_v3();
    }
}

#[test]
fn command_line_migration_retries_after_quit_rejects_restoration() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (mut bench, app) = migration_bench(true);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    assert!(app.store().save_and_close_by(deadline).succeeded);
    bench.manager.start();
    assert!(bench.manager.is_running("cli"));
    assert!(!app.program_control_on());
    app.retire_plugins_v3();
    drop(app);

    let app = migration_app(&mut bench);
    bench.manager.start();
    assert!(bench.manager.is_running("cli"));
    assert!(
        app.program_control_on(),
        "retry the rejected control restore on relaunch"
    );
    app.retire_plugins_v3();
}

#[test]
fn command_line_migration_survives_a_failed_start_and_restores_only_once() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (mut bench, app) = migration_bench(true);
    let storage = super::super::host::storage::storage_dir(&bench.data, "cli");
    std::fs::create_dir_all(storage.parent().unwrap()).unwrap();
    std::fs::write(&storage, b"blocked").unwrap();
    bench.manager.start();
    assert!(!bench.manager.is_running("cli"));
    assert!(!app.program_control_on());
    assert!(
        bench
            .manager
            .official_detail("cli")
            .unwrap()
            .problems
            .iter()
            .any(|p| p.contains("storage"))
    );
    std::fs::remove_file(storage).unwrap();
    app.retire_plugins_v3();
    drop(app);
    let app = migration_app(&mut bench);
    bench.manager.start();
    assert!(bench.manager.is_running("cli"));
    assert!(app.program_control_on());
    app.set_control_by_app(false);
    bench.manager.disable("cli");
    bench.manager.enable("cli").unwrap();
    assert!(!app.program_control_on());
    app.retire_plugins_v3();
}

fn settle(manager: &super::super::Manager) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !manager.settled() {
        assert!(
            std::time::Instant::now() < deadline,
            "the plugin work never settled"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn command_line_start_failure_survives_rediscovery_until_disable_or_a_clean_start() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (bench, app) = migration_bench(true);
    let storage = super::super::host::storage::storage_dir(&bench.data, "cli");
    std::fs::create_dir_all(storage.parent().unwrap()).unwrap();
    std::fs::write(&storage, b"blocked").unwrap();
    fn reports_storage(manager: &super::super::Manager) -> bool {
        manager
            .official_detail("cli")
            .unwrap()
            .problems
            .iter()
            .any(|p| p.contains("storage"))
    }
    bench.manager.start();
    assert!(!bench.manager.is_running("cli"));
    assert!(reports_storage(&bench.manager));
    bench.manager.discover();
    assert!(
        reports_storage(&bench.manager),
        "a rediscovery with an unchanged plugin.json keeps the start failure"
    );
    assert!(bench.manager.enable("cli").is_err());
    bench.manager.disable("cli");
    assert!(
        !reports_storage(&bench.manager),
        "turning the plugin off drops its stale start failure"
    );
    assert!(bench.manager.enable("cli").is_err());
    bench.manager.discover();
    assert!(reports_storage(&bench.manager));
    let reviewed = bench.manager.official_detail("cli").unwrap().access_hash;
    let enabled = ardia_ui::plugins::disclosure::AccessToggle::Enabled;
    assert!(bench.manager.set_toggle("cli", enabled, false, &reviewed));
    settle(&bench.manager);
    assert!(
        !reports_storage(&bench.manager),
        "turning the plugin off in Settings drops its stale start failure"
    );
    std::fs::remove_file(&storage).unwrap();
    assert!(bench.manager.set_toggle("cli", enabled, true, &reviewed));
    settle(&bench.manager);
    bench.manager.discover();
    assert!(bench.manager.is_running("cli"));
    assert!(
        bench
            .manager
            .official_detail("cli")
            .unwrap()
            .problems
            .is_empty(),
        "a clean start drops the start failure"
    );
    app.retire_plugins_v3();
}

#[test]
fn a_failed_access_save_survives_rediscovery_until_a_save_lands() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (bench, app) = migration_bench(true);
    bench.manager.start();
    assert!(bench.manager.is_running("cli"));
    fn reports_unsaved(manager: &super::super::Manager) -> bool {
        manager
            .official_detail("cli")
            .unwrap()
            .problems
            .iter()
            .any(|p| p.contains("couldn't save plugin access"))
    }
    let grants = bench
        .data
        .join(super::super::grants::GRANTS_FOLDER)
        .join(super::super::grants::GRANTS_FILE);
    let saved = std::fs::read(&grants).unwrap();
    std::fs::remove_file(&grants).unwrap();
    std::fs::create_dir_all(grants.join("blocked")).unwrap();
    let reviewed = bench.manager.official_detail("cli").unwrap().access_hash;
    bench.manager.set_toggle(
        "cli",
        ardia_ui::plugins::disclosure::AccessToggle::Enabled,
        false,
        &reviewed,
    );
    settle(&bench.manager);
    assert!(!bench.manager.is_running("cli"));
    assert!(reports_unsaved(&bench.manager));
    bench.manager.discover();
    assert!(
        reports_unsaved(&bench.manager),
        "a rediscovery with an unchanged plugin.json keeps the save failure"
    );
    std::fs::remove_dir_all(&grants).unwrap();
    std::fs::write(&grants, saved).unwrap();
    assert!(bench.manager.set_toggle(
        "cli",
        ardia_ui::plugins::disclosure::AccessToggle::Enabled,
        true,
        &reviewed,
    ));
    assert!(
        !reports_unsaved(&bench.manager),
        "a save that lands drops the save failure"
    );
    settle(&bench.manager);
    assert!(bench.manager.is_running("cli"));
    assert!(!reports_unsaved(&bench.manager));
    app.retire_plugins_v3();
}

#[test]
fn an_inspector_grant_write_that_lands_clears_an_earlier_unsaved_warning() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (bench, app) = migration_bench(true);
    bench.manager.start();
    assert!(bench.manager.is_running("cli"));
    let unsaved = |manager: &super::super::Manager| {
        manager
            .official_detail("cli")
            .unwrap()
            .problems
            .iter()
            .any(|p| p.contains("couldn't save plugin access"))
    };
    let grants = bench
        .data
        .join(super::super::grants::GRANTS_FOLDER)
        .join(super::super::grants::GRANTS_FILE);
    let kept = std::fs::read(&grants).unwrap();
    std::fs::remove_file(&grants).unwrap();
    std::fs::create_dir_all(grants.join("blocked")).unwrap();
    let reviewed = bench.manager.official_detail("cli").unwrap().access_hash;
    let enabled = ardia_ui::plugins::disclosure::AccessToggle::Enabled;
    bench.manager.set_toggle("cli", enabled, false, &reviewed);
    settle(&bench.manager);
    assert!(unsaved(&bench.manager));
    std::fs::remove_dir_all(&grants).unwrap();
    std::fs::write(&grants, kept).unwrap();
    assert_eq!(bench.manager.set_grant("cli", enabled, true), Ok(true));
    assert!(
        !unsaved(&bench.manager),
        "a grant write from the Inspector that lands drops the unsaved warning"
    );
    bench.manager.discover();
    assert!(!unsaved(&bench.manager));
    app.retire_plugins_v3();
}

#[test]
fn command_line_migration_restores_control_unless_the_person_stopped_it() {
    for (control, stopped) in [(true, true), (false, false), (true, false)] {
        let _scope = crate::control_scope::ControlScope::isolated();
        let (bench, app) = migration_bench(control);
        if stopped {
            app.stop_program_control_now();
        }
        bench.manager.start();
        assert!(bench.manager.is_running("cli"));
        assert_eq!(app.program_control_on(), control && !stopped);
        assert_eq!(
            app.store()
                .snapshot()
                .settings_meta
                .chosen_here(crate::program_control::CONTROL_KEY),
            stopped
        );
        app.retire_plugins_v3();
    }
}

#[test]
fn a_v2_approval_carries_over_once_and_only_to_a_verified_official_copy() {
    let bench = bench();
    let good = archive("1.0.0", r#","process":true"#);
    bench.manager.set_official_catalog(vec![entry(&good, None)]);
    bench
        .manager
        .install_official_archive("cli", &saved(&bench, &good))
        .unwrap();
    assert!(
        !bench.manager.is_running("cli"),
        "never on before a decision"
    );
    assert_eq!(
        bench.manager.migrate_official_v2("cli").unwrap(),
        Migration::NotApproved
    );
    approve_v2(&bench);
    let folder = bench.manager.official_root().join("cli/bin/ardia");
    let kept = std::fs::read(&folder).unwrap();
    std::fs::write(&folder, "#!/bin/sh\necho swapped\n").unwrap();
    assert!(matches!(
        bench.manager.migrate_official_v2("cli").unwrap(),
        Migration::NeedsReview(_)
    ));
    std::fs::write(&folder, &kept).unwrap();
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        bench.manager.migrate_official_v2("cli").unwrap(),
        Migration::Migrated
    );
    let ctx = bench
        .manager
        .running("cli")
        .expect("running after migration");
    assert!(ctx.effective.enabled && ctx.effective.subprocesses);
    assert!(std::fs::symlink_metadata(launcher(&bench.scratch, "ardia")).is_ok());
    assert_eq!(
        bench.manager.program_status("cli").unwrap()["state"],
        "linked"
    );
    assert_eq!(
        bench.manager.migrate_official_v2("cli").unwrap(),
        Migration::Already
    );
    bench.manager.disable("cli");
    bench
        .manager
        .set_grant(
            "cli",
            ardia_ui::plugins::disclosure::AccessToggle::Enabled,
            false,
        )
        .unwrap();
    assert_eq!(
        bench.manager.migrate_official_v2("cli").unwrap(),
        Migration::TurnedOff
    );
}

#[test]
fn v2_approval_never_silently_grants_new_v3_capabilities() {
    for extra in [r#","net":["https://api.example.com"]"#, r#","chrome":true"#] {
        let bench = bench();
        let expanded = archive("1.0.0", extra);
        bench
            .manager
            .set_official_catalog(vec![entry(&expanded, None)]);
        bench
            .manager
            .install_official_archive("cli", &saved(&bench, &expanded))
            .unwrap();
        approve_v2(&bench);
        assert!(
            matches!(
                bench.manager.migrate_official_v2("cli").unwrap(),
                Migration::NeedsReview(_)
            ),
            "expected review for {extra}"
        );
        assert!(!bench.manager.is_running("cli"));
    }
}

#[test]
fn the_old_shell_install_is_adopted_into_the_v3_copy() {
    let bench = bench();
    let home = bench.scratch.root.join("cli-home");
    let old_bin = home.join("0.6.0").join("bin");
    std::fs::create_dir_all(&old_bin).unwrap();
    std::fs::write(old_bin.join("ardia"), "#!/bin/sh\necho old\n").unwrap();
    std::fs::set_permissions(
        old_bin.join("ardia"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    symlink("0.6.0", home.join("current")).unwrap();
    std::fs::create_dir_all(&bench.scratch.places.bin_dir).unwrap();
    symlink(
        home.join("current").join("bin").join("ardia"),
        launcher(&bench.scratch, "ardia"),
    )
    .unwrap();
    let spec = LegacySpec {
        program: "ardia".into(),
        root: KNOWN_ROOTS[0].into(),
        current: "current".into(),
    };
    let good = archive("1.0.0", "");
    bench
        .manager
        .set_official_catalog(vec![entry(&good, Some(spec))]);
    bench
        .manager
        .programs()
        .set_legacy_home(Some(home.display().to_string()));
    bench
        .manager
        .install_official_archive("cli", &saved(&bench, &good))
        .unwrap();
    approve_v2(&bench);
    assert_eq!(
        bench.manager.migrate_official_v2("cli").unwrap(),
        Migration::Migrated
    );
    let managed = bench.scratch.root.join("ProgramsV3/cli/current");
    assert_eq!(std::fs::read_link(home.join("current")).unwrap(), managed);
    let now = std::fs::read_link(launcher(&bench.scratch, "ardia")).unwrap();
    assert!(
        now.starts_with(bench.scratch.root.join("ProgramsV3/cli")),
        "{now:?}"
    );
}

#[test]
fn an_update_whose_receipt_cant_be_written_puts_the_earlier_copy_back() {
    let bench = bench();
    let first = archive("1.0.0", "");
    bench
        .manager
        .set_official_catalog(vec![entry(&first, None)]);
    bench
        .manager
        .install_official_archive("cli", &saved(&bench, &first))
        .unwrap();
    let second = archive("1.1.0", "");
    bench
        .manager
        .set_official_catalog(vec![entry(&second, None)]);
    let blocker =
        receipts_path(&bench.data).with_extension(format!("json.{}.tmp", std::process::id()));
    std::fs::create_dir_all(&blocker).unwrap();
    let failed = bench
        .manager
        .install_official_archive("cli", &saved(&bench, &second))
        .unwrap_err();
    assert!(failed.contains("couldn't record"), "{failed}");
    let root = bench.manager.official_root();
    let kept = std::fs::read_to_string(root.join("cli/plugin.json")).unwrap();
    assert!(kept.contains(r#""version":"1.0.0""#), "{kept}");
    assert_eq!(read_receipts(&bench.data)["cli"].version, "1.0.0");
    let leftovers: Vec<String> = std::fs::read_dir(&root)
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .collect();
    assert_eq!(leftovers, vec!["cli"]);
}

fn shown(manager: &super::super::Manager) -> Vec<String> {
    manager.official_detail("cli").unwrap().problems
}

fn listed(manager: &super::super::Manager, needle: &str) -> bool {
    shown(manager).iter().any(|p| p.contains(needle))
}

fn block_grants(bench: &Bench) -> (PathBuf, Vec<u8>) {
    let grants = bench
        .data
        .join(super::super::grants::GRANTS_FOLDER)
        .join(super::super::grants::GRANTS_FILE);
    let kept = std::fs::read(&grants).unwrap();
    std::fs::remove_file(&grants).unwrap();
    std::fs::create_dir_all(grants.join("blocked")).unwrap();
    (grants, kept)
}

fn unblock_grants((grants, kept): (PathBuf, Vec<u8>)) {
    std::fs::remove_dir_all(&grants).unwrap();
    std::fs::write(&grants, kept).unwrap();
}

const UNSAVED: &str = "couldn't save plugin access";

fn add_alpha(bench: &Bench) {
    let other = bench.manager.roots()[0].0.join("alpha");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(
        other.join("plugin.json"),
        r#"{"manifest":3,"id":"alpha","name":"Alpha","main":"main.ts"}"#,
    )
    .unwrap();
    std::fs::write(other.join("main.ts"), "").unwrap();
    bench.manager.discover();
}

#[test]
fn a_save_failure_reported_after_a_newer_save_landed_leaves_no_unsaved_problem() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (bench, app) = migration_bench(true);
    bench.manager.start();
    add_alpha(&bench);
    let enabled = ardia_ui::plugins::disclosure::AccessToggle::Enabled;
    let blocked = block_grants(&bench);
    let late = bench.manager.set_grant("cli", enabled, false).unwrap_err();
    let failed_at = bench.manager.grants_landed();
    unblock_grants(blocked);
    assert_eq!(bench.manager.set_grant("alpha", enabled, true), Ok(true));
    let on_disk = super::super::grants::GrantBook::load(&bench.data);
    assert!(!on_disk.get("cli").unwrap().is_enabled());
    bench.manager.report("cli", &late, failed_at);
    assert!(
        !listed(&bench.manager, UNSAVED),
        "a newer save already put cli's change on disk: {:?}",
        shown(&bench.manager)
    );
    app.retire_plugins_v3();
}

#[test]
fn a_late_save_failure_report_stays_clear_after_a_landed_save_and_a_newer_failure() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (bench, app) = migration_bench(true);
    bench.manager.start();
    add_alpha(&bench);
    let enabled = ardia_ui::plugins::disclosure::AccessToggle::Enabled;
    let blocked = block_grants(&bench);
    let late = bench.manager.set_grant("cli", enabled, false).unwrap_err();
    let failed_at = bench.manager.grants_landed();
    unblock_grants(blocked);
    assert_eq!(bench.manager.set_grant("alpha", enabled, true), Ok(true));
    let blocked = block_grants(&bench);
    assert!(bench.manager.set_grant("alpha", enabled, false).is_err());
    unblock_grants(blocked);
    let on_disk = super::super::grants::GrantBook::load(&bench.data);
    assert!(!on_disk.get("cli").unwrap().is_enabled());
    bench.manager.report("cli", &late, failed_at);
    assert!(
        !listed(&bench.manager, UNSAVED),
        "cli's change reached disk with alpha's save, even though a later save failed: {:?}",
        shown(&bench.manager)
    );
    app.retire_plugins_v3();
}

#[test]
fn a_clean_start_keeps_an_access_save_that_never_reached_disk() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (bench, app) = migration_bench(true);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    assert!(app.store().save_and_close_by(deadline).succeeded);
    bench.manager.start();
    assert!(bench.manager.is_running("cli"));
    let cli = manifest::parse(&cli_manifest("1.0.0", "")).unwrap();
    let on_disk = super::super::grants::GrantBook::load(&bench.data);
    assert!(on_disk.pending_control_grant(&cli).is_some());
    let blocked = block_grants(&bench);
    assert!(!bench.manager.turn_on_with_access("cli", None));
    assert!(listed(&bench.manager, UNSAVED));
    bench.manager.reload("cli").unwrap();
    assert!(bench.manager.is_running("cli"));
    assert!(
        listed(&bench.manager, UNSAVED),
        "a clean start keeps a save that never reached disk: {:?}",
        shown(&bench.manager)
    );
    unblock_grants(blocked);
    app.retire_plugins_v3();
}

#[test]
fn a_landed_save_clears_every_plugins_unsaved_access_problem() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (bench, app) = migration_bench(true);
    bench.manager.start();
    assert!(bench.manager.is_running("cli"));
    add_alpha(&bench);
    let blocked = block_grants(&bench);
    let reviewed = bench.manager.official_detail("cli").unwrap().access_hash;
    let enabled = ardia_ui::plugins::disclosure::AccessToggle::Enabled;
    bench.manager.set_toggle("cli", enabled, false, &reviewed);
    settle(&bench.manager);
    assert!(!bench.manager.is_running("cli"));
    assert!(listed(&bench.manager, UNSAVED));
    unblock_grants(blocked);
    assert_eq!(bench.manager.set_grant("alpha", enabled, true), Ok(true));
    let on_disk = super::super::grants::GrantBook::load(&bench.data);
    assert!(!on_disk.get("cli").unwrap().is_enabled());
    assert!(
        !listed(&bench.manager, UNSAVED),
        "another plugin's save wrote the whole book, so cli's change reached disk too: {:?}",
        shown(&bench.manager)
    );
    app.retire_plugins_v3();
}

#[test]
fn uninstalling_another_plugin_saves_the_book_and_clears_unsaved_access() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (bench, app) = migration_bench(true);
    bench.manager.start();
    add_alpha(&bench);
    let enabled = ardia_ui::plugins::disclosure::AccessToggle::Enabled;
    assert_eq!(bench.manager.set_grant("alpha", enabled, true), Ok(true));
    let blocked = block_grants(&bench);
    let reviewed = bench.manager.official_detail("cli").unwrap().access_hash;
    bench.manager.set_toggle("cli", enabled, false, &reviewed);
    settle(&bench.manager);
    assert!(listed(&bench.manager, UNSAVED));
    unblock_grants(blocked);
    bench.manager.uninstall("alpha").unwrap();
    let on_disk = super::super::grants::GrantBook::load(&bench.data);
    assert!(on_disk.get("alpha").is_none());
    assert!(!on_disk.get("cli").unwrap().is_enabled());
    assert!(
        !listed(&bench.manager, UNSAVED),
        "forgetting alpha wrote the whole book, so cli's change reached disk too: {:?}",
        shown(&bench.manager)
    );
    app.retire_plugins_v3();
}

#[test]
fn safe_mode_takes_precedence_over_a_start_failure_from_before_it() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (bench, app) = migration_bench(true);
    let storage = super::super::host::storage::storage_dir(&bench.data, "cli");
    std::fs::create_dir_all(storage.parent().unwrap()).unwrap();
    std::fs::write(&storage, b"blocked").unwrap();
    bench.manager.start();
    assert!(!bench.manager.is_running("cli"));
    assert!(listed(&bench.manager, "storage"));
    bench
        .manager
        .enter_safe_mode(super::super::safe_mode::SafeModeReason::Inspector);
    assert_eq!(
        shown(&bench.manager),
        vec![super::super::safe_mode::SAFE_MODE_ON.to_owned()],
        "Safe Mode's notice wins over a start failure from before it"
    );
    let inspected = bench.manager.inspected();
    assert!(
        inspected.iter().all(|plugin| plugin.problems.is_empty()),
        "no view keeps a start failure from before Safe Mode"
    );
    let resumed = bench.manager.exit_safe_mode().unwrap_err();
    assert!(resumed.contains("storage"), "{resumed}");
    assert!(listed(&bench.manager, "storage"));
    app.retire_plugins_v3();
}

#[test]
fn reloading_a_turned_off_plugin_leaves_no_lasting_start_failure() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (bench, app) = migration_bench(true);
    bench.manager.start();
    assert!(bench.manager.is_running("cli"));
    let reviewed = bench.manager.official_detail("cli").unwrap().access_hash;
    let enabled = ardia_ui::plugins::disclosure::AccessToggle::Enabled;
    assert!(bench.manager.set_toggle("cli", enabled, false, &reviewed));
    settle(&bench.manager);
    assert!(!bench.manager.is_running("cli"));
    assert!(bench.manager.reload("cli").is_err());
    assert_eq!(
        shown(&bench.manager),
        Vec::<String>::new(),
        "a plugin that's off never shows a start failure"
    );
    app.retire_plugins_v3();
}

#[test]
fn a_start_refused_by_safe_mode_leaves_no_lasting_start_failure() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (bench, app) = migration_bench(true);
    bench.manager.start();
    assert!(bench.manager.is_running("cli"));
    bench
        .manager
        .enter_safe_mode(super::super::safe_mode::SafeModeReason::Inspector);
    assert!(bench.manager.enable("cli").is_err());
    let failures = bench
        .manager
        .inspected()
        .into_iter()
        .find(|inspected| inspected.id == "cli")
        .unwrap()
        .problems;
    assert!(
        failures.is_empty(),
        "Safe Mode refusing a start isn't the plugin's failure: {failures:?}"
    );
    app.retire_plugins_v3();
}
