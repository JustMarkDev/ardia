use std::os::fd::AsRawFd;
use std::path::Path;

use crate::plugins::v3::host::process::os::{Launch, Spawned, spawn, tests::first_line};

fn run_without_fork(program: &str, script: &str, pty: Option<(u16, u16)>) -> Spawned {
    thread_local! {
        static FORKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    extern "C" fn before_fork() {
        FORKED.set(true);
    }
    static REGISTER: std::sync::Once = std::sync::Once::new();
    REGISTER.call_once(|| {
        assert_eq!(
            unsafe { libc::pthread_atfork(Some(before_fork), None, None) },
            0
        );
    });
    FORKED.set(false);
    let spawned = spawn(&Launch {
        program: Path::new(program),
        args: &["-c".to_owned(), script.to_owned()],
        cwd: Some(Path::new("/")),
        env: &[("PATH".into(), "/usr/bin:/bin".into())],
        pty,
    })
    .expect("sh starts");
    if FORKED.get() {
        spawned.tree.kill();
        spawned.tree.wait();
        panic!("plugin spawn called fork");
    }
    spawned
}

#[test]
fn pipes_start_a_process_group_without_fork() {
    for program in ["/bin/sh", "bin/sh"] {
        let mut spawned = run_without_fork(program, "read -r line; echo \"$line\"", None);
        let pid = spawned.pid as libc::pid_t;
        assert_eq!(unsafe { libc::getpgid(pid) }, pid);
        spawned.stdin.unwrap().write_all(b"ping\n").unwrap();
        assert_eq!(first_line(&mut spawned.stdout), "ping");
        assert_eq!(spawned.tree.wait(), (Some(0), None));
    }
}

#[test]
fn pty_starts_a_session_with_a_controlling_terminal_without_fork() {
    let mut spawned = run_without_fork(
        "/bin/sh",
        "stty -echo </dev/tty && stty size </dev/tty && read -r line && echo \"reply:$line\" >/dev/tty && stty size </dev/tty && read -r done",
        Some((100, 30)),
    );
    assert_eq!(first_line(&mut spawned.stdout).trim(), "30 100");
    let pid = spawned.pid as libc::pid_t;
    assert_eq!(unsafe { libc::getsid(pid) }, pid);
    let master = spawned.tree.pty_master().as_raw_fd();
    assert_eq!(unsafe { libc::tcgetpgrp(master) }, pid);
    spawned.tree.resize(120, 40).unwrap();
    let mut stdin = spawned.stdin.unwrap();
    stdin.write_all(b"ping\n").unwrap();
    assert_eq!(first_line(&mut spawned.stdout).trim(), "reply:ping");
    assert_eq!(first_line(&mut spawned.stdout).trim(), "40 120");
    stdin.write_all(b"done\n").unwrap();
    assert_eq!(spawned.tree.wait(), (Some(0), None));
}

#[test]
fn pty_reports_exec_failure_before_returning_a_tree() {
    let result = spawn(&Launch {
        program: Path::new("/dev/null/no-such-program"),
        args: &[],
        cwd: None,
        env: &[],
        pty: Some((80, 24)),
    });
    let error = result.err().expect("the target cannot be executed");
    assert!(
        error.contains(&std::io::Error::from_raw_os_error(libc::ENOTDIR).to_string()),
        "{error}"
    );
}
