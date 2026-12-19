use crate::spawn::retry_busy;
use std::process::Command;

#[test]
fn retries_a_real_executable_that_is_open_for_writing() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("run.sh");
    std::fs::write(&script, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (opened, wait_open) = std::sync::mpsc::channel();
    let (release, wait_release) = std::sync::mpsc::channel();
    let held = script.clone();
    let mut writer = Some(std::thread::spawn(move || {
        let file = std::fs::OpenOptions::new().write(true).open(&held).unwrap();
        opened.send(()).unwrap();
        let _ = wait_release.recv();
        drop(file);
    }));
    wait_open.recv().unwrap();
    let mut busy = 0;
    let mut command = Command::new(&script);
    let mut child = retry_busy(
        || command.spawn(),
        |_| {
            busy += 1;
            let _ = release.send(());
            if let Some(handle) = writer.take() {
                handle.join().unwrap();
            }
        },
    )
    .unwrap();
    let status = child.wait().unwrap();
    assert!(busy >= 1);
    assert!(status.success());
}
