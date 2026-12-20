mod common;

use ardia_storage::mailbox::Mailbox;
use ardia_storage::migrate::{BACKUP, DATABASE, LEGACY};
use ardia_storage::recovery::LegacySource;
use ardia_storage::{
    Delta, Flow, MigrationStep, Record, Snapshot, Source, StorageError, Store, Table,
    open_session_store, open_session_store_with,
};
use common::{Shape, fixture, object, session};
use serde_json::{Map, Value, json};
use std::fs;
use std::path::Path;

fn write_legacy(dir: &Path, doc: &Map<String, Value>) -> Vec<u8> {
    let bytes = serde_json::to_vec_pretty(doc).expect("encode");
    fs::write(dir.join(LEGACY), &bytes).expect("write legacy");
    bytes
}

fn loaded(dir: &Path) -> (Map<String, Value>, Source) {
    let opened = open_session_store(dir).expect("open");
    let doc = opened.store.load_full().expect("full").to_document();
    (doc, opened.report.source)
}

#[test]
fn migration_imports_the_real_fixture_and_keeps_a_verified_backup() {
    let dir = tempfile::tempdir().expect("tempdir");
    let bytes = fs::read(fixture("session-v12.json")).expect("fixture");
    fs::write(dir.path().join(LEGACY), &bytes).expect("write");
    let doc = object(serde_json::from_slice(&bytes).expect("json"));
    let (loaded_doc, source) = loaded(dir.path());
    assert_eq!(
        source,
        Source::Migrated {
            from: LegacySource::Primary
        }
    );
    assert_eq!(loaded_doc, doc);
    assert_eq!(fs::read(dir.path().join(BACKUP)).expect("backup"), bytes);
    assert_eq!(
        fs::read(dir.path().join(LEGACY)).expect("legacy kept"),
        bytes
    );
    let (again, source) = loaded(dir.path());
    assert_eq!(source, Source::Database);
    assert_eq!(again, doc);
    let leftovers: Vec<String> = fs::read_dir(dir.path())
        .expect("list")
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains("migrating") || name.ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[test]
fn interrupting_every_migration_step_recovers_the_whole_session() {
    let doc = session(&Shape {
        windows: 2,
        profiles: 3,
        tabs: 60,
        groups: 6,
    });
    for stop_at in MigrationStep::ALL {
        let dir = tempfile::tempdir().expect("tempdir");
        write_legacy(dir.path(), &doc);
        let result = open_session_store_with(dir.path(), &mut |step| {
            if step == stop_at {
                Flow::Stop
            } else {
                Flow::Continue
            }
        });
        match result {
            Err(StorageError::Interrupted(name)) => assert_eq!(name, stop_at.name()),
            Err(other) => panic!("{stop_at:?}: {other}"),
            Ok(_) => panic!("{stop_at:?}: migration ignored the interruption"),
        }
        assert!(
            !dir.path().join(DATABASE).exists(),
            "{stop_at:?} published early"
        );
        let (recovered, source) = loaded(dir.path());
        assert_eq!(
            source,
            Source::Migrated {
                from: LegacySource::Primary
            },
            "{stop_at:?}"
        );
        assert_eq!(recovered, doc, "{stop_at:?}");
    }
}

#[test]
fn torn_staging_files_from_a_power_cut_are_discarded() {
    let doc = session(&Shape {
        windows: 1,
        profiles: 2,
        tabs: 20,
        groups: 2,
    });
    let dir = tempfile::tempdir().expect("tempdir");
    write_legacy(dir.path(), &doc);
    fs::write(
        dir.path().join("session.db-migrating"),
        b"SQLite format 3\0torn",
    )
    .expect("torn db");
    fs::write(dir.path().join("session.db-migrating-wal"), b"garbage").expect("torn wal");
    fs::write(
        dir.path().join("session-premigration-sqlite.json.tmp"),
        b"{\"half",
    )
    .expect("torn backup");
    let (recovered, _) = loaded(dir.path());
    assert_eq!(recovered, doc);
}

#[test]
fn corrupt_primary_falls_back_to_the_backup() {
    let doc = session(&Shape {
        windows: 1,
        profiles: 1,
        tabs: 5,
        groups: 1,
    });
    let dir = tempfile::tempdir().expect("tempdir");
    let bytes = serde_json::to_vec(&doc).expect("encode");
    fs::write(dir.path().join(BACKUP), &bytes).expect("backup");
    fs::write(dir.path().join(LEGACY), &bytes[..bytes.len() / 2]).expect("torn legacy");
    let (recovered, source) = loaded(dir.path());
    assert_eq!(
        source,
        Source::Migrated {
            from: LegacySource::Backup
        }
    );
    assert_eq!(recovered, doc);
}

#[test]
fn unreadable_legacy_and_backup_refuse_instead_of_starting_empty() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(dir.path().join(LEGACY), b"{not json").expect("legacy");
    assert!(matches!(
        open_session_store(dir.path()),
        Err(StorageError::Unrecoverable)
    ));
    assert!(!dir.path().join(DATABASE).exists());
    assert_eq!(
        fs::read(dir.path().join(LEGACY)).expect("kept"),
        b"{not json"
    );
}

#[test]
fn a_corrupt_database_is_quarantined_and_rebuilt_from_json() {
    let doc = session(&Shape {
        windows: 2,
        profiles: 2,
        tabs: 40,
        groups: 4,
    });
    let dir = tempfile::tempdir().expect("tempdir");
    write_legacy(dir.path(), &doc);
    drop(open_session_store(dir.path()).expect("migrate"));
    let database = dir.path().join(DATABASE);
    let mut broken = fs::read(&database).expect("db");
    for byte in broken.iter_mut().skip(4096).take(4096) {
        *byte = 0xA5;
    }
    fs::write(&database, &broken).expect("corrupt");
    let opened = open_session_store(dir.path()).expect("recover");
    assert!(opened.report.quarantined.is_some());
    assert_eq!(
        opened.report.source,
        Source::Migrated {
            from: LegacySource::Primary
        }
    );
    assert_eq!(opened.store.load_full().expect("full").to_document(), doc);
    let quarantined = opened.report.quarantined.expect("path");
    assert_eq!(fs::read(quarantined).expect("kept for forensics"), broken);
}

#[test]
fn a_garbage_database_file_is_quarantined() {
    let doc = session(&Shape {
        windows: 1,
        profiles: 1,
        tabs: 3,
        groups: 0,
    });
    let dir = tempfile::tempdir().expect("tempdir");
    write_legacy(dir.path(), &doc);
    fs::write(
        dir.path().join(DATABASE),
        b"this is not a database at all, not even close......",
    )
    .expect("garbage");
    let opened = open_session_store(dir.path()).expect("recover");
    assert!(opened.report.quarantined.is_some());
    assert_eq!(opened.store.load_full().expect("full").to_document(), doc);
}

#[test]
fn fresh_profile_starts_with_an_empty_session() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (doc, source) = loaded(dir.path());
    assert_eq!(source, Source::Fresh);
    assert!(doc.is_empty());
}

fn copy_files(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("mkdir");
    for suffix in ["", "-wal", "-shm"] {
        let source = from.join(format!("{DATABASE}{suffix}"));
        if source.exists() {
            fs::copy(&source, to.join(format!("{DATABASE}{suffix}"))).expect("copy");
        }
    }
}

fn group_membership_is_consistent(snapshot: &Snapshot) {
    for group in snapshot.table(Table::Groups) {
        for member in group.tab_ids() {
            let home = snapshot.table(Table::Tabs).iter().find(|t| t.key == member);
            if let Some(tab) = home {
                assert_eq!(
                    tab.window_id(),
                    group.window_id(),
                    "member {member} of {}",
                    group.key
                );
            }
        }
    }
}

#[test]
fn truncated_and_corrupted_wal_recovers_a_committed_prefix() {
    let doc = session(&Shape {
        windows: 2,
        profiles: 2,
        tabs: 40,
        groups: 4,
    });
    let dir = tempfile::tempdir().expect("tempdir");
    let live = dir.path().join("live");
    fs::create_dir_all(&live).expect("mkdir");
    let mut store = Store::open(&live.join(DATABASE)).expect("open");
    store
        .import(&Snapshot::from_document(&doc))
        .expect("import");
    store.checkpoint().expect("checkpoint");
    let mut committed = vec![store.load_full().expect("base")];
    let mut mailbox: Mailbox<Delta> = Mailbox::new(store.applied_seq().expect("seq"), 1024);
    for round in 0..6 {
        for n in 0..5 {
            let id = format!("new-{round}-{n}");
            mailbox
                .push(Delta::UpsertTab(Record::new(
                    &id,
                    json!({"id": id, "windowId": "w-1", "profileId": "p-0", "round": round}),
                )))
                .expect("push");
        }
        mailbox
            .push(Delta::MoveGroupToWindow {
                group: format!("g-{}", round % 4),
                window: format!("w-{}", round % 2),
            })
            .expect("push");
        store.apply_batch(&mailbox.drain()).expect("apply");
        committed.push(store.load_full().expect("state"));
    }
    let crashed = dir.path().join("crashed");
    copy_files(&live, &crashed);
    let wal = crashed.join(format!("{DATABASE}-wal"));
    let wal_len = fs::metadata(&wal).expect("wal").len();
    assert!(wal_len > 0, "deltas live in the WAL until a checkpoint");
    let mut recovered_rounds = std::collections::BTreeSet::new();
    let cuts: Vec<u64> = (0..=24).map(|k| wal_len * k / 24).collect();
    for cut in cuts {
        for flip in [false, true] {
            let case = dir.path().join(format!("case-{cut}-{flip}"));
            copy_files(&crashed, &case);
            let _ = fs::remove_file(case.join(format!("{DATABASE}-shm")));
            let case_wal = case.join(format!("{DATABASE}-wal"));
            let mut bytes = fs::read(&case_wal).expect("wal");
            bytes.truncate(cut as usize);
            if flip && bytes.len() > 64 {
                let at = bytes.len() - 17;
                bytes[at] ^= 0xFF;
            }
            fs::write(&case_wal, &bytes).expect("torn wal");
            let reopened =
                Store::open(&case.join(DATABASE)).expect("WAL recovery never fails to open");
            let state = reopened.load_full().expect("load");
            let round = committed
                .iter()
                .position(|c| c == &state)
                .unwrap_or_else(|| {
                    panic!("cut {cut} flip {flip}: state is not a committed prefix")
                });
            recovered_rounds.insert(round);
            group_membership_is_consistent(&state);
            assert!(state.tab_count() >= 40, "tabs lost at cut {cut}");
        }
    }
    assert!(recovered_rounds.contains(&0));
    assert!(recovered_rounds.contains(&(committed.len() - 1)));
    assert!(recovered_rounds.len() > 2, "{recovered_rounds:?}");
}

#[test]
fn reopening_continues_the_sequence() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join(DATABASE);
    let mut store = Store::open(&path).expect("open");
    store.import(&Snapshot::empty()).expect("import");
    let mut mailbox: Mailbox<Delta> = Mailbox::new(store.applied_seq().expect("seq"), 16);
    for n in 0..3 {
        mailbox
            .push(Delta::UpsertTab(Record::new(
                format!("t{n}"),
                json!({"id": n}),
            )))
            .expect("push");
    }
    store.apply_batch(&mailbox.drain()).expect("apply");
    drop(store);
    let store = Store::open(&path).expect("reopen");
    assert_eq!(store.applied_seq().expect("seq"), 3);
}

#[test]
fn every_connection_runs_wal_normal_with_foreign_keys() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::open(&dir.path().join(DATABASE)).expect("open");
    let pragmas = store.pragmas().expect("pragmas");
    assert_eq!(pragmas.journal_mode, "wal");
    assert_eq!(pragmas.synchronous, "1");
    assert_eq!(pragmas.foreign_keys, "1");
}

#[test]
fn an_empty_or_foreign_database_file_recovers_from_json() {
    let doc = session(&Shape {
        windows: 2,
        profiles: 1,
        tabs: 12,
        groups: 2,
    });
    for shape in ["zero-bytes", "foreign-sqlite"] {
        let dir = tempfile::tempdir().expect("tempdir");
        write_legacy(dir.path(), &doc);
        drop(open_session_store(dir.path()).expect("migrate"));
        let database = dir.path().join(DATABASE);
        fs::remove_file(&database).expect("remove");
        match shape {
            "zero-bytes" => {
                fs::write(&database, b"").expect("truncate");
            }
            _ => {
                let foreign = rusqlite::Connection::open(&database).expect("foreign");
                foreign
                    .execute_batch(
                        "CREATE TABLE notes (body TEXT); INSERT INTO notes VALUES ('x');",
                    )
                    .expect("foreign schema");
            }
        }
        let opened = open_session_store(dir.path()).expect("recover");
        assert!(opened.report.quarantined.is_some(), "{shape}");
        assert_eq!(
            opened.report.source,
            Source::Migrated {
                from: LegacySource::Primary
            },
            "{shape}"
        );
        assert_eq!(
            opened.store.load_full().expect("full").to_document(),
            doc,
            "{shape}"
        );
    }
}

#[test]
fn a_corrupt_database_without_json_refuses_every_open() {
    let dir = tempfile::tempdir().expect("tempdir");
    let database = dir.path().join(DATABASE);
    fs::write(
        &database,
        b"this is not a database at all, not even close......",
    )
    .expect("garbage");
    for attempt in 0..3 {
        assert!(
            matches!(
                open_session_store(dir.path()),
                Err(StorageError::Unrecoverable)
            ),
            "attempt {attempt}"
        );
        assert_eq!(
            fs::read(&database).expect("evidence stays in place"),
            b"this is not a database at all, not even close......"
        );
    }
}

#[test]
fn a_quarantined_database_blocks_a_fresh_start() {
    let doc = session(&Shape {
        windows: 1,
        profiles: 1,
        tabs: 3,
        groups: 0,
    });
    let dir = tempfile::tempdir().expect("tempdir");
    write_legacy(dir.path(), &doc);
    drop(open_session_store(dir.path()).expect("migrate"));
    fs::write(dir.path().join(DATABASE), b"").expect("truncate");
    let opened = open_session_store(dir.path()).expect("recover from json");
    assert!(opened.report.quarantined.is_some());
    drop(opened);
    fs::remove_file(dir.path().join(DATABASE)).expect("remove db");
    fs::remove_file(dir.path().join(LEGACY)).expect("remove json");
    fs::remove_file(dir.path().join(BACKUP)).expect("remove backup");
    assert!(matches!(
        open_session_store(dir.path()),
        Err(StorageError::Unrecoverable)
    ));
    assert!(!dir.path().join(DATABASE).exists());
}

#[cfg(unix)]
#[test]
fn an_unreadable_primary_falls_back_to_the_backup() {
    use std::os::unix::fs::PermissionsExt;
    let doc = session(&Shape {
        windows: 1,
        profiles: 1,
        tabs: 4,
        groups: 0,
    });
    let dir = tempfile::tempdir().expect("tempdir");
    let bytes = write_legacy(dir.path(), &doc);
    fs::write(dir.path().join(BACKUP), &bytes).expect("backup");
    let legacy = dir.path().join(LEGACY);
    fs::set_permissions(&legacy, fs::Permissions::from_mode(0o000)).expect("lock primary");
    if fs::read(&legacy).is_ok() {
        return;
    }
    let opened = open_session_store(dir.path()).expect("recover from backup");
    assert_eq!(
        opened.report.source,
        Source::Migrated {
            from: LegacySource::Backup
        }
    );
    assert_eq!(opened.store.load_full().expect("full").to_document(), doc);
    fs::set_permissions(&legacy, fs::Permissions::from_mode(0o600)).expect("unlock");
}

#[test]
fn a_checkpoint_blocked_by_a_reader_reports_busy() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join(DATABASE);
    let mut writer = Store::open(&path).expect("writer");
    writer.import(&Snapshot::empty()).expect("import");
    let reader = Store::open(&path).expect("reader");
    let hydration = reader.hydrate().expect("pin a snapshot");
    let mut mailbox: Mailbox<Delta> = Mailbox::new(writer.applied_seq().expect("seq"), 4);
    mailbox
        .push(Delta::UpsertTab(Record::new("t", json!({"id": "t"}))))
        .expect("push");
    writer.apply_batch(&mailbox.drain()).expect("apply");
    assert!(matches!(
        writer.checkpoint(),
        Err(StorageError::CheckpointBusy { .. })
    ));
    drop(hydration);
    writer
        .checkpoint()
        .expect("checkpoint once the reader is gone");
}
