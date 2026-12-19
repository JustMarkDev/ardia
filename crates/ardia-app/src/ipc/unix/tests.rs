use super::connection::{now_seconds, serial_request};
use super::folder::take_lock;
use super::*;
use crate::control_doorbell::Grant;
use crate::ipc::wire::read_line;
use serde_json::Value;
use std::io::{BufReader, Read};
use std::os::unix::fs::{MetadataExt, PermissionsExt};

#[test]
fn persistent_sessions_have_no_idle_cutoff_and_timed_ones_wait_for_expiry() {
    assert_eq!(read_timeout(&Grant::default(), 100.0), None);
    let timed = Grant {
        until: Some(10_000.0),
        ..Grant::default()
    };
    assert_eq!(read_timeout(&timed, 100.0), Some(IDLE_TIMEOUT));
    assert!(!expired(&timed, 100.0));
    assert!(expired(&timed, 10_000.0));
    assert!(!expired(&Grant::default(), f64::MAX));
}

struct Pieces(Vec<Option<&'static [u8]>>);

impl Read for Pieces {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.0.is_empty() {
            return Ok(0);
        }
        match self.0.remove(0) {
            Some(bytes) => {
                out[..bytes.len()].copy_from_slice(bytes);
                Ok(bytes.len())
            }
            None => Err(io::Error::from(io::ErrorKind::WouldBlock)),
        }
    }
}

#[test]
fn only_read_only_requests_run_alongside_others_on_one_connection() {
    for line in [
        br#"{"id":1,"method":"tabs.list"}"#.as_slice(),
        br#"{"id":2,"method":"tabs.screenshot","params":{"tab":"1"}}"#,
    ] {
        assert!(!serial_request(line), "{}", String::from_utf8_lossy(line));
    }
    for line in [
        br#"{"id":1,"method":"devtools.batch","params":{"session":1}}"#.as_slice(),
        br#"{"id":2,"method":"hello"}"#,
        br#"{"id":3,"method":"subscribe","params":{"events":[]}}"#,
        br#"{"id":4,"method":"devtools.attach","params":{"tab":"1"}}"#,
        br#"{"id":5,"method":"devtools.detach","params":{"session":1}}"#,
        br#"{"id":6,"method":"tabs.hold","params":{"tab":"1"}}"#,
        b"not json",
    ] {
        assert!(serial_request(line), "{}", String::from_utf8_lossy(line));
    }
}

#[test]
fn a_line_split_across_a_read_timeout_is_kept_whole() {
    let mut reader = BufReader::new(Pieces(vec![Some(b"{\"id\":"), None, Some(b"1}\n")]));
    let mut line = Vec::new();
    assert!(read_line(&mut reader, &mut line).is_err());
    assert!(read_line(&mut reader, &mut line).expect("a line"));
    assert_eq!(line, b"{\"id\":1}\n");
    line.clear();
    assert!(!read_line(&mut reader, &mut line).expect("closed"));
}

#[test]
fn the_socket_folder_must_be_private_and_the_peer_the_same_user() {
    let dir = tempfile::tempdir().expect("dir");
    let folder = std::fs::canonicalize(dir.path())
        .expect("real")
        .join("data");
    std::fs::create_dir(&folder).expect("data");
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).expect("private");
    assert_eq!(folder_problem(&folder), None);
    assert_eq!(ancestor_problem(&folder), None);
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o777)).expect("open");
    assert!(folder_problem(&folder).is_some_and(|p| p.contains("Others can write")));
    let inner = folder.join("inner");
    std::fs::create_dir(&inner).expect("inner");
    assert!(ancestor_problem(&inner).is_some_and(|p| p.contains("could swap it")));
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).expect("private");
    let link = folder.join("link");
    std::os::unix::fs::symlink(&inner, &link).expect("link");
    assert!(folder_problem(&link).is_some_and(|p| p.contains("isn't a real folder")));
    let socket = inner.join("s.sock");
    let listener = claim(&socket).expect("claimed");
    let mode = std::fs::symlink_metadata(&socket).expect("socket").mode() & 0o777;
    assert_eq!(mode, 0o600);
    drop(listener);
    let (mine, theirs) = UnixStream::pair().expect("pair");
    assert!(same_user(&mine) && same_user(&theirs));
}

#[test]
fn a_write_to_a_program_that_stopped_reading_ends_when_its_approval_runs_out() {
    let (ours, theirs) = UnixStream::pair().expect("pair");
    let grant = Grant {
        key: Some("program".into()),
        until: Some(now_seconds() + 0.3),
        ..Grant::default()
    };
    let writer: crate::control_events::Writer = Arc::new(parking_lot::Mutex::new(Box::new(
        ExpiringWriter::new(ours, grant, Weak::new()),
    )));
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let line = "x".repeat(4 << 20);
        let wrote = crate::control_events::write_permitted(&writer, &|| true, &line);
        let _ = done.send(wrote);
    });
    let wrote = finished.recv_timeout(Duration::from_secs(5));
    assert_eq!(wrote, Ok(false), "the blocked write gives up at expiry");
    let mut rest = Vec::new();
    let mut theirs = theirs;
    let _ = theirs.set_read_timeout(Some(Duration::from_secs(5)));
    assert!(
        theirs.read_to_end(&mut rest).is_ok(),
        "the program is cut off"
    );
    assert!(rest.len() < 4 << 20);
}

fn add_acl(path: &Path, entry: &str) {
    let added = std::process::Command::new("/bin/chmod")
        .arg("+a")
        .arg(entry)
        .arg(path)
        .status()
        .expect("chmod");
    assert!(added.success(), "chmod +a {entry}");
}

fn private_folder(dir: &tempfile::TempDir, name: &str) -> PathBuf {
    let folder = std::fs::canonicalize(dir.path()).expect("real").join(name);
    std::fs::create_dir(&folder).expect("folder");
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).expect("private");
    folder
}

#[cfg(target_os = "macos")]
#[test]
fn an_access_list_that_lets_someone_else_in_is_refused_like_the_old_app() {
    let dir = tempfile::tempdir().expect("dir");
    let folder = private_folder(&dir, "data");
    assert_eq!(folder_problem(&folder), None);
    add_acl(&folder, "everyone deny delete");
    assert_eq!(folder_problem(&folder), None, "a deny-only list is fine");
    add_acl(&folder, "everyone allow list");
    assert!(
        folder_problem(&folder).is_some_and(|p| p.contains("access list")),
        "{:?}",
        folder_problem(&folder)
    );
    let holder = private_folder(&dir, "holder");
    let inner = holder.join("inner");
    std::fs::create_dir(&inner).expect("inner");
    std::fs::set_permissions(&inner, std::fs::Permissions::from_mode(0o700)).expect("private");
    assert_eq!(ancestor_problem(&inner), None);
    add_acl(&holder, "everyone allow list");
    assert_eq!(
        ancestor_problem(&inner),
        None,
        "reading a parent changes nothing"
    );
    add_acl(&holder, "everyone allow delete_child");
    assert!(
        ancestor_problem(&inner).is_some_and(|p| p.contains("access list")),
        "{:?}",
        ancestor_problem(&inner)
    );
}

#[test]
fn one_server_holds_the_socket_lock_until_it_stops() {
    let dir = tempfile::tempdir().expect("dir");
    let folder = private_folder(&dir, "data");
    let socket = folder.join("ArdiaControl.sock");
    let first = claim(&socket).expect("claimed");
    std::fs::remove_file(&socket).expect("gone before it was published");
    let second = claim(&socket);
    assert!(
        second
            .as_ref()
            .is_err_and(|p| p.kind() == io::ErrorKind::AddrInUse),
        "a second server never publishes over the first: {second:?}"
    );
    assert!(std::fs::symlink_metadata(&socket).is_err());
    let lock = lock_path(&socket);
    assert_eq!(
        std::fs::symlink_metadata(&lock).expect("lock").mode() & 0o7777,
        0o600
    );
    drop(first);
    std::fs::set_permissions(&lock, std::fs::Permissions::from_mode(0o644)).expect("loosened");
    if ardia_platform::OsKind::current().is_mac() {
        add_acl(&lock, "everyone allow read");
    }
    let again = claim(&socket).expect("the lock is free once the first stops");
    assert_eq!(
        std::fs::symlink_metadata(&lock).expect("lock").mode() & 0o7777,
        0o600
    );
    assert_eq!(
        extended_access(std::os::fd::AsFd::as_fd(&again.1).as_raw_fd()),
        Access::None
    );
    drop(again);
    std::fs::remove_file(&lock).expect("lock");
    std::os::unix::fs::symlink(folder.join("elsewhere"), &lock).expect("link");
    assert!(
        claim(&socket).is_err(),
        "a linked lock file is never followed"
    );
    assert!(std::fs::symlink_metadata(folder.join("elsewhere")).is_err());
}

#[test]
fn stale_unreadable_owned_lock_recovers_and_healthy_detects_missing_socket() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let dir = tempfile::tempdir().expect("dir");
    let folder = private_folder(&dir, "data");
    let socket = folder.join("ArdiaControl.sock");
    let lock = lock_path(&socket);
    std::fs::write(&lock, b"").expect("lock");
    if ardia_platform::OsKind::current().is_mac() {
        std::fs::set_permissions(&lock, std::fs::Permissions::from_mode(0o000))
            .expect("unreadable");
    }
    let store = Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("ipc-stale-lock"),
    ));
    let engine: Arc<dyn ardia_engine::BrowserEngine> =
        Arc::new(ardia_engine::MockBrowserEngine::started());
    let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
    let server = ControlServer::start(socket.clone(), &app).expect("recovered lock");
    assert!(server.healthy());
    assert_eq!(
        std::fs::symlink_metadata(&lock).expect("lock").mode() & 0o7777,
        0o600
    );
    std::fs::remove_file(&socket).expect("remove socket");
    assert!(!server.healthy());
    drop(server);
}

#[test]
fn control_socket_recovers_on_demand_after_lock_clears_and_recreates_after_wake() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let dir = tempfile::tempdir().expect("dir");
    let folder = private_folder(&dir, "data");
    let socket = folder.join("ArdiaControl.sock");
    let mut session = ardia_state::persistence::session::SessionData::fresh(
        ardia_state::persistence::session::LoadOptions::default(),
    );
    session.settings.cli_control = true;
    let store = Arc::new(ardia_state::BrowserStore::in_memory(
        ardia_state::BrowserState::from_session(session, 1_795_000_000_000),
        ardia_state::ids::IdGen::with_launch("ipc-wake-recovery"),
    ));
    let engine: Arc<dyn ardia_engine::BrowserEngine> =
        Arc::new(ardia_engine::MockBrowserEngine::started());
    let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
    let held = take_lock(&socket).expect("initial holder");
    app.configure_control_socket(folder, Some(socket.clone()));
    assert!(!app.control_socket_healthy());
    let note = app
        .program_control_note()
        .expect("explain the unavailable socket");
    assert!(
        note.contains("Another Ardia is serving this data folder"),
        "{note}"
    );
    drop(held);
    app.sync_control_server();
    assert!(app.control_socket_healthy());
    assert_eq!(app.program_control_note(), None);
    assert!(UnixStream::connect(&socket).is_ok());
    std::fs::remove_file(&socket).expect("simulate socket lost during sleep");
    assert!(!app.control_socket_healthy());
    crate::control_signals::notify_wake_in_scope();
    assert!(app.control_socket_healthy());
    assert!(UnixStream::connect(&socket).is_ok());
    app.stop_control_socket();
}

#[test]
fn a_wake_that_lands_during_another_restart_still_finds_the_socket_healthy() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let dir = tempfile::tempdir().expect("dir");
    let folder = private_folder(&dir, "data");
    let socket = folder.join("ArdiaControl.sock");
    let app = control_app(&folder, "ipc-wake-during-restart");
    app.configure_control_socket(folder, Some(socket.clone()));
    assert!(app.control_socket_healthy());
    for _ in 0..40 {
        std::fs::remove_file(&socket).expect("simulate socket lost during sleep");
        let start = Arc::new(std::sync::Barrier::new(2));
        let rival = {
            let app = Arc::clone(&app);
            let start = Arc::clone(&start);
            std::thread::spawn(move || {
                start.wait();
                app.ensure_control_socket()
            })
        };
        start.wait();
        crate::control_signals::notify_wake_in_scope();
        assert!(app.control_socket_healthy());
        rival.join().expect("rival restart");
    }
    app.stop_control_socket();
}

#[test]
fn a_restart_while_a_spawned_child_still_holds_copies_of_the_servers_fds_succeeds() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let dir = tempfile::tempdir().expect("dir");
    let folder = private_folder(&dir, "data");
    let socket = folder.join("ArdiaControl.sock");
    let app = control_app(&folder, "ipc-spawned-child-copies");
    app.set_control_socket_retry_delay(Duration::from_secs(3600));
    let held = take_lock(&socket).expect("another instance holds the lock");
    app.configure_control_socket(folder, Some(socket.clone()));
    assert!(!app.control_socket_healthy());
    let spawned_child_copy = std::os::fd::AsFd::as_fd(&held)
        .try_clone_to_owned()
        .expect("copy");
    drop(held);
    assert!(app.ensure_control_socket());
    drop(spawned_child_copy);
    let spawned_child_copies = app.control_socket_fd_copies();
    assert_eq!(spawned_child_copies.len(), 2);
    std::fs::remove_file(&socket).expect("simulate socket lost during sleep");
    crate::control_signals::notify_wake_in_scope();
    assert!(app.control_socket_healthy());
    drop(spawned_child_copies);
    assert!(UnixStream::connect(&socket).is_ok());
    app.stop_control_socket();
}

#[test]
fn a_retry_left_from_a_busy_lock_never_recreates_a_socket_that_started_since() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let dir = tempfile::tempdir().expect("dir");
    let folder = private_folder(&dir, "data");
    let socket = folder.join("ArdiaControl.sock");
    let app = control_app(&folder, "ipc-stale-retry");
    app.set_control_socket_retry_delay(Duration::from_secs(3600));
    let held = take_lock(&socket).expect("another instance holds the lock");
    app.configure_control_socket(folder, Some(socket.clone()));
    assert_eq!(app.control_socket_retry_state(), (true, 1));
    let (epoch, token) = (app.control_socket_epoch(), app.control_socket_retry_token());
    drop(held);
    assert!(app.ensure_control_socket());
    assert_eq!(app.control_socket_retry_state(), (false, 0));
    std::fs::remove_file(&socket).expect("simulate socket lost during sleep");
    assert!(!app.run_control_socket_retry(epoch, token));
    assert!(!socket.exists());
    assert!(!app.control_socket_healthy());
    app.stop_control_socket();
}

#[test]
fn a_retry_still_waiting_for_a_busy_lock_starts_the_socket_once_the_lock_clears() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let dir = tempfile::tempdir().expect("dir");
    let folder = private_folder(&dir, "data");
    let socket = folder.join("ArdiaControl.sock");
    let app = control_app(&folder, "ipc-current-retry");
    app.set_control_socket_retry_delay(Duration::from_secs(3600));
    let held = take_lock(&socket).expect("another instance holds the lock");
    app.configure_control_socket(folder, Some(socket));
    assert_eq!(app.control_socket_retry_state(), (true, 1));
    let (epoch, token) = (app.control_socket_epoch(), app.control_socket_retry_token());
    assert!(!app.run_control_socket_retry(epoch, token));
    assert_eq!(app.control_socket_retry_state(), (true, 2));
    drop(held);
    assert!(app.run_control_socket_retry(epoch, token));
    assert_eq!(app.control_socket_retry_state(), (false, 0));
    assert!(app.control_socket_healthy());
    app.stop_control_socket();
}

#[test]
fn a_retry_refused_during_a_quit_still_lets_a_later_start_schedule_another() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let dir = tempfile::tempdir().expect("dir");
    let folder = private_folder(&dir, "data");
    let socket = folder.join("ArdiaControl.sock");
    let app = control_app(&folder, "ipc-retry-while-quitting");
    app.set_control_socket_retry_delay(Duration::from_secs(3600));
    let held = take_lock(&socket).expect("another instance holds the lock");
    app.configure_control_socket(folder, Some(socket));
    assert_eq!(app.control_socket_retry_state(), (true, 1));
    let (epoch, token) = (app.control_socket_epoch(), app.control_socket_retry_token());
    app.shutting_down.store(true, Ordering::Release);
    assert!(!app.run_control_socket_retry(epoch, token));
    assert_eq!(app.control_socket_retry_state(), (false, 1));
    app.shutting_down.store(false, Ordering::Release);
    assert!(!app.ensure_control_socket());
    assert_eq!(app.control_socket_retry_state(), (true, 2));
    drop(held);
    app.stop_control_socket();
}

#[test]
fn a_data_folder_an_older_ardia_left_group_writable_still_gets_its_control_socket() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let dir = tempfile::tempdir().expect("dir");
    let folder = std::fs::canonicalize(dir.path())
        .expect("real")
        .join("ardia-gpui");
    std::fs::create_dir(&folder).expect("data");
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o775))
        .expect("group writable");
    let crate::instance::Claim::Ours(lock) = crate::instance::claim(&folder).expect("claimed")
    else {
        panic!("nothing else holds the folder");
    };
    assert_eq!(folder_problem(&folder), None);
    let socket = folder.join("ArdiaControl.sock");
    let app = control_app(&folder, "ipc-group-writable");
    app.configure_control_socket(folder, Some(socket.clone()));
    app.sync_control_server();
    assert!(app.control_socket_healthy());
    assert!(UnixStream::connect(&socket).is_ok());
    app.stop_control_socket();
    drop(lock);
}

fn control_app(folder: &Path, launch: &str) -> Arc<AppCoordinator> {
    let mut session = ardia_state::persistence::session::SessionData::fresh(
        ardia_state::persistence::session::LoadOptions::default(),
    );
    session.settings.cli_control = true;
    let store = Arc::new(ardia_state::BrowserStore::in_memory(
        ardia_state::BrowserState::from_session(session, 1_795_000_000_000),
        ardia_state::ids::IdGen::with_launch(launch),
    ));
    let engine: Arc<dyn ardia_engine::BrowserEngine> =
        Arc::new(ardia_engine::MockBrowserEngine::started());
    AppCoordinator::new(
        store,
        engine,
        crate::CoordinatorConfig {
            data_dir: Some(folder.to_path_buf()),
            ..crate::CoordinatorConfig::default()
        },
    )
}

fn wait_until(what: &str, condition: impl Fn() -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !condition() {
        assert!(std::time::Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn control_socket_disabled_at_launch_explains_how_to_enable_it() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let dir = tempfile::tempdir().unwrap();
    let folder = private_folder(&dir, "data");
    let app = control_app(&folder, "ipc-disabled");
    app.configure_control_socket(folder.clone(), None);
    let note = app.program_control_note().expect("explain disabled IPC");
    assert!(note.contains("--no-ipc"), "{note}");
    app.configure_control_socket(folder.clone(), Some(folder.join("ArdiaControl.sock")));
    assert!(app.control_socket_healthy());
    assert_eq!(app.program_control_note(), None);
    app.stop_control_socket();
}

#[test]
fn a_persistently_held_lock_retries_a_bounded_number_of_times() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let dir = tempfile::tempdir().expect("dir");
    let folder = private_folder(&dir, "data");
    let socket = folder.join("ArdiaControl.sock");
    let app = control_app(&folder, "ipc-held-lock");
    app.set_control_socket_retry_delay(Duration::from_millis(1));
    let held = take_lock(&socket).expect("another instance holds the lock");
    app.configure_control_socket(folder, Some(socket));
    wait_until("retries to run out", || {
        app.control_socket_retry_state() == (false, 20)
    });
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(app.control_socket_retry_state(), (false, 20));
    assert!(!app.control_socket_healthy());
    drop(held);
    assert!(app.ensure_control_socket());
    assert_eq!(app.control_socket_retry_state(), (false, 0));
    app.stop_control_socket();
}

#[test]
fn a_socket_whose_mode_was_changed_is_unhealthy_and_is_recreated() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let dir = tempfile::tempdir().expect("dir");
    let folder = private_folder(&dir, "data");
    let socket = folder.join("ArdiaControl.sock");
    let app = control_app(&folder, "ipc-socket-mode");
    app.configure_control_socket(folder, Some(socket.clone()));
    assert!(app.control_socket_healthy());
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o000)).expect("chmod");
    assert!(!app.control_socket_healthy());
    app.check_control_socket_health();
    assert!(app.control_socket_healthy());
    assert_eq!(
        std::fs::symlink_metadata(&socket).expect("socket").mode() & 0o777,
        0o600
    );
    assert!(UnixStream::connect(&socket).is_ok());
    app.stop_control_socket();
}

#[test]
fn wake_recovery_from_another_scope_restarts_the_socket_in_its_own_scope() {
    let registered = crate::control_scope::ControlScope::fresh();
    let _entered = registered.enter();
    let dir = tempfile::tempdir().expect("dir");
    let folder = private_folder(&dir, "data");
    let socket = folder.join("ArdiaControl.sock");
    let app = control_app(&folder, "ipc-wake-scope");
    app.configure_control_socket(folder, Some(socket.clone()));
    std::fs::remove_file(&socket).expect("lost during sleep");
    let waker = Arc::clone(&app);
    std::thread::spawn(move || {
        assert_eq!(
            crate::control_scope::ControlScope::current(),
            crate::control_scope::ControlScope::PROCESS
        );
        waker.on_system_wake();
        waker.check_control_socket_health();
    })
    .join()
    .expect("waker");
    assert!(app.control_socket_healthy());
    assert_eq!(app.control_socket_server_scope(), Some(registered));
    app.stop_control_socket();
}

#[test]
fn teardown_from_another_scope_clears_only_the_servers_own_scope() {
    let owner = crate::control_scope::ControlScope::fresh();
    let other = crate::control_scope::ControlScope::fresh();
    let dir = tempfile::tempdir().expect("dir");
    let folder = private_folder(&dir, "data");
    let socket = folder.join("ArdiaControl.sock");
    let app = control_app(&folder, "ipc-teardown-scope");
    owner.run(|| app.configure_control_socket(folder.clone(), Some(socket.clone())));
    assert!(app.control_socket_healthy());
    other.run(|| app.stop_control_socket());
    let count = |scope: crate::control_scope::ControlScope| {
        scope.run(|| super::super::TEARDOWNS.with(|count| *count))
    };
    assert_eq!((count(owner), count(other)), (1, 0));
    owner.run(|| app.configure_control_socket(folder.clone(), Some(socket.clone())));
    other.run(|| app.configure_control_socket(folder, Some(socket)));
    assert_eq!((count(owner), count(other)), (2, 0));
    app.stop_control_socket();
    assert_eq!(count(other), 1);
}

#[test]
fn a_start_from_a_superseded_configuration_never_installs_its_server() {
    let first = crate::control_scope::ControlScope::fresh();
    let second = crate::control_scope::ControlScope::fresh();
    let dir = tempfile::tempdir().expect("dir");
    let folder = private_folder(&dir, "data");
    let socket = folder.join("ArdiaControl.sock");
    let app = control_app(&folder, "ipc-superseded-start");
    first.run(|| app.configure_control_socket(folder.clone(), Some(socket.clone())));
    let superseded = app.control_socket_epoch();
    second.run(|| app.configure_control_socket(folder.clone(), Some(socket.clone())));
    drop(app.take_control_socket_server());
    assert!(!first.run(|| app.ensure_control_socket_for(superseded)));
    assert!(!app.control_socket_healthy());
    assert_eq!(app.control_socket_retry_state(), (false, 0));
    assert!(app.ensure_control_socket());
    assert_eq!(app.control_socket_server_scope(), Some(second));
    app.stop_control_socket();
}

struct SwitchablePeer(parking_lot::Mutex<crate::control_peer::ControlPeer>);

impl crate::control_doorbell::PeerSource for SwitchablePeer {
    fn identify(
        &self,
        _: std::os::fd::RawFd,
    ) -> Option<(
        crate::control_peer::ControlPeer,
        crate::control_peer::PeerToken,
    )> {
        let peer = self.0.lock().clone();
        let token = crate::control_peer::token_for(
            unsafe { libc::geteuid() },
            unsafe { libc::getegid() },
            peer.pid,
            1,
        )?;
        Some((peer, token))
    }

    fn alive(&self, _: &crate::control_peer::PeerToken) -> bool {
        true
    }
}

fn command_line(cdhash: &str, path: &str) -> crate::control_peer::ControlPeer {
    crate::control_peer::ControlPeer {
        pid: 4242,
        path: Some(path.to_owned()),
        identifier: None,
        signer: crate::control_peer::Signer::Other,
        developer: None,
        cdhash: Some(cdhash.to_owned()),
        hardened: false,
        bundle_name: None,
    }
}

fn ask_status(app: &Arc<AppCoordinator>, socket: &Path, wait: Duration) -> Option<Value> {
    use std::io::BufRead;
    let mut stream = UnixStream::connect(socket).expect("connect");
    writeln!(
        stream,
        "{}",
        serde_json::json!({"id": 7, "method": "status"})
    )
    .expect("send");
    let (sender, answered) = std::sync::mpsc::channel();
    let reader = stream.try_clone().expect("reader");
    std::thread::spawn(move || {
        let mut line = String::new();
        if BufReader::new(reader)
            .read_line(&mut line)
            .is_ok_and(|n| n > 0)
        {
            let _ = sender.send(line);
        }
    });
    let deadline = std::time::Instant::now() + wait;
    while std::time::Instant::now() < deadline {
        app.pump();
        if let Ok(line) = answered.try_recv() {
            return serde_json::from_str(&line).ok();
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let _ = stream.shutdown(std::net::Shutdown::Both);
    None
}

#[test]
fn an_updated_command_line_client_needs_a_fresh_decision_while_the_approved_one_is_served() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let dir = tempfile::tempdir().expect("dir");
    let folder = private_folder(&dir, "data");
    let socket = folder.join("ArdiaControl.sock");
    let app = control_app(&folder, "ipc-cli-boundary");
    app.set_control_policy(crate::control_peer::Policy::default());
    let installed = "/Users/me/.ardia/plugins/command-line/0.6.0/ardia";
    let approved = command_line("aaaa", installed);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_secs_f64();
    let key = approved.approval_key().expect("key");
    assert!(
        crate::control_approvals::add(&folder, approved.approval(&key, now, None), now).is_some()
    );
    let peers = Arc::new(SwitchablePeer(parking_lot::Mutex::new(approved)));
    app.set_control_peers(peers.clone());
    app.configure_control_socket(folder.clone(), Some(socket.clone()));
    assert!(app.control_socket_healthy());

    let served = ask_status(&app, &socket, Duration::from_secs(10))
        .expect("the approved client is answered");
    assert_eq!(served["id"], serde_json::json!(7));
    assert!(served.get("result").is_some(), "{served}");
    assert!(served.get("error").is_none(), "{served}");

    for updated in [
        command_line("bbbb", installed),
        command_line("aaaa", "/Users/me/.ardia/plugins/command-line/0.7.0/ardia"),
    ] {
        *peers.0.lock() = updated.clone();
        assert!(matches!(
            crate::control_peer::Policy::default().verdict(
                &updated,
                &crate::control_approvals::load(&folder, now).entries,
                now
            ),
            crate::control_peer::Verdict::Ask(Some(_))
        ));
        let answer = ask_status(&app, &socket, Duration::from_millis(300));
        assert!(
            answer.as_ref().is_none_or(|a| a.get("result").is_none()),
            "a changed client is asked again instead of being served: {answer:?}"
        );
    }
    let kept: Vec<String> = crate::control_approvals::load(&folder, now)
        .entries
        .into_iter()
        .map(|approval| approval.key)
        .collect();
    assert_eq!(kept, vec![key]);
    app.stop_control_socket();
}
