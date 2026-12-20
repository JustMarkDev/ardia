use super::*;
use std::os::unix::fs::MetadataExt;

const NOW: i64 = 1_795_660_000_000;

fn session(version: Option<u64>) -> String {
    let mut doc: serde_json::Value = serde_json::from_str(include_str!(
        "../../../ardia-state/tests/fixtures/session-v11.json"
    ))
    .unwrap();
    for key in ["windows", "tabs", "groups", "splits"] {
        let listed = doc[key].as_array().cloned().unwrap_or_default();
        doc[key] = serde_json::Value::Object(
            listed
                .into_iter()
                .map(|row| (row["id"].as_str().unwrap().to_owned(), row))
                .collect(),
        );
    }
    match version {
        Some(version) => doc["version"] = version.into(),
        None => {
            doc.as_object_mut().unwrap().remove("version");
        }
    }
    doc.to_string()
}

fn webui_profile(files: &[(&str, &str)]) -> tempfile::TempDir {
    let engine = tempfile::tempdir().unwrap();
    std::fs::write(engine.path().join("Local State"), "{}").unwrap();
    let documents = documents_of(engine.path());
    std::fs::create_dir_all(&documents).unwrap();
    for (name, body) in files {
        std::fs::write(documents.join(name), body).unwrap();
    }
    engine
}

fn read(dir: &Path, name: &str) -> String {
    std::fs::read_to_string(dir.join(name)).unwrap()
}

fn snapshot(dir: &Path) -> Vec<(String, Option<Vec<u8>>)> {
    let mut seen = Vec::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            let relative = path
                .strip_prefix(dir)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            if path.is_dir() {
                seen.push((relative, None));
                folders.push(path);
            } else {
                seen.push((relative, Some(std::fs::read(&path).unwrap())));
            }
        }
    }
    seen.sort();
    seen
}

fn set_aside(data: &Path, stamp: u128) -> PathBuf {
    data.join(crate::adopt::BACKUPS_DIR)
        .join(format!("{KEPT_ASIDE_PREFIX}{stamp}"))
}

#[test]
fn only_listed_documents_are_carried_and_the_session_is_renamed() {
    let current = session(Some(11));
    let engine = webui_profile(&[
        (WEBUI_SESSION, &current),
        ("onboarding.json", r#"{"done":true}"#),
        ("live.canonical.json", r#"{"payload":{}}"#),
        ("sync-state.nns", "state"),
        ("pins-backup-1795660000000.json", "{}"),
        ("shell-recovery.json", "{}"),
        ("linux-fresh-profile.json", "{}"),
        (".hidden.json", "{}"),
        ("ardia.lock", "legacy lock"),
        ("gpui-adopted.json", "{}"),
        (MARKER_FILE, "{}"),
    ]);
    let data = tempfile::tempdir().unwrap();
    assert_eq!(
        import(engine.path(), data.path(), 7).unwrap(),
        Imported::Done {
            files: 5,
            kept_aside: None
        }
    );
    assert_eq!(read(data.path(), SESSION), current);
    assert_eq!(read(data.path(), "onboarding.json"), r#"{"done":true}"#);
    assert_eq!(read(data.path(), "sync-state.nns"), "state");
    assert_eq!(read(data.path(), "pins-backup-1795660000000.json"), "{}");
    for private in [SESSION, "onboarding.json", "sync-state.nns"] {
        let mode = std::fs::metadata(data.path().join(private)).unwrap().mode();
        assert_eq!(mode & 0o777, 0o600, "{private} is readable by others");
    }
    for left in [
        WEBUI_SESSION,
        "shell-recovery.json",
        "linux-fresh-profile.json",
        ".hidden.json",
        "ardia.lock",
        "gpui-adopted.json",
        STAGING_DIR,
    ] {
        assert!(!data.path().join(left).exists(), "{left} was carried");
    }
    assert!(has_valid_marker(data.path()));
    let marker: serde_json::Value = serde_json::from_str(&read(data.path(), MARKER_FILE)).unwrap();
    assert_eq!(marker["importedAt"], 7);
    assert_eq!(marker["files"].as_array().unwrap().len(), 5);
    assert_eq!(read(&documents_of(engine.path()), WEBUI_SESSION), current);
}

#[test]
fn only_supported_document_names_are_importable() {
    for name in [
        WEBUI_SESSION,
        "onboarding.json",
        "sync-state.nns",
        "bangs.txt",
        "pins-backup.json",
        "pins-backup-1795660000000.json",
        "pins-backup-1795660000000-3.json",
    ] {
        assert!(importable(name), "{name}");
    }
    for name in [
        SESSION,
        "ardia.lock",
        "ardia.lock.pid",
        MARKER_FILE,
        "gpui-adopted.json",
        crate::adopt::BACKUPS_DIR,
        "shell-recovery.json",
        "pins-backup-.json",
        "pins-backup-1x.json",
        "pins-backup-1-.json",
        "pins-backup--3.json",
        "pins-backup-1-2-3.json",
        "session.json.tmp",
        ".linux-session.json",
    ] {
        assert!(!importable(name), "{name}");
    }
    assert_eq!(target_name(WEBUI_SESSION), SESSION);
    assert_eq!(target_name("onboarding.json"), "onboarding.json");
}

#[test]
fn a_legacy_ardia_lock_never_replaces_the_live_one() {
    let engine = webui_profile(&[
        (WEBUI_SESSION, &session(Some(11))),
        ("ardia.lock", "legacy lock"),
    ]);
    let data = tempfile::tempdir().unwrap();
    let lock = data.path().join(crate::instance::LOCK_FILE);
    std::fs::write(&lock, "live lock").unwrap();
    let inode = std::fs::metadata(&lock).unwrap().ino();
    assert!(matches!(
        import(engine.path(), data.path(), 3).unwrap(),
        Imported::Done { files: 1, .. }
    ));
    assert_eq!(std::fs::metadata(&lock).unwrap().ino(), inode);
    assert_eq!(read(data.path(), crate::instance::LOCK_FILE), "live lock");
    assert!(!data.path().join(crate::adopt::BACKUPS_DIR).exists());
}

#[test]
fn an_earlier_session_with_or_without_a_version_loads_whole_as_the_primary_session() {
    for (version, loaded_from) in [(Some(11), 11), (None, UNSTAMPED_SESSION_VERSION)] {
        let engine = webui_profile(&[(WEBUI_SESSION, &session(version))]);
        let data = tempfile::tempdir().unwrap();
        import(engine.path(), data.path(), 4).unwrap();
        let saved: serde_json::Value = serde_json::from_str(&read(data.path(), SESSION)).unwrap();
        assert_eq!(saved["version"], loaded_from);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(data.path().join(SESSION))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600, "the imported session stays private");
        }
        let (state, report, _) = ardia_state::store::load_state(
            &ardia_state::persistence::DataDir::new(data.path()),
            ardia_state::persistence::session::LoadOptions::default(),
            NOW,
        );
        assert_eq!(
            report.source,
            ardia_state::persistence::session::SessionSource::Primary
        );
        assert_eq!(report.from_version, Some(loaded_from));
        assert_eq!(report.dropped_rows, 0);
        assert_eq!(state.persisted.row_tables, version.is_some());
    }
}

#[test]
fn a_source_document_that_cant_be_carried_changes_nothing_and_the_next_start_retries() {
    for (name, body, oversized) in [
        (
            WEBUI_SESSION,
            r#"{"version":11,"windows":"not rows"}"#,
            false,
        ),
        (WEBUI_SESSION, r#"{"version":99,"windows":{}}"#, false),
        (WEBUI_SESSION, "not json", false),
        (WEBUI_SESSION, "[]", false),
        ("onboarding.json", "", true),
    ] {
        let engine = webui_profile(&[(WEBUI_SESSION, &session(Some(11))), (name, body)]);
        if oversized {
            std::fs::File::create(documents_of(engine.path()).join(name))
                .unwrap()
                .set_len(MAX_FILE + 1)
                .unwrap();
        }
        let data = tempfile::tempdir().unwrap();
        std::fs::write(data.path().join(SESSION), "fresh session").unwrap();
        std::fs::write(data.path().join("onboarding.json"), "fresh onboarding").unwrap();
        let before = snapshot(data.path());
        let result = import(engine.path(), data.path(), 5);
        assert!(
            matches!(result, Err(Failure::Untouched(_))),
            "{name} {body}: {result:?}"
        );
        assert_eq!(snapshot(data.path()), before, "{name} {body}");
        assert!(!has_valid_marker(data.path()));
    }
}

#[test]
fn a_document_that_cant_be_read_leaves_the_folder_as_it_was_and_the_next_start_retries() {
    use std::os::unix::fs::PermissionsExt;
    let current = session(Some(11));
    let engine = webui_profile(&[(WEBUI_SESSION, &current), ("telemetry.json", "{}")]);
    let blocked = documents_of(engine.path()).join("telemetry.json");
    std::fs::set_permissions(&blocked, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::File::open(&blocked).is_ok() {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    std::fs::write(data.path().join(SESSION), "mine").unwrap();
    let before = snapshot(data.path());
    assert!(matches!(
        import(engine.path(), data.path(), 3),
        Err(Failure::Untouched(_))
    ));
    assert_eq!(snapshot(data.path()), before);
    std::fs::set_permissions(&blocked, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert!(matches!(
        import(engine.path(), data.path(), 4).unwrap(),
        Imported::Done { files: 2, .. }
    ));
    assert_eq!(read(data.path(), SESSION), current);
}

#[test]
fn a_fresh_start_of_the_new_app_is_kept_aside_not_lost_and_the_import_runs_once() {
    let current = session(Some(11));
    let engine = webui_profile(&[
        (WEBUI_SESSION, &current),
        ("onboarding.json", r#"{"done":true}"#),
    ]);
    let data = tempfile::tempdir().unwrap();
    std::fs::write(data.path().join(SESSION), r#"{"version":11,"fresh":true}"#).unwrap();
    std::fs::write(data.path().join("onboarding.json"), r#"{"fresh":true}"#).unwrap();
    std::fs::write(data.path().join("downloads.json"), "[]").unwrap();
    assert_eq!(
        import(engine.path(), data.path(), 9).unwrap(),
        Imported::Done {
            files: 2,
            kept_aside: Some(set_aside(data.path(), 9))
        }
    );
    let aside = set_aside(data.path(), 9);
    assert_eq!(read(&aside, SESSION), r#"{"version":11,"fresh":true}"#);
    assert_eq!(read(&aside, "onboarding.json"), r#"{"fresh":true}"#);
    assert_eq!(read(data.path(), SESSION), current);
    assert_eq!(read(data.path(), "downloads.json"), "[]");
    std::fs::write(data.path().join(SESSION), "later").unwrap();
    assert_eq!(
        import(engine.path(), data.path(), 10).unwrap(),
        Imported::AlreadyImported
    );
    assert_eq!(read(data.path(), SESSION), "later");
}

#[test]
fn a_profile_without_a_saved_session_imports_nothing_and_leaves_no_marker() {
    let engine = webui_profile(&[("onboarding.json", "{}")]);
    let data = tempfile::tempdir().unwrap();
    assert_eq!(
        import(engine.path(), data.path(), 1).unwrap(),
        Imported::NothingToImport
    );
    assert_eq!(std::fs::read_dir(data.path()).unwrap().count(), 0);
    let none = tempfile::tempdir().unwrap();
    assert_eq!(
        import(&none.path().join("missing"), data.path(), 1).unwrap(),
        Imported::NothingToImport
    );
}

#[test]
fn a_linked_document_or_documents_folder_is_not_followed() {
    let engine = webui_profile(&[(WEBUI_SESSION, &session(Some(11)))]);
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret"), "outside").unwrap();
    std::os::unix::fs::symlink(
        outside.path().join("secret"),
        documents_of(engine.path()).join("telemetry.json"),
    )
    .unwrap();
    let data = tempfile::tempdir().unwrap();
    assert!(matches!(
        import(engine.path(), data.path(), 5).unwrap(),
        Imported::Done { files: 1, .. }
    ));
    assert!(!data.path().join("telemetry.json").exists());

    let linked_engine = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(linked_engine.path().join(HOST_PROFILE)).unwrap();
    std::os::unix::fs::symlink(
        documents_of(engine.path()),
        documents_of(linked_engine.path()),
    )
    .unwrap();
    let other = tempfile::tempdir().unwrap();
    assert_eq!(
        import(linked_engine.path(), other.path(), 6).unwrap(),
        Imported::NothingToImport
    );
}

#[test]
fn a_data_folder_that_resolves_into_the_earlier_profile_is_refused_before_anything_changes() {
    let current = session(Some(11));
    let engine = webui_profile(&[(WEBUI_SESSION, &current), ("onboarding.json", "{}")]);
    let links = tempfile::tempdir().unwrap();
    for (name, target) in [
        ("into-documents", documents_of(engine.path())),
        ("into-profile", engine.path().join(HOST_PROFILE)),
        ("the-profile", engine.path().to_path_buf()),
    ] {
        let linked = links.path().join(name);
        std::os::unix::fs::symlink(&target, &linked).unwrap();
        let before = snapshot(engine.path());
        assert!(overlapping(engine.path(), &linked), "{name}");
        let result = import(engine.path(), &linked, 8);
        assert!(
            matches!(result, Err(Failure::Untouched(_))),
            "{name}: {result:?}"
        );
        assert_eq!(snapshot(engine.path()), before, "{name} changed the source");
    }
    let apart = tempfile::tempdir().unwrap();
    assert!(!overlapping(engine.path(), apart.path()));
    assert!(overlapping(engine.path(), &engine.path().join("gpui-data")));
}

#[test]
fn a_telemetry_choice_the_new_app_already_has_is_never_replaced_by_the_earlier_one() {
    let current = session(Some(11));
    let engine = webui_profile(&[
        (WEBUI_SESSION, &current),
        ("telemetry.json", r#"{"version":2,"sharing":true}"#),
        ("telemetry-queue.json", "events the earlier app queued"),
        ("telemetry-daily.json", "the earlier app's daily state"),
    ]);
    let data = tempfile::tempdir().unwrap();
    std::fs::write(
        data.path().join("telemetry.json"),
        r#"{"version":2,"sharing":false}"#,
    )
    .unwrap();
    std::fs::write(
        data.path().join("telemetry-queue.json"),
        "the new app's queue",
    )
    .unwrap();
    assert!(matches!(
        import(engine.path(), data.path(), 134).unwrap(),
        Imported::Done { files: 1, .. }
    ));
    assert_eq!(
        read(data.path(), "telemetry.json"),
        r#"{"version":2,"sharing":false}"#
    );
    assert_eq!(
        read(data.path(), "telemetry-queue.json"),
        "the new app's queue"
    );
    assert!(!data.path().join("telemetry-daily.json").exists());
    assert_eq!(read(data.path(), SESSION), current);
}

fn three_documents() -> (tempfile::TempDir, String) {
    let current = session(Some(11));
    let engine = webui_profile(&[
        (WEBUI_SESSION, &current),
        ("onboarding.json", r#"{"done":true}"#),
        ("sync-state.nns", "state"),
    ]);
    (engine, current)
}

fn fresh_nightly_start() -> tempfile::TempDir {
    let data = tempfile::tempdir().unwrap();
    std::fs::write(data.path().join(SESSION), "fresh session").unwrap();
    std::fs::write(data.path().join("onboarding.json"), "fresh onboarding").unwrap();
    std::fs::write(data.path().join("downloads.json"), "[]").unwrap();
    data
}

const ASIDE_MOVES: usize = 2;
const MOVES_IN: usize = 3;
const MARKER_STEP: usize = ASIDE_MOVES + MOVES_IN + 1;
const AFTER_MARKER: usize = MARKER_STEP + 1;

#[test]
fn a_crash_or_failure_at_any_step_loses_nothing_and_the_next_start_finishes_the_import() {
    let (engine, current) = three_documents();
    for step in 1..=AFTER_MARKER {
        for crashes in [true, false] {
            let data = fresh_nightly_start();
            let hook = |at: usize| -> std::io::Result<()> {
                if at != step {
                    return Ok(());
                }
                if crashes {
                    panic!("the machine lost power at step {at}");
                }
                Err(std::io::Error::other("the disk filled"))
            };
            let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                import_with(engine.path(), data.path(), 21, &hook)
            }));
            let case = format!("step {step}, crash {crashes}");
            match stopped {
                Ok(Err(Failure::Untouched(_))) => {
                    assert!(!crashes && step == 1, "{case}");
                    assert!(!data.path().join(MOVING_FILE).exists(), "{case}");
                }
                Ok(result) => assert!(
                    !crashes && step > 1 && matches!(result, Err(Failure::Unfinished(_))),
                    "{case}: {result:?}"
                ),
                Err(_) => assert!(crashes, "{case}"),
            }
            assert_eq!(
                has_valid_marker(data.path()),
                step > MARKER_STEP,
                "{case}: the marker must land only once every document is in place"
            );
            let next = import(engine.path(), data.path(), 22).unwrap();
            if step > MARKER_STEP {
                assert_eq!(next, Imported::AlreadyImported, "{case}");
            } else {
                assert!(matches!(next, Imported::Done { files: 3, .. }), "{case}");
            }
            assert_eq!(read(data.path(), SESSION), current, "{case}");
            assert_eq!(read(data.path(), "onboarding.json"), r#"{"done":true}"#);
            assert_eq!(read(data.path(), "sync-state.nns"), "state");
            assert_eq!(read(data.path(), "downloads.json"), "[]");
            if step <= MARKER_STEP {
                assert!(!data.path().join(STAGING_DIR).exists(), "{case}");
            }
            let kept: Vec<Vec<u8>> = snapshot(&data.path().join(crate::adopt::BACKUPS_DIR))
                .into_iter()
                .filter_map(|(_, bytes)| bytes)
                .collect();
            for original in ["fresh session", "fresh onboarding"] {
                assert!(
                    kept.contains(&original.as_bytes().to_vec()),
                    "{case}: {original} was lost"
                );
            }
        }
    }
}

#[test]
fn a_retry_that_cant_stage_after_documents_moved_stops_the_start_until_it_finishes() {
    let (engine, current) = three_documents();
    let data = fresh_nightly_start();
    let crash = |at: usize| -> std::io::Result<()> {
        if at == ASIDE_MOVES + 1 {
            panic!("the machine lost power with the earlier files set aside");
        }
        Ok(())
    };
    let crashed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        import_with(engine.path(), data.path(), 31, &crash)
    }));
    assert!(crashed.is_err());
    assert!(data.path().join(MOVING_FILE).is_file());
    let host = engine.path().join(HOST_PROFILE);
    let mode = |bits| std::os::unix::fs::PermissionsExt::from_mode(bits);
    std::fs::set_permissions(&host, mode(0o000)).unwrap();
    let unreadable = std::fs::read_dir(&host).is_err();
    let unchecked = unreadable.then(|| import(engine.path(), data.path(), 32));
    std::fs::set_permissions(&host, mode(0o755)).unwrap();
    if let Some(unchecked) = unchecked {
        assert!(matches!(unchecked, Err(Failure::Unfinished(_))));
    }
    let documents = documents_of(engine.path());
    let moved_away = engine.path().join("moved away");
    std::fs::rename(&documents, &moved_away).unwrap();
    assert!(matches!(
        import(engine.path(), data.path(), 32),
        Err(Failure::Unfinished(_))
    ));
    let crate::cli::CliOutcome::Run(without_profile) = crate::cli::parse(
        ["ardia".into(), "--data-dir".into(), data.path().into()],
        &|_| None,
    ) else {
        panic!("a data folder launch runs");
    };
    assert_eq!(without_profile.kept_engine_dir, None);
    assert!(import_for_start(&without_profile).is_err());
    std::fs::rename(&moved_away, &documents).unwrap();
    let session = documents_of(engine.path()).join(WEBUI_SESSION);
    std::fs::write(&session, "not json").unwrap();
    assert!(matches!(
        import(engine.path(), data.path(), 32),
        Err(Failure::Unfinished(_))
    ));
    std::fs::write(&session, &current).unwrap();
    assert!(matches!(
        import(engine.path(), data.path(), 33).unwrap(),
        Imported::Done { files: 3, .. }
    ));
    assert!(!data.path().join(MOVING_FILE).exists());
    assert_eq!(read(data.path(), SESSION), current);
}

#[test]
fn a_marker_path_that_isnt_a_plain_file_leaves_the_profile_untouched() {
    let (engine, _) = three_documents();
    let data = fresh_nightly_start();
    std::fs::create_dir(data.path().join(MARKER_FILE)).unwrap();
    let before = snapshot(data.path());
    assert!(matches!(
        import(engine.path(), data.path(), 3),
        Err(Failure::Untouched(_))
    ));
    assert!(!data.path().join(MOVING_FILE).exists());
    assert_eq!(snapshot(data.path()), before);
}

#[test]
fn a_staging_folder_a_crash_left_is_cleared_and_the_import_goes_on() {
    let (engine, current) = three_documents();
    let data = tempfile::tempdir().unwrap();
    let stale = data.path().join(STAGING_DIR);
    std::fs::create_dir(&stale).unwrap();
    std::fs::write(stale.join(SESSION), "half").unwrap();
    assert!(matches!(
        import(engine.path(), data.path(), 2).unwrap(),
        Imported::Done { files: 3, .. }
    ));
    assert!(!stale.exists());
    assert_eq!(read(data.path(), SESSION), current);
}

#[test]
fn only_a_valid_import_marker_counts_as_adopted_on_the_next_start() {
    let (engine, _) = three_documents();
    let data = tempfile::tempdir().unwrap();
    import(engine.path(), data.path(), 144).unwrap();
    assert_eq!(
        crate::adopt::decide(data.path(), true),
        crate::adopt::Prepared::AlreadyAdopted
    );
    let marker = data.path().join(MARKER_FILE);
    for (stamp, unreadable) in [(145, "not json"), (146, r#"{"version":1}"#)] {
        std::fs::write(&marker, unreadable).unwrap();
        assert!(
            matches!(
                crate::adopt::decide(data.path(), true),
                crate::adopt::Prepared::Needed(_)
            ),
            "{unreadable}"
        );
        std::fs::write(data.path().join(MOVING_FILE), "").unwrap();
        assert!(
            matches!(
                import(engine.path(), data.path(), stamp),
                Ok(Imported::Done { files: 3, .. })
            ),
            "{unreadable}"
        );
        assert!(has_valid_marker(data.path()));
        assert!(!data.path().join(MOVING_FILE).exists());
    }
    std::fs::remove_file(&marker).unwrap();
    std::fs::create_dir(&marker).unwrap();
    assert!(matches!(
        crate::adopt::decide(data.path(), true),
        crate::adopt::Prepared::Needed(_)
    ));
}
