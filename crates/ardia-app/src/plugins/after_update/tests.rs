#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

use super::*;

#[cfg(unix)]
fn script(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(unix)]
fn shell(runs: &Runs, body: &str) -> Child {
    runs.spawn(
        Path::new("/bin/sh"),
        &["-c".to_owned(), body.to_owned()],
        &[("PATH".to_owned(), "/usr/bin:/bin".to_owned())],
        &std::env::temp_dir(),
    )
    .expect("started")
}

#[cfg(unix)]
fn read_pid(path: &Path) -> i32 {
    assert!(until(Duration::from_secs(5), || std::fs::read_to_string(
        path
    )
    .is_ok_and(|t| t.trim().parse::<i32>().is_ok())));
    std::fs::read_to_string(path)
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

#[cfg(unix)]
#[test]
fn a_command_gives_its_exit_code_and_what_it_left_running_is_ended() {
    let runs = Runs::default();
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        runs.wait(shell(&runs, "exit 3"), STEP_DEADLINE, STEP_GRACE),
        Ended::Code(3)
    );
    let left = dir.path().join("left");
    let child = shell(
        &runs,
        &format!(
            "sleep 30 & echo $! > {}.tmp && mv {}.tmp {}; exit 0",
            left.display(),
            left.display(),
            left.display()
        ),
    );
    let started = Instant::now();
    assert_eq!(
        runs.wait(child, STEP_DEADLINE, Duration::from_millis(500)),
        Ended::Code(0)
    );
    let orphan = read_pid(&left);
    assert!(
        crate::plugins::test_processes::pid_gone_within(orphan, Duration::from_secs(2)),
        "the group is ended"
    );
    assert!(started.elapsed() < Duration::from_secs(3));
    assert_eq!(runs.running(), 0);
}

#[cfg(unix)]
#[test]
fn a_command_past_its_deadline_is_killed_and_fails() {
    let runs = Runs::default();
    let child = shell(&runs, "trap '' TERM; sleep 30");
    let started = Instant::now();
    assert_eq!(
        runs.wait(
            child,
            Duration::from_millis(200),
            Duration::from_millis(200)
        ),
        Ended::Failed
    );
    assert!(started.elapsed() < Duration::from_secs(3));
    assert_eq!(runs.running(), 0);
}

#[cfg(unix)]
#[test]
fn quitting_ends_running_groups_counts_how_and_refuses_new_ones() {
    let runs: &'static Runs = Box::leak(Box::new(Runs::default()));
    let dir = tempfile::tempdir().unwrap();
    let ready = dir.path().join("ready");
    let polite = shell(runs, "sleep 30");
    let stubborn = shell(
        runs,
        &format!(
            "trap '' TERM; : > {}; while true; do sleep 1; done",
            ready.display()
        ),
    );
    let waiters: Vec<_> = [polite, stubborn]
        .into_iter()
        .map(|child| std::thread::spawn(move || runs.wait(child, STEP_DEADLINE, STEP_GRACE)))
        .collect();
    assert!(until(Duration::from_secs(5), || ready.exists()));
    let started = Instant::now();
    let stops = runs.stop_for_quit(Duration::from_millis(300), QUIT_BUDGET);
    assert_eq!(
        stops,
        QuitStops {
            exited_on_term: 1,
            killed: 1
        }
    );
    assert!(started.elapsed() < QUIT_BUDGET + Duration::from_millis(500));
    for waiter in waiters {
        assert_eq!(waiter.join().unwrap(), Ended::Interrupted);
    }
    assert_eq!(runs.running(), 0);
    assert!(runs.is_quitting());
    assert_eq!(
        runs.spawn(Path::new("/bin/true"), &[], &[], &std::env::temp_dir())
            .err(),
        Some(NotStarted::Quitting)
    );
    assert_eq!(
        runs.stop_for_quit(QUIT_GRACE, QUIT_BUDGET),
        QuitStops::default()
    );
}

fn places(root: &Path) -> Places {
    let mut places = Places::new(root.join("Programs"), root.join("bin"));
    places.confined = Some(root.to_path_buf());
    places
}

fn version(places: &Places, plugin: &str, version: &str) -> PathBuf {
    let store = places.plugin_store(plugin);
    let folder = store.join(version);
    std::fs::create_dir_all(folder.join(LEASES)).unwrap();
    assert!(crate::plugins::os_fs::pointer::swap(
        &store,
        programs::CURRENT,
        version
    ));
    folder
}

fn run_of(places: &Places, steps: &[(&str, &[&str])], asked: bool) -> Run {
    Run {
        plugin: "kit".into(),
        version: "1.0.0-abc".into(),
        steps: steps
            .iter()
            .map(|(p, a)| ((*p).to_owned(), a.iter().map(|s| (*s).to_owned()).collect()))
            .collect(),
        places: places.clone(),
        trusted: Box::new(|_| true),
        environment: if cfg!(windows) {
            std::env::vars().collect()
        } else {
            vec![("PATH".into(), "/usr/bin:/bin".into())]
        },
        still_asked: Box::new(move || asked),
    }
}

#[cfg(unix)]
#[test]
fn every_command_runs_in_order_once_per_version() {
    let runs = Runs::default();
    let root = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(root.path()).unwrap();
    let places = places(&root);
    let folder = version(&places, "kit", "1.0.0-abc");
    let log = root.join("log");
    script(
        &folder.join("bin/kit"),
        &format!("echo \"$*\" >> {}", log.display()),
    );
    assert!(needs_run(&places, "kit", "1.0.0-abc"));
    let run = run_of(
        &places,
        &[
            ("bin/kit", &["skills", "install", "--auto"]),
            ("bin/kit", &["skills", "refresh"]),
        ],
        true,
    );
    assert_eq!(run_steps(&runs, &run), Outcome::Marked);
    assert_eq!(
        std::fs::read_to_string(&log).unwrap(),
        "skills install --auto\nskills refresh\n"
    );
    assert!(!needs_run(&places, "kit", "1.0.0-abc"));
    assert!(!folder.join(CLAIM).exists(), "the claim is let go");
    assert_eq!(std::fs::read_dir(folder.join(LEASES)).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn a_failed_command_leaves_the_version_to_run_again() {
    let runs = Runs::default();
    let root = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(root.path()).unwrap();
    let places = places(&root);
    let folder = version(&places, "kit", "1.0.0-abc");
    let ran = root.join("ran");
    script(&folder.join("bin/fail"), "exit 1");
    script(&folder.join("bin/ok"), &format!("touch {}", ran.display()));
    let run = run_of(&places, &[("bin/fail", &[]), ("bin/ok", &[])], true);
    assert_eq!(run_steps(&runs, &run), Outcome::Failed);
    assert!(ran.exists(), "the later commands still run");
    assert!(needs_run(&places, "kit", "1.0.0-abc"));
}

#[cfg(unix)]
#[test]
fn nothing_runs_from_a_copy_that_isnt_current_trusted_or_still_asked_for() {
    let runs = Runs::default();
    let root = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(root.path()).unwrap();
    let places = places(&root);
    let folder = version(&places, "kit", "1.0.0-abc");
    let ran = root.join("ran");
    script(&folder.join("bin/kit"), &format!("touch {}", ran.display()));
    assert_eq!(
        run_steps(&runs, &run_of(&places, &[("bin/kit", &[])], false)),
        Outcome::Held
    );
    let mut untrusted = run_of(&places, &[("bin/kit", &[])], true);
    untrusted.trusted = Box::new(|_| false);
    assert_eq!(run_steps(&runs, &untrusted), Outcome::Failed);
    assert_eq!(
        run_steps(&runs, &run_of(&places, &[("../kit", &[])], true)),
        Outcome::Failed
    );
    version(&places, "kit", "2.0.0-def");
    assert_eq!(
        run_steps(&runs, &run_of(&places, &[("bin/kit", &[])], true)),
        Outcome::Held
    );
    assert!(!ran.exists());
    assert!(needs_run(&places, "kit", "1.0.0-abc"));
}

#[cfg(unix)]
#[test]
fn a_live_claim_holds_the_version_and_a_stale_one_is_taken_over() {
    let root = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(root.path()).unwrap();
    let places = places(&root);
    let folder = version(&places, "kit", "1.0.0-abc");
    assert!(claim(&places, "kit", "1.0.0-abc"));
    assert!(!claim(&places, "kit", "1.0.0-abc"), "this process holds it");
    release(&places, "kit", "1.0.0-abc");
    std::fs::write(folder.join(CLAIM), "999999\n").unwrap();
    assert!(claim(&places, "kit", "1.0.0-abc"), "a gone process's claim");
    release(&places, "kit", "1.0.0-abc");
    std::os::unix::fs::symlink("/etc/hosts", folder.join(CLAIM)).unwrap();
    assert!(!claim(&places, "kit", "1.0.0-abc") || !folder.join(CLAIM).is_symlink());
}

#[test]
fn quit_stops_reach_the_next_launch_only_under_the_same_consent() {
    let _started = crate::telemetry::test_client::start_isolated(true);
    let dir = tempfile::tempdir().unwrap();
    let stops = QuitStops {
        exited_on_term: 2,
        killed: 1,
    };
    record_quit_stops(dir.path(), stops, "epoch-a");
    record_quit_stops(dir.path(), stops, "epoch-a");
    record_quit_stops(dir.path(), QuitStops::default(), "epoch-a");
    assert_eq!(
        take_quit_stops(dir.path(), "epoch-a"),
        QuitStops {
            exited_on_term: 4,
            killed: 2
        }
    );
    assert!(!dir.path().join(QUIT_STOPS_FILE).exists());
    record_quit_stops(dir.path(), stops, "epoch-a");
    assert_eq!(take_quit_stops(dir.path(), "epoch-b"), QuitStops::default());
    record_quit_stops(dir.path(), stops, "");
    assert!(!dir.path().join(QUIT_STOPS_FILE).exists());
    let _ = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
    record_quit_stops(dir.path(), stops, "epoch-c");
    take_quit_stops(dir.path(), "epoch-c");
    let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
    assert_eq!(
        counts.get("program_after_update_quit_exits"),
        Some(&json!(2))
    );
    assert_eq!(
        counts.get("program_after_update_quit_kills"),
        Some(&json!(1))
    );
}

#[test]
fn a_test_instance_runs_commands_with_its_own_home() {
    let root = tempfile::tempdir().unwrap();
    let places = places(root.path());
    let env = child_environment(&places, root.path(), Some("/scratch/cli"));
    let get = |key: &str| env.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
    assert_eq!(
        get("HOME"),
        Some(root.path().join(PROGRAMS_HOME).display().to_string())
    );
    assert_eq!(
        get("ARDIA_DATA_DIR"),
        Some(root.path().display().to_string())
    );
    assert_eq!(get("ARDIA_CLI_HOME").as_deref(), Some("/scratch/cli"));
    assert!(
        env.iter().all(|(k, _)| !k.starts_with("ARDIA_")
            || k == "ARDIA_DATA_DIR"
            || k == "ARDIA_CLI_HOME")
    );
}

#[cfg(unix)]
#[test]
fn quitting_ends_what_a_leader_left_behind_after_it_exits_on_term() {
    let runs: &'static Runs = Box::leak(Box::new(Runs::default()));
    let dir = tempfile::tempdir().unwrap();
    let left = dir.path().join("left");
    let child = shell(
        runs,
        &format!(
            "sh -c 'trap \"\" TERM; echo $$ > \"$1.tmp\" && mv \"$1.tmp\" \"$1\"; exec sleep 30' _ {} & wait",
            left.display()
        ),
    );
    let orphan = read_pid(&left);
    let waiter = std::thread::spawn(move || runs.wait(child, STEP_DEADLINE, STEP_GRACE));
    let stops = runs.stop_for_quit(Duration::from_millis(300), QUIT_BUDGET);
    assert_eq!(
        stops,
        QuitStops {
            exited_on_term: 0,
            killed: 1
        }
    );
    assert_eq!(waiter.join().unwrap(), Ended::Interrupted);
    assert!(
        crate::plugins::test_processes::pid_gone_within(orphan, Duration::from_secs(2)),
        "the child is killed too"
    );
    assert_eq!(runs.running(), 0);
}

#[cfg(unix)]
#[test]
fn a_wait_interrupted_by_a_signal_is_retried_not_taken_as_an_exit() {
    let mut calls = 0;
    let waited = os::retry_interrupted(|| {
        calls += 1;
        if calls < 3 {
            Err(std::io::ErrorKind::Interrupted.into())
        } else {
            Ok(())
        }
    });
    assert!(waited.is_ok());
    assert_eq!(calls, 3);
    let mut calls = 0;
    let refused = os::retry_interrupted(|| {
        calls += 1;
        Err(std::io::ErrorKind::PermissionDenied.into())
    });
    assert_eq!(
        refused.unwrap_err().kind(),
        std::io::ErrorKind::PermissionDenied
    );
    assert_eq!(calls, 1);
}

#[cfg(unix)]
#[test]
fn a_group_whose_leader_exited_is_seen_as_exited_and_empty() {
    let mut command = Command::new("/bin/sh");
    command.args(["-c", "exit 0"]);
    os::prepare(&mut command);
    let (mut child, group) = Group::adopt(command.spawn().unwrap()).unwrap();
    group.start().unwrap();
    assert!(until(Duration::from_secs(5), || group.leader_exited()));
    assert!(until(Duration::from_secs(5), || group.members_left() == 0));
    child.wait().unwrap();
}

#[cfg(windows)]
fn ping(runs: &Runs, seconds: u32) -> Child {
    runs.spawn(
        Path::new(r"C:\Windows\System32\cmd.exe"),
        &["/C".to_owned(), format!("ping -n {seconds} 127.0.0.1 >NUL")],
        &std::env::vars().collect::<Vec<_>>(),
        &std::env::temp_dir(),
    )
    .expect("started")
}

#[cfg(windows)]
#[test]
fn a_windows_job_holds_every_process_a_step_starts_and_ends_them_together() {
    let mut command = Command::new(r"C:\Windows\System32\cmd.exe");
    command.args(["/C", "ping -n 30 127.0.0.1 >NUL"]);
    os::prepare(&mut command);
    let (mut child, group) = Group::adopt(command.spawn().unwrap()).unwrap();
    group.start().unwrap();
    assert!(
        until(Duration::from_secs(5), || group.members_left() >= 2),
        "cmd and the ping it started are both in the job"
    );
    assert!(!group.leader_exited());
    group.stop(false);
    assert!(until(Duration::from_secs(5), || group.members_left() == 0));
    assert!(
        until(Duration::from_secs(5), || group.leader_exited()),
        "the leader's handle is signalled once the job has ended it, which can trail the job's count"
    );
    assert_eq!(child.wait().unwrap().code(), Some(1));
}

#[cfg(windows)]
#[test]
fn a_windows_step_gives_its_exit_code_and_what_it_left_running_is_ended() {
    let runs = Runs::default();
    let child = runs
        .spawn(
            Path::new(r"C:\Windows\System32\cmd.exe"),
            &["/C".to_owned(), "exit 3".to_owned()],
            &std::env::vars().collect::<Vec<_>>(),
            &std::env::temp_dir(),
        )
        .expect("started");
    assert_eq!(runs.wait(child, STEP_DEADLINE, STEP_GRACE), Ended::Code(3));
    let child = runs
        .spawn(
            Path::new(r"C:\Windows\System32\cmd.exe"),
            &[
                "/C".to_owned(),
                "start /B ping -n 30 127.0.0.1 >NUL & exit 0".to_owned(),
            ],
            &std::env::vars().collect::<Vec<_>>(),
            &std::env::temp_dir(),
        )
        .expect("started");
    let started = Instant::now();
    assert_eq!(
        runs.wait(child, STEP_DEADLINE, Duration::from_millis(500)),
        Ended::Code(0)
    );
    assert!(started.elapsed() < Duration::from_secs(3));
    assert_eq!(runs.running(), 0);
}

#[cfg(windows)]
#[test]
fn a_windows_step_past_its_deadline_is_ended_and_fails() {
    let runs = Runs::default();
    let child = ping(&runs, 30);
    let started = Instant::now();
    assert_eq!(
        runs.wait(
            child,
            Duration::from_millis(200),
            Duration::from_millis(200)
        ),
        Ended::Failed
    );
    assert!(started.elapsed() < Duration::from_secs(3));
    assert_eq!(runs.running(), 0);
}

#[cfg(windows)]
#[test]
fn quitting_ends_running_windows_jobs_and_refuses_new_ones() {
    let runs: &'static Runs = Box::leak(Box::new(Runs::default()));
    let child = ping(runs, 30);
    let waiter = std::thread::spawn(move || runs.wait(child, STEP_DEADLINE, STEP_GRACE));
    let stops = runs.stop_for_quit(Duration::from_millis(300), QUIT_BUDGET);
    assert_eq!(
        stops,
        QuitStops {
            exited_on_term: 0,
            killed: 1
        },
        "Windows has no polite stop for a job, so ending one is always counted as a kill"
    );
    assert_eq!(waiter.join().unwrap(), Ended::Interrupted);
    assert_eq!(runs.running(), 0);
    assert_eq!(
        runs.spawn(
            Path::new(r"C:\Windows\System32\cmd.exe"),
            &[],
            &[],
            &std::env::temp_dir()
        )
        .err(),
        Some(NotStarted::Quitting)
    );
}

#[cfg(windows)]
#[test]
fn every_windows_step_runs_in_order_once_per_version() {
    let runs = Runs::default();
    let root = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(root.path()).unwrap();
    let places = places(&root);
    let folder = version(&places, "kit", "1.0.0-abc");
    let log = root.join("log");
    std::fs::create_dir_all(folder.join("bin")).unwrap();
    std::fs::write(
        folder.join("bin/kit.cmd"),
        format!("@echo %*>>\"{}\"\r\n", log.display()),
    )
    .unwrap();
    let run = run_of(
        &places,
        &[
            ("bin/kit.cmd", &["skills", "install", "--auto"]),
            ("bin/kit.cmd", &["skills", "refresh"]),
        ],
        true,
    );
    assert_eq!(run_steps(&runs, &run), Outcome::Marked);
    assert_eq!(
        std::fs::read_to_string(&log).unwrap(),
        "skills install --auto\r\nskills refresh\r\n"
    );
    assert!(!needs_run(&places, "kit", "1.0.0-abc"));
    assert!(!folder.join(CLAIM).exists());
    assert_eq!(std::fs::read_dir(folder.join(LEASES)).unwrap().count(), 0);
}

#[cfg(windows)]
#[test]
fn a_live_windows_claim_holds_the_version_and_a_stale_one_is_taken_over() {
    let root = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(root.path()).unwrap();
    let places = places(&root);
    let folder = version(&places, "kit", "1.0.0-abc");
    assert!(claim(&places, "kit", "1.0.0-abc"));
    assert!(!claim(&places, "kit", "1.0.0-abc"), "this process holds it");
    release(&places, "kit", "1.0.0-abc");
    std::fs::write(folder.join(CLAIM), "4294967000\n").unwrap();
    assert!(claim(&places, "kit", "1.0.0-abc"), "a gone process's claim");
}

#[cfg(windows)]
#[test]
fn a_windows_step_dies_with_its_job_when_ardia_goes_away() {
    let mut command = Command::new(r"C:\Windows\System32\cmd.exe");
    command.args(["/C", "ping -n 30 127.0.0.1 >NUL"]);
    os::prepare(&mut command);
    let (mut child, group) = Group::adopt(command.spawn().unwrap()).unwrap();
    group.start().unwrap();
    assert!(os::kills_on_close(&group));
    assert!(until(Duration::from_secs(5), || group.members_left() >= 2));
    let started = Instant::now();
    drop(group);
    child.wait().unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "closing the last job handle ends the step instead of letting ping run its 30 seconds"
    );
}

#[test]
fn a_lease_that_cant_be_stamped_is_taken_back_and_holds_nothing() {
    let root = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(root.path()).unwrap();
    let places = places(&root);
    let folder = version(&places, "kit", "1.0.0-abc");
    let mine = folder.join(LEASES).join(std::process::id().to_string());
    let refused = || Err(std::io::Error::other("no clock"));
    assert_eq!(
        lease_touching(&places, "kit", "1.0.0-abc", |_| refused()),
        Leased::Failed
    );
    assert!(!mine.exists(), "the lease this attempt made is removed");
    std::fs::write(&mine, b"").unwrap();
    assert_eq!(
        lease_touching(&places, "kit", "1.0.0-abc", |_| refused()),
        Leased::Failed
    );
    assert!(
        mine.exists(),
        "a lease that was already there is left alone"
    );
    std::fs::remove_file(&mine).unwrap();
    assert_eq!(lease(&places, "kit", "1.0.0-abc"), Leased::Held(mine));
}

#[test]
fn renewing_a_lease_never_writes_through_a_hard_link() {
    let root = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(root.path()).unwrap();
    let places = places(&root);
    let folder = version(&places, "kit", "1.0.0-abc");
    let mine = folder.join(LEASES).join(std::process::id().to_string());
    let elsewhere = root.join("someone else's file");
    std::fs::write(&elsewhere, b"keep me").unwrap();
    std::fs::hard_link(&elsewhere, &mine).unwrap();
    assert_eq!(
        lease(&places, "kit", "1.0.0-abc"),
        Leased::Held(mine.clone())
    );
    assert_eq!(std::fs::read(&elsewhere).unwrap(), b"keep me");
    assert_eq!(
        std::fs::read_to_string(&mine).unwrap(),
        crate::plugins::os_fs::holder_text(std::process::id())
    );
    let refused = || Err(std::io::Error::other("no clock"));
    assert_eq!(
        lease_touching(&places, "kit", "1.0.0-abc", |_| refused()),
        Leased::Failed
    );
    let left: Vec<_> = std::fs::read_dir(folder.join(LEASES))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(
        left,
        vec![std::ffi::OsString::from(std::process::id().to_string())]
    );
}

#[cfg(windows)]
#[test]
fn a_windows_step_never_runs_until_it_is_started() {
    let dir = tempfile::tempdir().unwrap();
    let ran = dir.path().join("ran");
    let mut command = Command::new(r"C:\Windows\System32\cmd.exe");
    command
        .arg("/C")
        .arg(format!("echo yes> \"{}\"", ran.display()));
    os::prepare(&mut command);
    let (mut child, group) = Group::adopt(command.spawn().unwrap()).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert!(!ran.exists(), "an adopted step stays suspended");
    group.stop(true);
    child.wait().unwrap();
    assert!(
        !ran.exists(),
        "a step stopped before it was started never ran"
    );
}

#[cfg(windows)]
#[test]
fn a_windows_step_spawned_while_quit_begins_never_runs() {
    let runs = Runs::default();
    runs.begin_quit();
    assert_eq!(
        runs.spawn(
            Path::new(r"C:\Windows\System32\cmd.exe"),
            &["/C".to_owned(), "exit 0".to_owned()],
            &[],
            &std::env::temp_dir()
        )
        .err(),
        Some(NotStarted::Quitting)
    );
    assert_eq!(runs.running(), 0);
}

#[test]
fn a_step_never_runs_without_a_lease_on_its_version() {
    let runs = Runs::default();
    let root = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(root.path())
        .unwrap()
        .join("with spaces");
    std::fs::create_dir_all(&root).unwrap();
    let places = places(&root);
    let folder = version(&places, "kit", "1.0.0-abc");
    let ran = root.join("ran here");
    let program = if cfg!(windows) {
        "bin/kit.cmd"
    } else {
        "bin/kit"
    };
    std::fs::create_dir_all(folder.join("bin")).unwrap();
    #[cfg(unix)]
    script(&folder.join(program), "touch \"$1\"");
    #[cfg(windows)]
    std::fs::write(folder.join(program), "@echo yes> \"%~1\"\r\n").unwrap();
    let shown = ran.to_str().unwrap();
    std::fs::remove_dir(folder.join(LEASES)).unwrap();
    std::fs::write(folder.join(LEASES), b"not a folder").unwrap();
    assert_eq!(
        run_steps(&runs, &run_of(&places, &[(program, &[shown])], true)),
        Outcome::Failed
    );
    assert!(!ran.exists(), "an unleased step could be swept mid-run");
    assert!(!folder.join(CLAIM).exists(), "the claim is let go");
    assert!(needs_run(&places, "kit", "1.0.0-abc"));
    std::fs::remove_file(folder.join(LEASES)).unwrap();
    std::fs::create_dir(folder.join(LEASES)).unwrap();
    assert_eq!(
        run_steps(&runs, &run_of(&places, &[(program, &[shown])], true)),
        Outcome::Marked
    );
    assert!(
        ran.exists(),
        "the same step runs once its version is leased"
    );
}

fn written_at_the_epoch(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1))
        .unwrap();
}

#[test]
fn a_claim_and_lease_hold_through_a_wall_clock_that_stepped_back() {
    let root = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(root.path()).unwrap();
    let places = places(&root);
    let folder = version(&places, "kit", "1.0.0-abc");
    let me = std::process::id();
    let mine = crate::plugins::os_fs::holder_text(me);
    written_at_the_epoch(&folder.join(CLAIM), &mine);
    assert!(
        !claim(&places, "kit", "1.0.0-abc"),
        "a running holder keeps its claim whatever the clock says"
    );
    written_at_the_epoch(&folder.join(CLAIM), &format!("{me}\n"));
    assert!(
        !claim(&places, "kit", "1.0.0-abc"),
        "an older claim trusts a live pid"
    );
    written_at_the_epoch(&folder.join(CLAIM), &format!("{me} 1.000000\n"));
    assert!(
        claim(&places, "kit", "1.0.0-abc"),
        "a reused pid with another start is taken over"
    );
    release(&places, "kit", "1.0.0-abc");
    let Leased::Held(lease_path) = lease(&places, "kit", "1.0.0-abc") else {
        panic!("leased");
    };
    assert_eq!(std::fs::read_to_string(&lease_path).unwrap(), mine);
    written_at_the_epoch(&lease_path, &mine);
    assert!(programs::is_leased(&folder));
    written_at_the_epoch(&lease_path, "");
    assert!(
        programs::is_leased(&folder),
        "an empty lease trusts a live pid"
    );
    written_at_the_epoch(&lease_path, &format!("{me} 1.000000\n"));
    assert!(!programs::is_leased(&folder));
    assert!(!lease_path.exists(), "a lease from a reused pid is swept");
}

#[test]
fn a_step_whose_helpers_outlive_every_stop_never_counts_as_done() {
    let status = if cfg!(windows) {
        std::process::Command::new("cmd")
            .args(["/C", "exit 0"])
            .status()
    } else {
        std::process::Command::new("/bin/sh")
            .args(["-c", "exit 0"])
            .status()
    }
    .unwrap();
    assert_eq!(ended(Some((status, false)), true, true), Ended::Code(0));
    assert_eq!(ended(Some((status, false)), true, false), Ended::Failed);
    assert_eq!(ended(Some((status, false)), false, true), Ended::Failed);
    assert_eq!(ended(Some((status, true)), true, false), Ended::Interrupted);
    assert_eq!(ended(None, true, true), Ended::Failed);
}
