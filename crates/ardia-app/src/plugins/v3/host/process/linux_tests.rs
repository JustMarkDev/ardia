use crate::plugins::v3::host::process::os::{ask_shell_pausing, tests::fake_shell};
use std::time::Duration;

#[test]
fn a_login_shell_still_open_for_writing_starts_once_the_writer_lets_go() {
    let dir = tempfile::tempdir().unwrap();
    let shell = fake_shell(dir.path(), "exec /bin/sh -c \"$3\"");
    let writer = std::fs::OpenOptions::new()
        .write(true)
        .open(&shell)
        .unwrap();
    let mut writer = Some(writer);
    let mut busy = 0;
    let found = ask_shell_pausing(&shell, Duration::from_secs(10), |wait| {
        busy += 1;
        drop(writer.take());
        std::thread::sleep(wait);
    });
    assert!(busy >= 1, "the first start hit a busy executable");
    assert!(found.is_some_and(|path| !path.is_empty()));
}
