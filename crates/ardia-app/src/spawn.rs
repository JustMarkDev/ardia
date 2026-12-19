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

pub(crate) fn retry_busy<T>(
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
}
