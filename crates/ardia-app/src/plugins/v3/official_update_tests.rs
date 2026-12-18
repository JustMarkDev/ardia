use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use ardia_ui::host::{OfficialPlugin, OfficialPluginState};

use super::fake_engine::WAIT;
use super::hot_reload::HotReloader;
use super::manager::Manager;
use super::official::read_receipts;
use super::official::tests::{archive, entry, saved};
use super::programs::LinkState;
use super::programs_tests::{Bench, bench, enable, launcher};
use crate::plugins::folders::PinEntry;
use crate::plugins::official::tests::{Entry, file, gz, tar};
use crate::plugins::official::{FetchCause, FetchCode, FetchFailure, Limits};

pub(super) struct Shelf {
    archives: BTreeMap<String, Vec<u8>>,
    asked: AtomicUsize,
}

impl Shelf {
    pub(super) fn holding(archives: &[(&str, &[u8])]) -> Arc<Shelf> {
        Arc::new(Shelf {
            archives: archives
                .iter()
                .map(|(url, bytes)| ((*url).to_owned(), bytes.to_vec()))
                .collect(),
            asked: AtomicUsize::new(0),
        })
    }

    pub(super) fn asked(&self) -> usize {
        self.asked.load(Ordering::Acquire)
    }
}

impl crate::plugins::official::Download for Shelf {
    fn download(
        &self,
        url: &str,
        to: &Path,
        _cancel: &Arc<AtomicBool>,
        _progress: &mut dyn FnMut(u64, u64),
        _limits: &Limits,
    ) -> Result<(), FetchFailure> {
        self.asked.fetch_add(1, Ordering::AcqRel);
        let Some(bytes) = self.archives.get(url) else {
            return Err(FetchFailure {
                code: FetchCode::Offline,
                cause: FetchCause::Network,
                detail: "you're offline".into(),
            });
        };
        std::fs::write(to, bytes).unwrap();
        Ok(())
    }
}

pub(super) const CLI_URL: &str = "https://example.invalid/cli.tar.gz";
pub(super) const NOTES_URL: &str = "https://example.invalid/notes.tar.gz";

pub(super) fn pinned(bytes: &[u8], version: &str) -> PinEntry {
    PinEntry {
        version: version.into(),
        ..entry(bytes, None)
    }
}

pub(super) fn notes_archive(version: &str) -> Vec<u8> {
    let manifest = format!(
        r#"{{"manifest":3,"id":"notes","name":"Notes","version":"{version}","main":"main.js","capabilities":{{}}}}"#
    );
    gz(&tar(&[
        Entry {
            path: "notes/",
            body: b"",
            mode: 0o755,
            kind: b'5',
        },
        file("notes/plugin.json", manifest.as_bytes()),
        file("notes/main.js", b"export default {};\n"),
    ]))
}

pub(super) fn notes_pinned(bytes: &[u8], version: &str) -> PinEntry {
    PinEntry {
        name: "notes".into(),
        title: "Notes".into(),
        file: Some("notes.tar.gz".into()),
        url: Some(NOTES_URL.into()),
        reserved_programs: Vec::new(),
        ..pinned(bytes, version)
    }
}

pub(super) fn installed_at(bench: &Bench, version: &str) -> Vec<u8> {
    let bytes = archive(version, "");
    bench
        .manager
        .set_official_catalog(vec![pinned(&bytes, version)]);
    bench
        .manager
        .install_official_archive("cli", &saved(bench, &bytes))
        .unwrap();
    bytes
}

pub(super) fn update_shown(manager: &Manager, name: &str) -> Option<String> {
    let mut shown = vec![OfficialPlugin {
        name: name.into(),
        title: String::new(),
        blurb: String::new(),
        icon: String::new(),
        state: OfficialPluginState::Available,
        version: None,
        update: None,
        example: None,
    }];
    manager.show_officials(&mut shown);
    shown.remove(0).update
}

pub(super) fn running_version(manager: &Manager, name: &str) -> Option<String> {
    manager
        .is_running(name)
        .then(|| manager.official_detail(name)?.version)
        .flatten()
}

pub(super) fn receipt_version(bench: &Bench, name: &str) -> Option<String> {
    read_receipts(&bench.data)
        .get(name)
        .map(|receipt| receipt.version.clone())
}

#[test]
fn an_enabled_official_plugin_updates_at_start_and_runs_the_new_version_with_its_programs() {
    let bench = bench();
    installed_at(&bench, "1.0.0");
    enable(&bench.manager, "cli");
    assert_eq!(
        running_version(&bench.manager, "cli").as_deref(),
        Some("1.0.0")
    );
    let newer = archive("1.1.0", "");
    bench
        .manager
        .set_official_catalog(vec![pinned(&newer, "1.1.0")]);
    assert_eq!(
        update_shown(&bench.manager, "cli").as_deref(),
        Some("1.1.0")
    );
    let shelf = Shelf::holding(&[(CLI_URL, &newer)]);
    bench.manager.set_official_transport(Some(shelf.clone()));
    bench.manager.start();
    assert_eq!(shelf.asked(), 1);
    assert_eq!(receipt_version(&bench, "cli").as_deref(), Some("1.1.0"));
    assert!(bench.manager.is_verified_official("cli"));
    assert_eq!(
        running_version(&bench.manager, "cli").as_deref(),
        Some("1.1.0")
    );
    assert!(
        matches!(
            bench.manager.programs().state("cli"),
            Some(LinkState::Linked { ref linked, ref version, .. })
                if linked == &["ardia"] && version.starts_with("1.1.0-")
        ),
        "{:?}",
        bench.manager.programs().state("cli")
    );
    assert!(launcher(&bench.scratch, "ardia").exists());
    assert_eq!(update_shown(&bench.manager, "cli"), None, "Update… is gone");
    assert!(bench.manager.official_updates_due().is_empty());
    assert!(!bench.manager.installing_official("cli"));
    bench.manager.shutdown();
}

#[test]
fn a_late_folder_event_after_a_manual_update_does_not_restart_the_new_copy() {
    let bench = bench();
    installed_at(&bench, "1.0.0");
    let manager = &bench.manager;
    enable(manager, "cli");
    let hot = HotReloader::new(manager);
    manager.install_hot(Arc::clone(&hot));
    hot.track(manager.hot_targets());
    assert!(hot.idle(WAIT));

    let newer = archive("1.1.0", "");
    manager.set_official_catalog(vec![pinned(&newer, "1.1.0")]);
    let shelf = Shelf::holding(&[(CLI_URL, &newer)]);
    manager
        .update_official("cli", shelf.as_ref())
        .unwrap()
        .unwrap();
    let running = manager.running("cli").unwrap();
    assert_eq!(running.manifest.version, "1.1.0");
    assert!(hot.idle(WAIT));
    assert_eq!(hot.rescan("cli"), None);

    std::fs::write(running.dir.join("main.js"), "export default {};").unwrap();
    assert!(hot.rescan("cli").unwrap().restarts_runtime());
    manager.shutdown();
}

#[test]
fn a_turned_off_official_plugin_updates_in_place_and_stays_off() {
    let bench = bench();
    installed_at(&bench, "1.0.0");
    let newer = archive("1.1.0", "");
    bench
        .manager
        .set_official_catalog(vec![pinned(&newer, "1.1.0")]);
    bench
        .manager
        .set_official_transport(Some(Shelf::holding(&[(CLI_URL, &newer)])));
    bench.manager.start();
    assert_eq!(receipt_version(&bench, "cli").as_deref(), Some("1.1.0"));
    assert!(bench.manager.is_verified_official("cli"));
    assert!(!bench.manager.is_running("cli"));
    assert!(!bench.manager.official_detail("cli").unwrap().enabled);
    assert!(!matches!(
        bench.manager.programs().state("cli"),
        Some(LinkState::Linked { .. })
    ));
    assert!(!launcher(&bench.scratch, "ardia").exists());
    bench.manager.shutdown();
}

#[test]
fn every_outdated_official_plugin_updates_even_when_another_fails() {
    let bench = bench();
    let old_notes = notes_archive("1.0.0");
    let old_cli = archive("1.0.0", "");
    bench.manager.set_official_catalog(vec![
        pinned(&old_cli, "1.0.0"),
        notes_pinned(&old_notes, "1.0.0"),
    ]);
    for (name, bytes) in [("cli", &old_cli), ("notes", &old_notes)] {
        bench
            .manager
            .install_official_archive(name, &saved(&bench, bytes))
            .unwrap();
    }
    let new_notes = notes_archive("2.0.0");
    let new_cli = archive("1.1.0", "");
    bench.manager.set_official_catalog(vec![
        pinned(&new_cli, "1.1.0"),
        notes_pinned(&new_notes, "2.0.0"),
    ]);
    assert_eq!(
        bench.manager.official_updates_due(),
        vec!["cli".to_owned(), "notes".to_owned()]
    );
    let shelf = Shelf::holding(&[(NOTES_URL, &new_notes)]);
    bench.manager.set_official_transport(Some(shelf.clone()));
    let outcomes = bench.manager.update_officials_at_start();
    assert!(outcomes["cli"].is_err());
    assert!(outcomes["notes"].is_ok());
    assert_eq!(shelf.asked(), 2);
    assert_eq!(receipt_version(&bench, "cli").as_deref(), Some("1.0.0"));
    assert_eq!(receipt_version(&bench, "notes").as_deref(), Some("2.0.0"));
    assert_eq!(bench.manager.official_updates_due(), vec!["cli".to_owned()]);
}

#[test]
fn an_offline_launch_keeps_the_running_copy_and_the_next_launch_updates_it() {
    let bench = bench();
    installed_at(&bench, "1.0.0");
    enable(&bench.manager, "cli");
    let newer = archive("1.1.0", "");
    bench
        .manager
        .set_official_catalog(vec![pinned(&newer, "1.1.0")]);
    let offline = Shelf::holding(&[]);
    bench.manager.set_official_transport(Some(offline.clone()));
    bench.manager.start();
    assert_eq!(offline.asked(), 1);
    assert_eq!(receipt_version(&bench, "cli").as_deref(), Some("1.0.0"));
    assert_eq!(
        running_version(&bench.manager, "cli").as_deref(),
        Some("1.0.0")
    );
    assert_eq!(
        update_shown(&bench.manager, "cli").as_deref(),
        Some("1.1.0"),
        "Update… stays offered"
    );
    assert!(!bench.manager.installing_official("cli"));
    assert_eq!(bench.manager.official_updates_due(), vec!["cli".to_owned()]);
    bench
        .manager
        .set_official_transport(Some(Shelf::holding(&[(CLI_URL, &newer)])));
    assert!(bench.manager.update_officials_at_start()["cli"].is_ok());
    assert_eq!(
        running_version(&bench.manager, "cli").as_deref(),
        Some("1.1.0")
    );
    bench.manager.shutdown();
}

#[test]
fn start_never_installs_an_official_plugin_nobody_installed() {
    let bench = bench();
    let newer = archive("1.1.0", "");
    bench
        .manager
        .set_official_catalog(vec![pinned(&newer, "1.1.0")]);
    let shelf = Shelf::holding(&[(CLI_URL, &newer)]);
    bench.manager.set_official_transport(Some(shelf.clone()));
    let users_own = bench.data.join("Plugins").join("cli");
    std::fs::create_dir_all(&users_own).unwrap();
    std::fs::write(
        users_own.join("plugin.json"),
        super::official::tests::cli_manifest("0.1.0", ""),
    )
    .unwrap();
    bench.manager.start();
    assert_eq!(shelf.asked(), 0);
    assert!(read_receipts(&bench.data).is_empty());
    assert!(!bench.manager.official_root().join("cli").exists());
    assert!(users_own.join("plugin.json").exists());
    bench.manager.shutdown();
}

#[test]
fn start_never_overwrites_an_official_copy_that_changed_after_install() {
    let bench = bench();
    installed_at(&bench, "1.0.0");
    let changed = bench.manager.official_root().join("cli/bin/ardia");
    std::fs::write(&changed, "#!/bin/sh\necho changed\n").unwrap();
    let newer = archive("1.1.0", "");
    bench
        .manager
        .set_official_catalog(vec![pinned(&newer, "1.1.0")]);
    let shelf = Shelf::holding(&[(CLI_URL, &newer)]);
    bench.manager.set_official_transport(Some(shelf.clone()));
    bench.manager.start();
    assert_eq!(shelf.asked(), 0);
    assert_eq!(receipt_version(&bench, "cli").as_deref(), Some("1.0.0"));
    assert_eq!(
        std::fs::read_to_string(&changed).unwrap(),
        "#!/bin/sh\necho changed\n"
    );
    bench.manager.shutdown();
}

struct Meddling {
    manager: Arc<Manager>,
    bytes: Vec<u8>,
    meddle: fn(&Arc<Manager>),
}

impl crate::plugins::official::Download for Meddling {
    fn download(
        &self,
        _url: &str,
        to: &Path,
        _cancel: &Arc<AtomicBool>,
        _progress: &mut dyn FnMut(u64, u64),
        _limits: &Limits,
    ) -> Result<(), FetchFailure> {
        (self.meddle)(&self.manager);
        std::fs::write(to, &self.bytes).unwrap();
        Ok(())
    }
}

fn update_while(bench: &Bench, meddle: fn(&Arc<Manager>)) -> Result<(), String> {
    installed_at(bench, "1.0.0");
    let newer = archive("1.1.0", "");
    bench
        .manager
        .set_official_catalog(vec![pinned(&newer, "1.1.0")]);
    bench
        .manager
        .set_official_transport(Some(Arc::new(Meddling {
            manager: Arc::clone(&bench.manager),
            bytes: newer,
            meddle,
        })));
    bench
        .manager
        .update_officials_at_start()
        .remove("cli")
        .unwrap()
}

#[test]
fn removing_a_plugin_while_its_update_downloads_keeps_it_removed() {
    let bench = bench();
    let updated = update_while(&bench, |manager| {
        manager.uninstall_official("cli").unwrap();
    });
    assert!(updated.is_err());
    assert!(read_receipts(&bench.data).is_empty());
    assert!(!bench.manager.official_root().join("cli").exists());
}

#[test]
fn changing_a_plugin_while_its_update_downloads_keeps_the_change() {
    let bench = bench();
    let updated = update_while(&bench, |manager| {
        let changed = manager.official_root().join("cli/bin/ardia");
        std::fs::write(changed, "#!/bin/sh\necho mine\n").unwrap();
    });
    assert!(updated.unwrap_err().contains("changed or was removed"));
    assert_eq!(receipt_version(&bench, "cli").as_deref(), Some("1.0.0"));
    assert_eq!(
        std::fs::read_to_string(bench.manager.official_root().join("cli/bin/ardia")).unwrap(),
        "#!/bin/sh\necho mine\n"
    );
}
