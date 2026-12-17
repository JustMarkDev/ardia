use super::*;

fn cmd(script: &str) -> os::Spawned {
    let comspec =
        std::env::var("ComSpec").unwrap_or_else(|_| "C:\\Windows\\System32\\cmd.exe".into());
    os::spawn(&os::Launch {
        program: Path::new(&comspec),
        args: &["/C".to_owned(), script.to_owned()],
        cwd: None,
        env: &[],
        pty: None,
    })
    .expect("cmd starts")
}

#[test]
fn close_stdin_cancels_a_windows_write_stuck_on_a_full_pipe() {
    let proc = adopt(cmd("ping -n 30 127.0.0.1 > NUL"));
    let writer = Arc::clone(&proc);
    let blocked = std::thread::spawn(move || writer.write_stdin(&"x".repeat(4 * 1024 * 1024)));
    let deadline = Instant::now() + Duration::from_secs(5);
    while proc.stdin.try_lock().is_some() {
        assert!(Instant::now() < deadline, "the write never started");
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(200));
    let started = Instant::now();
    assert!(proc.close_stdin());
    let written = blocked.join().unwrap();
    assert!(written.is_err(), "{written:?}");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "the stuck write gave up after {:?}",
        started.elapsed()
    );
    assert!(proc.stdin.lock().is_none(), "the pipe is dropped");
    proc.tree.kill();
    proc.tree.wait();
}

#[test]
fn a_windows_write_that_starts_after_the_close_signal_still_gives_up() {
    let proc = adopt(cmd("ping -n 30 127.0.0.1 > NUL"));
    proc.stdin_waker.wake();
    let started = Instant::now();
    let written = {
        let mut stdin = proc.stdin.lock();
        let pipe = stdin.as_mut().expect("the pipe is still held");
        pipe.write_all(&vec![b'x'; 4 * 1024 * 1024])
    };
    assert!(written.is_err(), "{written:?}");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "a write racing past the closed check gave up after {:?}",
        started.elapsed()
    );
    proc.tree.kill();
    proc.tree.wait();
}
