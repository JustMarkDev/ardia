use super::*;

#[test]
fn stopping_never_waits_on_a_writer_stuck_on_a_full_stdin_pipe() {
    let proc = adopt(sh("sleep 30", None));
    let table = Table::default();
    table.live.lock().insert(1, Arc::clone(&proc));
    let (writing, wrote) = std::sync::mpsc::channel();
    let writer = Arc::clone(&proc);
    let blocked = std::thread::spawn(move || {
        let mut stdin = writer.stdin.lock();
        let _ = writing.send(());
        let chunk = vec![b'x'; 1024 * 1024];
        let outcome = stdin.as_mut().map(|pipe| pipe.write_all(&chunk));
        matches!(outcome, Some(Err(_)))
    });
    wrote.recv().unwrap();
    let started = Instant::now();
    assert_eq!(table.stop_all(Duration::from_millis(200)), 1);
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "stopping took {:?}",
        started.elapsed()
    );
    assert!(
        blocked.join().unwrap(),
        "the stuck write fails once the tree is gone"
    );
    proc.tree.wait();
}

#[test]
fn close_stdin_never_waits_on_a_write_stuck_on_a_full_pipe() {
    let proc = adopt(sh("sleep 30", None));
    let writer = Arc::clone(&proc);
    let blocked = std::thread::spawn(move || writer.write_stdin(&"x".repeat(4 * 1024 * 1024)));
    let deadline = Instant::now() + Duration::from_secs(5);
    while proc.stdin.try_lock().is_some() {
        assert!(Instant::now() < deadline, "the write never started");
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(100));
    let started = Instant::now();
    assert!(proc.close_stdin());
    assert!(
        started.elapsed() < Duration::from_millis(100),
        "closeStdin took {:?}",
        started.elapsed()
    );
    assert!(!proc.close_stdin(), "a second close finds it closed");
    let written = blocked.join().unwrap();
    assert!(written.is_err(), "{written:?}");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "the stuck write gave up after {:?}",
        started.elapsed()
    );
    assert!(proc.stdin.lock().is_none(), "the pipe is dropped");
    assert!(proc.write_stdin("late").is_err());
    proc.tree.kill();
    proc.tree.wait();
}

fn sh(script: &str, pty: Option<(u16, u16)>) -> os::Spawned {
    os::spawn(&os::Launch {
        program: Path::new("/bin/sh"),
        args: &["-c".to_owned(), script.to_owned()],
        cwd: None,
        env: &[],
        pty,
    })
    .expect("sh starts")
}

fn exits_within(proc: &Arc<Proc>, limit: Duration) -> bool {
    let (exited, exit) = std::sync::mpsc::channel();
    let waiting = Arc::clone(proc);
    std::thread::spawn(move || {
        waiting.tree.wait();
        let _ = exited.send(());
    });
    let ended = exit.recv_timeout(limit).is_ok();
    if !ended {
        proc.tree.kill();
    }
    ended
}

#[test]
fn close_stdin_racing_a_write_never_loses_the_eof() {
    let proc = adopt(sh("cat > /dev/null", None));
    let writing = proc.stdin.lock();
    assert!(proc.close_stdin());
    assert!(
        writing.is_some(),
        "a writer that holds the pipe keeps it until it lets go"
    );
    proc.release_stdin(writing);
    assert!(
        proc.stdin.lock().is_none(),
        "the writer drops the pipe for the close it lost the race to"
    );
    assert!(
        exits_within(&proc, Duration::from_secs(10)),
        "cat saw EOF and exited"
    );
}

#[test]
fn close_stdin_during_a_burst_of_writes_always_delivers_eof() {
    for _ in 0..8 {
        let proc = adopt(sh("cat > /dev/null", None));
        let writer = Arc::clone(&proc);
        let writes = std::thread::spawn(move || while writer.write_stdin("chunk\n").is_ok() {});
        std::thread::sleep(Duration::from_millis(5));
        assert!(proc.close_stdin());
        writes.join().unwrap();
        assert!(proc.stdin.lock().is_none());
        assert!(exits_within(&proc, Duration::from_secs(10)), "EOF was lost");
    }
}

#[test]
fn close_stdin_on_a_pty_process_says_it_cannot_send_eof() {
    let proc = adopt_as(sh("sleep 30", Some((80, 24))), true);
    let table = Table::default();
    table.next.store(1, Ordering::Release);
    table.live.lock().insert(1, Arc::clone(&proc));
    let refused = close_stdin_of(&table, &[json!(1)]);
    assert_eq!(refused, Err(PTY_STDIN.to_owned()));
    assert!(
        !proc.stdin_closed.load(Ordering::SeqCst),
        "the PTY's input stays open for a \\u0004 write"
    );
    proc.tree.kill();
    proc.tree.wait();
}
