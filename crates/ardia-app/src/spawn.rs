#[cfg(target_os = "macos")]
pub mod pty;

use std::io::{ErrorKind, Result};
use std::process::{Child, Command};
use std::time::Duration;

const BUSY_WAITS: [Duration; 8] = [
    Duration::from_millis(1),
    Duration::from_millis(2),
    Duration::from_millis(4),
    Duration::from_millis(8),
    Duration::from_millis(16),
    Duration::from_millis(32),
    Duration::from_millis(64),
    Duration::from_millis(128),
];

pub fn spawn(command: &mut Command) -> Result<Child> {
    spawn_pausing(command, std::thread::sleep)
}

pub fn spawn_pausing(command: &mut Command, pause: impl FnMut(Duration)) -> Result<Child> {
    retry_busy(|| command.spawn(), pause)
}

fn retry_busy<T>(
    mut start: impl FnMut() -> Result<T>,
    mut pause: impl FnMut(Duration),
) -> Result<T> {
    for wait in BUSY_WAITS {
        match start() {
            Err(error) if error.kind() == ErrorKind::ExecutableFileBusy => pause(wait),
            outcome => return outcome,
        }
    }
    start()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_executable_file_busy_until_it_starts() {
        let mut attempts = 0;
        let mut pauses = Vec::new();
        let started = retry_busy(
            || {
                attempts += 1;
                if attempts <= 3 {
                    Err(std::io::Error::new(ErrorKind::ExecutableFileBusy, "busy"))
                } else {
                    Ok(42)
                }
            },
            |wait| pauses.push(wait),
        )
        .unwrap();
        assert_eq!(started, 42);
        assert_eq!(attempts, 4);
        assert_eq!(pauses, &BUSY_WAITS[..3]);
    }

    #[test]
    fn gives_up_after_the_retry_schedule_is_exhausted() {
        let mut attempts = 0;
        let mut pauses = Vec::new();
        let error = retry_busy::<()>(
            || {
                attempts += 1;
                Err(std::io::Error::new(ErrorKind::ExecutableFileBusy, "busy"))
            },
            |wait| pauses.push(wait),
        )
        .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ExecutableFileBusy);
        assert_eq!(attempts, BUSY_WAITS.len() + 1);
        assert_eq!(pauses, BUSY_WAITS);
    }

    #[test]
    fn returns_other_errors_without_waiting() {
        let mut attempts = 0;
        let mut pauses = Vec::new();
        let error = retry_busy::<()>(
            || {
                attempts += 1;
                Err(std::io::Error::new(ErrorKind::NotFound, "missing"))
            },
            |wait| pauses.push(wait),
        )
        .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::NotFound);
        assert_eq!(attempts, 1);
        assert!(pauses.is_empty());
    }

    #[cfg(target_os = "linux")]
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
}
