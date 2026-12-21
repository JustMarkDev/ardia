use crate::control_peer::tests::stored;
use crate::control_peer::{
    ControlPeer, Policy, Verdict, acts_for_others, alive, launched_from_own_install,
    own_executable, peer_token, remember_own_executable, resolve, resolve_self, started_of,
    token_for,
};
use crate::platform::control_peer as linux;

#[test]
fn the_install_folder_is_the_one_the_app_started_from_not_where_an_update_moved_it() {
    remember_own_executable();
    let started = own_executable().expect("own executable");
    assert_eq!(
        Policy::for_launch(false, None).own_executable.as_deref(),
        Some(started.as_str())
    );
    assert!(!launched_from_own_install(
        "/usr/lib/ardia.old-4242/ardia (deleted)",
        "/usr/lib/ardia/ardia"
    ));
    assert!(launched_from_own_install(
        "/usr/lib/ardia/ardia",
        "/usr/lib/ardia/ardia"
    ));
}

#[test]
fn a_launch_from_the_browsers_own_install_folder_is_its_own_code_across_an_update() {
    let ours = [
        ("/usr/lib/ardia/chrome (deleted)", "/usr/lib/ardia/ardia"),
        ("/usr/lib/ardia/chrome (deleted)", "/usr/lib/ardia/chrome"),
        ("/usr/lib/ardia/chrome", "/usr/lib/ardia/ardia"),
        ("/usr/lib/ardia/ardia (deleted)", "/usr/lib/ardia/ardia"),
        ("/opt/ardia/lib/ardia/ardia", "/opt/ardia/lib/ardia/chrome"),
        (
            "/home/a/build/ardia_app-1f2e",
            "/home/a/build/ardia_app-1f2e",
        ),
    ];
    for (own, peer) in ours {
        assert!(launched_from_own_install(own, peer), "{own} {peer}");
    }
    let strangers = [
        ("/usr/lib/ardia/ardia", "/usr/lib/ardia/chrome-sandbox"),
        (
            "/usr/lib/ardia/ardia",
            "/usr/lib/ardia/chrome_crashpad_handler",
        ),
        ("/usr/lib/ardia/ardia", "/usr/lib/chromium/chrome"),
        ("/usr/lib/ardia/ardia", "/tmp/ardia"),
        ("/usr/lib/ardia/ardia", "/usr/lib/ardia/sub/ardia"),
        ("/usr/lib/ardia/ardia", "ardia"),
        ("ardia (deleted)", "ardia"),
        (
            "/home/a/build/ardia_app-1f2e",
            "/home/a/build/ardia_app-9c8d",
        ),
    ];
    for (own, peer) in strangers {
        assert!(!launched_from_own_install(own, peer), "{own} {peer}");
    }
}

#[test]
fn linux_names_its_own_executable_by_path_without_reading_it() {
    let me = resolve_self();
    assert_eq!(me.pid, std::process::id() as i32);
    assert_eq!(
        me.path.as_deref(),
        std::env::current_exe()
            .ok()
            .as_deref()
            .and_then(|p| p.to_str())
    );
    assert_eq!(me.cdhash, None);
    assert_eq!(me.approval_key(), None);
    let (one, two) = std::os::unix::net::UnixStream::pair().unwrap();
    use std::os::fd::AsRawFd;
    let token = peer_token(one.as_raw_fd()).expect("SO_PEERCRED answers");
    assert_eq!(token.pid(), std::process::id() as i32);
    assert!(alive(&token));
    let connected = resolve(&token);
    assert_eq!(connected.path, me.path);
    assert_eq!(
        connected.cdhash, None,
        "the app's own install is never hashed"
    );
    let policy = Policy {
        own_code: Some(me),
        ..Policy::default()
    };
    assert_eq!(policy.verdict(&connected, &[], 0.0), Verdict::Ask(None));
    drop(two);
}

pub(crate) mod programs {
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command};
    use std::time::{Duration, Instant};

    use sha2::{Digest, Sha256};

    use super::linux;
    use crate::control_peer::{PeerToken, token_for};

    pub(crate) struct Program {
        child: Child,
        pub(crate) token: PeerToken,
    }

    impl Drop for Program {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    fn system_sleep() -> &'static str {
        ["/usr/bin/sleep", "/bin/sleep"]
            .into_iter()
            .find(|path| Path::new(path).is_file())
            .expect("a sleep binary")
    }

    fn shell(script: &str, source: &str, path: &Path) {
        let status = Command::new("sh")
            .arg("-c")
            .arg(script)
            .arg("sh")
            .arg(source)
            .arg(path)
            .status()
            .expect("sh");
        assert!(status.success(), "{script}");
    }

    pub(crate) fn install(folder: &Path) -> PathBuf {
        install_as(folder, "sleep")
    }

    pub(crate) fn install_as(folder: &Path, name: &str) -> PathBuf {
        copy_as(system_sleep(), folder, name)
    }

    pub(crate) fn copy_as(source: &str, folder: &Path, name: &str) -> PathBuf {
        std::fs::create_dir_all(folder).expect("folder");
        let path = folder.join(name);
        shell(r#"cp "$1" "$2" && chmod 755 "$2""#, source, &path);
        std::fs::canonicalize(path).expect("canonical")
    }

    pub(crate) fn change(path: &Path) {
        shell(r#"printf '\n' >> "$2""#, system_sleep(), path);
    }

    pub(crate) fn hash_of(path: &Path) -> String {
        format!("{:x}", Sha256::digest(std::fs::read(path).expect("read")))
    }

    pub(crate) fn run_script(interpreter: &Path, script: &Path) -> Program {
        let child = Command::new(interpreter)
            .arg(script)
            .stdin(std::process::Stdio::piped())
            .spawn()
            .expect("spawn");
        program(child)
    }

    fn wait_until_it_runs_its_own_program(pid: i32) {
        let link = format!("/proc/{pid}/exe");
        let ours = std::fs::read_link("/proc/self/exe").expect("this program");
        let deadline = Instant::now() + Duration::from_secs(30);
        while std::fs::read_link(&link).is_ok_and(|shown| shown == ours) {
            assert!(
                Instant::now() < deadline,
                "process {pid} never replaced the test's own program"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn program(child: Child) -> Program {
        let pid = child.id() as i32;
        wait_until_it_runs_its_own_program(pid);
        let started = linux::start_time(pid).expect("start time");
        let token = token_for(
            unsafe { libc::geteuid() },
            unsafe { libc::getegid() },
            pid,
            started,
        )
        .expect("token");
        Program { child, token }
    }

    pub(crate) fn run(path: &Path) -> Program {
        use std::os::unix::process::CommandExt;
        let child = Command::new(path)
            .arg0("sleep")
            .arg("60")
            .spawn()
            .expect("spawn");
        program(child)
    }
}

#[test]
fn appimage_relaunches_require_the_same_browser_across_mounts() {
    let root = tempfile::tempdir().unwrap();
    let own = programs::install_as(&root.path().join(".mount_Ardia123456/lib/ardia"), "ardia");
    let other = programs::install_as(&root.path().join(".mount_Ardia654321/lib/ardia"), "ardia");
    let matches = |peer: &ControlPeer| linux::matches_appimage(own.to_str().unwrap(), peer, &own);
    let running = programs::run(&other);
    let mut peer = resolve(&running.token);
    assert!(matches(&peer));
    assert!(!linux::matches_appimage(
        "/usr/lib/ardia/ardia",
        &peer,
        &own
    ));
    assert!(!linux::matches_appimage(
        own.to_str().unwrap(),
        &peer,
        root.path().join("missing")
    ));
    drop(running);
    for (path, accepted) in [
        ("/tmp/appimage_extracted_123/lib/ardia/ardia", true),
        ("/opt/lib/ardia/ardia", false),
        (".mount_Ardia/lib/ardia/ardia", false),
        ("/tmp/.mount_Ardia/lib/ardia/chrome-sandbox", false),
        ("/tmp/.mount_Ardia/other/lib/ardia/ardia", false),
    ] {
        peer.path = Some(path.to_owned());
        assert_eq!(matches(&peer), accepted, "{path}");
    }
    peer.path = Some(other.to_str().unwrap().to_owned());
    peer.cdhash = None;
    assert!(!matches(&peer));
    programs::change(&other);
    let changed = programs::run(&other);
    assert!(!matches(&resolve(&changed.token)));
}

#[test]
fn a_linux_program_is_keyed_by_the_hash_of_the_file_it_runs() {
    let dir = tempfile::tempdir().expect("dir");
    let path = programs::install(dir.path());
    let program = programs::run(&path);
    let peer = resolve(&program.token);
    let hash = programs::hash_of(&path);
    let shown = path.to_str().expect("utf-8").to_owned();
    assert_eq!(peer.path.as_deref(), Some(shown.as_str()));
    assert_eq!(peer.cdhash.as_deref(), Some(hash.as_str()));
    assert_eq!(hash.len(), 64);
    let key = format!("code:{hash}:{shown}");
    assert_eq!(peer.approval_key().as_deref(), Some(key.as_str()));
    assert_eq!(
        resolve(&program.token),
        peer,
        "the same file gives the same key"
    );
    assert_eq!(
        Policy::default().verdict(&peer, &[stored(&key, None)], 0.0),
        Verdict::Approved(key)
    );
}

#[test]
fn a_changed_linux_program_is_not_let_in_by_the_old_programs_approval() {
    let dir = tempfile::tempdir().expect("dir");
    let path = programs::install(dir.path());
    let first = programs::run(&path);
    let old = resolve(&first.token).approval_key().expect("a key");
    drop(first);
    programs::change(&path);
    let second = programs::run(&path);
    let changed = resolve(&second.token);
    let new = changed.approval_key().expect("a key");
    assert_ne!(new, old);
    assert_eq!(
        Policy::default().verdict(&changed, &[stored(&old, None)], 0.0),
        Verdict::Ask(Some(new))
    );
}

#[test]
fn a_linux_program_whose_file_is_gone_or_replaced_can_only_be_allowed_once() {
    let dir = tempfile::tempdir().expect("dir");
    let deleted = programs::install(&dir.path().join("deleted"));
    let running = programs::run(&deleted);
    std::fs::remove_file(&deleted).expect("remove");
    let peer = resolve(&running.token);
    assert_eq!((peer.path.as_deref(), peer.cdhash.as_deref()), (None, None));
    assert_eq!(peer.approval_key(), None);
    let replaced = programs::install(&dir.path().join("replaced"));
    let running = programs::run(&replaced);
    let other = programs::install(&dir.path().join("other"));
    programs::change(&other);
    std::fs::rename(&other, &replaced).expect("rename");
    let peer = resolve(&running.token);
    assert_eq!(peer.cdhash, None);
    assert_eq!(peer.approval_key(), None);
}

#[test]
fn a_linux_program_that_acts_for_others_is_never_remembered() {
    let dir = tempfile::tempdir().expect("dir");
    for name in [
        "python3",
        "nc.openbsd",
        "socat",
        "sshd",
        "sshd-session",
        "systemd-socket-proxyd",
        "gdb",
        "electron",
        "toybox",
        "box64",
        "FEXInterpreter",
        "wine64-preloader",
    ] {
        let path = programs::install_as(&dir.path().join(name), name);
        let running = programs::run(&path);
        let peer = resolve(&running.token);
        assert_eq!(peer.path.as_deref(), path.to_str(), "{name}");
        assert_eq!(peer.cdhash, None, "{name}");
        assert_eq!(peer.approval_key(), None, "{name}");
    }
}

#[test]
fn scripts_run_by_a_renamed_copy_of_an_installed_shell_never_share_an_approval() {
    let dir = tempfile::tempdir().expect("dir");
    let agent = programs::copy_as("/bin/sh", dir.path(), "agent");
    let shown = agent.to_str().expect("utf-8").to_owned();
    assert!(!acts_for_others(&shown));
    for name in ["a.sh", "b.sh"] {
        let script = dir.path().join(name);
        std::fs::write(&script, "read line\n").expect("script");
        let running = programs::run_script(&agent, &script);
        let peer = resolve(&running.token);
        assert_eq!(peer.path.as_deref(), Some(shown.as_str()), "{name}");
        assert_eq!(peer.cdhash, None, "{name}");
        assert_eq!(peer.approval_key(), None, "{name}");
    }
}

#[test]
fn a_live_peer_whose_file_is_gone_is_counted_but_a_runner_left_unkeyed_on_purpose_is_not() {
    let _started = crate::telemetry::test_client::start_isolated(true);
    let unhashed = || {
        ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref())
            .get("control_linux_peer_unhashed")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0)
    };
    let _ = unhashed();
    let dir = tempfile::tempdir().expect("dir");
    let deleted = programs::install(&dir.path().join("deleted"));
    let running = programs::run(&deleted);
    std::fs::remove_file(&deleted).expect("remove");
    assert_eq!(resolve(&running.token).cdhash, None);
    assert_eq!(unhashed(), 1, "a deleted executable is counted");
    let python = programs::install_as(&dir.path().join("python"), "python3");
    let running = programs::run(&python);
    assert_eq!(resolve(&running.token).cdhash, None);
    assert_eq!(unhashed(), 0, "an interpreter is left unkeyed on purpose");
}

#[test]
fn a_debugger_run_directly_or_as_a_renamed_copy_is_never_remembered() {
    let runners = tempfile::tempdir().expect("runners");
    let gdb = programs::install_as(runners.path(), "gdb");
    let running = programs::run(&gdb);
    let direct = resolve(&running.token);
    assert_eq!(direct.path.as_deref(), gdb.to_str());
    assert_eq!(direct.approval_key(), None);
    drop(running);
    let dir = tempfile::tempdir().expect("dir");
    let agent = programs::install_as(dir.path(), "agent");
    let shown = agent.to_str().expect("utf-8").to_owned();
    assert!(!acts_for_others(&shown));
    let running = programs::run(&agent);
    let folders = vec![runners.path().canonicalize().expect("canonical")];
    let renamed = linux::resolve_checking(&running.token, &move |meta, digest| {
        Some(linux::copies_a_runner(&folders, meta, digest))
    });
    assert_eq!(renamed.path.as_deref(), Some(shown.as_str()));
    assert_eq!(renamed.cdhash, None);
    assert_eq!(renamed.approval_key(), None);
    let unrelated = vec![dir.path().canonicalize().expect("canonical")];
    let keyed = linux::resolve_checking(&running.token, &move |meta, digest| {
        Some(linux::copies_a_runner(&unrelated, meta, digest))
    });
    assert_eq!(
        keyed.cdhash.as_deref(),
        Some(programs::hash_of(&agent).as_str())
    );
}

#[test]
fn a_runner_scan_answers_whether_a_program_is_keyed() {
    let dir = tempfile::tempdir().expect("dir");
    let path = programs::install(dir.path());
    let running = programs::run(&path);
    let hashed = linux::resolve_checking(&running.token, &|_, _| Some(false));
    assert_eq!(
        hashed.cdhash.as_deref(),
        Some(programs::hash_of(&path).as_str())
    );
    let copied = linux::resolve_checking(&running.token, &|_, _| Some(true));
    assert_eq!(copied.cdhash, None);
    assert_eq!(copied.path, hashed.path);
}

#[test]
fn a_runner_scan_that_hangs_runs_out_of_time_and_leaves_the_peer_unkeyed() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};
    static SCANS: AtomicUsize = AtomicUsize::new(0);
    let (release, held) = std::sync::mpsc::channel::<()>();
    let held = std::sync::Arc::new(parking_lot::Mutex::new(held));
    let hung = move |_: &std::fs::Metadata, _: &str| {
        let held = held.clone();
        linux::within(&SCANS, 1, Duration::from_millis(100), move || {
            let _ = held.lock().recv();
            false
        })
    };
    let dir = tempfile::tempdir().expect("dir");
    let path = programs::install(dir.path());
    let running = programs::run(&path);
    let started = Instant::now();
    let peer = linux::resolve_checking(&running.token, &hung);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    assert!(peer.path.is_some());
    assert_eq!(peer.cdhash, None);
    assert_eq!(peer.approval_key(), None);
    let started = Instant::now();
    assert_eq!(
        linux::within(&SCANS, 1, Duration::from_secs(30), || true),
        None,
        "a scan still stuck holds its slot, so no new thread is started"
    );
    assert!(started.elapsed() < Duration::from_secs(1));
    release.send(()).expect("release");
    let deadline = Instant::now() + Duration::from_secs(10);
    while SCANS.load(Ordering::Acquire) != 0 {
        assert!(Instant::now() < deadline, "the released scan ends");
        std::thread::yield_now();
    }
    assert_eq!(
        linux::within(&SCANS, 1, Duration::from_secs(10), || true),
        Some(true)
    );
}

#[test]
fn an_unreadable_linux_program_can_only_be_allowed_once() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("dir");
    let path = programs::install(dir.path());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o111)).expect("mode");
    let running = programs::run(&path);
    let peer = resolve(&running.token);
    let root = unsafe { libc::geteuid() } == 0;
    assert_eq!(peer.approval_key().is_some(), root);
}

#[test]
fn a_reused_linux_pid_is_never_keyed_as_the_new_process() {
    let dir = tempfile::tempdir().expect("dir");
    let path = programs::install(dir.path());
    let running = programs::run(&path);
    let reused = token_for(
        unsafe { libc::geteuid() },
        unsafe { libc::getegid() },
        running.token.pid(),
        started_of(&running.token) + 1,
    )
    .expect("token");
    assert_eq!(resolve(&reused), ControlPeer::unknown(running.token.pid()));
}

#[test]
fn hashing_refuses_special_unlinked_and_oversized_files() {
    use std::io::Write;
    assert_eq!(
        linux::executable_digest(
            &mut std::fs::File::open("/dev/null").expect("null"),
            1 << 20
        ),
        None
    );
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("program");
    let mut file = std::fs::File::create(&path).expect("create");
    file.write_all(b"abc").expect("write");
    drop(file);
    let digest =
        |limit| linux::executable_digest(&mut std::fs::File::open(&path).expect("open"), limit);
    assert_eq!(
        digest(3).as_deref(),
        Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
    );
    assert_eq!(digest(2), None);
    let sparse = std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .expect("open");
    sparse.set_len(4 << 20).expect("grow");
    drop(sparse);
    assert_eq!(digest(1 << 20), None);
    let mut unlinked = std::fs::File::open(&path).expect("open");
    std::fs::remove_file(&path).expect("remove");
    assert_eq!(linux::executable_digest(&mut unlinked, 8 << 20), None);
}

#[test]
fn repeated_linux_peer_resolution_hits_digest_cache() {
    use std::io::Write;
    use std::time::Instant;

    let dir = tempfile::tempdir().expect("dir");
    let path = programs::install(dir.path());
    let mut padded = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .expect("open");
    let block = vec![0x90u8; 1024 * 1024];
    for _ in 0..32 {
        padded.write_all(&block).expect("pad");
    }
    drop(padded);

    let running = programs::run(&path);
    let cold_start = Instant::now();
    let first = linux::resolve_checking(&running.token, &|_, _| Some(false));
    let cold_us = cold_start.elapsed().as_micros();

    let warm_start = Instant::now();
    let iters = 200u128;
    for _ in 0..iters {
        let again = linux::resolve_checking(&running.token, &|_, _| Some(false));
        assert_eq!(again, first);
    }
    let warm_us = warm_start.elapsed().as_micros() as f64 / iters as f64;
    assert!(first.cdhash.is_some());
    assert!(
        warm_us < cold_us as f64 / 10.0,
        "expected warm resolve ({warm_us:.1}us) to be >10x faster than cold ({cold_us}us)"
    );
}
