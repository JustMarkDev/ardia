use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::super::{Receipt, TAMPERED_OFFICIAL, read_receipts, write_receipts};
use super::stops;
use crate::plugins::folders::PinEntry;
use crate::plugins::official::tree_pinned;
use crate::plugins::v3::grants::GrantBook;
use crate::plugins::v3::manager::{Manager, ManagerConfig};
use crate::plugins::v3::manifest::parse;
use crate::plugins::v3::test_support::{NoBrowser, Quiet};

const NAME: &str = "notes";
const OLD: &str = "1.0.0";
const NEW: &str = "2.0.0";
const EDITED: &str = "export default {};\nconst edited = true;\n";

fn manifest(version: &str) -> String {
    format!(
        r#"{{"manifest":3,"id":"{NAME}","name":"Notes","version":"{version}","main":"main.js","capabilities":{{}}}}"#
    )
}

fn script(version: &str) -> String {
    format!("export default {{}};\nconst version = \"{version}\";\n")
}

fn write_copy(dir: &Path, version: &str) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("plugin.json"), manifest(version)).unwrap();
    std::fs::write(dir.join("main.js"), script(version)).unwrap();
}

fn edit(dir: &Path) {
    std::fs::write(dir.join("main.js"), EDITED).unwrap();
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn whole(dir: &Path) -> Option<&'static str> {
    let read = |file: &str| std::fs::read_to_string(dir.join(file)).unwrap_or_default();
    [OLD, NEW].into_iter().find(|version| {
        names_in(dir) == ["main.js", "plugin.json"]
            && read("main.js") == script(version)
            && read("plugin.json") == manifest(version)
    })
}

fn parked_name(process: u32) -> String {
    format!(".{NAME}.previous-{process}-{process:032x}")
}

struct Disk {
    folder: tempfile::TempDir,
    pin: String,
}

impl Disk {
    fn empty() -> Disk {
        let disk = Disk {
            folder: tempfile::tempdir().unwrap(),
            pin: "b".repeat(64),
        };
        std::fs::create_dir_all(disk.data()).unwrap();
        disk
    }

    fn holding_old(on: bool) -> Disk {
        let disk = Disk::empty();
        write_copy(&disk.target(), OLD);
        let receipt = Receipt {
            sha256: "a".repeat(64),
            version: OLD.into(),
            digest: tree_pinned(&disk.target()).unwrap().payload().to_owned(),
        };
        write_receipts(&disk.data(), BTreeMap::from([(NAME.to_owned(), receipt)])).unwrap();
        let mut book = GrantBook::load(&disk.data());
        book.turn_on_with_access(&parse(&manifest(OLD)).unwrap())
            .unwrap();
        if !on {
            book.turn_off(NAME).unwrap();
        }
        disk
    }

    fn data(&self) -> PathBuf {
        self.folder.path().join("data")
    }

    fn root(&self) -> PathBuf {
        self.folder.path().join("config").join("plugins")
    }

    fn target(&self) -> PathBuf {
        self.root().join(NAME)
    }

    fn leftovers(&self) -> Vec<String> {
        let mut names = names_in(&self.root());
        names.retain(|name| name.contains(".previous-"));
        names
    }

    fn launch(&self) -> Arc<Manager> {
        let manager = Manager::new(
            ManagerConfig::isolated(self.data(), self.folder.path().join("config"), true),
            Arc::new(NoBrowser),
            Arc::new(Quiet),
        );
        manager.set_official_catalog(vec![PinEntry {
            name: NAME.into(),
            title: "Notes".into(),
            icon: String::new(),
            version: NEW.into(),
            sha256: self.pin.clone(),
            trusted: Vec::new(),
            preselected: false,
            blurb: String::new(),
            file: Some("notes.tar.gz".into()),
            url: Some("https://example.invalid/notes.tar.gz".into()),
            reserved_programs: Vec::new(),
            example: None,
            legacy_install: None,
            v3: true,
        }]);
        manager
    }

    fn started(&self) -> Arc<Manager> {
        let manager = self.launch();
        manager.start();
        manager
    }

    fn settles_with(&self, version: &str, on: bool, when: &str) {
        let manager = self.started();
        assert_eq!(whole(&self.target()), Some(version), "{when}");
        assert_eq!(
            read_receipts(&self.data())[NAME].version,
            version,
            "{when}: the receipt names the copy in use"
        );
        assert!(manager.is_verified_official(NAME), "{when}");
        assert_eq!(manager.is_running(NAME), on, "{when}: on stays on");
        assert_eq!(self.leftovers(), Vec::<String>::new(), "{when}");
        manager.shutdown();
    }
}

#[test]
fn the_parked_copy_that_matches_its_receipt_goes_back_and_every_leftover_goes() {
    let disk = Disk::holding_old(true);
    let root = disk.root();
    std::fs::rename(disk.target(), root.join(parked_name(2))).unwrap();
    write_copy(&root.join(parked_name(1)), OLD);
    edit(&root.join(parked_name(1)));
    write_copy(&root.join(parked_name(3)), NEW);
    disk.settles_with(OLD, true, "one of three parked copies matches");
}

#[test]
fn a_repair_stopped_at_any_step_finishes_at_the_next_start() {
    let mut stop = 0;
    loop {
        let disk = Disk::holding_old(true);
        std::fs::rename(disk.target(), disk.root().join(parked_name(1))).unwrap();
        write_copy(&disk.target(), NEW);
        let manager = disk.launch();
        let crashed = stops::crashes_at(stop, || manager.start());
        manager.shutdown();
        disk.settles_with(OLD, true, &format!("crashed at stop {stop}: {crashed}"));
        if !crashed {
            break;
        }
        stop += 1;
    }
    assert_eq!(
        stop, 6,
        "two renames and the leftover, before and after each"
    );
}

#[test]
fn a_half_removed_leftover_is_cleared_once_the_copy_in_use_is_verified() {
    let disk = Disk::holding_old(false);
    let parked = disk.root().join(parked_name(1));
    std::fs::create_dir_all(&parked).unwrap();
    std::fs::write(parked.join("main.js"), script(OLD)).unwrap();
    disk.settles_with(OLD, false, "a removal stopped halfway");
}

#[test]
fn guard_a_changed_copy_stays_refused_and_a_changed_parked_copy_is_never_used() {
    for target_missing in [false, true] {
        let disk = Disk::holding_old(true);
        let parked = disk.root().join(parked_name(1));
        write_copy(&parked, OLD);
        edit(&parked);
        if target_missing {
            std::fs::remove_dir_all(disk.target()).unwrap();
        } else {
            std::fs::write(disk.target().join("extra"), "mine").unwrap();
        }
        let before = names_in(&disk.root());
        let manager = disk.started();
        assert!(!manager.is_running(NAME));
        assert!(!manager.is_verified_official(NAME));
        let problems = manager.official_detail(NAME).unwrap().problems;
        assert!(
            problems.iter().any(|problem| problem == TAMPERED_OFFICIAL),
            "{problems:?}"
        );
        assert_eq!(names_in(&disk.root()), before, "nothing moved");
        assert_eq!(
            std::fs::read_to_string(parked.join("main.js")).unwrap(),
            EDITED
        );
        assert_eq!(disk.target().join("extra").exists(), !target_missing);
        assert_eq!(read_receipts(&disk.data())[NAME].version, OLD);
        manager.shutdown();
    }
}

#[test]
fn guard_a_removed_plugin_never_comes_back_from_a_parked_copy() {
    let disk = Disk::holding_old(true);
    let parked = disk.root().join(parked_name(1));
    write_copy(&parked, OLD);
    let manager = disk.launch();
    manager.discover();
    manager.uninstall_official(NAME).unwrap();
    manager.shutdown();

    let manager = disk.started();
    assert!(!disk.target().exists());
    assert!(!manager.is_running(NAME));
    assert!(read_receipts(&disk.data()).is_empty());
    assert_eq!(
        whole(&parked),
        Some(OLD),
        "without a receipt it's left alone"
    );
    manager.shutdown();
}

#[test]
fn only_real_folders_with_the_exact_parked_name_are_used_or_removed() {
    let tag = format!("{:032x}", 0xabcdef);
    let lookalikes = [
        format!(".{NAME}.previous-"),
        format!(".{NAME}.previous-7"),
        format!(".{NAME}.previous-7-abc"),
        format!(".{NAME}.previous-7-{}", tag.to_uppercase()),
        format!(".{NAME}.previous-7-{tag}0"),
        format!(".{NAME}.previous-+7-{tag}"),
        format!(".{NAME}.previous--{tag}"),
        format!(".{NAME}.staging-7-{tag}"),
        format!("{NAME}.previous-7-{tag}"),
        format!(".Notes.previous-8-{tag}"),
        format!(".other.previous-7-{tag}"),
    ];
    for target_missing in [false, true] {
        let disk = Disk::holding_old(false);
        let root = disk.root();
        for name in &lookalikes {
            write_copy(&root.join(name), OLD);
        }
        let file = root.join(parked_name(4));
        std::fs::write(&file, "mine").unwrap();
        if target_missing {
            std::fs::remove_dir_all(disk.target()).unwrap();
        } else {
            write_copy(&root.join(parked_name(1)), OLD);
        }
        disk.started().shutdown();
        for name in &lookalikes {
            assert_eq!(whole(&root.join(name)), Some(OLD), "{name} is left alone");
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine");
        assert_eq!(disk.target().exists(), !target_missing);
        assert!(!root.join(parked_name(1)).exists());
    }
}

#[cfg(unix)]
mod on_unix {
    use std::os::unix::fs::symlink;

    use super::super::super::receipts_path;
    use super::super::super::tests::Served;
    use super::*;
    use crate::plugins::official::tests::{Entry, file, gz, sha, tar};

    const STOPS_IN_AN_UPDATE: usize = 8;
    const RECEIPT_SAVED: usize = 5;

    fn package() -> Vec<u8> {
        gz(&tar(&[
            Entry {
                path: "notes/",
                body: b"",
                mode: 0o755,
                kind: b'5',
            },
            file("notes/plugin.json", manifest(NEW).as_bytes()),
            file("notes/main.js", script(NEW).as_bytes()),
        ]))
    }

    fn served() -> Arc<Served> {
        Arc::new(Served(package()))
    }

    fn pinned(disk: Disk) -> Disk {
        Disk {
            pin: sha(&package()),
            ..disk
        }
    }

    fn crashes_updating(disk: &Disk, on: bool, stop: usize) -> bool {
        let manager = disk.launch();
        manager.set_official_transport(Some(served()));
        manager.discover();
        if on {
            manager.enable(NAME).unwrap();
        }
        let crashed = stops::crashes_at(stop, || {
            manager.update_officials_at_start();
        });
        manager.shutdown();
        crashed
    }

    fn version_after(stop: usize) -> &'static str {
        if stop < RECEIPT_SAVED { OLD } else { NEW }
    }

    #[test]
    fn a_crash_at_any_step_of_an_update_leaves_a_whole_copy_and_the_update_runs_again() {
        for on in [true, false] {
            let mut stop = 0;
            loop {
                let disk = pinned(Disk::holding_old(on));
                let crashed = crashes_updating(&disk, on, stop);
                let when = format!("on: {on}, crashed at stop {stop}: {crashed}");
                disk.settles_with(version_after(stop), on, &when);
                let manager = disk.launch();
                manager.set_official_transport(Some(served()));
                manager.start();
                manager.shutdown();
                disk.settles_with(NEW, on, &format!("{when}, then updated"));
                if !crashed {
                    break;
                }
                stop += 1;
            }
            assert_eq!(
                stop, STOPS_IN_AN_UPDATE,
                "two renames, the receipt and the leftover, before and after each"
            );
        }
    }

    #[test]
    fn a_crash_at_any_step_of_the_repair_is_repaired_by_the_next_start() {
        let mut crashes = Vec::new();
        for stop in 0..STOPS_IN_AN_UPDATE {
            let mut within = 0;
            loop {
                let disk = pinned(Disk::holding_old(true));
                assert!(crashes_updating(&disk, true, stop));
                let manager = disk.launch();
                let crashed = stops::crashes_at(within, || manager.start());
                manager.shutdown();
                let when = format!("update stop {stop}, repair stop {within}: {crashed}");
                disk.settles_with(version_after(stop), true, &when);
                if !crashed {
                    break;
                }
                within += 1;
            }
            crashes.push(within);
        }
        assert_eq!(crashes, [0, 2, 2, 6, 6, 2, 2, 0]);
    }

    #[test]
    fn a_crash_while_an_unsaved_update_is_undone_leaves_the_earlier_copy() {
        let mut stop = 0;
        loop {
            let disk = pinned(Disk::holding_old(true));
            let refused = ardia_fs::durable::refuse_writes_to(&receipts_path(&disk.data()));
            let crashed = crashes_updating(&disk, true, stop);
            drop(refused);
            disk.settles_with(OLD, true, &format!("crashed at stop {stop}: {crashed}"));
            if !crashed {
                break;
            }
            stop += 1;
        }
        assert_eq!(
            stop, 10,
            "two renames, the receipt, the new copy and the rename back, before and after each"
        );
    }

    #[test]
    fn a_crash_while_a_changed_copy_is_replaced_never_runs_it_and_installing_again_works() {
        for stop in 0..STOPS_IN_AN_UPDATE {
            let disk = pinned(Disk::holding_old(true));
            edit(&disk.target());
            let manager = disk.launch();
            manager.discover();
            assert!(stops::crashes_at(stop, || {
                let _ = manager.update_official(NAME, served().as_ref());
            }));
            manager.shutdown();

            let before = names_in(&disk.root());
            let manager = disk.started();
            let recorded = stop >= RECEIPT_SAVED;
            assert_eq!(manager.is_verified_official(NAME), recorded, "stop {stop}");
            assert_eq!(manager.is_running(NAME), recorded, "stop {stop}");
            if !recorded {
                assert_eq!(names_in(&disk.root()), before, "stop {stop}: nothing moved");
            }
            manager.update_official(NAME, served().as_ref()).unwrap();
            manager.shutdown();
            disk.settles_with(NEW, true, &format!("stop {stop}, then installed again"));
        }
    }

    #[test]
    fn guard_a_crash_during_a_first_install_never_runs_it_and_installing_again_works() {
        let mut stop = 0;
        loop {
            let disk = pinned(Disk::empty());
            let manager = disk.launch();
            let crashed = stops::crashes_at(stop, || {
                manager.install_official(NAME, served().as_ref()).unwrap();
            });
            manager.shutdown();

            let manager = disk.started();
            let recorded = read_receipts(&disk.data()).contains_key(NAME);
            assert_eq!(recorded, stop >= 3, "stop {stop}");
            assert_eq!(manager.is_verified_official(NAME), recorded, "stop {stop}");
            assert!(
                !manager.is_running(NAME),
                "stop {stop}: nobody turned it on"
            );
            manager.install_official(NAME, served().as_ref()).unwrap();
            manager.shutdown();
            disk.settles_with(NEW, false, &format!("stop {stop}, then installed again"));
            if !crashed {
                break;
            }
            stop += 1;
        }
        assert_eq!(stop, 4, "one rename and the receipt, before and after each");
    }

    #[test]
    fn guard_links_are_never_followed_used_or_replaced() {
        for link_is_the_plugin in [false, true] {
            let disk = Disk::holding_old(true);
            let outside = disk.folder.path().join("outside");
            std::fs::rename(disk.target(), &outside).unwrap();
            let parked = disk.root().join(parked_name(1));
            let link = if link_is_the_plugin {
                write_copy(&parked, OLD);
                disk.target()
            } else {
                parked.clone()
            };
            symlink(&outside, &link).unwrap();
            let before = names_in(&disk.root());
            let manager = disk.started();
            assert!(!manager.is_running(NAME));
            manager.shutdown();
            assert_eq!(names_in(&disk.root()), before);
            assert_eq!(std::fs::read_link(&link).unwrap(), outside);
            assert_eq!(whole(&outside), Some(OLD));
            assert_eq!(whole(&parked), Some(OLD));
        }
    }
}
